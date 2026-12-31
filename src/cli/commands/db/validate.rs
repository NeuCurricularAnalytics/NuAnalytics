//! `db validate`: compare stored data against the survey file it came from.

use super::{connect_or_exit, fail, runtime_or_exit, with_next_steps};
use crate::commands::one_line;
use nu_analytics::config::Config;
use nu_analytics::database::{validate, DatabaseError, DbClient};

/// Compare a local IPEDS file against the backend and print the disagreements.
pub(super) fn run_validate(config: &Config, file: &std::path::Path, year: u16) {
    let rt = runtime_or_exit();
    let client = connect_or_exit(&rt, config);
    match rt.block_on(do_validate(&client, file, year)) {
        Ok(verdict) if verdict.exit_code() == 0 => {}
        Ok(verdict) => std::process::exit(verdict.exit_code()),
        Err(e) => fail(&e),
    }
}

/// Read the file, fetch the backend, and report both checks.
///
/// # Errors
/// Returns a message when the file cannot be read or the backend cannot be reached.
/// A *disagreement* is not an error — it is the result, and it sets the exit code.
async fn do_validate(
    client: &DbClient,
    file: &std::path::Path,
    year: u16,
) -> Result<validate::Verdict, String> {
    let of_backend = |e: DatabaseError| with_next_steps(&e, client.endpoint());
    let kind = validate::survey_kind_of(file).map_err(|e| format!("{e}"))?;
    println!("File:     {}", file.display());
    println!("Survey:   {}", kind.label());
    println!("Backend:  {}", client.endpoint());
    println!();

    if kind == validate::SurveyKind::Completions {
        return validate_completions(client, file, year).await;
    }

    let from_file = validate::read_institutions(file, year).map_err(|e| format!("{e}"))?;
    let from_db = validate::fetch_institutions(client)
        .await
        .map_err(of_backend)?;

    let report = validate::diff_institutions(&from_file, &from_db);
    print_coverage(&report.coverage);
    println!();
    print_columns(&report);

    let provenance = validate::read_carnegie_candidates(file).map_err(|e| format!("{e}"))?;
    let wrong_source = report_provenance(&from_db, &provenance);

    let verdict = validate::institutions_verdict(&report, wrong_source);
    announce(&verdict, file);
    Ok(verdict)
}

/// Compare a completions file: exact row count, then values over a bounded sample.
async fn validate_completions(
    client: &DbClient,
    file: &std::path::Path,
    year: u16,
) -> Result<validate::Verdict, String> {
    let (rows_in_file, dropped_from_file, from_file) =
        validate::read_completions(file, year).map_err(|e| format!("{e}"))?;
    let unitids: std::collections::BTreeSet<i32> = from_file.keys().map(|k| k.unitid).collect();

    // `QueryFilters::in_list` drops an empty list, so an empty sample would fetch the
    // whole year unfiltered and then report it as rows the file does not contain.
    if unitids.is_empty() {
        return Err(format!(
            "no rows in {} could be keyed — the file is missing UNITID, CIPCODE, AWLEVEL \
             or MAJORNUM, so there is nothing to compare",
            file.display()
        ));
    }

    let of_backend = |e: DatabaseError| with_next_steps(&e, client.endpoint());
    let year_filter = nu_analytics::database::QueryFilters::new().eq("year", Some(year));
    let rows_in_db = client
        .count_rows_filtered(nu_analytics::database::tables::COMPLETIONS, &year_filter)
        .await
        .map_err(of_backend)?;
    let (dropped_from_db, from_db) = validate::fetch_completions(client, year, &unitids)
        .await
        .map_err(of_backend)?;

    let report = validate::diff_completions(
        (rows_in_file, rows_in_db),
        unitids.len(),
        (dropped_from_file, dropped_from_db),
        &from_file,
        &from_db,
    );

    println!("Rows for {year}");
    let marker = if report.counts_agree() { "✓" } else { "✗" };
    println!("  {marker} in file    {}", report.rows_in_file);
    println!("  {marker} in backend {}", report.rows_in_db);
    println!();
    println!(
        "Values  (sample: {} institutions, {} rows — the count above covers every row)",
        report.sampled_institutions, report.coverage.in_both
    );
    if report.coverage.missing_from_db > 0 {
        println!(
            "  ✗ {} sampled row(s) absent from the backend",
            report.coverage.missing_from_db
        );
    }
    if report.coverage.absent_from_file > 0 {
        println!(
            "  ✗ {} stored row(s) for sampled institutions are not in this file",
            report.coverage.absent_from_file
        );
    }
    if report.dropped_from_file > 0 || report.dropped_from_db > 0 {
        println!(
            "  ! {} file row(s) and {} stored row(s) could not be keyed — not checked",
            report.dropped_from_file, report.dropped_from_db
        );
    }
    for column in &report.columns {
        if column.mismatched == 0 {
            continue;
        }
        println!(
            "  ✗ {:<24} {} of {} differ",
            column.column, column.mismatched, column.compared
        );
        for m in &column.examples {
            let line = format!("      {}: file={} db={}", m.key, m.in_file, m.in_db);
            println!("{}", one_line(&line));
        }
    }
    if report.failing_columns() == 0 && report.coverage.in_both > 0 {
        println!(
            "  ✓ all {} columns match across the sample",
            report.columns.len()
        );
    }

    let verdict = validate::completions_verdict(&report);
    announce(&verdict, file);
    Ok(verdict)
}

/// Print the verdict. The exit code is set by the caller, not here.
fn announce(verdict: &validate::Verdict, file: &std::path::Path) {
    println!();
    match verdict {
        validate::Verdict::Clean => println!("✓ backend matches {}", file.display()),
        validate::Verdict::Inconclusive(reasons) => {
            println!("✗ inconclusive — nothing was actually checked:");
            for reason in reasons {
                println!("  - {reason}");
            }
        }
        validate::Verdict::Failed(reasons) => {
            println!("✗ mismatch:");
            for reason in reasons {
                println!("  - {reason}");
            }
        }
    }
}

/// Print how many rows each side had.
fn print_coverage(coverage: &validate::Coverage) {
    println!("Rows");
    println!("  compared            {}", coverage.in_both);
    let marker = if coverage.missing_from_db == 0 {
        "✓"
    } else {
        "✗"
    };
    println!(
        "  {marker} in file, not stored {}",
        coverage.missing_from_db
    );
    // Not a fault: `institutions` accumulates across survey years, so rows from earlier
    // years are expected to outlive the file being checked.
    println!(
        "  · stored, not in file {}  (institutions accumulate across survey years — \
         not a fault on its own)",
        coverage.absent_from_file
    );
}

/// Print the per-column comparison, worst first.
fn print_columns(report: &validate::FidelityReport) {
    println!("Columns");
    for column in &report.columns {
        if column.mismatched == 0 {
            println!("  ✓ {:<16} {} compared", column.column, column.compared);
            continue;
        }
        println!(
            "  ✗ {:<16} {} of {} differ ({:.1}%)",
            column.column,
            column.mismatched,
            column.compared,
            column.mismatch_rate()
        );
        for m in &column.examples {
            let line = format!("      unitid {}: file={} db={}", m.key, m.in_file, m.in_db);
            println!("{}", one_line(&line));
        }
    }
}

/// Print which source column the stored data agrees with. Returns `true` if it is the
/// wrong one.
fn report_provenance(
    from_db: &std::collections::BTreeMap<i32, nu_analytics::database::Institution>,
    candidates: &[validate::CandidateValues],
) -> bool {
    if candidates.len() < 2 {
        // One vintage in the file means nothing to confuse it with — but say so, or the
        // reader cannot tell the check from a skipped one.
        println!();
        println!("Provenance  · one Carnegie vintage in this file — nothing to attribute");
        return false;
    }
    let stored: std::collections::BTreeMap<i32, Option<i32>> = from_db
        .iter()
        .map(|(unitid, inst)| (*unitid, inst.carnegie_class))
        .collect();
    let report = validate::diff_provenance("carnegie_class", &stored, candidates);

    println!();
    println!(
        "Provenance  (carnegie_class — this file carries {} vintages)",
        candidates.len()
    );
    for c in &report.candidates {
        let marker = if c.is_exact() { "✓" } else { " " };
        println!(
            "  {marker} {:<10} {} of {} rows agree",
            c.source_column, c.agreements, c.compared
        );
    }
    match (report.sole_exact_match(), report.expected.as_deref()) {
        (Some(actual), Some(expected)) if report.is_wrong_source() => {
            println!(
                "  ✗ stored data came from {}, but the importer reads {expected} first",
                actual.source_column
            );
            println!("    Re-import this year to correct it.");
        }
        (Some(actual), _) => {
            println!(
                "  ✓ stored data came from {}, as intended",
                actual.source_column
            );
        }
        (None, _) => {
            // Either several candidates are identical in this file, or none matches
            // exactly — often because a *different* discrepancy is also in play. Neither
            // establishes a wrong source, so neither is reported as one. But if one
            // candidate clearly leads the expected column, say so: that is an
            // observation, and withholding it would hide the only evidence available.
            println!("  · no single column matches exactly — cannot attribute a source");
            if let Some((best, expected)) = report.best_beats_expected() {
                println!(
                    "  ! {} agrees with {} rows against {}'s {} — the stored data looks",
                    best.source_column,
                    best.agreements,
                    expected.source_column,
                    expected.agreements
                );
                println!(
                    "    like it came from {}. Re-import to settle it.",
                    best.source_column
                );
            }
        }
    }
    report.is_wrong_source()
}
