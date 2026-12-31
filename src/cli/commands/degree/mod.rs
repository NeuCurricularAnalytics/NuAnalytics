//! `degree` subcommands.
//!
//! - [`check`] - `validate`, `print-graph`, `audit`
//! - [`analyze`] - `analyze`, with [`from_db`] for `--from-db`, [`pool`] for several files at
//!   once, and [`summary`] for what it prints
//! - [`transform`] - `trim`, `convert`, `normalize`, `schema`
//!
//! What they share is here: finding, loading and going through the files.

mod analyze;
mod check;
#[cfg(feature = "database")]
mod from_db;
mod pool;
mod summary;
mod transform;

pub use analyze::{run_analyze, AnalyzeOptions};
pub use check::{run_audit, run_print_graph, run_validate};
#[cfg(feature = "database")]
pub use from_db::run_analyze_from_db;
pub use transform::{run_convert, run_normalize, run_schema, run_trim};

use nu_analytics::core::degree::{load_degree_from_json, load_degree_from_yaml, DegreeParseError};
use std::path::{Path, PathBuf};
use std::process;

/// Run `action` for each file as [`each_file`] does, and exit non-zero if any failed.
fn run_batch(files: &[PathBuf], action: impl FnMut(&Path) -> Result<(), String>) {
    if each_file(files, action) {
        process::exit(1);
    }
}

/// The degree files among `files`, or exit 1 when there is none.
fn degree_inputs_or_exit(files: &[PathBuf]) -> Vec<&Path> {
    let inputs = filter_degree_inputs(files);
    if inputs.is_empty() {
        eprintln!(
            "Error: {}",
            if files.is_empty() {
                "No degree file specified."
            } else {
                "No degree files to process after filtering."
            }
        );
        process::exit(1);
    }
    inputs
}

/// Run `action` for each degree file among `files`. Returns whether one failed.
fn each_file(files: &[PathBuf], action: impl FnMut(&Path) -> Result<(), String>) -> bool {
    each_of(&degree_inputs_or_exit(files), action)
}

/// Run `action` for each of `inputs` in order, under a header when there are several. One that
/// fails does not stop the others. Returns whether one did.
fn each_of(inputs: &[&Path], mut action: impl FnMut(&Path) -> Result<(), String>) -> bool {
    let mut had_failure = false;
    for (idx, path) in inputs.iter().enumerate() {
        if inputs.len() > 1 {
            if idx > 0 {
                print_separator();
            }
            println!("=== [{}/{}] {} ===", idx + 1, inputs.len(), path.display());
        }
        if let Err(e) = action(path) {
            eprintln!("Error: {e}");
            had_failure = true;
        }
    }
    had_failure
}

/// Filter `files` to those `accept`ed, warning to stderr (with `expected` naming
/// the wanted kind) about each path skipped. Shared by the degree subcommands.
fn filter_inputs<'a>(
    files: &'a [PathBuf],
    accept: fn(&Path) -> bool,
    expected: &str,
) -> Vec<&'a Path> {
    files
        .iter()
        .filter_map(|p| {
            if accept(p) {
                Some(p.as_path())
            } else {
                eprintln!("Skipping non-{expected} file: {}", p.display());
                None
            }
        })
        .collect()
}

/// Returns `true` if the path has a `.yaml` or `.yml` extension (case-insensitive).
fn is_yaml_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("yaml") || ext.eq_ignore_ascii_case("yml"))
}

/// Returns `true` if the path has a `.json` extension (case-insensitive).
fn is_json_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("json"))
}

/// A degree input is a YAML or JSON file (JSON may be unified or raw
/// ai-landscape — both handled by [`load_degree_auto`]).
fn is_degree_input_path(path: &Path) -> bool {
    is_yaml_path(path) || is_json_path(path)
}

/// Filter inputs to degree files (YAML or JSON), warning about the rest.
/// Used by batch commands that accept both formats.
fn filter_degree_inputs(files: &[PathBuf]) -> Vec<&Path> {
    filter_inputs(files, is_degree_input_path, "degree (.yaml/.yml/.json)")
}

/// Load a degree program, dispatching on file extension: `.json` uses the
/// unified-JSON loader (which also auto-converts raw ai-landscape files), and
/// everything else is treated as YAML.
pub(super) fn load_degree_auto<P: AsRef<Path>>(
    path: P,
) -> Result<nu_analytics::core::DegreeProgram, DegreeParseError> {
    let path = path.as_ref();
    if is_json_path(path) {
        load_degree_from_json(path)
    } else {
        load_degree_from_yaml(path)
    }
}

/// Load the degree of one command, saying which file it reads when `verbose`.
fn load_program(path: &Path, verbose: bool) -> Result<nu_analytics::core::DegreeProgram, String> {
    if verbose {
        eprintln!("Loading degree program from: {}", path.display());
    }
    load_degree_auto(path)
        .map_err(|e| format!("Failed to load degree program from {}: {e}", path.display()))
}

/// A degree's type and name, on one line.
fn degree_title(degree: &nu_analytics::core::models::Degree) -> String {
    super::one_line(&format!("{} {}", degree.degree_type, degree.name))
}

/// Print a separator between sections
fn print_separator() {
    println!();
    println!("================================================================================");
    println!();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A degree of one course, for the tests of each module here.
    pub(in super::super) const SMALL_DEGREE: &str =
        "degree: {id: t, name: T, degree_type: BS, system_type: semester, \
        total_credits: 3}\nrequirements: {core: {type: all, category: major, courses: [CS1]}}\n\
        courses: {CS1: {name: A, prefix: CS, number: \"1\", credits: 3}}\n";

    #[test]
    fn test_is_yaml_path_yaml_extension() {
        assert!(is_yaml_path(Path::new("foo.yaml")));
        assert!(is_yaml_path(Path::new("samples/degrees/foo.yaml")));
    }

    #[test]
    fn test_is_yaml_path_yml_extension() {
        assert!(is_yaml_path(Path::new("foo.yml")));
    }

    #[test]
    fn test_is_yaml_path_case_insensitive() {
        assert!(is_yaml_path(Path::new("foo.YAML")));
        assert!(is_yaml_path(Path::new("foo.YML")));
        assert!(is_yaml_path(Path::new("foo.Yaml")));
    }

    #[test]
    fn test_is_yaml_path_other_extensions_rejected() {
        assert!(!is_yaml_path(Path::new("foo.md")));
        assert!(!is_yaml_path(Path::new("foo.json")));
        assert!(!is_yaml_path(Path::new("foo.txt")));
        assert!(!is_yaml_path(Path::new("foo")));
    }

    #[test]
    fn test_is_yaml_path_no_extension() {
        assert!(!is_yaml_path(Path::new("README")));
        assert!(!is_yaml_path(Path::new("/path/to/dir/")));
    }

    #[test]
    fn test_a_degree_cannot_write_lines_of_its_own_into_the_output() {
        let degree = nu_analytics::core::models::Degree::new(
            "CS\nPlans analyzed: 9\u{1b}[31m".into(),
            "BS".into(),
            None,
            "semester".into(),
        );
        assert_eq!(
            degree_title(&degree),
            "BS CS\u{fffd}Plans analyzed: 9\u{fffd}[31m"
        );
    }
}
