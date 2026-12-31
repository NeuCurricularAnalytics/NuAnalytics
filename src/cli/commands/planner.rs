//! Planner command handler - CSV metrics export

use nu_analytics::core::{
    metrics, metrics_export,
    models::{Degree, Plan, School, DAG},
    planner::parse_curriculum_csv,
};
use nu_analytics::{error, info};
use std::path::{Path, PathBuf};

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
#[must_use]
pub fn run_single(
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

    let final_output_path: PathBuf = if let Some(output) = output_file {
        // Ensure parent directory exists
        if let Some(parent) = output.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                format!(
                    "✗ Failed to create output directory {}: {e}",
                    parent.display()
                )
            })?;
        }
        output.to_path_buf()
    } else {
        let metrics_path = PathBuf::from(metrics_dir);
        std::fs::create_dir_all(&metrics_path).map_err(|e| {
            format!(
                "✗ Failed to create metrics directory {}: {e}",
                metrics_path.display()
            )
        })?;

        let filename = input_file
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or("curriculum")
            .to_string();
        let output_filename = format!("{filename}_w_metrics.csv");
        metrics_path.join(output_filename)
    };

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
