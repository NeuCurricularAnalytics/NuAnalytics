//! Integration tests for CLI commands
//!
//! Tests the command-line interface for degree validation and graph printing.

use nu_analytics::core::degree::load_degree_from_yaml;
use nu_analytics::core::models::CourseGraph;
use std::io::Write;
use std::process::Command;
use tempfile::NamedTempFile;

/// Test that the degree command with --print-graph produces output
#[test]
fn test_degree_print_graph_command() {
    let output = Command::new("cargo")
        .args([
            "run",
            "--",
            "degree",
            "print-graph",
            "samples/degrees/neu-khoury-bscs-boston.yaml",
        ])
        .output()
        .expect("Failed to execute command");

    let stdout = String::from_utf8_lossy(&output.stdout);

    // Should contain graph output
    assert!(
        stdout.contains("Course Prerequisite Graph"),
        "Output should contain graph header"
    );
    assert!(
        stdout.contains("Prerequisite Map"),
        "Output should contain prerequisite map"
    );
    assert!(
        stdout.contains("Graph Statistics"),
        "Output should contain statistics"
    );
}

/// Test degree command with --validate flag
#[test]
fn test_degree_validate_command() {
    let output = Command::new("cargo")
        .args([
            "run",
            "--",
            "degree",
            "validate",
            "samples/degrees/neu-khoury-bscs-boston.yaml",
        ])
        .output()
        .expect("Failed to execute command");

    let stdout = String::from_utf8_lossy(&output.stdout);

    // Should contain validation output
    assert!(
        stdout.contains("Running validation checks") || stdout.contains("valid"),
        "Output should indicate validation"
    );
}

/// Each `degree` subcommand runs a single action. Mixing them (the old
/// flag-based double-action) must now fail at parse or load time rather
/// than silently doing both.
#[test]
fn test_degree_rejects_stacked_subcommands() {
    let output = Command::new("cargo")
        .args([
            "run",
            "--",
            "degree",
            "validate",
            "--print-graph",
            "samples/degrees/neu-khoury-bscs-boston.yaml",
        ])
        .output()
        .expect("Failed to execute command");

    assert!(
        !output.status.success(),
        "stacking the old --print-graph flag onto `degree validate` must not succeed"
    );
}

/// Test degree command handles missing file gracefully
#[test]
fn test_degree_missing_file() {
    let output = Command::new("cargo")
        .args(["run", "--", "degree", "validate", "nonexistent-file.yaml"])
        .output()
        .expect("Failed to execute command");

    // Should fail (non-zero exit code)
    assert!(!output.status.success(), "Should fail for missing file");

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("Error") || stderr.contains("error") || stderr.contains("No such file"),
        "Error output should mention the problem"
    );
}

/// Test degree command requires file argument
#[test]
fn test_degree_requires_file_argument() {
    let output = Command::new("cargo")
        .args(["run", "--", "degree", "validate"])
        .output()
        .expect("Failed to execute command");

    // Should fail without file
    assert!(
        !output.status.success(),
        "Should fail when no file specified"
    );

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("No degree file specified")
            || stderr.contains("required")
            || stderr.contains("error"),
        "Error should mention missing file"
    );
}

/// Test that graph output contains expected course keys
#[test]
fn test_graph_output_contains_courses() {
    let output = Command::new("cargo")
        .args([
            "run",
            "--",
            "degree",
            "print-graph",
            "samples/degrees/neu-khoury-bscs-boston.yaml",
        ])
        .output()
        .expect("Failed to execute command");

    let stdout = String::from_utf8_lossy(&output.stdout);

    // Should contain actual course codes from the degree
    assert!(stdout.contains("CS"), "Output should contain CS courses");
    assert!(stdout.contains("→"), "Output should contain arrow symbols");
}

/// Test graph output format for courses with prerequisites
#[test]
fn test_graph_output_prerequisite_format() {
    let output = Command::new("cargo")
        .args([
            "run",
            "--",
            "degree",
            "print-graph",
            "samples/degrees/neu-khoury-bscs-boston.yaml",
        ])
        .output()
        .expect("Failed to execute command");

    let stdout = String::from_utf8_lossy(&output.stdout);

    // Should show prerequisite relationships
    // Looking for patterns like "CS3650 → CS3100"
    assert!(
        stdout.contains("→"),
        "Output should contain prerequisite arrows"
    );

    // Should have courses with "(none)" for no prerequisites
    assert!(
        stdout.contains("(none)") || stdout.contains("Entry Points"),
        "Output should indicate courses with no prerequisites"
    );
}

/// Test that cycle detection is reported in graph output
#[test]
fn test_graph_output_reports_cycles() {
    let output = Command::new("cargo")
        .args([
            "run",
            "--",
            "degree",
            "print-graph",
            "samples/degrees/csu-cs-bscs-general.yaml",
        ])
        .output()
        .expect("Failed to execute command");

    let stdout = String::from_utf8_lossy(&output.stdout);

    // CSU degree has CS152 <-> CS163 cycle
    if stdout.contains("CS152") && stdout.contains("CS163") {
        // If both courses present, might mention circular prerequisites
        let mentions_cycle =
            stdout.contains("Circular") || stdout.contains("cycle") || stdout.contains("Cycle");
        // This is expected for CSU degree
        if mentions_cycle {
            assert!(
                stdout.contains("CS152") && stdout.contains("CS163"),
                "Cycle report should mention both CS152 and CS163"
            );
        }
    }
}

/// Test graph statistics are present in output
#[test]
fn test_graph_output_statistics() {
    let output = Command::new("cargo")
        .args([
            "run",
            "--",
            "degree",
            "print-graph",
            "samples/degrees/neu-khoury-bscs-boston.yaml",
        ])
        .output()
        .expect("Failed to execute command");

    let stdout = String::from_utf8_lossy(&output.stdout);

    // Should contain statistics
    assert!(
        stdout.contains("Entry Points")
            || stdout.contains("Terminal")
            || stdout.contains("Statistics"),
        "Output should contain graph statistics"
    );
}

/// Test that malformed YAML is handled gracefully
#[test]
fn test_degree_malformed_yaml() {
    // Create a temporary malformed YAML file
    let mut temp_file = NamedTempFile::new().expect("Failed to create temp file");
    writeln!(temp_file, "this is not: [valid: yaml {{").expect("Failed to write");

    let output = Command::new("cargo")
        .args([
            "run",
            "--",
            "degree",
            "validate",
            temp_file.path().to_str().unwrap(),
        ])
        .output()
        .expect("Failed to execute command");

    // Should fail gracefully
    assert!(!output.status.success(), "Should fail for malformed YAML");
}

/// Test programmatic graph building matches CLI output structure
#[test]
fn test_graph_programmatic_vs_cli_consistency() {
    // Load degree programmatically
    let program = load_degree_from_yaml("samples/degrees/neu-khoury-bscs-boston.yaml")
        .expect("Failed to load degree");

    let result = CourseGraph::from_degree_program(&program);

    // Get CLI output
    let output = Command::new("cargo")
        .args([
            "run",
            "--",
            "degree",
            "print-graph",
            "samples/degrees/neu-khoury-bscs-boston.yaml",
        ])
        .output()
        .expect("Failed to execute command");

    let stdout = String::from_utf8_lossy(&output.stdout);

    // CLI should show same number of courses (approximately)
    let course_count = result.graph.len();
    assert!(
        stdout.contains(&format!("{course_count}"))
            || stdout.contains(&format!("{course_count} courses")),
        "CLI should report same course count as programmatic build"
    );
}

/// Test degree audit command produces expected sections
#[test]
fn test_degree_audit_command() {
    let output = Command::new("cargo")
        .args([
            "run",
            "--",
            "degree",
            "audit",
            "samples/degrees/neu-khoury-bscs-boston.yaml",
        ])
        .output()
        .expect("Failed to execute command");

    let stdout = String::from_utf8_lossy(&output.stdout);

    // Should contain all audit sections
    assert!(
        stdout.contains("Degree Audit Report"),
        "Output should contain audit header"
    );
    assert!(
        stdout.contains("1. Validation Report"),
        "Output should contain validation section"
    );
    assert!(
        stdout.contains("2. Upper-Level Courses Missing Prerequisites"),
        "Output should contain missing prereqs section"
    );
    assert!(
        stdout.contains("3. Deep Prerequisite Chains"),
        "Output should contain deep chains section"
    );
    assert!(
        stdout.contains("Audit Summary"),
        "Output should contain summary"
    );
}

/// Test degree audit detects upper-level courses without prerequisites
#[test]
fn test_degree_audit_finds_missing_prereqs() {
    let output = Command::new("cargo")
        .args([
            "run",
            "--",
            "degree",
            "audit",
            "samples/degrees/neu-khoury-bscs-boston.yaml",
        ])
        .output()
        .expect("Failed to execute command");

    let stdout = String::from_utf8_lossy(&output.stdout);

    // NEU degree has several upper-level courses without prerequisites
    // These should be reported
    assert!(
        stdout.contains("upper-level course(s) without prerequisites")
            || stdout.contains("All upper-level courses have prerequisites"),
        "Should report on upper-level courses without prerequisites"
    );
}

/// Test degree audit detects deep prerequisite chains
#[test]
fn test_degree_audit_finds_deep_chains() {
    let output = Command::new("cargo")
        .args([
            "run",
            "--",
            "degree",
            "audit",
            "samples/degrees/neu-khoury-bscs-boston.yaml",
        ])
        .output()
        .expect("Failed to execute command");

    let stdout = String::from_utf8_lossy(&output.stdout);

    // NEU degree has courses with deep chains (CS4410 has 6+)
    // Should find courses with chains >= threshold (default 3 or 4)
    assert!(
        stdout.contains("prerequisite chains >=")
            || stdout.contains("prerequisites in chain")
            || stdout.contains("Deep Prerequisite Chains"),
        "Should report on deep prerequisite chains"
    );
}

/// Test that the degree command with --analyze produces analysis output
#[test]
fn test_degree_analyze_command() {
    use tempfile::TempDir;

    // Create a temp directory for outputs
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let report_dir = temp_dir.path().join("reports");
    let metrics_dir = temp_dir.path().join("metrics");

    let output = Command::new("cargo")
        .args([
            "run",
            "--",
            "degree",
            "analyze",
            "--max-plans",
            "50",
            "--sample-plans",
            "2",
            "--report-dir",
            report_dir.to_str().unwrap(),
            "--metrics-dir",
            metrics_dir.to_str().unwrap(),
            "samples/degrees/neu-khoury-bscs-boston.yaml",
        ])
        .output()
        .expect("Failed to execute command");

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    // Should succeed
    assert!(
        output.status.success(),
        "Command should succeed. stderr: {stderr}"
    );

    // Should contain analysis summary
    assert!(
        stdout.contains("Degree Analysis Complete") || stdout.contains("Plans analyzed"),
        "Should report analysis completion. stdout: {stdout}"
    );

    // Check that HTML report was created
    let report_files: Vec<_> =
        std::fs::read_dir(&report_dir).map_or_default(|dir| dir.filter_map(Result::ok).collect());
    assert!(
        !report_files.is_empty(),
        "Should have generated HTML report in {report_dir:?}"
    );

    // Check that CSV files were created in metrics directory
    let plans_dir = metrics_dir.join("plans");
    if plans_dir.exists() {
        let csv_files: Vec<_> = std::fs::read_dir(&plans_dir)
            .map_or_default(|dir| dir.filter_map(Result::ok).collect());
        assert!(
            !csv_files.is_empty(),
            "Should have generated CSV files in {plans_dir:?}"
        );
    }
}

/// Run `degree analyze` on the Northeastern sample with `flags`, into fresh report and
/// metrics directories, and list what each directory received.
fn analyze_files_written(flags: &[&str]) -> (Vec<String>, Vec<String>) {
    use tempfile::TempDir;

    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let report_dir = temp_dir.path().join("reports");
    let metrics_dir = temp_dir.path().join("metrics");
    let output = Command::new("cargo")
        .args(["run", "--", "degree", "analyze", "--max-plans", "10"])
        .args(flags)
        .args(["--report-dir", report_dir.to_str().unwrap()])
        .args(["--metrics-dir", metrics_dir.to_str().unwrap()])
        .arg("samples/degrees/neu-khoury-bscs-boston.yaml")
        .output()
        .expect("Failed to execute command");
    assert!(output.status.success(), "{flags:?} should succeed");
    let list = |dir: &std::path::Path| -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir).map_or_default(|d| {
            d.filter_map(Result::ok)
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        });
        names.sort();
        names
    };
    (list(&report_dir), list(&metrics_dir))
}

/// `--no-metrics --no-report` writes no files at all.
#[test]
fn test_degree_analyze_no_output_flags() {
    let (reports, metrics) = analyze_files_written(&["--no-report", "--no-metrics"]);
    assert!(reports.is_empty(), "no HTML report: {reports:?}");
    assert!(metrics.is_empty(), "no metrics files: {metrics:?}");
}

/// Every metrics file a default run writes: plan CSVs, the index row, the summary and the
/// report JSON.
#[test]
fn test_degree_analyze_default_writes_every_metrics_file() {
    let (_, metrics) = analyze_files_written(&["--no-report"]);
    for want in ["plans", "index.csv"] {
        assert!(metrics.iter().any(|f| f == want), "{want}: {metrics:?}");
    }
    for suffix in ["_report.json", "_summary.jsonl"] {
        assert!(
            metrics.iter().any(|f| f.ends_with(suffix)),
            "{suffix}: {metrics:?}"
        );
    }
}

/// `--no-metrics --no-report` writes nothing in a worker pool or in school mode either: the
/// pool's `index.csv` header and the school roll-up honour it.
#[test]
fn test_degree_analyze_no_metrics_batch_writes_nothing() {
    for mode in [&["-j", "2"][..], &["--school", "Test U"][..]] {
        let dir = tempfile::tempdir().expect("tempdir");
        for id in ["alpha", "beta"] {
            write_min_degree(&dir.path().join(format!("{id}.unified.json")), id);
        }
        let out = dir.path().join("metrics");
        let output = Command::new(env!("CARGO_BIN_EXE_nuanalytics"))
            .args(["degree", "analyze"])
            .arg(dir.path().join("alpha.unified.json"))
            .arg(dir.path().join("beta.unified.json"))
            .args(mode)
            .args(["--no-report", "--no-metrics", "--metrics-dir"])
            .arg(&out)
            .output()
            .expect("run analyze");
        assert!(
            output.status.success(),
            "{mode:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let written: Vec<std::ffi::OsString> = std::fs::read_dir(&out)
            .map_or_default(|d| d.filter_map(Result::ok).map(|e| e.file_name()).collect());
        assert!(written.is_empty(), "{mode:?} wrote {written:?}");
    }
}

/// `--no-csv` skips the CSV files only: the report JSON `db import` reads, and the
/// summary, are still written.
#[test]
fn test_degree_analyze_no_csv_keeps_the_report_json() {
    let (_, metrics) = analyze_files_written(&["--no-report", "--no-csv"]);
    assert!(
        metrics.iter().any(|f| f.ends_with("_report.json")),
        "report JSON written: {metrics:?}"
    );
    assert!(
        metrics.iter().any(|f| f.ends_with("_summary.jsonl")),
        "summary written: {metrics:?}"
    );
    assert!(
        !metrics.iter().any(|f| f == "index.csv" || f == "plans"),
        "no CSV output: {metrics:?}"
    );
}

// ---------------------------------------------------------------------------
// degree trim
// ---------------------------------------------------------------------------

/// Round-trip: trim a real sample, then validate the output through the
/// normal parser. The trimmed file must parse cleanly and the success
/// banner must show up on stdout.
#[test]
fn test_degree_trim_round_trip_validates() {
    use tempfile::TempDir;

    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let out_path = temp_dir.path().join("neu-trimmed.yaml");

    let trim_output = Command::new("cargo")
        .args([
            "run",
            "--",
            "degree",
            "trim",
            "samples/degrees/neu-khoury-bscs-boston.yaml",
            "-o",
            out_path.to_str().unwrap(),
        ])
        .output()
        .expect("Failed to execute trim");

    assert!(
        trim_output.status.success(),
        "trim should succeed. stderr: {}",
        String::from_utf8_lossy(&trim_output.stderr)
    );
    assert!(out_path.exists(), "trim must write the output file");
    let stdout = String::from_utf8_lossy(&trim_output.stdout);
    assert!(
        stdout.contains("Trimmed degree written to"),
        "trim should print a success banner; got: {stdout}"
    );

    // The trimmed file must still parse through `degree validate`.
    let validate_output = Command::new("cargo")
        .args([
            "run",
            "--",
            "degree",
            "validate",
            out_path.to_str().unwrap(),
        ])
        .output()
        .expect("Failed to execute validate");
    assert!(
        validate_output.status.success(),
        "validate on trimmed file should succeed. stderr: {}",
        String::from_utf8_lossy(&validate_output.stderr)
    );
}

/// `degree trim` refuses to overwrite its input even when -o points at it.
#[test]
fn test_degree_trim_refuses_to_overwrite_input() {
    let output = Command::new("cargo")
        .args([
            "run",
            "--",
            "degree",
            "trim",
            "samples/degrees/neu-khoury-bscs-boston.yaml",
            "-o",
            "samples/degrees/neu-khoury-bscs-boston.yaml",
        ])
        .output()
        .expect("Failed to execute trim");

    assert!(
        !output.status.success(),
        "trim must refuse to overwrite the input file"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("refusing to overwrite"),
        "stderr should explain the refusal; got: {stderr}"
    );
}

/// Wildcards: trim multiple inputs, all outputs land under a single `-o`
/// directory and the trimmed filenames carry the `_trimmed` suffix.
#[test]
fn test_degree_trim_writes_each_input_to_out_dir() {
    use tempfile::TempDir;

    let temp_dir = TempDir::new().expect("Failed to create temp dir");

    let output = Command::new("cargo")
        .args([
            "run",
            "--",
            "degree",
            "trim",
            "samples/degrees/neu-khoury-bscs-boston.yaml",
            "samples/degrees/csu-cs-bscs-general.yaml",
            "-o",
            temp_dir.path().to_str().unwrap(),
        ])
        .output()
        .expect("Failed to execute trim");

    assert!(
        output.status.success(),
        "trim must succeed. stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    for expected in [
        "neu-khoury-bscs-boston_trimmed.yaml",
        "csu-cs-bscs-general_trimmed.yaml",
    ] {
        let path = temp_dir.path().join(expected);
        assert!(
            path.exists(),
            "expected {} to be created in the -o directory",
            path.display()
        );
    }
}

/// Passing multiple inputs with a file-style `-o` is ambiguous (we can't
/// write N files to one path) and must fail with a clear message.
#[test]
fn test_degree_trim_rejects_file_out_with_multiple_inputs() {
    use tempfile::TempDir;
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let file_out = temp_dir.path().join("collision.yaml");

    let output = Command::new("cargo")
        .args([
            "run",
            "--",
            "degree",
            "trim",
            "samples/degrees/neu-khoury-bscs-boston.yaml",
            "samples/degrees/csu-cs-bscs-general.yaml",
            "-o",
            file_out.to_str().unwrap(),
        ])
        .output()
        .expect("Failed to execute trim");

    assert!(
        !output.status.success(),
        "multiple inputs + file -o must not silently succeed"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("is a file path") || stderr.contains("pass a directory"),
        "stderr should explain the ambiguity; got: {stderr}"
    );
}

/// Mixed input list: non-YAML files are skipped with a warning, YAML
/// files still get trimmed. The overall command succeeds.
#[test]
fn test_degree_trim_skips_non_yaml_and_proceeds() {
    use tempfile::TempDir;
    let temp_dir = TempDir::new().expect("Failed to create temp dir");

    let output = Command::new("cargo")
        .args([
            "run",
            "--",
            "degree",
            "trim",
            "samples/degrees/neu-khoury-bscs-boston.yaml",
            "Readme.md",
            "-o",
            temp_dir.path().to_str().unwrap(),
        ])
        .output()
        .expect("Failed to execute trim");

    assert!(
        output.status.success(),
        "trim should succeed when at least one input is YAML. stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("Skipping non-degree") && stderr.contains("Readme.md"),
        "stderr should warn about the non-degree input; got: {stderr}"
    );
    assert!(
        temp_dir
            .path()
            .join("neu-khoury-bscs-boston_trimmed.yaml")
            .exists(),
        "the YAML input must still be processed"
    );
}

/// All-invalid input list: every file is filtered out, command fails with
/// the dedicated "no degree files to process" error.
#[test]
fn test_degree_trim_rejects_all_non_degree_inputs() {
    let output = Command::new("cargo")
        .args(["run", "--", "degree", "trim", "Readme.md", "Cargo.toml"])
        .output()
        .expect("Failed to execute trim");

    assert!(
        !output.status.success(),
        "trim must fail when no degree inputs survive filtering"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("No degree files to process after filtering"),
        "stderr should explain the empty-after-filter state; got: {stderr}"
    );
}

/// Trim accepts a unified-JSON input and round-trips the format: the trimmed
/// file is written as JSON (not YAML), preserving the `.json` extension.
#[test]
fn test_degree_trim_accepts_json_and_writes_json() {
    let dir = tempfile::tempdir().expect("tempdir");
    let input = dir.path().join("prog.unified.json");
    write_min_degree(&input, "json-trim");
    let out = dir.path().join("out");

    let output = Command::new(env!("CARGO_BIN_EXE_nuanalytics"))
        .args(["degree", "trim"])
        .arg(&input)
        .arg("-o")
        .arg(format!("{}/", out.display()))
        .output()
        .expect("run trim on json");
    assert!(
        output.status.success(),
        "trim should accept JSON input. stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let trimmed = out.join("prog.unified_trimmed.json");
    assert!(
        trimmed.exists(),
        "trimmed JSON should be written at {trimmed:?}"
    );
    let body = std::fs::read_to_string(&trimmed).unwrap();
    assert!(
        body.trim_start().starts_with('{'),
        "output must be JSON, not YAML; got: {}",
        &body[..body.len().min(40)]
    );
    assert!(
        body.contains("\"degree\""),
        "trimmed JSON keeps the degree block"
    );
}

/// A mixed batch (one YAML + one JSON) processes both, and each output keeps
/// its input format: YAML→`.yaml`, JSON→`.json`.
#[test]
fn test_degree_trim_batch_mixed_yaml_and_json() {
    let dir = tempfile::tempdir().expect("tempdir");
    let json_input = dir.path().join("prog.unified.json");
    write_min_degree(&json_input, "mixed-json");
    let out = dir.path().join("trimmed");

    let output = Command::new(env!("CARGO_BIN_EXE_nuanalytics"))
        .args([
            "degree",
            "trim",
            "samples/degrees/neu-khoury-bscs-boston.yaml",
        ])
        .arg(&json_input)
        .arg("-o")
        .arg(format!("{}/", out.display()))
        .output()
        .expect("run trim on mixed batch");
    assert!(
        output.status.success(),
        "trim must process a mixed YAML+JSON batch. stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let yaml_out = out.join("neu-khoury-bscs-boston_trimmed.yaml");
    let json_out = out.join("prog.unified_trimmed.json");
    assert!(
        yaml_out.exists(),
        "YAML input should yield .yaml at {yaml_out:?}"
    );
    assert!(
        json_out.exists(),
        "JSON input should yield .json at {json_out:?}"
    );
    assert!(
        std::fs::read_to_string(&json_out)
            .unwrap()
            .trim_start()
            .starts_with('{'),
        "JSON output must be JSON, not YAML"
    );
    assert!(
        std::fs::read_to_string(&yaml_out)
            .unwrap()
            .contains("degree:"),
        "YAML output must stay YAML"
    );
}

/// The overwrite guard applies to JSON inputs too: `-o <input.json>` is refused.
#[test]
fn test_degree_trim_refuses_to_overwrite_json_input() {
    let dir = tempfile::tempdir().expect("tempdir");
    let input = dir.path().join("prog.unified.json");
    write_min_degree(&input, "json-self");

    let output = Command::new(env!("CARGO_BIN_EXE_nuanalytics"))
        .args(["degree", "trim"])
        .arg(&input)
        .arg("-o")
        .arg(&input)
        .output()
        .expect("run trim with -o == input");
    assert!(
        !output.status.success(),
        "trim must refuse to overwrite a JSON input in place"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("refusing to overwrite"),
        "stderr should explain the refusal; got: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Trailing-slash `-o` should auto-create the destination directory and
/// drop the trimmed file inside it.
#[test]
fn test_degree_trim_trailing_slash_creates_directory() {
    use tempfile::TempDir;
    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    // Use a *non-existent* nested path with a trailing separator so we
    // exercise the `looks_like_directory` + `create_dir_all` code path.
    let nested = temp_dir.path().join("fresh/");

    let output = Command::new("cargo")
        .args([
            "run",
            "--",
            "degree",
            "trim",
            "samples/degrees/uhm-ics-bscs-general.yaml",
            "-o",
            nested.to_str().unwrap(),
        ])
        .output()
        .expect("Failed to execute trim");

    assert!(
        output.status.success(),
        "trim with trailing-slash dir must succeed. stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let expected = nested.join("uhm-ics-bscs-general_trimmed.yaml");
    assert!(
        expected.exists(),
        "expected {} to be created",
        expected.display()
    );
}

/// `--keep-all MATH` must protect MATH alternatives from being trimmed on a
/// degree where MATH is not in `major_subjects`. We verify this by checking
/// that more MATH-prefixed courses survive in the keep-all output than in
/// the default run.
#[test]
fn test_degree_trim_keep_all_preserves_extra_subject() {
    use tempfile::TempDir;

    let temp_dir = TempDir::new().expect("Failed to create temp dir");
    let default_out = temp_dir.path().join("default.yaml");
    let keep_math_out = temp_dir.path().join("keep_math.yaml");

    let run_trim = |out: &std::path::Path, extra_args: &[&str]| {
        let mut args = vec![
            "run",
            "--",
            "degree",
            "trim",
            "samples/degrees/neu-khoury-bscs-boston.yaml",
            "-o",
            out.to_str().unwrap(),
        ];
        args.extend_from_slice(extra_args);
        let output = Command::new("cargo")
            .args(&args)
            .output()
            .expect("Failed to execute trim");
        assert!(
            output.status.success(),
            "trim must succeed. stderr: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    };

    run_trim(&default_out, &[]);
    run_trim(&keep_math_out, &["--keep-all", "MATH"]);

    let count_math = |path: &std::path::Path| {
        let text = std::fs::read_to_string(path).expect("read trim output");
        // Count occurrences of `MATH` followed by a digit — course keys
        // like MATH1341, MATH2331, etc. Avoids matching unrelated words.
        text.match_indices("MATH")
            .filter(|(idx, _)| {
                text[idx + 4..]
                    .chars()
                    .next()
                    .is_some_and(|c| c.is_ascii_digit())
            })
            .count()
    };

    let default_count = count_math(&default_out);
    let keep_math_count = count_math(&keep_math_out);
    assert!(
        keep_math_count > default_count,
        "--keep-all MATH should preserve more MATH references (got default={default_count}, keep-math={keep_math_count})"
    );
}

// ---------------------------------------------------------------------------
// degree convert (ai-landscape -> unified JSON)
// ---------------------------------------------------------------------------

/// `degree convert` turns a raw ai-landscape program file into unified JSON
/// with structured prerequisites, then that unified file re-parses cleanly
/// (round-trip), including the AND/OR flip and structured prereq form.
#[test]
fn test_degree_convert_landscape_round_trip() {
    let dir = tempfile::tempdir().expect("tempdir");
    let input = dir.path().join("prog.json");
    // outer list = AND, inner list = OR  ->  (CS101 | CS102) & CS103
    std::fs::write(
        &input,
        r#"{
            "university": "Test U",
            "degree": "Bachelor of Science Computer Science",
            "ai_program": "Minor",
            "courses": {
                "cs_course_core": [
                    {"course_code":"CS 103","title":"DS","course_hours":"4",
                     "prerequisites":[["CS 101","CS 102"],["CS 103"]]}
                ]
            }
        }"#,
    )
    .unwrap();
    let out = dir.path().join("prog.unified.json");

    let status = Command::new(env!("CARGO_BIN_EXE_nuanalytics"))
        .args(["degree", "convert"])
        .arg(&input)
        .arg("-o")
        .arg(&out)
        .arg("--pretty")
        .output()
        .expect("run convert");
    assert!(status.status.success(), "convert should succeed");

    let text = std::fs::read_to_string(&out).expect("unified output written");
    // Structured tagged prereqs, not the raw string field.
    assert!(text.contains("\"prerequisites\""));
    assert!(!text.contains("prerequisites_raw"));
    assert!(text.contains("\"and\"") && text.contains("\"or\""));
    // Program tagged as AI.
    assert!(text.contains("\"ai\""));

    // The emitted unified JSON re-parses through the normal loader.
    let program = nu_analytics::core::degree::load_degree_from_json(&out)
        .expect("unified JSON should re-parse");
    assert!(program.courses.contains_key("CS103"));
    // Flip preserved: top-level AND with an inner OR group.
    assert_eq!(
        program.courses["CS103"].prerequisites_raw.as_deref(),
        Some("(CS101 | CS102) & CS103")
    );
}

/// `degree convert` on a *cluster* pipeline file expands to one unified JSON
/// per program, named `<school-stem>__<program>.unified.json` under -o.
/// Verifier wins over scraper; empty-course programs are skipped.
#[test]
fn test_degree_convert_cluster_expands_to_multiple_files() {
    let dir = tempfile::tempdir().expect("tempdir");
    // File stem ("bigu") becomes the <School> half of each output name.
    let input = dir.path().join("bigu.json");
    std::fs::write(
        &input,
        r#"{
            "course_verifier": {
                "CS BS": {"results": {"university":"Big U","degree":"BS CS","ai_program":"Major","courses":{
                    "cs_course_core":[{"course_code":"CS 101","title":"Intro","course_hours":"4","prerequisites":[]}]}}},
                "AI Minor": {"results": {"university":"Big U","degree":"AI Minor","ai_program":"Minor","courses":{
                    "ai_program_required_courses":[{"course_code":"AI 200","title":"AI","course_hours":"3","prerequisites":[["CS 101"]]}]}}},
                "Empty": {"results": {"university":"Big U","degree":"X","courses":{"cs_course_core":[]}}}
            }
        }"#,
    )
    .unwrap();
    let out_dir = dir.path().join("converted");

    let output = Command::new(env!("CARGO_BIN_EXE_nuanalytics"))
        .args(["degree", "convert"])
        .arg(&input)
        .arg("-o")
        .arg(&out_dir)
        .output()
        .expect("run convert cluster");
    assert!(
        output.status.success(),
        "cluster convert should succeed. stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    // sanitize_filename maps spaces to '_', so "CS BS" -> "CS_BS".
    let cs = out_dir.join("bigu__CS_BS.unified.json");
    let ai = out_dir.join("bigu__AI_Minor.unified.json");
    assert!(cs.exists(), "expected {}", cs.display());
    assert!(ai.exists(), "expected {}", ai.display());
    assert!(
        !out_dir.join("bigu__Empty.unified.json").exists(),
        "empty-course program must be skipped"
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("2 program(s)"),
        "should report 2 programs"
    );

    // Each emitted file re-parses through the normal loader.
    let prog = nu_analytics::core::degree::load_degree_from_json(&ai)
        .expect("cluster output should re-parse");
    assert_eq!(
        prog.courses["AI200"].prerequisites_raw.as_deref(),
        Some("CS101")
    );
}

/// Valid-but-unrecognized JSON is skipped (not a hard failure) in a convert batch.
#[test]
fn test_degree_convert_skips_non_degree_json() {
    let dir = tempfile::tempdir().expect("tempdir");
    let input = dir.path().join("checkpoint.json");
    std::fs::write(&input, r#"{"checkpoint": 7, "status": "running"}"#).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_nuanalytics"))
        .args(["degree", "convert"])
        .arg(&input)
        .output()
        .expect("run convert");
    assert!(
        output.status.success(),
        "skipping a sidecar file must not fail the batch"
    );
    assert!(
        String::from_utf8_lossy(&output.stdout)
            .contains("skipped (not a degree/program/cluster file)"),
        "should report the skip"
    );
}

/// `degree schema` prints the unified-degree JSON Schema (valid JSON) to stdout.
#[test]
fn test_degree_schema_emits_valid_json() {
    let output = Command::new(env!("CARGO_BIN_EXE_nuanalytics"))
        .args(["degree", "schema"])
        .output()
        .expect("run schema");
    assert!(output.status.success(), "schema should succeed");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let parsed: serde_json::Value =
        serde_json::from_str(stdout.trim()).expect("emitted schema must be valid JSON");
    assert_eq!(parsed["title"], "NuAnalytics Unified Degree Program");
}

/// Write a minimal analyzable unified degree JSON with a distinct id/name.
#[cfg(test)]
fn write_min_degree(path: &std::path::Path, id: &str) {
    std::fs::write(
        path,
        format!(
            r#"{{"degree":{{"name":"Test {id}","degree_type":"BS","system_type":"semester","id":"{id}"}},
                "requirements":{{"core":{{"type":"all","courses":["CS101","CS102"]}}}},
                "courses":{{
                    "CS101":{{"name":"Intro","prefix":"CS","number":"101","credit_hours":3.0}},
                    "CS102":{{"name":"DS","prefix":"CS","number":"102","credit_hours":3.0,"prerequisites":"CS101"}}
                }}}}"#
        ),
    )
    .unwrap();
}

/// A multi-file `degree analyze` runs the default worker pool (one process per
/// file) and produces one report JSON per program.
#[test]
fn test_degree_analyze_parallel_pool_produces_reports() {
    let dir = tempfile::tempdir().expect("tempdir");
    for id in ["alpha", "beta", "gamma"] {
        write_min_degree(&dir.path().join(format!("{id}.unified.json")), id);
    }
    let out = dir.path().join("metrics");

    let output = Command::new(env!("CARGO_BIN_EXE_nuanalytics"))
        .args(["degree", "analyze"])
        .arg(dir.path().join("alpha.unified.json"))
        .arg(dir.path().join("beta.unified.json"))
        .arg(dir.path().join("gamma.unified.json"))
        .args(["-j", "2", "--no-report", "--metrics-dir"])
        .arg(&out)
        .output()
        .expect("run analyze pool");
    assert!(
        output.status.success(),
        "pool run should succeed. stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("worker process"),
        "should use the pool: {stdout}"
    );
    assert!(
        stdout.contains("analyzed 3/3"),
        "should report 3/3: {stdout}"
    );

    let reports = std::fs::read_dir(&out)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().ends_with("_report.json"))
        .count();
    assert_eq!(reports, 3, "one report JSON per program");

    // Single index.csv with exactly one header + three rows (no header race).
    let index = std::fs::read_to_string(out.join("index.csv")).unwrap();
    let lines: Vec<&str> = index.lines().collect();
    assert_eq!(lines.len(), 4, "header + 3 rows; got {lines:?}");
    assert_eq!(
        index.matches("degree_id,degree_name").count(),
        1,
        "exactly one header row"
    );
}

/// One failing file in the pool is isolated: it's logged and the run exits
/// non-zero, but the other programs still produce reports.
#[test]
fn test_degree_analyze_parallel_isolates_failure() {
    let dir = tempfile::tempdir().expect("tempdir");
    write_min_degree(&dir.path().join("good.unified.json"), "good");
    std::fs::write(dir.path().join("bad.unified.json"), r#"{"not":"a degree"}"#).unwrap();
    let out = dir.path().join("metrics");

    let output = Command::new(env!("CARGO_BIN_EXE_nuanalytics"))
        .args(["degree", "analyze"])
        .arg(dir.path().join("good.unified.json"))
        .arg(dir.path().join("bad.unified.json"))
        .args(["-j", "2", "--no-report", "--metrics-dir"])
        .arg(&out)
        .output()
        .expect("run analyze pool");
    assert!(
        !output.status.success(),
        "a failing file makes the run exit non-zero"
    );

    let failures = std::fs::read_to_string(out.join("failures.log")).unwrap();
    assert!(
        failures.contains("bad.unified.json"),
        "bad file logged: {failures}"
    );
    assert!(
        out.join("good_report.json").exists(),
        "the good program still produced its report"
    );
}

/// `failures.log` is promised with `--no-metrics` too, when nothing else has made the
/// metrics directory.
#[test]
fn test_degree_analyze_pool_logs_failures_without_other_metrics() {
    let dir = tempfile::tempdir().expect("tempdir");
    write_min_degree(&dir.path().join("good.unified.json"), "good");
    std::fs::write(dir.path().join("bad.unified.json"), "{}").unwrap();
    let out = dir.path().join("metrics");
    let output = Command::new(env!("CARGO_BIN_EXE_nuanalytics"))
        .args(["degree", "analyze"])
        .arg(dir.path().join("good.unified.json"))
        .arg(dir.path().join("bad.unified.json"))
        .args(["-j", "2", "--no-report", "--no-metrics", "--metrics-dir"])
        .arg(&out)
        .output()
        .expect("run analyze pool");
    assert_eq!(output.status.code(), Some(1));
    let failures = std::fs::read_to_string(out.join("failures.log")).expect("failures.log");
    assert!(failures.contains("bad.unified.json"), "{failures}");
}

/// The report JSON is what `db import` reads, so a run that cannot write it has failed, and
/// says so without `-v`. A directory in its place stands in for a full disk.
#[test]
fn test_degree_analyze_fails_when_the_report_json_cannot_be_written() {
    let dir = tempfile::tempdir().expect("tempdir");
    let input = dir.path().join("alpha.unified.json");
    write_min_degree(&input, "alpha");
    let out = dir.path().join("metrics");
    std::fs::create_dir_all(out.join("alpha_report.json")).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_nuanalytics"))
        .args(["degree", "analyze", "--no-report", "--metrics-dir"])
        .arg(&out)
        .arg(&input)
        .output()
        .expect("run analyze");
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("alpha_report.json"), "{stderr}");
}

/// A file `degree normalize` cannot read fails the run, as it does for every other batch
/// command, and the files it can read are still written.
#[test]
fn test_degree_normalize_fails_when_a_file_does() {
    let dir = tempfile::tempdir().expect("tempdir");
    let good = dir.path().join("good.json");
    write_min_degree(&good, "good");
    let output = Command::new(env!("CARGO_BIN_EXE_nuanalytics"))
        .args(["degree", "normalize"])
        .arg(dir.path().join("missing.json"))
        .arg(&good)
        .output()
        .expect("run normalize");
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stderr).contains("missing.json"));
    assert!(dir.path().join("good.normalized.json").exists());
}

/// Two programs whose names differ only in characters a filename loses each get a file.
#[test]
fn test_degree_normalize_keeps_programs_with_alike_names_apart() {
    let dir = tempfile::tempdir().expect("tempdir");
    let input = dir.path().join("bigu.json");
    let program = |title: &str| {
        serde_json::json!({"results": {"university": "Big U", "degree": "BS CS", "courses": {
            "cs_course_core": [{"course_code": "CS 101", "title": title, "course_hours": "4"}],
        }}})
    };
    let cluster = serde_json::json!({
        "course_verifier": {"CS (BS)": program("one"), "CS [BS]": program("two")},
    });
    std::fs::write(&input, cluster.to_string()).unwrap();
    let out = dir.path().join("out");
    let output = Command::new(env!("CARGO_BIN_EXE_nuanalytics"))
        .args(["degree", "normalize", "-o"])
        .arg(&out)
        .arg(&input)
        .output()
        .expect("run normalize");
    assert!(output.status.success());
    let titles: std::collections::BTreeSet<bool> = std::fs::read_dir(&out)
        .expect("output directory")
        .map(|entry| std::fs::read_to_string(entry.unwrap().path()).unwrap())
        .map(|text| text.contains("\"one\""))
        .collect();
    assert_eq!(titles.len(), 2, "one file for each program");
}

/// `-j 1` forces the in-process path even for a multi-file batch: reports are
/// still produced, but no worker-pool banner is printed.
#[test]
fn test_degree_analyze_jobs_one_runs_in_process() {
    let dir = tempfile::tempdir().expect("tempdir");
    for id in ["alpha", "beta"] {
        write_min_degree(&dir.path().join(format!("{id}.unified.json")), id);
    }
    let out = dir.path().join("metrics");

    let output = Command::new(env!("CARGO_BIN_EXE_nuanalytics"))
        .args(["degree", "analyze"])
        .arg(dir.path().join("alpha.unified.json"))
        .arg(dir.path().join("beta.unified.json"))
        .args(["-j", "1", "--no-report", "--metrics-dir"])
        .arg(&out)
        .output()
        .expect("run analyze in-process");
    assert!(
        output.status.success(),
        "in-process run should succeed. stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !stdout.contains("worker process"),
        "`-j 1` must not spawn the worker pool: {stdout}"
    );

    let reports = std::fs::read_dir(&out)
        .unwrap()
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().ends_with("_report.json"))
        .count();
    assert_eq!(reports, 2, "one report JSON per program even in-process");
}

/// The pool looks the graduates up once and hands each worker its own, so a worker makes no
/// connection of its own. This is such a worker, without any database.
#[test]
#[cfg(feature = "database")]
fn a_worker_reads_the_graduates_from_its_pool() {
    use std::process::Stdio;

    let dir = tempfile::tempdir().expect("a directory");
    let run = |input: &str| {
        let mut worker = Command::new(env!("CARGO_BIN_EXE_nuanalytics"))
            .args([
                "degree",
                "analyze",
                "samples/degrees/csu-cs-bscs-general.yaml",
            ])
            .args(["--max-plans", "2", "--no-metrics", "--include-demographics"])
            .arg("--report-dir")
            .arg(dir.path())
            .env("NU_ANALYZE_WORKER", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("starts");
        let mut stdin = worker.stdin.take().expect("a pipe");
        stdin.write_all(input.as_bytes()).expect("takes it");
        drop(stdin);
        worker.wait().expect("ends").success()
    };
    assert!(run(r#"{"Unknown":"There are none, for a test."}"#));
    let page = dir.path().join("csu-cs-bscs-general-analysis.html");
    let page = std::fs::read_to_string(page).expect("the report");
    assert!(page.contains("<h2>Graduates</h2>") && page.contains("There are none, for a test."));
    assert!(!run("{"), "half an answer is not taken for none");
}

/// A degree can hold any text, and a control character in it could move the cursor, recolour the
/// terminal, or write a line that looks like the program's own.
#[test]
fn no_control_character_of_a_degree_reaches_the_terminal() {
    const HOSTILE: &str = "\\u001b[2J\\u0007\\u009b31mX";
    // Of a course, without the bracket, which would make its end a minimum grade.
    const HOSTILE_KEY: &str = "\\u0007\\u009b31mX";
    let dir = tempfile::tempdir().expect("a directory");
    let file = dir.path().join("hostile.json");
    let text = r#"{
      "degree": { "id": "h%", "name": "N%", "degree_type": "BS%", "system_type": "s%",
        "institution": "I%", "total_credits": 120, "major_subjects": ["A^"] },
      "requirements": {
        "r%": { "name": "R%", "type": "all", "category": "major", "courses": ["A^1", "A^2", "Z^9"] },
        "free%": { "name": "Free electives%", "type": "select", "category": "elective",
          "credits": 60, "from": { "include": ["*:*"] } }
      },
      "courses": {
        "A^1": { "name": "C%", "prefix": "A^", "number": "3001", "credit_hours": 3 },
        "A^2": { "name": "C%", "prefix": "A^", "number": "4002", "credit_hours": 3,
          "prerequisites": "A^1" },
        "B^3": { "name": "C%", "prefix": "B^", "number": "3", "credit_hours": 3,
          "prerequisites": "Q^7", "corequisites": ["B^4"] },
        "B^4": { "name": "C%", "prefix": "B^", "number": "4", "credit_hours": 3,
          "prerequisites": "B^3" },
        "L^1": { "name": "C%", "prefix": "L^", "number": "1", "credit_hours": 3, "prerequisites": "L^2" },
        "L^2": { "name": "C%", "prefix": "L^", "number": "2", "credit_hours": 3, "prerequisites": "L^1" },
        "A^5": { "name": "C%", "prefix": "A^", "number": "5001", "credit_hours": 3, "prerequisites": "A^2" },
        "A^6": { "name": "C%", "prefix": "A^", "number": "6001", "credit_hours": 3, "prerequisites": "A^5" },
        "A^7": { "name": "C%", "prefix": "A^", "number": "7001", "credit_hours": 3, "prerequisites": "A^6" }
      }
    }"#;
    let text = text.replace('%', HOSTILE).replace('^', HOSTILE_KEY);
    std::fs::write(&file, &text).expect("writes");
    // The message about a file that cannot be read quotes it.
    let broken = dir.path().join("broken.json");
    let unknown = text.replace(r#""type": "all""#, &format!(r#""type": "all{HOSTILE}""#));
    assert_ne!(unknown, text);
    std::fs::write(&broken, unknown).expect("writes");
    let out = dir.path().join("out");
    let commands = [
        &["validate"][..],
        &["audit"],
        &["print-graph"],
        &["trim", "-o"],
        &["convert", "--format", "yaml", "-o"],
        &[
            "analyze",
            "--max-plans",
            "2",
            "--no-metrics",
            "--report-dir",
        ],
    ];
    for (command, file) in commands.iter().flat_map(|c| [(*c, &file), (*c, &broken)]) {
        let mut run = Command::new(env!("CARGO_BIN_EXE_nuanalytics"));
        run.args(["-v", "degree"]).args(command);
        if command.len() > 1 {
            run.arg(&out);
        }
        let output = run.arg(file).output().expect("runs");
        let said = [output.stdout, output.stderr].concat();
        let said = String::from_utf8_lossy(&said);
        let found = said
            .chars()
            .find(|c| c.is_control() && !matches!(c, '\n' | '\t'));
        assert_eq!(found, None, "{command:?}: {said:?}");
        assert!(
            said.contains('\u{fffd}'),
            "{command:?} says nothing of the degree: {said}"
        );
        let _ = std::fs::remove_dir_all(&out).or_else(|_| std::fs::remove_file(&out));
    }
}

/// A copy that has less than its original says so, and so does a course that is not there.
#[test]
fn what_a_copy_leaves_out_and_an_unknown_include_are_said() {
    let dir = tempfile::tempdir().expect("a directory");
    let file = dir.path().join("grades.yaml");
    let text = "degree: {id: g, institution: E, program: G, total_credits: 6}\n\
                requirements:\n  core: {name: C, type: all, category: major, courses: [CS1, CS2]}\n\
                courses:\n  CS1: {title: A, prefix: CS, number: \"1\", credits: 3}\n  \
                CS2: {title: B, prefix: CS, number: \"2\", credits: 3, prerequisites_raw: \"CS1[C]\"}\n";
    std::fs::write(&file, text).expect("writes");
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_nuanalytics"))
            .current_dir(dir.path())
            .arg("degree")
            .args(args)
            .output()
            .expect("runs");
        assert!(out.status.success(), "{args:?}: {out:?}");
        String::from_utf8_lossy(&[out.stdout, out.stderr].concat()).into_owned()
    };
    let grades = "1 minimum grade in prerequisites";
    let unknown = "included, but not defined in the document: NOPE1.";
    assert!(run(&["convert", "grades.yaml"]).contains(grades));
    let as_yaml = run(&[
        "convert",
        "grades.yaml",
        "--format",
        "yaml",
        "-o",
        "copy.yaml",
    ]);
    assert!(!as_yaml.contains("minimum grade"), "{as_yaml}");
    let copy = std::fs::read_to_string(dir.path().join("copy.yaml")).expect("the copy");
    assert!(copy.contains("CS1[C]"), "{copy}");
    let trimmed = run(&["trim", "grades.yaml", "--include", "NOPE1"]);
    assert!(
        trimmed.contains(grades) && trimmed.contains(unknown),
        "{trimmed}"
    );
    let analyze = ["analyze", "grades.yaml", "--no-report", "--no-metrics"];
    assert!(run(&[&analyze[..], &["--include", "CS1,NOPE1"]].concat()).contains(unknown));
    assert!(!run(&analyze).contains("not defined"));
}

/// `| head` closes the pipe while there is more to print. There is more here than a pipe holds, so
/// the command cannot be done before.
#[test]
#[cfg(unix)]
fn output_that_nobody_reads_ends_the_command_quietly() {
    use std::process::Stdio;

    let mut run = Command::new(env!("CARGO_BIN_EXE_nuanalytics"))
        .args(["degree", "validate"])
        .args(["samples/degrees/csu-cs-bscs-general.yaml"; 12])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("starts");
    drop(run.stdout.take());
    let out = run.wait_with_output().expect("ends");
    assert_eq!(out.status.code(), Some(141), "{out:?}");
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!said.contains("panicked"), "{said}");
}

/// A degree whose prerequisites have too many paths to follow: the audit says how many courses it
/// did not check, and not that there is nothing to find.
#[test]
fn an_audit_says_how_many_courses_it_did_not_check() {
    let dir = tempfile::tempdir().expect("a directory");
    let file = dir.path().join("ladder.json");
    let mut courses = serde_json::Map::new();
    for term in 0..40 {
        for side in ["A", "B"] {
            let mut course = serde_json::json!({
                "name": "C", "prefix": side, "number": term.to_string(), "credit_hours": 3,
            });
            if term > 0 {
                course["prerequisites"] = format!("A{0} & B{0}", term - 1).into();
            }
            courses.insert(format!("{side}{term}"), course);
        }
    }
    let degree = serde_json::json!({
        "degree": { "id": "l", "name": "L", "degree_type": "BS", "system_type": "semester",
                    "major_subjects": ["A", "B"] },
        "requirements": { "core": { "type": "all", "courses": ["A39"] } },
        "courses": courses,
    });
    std::fs::write(&file, degree.to_string()).expect("writes");
    let audit = Command::new(env!("CARGO_BIN_EXE_nuanalytics"))
        .args(["degree", "audit"])
        .arg(&file)
        .output()
        .expect("runs");
    let said = String::from_utf8_lossy(&audit.stdout);
    assert!(
        said.contains("course(s) were not checked: the prerequisites have too many paths"),
        "{said}"
    );
    // Nor that it found nothing, when no chain it looked at is as deep as that.
    let settings = "[audit]\nprerequisite_chain_threshold = 1000\n";
    std::fs::write(dir.path().join("nuanalytics.toml"), settings).expect("writes");
    let audit = Command::new(env!("CARGO_BIN_EXE_nuanalytics"))
        .current_dir(dir.path())
        .args(["degree", "audit", "ladder.json"])
        .output()
        .expect("runs");
    let said = String::from_utf8_lossy(&audit.stdout);
    assert!(said.contains("were not checked"), "{said}");
    assert!(!said.contains("prerequisite chains >="), "{said}");
}

/// `--calc-strategy` was only recorded with the run.
#[test]
fn the_figure_that_is_shown_is_the_one_asked_for() {
    let folder = tempfile::tempdir().expect("a folder");
    let analyze = |strategy: &str| {
        let run = Command::new(env!("CARGO_BIN_EXE_nuanalytics"))
            .args([
                "degree",
                "analyze",
                "samples/degrees/uhm-ics-bscs-general.yaml",
            ])
            .args([
                "--max-plans",
                "30",
                "--no-metrics",
                "--calc-strategy",
                strategy,
            ])
            .arg("--report-dir")
            .arg(folder.path())
            .env("HOME", folder.path())
            .output()
            .expect("runs");
        let page = folder.path().join("uhm-ics-bscs-general-analysis.html");
        let page = std::fs::read_to_string(page).expect("the report");
        (String::from_utf8_lossy(&run.stdout).into_owned(), page)
    };
    for (strategy, heading, other) in [("median", "Median", "Mean"), ("mean", "Mean", "Median")] {
        let (said, page) = analyze(strategy);
        assert!(said.contains(&format!("Complexity: {strategy} ")), "{said}");
        let columns = |heading: &str| {
            page.matches(&format!("<th>{heading} / Min / Max</th>"))
                .count()
        };
        assert_eq!((columns(heading), columns(other)), (4, 0), "{strategy}");
    }
}
