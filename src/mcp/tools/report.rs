//! Degree HTML report generation tool.
//!
//! Provides the `render_degree_report` MCP tool that produces the same
//! artifacts as the CLI `degree analyze` command: the HTML report and
//! optional per-plan CSVs, JSONL summary, and index CSV. A stored program's
//! report is built from its stored run (`present`); any other degree is
//! analyzed afresh, shared with `analyze_degree` through
//! `crate::mcp::cache::cached_artifacts` ([`execute`]). Either way the result
//! goes through [`DegreeReportGenerator`].
//! `render_stored_report`'s response is built here too, from a stored run.
//!
//! Two output modes:
//!
//! - **Inline** (no `output_dir`): the HTML is returned in `html_content`.
//! - **Disk** (`output_dir` set): files are written to that directory and
//!   their absolute paths are returned. `html_content` is omitted unless the
//!   caller forces `return_html_inline=true`. CSV / JSONL / index outputs
//!   default to ON in disk mode and OFF otherwise.

use std::path::PathBuf;

use crate::core::degree::document_metrics::{DocumentMetrics, DEFAULT_ELECTIVE_MIN_OPTIONS};
use crate::core::query::graduates::{Asked, AtSchool};
use crate::core::report::degree_report::{DegreeReportContext, DegreeReportGenerator};
use crate::core::report::graduates_section::GraduatesAnswer;
use crate::core::report::plan_export::{
    export_degree_summary_jsonl, export_index_csv, export_selected_plans, sanitize_filename,
    PlanExportConfig, PlanGraphSource,
};
use crate::mcp::tools::shared::{
    deliver_output, write_output, DegreeSourceArgs, FileKind, WriteRefusal,
};
use crate::mcp::tools::view::{AnalysisView, Run};
use rmcp::schemars;
use serde::{Deserialize, Serialize};

// ============================================================================
// Request / Response types
// ============================================================================

/// Request parameters for the `render_degree_report` tool.
///
/// Takes the degree as `source` — exactly one of `degree`, `content` or `path` —
/// together with the same analysis knobs `analyze_degree` accepts. Set `output_dir` to write artifacts to disk; otherwise the
/// rendered HTML is returned inline.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct RenderDegreeReportRequest {
    /// Where the degree comes from: exactly one of `degree`, `content`, `path`.
    #[serde(flatten)]
    pub source: DegreeSourceArgs,

    /// For a stored program, its stored run or a fresh enumeration.
    #[serde(flatten)]
    pub run: crate::mcp::tools::shared::StoredRunArgs,

    /// Maximum number of plans to generate (default 500). Forwarded directly
    /// to the analysis pipeline; higher values give more accurate per-course
    /// statistics in the report but slow generation.
    #[schemars(description = "Maximum plans to generate (default 500)")]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_usize")]
    pub max_plans: Option<usize>,

    /// Comma-separated course codes that must appear in every generated plan
    /// (e.g. `"CS150B,MATH156,CS414"`). Lets the caller constrain the report
    /// to a specific track or pre-decided course set.
    #[schemars(
        description = "Comma-separated course codes that every generated plan must include (e.g. \"CS150B,MATH156,CS414\")."
    )]
    pub include_courses: Option<String>,

    /// Whether to add the graduates, and of which school.
    #[serde(flatten)]
    pub demographics: DemographicsArgs,

    /// Output directory for the HTML report and optional companion files.
    /// When omitted, no files are written — the HTML is returned inline.
    #[schemars(
        description = "Filesystem directory to write the HTML report (and optional CSV/JSONL/index files) into. When omitted, the HTML is returned inline."
    )]
    pub output_dir: Option<String>,

    /// Whether to also export per-plan CSVs (one per `selected_plans` entry).
    /// Defaults to true when `output_dir` is set; ignored otherwise.
    #[schemars(
        description = "Also write per-plan CSV files alongside the HTML report (default true when output_dir is set, ignored otherwise)."
    )]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_bool")]
    pub write_plan_csvs: Option<bool>,

    /// Whether to write the degree's one-line JSONL summary into `output_dir`.
    /// Defaults to true when `output_dir` is set; ignored otherwise.
    #[schemars(
        description = "Also write the degree's one-line JSONL summary (default true when output_dir is set, ignored otherwise)."
    )]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_bool")]
    pub write_jsonl_summary: Option<bool>,

    /// Whether to append/refresh an `index.csv` row into `output_dir`.
    /// Defaults to true when `output_dir` is set; ignored otherwise.
    #[schemars(
        description = "Also write the cross-degree index.csv row (default true when output_dir is set, ignored otherwise)."
    )]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_bool")]
    pub write_index_csv: Option<bool>,

    /// Force the HTML to be returned inline even when `output_dir` is set.
    /// Useful when a caller wants both a saved copy and the body in-response.
    /// Defaults to true when `output_dir` is unset and false otherwise.
    #[schemars(
        description = "Return the rendered HTML in the response body. Default: true when output_dir is unset, false otherwise."
    )]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_bool")]
    pub return_html_inline: Option<bool>,

    /// Replace this degree's report, plan CSVs and JSONL summary in `output_dir`.
    #[schemars(
        description = "Replace the report, plan CSVs and JSONL summary if output_dir already has them for this degree (default false)"
    )]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_bool")]
    pub overwrite: Option<bool>,
}

/// Response for `render_degree_report`.
#[derive(Debug, Serialize)]
pub struct RenderDegreeReportResponse {
    /// Whether the report was rendered successfully.
    pub success: bool,
    /// Error message when `success` is false.
    pub error: Option<String>,
    /// Why, when the cause is known: see [`crate::core::json::error_code`].
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<&'static str>,

    /// Degree identifier (slug used for file names and the index row).
    pub degree_id: Option<String>,
    /// Human-readable degree name.
    pub degree_name: Option<String>,
    /// Institution name from the parsed program.
    pub institution: Option<String>,

    /// Number of plans actually processed.
    pub plans_analyzed: usize,
    /// Upper bound on distinct plans for this YAML.
    pub population_size: usize,
    /// True when every distinct plan was analyzed.
    pub is_full_population: bool,
    /// Size of `selected_plans` after curation (typically 5–6).
    pub selected_plans_count: usize,

    /// Length of the rendered HTML in bytes (always populated; useful when
    /// callers skip `html_content`).
    pub html_bytes: usize,
    /// Full HTML report body. Present when `return_html_inline` is true.
    pub html_content: Option<String>,

    /// Absolute path to the directory where artifacts were written
    /// (`output_dir` echoed back). `None` in inline-only mode.
    pub output_dir: Option<String>,
    /// Absolute path to the rendered HTML file when written to disk.
    pub report_html_path: Option<String>,
    /// Per-plan CSV file paths (one entry per selected plan when written).
    pub plan_csv_paths: Vec<String>,
    /// Path to the JSONL summary file when written.
    pub jsonl_summary_path: Option<String>,
    /// Path to the index.csv file when written.
    pub index_csv_path: Option<String>,

    /// That the graduates in the report are those of another school than the degree's.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub demographics_warning: Option<String>,
}

// ============================================================================
// Execution
// ============================================================================

/// Execute the `render_degree_report` tool on a degree's text, analyzed afresh.
#[must_use]
pub fn execute(
    yaml_content: &str,
    max_plans: Option<usize>,
    include_courses: Option<&[String]>,
    out: &ReportOutput<'_>,
) -> RenderDegreeReportResponse {
    let artifacts = match crate::mcp::cache::cached_artifacts(
        yaml_content,
        max_plans,
        include_courses,
        None,
        None,
        None,
    ) {
        Ok(a) => a,
        Err(e) => return error_response(&e),
    };
    present(&AnalysisView::fresh(&artifacts), out)
}

/// Where `render_degree_report` puts what it renders. The default returns the HTML inline
/// and writes nothing.
#[derive(Debug, Default, Clone, Copy)]
pub struct ReportOutput<'a> {
    /// Directory to write the report and its companions into; `None` returns it inline.
    pub output_dir: Option<&'a str>,
    /// Write each selected plan's CSV (default: on in disk mode).
    pub write_plan_csvs: Option<bool>,
    /// Write the JSONL summary (default: on in disk mode).
    pub write_jsonl_summary: Option<bool>,
    /// Append to `index.csv` (default: on in disk mode).
    pub write_index_csv: Option<bool>,
    /// Return the HTML inline (default: only when not writing to disk).
    pub return_html_inline: Option<bool>,
    /// Replace an existing report.
    pub overwrite: bool,
    /// The graduates, for a section about them.
    pub graduates: Option<&'a Asked>,
}

/// Render the report for an analysis, fresh or stored, and deliver it as `out` asks.
pub(crate) fn present(
    view: &AnalysisView<'_>,
    out: &ReportOutput<'_>,
) -> RenderDegreeReportResponse {
    let graduates = out.graduates.map(|asked| &asked.answer);
    let html = match render_html(view, graduates) {
        Ok(s) => s,
        Err(e) => return error_response(&format!("Failed to render report: {e}")),
    };

    let write_disk = out.output_dir.is_some();
    // Disk mode defaults: every companion file ON; inline HTML OFF (caller
    // opts back in). Inline mode defaults: companions ignored, HTML returned.
    let inline_html = out.return_html_inline.unwrap_or(!write_disk);
    let write_csvs = out.write_plan_csvs.unwrap_or(write_disk);
    let write_jsonl = out.write_jsonl_summary.unwrap_or(write_disk);
    let write_index = out.write_index_csv.unwrap_or(write_disk);

    let mut paths = WrittenPaths::default();
    if let Some(dir) = out.output_dir {
        if let Err(e) = write_artifacts_to_disk(
            dir,
            &html,
            view,
            Companions {
                csvs: write_csvs,
                jsonl: write_jsonl,
                index: write_index,
            },
            out.overwrite,
            &mut paths,
        ) {
            return RenderDegreeReportResponse {
                code: Some(e.code),
                ..error_response(&e.message)
            };
        }
    }

    let html_bytes = html.len();
    RenderDegreeReportResponse {
        success: true,
        error: None,
        code: None,
        degree_id: Some(view.program.degree.degree_id()),
        degree_name: Some(view.program.degree.name.clone()),
        institution: view.program.degree.institution.clone(),
        plans_analyzed: view.plans_analyzed(),
        population_size: view.population_size(),
        is_full_population: view.is_full_population(),
        selected_plans_count: view.selected.total_count(),
        html_bytes,
        html_content: if inline_html { Some(html) } else { None },
        output_dir: out.output_dir.map(str::to_string),
        report_html_path: paths.report_html,
        plan_csv_paths: paths.plan_csvs,
        jsonl_summary_path: paths.jsonl_summary,
        index_csv_path: paths.index_csv,
        demographics_warning: out.graduates.and_then(|asked| asked.warning.clone()),
    }
}

/// [`present`], serialized as JSON.
pub(crate) fn present_json(view: &AnalysisView<'_>, out: &ReportOutput<'_>) -> String {
    crate::core::json::to_json_pretty(&present(view, out))
}

/// [`execute`], serialized as JSON.
#[must_use]
pub fn execute_json(
    yaml_content: &str,
    max_plans: Option<usize>,
    include_courses: Option<&[String]>,
    out: &ReportOutput<'_>,
) -> String {
    crate::core::json::to_json_pretty(&execute(yaml_content, max_plans, include_courses, out))
}

// ============================================================================
// Stored report
// ============================================================================

/// Whether a report has a section about the graduates.
#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub struct DemographicsArgs {
    /// Add who graduates from the program, compared with the whole school.
    #[schemars(
        description = "Add a section about who graduates from the program compared with the whole school, from the IPEDS completions in the database (default false)"
    )]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_bool")]
    pub include_demographics: Option<bool>,

    /// The IPEDS code of the school, for a degree that names none or to look at another.
    #[schemars(
        description = "With include_demographics: the school's IPEDS unitid. Default: the degree's own. search_institutions finds one."
    )]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_i32")]
    pub demographics_unitid: Option<i32>,
}

impl DemographicsArgs {
    /// `None` for a report without the section, else the school asked for.
    ///
    /// # Errors
    /// The payload for a school without the section it is for.
    pub fn wanted(&self) -> Result<Option<AtSchool>, String> {
        match (self.include_demographics, self.demographics_unitid) {
            (Some(true), school) => Ok(Some(school.map_or(AtSchool::Own, AtSchool::Code))),
            (_, None) => Ok(None),
            (_, Some(_)) => Err(crate::core::json::bad_arguments(
                "demographics_unitid is the school of the section about graduates; pass \
                 include_demographics=true to have it",
            )),
        }
    }
}

/// Request parameters for `render_stored_report`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct RenderStoredReportRequest {
    /// The stored program: its `program_key`, or a `degree_id` that names one program.
    #[schemars(
        description = "Stored program: its program_key, or a degree_id that names one program (search_degrees lists both)"
    )]
    pub degree: String,

    /// The analysed variant to report on. Omit for the newest run of any variant.
    #[schemars(
        description = "Variant to report on: \"full\" or \"trimmed\". Omit for the newest run of any variant."
    )]
    pub variant: Option<String>,

    /// Whether to add the graduates, and of which school.
    #[serde(flatten)]
    pub demographics: DemographicsArgs,

    /// File to write the HTML to. When omitted the HTML is returned inline.
    #[schemars(
        description = "The .html file to write the report to; parent directories are created. When omitted, the HTML is returned inline."
    )]
    pub output_path: Option<String>,

    /// Replace `output_path` when it already exists.
    #[schemars(description = "Replace output_path if it already exists (default false)")]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_bool")]
    pub overwrite: Option<bool>,
}

/// The `render_stored_report` response, with the HTML inline or written to `output_path`.
///
/// Carries the run the report was built from. A failure to write `output_path` — including
/// an existing file without `overwrite` — comes back as an `{"error": ...}` payload.
#[must_use]
pub fn stored_report_json(
    rendered: &crate::core::query::report_source::RenderedReport,
    output_path: Option<&str>,
    overwrite: bool,
) -> String {
    let run = &rendered.run;
    let mut body = serde_json::json!({
        "success": true,
        "degree_name": rendered.degree_name,
        "run": {
            "run_key": run.run_key,
            "variant": run.variant,
            "created_at": run.created_at,
            "analyzer_version": run.analyzer_version,
            "variations_run": run.variations_run,
        },
    });
    if let Some(warning) = &rendered.demographics_warning {
        body["demographics_warning"] = warning.as_str().into();
    }
    let delivered = deliver_output(
        rendered.html.clone(),
        output_path,
        overwrite,
        FileKind::Html,
    );
    match delivered {
        Ok((Some(html), _)) => body["html_content"] = html.into(),
        Ok((None, Some(path))) => body["report_html_path"] = path.into(),
        Ok((None, None)) => {}
        Err(refusal) => return refusal.to_json(),
    }
    crate::core::json::to_json_pretty(&body)
}

// ============================================================================
// Helpers
// ============================================================================

#[derive(Default)]
struct WrittenPaths {
    report_html: Option<String>,
    plan_csvs: Vec<String>,
    jsonl_summary: Option<String>,
    index_csv: Option<String>,
}

/// The report page. For a stored run this is the page `db report` renders with its usual
/// settings: the same template, fed the same school and equivalences (`build_report_inputs`).
fn render_html(
    view: &AnalysisView<'_>,
    graduates: Option<&GraduatesAnswer>,
) -> Result<String, Box<dyn std::error::Error>> {
    let document = DocumentMetrics::of(view.program, DEFAULT_ELECTIVE_MIN_OPTIONS);
    let mut ctx = DegreeReportContext::new(
        view.school,
        view.program,
        &document,
        view.stats,
        view.selected,
        view.equivalences,
    )
    .with_graduates(graduates);
    if let Run::Stored { run, .. } = view.run {
        ctx = ctx.of_stored_run(run.analyzer_version.as_deref());
    }
    DegreeReportGenerator::new().render(&ctx)
}

/// Which companion files disk mode writes beside the report.
#[derive(Debug, Clone, Copy)]
struct Companions {
    csvs: bool,
    jsonl: bool,
    index: bool,
}

/// Write the HTML + optional companion artifacts into `output_dir`. The
/// directory is created if it does not already exist.
///
/// Without `overwrite` nothing is written when any of this degree's files is there: they are
/// one run's, and half of a new run beside half of an old one describes neither. `index.csv`
/// is not among them; it lists every degree and is only appended to.
fn write_artifacts_to_disk(
    output_dir: &str,
    html: &str,
    view: &AnalysisView<'_>,
    companions: Companions,
    overwrite: bool,
    out: &mut WrittenPaths,
) -> Result<(), WriteRefusal> {
    let Companions {
        csvs: write_csvs,
        jsonl: write_jsonl,
        index: write_index,
    } = companions;
    let dir = PathBuf::from(output_dir);
    let degree_id = view.program.degree.degree_id();
    // The id is the degree's own text: a separator in it would lead out of `output_dir`.
    let html_filename = crate::core::report::report_file_name(&degree_id.replace(['/', '\\'], "_"));
    let html_path = dir.join(html_filename);
    let plans_dir = dir.join("plans");
    // As `export_selected_plans` and `export_degree_summary_jsonl` name them.
    let file_id = sanitize_filename(&degree_id);
    let plan_csvs = plans_dir.join(&file_id);
    let summary = dir.join(format!("{file_id}_summary.jsonl"));

    if !overwrite {
        let taken = [
            (true, &html_path),
            (write_csvs, &plan_csvs),
            (write_jsonl, &summary),
        ]
        .into_iter()
        // Not `exists`, which says no to a dangling link that writing would follow.
        .find(|(written, path)| *written && path.symlink_metadata().is_ok());
        if let Some((_, path)) = taken {
            return Err(WriteRefusal::exists(path.display()));
        }
    }
    let failed = |e: Box<dyn std::error::Error>| {
        WriteRefusal::failed(format!("cannot write the files beside the report: {e}"))
    };

    write_output(
        &html_path.to_string_lossy(),
        html,
        overwrite,
        FileKind::Html,
    )?;
    out.report_html = Some(html_path.to_string_lossy().into_owned());

    if write_csvs {
        let cfg = PlanExportConfig {
            base_dir: plans_dir.to_string_lossy().into_owned(),
            create_dirs: true,
        };
        let fresh = view.fresh_run();
        let graph = PlanGraphSource {
            graph: view.graph,
            equivalences: view.equivalences,
            include_courses: fresh.map_or(&[], |run| &run.gen_config.include_courses),
        };
        let degree = &view.program.degree;
        let csvs = export_selected_plans(view.school, degree, view.selected, graph, &cfg)
            .map_err(failed)?;
        out.plan_csvs = csvs;
    }

    if write_jsonl {
        let path = export_degree_summary_jsonl(
            view.school,
            &view.program.degree,
            view.stats,
            view.selected,
            &dir,
        )
        .map_err(failed)?;
        out.jsonl_summary = Some(path.to_string_lossy().into_owned());
    }

    if write_index {
        let path = export_index_csv(
            view.school,
            &view.program.degree,
            view.stats,
            view.selected,
            &dir,
        )
        .map_err(failed)?;
        out.index_csv = Some(path.to_string_lossy().into_owned());
    }

    Ok(())
}

fn error_response(error: &str) -> RenderDegreeReportResponse {
    RenderDegreeReportResponse {
        success: false,
        error: Some(error.to_string()),
        code: None,
        degree_id: None,
        degree_name: None,
        institution: None,
        plans_analyzed: 0,
        population_size: 0,
        is_full_population: false,
        selected_plans_count: 0,
        html_bytes: 0,
        html_content: None,
        output_dir: None,
        report_html_path: None,
        plan_csv_paths: Vec::new(),
        jsonl_summary_path: None,
        index_csv_path: None,
        demographics_warning: None,
    }
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    const TEST_YAML: &str = r#"
degree:
  id: test-degree
  institution: Test University
  program: Test Program
  total_credits: 16
  gpa_minimum: 2.0
  major_subjects: ["CS"]

requirements:
  intro:
    name: Introduction
    type: all
    category: major
    courses:
      - CS101
      - CS201

courses:
  CS101:
    title: Intro to CS
    prefix: CS
    number: "101"
    credits: 4
  CS201:
    title: Data Structures
    prefix: CS
    number: "201"
    credits: 4
    prerequisites_raw: "CS101"
"#;

    #[test]
    fn test_inline_mode_returns_html_body() {
        let response = execute(TEST_YAML, Some(10), None, &ReportOutput::default());
        assert!(response.success, "error: {:?}", response.error);
        let html = response
            .html_content
            .as_deref()
            .expect("inline mode must return html_content");
        assert!(html.starts_with("<!DOCTYPE html>"));
        assert!(html.contains("Test Program"));
        assert_eq!(response.html_bytes, html.len());
        assert!(response.report_html_path.is_none());
        crate::test_util::assert_empty(&response.plan_csv_paths);
        assert_eq!(response.degree_id.as_deref(), Some("test-degree"));
    }

    #[test]
    fn test_parse_error_response_carries_error_message() {
        let response = execute(
            "not: valid: yaml: {{",
            Some(10),
            None,
            &ReportOutput::default(),
        );
        assert!(!response.success);
        assert!(response.error.is_some());
        assert!(response.html_content.is_none());
        assert_eq!(response.html_bytes, 0);
    }

    #[test]
    fn test_output_dir_writes_files_and_omits_inline_html_by_default() {
        // Use a unique temp dir so concurrent test runs don't collide.
        use std::time::{SystemTime, UNIX_EPOCH};
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir =
            std::env::temp_dir().join(format!("nuanalytics-report-{}-{nanos}", std::process::id()));
        let dir_str = dir.to_string_lossy().into_owned();

        let response = execute(
            TEST_YAML,
            Some(10),
            None,
            &ReportOutput {
                output_dir: Some(&dir_str),
                ..Default::default()
            },
        );
        assert!(response.success, "error: {:?}", response.error);
        // Disk-mode default: HTML written, not echoed back inline.
        assert!(response.html_content.is_none());
        let html_path = response
            .report_html_path
            .as_deref()
            .expect("disk mode must write the HTML report");
        assert!(std::path::Path::new(html_path).exists(), "{html_path}");
        // Companions default to ON in disk mode.
        assert!(
            !response.plan_csv_paths.is_empty(),
            "expected at least one plan CSV"
        );
        for csv in &response.plan_csv_paths {
            assert!(std::path::Path::new(csv).exists(), "{csv}");
        }
        assert!(response.jsonl_summary_path.is_some());
        assert!(response.index_csv_path.is_some());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn test_output_dir_with_return_html_inline_keeps_both() {
        // Caller opts back into the inline HTML even though disk mode is on.
        use std::time::{SystemTime, UNIX_EPOCH};
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "nuanalytics-report-both-{}-{nanos}",
            std::process::id()
        ));
        let dir_str = dir.to_string_lossy().into_owned();

        let response = execute(
            TEST_YAML,
            Some(10),
            None,
            &ReportOutput {
                output_dir: Some(&dir_str),
                write_plan_csvs: Some(false),
                write_jsonl_summary: Some(false),
                write_index_csv: Some(false),
                return_html_inline: Some(true),
                ..Default::default()
            },
        );
        assert!(response.success);
        assert!(
            response.html_content.is_some(),
            "return_html_inline=true must keep the body"
        );
        assert!(response.report_html_path.is_some());
        crate::test_util::assert_empty(&response.plan_csv_paths);
        assert!(response.jsonl_summary_path.is_none());
        assert!(response.index_csv_path.is_none());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn test_execute_json_serializes_response_with_expected_keys() {
        let json = execute_json(TEST_YAML, Some(10), None, &ReportOutput::default());
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed["success"].as_bool(), Some(true));
        assert!(parsed["html_content"].is_string());
        assert!(parsed["html_bytes"].as_u64().is_some());
        assert!(parsed["selected_plans_count"].as_u64().unwrap() > 0);
    }

    /// Build a unique tmp path so concurrent test runs don't collide.
    fn unique_tmp_path(prefix: &str) -> std::path::PathBuf {
        use std::time::{SystemTime, UNIX_EPOCH};
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        std::env::temp_dir().join(format!("{prefix}-{}-{nanos}", std::process::id()))
    }

    #[test]
    fn test_output_dir_pointing_at_file_surfaces_write_error() {
        // create_dir_all should reject the file → execute returns an error
        // response rather than panicking or silently dropping work.
        let file_path = unique_tmp_path("nuanalytics-report-is-file");
        std::fs::write(&file_path, "not a directory").expect("create temp file");
        let response = execute(
            TEST_YAML,
            Some(10),
            None,
            &ReportOutput {
                output_dir: Some(file_path.to_str().unwrap()),
                ..Default::default()
            },
        );
        assert!(!response.success);
        assert_eq!(response.code, Some("write_failed"));
        let err = response.error.expect("error must be populated");
        assert!(
            err.contains("cannot create"),
            "error message should identify the failed operation, got: {err}"
        );
        assert!(response.html_content.is_none());
        assert!(response.report_html_path.is_none());

        std::fs::remove_file(&file_path).ok();
    }

    #[test]
    fn test_output_dir_with_all_companions_off_writes_only_html_no_inline_body() {
        // The opposite of test_output_dir_with_return_html_inline_keeps_both:
        // companions explicitly disabled, return_html_inline=false. Expect a
        // single HTML file on disk and a response without html_content.
        let dir = unique_tmp_path("nuanalytics-report-html-only");
        let dir_str = dir.to_string_lossy().into_owned();

        let response = execute(
            TEST_YAML,
            Some(10),
            None,
            &ReportOutput {
                output_dir: Some(&dir_str),
                write_plan_csvs: Some(false),
                write_jsonl_summary: Some(false),
                write_index_csv: Some(false),
                return_html_inline: Some(false),
                ..Default::default()
            },
        );
        assert!(response.success, "error: {:?}", response.error);
        assert!(
            response.html_content.is_none(),
            "return_html_inline=false must suppress the response body"
        );
        let html_path = response
            .report_html_path
            .as_deref()
            .expect("HTML must still be written to disk");
        assert!(std::path::Path::new(html_path).exists(), "{html_path}");
        crate::test_util::assert_empty(&response.plan_csv_paths);
        assert!(response.jsonl_summary_path.is_none());
        assert!(response.index_csv_path.is_none());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn test_output_dir_replaces_an_existing_report_only_with_overwrite() {
        let dir = unique_tmp_path("nuanalytics-report-overwrite");
        let dir_str = dir.to_string_lossy().into_owned();
        let run = |overwrite: bool| {
            execute(
                TEST_YAML,
                Some(10),
                None,
                &ReportOutput {
                    output_dir: Some(&dir_str),
                    write_plan_csvs: Some(false),
                    write_jsonl_summary: Some(false),
                    write_index_csv: Some(false),
                    overwrite,
                    ..Default::default()
                },
            )
        };
        let first = run(false);
        assert!(first.success, "error: {:?}", first.error);
        let html_path = first.report_html_path.expect("written");
        std::fs::write(&html_path, "previous run").expect("mark");

        let refused = run(false);
        assert!(!refused.success, "replaced without overwrite=true");
        assert_eq!(refused.code, Some("bad_arguments"));
        assert!(
            refused
                .error
                .as_deref()
                .is_some_and(|e| e.contains("overwrite=true")),
            "{:?}",
            refused.error
        );
        assert_eq!(std::fs::read_to_string(&html_path).unwrap(), "previous run");

        assert!(run(true).success);
        assert_ne!(std::fs::read_to_string(&html_path).unwrap(), "previous run");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The report is not the only file of a run: each one alone is enough to refuse, and a
    /// refusal leaves the directory as it was.
    #[test]
    fn plan_csvs_and_summary_are_replaced_only_with_overwrite() {
        let dir = tempfile::tempdir().expect("tempdir");
        let run = |overwrite: bool| {
            execute(
                TEST_YAML,
                Some(10),
                None,
                &ReportOutput {
                    output_dir: dir.path().to_str(),
                    overwrite,
                    ..Default::default()
                },
            )
        };
        let first = run(false);
        assert!(first.success, "error: {:?}", first.error);
        let html = first.report_html_path.expect("report");
        let companions = [
            first.jsonl_summary_path.expect("summary"),
            first.plan_csv_paths[0].clone(),
        ];
        for kept in &companions {
            // Only this file of the earlier run is left.
            for path in companions.iter().chain([&html]) {
                std::fs::remove_file(path).ok();
            }
            std::fs::remove_dir_all(dir.path().join("plans")).ok();
            std::fs::create_dir_all(Path::new(kept).parent().unwrap()).unwrap();
            std::fs::write(kept, "previous run").unwrap();

            let refused = run(false);
            assert_eq!(refused.code, Some("bad_arguments"), "{kept}: {refused:?}");
            assert_eq!(std::fs::read_to_string(kept).unwrap(), "previous run");
            assert!(!Path::new(&html).exists(), "{kept}: half a run was written");

            assert!(run(true).success);
            assert_ne!(std::fs::read_to_string(kept).unwrap(), "previous run");
        }
    }

    /// The file name comes from the degree's own id, which is text someone else may have
    /// written: it must not lead out of the directory the caller named.
    #[test]
    fn a_degree_id_with_separators_stays_in_the_output_dir() {
        let dir = tempfile::tempdir().expect("tempdir");
        let out = dir.path().join("a/b");
        let yaml = TEST_YAML.replace("id: test-degree", "id: ../../escaped");
        let response = execute(
            &yaml,
            Some(10),
            None,
            &ReportOutput {
                output_dir: out.to_str(),
                ..Default::default()
            },
        );
        assert!(response.success, "error: {:?}", response.error);
        let written: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(
            written,
            ["a"],
            "something was written outside {}",
            out.display()
        );
        assert!(Path::new(&response.report_html_path.unwrap()).starts_with(&out));
    }

    fn rendered() -> crate::core::query::report_source::RenderedReport {
        use crate::core::query::report_source::{RenderedReport, StoredRun};
        RenderedReport {
            program_key: "prog:1|x".into(),
            degree_name: "BS Test".into(),
            run: StoredRun {
                run_key: "run_1".into(),
                variant: "full".into(),
                created_at: Some("2026-09-29".into()),
                analyzer_version: Some("0.5.4".into()),
                variations_run: Some(12),
                max_plans: Some(1000),
                random_seed: Some("42".into()),
            },
            html: "<!DOCTYPE html><p>ʻāina</p>".into(),
            demographics_warning: None,
        }
    }

    #[test]
    fn the_school_of_the_graduates_is_the_own_unless_another_is_given() {
        let of = |include_demographics, demographics_unitid| DemographicsArgs {
            include_demographics,
            demographics_unitid,
        };
        assert_eq!(of(Some(true), None).wanted(), Ok(Some(AtSchool::Own)));
        assert_eq!(
            of(Some(true), Some(5)).wanted(),
            Ok(Some(AtSchool::Code(5)))
        );
        assert_eq!(of(None, None).wanted(), Ok(None));
        assert!(of(Some(false), Some(5)).wanted().is_err());
    }

    #[test]
    fn a_stored_report_says_whose_graduates_it_has() {
        let mut report = rendered();
        let said = |report: &_| {
            let said = stored_report_json(report, None, false);
            serde_json::from_str::<serde_json::Value>(&said).unwrap()
        };
        assert!(said(&report).get("demographics_warning").is_none());
        report.demographics_warning = Some("another school".into());
        assert_eq!(said(&report)["demographics_warning"], "another school");
    }

    #[test]
    fn test_stored_report_json_inline_writes_or_refuses() {
        let report = rendered();

        let inline: serde_json::Value =
            serde_json::from_str(&stored_report_json(&report, None, false)).unwrap();
        assert_eq!(inline["html_content"], report.html.as_str());
        assert!(inline.get("report_html_path").is_none());
        assert_eq!(inline["run"]["variant"], "full");
        assert_eq!(inline["run"]["variations_run"], 12);

        let dir = std::env::temp_dir().join(format!("nuanalytics-stored-{}", std::process::id()));
        let path = dir.join("nested/report.html");
        let path_str = path.to_string_lossy().into_owned();
        let written: serde_json::Value =
            serde_json::from_str(&stored_report_json(&report, Some(&path_str), false)).unwrap();
        assert_eq!(written["report_html_path"], path_str.as_str());
        assert!(
            written.get("html_content").is_none(),
            "file mode must not inline"
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), report.html);

        let refused: serde_json::Value =
            serde_json::from_str(&stored_report_json(&report, Some(&path_str), false)).unwrap();
        assert_eq!(refused["code"], "bad_arguments");
        assert!(refused["error"]
            .as_str()
            .unwrap()
            .contains("overwrite=true"));

        let replaced: serde_json::Value =
            serde_json::from_str(&stored_report_json(&report, Some(&path_str), true)).unwrap();
        assert_eq!(replaced["success"], true);

        std::fs::remove_dir_all(&dir).ok();
    }
}
