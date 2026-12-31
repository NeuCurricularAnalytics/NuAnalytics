//! Markdown report generator
//!
//! Generates curriculum reports in Markdown format with embedded Mermaid diagrams
//! for visualization. These reports render well in GitHub, GitLab, and VS Code.

use crate::core::report::markup::fill_template;
use crate::core::report::visualization::MermaidGenerator;
use crate::core::report::{ReportContext, ReportGenerator};
use std::error::Error;
use std::fmt::Write;

/// Embedded Markdown report template
const MARKDOWN_TEMPLATE: &str = include_str!("../templates/report.md");

/// Markdown report generator
pub struct MarkdownReporter;

impl MarkdownReporter {
    /// Create a new Markdown reporter
    #[must_use]
    pub const fn new() -> Self {
        Self
    }

    /// Render the report using template substitution
    #[allow(clippy::unused_self)]
    fn render_template(&self, ctx: &ReportContext) -> String {
        let summary = ctx.summary;
        let mermaid_diagram = MermaidGenerator::generate_term_diagram(
            ctx.term_plan,
            ctx.dag,
            ctx.school,
            ctx.metrics,
        );

        fill_template(
            MARKDOWN_TEMPLATE,
            &[
                ("plan_name", ctx.plan.name.clone()),
                ("institution", ctx.institution_name().to_string()),
                ("degree_name", ctx.degree_name()),
                ("system_type", ctx.system_type().to_string()),
                ("years", format!("{:.0}", ctx.years())),
                ("cip_code", ctx.cip_code().to_string()),
                ("total_credits", format!("{:.1}", ctx.total_credits())),
                ("course_count", ctx.course_count().to_string()),
                ("total_complexity", summary.total_complexity.to_string()),
                ("longest_delay", summary.longest_delay.to_string()),
                ("longest_delay_course", summary.longest_delay_course.clone()),
                ("highest_centrality", summary.highest_centrality.to_string()),
                (
                    "highest_centrality_course",
                    summary.highest_centrality_course.clone(),
                ),
                ("longest_delay_path", ctx.delay_path()),
                ("term_schedule", Self::generate_schedule_table(ctx)),
                ("course_metrics", Self::generate_metrics_table(ctx)),
                ("mermaid_diagram", mermaid_diagram),
            ],
        )
    }

    /// Generate the term-by-term schedule table
    fn generate_schedule_table(ctx: &ReportContext) -> String {
        let mut table = String::new();
        let term_label = ctx.term_plan.term_label();

        let _ = writeln!(table, "| {term_label} | Courses | Credits |");
        table.push_str("|---|---|---|\n");

        for term in &ctx.term_plan.terms {
            if term.courses.is_empty() {
                continue;
            }

            let courses_str: Vec<String> = term
                .courses
                .iter()
                .map(|key| {
                    ctx.school
                        .get_course(key)
                        .map_or_else(|| key.clone(), |c| format!("{key} - {}", c.name))
                })
                .collect();

            let _ = writeln!(
                table,
                "| {} | {} | {:.1} |",
                term.number,
                courses_str.join(", "),
                term.total_credits
            );
        }

        table
    }

    /// Generate the course metrics table
    fn generate_metrics_table(ctx: &ReportContext) -> String {
        let mut table = String::new();

        table
            .push_str("| Course | Name | Credits | Complexity | Blocking | Delay | Centrality |\n");
        table.push_str("|---|---|---|---|---|---|---|\n");

        for row in ctx.course_rows() {
            let _ = writeln!(
                table,
                "| {} | {} | {:.1} | {} | {} | {} | {} |",
                row.key,
                row.name,
                row.credits,
                row.complexity,
                row.blocking,
                row.delay,
                row.centrality
            );
        }

        table
    }
}

impl Default for MarkdownReporter {
    fn default() -> Self {
        Self::new()
    }
}

impl ReportGenerator for MarkdownReporter {
    fn render(&self, ctx: &ReportContext) -> Result<String, Box<dyn Error>> {
        Ok(self.render_template(ctx))
    }
}
