//! YAML degree parser
//!
//! Handles parsing degree program definitions from YAML strings or files.
//! Supports both file-based loading and string parsing for network sources.

use crate::core::models::degree::Requirement;
use crate::core::models::DegreeProgram;
use crate::core::prerequisite_parser::with_bundles_written_out;
use crate::core::untrusted::is_steering;
use std::path::Path;

use super::placeholder::PlaceholderSize;
use super::prerequisite_depth::check_prerequisite_depth;

/// Error type for degree YAML parsing.
#[derive(Debug)]
pub enum DegreeParseError {
    /// File I/O error.
    IoError(String),

    /// YAML parse error. `line` and `column` carry the structured location
    /// pulled from `serde_yaml::Error::location()` when available so callers
    /// can render source-context windows without re-grepping the message.
    /// Both are `None` for serialisation failures or whole-document errors
    /// the parser couldn't pin to a position.
    YamlError {
        /// Human-readable error message from `serde_yaml`.
        message: String,
        /// 1-indexed source line where the error was detected, when known.
        line: Option<usize>,
        /// 1-indexed source column, when known.
        column: Option<usize>,
    },

    /// JSON parse/serialize error (unified JSON or ai-landscape input).
    JsonError(String),
}

impl DegreeParseError {
    /// Construct a `YamlError` with no location info — used for serialise
    /// failures and synthetic errors that don't carry a source position.
    #[must_use]
    pub fn yaml_message(message: impl Into<String>) -> Self {
        Self::YamlError {
            message: message.into(),
            line: None,
            column: None,
        }
    }

    /// Construct a `JsonError` from a message.
    #[must_use]
    pub fn json_message(message: impl Into<String>) -> Self {
        Self::JsonError(message.into())
    }
}

impl std::fmt::Display for DegreeParseError {
    /// A message can quote the document, whose text could steer a terminal, so without the
    /// control characters.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (kind, message) = match self {
            Self::IoError(message) => ("IO", message),
            Self::YamlError { message, .. } => ("YAML Parse", message),
            Self::JsonError(message) => ("JSON Parse", message),
        };
        let message = message.replace(|c: char| is_steering(c) && c != '\n', "\u{fffd}");
        write!(f, "{kind} Error: {message}")
    }
}

impl std::error::Error for DegreeParseError {}

/// Parse a degree program from a YAML string
///
/// Use this function when you have YAML content from any source
/// (file, network, database, etc.)
///
/// # Arguments
/// * `yaml_content` - YAML string containing the degree definition
///
/// # Returns
/// A parsed `DegreeProgram` on success, or `DegreeParseError` on failure
///
/// # Errors
/// Returns an error if the YAML is invalid or doesn't match the expected schema
///
/// # Example
/// ```no_run
/// use nu_analytics::core::degree::parse_degree_yaml;
///
/// let yaml = r#"
/// degree:
///   name: BS Computer Science
///   degree_type: BS
///   system_type: semester
///   id: test-degree
///   institution: Test University
///   catalog_year: "2024-2025"
///   total_credits: 120
///   gpa_minimum: 2.0
///   allow_double_counting: false
/// requirements: {}
/// courses: {}
/// "#;
///
/// let program = parse_degree_yaml(yaml).unwrap();
/// assert_eq!(program.degree.id.unwrap(), "test-degree");
/// ```
pub fn parse_degree_yaml(yaml_content: &str) -> Result<DegreeProgram, DegreeParseError> {
    check_aliases(yaml_content).map_err(DegreeParseError::yaml_message)?;
    let program = serde_yaml::from_str::<DegreeProgram>(yaml_content).map_err(|e| {
        let location = e.location();
        DegreeParseError::YamlError {
            message: format!("Failed to parse YAML: {e}"),
            // serde_yaml's Location reports 1-indexed positions; surface them
            // unchanged so the caller-facing message matches what editors show.
            line: location.as_ref().map(serde_yaml::Location::line),
            column: location.as_ref().map(serde_yaml::Location::column),
        }
    })?;

    ready_to_use(program).map_err(DegreeParseError::yaml_message)
}

/// The most text that the aliases of a YAML file may stand for.
const MAX_ALIASED_TEXT: usize = 50_000_000;

/// Refuse a YAML file whose aliases (`*name`, which repeats what `&name` marks) could stand for
/// more than [`MAX_ALIASED_TEXT`]. Each is written out when the file is read: one list of 15,000
/// courses repeated 2,000 times took 1.7 GB for 97 KB.
///
/// It counts what looks like an alias, also in a comment, and takes each to repeat the whole file.
/// A file of 100 KB can have 500, and a degree has hardly any.
fn check_aliases(yaml: &str) -> Result<(), String> {
    if !yaml.contains('&') {
        return Ok(());
    }
    let mut before = ' ';
    let mut aliases = 0_usize;
    let mut letters = yaml.chars().peekable();
    while let Some(letter) = letters.next() {
        let starts = before.is_whitespace() || "[{,:-".contains(before);
        let is_named = letters
            .peek()
            .is_some_and(|next| next.is_alphanumeric() || *next == '_');
        aliases += usize::from(letter == '*' && starts && is_named);
        before = letter;
    }
    if aliases.saturating_mul(yaml.len()) > MAX_ALIASED_TEXT {
        return Err(format!(
            "the file has {aliases} YAML aliases (`*name`), too many for its size. Write out what \
             they repeat"
        ));
    }
    Ok(())
}

/// What a degree still needs once it is read, whatever its format was.
///
/// # Errors
/// The degree states what no degree has: see [`check_course_credits`], [`check_stated_credits`]
/// and [`check_prerequisite_depth`].
pub(super) fn ready_to_use(mut program: DegreeProgram) -> Result<DegreeProgram, String> {
    resolve_prerequisites(&mut program);
    settle_course_credits(&mut program);
    super::group_choice::expand_group_choices(&mut program);
    check_course_credits(&program)?;
    // After the choices are written out, as the degree is saved: what is read can be read
    // again.
    check_stated_credits(&program)?;
    check_prerequisite_depth(&program)?;
    Ok(program)
}

/// Refuse a course whose credits are negative or no number. A plan is filled up to the
/// degree's total, so a course of minus three billion credits asks for as many placeholders.
fn check_course_credits(program: &DegreeProgram) -> Result<(), String> {
    let impossible = |credits: f32| !credits.is_finite() || credits < 0.0;
    let courses = program.courses.iter();
    let wrong = courses
        .filter(|(_, course)| impossible(course.credit_hours))
        .min_by_key(|(key, _)| *key);
    wrong.map_or(Ok(()), |(key, course)| {
        Err(format!(
            "course `{key}` has {} credits; credits are zero or more",
            course.credit_hours
        ))
    })
}

/// The most credits a degree may state, its total and all its requirements added up.
///
/// Every three credits that no course is named for are a placeholder course in every plan, so
/// a short file that states four billion of them fills the machine's memory, and one that states
/// 50,000 takes a second for each plan. A real degree states some hundreds, or up to 7,000 where
/// one course counts as 100. Where a placeholder is smaller than three credits, less may be stated:
/// see [`PlaceholderSize`].
const MAX_STATED_CREDITS: u64 = 20_000;

fn check_stated_credits(program: &DegreeProgram) -> Result<(), String> {
    fn of(req: &Requirement) -> u64 {
        let own = req.stated_credits().unwrap_or(0);
        let nested = req.options.iter().flatten().flat_map(|o| &o.requirements);
        nested.map(of).sum::<u64>() + u64::from(own)
    }
    let total = u64::from(program.degree.total_credits.unwrap_or(0));
    let stated = program.requirements.values().map(of).sum::<u64>() + total;
    let size = f64::from(PlaceholderSize::of(&program.courses).scale().min(1.0));
    #[allow(
        clippy::cast_precision_loss,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss
    )] // a part of the limit
    let most = (MAX_STATED_CREDITS as f64 * size) as u64;
    if stated > most {
        return Err(format!(
            "the degree states {stated} credits, its total and all its requirements added up with \
             every option of each, and {most} is the most that can be read. Check \
             `total_credits` and the `credits` of each requirement"
        ));
    }
    Ok(())
}

/// Give every course the credits it counts for.
///
/// Everything downstream reads `credit_hours`, so a course stated only as a range (1 to 3
/// credits) counted as 0: its plans were filled up to the total with electives instead.
fn settle_course_credits(program: &mut DegreeProgram) {
    for course in program.courses.values_mut() {
        course.credit_hours = course.actual_credits();
    }
}

/// The names in a prerequisite, whatever joins them, without their minimum grades.
fn names_in(prerequisites: &str) -> impl Iterator<Item = &str> {
    let words = prerequisites.split(|c: char| c.is_whitespace() || "()&|".contains(c));
    words
        .map(|word| word.split('[').next().unwrap_or(word))
        .filter(|name| !name.is_empty())
}

/// Write out the bundles in every course's prerequisites, then populate its `prerequisites`
/// vector from them.
pub(crate) fn resolve_prerequisites(program: &mut DegreeProgram) {
    for course in program.courses.values_mut() {
        if let Some(raw) = &mut course.prerequisites_raw {
            *raw = with_bundles_written_out(raw).into_owned();
        }
        if let Some(raw) = &course.prerequisites_raw {
            if course.prerequisites.is_empty() {
                for name in names_in(raw) {
                    if !course.prerequisites.iter().any(|known| known == name) {
                        course.prerequisites.push(name.to_string());
                    }
                }
            }
        }
    }
}

/// Serialize a degree program to a YAML string
///
/// Use this function to export a degree program back to YAML for storage
/// or interchange.
///
/// # Errors
/// Returns an error if serialization fails
pub fn serialize_degree_yaml(program: &DegreeProgram) -> Result<String, DegreeParseError> {
    serde_yaml::to_string(program)
        .map_err(|e| DegreeParseError::yaml_message(format!("Failed to serialize YAML: {e}")))
}

/// Load a degree program from a YAML file
///
/// Convenience function that reads a file and parses it as YAML.
/// For loading from other sources (network, etc.), use `parse_degree_yaml` directly.
///
/// # Arguments
/// * `path` - Path to the YAML file containing the degree definition
///
/// # Returns
/// A parsed `DegreeProgram` on success, or `DegreeParseError` on failure
///
/// # Errors
/// Returns an error if the file cannot be read or the YAML is invalid
///
/// # Example
/// ```no_run
/// use nu_analytics::core::degree::load_degree_from_yaml;
///
/// let program = load_degree_from_yaml("samples/degrees/uhm-ics-bscs-general.yaml").unwrap();
/// println!("Loaded: {}", program.degree.id.unwrap());
/// ```
pub fn load_degree_from_yaml<P: AsRef<Path>>(path: P) -> Result<DegreeProgram, DegreeParseError> {
    let path = path.as_ref();

    // Read file
    let contents = std::fs::read_to_string(path).map_err(|e| {
        DegreeParseError::IoError(format!("Failed to read {}: {e}", path.display()))
    })?;

    // Parse YAML using the string parser
    parse_degree_yaml(&contents)
}

/// Save a degree program to a YAML file
///
/// # Errors
/// Returns an error if the file cannot be written or serialization fails
pub fn save_degree_to_yaml<P: AsRef<Path>>(
    program: &DegreeProgram,
    path: P,
) -> Result<(), DegreeParseError> {
    let path = path.as_ref();
    let yaml = serialize_degree_yaml(program)?;
    crate::core::untrusted::write_result(path, yaml)
        .map_err(|e| DegreeParseError::IoError(format!("Failed to write {}: {e}", path.display())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    /// A list of 2,000 courses that 1,000 requirements repeat is two million names from 20 KB.
    #[test]
    fn a_file_whose_aliases_stand_for_too_much_is_refused() {
        let courses = vec!["A1"; 2_000].join(", ");
        let file = |repeats: usize, note: &str| {
            let repeated = (0..repeats).map(|n| format!("  r{n}: {{type: all, courses: *all}}\n"));
            format!(
                "degree: {{id: t, name: T, degree_type: BS, system_type: semester}}\n\
                 requirements:\n  first: {{type: all, courses: &all [{courses}]}}\n{}\
                 courses:\n  A1: {{title: {note}, prefix: A, number: \"1\", credits: 3}}\n",
                repeated.collect::<String>()
            )
        };
        let read = parse_degree_yaml(&file(5, "C")).expect("a few are fine");
        assert_eq!(read.requirements.len(), 6);
        let refused = parse_degree_yaml(&file(2_500, "C")).expect_err("too many");
        assert!(
            refused.to_string().contains("2500 YAML aliases"),
            "{refused}"
        );
        // A star that names nothing is none.
        let stars = "\"* a ** b x*y 3*4 *:*\"";
        assert!(check_aliases(&format!("&x {}", format!("{stars}, ").repeat(5_000))).is_ok());
    }

    #[test]
    fn a_course_with_only_a_credit_range_counts_its_least() {
        let program = parse_degree_yaml(
            "degree: {id: t, institution: T, name: T}\nrequirements: {}\ncourses:\n  \
             CS1: {title: A, prefix: CS, number: '1', credit_range: {min: 2, max: 4}}\n  \
             CS2: {title: B, prefix: CS, number: '2', credits: 3, credit_range: {min: 1, max: 3}}\n  \
             CS3: {title: C, prefix: CS, number: '3', credits: 0}\n",
        )
        .expect("parses");
        let credits = |key: &str| program.courses[key].credit_hours;
        assert!((credits("CS1") - 2.0).abs() < f32::EPSILON);
        assert!(
            (credits("CS2") - 3.0).abs() < f32::EPSILON,
            "stated credits win"
        );
        assert!(
            credits("CS3").abs() < f32::EPSILON,
            "a course can carry none"
        );

        let json = crate::core::degree::serialize_degree_json(&program, false).expect("json");
        let again = crate::core::degree::parse_degree_json(&json).expect("json");
        assert_eq!(again.courses["CS1"], program.courses["CS1"]);
    }
    /// `[A, B]` was taken for a grade and removed, in YAML and in both forms of JSON.
    #[test]
    fn a_prerequisite_bundle_is_read_and_saved_as_all_of_its_courses() {
        let yaml = |prerequisites: &str| {
            format!(
                "degree: {{ id: t, name: T }}\nrequirements: {{}}\ncourses:\n  \
                 D: {{ title: D, prefix: D, number: '1', credits: 3, prerequisites: {prerequisites} }}\n"
            )
        };
        let json = |prerequisites: &str| {
            format!(
                r#"{{"degree": {{"id": "t", "name": "T"}}, "requirements": {{}}, "courses": {{"D":
                 {{"name": "D", "prefix": "D", "number": "1", "credit_hours": 3, "prerequisites": {prerequisites}}}}}}}"#
            )
        };
        let read = |text: &str| {
            let (program, _) = crate::core::degree::parse_degree_auto(text).expect("parses");
            let saved = crate::core::degree::to_unified_value(&program).expect("saves");
            let course = &program.courses["D"];
            let raw = course.prerequisites_raw.clone().expect("a prerequisite");
            let tree = saved["courses"]["D"]["prerequisites"].to_string();
            (raw, course.prerequisites.clone(), tree)
        };
        for text in [yaml("'[A1, B1]'"), json(r#""[A1, B1]""#)] {
            let (raw, courses, tree) = read(&text);
            assert_eq!(
                (raw.as_str(), tree.as_str()),
                ("(A1 & B1)", r#"{"and":["A1","B1"]}"#)
            );
            assert_eq!(courses, ["A1", "B1"]);
        }
        let (raw, _, tree) = read(&json(r#"{"and": ["C1[C]", "[A1, B1] | E1"]}"#));
        assert_eq!(raw, "C1[C] & ((A1 & B1) | E1)");
        assert_eq!(tree, r#"{"and":["C1",{"or":[{"and":["A1","B1"]},"E1"]}]}"#);
    }

    #[test]
    fn a_course_with_impossible_credits_is_refused_by_name() {
        let degree = |credits: &str| {
            parse_degree_yaml(&format!(
                "degree: {{ id: t, name: T }}\nrequirements: {{}}\ncourses:\n  \
                 CS2: {{ title: B, prefix: CS, number: '2', credits: {credits} }}\n  \
                 CS1: {{ title: A, prefix: CS, number: '1', credits: {credits} }}\n"
            ))
        };
        for credits in ["-0.5", "-3000000000", ".nan", ".inf", "-.inf"] {
            let refused = degree(credits).expect_err(credits).to_string();
            assert!(refused.contains("course `CS1` has"), "{refused}");
        }
        for credits in ["0", "0.5", "-0.0", "400"] {
            assert!(degree(credits).is_ok(), "{credits}");
        }
    }

    #[test]
    fn what_can_be_read_can_be_saved_and_read_again() {
        // Five choices of two are 32 options, each with the 700 credits: 820 as written,
        // 22,520 as saved.
        let choices: Vec<String> = (1..=5)
            .map(|i| format!("'{{[A{i}, B{i}], C{i}}}'"))
            .collect();
        let degree = |credits: u32| {
            parse_degree_yaml(&format!(
                "degree: {{ id: t, name: T, total_credits: 120 }}\nrequirements:\n  m:\n    \
                 type: one_of\n    options:\n      - {{ id: a, name: A, requirements: [\
                 {{ type: all, courses: [{}] }}, {{ type: select, credits: {credits} }}] }}\n\
                 courses: {{}}\n",
                choices.join(", ")
            ))
        };
        let refused = degree(700).expect_err("too many").to_string();
        assert!(refused.contains("states 22520 credits"), "{refused}");
        let saved = serialize_degree_yaml(&degree(600).expect("reads")).expect("saves");
        assert!(saved.matches("credits: 600").count() == 32, "{saved}");
        parse_degree_yaml(&saved).expect("reads again");
    }

    /// A degree of `total` credits with one requirement, `rest`.
    fn stating(total: u32, rest: &str) -> String {
        format!(
            "degree: {{ id: t, name: T, total_credits: {total} }}\nrequirements:\n  \
             free: {{ type: select, from: {{ include: ['*:*'] }} }}\n  a: {{ {rest} }}\ncourses: {{}}\n"
        )
    }

    #[test]
    fn a_degree_that_states_impossible_credits_is_refused() {
        let nested = |credits: u32| {
            format!(
                "type: one_of, options: [{{ id: a, name: A, requirements: [{{ type: select, credits: 8000 }}] }}, \
                 {{ id: b, name: B, requirements: [{{ type: select, credits: {credits} }}] }}]"
            )
        };
        let each = |amount: u32| {
            [
                stating(amount, "type: select, count: 1"),
                stating(0, &format!("type: select, credits: {amount}")),
                stating(
                    0,
                    &format!("type: select, credit_range: {{ min: {amount}, max: {amount} }}"),
                ),
                stating(120, &format!("type: select, credits: {}", amount - 120)),
                stating(0, &nested(amount - 8_000)),
            ]
        };
        for text in each(20_000) {
            parse_degree_yaml(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
        }
        for text in each(20_001) {
            let refused = parse_degree_yaml(&text).expect_err(&text).to_string();
            assert!(refused.contains("states 20001 credits"), "{refused}");
        }
        for text in [
            stating(u32::MAX, &format!("type: select, credits: {}", u32::MAX)),
            stating(0, &nested(u32::MAX)),
        ] {
            assert!(parse_degree_yaml(&text).is_err(), "{text}");
            let value: serde_yaml::Value = serde_yaml::from_str(&text).expect("yaml");
            let json = serde_json::to_string(&value).expect("json");
            let refused = crate::core::degree::parse_degree_json(&json).expect_err(&json);
            assert!(
                refused.to_string().contains("20000 is the most"),
                "{refused}"
            );
        }
    }

    #[test]
    fn a_degree_of_one_credit_courses_may_state_a_third_of_the_credits() {
        // Each credit is a placeholder of its own there, as three are elsewhere.
        let degree = |total: u32, credits: u32| {
            parse_degree_yaml(&format!(
                "degree: {{id: t, institution: T, name: T, total_credits: {total}}}\n\
                 requirements: {{core: {{type: all, courses: [CS1]}}}}\n\
                 courses: {{CS1: {{title: One, prefix: CS, number: '1', credits: {credits}}}}}\n"
            ))
        };
        for (total, credits) in [(6_666, 1), (20_000, 3), (20_000, 100)] {
            degree(total, credits).unwrap_or_else(|e| panic!("{e}"));
        }
        let refused = degree(6_667, 1).expect_err("too many").to_string();
        assert!(refused.contains("6666 is the most"), "{refused}");
    }

    #[test]
    fn test_parse_degree_yaml_valid() {
        let yaml_content = r#"
degree:
  name: Bachelor of Science in Test
  degree_type: BS
  system_type: semester
  id: test-degree
  institution: Test University
  catalog_year: "2024-2025"
  total_credits: 120
  gpa_minimum: 2.0
  allow_double_counting: false

requirements: {}
courses: {}
"#;

        let result = parse_degree_yaml(yaml_content);
        assert!(result.is_ok());

        let program = result.unwrap();
        assert_eq!(program.degree.id, Some("test-degree".to_string()));
        assert_eq!(
            program.degree.institution,
            Some("Test University".to_string())
        );
        assert_eq!(program.degree.total_credits, Some(120));
    }

    #[test]
    fn test_parse_degree_yaml_captures_line_column_from_serde_yaml() {
        // Force a syntax error on a known line so we can assert the structured
        // location survives the wrap into DegreeParseError. Line 3 has the
        // broken mapping (`total_credits: [list, where, number, expected]`).
        let yaml = "degree:\n  id: t\n  total_credits: [list, instead, of, number]\nrequirements: {}\ncourses: {}\n";
        let err = parse_degree_yaml(yaml).expect_err("malformed YAML must error");
        match err {
            DegreeParseError::YamlError { line, column, .. } => {
                assert!(
                    line.is_some(),
                    "line must be populated by serde_yaml::Error::location()"
                );
                // serde_yaml reports a positive column for in-line mapping errors;
                // accept anything non-zero so the assertion isn't brittle.
                assert!(column.is_some());
            }
            DegreeParseError::IoError(msg) => panic!("expected YamlError, got IoError({msg})"),
            DegreeParseError::JsonError(msg) => panic!("expected YamlError, got JsonError({msg})"),
        }
    }

    #[test]
    fn test_parse_degree_yaml_invalid() {
        let yaml_content = "invalid: yaml: content: [";

        let result = parse_degree_yaml(yaml_content);
        assert!(result.is_err());
    }

    #[test]
    fn test_parse_degree_yaml_with_courses() {
        let yaml_content = r#"
degree:
  name: BS Test
  degree_type: BS
  system_type: semester
  id: test-degree
  institution: Test University
  catalog_year: "2024-2025"
  total_credits: 120
  gpa_minimum: 2.0
  allow_double_counting: false

requirements:
  intro:
    name: Introduction
    type: all
    category: major
    courses:
      - CS101
      - CS102

courses:
  CS101:
    name: Intro to CS
    prefix: CS
    number: "101"
    credit_hours: 3
  CS102:
    name: Programming
    prefix: CS
    number: "102"
    credit_hours: 4
    prerequisites_raw: "CS101"
"#;

        let result = parse_degree_yaml(yaml_content);
        if let Err(ref e) = result {
            eprintln!("Parse error: {e:?}");
        }
        assert!(result.is_ok());

        let program = result.unwrap();
        assert_eq!(program.courses.len(), 2);
        assert!(program.courses.contains_key("CS101"));
        assert!(program.courses.contains_key("CS102"));

        let cs102 = program.courses.get("CS102").unwrap();
        assert_eq!(cs102.prerequisites_raw, Some("CS101".to_string()));
    }

    #[test]
    fn test_load_degree_file_not_found() {
        let result = load_degree_from_yaml("/nonexistent/path/degree.yaml");
        assert!(result.is_err());
    }

    #[test]
    fn test_load_degree_from_file() -> Result<(), Box<dyn std::error::Error>> {
        let temp_dir = TempDir::new()?;
        let yaml_file = temp_dir.path().join("degree.yaml");

        let yaml_content = r#"
degree:
  name: BS File Test
  degree_type: BS
  system_type: semester
  id: file-test-degree
  institution: File Test University
  catalog_year: "2024-2025"
  total_credits: 120
  gpa_minimum: 2.0
  allow_double_counting: false

requirements: {}
courses: {}
"#;

        fs::write(&yaml_file, yaml_content)?;

        let result = load_degree_from_yaml(&yaml_file);
        assert!(result.is_ok());

        let program = result.unwrap();
        assert_eq!(program.degree.id, Some("file-test-degree".to_string()));

        Ok(())
    }
}
