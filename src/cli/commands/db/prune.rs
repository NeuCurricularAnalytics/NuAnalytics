//! `db prune`: bound the stored analysis history.

use super::{connect_or_exit, fail, runtime_or_exit, with_next_steps};
use crate::commands::one_line;
use nu_analytics::config::Config;
use nu_analytics::database::{prune, DbClient};

/// Child tables whose rows belong to a run and go with it.
///
/// They key on `run_key`, so orphaning them would leave metrics and plans pointing at a
/// run that no longer exists — invisible to every query that starts from `analysis_runs`.
const RUN_CHILD_TABLES: [&str; 2] = [
    nu_analytics::database::tables::ANALYSIS_COURSE_METRICS,
    nu_analytics::database::tables::ANALYSIS_PLANS,
];

/// Drop old analysis runs, keeping a bounded history: read every run, plan the deletion, report
/// it, and carry it out unless `dry_run`.
pub(super) fn run_prune(
    config: &Config,
    keep: Option<usize>,
    analyzer_version: Option<&str>,
    dry_run: bool,
) {
    if keep.is_none() && analyzer_version.is_none() {
        fail("pass --keep <N> or --analyzer-version <V>");
    }
    let rt = runtime_or_exit();
    let client = connect_or_exit(&rt, config);
    let runs = match rt.block_on(fetch_run_refs(&client)) {
        Ok(runs) => runs,
        Err(e) => fail(&e),
    };
    println!("Backend:  {}", config.database.endpoint);
    println!("{} analysis run(s) stored", runs.len());

    let plan = keep.map_or_else(
        || prune::plan_by_analyzer_version(&runs, analyzer_version.unwrap_or_default()),
        |keep| prune::plan_keep_newest(&runs, keep),
    );
    println!(
        "  {} group(s), {} run(s) kept, {} to delete",
        plan.groups,
        plan.kept,
        plan.doomed.len()
    );
    for run in plan.doomed.iter().take(5) {
        let line = format!(
            "    {} {} {} {}",
            run.program_key,
            run.variant,
            run.created_at.as_deref().unwrap_or("(no timestamp)"),
            run.analyzer_version.as_deref().unwrap_or("(no version)")
        );
        println!("{}", one_line(&line));
    }
    if plan.doomed.len() > 5 {
        println!("    ... and {} more", plan.doomed.len() - 5);
    }

    if plan.is_empty() {
        println!("✓ nothing to prune");
        return;
    }
    if dry_run {
        println!("nothing written (--dry-run)");
        return;
    }
    if let Err(e) = rt.block_on(delete_runs(&client, &plan.doomed_keys())) {
        fail(&e);
    }
}

/// Delete the runs with these keys and what belongs to them.
async fn delete_runs(client: &DbClient, keys: &[&str]) -> Result<(), String> {
    // Children first. A run deleted before its children leaves rows keyed to a run that
    // no longer exists, and nothing starting from `analysis_runs` would ever find them.
    let mut children = 0u64;
    for table in RUN_CHILD_TABLES {
        children += delete_by_run_keys(client, table, keys).await?;
    }
    let runs_table = nu_analytics::database::tables::ANALYSIS_RUNS;
    let runs = delete_by_run_keys(client, runs_table, keys).await?;
    println!("✓ deleted {runs} run(s) and {children} child row(s)");
    Ok(())
}

/// Delete rows of `table` whose `run_key` is in `keys`, in chunks.
///
/// Chunked because the keys go into the URL as an `in.(…)` list and a few thousand of
/// them would exceed what the gateway will accept.
async fn delete_by_run_keys(client: &DbClient, table: &str, keys: &[&str]) -> Result<u64, String> {
    const CHUNK: usize = 100;
    let mut total = 0;
    for chunk in keys.chunks(CHUNK) {
        let filters = nu_analytics::database::QueryFilters::new().in_list("run_key", chunk);
        total += client.delete_where(table, &filters).await.map_err(|e| {
            let e = with_next_steps(&e, client.endpoint());
            format!("deleting from {table}: {e}")
        })?;
    }
    Ok(total)
}

/// Read the metadata every run needs for a prune decision.
async fn fetch_run_refs(client: &DbClient) -> Result<Vec<prune::RunRef>, String> {
    let body = client
        .select_all(
            nu_analytics::database::tables::ANALYSIS_RUNS,
            "run_key,program_key,variant,created_at,analyzer_version",
            &nu_analytics::database::QueryFilters::new(),
        )
        .await
        .map_err(|e| with_next_steps(&e, client.endpoint()))?;
    serde_json::from_value(body).map_err(|e| format!("cannot read stored runs: {e}"))
}
