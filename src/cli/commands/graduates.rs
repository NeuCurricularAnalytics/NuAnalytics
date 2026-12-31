//! `--include-demographics`: who graduates from a program, looked up before its report is made.
//!
//! Everything that can be wrong with the request is said before the analysis starts: no
//! database, no school, a code that no school has.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process;

use nu_analytics::config::Config;
use nu_analytics::core::models::Degree;
use nu_analytics::core::query::graduates::{self, AtSchool, GraduatesError};
use nu_analytics::core::report::graduates_section::GraduatesAnswer;
use nu_analytics::database::DbClient;

/// How to say which school it is, where the degree does not.
const GIVE_A_CODE: &str = "Give the code with --include-demographics=UNITID.";

/// The graduates of the degree in each of `files`, at `school`. Prints an error and exits when they cannot be looked up. A file that cannot be
/// read is left out: its analysis says why.
pub fn of_files(
    files: &[&Path],
    school: AtSchool,
    config: &Config,
) -> HashMap<PathBuf, GraduatesAnswer> {
    let Some(rt) = super::db::make_runtime() else {
        process::exit(1);
    };
    let client = super::db::connect_or_exit(&rt, config);
    let degrees = files.iter().filter_map(|file| {
        let program = super::degree::load_degree_auto(file).ok()?;
        Some((file.to_path_buf(), program.degree))
    });
    let degrees: Vec<(PathBuf, Degree)> = degrees.collect();
    // Those without a school are all named, and not one at each try.
    let unplaced = degrees.iter().filter(|(_, degree)| {
        school == AtSchool::Own && degree.unitid.is_none() && degree.institution_ref.is_none()
    });
    let unplaced: Vec<String> = unplaced
        .map(|(file, _)| format!("  • {}", super::one_line(&file.display().to_string())))
        .collect();
    if !unplaced.is_empty() {
        eprintln!(
            "✗ {}\n{}",
            explained(&GraduatesError::NoSchool),
            unplaced.join("\n")
        );
        process::exit(1);
    }
    if degrees.len() > 1 {
        eprintln!("Looking up the graduates of {} programs…", degrees.len());
    }
    let found = degrees.into_iter().map(|(file, degree)| {
        let answer = of_degree(&rt, &client, &degree, school, None);
        (file, answer)
    });
    found.collect()
}

/// The graduates of one `degree`, which is stored under `program_key` when that is given. Prints an
/// error and exits when they cannot be looked up.
pub fn of_degree(
    rt: &tokio::runtime::Runtime,
    client: &DbClient,
    degree: &Degree,
    school: AtSchool,
    program_key: Option<&str>,
) -> GraduatesAnswer {
    match rt.block_on(graduates::for_degree(client, degree, school, program_key)) {
        Ok(asked) => {
            if let Some(warning) = asked.warning {
                let name = super::one_line(&degree.name);
                eprintln!("⚠ {name}: {}", super::one_line(&warning));
            }
            asked.answer
        }
        Err(error) => {
            eprintln!("✗ {}", explained(&error));
            process::exit(1);
        }
    }
}

/// An error with what to do about it.
fn explained(error: &GraduatesError) -> String {
    match error {
        GraduatesError::NoSchool => format!("{error}. {GIVE_A_CODE}"),
        other => super::one_line(&other.to_string()),
    }
}

/// What the pool that started this process looked up for its one file.
pub fn from_pool(files: &[PathBuf]) -> HashMap<PathBuf, GraduatesAnswer> {
    let answer = serde_json::from_reader(std::io::stdin().lock());
    match (files, answer) {
        ([file], Ok(answer)) => HashMap::from([(file.clone(), answer)]),
        (_, answer) => {
            eprintln!("✗ the graduates did not arrive: {:?}", answer.err());
            process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_missing_school_says_how_to_give_and_to_find_one() {
        let said = explained(&GraduatesError::NoSchool);
        assert!(said.contains("--include-demographics=UNITID"), "{said}");
        assert!(
            said.contains("nuanalytics db query schools --name"),
            "{said}"
        );
        let said = explained(&GraduatesError::NoSuchSchool(7));
        assert!(
            said.contains("IPEDS code 7") && said.contains("db query schools"),
            "{said}"
        );
    }
}
