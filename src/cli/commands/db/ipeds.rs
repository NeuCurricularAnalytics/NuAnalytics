//! `db ipeds-import`: institutions and completions from the survey files.

use super::{connect_or_exit, fail, runtime_or_exit};
use nu_analytics::config::Config;
use nu_analytics::database::ipeds;

/// Resolve IPEDS file paths, preferring auto-detection from `dir` over explicit paths.
///
/// When `dir` is provided, searches it for the given year's files and no other's: every row
/// is stored under `year`, so a file from another year would be stored under the wrong one.
/// Falls back to the explicitly supplied paths when `dir` is `None`.
fn resolve_ipeds_paths(
    dir: Option<&std::path::Path>,
    institutions_path: Option<std::path::PathBuf>,
    completions_path: Option<std::path::PathBuf>,
    year: u16,
) -> (Option<std::path::PathBuf>, Option<std::path::PathBuf>) {
    dir.map_or((institutions_path, completions_path), |d| {
        (
            auto_detect_file(d, &[&format!("HD{year}.csv"), &format!("HD{year}.zip")]),
            auto_detect_file(
                d,
                &[
                    // The revised release, preferred here as it is inside an archive.
                    &format!("C{year}_A_RV.csv"),
                    &format!("C{year}_A.csv"),
                    &format!("C{year}_A.zip"),
                ],
            ),
        )
    })
}

pub(super) fn run_ipeds_import(
    config: &Config,
    dir: Option<&std::path::Path>,
    institutions_path: Option<std::path::PathBuf>,
    completions_path: Option<std::path::PathBuf>,
    year: u16,
    force: bool,
) {
    let rt = runtime_or_exit();

    let client = connect_or_exit(&rt, config);

    let (inst_path, comp_path) =
        resolve_ipeds_paths(dir, institutions_path, completions_path, year);

    let mut institutions_failed = false;
    let mut completions_ok = false;
    let mut failures: Vec<String> = Vec::new();

    if let Some(path) = inst_path {
        // Checked before reading the file: the refusal is about what is already stored,
        // so there is no point decompressing a 1 MB archive to be told no.
        let newest = rt
            .block_on(client.newest_updated_year())
            .unwrap_or_else(|e| {
                eprintln!("  ℹ Could not read the newest stored year ({e}); not guarding");
                None
            });
        if let Some(refusal) = ipeds::downgrade_refusal(year, newest, force) {
            fail(&refusal);
        }
        println!("Importing institutions from {} ...", path.display());
        match rt.block_on(ipeds::ingest_institutions(&client, &path, year)) {
            Ok(stats) => println!(
                "  ✓ {} read, {} upserted, {} skipped",
                stats.rows_read, stats.rows_upserted, stats.rows_skipped
            ),
            Err(e) => {
                eprintln!("  ✗ Institutions import failed: {e}");
                institutions_failed = true;
                failures.push(format!("institutions ({}): {e}", path.display()));
            }
        }
    } else {
        println!("  ℹ Skipping institutions (no file provided or found)");
    }

    if let Some(path) = comp_path {
        println!("Importing completions from {} ...", path.display());
        println!("  (all CIP codes stored; query with CIP filter for CS vs all-programs)");
        match rt.block_on(ipeds::ingest_completions(&client, &path, year)) {
            Ok(stats) => {
                println!(
                    "  ✓ {} rows read, {} with a usable UNITID, {} upserted, {} skipped",
                    stats.rows_read, stats.rows_filtered, stats.rows_upserted, stats.rows_skipped
                );
                completions_ok = true;
            }
            Err(e) => {
                eprintln!("  ✗ Completions import failed: {e}");
                failures.push(format!("completions ({}): {e}", path.display()));
            }
        }
    } else {
        println!("  ℹ Skipping completions (no file provided or found)");
    }

    if failures.is_empty() {
        return;
    }

    // Exits non-zero so a batch loop over several years stops reporting success on a
    // half-finished import — the original symptom was 494 completions rows referencing
    // unitids that never made it into `institutions`.
    eprintln!();
    eprintln!("✗ IPEDS import for {year} did not complete:");
    for failure in &failures {
        eprintln!("  - {failure}");
    }
    if institutions_failed && completions_ok {
        eprintln!(
            "  Completions were written while institutions were not, so some rows now \
             reference unitids that are absent from `institutions`. Re-run the \
             institutions import for {year} before relying on joins."
        );
    }
    std::process::exit(1);
}

/// The first of `candidates` present in `dir`, matched case-insensitively: IPEDS ships
/// `hd2022.csv` and `hd2025.csv` lowercase but `HD2023.csv` and `HD2024.csv` uppercase, so
/// an exact-case lookup skipped whole years and reported "no file provided or found".
fn auto_detect_file(dir: &std::path::Path, candidates: &[&str]) -> Option<std::path::PathBuf> {
    let entries = directory_names(dir);
    candidates.iter().find_map(|candidate| {
        // The exact name first, where a directory holds the file in both cases.
        let exact = dir.join(candidate);
        if exact.exists() {
            return Some(exact);
        }
        entries
            .iter()
            .find(|name| name.eq_ignore_ascii_case(candidate))
            .map(|name| dir.join(name))
    })
}

/// File names in `dir`, sorted, for deterministic matching.
///
/// Sorted because `read_dir` order is arbitrary: with both `HD2023.csv` and `hd2023.csv`
/// present, an unsorted scan picks a different file from run to run.
fn directory_names(dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort_unstable();
    names
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(dir: &std::path::Path, name: &str) {
        std::fs::write(dir.join(name), b"UNITID\n").expect("write fixture");
    }

    #[test]
    fn test_auto_detect_file_matches_lowercase_ipeds_names() {
        // IPEDS ships hd2022.csv and hd2025.csv lowercase but HD2023.csv and HD2024.csv
        // uppercase; an exact-case lookup silently skipped the lowercase years and the
        // import reported "no file provided or found".
        let dir = tempfile::tempdir().expect("tempdir");
        touch(dir.path(), "hd2022.csv");

        let found = auto_detect_file(dir.path(), &["HD2022.csv", "HD2022.zip"])
            .expect("a lowercase IPEDS file must be found");
        assert_eq!(found.file_name().unwrap(), "hd2022.csv");

        touch(dir.path(), "Hd2024.ZIP");
        let found = auto_detect_file(dir.path(), &["HD2024.csv", "HD2024.zip"])
            .expect("case-insensitive zip match");
        assert_eq!(found.file_name().unwrap(), "Hd2024.ZIP");
    }

    #[test]
    fn test_resolve_ipeds_paths_never_takes_another_year() {
        // Every row is stored under `--year`, so a 2023 file must not stand in for 2025.
        let dir = tempfile::tempdir().expect("tempdir");
        touch(dir.path(), "HD2023.csv");
        touch(dir.path(), "C2023_A.csv");

        let names = |year| {
            let found: [_; 2] = resolve_ipeds_paths(Some(dir.path()), None, None, year).into();
            found.map(|p| p.map(|p| p.file_name().unwrap().to_string_lossy().into_owned()))
        };
        assert_eq!(names(2025), [None, None]);
        assert_eq!(
            names(2023),
            [Some("HD2023.csv".into()), Some("C2023_A.csv".into())]
        );
        touch(dir.path(), "c2023_a_rv.csv");
        assert_eq!(names(2023)[1], Some("c2023_a_rv.csv".into()), "revised");
    }

    #[test]
    fn test_auto_detect_file_is_deterministic_across_case_variants() {
        // read_dir order is arbitrary; with both cases present the same file must be
        // chosen every time rather than alternating between runs.
        let dir = tempfile::tempdir().expect("tempdir");
        touch(dir.path(), "Hd2022.csv");
        touch(dir.path(), "hd2022.csv");

        let first = auto_detect_file(dir.path(), &["HD2022.csv"]).expect("found");
        for _ in 0..20 {
            assert_eq!(
                auto_detect_file(dir.path(), &["HD2022.csv"]),
                Some(first.clone())
            );
        }
    }
}
