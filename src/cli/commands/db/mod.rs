//! Database management CLI commands.
//!
//! - [`session`] - `login`, `logout`, `whoami`
//! - [`deployment`] - `status`, `doctor`, `bootstrap`, `exec-sql`
//! - [`import`] - `import`, for degree reports
//! - [`ipeds`] - `ipeds-import`
//! - [`validate`], [`prune`], [`query`], [`report`] - the command of that name
//!
//! `db cip` has its own module, [`super::cip`].

mod deployment;
mod import;
mod ipeds;
mod prune;
mod query;
mod report;
mod session;
mod validate;

use nu_analytics::config::{Config, ConfigSources};
use nu_analytics::database::import::ImportOptions;
use nu_analytics::database::{DatabaseError, DbClient};

use crate::args::DbSubcommand;
use deployment::{run_bootstrap, run_doctor, run_exec_sql, run_status};
use import::run_import;
use ipeds::run_ipeds_import;
use prune::run_prune;
use query::run_query;
use report::run_report;
use session::{run_login, run_logout, run_whoami};
use validate::run_validate;

/// Run the `db` subcommand, dispatching to the appropriate handler.
pub fn run(subcommand: DbSubcommand, config: &Config, sources: &ConfigSources) {
    match subcommand {
        DbSubcommand::Login { provider, email } => {
            run_login(config, provider.as_deref(), email.as_deref());
        }
        DbSubcommand::Logout => run_logout(config),
        DbSubcommand::Whoami => run_whoami(config),
        DbSubcommand::ExecSql { file } => run_exec_sql(config, &file),
        DbSubcommand::Status => run_status(config, sources),
        DbSubcommand::Bootstrap { print } => run_bootstrap(config, print),
        DbSubcommand::Validate { file, year } => run_validate(config, &file, year),
        DbSubcommand::Prune {
            keep,
            analyzer_version,
            dry_run,
        } => run_prune(config, keep, analyzer_version.as_deref(), dry_run),
        DbSubcommand::Doctor => run_doctor(config, sources),
        DbSubcommand::Report {
            school,
            degree,
            variant,
            output,
            include_demographics,
        } => run_report(
            config,
            school.as_deref(),
            degree.as_deref(),
            variant.as_deref(),
            output.as_deref(),
            include_demographics,
        ),
        DbSubcommand::Query {
            subcommand,
            sql,
            max_rows,
            format,
        } => run_query(config, subcommand, sql.as_deref(), max_rows, format),
        DbSubcommand::Cip { subcommand } => super::cip::run(subcommand, config),
        DbSubcommand::IpedsImport {
            dir,
            institutions,
            completions,
            force,
            year,
        } => run_ipeds_import(
            config,
            dir.as_deref(),
            institutions,
            completions,
            year,
            force,
        ),
        DbSubcommand::Import {
            files,
            variant,
            unitid,
            institution_ref,
            version_date,
            institution,
            cip,
            catalog,
            degree_id,
            force,
            replace,
            skip_existing,
            dry_run,
            jobs: _,
        } => {
            let opts = ImportOptions {
                variant: variant
                    .unwrap_or_else(|| nu_analytics::database::variants::FULL.to_string()),
                unitid,
                institution,
                cip_code: cip,
                catalog_year: catalog,
                degree_id,
                version_date,
                institution_ref,
                force,
                replace,
                skip_existing,
                dry_run,
            };
            run_import(config, &files, &opts);
        }
    }
}

/// Connect to the configured backend, or report why not and exit 1.
///
/// Every subcommand that needs a client gets it here. Always exits rather than returning: a
/// connection failure that exits 0 tells a script the command succeeded.
pub(super) fn connect_or_exit(rt: &tokio::runtime::Runtime, config: &Config) -> DbClient {
    match rt.block_on(DbClient::from_config(&config.database)) {
        Ok(c) => c,
        Err(e) => fail(&format!(
            "Database not available: {}",
            with_next_steps(&e, &config.database.endpoint)
        )),
    }
}

/// A Tokio runtime, or the reason there is none and exit 1.
pub(super) fn runtime_or_exit() -> tokio::runtime::Runtime {
    match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(e) => fail(&format!("Failed to create async runtime: {e}")),
    }
}

/// A failed call to the backend at `endpoint`, with what to do about it on the lines below.
///
/// The text is [`DatabaseError::next_steps`]'s and not guessed where the call is made. Three
/// places once said "configure the database and run `nuanalytics db login` first" for *any*
/// failure, which tells a user with an unreachable backend to log in.
pub(super) fn with_next_steps(error: &DatabaseError, endpoint: &str) -> String {
    let steps = error.next_steps(endpoint).join("\n  ");
    format!("{error}\n→ {steps}")
}

/// Print an error and exit 1. Never returns.
pub(super) fn fail(message: &str) -> ! {
    eprintln!("✗ {}", super::printable(message));
    std::process::exit(1)
}

/// Whether an engine's JSON payload reports a failure (a top-level `error`).
pub(super) fn is_error_payload(json: &str) -> bool {
    serde_json::from_str::<serde_json::Value>(json).is_ok_and(|v| v.get("error").is_some())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_error_payload_reads_the_top_level_key_only() {
        assert!(is_error_payload(r#"{"error": "x"}"#));
        assert!(!is_error_payload(r#"{"cips": [{"source": "error"}]}"#));
        assert!(!is_error_payload("not json"));
    }
}
