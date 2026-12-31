//! Database error types

use std::fmt;

/// Errors that can occur during database operations
#[derive(Debug)]
pub enum DatabaseError {
    /// Database is not configured (missing `endpoint` or `anon_key`)
    NotConfigured,
    /// Database is disabled in configuration
    Disabled,
    /// No valid user session — both reads and writes require a logged-in
    /// user (`nuanalytics db login`). Carries an explanatory detail (e.g.
    /// "auth file missing", "refresh token rejected") for diagnostics.
    NotAuthenticated(String),
    /// Failed to connect to the database
    ConnectionError(String),
    /// Query execution failed
    QueryError(String),
    /// The backend sent fewer rows than there are
    Truncated(String),
    /// Failed to parse response data
    ParseError(String),
    /// Ingest operation failed
    IngestError(String),
}

impl fmt::Display for DatabaseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotConfigured => write!(
                f,
                "Database not configured. Set `endpoint` and `anon_key` in [database] config."
            ),
            Self::Disabled => write!(
                f,
                "Database is disabled. Set `enabled = true` in [database] config."
            ),
            Self::NotAuthenticated(detail) => write!(f, "Not signed in ({detail})."),
            Self::ConnectionError(msg) => write!(f, "Database connection error: {msg}"),
            Self::QueryError(msg) => write!(f, "Database query error: {msg}"),
            Self::Truncated(msg) => write!(f, "The answer was cut short: {msg}"),
            Self::ParseError(msg) => write!(f, "Data parse error: {msg}"),
            Self::IngestError(msg) => write!(f, "Data ingest error: {msg}"),
        }
    }
}

impl DatabaseError {
    /// What the user should do next, one line per step.
    ///
    /// Branches on the variant because the fixes are different and not interchangeable:
    /// a not-configured install has no backend to log in to, and an unreachable backend
    /// is not a login problem. `endpoint` is named so the message says *which* backend it
    /// is talking about — with cloud and self-hosted both supported, that is the first
    /// question in any support exchange.
    ///
    /// Shared by every command and the MCP server so that they cannot drift.
    #[must_use]
    pub fn next_steps(&self, endpoint: &str) -> Vec<String> {
        let backend = crate::core::config::endpoint_label(endpoint);
        match self {
            Self::NotConfigured => vec![
                "no backend is configured. Set one:".to_string(),
                "  nuanalytics config set database.endpoint <url>".to_string(),
                "  nuanalytics config set database.anon_key <key>".to_string(),
                "`config set` writes to the home config; a project-local nuanalytics.toml takes precedence over it."
                    .to_string(),
            ],
            Self::Disabled => vec![
                "the database is disabled in configuration. Enable it:".to_string(),
                "  nuanalytics config set database.enabled true".to_string(),
                "A project-local nuanalytics.toml takes precedence over it.".to_string(),
            ],
            // The detail is not echoed: callers print the error itself before these
            // steps, so repeating it made one failure state the same path twice.
            Self::NotAuthenticated(_) => vec![
                "no valid session.".to_string(),
                format!("  nuanalytics db login      # authenticates against {backend}"),
            ],
            Self::ConnectionError(_) => vec![
                format!("could not reach {backend}."),
                "Check the endpoint is correct and the backend is running; this is not a login problem."
                    .to_string(),
            ],
            Self::QueryError(_) => vec![format!(
                "{backend} answered, but the request failed. The message above is the backend's own."
            )],
            Self::Truncated(_) => vec![format!(
                "{backend} limits the rows of an answer (PGRST_DB_MAX_ROWS). Raise the limit above \
                 that number and run the command again."
            )],
            // Not folded in with QueryError: a parse failure is *this client's* error, and
            // for a serialisation failure the backend was never contacted at all. Saying
            // "the backend answered" would assert something that did not happen.
            Self::ParseError(_) => vec![format!(
                "the payload could not be parsed. The message above is this client's parse \
                 error, not {backend}'s."
            )],
            Self::IngestError(_) => {
                vec!["the write failed; the message above is the backend's own.".to_string()]
            }
        }
    }

    /// Short machine-readable tag for the failure class, for JSON consumers.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::NotConfigured => "not_configured",
            Self::Disabled => "disabled",
            Self::NotAuthenticated(_) => "not_authenticated",
            Self::ConnectionError(_) => "unreachable",
            Self::QueryError(_) => "query_failed",
            Self::Truncated(_) => "truncated",
            Self::ParseError(_) => "parse_failed",
            Self::IngestError(_) => "ingest_failed",
        }
    }

    /// This error as a failure payload naming the operation that failed.
    ///
    /// `{"error": "<op>: <error>", "kind": "<kind>", "next_steps": […]}`: the CLI prints it,
    /// and the MCP envelope takes `kind` as the code, so a client can tell an unreachable
    /// backend from a refused query without reading the text.
    #[must_use]
    pub fn to_json(&self, op: &str, endpoint: &str) -> String {
        serde_json::json!({
            "error": format!("{op}: {self}"),
            "kind": self.kind(),
            "next_steps": self.next_steps(endpoint),
        })
        .to_string()
    }
}

impl std::error::Error for DatabaseError {}

/// The error object `PostgREST` returns for a request the database refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackendError {
    /// Postgres SQLSTATE (`42P01`) or `PostgREST` code (`PGRST202`); see [`super::codes`].
    pub code: String,
    /// The backend's message, or the whole failure text when it sent none.
    pub message: String,
    /// `details`, when given.
    pub detail: Option<String>,
    /// `hint`, when given.
    pub hint: Option<String>,
}

impl DatabaseError {
    /// The backend's own error object, when this failure carries one.
    ///
    /// `DbClient` reports a refused request as `QueryError("PostgREST error (status):
    /// {body}")`, and the body is `{code, message, details, hint}`. Only a body with a
    /// `code` counts: a proxy in front of `PostgREST` can answer with JSON of its own
    /// (`{"message": "..."}`), and reading that as "the database refused the query" would
    /// assert something that did not happen.
    #[must_use]
    pub fn backend_error(&self) -> Option<BackendError> {
        let Self::QueryError(text) = self else {
            return None;
        };
        let body: serde_json::Value = serde_json::from_str(&text[text.find('{')?..]).ok()?;
        let field = |name: &str| {
            body.get(name)
                .and_then(serde_json::Value::as_str)
                .map(str::to_string)
        };
        Some(BackendError {
            code: field("code")?,
            message: field("message").unwrap_or_else(|| text.clone()),
            detail: field("details"),
            hint: field("hint"),
        })
    }
}

/// Convenience alias for database results
pub type DatabaseResult<T> = Result<T, DatabaseError>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_display_not_configured() {
        let msg = DatabaseError::NotConfigured.to_string();
        assert!(msg.contains("endpoint"));
    }

    #[test]
    fn test_display_disabled() {
        let msg = DatabaseError::Disabled.to_string();
        assert!(msg.contains("enabled"));
    }

    #[test]
    fn test_display_connection_error_includes_detail() {
        let msg = DatabaseError::ConnectionError("timeout".to_string()).to_string();
        assert!(msg.contains("timeout"));
    }

    #[test]
    fn test_display_query_error_includes_detail() {
        let msg = DatabaseError::QueryError("42501".to_string()).to_string();
        assert!(msg.contains("42501"));
    }

    #[test]
    fn test_display_ingest_error_includes_detail() {
        let msg = DatabaseError::IngestError("No CSV".to_string()).to_string();
        assert!(msg.contains("No CSV"));
    }

    #[test]
    fn test_display_not_authenticated_states_the_fact_without_the_remedy() {
        // Display carries what happened; `next_steps` carries what to do. It used to do
        // both, so a single failure printed `db login` up to three times.
        let msg = DatabaseError::NotAuthenticated("auth file missing".to_string()).to_string();
        assert!(msg.contains("Not signed in"));
        assert!(msg.contains("auth file missing"));
        assert!(
            !msg.contains("db login"),
            "the remedy belongs to next_steps: {msg}"
        );
    }

    /// Compile-time fence for the table below. Adding a `DatabaseError` variant fails to
    /// build here, which is the prompt to add it to `cases`. The array length cannot do
    /// that job: it sat at 7 while an eighth variant shipped unasserted.
    #[allow(dead_code)]
    fn every_variant_is_listed(e: &DatabaseError) {
        match e {
            DatabaseError::NotConfigured
            | DatabaseError::Disabled
            | DatabaseError::NotAuthenticated(_)
            | DatabaseError::ConnectionError(_)
            | DatabaseError::QueryError(_)
            | DatabaseError::Truncated(_)
            | DatabaseError::ParseError(_)
            | DatabaseError::IngestError(_) => {}
        }
    }

    #[test]
    fn next_steps_and_kind_cover_every_variant() {
        // `next_steps` is the single source of remediation for both the CLI and the MCP
        // server, so every variant's wording is user-facing. Four were previously
        // asserted nowhere.
        let cases: [(DatabaseError, &str, &str); 8] = [
            (
                DatabaseError::NotConfigured,
                "not_configured",
                "config set database.endpoint",
            ),
            (
                DatabaseError::Disabled,
                "disabled",
                "config set database.enabled true",
            ),
            (
                DatabaseError::NotAuthenticated("auth file missing".to_string()),
                "not_authenticated",
                "db login",
            ),
            (
                DatabaseError::ConnectionError("refused".to_string()),
                "unreachable",
                "not a login problem",
            ),
            (
                DatabaseError::QueryError("42501".to_string()),
                "query_failed",
                "answered, but the request failed",
            ),
            (
                DatabaseError::Truncated("read 5 of 7".to_string()),
                "truncated",
                "PGRST_DB_MAX_ROWS",
            ),
            (
                DatabaseError::ParseError("eof".to_string()),
                "parse_failed",
                "could not be parsed",
            ),
            (
                DatabaseError::IngestError("no csv".to_string()),
                "ingest_failed",
                "the write failed",
            ),
        ];
        for (error, kind, needle) in cases {
            assert_eq!(error.kind(), kind, "kind for {error:?}");
            let steps = error.next_steps("https://db.example.com").join("\n");
            assert!(steps.contains(needle), "{kind} steps: {steps}");
        }
    }

    #[test]
    fn next_steps_names_the_backend_or_says_none_is_configured() {
        for error in [
            DatabaseError::NotAuthenticated("x".to_string()),
            DatabaseError::ConnectionError("x".to_string()),
            DatabaseError::QueryError("x".to_string()),
            DatabaseError::ParseError("x".to_string()),
        ] {
            let named = error.next_steps("https://db.example.com").join(" ");
            assert!(
                named.contains("https://db.example.com"),
                "{error:?} must name the backend: {named}"
            );
            let blank = error.next_steps("").join(" ");
            assert!(
                blank.contains("(no endpoint configured)"),
                "{error:?} must state a blank endpoint rather than leave a gap: {blank}"
            );
        }
    }

    #[test]
    fn an_install_with_no_backend_is_never_told_to_log_in() {
        // There is nothing to log in to; this was the original reported defect.
        for error in [DatabaseError::NotConfigured, DatabaseError::Disabled] {
            let steps = error.next_steps("").join(" ");
            assert!(!steps.contains("db login"), "{error:?}: {steps}");
        }
    }

    #[test]
    fn a_parse_failure_is_not_attributed_to_the_backend() {
        // The payload is this client's serde error, and for a serialisation failure the
        // backend was never contacted — claiming "the backend answered" would assert
        // something that did not happen.
        let steps = DatabaseError::ParseError("expected value".to_string())
            .next_steps("https://db.example.com")
            .join(" ");
        assert!(
            steps.contains("this client's parse error"),
            "must attribute the error to the client: {steps}"
        );
        assert!(
            !steps.contains("answered, but the request failed"),
            "must not claim the backend answered: {steps}"
        );
    }

    #[test]
    fn remediation_is_stated_once_per_failure() {
        // Display says what happened; next_steps says what to do. `db login` used to
        // appear in the detail, in Display, and in next_steps — three times for one
        // failure.
        let error = DatabaseError::NotAuthenticated("auth file disappeared at /x".to_string());
        let shown = error.to_string();
        assert!(
            !shown.contains("db login"),
            "Display must state the fact only, not the remedy: {shown}"
        );
        let steps = error.next_steps("https://db.example.com").join("\n");
        assert_eq!(
            steps.matches("db login").count(),
            1,
            "the remedy must appear exactly once: {steps}"
        );
        assert!(
            !steps.contains("/x"),
            "next_steps must not echo the detail the caller already printed: {steps}"
        );
    }
}
