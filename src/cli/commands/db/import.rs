//! `db import`: degree reports, one or many.

use super::{connect_or_exit, fail, runtime_or_exit, with_next_steps};
use crate::commands::one_line;
use nu_analytics::config::Config;
use nu_analytics::core::untrusted::write_result;
use nu_analytics::database::import::{execute_import, ImportOptions, ImportOutcome, ImportResult};
use nu_analytics::database::DbClient;

/// Run `db import`: load degree report(s) into the normalized program tables.
///
/// Expands any directory arguments to their report files, connects to the
/// database (printing login guidance if unauthenticated), then imports each
/// file. A single file prints a detailed outcome and exits non-zero on a
/// blocked result; a batch isolates per-file failures to `import_failures.log`
/// and prints a final summary.
pub(super) fn run_import(config: &Config, files: &[std::path::PathBuf], opts: &ImportOptions) {
    let inputs = collect_import_inputs(files);
    if inputs.is_empty() {
        eprintln!("✗ No degree report files to import.");
        eprintln!("  Pass one or more *.json report files, or a directory containing them.");
        std::process::exit(1);
    }

    let rt = runtime_or_exit();

    let client = connect_or_exit(&rt, config);

    let dry = if opts.dry_run { " (dry-run)" } else { "" };

    if inputs.len() == 1 {
        run_import_single(&rt, &client, &inputs[0], opts, dry);
    } else {
        run_import_batch(&rt, &client, &inputs, opts, dry);
    }
}

/// Import a single file with full diagnostics; exit non-zero when the import is
/// blocked (rejected / ambiguous / needs-confirmation) or a transport error
/// occurs.
fn run_import_single(
    rt: &tokio::runtime::Runtime,
    client: &DbClient,
    path: &std::path::Path,
    opts: &ImportOptions,
    dry: &str,
) {
    let text = match std::fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) => fail(&format!("Cannot read {}: {e}", path.display())),
    };

    match rt.block_on(execute_import(client, &text, opts)) {
        Ok(outcome) => {
            print_import_outcome(path, &outcome, dry);
            if blocked_reason(&outcome.result).is_some() {
                std::process::exit(1);
            }
        }
        Err(e) => {
            let e = with_next_steps(&e, client.endpoint());
            fail(&format!("Import failed for {}: {e}", path.display()))
        }
    }
}

/// Running tally of batch outcomes by class.
#[derive(Default)]
struct ImportTally {
    /// Analysis runs stored, whatever happened to the program.
    runs: usize,
    created: usize,
    updated: usize,
    skipped: usize,
    needs_confirmation: usize,
    ambiguous: usize,
    rejected: usize,
    errors: usize,
}

/// Import many files with per-file isolation: a read/parse/transport error on
/// one file is logged and the run continues. A file that failed or was blocked is written
/// to `import_failures.log` with the reason; a one-line progress is printed per file plus
/// a final summary. Exits non-zero when any file was not imported.
fn run_import_batch(
    rt: &tokio::runtime::Runtime,
    client: &DbClient,
    inputs: &[std::path::PathBuf],
    opts: &ImportOptions,
    dry: &str,
) {
    let total = inputs.len();
    println!("Importing {total} report(s){dry}…");

    let mut tally = ImportTally::default();
    let mut failures: Vec<(std::path::PathBuf, String)> = Vec::new();
    // Those of the first failure: one that is of the backend is that of every file.
    let mut next_steps: Option<Vec<String>> = None;

    for (idx, path) in inputs.iter().enumerate() {
        let label = format!("[{}/{total}] {}", idx + 1, path.display());
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) => {
                tally.errors += 1;
                failures.push((path.clone(), format!("read error: {e}")));
                println!("  ✗ {label}: read error: {e}");
                continue;
            }
        };
        match rt.block_on(execute_import(client, &text, opts)) {
            Ok(outcome) => {
                tally_outcome(&mut tally, &outcome);
                let marker = outcome_marker(&outcome.result);
                let result = result_label(&outcome.result);
                if let Some(reason) = blocked_reason(&outcome.result) {
                    let reason = one_line(&reason);
                    println!("  {marker} {label}: {result}: {reason}");
                    failures.push((path.clone(), format!("{result}: {reason}")));
                } else {
                    println!("  {marker} {label}: {result}");
                }
            }
            Err(e) => {
                tally.errors += 1;
                failures.push((path.clone(), e.to_string()));
                println!("  ✗ {label}: {e}");
                next_steps.get_or_insert_with(|| e.next_steps(client.endpoint()));
            }
        }
    }

    print_import_summary(&tally, total, dry, &opts.variant);
    write_import_failures(&failures);
    for step in next_steps.iter().flatten() {
        eprintln!("  {step}");
    }
    if !failures.is_empty() {
        std::process::exit(1);
    }
}

/// Expand `files` into a flat list of report files. A directory is expanded to
/// its `*_report.json` files, falling back to `*.json` when none match. A plain
/// file path is taken verbatim. Missing paths are warned about and skipped.
fn collect_import_inputs(files: &[std::path::PathBuf]) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    for path in files {
        if path.is_dir() {
            let expanded = collect_dir_reports(path);
            if expanded.is_empty() {
                eprintln!("⚠ No *.json report files found in {}", path.display());
            }
            out.extend(expanded);
        } else if path.exists() {
            out.push(path.clone());
        } else {
            eprintln!("⚠ Skipping missing path: {}", path.display());
        }
    }
    out
}

/// List the report files directly under `dir`: `*_report.json` if any exist,
/// otherwise every `*.json`. Results are sorted for a deterministic order.
fn collect_dir_reports(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let json: Vec<std::path::PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.is_file()
                && p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        })
        .collect();
    let mut reports: Vec<std::path::PathBuf> = json
        .iter()
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.ends_with("_report.json"))
        })
        .cloned()
        .collect();
    if reports.is_empty() {
        reports = json;
    }
    reports.sort();
    reports
}

/// Why an import left the program unwritten and needs the user, or `None` when it did not.
fn blocked_reason(result: &ImportResult) -> Option<String> {
    match result {
        ImportResult::NeedsConfirmation(reason) => Some(reason.clone()),
        ImportResult::Rejected(reasons) => Some(reasons.join("; ")),
        ImportResult::InstitutionAmbiguous(candidates) => Some(format!(
            "the institution name matches {} institutions; pass --unitid",
            candidates.len()
        )),
        ImportResult::Created | ImportResult::Updated | ImportResult::Skipped => None,
    }
}

/// The `✓`/`⚠`/`✗` status marker for a result class.
const fn outcome_marker(result: &ImportResult) -> &'static str {
    match result {
        ImportResult::Created | ImportResult::Updated => "✓",
        ImportResult::Skipped => "ℹ",
        ImportResult::NeedsConfirmation(_) | ImportResult::InstitutionAmbiguous(_) => "⚠",
        ImportResult::Rejected(_) => "✗",
    }
}

/// A result as the terminal names it.
fn result_label(result: &ImportResult) -> String {
    result.tag().replace('_', " ")
}

/// Add one file's outcome to the batch tally.
fn tally_outcome(tally: &mut ImportTally, outcome: &ImportOutcome) {
    tally.runs += usize::from(outcome.run_written);
    match &outcome.result {
        ImportResult::Created => tally.created += 1,
        ImportResult::Updated => tally.updated += 1,
        ImportResult::Skipped => tally.skipped += 1,
        ImportResult::NeedsConfirmation(_) => tally.needs_confirmation += 1,
        ImportResult::InstitutionAmbiguous(_) => tally.ambiguous += 1,
        ImportResult::Rejected(_) => tally.rejected += 1,
    }
}

/// How an import names its institution: the name, then how it was keyed.
fn institution_label(name: Option<&str>, unitid: Option<i32>, reference: Option<&str>) -> String {
    match (name, unitid, reference) {
        // A non-US institution: keyed on its ref, never IPEDS-resolved.
        (Some(name), _, Some(reference)) => format!("{name} ({reference})"),
        (None, _, Some(reference)) => format!("({reference})"),
        (Some(name), Some(u), None) => format!("{name} (unitid {u})"),
        (Some(name), None, None) => format!("{name} (unresolved)"),
        (None, Some(u), None) => format!("(unitid {u})"),
        (None, None, None) => "(unresolved)".to_string(),
    }
}

/// Print the detailed outcome of a single import (result, resolved unit id,
/// row counts, conversion warnings, messages, and guidance when blocked).
fn print_import_outcome(path: &std::path::Path, outcome: &ImportOutcome, dry: &str) {
    println!(
        "{} {}: {}{dry}",
        outcome_marker(&outcome.result),
        path.display(),
        result_label(&outcome.result)
    );
    let institution = institution_label(
        outcome.institution.as_deref(),
        outcome.resolved_unitid,
        outcome.institution_ref.as_deref(),
    );
    println!("  institution:    {}", one_line(&institution));
    // Empty when the options were refused before a key could be computed.
    let key = if outcome.program_key.is_empty() {
        "(not computed)"
    } else {
        &outcome.program_key
    };
    println!("  program_key:    {}", one_line(key));
    println!("  variant:        {}", outcome.variant);
    // On the ambiguous path nothing is built (resolution stops early), so the
    // analysis/row counts would be meaningless — skip them; the candidate list
    // printed below is the actionable part.
    if !matches!(outcome.result, ImportResult::InstitutionAmbiguous(_)) {
        if outcome.run_written {
            match (outcome.variations_run, outcome.sample_type.as_deref()) {
                (Some(v), Some(s)) => println!(
                    "  analysis:       {v} variations ({s}), {} sample plans",
                    outcome.plans_written
                ),
                (Some(v), None) => {
                    println!(
                        "  analysis:       {v} variations, {} sample plans",
                        outcome.plans_written
                    );
                }
                _ => println!("  analysis:       {} sample plans", outcome.plans_written),
            }
        } else if outcome.variations_run.is_some() {
            println!("  analysis:       not stored");
        } else {
            println!("  analysis:       none (no metrics in upload)");
        }
        println!(
            "  rows:           {} courses, {} requirements, {} course-metrics",
            outcome.courses_written, outcome.requirements_written, outcome.course_metrics_written
        );
    }

    if !outcome.conversion_warnings.is_empty() {
        println!("  conversion warnings:");
        for w in &outcome.conversion_warnings {
            println!("    • {}", one_line(w));
        }
    }
    if !outcome.messages.is_empty() {
        println!("  messages:");
        for m in &outcome.messages {
            println!("    • {}", one_line(m));
        }
    }

    print_blocked_guidance(&outcome.result);
}

/// Print actionable guidance for a blocked result (rejected / ambiguous /
/// needs-confirmation); no-op for create/update/skip.
fn print_blocked_guidance(result: &ImportResult) {
    match result {
        ImportResult::Rejected(errors) => {
            eprintln!("  ✗ report rejected:");
            for e in errors {
                eprintln!("    • {}", one_line(e));
            }
        }
        ImportResult::InstitutionAmbiguous(candidates) => {
            eprintln!(
                "  ⚠ institution name matched multiple institutions — re-run with --unitid <N>:"
            );
            for (unitid, name) in candidates {
                eprintln!("    • {unitid}  {}", one_line(name));
            }
        }
        ImportResult::NeedsConfirmation(reason) => {
            eprintln!("  ⚠ {}", one_line(reason));
            eprintln!("    re-run with --replace (unverified) or --force (verified) to overwrite");
        }
        ImportResult::Created | ImportResult::Updated | ImportResult::Skipped => {}
    }
}

/// Print the final batch summary line(s).
///
/// `variant` is the run label. A non-`full` import attaches a run and leaves an existing
/// program alone, so for one the runs are the result and the program counters, which read
/// `0 created, 1088 skipped` on a complete success, are secondary.
fn print_import_summary(tally: &ImportTally, total: usize, dry: &str, variant: &str) {
    if !variant.eq_ignore_ascii_case(nu_analytics::core::database::variants::FULL) {
        println!(
            "✓ attached {} `{variant}` run(s) from {total} file(s){dry}; the programs:",
            tally.runs
        );
    }
    println!(
        "✓ imported {created} created, {updated} updated, {skipped} skipped of {total}{dry}",
        created = tally.created,
        updated = tally.updated,
        skipped = tally.skipped,
    );
    let attention = tally.needs_confirmation + tally.ambiguous + tally.rejected + tally.errors;
    if attention > 0 {
        println!(
            "  ⚠ {} needs-confirmation, {} ambiguous, {} rejected, {} error(s)",
            tally.needs_confirmation, tally.ambiguous, tally.rejected, tally.errors
        );
    }
}

/// Write batch failures to `import_failures.log` in the current directory
/// (one `path<TAB>reason` line each). No-op when there are no failures.
fn write_import_failures(failures: &[(std::path::PathBuf, String)]) {
    use std::fmt::Write as _;

    if failures.is_empty() {
        return;
    }
    let mut body = String::new();
    for (path, reason) in failures {
        let _ = writeln!(body, "{}\t{reason}", path.display());
    }
    let log = std::path::Path::new("import_failures.log");
    match write_result(log, body) {
        Ok(()) => println!("  failures listed in {}", log.display()),
        Err(e) => eprintln!("  ⚠ the failures could not be written: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_institution_label_prefers_the_intl_ref_over_a_unitid() {
        for (name, unitid, reference, want) in [
            (
                Some("U of T"),
                Some(1),
                Some("ca:u-of-t"),
                "U of T (ca:u-of-t)",
            ),
            (None, None, Some("ca:u-of-t"), "(ca:u-of-t)"),
            (Some("NEU"), Some(167_358), None, "NEU (unitid 167358)"),
            (Some("NEU"), None, None, "NEU (unresolved)"),
            (None, Some(167_358), None, "(unitid 167358)"),
            (None, None, None, "(unresolved)"),
        ] {
            assert_eq!(institution_label(name, unitid, reference), want);
        }
    }
}
