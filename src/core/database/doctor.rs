//! Whole-deployment health check behind `nuanalytics db doctor`.
//!
//! The question this answers is "is *my* backend set up correctly", asked by someone who
//! did not build it. Cloud and self-hosted are meant to be interchangeable, and the one
//! real asymmetry is whether the schema and seeds were applied — so the checks walk from
//! configuration outwards to data, and each one names what it actually observed rather
//! than a guess at the cause.
//!
//! The checks are returned as data, not printed, so the ordering and the pass/fail
//! judgement are testable without a terminal.

use super::client::{AnonAnswer, DbClient};
use super::{codes, functions, tables};
use crate::core::config::{endpoint_label, DatabaseConfig};

/// Expected `cip_codes` row count for a correctly seeded deployment.
///
/// From `docs/database/cip-seed.sql`. A short count means the seed was truncated, which
/// otherwise shows up much later as CIP lookups silently returning nothing.
pub const EXPECTED_CIP_CODES: u64 = 2173;

/// Outcome of one check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Observed what a healthy deployment should show.
    Pass(String),
    /// Working, but not as intended — worth acting on, not a hard failure.
    Warn(String),
    /// Broken; the deployment will not work as configured.
    Fail(String),
    /// Not attempted, because something it depends on already failed.
    Skipped(String),
}

impl Outcome {
    /// Single-character marker for terminal output.
    #[must_use]
    pub const fn marker(&self) -> char {
        match self {
            Self::Pass(_) => '✓',
            Self::Warn(_) => '⚠',
            Self::Fail(_) => '✗',
            Self::Skipped(_) => '-',
        }
    }

    /// The observation itself.
    #[must_use]
    pub fn detail(&self) -> &str {
        match self {
            Self::Pass(d) | Self::Warn(d) | Self::Fail(d) | Self::Skipped(d) => d,
        }
    }
}

/// One named check and what it found.
#[derive(Debug, Clone)]
pub struct Check {
    /// Short label, stable enough to grep for.
    pub name: &'static str,
    /// What this check observed.
    pub outcome: Outcome,
}

impl Check {
    const fn new(name: &'static str, outcome: Outcome) -> Self {
        Self { name, outcome }
    }
}

/// Every check, in the order they were run.
#[derive(Debug, Clone, Default)]
pub struct Report {
    /// Checks in execution order; earlier ones gate later ones.
    pub checks: Vec<Check>,
}

impl Report {
    /// Whether anything failed outright.
    ///
    /// Warnings do not count: a deployment missing only its optional seed data is usable.
    #[must_use]
    pub fn has_failures(&self) -> bool {
        self.checks
            .iter()
            .any(|c| matches!(c.outcome, Outcome::Fail(_)))
    }

    /// Counts of (pass, warn, fail, skipped), for a one-line summary.
    #[must_use]
    pub fn tally(&self) -> (usize, usize, usize, usize) {
        let mut counts = (0, 0, 0, 0);
        for check in &self.checks {
            match check.outcome {
                Outcome::Pass(_) => counts.0 += 1,
                Outcome::Warn(_) => counts.1 += 1,
                Outcome::Fail(_) => counts.2 += 1,
                Outcome::Skipped(_) => counts.3 += 1,
            }
        }
        counts
    }

    fn push(&mut self, name: &'static str, outcome: Outcome) {
        self.checks.push(Check::new(name, outcome));
    }
}

/// Run every check against the configured backend.
///
/// Never returns `Err`: a failure to reach the backend *is* the diagnosis, and a caller
/// asking "what is wrong with my deployment" should get a report rather than one error.
pub async fn diagnose(config: &DatabaseConfig) -> Report {
    let mut report = Report::default();

    let config_check = configuration_check(config);
    let config_failed = matches!(config_check.outcome, Outcome::Fail(_));
    report.push(config_check.name, config_check.outcome);
    if config_failed {
        // Deliberately not followed by skipped entries: with no endpoint there is nothing
        // to skip, and a wall of "-" lines would bury the one thing to fix.
        return report;
    }

    if !append_anonymous_checks(&mut report, config).await {
        skip_remaining(&mut report, &REACHABILITY_DEPENDENTS, "backend unreachable");
        return report;
    }

    let Some(client) = append_session(&mut report, config).await else {
        skip_remaining(
            &mut report,
            &SESSION_DEPENDENTS,
            "needs a valid session; run `nuanalytics db login`",
        );
        return report;
    };

    match client.ping().await {
        Ok(()) => report.push("authenticated read", Outcome::Pass("succeeded".into())),
        Err(e) => {
            report.push("authenticated read", Outcome::Fail(e.to_string()));
            skip_remaining(&mut report, &READ_DEPENDENTS, "authenticated read failed");
            return report;
        }
    }

    report.push("schema", schema_outcome(&client).await);
    report.push("seed data", cip_seed_outcome(&client).await);
    report.push("row limit", row_limit_outcome(&client).await);
    report.push("query functions", query_functions_outcome(&client).await);
    report
}

/// Checks that cannot run without a reachable backend.
const REACHABILITY_DEPENDENTS: [&str; 9] = [
    "anon-key read",
    "anon SQL",
    "sign-ups",
    "session",
    "authenticated read",
    "schema",
    "seed data",
    "row limit",
    "query functions",
];
/// Checks that cannot run without a valid session.
const SESSION_DEPENDENTS: [&str; 5] = [
    "authenticated read",
    "schema",
    "seed data",
    "row limit",
    "query functions",
];
/// Checks that cannot run without a working authenticated read.
const READ_DEPENDENTS: [&str; 4] = ["schema", "seed data", "row limit", "query functions"];

/// Record `names` as skipped, so the report lists one cause instead of repeating it.
fn skip_remaining(report: &mut Report, names: &[&'static str], reason: &str) {
    for name in names {
        report.push(name, Outcome::Skipped(reason.to_string()));
    }
}

/// Is there enough configuration to check anything at all?
fn configuration_check(config: &DatabaseConfig) -> Check {
    let backend = endpoint_label(&config.endpoint);
    if config.endpoint.is_empty() || config.anon_key.is_empty() {
        return Check::new(
            "configuration",
            Outcome::Fail(format!(
                "endpoint {} and anon key {} — set both before anything else can be checked",
                if config.endpoint.is_empty() {
                    "unset"
                } else {
                    "set"
                },
                if config.anon_key.is_empty() {
                    "unset"
                } else {
                    "set"
                },
            )),
        );
    }
    if !config.enabled {
        return Check::new(
            "configuration",
            Outcome::Fail("database.enabled is false, so no tool will use this backend".into()),
        );
    }
    Check::new(
        "configuration",
        Outcome::Pass(format!("endpoint {backend}, anon key set, enabled")),
    )
}

/// Everything that can be asked with the anon key alone, before any authenticated call.
///
/// Separates "cannot reach it, or TLS is broken" from "reached it but the session is
/// bad", which the authenticated path conflates — and shows what a stranger can do, since
/// the anon key is public. Returns whether to keep going.
async fn append_anonymous_checks(report: &mut Report, config: &DatabaseConfig) -> bool {
    let backend = endpoint_label(&config.endpoint);
    let probe = match DbClient::new(&config.endpoint, &config.anon_key, "unused".into()) {
        Ok(client) => client
            .anon_read(tables::CIP_CODES)
            .await
            .map(|answer| (client, answer)),
        Err(e) => Err(e),
    };
    match probe {
        Ok((client, answer)) => {
            report.push("reachability", Outcome::Pass(format!("{backend} answered")));
            report.push("anon-key read", anon_read_outcome(&answer));
            let sql = client
                .anon_rpc(
                    functions::QUERY_READONLY,
                    &serde_json::json!({ "q": "SELECT 1 AS t\n", "max_rows": 1 }),
                )
                .await;
            report.push("anon SQL", unless_unreachable(sql, anon_sql_outcome));
            let settings = client.auth_settings().await;
            report.push("sign-ups", unless_unreachable(settings, sign_ups_outcome));
            true
        }
        Err(e) => {
            report.push(
                "reachability",
                Outcome::Fail(format!("{e}; nothing below could be checked")),
            );
            false
        }
    }
}

/// Judge an answer, or report that none came.
fn unless_unreachable(
    answer: super::DatabaseResult<AnonAnswer>,
    judge: fn(&AnonAnswer) -> Outcome,
) -> Outcome {
    answer.map_or_else(
        |e| Outcome::Warn(format!("not checked: {e}")),
        |a| judge(&a),
    )
}

/// Build the real client, reporting the session state. `None` means stop.
async fn append_session(report: &mut Report, config: &DatabaseConfig) -> Option<DbClient> {
    match DbClient::from_config(config).await {
        Ok(client) => {
            let detail = client
                .signed_in_email()
                .map_or_else(|| "valid".to_string(), |email| format!("valid, {email}"));
            report.push("session", Outcome::Pass(detail));
            Some(client)
        }
        Err(e) => {
            report.push("session", Outcome::Fail(e.to_string()));
            None
        }
    }
}

/// Check every table the schema defines.
async fn schema_outcome(client: &DbClient) -> Outcome {
    let mut missing = Vec::new();
    let mut unchecked = Vec::new();
    for table in tables::ALL {
        match client.table_exists(table).await {
            Ok(true) => {}
            Ok(false) => missing.push(*table),
            Err(e) => unchecked.push(format!("{table} ({e})")),
        }
    }
    let total = tables::ALL.len();
    if !unchecked.is_empty() {
        return Outcome::Fail(format!(
            "could not check {} of {total} tables: {}",
            unchecked.len(),
            unchecked.join(", ")
        ));
    }
    if missing.is_empty() {
        return Outcome::Pass(format!("all {total} tables present"));
    }
    Outcome::Fail(format!(
        "{} of {total} tables missing: {}. Apply the schema and seed files in the order \
         given in docs/database/setup.md",
        missing.len(),
        missing.join(", ")
    ))
}

/// Whether an answer is the database refusing the anon role, rather than the gateway
/// refusing the key itself: both can be a 401.
fn database_refused(answer: &AnonAnswer) -> bool {
    matches!(answer.status, 401 | 403) && answer.body.contains(codes::INSUFFICIENT_PRIVILEGE)
}

/// Judge an anon-key-only read. Healthy backends differ: where the anon role was granted
/// the tables, row-level security answers with no rows; where it was not, the read is
/// refused.
fn anon_read_outcome(answer: &AnonAnswer) -> Outcome {
    let status = answer.status;
    match status {
        200 if answer.body.trim() == "[]" => {
            Outcome::Pass("no rows without signing in, as intended".into())
        }
        200 => Outcome::Fail(
            "rows come back without signing in: row-level security is off. Re-apply \
             docs/database/schema.sql"
                .into(),
        ),
        _ if database_refused(answer) => {
            Outcome::Pass("refused without signing in, as intended".into())
        }
        401 | 403 => Outcome::Fail(format!(
            "{status} — the backend does not accept the anon key: {}. Check \
             `database.anon_key`",
            answer.body.trim()
        )),
        404 => Outcome::Fail(format!(
            "{status} — the table is absent, so the schema was not applied to this backend"
        )),
        other => Outcome::Warn(format!(
            "{other} — expected 200; check the gateway in front of PostgREST"
        )),
    }
}

/// Judge an attempt to run SQL with the anon key alone, which must not work.
fn anon_sql_outcome(answer: &AnonAnswer) -> Outcome {
    match answer.status {
        200 => Outcome::Fail(format!(
            "{} runs SQL without signing in, for anyone who has the anon key. On an older \
             self-hosted stack that can expose the JWT secret. To close it, {}, then see \
             \"Databases set up before 0.8.0\" in docs/database/setup.md",
            functions::QUERY_READONLY,
            functions::INSTALL_STEP
        )),
        // PostgREST hides a function the role may not call, or says so.
        401 | 403 | 404 => Outcome::Pass("refused without signing in, as intended".into()),
        other => Outcome::Warn(format!("not checked: the backend answered {other}")),
    }
}

/// Judge the auth server's settings: may a stranger become a member?
fn sign_ups_outcome(answer: &AnonAnswer) -> Outcome {
    let disabled = serde_json::from_str::<serde_json::Value>(&answer.body)
        .ok()
        .and_then(|settings| settings.get("disable_signup")?.as_bool());
    match disabled {
        Some(true) => Outcome::Pass("closed; only an administrator adds accounts".into()),
        Some(false) => Outcome::Warn(
            "open: anyone can create an account, and every signed-in account can change \
             the data. Turn sign-ups off (docs/database/setup.md)"
                .into(),
        ),
        None => Outcome::Warn(format!(
            "not checked: the auth server answered {} without saying",
            answer.status
        )),
    }
}

/// Compare the `cip_codes` row count against the seed.
async fn cip_seed_outcome(client: &DbClient) -> Outcome {
    match client.count_rows(tables::CIP_CODES).await {
        Ok(EXPECTED_CIP_CODES) => {
            Outcome::Pass(format!("cip_codes has all {EXPECTED_CIP_CODES} rows"))
        }
        Ok(0) => Outcome::Warn(
            "cip_codes is empty — apply docs/database/cip-seed.sql, or CIP lookups will \
             silently return nothing"
                .into(),
        ),
        Ok(count) => Outcome::Warn(format!(
            "cip_codes has {count} rows, expected {EXPECTED_CIP_CODES} — the seed looks \
             truncated"
        )),
        Err(e) => Outcome::Fail(format!("cannot count cip_codes: {e}")),
    }
}

/// Largest page this client asks `PostgREST` for in one select.
///
/// The stored-report loader reads up to this many course-metric rows
/// (`core::query::report_source`). A `PGRST_DB_MAX_ROWS` below it truncates that read with
/// an HTTP 200, so it is the threshold the row-limit check probes against. The SQL-backed
/// queries return one `jsonb` value and are not subject to the cap.
pub const MCP_MAX_REQUEST_ROWS: usize = 5_000;

/// The `PGRST_DB_MAX_ROWS` to recommend: above every request this client makes, `db validate`'s
/// of all `institutions` included. `db prune` reads every run, and says so when that is more.
const RECOMMENDED_MAX_ROWS: usize = 10_000;

/// Tables the row-limit check will probe, widest first, as `(table, narrow column)`.
///
/// `completions` is large enough to give full coverage at [`MCP_MAX_REQUEST_ROWS`] — but it
/// is empty until IPEDS is imported. `cip_codes` is seeded on
/// every install, and although its 2,173 rows can only prove a cap is above that, it does
/// catch the upstream default of 1000, which is the case that matters.
const ROW_LIMIT_PROBES: [(&str, &str); 2] = [
    (tables::COMPLETIONS, "unitid"),
    (tables::CIP_CODES, "cip_code"),
];

/// Detect a `PGRST_DB_MAX_ROWS` cap by asking for more rows than the cap allows.
///
/// This is a [`Outcome::Fail`] rather than a warning because it is the only
/// misconfiguration in the deployment that produces *wrong answers* instead of errors:
/// `PostgREST` truncates with an HTTP 200 and no indication, so representation ratios and
/// totals come out confidently short.
async fn row_limit_outcome(client: &DbClient) -> Outcome {
    for (table, column) in ROW_LIMIT_PROBES {
        // count=exact is not subject to the cap, so this is the true row count.
        let Ok(total) = client.count_rows(table).await else {
            continue;
        };
        let want = usize::try_from(total)
            .unwrap_or(MCP_MAX_REQUEST_ROWS)
            .min(MCP_MAX_REQUEST_ROWS);
        // Asking for one row proves nothing, and no cap is set below 1.
        if want < 2 {
            continue;
        }

        let Ok(got) = client.rows_returned(table, column, want).await else {
            continue;
        };

        if got < want {
            return Outcome::Fail(format!(
                "{table} returned {got} rows for a {want}-row request — PGRST_DB_MAX_ROWS \
                 is capping responses at {got}. Large queries truncate silently with HTTP \
                 200, so analytics come out wrong rather than failing. Set it to \
                 {RECOMMENDED_MAX_ROWS} or more: Supabase's compose file uses 1000 when it is \
                 unset"
            ));
        }

        return if want == MCP_MAX_REQUEST_ROWS {
            Outcome::Pass(format!(
                "{table} returned all {want} rows of a {MCP_MAX_REQUEST_ROWS}-row request"
            ))
        } else {
            // Honest about the blind spot: a cap between `want` and 5000 is invisible
            // until there is enough data to ask for more than `want` rows.
            Outcome::Pass(format!(
                "{table} returned all {want} rows; a cap above {want} cannot be seen until \
                 more data is imported"
            ))
        };
    }

    Outcome::Warn(format!(
        "no table has enough rows to test the row cap — import IPEDS data, then re-run to \
         check PGRST_DB_MAX_ROWS is at least {RECOMMENDED_MAX_ROWS}"
    ))
}

/// What one probe of a query function observed.
#[derive(Debug, PartialEq, Eq)]
enum FunctionProbe {
    /// Answered `[{"t": 1}]`, as the current definition does.
    Current,
    /// Answered `[1]`: the old wrapper, whose bare alias a result column named `t`
    /// captures, so every row comes back as that column's value.
    Outdated,
    /// `PostgREST` has no such function (`PGRST202`) — not installed, or the schema cache
    /// was not reloaded after installing it.
    Missing,
    /// Anything else, verbatim.
    Unexpected(String),
}

/// Classify one probe. The probe selects a column named `t` precisely so the old wrapper
/// answers differently from the current one.
fn classify_function_probe(
    result: Result<serde_json::Value, super::DatabaseError>,
) -> FunctionProbe {
    match result {
        Ok(v) if v == serde_json::json!([{ "t": 1 }]) => FunctionProbe::Current,
        Ok(v) if v == serde_json::json!([1]) => FunctionProbe::Outdated,
        Ok(v) => FunctionProbe::Unexpected(format!("answered {v}")),
        Err(e)
            if e.backend_error()
                .is_some_and(|b| b.code == codes::FUNCTION_NOT_FOUND) =>
        {
            FunctionProbe::Missing
        }
        Err(e) => FunctionProbe::Unexpected(e.to_string()),
    }
}

/// Are both read-only query functions installed and current?
///
/// `query_readonly` backs ad-hoc SQL and `query_readonly_params` the curated queries
/// compiled into nuanalytics, so either one missing breaks something that otherwise looks
/// like a working deployment.
async fn query_functions_outcome(client: &DbClient) -> Outcome {
    use functions::{QUERY_READONLY, QUERY_READONLY_PARAMS};
    let plain = client
        .rpc(
            QUERY_READONLY,
            &serde_json::json!({ "q": "SELECT 1 AS t\n", "max_rows": 1 }),
        )
        .await;
    let bound = client
        .rpc(
            QUERY_READONLY_PARAMS,
            &serde_json::json!({
                "q": "SELECT ($1->>'probe')::int AS t\n",
                "params": { "probe": 1 },
                "max_rows": 1,
            }),
        )
        .await;
    query_functions_verdict(&[
        (QUERY_READONLY, classify_function_probe(plain)),
        (QUERY_READONLY_PARAMS, classify_function_probe(bound)),
    ])
}

/// Turn the two probes into one outcome that names each function's problem.
///
/// The install step is named only when a probe established that a function is missing or
/// out of date. A timeout or a 5xx is reported as observed: prescribing a reinstall for
/// it would assert a cause the check has not established.
fn query_functions_verdict(probes: &[(&str, FunctionProbe)]) -> Outcome {
    let problems: Vec<String> = probes
        .iter()
        .filter_map(|(name, probe)| match probe {
            FunctionProbe::Current => None,
            FunctionProbe::Outdated => Some(format!("{name} is an older definition")),
            FunctionProbe::Missing => Some(format!("{name} is not installed")),
            FunctionProbe::Unexpected(what) => Some(format!("{name}: {what}")),
        })
        .collect();
    if problems.is_empty() {
        let names: Vec<&str> = probes.iter().map(|(n, _)| *n).collect();
        return Outcome::Pass(format!("{} answer", names.join(" and ")));
    }
    let installable = probes
        .iter()
        .any(|(_, p)| matches!(p, FunctionProbe::Missing | FunctionProbe::Outdated));
    let problems = problems.join("; ");
    Outcome::Fail(if installable {
        format!("{problems} — {}", functions::INSTALL_STEP)
    } else {
        problems
    })
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(status: u16, body: &str) -> AnonAnswer {
        AnonAnswer {
            status,
            body: body.to_string(),
        }
    }

    const PERMISSION_DENIED: &str =
        r#"{"code":"42501","message":"permission denied for table cip_codes"}"#;

    #[test]
    fn an_anonymous_read_is_healthy_when_empty_or_refused_by_the_database() {
        // Older Supabase installations grant the anon role every table, new ones none.
        for healthy in [answer(200, "[]"), answer(401, PERMISSION_DENIED)] {
            let outcome = anon_read_outcome(&healthy);
            assert!(matches!(outcome, Outcome::Pass(_)), "{outcome:?}");
        }
    }

    #[test]
    fn an_anonymous_read_that_returns_rows_fails() {
        let outcome = anon_read_outcome(&answer(200, r#"[{"cip_code":"11.0701"}]"#));
        assert!(matches!(outcome, Outcome::Fail(_)), "{outcome:?}");
        assert!(outcome.detail().contains("row-level security"));
    }

    #[test]
    fn a_refused_anon_key_is_not_mistaken_for_a_refused_role() {
        for status in [401, 403] {
            let outcome = anon_read_outcome(&answer(status, r#"{"message":"Invalid API key"}"#));
            assert!(matches!(outcome, Outcome::Fail(_)), "{status}: {outcome:?}");
            assert!(outcome.detail().contains("Invalid API key"), "{outcome:?}");
            assert!(outcome.detail().contains("anon_key"), "{outcome:?}");
        }
    }

    #[test]
    fn anon_read_404_is_reported_as_a_missing_schema_not_a_policy_problem() {
        let outcome = anon_read_outcome(&answer(404, ""));
        assert!(matches!(outcome, Outcome::Fail(_)));
        assert!(
            outcome.detail().contains("schema was not applied"),
            "404 means the table is absent, which is a different fix: {outcome:?}"
        );
    }

    #[test]
    fn an_unexpected_anon_status_warns_rather_than_asserting_a_cause() {
        let outcome = anon_read_outcome(&answer(502, ""));
        assert!(matches!(outcome, Outcome::Warn(_)), "{outcome:?}");
        assert!(
            outcome.detail().contains("gateway"),
            "a 502 points at the proxy, but the check must not claim to know: {outcome:?}"
        );
    }

    #[test]
    fn sql_that_runs_without_signing_in_fails_and_says_how_to_close_it() {
        let open = anon_sql_outcome(&answer(200, r#"[{"t":1}]"#));
        assert!(matches!(open, Outcome::Fail(_)), "{open:?}");
        assert!(open.detail().contains("programs-schema.sql"), "{open:?}");
        for refused in [401, 403, 404] {
            let outcome = anon_sql_outcome(&answer(refused, ""));
            assert!(
                matches!(outcome, Outcome::Pass(_)),
                "{refused}: {outcome:?}"
            );
        }
        let unknown = anon_sql_outcome(&answer(502, ""));
        assert!(matches!(unknown, Outcome::Warn(_)), "{unknown:?}");
    }

    #[test]
    fn open_sign_ups_warn_and_an_unreadable_answer_claims_nothing() {
        let closed = sign_ups_outcome(&answer(200, r#"{"disable_signup":true}"#));
        assert!(matches!(closed, Outcome::Pass(_)), "{closed:?}");
        let open = sign_ups_outcome(&answer(200, r#"{"disable_signup":false}"#));
        assert!(matches!(open, Outcome::Warn(_)), "{open:?}");
        assert!(open.detail().contains("anyone can create"), "{open:?}");
        for unreadable in [answer(200, "{}"), answer(404, "not found")] {
            let outcome = sign_ups_outcome(&unreadable);
            assert!(outcome.detail().starts_with("not checked"), "{outcome:?}");
        }
    }

    #[test]
    fn markers_distinguish_every_outcome() {
        let markers: Vec<char> = [
            Outcome::Pass(String::new()),
            Outcome::Warn(String::new()),
            Outcome::Fail(String::new()),
            Outcome::Skipped(String::new()),
        ]
        .iter()
        .map(Outcome::marker)
        .collect();
        let unique: std::collections::HashSet<char> = markers.iter().copied().collect();
        assert_eq!(unique.len(), markers.len(), "markers must be distinct");
    }

    #[test]
    fn a_function_probe_tells_current_outdated_and_missing_apart() {
        use super::super::DatabaseError;
        assert_eq!(
            classify_function_probe(Ok(serde_json::json!([{ "t": 1 }]))),
            FunctionProbe::Current
        );
        // The old wrapper returns the `t` column's value in place of the row.
        assert_eq!(
            classify_function_probe(Ok(serde_json::json!([1]))),
            FunctionProbe::Outdated
        );
        assert_eq!(
            classify_function_probe(Err(DatabaseError::QueryError(
                r#"PostgREST error (404): {"code":"PGRST202"}"#.to_string()
            ))),
            FunctionProbe::Missing
        );
        assert!(matches!(
            classify_function_probe(Err(DatabaseError::ConnectionError("down".into()))),
            FunctionProbe::Unexpected(_)
        ));
        assert_eq!(
            classify_function_probe(Ok(serde_json::json!([]))),
            FunctionProbe::Unexpected("answered []".to_string())
        );
    }

    #[test]
    fn the_verdict_names_each_function_and_the_fix_only_when_something_is_wrong() {
        use super::super::functions::{QUERY_READONLY, QUERY_READONLY_PARAMS};
        let pass = query_functions_verdict(&[
            (QUERY_READONLY, FunctionProbe::Current),
            (QUERY_READONLY_PARAMS, FunctionProbe::Current),
        ]);
        assert!(matches!(pass, Outcome::Pass(_)), "{pass:?}");

        let fail = query_functions_verdict(&[
            (QUERY_READONLY, FunctionProbe::Outdated),
            (QUERY_READONLY_PARAMS, FunctionProbe::Missing),
        ]);
        assert!(matches!(fail, Outcome::Fail(_)), "{fail:?}");
        let detail = fail.detail();
        assert!(
            detail.contains("query_readonly is an older definition"),
            "{detail}"
        );
        assert!(
            detail.contains("query_readonly_params is not installed"),
            "{detail}"
        );
        assert!(detail.contains("step 4c"), "{detail}");

        // A timeout says nothing about installation, so no reinstall is prescribed.
        let timeout = query_functions_verdict(&[
            (QUERY_READONLY, FunctionProbe::Current),
            (
                QUERY_READONLY_PARAMS,
                FunctionProbe::Unexpected("timed out".into()),
            ),
        ]);
        assert!(matches!(timeout, Outcome::Fail(_)), "{timeout:?}");
        assert!(!timeout.detail().contains("step 4c"), "{timeout:?}");
    }

    fn report_of(outcomes: Vec<Outcome>) -> Report {
        Report {
            checks: outcomes
                .into_iter()
                .map(|o| Check::new("check", o))
                .collect(),
        }
    }

    #[test]
    fn only_a_failure_makes_the_report_fail() {
        // A deployment whose optional seed is short is usable; one missing tables is not.
        assert!(!report_of(vec![Outcome::Pass("x".into())]).has_failures());
        assert!(
            !report_of(vec![Outcome::Warn("short seed".into())]).has_failures(),
            "a warning must not fail the command"
        );
        assert!(
            !report_of(vec![Outcome::Skipped("unreachable".into())]).has_failures(),
            "a skipped check is not a failure in itself"
        );
        assert!(report_of(vec![Outcome::Fail("missing tables".into())]).has_failures());
    }

    #[test]
    fn tally_counts_each_outcome_separately() {
        let report = report_of(vec![
            Outcome::Pass("a".into()),
            Outcome::Pass("b".into()),
            Outcome::Warn("c".into()),
            Outcome::Fail("d".into()),
            Outcome::Skipped("e".into()),
            Outcome::Skipped("f".into()),
        ]);
        assert_eq!(report.tally(), (2, 1, 1, 2));
    }

    #[tokio::test]
    async fn an_unconfigured_backend_stops_before_any_network_call() {
        // Every later check would otherwise report a connection failure and bury the
        // actual problem.
        let report = diagnose(&DatabaseConfig::default()).await;
        assert_eq!(report.checks.len(), 1, "{:?}", report.checks);
        assert_eq!(report.checks[0].name, "configuration");
        assert!(report.has_failures());
        assert!(
            report.checks[0].outcome.detail().contains("unset"),
            "{:?}",
            report.checks[0]
        );
    }

    #[tokio::test]
    async fn a_disabled_backend_is_reported_as_configuration_not_unreachable() {
        let config = DatabaseConfig {
            enabled: false,
            endpoint: "https://db.example.com".to_string(),
            anon_key: "k".to_string(),
            ..DatabaseConfig::default()
        };
        let report = diagnose(&config).await;
        assert_eq!(report.checks.len(), 1);
        assert!(
            report.checks[0]
                .outcome
                .detail()
                .contains("enabled is false"),
            "{:?}",
            report.checks[0]
        );
    }

    #[tokio::test]
    async fn an_unreachable_backend_skips_the_rest_rather_than_repeating_the_error() {
        let config = DatabaseConfig {
            enabled: true,
            // Nothing listening: refused without waiting out a timeout.
            endpoint: "http://127.0.0.1:1".to_string(),
            anon_key: "k".to_string(),
            ..DatabaseConfig::default()
        };
        let report = diagnose(&config).await;
        assert!(report.has_failures());

        let reachability = report
            .checks
            .iter()
            .find(|c| c.name == "reachability")
            .expect("reachability is checked");
        assert!(matches!(reachability.outcome, Outcome::Fail(_)));

        // Everything downstream is skipped, so the report names one cause rather than six.
        // Asserted over the whole report rather than a hand-listed subset: a check added
        // to `diagnose` but left out of REACHABILITY_DEPENDENTS would otherwise vanish
        // from the unreachable report without any test noticing.
        for check in &report.checks {
            if matches!(check.name, "configuration" | "reachability") {
                continue;
            }
            assert!(
                matches!(check.outcome, Outcome::Skipped(_)),
                "{} should be skipped, got {:?}",
                check.name,
                check.outcome
            );
        }
        let (_, _, fail, skipped) = report.tally();
        assert_eq!(fail, 1, "exactly one thing is actually wrong");
        assert_eq!(skipped, REACHABILITY_DEPENDENTS.len());
        assert_eq!(
            report.checks.len(),
            2 + REACHABILITY_DEPENDENTS.len(),
            "an unreachable backend should list as many checks as a healthy one, each \
             either run or explicitly skipped"
        );
    }

    /// Every early exit lists exactly the checks a full run does, in the same order.
    ///
    /// This is what catches a check added to `diagnose` but left out of a `*_DEPENDENTS`
    /// array: the early-exit report would silently lack it. Comparing against a full run
    /// rather than an array's own length is the point — a count built from the same array
    /// cannot see an entry missing from it.
    #[tokio::test]
    async fn every_early_exit_lists_the_same_checks_as_a_full_run() {
        use crate::core::database::auth::{save_auth_state, AuthState};
        let url = capped_backend(10, usize::MAX).await;
        let dir = tempfile::tempdir().expect("tempdir");
        let session = dir.path().join("auth.json");
        save_auth_state(
            &session,
            &AuthState {
                endpoint: url.clone(),
                access_token: "jwt".into(),
                refresh_token: String::new(),
                expires_at: i64::MAX,
                user_email: None,
            },
        )
        .expect("save session");
        let config = |endpoint: &str, auth: &std::path::Path| DatabaseConfig {
            enabled: true,
            endpoint: endpoint.into(),
            anon_key: "k".into(),
            auth_file: auth.display().to_string(),
            ..DatabaseConfig::default()
        };
        let names = |r: &Report| r.checks.iter().map(|c| c.name).collect::<Vec<_>>();

        let full = diagnose(&config(&url, &session)).await;
        assert!(
            full.checks
                .iter()
                .all(|c| !matches!(c.outcome, Outcome::Skipped(_))),
            "the stub should let every check run: {:?}",
            full.checks
        );
        let signed_out = diagnose(&config(&url, &dir.path().join("none.json"))).await;
        assert_eq!(
            names(&signed_out),
            names(&full),
            "SESSION_DEPENDENTS vs diagnose"
        );
        let unreachable = diagnose(&config("http://127.0.0.1:1", &session)).await;
        assert_eq!(
            names(&unreachable),
            names(&full),
            "REACHABILITY_DEPENDENTS vs diagnose"
        );
        // The read-failed exit comes right after "authenticated read".
        assert_eq!(
            READ_DEPENDENTS[..],
            SESSION_DEPENDENTS[1..],
            "READ_DEPENDENTS vs diagnose"
        );
    }

    #[test]
    fn every_schema_table_is_checked_and_the_list_has_no_duplicates() {
        // A duplicate would make the "N of 22" counts wrong, and a missing entry would
        // let a half-applied schema pass.
        let unique: std::collections::HashSet<&&str> = tables::ALL.iter().collect();
        assert_eq!(unique.len(), tables::ALL.len(), "duplicate in tables::ALL");
        assert_eq!(
            tables::ALL.len(),
            22,
            "the schema defines 22 tables; update ALL when that changes"
        );
        for named in [
            tables::INSTITUTIONS,
            tables::CIP_CODES,
            tables::PROGRAMS,
            tables::PROGRAM_CIPS,
            tables::AWARD_LEVELS,
            tables::INSTITUTION_SIZE,
        ] {
            assert!(tables::ALL.contains(&named), "{named} missing from ALL");
        }
    }

    // --- row limit ----------------------------------------------------------

    /// Stub `PostgREST` that reports `total` rows but never hands back more than `cap`.
    ///
    /// That asymmetry is the behaviour under test: `PGRST_DB_MAX_ROWS` does not apply to
    /// a `count=exact` request, so a capped backend answers the count truthfully while
    /// silently truncating the select — with an HTTP 200 either way.
    async fn capped_backend(total: u64, cap: usize) -> String {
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
                let request = String::from_utf8_lossy(&buf[..n]).to_string();

                let (extra, body) = if request.contains("count=exact") {
                    (format!("Content-Range: 0-0/{total}\r\n"), "[]".to_string())
                } else {
                    let asked = request
                        .split("limit=")
                        .nth(1)
                        .and_then(|rest| {
                            rest.split(|c: char| !c.is_ascii_digit())
                                .next()
                                .and_then(|d| d.parse::<usize>().ok())
                        })
                        .unwrap_or(1);
                    let rows = asked.min(cap);
                    let items = vec!["1"; rows].join(",");
                    (String::new(), format!("[{items}]"))
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = tokio::io::AsyncWriteExt::write_all(&mut stream, response.as_bytes()).await;
            }
        });
        url
    }

    fn client_for(url: &str) -> DbClient {
        DbClient::new(url, "anon", "jwt".to_string()).expect("stub client")
    }

    #[tokio::test]
    async fn row_limit_fails_when_the_backend_caps_below_the_mcp_request_size() {
        // The upstream default: 1000, against a completions table with plenty of rows.
        let url = capped_backend(1_225_442, 1000).await;
        let outcome = row_limit_outcome(&client_for(&url)).await;

        match outcome {
            Outcome::Fail(msg) => {
                assert!(msg.contains("1000"), "should name the observed cap: {msg}");
                assert!(
                    msg.contains("PGRST_DB_MAX_ROWS"),
                    "should name the setting to change: {msg}"
                );
                assert!(
                    msg.contains("silently") || msg.contains("wrong"),
                    "should say why a truncation matters: {msg}"
                );
            }
            other => panic!("a cap below {MCP_MAX_REQUEST_ROWS} must fail, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn row_limit_passes_when_a_full_page_comes_back() {
        let url = capped_backend(1_225_442, usize::MAX).await;
        let outcome = row_limit_outcome(&client_for(&url)).await;
        match outcome {
            Outcome::Pass(msg) => assert!(
                msg.contains(&MCP_MAX_REQUEST_ROWS.to_string()),
                "a clean pass should say the full page arrived: {msg}"
            ),
            other => panic!("expected Pass, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn row_limit_admits_what_a_small_table_cannot_prove() {
        // Only cip_codes is seeded, so the probe can ask for at most 2,173 rows. That
        // rules out the dangerous default of 1000 but says nothing about a cap of 3000,
        // and the message has to be honest about it rather than implying full coverage.
        let url = capped_backend(EXPECTED_CIP_CODES, usize::MAX).await;
        let outcome = row_limit_outcome(&client_for(&url)).await;
        match outcome {
            Outcome::Pass(msg) => {
                assert!(
                    msg.contains("cannot be seen"),
                    "must not imply coverage it does not have: {msg}"
                );
                assert!(
                    !msg.contains(&MCP_MAX_REQUEST_ROWS.to_string()),
                    "nothing was proven at {MCP_MAX_REQUEST_ROWS} rows: {msg}"
                );
            }
            other => panic!("expected Pass with a caveat, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn row_limit_warns_rather_than_failing_on_an_empty_deployment() {
        // A fresh install before any import: nothing to probe, and that is not a fault.
        let url = capped_backend(0, usize::MAX).await;
        let outcome = row_limit_outcome(&client_for(&url)).await;
        assert!(
            matches!(outcome, Outcome::Warn(_)),
            "an empty deployment cannot be judged, got {outcome:?}"
        );
    }

    #[test]
    fn row_limit_probes_the_table_the_mcp_tools_actually_query_first() {
        // completions gives coverage all the way to MCP_MAX_REQUEST_ROWS; cip_codes is
        // only the fallback for a deployment with no imported data. Reversing this would
        // silently shrink the check's reach on a fully populated backend.
        assert_eq!(ROW_LIMIT_PROBES[0].0, tables::COMPLETIONS);
        assert_eq!(ROW_LIMIT_PROBES[1].0, tables::CIP_CODES);
        assert!(
            u64::try_from(MCP_MAX_REQUEST_ROWS).expect("fits") > EXPECTED_CIP_CODES,
            "the fallback table is smaller than the request size, which is why the \
             small-table pass carries a caveat"
        );
    }
}
