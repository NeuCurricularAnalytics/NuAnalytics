//! The structural inputs a degree report is drawn from: its courses and their
//! equivalences.
//!
//! Built from a degree alone, with no analysis — which is what lets a report be rendered
//! from a stored run (`db report`, the MCP `render_stored_report`) as well as from a fresh
//! one. The CLI's analysis pipeline builds the same things through these functions.

use std::collections::{HashMap, HashSet};

use crate::core::degree::CourseReference;
use crate::core::models::degree::Requirement;
use crate::core::models::School;

/// The courses that stand in for each other, by course.
///
/// A group is kept once, however many courses it has and however often it is named: a copy for
/// each of them is the square of its size, and took 1.3 GB for one entry of 4,000 names.
#[derive(Debug, Clone, Default)]
pub struct Equivalences {
    groups: Vec<HashSet<String>>,
    /// The groups each course is in, as indexes of `groups`.
    of: HashMap<String, Vec<usize>>,
}

impl Equivalences {
    /// The courses of every group `course` is in, itself included, in no order. One that is
    /// in several of them comes as often.
    pub fn of(&self, course: &str) -> impl Iterator<Item = &str> {
        let groups = self.of.get(course).into_iter().flatten();
        groups.flat_map(|&group| self.groups[group].iter().map(String::as_str))
    }
}

impl FromIterator<HashSet<String>> for Equivalences {
    fn from_iter<I: IntoIterator<Item = HashSet<String>>>(groups: I) -> Self {
        let mut known = HashSet::new();
        let mut is_new = |group: &HashSet<String>| {
            let mut courses: Vec<String> = group.iter().cloned().collect();
            courses.sort_unstable();
            known.insert(courses)
        };
        let groups: Vec<_> = groups.into_iter().filter(|group| is_new(group)).collect();
        let mut of: HashMap<String, Vec<usize>> = HashMap::new();
        for (index, group) in groups.iter().enumerate() {
            for course in group {
                of.entry(course.clone()).or_default().push(index);
            }
        }
        Self { groups, of }
    }
}

/// Every course's equivalents, from the `{A, B, C}` groups the requirements name.
///
/// Groups are read from every requirement's course list and pool, and from its options'
/// requirements at any depth.
#[must_use]
pub fn build_equivalence_map<S: std::hash::BuildHasher>(
    requirements: &HashMap<String, Requirement, S>,
) -> Equivalences {
    equivalence_groups(requirements).into_iter().collect()
}

/// The `{A, B, C}` groups [`build_equivalence_map`] is of, as the requirements name them. One
/// can be there more than once.
#[must_use]
pub fn equivalence_groups<S: std::hash::BuildHasher>(
    requirements: &HashMap<String, Requirement, S>,
) -> Vec<HashSet<String>> {
    let mut groups = Vec::new();
    for req in requirements.values() {
        collect_equivalences(req, &mut groups);
    }
    groups
}

/// Add the equivalence groups `req` names, recursing into its options.
fn collect_equivalences(req: &Requirement, out: &mut Vec<HashSet<String>>) {
    let pool = req.from.as_ref().and_then(|f| f.courses.as_ref());
    for course_ref in req.courses.iter().chain(pool).flatten() {
        out.extend(parse_equivalent_courses(course_ref));
    }
    for option in req.options.iter().flatten() {
        for nested in &option.requirements {
            collect_equivalences(nested, out);
        }
    }
}

/// The courses as a [`School`] and the equivalence map, from a degree alone.
///
/// Needs no analysis, so a stored run's report can be drawn from its `document`.
#[must_use]
pub fn build_report_inputs(program: &crate::core::DegreeProgram) -> (School, Equivalences) {
    (
        build_school_from_program(program),
        build_equivalence_map(&program.requirements),
    )
}

/// The degree's courses as a [`School`], keyed by their document keys.
#[must_use]
pub fn build_school_from_program(program: &crate::core::DegreeProgram) -> School {
    let mut school = School::new(
        program
            .degree
            .institution
            .clone()
            .unwrap_or_else(|| "Unknown".to_string()),
    );

    for (key, course) in &program.courses {
        let mut school_course = crate::core::models::Course::new(
            course.name.clone(),
            course.prefix.clone(),
            course.number.clone(),
            course.credit_hours,
        );
        school_course.canonical_name = Some(key.clone());
        school_course
            .prerequisites_raw
            .clone_from(&course.prerequisites_raw);
        if let Some(raw) = &course.prerequisites_raw {
            school_course.prerequisites = parse_prerequisites_from_raw(raw);
        }
        school_course.corequisites.clone_from(&course.corequisites);
        school_course
            .typically_offered
            .clone_from(&course.typically_offered);
        school_course
            .gen_ed_attributes
            .clone_from(&course.gen_ed_attributes);

        // Keyed by the document key, not `prefix + number`: every lookup downstream is
        // by the plan's course id, which is the document key. A lab entry sharing its
        // lecture's prefix and number (`CHEM1410` / `CHEM1410L`, both `CHEM` `1410`)
        // would otherwise overwrite it in hash order, and a key that is not
        // `prefix + number` (`COMSW3137`) would miss and be credited as a placeholder.
        school.add_course_with_key(key.clone(), school_course);
    }

    school
}

/// The course keys a raw prerequisite expression names, in order, each once.
///
/// Operators, grouping and grade suffixes are dropped; a key is letters, digits and `_`
/// (`CS1_HONORS`, `CSE_12`). Examples:
/// - `"CS165[C]"` → `["CS165"]`
/// - `"(CS220[C] & CS165[C])"` → `["CS220", "CS165"]`
/// - `"CS162[C] | CS163[C] | CS164[C]"` → `["CS162", "CS163", "CS164"]`
pub fn parse_prerequisites_from_raw(raw: &str) -> Vec<String> {
    let mut prereqs = Vec::new();
    let cleaned = raw.replace(['(', ')', '&', '|', '[', ']'], " ");

    for part in cleaned.split_whitespace() {
        // A grade left by the bracket removal: `B`, `C+`, `B-`.
        if part.len() <= 2
            && part
                .chars()
                .all(|c| c.is_alphabetic() || c == '-' || c == '+')
        {
            continue;
        }

        if part.chars().next().is_some_and(char::is_alphabetic) {
            let key = part
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .map_or(part, |idx| &part[..idx]);
            if !key.is_empty() && !prereqs.contains(&key.to_string()) {
                prereqs.push(key.to_string());
            }
        }
    }

    prereqs
}

/// Parse equivalent courses from `{A, B, C}` syntax
///
/// Returns `Some(set)` if the input is an equivalent group, `None` otherwise.
fn parse_equivalent_courses(course_ref: &str) -> Option<HashSet<String>> {
    let Ok(CourseReference::Equivalent(courses)) = CourseReference::parse(course_ref) else {
        return None;
    };
    let courses: HashSet<String> = courses.into_iter().collect();
    (courses.len() > 1).then_some(courses)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(xs: &[&str]) -> HashSet<String> {
        xs.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn test_parse_prerequisites_from_raw_extracts_every_expression_form() {
        let cases: &[(&str, &[&str])] = &[
            ("CS165[C]", &["CS165"]),
            ("(CS220[C] & CS165[C])", &["CS220", "CS165"]),
            (
                "CS162[C] | CS163[C] | CS164[C]",
                &["CS162", "CS163", "CS164"],
            ),
            (
                "(MATH215 | MATH241) & ICS111[B-]",
                &["MATH215", "MATH241", "ICS111"],
            ),
            ("CS101&CS102|CS103", &["CS101", "CS102", "CS103"]),
            ("CS101 | (CS101 & CS102)", &["CS101", "CS102"]),
            ("MATH1310G[C+]", &["MATH1310G"]),
            ("CSE_12 & CS1_HONORS", &["CSE_12", "CS1_HONORS"]),
            ("", &[]),
            ("   ", &[]),
            ("[C] & ()", &[]),
        ];
        for (raw, expected) in cases {
            assert_eq!(
                parse_prerequisites_from_raw(raw),
                *expected,
                "raw = {raw:?}"
            );
        }
    }

    #[test]
    fn test_parse_equivalent_courses_needs_a_braced_group_of_two_or_more() {
        assert_eq!(
            parse_equivalent_courses("{MATH215, MATH241, MATH251A}"),
            Some(set(&["MATH215", "MATH241", "MATH251A"]))
        );
        assert_eq!(
            parse_equivalent_courses("{CS201,PHIL201}"),
            Some(set(&["CS201", "PHIL201"]))
        );
        assert_eq!(
            parse_equivalent_courses("{A101, , B101,}"),
            Some(set(&["A101", "B101"]))
        );
        for s in [
            "CS101",
            "{CS101}",
            "{}",
            "{CS101, CS101}",
            "[CHEM161, CHEM161L]",
            "{CS101, CS102",
        ] {
            assert_eq!(parse_equivalent_courses(s), None, "{s:?}");
        }
    }

    #[test]
    fn test_build_equivalence_map_reads_courses_pools_and_options_at_any_depth() {
        let reqs: HashMap<String, Requirement> = serde_yaml::from_str(
            r#"
calculus: {name: C, type: all, category: major, courses: ["{MATH215, MATH241}", "CS101", "{SOLO}"]}
electives: {name: E, type: select, category: major, count: 1, from: {courses: ["{CS201, PHIL201}"]}}
track:
  name: T
  type: one_of
  category: major
  options:
    - id: a
      name: A
      requirements:
        - {name: A1, type: all, courses: ["{STAT301, MATH371}"]}
        - {name: A2, type: select, count: 1, from: {courses: ["{ECE101, EE101}"]}}
"#,
        )
        .expect("requirements parse");
        let eq = build_equivalence_map(&reqs);
        let of = |course: &str| eq.of(course).map(str::to_string).collect::<HashSet<_>>();
        assert_eq!(of("MATH241"), set(&["MATH215", "MATH241"]));
        assert_eq!(of("PHIL201"), set(&["CS201", "PHIL201"]));
        assert_eq!(of("STAT301"), set(&["STAT301", "MATH371"]));
        assert_eq!(
            of("EE101"),
            set(&["ECE101", "EE101"]),
            "an option's pool counts too"
        );
        assert_eq!(eq.of("CS101").chain(eq.of("SOLO")).count(), 0);
        assert_eq!(eq.of.len(), 8);
    }

    /// A course of two groups has both, and those it shares neither with stay apart.
    #[test]
    fn a_course_in_two_groups_has_the_courses_of_both() {
        let eq: Equivalences = [set(&["A1", "B1"]), set(&["A1", "C1"])]
            .into_iter()
            .collect();
        let of = |course: &str| eq.of(course).map(str::to_string).collect::<HashSet<_>>();
        assert_eq!(of("A1"), set(&["A1", "B1", "C1"]));
        assert_eq!(of("B1"), set(&["A1", "B1"]));
    }

    /// 100 KB of interchangeable courses are 100 KB, and not that for each of them.
    #[test]
    fn a_group_is_kept_once_however_large_it_is() {
        let group: HashSet<String> = (0..20_000).map(|n| format!("C{n}")).collect();
        let eq: Equivalences = std::iter::once(group).collect();
        assert_eq!((eq.groups.len(), eq.of("C7").count()), (1, 20_000));
        // And once however often it is named.
        let named = [set(&["A1", "B1"]), set(&["B1", "A1"]), set(&["B1", "C1"])];
        let eq: Equivalences = named.into_iter().collect();
        assert_eq!((eq.groups.len(), eq.of("A1").count()), (2, 2));
    }

    /// Two entries sharing `prefix + number` and a key that is not `prefix + number`
    /// must each be found under their own key with their own credits. Keying by
    /// `Course::key()` lost the lecture or the lab at random and credited
    /// `COMSW3137` as a 3-credit placeholder.
    #[test]
    fn test_build_school_from_program_keys_by_document_key() {
        let json = r#"{
            "degree": {"name": "T", "institution": "T", "total_credits": 8},
            "requirements": {"core": {"type": "all", "category": "major",
                "courses": ["CHEM1410", "CHEM1410L", "COMSW3137"]}},
            "courses": {
                "CHEM1410":  {"name": "Chem",     "prefix": "CHEM", "number": "1410", "credit_hours": 3.0},
                "CHEM1410L": {"name": "Chem Lab", "prefix": "CHEM", "number": "1410", "credit_hours": 1.0},
                "COMSW3137": {"name": "Data Str", "prefix": "COMS", "number": "3137", "credit_hours": 4.0}
            }
        }"#;
        let program = crate::core::degree::parse_degree_json(json)
            .expect("inline degree fixture should parse");
        let school = build_school_from_program(&program);
        for (key, credits) in [("CHEM1410", 3.0), ("CHEM1410L", 1.0), ("COMSW3137", 4.0)] {
            let course = school
                .get_course(key)
                .unwrap_or_else(|| panic!("{key} missing from School"));
            assert!(
                (course.credit_hours - credits).abs() < f32::EPSILON,
                "{key}: {} credits, expected {credits}",
                course.credit_hours
            );
        }
    }
}
