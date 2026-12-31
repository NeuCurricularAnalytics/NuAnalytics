//! Planner command handler: a curriculum CSV's metrics as CSV, and its report

use crate::args::ReportFormatArg;
use nu_analytics::config::Config;
use nu_analytics::core::{
    metrics, metrics_export,
    models::{Degree, Plan, School, DAG},
    planner::parse_curriculum_csv,
};
use nu_analytics::{error, info, warn};
use std::path::{Path, PathBuf};

/// Options for the planner command
///
/// Collects all planner-related options into a single struct to avoid
/// passing many individual arguments to functions.
pub struct PlannerOptions<'a> {
    /// Input CSV files to process
    pub input_files: &'a [PathBuf],
    /// Optional explicit output paths (must match input count)
    pub output: &'a [PathBuf],
    /// Report format override
    pub report_format: Option<ReportFormatArg>,
    /// Custom PDF converter command
    pub pdf_converter: Option<&'a str>,
    /// Override reports output directory
    pub report_dir: Option<PathBuf>,
    /// Override metrics output directory
    pub metrics_dir: Option<PathBuf>,
    /// Target credits per term for scheduling
    pub term_credits: Option<f32>,
    /// Skip CSV metrics export
    pub no_csv: bool,
    /// Skip report generation
    pub no_report: bool,
    /// Enable verbose output
    pub verbose: bool,
}

/// Runs the planner command with the given options
///
/// Processes each input file, generating CSV metrics and/or reports
/// based on the provided options. Output paths are determined by either:
/// - Explicit `-o` arguments (must match input count)
/// - Configured directories with auto-generated filenames
///
/// A file that fails does not stop the ones after it. Returns whether every file was
/// processed, so a script can tell from the exit status that one was not.
pub fn run(config: &Config, opts: &PlannerOptions<'_>) -> bool {
    // Apply command-level directory overrides (these take precedence over global flags)
    let effective_metrics_dir = opts.metrics_dir.as_ref().map_or_else(
        || config.paths.metrics_dir.clone(),
        |p| p.to_string_lossy().to_string(),
    );
    let effective_reports_dir = opts.report_dir.as_ref().map_or_else(
        || config.paths.reports_dir.clone(),
        |p| p.to_string_lossy().to_string(),
    );

    // Validate output count matches input count if provided
    if !opts.output.is_empty() && opts.output.len() != opts.input_files.len() {
        eprintln!(
            "✗ Output file count ({}) must match input file count ({})",
            opts.output.len(),
            opts.input_files.len()
        );
        return false;
    }

    // Process each input file
    let mut all_processed = true;
    for (idx, input_file) in opts.input_files.iter().enumerate() {
        all_processed &= process_single_input(
            input_file,
            opts.output.get(idx),
            opts,
            &effective_metrics_dir,
            &effective_reports_dir,
        );
    }
    all_processed
}

/// Processes a single input file, generating CSV and/or report output. Returns whether all
/// it was asked for was written.
fn process_single_input(
    input_file: &Path,
    explicit_output: Option<&PathBuf>,
    opts: &PlannerOptions<'_>,
    metrics_dir: &str,
    reports_dir: &str,
) -> bool {
    // Determine what to generate based on -o extension or flags
    let (generate_csv, generate_report, output_path, effective_format) = determine_output_type(
        explicit_output,
        opts.report_format,
        opts.no_csv,
        opts.no_report,
    );

    let mut written = true;

    // Generate CSV metrics
    if generate_csv {
        let csv_output = output_path.clone().filter(|p| {
            p.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("csv"))
        });
        written &= run_single(input_file, csv_output.as_deref(), metrics_dir, opts.verbose);
    }

    // Generate report
    if generate_report {
        if let Some(fmt) = effective_format {
            written &= generate_report_output(input_file, output_path, fmt, reports_dir, opts);
        }
    }
    written
}

/// Generates a report file for the given input. Returns whether it was written.
fn generate_report_output(
    input_file: &Path,
    output_path: Option<PathBuf>,
    format: ReportFormatArg,
    reports_dir: &str,
    opts: &PlannerOptions<'_>,
) -> bool {
    let report_output = output_path.filter(|p| {
        p.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| !e.eq_ignore_ascii_case("csv"))
    });

    match super::report::generate_report_file(
        input_file,
        report_output.as_deref(),
        format,
        reports_dir,
        opts.term_credits,
        opts.pdf_converter,
    ) {
        Ok(path) => {
            println!("✓ Report generated: {}", path.display());
            true
        }
        Err(e) => {
            eprintln!("{e}");
            false
        }
    }
}

/// Determines output type and format based on explicit path or flags
///
/// Logic:
/// - If no explicit output: use configured directories, respect `--no-csv`/`--no-report` flags
/// - If explicit output with `.csv` extension: CSV only
/// - If explicit output with report extension (`.html`, `.md`, `.pdf`): report only
/// - Unknown extension: treat as report with default HTML format
///
/// # Returns
/// Tuple containing: generate CSV flag, generate report flag, output path, format
fn determine_output_type(
    explicit_output: Option<&PathBuf>,
    report_format: Option<ReportFormatArg>,
    no_csv: bool,
    no_report: bool,
) -> (bool, bool, Option<PathBuf>, Option<ReportFormatArg>) {
    explicit_output.map_or_else(
        || {
            // No explicit output - use directories and flags
            let do_csv = !no_csv;
            let do_report = !no_report;
            let fmt = if do_report {
                Some(report_format.unwrap_or(ReportFormatArg::Html))
            } else {
                None
            };
            (do_csv, do_report, None, fmt)
        },
        |out_path| {
            // Explicit output path provided - infer type from extension
            let ext = out_path.extension().and_then(|e| e.to_str()).unwrap_or("");

            if ext.eq_ignore_ascii_case("csv") {
                // CSV output only
                (true, false, Some(out_path.clone()), None)
            } else if let Some(fmt) = ReportFormatArg::from_extension(ext) {
                // Report output only - check for conflict with --report-format
                handle_report_format_conflict(out_path, ext, fmt, report_format)
            } else {
                // Unknown extension - treat as report with default format
                let fmt = report_format.unwrap_or(ReportFormatArg::Html);
                (false, true, Some(out_path.clone()), Some(fmt))
            }
        },
    )
}

/// Handles conflict between output file extension and `--report-format` flag
///
/// When the output path extension (e.g., `.html`) doesn't match the
/// `--report-format` flag (e.g., `pdf`), the flag takes precedence and
/// a warning is printed.
///
/// # Returns
/// Tuple containing: generate CSV flag, generate report flag, output path, format
fn handle_report_format_conflict(
    out_path: &Path,
    ext: &str,
    inferred_fmt: ReportFormatArg,
    cli_format: Option<ReportFormatArg>,
) -> (bool, bool, Option<PathBuf>, Option<ReportFormatArg>) {
    cli_format.map_or_else(
        || (false, true, Some(out_path.to_path_buf()), Some(inferred_fmt)),
        |cli_fmt| {
            if cli_fmt != inferred_fmt {
                warn!(
                    "Output extension .{ext} conflicts with --report-format {cli_fmt}; using --report-format"
                );
                eprintln!(
                    "⚠ Warning: Output extension .{ext} conflicts with --report-format {cli_fmt}; using --report-format"
                );
            }
            (
                false,
                true,
                Some(out_path.with_extension(cli_fmt.extension())),
                Some(cli_fmt),
            )
        },
    )
}

/// A curriculum CSV, loaded and measured: where the metrics export and the report both start.
pub(super) struct Curriculum {
    pub(super) school: School,
    pub(super) dag: DAG,
    pub(super) metrics: metrics::CurriculumMetrics,
    /// The file's first plan, or one of every course when it defines none.
    pub(super) plan: Plan,
}

/// Load a curriculum CSV and compute its metrics.
///
/// # Errors
/// A message ready to print, naming the file, when it cannot be read or measured.
pub(super) fn load_curriculum(input_file: &Path) -> Result<Curriculum, String> {
    let school = parse_curriculum_csv(input_file).map_err(|e| {
        error!("Failed to load curriculum {}: {e}", input_file.display());
        format!("✗ Failed to load {}: {e}", input_file.display())
    })?;
    info!("Curriculum loaded: {}", input_file.display());

    let dag = school.build_dag();
    let metrics = metrics::compute_all_metrics(&dag).map_err(|e| {
        error!(
            "Metrics computation failed for {}: {e}",
            input_file.display()
        );
        format!(
            "✗ Failed to compute metrics for {}: {e}",
            input_file.display()
        )
    })?;

    // A file need not define a plan, and its courses can be measured all the same: they
    // become one plan, under the file's degree when it has one.
    let plan = school.plans.first().cloned().unwrap_or_else(|| {
        let mut default_plan = Plan::new(
            "All Courses".to_string(),
            school
                .degrees
                .first()
                .map_or_else(String::new, Degree::degree_id),
        );
        for course in &dag.courses {
            default_plan.add_course(course.clone());
        }
        default_plan
    });

    Ok(Curriculum {
        school,
        dag,
        metrics,
        plan,
    })
}

/// Run CSV export for a single input file, printing what went wrong if it fails.
///
/// # Arguments
/// * `input_file` - Path to input CSV file
/// * `output_file` - Optional explicit output path
/// * `metrics_dir` - Directory for output when `output_file` is None
/// * `verbose` - Whether to show detailed metrics output
///
/// # Returns
/// Whether the export was written
fn run_single(
    input_file: &Path,
    output_file: Option<&Path>,
    metrics_dir: &str,
    verbose: bool,
) -> bool {
    match export_csv(input_file, output_file, metrics_dir, verbose) {
        Ok(()) => true,
        Err(err) => {
            error!("Planner failed for {}: {err}", input_file.display());
            eprintln!("{err}");
            false
        }
    }
}

/// Where a result for `input` goes, with its folder made: the path that was asked for, or in `dir`
/// the name of the input with `ending`.
pub(super) fn output_path_for(
    input: &Path,
    asked_for: Option<&Path>,
    dir: &str,
    ending: &str,
) -> Result<PathBuf, String> {
    let path = asked_for.map_or_else(
        || {
            let stem = input.file_stem().and_then(|stem| stem.to_str());
            Path::new(dir).join(format!("{}{ending}", stem.unwrap_or("curriculum")))
        },
        Path::to_path_buf,
    );
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder)
            .map_err(|e| format!("✗ Failed to create directory {}: {e}", folder.display()))?;
    }
    Ok(path)
}

fn export_csv(
    input_file: &Path,
    output_file: Option<&Path>,
    metrics_dir: &str,
    verbose: bool,
) -> Result<(), String> {
    let Curriculum {
        school,
        metrics,
        plan,
        ..
    } = load_curriculum(input_file)?;
    if verbose {
        println!(
            "✓ Curriculum loaded successfully from: {}",
            input_file.display()
        );
    }

    let final_output_path =
        output_path_for(input_file, output_file, metrics_dir, "_w_metrics.csv")?;

    let plan_name = plan.name.clone();
    let degree_label = school
        .degrees
        .first()
        .map_or_else(|| "Unknown Degree".to_string(), Degree::degree_id);
    let institution_label = plan
        .institution
        .clone()
        .unwrap_or_else(|| school.name.clone());

    match metrics_export::export_metrics_csv(&school, &plan, &metrics, &final_output_path) {
        Ok(summary) => {
            println!("✓ Metrics exported to: {}", final_output_path.display());
            info!(
                "Exported curriculum metrics to: {}",
                final_output_path.display()
            );

            if verbose {
                let of = format!("{plan_name} ({degree_label}) at {institution_label}");
                println!("\n=== Plan Summary for {} ===", super::one_line(&of));
                println!("Total Structural Complexity: {}", summary.total_complexity);
                println!(
                    "Longest Delay: {} ({})",
                    summary.longest_delay,
                    super::one_line(&summary.longest_delay_path.join("->"))
                );
                println!(
                    "Highest Centrality: {} ({})",
                    summary.highest_centrality,
                    super::one_line(&summary.highest_centrality_course)
                );
            }
            Ok(())
        }
        Err(e) => Err(format!(
            "✗ Failed to export metrics to {}: {e}",
            final_output_path.display()
        )),
    }
}
