//! Shared audit helper functions for degree program analysis
//!
//! This module contains the core audit logic used by both the CLI `degree audit`
//! command and the MCP `audit_degree` tool. By centralising these functions we
//! avoid duplicating prerequisite-chain analysis, course-level detection, and
//! requirement-course collection across the two entry points.

use super::audit_score::{AuditScore, LIKELY_WRONG};
use super::course_reference::for_each_course;
use super::document_metrics::RecordedPrerequisites;
use super::validation::{validate_degree_program, ValidationResult};
use crate::core::models::degree::Requirement;
use crate::core::models::{CourseGraph, CourseGraphResult};
use crate::core::DegreeProgram;
use serde::Serialize;
use std::collections::HashSet;

/// Everything the audit of one document finds. The command and the MCP tool both show it.
#[derive(Debug, Clone)]
pub struct Audit {
    /// What validation says.
    pub validation: ValidationResult,
    /// The level of the document's first courses, which the next field leaves out.
    pub lowest_level: u32,
    /// The courses above that level without a prerequisite, each with its level.
    pub missing_prerequisites: Vec<(String, u32)>,
    /// The courses at the end of a long prerequisite chain.
    pub deep_chains: DeepChains,
    /// How many courses have a prerequisite recorded.
    pub recorded: RecordedPrerequisites,
    /// What to say of it when that is few.
    pub remark: Option<Remark>,
    /// What looks like a mistake in the document.
    pub score: AuditScore,
}

impl Audit {
    /// Audit `program`, taking a chain of `chain_threshold` courses or more for a long one.
    #[must_use]
    pub fn of(
        program: &DegreeProgram,
        chain_threshold: usize,
        limits: PrerequisiteShareLimits,
    ) -> Self {
        let validation = validate_degree_program(program);
        let graph = CourseGraph::from_degree_program(program);
        let lowest_level = detect_lowest_course_level(program);
        let recorded = RecordedPrerequisites::of(&program.courses);
        let remark = prerequisite_remark(recorded, limits);
        Self {
            missing_prerequisites: find_upper_level_without_prereqs(&graph, lowest_level),
            deep_chains: find_deep_chains(program, &graph, chain_threshold),
            score: AuditScore::of(program, &validation, remark.clone()),
            validation,
            lowest_level,
            recorded,
            remark,
        }
    }

    /// Whether nothing in it is a serious problem. A finding that only needs a look is none.
    #[must_use]
    pub const fn passed(&self) -> bool {
        self.validation.errors.is_empty()
            && self.missing_prerequisites.is_empty()
            && self.deep_chains.found.is_empty()
            && self.deep_chains.not_checked == 0
            && self.score.worst_severity < LIKELY_WRONG
    }
}

/// Up to which part of a degree's courses having a prerequisite recorded is worth a remark.
/// Rules of thumb: some fields have few prerequisites by design.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PrerequisiteShareLimits {
    /// Below this, a warning.
    pub warning: f64,
    /// From there up to and including this, a note.
    pub note: f64,
}

impl PrerequisiteShareLimits {
    /// These, when each is a part.
    ///
    /// # Errors
    /// Says which one is not, as when 15% is given as 15.
    pub fn checked(self) -> Result<Self, String> {
        for (name, limit) in [
            ("prerequisite_share_warning", self.warning),
            ("prerequisite_share_note", self.note),
        ] {
            if !(0.0..=1.0).contains(&limit) {
                return Err(format!(
                    "{name} is {limit}. Give a part from 0 to 1, such as 0.15 for 15%"
                ));
            }
        }
        Ok(self)
    }
}

impl Default for PrerequisiteShareLimits {
    fn default() -> Self {
        Self {
            warning: 0.15,
            note: 0.25,
        }
    }
}

/// How much a remark on a document matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RemarkLevel {
    /// The figures that depend on it mislead.
    Warning,
    /// Worth knowing.
    Note,
}

/// Something about a document that its reader should know before relying on the figures.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Remark {
    /// How much it matters.
    pub level: RemarkLevel,
    /// What it is, as a sentence.
    pub message: String,
}

/// What to say of a degree with few prerequisites recorded. `None` where there are enough, or
/// no courses at all.
#[must_use]
pub fn prerequisite_remark(
    recorded: RecordedPrerequisites,
    limits: PrerequisiteShareLimits,
) -> Option<Remark> {
    let share = recorded.share()?;
    let level = if share < limits.warning {
        RemarkLevel::Warning
    } else if share <= limits.note {
        RemarkLevel::Note
    } else {
        return None;
    };
    let message = format!(
        "{} of {} courses ({:.1}%) have a prerequisite recorded. {}",
        recorded.with,
        recorded.defined,
        share * 100.0,
        match level {
            RemarkLevel::Warning =>
                "Complexity is close to a count of courses, and comparing it with other degrees \
                 misleads: check the catalog for prerequisites the document leaves out.",
            RemarkLevel::Note => "That is low: check the catalog for ones the document leaves out.",
        }
    );
    Some(Remark { level, message })
}

/// Extract the numeric course level from a course key.
///
/// The level is determined by extracting all digit characters from the key and
/// rounding down to the nearest thousand (for 4-digit numbers) or hundred
/// (for 3-digit numbers).
///
/// # Examples
/// ```
/// use nu_analytics::core::degree::audit::extract_course_level;
///
/// assert_eq!(extract_course_level("CS1000"), Some(1000));
/// assert_eq!(extract_course_level("CS2510"), Some(2000));
/// assert_eq!(extract_course_level("MATH156"), Some(100));
/// assert_eq!(extract_course_level("CS101"), Some(100));
/// ```
pub fn extract_course_level(key: &str) -> Option<u32> {
    let digits: String = key.chars().filter(char::is_ascii_digit).collect();
    let num: u32 = digits.parse().ok()?;
    if num >= 1000 {
        Some((num / 1000) * 1000)
    } else {
        Some((num / 100) * 100)
    }
}

/// Detect the lowest course level present in a degree program.
///
/// Iterates over all course keys, extracts their levels via
/// [`extract_course_level`], and returns the minimum. Falls back to `100` when
/// no levels can be detected.
#[must_use]
pub fn detect_lowest_course_level(program: &DegreeProgram) -> u32 {
    program
        .courses
        .keys()
        .filter_map(|k| extract_course_level(k))
        .min()
        .unwrap_or(100)
}

/// Find upper-level courses that have no prerequisites defined.
///
/// A course is considered "upper-level" if its detected level is strictly
/// greater than `lowest_level`. Returns a sorted list of `(course_key, level)`
/// tuples, ordered by level ascending then course key alphabetically.
#[must_use]
pub fn find_upper_level_without_prereqs(
    graph_result: &CourseGraphResult,
    lowest_level: u32,
) -> Vec<(String, u32)> {
    let mut missing = Vec::new();

    for key in graph_result.graph.course_keys() {
        if let Some(level) = extract_course_level(key) {
            if level <= lowest_level {
                continue;
            }
            if let Some(node) = graph_result.graph.get(key) {
                if node.prerequisites.is_empty() {
                    missing.push((key.to_string(), level));
                }
            }
        }
    }

    missing.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    missing
}

/// One entry returned by [`find_deep_chains`]: the course key plus both the
/// pretty-printed forms (kept for CLI output) and the structured branch list
/// (used by the MCP layer to surface per-branch arrays).
#[derive(Debug, Clone)]
pub struct DeepChainResult {
    /// Course key whose prerequisite chain met the threshold
    pub course: String,
    /// Branch lengths formatted for display (e.g. `"5, 3"`)
    pub branch_lengths: String,
    /// Full chain formatted for display (e.g. `(A → B → C) & (D → E)`)
    pub chain: String,
    /// Structured branches; each branch is leaf-to-immediate-prereq order
    pub branches: Vec<Vec<String>>,
}

impl DeepChainResult {
    /// The courses of the longest branch.
    #[must_use]
    pub fn max_depth(&self) -> usize {
        self.branches.iter().map(Vec::len).max().unwrap_or(0)
    }
}

/// What [`find_deep_chains`] found.
#[derive(Debug, Clone, Default)]
pub struct DeepChains {
    /// The courses with a deep chain, the longest first.
    pub found: Vec<DeepChainResult>,
    /// How many courses were not looked at, because those before them took all the work the
    /// search may do.
    pub not_checked: usize,
}

/// The most work the chains of all courses of one degree may take. Real ones take up to 77,000
/// steps, and a made-up one, of twenty terms with two alternatives each, would take all day.
const MOST_CHAIN_STEPS: usize = 400_000;

/// Find courses with deep prerequisite chains (at or above `threshold`).
///
/// Only the courses of the major are considered, or those that a requirement names where the
/// degree does not say what its major is. The longest chain comes first, then by course key.
#[must_use]
pub fn find_deep_chains(
    program: &DegreeProgram,
    graph_result: &CourseGraphResult,
    threshold: usize,
) -> DeepChains {
    let requirement_courses = collect_requirement_courses(program);
    let mut deep = Vec::new();
    let mut steps_left = MOST_CHAIN_STEPS;
    let mut not_checked = 0;

    // In order, so that the same courses have their share of the work every time.
    let mut keys = graph_result.graph.course_keys();
    keys.sort_unstable();
    for key in keys {
        let is_of_major = program.is_of_major(key);
        if !is_of_major.unwrap_or_else(|| requirement_courses.contains(key)) {
            continue;
        }
        if steps_left == 0 {
            not_checked += 1;
            continue;
        }

        let graph = &graph_result.graph;
        if let Some(chain) = graph.structured_prerequisite_chain_within(key, &mut steps_left) {
            let max_branch_len = chain.branch_lengths().into_iter().max().unwrap_or(0);
            if max_branch_len >= threshold {
                deep.push(DeepChainResult {
                    course: key.to_string(),
                    branch_lengths: chain.format_lengths(),
                    chain: chain.format(),
                    branches: chain.branches,
                });
            }
        }
    }

    // By key already, which a stable sort keeps among equals.
    deep.sort_by_key(|of| std::cmp::Reverse(of.max_depth()));
    DeepChains {
        found: deep,
        not_checked,
    }
}

/// Collect all course keys referenced in the program's requirements.
///
/// Recursively walks every requirement (including `from` clauses, groups, and
/// nested `options`) and returns the set of all course keys found.
#[must_use]
pub fn collect_requirement_courses(program: &DegreeProgram) -> HashSet<String> {
    let mut courses = HashSet::new();
    for req in program.requirements.values() {
        collect_from_requirement(req, &mut courses);
    }
    courses
}

/// Recursively collect course keys from a single requirement, taking bundles and
/// equivalents apart.
pub fn collect_from_requirement<S: ::std::hash::BuildHasher>(
    req: &Requirement,
    courses: &mut HashSet<String, S>,
) {
    for_each_course(req, &mut |course| {
        courses.insert(course.to_string());
    });
}

/// Split a course key like `"CS150B"` into `("CS", 150)`.
///
/// The prefix is the leading letter run; the number is the contiguous digit
/// run that follows. Suffix characters past the digit block (`B` in
/// `"CS150B"`) are ignored — they distinguish lab/lecture pairings but
/// don't change the numeric ordering used by the intermediate-prereq
/// heuristic. Returns `None` when either piece is missing.
fn parse_subject_and_number(key: &str) -> Option<(&str, u32)> {
    let digit_start = key.find(|c: char| c.is_ascii_digit())?;
    if digit_start == 0 {
        return None;
    }
    let prefix = &key[..digit_start];
    let digit_end = key[digit_start..]
        .find(|c: char| !c.is_ascii_digit())
        .map_or(key.len(), |off| digit_start + off);
    let number: u32 = key[digit_start..digit_end].parse().ok()?;
    Some((prefix, number))
}

/// One missing-intermediate-prerequisite finding.
///
/// Reports that course `course_id` declares `declared_prereq` directly,
/// while `suggested_intermediate` — a same-subject course numerically
/// between them — also depends on `declared_prereq` and *might* belong
/// in `course_id`'s prereq chain. Heuristic, never an error.
#[derive(Debug, Clone)]
pub struct MissingIntermediateFinding {
    /// Course that may be skipping an intermediary (e.g. `"CS165"`).
    pub course_id: String,
    /// Prereq the course declares directly (e.g. `"CS150B"`).
    pub declared_prereq: String,
    /// Same-subject candidate course that sits numerically between
    /// `declared_prereq` and `course_id`, and also has `declared_prereq`
    /// among its prerequisites (e.g. `"CS164"`).
    pub suggested_intermediate: String,
    /// Human-readable summary suitable for surfacing in tool output.
    pub rationale: String,
}

/// Detect courses that may be skipping a same-subject intermediate prereq.
///
/// **Heuristic, not a hard error.** A finding fires when:
///
/// 1. Course `C` declares `A` as a prerequisite (`C` and `A` parse cleanly and
///    share the same subject prefix).
/// 2. Some other course `B` in the program has the same subject as `C`,
///    lists `A` among its own prerequisites, and `B.number` falls strictly
///    between `A.number` and `C.number`.
/// 3. `B` is **not** already among `C`'s prerequisites (i.e. there is an
///    actual gap, not a redundant report).
///
/// Cross-subject prereqs (e.g. `CS165` requires `MATH121`) are skipped
/// because the numeric ordering loses meaning across departments. The
/// `suffix` portion of keys like `CS150A` / `CS150B` is ignored — these
/// share `number=150` and won't slot one as a missing intermediate of the
/// other.
///
/// Results are sorted by `(course_id, declared_prereq, suggested_intermediate)`
/// so output is stable across runs.
#[must_use]
pub fn find_missing_intermediate_prereqs(
    program: &DegreeProgram,
) -> Vec<MissingIntermediateFinding> {
    let mut findings = Vec::new();

    // Sort the course iteration order so the finding list is deterministic.
    let mut keys: Vec<&String> = program.courses.keys().collect();
    keys.sort();

    for c_key in &keys {
        let c_key_str = c_key.as_str();
        let Some((c_subject, c_number)) = parse_subject_and_number(c_key_str) else {
            continue;
        };
        let Some(c_course) = program.courses.get(*c_key) else {
            continue;
        };
        if c_course.prerequisites.is_empty() {
            continue;
        }

        for a_key in &c_course.prerequisites {
            let Some((a_subject, a_number)) = parse_subject_and_number(a_key) else {
                continue;
            };
            // Heuristic only applies within a subject — comparing CS165's
            // number against MATH1341's number tells us nothing useful.
            if !c_subject.eq_ignore_ascii_case(a_subject) {
                continue;
            }
            // `A` must be a real course in the program (otherwise validate's
            // MissingPrerequisite check already flags it).
            if !program.courses.contains_key(a_key) {
                continue;
            }

            for b_key in &keys {
                let b_key_str = b_key.as_str();
                if b_key_str == c_key_str || b_key_str == a_key.as_str() {
                    continue;
                }
                let Some((b_subject, b_number)) = parse_subject_and_number(b_key_str) else {
                    continue;
                };
                if !b_subject.eq_ignore_ascii_case(c_subject) {
                    continue;
                }
                if !(a_number < b_number && b_number < c_number) {
                    continue;
                }
                let Some(b_course) = program.courses.get(*b_key) else {
                    continue;
                };
                if !b_course.prerequisites.iter().any(|p| p == a_key) {
                    continue;
                }
                // If C already lists B as a prereq, there's no gap to report.
                if c_course.prerequisites.iter().any(|p| p == b_key_str) {
                    continue;
                }
                findings.push(MissingIntermediateFinding {
                    course_id: c_key_str.to_string(),
                    declared_prereq: a_key.clone(),
                    suggested_intermediate: b_key_str.to_string(),
                    rationale: format!(
                        "{c_key_str} declares {a_key} as a prerequisite, but {b_key_str} (same subject, also depends on {a_key}) sits numerically between them. Verify {b_key_str} is not a missing intermediate in {c_key_str}'s prereq chain."
                    ),
                });
            }
        }
    }

    findings.sort_by(|a, b| {
        a.course_id
            .cmp(&b.course_id)
            .then_with(|| a.declared_prereq.cmp(&b.declared_prereq))
            .then_with(|| a.suggested_intermediate.cmp(&b.suggested_intermediate))
    });
    findings
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::degree::parse_degree_yaml;

    #[test]
    fn a_limit_that_is_no_part_is_refused() {
        let limits = |warning, note| PrerequisiteShareLimits { warning, note };
        assert!(PrerequisiteShareLimits::default().checked().is_ok());
        assert!(limits(0.0, 1.0).checked().is_ok());
        let why = limits(15.0, 0.25).checked().expect_err("15%");
        assert!(
            why.starts_with("prerequisite_share_warning is 15."),
            "{why}"
        );
        let why = limits(0.15, -0.1).checked().expect_err("negative");
        assert!(why.starts_with("prerequisite_share_note is -0.1."), "{why}");
        assert!(limits(f64::NAN, 0.25).checked().is_err());
    }

    /// 40 terms of two courses that each need both before them. Which courses there is work left
    /// for does not depend on the order a map happens to have.
    #[test]
    fn the_same_courses_are_checked_every_time() {
        let courses = (0..40).flat_map(|term| ["A", "B"].map(|side| (side, term)));
        let courses = courses.map(|(side, term): (&str, usize)| {
            let before = term.checked_sub(1);
            let needs = before.map(|t| format!(", prerequisites: \"A{t} & B{t}\""));
            let needs = needs.unwrap_or_default();
            format!("  {side}{term}: {{title: C, prefix: {side}, number: \"{term}\", credits: 3{needs}}}\n")
        });
        let yaml = format!(
            "degree: {{id: t, name: T, degree_type: BS, system_type: semester, \
             major_subjects: [A, B]}}\nrequirements: {{}}\ncourses:\n{}",
            courses.collect::<String>()
        );
        let found = || {
            let program = parse_degree_yaml(&yaml).expect("reads");
            let deep = find_deep_chains(&program, &CourseGraph::from_degree_program(&program), 4);
            let found: Vec<String> = deep.found.into_iter().map(|of| of.course).collect();
            (found, deep.not_checked)
        };
        let first = found();
        assert!(first.1 > 0);
        for _ in 0..4 {
            assert_eq!(found(), first);
        }
    }

    #[test]
    fn test_extract_course_level_four_digit() {
        assert_eq!(extract_course_level("CS1000"), Some(1000));
        assert_eq!(extract_course_level("CS2510"), Some(2000));
        assert_eq!(extract_course_level("CS4500"), Some(4000));
    }

    #[test]
    fn test_extract_course_level_three_digit() {
        assert_eq!(extract_course_level("MATH156"), Some(100));
        assert_eq!(extract_course_level("CS101"), Some(100));
        assert_eq!(extract_course_level("CS301"), Some(300));
    }

    #[test]
    fn test_extract_course_level_no_digits() {
        assert_eq!(extract_course_level("COOP"), None);
    }

    #[test]
    fn test_detect_lowest_course_level_basic() {
        let yaml = r#"
degree:
  id: test
  institution: Test
  program: Test
  total_credits: 120
  gpa_minimum: 2.0

requirements:
  intro:
    name: Intro
    type: all
    category: major
    courses:
      - CS1000

courses:
  CS1000:
    title: Intro
    prefix: CS
    number: "1000"
    credits: 4
  CS2000:
    title: Advanced
    prefix: CS
    number: "2000"
    credits: 4
"#;
        let program = parse_degree_yaml(yaml).unwrap();
        assert_eq!(detect_lowest_course_level(&program), 1000);
    }

    #[test]
    fn test_detect_lowest_course_level_empty() {
        let yaml = r"
degree:
  id: test
  institution: Test
  program: Test
  total_credits: 120
  gpa_minimum: 2.0

requirements: {}

courses: {}
";
        let program = parse_degree_yaml(yaml).unwrap();
        assert_eq!(detect_lowest_course_level(&program), 100);
    }

    /// The rule for "passed" is one: a finding that needs a look does not fail an audit, and one
    /// that is likely a mistake does, as does a chain the search did not get to.
    #[test]
    fn only_a_serious_problem_fails_an_audit() {
        let audit = |total: u32| {
            let yaml = format!(
                "degree: {{id: t, name: T, degree_type: BS, system_type: semester, \
                 total_credits: {total}, major_subjects: [CS]}}\n\
                 requirements:\n  core: {{type: all, category: major, courses: [CS100, CS200]}}\n\
                 courses:\n  CS100: {{title: A, prefix: CS, number: \"100\", credits: 50}}\n  \
                 CS200: {{title: B, prefix: CS, number: \"200\", credits: 50, \
                 prerequisites_raw: CS100}}\n"
            );
            let program = parse_degree_yaml(&yaml).expect("reads");
            Audit::of(&program, 4, PrerequisiteShareLimits::default())
        };
        // 10 credits off needs a look, and 40 are likely a mistake.
        let (look, wrong) = (audit(110), audit(140));
        assert_eq!(look.score.worst_severity, 2, "{:?}", look.score);
        assert!(look.passed());
        assert_eq!(wrong.score.worst_severity, 3, "{:?}", wrong.score);
        assert!(!wrong.passed());
        let mut unchecked = look;
        unchecked.deep_chains.not_checked = 1;
        assert!(!unchecked.passed());
    }

    /// `CSCIA125` states the prefix `CSCI`. Read from its key alone, no course of such a degree
    /// was of the major, and none was looked at.
    #[test]
    fn a_course_is_of_the_major_by_the_prefix_it_states() {
        let yaml = "degree: {id: t, name: T, degree_type: BS, system_type: semester, \
                    major_subjects: [CSCI]}\nrequirements: {}\ncourses:\n  \
                    CSCIA100: {title: A, prefix: CSCI, number: A100, credits: 3}\n  \
                    CSCIA125: {title: B, prefix: CSCI, number: A125, credits: 3, \
                    prerequisites_raw: CSCIA100}\n  \
                    MATH200: {title: C, prefix: MATH, number: \"200\", credits: 3, \
                    prerequisites_raw: CSCIA100}\n";
        let program = parse_degree_yaml(yaml).expect("reads");
        let deep = find_deep_chains(&program, &CourseGraph::from_degree_program(&program), 1);
        let found: Vec<&str> = deep.found.iter().map(|of| of.course.as_str()).collect();
        assert_eq!(found, ["CSCIA125"]);
    }

    #[test]
    fn test_parse_subject_and_number_handles_letter_suffix() {
        assert_eq!(parse_subject_and_number("CS150B"), Some(("CS", 150)));
        assert_eq!(parse_subject_and_number("CS165"), Some(("CS", 165)));
        assert_eq!(parse_subject_and_number("MATH1341"), Some(("MATH", 1341)));
        assert_eq!(parse_subject_and_number("CSci2200"), Some(("CSci", 2200)));
        assert_eq!(parse_subject_and_number("123CS"), None);
        assert_eq!(parse_subject_and_number("CS"), None);
    }

    #[test]
    fn test_missing_intermediate_flags_csu_style_chain_gap() {
        // CSU CS150B → CS164 → CS165 (where CS165 wrongly points at CS150B).
        let yaml = r#"
degree:
  id: chain-gap
  institution: T
  program: T
  total_credits: 12
  gpa_minimum: 2.0

requirements:
  intro:
    name: Intro
    type: all
    category: major
    courses: [CS150B, CS164, CS165]

courses:
  CS150B:
    title: Intro CS
    prefix: CS
    number: "150"
    credits: 4
  CS164:
    title: Data Structures
    prefix: CS
    number: "164"
    credits: 4
    prerequisites_raw: "CS150B"
  CS165:
    title: Algorithms
    prefix: CS
    number: "165"
    credits: 4
    prerequisites_raw: "CS150B"
"#;
        let program = parse_degree_yaml(yaml).unwrap();
        let findings = find_missing_intermediate_prereqs(&program);
        assert_eq!(
            findings.len(),
            1,
            "exactly one gap finding expected; got {findings:?}"
        );
        let f = &findings[0];
        assert_eq!(f.course_id, "CS165");
        assert_eq!(f.declared_prereq, "CS150B");
        assert_eq!(f.suggested_intermediate, "CS164");
    }

    #[test]
    fn test_missing_intermediate_silent_when_chain_is_correct() {
        // CS165 already points at CS164 → no gap to report.
        let yaml = r#"
degree:
  id: chain-ok
  institution: T
  program: T
  total_credits: 12
  gpa_minimum: 2.0

requirements:
  intro:
    name: Intro
    type: all
    category: major
    courses: [CS150B, CS164, CS165]

courses:
  CS150B:
    title: Intro CS
    prefix: CS
    number: "150"
    credits: 4
  CS164:
    title: Data Structures
    prefix: CS
    number: "164"
    credits: 4
    prerequisites_raw: "CS150B"
  CS165:
    title: Algorithms
    prefix: CS
    number: "165"
    credits: 4
    prerequisites_raw: "CS150B & CS164"
"#;
        let program = parse_degree_yaml(yaml).unwrap();
        let findings = find_missing_intermediate_prereqs(&program);
        assert!(
            findings.is_empty(),
            "well-formed chain must not produce findings; got {findings:?}"
        );
    }

    #[test]
    fn test_missing_intermediate_skips_cross_subject_prereqs() {
        // CS165's prereq is MATH121 (cross-subject); MATH125 sits "between"
        // numerically but the heuristic doesn't apply across subjects.
        let yaml = r#"
degree:
  id: cross-subject
  institution: T
  program: T
  total_credits: 12
  gpa_minimum: 2.0

requirements:
  intro:
    name: Intro
    type: all
    category: major
    courses: [MATH121, MATH125, CS165]

courses:
  MATH121:
    title: Calc
    prefix: MATH
    number: "121"
    credits: 4
  MATH125:
    title: Calc II
    prefix: MATH
    number: "125"
    credits: 4
    prerequisites_raw: "MATH121"
  CS165:
    title: Algos
    prefix: CS
    number: "165"
    credits: 4
    prerequisites_raw: "MATH121"
"#;
        let program = parse_degree_yaml(yaml).unwrap();
        let findings = find_missing_intermediate_prereqs(&program);
        assert!(
            findings.is_empty(),
            "cross-subject prereq must not trigger same-subject heuristic; got {findings:?}"
        );
    }

    #[test]
    fn test_missing_intermediate_skips_equal_number_letter_variants() {
        // CS150A and CS150B share number 150 — the strict `a < b < c`
        // ordering rules out flagging one as a missing intermediate for the
        // other. CS200 declares CS150A; sibling CS150B is not "between".
        let yaml = r#"
degree:
  id: lab-pair
  institution: T
  program: T
  total_credits: 12
  gpa_minimum: 2.0

requirements:
  intro:
    name: Intro
    type: all
    category: major
    courses: [CS150A, CS150B, CS200]

courses:
  CS150A:
    title: Lab
    prefix: CS
    number: "150"
    credits: 1
  CS150B:
    title: Lecture
    prefix: CS
    number: "150"
    credits: 3
    prerequisites_raw: "CS150A"
  CS200:
    title: Followup
    prefix: CS
    number: "200"
    credits: 4
    prerequisites_raw: "CS150A"
"#;
        let program = parse_degree_yaml(yaml).unwrap();
        let findings = find_missing_intermediate_prereqs(&program);
        assert!(
            findings.is_empty(),
            "letter-suffix sibling courses must not slot as intermediates; got {findings:?}"
        );
    }

    /// The courses of a bundle are required courses. Collected as one key, `[CHEM111,
    /// CHEM111L]`, they were out of scope for every check that asks what is required.
    #[test]
    fn test_collect_requirement_courses_takes_bundles_and_equivalents_apart() {
        let program = parse_degree_yaml(
            "degree: {id: t, name: T, degree_type: BS, system_type: semester}\n\
             requirements:\n  core: {type: all, courses: [\"[CHEM111, CHEM111L]\", \
             \"{MATH156, MATH160}\"]}\n\
             courses: {}\n",
        )
        .expect("a degree");
        let mut courses: Vec<String> = collect_requirement_courses(&program).into_iter().collect();
        courses.sort();
        assert_eq!(courses, ["CHEM111", "CHEM111L", "MATH156", "MATH160"]);
    }

    #[test]
    fn test_collect_requirement_courses_basic() {
        let yaml = r#"
degree:
  id: test
  institution: Test
  program: Test
  total_credits: 120
  gpa_minimum: 2.0

requirements:
  intro:
    name: Intro
    type: all
    category: major
    courses:
      - CS1000
      - CS2000
  elective:
    name: Elective
    type: all
    category: major
    courses:
      - MATH1341

courses:
  CS1000:
    title: Intro
    prefix: CS
    number: "1000"
    credits: 4
  CS2000:
    title: Advanced
    prefix: CS
    number: "2000"
    credits: 4
  MATH1341:
    title: Calculus
    prefix: MATH
    number: "1341"
    credits: 4
"#;
        let program = parse_degree_yaml(yaml).unwrap();
        let courses = collect_requirement_courses(&program);
        assert!(courses.contains("CS1000"));
        assert!(courses.contains("CS2000"));
        assert!(courses.contains("MATH1341"));
        assert_eq!(courses.len(), 3);
    }
}
