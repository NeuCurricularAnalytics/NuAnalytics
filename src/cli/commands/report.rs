//! Report generation utilities for CLI commands.
//!
//! This module provides shared report generation functionality used by
//! multiple CLI commands. It handles loading curriculum data, computing
//! metrics, scheduling terms, and rendering reports in various formats
//! (Markdown, HTML, PDF).
//!
//! The main entry point is [`generate_report_file`], which orchestrates
//! the full report generation pipeline from an input CSV file.

use super::one_line;
use super::planner::{load_curriculum, output_path_for, Curriculum};
use crate::args::ReportFormatArg;
use nu_analytics::core::{
    metrics, metrics_export,
    models::{Plan, School, DAG},
    report::{
        term_scheduler::DEFAULT_TERM_CREDITS, HtmlReporter, MarkdownReporter, PdfReporter,
        ReportContext, ReportGenerator, SchedulerConfig, TermPlan, TermScheduler,
    },
};
use nu_analytics::info;
use std::path::{Path, PathBuf};

/// Prepared report data ready for rendering
struct ReportData {
    school: School,
    plan: Plan,
    dag: DAG,
    metrics: metrics::CurriculumMetrics,
    summary: metrics_export::CurriculumSummary,
    term_plan: TermPlan,
}

/// Load and prepare all data needed for report generation
fn prepare_report_data(input_file: &Path, term_credits: Option<f32>) -> Result<ReportData, String> {
    let Curriculum {
        school,
        dag,
        metrics,
        plan,
    } = load_curriculum(input_file)?;

    // Get degree for context
    let degree = school.degrees.first();

    // Compute summary
    let summary = metrics_export::CurriculumSummary::from_metrics(&plan, &metrics)
        .with_delay_path(&dag, &metrics);

    // Configure term scheduler
    let credits = term_credits.unwrap_or(DEFAULT_TERM_CREDITS);
    let scheduler_config = degree.map_or_else(
        || SchedulerConfig::semester(credits),
        |degree| SchedulerConfig::of_degree(degree, credits),
    );

    // Schedule courses into terms
    let scheduler = TermScheduler::new(&school, &dag, scheduler_config);
    let term_plan = scheduler.schedule(&plan.courses);

    Ok(ReportData {
        school,
        plan,
        dag,
        metrics,
        summary,
        term_plan,
    })
}

/// Write the report to a file in the specified format
fn write_report(
    data: &ReportData,
    format: ReportFormatArg,
    output_path: &Path,
    pdf_converter: Option<&str>,
) -> Result<(), String> {
    let degree = data.school.degrees.first();
    let ctx = ReportContext::new(
        &data.school,
        &data.plan,
        degree,
        &data.metrics,
        &data.summary,
        &data.dag,
        &data.term_plan,
    );

    match format {
        ReportFormatArg::Md => {
            let reporter = MarkdownReporter::new();
            reporter
                .generate(&ctx, output_path)
                .map_err(|e| format!("✗ Failed to generate Markdown report: {e}"))?;
        }
        ReportFormatArg::Html => {
            let reporter = HtmlReporter::new();
            reporter
                .generate(&ctx, output_path)
                .map_err(|e| format!("✗ Failed to generate HTML report: {e}"))?;
        }
        ReportFormatArg::Pdf => {
            let reporter = pdf_converter.map_or_else(PdfReporter::new, PdfReporter::with_converter);
            reporter
                .generate(&ctx, output_path)
                .map_err(|e| format!("✗ Failed to generate PDF report: {e}"))?;
        }
    }

    Ok(())
}

/// Print a summary of the report to stdout
fn print_summary(data: &ReportData) {
    println!("\n=== Summary ===");
    println!("Plan: {}", one_line(&data.plan.name));
    println!(
        "Institution: {}",
        one_line(
            data.plan
                .institution
                .as_deref()
                .unwrap_or(&data.school.name)
        )
    );
    println!("Total Courses: {}", data.plan.courses.len());
    println!("Total Complexity: {}", data.summary.total_complexity);
    println!(
        "Longest Delay: {} ({})",
        data.summary.longest_delay,
        one_line(&data.summary.longest_delay_course)
    );
    println!("Terms Used: {}", data.term_plan.terms_used());
}

/// Generate a report file from an input curriculum CSV
///
/// # Arguments
/// * `input_file` - Path to input CSV file
/// * `output_file` - Optional explicit output path (overrides `reports_dir`)
/// * `format` - Report format (Html, Md, Pdf)
/// * `reports_dir` - Directory for output when `output_file` is None
/// * `term_credits` - Optional target credits per term
/// * `pdf_converter` - Optional custom PDF converter command
///
/// # Returns
/// Path to the generated report file
pub fn generate_report_file(
    input_file: &Path,
    output_file: Option<&Path>,
    format: ReportFormatArg,
    reports_dir: &str,
    term_credits: Option<f32>,
    pdf_converter: Option<&str>,
) -> Result<PathBuf, String> {
    // Prepare report data
    let data = prepare_report_data(input_file, term_credits)?;

    let ending = format!("_report.{}", format.extension());
    let output_path = output_path_for(input_file, output_file, reports_dir, &ending)?;

    // Write the report
    write_report(&data, format, &output_path, pdf_converter)?;

    info!("Report exported to: {}", output_path.display());
    print_summary(&data);

    Ok(output_path)
}
