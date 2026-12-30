//! The degree YAML format's documentation: `get_reference(topic="degree-yaml")`.

use crate::mcp::schema_content::get_schema_content;

/// The degree format's documentation, whole or one section.
///
/// # Arguments
/// * `section` - `quickstart` (~2 KB minimal example), `all` (the default, ~25 KB),
///   `degree`, `requirements`, `courses` or `examples`
///
/// # Returns
/// Schema documentation sourced from the embedded `Degree-schema.yaml` asset
#[must_use]
pub fn execute(section: Option<&str>) -> String {
    get_schema_content(section.unwrap_or("all"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_get_all_schema() {
        let result = execute(None);
        assert!(result.contains("DEGREE REQUIREMENTS SCHEMA"));
        assert!(result.contains("DEGREE METADATA"));
        assert!(result.contains("REQUIREMENTS"));
        assert!(result.contains("COURSES"));
    }

    #[test]
    fn test_get_degree_section() {
        let result = execute(Some("degree"));
        assert!(result.contains("DEGREE METADATA"));
        assert!(!result.contains("PREREQUISITE EXPRESSION SYNTAX"));
    }

    #[test]
    fn test_get_requirements_section() {
        let result = execute(Some("requirements"));
        assert!(result.contains("REQUIREMENTS"));
        assert!(result.contains("type: all"));
    }

    #[test]
    fn test_get_courses_section() {
        let result = execute(Some("courses"));
        assert!(result.contains("COURSES"));
        assert!(result.contains("prerequisites"));
    }

    #[test]
    fn test_get_examples_section() {
        let result = execute(Some("examples"));
        assert!(result.contains("COMPLETE EXAMPLE"));
        assert!(result.contains("BEST PRACTICES"));
    }

    #[test]
    fn test_unknown_section_returns_all() {
        let result = execute(Some("unknown_section"));
        assert!(result.contains("DEGREE REQUIREMENTS SCHEMA"));
        assert!(result.contains("DEGREE METADATA"));
    }

    #[test]
    fn test_case_insensitive_sections() {
        let upper = execute(Some("DEGREE"));
        let lower = execute(Some("degree"));
        let mixed = execute(Some("Degree"));
        assert_eq!(upper, lower);
        assert_eq!(lower, mixed);
    }

    /// Quickstart should be a compact minimal example, not the full schema.
    /// Pinning the size gives us a regression alarm if someone accidentally
    /// expands the section beyond its intended scope.
    #[test]
    fn test_get_quickstart_section_is_compact() {
        let result = execute(Some("quickstart"));
        assert!(result.contains("QUICKSTART"));
        assert!(result.contains("example-bs-cs-2024"));
        assert!(
            result.len() < 4_000,
            "quickstart should stay under 4 KB; got {} bytes",
            result.len()
        );
        // Should NOT pull in the full schema
        assert!(
            !result.contains("DEGREE REQUIREMENTS SCHEMA"),
            "quickstart must not include the schema header"
        );
    }

    /// The first thing a model writing a degree copies, so it must be one the tools accept.
    #[test]
    fn the_quickstart_validates_once_uncommented() {
        let section = execute(Some("quickstart"));
        let (_, body) = section
            .split_once("\n# degree:")
            .expect("the example starts at `degree:`");
        let commented = format!("# degree:{body}");
        let yaml = commented
            .lines()
            .map(|line| {
                line.strip_prefix("# ")
                    .unwrap_or_else(|| line.trim_start_matches('#'))
            })
            .collect::<Vec<_>>()
            .join("\n");
        let report = crate::mcp::tools::validate::execute(&yaml, false, true);
        assert_eq!(report.parse_error, None, "{yaml}");
        assert!(report.is_valid, "{:#?}", report.errors);
        crate::test_util::assert_empty(&report.errors);
    }
}
