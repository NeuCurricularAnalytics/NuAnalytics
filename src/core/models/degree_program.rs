//! Degree program structure for YAML deserialization
//!
//! A degree program consists of:
//! - Degree metadata (name, institution, requirements, etc.)
//! - Requirements mapping (ID -> Requirement)
//! - Courses mapping (subject+number -> Course)

use serde::{Deserialize, Serialize, Serializer};
use std::collections::{BTreeMap, HashMap};

use super::degree::Requirement;
use super::{Course, Degree};
use crate::core::prerequisite_parser::minimum_grades;

/// Serialize `map` in key order, so writing a degree twice gives the same file.
fn in_key_order<T, S>(map: &HashMap<String, T>, serializer: S) -> Result<S::Ok, S::Error>
where
    T: Serialize,
    S: Serializer,
{
    map.iter().collect::<BTreeMap<_, _>>().serialize(serializer)
}

/// A complete degree program with metadata, requirements, and courses
///
/// This is the top-level structure deserialized from YAML degree files.
/// It combines:
/// - A `Degree` for program metadata
/// - A requirements map for degree requirements
/// - A courses map for course definitions
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DegreeProgram {
    /// Degree metadata (id, institution, credits, GPA, etc.)
    pub degree: Degree,

    /// Requirements mapping (requirement ID -> Requirement definition)
    #[serde(serialize_with = "in_key_order")]
    pub requirements: HashMap<String, Requirement>,

    /// Courses mapping (course key like "ICS111" -> Course)
    #[serde(serialize_with = "in_key_order")]
    pub courses: HashMap<String, Course>,

    /// Caveats the corpus builder recorded about this degree — e.g. "`cip_code` 11.0701
    /// inferred from program name; not stated in the catalog". Provenance, not data:
    /// nothing reads them, but dropping them silently strips a quality caveat from
    /// nearly every degree in the corpus.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conversion_warnings: Vec<String>,

    /// Hand corrections applied to this degree, recorded by the corpus builder.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub corrections_applied: Vec<String>,
}

impl DegreeProgram {
    /// Get all courses that are cross-listed with the given course
    ///
    /// This follows the cross-listing relationship to find all equivalent courses.
    /// If the course is not cross-listed, returns an empty vector.
    ///
    /// # Arguments
    /// * `course_key` - The course key to look up (e.g., "CS201")
    ///
    /// # Returns
    /// A vector of course keys that are cross-listed with the given course
    ///
    /// # Example
    /// ```no_run
    /// use nu_analytics::core::degree::load_degree_from_yaml;
    ///
    /// let program = load_degree_from_yaml("samples/degrees/csu-cs-bscs-general.yaml").unwrap();
    /// let equivalents = program.get_cross_listed_courses("CS201");
    /// // Returns ["PHIL201"] since CS201 is cross-listed with PHIL201
    /// ```
    #[must_use]
    pub fn get_cross_listed_courses(&self, course_key: &str) -> Vec<String> {
        self.courses
            .get(course_key)
            .and_then(|course| course.cross_listed_as.as_ref())
            .cloned()
            .unwrap_or_default()
    }

    /// Check if two courses are cross-listed (equivalent)
    ///
    /// Returns true if either course lists the other in its `cross_listed_as` field.
    ///
    /// # Arguments
    /// * `course_a` - First course key
    /// * `course_b` - Second course key
    ///
    /// # Returns
    /// True if the courses are cross-listed with each other
    #[must_use]
    pub fn are_cross_listed(&self, course_a: &str, course_b: &str) -> bool {
        self.courses
            .get(course_a)
            .is_some_and(|c| c.is_cross_listed_with(course_b))
            || self
                .courses
                .get(course_b)
                .is_some_and(|c| c.is_cross_listed_with(course_a))
    }

    /// Get all courses that are equivalent to the given course
    ///
    /// This returns a set of all courses that should be treated as equivalent,
    /// including the original course itself. Useful for plan validation to ensure
    /// students don't take multiple equivalent courses.
    ///
    /// # Arguments
    /// * `course_key` - The course key to look up
    ///
    /// # Returns
    /// A set of all equivalent course keys including the original
    #[must_use]
    pub fn get_equivalent_course_set(&self, course_key: &str) -> Vec<String> {
        let mut equivalents = vec![course_key.to_string()];
        equivalents.extend(self.get_cross_listed_courses(course_key));
        equivalents
    }

    /// What a copy of this degree that keeps `kept` minimum grades of its prerequisites leaves
    /// out, as a sentence. The unified JSON has no place for them.
    #[must_use]
    pub fn grades_left_out(&self, kept: usize) -> Option<String> {
        let left_out = self.minimum_grades().saturating_sub(kept);
        (left_out > 0).then(|| {
            let (grades, are) = if left_out == 1 {
                ("minimum grade", "is")
            } else {
                ("minimum grades", "are")
            };
            format!(
                "{left_out} {grades} in prerequisites, such as the [C] of CS165[C], {are} not in \
                 the copy"
            )
        })
    }

    /// How many minimum grades its prerequisites ask for.
    #[must_use]
    pub fn minimum_grades(&self) -> usize {
        let raw = self
            .courses
            .values()
            .map(|course| &course.prerequisites_raw);
        raw.flatten().map(|raw| minimum_grades(raw)).sum()
    }

    /// What it means that `included` courses are ones the document does not define, as a
    /// sentence. A misspelled one would otherwise be in every plan without a word.
    #[must_use]
    pub fn undefined_includes(&self, included: &[String]) -> Option<String> {
        let unknown = included.iter().filter(|c| !self.courses.contains_key(*c));
        let unknown: Vec<&str> = unknown.map(String::as_str).collect();
        (!unknown.is_empty()).then(|| {
            format!(
                "included, but not defined in the document: {}. Each counts as a placeholder of \
                 3 credits; check the spelling",
                unknown.join(", ")
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_without_the_minimum_grades_says_how_many_it_leaves_out() {
        let mut program = make_program();
        assert_eq!(program.grades_left_out(0), None);
        let raw = "[CHEM111, CHEM111L] & (CS101[C] | MATH124[B+])";
        let course = program.courses.values_mut().next().expect("a course");
        course.prerequisites_raw = Some(raw.to_string());
        // A bundle has brackets too, and no grade.
        assert_eq!(program.minimum_grades(), 2);
        let said = program.grades_left_out(0).expect("some");
        assert!(
            said.starts_with("2 minimum grades in prerequisites"),
            "{said}"
        );
        let said = program.grades_left_out(1).expect("one");
        assert!(
            said.starts_with("1 minimum grade in") && said.contains("is not in"),
            "{said}"
        );
        assert_eq!(program.grades_left_out(2), None);
    }

    #[test]
    fn an_included_course_that_is_not_defined_is_named() {
        let program = make_program();
        let of = |courses: &[&str]| {
            let courses: Vec<String> = courses.iter().map(ToString::to_string).collect();
            program.undefined_includes(&courses)
        };
        assert_eq!(of(&["CS101"]), None);
        let said = of(&["CS101", "NOPE1", "NOPE2"]).expect("two");
        assert!(said.contains("document: NOPE1, NOPE2."), "{said}");
    }

    fn make_program() -> DegreeProgram {
        let mut courses = HashMap::new();

        let cs101 = Course::new(
            "Intro to CS".to_string(),
            "CS".to_string(),
            "101".to_string(),
            4.0,
        );
        // No cross-listing

        let mut cs201 = Course::new(
            "Ethics in Computing".to_string(),
            "CS".to_string(),
            "201".to_string(),
            4.0,
        );
        cs201.cross_listed_as = Some(vec!["PHIL201".to_string()]);

        let mut phil201 = Course::new(
            "Ethics in Computing".to_string(),
            "PHIL".to_string(),
            "201".to_string(),
            4.0,
        );
        phil201.cross_listed_as = Some(vec!["CS201".to_string()]);

        courses.insert("CS101".to_string(), cs101);
        courses.insert("CS201".to_string(), cs201);
        courses.insert("PHIL201".to_string(), phil201);

        DegreeProgram {
            degree: Degree::new(
                "Computer Science".to_string(),
                "BS".to_string(),
                None,
                "semester".to_string(),
            ),
            requirements: HashMap::new(),
            courses,
            conversion_warnings: Vec::new(),
            corrections_applied: Vec::new(),
        }
    }

    #[test]
    fn test_get_cross_listed_courses() {
        let program = make_program();
        let cross = program.get_cross_listed_courses("CS201");
        assert_eq!(cross, vec!["PHIL201".to_string()]);
    }

    #[test]
    fn test_get_cross_listed_courses_none() {
        let program = make_program();
        let cross = program.get_cross_listed_courses("CS101");
        crate::test_util::assert_empty(&cross);
    }

    #[test]
    fn test_get_cross_listed_courses_missing() {
        let program = make_program();
        let cross = program.get_cross_listed_courses("NONEXISTENT");
        crate::test_util::assert_empty(&cross);
    }

    #[test]
    fn test_are_cross_listed() {
        let program = make_program();
        assert!(program.are_cross_listed("CS201", "PHIL201"));
        assert!(program.are_cross_listed("PHIL201", "CS201")); // symmetric
        assert!(!program.are_cross_listed("CS101", "CS201"));
    }

    #[test]
    fn test_get_equivalent_course_set() {
        let program = make_program();
        let equiv = program.get_equivalent_course_set("CS201");
        assert!(equiv.contains(&"CS201".to_string()));
        assert!(equiv.contains(&"PHIL201".to_string()));
        assert_eq!(equiv.len(), 2);
    }

    #[test]
    fn test_get_equivalent_course_set_no_cross_listing() {
        let program = make_program();
        let equiv = program.get_equivalent_course_set("CS101");
        assert_eq!(equiv, vec!["CS101".to_string()]);
    }
}
