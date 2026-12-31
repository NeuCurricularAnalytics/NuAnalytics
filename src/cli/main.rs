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

use args::{Cli, Command, DegreeSubcommand};
use clap::Parser;
use nu_analytics::config::Config;
use nu_analytics::info;
use nu_analytics::logger::{init_file_logging, set_level, Level};
use std::path::PathBuf;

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
            let opts = commands::planner::PlannerOptions {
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
            if !commands::planner::run(&config, &opts) {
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
    let configured = || config.logging.level.parse().unwrap_or(Level::Warn);
    set_level(if args.debug_flag {
        Level::Debug
    } else {
        args.log_level.map_or_else(configured, Into::into)
    });
    let verbose = args.verbose || config.logging.verbose;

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
