//! `db login`, `db logout` and `db whoami`: OAuth with PKCE, and the password grant.

use super::{fail, runtime_or_exit, with_next_steps};
use nu_analytics::config::Config;
use nu_analytics::database::{
    auth_file_path, clear_auth_state, load_auth_state, save_auth_state, sign_in_with_password,
    AuthState, DatabaseError, SignInError,
};
use std::fmt::Write as _;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const OAUTH_TIMEOUT_SECS: u64 = 120;

/// OAuth provider used when neither `--provider` nor `--email` is given.
const DEFAULT_OAUTH_PROVIDER: &str = "github";

/// Validate database config, build an async runtime, and run the requested login flow.
///
/// `provider` and `email` are mutually exclusive at the arg parser, so at most one is
/// `Some`; `email` selects the password grant and anything else selects OAuth.
pub(super) fn run_login(config: &Config, provider: Option<&str>, email: Option<&str>) {
    if config.database.endpoint.is_empty() || config.database.anon_key.is_empty() {
        fail(&with_next_steps(
            &DatabaseError::NotConfigured,
            &config.database.endpoint,
        ));
    }

    if sends_in_the_clear(&config.database.endpoint) {
        eprintln!(
            "⚠ {} is not https: anyone on the network between here and there can read the \
             password and the session.",
            config.database.endpoint
        );
    }

    let rt = runtime_or_exit();

    let outcome = email.map_or_else(
        || {
            rt.block_on(do_oauth_login(
                config,
                provider.unwrap_or(DEFAULT_OAUTH_PROVIDER),
            ))
        },
        |address| rt.block_on(do_password_login(config, address)),
    );

    // Exits non-zero like every other `db` subcommand. Login is the first step of setting
    // a deployment up, so a script that chains `db login && db import` must not carry on
    // against a backend it never signed in to.
    if let Err(e) = outcome {
        fail(&format!("Login failed: {e}"));
    }
}

/// Whether requests to `endpoint` cross a network unencrypted: plain `http` to anything but
/// this machine.
fn sends_in_the_clear(endpoint: &str) -> bool {
    let Some(rest) = endpoint.strip_prefix("http://") else {
        return false;
    };
    let host = rest.split('/').next().unwrap_or_default();
    let host = if host.starts_with('[') {
        host.split_inclusive(']').next().unwrap_or_default()
    } else {
        host.split(':').next().unwrap_or_default()
    };
    !(host == "localhost" || host == "[::1]" || host.starts_with("127."))
}

/// Sign in with an email address and a password read from the terminal.
///
/// The password is prompted for rather than accepted as an argument: an argument would
/// persist in shell history and be visible in `ps` output for the life of the process.
async fn do_password_login(config: &Config, email: &str) -> Result<(), String> {
    println!("Signing in to {} as {email}", config.database.endpoint);
    let password = prompt_password()?;
    if password.is_empty() {
        return Err("no password entered".to_string());
    }

    let state = sign_in_with_password(
        &config.database.endpoint,
        &config.database.anon_key,
        email,
        &password,
    )
    .await
    .map_err(|e| describe_sign_in_error(&e, &config.database.endpoint))?;

    persist_session(config, &state)
}

/// Read a password from the terminal without echoing it.
///
/// # Errors
/// Fails when there is no terminal to prompt on, which is what happens in a pipeline or
/// CI job — the message says so rather than reporting it as a credential problem.
fn prompt_password() -> Result<String, String> {
    rpassword::prompt_password("Password: ").map_err(|e| {
        let mut msg = format!("cannot read a password from this terminal ({e}).");
        msg.push_str(" `--email` needs an interactive terminal; use OAuth for unattended sign-in.");
        msg
    })
}

/// Render a [`SignInError`] with the backend named and a next step that fits the variant.
///
/// Rejections quote `GoTrue`'s own message and add no cause of our own: "Invalid login
/// credentials" and "Email not confirmed" want different things from the user, and only
/// the backend knows which applies.
fn describe_sign_in_error(error: &SignInError, endpoint: &str) -> String {
    match error {
        SignInError::Transport(msg) => {
            format!("{endpoint} could not be reached: {msg}")
        }
        SignInError::Rejected { status, detail } => {
            let mut msg = format!("{endpoint} refused the sign-in: {detail} (HTTP {status})");
            msg.push_str(
                "\n  The account must already exist on the backend — `--email` never creates one.",
            );
            msg.push_str(
                "\n  If the address and password are right, check that email/password sign-in",
            );
            msg.push_str("\n  is enabled on the stack (GoTrue `GOTRUE_EXTERNAL_EMAIL_ENABLED`).");
            msg
        }
        SignInError::Malformed(msg) => format!(
            "{endpoint} answered the sign-in with something this client could not read: {msg}"
        ),
    }
}

/// Write a freshly obtained session to the configured auth file and report where it went.
fn persist_session(config: &Config, state: &AuthState) -> Result<(), String> {
    let auth_path = auth_file_path(&config.database);
    save_auth_state(&auth_path, state)?;

    let email = state.user_email.as_deref().unwrap_or("(no email)");
    println!("✓ Signed in as {email}");
    println!("  Session saved to {}", auth_path.display());
    Ok(())
}

/// Carry out the full OAuth 2.0 PKCE flow:
///
/// 1. Generate a PKCE verifier/challenge pair.
/// 2. Bind a local callback server on a random port.
/// 3. Build the Supabase OAuth URL and open the user's browser.
/// 4. Wait up to 2 minutes for the browser to redirect back with a code.
/// 5. Exchange the code + verifier for a session.
/// 6. Save the session to disk.
async fn do_oauth_login(config: &Config, provider: &str) -> Result<(), String> {
    use supabase_client_sdk::supabase_client_auth::AuthClient;

    // In WSL2, ports bound to 127.0.0.1 are NOT forwarded to the Windows host —
    // only ports on 0.0.0.0 are. We therefore bind to 0.0.0.0 under WSL so the
    // Windows browser can reach the listener via localhost port forwarding.
    // The redirect URL still uses 127.0.0.1 (what the browser connects to).
    let bind_addr = if detect_wsl() {
        "0.0.0.0:0"
    } else {
        "127.0.0.1:0"
    };
    let listener = tokio::net::TcpListener::bind(bind_addr)
        .await
        .map_err(|e| format!("Cannot bind callback port: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("Cannot get local addr: {e}"))?
        .port();
    let callback_url = format!("http://127.0.0.1:{port}/callback");

    let pkce = AuthClient::generate_pkce_pair();
    let verifier = pkce.verifier.as_str().to_string();

    let oauth_provider = parse_provider(provider);
    let auth_client = AuthClient::new(&config.database.endpoint, &config.database.anon_key)
        .map_err(|e| format!("Cannot create auth client: {e}"))?;

    // get_oauth_sign_in_url gives us the base URL; we append PKCE params manually
    let base_url = auth_client
        .get_oauth_sign_in_url(oauth_provider, Some(&callback_url), None)
        .map_err(|e| format!("Cannot build OAuth URL: {e}"))?;

    let auth_url = format!(
        "{}&code_challenge={}&code_challenge_method=S256",
        base_url,
        pkce.challenge.as_str()
    );

    println!("Opening browser to authenticate with {provider}...");
    if let Err(e) = open_browser(&auth_url) {
        eprintln!("  Could not open browser automatically: {e}");
    }
    println!("If the browser did not open, visit:");
    println!("  {auth_url}");
    println!("Waiting for OAuth callback ({OAUTH_TIMEOUT_SECS}s timeout)...");

    let code = tokio::time::timeout(
        tokio::time::Duration::from_secs(OAUTH_TIMEOUT_SECS),
        accept_oauth_callback(listener, &config.database.endpoint),
    )
    .await
    .map_err(|_| format!("Timed out waiting for browser callback ({OAUTH_TIMEOUT_SECS}s)"))??;

    let session = auth_client
        .exchange_code_for_session(&code, Some(&verifier))
        .await
        .map_err(|e| format!("Token exchange failed: {e}"))?;

    let expires_at = session
        .expires_at
        .unwrap_or_else(|| chrono::Utc::now().timestamp() + session.expires_in);

    let state = AuthState {
        endpoint: nu_analytics::config::normalize_endpoint(&config.database.endpoint).to_string(),
        access_token: session.access_token,
        refresh_token: session.refresh_token,
        expires_at,
        user_email: session.user.email,
    };

    persist_session(config, &state)
}

/// Parse a provider name string into the SDK's `OAuthProvider` enum.
///
/// Unknown names become `OAuthProvider::Custom`, so this never fails.
fn parse_provider(name: &str) -> supabase_client_sdk::supabase_client_auth::OAuthProvider {
    use supabase_client_sdk::supabase_client_auth::OAuthProvider;
    match name.to_lowercase().as_str() {
        "github" => OAuthProvider::GitHub,
        "google" => OAuthProvider::Google,
        "gitlab" => OAuthProvider::GitLab,
        "discord" => OAuthProvider::Discord,
        "azure" => OAuthProvider::Azure,
        "bitbucket" => OAuthProvider::Bitbucket,
        "linkedin" => OAuthProvider::LinkedIn,
        "twitter" => OAuthProvider::Twitter,
        other => OAuthProvider::Custom(other.to_string()),
    }
}

/// Returns `true` when running inside a WSL (Windows Subsystem for Linux) environment.
///
/// Checks for environment variables set by the WSL kernel. Used to decide whether to
/// open the Windows browser and bind on all interfaces for port forwarding.
fn detect_wsl() -> bool {
    std::env::var_os("WSL_DISTRO_NAME").is_some() || std::env::var_os("WSL_INTEROP").is_some()
}

/// Escape a URL for embedding inside a `PowerShell` single-quoted string literal.
///
/// In `PowerShell`, single-quoted strings are verbatim except that a literal `'`
/// must be written as `''`. This prevents `&` in OAuth URLs from being
/// interpreted as the `PowerShell` call operator.
fn ps_single_quote_escape(url: &str) -> String {
    url.replace('\'', "''")
}

/// Open a URL in the system default browser.
///
/// On WSL and native Windows, uses `powershell.exe Start-Process` rather than
/// `cmd.exe /C start`: `PowerShell` single-quoted strings keep `&` in OAuth URLs
/// from being treated as a command separator. On plain Linux, stderr from
/// `xdg-open` is suppressed to avoid D-Bus noise on headless systems.
fn open_browser(url: &str) -> Result<(), String> {
    // `PowerShell`'s single-quoted strings are verbatim, so '&' in OAuth URLs is
    // never interpreted as the call operator or a cmd.exe command separator.
    let ps_open = || {
        let ps_cmd = format!("Start-Process -FilePath '{}'", ps_single_quote_escape(url));
        std::process::Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &ps_cmd])
            .stderr(std::process::Stdio::null())
            .spawn()
    };

    let result = if detect_wsl() {
        ps_open()
    } else if cfg!(target_os = "macos") {
        std::process::Command::new("open").arg(url).spawn()
    } else if cfg!(target_os = "windows") {
        ps_open()
    } else {
        // Plain Linux — suppress D-Bus noise that xdg-open prints on headless systems
        std::process::Command::new("xdg-open")
            .arg(url)
            .stderr(std::process::Stdio::null())
            .spawn()
    };
    result.map(|_| ()).map_err(|e| e.to_string())
}

/// Accept one HTTP request on the listener, extract the OAuth `code` parameter,
/// and return a response page to the browser.
async fn accept_oauth_callback(
    listener: tokio::net::TcpListener,
    endpoint: &str,
) -> Result<String, String> {
    let (mut stream, _) = listener
        .accept()
        .await
        .map_err(|e| format!("Callback accept failed: {e}"))?;

    let mut buf = [0u8; 4096];
    let n = stream
        .read(&mut buf)
        .await
        .map_err(|e| format!("Callback read failed: {e}"))?;
    let request = std::str::from_utf8(&buf[..n])
        .unwrap_or("")
        .lines()
        .next()
        .unwrap_or("");

    // Request line: "GET /callback?code=XXX&... HTTP/1.1"
    let code = extract_query_param(request, "code");
    let failure = CallbackFailure::from_request_line(request);

    let (status, body) = if code.is_some() {
        ("200 OK", CALLBACK_SUCCESS_HTML.to_string())
    } else {
        ("400 Bad Request", failure.error_page(endpoint))
    };

    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(response.as_bytes()).await.ok();

    code.ok_or_else(|| failure.terminal_message(endpoint))
}

/// What the auth provider reported on a failed OAuth callback.
///
/// `GoTrue` puts the actionable text in `error_description`; `error` on its own is a coarse
/// class such as `server_error`. Discarding the description used to collapse every
/// failure into one invented cause, which sent two people to audit provider settings for
/// what was actually a malformed `auth.users` row.
#[derive(Debug, Default)]
struct CallbackFailure {
    /// OAuth error class, e.g. `server_error`, `access_denied`.
    error: Option<String>,
    /// Provider's human-readable explanation — the part worth reading.
    description: Option<String>,
    /// Provider-specific code, when sent.
    code: Option<String>,
}

impl CallbackFailure {
    fn from_request_line(request_line: &str) -> Self {
        Self {
            error: extract_query_param(request_line, "error"),
            description: extract_query_param(request_line, "error_description"),
            code: extract_query_param(request_line, "error_code"),
        }
    }

    /// The provider's own words, most specific part first. `None` when it said nothing.
    fn provider_text(&self) -> Option<String> {
        let mut parts: Vec<&str> = Vec::new();
        if let Some(ref d) = self.description {
            parts.push(d);
        }
        if let Some(ref e) = self.error {
            if Some(e) != self.description.as_ref() {
                parts.push(e);
            }
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(" — "))
        }
    }

    /// Terminal message: which backend, what failed, what to do. Asserts no cause.
    fn terminal_message(&self, endpoint: &str) -> String {
        let backend = nu_analytics::config::endpoint_label(endpoint);
        let mut out = String::from("OAuth callback returned no authorization code.\n");
        let _ = writeln!(out, "  backend: {backend}");
        // The closing advice differs by branch: calling "nothing was sent" the provider's
        // own message would itself be false, and with an error_code present the line
        // immediately above is the code, not the provider text.
        let provider_text = self.provider_text();
        if let Some(ref text) = provider_text {
            let _ = writeln!(out, "  provider reported: {text}");
        } else {
            out.push_str("  provider reported: nothing — no error or error_description was sent\n");
        }
        if let Some(ref code) = self.code {
            let _ = writeln!(out, "  error_code: {code}");
        }
        if provider_text.is_some() {
            out.push_str(
                "The `provider reported` line is the provider's own message. Read it before \
                 changing provider settings; re-run `nuanalytics db login` to retry.",
            );
        } else {
            out.push_str(
                "The callback carried no error detail. Re-run `nuanalytics db login`; if it \
                 fails again, read the full redirect URL from the browser's address bar.",
            );
        }
        out
    }

    /// Browser page carrying the same detail, so it survives closing the tab.
    fn error_page(&self, endpoint: &str) -> String {
        use nu_analytics::core::report::visualization::escape_html;

        let detail = self.provider_text().map_or_else(
            || "The provider sent no error description.".to_string(),
            |text| format!("Provider reported: {}", escape_html(&text)),
        );
        let code = self.code.as_ref().map_or_else(String::new, |c| {
            format!("<p class=\"meta\">error_code: {}</p>", escape_html(c))
        });
        let backend = escape_html(nu_analytics::config::endpoint_label(endpoint));
        format!(
            r#"<!DOCTYPE html>
<html><head><title>NuAnalytics — Sign In Failed</title>
<style>body{{font-family:sans-serif;display:flex;justify-content:center;align-items:center;height:100vh;margin:0;background:#fff5f5}}
.box{{text-align:left;max-width:40rem;padding:2rem;background:#fff;border-radius:8px;box-shadow:0 2px 12px rgba(0,0,0,.1)}}
h1{{color:#c53030}}p{{color:#555}}
.detail{{background:#f7f7f7;padding:.75rem;border-radius:4px;font-family:monospace;white-space:pre-wrap;word-break:break-word}}
.meta{{color:#777;font-size:.9em}}</style></head>
<body><div class="box"><h1>✗ Sign in failed</h1>
<p class="meta">backend: {backend}</p>
<p class="detail">{detail}</p>
{code}
<p>This is the provider's own message. Return to the terminal, which shows the same
detail, and re-run <code>nuanalytics db login</code> to retry.</p></div></body></html>"#
        )
    }
}

/// Extract the first value of a named query parameter from an HTTP request line.
///
/// Handles `+` and `%XX` decoding via `form_urlencoded` — the same parser
/// browsers use for `application/x-www-form-urlencoded` request bodies.
fn extract_query_param(request_line: &str, name: &str) -> Option<String> {
    // Slice out the query string between '?' and the trailing ' HTTP/...'
    let qs_start = request_line.find('?')?;
    let qs_end = request_line.rfind(' ').unwrap_or(request_line.len());
    let qs = &request_line[qs_start + 1..qs_end];

    form_urlencoded::parse(qs.as_bytes()).find_map(|(k, v)| (k == name).then(|| v.into_owned()))
}

const CALLBACK_SUCCESS_HTML: &str = r#"<!DOCTYPE html>
<html><head><title>NuAnalytics — Signed In</title>
<style>body{font-family:sans-serif;display:flex;justify-content:center;align-items:center;height:100vh;margin:0;background:#f0f9f4}
.box{text-align:center;padding:2rem;background:#fff;border-radius:8px;box-shadow:0 2px 12px rgba(0,0,0,.1)}
h1{color:#16803d}p{color:#555}</style></head>
<body><div class="box"><h1>✓ Signed in successfully</h1>
<p>You can close this tab and return to the terminal.</p></div></body></html>"#;

/// The backend a session is for, which need not be the one that is configured now.
fn issuer_of(state: &AuthState) -> &str {
    if state.endpoint.is_empty() {
        "an unnamed backend (saved before 0.8.0)"
    } else {
        &state.endpoint
    }
}

pub(super) fn run_logout(config: &Config) {
    let path = auth_file_path(&config.database);
    match load_auth_state(&path) {
        Some(state) if state.is_valid() => {
            let email = state.user_email.as_deref().unwrap_or("unknown");
            clear_auth_state(&path);
            println!("✓ Local session cleared ({email})");
            // Stated rather than implied: "Signed out" read as revocation, and the token
            // is still accepted by the backend until it expires.
            println!(
                "  Note: this removed the local token only. It stays valid at {} until it",
                issuer_of(&state)
            );
            println!("  expires; nothing was revoked server-side.");
        }
        Some(_) => {
            clear_auth_state(&path);
            println!("✓ Cleared expired session");
        }
        None => println!("  No active session found"),
    }
}

pub(super) fn run_whoami(config: &Config) {
    let path = auth_file_path(&config.database);
    match load_auth_state(&path) {
        Some(state) if !state.belongs_to(&config.database.endpoint) => println!(
            "Not signed in to {}: the session at {} is for {}. Run `nuanalytics db login`.",
            config.database.endpoint_label(),
            path.display(),
            issuer_of(&state)
        ),
        Some(state) if state.is_valid() => {
            let email = state.user_email.as_deref().unwrap_or("(email not stored)");
            let expires = chrono::DateTime::from_timestamp(state.expires_at, 0).map_or_else(
                || "unknown".to_string(),
                |dt| dt.format("%Y-%m-%d %H:%M UTC").to_string(),
            );
            println!("Signed in as:  {email}");
            println!("Backend:       {}", config.database.endpoint_label());
            println!("Token expires: {expires}");
            println!("Auth file:     {}", path.display());
        }
        // The next database command renews it, unless the backend has revoked it since.
        Some(_) => println!(
            "Signed in to {}; the access token has expired and is renewed on next use.",
            config.database.endpoint_label()
        ),
        None => println!(
            "Not signed in to {}. Run `nuanalytics db login`.",
            config.database.endpoint_label()
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_extract_query_param_basic() {
        let line = "GET /callback?code=abc123&state=xyz HTTP/1.1";
        assert_eq!(
            extract_query_param(line, "code"),
            Some("abc123".to_string())
        );
        assert_eq!(extract_query_param(line, "state"), Some("xyz".to_string()));
    }

    #[test]
    fn test_extract_query_param_missing() {
        let line = "GET /callback?code=abc HTTP/1.1";
        assert_eq!(extract_query_param(line, "error"), None);
    }

    #[test]
    fn test_extract_query_param_no_qs() {
        let line = "GET /callback HTTP/1.1";
        assert_eq!(extract_query_param(line, "code"), None);
    }

    #[test]
    fn test_extract_query_param_percent_encoded() {
        let line = "GET /callback?code=abc%2B123&state=x%20y HTTP/1.1";
        assert_eq!(
            extract_query_param(line, "code"),
            Some("abc+123".to_string())
        );
        assert_eq!(extract_query_param(line, "state"), Some("x y".to_string()));
    }

    #[test]
    fn test_extract_query_param_decodes_plus_as_space() {
        // form_urlencoded decodes literal '+' as a space character — this
        // pins that behavior, which was previously covered by the now-deleted
        // test_percent_decode_plus_as_space.
        let line = "GET /callback?state=hello+world&code=a+b HTTP/1.1";
        assert_eq!(
            extract_query_param(line, "state"),
            Some("hello world".to_string())
        );
        assert_eq!(extract_query_param(line, "code"), Some("a b".to_string()));
    }

    #[test]
    fn describe_sign_in_error_quotes_the_backend_and_invents_no_cause() {
        // The rule this whole workstream enforces: report what the backend said, name the
        // backend, and do not assert a cause the code has not established.
        let rendered = describe_sign_in_error(
            &SignInError::Rejected {
                status: 400,
                detail: "Email not confirmed".to_string(),
            },
            "https://db.example.edu",
        );
        assert!(rendered.contains("https://db.example.edu"), "{rendered}");
        assert!(rendered.contains("Email not confirmed"), "{rendered}");
        assert!(
            !rendered.to_lowercase().contains("wrong password"),
            "must not narrow a refusal to a cause GoTrue did not state: {rendered}"
        );
    }

    #[test]
    fn describe_sign_in_error_says_unreachable_rather_than_refused() {
        // A host that is down must not be reported as a credential problem — the same
        // confusion `RefreshError` was split up to prevent.
        let rendered = describe_sign_in_error(
            &SignInError::Transport("connection refused".to_string()),
            "https://db.example.edu",
        );
        assert!(
            rendered.contains("could not be reached"),
            "expected an unreachability message, got {rendered}"
        );
        assert!(
            !rendered.contains("refused the sign-in"),
            "a transport failure is not a refusal: {rendered}"
        );
    }

    #[test]
    fn describe_sign_in_error_names_the_endpoint_for_every_variant() {
        // Whatever went wrong, the message has to say which backend it was talking to;
        // the MCP server's failures were unusable before this became the rule.
        let variants = [
            SignInError::Transport("down".to_string()),
            SignInError::Rejected {
                status: 403,
                detail: "nope".to_string(),
            },
            SignInError::Malformed("bad json".to_string()),
        ];
        for variant in &variants {
            let rendered = describe_sign_in_error(variant, "https://db.example.edu");
            assert!(
                rendered.contains("https://db.example.edu"),
                "{variant:?} rendered without the endpoint: {rendered}"
            );
        }
    }

    #[test]
    fn test_parse_provider_known() {
        use supabase_client_sdk::supabase_client_auth::OAuthProvider;
        assert!(matches!(parse_provider("github"), OAuthProvider::GitHub));
        assert!(matches!(parse_provider("GITHUB"), OAuthProvider::GitHub));
        assert!(matches!(parse_provider("google"), OAuthProvider::Google));
        assert!(matches!(parse_provider("gitlab"), OAuthProvider::GitLab));
    }

    #[test]
    fn test_parse_provider_remaining_known() {
        use supabase_client_sdk::supabase_client_auth::OAuthProvider;
        assert!(matches!(parse_provider("discord"), OAuthProvider::Discord));
        assert!(matches!(parse_provider("azure"), OAuthProvider::Azure));
        assert!(matches!(
            parse_provider("bitbucket"),
            OAuthProvider::Bitbucket
        ));
        assert!(matches!(
            parse_provider("linkedin"),
            OAuthProvider::LinkedIn
        ));
        assert!(matches!(parse_provider("twitter"), OAuthProvider::Twitter));
    }

    #[test]
    fn test_parse_provider_custom() {
        use supabase_client_sdk::supabase_client_auth::OAuthProvider;
        assert!(matches!(parse_provider("myidp"), OAuthProvider::Custom(_)));
    }

    #[test]
    fn test_ps_single_quote_escape_no_quotes() {
        // Typical OAuth URL — nothing to escape
        let url =
            "https://example.supabase.co/auth/v1/authorize?provider=github&code_challenge=abc";
        assert_eq!(ps_single_quote_escape(url), url);
    }

    #[test]
    fn test_ps_single_quote_escape_single_quote() {
        assert_eq!(ps_single_quote_escape("it's"), "it''s");
    }

    #[test]
    fn test_ps_single_quote_escape_multiple_quotes() {
        assert_eq!(ps_single_quote_escape("a'b'c"), "a''b''c");
    }

    #[test]
    fn test_ps_single_quote_escape_leading_trailing() {
        assert_eq!(ps_single_quote_escape("'hello'"), "''hello''");
    }

    #[test]
    fn test_ps_single_quote_escape_empty() {
        assert_eq!(ps_single_quote_escape(""), "");
    }

    // std::env::set_var/remove_var are unsafe in Rust 1.81+ because they are not
    // thread-safe. This test manipulates env vars to exercise detect_wsl(); run the
    // test suite with --test-threads=1 if parallel test runners become a problem.
    #[allow(unsafe_code)]
    #[test]
    fn test_detect_wsl_via_env() {
        // Save current values so we can restore them after the test.
        let had_distro = std::env::var_os("WSL_DISTRO_NAME");
        let had_interop = std::env::var_os("WSL_INTEROP");

        // SAFETY: single-threaded test context; see module-level comment above.
        unsafe {
            std::env::remove_var("WSL_DISTRO_NAME");
            std::env::remove_var("WSL_INTEROP");
        }
        assert!(!detect_wsl(), "should be false when neither var is set");

        unsafe { std::env::set_var("WSL_DISTRO_NAME", "Ubuntu-22.04") };
        assert!(detect_wsl(), "WSL_DISTRO_NAME should trigger WSL detection");

        unsafe {
            std::env::remove_var("WSL_DISTRO_NAME");
            std::env::set_var("WSL_INTEROP", "/run/WSL/1_interop");
        }
        assert!(detect_wsl(), "WSL_INTEROP should trigger WSL detection");

        // Restore originals
        unsafe {
            std::env::remove_var("WSL_INTEROP");
            if let Some(v) = had_distro {
                std::env::set_var("WSL_DISTRO_NAME", v);
            }
            if let Some(v) = had_interop {
                std::env::set_var("WSL_INTEROP", v);
            }
        }
    }

    /// The exact callback that cost hours during the self-hosted cutover: `GoTrue` put a
    /// malformed-`auth.users`-row error in `error_description`, and it was discarded.
    const REAL_FAILURE: &str = "GET /callback?error=server_error&error_description=sql%3A+Scan+error+on+column+index+3%2C+name+%22confirmation_token%22%3A+converting+NULL+to+string+is+unsupported HTTP/1.1";

    #[test]
    fn test_callback_failure_keeps_the_provider_description() {
        let f = CallbackFailure::from_request_line(REAL_FAILURE);
        assert_eq!(f.error.as_deref(), Some("server_error"));
        let description = f.description.as_deref().expect("description is parsed");
        assert!(
            description.contains("confirmation_token"),
            "the provider's actual explanation must survive parsing, got: {description}"
        );
        assert!(
            description.contains("converting NULL to string is unsupported"),
            "got: {description}"
        );
    }

    #[test]
    fn test_terminal_message_names_backend_and_quotes_the_provider() {
        let f = CallbackFailure::from_request_line(REAL_FAILURE);
        let msg = f.terminal_message("https://db.example.com");

        // (a) which backend
        assert!(
            msg.contains("https://db.example.com"),
            "message must name the backend: {msg}"
        );
        // (b) what actually failed — the provider's own words, not a summary
        assert!(
            msg.contains("confirmation_token"),
            "message must carry the provider's explanation: {msg}"
        );
        // (c) what to do next
        assert!(
            msg.contains("db login"),
            "message must say what to do next: {msg}"
        );
        // And must NOT assert a cause the code cannot know.
        assert!(
            !msg.to_lowercase().contains("provider is enabled"),
            "message must not invent a cause: {msg}"
        );
    }

    #[test]
    fn test_terminal_message_says_so_when_the_provider_sent_nothing() {
        let f = CallbackFailure::from_request_line("GET /callback HTTP/1.1");
        assert!(
            f.provider_text().is_none(),
            "an empty callback yields no provider text"
        );
        let msg = f.terminal_message("https://db.example.com");
        assert!(
            msg.contains("nothing"),
            "an empty callback must report that the provider said nothing, not guess: {msg}"
        );
        assert!(!msg.to_lowercase().contains("provider is enabled"), "{msg}");
    }

    #[test]
    fn test_terminal_message_handles_an_unconfigured_endpoint() {
        let f = CallbackFailure::from_request_line(REAL_FAILURE);
        let msg = f.terminal_message("");
        assert!(
            msg.contains("no endpoint configured"),
            "an empty endpoint must be stated, not printed as a blank: {msg}"
        );
    }

    #[test]
    fn test_error_page_carries_the_description_and_escapes_it() {
        let f = CallbackFailure::from_request_line(REAL_FAILURE);
        let page = f.error_page("https://db.example.com");
        assert!(
            page.contains("confirmation_token"),
            "the browser page must show the provider's explanation — it is the page the \
             user was previously forced to read out of the address bar"
        );
        assert!(
            page.contains("https://db.example.com"),
            "page names the backend"
        );
        assert!(
            !page.contains("provider is enabled in your Supabase project"),
            "the page must not invent a cause"
        );
        // The description reached us through a URL, so it must not be able to inject markup.
        assert!(
            f.description
                .as_deref()
                .expect("has description")
                .contains('"'),
            "fixture should contain a quote character to make the escaping meaningful"
        );
        assert!(
            page.contains("&quot;confirmation_token&quot;"),
            "provider text must be HTML-escaped in the page"
        );
    }

    #[test]
    fn test_error_page_escapes_injected_markup() {
        let line =
            "GET /callback?error=x&error_description=%3Cscript%3Ealert(1)%3C%2Fscript%3E HTTP/1.1";
        let page = CallbackFailure::from_request_line(line).error_page("https://db.example.com");
        assert!(
            !page.contains("<script>"),
            "a callback URL must not be able to inject script into the page"
        );
        assert!(page.contains("&lt;script&gt;"), "markup must be escaped");
    }

    #[test]
    fn test_error_code_is_reported_when_present() {
        let line = "GET /callback?error=server_error&error_code=unexpected_failure&error_description=boom HTTP/1.1";
        let f = CallbackFailure::from_request_line(line);
        assert_eq!(f.code.as_deref(), Some("unexpected_failure"));
        assert!(f.terminal_message("e").contains("unexpected_failure"));
        assert!(f.error_page("e").contains("unexpected_failure"));
    }

    #[test]
    fn test_only_plain_http_to_another_machine_is_in_the_clear() {
        for safe in [
            "https://db.example.edu",
            "http://localhost:8000",
            "http://127.0.0.1:8000/",
            "http://[::1]:8000",
        ] {
            assert!(!sends_in_the_clear(safe), "{safe}");
        }
        for exposed in [
            "http://db.example.edu",
            "http://192.0.2.7:8000",
            "http://localhost.example.edu",
        ] {
            assert!(sends_in_the_clear(exposed), "{exposed}");
        }
    }
}
