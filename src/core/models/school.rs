//! School model

use super::{Course, Degree, Plan};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// Represents an educational institution
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct School {
    /// School name
    pub name: String,

    /// Courses offered by the school, indexed by course key (PREFIXNUMBER)
    courses: HashMap<String, Course>,

    /// Degrees offered by the school
    pub degrees: Vec<Degree>,

    /// Curriculum plans offered by the school
    pub plans: Vec<Plan>,
}

impl School {
    /// Create a new school
    ///
    /// # Arguments
    /// * `name` - School name
    #[must_use]
    pub fn new(name: String) -> Self {
        Self {
            name,
            courses: HashMap::new(),
            degrees: Vec::new(),
            plans: Vec::new(),
        }
    }

    /// Add a course to the school
    ///
    /// # Arguments
    /// * `course` - Course to add
    ///
    /// # Returns
    /// `true` if the course was added, `false` if a course with that key already exists
    /// Add a course to the school (fails if key already exists)
    ///
    /// # Arguments
    /// * `course` - The course to add
    ///
    /// # Returns
    /// true if the course was added, false if a course with the same key already exists
    pub fn add_course(&mut self, course: Course) -> bool {
        let key = course.key();
        self.courses.insert(key, course).is_none()
    }

    /// Add a course with a custom key (for handling deduplication)
    ///
    /// # Arguments
    /// * `key` - Custom key for the course
    /// * `course` - The course to add
    pub fn add_course_with_key(&mut self, key: String, course: Course) {
        self.courses.insert(key, course);
    }

    /// Get a course by its storage key (which may include deduplicated suffixes)
    ///
    /// # Arguments
    /// * `storage_key` - The key used to store the course in the `HashMap`
    ///
    /// # Returns
    /// A reference to the course, or `None` if not found
    #[must_use]
    pub fn get_course(&self, storage_key: &str) -> Option<&Course> {
        self.courses.get(storage_key)
    }

    /// Get all courses
    #[must_use]
    pub fn courses(&self) -> Vec<&Course> {
        self.courses.values().collect()
    }

    /// Get all courses with their storage keys
    ///
    /// # Returns
    /// An iterator over (`storage_key`, course) pairs
    pub fn courses_with_keys(&self) -> impl Iterator<Item = (&String, &Course)> {
        self.courses.iter()
    }

    /// Add a degree to the school
    pub fn add_degree(&mut self, degree: Degree) {
        self.degrees.push(degree);
    }

    /// Get a degree by its ID
    ///
    /// # Arguments
    /// * `degree_id` - Degree identifier (e.g., "BS Computer Science")
    ///
    /// # Returns
    /// A reference to the degree, or `None` if not found
    #[must_use]
    pub fn get_degree(&self, degree_id: &str) -> Option<&Degree> {
        self.degrees.iter().find(|d| d.degree_id() == degree_id)
    }

    /// Add a plan to the school
    pub fn add_plan(&mut self, plan: Plan) {
        self.plans.push(plan);
    }

    /// Build a directed acyclic graph (DAG) of course prerequisites
    ///
    /// # Returns
    /// A DAG with all courses and their prerequisite relationships
    #[must_use]
    pub fn build_dag(&self) -> super::DAG {
        let mut dag = super::DAG::new();

        // Add all courses to the DAG using the keys they're stored under
        for stored_key in self.courses.keys() {
            dag.add_course(stored_key.clone());
        }

        // Add prerequisite relationships
        // Note: prerequisite keys stored in course.prerequisites are already the stored keys
        // (including deduplication suffixes), so we can add them directly to the DAG
        for (stored_key, course) in &self.courses {
            for prereq_key in &course.prerequisites {
                // Check if this prerequisite key exists in our courses
                if self.courses.contains_key(prereq_key) {
                    dag.add_prerequisite(stored_key.clone(), prereq_key.as_str());
                }
            }

            for coreq_key in &course.corequisites {
                // Check if this corequisite key exists in our courses
                if self.courses.contains_key(coreq_key) {
                    dag.add_corequisite(stored_key.clone(), coreq_key.as_str());
                }
            }

            for coreq_key in &course.strict_corequisites {
                if self.courses.contains_key(coreq_key) {
                    dag.add_corequisite(stored_key.clone(), coreq_key.as_str());
                }
            }
        }

        dag
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_school_creation() {
        let school = School::new("Northeastern University".to_string());

        assert_eq!(school.name, "Northeastern University");
        crate::test_util::assert_empty(&school.courses());
        crate::test_util::assert_empty(&school.degrees);
        crate::test_util::assert_empty(&school.plans);
    }

    #[test]
    fn test_add_and_get_course() {
        let mut school = School::new("Test University".to_string());

        let course = Course::new(
            "Discrete Structures".to_string(),
            "CS".to_string(),
            "1800".to_string(),
            4.0,
        );

        assert!(school.add_course(course));

        let retrieved = school.get_course("CS1800");
        assert!(retrieved.is_some());
        assert_eq!(retrieved.unwrap().name, "Discrete Structures");
    }

    #[test]
    fn test_add_duplicate_course() {
        let mut school = School::new("Test University".to_string());

        let course1 = Course::new(
            "Discrete Structures".to_string(),
            "CS".to_string(),
            "1800".to_string(),
            4.0,
        );

        let course2 = Course::new(
            "Different Name".to_string(),
            "CS".to_string(),
            "1800".to_string(),
            4.0,
        );

        assert!(school.add_course(course1));
        assert!(!school.add_course(course2)); // Should fail - duplicate key

        assert_eq!(school.courses().len(), 1);
    }

    #[test]
    fn test_course_lookup() {
        let mut school = School::new("Test University".to_string());

        for i in 1..=5 {
            let course = Course::new(
                format!("Course {i}"),
                "CS".to_string(),
                format!("{i}000"),
                4.0,
            );
            school.add_course(course);
        }

        assert!(school.get_course("CS3000").is_some());
        assert!(school.get_course("CS9999").is_none());
    }

    #[test]
    fn test_add_degree() {
        let mut school = School::new("Test University".to_string());

        let degree = Degree::new(
            "Computer Science".to_string(),
            "BS".to_string(),
            Some("11.0701".to_string()),
            "semester".to_string(),
        );

        school.add_degree(degree);

        assert_eq!(school.degrees.len(), 1);

        let retrieved = school.get_degree("BS Computer Science");
        assert!(retrieved.is_some());
        assert_eq!(retrieved.unwrap().cip_code, Some("11.0701".to_string()));
    }

    #[test]
    fn test_add_plan() {
        let mut school = School::new("Test University".to_string());

        let plan = Plan::new(
            "Standard Track".to_string(),
            "BS Computer Science".to_string(),
        );

        school.add_plan(plan);

        assert_eq!(school.plans.len(), 1);
    }

    #[test]
    fn test_courses_iteration() {
        let mut school = School::new("Test University".to_string());

        school.add_course(Course::new(
            "C1".to_string(),
            "CS".to_string(),
            "1800".to_string(),
            4.0,
        ));
        school.add_course(Course::new(
            "C2".to_string(),
            "CS".to_string(),
            "2510".to_string(),
            4.0,
        ));

        let courses = school.courses();
        assert_eq!(courses.len(), 2);

        let keys: Vec<String> = courses.iter().map(|c| c.key()).collect();
        assert!(keys.contains(&"CS1800".to_string()));
        assert!(keys.contains(&"CS2510".to_string()));
    }
}
