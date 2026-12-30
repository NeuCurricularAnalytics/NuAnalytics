//! Mermaid diagram generator for curriculum graphs
//!
//! Generates Mermaid flowchart syntax that can be embedded in Markdown files
//! and rendered by GitHub, GitLab, and other Markdown viewers.

use crate::core::metrics::CurriculumMetrics;
use crate::core::models::{School, DAG};
use crate::core::report::term_scheduler::TermPlan;
use std::collections::{HashMap, HashSet};
use std::fmt::Write;

/// Generator for Mermaid diagram syntax
pub struct MermaidGenerator;

impl MermaidGenerator {
    /// Generate a Mermaid flowchart from a DAG
    ///
    /// Creates a left-to-right flowchart showing prerequisite relationships.
    /// Each node displays the course name and complexity metric.
    #[must_use]
    pub fn generate_dag(dag: &DAG, school: &School, metrics: &CurriculumMetrics) -> String {
        let mut output = String::from("```mermaid\nflowchart LR\n");

        // Define nodes with their complexity values
        for course_key in &dag.courses {
            let label = Self::get_node_label(course_key, school, metrics);
            let safe_id = Self::sanitize_id(course_key);
            let _ = writeln!(output, "    {safe_id}[\"{label}\"]");
        }

        output.push('\n');

        // Corequisites are dashed
        Self::write_edges(&mut output, &dag.dependencies, "-->", |_| true);
        Self::write_edges(&mut output, &dag.corequisites, "-.->", |_| true);

        output.push_str("```\n");
        output
    }

    /// Generate a term-organized diagram showing courses grouped by term
    ///
    /// Creates a flowchart with subgraphs for each term (including empty terms
    /// for visual continuity), showing course placement and prerequisite/corequisite
    /// relationships. Layout is left-to-right with terms as columns.
    #[must_use]
    pub fn generate_term_diagram(
        term_plan: &TermPlan,
        dag: &DAG,
        school: &School,
        metrics: &CurriculumMetrics,
    ) -> String {
        let mut output = String::from("```mermaid\nflowchart LR\n");
        let term_label = term_plan.term_label();

        // Create subgraphs for ALL terms (not just non-empty ones)
        let max_term = term_plan.terms.len();
        for term_num in 1..=max_term {
            let term = term_plan.terms.get(term_num - 1);

            let subgraph_id = format!("term{term_num}");
            let subgraph_label = format!("{term_label} {term_num}");
            let _ = writeln!(output, "    subgraph {subgraph_id}[\"{subgraph_label}\"]");

            if let Some(t) = term {
                if t.courses.is_empty() {
                    // Add a placeholder for empty terms to maintain column structure
                    let _ = writeln!(output, "        empty{term_num}[\" \"]");
                    let _ = writeln!(
                        output,
                        "        style empty{term_num} fill:none,stroke:none"
                    );
                } else {
                    for course_key in &t.courses {
                        let label = Self::get_node_label(course_key, school, metrics);
                        let safe_id = Self::sanitize_id(course_key);
                        let _ = writeln!(output, "        {safe_id}[\"{label}\"]");
                    }
                }
            }

            output.push_str("    end\n\n");
        }

        // Add invisible edges between term subgraphs to enforce left-to-right ordering
        for term_num in 1..max_term {
            let _ = writeln!(output, "    term{} ~~~ term{}", term_num, term_num + 1);
        }
        output.push('\n');

        // Collect all scheduled courses
        let all_scheduled: HashSet<&String> = term_plan
            .terms
            .iter()
            .flat_map(|t| t.courses.iter())
            .collect();

        // Corequisites are dashed
        let scheduled = |course: &String| all_scheduled.contains(course);
        Self::write_edges(&mut output, &dag.dependencies, "-->", scheduled);
        Self::write_edges(&mut output, &dag.corequisites, "-.->", scheduled);

        output.push_str("```\n");
        output
    }

    /// Write an `arrow` from each requisite to the course that needs it, when both are to
    /// be drawn. In course order: a report written twice should be the same file.
    fn write_edges(
        output: &mut String,
        requisites: &HashMap<String, Vec<String>>,
        arrow: &str,
        drawn: impl Fn(&String) -> bool,
    ) {
        let mut courses: Vec<(&String, &Vec<String>)> = requisites.iter().collect();
        courses.sort_unstable();
        for (course, needed) in courses.into_iter().filter(|(course, _)| drawn(course)) {
            let course_id = Self::sanitize_id(course);
            for requisite in needed.iter().filter(|requisite| drawn(requisite)) {
                let requisite_id = Self::sanitize_id(requisite);
                let _ = writeln!(output, "    {requisite_id} {arrow} {course_id}");
            }
        }
    }

    /// Get a display label for a course node
    fn get_node_label(course_key: &str, school: &School, metrics: &CurriculumMetrics) -> String {
        let course_name = school.get_course(course_key).map_or_else(
            || course_key.to_string(),
            |c| {
                // Truncate long names
                if c.name.chars().count() > 20 {
                    c.name.chars().take(17).chain("...".chars()).collect()
                } else {
                    c.name.clone()
                }
            },
        );

        let complexity = metrics.get(course_key).map_or(0, |m| m.complexity);

        format!("{course_key}<br/>{course_name}<br/>C:{complexity}")
    }

    /// Sanitize a course key for use as a Mermaid node ID
    fn sanitize_id(key: &str) -> String {
        key.chars()
            .map(|c| if c.is_alphanumeric() { c } else { '_' })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::metrics::CourseMetrics;
    use crate::core::models::Course;

    #[test]
    fn test_mermaid_generation() {
        let mut school = School::new("Test".to_string());
        school.add_course(Course::new(
            "Intro".to_string(),
            "CS".to_string(),
            "101".to_string(),
            3.0,
        ));
        school.add_course(Course::new(
            "Data Structures".to_string(),
            "CS".to_string(),
            "201".to_string(),
            3.0,
        ));

        let mut dag = DAG::new();
        dag.add_course("CS101".to_string());
        dag.add_course("CS201".to_string());
        dag.add_prerequisite("CS201".to_string(), "CS101");

        let mut metrics = CurriculumMetrics::new();
        metrics.insert(
            "CS101".to_string(),
            CourseMetrics {
                delay: 1,
                blocking: 1,
                complexity: 2,
                centrality: 1,
                chain_length: 1,
            },
        );
        metrics.insert(
            "CS201".to_string(),
            CourseMetrics {
                delay: 2,
                blocking: 0,
                complexity: 2,
                centrality: 1,
                chain_length: 2,
            },
        );

        let diagram = MermaidGenerator::generate_dag(&dag, &school, &metrics);

        assert!(diagram.contains("```mermaid"));
        assert!(diagram.contains("flowchart LR"));
        assert!(diagram.contains("CS101"));
        assert!(diagram.contains("CS201"));
        assert!(diagram.contains("-->"));
    }

    /// Truncation counts characters: this name's 17th is two bytes long.
    #[test]
    fn test_a_long_name_is_cut_between_characters() {
        let mut school = School::new("Test".to_string());
        school.add_course(Course::new(
            "Introduction to Émile Zola".to_string(),
            "FR".to_string(),
            "101".to_string(),
            3.0,
        ));
        assert_eq!(
            MermaidGenerator::get_node_label("FR101", &school, &CurriculumMetrics::new()),
            "FR101<br/>Introduction to É...<br/>C:0"
        );
    }

    /// Edges come from a map; they are drawn in course order so that a report written twice
    /// is the same.
    #[test]
    fn test_edges_are_drawn_in_course_order() {
        let mut dag = DAG::new();
        for n in 1..=9 {
            dag.add_prerequisite(format!("CS{n}00"), "CS000");
        }
        let diagram =
            MermaidGenerator::generate_dag(&dag, &School::new("T".into()), &HashMap::new());
        let drawn: Vec<&str> = diagram
            .lines()
            .filter_map(|l| l.trim().strip_prefix("CS000 --> "))
            .collect();
        assert_eq!(drawn.len(), 9);
        assert!(drawn.is_sorted(), "{drawn:?}");
    }

    #[test]
    fn test_sanitize_id() {
        assert_eq!(MermaidGenerator::sanitize_id("CS 101"), "CS_101");
        assert_eq!(MermaidGenerator::sanitize_id("MATH-1341"), "MATH_1341");
    }
}
