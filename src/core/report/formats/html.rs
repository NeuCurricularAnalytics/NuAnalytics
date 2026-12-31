//! HTML report generator
//!
//! Generates curriculum reports in HTML format with grid-based visualization.
//! The generated HTML is self-contained with embedded CSS and JavaScript.

use crate::core::report::markup::{escape_html, fill_template};
use crate::core::report::visualization::{
    complexity_level, spec_from_report_context, VanillaJsRenderer,
};
use crate::core::report::{ReportContext, ReportGenerator};
use std::error::Error;
use std::fmt::Write;

/// Embedded HTML report template
const HTML_TEMPLATE: &str = include_str!("../templates/report.html");

/// HTML report generator with interactive visualizations
pub struct HtmlReporter;

impl HtmlReporter {
    /// Create a new HTML reporter
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// Render the report using template substitution
    #[allow(clippy::unused_self)]
    fn render_template(&self, ctx: &ReportContext) -> String {
        let summary = ctx.summary;
        // Term columns + SVG edges + JS
        let graph = VanillaJsRenderer.render(&spec_from_report_context(ctx, "main"));

        fill_template(
            HTML_TEMPLATE,
            &[
                ("plan_name", escape_html(&ctx.plan.name)),
                ("institution", escape_html(ctx.institution_name())),
                ("degree_name", escape_html(&ctx.degree_name())),
                ("system_type", escape_html(ctx.system_type())),
                ("cip_code", escape_html(ctx.cip_code())),
                ("years", format!("{:.0}", ctx.years())),
                ("total_credits", format!("{:.1}", ctx.total_credits())),
                ("course_count", ctx.course_count().to_string()),
                ("total_complexity", summary.total_complexity.to_string()),
                ("longest_delay", summary.longest_delay.to_string()),
                (
                    "longest_delay_course",
                    escape_html(&summary.longest_delay_course),
                ),
                ("highest_centrality", summary.highest_centrality.to_string()),
                (
                    "highest_centrality_course",
                    escape_html(&summary.highest_centrality_course),
                ),
                ("longest_delay_path", escape_html(&ctx.delay_path())),
                ("term_schedule", Self::generate_schedule_html(ctx)),
                ("course_metrics", Self::generate_metrics_html(ctx)),
                ("curriculum_graph", graph),
            ],
        )
    }

    /// Generate the term-by-term schedule as HTML table rows
    fn generate_schedule_html(ctx: &ReportContext) -> String {
        let mut html = String::new();

        for term in &ctx.term_plan.terms {
            if term.courses.is_empty() {
                continue;
            }

            let courses_html: Vec<String> = term
                .courses
                .iter()
                .map(|key| {
                    let name = ctx.school.get_course(key).map_or(key.as_str(), |c| &c.name);
                    format!(
                        "<span class=\"course-badge\">{}</span> {}",
                        escape_html(key),
                        escape_html(name)
                    )
                })
                .collect();

            let _ = writeln!(
                html,
                "<tr><td>{}</td><td>{}</td><td>{:.1}</td></tr>",
                term.number,
                courses_html.join("<br>"),
                term.total_credits
            );
        }

        html
    }

    /// Generate the course metrics as HTML table rows
    fn generate_metrics_html(ctx: &ReportContext) -> String {
        let mut html = String::new();

        for row in ctx.course_rows() {
            let _ = writeln!(
                html,
                "<tr class=\"complexity-row-{}\"><td>{}</td><td>{}</td><td>{:.1}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                complexity_level(row.complexity),
                escape_html(row.key),
                escape_html(row.name),
                row.credits,
                row.complexity,
                row.blocking,
                row.delay,
                row.centrality
            );
        }

        html
    }
}

impl Default for HtmlReporter {
    fn default() -> Self {
        Self::new()
    }
}

impl ReportGenerator for HtmlReporter {
    fn render(&self, ctx: &ReportContext) -> Result<String, Box<dyn Error>> {
        Ok(self.render_template(ctx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::metrics::CourseMetrics;
    use crate::core::metrics_export::CurriculumSummary;
    use crate::core::models::{Course, Degree, Plan, School, DAG};
    use crate::core::report::term_scheduler::TermPlan;
    use std::collections::HashMap;

    fn create_test_context() -> (
        School,
        Plan,
        Degree,
        HashMap<String, CourseMetrics>,
        CurriculumSummary,
        DAG,
        TermPlan,
    ) {
        let mut school = School::new("Test University".to_string());

        let cs101 = Course::new(
            "Intro to CS".to_string(),
            "CS".to_string(),
            "101".to_string(),
            3.0,
        );
        let mut cs201 = Course::new(
            "Data Structures".to_string(),
            "CS".to_string(),
            "201".to_string(),
            4.0,
        );
        cs201.add_prerequisite("CS101".to_string());

        school.add_course(cs101);
        school.add_course(cs201);

        let degree = Degree::new(
            "Computer Science".to_string(),
            "BS".to_string(),
            Some("11.0701".to_string()),
            "semester".to_string(),
        );

        let mut plan = Plan::new("CS Plan".to_string(), degree.degree_id());
        plan.add_course("CS101".to_string());
        plan.add_course("CS201".to_string());

        let mut metrics = HashMap::new();
        metrics.insert(
            "CS101".to_string(),
            CourseMetrics {
                complexity: 3,
                blocking: 1,
                delay: 1,
                centrality: 1,
                chain_length: 1,
            },
        );
        metrics.insert(
            "CS201".to_string(),
            CourseMetrics {
                complexity: 5,
                blocking: 0,
                delay: 2,
                centrality: 1,
                chain_length: 2,
            },
        );

        let summary = CurriculumSummary {
            total_complexity: 8,
            highest_centrality: 1,
            highest_centrality_course: "CS101".to_string(),
            longest_delay: 2,
            longest_delay_course: "CS201".to_string(),
            longest_delay_path: vec!["CS101".to_string(), "CS201".to_string()],
        };

        let mut dag = DAG::new();
        dag.add_course("CS101".to_string());
        dag.add_course("CS201".to_string());
        dag.add_prerequisite("CS201".to_string(), "CS101");

        let mut term_plan = TermPlan::new(8, false);
        term_plan.terms[0].add_course("CS101".to_string(), 3.0);
        term_plan.terms[1].add_course("CS201".to_string(), 4.0);

        (school, plan, degree, metrics, summary, dag, term_plan)
    }

    #[test]
    fn test_html_reporter_new() {
        let reporter = HtmlReporter::new();
        // Verifies construction works - use in actual render test
        let (school, plan, degree, metrics, summary, dag, term_plan) = create_test_context();
        let ctx = ReportContext::new(
            &school,
            &plan,
            Some(&degree),
            &metrics,
            &summary,
            &dag,
            &term_plan,
        );
        let result = reporter.render(&ctx);
        assert!(result.is_ok());
    }

    #[test]
    fn test_html_reporter_default() {
        let reporter = HtmlReporter;
        let (school, plan, degree, metrics, summary, dag, term_plan) = create_test_context();
        let ctx = ReportContext::new(
            &school,
            &plan,
            Some(&degree),
            &metrics,
            &summary,
            &dag,
            &term_plan,
        );
        let result = reporter.render(&ctx);
        assert!(result.is_ok());
    }

    #[test]
    fn test_render_produces_html() {
        let (school, plan, degree, metrics, summary, dag, term_plan) = create_test_context();

        let ctx = ReportContext::new(
            &school,
            &plan,
            Some(&degree),
            &metrics,
            &summary,
            &dag,
            &term_plan,
        );

        let reporter = HtmlReporter::new();
        let html = reporter.render(&ctx).unwrap();

        // Verify key elements are present
        assert!(html.contains("<!DOCTYPE html>"));
        assert!(html.contains("Test University"));
        assert!(html.contains("CS Plan"));
        assert!(html.contains("CS101"));
        assert!(html.contains("CS201"));
    }

    /// The color of a row is a line at its side. As the class of the badges, which fills them, it
    /// was behind all of the text.
    #[test]
    fn a_row_has_the_class_of_rows() {
        let (school, plan, degree, metrics, summary, dag, term_plan) = create_test_context();
        let ctx = ReportContext::new(
            &school,
            &plan,
            Some(&degree),
            &metrics,
            &summary,
            &dag,
            &term_plan,
        );
        let html = HtmlReporter::new().render(&ctx).unwrap();
        assert!(html.contains("<tr class=\"complexity-row-low\"><td>CS201</td>"));
        assert!(html.contains(".complexity-row-low td:first-child { border-left"));
    }

    /// Whoever wrote the curriculum chose its name, and may have made the folder.
    #[test]
    fn a_report_is_not_filled_from_its_values_nor_written_through_a_link() {
        use crate::core::report::MarkdownReporter;
        let (school, mut plan, degree, metrics, summary, dag, term_plan) = create_test_context();
        plan.name = "{{institution}}".to_string();
        let ctx = ReportContext::new(
            &school,
            &plan,
            Some(&degree),
            &metrics,
            &summary,
            &dag,
            &term_plan,
        );
        let text = MarkdownReporter::new().render(&ctx).unwrap();
        assert!(
            text.starts_with("# Curriculum Report: {{institution}}\n"),
            "{text}"
        );

        let dir = tempfile::tempdir().expect("a folder");
        let page = dir.path().join("new/report.html");
        HtmlReporter::new().generate(&ctx, &page).expect("writes");
        assert!(page.exists());
        #[cfg(unix)]
        {
            let link = dir.path().join("link");
            std::os::unix::fs::symlink(&page, &link).expect("links");
            let written = [
                HtmlReporter::new().generate(&ctx, &link),
                MarkdownReporter::new().generate(&ctx, &link),
                crate::core::report::PdfReporter::with_converter("true").generate(&ctx, &link),
            ];
            for refused in written {
                assert!(refused
                    .expect_err("a link")
                    .to_string()
                    .contains("is a link"));
            }
        }
    }

    #[test]
    fn test_no_value_of_a_curriculum_is_read_as_markup() {
        use crate::core::report::markup::{assert_hostile_is_escaped, HOSTILE};
        let (_, _, mut degree, mut metrics, mut summary, _, _) = create_test_context();
        let key = format!("CS{HOSTILE}");
        let mut school = School::new(HOSTILE.to_string());
        school.add_course_with_key(
            key.clone(),
            Course::new(HOSTILE.to_string(), "CS".to_string(), "1".to_string(), 3.0),
        );
        degree.name = HOSTILE.to_string();
        degree.cip_code = Some(HOSTILE.to_string());
        degree.system_type = HOSTILE.to_string();
        let mut plan = Plan::new(HOSTILE.to_string(), degree.degree_id());
        plan.institution = Some(HOSTILE.to_string());
        plan.add_course(key.clone());
        metrics.insert(key.clone(), metrics["CS101"].clone());
        summary.highest_centrality_course.clone_from(&key);
        summary.longest_delay_course.clone_from(&key);
        summary.longest_delay_path = vec![key.clone()];
        let mut dag = DAG::new();
        dag.add_course(key.clone());
        let mut term_plan = TermPlan::new(8, false);
        term_plan.terms[0].add_course(key, 3.0);

        let ctx = ReportContext::new(
            &school,
            &plan,
            Some(&degree),
            &metrics,
            &summary,
            &dag,
            &term_plan,
        );
        assert_hostile_is_escaped(&HtmlReporter::new().render(&ctx).unwrap());
    }

    #[test]
    fn test_render_contains_graph_components() {
        let (school, plan, degree, metrics, summary, dag, term_plan) = create_test_context();
        let ctx = ReportContext::new(
            &school,
            &plan,
            Some(&degree),
            &metrics,
            &summary,
            &dag,
            &term_plan,
        );
        let reporter = HtmlReporter::new();
        let html = reporter.render(&ctx).unwrap();
        assert!(html.contains("data-course-id=\"CS101\""));
        assert!(html.contains("data-course-id=\"CS201\""));
        assert!(html.contains("nuGraphs.register"));
        assert!(html.contains("\"CS101\""));
        assert!(html.contains("\"CS201\""));
    }
}
