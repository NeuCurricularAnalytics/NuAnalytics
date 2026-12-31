//! Command-line interface entry point for `NuAnalytics`
//!
//! This module provides the main entry point for the CLI application.
//! It handles argument parsing, configuration loading, and command dispatch.

mod args;
mod commands;
// Gated with its only consumer: the query commands need a backend, so with `database`
// off there is nothing to render. Module docs live in output.rs.
#[cfg(feature = "database")]
mod output;

use args::{Cli, Command, DegreeSubcommand, ReportFormatArg};
use clap::Parser;
use nu_analytics::config::Config;
use nu_analytics::logger::{enable_debug, enable_verbose, init_file_logging, set_level, Level};
use nu_analytics::{info, warn};
use std::path::{Path, PathBuf};

/// Main entry point for the `NuAnalytics` CLI
///
/// Parses command-line arguments, loads configuration, sets up logging,
/// and dispatches to the appropriate subcommand handler.
/// End quietly once nobody reads the output any more, as with `| head`. A print to a closed pipe
/// is a panic otherwise. 141 is what a shell reports for a program that such a pipe stopped.
fn end_when_nobody_reads() {
    let report = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        let what = panic.payload_as_str().unwrap_or_default();
        if what.starts_with("failed printing to std") && what.contains("Broken pipe") {
            std::process::exit(141);
        }
        report(panic);
    }));
}

fn main() {
    end_when_nobody_reads();
    let args = Cli::parse();

    // Load configuration once at startup and apply CLI overrides to it. The sources are
    // kept so `db status` can report which tier supplied the endpoint — including this
    // override, which outranks every file.
    let (mut config, mut config_sources) = Config::load_with_sources();
    let defaults = Config::from_defaults();
    let overrides = args.to_config_overrides();
    let endpoint_overridden = overrides.db_endpoint.is_some();
    config.apply_overrides(&overrides);
    if endpoint_overridden {
        config_sources.endpoint_from = nu_analytics::config::EndpointSource::CliOverride;
    }

    let verbose = setup_logging(&args, &config);
    for problem in config_sources.problems() {
        eprintln!("⚠ {problem}");
    }

    // Handle subcommands
    match args.command {
        Command::Config { subcommand } => {
            commands::config::run(subcommand, &config, &defaults);
        }
        Command::Planner {
            input_files,
            output,
            report_format,
            pdf_converter,
            report_dir,
            metrics_dir,
            term_credits,
            no_csv,
            no_report,
        } => {
            let opts = PlannerOptions {
                input_files: &input_files,
                output: &output,
                report_format,
                pdf_converter: pdf_converter.as_deref(),
                report_dir,
                metrics_dir,
                term_credits,
                no_csv,
                no_report,
                verbose,
            };
            if !run_planner(&config, &opts) {
                std::process::exit(1);
            }
        }
        Command::Degree { subcommand } => {
            run_degree(subcommand, &config, verbose);
        }
        #[cfg(feature = "database")]
        Command::Db { subcommand } => {
            commands::db::run(subcommand, &config, &config_sources);
        }
        #[cfg(feature = "mcp")]
        Command::Mcp {
            allow_writes,
            list_tools,
        } => {
            if list_tools {
                for (name, description) in nu_analytics::mcp::tool_list(allow_writes) {
                    println!("{name}\n    {description}\n");
                }
                return;
            }
            if let Err(e) = commands::mcp::run(&config.database, allow_writes) {
                eprintln!("✗ MCP server error: {e}");
                std::process::exit(1);
            }
        }
        Command::Init { dir, force } => {
            if let Err(e) = commands::init::run(&dir, force) {
                eprintln!("✗ init failed: {e}");
                std::process::exit(1);
            }
        }
    }
}

/// Run `degree analyze` on the files, or on a stored program with `--from-db`.
///
/// Exactly one of the two must be given. The database path is single-program (no worker
/// pool); the file path may fan out to worker processes (`--jobs`).
fn dispatch_analyze(
    files: &[std::path::PathBuf],
    #[cfg(feature = "database")] from_db: Option<String>,
    options: &commands::degree::AnalyzeOptions,
    config: &Config,
) {
    #[cfg(feature = "database")]
    match (files.is_empty(), from_db) {
        (true, Some(name)) => commands::degree::run_analyze_from_db(&name, options, config),
        (false, None) => commands::degree::run_analyze(files, options, config),
        (true, None) => {
            eprintln!("Error: provide degree file(s) or --from-db <NAME> (got neither).");
            std::process::exit(2);
        }
        (false, Some(_)) => {
            eprintln!("Error: pass either degree file(s) or --from-db <NAME>, not both.");
            std::process::exit(2);
        }
    }
    #[cfg(not(feature = "database"))]
    {
        if files.is_empty() {
            eprintln!("Error: No degree file specified.");
            std::process::exit(2);
        }
        commands::degree::run_analyze(files, options, config);
    }
}

/// Dispatch the `degree` subcommand tree.
fn run_degree(subcommand: DegreeSubcommand, config: &Config, verbose: bool) {
    match subcommand {
        DegreeSubcommand::Validate {
            files,
            allow_unmatched_patterns,
        } => {
            commands::degree::run_validate(&files, allow_unmatched_patterns, verbose);
        }
        DegreeSubcommand::PrintGraph { files } => {
            commands::degree::run_print_graph(&files, verbose);
        }
        DegreeSubcommand::Audit { files } => {
            commands::degree::run_audit(&files, config, verbose);
        }
        DegreeSubcommand::Analyze {
            files,
            #[cfg(feature = "database")]
            from_db,
            calc_strategy,
            sampling_strategy,
            sample_plans,
            max_plans,
            elective_min_options,
            full_run,
            report_dir,
            metrics_dir,
            no_csv,
            no_metrics,
            no_report,
            #[cfg(feature = "database")]
            include_demographics,
            include,
            jobs,
            school,
            target_course,
            metrics_out,
        } => {
            let options = commands::degree::AnalyzeOptions {
                calc_strategy: calc_strategy.map(|s| s.to_string()),
                sampling_strategy: sampling_strategy.map(|s| s.to_string()),
                sample_plans,
                max_plans,
                elective_min_options,
                full_run,
                report_dir: report_dir.or_else(|| dir_override(&config.paths.reports_dir)),
                metrics_dir: metrics_dir.or_else(|| dir_override(&config.paths.metrics_dir)),
                no_csv,
                no_metrics,
                no_report,
                #[cfg(feature = "database")]
                include_demographics,
                graduates: std::collections::HashMap::new(),
                verbose,
                include_courses: include,
                jobs,
                school,
                target_course,
                metrics_out,
            };
            dispatch_analyze(
                &files,
                #[cfg(feature = "database")]
                from_db,
                &options,
                config,
            );
        }
        DegreeSubcommand::Trim {
            files,
            out,
            keep_all,
            include,
        } => {
            commands::degree::run_trim(
                &files,
                out.as_deref(),
                &keep_all,
                include.as_deref(),
                verbose,
            );
        }
        DegreeSubcommand::Convert {
            files,
            out,
            pretty,
            format,
        } => {
            commands::degree::run_convert(&files, out.as_deref(), pretty, format, verbose);
        }
        DegreeSubcommand::Schema { out } => {
            commands::degree::run_schema(out.as_deref());
        }
        DegreeSubcommand::Normalize { files, out, pretty } => {
            commands::degree::run_normalize(&files, out.as_deref(), pretty, verbose);
        }
    }
}

/// Resolve a config-supplied directory into an `Option<PathBuf>`, treating
/// an empty string as "no override configured."
fn dir_override(configured: &str) -> Option<PathBuf> {
    if configured.is_empty() {
        None
    } else {
        Some(PathBuf::from(configured))
    }
}

/// Configure logging from CLI args and config, returning whether verbose is enabled
fn setup_logging(args: &Cli, config: &Config) -> bool {
    // Determine effective runtime log level
    let effective_level = args
        .log_level
        .map(std::convert::Into::into)
        .or_else(|| parse_level(&config.logging.level))
        .unwrap_or(Level::Warn);

    let mut level = effective_level;
    if args.debug_flag || level == Level::Debug {
        level = Level::Debug;
        enable_debug();
    }

    let verbose = args.verbose || config.logging.verbose;
    if verbose {
        enable_verbose();
    }
    set_level(level);

    // Initialize file logging: CLI flag wins, then config
    let config_log_path: Option<PathBuf> = if config.logging.file.is_empty() {
        None
    } else {
        Some(PathBuf::from(&config.logging.file))
    };

    if let Some(log_path) = args.log_file.as_ref().or(config_log_path.as_ref()) {
        let display_path = log_path.to_string_lossy();
        if init_file_logging(log_path) {
            if verbose {
                eprintln!("✓ File logging initialized at: {display_path}");
            } else {
                info!("File logging initialized at: {display_path}");
            }
        } else {
            eprintln!("✗ Failed to initialize file logging at: {display_path}");
        }
    }

    verbose
}

/// Options for the planner command
///
/// Collects all planner-related options into a single struct to avoid
/// passing many individual arguments to functions.
struct PlannerOptions<'a> {
    /// Input CSV files to process
    input_files: &'a [PathBuf],
    /// Optional explicit output paths (must match input count)
    output: &'a [PathBuf],
    /// Report format override
    report_format: Option<ReportFormatArg>,
    /// Custom PDF converter command
    pdf_converter: Option<&'a str>,
    /// Override reports output directory
    report_dir: Option<PathBuf>,
    /// Override metrics output directory
    metrics_dir: Option<PathBuf>,
    /// Target credits per term for scheduling
    term_credits: Option<f32>,
    /// Skip CSV metrics export
    no_csv: bool,
    /// Skip report generation
    no_report: bool,
    /// Enable verbose output
    verbose: bool,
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
fn run_planner(config: &Config, opts: &PlannerOptions<'_>) -> bool {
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
        written &= commands::planner::run_single(
            input_file,
            csv_output.as_deref(),
            metrics_dir,
            opts.verbose,
        );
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

    match commands::report::generate_report_file(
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

/// Parses a log level string into a `Level` enum
///
/// Supported values (case-insensitive): "error", "warn", "info", "debug"
///
/// # Returns
/// `Some(Level)` if the string is valid, `None` otherwise
fn parse_level(val: &str) -> Option<Level> {
    match val.to_ascii_lowercase().as_str() {
        "error" => Some(Level::Error),
        "warn" => Some(Level::Warn),
        "info" => Some(Level::Info),
        "debug" => Some(Level::Debug),
        _ => None,
    }
}
