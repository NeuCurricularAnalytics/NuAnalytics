//! Integration tests for the `render_degree_report` MCP tool.
//!
//! Drives the real CSU sample through the tool's `execute_json` entry point
//! and asserts the resulting HTML matches the structure the browser-facing
//! pieces depend on (tab strip + per-plan panels + collapsible sections).

use nu_analytics::mcp::tools::report;

use super::degree_fixtures::CSU_CALC_READY;

const CSU_SAMPLE: &str = "samples/degrees/csu-cs-bscs-general.yaml";

fn read_csu() -> String {
    std::fs::read_to_string(CSU_SAMPLE)
        .unwrap_or_else(|e| panic!("failed to read {CSU_SAMPLE}: {e}"))
}

#[test]
fn report_tool_returns_inline_html_for_csu_sample() {
    let yaml = read_csu();
    let json = report::execute_json(&yaml, Some(200), None, &report::ReportOutput::default());
    let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();

    assert_eq!(parsed["success"].as_bool(), Some(true));
    let html = parsed["html_content"]
        .as_str()
        .expect("inline mode must return html_content");

    assert!(html.starts_with("<!DOCTYPE html>"));
    // Tab strip + at least the three named selected plans.
    assert!(html.contains("class=\"tab-strip\""));
    assert!(html.contains(">Shortest Path</button>") || html.contains(">Shortest Path<"));
    assert!(html.contains(">Longest Path<"));
    // Collapsible report sections wrapped in <details class="report-section">.
    assert!(html.contains("details class=\"report-section\""));
    // Library bundled exactly once (render_without_library reuse for tab 2+).
    assert_eq!(
        html.matches("window.nuGraphs =").count(),
        1,
        "GRAPH_VANILLA_JS library must be inlined exactly once"
    );
}

/// The page as a reader gets it, with the figures that issues 42 to 48 give for this degree. A
/// chart that is made and not put on the page, or put in another place, fails here.
#[test]
fn the_page_has_every_chart_and_card_with_the_figures_of_the_issues() {
    let (name, document) = CSU_CALC_READY
        .iter()
        .find(|(name, _)| name.starts_with("artificial intelligence"))
        .expect("the AI concentration");
    let json = report::execute_json(document, Some(200), None, &report::ReportOutput::default());
    let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
    let html = parsed["html_content"].as_str().expect(name);

    let in_order = [
        "<h2>Degree Statistics</h2>",
        ">Complexity (Median)<",
        "Coefficient of variation: ",
        ">Elective share<",
        ">Choice in the major<",
        ">about 64 million ways<",
        ">Usable choice<",
        ">about 6.1 million ways<",
        ">9.5% of the ways on paper<",
        "<h2>Choice and Credits</h2>",
        "<h3>The major takes ",
        " of the degree is elective, and ",
        " credits leave nothing to choose, and ",
        "<h3>Free electives take ",
        "<h3>The major can be filled in about 64 million ways (25.9 bits)</h3>",
        "<h3>About 6.1 million of 64 million ways need no extra course (9.5%)</h3>",
        "<summary aria-label=\"The options that do not always work (17): About 6.1 million",
        "<h2>Metric Distributions</h2>",
        "<h3>A student&#39;s choices change ",
        "<h3>Blocking is ",
        "<h2>Per-Course Statistics</h2>",
        "<h2>Plans</h2>",
        ">Blocking Share<",
    ];
    let mut from = 0;
    for part in in_order {
        let place = html[from..].find(part);
        from += place.unwrap_or_else(|| panic!("{part} is missing, or not in its place"));
    }
    // Everything that is closed opens for printing.
    assert!(html.contains("querySelectorAll('details.report-section, details.chart-numbers')"));
}

#[test]
fn report_tool_writes_companion_files_to_output_dir() {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let dir = std::env::temp_dir().join(format!(
        "nuanalytics-report-csu-{}-{nanos}",
        std::process::id()
    ));
    let dir_str = dir.to_string_lossy().into_owned();

    let yaml = read_csu();
    let json = report::execute_json(
        &yaml,
        Some(200),
        None,
        // Disk mode's defaults: every companion file on, no inline HTML. A fresh
        // directory, so nothing to overwrite.
        &report::ReportOutput {
            output_dir: Some(&dir_str),
            ..Default::default()
        },
    );
    let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed["success"].as_bool(), Some(true));
    assert!(parsed["html_content"].is_null());

    let html_path = parsed["report_html_path"]
        .as_str()
        .expect("disk mode must populate report_html_path");
    assert!(std::path::Path::new(html_path).exists(), "{html_path}");

    let csvs = parsed["plan_csv_paths"]
        .as_array()
        .expect("plan_csv_paths must be an array");
    assert!(!csvs.is_empty(), "expected at least one per-plan CSV");
    for csv in csvs {
        let path = csv.as_str().unwrap();
        assert!(std::path::Path::new(path).exists(), "{path}");
    }

    let jsonl_path = parsed["jsonl_summary_path"]
        .as_str()
        .expect("disk mode must populate jsonl_summary_path");
    assert!(std::path::Path::new(jsonl_path).exists());

    let index_path = parsed["index_csv_path"]
        .as_str()
        .expect("disk mode must populate index_csv_path");
    assert!(std::path::Path::new(index_path).exists());

    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn bundled_sample_key_is_accepted_as_degree_id() {
    // P0 sample-key resolution: list_sample_degrees advertises three short
    // keys (csu, neu-khoury, uhm); each must resolve via the layered lookup
    // so analyze-style tools can address them without going through the DB.
    let key = nu_analytics::mcp::tools::samples::yaml_for_key("csu")
        .expect("csu sample key must resolve to embedded YAML");
    assert!(key.contains("Colorado State University"));
    assert!(nu_analytics::mcp::tools::samples::yaml_for_key("neu-khoury").is_some());
    assert!(nu_analytics::mcp::tools::samples::yaml_for_key("uhm").is_some());
    assert!(nu_analytics::mcp::tools::samples::yaml_for_key("nope").is_none());
}

#[test]
fn report_tool_honours_include_courses_constraint() {
    let yaml = read_csu();
    // Force every generated plan to include CS370 (CSU's OS course). The HTML
    // for the Shortest Path tab should then mention CS370 somewhere in its
    // term-schedule cards.
    let json = report::execute_json(
        &yaml,
        Some(50),
        Some(&["CS370".to_string()]),
        &report::ReportOutput::default(),
    );
    let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(parsed["success"].as_bool(), Some(true));
    let html = parsed["html_content"].as_str().unwrap();
    assert!(
        html.contains("CS370"),
        "include_courses=CS370 must force the course into every plan"
    );
}
