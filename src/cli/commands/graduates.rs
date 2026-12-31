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

/// The graduates of the degree in each of `files`, at `school`. Prints an error and exits when
/// they cannot be looked up. A file that cannot be read is left out: its analysis says why.
pub fn of_files(
    files: &[&Path],
    school: AtSchool,
    config: &Config,
) -> HashMap<PathBuf, GraduatesAnswer> {
    let rt = super::db::runtime_or_exit();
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
        .map(|(file, _)| format!("  • {}", shown(file)))
        .collect();
    if !unplaced.is_empty() {
        eprintln!(
            "✗ {}\n{}",
            explained(&GraduatesError::NoSchool, client.endpoint()),
            unplaced.join("\n")
        );
        process::exit(1);
    }
    let several = degrees.len() > 1;
    if several {
        eprintln!("Looking up the graduates of {} programs…", degrees.len());
    }
    let found = degrees.into_iter().map(|(file, degree)| {
        let of_file = several.then(|| shown(&file));
        let answer = look_up(&rt, &client, (&degree, None), school, of_file.as_deref());
        (file, answer)
    });
    found.collect()
}

/// A path as text for the terminal.
fn shown(file: &Path) -> String {
    super::one_line(&file.display().to_string())
}

/// Prints an error and exits when a school's code was given without the `=` sign, which makes it
/// one of the `files`.
pub fn refuse_a_code_among(files: &[PathBuf], school: AtSchool) {
    if let Some(code) = code_among(files).filter(|_| school == AtSchool::Own) {
        eprintln!(
            "✗ there is no file {code}. A school's code needs the = sign: \
             --include-demographics={code}"
        );
        process::exit(1);
    }
}

/// The name of a file that is not there and looks like a school's code.
fn code_among(files: &[PathBuf]) -> Option<&str> {
    let names = files.iter().filter(|file| !file.exists());
    let mut names = names.filter_map(|file| file.to_str());
    names.find(|name| name.len() == 6 && name.bytes().all(|letter| letter.is_ascii_digit()))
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
    look_up(rt, client, (degree, program_key), school, None)
}

/// [`of_degree`], with an error naming the `file` when it is one of several.
fn look_up(
    rt: &tokio::runtime::Runtime,
    client: &DbClient,
    (degree, program_key): (&Degree, Option<&str>),
    school: AtSchool,
    file: Option<&str>,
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
            let file = file.map_or_else(String::new, |file| format!("{file}: "));
            let why = explained(&error, client.endpoint());
            super::db::fail(&format!("{file}{why}"))
        }
    }
}

/// An error with what to do about it, from the backend at `endpoint`.
fn explained(error: &GraduatesError, endpoint: &str) -> String {
    match error {
        GraduatesError::NoSchool => format!("{error}. {GIVE_A_CODE}"),
        GraduatesError::Backend(e) => format!(
            "reading the graduates: {}",
            super::db::with_next_steps(e, endpoint)
        ),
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
    fn a_code_given_as_a_file_is_noticed() {
        let files = |names: &[&str]| names.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert_eq!(code_among(&files(&["a.yaml", "126818"])), Some("126818"));
        assert_eq!(code_among(&files(&["a.yaml", "2024", "126818.json"])), None);
    }

    #[test]
    fn a_missing_school_says_how_to_give_and_to_find_one() {
        let said = explained(&GraduatesError::NoSchool, "");
        assert!(said.contains("--include-demographics=UNITID"), "{said}");
        assert!(
            said.contains("nuanalytics db query schools --name"),
            "{said}"
        );
        let said = explained(&GraduatesError::NoSuchSchool(7), "");
        assert!(
            said.contains("IPEDS code 7") && said.contains("db query schools"),
            "{said}"
        );
    }
}
