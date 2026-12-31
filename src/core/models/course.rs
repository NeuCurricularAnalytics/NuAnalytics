//! Course model

use crate::core::prerequisite_parser::{exceeds_max_nesting, PrereqExpr, MAX_NESTING_DEPTH};
use serde::{de::Error, Deserialize, Deserializer, Serialize};

/// Variable credit range for courses with flexible credits
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreditRange {
    /// Minimum credits
    pub min: u32,
    /// Maximum credits
    pub max: u32,
}

/// Represents a course in a curriculum
///
/// This struct supports both CSV plan loading (basic fields) and
/// full YAML degree loading (extended fields). Optional fields
/// are populated when loading from YAML degree definitions.
///
/// # Note on Complex Prerequisites
/// Currently, prerequisites are stored as a flat list with implicit AND semantics.
/// However, real curricula often have complex boolean expressions like:
/// - "CS101 OR CS102"
/// - "(CS101 AND MATH156) OR CS200"
/// - "CS101 OR (CS102 AND MATH156)"
///
/// Several approaches to handle complex prerequisites:
///
/// 1. **Disjunctive Normal Form (DNF)**: Store as `Vec<Vec<String>>` where
///    outer Vec is OR, inner Vec is AND. Example: `[[\"CS101\"], [\"CS102\", \"MATH156\"]]`
///    means CS101 OR (CS102 AND MATH156). This is a standard form in logic.
///
/// 2. **Prerequisite Expression Trees**: Use a recursive enum:
///    ```ignore
///    enum PrereqExpr {
///        Course(String),
///        And(Vec<PrereqExpr>),
///        Or(Vec<PrereqExpr>),
///    }
///    ```
///    This can represent any boolean expression and is most flexible.
///
/// 3. **Virtual Courses**: Create synthetic course keys like `\"CS101_OR_CS102\"` or
///    `\"CS101_AND_MATH156\"` in the DAG. Each virtual course represents a requirement
///    that can be satisfied by its components.
///
/// 4. **Hypergraph Representation**: Extend DAG to support hyperedges where a single
///    edge can connect to multiple prerequisite sets with boolean operators.
///
/// 5. **Choice Resolution at Plan Build Time** (Recommended for Plan Analysis): The Course
///    struct stores the full prerequisite expression (using one of the above approaches),
///    but when building a DAG from a Plan, the plan specifies which alternative was chosen.
///    This keeps plan DAGs simple while preserving the full requirement information in courses.
///    Plans represent actual student selections where boolean logic has been resolved.
///
/// **Note**: Regardless of approach, the Course struct must be able to represent the full
/// prerequisite expression. The choice resolution approach means that when analyzing a
/// specific plan, we only include the paths the student actually took, not all possibilities.
///
/// Deserializer for `Vec<String>` that handles null values and strings
fn deserialize_vec_string<'de, D>(deserializer: D) -> Result<Vec<String>, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum VecStringOrNull {
        Vec(Vec<String>),
        String(String),
        Null,
    }

    match VecStringOrNull::deserialize(deserializer)? {
        VecStringOrNull::Vec(v) => Ok(v),
        VecStringOrNull::String(_s) => Ok(vec![]), // Ignore string prerequisites for now
        VecStringOrNull::Null => Ok(vec![]),
    }
}

/// Deserializer for `prerequisites_raw` that captures string prerequisites
///
/// Refuses what it could only drop: a list of courses, which does not say whether all or
/// one of them is needed, and an expression nested too deep to parse. Read as "no
/// prerequisites", either would give a degree wrong figures with nothing to show for it.
fn deserialize_prerequisites_raw<'de, D>(deserializer: D) -> Result<Option<String>, D::Error>
where
    D: Deserializer<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum PrereqRaw {
        /// A boolean-expression string (YAML form), e.g. "(CS101 | CS102) & CS103",
        /// or a bare single-course leaf, e.g. "CS101".
        String(String),
        /// A list of courses. Only an empty one is accepted, as "none".
        Vec(Vec<String>),
        /// Unified-JSON structured form: a `{"and"|"or": [...]}` tagged object.
        Expr(PrereqExpr),
        Null,
    }

    let raw = match PrereqRaw::deserialize(deserializer)? {
        PrereqRaw::String(s) => s,
        PrereqRaw::Vec(courses) if courses.is_empty() => return Ok(None),
        PrereqRaw::Vec(courses) => {
            let instead = match courses.as_slice() {
                [course] => format!("\"{course}\""),
                _ => format!(
                    "\"{}\" when all are needed, \"{}\" when one is enough",
                    courses.join(" & "),
                    courses.join(" | ")
                ),
            };
            return Err(D::Error::custom(format!(
                "prerequisites are a list; write them as an expression instead: {instead}"
            )));
        }
        // Collapse the structured tree back into the canonical boolean string so
        // the rest of the pipeline (trim, course graph, resolver) is unchanged.
        PrereqRaw::Expr(expr) => expr.to_expression_string(),
        PrereqRaw::Null => return Ok(None),
    };
    if exceeds_max_nesting(&raw) {
        return Err(D::Error::custom(format!(
            "prerequisites nest parentheses more than {MAX_NESTING_DEPTH} deep"
        )));
    }
    Ok(Some(raw))
}

/// Represents a course in a curriculum
///
/// This struct supports both CSV plan loading (basic fields) and
/// full YAML degree loading (extended fields). Optional fields
/// are populated when loading from YAML degree definitions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Course {
    // === Core fields (used by CSV and YAML) ===
    /// Original course ID from the curriculum file
    pub csv_id: Option<String>,

    /// Unique course identifier (optional, used for deduplication when multiple courses have same key)
    pub id: Option<String>,

    /// Course name/title (e.g., "Calculus for Physical Scientists I")
    #[serde(alias = "title")]
    pub name: String,

    /// Course prefix/subject (e.g., "MATH", "CS", "ICS")
    #[serde(alias = "subject")]
    pub prefix: String,

    /// Course number (e.g., "1342", "2510", "111")
    pub number: String,

    /// Prerequisites - stored as "PREFIX NUMBER" keys (e.g., "MATH 1341")
    /// Currently assumes ALL prerequisites must be satisfied (AND semantics)
    /// For YAML sources, use `prerequisites_raw` for boolean expressions
    #[serde(default, deserialize_with = "deserialize_vec_string", skip)]
    pub prerequisites: Vec<String>,

    /// Co-requisites - stored as "PREFIX NUMBER" keys
    #[serde(default, deserialize_with = "deserialize_vec_string")]
    pub corequisites: Vec<String>,

    /// Strict co-requisites - stored as "PREFIX NUMBER" keys (must be taken together)
    #[serde(default, deserialize_with = "deserialize_vec_string")]
    pub strict_corequisites: Vec<String>,

    /// Credit hours (can be fractional). A degree that states only a `credit_range` for the
    /// course has the least of it here once read ([`Self::actual_credits`]).
    #[serde(alias = "credits", default)]
    pub credit_hours: f32,

    /// Canonical name for cross-institution lookup (e.g., "Calculus I")
    pub canonical_name: Option<String>,

    // === Extended fields (optional, populated from YAML) ===
    /// Raw prerequisite expression string (e.g., "(ICS311 | ECE367) & ICS314")
    /// Stored as-is for future parsing; the `prerequisites` Vec is the resolved form
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        alias = "prerequisites",
        deserialize_with = "deserialize_prerequisites_raw"
    )]
    pub prerequisites_raw: Option<String>,

    /// Minimum grade this course must be passed with to count, as the catalog words it
    /// (`"C"`, `"C-"`, `"B"`). Carried through for fidelity; the analysis does not read
    /// it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grade_minimum: Option<String>,

    /// Terms typically offered (e.g., `["fall", "spring"]`)
    #[serde(skip_serializing_if = "Option::is_none", alias = "typically_offered")]
    pub typically_offered: Option<Vec<String>>,

    /// General education attributes (e.g., `["FW", "DP"]`)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gen_ed_attributes: Option<Vec<String>>,

    /// Cross-listed as other courses (e.g., `["DATA434", "CINE484"]`)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cross_listed_as: Option<Vec<String>>,

    /// Whether the course can be repeated for credit
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repeatable: Option<bool>,

    /// Maximum credits that can be earned if repeatable
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_repeat_credits: Option<f32>,

    /// Variable credit range (alternative to fixed `credit_hours`)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub credit_range: Option<CreditRange>,

    /// Classification tags (e.g., `["ai"]`). Generalizes the ai-landscape
    /// course categories so the unified format is program-agnostic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tags: Option<Vec<String>>,
}

impl Course {
    /// Create a new course with basic fields (for CSV loading)
    ///
    /// # Arguments
    /// * `name` - Full course name
    /// * `prefix` - Course prefix
    /// * `number` - Course number
    /// * `credit_hours` - Credit hours (can be fractional)
    #[must_use]
    #[allow(clippy::missing_const_for_fn)]
    pub fn new(name: String, prefix: String, number: String, credit_hours: f32) -> Self {
        Self {
            csv_id: None,
            id: None,
            name,
            prefix,
            number,
            prerequisites: Vec::new(),
            corequisites: Vec::new(),
            strict_corequisites: Vec::new(),
            credit_hours,
            canonical_name: None,
            // Extended fields default to None
            prerequisites_raw: None,
            grade_minimum: None,
            typically_offered: None,
            gen_ed_attributes: None,
            cross_listed_as: None,
            repeatable: None,
            max_repeat_credits: None,
            credit_range: None,
            tags: None,
        }
    }

    /// Create a course from YAML fields
    ///
    /// # Arguments
    /// * `prefix` - Course subject/prefix (e.g., "ICS")
    /// * `number` - Course number (e.g., "111")
    /// * `title` - Course title
    /// * `credits` - Credit hours (optional if `credit_range` is used)
    /// * `prerequisites_raw` - Raw prerequisite expression string
    #[must_use]
    pub fn from_yaml(
        prefix: String,
        number: String,
        title: String,
        credits: Option<f32>,
        prerequisites_raw: Option<String>,
    ) -> Self {
        Self {
            csv_id: None,
            id: None,
            name: title,
            prefix,
            number,
            prerequisites: Vec::new(), // Will be populated after parsing prerequisites_raw
            corequisites: Vec::new(),
            strict_corequisites: Vec::new(),
            credit_hours: credits.unwrap_or(0.0),
            canonical_name: None,
            prerequisites_raw,
            grade_minimum: None,
            typically_offered: None,
            gen_ed_attributes: None,
            cross_listed_as: None,
            repeatable: None,
            max_repeat_credits: None,
            credit_range: None,
            tags: None,
        }
    }

    /// Check if this course is cross-listed with other courses
    #[must_use]
    pub fn is_cross_listed(&self) -> bool {
        self.cross_listed_as
            .as_ref()
            .is_some_and(|list| !list.is_empty())
    }

    /// Get the list of courses this is cross-listed with
    #[must_use]
    pub fn cross_listed_courses(&self) -> Vec<&str> {
        self.cross_listed_as
            .as_ref()
            .map_or_default(|list| list.iter().map(std::string::String::as_str).collect())
    }

    /// Check if this course is cross-listed with a specific course
    #[must_use]
    pub fn is_cross_listed_with(&self, course_key: &str) -> bool {
        self.cross_listed_as
            .as_ref()
            .is_some_and(|list| list.iter().any(|c| c == course_key))
    }

    /// Get the course key for lookups (prefix + number)
    ///
    /// # Returns
    /// A string in the format "PREFIXNUMBER" (e.g., "CS2510")
    #[must_use]
    pub fn key(&self) -> String {
        format!("{}{}", self.prefix, self.number)
    }

    /// The credits the course counts for: `credit_hours` when the degree states them,
    /// otherwise the least of `credit_range`.
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn actual_credits(&self) -> f32 {
        match &self.credit_range {
            Some(range) if self.credit_hours <= 0.0 => range.min as f32,
            _ => self.credit_hours,
        }
    }

    /// Add a prerequisite by course key
    pub fn add_prerequisite(&mut self, prereq_key: String) {
        if !self.prerequisites.contains(&prereq_key) {
            self.prerequisites.push(prereq_key);
        }
    }

    /// Add a co-requisite by course key
    pub fn add_corequisite(&mut self, coreq_key: String) {
        if !self.corequisites.contains(&coreq_key) {
            self.corequisites.push(coreq_key);
        }
    }

    /// Add a strict co-requisite by course key
    pub fn add_strict_corequisite(&mut self, coreq_key: String) {
        if !self.strict_corequisites.contains(&coreq_key) {
            self.strict_corequisites.push(coreq_key);
        }
    }

    /// Set the canonical name
    pub fn set_canonical_name(&mut self, name: String) {
        self.canonical_name = Some(name);
    }

    /// Add a classification tag (e.g. `"ai"`), creating the tag list if needed
    /// and skipping duplicates.
    pub fn add_tag(&mut self, tag: &str) {
        let tags = self.tags.get_or_insert_with(Vec::new);
        if !tags.iter().any(|t| t == tag) {
            tags.push(tag.to_string());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_course_creation() {
        let course = Course::new(
            "Discrete Structures".to_string(),
            "CS".to_string(),
            "1800".to_string(),
            4.0,
        );

        assert_eq!(course.name, "Discrete Structures");
        assert_eq!(course.prefix, "CS");
        assert_eq!(course.number, "1800");
        assert!((course.credit_hours - 4.0).abs() < f32::EPSILON);
        crate::test_util::assert_empty(&course.prerequisites);
        crate::test_util::assert_empty(&course.corequisites);
        assert!(course.canonical_name.is_none());
    }

    fn read(prerequisites: &serde_json::Value) -> Result<Option<String>, String> {
        let course = serde_json::json!({
            "name": "Data Structures", "prefix": "CS", "number": "2510",
            "prerequisites": prerequisites,
        });
        serde_json::from_value::<Course>(course)
            .map(|c| c.prerequisites_raw)
            .map_err(|e| e.to_string())
    }

    /// A list does not say whether all or one of its courses is needed. It used to be
    /// dropped, which left the course with no prerequisites and nothing to say so.
    #[test]
    fn test_a_list_of_prerequisites_is_refused_unless_empty() {
        let error = read(&serde_json::json!(["CS1800", "CS2500"])).expect_err("a list");
        assert!(error.contains("CS1800 & CS2500"), "{error}");
        assert_eq!(read(&serde_json::json!([])), Ok(None));
        assert_eq!(read(&serde_json::Value::Null), Ok(None));
        let expression = "CS1800 & CS2500".to_string();
        assert_eq!(
            read(&serde_json::json!({"and": ["CS1800", "CS2500"]})),
            Ok(Some(expression))
        );
    }

    /// Written as a string, or inside the leaf of a tree.
    #[test]
    fn test_prerequisites_nested_too_deep_are_refused() {
        let deep = format!("{}CS1800{}", "(".repeat(100_000), ")".repeat(100_000));
        for value in [
            serde_json::json!(deep),
            serde_json::json!({"and": [deep, "CS2500"]}),
        ] {
            let error = read(&value).expect_err("too deep");
            assert!(error.contains("64 deep"), "{error}");
        }
    }

    #[test]
    fn test_course_key() {
        let course = Course::new(
            "Data Structures".to_string(),
            "CS".to_string(),
            "2510".to_string(),
            4.0,
        );

        assert_eq!(course.key(), "CS2510");
    }

    #[test]
    fn test_fractional_credits() {
        let course = Course::new(
            "Lab".to_string(),
            "PHYS".to_string(),
            "1151".to_string(),
            1.5,
        );

        assert!((course.credit_hours - 1.5).abs() < f32::EPSILON);
    }

    #[test]
    fn test_add_prerequisite() {
        let mut course = Course::new(
            "Data Structures".to_string(),
            "CS".to_string(),
            "2510".to_string(),
            4.0,
        );

        course.add_prerequisite("CS1800".to_string());
        assert_eq!(course.prerequisites.len(), 1);
        assert_eq!(course.prerequisites[0], "CS1800");

        // Adding duplicate should not duplicate
        course.add_prerequisite("CS1800".to_string());
        assert_eq!(course.prerequisites.len(), 1);
    }

    #[test]
    fn test_add_corequisite() {
        let mut course = Course::new(
            "Physics I".to_string(),
            "PHYS".to_string(),
            "1151".to_string(),
            4.0,
        );

        course.add_corequisite("PHYS1152".to_string());
        assert_eq!(course.corequisites.len(), 1);
        assert_eq!(course.corequisites[0], "PHYS1152");
    }

    #[test]
    fn test_deserialize_structured_prereq_object_into_raw_string() {
        // Unified-JSON structured tagged prereqs collapse to the canonical
        // boolean string (the OR child of the AND is parenthesized).
        let json = r#"{
            "name": "Data Structures", "prefix": "CS", "number": "201",
            "credit_hours": 4.0,
            "prerequisites": {"and": ["CS101", {"or": ["CS102", "CS103"]}]}
        }"#;
        let course: Course = serde_json::from_str(json).unwrap();
        assert_eq!(
            course.prerequisites_raw.as_deref(),
            Some("CS101 & (CS102 | CS103)")
        );
    }

    #[test]
    fn test_deserialize_bare_string_prereq_passthrough() {
        let json = r#"{"name":"X","prefix":"CS","number":"2","credit_hours":3.0,
                       "prerequisites":"CS101 | CS102"}"#;
        let course: Course = serde_json::from_str(json).unwrap();
        assert_eq!(course.prerequisites_raw.as_deref(), Some("CS101 | CS102"));
    }

    #[test]
    fn test_deserialize_null_prereq_is_none() {
        let json = r#"{"name":"X","prefix":"CS","number":"1","credit_hours":3.0,
                       "prerequisites":null}"#;
        let course: Course = serde_json::from_str(json).unwrap();
        assert!(course.prerequisites_raw.is_none());
    }

    #[test]
    fn test_add_tag_dedups_and_creates() {
        let mut course = Course::new("X".into(), "CS".into(), "1".into(), 3.0);
        assert!(course.tags.is_none());
        course.add_tag("ai");
        course.add_tag("ai"); // duplicate ignored
        course.add_tag("core");
        assert_eq!(
            course.tags.as_deref(),
            Some(&["ai".to_string(), "core".to_string()][..])
        );
    }

    #[test]
    fn test_canonical_name() {
        let mut course = Course::new(
            "Calculus for Physical Scientists I".to_string(),
            "MATH".to_string(),
            "1342".to_string(),
            4.0,
        );

        assert!(course.canonical_name.is_none());

        course.set_canonical_name("Calculus I".to_string());
        assert_eq!(course.canonical_name, Some("Calculus I".to_string()));
    }
}
