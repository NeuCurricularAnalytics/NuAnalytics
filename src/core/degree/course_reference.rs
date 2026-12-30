//! Course reference parsing for special syntax in degree YAML files
//!
//! Handles three types of course references:
//! - Single course: `"CS314"`
//! - Course bundle (must take all): `"[CS314, CS315]"` - both required together
//! - Equivalent courses (pick one): `"{CS201, PHIL201}"` - interchangeable courses

use crate::core::models::degree::Requirement;

/// Represents different types of course references in degree requirements
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CourseReference {
    /// A single course (e.g., "CS314")
    Single(String),

    /// A bundle of courses that must all be taken together (e.g., "[CHEM161, CHEM161L]")
    /// Typically used for lecture + lab pairs
    Bundle(Vec<String>),

    /// Equivalent courses where exactly one must be chosen (e.g., "{CS201, PHIL201}")
    /// These courses are interchangeable/cross-listed
    Equivalent(Vec<String>),
}

impl CourseReference {
    /// Parse a course reference string into the appropriate type
    ///
    /// # Arguments
    /// * `s` - Course reference string (e.g., "CS314", "[AA100, AA101]", "{CS201, PHIL201}")
    ///
    /// # Returns
    /// Parsed course reference or error message
    ///
    /// # Examples
    /// ```
    /// use nu_analytics::core::degree::course_reference::CourseReference;
    ///
    /// // Single course
    /// let single = CourseReference::parse("CS314").unwrap();
    /// assert!(matches!(single, CourseReference::Single(_)));
    ///
    /// // Bundle
    /// let bundle = CourseReference::parse("[AA100, AA101]").unwrap();
    /// assert!(matches!(bundle, CourseReference::Bundle(_)));
    ///
    /// // Equivalent
    /// let equiv = CourseReference::parse("{CS201, PHIL201}").unwrap();
    /// assert!(matches!(equiv, CourseReference::Equivalent(_)));
    /// ```
    ///
    /// # Errors
    ///
    /// Returns an error if:
    /// - Bundle or equivalent syntax is malformed (unbalanced brackets/braces)
    /// - The course list is empty
    /// - Individual course IDs are empty or invalid
    pub fn parse(s: &str) -> Result<Self, String> {
        let trimmed = s.trim();

        // Check for bundle syntax: [COURSE, COURSE, ...]
        if let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let courses: Vec<String> = inner
                .split(',')
                .map(|c| c.trim().to_string())
                .filter(|c| !c.is_empty())
                .collect();

            if courses.is_empty() {
                return Err(format!("Empty course bundle: {s}"));
            }

            return Ok(Self::Bundle(courses));
        }

        // Check for equivalent syntax: {COURSE, COURSE, ...}
        if let Some(inner) = trimmed.strip_prefix('{').and_then(|s| s.strip_suffix('}')) {
            let courses: Vec<String> = inner
                .split(',')
                .map(|c| c.trim().to_string())
                .filter(|c| !c.is_empty())
                .collect();

            if courses.is_empty() {
                return Err(format!("Empty equivalent courses: {s}"));
            }

            return Ok(Self::Equivalent(courses));
        }

        // Single course
        if trimmed.is_empty() {
            return Err("Empty course reference".to_string());
        }

        Ok(Self::Single(trimmed.to_string()))
    }

    /// Get all course codes referenced by this course reference
    ///
    /// For single courses, returns a vector with one element.
    /// For bundles and equivalents, returns all courses in the group.
    ///
    /// # Examples
    /// ```
    /// use nu_analytics::core::degree::course_reference::CourseReference;
    ///
    /// let bundle = CourseReference::parse("[AA100, AA101]").unwrap();
    /// let courses = bundle.courses();
    /// assert_eq!(courses, vec!["AA100", "AA101"]);
    /// ```
    #[must_use]
    pub fn courses(&self) -> Vec<&str> {
        match self {
            Self::Single(course) => vec![course.as_str()],
            Self::Bundle(courses) | Self::Equivalent(courses) => {
                courses.iter().map(std::string::String::as_str).collect()
            }
        }
    }

    /// Returns true if this is a bundle (all courses required)
    #[must_use]
    pub const fn is_bundle(&self) -> bool {
        matches!(self, Self::Bundle(_))
    }

    /// Returns true if this is an equivalent set (pick one)
    #[must_use]
    pub const fn is_equivalent(&self) -> bool {
        matches!(self, Self::Equivalent(_))
    }

    /// Returns true if this is a single course
    #[must_use]
    pub const fn is_single(&self) -> bool {
        matches!(self, Self::Single(_))
    }

    /// The courses a plan takes for this reference when nothing says otherwise: the
    /// course, a whole bundle, or the first of a set of equivalents.
    fn default_courses(&self) -> &[String] {
        match self {
            Self::Single(course) => std::slice::from_ref(course),
            Self::Bundle(courses) => courses,
            Self::Equivalent(courses) => courses.get(..1).unwrap_or_default(),
        }
    }
}

/// Every course key `entry` names; none when it is empty or an empty group.
pub(crate) fn courses_named(entry: &str) -> Vec<String> {
    CourseReference::parse(entry)
        .map_or_default(|r| r.courses().into_iter().map(str::to_string).collect())
}

/// The courses a plan takes for each of `entries`: a bundle in full, the first of a set of
/// equivalents.
pub(crate) fn expand_course_list(entries: &[String]) -> Vec<String> {
    entries
        .iter()
        .filter_map(|entry| CourseReference::parse(entry).ok())
        .flat_map(|r| r.default_courses().to_vec())
        .collect()
}

/// Visit every entry of every course list in `req`: its own, its `from` pool's and groups',
/// and those of the requirements inside its options. An entry is as written, so it may be a
/// bundle or a set of equivalents; [`for_each_course`] visits the courses instead.
fn for_each_entry(req: &Requirement, visit: &mut dyn FnMut(&str)) {
    let from = req.from.as_ref();
    let own = req.courses.iter().flatten();
    let pool = from.and_then(|f| f.courses.as_ref()).into_iter().flatten();
    let groups = from.and_then(|f| f.groups.as_ref()).into_iter().flatten();
    own.chain(pool)
        .chain(groups.flat_map(|group| &group.courses))
        .for_each(|entry| visit(entry));

    for option in req.options.iter().flatten() {
        for nested in &option.requirements {
            for_each_entry(nested, visit);
        }
    }
}

/// Credits a course is taken to carry when the catalog does not list it.
const UNKNOWN_CREDITS: f32 = 4.0;

/// The credits of a pool entry: a bundle's courses together, an equivalence group's first,
/// or the course's own. `credits_of` is what the catalog says, `None` for a course not in it.
pub(crate) fn reference_credits(entry: &str, credits_of: impl Fn(&str) -> Option<f32>) -> f32 {
    match CourseReference::parse(entry) {
        Ok(CourseReference::Bundle(courses)) => courses.iter().filter_map(|c| credits_of(c)).sum(),
        Ok(CourseReference::Equivalent(courses)) => courses
            .first()
            .and_then(|c| credits_of(c))
            .unwrap_or(UNKNOWN_CREDITS),
        Ok(CourseReference::Single(course)) => credits_of(&course).unwrap_or(UNKNOWN_CREDITS),
        Err(_) => UNKNOWN_CREDITS,
    }
}

/// Visit every course key `req` names, wherever it names it, with bundles and equivalents
/// taken apart. Patterns are not expanded: [`for_each_pattern`] visits those.
pub(crate) fn for_each_course(req: &Requirement, visit: &mut dyn FnMut(&str)) {
    for_each_entry(req, &mut |entry| {
        for course in courses_named(entry) {
            visit(&course);
        }
    });
}

/// Visit every course pattern in `req`: `from.pattern`, `from.include`, and those of the
/// requirements inside its options.
pub(crate) fn for_each_pattern(req: &Requirement, visit: &mut dyn FnMut(&str)) {
    if let Some(from) = &req.from {
        from.pattern
            .iter()
            .chain(from.include.iter().flatten())
            .for_each(|pattern| visit(pattern));
    }
    for option in req.options.iter().flatten() {
        for nested in &option.requirements {
            for_each_pattern(nested, visit);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_single_course() {
        let parsed = CourseReference::parse("CS314").unwrap();
        assert!(parsed.is_single());
        assert_eq!(parsed.courses(), vec!["CS314"]);
    }

    #[test]
    fn test_parse_bundle() {
        let parsed = CourseReference::parse("[AA100, AA101]").unwrap();
        assert!(parsed.is_bundle());
        assert_eq!(parsed.courses(), vec!["AA100", "AA101"]);
    }

    #[test]
    fn test_parse_equivalent() {
        let parsed = CourseReference::parse("{CS201, PHIL201}").unwrap();
        assert!(parsed.is_equivalent());
        assert_eq!(parsed.courses(), vec!["CS201", "PHIL201"]);
    }

    #[test]
    fn test_parse_with_whitespace() {
        let parsed = CourseReference::parse("  [ CHEM161 , CHEM161L ]  ").unwrap();
        assert!(parsed.is_bundle());
        assert_eq!(parsed.courses(), vec!["CHEM161", "CHEM161L"]);
    }

    /// A bundle is taken whole and a set of equivalents by its first course; an empty group
    /// takes nothing.
    #[test]
    fn test_expand_course_list() {
        let list = ["[CS1000, CS1001]", " CS2000", "{CS3000, CS3500}", "[]", ""];
        assert_eq!(
            expand_course_list(&list.map(str::to_string)),
            ["CS1000", "CS1001", "CS2000", "CS3000"]
        );
    }

    #[test]
    fn test_reference_credits() {
        let catalog = |key: &str| match key {
            "CS101" => Some(3.5),
            "CS101L" => Some(1.0),
            _ => None,
        };
        for (entry, credits) in [
            ("CS101", 3.5),
            ("[CS101, CS101L]", 4.5),
            ("{CS101L, CS101}", 1.0),
            ("CS999", 4.0),
            ("{CS999, CS101}", 4.0),
            ("[CS101, CS999]", 3.5),
        ] {
            assert!(
                (reference_credits(entry, catalog) - credits).abs() < 1e-6,
                "{entry}"
            );
        }
    }

    /// Every place a requirement can name a course or a pattern, taken apart to courses.
    #[test]
    fn test_the_walkers_reach_every_course_and_pattern() {
        let req: Requirement = serde_json::from_value(serde_json::json!({
            "type": "one_of",
            "courses": ["CS100"],
            "options": [{"id": "a", "name": "A", "requirements": [{
                "type": "select",
                "from": {
                    "courses": ["[CS201, CS201L]", "{CS301, MATH301}"],
                    "pattern": "CS:400+",
                    "include": ["MATH:400+"],
                    "groups": [{"id": "g", "name": "G", "courses": ["CS500"]}],
                },
            }]}],
        }))
        .expect("a requirement");

        let mut courses = Vec::new();
        for_each_course(&req, &mut |c| courses.push(c.to_string()));
        assert_eq!(
            courses,
            ["CS100", "CS201", "CS201L", "CS301", "MATH301", "CS500"]
        );
        let mut patterns = Vec::new();
        for_each_pattern(&req, &mut |p| patterns.push(p.to_string()));
        assert_eq!(patterns, ["CS:400+", "MATH:400+"]);
    }

    #[test]
    fn test_parse_empty_string() {
        let result = CourseReference::parse("");
        assert!(result.is_err());
    }

    #[test]
    fn test_parse_empty_bundle() {
        let result = CourseReference::parse("[]");
        assert!(result.is_err());
    }

    #[test]
    fn test_parse_empty_equivalent() {
        let result = CourseReference::parse("{}");
        assert!(result.is_err());
    }
}
