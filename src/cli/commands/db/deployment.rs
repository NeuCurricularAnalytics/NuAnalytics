//! `db status`, `db doctor`, `db bootstrap` and `db exec-sql`: set a backend up and see how it is.

use super::{fail, runtime_or_exit, with_next_steps};
use crate::commands::printable;
use nu_analytics::config::{Config, ConfigSources};
use nu_analytics::database::{
    auth_file_path, bootstrap, doctor, load_auth_state, management, AuthState, DbClient,
};

/// Apply the bootstrap files, or write them to stdout with `--print`.
pub(super) fn run_bootstrap(config: &Config, print: bool) {
    if print {
        // Deliberately unconditional: this path touches no backend, so it must work with
        // no config, no session, and no network — which is exactly the situation someone
        // setting a stack up for the first time is in.
        print!("{}", bootstrap::concatenated());
        return;
    }

    let alternative =
        "`nuanalytics db bootstrap --print | psql -v ON_ERROR_STOP=1 \"$DATABASE_URL\"`";
    let Some((management_key, project_ref)) =
        management_api_credentials(config, "db bootstrap", alternative)
    else {
        std::process::exit(1);
    };

    let rt = runtime_or_exit();

    println!(
        "Applying {} files to project {project_ref}",
        bootstrap::SCHEMA_FILES.len()
    );
    for (index, file) in bootstrap::SCHEMA_FILES.iter().enumerate() {
        let step = index + 1;
        let total = bootstrap::SCHEMA_FILES.len();
        println!("  [{step}/{total}] {} — {}", file.path, file.purpose);

        let applied = management::run_sql(&management_key, &project_ref, file.sql);
        if let Err(e) = rt.block_on(applied) {
            eprintln!("✗ {} failed: {e}", file.path);
            // Stops rather than continuing: every later file depends on an earlier one,
            // so carrying on would bury this error under a cascade of missing-relation
            // failures that all share this cause.
            eprintln!(
                "  Stopped at step {step} of {total}. Fix this, then re-run — the files are \
                 idempotent, so the steps already applied will not be repeated."
            );
            std::process::exit(1);
        }
    }
    println!("✓ Schema and seed data applied");
    println!("  Verify with: nuanalytics db doctor");
}

/// Suggest a Supabase project ref from a `*.supabase.co` endpoint.
///
/// Used **only** to fill in a hint when `database.project_ref` is unset — never to decide
/// where a request goes. Deriving the ref from the host was the original defect: the first
/// subdomain label gave `Some("db")` for `https://db.example.edu` and
/// `Some("localhost:8000")` for a local stack, and that meaningless ref was then sent to
/// `api.supabase.com`. Host matching is also wrong in the other direction — a real cloud
/// project served through a custom domain has no `.supabase.co` in its URL.
fn suggest_project_ref(endpoint: &str) -> Option<&str> {
    let host = endpoint
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .split('/')
        .next()?;
    // Anchored to the real cloud host, and only when there is exactly one label in front.
    let label = host.strip_suffix(".supabase.co")?;
    if label.is_empty() || label.contains('.') || label.contains(':') {
        None
    } else {
        Some(label)
    }
}

/// Resolve the two settings the Supabase Management API needs, or explain what is missing.
///
/// Returns `(management_key, project_ref)`. The project ref is checked **first and
/// explicitly**: the Management API is a cloud-only path, and a self-hosted user was once
/// told to go create a Supabase Personal Access Token before ever being told the command
/// does not apply to their deployment. `project_ref` is never inferred from the hostname —
/// a cloud project on a custom domain has no `.supabase.co` in its URL, and a self-hosted
/// host would otherwise yield a meaningless ref.
///
/// `command` names the caller and `self_hosted_alternative` is the advice to give when
/// there is no project ref, which differs by caller: applying one file is `psql -f`, while
/// applying the whole bootstrap is a pipe.
fn management_api_credentials(
    config: &Config,
    command: &str,
    self_hosted_alternative: &str,
) -> Option<(String, String)> {
    if config.database.project_ref.is_empty() {
        eprintln!("✗ `{command}` targets the Supabase Management API, which needs");
        eprintln!("  `database.project_ref` to be set explicitly:");
        eprintln!();
        if let Some(suggestion) = suggest_project_ref(&config.database.endpoint) {
            eprintln!("    nuanalytics config set database.project_ref {suggestion}");
            eprintln!(
                "  (suggested from the endpoint {}; confirm it in the Supabase dashboard)",
                config.database.endpoint
            );
        } else {
            eprintln!("    nuanalytics config set database.project_ref <ref>");
            eprintln!(
                "  The endpoint {} is not a Supabase-cloud URL. If this is a",
                config.database.endpoint_label()
            );
            eprintln!("  self-hosted stack there is no project ref and no Management API —");
            eprintln!("  apply SQL directly instead: {self_hosted_alternative}");
        }
        return None;
    }

    if config.database.management_key.is_empty() {
        eprintln!("✗ `database.management_key` is not set.");
        eprintln!("  1. Go to https://app.supabase.com/account/tokens");
        eprintln!("  2. Create a Personal Access Token");
        eprintln!("  3. Run: nuanalytics config set database.management_key <token>");
        return None;
    }

    Some((
        config.database.management_key.clone(),
        config.database.project_ref.clone(),
    ))
}

/// Read a SQL file from disk and execute it against the Supabase Management API.
pub(super) fn run_exec_sql(config: &Config, file: &std::path::Path) {
    let alternative = format!("`psql -f {}`", file.display());
    let Some((management_key, project_ref)) =
        management_api_credentials(config, "db exec-sql", &alternative)
    else {
        std::process::exit(1);
    };

    let sql = match std::fs::read_to_string(file) {
        Ok(s) => s,
        Err(e) => fail(&format!("Cannot read {}: {e}", file.display())),
    };

    println!(
        "Executing {} ({} bytes) against project {}...",
        file.display(),
        sql.len(),
        project_ref
    );

    let rt = runtime_or_exit();

    match rt.block_on(management::run_sql(&management_key, &project_ref, &sql)) {
        Ok(0) => println!("✓ Done"),
        Ok(rows) => println!("✓ Done — {rows} rows returned"),
        Err(e) => fail(&format!("SQL execution failed: {e}")),
    }
}

pub(super) fn run_status(config: &Config, sources: &ConfigSources) {
    print_config_line("endpoint", &config.database.endpoint);
    // Which tier supplied the endpoint. Without this, a stale home config is
    // indistinguishable from a correct one — and the home file differs by build profile
    // (`config.toml` for release, `dconfig.toml` for debug), so the same machine can
    // report two different backends depending on which binary is run.
    //
    // Passed in from `main` rather than re-loaded: a second `load_with_sources()` would
    // re-run the loader's create-and-save side effects, and would not see the
    // `--db-endpoint` override that `main` applied — so it could name a config file that
    // did not supply the value being printed on the line above.
    for line in sources.describe() {
        println!("  {line}");
    }
    print_config_line(
        "anon key",
        if config.database.anon_key.is_empty() {
            ""
        } else {
            "set"
        },
    );

    let auth_path = auth_file_path(&config.database);
    let had_auth_file = load_auth_state(&auth_path).is_some();
    if !had_auth_file {
        println!("auth file:     {} ✗ (missing)", auth_path.display());
    }

    let rt = runtime_or_exit();

    let probe = rt.block_on(async {
        let client = DbClient::from_config(&config.database).await?;
        client.ping().await
    });

    // Rendered after the ping, not before: the ping refreshes and rewrites the session,
    // so reading `expires_at` first reported a long-expired token immediately above a
    // successful authenticated read.
    if had_auth_file {
        match load_auth_state(&auth_path) {
            Some(state) => println!(
                "auth file:     {} ✓ ({})",
                auth_path.display(),
                format_session_descriptor(&state)
            ),
            None => println!(
                "auth file:     {} ✗ (removed during probe)",
                auth_path.display()
            ),
        }
    }

    match probe {
        Ok(()) => println!("ping:          ✓ authenticated read succeeded"),
        Err(e) => {
            let e = with_next_steps(&e, &config.database.endpoint);
            eprintln!("ping:          ✗ {}", printable(&e));
            std::process::exit(1);
        }
    }
}

/// Run `db doctor`: print a per-check deployment report and exit 1 on a hard failure.
///
/// Presentation only — the checks and their ordering live in `core::database::doctor` so
/// they can be tested without a terminal.
pub(super) fn run_doctor(config: &Config, sources: &ConfigSources) {
    println!("Backend:  {}", config.database.endpoint_label());
    for line in sources.describe() {
        println!("  {line}");
    }
    println!();

    let rt = runtime_or_exit();
    let report = rt.block_on(doctor::diagnose(&config.database));

    for check in &report.checks {
        println!(
            "{} {:<20} {}",
            check.outcome.marker(),
            check.name,
            check.outcome.detail()
        );
    }

    let (pass, warn, fail, skipped) = report.tally();
    println!();
    println!("{pass} passed, {warn} warning(s), {fail} failed, {skipped} skipped");

    if report.has_failures() {
        std::process::exit(1);
    }
}

/// Print a config field as `label:    value ✓/✗`. Empty values become `(unset)` and a ✗.
fn print_config_line(label: &str, value: &str) {
    if value.is_empty() {
        println!("{label:14} (unset) ✗");
    } else {
        println!("{label:14} {value} ✓");
    }
}

/// Format an auth state into the human-readable expiry/email blurb shown
/// next to the auth-file path in `db status` output.
fn format_session_descriptor(state: &AuthState) -> String {
    let email = state.user_email.as_deref().unwrap_or("(no email)");
    let remaining = state.expires_at - chrono::Utc::now().timestamp();
    if remaining > 60 {
        format!("expires in {} min as {email}", remaining / 60)
    } else if remaining > 0 {
        format!("expires in {remaining}s as {email}")
    } else {
        format!("expired {} min ago as {email}", -remaining / 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bootstrap_print_needs_nothing_configured() {
        // The whole point of --print is that it works before any of this is set up:
        // no endpoint, no session, no network. Anything that reads config here would
        // defeat it, so this pins that the output depends only on the embedded files.
        let sql = bootstrap::concatenated();
        assert!(sql.starts_with("--"), "must open with a SQL comment");
        for file in &bootstrap::SCHEMA_FILES {
            assert!(
                sql.contains(file.sql),
                "{} must be emitted verbatim, not summarised",
                file.path
            );
        }
    }

    #[test]
    fn bootstrap_emits_the_files_in_dependency_order() {
        // Out of order, a seed file hits a table that does not exist yet. This asserts
        // the emitted stream, not just the constant, because the stream is what a user
        // pipes into psql.
        let sql = bootstrap::concatenated();
        let at = |needle: &str| sql.find(needle).expect("file is present");
        assert!(at("docs/database/schema.sql") < at("docs/database/cip-seed.sql"));
        assert!(
            at("docs/database/programs-schema.sql") < at("docs/database/program-lookup-seed.sql")
        );
    }

    #[test]
    fn test_suggest_project_ref_only_fires_for_supabase_cloud_hosts() {
        // A suggestion, never a decision: deriving the ref from the host is what sent
        // `db` and `localhost:8000` to api.supabase.com as project refs.
        assert_eq!(
            suggest_project_ref("https://abcdefgh.supabase.co"),
            Some("abcdefgh")
        );
        assert_eq!(
            suggest_project_ref("https://abcdefgh.supabase.co/"),
            Some("abcdefgh"),
            "a trailing slash must not defeat the suggestion"
        );

        // Every one of these previously produced a bogus ref.
        for endpoint in [
            "https://db.example.edu",
            "http://localhost:8000",
            "https://supabase.example.org",
            "https://api.db.example.com",
            "https://.supabase.co",
            "https://",
            "",
        ] {
            assert_eq!(
                suggest_project_ref(endpoint),
                None,
                "{endpoint} is not a Supabase-cloud project URL"
            );
        }
    }

    #[test]
    fn test_suggest_project_ref_rejects_a_nested_supabase_subdomain() {
        // `a.b.supabase.co` has no single project label, so there is nothing to suggest.
        assert_eq!(suggest_project_ref("https://a.b.supabase.co"), None);
    }
}
