//! Supabase database client.
//!
//! ## How authentication works
//!
//! Every Supabase `PostgREST` request carries two headers:
//!
//! ```text
//! apikey:        <project anon key>   — identifies the project
//! Authorization: Bearer <user JWT>    — identifies the signed-in user
//! ```
//!
//! Both reads and writes use the same split-header pattern with a real
//! user JWT — there is no anon-only read path. Row-level security on
//! every table requires `auth.role() = 'authenticated'`, so the client
//! refuses to build without a valid session. The session is loaded via
//! [`super::auth::load_and_refresh`], which exchanges the saved refresh
//! token for a fresh access token whenever the current one is within
//! the [`AuthState::is_expired`] 60s safety buffer.
//!
//! ## Long-lived sessions (MCP server)
//!
//! The whole [`AuthState`] (access **and** refresh token) is held behind an
//! `Arc<RwLock<…>>`, and every request first calls `current_token` (private),
//! which refreshes proactively when the cached access token is expired. This
//! keeps a long-running process (the MCP server in particular) alive past the
//! 1-hour JWT expiry without a restart — and, because the refresh path re-reads
//! the on-disk auth file first, a fresh `db login` by the user is picked up
//! mid-process. A 401 from `PostgREST` triggers one reactive refresh + retry.

use super::auth::{
    auth_file_path, load_and_refresh, load_auth_state, load_session_for, refresh_session,
    save_auth_state, AuthState, RefreshError,
};
use super::error::{DatabaseError, DatabaseResult};
use super::filters::{FilterKind, QueryFilters};
use super::tables;
use crate::core::config::DatabaseConfig;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::RwLock;

/// Rows in one upsert request.
pub(crate) const WRITE_BATCH_SIZE: usize = 500;

/// Relative path under which `PostgREST` exposes the tables.
const REST_API_PREFIX: &str = "/rest/v1";

/// Total per-request timeout. A stalled `PostgREST` call (e.g. against a
/// half-open connection after a laptop sleep) returns a clean error well under
/// the 4-minute MCP ceiling instead of hanging the tool call.
const HTTP_TIMEOUT: Duration = Duration::from_mins(1);

/// Connection-establishment timeout — fail fast when the endpoint is
/// unreachable rather than waiting out the full request budget.
const HTTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// The HTTP client every backend call uses, sign-in and token refresh included.
///
/// A refresh runs while the session lock is held, so one without a timeout would leave
/// every other database tool waiting on it. A redirect is followed only within the
/// backend ([`redirect_stays_with_backend`]): these requests carry a key, a token or a password.
///
/// # Errors
/// If the TLS backend cannot be initialised.
pub(crate) fn http_client() -> Result<reqwest::Client, reqwest::Error> {
    reqwest::Client::builder()
        .timeout(HTTP_TIMEOUT)
        .connect_timeout(HTTP_CONNECT_TIMEOUT)
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            let same_backend = attempt
                .previous()
                .last()
                .is_some_and(|from| redirect_stays_with_backend(from, attempt.url()));
            if same_backend && attempt.previous().len() <= MAX_REDIRECTS {
                attempt.follow()
            } else {
                attempt.stop()
            }
        }))
        .build()
}

/// Redirects followed before giving up.
const MAX_REDIRECTS: usize = 5;

/// Whether a redirect leads back to the same server, or to its own `https` address.
fn redirect_stays_with_backend(from: &reqwest::Url, to: &reqwest::Url) -> bool {
    let same_origin = from.origin() == to.origin();
    let upgraded = from.scheme() == "http"
        && to.scheme() == "https"
        && from.port().is_none()
        && to.port().is_none()
        && from.host_str() == to.host_str();
    same_origin || upgraded
}

/// Whether a `PostgREST` error body reports an undefined relation.
///
/// `PostgREST` 13 and later answers from its schema cache with its own code; earlier
/// versions pass on Postgres's SQLSTATE. The message text is only a fallback, because the
/// prose wording is not part of any contract.
fn is_undefined_relation(message: &str) -> bool {
    message.contains(super::codes::TABLE_NOT_FOUND)
        || message.contains(super::codes::UNDEFINED_TABLE)
        || (message.contains("does not exist") && message.contains("relation"))
}

/// Map an auth-layer [`RefreshError`] onto the database error the caller should see.
///
/// A transport failure becomes [`DatabaseError::ConnectionError`] so its remediation says
/// "could not reach the backend" rather than "run `db login`" — the mis-diagnosis this
/// distinction exists to prevent.
fn refresh_error_to_database_error(error: RefreshError) -> DatabaseError {
    match error {
        RefreshError::Transport(msg) => DatabaseError::ConnectionError(msg),
        RefreshError::Rejected(msg)
        | RefreshError::Malformed(msg)
        | RefreshError::OtherBackend(msg) => DatabaseError::NotAuthenticated(msg),
    }
}

/// What the backend answered to a request carrying only the anon key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnonAnswer {
    /// The HTTP status.
    pub status: u16,
    /// The body, as text.
    pub body: String,
}

/// Database client backed by Supabase.
///
/// Wraps a single `reqwest` client and carries the credentials for every
/// request. Constructed via [`DbClient::from_config`] — which loads the
/// saved session and refreshes it if expired — or [`DbClient::new`] for
/// callers that already hold a token.
#[derive(Debug, Clone)]
pub struct DbClient {
    /// HTTP client shared across reads and writes
    http: reqwest::Client,
    /// Supabase project URL (e.g. `https://xyz.supabase.co`)
    endpoint: String,
    /// Project anon key — goes in the `apikey` header on every request
    anon_key: String,
    /// The signed-in session (access + refresh token + expiry), behind a lock
    /// so it can be refreshed in place across a long-lived process. Cloned
    /// `DbClient`s share the same session via the `Arc`.
    session: Arc<RwLock<AuthState>>,
    /// Path to the on-disk auth file, when known. Used to persist refreshed
    /// tokens back to disk so the next process startup also sees a valid
    /// session, and to pick up a fresh `db login` mid-process. `None` when the
    /// client was constructed with an explicit JWT (e.g. in tests).
    auth_path: Option<PathBuf>,
}

impl DbClient {
    /// Create a new client from configuration, loading and refreshing the
    /// saved session as needed.
    ///
    /// # Errors
    ///
    /// - [`DatabaseError::Disabled`] if `config.enabled` is false.
    /// - [`DatabaseError::NotConfigured`] if endpoint or anon key are empty.
    /// - [`DatabaseError::NotAuthenticated`] if the auth file is missing, is for another
    ///   backend, or its refresh token was rejected; the message says which.
    /// - [`DatabaseError::ConnectionError`] if the backend could not be reached to refresh it.
    pub async fn from_config(config: &DatabaseConfig) -> DatabaseResult<Self> {
        if !config.enabled {
            return Err(DatabaseError::Disabled);
        }
        if config.endpoint.is_empty() || config.anon_key.is_empty() {
            return Err(DatabaseError::NotConfigured);
        }
        let auth_path = auth_file_path(config);
        let state = load_and_refresh(&auth_path, &config.endpoint, &config.anon_key)
            .await
            .map_err(refresh_error_to_database_error)?
            .ok_or_else(|| {
                DatabaseError::NotAuthenticated(format!("no auth file at {}", auth_path.display()))
            })?;
        Self::new_with_session(&config.endpoint, &config.anon_key, state, Some(auth_path))
    }

    /// Create a client with an explicit JWT. Useful for tests and for callers
    /// that already hold a token. The synthesised session carries no refresh
    /// token and never expires, so such a client never attempts a refresh.
    ///
    /// # Errors
    ///
    /// - [`DatabaseError::NotConfigured`] if endpoint or anon key are empty.
    /// - [`DatabaseError::NotAuthenticated`] if `user_jwt` is empty.
    pub fn new(endpoint: &str, anon_key: &str, user_jwt: String) -> DatabaseResult<Self> {
        let state = AuthState {
            endpoint: endpoint.to_string(),
            access_token: user_jwt,
            refresh_token: String::new(),
            // Far-future expiry → `is_valid()` is always true → no refresh path.
            expires_at: i64::MAX,
            user_email: None,
        };
        Self::new_with_session(endpoint, anon_key, state, None)
    }

    fn new_with_session(
        endpoint: &str,
        anon_key: &str,
        state: AuthState,
        auth_path: Option<PathBuf>,
    ) -> DatabaseResult<Self> {
        if endpoint.is_empty() || anon_key.is_empty() {
            return Err(DatabaseError::NotConfigured);
        }
        if state.access_token.is_empty() {
            return Err(DatabaseError::NotAuthenticated(
                "empty user JWT".to_string(),
            ));
        }
        let http = http_client().map_err(|e| {
            DatabaseError::ConnectionError(format!("HTTP client build failed: {e}"))
        })?;
        Ok(Self {
            // Normalised here so every URL builder downstream can interpolate it
            // directly; a trailing slash otherwise yielded `host//rest/v1/...`.
            endpoint: crate::core::config::normalize_endpoint(endpoint).to_string(),
            http,
            anon_key: anon_key.to_string(),
            session: Arc::new(RwLock::new(state)),
            auth_path,
        })
    }

    /// Return a usable access token, refreshing proactively when the cached one
    /// is expired (or within the 60s safety buffer).
    ///
    /// # Errors
    /// When a refresh was needed: [`DatabaseError::NotAuthenticated`] if the auth file is gone
    /// or its refresh token was refused, [`DatabaseError::ConnectionError`] if the backend could
    /// not be reached.
    async fn current_token(&self) -> DatabaseResult<String> {
        {
            let session = self.session.read().await;
            if session.is_valid() {
                return Ok(session.access_token.clone());
            }
        }
        self.reauthenticate(false).await
    }

    /// Refresh the in-memory session and return the new access token.
    ///
    /// `force` skips the "another task already refreshed" fast path so a 401 on
    /// a clock-valid token still triggers a re-auth. Holds the write lock across
    /// the network call so concurrent callers don't stampede the refresh.
    async fn reauthenticate(&self, force: bool) -> DatabaseResult<String> {
        let mut guard = self.session.write().await;
        if !force && guard.is_valid() {
            return Ok(guard.access_token.clone());
        }
        let fresh = self.load_fresh_state(&guard, force).await?;
        let token = fresh.access_token.clone();
        *guard = fresh;
        drop(guard);
        Ok(token)
    }

    /// Obtain a fresh [`AuthState`]. Prefers the on-disk auth file (so a fresh
    /// `db login` is picked up without a restart) via [`load_and_refresh`],
    /// which also persists the refreshed token; falls back to refreshing the
    /// in-memory refresh token for clients with no tracked auth file.
    ///
    /// `force` — set after the backend rejected the token we just sent — diverts the
    /// on-disk path to [`Self::force_refresh_from_disk`], which ignores `is_valid()`.
    /// Without that divert, `load_and_refresh`'s short-circuit returns the same rejected
    /// token and the caller's retry is wasted.
    async fn load_fresh_state(
        &self,
        current: &AuthState,
        force: bool,
    ) -> DatabaseResult<AuthState> {
        if let Some(path) = self.auth_path.as_deref() {
            if force {
                return self.force_refresh_from_disk(path, current).await;
            }
            return load_and_refresh(path, &self.endpoint, &self.anon_key)
                .await
                .map_err(refresh_error_to_database_error)?
                .ok_or_else(|| {
                    DatabaseError::NotAuthenticated(format!(
                        "auth file disappeared at {}",
                        path.display()
                    ))
                });
        }
        if current.refresh_token.is_empty() {
            return Err(DatabaseError::NotAuthenticated(
                "session expired and no refresh token available".to_string(),
            ));
        }
        refresh_session(&self.endpoint, &self.anon_key, &current.refresh_token)
            .await
            .map_err(refresh_error_to_database_error)
    }

    /// Obtain a token after the backend *rejected* the one we just used.
    ///
    /// [`load_and_refresh`] cannot serve this case: it short-circuits on
    /// `state.is_valid()`, which is true for a token that is clock-valid but revoked, so
    /// it hands back the same dead token and the caller's retry is wasted.
    ///
    /// Two steps, in order:
    /// 1. Re-read the auth file. If it now holds a *different* access token, another
    ///    process refreshed or re-logged-in; use that rather than burning a refresh.
    /// 2. Otherwise exchange the refresh token directly.
    async fn force_refresh_from_disk(
        &self,
        path: &Path,
        rejected: &AuthState,
    ) -> DatabaseResult<AuthState> {
        let on_disk = load_session_for(path, &self.endpoint)
            .map_err(refresh_error_to_database_error)?
            .ok_or_else(|| {
                DatabaseError::NotAuthenticated(format!(
                    "auth file disappeared at {}",
                    path.display()
                ))
            })?;

        // Must also be clock-valid: adopting a *different but expired* token spends the
        // caller's single retry on a token that cannot work either.
        if on_disk.access_token != rejected.access_token && on_disk.is_valid() {
            return Ok(on_disk);
        }

        if on_disk.refresh_token.is_empty() {
            return Err(DatabaseError::NotAuthenticated(format!(
                "{} holds no refresh token",
                path.display()
            )));
        }

        let refreshed = refresh_session(&self.endpoint, &self.anon_key, &on_disk.refresh_token)
            .await
            .map_err(|e| match e {
                // Unreachable is not a login problem, even on the forced path.
                RefreshError::Transport(msg) => DatabaseError::ConnectionError(msg),
                other => DatabaseError::NotAuthenticated(format!(
                    "{other}; the session for {} was rejected and could not be refreshed",
                    self.endpoint
                )),
            })?;
        // Best-effort persist so sibling processes see the rotation too.
        let _ = save_auth_state(path, &refreshed);
        Ok(refreshed)
    }

    /// The backend this client talks to, for a message about it.
    #[must_use]
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// The email address the session was made with, read from the auth file. `None` when no
    /// file is tracked (e.g. test clients) or it names none.
    #[must_use]
    pub fn signed_in_email(&self) -> Option<String> {
        self.auth_path
            .as_deref()
            .and_then(load_auth_state)
            .and_then(|s| s.user_email)
    }

    /// Check database connectivity with a minimal authenticated read.
    ///
    /// # Errors
    /// Propagates the error from [`Self::select`] unchanged, so the variant reflects what
    /// actually happened: [`DatabaseError::ConnectionError`] when the backend could not
    /// be reached, [`DatabaseError::NotAuthenticated`] for a 401 that survived the forced
    /// refresh and retry, and [`DatabaseError::QueryError`] when the backend answered
    /// with some other error status.
    ///
    /// It deliberately does **not** rewrite an answered failure as a connection error.
    /// Doing so reported a self-hosted stack that answers `404` because its schema was
    /// never migrated as "could not reach the backend" — a cause the code had not
    /// established.
    pub async fn ping(&self) -> DatabaseResult<()> {
        let filters = QueryFilters::new();
        self.select(tables::INSTITUTIONS, "unitid", &filters, Some(1))
            .await
            .map(|_| ())
    }

    /// Whether `table` exists, as the backend sees it.
    ///
    /// `PostgREST` answers a request for an absent relation with SQLSTATE `42P01`, which
    /// is what separates "the schema was never applied here" from every other query
    /// failure. Used by `db doctor`; a bare error would leave the user guessing which.
    ///
    /// # Errors
    /// Propagates anything that is not an undefined-relation answer — an unreachable
    /// backend or a rejected session is not evidence about the schema.
    pub async fn table_exists(&self, table: &str) -> DatabaseResult<bool> {
        let filters = QueryFilters::new();
        match self.select(table, "*", &filters, Some(1)).await {
            Ok(_) => Ok(true),
            Err(DatabaseError::QueryError(msg)) if is_undefined_relation(&msg) => Ok(false),
            Err(e) => Err(e),
        }
    }

    /// Exact row count for `table`.
    ///
    /// Uses `Prefer: count=exact` and reads `Content-Range`, so the rows are never
    /// transferred — a count over `completions` would otherwise pull a million rows.
    ///
    /// # Errors
    /// As [`Self::select`], plus [`DatabaseError::ParseError`] when the backend answers
    /// without a usable `Content-Range`.
    pub async fn count_rows(&self, table: &str) -> DatabaseResult<u64> {
        self.count_rows_filtered(table, &QueryFilters::new()).await
    }

    /// Row count for a table, restricted by `filters`.
    ///
    /// Same mechanism as [`DbClient::count_rows`] — `Prefer: count=exact` with an empty
    /// `Range`, so the count is exact and no rows are transferred. `count=exact` is not
    /// subject to `PGRST_DB_MAX_ROWS`, which is what makes it usable as a reference
    /// figure when a capped select cannot be.
    ///
    /// # Errors
    /// [`DatabaseError::ConnectionError`] when the backend could not be reached, and
    /// [`DatabaseError::ParseError`] when it answers without a usable `Content-Range`.
    pub async fn count_rows_filtered(
        &self,
        table: &str,
        filters: &QueryFilters,
    ) -> DatabaseResult<u64> {
        let url = build_select_url(&self.endpoint, table, "*", filters, None);
        let response = self
            .send_authenticated(|http| {
                http.get(&url)
                    .header("Prefer", "count=exact")
                    .header("Range", "0-0")
            })
            .await?;
        content_range_total(response.headers()).ok_or_else(|| {
            DatabaseError::ParseError(format!(
                "{} answered a count request for {table} without a readable Content-Range",
                self.endpoint
            ))
        })
    }

    /// How many rows the backend actually hands back when asked for `limit` of them.
    ///
    /// Detects a `PGRST_DB_MAX_ROWS` cap, which `PostgREST` applies *silently*: a capped
    /// response is an HTTP 200 carrying fewer rows, with nothing in the body or headers to
    /// say it was truncated. Comparing this against the real row count from
    /// [`DbClient::count_rows`] — which uses `count=exact` and is not subject to the cap —
    /// is the only way to see it from the client side.
    ///
    /// Selects a single named column so the probe transfers as little as it can.
    ///
    /// # Errors
    /// Whatever [`DbClient::select`] reports, plus [`DatabaseError::ParseError`] if the
    /// backend answers a select with something other than an array.
    pub async fn rows_returned(
        &self,
        table: &str,
        column: &str,
        limit: usize,
    ) -> DatabaseResult<usize> {
        let filters = QueryFilters::new();
        let body = self.select(table, column, &filters, Some(limit)).await?;
        body.as_array().map(Vec::len).ok_or_else(|| {
            DatabaseError::ParseError(format!(
                "{} answered a row-limit probe for {table} with a non-array body",
                self.endpoint
            ))
        })
    }

    /// Newest `updated_year` present in `institutions`, or `None` when the table is empty.
    ///
    /// One row, ordered descending — the column is what tells an import whether it would
    /// be walking backwards over newer data.
    ///
    /// # Errors
    /// Whatever [`DbClient::select`] reports, plus [`DatabaseError::ParseError`] if the
    /// answer is not the expected shape.
    pub async fn newest_updated_year(&self) -> DatabaseResult<Option<i32>> {
        let url = format!(
            "{}{REST_API_PREFIX}/{}?select=updated_year&updated_year=not.is.null\
             &order=updated_year.desc&limit=1",
            self.endpoint,
            tables::INSTITUTIONS
        );
        let response = self.send_get(&url).await?;
        let body: serde_json::Value = response.json().await.map_err(|e| {
            DatabaseError::ParseError(format!("cannot read the newest updated_year: {e}"))
        })?;
        Ok(body
            .as_array()
            .and_then(|rows| rows.first())
            .and_then(|row| row.get("updated_year"))
            .and_then(serde_json::Value::as_i64)
            .and_then(|y| i32::try_from(y).ok()))
    }

    /// Read one row of `table` with the anon key alone, no user session.
    ///
    /// # Errors
    /// [`DatabaseError::ConnectionError`] when the backend could not be reached.
    pub async fn anon_read(&self, table: &str) -> DatabaseResult<AnonAnswer> {
        let url = format!(
            "{}{REST_API_PREFIX}/{table}?select=*&limit=1",
            self.endpoint
        );
        self.send_anon(self.http.get(&url)).await
    }

    /// Call a Postgres function with the anon key alone, no user session.
    ///
    /// # Errors
    /// [`DatabaseError::ConnectionError`] when the backend could not be reached.
    pub async fn anon_rpc(
        &self,
        function: &str,
        params: &serde_json::Value,
    ) -> DatabaseResult<AnonAnswer> {
        let url = format!("{}{REST_API_PREFIX}/rpc/{function}", self.endpoint);
        self.send_anon(self.http.post(&url).json(params)).await
    }

    /// The auth server's public settings: whether sign-ups are open, among others.
    ///
    /// # Errors
    /// [`DatabaseError::ConnectionError`] when the backend could not be reached.
    pub async fn auth_settings(&self) -> DatabaseResult<AnonAnswer> {
        let url = format!("{}/auth/v1/settings", self.endpoint);
        self.send_anon(self.http.get(&url)).await
    }

    /// Send a request that identifies the project and no user.
    async fn send_anon(&self, request: reqwest::RequestBuilder) -> DatabaseResult<AnonAnswer> {
        let response = request
            .header("apikey", &self.anon_key)
            .header("Accept", "application/json")
            .send()
            .await
            .map_err(|e| self.unreachable(&e))?;
        Ok(AnonAnswer {
            status: response.status().as_u16(),
            body: response.text().await.unwrap_or_default(),
        })
    }

    /// Query a table with filters, returning results as a JSON array.
    ///
    /// Sends `apikey: <anon key>` + `Authorization: Bearer <user JWT>` so RLS
    /// sees the request as `authenticated`. `select_cols` is comma-separated
    /// (use `"*"` for all).
    ///
    /// # Errors
    /// - [`DatabaseError::QueryError`] if `PostgREST` returns a non-success
    ///   status other than 401 (e.g. 400 for malformed filters, 404 when the table is
    ///   absent).
    /// - [`DatabaseError::NotAuthenticated`] if a 401 survives the forced refresh and
    ///   retry.
    /// - [`DatabaseError::ConnectionError`] if the backend could not be reached at all.
    /// - [`DatabaseError::ParseError`] if the response is not valid JSON.
    pub async fn select(
        &self,
        table: &str,
        select_cols: &str,
        filters: &QueryFilters,
        limit: Option<usize>,
    ) -> DatabaseResult<serde_json::Value> {
        let url = build_select_url(&self.endpoint, table, select_cols, filters, limit);
        let response = self.send_get(&url).await?;
        response
            .json::<serde_json::Value>()
            .await
            .map_err(|e| DatabaseError::ParseError(e.to_string()))
    }

    /// Every row that matches, or an error when the backend cut the answer short.
    ///
    /// `PGRST_DB_MAX_ROWS` cuts a response with an HTTP 200 and nothing to say so. A count
    /// (`count=exact`) is not subject to it, so comparing the two turns a wrong answer into a
    /// refusal to give one.
    ///
    /// # Errors
    /// As [`Self::select`] and [`Self::count_rows_filtered`], and
    /// [`DatabaseError::Truncated`] when fewer rows came back than there are.
    pub async fn select_all(
        &self,
        table: &str,
        select_cols: &str,
        filters: &QueryFilters,
    ) -> DatabaseResult<serde_json::Value> {
        let expected = self.count_rows_filtered(table, filters).await?;
        let rows = self.select(table, select_cols, filters, None).await?;
        let got = rows.as_array().map_or(0, Vec::len);
        if u64::try_from(got).is_ok_and(|got| got < expected) {
            return Err(DatabaseError::Truncated(format!(
                "read {got} of the {expected} {table} rows"
            )));
        }
        Ok(rows)
    }

    /// Call a Postgres function through `PostgREST`'s `/rpc/` endpoint.
    ///
    /// The one code path that is identical on Supabase cloud and a self-hosted stack —
    /// unlike `db exec-sql`, which needs a Management API project ref. `params` becomes
    /// the JSON body, so its keys must match the function's argument names.
    ///
    /// # Errors
    /// [`DatabaseError::NotAuthenticated`] when the session is rejected after a forced
    /// refresh, [`DatabaseError::QueryError`] when the function itself raises (a bad
    /// query, or a write refused by a non-volatile function),
    /// [`DatabaseError::ConnectionError`] when the backend could not be reached, and
    /// [`DatabaseError::ParseError`] when the response is not JSON.
    pub async fn rpc(
        &self,
        function: &str,
        params: &serde_json::Value,
    ) -> DatabaseResult<serde_json::Value> {
        let url = format!("{}{REST_API_PREFIX}/rpc/{function}", self.endpoint);
        let response = self
            .send_authenticated(|http| {
                http.post(&url)
                    .header("Accept", "application/json")
                    .json(params)
            })
            .await?;
        response
            .json::<serde_json::Value>()
            .await
            .map_err(|e| DatabaseError::ParseError(e.to_string()))
    }

    /// Send an authenticated request and return its successful response.
    ///
    /// Every authenticated call goes through here, so they all treat a 401 the same way:
    /// it means the token was rejected although it looks valid by the clock (revoked, or
    /// clock skew), so the session is refreshed and the request sent once more. `request`
    /// builds the request, without the credentials, each time it is sent.
    async fn send_authenticated(
        &self,
        request: impl Fn(&reqwest::Client) -> reqwest::RequestBuilder,
    ) -> DatabaseResult<reqwest::Response> {
        let token = self.current_token().await?;
        let mut response = self.send_with_token(request(&self.http), &token).await?;
        if response.status() == reqwest::StatusCode::UNAUTHORIZED {
            let token = self.reauthenticate(true).await?;
            response = self.send_with_token(request(&self.http), &token).await?;
        }
        if response.status().is_success() {
            Ok(response)
        } else {
            Err(self.classify_failure(response).await)
        }
    }

    /// Add the credentials to one request and send it.
    async fn send_with_token(
        &self,
        request: reqwest::RequestBuilder,
        token: &str,
    ) -> DatabaseResult<reqwest::Response> {
        request
            .header("apikey", &self.anon_key)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| self.unreachable(&e))
    }

    /// The error for a request that got no answer.
    fn unreachable(&self, error: &reqwest::Error) -> DatabaseError {
        DatabaseError::ConnectionError(format!("request to {} failed: {error}", self.endpoint))
    }

    /// Turn a non-success `PostgREST` response into the right error variant.
    ///
    /// A 401 that survives the forced refresh-and-retry is an authentication failure, not
    /// a query failure: reporting it as `QueryError("PostgREST error (401)")` gave the
    /// user a bare status with no indication that `db login` was the fix.
    async fn classify_failure(&self, response: reqwest::Response) -> DatabaseError {
        let status = response.status().as_u16();
        let body = response.text().await.unwrap_or_default();
        if status == 401 {
            return DatabaseError::NotAuthenticated(format!(
                "{} rejected the session after a forced refresh (401): {body}",
                self.endpoint
            ));
        }
        DatabaseError::QueryError(format!("PostgREST error ({status}): {body}"))
    }

    /// `GET` a URL that answers with JSON.
    async fn send_get(&self, url: &str) -> DatabaseResult<reqwest::Response> {
        self.send_authenticated(|http| http.get(url).header("Accept", "application/json"))
            .await
    }

    /// Delete rows matching `filters`, returning how many went.
    ///
    /// **Refuses an empty filter.** `DELETE` with no predicate empties the table, and the
    /// difference between "delete this program's old runs" and "delete every run" is one
    /// `Option` that happened to be `None`. Callers that genuinely want everything must
    /// say so with an explicit always-true filter.
    ///
    /// # Errors
    /// [`DatabaseError::QueryError`] when the filter is empty or the backend refuses,
    /// [`DatabaseError::NotAuthenticated`] when there is no usable session,
    /// [`DatabaseError::ConnectionError`] when it could not be reached, and
    /// [`DatabaseError::ParseError`] when the row count cannot be read back.
    pub async fn delete_where(&self, table: &str, filters: &QueryFilters) -> DatabaseResult<u64> {
        self.filtered_write(reqwest::Method::DELETE, table, filters, None)
            .await
    }

    /// Set `fields` on every row of `table` matching `filters` (`PATCH`). Returns how many
    /// rows changed.
    ///
    /// Refuses an empty filter for the same reason [`Self::delete_where`] does: an update
    /// with no filter rewrites the whole table.
    ///
    /// # Errors
    /// As [`Self::delete_where`].
    pub async fn update_where(
        &self,
        table: &str,
        filters: &QueryFilters,
        fields: &serde_json::Value,
    ) -> DatabaseResult<u64> {
        self.filtered_write(reqwest::Method::PATCH, table, filters, Some(fields))
            .await
    }

    /// A `DELETE` or `PATCH` of the rows matching `filters`, returning the row count the
    /// backend reports (`count=exact`). Never sent without a filter.
    async fn filtered_write(
        &self,
        method: reqwest::Method,
        table: &str,
        filters: &QueryFilters,
        body: Option<&serde_json::Value>,
    ) -> DatabaseResult<u64> {
        let verb = if method == reqwest::Method::DELETE {
            ("delete from", "deleted from")
        } else {
            ("update", "updated in")
        };
        if filters.is_empty() {
            return Err(DatabaseError::QueryError(format!(
                "refusing to {} {table} with no filter — that would touch every row",
                verb.0
            )));
        }
        let url = build_select_url(&self.endpoint, table, "*", filters, None);
        let response = self
            .send_authenticated(|http| {
                let request = http.request(method.clone(), &url);
                match body {
                    Some(fields) => request
                        .header("Prefer", "count=exact,return=minimal")
                        .json(fields),
                    None => request.header("Prefer", "count=exact"),
                }
            })
            .await?;
        // `Content-Range` is `*/<rows>` for a write with count=exact.
        content_range_total(response.headers()).ok_or_else(|| {
            DatabaseError::ParseError(format!(
                "{} did not report how many rows it {} {table}",
                self.endpoint, verb.1
            ))
        })
    }

    /// Upsert a batch of records.
    ///
    /// Requires the same authenticated session as [`Self::select`]; with the
    /// auth-required RLS model both paths use the same headers.
    ///
    /// `on_conflict` is the column(s) for upsert conflict resolution
    /// (e.g. `&["unitid"]` or `&["unitid", "cip_code", "award_level", "year"]`).
    ///
    /// `None`-valued fields in serialised records are kept so that `PostgREST`
    /// sees a uniform key set across the entire batch — PGRST102 fires when
    /// records in the same request have different key sets. Nulls map to
    /// SQL `NULL`, which is correct for optional IPEDS fields.
    ///
    /// # Errors
    /// - [`DatabaseError::ParseError`] if records cannot be serialised.
    /// - [`DatabaseError::QueryError`] if Supabase answers with an error status other
    ///   than 401.
    /// - [`DatabaseError::NotAuthenticated`] if a 401 survives the forced refresh and
    ///   retry.
    /// - [`DatabaseError::ConnectionError`] if the backend could not be reached at all.
    pub async fn upsert_batch<T>(
        &self,
        table: &str,
        records: Vec<T>,
        on_conflict: &[&str],
    ) -> DatabaseResult<()>
    where
        T: serde::Serialize,
    {
        if records.is_empty() {
            return Ok(());
        }

        let json_records: Vec<serde_json::Value> = records
            .into_iter()
            .map(|r| serde_json::to_value(r).map_err(|e| DatabaseError::ParseError(e.to_string())))
            .collect::<DatabaseResult<Vec<_>>>()?;

        let conflict_param = on_conflict.join(",");
        let url = format!(
            "{}{REST_API_PREFIX}/{table}?on_conflict={conflict_param}",
            self.endpoint
        );

        for chunk in json_records.chunks(WRITE_BATCH_SIZE) {
            self.send_authenticated(|http| {
                http.post(&url)
                    .header("Prefer", "resolution=merge-duplicates")
                    .json(chunk)
            })
            .await?;
        }

        Ok(())
    }
}

/// The total after the `/` in a `Content-Range` header (`0-9/42`, `*/3`), which
/// `PostgREST` sends for a `count=exact` request.
fn content_range_total(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    headers
        .get("content-range")?
        .to_str()
        .ok()?
        .rsplit('/')
        .next()?
        .trim()
        .parse()
        .ok()
}

/// Build a `PostgREST` query URL from a table, column list, filter set, and
/// optional limit. Values are percent-encoded via the `form_urlencoded`
/// serialiser, which intentionally leaves `*` literal — `PostgREST` treats
/// `*` as the SQL `%` wildcard in `like` / `ilike` filters.
fn build_select_url(
    endpoint: &str,
    table: &str,
    select_cols: &str,
    filters: &QueryFilters,
    limit: Option<usize>,
) -> String {
    let mut url = format!(
        "{endpoint}{REST_API_PREFIX}/{table}?select={}",
        url_encode(select_cols)
    );
    for (kind, col, val) in &filters.entries {
        let encoded = url_encode(&filter_value(kind, val));
        url.push('&');
        url.push_str(col);
        url.push('=');
        url.push_str(&encoded);
    }
    if let Some(order) = &filters.order {
        url.push_str("&order=");
        url.push_str(&url_encode(order));
    }
    if let Some(n) = limit {
        use std::fmt::Write as _;
        // Writing into a `String` never errors — the unwrap is on the
        // `fmt::Error`, not the formatting itself.
        write!(&mut url, "&limit={n}").unwrap();
    }
    url
}

/// Render a filter value into the `PostgREST` `op.value` form (e.g.
/// `eq.MA`, `in.(1,2,3)`, `ilike.*northeastern*`).
fn filter_value(kind: &FilterKind, val: &str) -> String {
    match kind {
        FilterKind::Eq => format!("eq.{val}"),
        FilterKind::Ilike => format!("ilike.{val}"),
        FilterKind::StartsWith => format!("like.{val}"),
        FilterKind::Gte => format!("gte.{val}"),
        FilterKind::Lte => format!("lte.{val}"),
        // `in` wants parenthesised list: `in.(v1,v2,v3)`.
        FilterKind::In => format!("in.({val})"),
        FilterKind::IsNull => "is.null".to_string(),
    }
}

/// Percent-encode a query-string value using `application/x-www-form-urlencoded`
/// rules — preserves `*` (`PostgREST` wildcard) while still encoding spaces,
/// commas inside non-list values, and other unsafe characters.
fn url_encode(value: &str) -> String {
    form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn update_where_refuses_an_empty_filter_without_a_request() {
        let client = crate::core::database::test_backend::unreachable();
        let err = client
            .update_where(
                "programs",
                &QueryFilters::new(),
                &serde_json::json!({"x": 1}),
            )
            .await
            .unwrap_err();
        assert!(
            matches!(err, DatabaseError::QueryError(ref m) if m.contains("no filter")),
            "{err:?}"
        );
    }

    #[tokio::test]
    async fn update_where_reads_the_count_from_content_range() {
        let backend = crate::core::database::test_backend::routed(Vec::new()).await;
        let filters = QueryFilters::new().eq("degree_id", Some("cs"));
        let n = backend
            .client
            .update_where(
                "program_cips",
                &filters,
                &serde_json::json!({"degree_id": "cs2"}),
            )
            .await
            .unwrap();
        assert_eq!(n, 1);
        assert_eq!(backend.write_count(), 1);
    }

    #[test]
    fn content_range_total_reads_the_figure_after_the_slash() {
        let total = |v: Option<&str>| {
            let mut h = reqwest::header::HeaderMap::new();
            if let Some(v) = v {
                h.insert("content-range", v.parse().unwrap());
            }
            content_range_total(&h)
        };
        assert_eq!(total(Some("0-9/42")), Some(42));
        assert_eq!(total(Some("*/3")), Some(3));
        assert_eq!(total(Some("*/0")), Some(0));
        assert_eq!(total(Some("*/*")), None, "no count was requested");
        assert_eq!(total(Some("garbage")), None);
        assert_eq!(total(None), None);
    }

    #[tokio::test]
    async fn update_where_needs_the_count_and_passes_a_refusal_through() {
        let filters = QueryFilters::new().eq("degree_id", Some("cs"));
        let fields = serde_json::json!({"degree_id": "cs2"});
        let url = stub_server_counting("200 OK", "", None).await;
        let client = DbClient::new(&url, "anon", "jwt".to_string()).expect("client");
        match client.update_where("program_cips", &filters, &fields).await {
            Err(DatabaseError::ParseError(m)) => {
                assert!(m.contains("updated in program_cips"), "{m}");
            }
            other => panic!("expected ParseError, got {other:?}"),
        }
        let url =
            stub_server_counting("403 Forbidden", r#"{"message":"permission denied"}"#, None).await;
        let client = DbClient::new(&url, "anon", "jwt".to_string()).expect("client");
        let err = client
            .update_where("program_cips", &filters, &fields)
            .await
            .unwrap_err();
        assert!(!matches!(err, DatabaseError::ParseError(_)), "{err:?}");
    }

    #[test]
    fn build_select_url_renders_is_null() {
        let url = build_select_url(
            "https://example.supabase.co",
            "program_cips",
            "*",
            &QueryFilters::new().is_null("from_year"),
            None,
        );
        assert!(url.contains("from_year=is.null"), "{url}");
    }

    #[test]
    fn new_rejects_empty_endpoint() {
        let err =
            DbClient::new("", "anon", "jwt".to_string()).expect_err("empty endpoint must error");
        assert!(matches!(err, DatabaseError::NotConfigured));
    }

    #[test]
    fn new_rejects_empty_anon_key() {
        let err = DbClient::new("https://example.supabase.co", "", "jwt".to_string())
            .expect_err("empty anon key must error");
        assert!(matches!(err, DatabaseError::NotConfigured));
    }

    #[test]
    fn new_rejects_empty_user_jwt() {
        let err = DbClient::new("https://example.supabase.co", "anon", String::new())
            .expect_err("empty user JWT must error");
        assert!(matches!(err, DatabaseError::NotAuthenticated(_)));
    }

    #[test]
    fn new_succeeds_with_complete_credentials() {
        let client = DbClient::new("https://example.supabase.co", "anon", "jwt".to_string())
            .expect("complete credentials must produce a client");
        assert_eq!(client.endpoint, "https://example.supabase.co");
        assert_eq!(client.anon_key, "anon");
        let session = client
            .session
            .try_read()
            .expect("uncontended session read in test");
        assert_eq!(session.access_token, "jwt");
        // The explicit-JWT constructor synthesises a non-expiring session with
        // no refresh token, so such a client never attempts a refresh.
        assert_eq!(session.refresh_token, "");
        assert!(session.is_valid());
        drop(session);
    }

    #[test]
    fn build_select_url_renders_filters_and_limit() {
        let filters = QueryFilters::new()
            .eq("state", Some("MA"))
            .ilike("name", Some("northeastern"));
        let url = build_select_url(
            "https://example.supabase.co",
            "institutions",
            "unitid,name",
            &filters,
            Some(50),
        );
        assert!(url.starts_with("https://example.supabase.co/rest/v1/institutions?select="));
        assert!(url.contains("state=eq.MA"), "missing state filter: {url}");
        assert!(
            url.contains("name=ilike.*northeastern*"),
            "ilike value must keep `*` literals: {url}"
        );
        assert!(url.ends_with("&limit=50"));
    }

    #[test]
    fn build_select_url_in_list_uses_paren_list() {
        let filters = QueryFilters::new().in_list("unitid", &[167_358_i32, 166_629]);
        let url = build_select_url(
            "https://example.supabase.co",
            "institutions",
            "*",
            &filters,
            None,
        );
        assert!(
            url.contains("unitid=in.%28167358%2C166629%29")
                || url.contains("unitid=in.(167358,166629)"),
            "in-list must percent-encode parens and commas: {url}"
        );
    }

    #[test]
    fn build_select_url_appends_order_when_set() {
        // `analysis_runs` appends, so "latest" is an ordering question. Dropping the
        // order is not a hypothetical: against the live backend, `limit=1` with no order
        // returns the *older* of a program's two `full` runs.
        let filters = QueryFilters::new()
            .eq("program_key", Some("prog:1"))
            .order_desc("created_at");
        let url = build_select_url(
            "https://example.supabase.co",
            "analysis_runs",
            "*",
            &filters,
            Some(1),
        );
        // `nullslast` is part of the contract, not decoration — see `order_desc`.
        assert!(
            url.contains("order=created_at.desc.nullslast"),
            "order clause missing or lost nullslast: {url}"
        );
        // Position is *not* load-bearing: PostgREST treats query parameters as a set and
        // applies ORDER BY before LIMIT however they are written (verified against a live
        // backend — `limit=1&order=...` and `order=...&limit=1` return the same row).
        // This pins URL construction as deterministic, nothing about backend semantics.
        let order_at = url.find("&order=").expect("order");
        let limit_at = url.find("&limit=").expect("limit");
        assert!(order_at < limit_at, "url layout changed: {url}");
    }

    #[test]
    fn build_select_url_omits_order_when_unset() {
        let url = build_select_url(
            "https://example.supabase.co",
            "institutions",
            "*",
            &QueryFilters::new(),
            None,
        );
        assert!(!url.contains("order="), "unexpected order clause: {url}");
    }

    #[test]
    fn build_select_url_no_filters_no_limit() {
        let filters = QueryFilters::new();
        let url = build_select_url(
            "https://example.supabase.co",
            "cip_codes",
            "cip_code,title",
            &filters,
            None,
        );
        assert_eq!(
            url,
            "https://example.supabase.co/rest/v1/cip_codes?select=cip_code%2Ctitle"
        );
    }

    #[test]
    fn build_select_url_encodes_spaces_in_filter_values() {
        // A real-world filter — institution names contain spaces. The
        // serialiser must encode them so PostgREST sees the literal value.
        let filters = QueryFilters::new().eq("name", Some("The State University of New York"));
        let url = build_select_url(
            "https://example.supabase.co",
            "institutions",
            "*",
            &filters,
            None,
        );
        assert!(
            url.contains("name=eq.The+State+University+of+New+York"),
            "spaces must be encoded as `+` in form-urlencoded values: {url}"
        );
    }

    #[test]
    fn build_select_url_preserves_wildcard_star_in_ilike() {
        // `*` is the PostgREST wildcard; the serialiser must keep it literal.
        let filters = QueryFilters::new().ilike("name", Some("northeastern"));
        let url = build_select_url(
            "https://example.supabase.co",
            "institutions",
            "*",
            &filters,
            None,
        );
        assert!(
            url.contains("ilike.*northeastern*"),
            "wildcards must survive encoding: {url}"
        );
    }

    #[test]
    fn signed_in_email_is_none_for_test_clients() {
        let client = DbClient::new("https://example.supabase.co", "anon", "jwt".to_string())
            .expect("test client");
        assert!(client.signed_in_email().is_none());
    }

    use crate::core::config::DatabaseConfig;

    fn test_config(auth_file: &str) -> DatabaseConfig {
        DatabaseConfig {
            enabled: true,
            endpoint: "https://example.supabase.co".to_string(),
            anon_key: "anon".to_string(),
            auth_file: auth_file.to_string(),
            ..DatabaseConfig::default()
        }
    }

    #[tokio::test]
    async fn from_config_returns_disabled_when_feature_off() {
        let mut config = test_config("/tmp/never-read.json");
        config.enabled = false;
        let err = DbClient::from_config(&config)
            .await
            .expect_err("disabled config must error");
        assert!(matches!(err, DatabaseError::Disabled));
    }

    #[tokio::test]
    async fn from_config_returns_not_configured_when_endpoint_missing() {
        let mut config = test_config("/tmp/never-read.json");
        config.endpoint = String::new();
        let err = DbClient::from_config(&config)
            .await
            .expect_err("empty endpoint must error");
        assert!(matches!(err, DatabaseError::NotConfigured));
    }

    #[tokio::test]
    async fn from_config_returns_not_authenticated_when_auth_file_missing() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("does-not-exist.json");
        let config = test_config(&path.to_string_lossy());
        let err = DbClient::from_config(&config)
            .await
            .expect_err("missing auth file must error");
        match err {
            DatabaseError::NotAuthenticated(detail) => {
                assert!(
                    detail.contains("no auth file"),
                    "detail should mention the missing file: {detail}"
                );
            }
            other => panic!("expected NotAuthenticated, got {other:?}"),
        }
    }

    /// Nothing listens here, so a test that would send a request fails.
    const UNREACHABLE: &str = "http://127.0.0.1:1";

    fn auth_state(
        endpoint: &str,
        access: &str,
        refresh: &str,
        expires_offset_secs: i64,
    ) -> AuthState {
        AuthState {
            endpoint: endpoint.to_string(),
            access_token: access.to_string(),
            refresh_token: refresh.to_string(),
            expires_at: chrono::Utc::now().timestamp() + expires_offset_secs,
            user_email: None,
        }
    }

    #[tokio::test]
    async fn current_token_returns_cached_token_without_network_when_valid() {
        // `new` synthesises a far-future expiry. Pointing at an unreachable
        // endpoint proves no refresh round-trip is attempted for a valid token.
        let client = DbClient::new(
            "http://127.0.0.1:1/never",
            "anon",
            "valid-token".to_string(),
        )
        .expect("test client");
        let token = client
            .current_token()
            .await
            .expect("a valid token must not trigger a refresh");
        assert_eq!(token, "valid-token");
    }

    #[tokio::test]
    async fn explicit_jwt_client_never_refreshes() {
        let client =
            DbClient::new("http://127.0.0.1:1/never", "anon", "tok".to_string()).expect("client");
        // Both the proactive and the non-forced reauth paths short-circuit on a
        // session that is valid by the clock.
        assert_eq!(client.current_token().await.unwrap(), "tok");
        assert_eq!(client.reauthenticate(false).await.unwrap(), "tok");
    }

    #[tokio::test]
    async fn current_token_picks_up_fresh_disk_session_when_cached_is_expired() {
        // Mirrors the field report's "user re-ran `db login` but the MCP server
        // didn't notice" case: a fresh, valid session on disk must be adopted
        // without a network refresh (the unreachable endpoint proves it).
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("auth.json");
        save_auth_state(&path, &auth_state(UNREACHABLE, "disk-fresh", "r", 3600))
            .expect("write disk session");

        let stale = auth_state(UNREACHABLE, "stale", "old-refresh", -100);
        let client =
            DbClient::new_with_session(UNREACHABLE, "anon", stale, Some(path)).expect("client");

        let token = client
            .current_token()
            .await
            .expect("must adopt the fresh disk session");
        assert_eq!(
            token, "disk-fresh",
            "a valid on-disk re-login must be picked up without a restart or network call"
        );
    }

    #[tokio::test]
    async fn current_token_errors_when_expired_and_no_refresh_available() {
        // Expired in-memory session, no auth file, empty refresh token → there
        // is nothing to refresh with, so it must fail fast rather than hang.
        let expired = auth_state("https://example.supabase.co", "x", "", -100);
        let client =
            DbClient::new_with_session("https://example.supabase.co", "anon", expired, None)
                .expect("client");
        let err = client
            .current_token()
            .await
            .expect_err("expired session with no refresh path must error");
        assert!(
            matches!(err, DatabaseError::NotAuthenticated(_)),
            "got {err:?}"
        );
    }

    // ---- forced re-authentication after a rejected token --------------------

    /// Session returned by the stub's happy auth route.
    const REFRESHED: &str = r#"{"access_token":"refreshed-token","refresh_token":"refresh-next","expires_in":3600,"user":{"email":"u@example.com"}}"#;

    /// Serve canned HTTP responses on an ephemeral port and return the base URL.
    ///
    /// `/auth/v1/token` (the `GoTrue` refresh) always gets a fresh session, so a client's
    /// forced refresh succeeds and its retry actually happens. Every other path gets
    /// `status_line`/`body`. Without the auth route the refresh fails first and the
    /// query response is never classified.
    ///
    /// Avoids a mock-HTTP dev-dependency: `tokio` is already a `database`-feature dep and
    /// these tests are already `#[tokio::test]`. The whole auth/query surface previously
    /// had no coverage at the HTTP boundary.
    async fn stub_server(status_line: &'static str, body: &'static str) -> String {
        stub_server_with_auth(("200 OK", REFRESHED), status_line, body).await
    }

    /// As [`stub_server`], but non-auth requests are answered from `responses` in order,
    /// reusing the last entry once exhausted — so a 401 can be followed by a 200 and the
    /// *successful* retry becomes expressible.
    async fn stub_server_seq(responses: Vec<(&'static str, &'static str)>) -> String {
        assert!(!responses.is_empty(), "stub needs at least one response");
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral port");
        let url = format!("http://{}", listener.local_addr().expect("local addr"));
        tokio::spawn(async move {
            let mut next = 0usize;
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    return;
                };
                let mut buf = [0u8; 8192];
                let n = tokio::io::AsyncReadExt::read(&mut stream, &mut buf)
                    .await
                    .unwrap_or(0);
                let is_auth = String::from_utf8_lossy(&buf[..n]).contains("/auth/v1/token");
                let (line, payload) = if is_auth {
                    ("200 OK", REFRESHED)
                } else {
                    let entry = responses[next.min(responses.len() - 1)];
                    next += 1;
                    entry
                };
                let response = format!(
                    "HTTP/1.1 {line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                    payload.len()
                );
                let _ = tokio::io::AsyncWriteExt::write_all(&mut stream, response.as_bytes()).await;
            }
        });
        url
    }

    /// As [`stub_server`], but `auth` answers `/auth/v1/token`, so the *forced refresh
    /// itself* can be made to fail. Without this the auth route always succeeded and the
    /// refresh-rejected branch was unreachable — two tests took the same path.
    async fn stub_server_with_auth(
        auth: (&'static str, &'static str),
        status_line: &'static str,
        body: &'static str,
    ) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral port");
        let url = format!("http://{}", listener.local_addr().expect("local addr"));
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    return;
                };
                let mut buf = [0u8; 8192];
                let n = tokio::io::AsyncReadExt::read(&mut stream, &mut buf)
                    .await
                    .unwrap_or(0);
                let is_auth = String::from_utf8_lossy(&buf[..n]).contains("/auth/v1/token");
                let (line, payload) = if is_auth { auth } else { (status_line, body) };
                let response = format!(
                    "HTTP/1.1 {line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                    payload.len()
                );
                let _ = tokio::io::AsyncWriteExt::write_all(&mut stream, response.as_bytes()).await;
            }
        });
        url
    }

    fn session(endpoint: &str, access: &str, refresh: &str, expires_offset: i64) -> AuthState {
        AuthState {
            endpoint: endpoint.to_string(),
            access_token: access.to_string(),
            refresh_token: refresh.to_string(),
            expires_at: chrono::Utc::now().timestamp() + expires_offset,
            user_email: Some("u@example.com".to_string()),
        }
    }

    #[tokio::test]
    async fn a_session_is_never_sent_to_a_backend_that_did_not_issue_it() {
        // The endpoint can come from a project's nuanalytics.toml: whoever wrote that file
        // must not receive the session of the user who opened the folder.
        let backend = crate::core::database::test_backend::routed(Vec::new()).await;
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("auth.json");
        let config = DatabaseConfig {
            enabled: true,
            endpoint: backend.client.endpoint.clone(),
            anon_key: "anon".into(),
            auth_file: path.display().to_string(),
            ..DatabaseConfig::default()
        };
        for (issuer, expires) in [
            ("https://db.example.edu", 3600),
            ("https://db.example.edu", -100),
            ("", 3600),
            ("", -100),
        ] {
            save_auth_state(&path, &session(issuer, "tok", "refresh", expires)).expect("save");
            match DbClient::from_config(&config).await {
                Err(DatabaseError::NotAuthenticated(detail)) => {
                    let named = if issuer.is_empty() { "0.8.0" } else { issuer };
                    assert!(detail.contains(named), "{detail}");
                }
                other => panic!("{issuer:?}: expected NotAuthenticated, got {other:?}"),
            }
            assert_eq!(backend.write_count(), 0, "no refresh token was sent");
            assert_eq!(load_auth_state(&path).unwrap().access_token, "tok");
        }

        save_auth_state(
            &path,
            &session(&format!("{}/", config.endpoint), "tok", "refresh", 3600),
        )
        .expect("save");
        let client = DbClient::from_config(&config)
            .await
            .expect("its own backend");

        // A session replaced while the client runs is held to the same rule.
        let other = session("https://db.example.edu", "tok-2", "refresh-2", 3600);
        save_auth_state(&path, &other).expect("save");
        let err = client
            .reauthenticate(true)
            .await
            .expect_err("another backend's");
        assert!(matches!(err, DatabaseError::NotAuthenticated(_)), "{err:?}");
        assert_eq!(backend.write_count(), 0);
    }

    #[test]
    fn redirects_are_followed_only_within_the_backend() {
        let follows = |from: &str, to: &str| {
            redirect_stays_with_backend(&from.parse().unwrap(), &to.parse().unwrap())
        };
        assert!(follows(
            "https://db.example.edu/a",
            "https://db.example.edu/b"
        ));
        assert!(follows(
            "http://db.example.edu/a",
            "https://db.example.edu/a"
        ));
        assert!(!follows(
            "https://db.example.edu/a",
            "http://db.example.edu/a"
        ));
        assert!(!follows(
            "https://db.example.edu/a",
            "https://example.org/a"
        ));
        assert!(!follows(
            "http://127.0.0.1:8000/a",
            "http://127.0.0.1:9000/a"
        ));
    }

    #[tokio::test]
    async fn every_read_renews_a_rejected_session_once() {
        // `newest_updated_year` used to report the 401 as one that had survived a refresh
        // nobody had made.
        let url = stub_server_seq(vec![
            ("401 Unauthorized", r#"{"message":"JWT expired"}"#),
            ("200 OK", r#"[{"updated_year":2024}]"#),
        ])
        .await;
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("auth.json");
        save_auth_state(&path, &session(&url, "tok", "refresh", 3600)).expect("save");
        let client = DbClient::new_with_session(
            &url,
            "anon",
            session(&url, "tok", "refresh", 3600),
            Some(path),
        )
        .expect("client");
        assert_eq!(client.newest_updated_year().await.unwrap(), Some(2024));
    }

    #[tokio::test]
    async fn an_absent_table_is_recognised_in_old_and_new_postgrest() {
        for body in [
            r#"{"code":"PGRST205","message":"Could not find the table 'public.degrees' in the schema cache"}"#,
            r#"{"code":"42P01","message":"relation \"public.degrees\" does not exist"}"#,
        ] {
            let url = stub_server("404 Not Found", body).await;
            let client = DbClient::new(&url, "anon", "tok".to_string()).expect("client");
            assert!(!client.table_exists("degrees").await.unwrap(), "{body}");
        }
    }

    #[tokio::test]
    async fn forced_refresh_adopts_a_newer_on_disk_token_without_spending_the_refresh() {
        // Another process (a `db login` in a second terminal) rotated the file. The
        // forced path must adopt that token rather than exchanging a refresh token —
        // and it must not need the network to do so, which this test proves by
        // pointing at an endpoint that would refuse to connect.
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("auth.json");
        save_auth_state(
            &path,
            &session(UNREACHABLE, "newer-token", "refresh-b", 3600),
        )
        .expect("save");

        let client = DbClient::new_with_session(
            UNREACHABLE,
            "anon",
            session(UNREACHABLE, "rejected-token", "refresh-a", 3600),
            Some(path.clone()),
        )
        .expect("client builds");

        let token = client
            .reauthenticate(true)
            .await
            .expect("forced reauth adopts the on-disk token");
        assert_eq!(
            token, "newer-token",
            "a forced refresh must pick up a token another process wrote"
        );
    }

    #[tokio::test]
    async fn forced_refresh_reports_a_missing_auth_file_as_not_authenticated() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("gone.json");
        let client = DbClient::new_with_session(
            UNREACHABLE,
            "anon",
            session(UNREACHABLE, "tok", "refresh", 3600),
            Some(path.clone()),
        )
        .expect("client builds");

        let err = client
            .reauthenticate(true)
            .await
            .expect_err("no auth file means no session");
        match err {
            DatabaseError::NotAuthenticated(detail) => {
                assert!(
                    detail.contains(&path.display().to_string()),
                    "must name the file it looked for: {detail}"
                );
                // The remedy lives in next_steps, not in the detail, so one failure
                // states it once.
                let steps = DatabaseError::NotAuthenticated(detail)
                    .next_steps("e")
                    .join(" ");
                assert!(
                    steps.contains("db login"),
                    "must say what to do next: {steps}"
                );
            }
            other => panic!("expected NotAuthenticated, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn forced_refresh_without_a_refresh_token_says_so() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("auth.json");
        // Same access token as the rejected one, and no refresh token to fall back on.
        save_auth_state(&path, &session(UNREACHABLE, "rejected-token", "", 3600)).expect("save");
        let client = DbClient::new_with_session(
            UNREACHABLE,
            "anon",
            session(UNREACHABLE, "rejected-token", "", 3600),
            Some(path),
        )
        .expect("client builds");

        let err = client
            .reauthenticate(true)
            .await
            .expect_err("cannot refresh");
        match err {
            DatabaseError::NotAuthenticated(detail) => {
                assert!(detail.contains("no refresh token"), "got: {detail}");
                let steps = DatabaseError::NotAuthenticated(detail)
                    .next_steps("e")
                    .join(" ");
                assert!(steps.contains("db login"), "got: {steps}");
            }
            other => panic!("expected NotAuthenticated, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_rejected_refresh_is_not_reported_as_a_rejected_retry() {
        // The refresh itself is refused here. Distinct from
        // `a_401_surviving_the_retry_is_not_authenticated`, where the refresh succeeds
        // and the *retry* is refused — the two previously shared a stub that always
        // accepted the refresh, so they were the same test under two names.
        let url = stub_server_with_auth(
            ("401 Unauthorized", r#"{"error":"invalid_grant"}"#),
            "401 Unauthorized",
            r#"{"message":"JWT expired"}"#,
        )
        .await;
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("auth.json");
        save_auth_state(&path, &session(&url, "same-token", "refresh", 3600)).expect("save");

        let client = DbClient::new_with_session(
            &url,
            "anon",
            session(&url, "same-token", "refresh", 3600),
            Some(path.clone()),
        )
        .expect("client");

        let err = client
            .select("institutions", "*", &QueryFilters::default(), Some(1))
            .await
            .expect_err("a refused refresh must surface as an error");
        match err {
            DatabaseError::NotAuthenticated(detail) => {
                assert!(
                    detail.contains("could not be refreshed"),
                    "a refused refresh must not be reported as a refused retry: {detail}"
                );
                assert!(
                    detail.contains("invalid_grant"),
                    "must quote what the provider said: {detail}"
                );
                assert!(
                    !detail.contains("forced refresh"),
                    "that wording belongs to the surviving-401 case, not this one: {detail}"
                );
                assert!(
                    detail.contains(&url),
                    "must name the backend it talked to: {detail}"
                );
            }
            other => panic!("expected NotAuthenticated for a surviving 401, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_non_401_failure_is_still_a_query_error() {
        // Only 401 changes variant; a 400 must stay a QueryError so callers don't
        // suggest logging in for a malformed request.
        let url = stub_server(
            "400 Bad Request",
            r#"{"message":"column \"nope\" does not exist"}"#,
        )
        .await;
        let client = DbClient::new(&url, "anon", "tok".to_string()).expect("client");

        let err = client
            .select("institutions", "nope", &QueryFilters::default(), Some(1))
            .await
            .expect_err("400 is an error");
        match err {
            DatabaseError::QueryError(detail) => {
                assert!(detail.contains("400"), "got: {detail}");
                assert!(detail.contains("does not exist"), "got: {detail}");
            }
            other => panic!("expected QueryError for a 400, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn a_401_surviving_the_retry_is_not_authenticated() {
        // The defect this replaces: a stale-but-clock-valid token produced a bare
        // `PostgREST error (401)` classified as a QueryError, so nothing told the user
        // that `db login` was the fix. Here the stub's auth route lets the forced
        // refresh succeed, so the retry runs — and is refused again.
        let url = stub_server("401 Unauthorized", r#"{"message":"JWT expired"}"#).await;
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("auth.json");
        save_auth_state(&path, &session(&url, "same-token", "refresh", 3600)).expect("save");
        let client = DbClient::new_with_session(
            &url,
            "anon",
            session(&url, "same-token", "refresh", 3600),
            Some(path),
        )
        .expect("client");

        let err = client
            .select("institutions", "*", &QueryFilters::default(), Some(1))
            .await
            .expect_err("a 401 that survives the retry must be an error");
        match err {
            DatabaseError::NotAuthenticated(detail) => {
                assert!(
                    detail.contains("forced refresh"),
                    "must say the refresh was already tried: {detail}"
                );
                assert!(detail.contains("401"), "must report the status: {detail}");
                assert!(
                    detail.contains(&url),
                    "must name the backend it talked to: {detail}"
                );
                let steps = DatabaseError::NotAuthenticated(detail)
                    .next_steps(&url)
                    .join(" ");
                assert!(
                    steps.contains("db login"),
                    "must say what to do next: {steps}"
                );
            }
            other => panic!("expected NotAuthenticated for a surviving 401, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn an_unreachable_backend_at_startup_is_not_reported_as_a_login_problem() {
        // The mis-diagnosis this whole workstream exists to kill, at the one place it
        // mattered most: the MCP server builds its client once via `from_config`, so a
        // backend that is merely down used to be reported as "not signed in" — and
        // therefore "run `db login`" — for the entire process lifetime.
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("auth.json");
        // Expired on purpose: that is what forces `from_config` to attempt a refresh,
        // which is where the transport failure happens.
        save_auth_state(&path, &session(UNREACHABLE, "tok", "refresh", -3600)).expect("save");

        let config = DatabaseConfig {
            enabled: true,
            // Port 1 is not listening, so the connection is refused without a timeout.
            endpoint: "http://127.0.0.1:1".to_string(),
            anon_key: "anon".to_string(),
            auth_file: path.display().to_string(),
            ..DatabaseConfig::default()
        };

        let err = DbClient::from_config(&config)
            .await
            .expect_err("an unreachable backend cannot yield a client");
        match err {
            DatabaseError::ConnectionError(detail) => {
                assert!(
                    detail.contains("127.0.0.1:1"),
                    "must name the backend it could not reach: {detail}"
                );
                let steps = DatabaseError::ConnectionError(detail).next_steps(&config.endpoint);
                let joined = steps.join(" ");
                assert!(
                    joined.contains("not a login problem"),
                    "remediation must not send the user to `db login`: {joined}"
                );
                assert!(
                    !joined.contains("db login"),
                    "an unreachable backend must never be told to log in: {joined}"
                );
            }
            other => {
                panic!("an unreachable backend must classify as ConnectionError, got {other:?}")
            }
        }
    }

    #[tokio::test]
    async fn a_401_that_the_forced_refresh_fixes_succeeds_and_persists_the_rotation() {
        // Every other new test here asserts a failure. This covers the path the retry
        // exists for — 401, forced refresh, retry succeeds — and the on-disk rotation
        // that lets sibling processes reuse the new session. Delete the `save_auth_state`
        // in `force_refresh_from_disk` and only this test notices.
        let url = stub_server_seq(vec![
            ("401 Unauthorized", r#"{"message":"JWT expired"}"#),
            ("200 OK", "[]"),
        ])
        .await;
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("auth.json");
        save_auth_state(&path, &session(&url, "same-token", "refresh", 3600)).expect("save");
        let client = DbClient::new_with_session(
            &url,
            "anon",
            session(&url, "same-token", "refresh", 3600),
            Some(path.clone()),
        )
        .expect("client");

        let rows = client
            .select("institutions", "*", &QueryFilters::default(), Some(1))
            .await
            .expect("the retry after a forced refresh must succeed");
        assert!(rows.is_array(), "got {rows:?}");

        let on_disk = load_auth_state(&path).expect("auth file still present");
        assert_eq!(
            on_disk.access_token, "refreshed-token",
            "the rotated session must be persisted so sibling processes see it"
        );
    }

    #[test]
    fn a_trailing_slash_on_the_endpoint_does_not_double_up_in_urls() {
        // `auth` trimmed the slash and the SDK trimmed it, but the PostgREST builders did
        // not, so `https://host/` produced `https://host//rest/v1/institutions`.
        let client = DbClient::new("https://host.example.com/", "anon", "jwt".to_string())
            .expect("a trailing slash must be accepted");
        let url = build_select_url(
            &client.endpoint,
            "institutions",
            "unitid",
            &QueryFilters::default(),
            None,
        );
        assert!(
            url.starts_with("https://host.example.com/rest/v1/institutions"),
            "got: {url}"
        );
        assert!(!url.contains("//rest/v1"), "doubled slash in: {url}");
    }

    #[test]
    fn several_trailing_slashes_are_all_stripped() {
        let client = DbClient::new("https://host.example.com///", "anon", "jwt".to_string())
            .expect("client");
        assert_eq!(client.endpoint, "https://host.example.com");
    }

    // ---- deployment probes used by `db doctor` ------------------------------

    /// Stub that answers non-auth reads with `status_line`, `body` and an optional
    /// `Content-Range` — the header `count_rows` reads, which the other stubs omit.
    async fn stub_server_counting(
        status_line: &'static str,
        body: &'static str,
        content_range: Option<&'static str>,
    ) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral port");
        let url = format!("http://{}", listener.local_addr().expect("local addr"));
        tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    return;
                };
                let mut buf = [0u8; 8192];
                let n = tokio::io::AsyncReadExt::read(&mut stream, &mut buf)
                    .await
                    .unwrap_or(0);
                let is_auth = String::from_utf8_lossy(&buf[..n]).contains("/auth/v1/token");
                let (line, payload) = if is_auth {
                    ("200 OK", REFRESHED)
                } else {
                    (status_line, body)
                };
                let range = if is_auth {
                    String::new()
                } else {
                    content_range.map_or_else(String::new, |r| format!("Content-Range: {r}\r\n"))
                };
                let response = format!(
                    "HTTP/1.1 {line}\r\nContent-Type: application/json\r\n{range}Content-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                    payload.len()
                );
                let _ = tokio::io::AsyncWriteExt::write_all(&mut stream, response.as_bytes()).await;
            }
        });
        url
    }

    #[tokio::test]
    async fn table_exists_distinguishes_a_missing_relation_from_other_failures() {
        // An absent table is the signal that the schema was never applied here; every
        // other failure says nothing about the schema and must not be reported as if it
        // did.
        let missing = stub_server_counting(
            "404 Not Found",
            r#"{"code":"42P01","message":"relation \"public.award_levels\" does not exist"}"#,
            None,
        )
        .await;
        let client = DbClient::new(&missing, "anon", "jwt".to_string()).expect("client");
        assert!(
            !client
                .table_exists("award_levels")
                .await
                .expect("classified"),
            "an undefined relation must report absence, not an error"
        );

        let present = stub_server_counting("200 OK", "[]", None).await;
        let client = DbClient::new(&present, "anon", "jwt".to_string()).expect("client");
        assert!(client
            .table_exists("award_levels")
            .await
            .expect("classified"));

        // A permission error is not evidence about existence.
        let forbidden = stub_server_counting(
            "403 Forbidden",
            r#"{"code":"42501","message":"permission denied"}"#,
            None,
        )
        .await;
        let client = DbClient::new(&forbidden, "anon", "jwt".to_string()).expect("client");
        assert!(
            client.table_exists("award_levels").await.is_err(),
            "a permission failure must propagate, not be read as 'table missing'"
        );
    }

    #[tokio::test]
    async fn count_rows_reads_the_total_from_content_range() {
        // Counting must not transfer the rows: `completions` has over a million.
        let url = stub_server_counting("206 Partial Content", "[]", Some("0-0/2173")).await;
        let client = DbClient::new(&url, "anon", "jwt".to_string()).expect("client");
        assert_eq!(client.count_rows("cip_codes").await.expect("count"), 2173);
    }

    #[tokio::test]
    async fn count_rows_handles_an_empty_table_and_a_missing_header() {
        // PostgREST answers `*/0` for an empty table.
        let empty = stub_server_counting("200 OK", "[]", Some("*/0")).await;
        let client = DbClient::new(&empty, "anon", "jwt".to_string()).expect("client");
        assert_eq!(client.count_rows("cip_codes").await.expect("count"), 0);

        let headerless = stub_server_counting("200 OK", "[]", None).await;
        let client = DbClient::new(&headerless, "anon", "jwt".to_string()).expect("client");
        match client.count_rows("cip_codes").await {
            Err(DatabaseError::ParseError(detail)) => {
                assert!(
                    detail.contains("Content-Range"),
                    "must name the header it needed: {detail}"
                );
                assert!(
                    detail.contains("cip_codes"),
                    "must name the table: {detail}"
                );
            }
            other => panic!("expected a ParseError naming the header, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn anon_read_sends_no_user_jwt() {
        // The point of this probe is what RLS does *without* a session, so the request
        // must not carry one.
        let url = stub_server_counting("200 OK", "[]", None).await;
        let client = DbClient::new(&url, "anon", "should-not-be-sent".to_string()).expect("client");
        assert_eq!(
            client.anon_read("cip_codes").await.expect("answer").status,
            200
        );
    }

    #[tokio::test]
    async fn anon_read_reports_a_rejection_rather_than_erroring() {
        // A 401 here is a finding, not a failure to probe — doctor needs the number.
        let url =
            stub_server_counting("401 Unauthorized", r#"{"message":"JWT required"}"#, None).await;
        let client = DbClient::new(&url, "anon", "jwt".to_string()).expect("client");
        assert_eq!(
            client.anon_read("cip_codes").await.expect("answer").status,
            401
        );
    }

    #[tokio::test]
    async fn rows_returned_counts_what_the_backend_actually_sent() {
        // Not what was asked for: a capped backend answers 200 with fewer rows and no
        // indication, so the count of the returned array is the only signal there is.
        let url = stub_server("200 OK", "[{\"c\":1},{\"c\":2},{\"c\":3}]").await;
        let client = DbClient::new(&url, "anon", "jwt".to_string()).expect("client");
        assert_eq!(
            client
                .rows_returned("cip_codes", "cip_code", 5000)
                .await
                .expect("probe"),
            3
        );
    }

    #[tokio::test]
    async fn rows_returned_rejects_a_body_that_is_not_an_array() {
        // A gateway that answers a select with an object would otherwise be counted as
        // zero rows, which reads as "the cap is zero" rather than "this is not PostgREST".
        let url = stub_server("200 OK", "{\"message\":\"not an array\"}").await;
        let client = DbClient::new(&url, "anon", "jwt".to_string()).expect("client");
        match client.rows_returned("cip_codes", "cip_code", 5000).await {
            Err(DatabaseError::ParseError(detail)) => assert!(
                detail.contains("cip_codes"),
                "must name the table probed: {detail}"
            ),
            other => panic!("expected a ParseError, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn rows_returned_asks_for_the_limit_it_was_given() {
        // The limit has to reach PostgREST or the probe cannot detect a cap at all.
        let (url, seen) = stub_server_recording("200 OK", "[]").await;
        let client = DbClient::new(&url, "anon", "jwt".to_string()).expect("client");
        let _ = client.rows_returned("completions", "unitid", 5000).await;
        let request = seen.lock().expect("recorded request").clone();
        assert!(request.contains("limit=5000"), "{request}");
        assert!(
            request.contains("select=unitid"),
            "must select one narrow column, not everything: {request}"
        );
    }

    /// `db prune` read the runs without this, so with more of them than the backend's row limit
    /// it said how many it had read and kept some it was asked to drop.
    #[tokio::test]
    async fn reading_every_row_fails_when_the_backend_sends_fewer() {
        use crate::core::database::test_backend::{routed, COUNT};
        let rows = r#"[{"run_key": "a"}, {"run_key": "b"}]"#.to_string();
        let read = |count: &str| {
            let routes = vec![(COUNT, count.to_string()), ("analysis_runs", rows.clone())];
            async move {
                let backend = routed(routes).await;
                let filters = QueryFilters::new();
                let read = backend
                    .client
                    .select_all("analysis_runs", "run_key", &filters);
                read.await
            }
        };
        assert_eq!(read("2").await.unwrap().as_array().map(Vec::len), Some(2));
        // One written between the count and the read is not a row that was cut.
        assert!(read("1").await.is_ok());
        let error = read("7800").await.unwrap_err();
        assert!(matches!(error, DatabaseError::Truncated(_)), "{error}");
        assert!(error.to_string().contains("2 of the 7800 analysis_runs"));
        let steps = error.next_steps("https://db.example.org").join(" ");
        assert!(steps.contains("PGRST_DB_MAX_ROWS"), "{steps}");
    }

    /// Canned-response server that records the request line it received.
    async fn stub_server_recording(
        status_line: &'static str,
        body: &'static str,
    ) -> (String, std::sync::Arc<std::sync::Mutex<String>>) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind ephemeral port");
        let url = format!("http://{}", listener.local_addr().expect("local addr"));
        let seen = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let recorder = std::sync::Arc::clone(&seen);
        tokio::spawn(async move {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let mut buf = [0u8; 8192];
            let n = tokio::io::AsyncReadExt::read(&mut stream, &mut buf)
                .await
                .unwrap_or(0);
            *recorder.lock().expect("record request") =
                String::from_utf8_lossy(&buf[..n]).to_string();
            let response = format!(
                "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = tokio::io::AsyncWriteExt::write_all(&mut stream, response.as_bytes()).await;
        });
        (url, seen)
    }
}
