//! Report generation module for curriculum analysis
//!
//! This module provides functionality to generate curriculum reports in various formats
//! (Markdown, HTML, PDF) with visualizations of the curriculum graph and term scheduling.
//! Also includes degree analysis reports with aggregated statistics.

mod box_plot;
pub mod charts;
pub mod choice_section;
pub mod degree_report;
pub mod formats;
pub mod graduates_section;
pub mod inputs;
pub(crate) mod markup;
pub mod plan_charts;
pub mod plan_export;
pub mod report_stats;
pub mod term_scheduler;
pub mod unified_report;
pub mod visualization;

use crate::core::metrics::{CourseMetrics, CurriculumMetrics};
use crate::core::metrics_export::CurriculumSummary;
use crate::core::models::{Degree, Plan, School, DAG};
use crate::core::untrusted::write_result;
use std::error::Error;
use std::path::Path;

pub use degree_report::{report_file_name, DegreeReportContext, DegreeReportGenerator};
pub use formats::{HtmlReporter, MarkdownReporter, PdfReporter};
pub use plan_export::{
    export_degree_summary_jsonl, export_index_csv, export_plan_csv, export_selected_plans,
    DegreeSummary, PlanSummary,
};
pub use report_stats::ReportStats;
pub use term_scheduler::{SchedulerConfig, TermPlan, TermScheduler};
pub use visualization::{
    spec_from_report_context, spec_from_scored_plan, CurriculumGraphSpec, MermaidGenerator,
    VanillaJsRenderer,
};

/// Data context for report generation
///
/// This struct aggregates all data needed to render a curriculum report,
/// providing a single source of truth for templates.
#[derive(Debug, Clone)]
pub struct ReportContext<'a> {
    /// School containing course catalog
    pub school: &'a School,
    /// Curriculum plan being reported
    pub plan: &'a Plan,
    /// Associated degree (if found)
    pub degree: Option<&'a Degree>,
    /// Computed metrics for courses
    pub metrics: &'a CurriculumMetrics,
    /// Summary statistics
    pub summary: &'a CurriculumSummary,
    /// Prerequisite DAG
    pub dag: &'a DAG,
    /// Term-by-term course schedule
    pub term_plan: &'a TermPlan,
}

impl<'a> ReportContext<'a> {
    /// Create a new report context
    #[must_use]
    pub const fn new(
        school: &'a School,
        plan: &'a Plan,
        degree: Option<&'a Degree>,
        metrics: &'a CurriculumMetrics,
        summary: &'a CurriculumSummary,
        dag: &'a DAG,
        term_plan: &'a TermPlan,
    ) -> Self {
        Self {
            school,
            plan,
            degree,
            metrics,
            summary,
            dag,
            term_plan,
        }
    }

    /// Get the institution name
    #[must_use]
    pub fn institution_name(&self) -> &str {
        self.plan
            .institution
            .as_deref()
            .unwrap_or(&self.school.name)
    }

    /// Get the degree name or a default
    #[must_use]
    pub fn degree_name(&self) -> String {
        self.degree
            .map_or_else(|| self.plan.degree_id.clone(), Degree::degree_id)
    }

    /// Get the system type (semester/quarter)
    #[must_use]
    pub fn system_type(&self) -> &str {
        self.degree.map_or("semester", |d| d.system_type.as_str())
    }

    /// Get the CIP code
    #[must_use]
    pub fn cip_code(&self) -> &str {
        self.degree
            .as_ref()
            .and_then(|d| d.cip_code.as_deref())
            .unwrap_or("")
    }

    /// The courses of the longest delay, as text
    #[must_use]
    pub fn delay_path(&self) -> String {
        if self.summary.longest_delay_path.is_empty() {
            "N/A".to_string()
        } else {
            self.summary.longest_delay_path.join(" → ")
        }
    }

    /// Calculate total credit hours
    #[must_use]
    pub fn total_credits(&self) -> f32 {
        self.plan
            .courses
            .iter()
            .filter_map(|key| self.school.get_course(key))
            .map(|c| c.credit_hours)
            .sum()
    }

    /// The plan's courses with their metrics, the most complex first. A course without metrics
    /// has zeros, and one the school does not have has no name.
    pub(crate) fn course_rows(&self) -> Vec<CourseRow<'a>> {
        let mut rows: Vec<CourseRow<'a>> = self
            .plan
            .courses
            .iter()
            .map(|key| {
                let course = self.school.get_course(key);
                let (complexity, blocking, delay, centrality) = self
                    .metrics
                    .get(key)
                    .map_or((0, 0, 0, 0), CourseMetrics::as_export_tuple);
                CourseRow {
                    key,
                    name: course.map_or("-", |c| &c.name),
                    credits: course.map_or(0.0, |c| c.credit_hours),
                    complexity,
                    blocking,
                    delay,
                    centrality,
                }
            })
            .collect();
        rows.sort_by_key(|row| std::cmp::Reverse(row.complexity));
        rows
    }

    /// Get course count
    #[must_use]
    pub const fn course_count(&self) -> usize {
        self.plan.courses.len()
    }

    /// Calculate the number of years from the term plan
    #[allow(clippy::cast_precision_loss)]
    #[must_use]
    pub fn years(&self) -> f32 {
        let terms_used = self.term_plan.terms_used();
        let terms_per_year = if self.term_plan.is_quarter_system {
            3.0 // quarters per year
        } else {
            2.0 // semesters per year
        };
        (terms_used as f32 / terms_per_year).ceil()
    }
}

/// One line of a report's table of course metrics.
pub(crate) struct CourseRow<'a> {
    pub key: &'a str,
    pub name: &'a str,
    pub credits: f32,
    pub complexity: usize,
    pub blocking: usize,
    pub delay: usize,
    pub centrality: usize,
}

/// A report that is text. A PDF is not: see [`PdfReporter::generate`].
pub trait ReportGenerator {
    /// Generate report content as a string
    ///
    /// # Errors
    /// Returns an error if report generation fails
    fn render(&self, ctx: &ReportContext) -> Result<String, Box<dyn Error>>;

    /// Generate a report to a file, never through a link
    ///
    /// # Errors
    /// Returns an error if report generation or file writing fails
    fn generate(&self, ctx: &ReportContext, output_path: &Path) -> Result<(), Box<dyn Error>> {
        Ok(write_result(output_path, self.render(ctx)?)?)
    }
}
