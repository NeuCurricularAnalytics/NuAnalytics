//! Unified metrics-rich degree report (JSON).
//!
//! Produces a single self-contained JSON document carrying **the whole degree
//! structure plus the numbers**: the unified program (degree metadata + tags,
//! requirements, courses with structured prerequisites), per-course metric
//! statistics, degree-level metric statistics, and the sampling metadata
//! (`variations_run`, `sample_type`). This is what the ai-landscape
//! whole-degree visualization (and a future DB load) consume.

use std::error::Error;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{json, Value};

use crate::core::degree::document_metrics::DocumentMetrics;
use crate::core::degree::json_parser::to_unified_value;
use crate::core::metrics::{ComplexityParts, ComplexityPartsReport};
use crate::core::models::DegreeProgram;
use crate::core::report::plan_export::sanitize_filename;
use crate::core::statistics::aggregator::{ComplexityStats, MetricsAggregator, VariedStats};
use crate::core::statistics::DescriptiveStats;
use crate::core::untrusted::refuse_link;

/// One term of a selected plan's schedule (mirrors the MCP `analyze_degree`
/// term shape so consumers can reuse the same rendering).
#[derive(Serialize)]
struct TermSchedule {
    /// 1-based term number.
    term: usize,
    /// Course ids scheduled in this term.
    courses: Vec<String>,
    /// Total credits this term.
    credits: f32,
}

/// A selected sample plan with its course schedule, surfaced in the report so a
/// consumer can see exactly which courses each exemplar (shortest/longest/…)
/// contains — especially the shortest path.
#[derive(Serialize)]
struct SelectedPlanReport {
    /// Plan category ("shortest", "longest", …).
    category: String,
    /// Terms required to complete this plan.
    terms_required: usize,
    /// Total structural complexity.
    total_complexity: usize,
    /// Longest delay factor.
    longest_delay: usize,
    /// What the complexity is made of.
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    parts: Option<ComplexityPartsReport>,
    /// Whether the plan is calc-ready.
    is_calc_ready: bool,
    /// Total credits across the plan.
    credits: f32,
    /// Number of courses in the plan.
    course_count: usize,
    /// Longest prerequisite (delay) chain — the critical path.
    critical_path: Vec<String>,
    /// Term-by-term schedule (empty terms omitted).
    schedule: Vec<TermSchedule>,
}

/// Build the unified report `Value` for a single analyzed degree.
///
/// `sample_type` is the human-readable sampling strategy (e.g. "shuffled"). `document` is
/// what the degree's own requirements say, apart from any plan.
///
/// # Errors
/// Returns an error if the program cannot be serialized.
pub fn build_degree_report(
    program: &DegreeProgram,
    aggregator: &MetricsAggregator,
    selected: &crate::core::degree::SelectedPlans,
    sample_type: &str,
    params: &RunParameters<'_>,
    document: &DocumentMetrics,
) -> Result<Value, Box<dyn Error>> {
    // Start from the unified program (degree, requirements, courses w/ prereqs).
    let mut value = to_unified_value(program).map_err(|e| Box::<dyn Error>::from(e.to_string()))?;

    // Attach per-course metric statistics, keyed by course id.
    if let Some(courses) = value.get_mut("courses").and_then(Value::as_object_mut) {
        for (key, course_value) in courses.iter_mut() {
            if let (Some(stats), Some(obj)) =
                (aggregator.course_stats(key), course_value.as_object_mut())
            {
                obj.insert("metrics".to_string(), serde_json::to_value(&stats)?);
            }
        }
    }

    // Degree-level metrics + sampling metadata.
    let degree_stats = aggregator.degree_stats();
    let parts = degree_stats.parts.as_ref();
    let selected_plans: Vec<SelectedPlanReport> = selected
        .iter()
        .map(|(category, plan)| SelectedPlanReport {
            category: category.display_name().to_string(),
            terms_required: plan.score.terms_required,
            total_complexity: plan.score.total_complexity,
            longest_delay: plan.score.longest_delay,
            parts: plan.score.parts.as_ref().map(ComplexityParts::report),
            is_calc_ready: plan.score.is_calc_ready,
            credits: plan.variant.total_credits,
            course_count: plan.variant.courses.len(),
            critical_path: plan.score.longest_delay_chain.clone(),
            schedule: plan
                .schedule
                .terms
                .iter()
                .filter(|t| !t.courses.is_empty())
                .map(|t| TermSchedule {
                    term: t.number,
                    courses: t.courses.clone(),
                    credits: t.total_credits,
                })
                .collect(),
        })
        .collect();

    if let Some(obj) = value.as_object_mut() {
        obj.insert(
            "analysis".to_string(),
            json!({
                "variations_run": aggregator.plan_count(),
                "sample_type": sample_type,
                // How this run was produced. Recorded because a run is only
                // reproducible — and only comparable against another run — if the
                // parameters and the seed are known. Until 2026-09-22 the report
                // carried none of this, so the matching database columns existed and
                // were always NULL, and two runs of the same degree under different
                // `--include` sets were indistinguishable after the fact.
                "parameters": {
                    "max_plans": params.max_plans,
                    "sample_plan_count": params.sample_count,
                    "sampling_strategy": params.sampling_strategy,
                    "calc_strategy": params.calc_strategy,
                    "ignore_duplicates": params.ignore_duplicates,
                    "included_courses": params.included_courses,
                    "random_seed": params.random_seed,
                    "analyzer_version": env!("CARGO_PKG_VERSION"),
                },
                "metrics": {
                    "complexity": degree_stats.varied(&degree_stats.total_complexity),
                    "delay": degree_stats.varied(&degree_stats.longest_delay),
                    "credits": degree_stats.varied(&degree_stats.total_credits),
                    // Computed by the aggregator since PR #24 and dropped here until
                    // 2026-09-22: the per-course block below picks up new fields
                    // automatically because it serialises the whole stats struct, but
                    // this block is hand-written, so a new degree-level metric has to be
                    // added by hand or it is silently discarded.
                    //
                    // Only the mean is carried. A degree-level *minimum* is 1 for every
                    // degree — each plan must contain a course with no prerequisites —
                    // and a degree-level *maximum* is `delay` under another name, since
                    // the longest requisite path ends at a course whose incoming chain
                    // is that path. Measured across all 13 fixtures: min was 1.0 in
                    // every one, and max equalled `delay.max` in 13 of 13.
                    "avg_chain_length": degree_stats.avg_chain_length,
                    "total_delay": parts.map(|parts| &parts.total_delay),
                    "total_blocking": parts.map(|parts| &parts.total_blocking),
                    "blocking_share": parts.and_then(|parts| parts.blocking_share.as_ref()),
                    "highest_blocking_course":
                        parts.and_then(|parts| parts.highest_blocking_course.as_ref()),
                    // Read from the degree itself rather than its plans. In this block
                    // because `db import` stores it whole.
                    "document_metrics": document,
                }
            }),
        );
        obj.insert(
            "selected_plans".to_string(),
            serde_json::to_value(&selected_plans)?,
        );
    }

    Ok(value)
}

/// How an analysis run was produced, recorded alongside its results.
///
/// Everything here is needed to re-derive the same numbers: the enumeration cap and
/// strategy decide which plans exist, the seed decides which are sampled, and the
/// analyzer version decides what is computed from them. A run missing any of these can
/// be read but not reproduced, which is the difference between history and an anecdote.
#[derive(Debug, Clone)]
pub struct RunParameters<'a> {
    /// Enumeration cap.
    pub max_plans: usize,
    /// How many plans were sampled for export.
    pub sample_count: usize,
    /// `sequential` | `shuffled` | `stratified`.
    pub sampling_strategy: &'a str,
    /// `mean` | `median`.
    pub calc_strategy: &'a str,
    /// Whether duplicate plans were collapsed.
    pub ignore_duplicates: bool,
    /// Courses forced into every plan, if any.
    pub included_courses: &'a [String],
    /// Seed the enumeration used, when one was set.
    pub random_seed: Option<u64>,
}

/// Write the unified report JSON to `<out_dir>/<degree_id>_report.json`.
///
/// # Errors
/// Returns an error if the report cannot be built or written.
pub fn export_degree_report_json(
    program: &DegreeProgram,
    aggregator: &MetricsAggregator,
    selected: &crate::core::degree::SelectedPlans,
    sample_type: &str,
    params: &RunParameters<'_>,
    document: &DocumentMetrics,
    out_dir: &Path,
) -> Result<PathBuf, Box<dyn Error>> {
    let value = build_degree_report(program, aggregator, selected, sample_type, params, document)?;
    let path = out_dir.join(format!(
        "{}_report.json",
        sanitize_filename(&program.degree.degree_id())
    ));
    write_degree_report(&value, &path)?;
    Ok(path)
}

/// Write a report built by [`build_degree_report`] to `path`, creating its directory, in
/// the layout [`export_degree_report_json`] writes.
///
/// # Errors
/// Returns an error, naming the path, if the directory cannot be created or the file
/// written.
pub fn write_degree_report(value: &Value, path: &Path) -> Result<(), Box<dyn Error>> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("cannot create directory {}: {e}", dir.display()))?;
    }
    let text = report_value_to_pretty(value)?;
    refuse_link(path)
        .and_then(|()| std::fs::write(path, text))
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(())
}

/// Serialize a built report `Value` to pretty JSON with `degree` first, then the
/// analysis summary, requirements, and selected plans, with the large `courses`
/// block last. Nested objects keep `serde_json`'s deterministic sorted key order.
///
/// This struct is the report's field list: a key absent from it is dropped, whatever the
/// model carries. `conversion_warnings` and `corrections_applied` are listed for that
/// reason — `db import` reads this file, so anything missing here can never reach the
/// database.
fn report_value_to_pretty(value: &Value) -> Result<String, serde_json::Error> {
    #[derive(Serialize)]
    struct Ordered<'a> {
        degree: &'a Value,
        analysis: &'a Value,
        requirements: &'a Value,
        selected_plans: &'a Value,
        courses: &'a Value,
        #[serde(skip_serializing_if = "Option::is_none")]
        conversion_warnings: Option<&'a Value>,
        #[serde(skip_serializing_if = "Option::is_none")]
        corrections_applied: Option<&'a Value>,
    }
    let null = Value::Null;
    let ordered = Ordered {
        degree: value.get("degree").unwrap_or(&null),
        analysis: value.get("analysis").unwrap_or(&null),
        requirements: value.get("requirements").unwrap_or(&null),
        selected_plans: value.get("selected_plans").unwrap_or(&null),
        courses: value.get("courses").unwrap_or(&null),
        conversion_warnings: value.get("conversion_warnings"),
        corrections_applied: value.get("corrections_applied"),
    };
    serde_json::to_string_pretty(&ordered)
}

/// Degree-level rollup for one program, used to build a school-level report.
#[derive(Debug, Clone)]
pub struct ProgramRollup {
    /// Degree identifier.
    pub id: String,
    /// Degree/program name.
    pub name: String,
    /// Program-level tags (e.g. `["ai"]`).
    pub tags: Option<Vec<String>>,
    /// Number of plan variations analyzed.
    pub variations_run: usize,
    /// Degree-level total-complexity statistics.
    pub complexity: VariedStats,
    /// Degree-level longest-delay statistics.
    pub delay: VariedStats,
    /// Degree-level total-credits statistics.
    pub credits: VariedStats,
    /// What the complexity is made of.
    pub parts: Option<ComplexityStats>,
}

impl ProgramRollup {
    /// Build a rollup from an analyzed program + aggregator.
    #[must_use]
    pub fn from_analysis(program: &DegreeProgram, aggregator: &MetricsAggregator) -> Self {
        let stats = aggregator.degree_stats();
        Self {
            id: program.degree.degree_id(),
            name: program.degree.name.clone(),
            tags: program.degree.tags.clone(),
            variations_run: aggregator.plan_count(),
            complexity: stats.varied(&stats.total_complexity),
            delay: stats.varied(&stats.longest_delay),
            credits: stats.varied(&stats.total_credits),
            parts: stats.parts,
        }
    }
}

/// Write a school-level report aggregating the degree-level metrics of every
/// program in the school. School metrics summarize each program's median
/// values across the school.
///
/// # Errors
/// Returns an error if the file cannot be written.
pub fn export_school_report_json(
    school: &str,
    programs: &[ProgramRollup],
    out_dir: &Path,
) -> Result<PathBuf, Box<dyn Error>> {
    let program_values: Vec<Value> = programs
        .iter()
        .map(|p| {
            let mut metrics = json!({
                "complexity": p.complexity,
                "delay": p.delay,
                "credits": p.credits,
            });
            if let (Some(metrics), Ok(Value::Object(parts))) =
                (metrics.as_object_mut(), serde_json::to_value(&p.parts))
            {
                metrics.extend(parts);
            }
            json!({
                "id": p.id,
                "name": p.name,
                "tags": p.tags,
                "variations_run": p.variations_run,
                "metrics": metrics,
            })
        })
        .collect();

    let complexity_medians: Vec<f64> = programs.iter().map(|p| p.complexity.stats.median).collect();
    let delay_medians: Vec<f64> = programs.iter().map(|p| p.delay.stats.median).collect();
    let credit_medians: Vec<f64> = programs.iter().map(|p| p.credits.stats.median).collect();

    let report = json!({
        "school": school,
        "program_count": programs.len(),
        "school_metrics": {
            "complexity": aggregate(&complexity_medians),
            "delay": aggregate(&delay_medians),
            "credits": aggregate(&credit_medians),
        },
        "programs": program_values,
    });

    std::fs::create_dir_all(out_dir)?;
    let path = out_dir.join(format!("{}_school_report.json", sanitize_filename(school)));
    refuse_link(&path)?;
    std::fs::write(&path, serde_json::to_string_pretty(&report)?)?;
    Ok(path)
}

/// Summary statistics over a set of values (the per-program medians).
///
/// Returns `Null` for an empty set; otherwise the full quartile / mean /
/// standard-deviation block from [`DescriptiveStats`] (shared, correct
/// percentile median).
fn aggregate(values: &[f64]) -> Value {
    if values.is_empty() {
        return Value::Null;
    }
    let s = DescriptiveStats::from_values(values);
    json!({
        "count": s.count,
        "mean": s.mean,
        "median": s.median,
        "std_dev": s.std_dev,
        "min": s.min,
        "max": s.max,
        "q1": s.q1,
        "q3": s.q3,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::metrics::CourseMetrics;
    use crate::core::models::Degree;
    use std::collections::HashMap;

    fn f(v: &Value, key: &str) -> f64 {
        v.get(key).and_then(Value::as_f64).unwrap()
    }

    #[test]
    fn test_aggregate_empty_is_null() {
        assert_eq!(aggregate(&[]), Value::Null);
    }

    #[test]
    fn test_aggregate_forwards_descriptive_stats() {
        // Population std_dev (/n): values 2,4,4,4,5,5,7,9 -> mean 5, std_dev 2.
        let v = aggregate(&[2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0]);
        assert_eq!(v.get("count").and_then(Value::as_u64), Some(8));
        assert!((f(&v, "mean") - 5.0).abs() < 1e-9);
        assert!((f(&v, "std_dev") - 2.0).abs() < 1e-9);
        assert!((f(&v, "min") - 2.0).abs() < 1e-9);
        assert!((f(&v, "max") - 9.0).abs() < 1e-9);
        // Quartiles present (the bug-fix that the old hand-rolled version lacked).
        assert!(v.get("q1").is_some() && v.get("q3").is_some());
    }

    fn no_plans() -> crate::core::degree::SelectedPlans {
        crate::core::degree::SelectedPlans {
            shortest: None,
            longest: None,
            calc_ready_shortest: None,
            random_samples: Vec::new(),
            total_plans_seen: 0,
            calc_ready_suppressed: false,
        }
    }

    fn run_parameters() -> RunParameters<'static> {
        RunParameters {
            max_plans: 1,
            sample_count: 0,
            sampling_strategy: "shuffled",
            calc_strategy: "mean",
            ignore_duplicates: false,
            included_courses: &[],
            random_seed: None,
        }
    }

    #[test]
    fn the_report_carries_the_document_metrics_where_import_stores_them() {
        let program = sample_program();
        let value = build_degree_report(
            &program,
            &aggregator_with_two_plans(),
            &no_plans(),
            "shuffled",
            &run_parameters(),
            &DocumentMetrics::of(&program, 7),
        )
        .expect("builds");
        let stored = &value["analysis"]["metrics"]["document_metrics"];
        assert_eq!(stored["elective_min_options"], 7, "{stored}");
        assert_eq!(
            stored["stated_credits"],
            serde_json::json!(program.degree.total_credits)
        );
    }

    #[test]
    fn the_written_report_keeps_the_provenance_blocks() {
        // `report_value_to_pretty`'s struct is the report's field list, and `db import`
        // reads this file — a key missing there can never reach the database. Nothing
        // else exercises it: the CLI tests only count report files, and the fidelity
        // guard stops at `to_unified_value`, one hop short.
        let mut program = sample_program();
        program.conversion_warnings = vec!["cip_code inferred from program name".to_string()];
        program.corrections_applied = vec!["restored a truncated selection pool".to_string()];

        let value = build_degree_report(
            &program,
            &aggregator_with_two_plans(),
            &no_plans(),
            "shuffled",
            &run_parameters(),
            &DocumentMetrics::of(&program, 7),
        )
        .expect("report builds");
        let written: Value =
            serde_json::from_str(&report_value_to_pretty(&value).expect("serializes")).unwrap();

        assert_eq!(
            written["conversion_warnings"][0],
            "cip_code inferred from program name"
        );
        assert_eq!(
            written["corrections_applied"][0],
            "restored a truncated selection pool"
        );
    }

    #[test]
    fn a_report_with_no_provenance_omits_the_keys_entirely() {
        // Empty is absent, not `[]`: a reader must be able to tell "nothing was recorded"
        // from "recorded nothing".
        let value = build_degree_report(
            &sample_program(),
            &aggregator_with_two_plans(),
            &no_plans(),
            "shuffled",
            &run_parameters(),
            &DocumentMetrics::of(&sample_program(), 7),
        )
        .expect("report builds");
        let out = report_value_to_pretty(&value).expect("serializes");
        assert!(!out.contains("conversion_warnings"), "{out}");
        assert!(!out.contains("corrections_applied"), "{out}");
    }

    fn aggregator_with_two_plans() -> MetricsAggregator {
        let mut agg = MetricsAggregator::default();
        for c in [10usize, 20] {
            let mut cm = HashMap::new();
            cm.insert(
                "CS1000".to_string(),
                CourseMetrics {
                    complexity: c,
                    centrality: c / 2,
                    delay: c / 5,
                    blocking: c / 3,
                    chain_length: 1,
                },
            );
            agg.add_plan(&cm, 4.0);
        }
        agg
    }

    fn sample_program() -> DegreeProgram {
        let mut degree = Degree::new(
            "Computer Science".to_string(),
            "BS".to_string(),
            None,
            "semester".to_string(),
        );
        degree.id = Some("bs-cs".to_string());
        degree.tags = Some(vec!["ai".to_string()]);
        DegreeProgram {
            degree,
            requirements: HashMap::new(),
            courses: HashMap::new(),
            conversion_warnings: Vec::new(),
            corrections_applied: Vec::new(),
        }
    }

    /// Missing directories are created, the layout is the report's (`degree` first), and a
    /// path that cannot be written is named in the error.
    #[test]
    fn test_write_degree_report_creates_directories_and_names_a_failure() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a/b/report.json");
        let value = build_degree_report(
            &sample_program(),
            &aggregator_with_two_plans(),
            &no_plans(),
            "shuffled",
            &run_parameters(),
            &DocumentMetrics::of(&sample_program(), 7),
        )
        .unwrap();
        write_degree_report(&value, &path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("{\n  \"degree\""), "{text}");

        let blocked = path.join("under-a-file.json");
        let err = write_degree_report(&value, &blocked)
            .unwrap_err()
            .to_string();
        assert!(err.contains("report.json"), "{err}");
    }

    #[test]
    fn test_program_rollup_from_analysis_copies_identity_and_stats() {
        let rollup = ProgramRollup::from_analysis(&sample_program(), &aggregator_with_two_plans());
        assert_eq!(rollup.id, "bs-cs");
        assert_eq!(rollup.name, "Computer Science");
        assert_eq!(rollup.tags.as_deref(), Some(&["ai".to_string()][..]));
        assert_eq!(rollup.variations_run, 2);
        // per-plan total complexity = 10 then 20 -> mean 15.
        assert!((rollup.complexity.stats.mean - 15.0).abs() < 1e-9);
    }

    #[test]
    fn test_export_school_report_json_writes_sanitized_file_with_metrics() {
        let dir = tempfile::tempdir().unwrap();
        let rollups = vec![ProgramRollup::from_analysis(
            &sample_program(),
            &aggregator_with_two_plans(),
        )];
        let path = export_school_report_json("Khoury College", &rollups, dir.path()).unwrap();

        assert_eq!(
            path.file_name().unwrap().to_str().unwrap(),
            "Khoury_College_school_report.json"
        );
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(v["school"], "Khoury College");
        assert_eq!(v["program_count"], 1);
        assert!(v["school_metrics"]["complexity"].is_object());
        assert_eq!(v["programs"].as_array().unwrap().len(), 1);
        // 10 and 20: a deviation of 5 over a mean of 15.
        let complexity = &v["programs"][0]["metrics"]["complexity"];
        assert!(
            (f(complexity, "cv") - 1.0 / 3.0).abs() < 1e-9,
            "{complexity}"
        );
        assert!((f(complexity, "median") - 15.0).abs() < 1e-9);
        assert!(v["programs"][0]["metrics"]["blocking_share"]["mean"].is_f64());
    }

    #[test]
    fn test_export_school_report_json_empty_programs_null_metrics() {
        let dir = tempfile::tempdir().unwrap();
        let path = export_school_report_json("Empty School", &[], dir.path()).unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(v["program_count"], 0);
        assert!(v["school_metrics"]["complexity"].is_null());
        assert!(v["school_metrics"]["delay"].is_null());
        assert!(v["school_metrics"]["credits"].is_null());
    }
}
