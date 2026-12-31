//! `degree analyze`: run the analysis and write what was asked for.

#[cfg(feature = "database")]
use super::filter_degree_inputs;
use super::pool::{run_analyze_parallel, WORKER_ENV};
use super::summary::{print_analysis_summary, print_selection_summary};
use super::{degree_inputs_or_exit, degree_title, each_of, load_program, run_batch};
use crate::commands::one_line;
use nu_analytics::config::Config;
use nu_analytics::core::degree::{check_plan, PlanGeneratorConfig, SamplingStrategy};
use nu_analytics::core::models::{CourseGraph, School};
#[cfg(feature = "database")]
use nu_analytics::core::query::graduates::AtSchool;
use nu_analytics::core::report::degree_report::{DegreeReportContext, DegreeReportGenerator};
use nu_analytics::core::report::graduates_section::GraduatesAnswer;
use nu_analytics::core::report::inputs::Equivalences;
use nu_analytics::core::report::plan_export::{
    export_degree_summary_jsonl, export_index_csv, export_selected_plans, PlanGraphSource,
};
use nu_analytics::core::statistics::aggregator::{MetricsAggregator, Typical};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process;

/// Options for `degree analyze`.
#[derive(Debug, Default, Clone)]
#[allow(clippy::struct_excessive_bools)]
pub struct AnalyzeOptions {
    /// The figure to show for a metric ("median" or "mean"), in place of the configuration's
    pub calc_strategy: Option<String>,
    /// Sampling strategy override ("sequential", "shuffled", "stratified")
    pub sampling_strategy: Option<String>,
    /// Number of random plans to sample
    pub sample_plans: Option<usize>,
    /// Maximum plans to generate
    pub max_plans: Option<usize>,
    /// Options a pool needs for its credits to count as elective
    pub elective_min_options: Option<usize>,
    /// Generate all plans without deduplication (disables `ignore_duplicates`)
    pub full_run: bool,
    /// Override reports directory
    pub report_dir: Option<std::path::PathBuf>,
    /// Override metrics directory
    pub metrics_dir: Option<std::path::PathBuf>,
    /// Skip the CSV files (plan CSVs, the `index.csv` row); the report JSON is still written
    pub no_csv: bool,
    /// Skip every metrics-directory output, the report JSON and a `--school` roll-up
    /// included; a worker pool still records failures in `failures.log`
    pub no_metrics: bool,
    /// Skip HTML report
    pub no_report: bool,
    /// Add the graduates of this school to the HTML report
    #[cfg(feature = "database")]
    pub include_demographics: Option<AtSchool>,
    /// The graduates of each degree file, once they are looked up
    pub graduates: HashMap<PathBuf, GraduatesAnswer>,
    /// Whether to print verbose output
    pub verbose: bool,
    /// Courses to always include in all plans
    pub include_courses: Option<Vec<String>>,
    /// Concurrent worker processes for a multi-file batch (1 = in-process).
    pub jobs: usize,
    /// When set, treat the inputs as programs of one school and also emit a
    /// combined `<school>_school_report.json` rolling up degree-level metrics.
    pub school: Option<String>,
    /// When set, print where this course lands across the analyzed plans as JSON on
    /// stdout, instead of writing reports.
    pub target_course: Option<String>,
    /// With `target_course`, also write the degree's report JSON here, with the
    /// course's statistics under `analysis.target_course_stats`.
    pub metrics_out: Option<PathBuf>,
}

/// Run `degree analyze`. A multi-file batch is processed as a pool of isolated
/// worker processes (`--jobs`, default 8) so one pathological degree can't take
/// down the whole run; single-file, `--school`, `--target-course`, `-j 1`, and
/// worker-mode invocations run in-process.
pub fn run_analyze(files: &[PathBuf], options: &AnalyzeOptions, config: &Config) {
    let in_worker = std::env::var_os(WORKER_ENV).is_some();
    #[cfg(feature = "database")]
    if let (Some(school), true) = (options.include_demographics, options.graduates.is_empty()) {
        let mut options = options.clone();
        options.graduates = if in_worker {
            crate::commands::graduates::from_pool(files)
        } else {
            crate::commands::graduates::refuse_a_code_among(files, school);
            crate::commands::graduates::of_files(&filter_degree_inputs(files), school, config)
        };
        // Nothing to add, as when no file can be read, is not a reason to ask again.
        options.include_demographics = None;
        run_analyze(files, &options, config);
        return;
    }
    // A `--target-course` query answers on stdout, which a worker's is not connected to.
    if in_worker || options.jobs <= 1 || options.school.is_some() || options.target_course.is_some()
    {
        run_analyze_inprocess(files, options, config);
        return;
    }

    let inputs = degree_inputs_or_exit(files);
    match inputs.len() {
        // A single file gains nothing from a worker process; run it in-process
        // so the user gets the full per-degree output.
        1 => run_analyze_inprocess(files, options, config),
        _ => run_analyze_parallel(&inputs, options),
    }
}

/// The metrics output directory from `options`, defaulting to `metrics/`.
pub(super) fn metrics_dir_or_default(options: &AnalyzeOptions) -> PathBuf {
    options
        .metrics_dir
        .clone()
        .unwrap_or_else(|| PathBuf::from("metrics"))
}

/// Run `degree analyze` in-process (single file, school mode, `--target-course`,
/// `-j 1`, or as a spawned worker). Without `--school`, each file is analyzed independently;
/// with `--school`, a combined `<school>_school_report.json` is also written.
fn run_analyze_inprocess(files: &[PathBuf], options: &AnalyzeOptions, config: &Config) {
    let Some(school_name) = options.school.clone() else {
        run_batch(files, |path| {
            analyze_degree(path, options, config).map(|_| ())
        });
        return;
    };

    // School mode: collect per-program rollups across the batch.
    let mut rollups = Vec::new();
    let had_failure = each_of(&degree_inputs_or_exit(files), |path| {
        rollups.extend(analyze_degree(path, options, config)?);
        Ok(())
    });

    if !rollups.is_empty() && !options.no_metrics {
        let metrics_dir = metrics_dir_or_default(options);
        match nu_analytics::core::report::unified_report::export_school_report_json(
            &school_name,
            &rollups,
            &metrics_dir,
        ) {
            Ok(path) => println!("✓ School report: {}", path.display()),
            Err(e) => eprintln!("Error: Failed to write school report: {e}"),
        }
    }

    if had_failure {
        process::exit(1);
    }
}

/// What the CLI's output layer reads from one analysis: the run's results, plus the
/// CLI's own settings.
pub(super) struct AnalysisContext<'a> {
    pub(super) program: &'a nu_analytics::core::DegreeProgram,
    /// The degree's course graph, cycles broken.
    pub(super) graph: &'a CourseGraph,
    pub(super) school: &'a School,
    pub(super) gen_config: &'a PlanGeneratorConfig,
    /// `mean` | `median` — recorded on the analysis run so it can be reproduced.
    pub(super) calc_strategy: String,
    pub(super) verbose: bool,
    /// Map from course key to all equivalent courses (including itself)
    pub(super) equivalences: &'a Equivalences,
    /// The run's statistics reduced to what the report and exports read.
    pub(super) report_stats: &'a nu_analytics::core::report::ReportStats,
    /// What the degree's requirements say, apart from any plan.
    pub(super) document: nu_analytics::core::degree::document_metrics::DocumentMetrics,
    /// Who completes the program, for a report that was asked to say.
    pub(super) graduates: Option<&'a GraduatesAnswer>,
}

impl AnalysisContext<'_> {
    /// What says which prerequisites each plan's courses have in it.
    fn plan_graphs(&self) -> PlanGraphSource<'_> {
        PlanGraphSource {
            graph: self.graph,
            equivalences: self.equivalences,
            include_courses: &self.gen_config.include_courses,
        }
    }

    /// What the report records about this run, so it can be reproduced.
    fn run_parameters(&self) -> nu_analytics::core::report::unified_report::RunParameters<'_> {
        nu_analytics::core::report::unified_report::RunParameters {
            max_plans: self.gen_config.max_plans,
            sample_count: self.gen_config.sample_count,
            sampling_strategy: self.gen_config.sampling_strategy.as_str(),
            calc_strategy: &self.calc_strategy,
            ignore_duplicates: self.gen_config.ignore_duplicates,
            included_courses: &self.gen_config.include_courses,
            random_seed: self.gen_config.random_seed,
        }
    }
}

/// Load one degree file, analyze it, and write and print what `options` ask for.
fn analyze_degree(
    degree_path: &Path,
    options: &AnalyzeOptions,
    config: &Config,
) -> Result<Option<nu_analytics::core::report::unified_report::ProgramRollup>, String> {
    // Load and validate the degree program, then run the shared single-degree
    // analysis on it. This is the in-process, non-worker-pool seam shared with
    // the `--from-db` path (which supplies an already-loaded program).
    if options.verbose {
        eprintln!("Starting degree analysis...");
    }
    let program = load_program(degree_path, options.verbose)?;
    if options.verbose {
        eprintln!("✓ Loaded degree: {}", degree_title(&program.degree));
        eprintln!("  Courses: {}", program.courses.len());
        eprintln!("  Requirements: {}", program.requirements.len());
    }
    let graduates = options.graduates.get(degree_path);
    analyze_program(&program, graduates, options, config)
}

/// Run the full single-degree analysis on an already-loaded `DegreeProgram`.
///
/// This is the shared analysis seam: [`analyze_degree`] calls it after loading a
/// file, and the `--from-db` path calls it with a program parsed from a stored
/// `document`. It runs the analysis pipeline, validates the selected plans, writes the
/// report + CSV outputs, prints the summary, and returns the program rollup.
///
/// A `--target-course` query instead prints where that course lands, writes only the
/// `--metrics-out` file if one was asked for, and returns `None`: it produces no rollup.
pub(super) fn analyze_program(
    program: &nu_analytics::core::DegreeProgram,
    graduates: Option<&GraduatesAnswer>,
    options: &AnalyzeOptions,
    config: &Config,
) -> Result<Option<nu_analytics::core::report::unified_report::ProgramRollup>, String> {
    use nu_analytics::core::degree::analysis::analyze;
    let verbose = options.verbose;
    let analysis_config = analysis_config(options, config);
    if let Some(what) = program.undefined_includes(&analysis_config.include_courses) {
        eprintln!("⚠ {}", one_line(&what));
    }
    let progress_interval = (analysis_config.max_plans / 20).max(100);
    let mut analysis = analyze(program.clone(), &analysis_config, &mut |event| {
        report_analysis_event(&event, verbose, progress_interval);
    });
    let calc_strategy = options.calc_strategy.clone();
    let calc_strategy =
        calc_strategy.unwrap_or_else(|| config.degree_analysis.calc_strategy.clone());
    let typical = Typical::from_setting(&calc_strategy);
    analysis.report_stats = analysis.report_stats.showing(typical);
    if verbose {
        print_selection_summary(&analysis.selected, analysis.plans_processed);
    }

    let ctx = AnalysisContext {
        program: &analysis.program,
        graph: &analysis.graph,
        school: &analysis.school,
        gen_config: &analysis.gen_config,
        calc_strategy,
        verbose,
        equivalences: &analysis.equivalences,
        report_stats: &analysis.report_stats,
        graduates,
        document: nu_analytics::core::degree::document_metrics::DocumentMetrics::of(
            &analysis.program,
            options
                .elective_min_options
                .unwrap_or(config.degree_analysis.elective_min_options),
        ),
    };

    if let Some(stats) = &analysis.target_course_stats {
        emit_target_course_stats(&ctx, &analysis, stats, options.metrics_out.as_deref())?;
        return Ok(None);
    }

    // Validate the selected plans and report any issues
    print_plan_check(&ctx, &analysis.selected);

    // Generate outputs
    generate_analysis_outputs(&ctx, options, &analysis.aggregator, &analysis.selected)?;

    // Print summary
    print_analysis_summary(&ctx, analysis.plans_processed);

    Ok(Some(
        nu_analytics::core::report::unified_report::ProgramRollup::from_analysis(
            ctx.program,
            &analysis.aggregator,
        ),
    ))
}

/// What `degree analyze` asks the pipeline for: each option given, otherwise the
/// configuration's value.
fn analysis_config<'a>(
    options: &'a AnalyzeOptions,
    config: &Config,
) -> nu_analytics::core::degree::analysis::AnalysisConfig<'a> {
    let base =
        nu_analytics::core::degree::analysis::AnalysisConfig::from_config(&config.degree_analysis);
    nu_analytics::core::degree::analysis::AnalysisConfig {
        max_plans: options.max_plans.unwrap_or(base.max_plans),
        // --full-run counts duplicate plans too
        ignore_duplicates: !options.full_run && base.ignore_duplicates,
        sample_count: options.sample_plans.unwrap_or(base.sample_count),
        // An unparseable --sampling-strategy falls back to the configuration's
        sampling_strategy: options
            .sampling_strategy
            .as_ref()
            .and_then(|s| s.parse::<SamplingStrategy>().ok())
            .unwrap_or(base.sampling_strategy),
        include_courses: options.include_courses.clone().unwrap_or_default(),
        target_course: options.target_course.as_deref(),
        ..base
    }
}

/// Answer a `--target-course` query: print the course's term statistics as JSON, and with
/// `--metrics-out` write the degree's report JSON — the file `degree analyze` writes as
/// `<degree>_report.json` — with the statistics added to its `analysis` block.
fn emit_target_course_stats(
    ctx: &AnalysisContext<'_>,
    analysis: &nu_analytics::core::degree::analysis::DegreeAnalysis,
    stats: &nu_analytics::core::degree::analysis::TargetCourseStats,
    metrics_out: Option<&Path>,
) -> Result<(), String> {
    use nu_analytics::core::report::unified_report::{build_degree_report, write_degree_report};
    let stats_json = serde_json::to_value(stats)
        .map_err(|e| format!("--target-course: cannot serialize the statistics: {e}"))?;
    println!(
        "{}",
        serde_json::to_string_pretty(&stats_json).unwrap_or_default()
    );
    let Some(out_path) = metrics_out else {
        return Ok(());
    };
    // Surfaced, not swallowed: --metrics-out is an explicit request for a file.
    let params = ctx.run_parameters();
    let mut report = build_degree_report(
        ctx.program,
        &analysis.aggregator,
        &analysis.selected,
        params.sampling_strategy,
        &params,
        &ctx.document,
    )
    .map_err(|e| format!("--metrics-out: cannot build the report: {e}"))?;
    if let Some(block) = report
        .get_mut("analysis")
        .and_then(serde_json::Value::as_object_mut)
    {
        block.insert("target_course_stats".to_string(), stats_json);
    }
    write_degree_report(&report, out_path).map_err(|e| format!("--metrics-out: {e}"))
}

/// Print an analysis run's progress to stderr, when verbose.
fn report_analysis_event(
    event: &nu_analytics::core::degree::analysis::AnalysisEvent<'_>,
    verbose: bool,
    progress_interval: usize,
) {
    use nu_analytics::core::degree::analysis::AnalysisEvent;
    if !verbose {
        return;
    }
    match event {
        AnalysisEvent::CyclesBroken { cycles, removed } => {
            eprintln!("⚠ Detected {cycles} circular prerequisite(s), breaking cycles...");
            for (course, prereq) in *removed {
                let edge = format!("  Removed edge: {course} → {prereq}");
                eprintln!("{}", one_line(&edge));
            }
        }
        AnalysisEvent::Planning { stats, config } => {
            eprintln!();
            eprintln!("Plan Generation:");
            if !config.include_courses.is_empty() {
                let included = config.include_courses.join(", ");
                eprintln!("  Included courses: {}", one_line(&included));
            }
            let more = if stats.pools_sampled || stats.total_possible == usize::MAX {
                "more than "
            } else {
                ""
            };
            eprintln!("  Estimated total plans: {more}{}", stats.total_possible);
            eprintln!("  Variable requirements: {}", stats.variable_requirements);
            if stats.total_possible > config.max_plans {
                eprintln!(
                    "  ⚠ Will cap at {} plans (use --max-plans to adjust)",
                    config.max_plans
                );
            }
            eprintln!();
            eprintln!("Processing plans...");
        }
        AnalysisEvent::Processed(n) => {
            if n % progress_interval == 0 {
                eprintln!("  Processed {n} plans...");
            }
        }
        AnalysisEvent::PlanSkipped(e) => {
            let what = one_line(e);
            eprintln!("  Warning: Failed to compute metrics for plan: {what}");
        }
    }
}

/// Write the HTML report and the metrics-directory files, as the `--no-*` flags allow.
fn generate_analysis_outputs(
    ctx: &AnalysisContext<'_>,
    options: &AnalyzeOptions,
    aggregator: &MetricsAggregator,
    selected: &nu_analytics::core::degree::SelectedPlans,
) -> Result<(), String> {
    let mut outputs_generated = Vec::new();

    // Generate HTML report
    if !options.no_report {
        let report_path = generate_html_report(ctx, options, selected)?;
        outputs_generated.push(format!("Report: {}", report_path.display()));
    }

    if !options.no_metrics {
        outputs_generated.extend(export_metrics_files(ctx, options, aggregator, selected)?);
    }

    if ctx.verbose && !outputs_generated.is_empty() {
        eprintln!();
        eprintln!("Generated Files:");
        for output in &outputs_generated {
            eprintln!("  ✓ {output}");
        }
    }
    Ok(())
}

/// Write the metrics-directory files: the plan CSVs and the `index.csv` row unless
/// `--no-csv`, then the summary JSONL and the report JSON, which `--no-csv` leaves alone —
/// the report JSON is what `db import` reads. Returns a line per file for the verbose list.
fn export_metrics_files(
    ctx: &AnalysisContext<'_>,
    options: &AnalyzeOptions,
    aggregator: &MetricsAggregator,
    selected: &nu_analytics::core::degree::SelectedPlans,
) -> Result<Vec<String>, String> {
    let mut outputs = Vec::new();
    let metrics_dir = metrics_dir_or_default(options);
    let warn = |what: &str, e: &dyn std::fmt::Display| {
        eprintln!("Warning: Failed to export {what}: {e}");
    };

    if !options.no_csv {
        for path in export_csv_files(ctx, options, selected)? {
            outputs.push(format!("CSV: {path}"));
        }
        match export_index_csv(
            ctx.school,
            &ctx.program.degree,
            ctx.report_stats,
            selected,
            &metrics_dir,
        ) {
            Ok(path) => outputs.push(format!("Index: {}", path.display())),
            Err(e) => warn("index CSV", &e),
        }
    }

    match export_degree_summary_jsonl(
        ctx.school,
        &ctx.program.degree,
        ctx.report_stats,
        selected,
        &metrics_dir,
    ) {
        Ok(path) => outputs.push(format!("JSONL: {}", path.display())),
        Err(e) => warn("JSONL summary", &e),
    }

    // The whole degree structure plus degree- and course-level metrics, for downstream
    // visualization and `db import`. Without it the degree has not been analyzed as far as
    // either can tell, so failing to write it fails the run.
    let run_params = ctx.run_parameters();
    let path = nu_analytics::core::report::unified_report::export_degree_report_json(
        ctx.program,
        aggregator,
        selected,
        run_params.sampling_strategy,
        &run_params,
        &ctx.document,
        &metrics_dir,
    )
    .map_err(|e| format!("Failed to export the report JSON: {e}"))?;
    outputs.push(format!("Report JSON: {}", path.display()));
    Ok(outputs)
}

/// Generate HTML report
fn generate_html_report(
    ctx: &AnalysisContext<'_>,
    options: &AnalyzeOptions,
    selected: &nu_analytics::core::degree::SelectedPlans,
) -> Result<std::path::PathBuf, String> {
    let report_dir = options
        .report_dir
        .clone()
        .unwrap_or_else(|| std::path::PathBuf::from("."));

    // Create report directory if needed
    if !report_dir.exists() {
        std::fs::create_dir_all(&report_dir).map_err(|e| {
            format!(
                "Failed to create report directory {}: {e}",
                report_dir.display()
            )
        })?;
    }

    let report_path = report_dir.join(nu_analytics::core::report::report_file_name(
        &ctx.program.degree.degree_id(),
    ));

    if ctx.verbose {
        eprintln!();
        eprintln!("Generating HTML report: {}", report_path.display());
    }

    let report_ctx = DegreeReportContext::new(
        ctx.school,
        ctx.program,
        &ctx.document,
        ctx.report_stats,
        selected,
        ctx.plan_graphs(),
    )
    .with_graduates(ctx.graduates);
    let generator = DegreeReportGenerator::new();
    generator
        .generate(&report_ctx, &report_path)
        .map_err(|e| format!("Failed to generate report: {e}"))?;

    Ok(report_path)
}

/// Export CSV files for selected plans
fn export_csv_files(
    ctx: &AnalysisContext<'_>,
    options: &AnalyzeOptions,
    selected: &nu_analytics::core::degree::SelectedPlans,
) -> Result<Vec<String>, String> {
    let metrics_dir = metrics_dir_or_default(options);
    let plans_dir = metrics_dir.join("plans");

    if ctx.verbose {
        eprintln!("Exporting CSV files to: {}", plans_dir.display());
    }

    export_selected_plans(
        ctx.school,
        &ctx.program.degree,
        selected,
        ctx.plan_graphs(),
        &plans_dir,
    )
    .map_err(|e| format!("Failed to export CSV files: {e}"))
}

/// With `-v`, what the shortest plan holds and what is wrong with it.
fn print_plan_check(
    ctx: &AnalysisContext<'_>,
    selected: &nu_analytics::core::degree::SelectedPlans,
) {
    let Some(shortest) = selected.shortest.as_ref().filter(|_| ctx.verbose) else {
        return;
    };
    let check = check_plan(&shortest.variant, ctx.program, ctx.graph, ctx.equivalences);
    eprintln!();
    eprintln!("Plan Validation (Shortest Path):");
    eprintln!("  Courses: {}", check.courses);
    eprintln!("  Credits: {:.1}", check.credits);
    eprintln!("  Placeholders: {}", check.placeholders);
    for problem in &check.problems {
        eprintln!("  ⚠ {}", one_line(problem));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Each option overrides the configuration; an unparseable `--sampling-strategy` falls
    /// back to the configuration's, not to the default.
    #[test]
    fn test_analysis_config_takes_each_option_over_the_configuration() {
        let mut config = Config::from_defaults();
        config.degree_analysis.sampling_strategy = "sequential".into();
        let none = AnalyzeOptions::default();
        let defaults = analysis_config(&none, &config);
        assert_eq!(
            (
                defaults.max_plans,
                defaults.sample_count,
                defaults.ignore_duplicates
            ),
            (
                config.degree_analysis.max_plans,
                config.degree_analysis.sample_plan_count,
                config.degree_analysis.ignore_duplicates
            )
        );
        assert_eq!(defaults.sampling_strategy, SamplingStrategy::Sequential);
        assert!(defaults.random_seed.is_none() && defaults.time_limit.is_none());

        let options = AnalyzeOptions {
            max_plans: Some(7),
            sample_plans: Some(2),
            full_run: true,
            sampling_strategy: Some("stratified".into()),
            include_courses: Some(vec!["CS1".into()]),
            target_course: Some("CS2".into()),
            ..Default::default()
        };
        let given = analysis_config(&options, &config);
        assert_eq!(
            (given.max_plans, given.sample_count, given.ignore_duplicates),
            (7, 2, false)
        );
        assert_eq!(given.sampling_strategy, SamplingStrategy::Stratified);
        assert_eq!(given.include_courses, ["CS1"]);
        assert_eq!(given.target_course, Some("CS2"));

        let bogus = AnalyzeOptions {
            sampling_strategy: Some("bogus".into()),
            ..Default::default()
        };
        assert_eq!(
            analysis_config(&bogus, &config).sampling_strategy,
            SamplingStrategy::Sequential
        );
    }

    /// A `--target-course` query writes the `--metrics-out` report, creating its directory,
    /// and no other output; it produces no rollup. An unwritable path is an error naming
    /// `--metrics-out`.
    #[test]
    fn test_a_target_course_run_writes_only_the_metrics_out_report() {
        let (program, _) = nu_analytics::core::degree::parse_degree_auto(include_str!(
            "../../../../samples/degrees/csu-cs-bscs-general.yaml"
        ))
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("nested/deeper/cs165.json");
        let options = AnalyzeOptions {
            max_plans: Some(20),
            target_course: Some("CS165".into()),
            metrics_out: Some(out.clone()),
            report_dir: Some(dir.path().join("reports")),
            metrics_dir: Some(dir.path().join("metrics")),
            ..Default::default()
        };
        let config = Config::from_defaults();
        assert!(analyze_program(&program, None, &options, &config)
            .unwrap()
            .is_none());
        assert!(!dir.path().join("reports").exists() && !dir.path().join("metrics").exists());

        let report: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
        assert_eq!(
            report["analysis"]["target_course_stats"]["course_id"],
            "CS165"
        );
        assert_eq!(report["analysis"]["parameters"]["max_plans"], 20);
        assert!(report["degree"].is_object() && report["courses"].is_object());

        let blocked = AnalyzeOptions {
            metrics_out: Some(out.join("under-a-file.json")),
            ..options
        };
        let err = analyze_program(&program, None, &blocked, &config).unwrap_err();
        assert!(err.starts_with("--metrics-out"), "{err}");
    }

    #[test]
    fn test_elective_min_options_comes_from_the_flag_or_the_configuration() {
        let dir = tempfile::tempdir().expect("tempdir");
        let program = nu_analytics::core::degree::parse_degree_auto(include_str!(
            "../../../../samples/degrees/csu-cs-bscs-general.yaml"
        ))
        .expect("the sample parses")
        .0;
        let mut config = Config::default();
        config.degree_analysis.elective_min_options = 3;
        for (flag, used) in [(None, 3), (Some(9), 9)] {
            let options = AnalyzeOptions {
                elective_min_options: flag,
                max_plans: Some(2),
                no_report: true,
                no_csv: true,
                metrics_dir: Some(dir.path().to_path_buf()),
                ..AnalyzeOptions::default()
            };
            analyze_program(&program, None, &options, &config).expect("analyzes");
            let path = dir.path().join("csu-cs-bscs-general_report.json");
            let report: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
            let document = &report["analysis"]["metrics"]["document_metrics"];
            assert_eq!(document["elective_min_options"], used, "{document}");
        }
    }

    #[test]
    fn test_metrics_dir_or_default_falls_back_to_metrics() {
        assert_eq!(
            metrics_dir_or_default(&AnalyzeOptions::default()),
            PathBuf::from("metrics")
        );
        let opts = AnalyzeOptions {
            metrics_dir: Some(PathBuf::from("custom")),
            ..Default::default()
        };
        assert_eq!(metrics_dir_or_default(&opts), PathBuf::from("custom"));
    }
}
