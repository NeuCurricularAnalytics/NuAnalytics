//! How many of a degree's courses have a prerequisite recorded: a sign of how complete the
//! document is, and not of the degree.

use std::collections::HashMap;

use crate::core::models::course::Course;
use crate::core::prerequisite_parser::{parse_to_ast, PrereqExpr};

/// How many courses have a prerequisite recorded.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordedPrerequisites {
    /// The courses with a prerequisite that names at least one course. A corequisite is none,
    /// and neither is text that names no course, such as "consent of instructor".
    pub with: usize,
    /// The courses the document defines.
    pub defined: usize,
}

impl RecordedPrerequisites {
    /// Count those of a degree's `courses`.
    #[must_use]
    pub fn of<S: std::hash::BuildHasher>(courses: &HashMap<String, Course, S>) -> Self {
        let has_one = |course: &&Course| {
            let prerequisites = course.prerequisites_raw.as_deref();
            let prerequisites = prerequisites.and_then(parse_to_ast);
            prerequisites.is_some_and(|expression| names_a_course(&expression, courses))
        };
        Self {
            with: courses.values().filter(has_one).count(),
            defined: courses.len(),
        }
    }

    /// The part of the courses that have one. `None` when there are no courses.
    #[must_use]
    pub fn share(self) -> Option<f64> {
        // Counts of courses, far below where an f64 stops being exact.
        #[allow(clippy::cast_precision_loss)]
        (self.defined > 0).then(|| self.with as f64 / self.defined as f64)
    }
}

fn names_a_course<S: std::hash::BuildHasher>(
    expression: &PrereqExpr,
    courses: &HashMap<String, Course, S>,
) -> bool {
    match expression {
        // A key of the document, or what looks like a course it does not define: a number and
        // no words, as `MATH 120` and `15-112` have and `Junior standing` or `60 credits` not.
        PrereqExpr::Course(text) => {
            let has_number = text.contains(|c: char| c.is_ascii_digit());
            courses.contains_key(text) || has_number && !text.contains(char::is_lowercase)
        }
        PrereqExpr::All(parts) | PrereqExpr::Any(parts) => {
            parts.iter().any(|part| names_a_course(part, courses))
        }
    }
}
