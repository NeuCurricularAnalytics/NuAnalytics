//! Plan variant representation for degree analysis
//!
//! Represents a single possible plan through a degree program,
//! capturing the specific courses chosen for each requirement.

use std::collections::{HashMap, HashSet};

/// `requirement_choices` key listing the prerequisites that expansion added to a plan.
pub const PREREQUISITES_KEY: &str = "_prerequisites";

/// `requirement_choices` key listing a plan's free-elective filler (`ELEC001`, …).
pub const ELECTIVE_PLACEHOLDERS_KEY: &str = "_elective_placeholders";

/// A specific plan variant through a degree program
///
/// Represents one possible way to complete all degree requirements,
/// with specific course selections for each variable requirement.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanVariant {
    /// All courses in this plan (unique, sorted for consistency)
    pub courses: Vec<String>,

    /// Mapping from requirement ID to chosen courses for that requirement. Besides the
    /// degree's own requirement ids it can hold synthetic keys, such as
    /// [`PREREQUISITES_KEY`] and [`ELECTIVE_PLACEHOLDERS_KEY`].
    pub requirement_choices: HashMap<String, Vec<String>>,

    /// Total credits in this plan
    pub total_credits: f32,

    /// Fingerprint for duplicate detection (hash of sorted courses)
    fingerprint: u64,
}

impl PlanVariant {
    /// Create a new plan variant from requirement choices
    ///
    /// # Arguments
    /// * `requirement_choices` - Map of requirement ID to selected courses
    /// * `course_credits` - Map of course key to credits for total calculation
    #[must_use]
    pub fn new(
        requirement_choices: HashMap<String, Vec<String>>,
        course_credits: &HashMap<String, f32>,
    ) -> Self {
        // Collect all unique courses
        let mut course_set: HashSet<String> = HashSet::new();
        for courses in requirement_choices.values() {
            course_set.extend(courses.iter().cloned());
        }

        // Sort for consistent ordering
        let mut courses: Vec<String> = course_set.into_iter().collect();
        courses.sort();

        // Placeholders have no catalog entry; their credits come from their names.
        let total_credits = courses
            .iter()
            .map(|c| {
                course_credits
                    .get(c)
                    .copied()
                    .unwrap_or_else(|| crate::core::degree::placeholder::placeholder_credits(c))
            })
            .sum();

        // Compute fingerprint for duplicate detection
        let fingerprint = Self::compute_fingerprint(&courses);

        Self {
            courses,
            requirement_choices,
            total_credits,
            fingerprint,
        }
    }

    /// Create a plan variant with pre-computed values (for efficiency)
    #[must_use]
    pub fn from_parts(
        courses: Vec<String>,
        requirement_choices: HashMap<String, Vec<String>>,
        total_credits: f32,
    ) -> Self {
        let fingerprint = Self::compute_fingerprint(&courses);
        Self {
            courses,
            requirement_choices,
            total_credits,
            fingerprint,
        }
    }

    /// Get the fingerprint for duplicate detection
    #[must_use]
    pub const fn fingerprint(&self) -> u64 {
        self.fingerprint
    }

    /// Get the number of courses in this plan
    #[must_use]
    #[allow(clippy::missing_const_for_fn)] // Vec::len() is not const
    pub fn course_count(&self) -> usize {
        self.courses.len()
    }

    /// Check if a specific course is in this plan
    #[must_use]
    pub fn contains_course(&self, course: &str) -> bool {
        self.courses.binary_search(&course.to_string()).is_ok()
    }

    /// Compute a fingerprint hash from sorted courses
    fn compute_fingerprint(courses: &[String]) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        courses.hash(&mut hasher);
        hasher.finish()
    }
}

impl std::fmt::Display for PlanVariant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Plan({} courses, {:.1} credits)",
            self.courses.len(),
            self.total_credits
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_credits() -> HashMap<String, f32> {
        let mut credits = HashMap::new();
        credits.insert("CS1000".to_string(), 4.0);
        credits.insert("CS2000".to_string(), 4.0);
        credits.insert("CS3000".to_string(), 4.0);
        credits.insert("MATH1000".to_string(), 3.0);
        credits.insert("MATH2000".to_string(), 3.0);
        credits
    }

    #[test]
    fn test_plan_variant_creation() {
        let credits = sample_credits();
        let mut choices = HashMap::new();
        choices.insert(
            "core".to_string(),
            vec!["CS1000".to_string(), "CS2000".to_string()],
        );
        choices.insert("math".to_string(), vec!["MATH1000".to_string()]);

        let plan = PlanVariant::new(choices, &credits);

        assert_eq!(plan.course_count(), 3);
        assert!((plan.total_credits - 11.0).abs() < f32::EPSILON);
        assert!(plan.contains_course("CS1000"));
        assert!(plan.contains_course("MATH1000"));
        assert!(!plan.contains_course("CS9999"));
    }

    #[test]
    fn test_a_fingerprint_is_of_the_courses_and_not_of_the_choices() {
        let plan = |choices: &[(&str, &str)]| {
            let choices = choices
                .iter()
                .map(|(id, c)| ((*id).to_string(), vec![(*c).to_string()]));
            PlanVariant::new(choices.collect(), &sample_credits()).fingerprint()
        };
        let one = plan(&[("req1", "CS1000"), ("req2", "CS2000")]);
        assert_eq!(one, plan(&[("req2", "CS1000"), ("req1", "CS2000")]));
        assert_ne!(one, plan(&[("req1", "CS1000")]));
    }

    #[test]
    fn test_plan_variant_display() {
        let credits = sample_credits();
        let mut choices = HashMap::new();
        choices.insert(
            "core".to_string(),
            vec!["CS1000".to_string(), "CS2000".to_string()],
        );

        let plan = PlanVariant::new(choices, &credits);
        let display = format!("{plan}");

        assert!(display.contains("2 courses"));
        assert!(display.contains("8.0 credits"));
    }

    #[test]
    fn test_plan_variant_default_credits() {
        // Course not in credits map should default to 3.0
        let credits = HashMap::new();
        let mut choices = HashMap::new();
        choices.insert("req".to_string(), vec!["UNKNOWN100".to_string()]);

        let plan = PlanVariant::new(choices, &credits);
        assert!((plan.total_credits - 3.0).abs() < f32::EPSILON);
    }
}
