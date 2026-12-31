//! The general-education credits that the rest of a plan already carries.
//!
//! One course can count twice: MATH241 is a calculus course and has the attribute `FQ`. A
//! general-education requirement for `FQ` then needs that much less, or a plan would hold more
//! credits than the degree asks for.

use crate::core::models::course::Course;
use std::collections::{HashMap, HashSet};

/// The courses of a plan by the general-education attributes they carry.
#[derive(Debug, Clone, Default)]
pub struct GenEdTracker {
    /// For each attribute, its courses and their credits: `"FQ"` has MATH241 and ICS141, 7.0.
    carried: HashMap<String, (Vec<String>, f32)>,
}

impl GenEdTracker {
    /// Create a new empty tracker
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Count a course for each of its attributes, and once for each group they are of: `FGA` is
    /// also `FG`.
    pub fn record_course(&mut self, course_key: &str, course: &Course) {
        let attributes = course.gen_ed_attributes.iter().flatten();
        let mut groups = HashSet::new();
        for attribute in attributes {
            let group = get_parent_category(attribute).filter(|group| groups.insert(group.clone()));
            for code in std::iter::once(attribute.clone()).chain(group) {
                let (courses, credits) = self.carried.entry(code).or_default();
                courses.push(course_key.to_string());
                *credits += course.credit_hours;
            }
        }
    }

    /// The credits carried for an attribute.
    #[must_use]
    pub fn satisfied_credits(&self, code: &str) -> f32 {
        self.carried.get(code).map_or(0.0, |(_, credits)| *credits)
    }

    /// The courses that carry an attribute.
    #[must_use]
    pub fn courses_satisfying(&self, code: &str) -> &[String] {
        self.carried.get(code).map_or(&[], |(courses, _)| courses)
    }
}

/// Extract parent category from a gen-ed subcategory code
///
/// Many gen-ed systems have grouped requirements where subcategories
/// like "FGA", "FGB", "FGC" all contribute to a parent "FG" requirement.
///
/// # Examples
/// - "FGA" -> Some("FG")
/// - "DA" -> Some("D") (Arts within Diversification)
/// - "FQ" -> None (standalone, not a subcategory)
fn get_parent_category(code: &str) -> Option<String> {
    // The codes below are taken apart by byte, and a code is letters. A name written out in
    // another language (`"Métodos"`) is standalone.
    if !code.is_ascii() {
        return None;
    }

    // Common patterns for subcategories:
    // - 2-letter base + 1-letter suffix: "FGA" -> "FG"
    // - 1-letter base + 1-letter suffix: "DA" -> "D"

    if code.len() >= 3 {
        // Check for 2-letter parent + suffix pattern (e.g., "FGA" -> "FG")
        let parent = &code[..2];
        let suffix = &code[2..];
        if suffix.len() == 1 && suffix.chars().all(|c| c.is_ascii_alphabetic()) {
            return Some(parent.to_string());
        }
    }

    if code.len() == 2 {
        // Check for 1-letter parent + suffix pattern (e.g., "DA" -> "D")
        // But avoid false positives like "FQ" which is standalone
        let first = &code[..1];
        let second = &code[1..];

        // Common single-letter parents: D (Diversification), G (Global)
        // These typically have alphabetic suffixes
        if matches!(first, "D" | "G") && second.chars().all(|c| c.is_ascii_alphabetic()) {
            return Some(first.to_string());
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_course_counts_for_each_attribute_and_once_for_a_group() {
        let mut tracker = GenEdTracker::new();
        for (key, credits, attributes) in [
            ("MATH241", 4.0, vec!["FQ"]),
            ("ICS141", 3.0, vec!["FQ"]),
            ("HIST151", 3.0, vec!["FGA", "FGB"]),
        ] {
            let course = Course {
                credit_hours: credits,
                gen_ed_attributes: Some(attributes.into_iter().map(String::from).collect()),
                ..Default::default()
            };
            tracker.record_course(key, &course);
        }
        assert_eq!(tracker.courses_satisfying("FQ"), ["MATH241", "ICS141"]);
        for (code, credits) in [("FQ", 7.0), ("FGA", 3.0), ("FG", 3.0), ("FW", 0.0)] {
            let carried = tracker.satisfied_credits(code);
            assert!(
                (carried - credits).abs() < f32::EPSILON,
                "{code}: {carried}"
            );
        }
        assert_eq!(tracker.courses_satisfying("FG"), ["HIST151"]);
    }

    #[test]
    fn test_get_parent_category() {
        assert_eq!(get_parent_category("FGA"), Some("FG".to_string()));
        assert_eq!(get_parent_category("FGB"), Some("FG".to_string()));
        assert_eq!(get_parent_category("DA"), Some("D".to_string()));
        assert_eq!(get_parent_category("DH"), Some("D".to_string()));
        assert_eq!(get_parent_category("FQ"), None); // Standalone
        assert_eq!(get_parent_category("FW"), None); // Standalone
        for name in ["Métodos", "Lógica", "É", "H–S"] {
            assert_eq!(get_parent_category(name), None, "{name}");
        }
    }
}
