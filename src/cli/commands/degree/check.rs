//! `degree validate`, `degree print-graph` and `degree audit`: read a degree and say what is in it.

use super::{degree_title, each_file, load_program, print_separator, run_batch};
use crate::commands::{one_line, printable};
use nu_analytics::config::Config;
use nu_analytics::core::degree::audit::Audit;
use nu_analytics::core::degree::audit_score::{AuditScore, LIKELY_WRONG, NEEDS_CHECKING};
use nu_analytics::core::degree::ValidationOptions;
use nu_analytics::core::models::CourseGraph;
use nu_analytics::core::validate_degree_program_with_options;
use std::path::{Path, PathBuf};
use std::process;

/// Validate a degree program YAML file
///
/// Loads the degree program from the specified YAML file and runs comprehensive
/// validation checks including:
/// - Course definitions and references
/// - Prerequisite chains and circular dependencies
/// - Requirement structures and course lists
/// - Cross-listing bidirectionality
/// - Bundle and equivalent course syntax
///
/// # Arguments
/// * `degree_path` - Path to the degree program YAML file
/// * `opts` - Validation options, such as allowing unmatched patterns
/// * `verbose` - Whether to print verbose output
///
/// # Returns
/// Returns `Ok(())` if validation succeeds, `Err(String)` with error message if it fails
pub fn validate_degree(
    degree_path: &Path,
    opts: ValidationOptions,
    verbose: bool,
) -> Result<(), String> {
    let program = load_program(degree_path, verbose)?;

    if verbose {
        eprintln!("✓ Successfully loaded degree program");
        eprintln!("  Degree: {}", degree_title(&program.degree));
        eprintln!("  System: {}", one_line(&program.degree.system_type));
        if let Some(credits) = program.degree.total_credits {
            eprintln!("  Total Credits: {credits}");
        }
        eprintln!("  Courses: {}", program.courses.len());
        eprintln!("  Requirements: {}", program.requirements.len());
        eprintln!();
        eprintln!("Running validation checks...");
    }

    let result = validate_degree_program_with_options(&program, opts);

    // Print the validation report
    println!("{}", printable(&result.format_report()));

    // Return error if there are validation errors
    if !result.errors.is_empty() {
        Err("Validation failed with errors".to_string())
    } else if verbose && !result.warnings.is_empty() {
        eprintln!("\n⚠ Validation passed with warnings");
        Ok(())
    } else if verbose {
        eprintln!("\n✓ Validation passed successfully");
        Ok(())
    } else {
        Ok(())
    }
}

/// Print the course prerequisite graph for a degree program
///
/// Builds and displays the course graph showing all prerequisite relationships.
/// Uses an association list format for easy readability.
///
/// # Arguments
/// * `degree_path` - Path to the degree program YAML file
/// * `verbose` - Whether to print verbose output
///
/// # Returns
/// Returns `Ok(())` on success, `Err(String)` with error message on failure
pub fn print_graph(degree_path: &Path, verbose: bool) -> Result<(), String> {
    // Load and build graph
    let (program, result) = load_and_build_graph(degree_path, verbose)?;

    // Print all sections
    print_graph_header(&program, &result);
    print_graph_issues(&result);
    print_graph_statistics(&result);
    print_prerequisite_map(&result);

    if verbose {
        eprintln!("\n✓ Graph printed successfully");
    }

    Ok(())
}

/// Load degree program and build course graph
fn load_and_build_graph(
    degree_path: &Path,
    verbose: bool,
) -> Result<
    (
        nu_analytics::core::DegreeProgram,
        nu_analytics::core::models::CourseGraphResult,
    ),
    String,
> {
    let program = load_program(degree_path, verbose)?;

    if verbose {
        eprintln!("✓ Successfully loaded degree program");
        eprintln!("  Degree: {}", degree_title(&program.degree));
        eprintln!("  Courses: {}", program.courses.len());
        eprintln!();
        eprintln!("Building course graph...");
    }

    let result = CourseGraph::from_degree_program(&program);
    Ok((program, result))
}

/// Print graph header with basic information
fn print_graph_header(
    program: &nu_analytics::core::DegreeProgram,
    result: &nu_analytics::core::models::CourseGraphResult,
) {
    println!("Course Prerequisite Graph");
    println!("=========================");
    println!("Degree: {}", degree_title(&program.degree));
    if let Some(institution) = &program.degree.institution {
        println!("Institution: {}", one_line(institution));
    }
    println!("Total Courses: {}", result.graph.len());
    println!();
}

/// Print graph issues (cycles and missing courses)
fn print_graph_issues(result: &nu_analytics::core::models::CourseGraphResult) {
    if !result.cycles.is_empty() {
        println!("⚠ Circular Prerequisites Detected:");
        // `detect_cycles` closes each path, repeating its start at the end.
        for cycle in &result.cycles {
            println!("  {}", one_line(&cycle.join(" → ")));
        }
        println!();
    }

    if !result.missing_courses.is_empty() {
        let mut missing = result.missing_courses.clone();
        missing.sort();
        println!("⚠ Missing Courses (referenced but not defined):");
        for course in &missing {
            println!("  {}", one_line(course));
        }
        println!();
    }
}

/// Print graph statistics
fn print_graph_statistics(result: &nu_analytics::core::models::CourseGraphResult) {
    let leaves = result.graph.leaf_courses();
    let terminals = result.graph.terminal_courses();
    println!("Graph Statistics:");
    println!("  Entry Points (no prerequisites): {}", leaves.len());
    println!("  Terminal Courses (no dependents): {}", terminals.len());
    if !result.graph.has_cycles() {
        println!(
            "  Topological Levels: {} courses in order",
            result.graph.len()
        );
    }
    println!();
}

/// Print the prerequisite map as an association list
fn print_prerequisite_map(result: &nu_analytics::core::models::CourseGraphResult) {
    println!("Prerequisite Map (course → prerequisites):");
    println!("------------------------------------------");

    let mut keys: Vec<&str> = result.graph.course_keys();
    keys.sort_unstable();

    for key in keys {
        if let Some(node) = result.graph.get(key) {
            print_course_prerequisites(key, node);
        }
    }
}

/// Print prerequisites for a single course
fn print_course_prerequisites(key: &str, node: &nu_analytics::core::models::CourseNode) {
    let mut parts = Vec::new();

    let prereq_str = node.format_prerequisite_paths();
    if !prereq_str.is_empty() {
        parts.push(prereq_str);
    }

    let coreqs: Vec<&str> = node.corequisites();
    if !coreqs.is_empty() {
        parts.push(format!("co: {}", coreqs.join(", ")));
    }

    let needs = if parts.is_empty() {
        "(none)".to_string()
    } else {
        parts.join(" + ")
    };
    println!("{}", one_line(&format!("  {key} → {needs}")));
}

/// Run an audit report on a degree program
///
/// The audit includes:
/// 1. Validation report (errors and warnings)
/// 2. Upper-level courses missing prerequisites (courses above lowest level without prereqs)
/// 3. Courses with deep prerequisite chains (above configurable threshold)
///
/// # Arguments
/// * `degree_path` - Path to the degree program YAML file
/// * `config` - Configuration containing audit thresholds
/// * `verbose` - Whether to print verbose output
///
/// # Returns
/// The document's score with its degree's title, and whether it is valid. `Err(String)` with an
/// error message when it cannot be read.
fn audit_degree(degree_path: &Path, config: &Config, verbose: bool) -> Result<Audited, String> {
    let program = load_program(degree_path, verbose)?;

    if verbose {
        eprintln!("✓ Successfully loaded degree program");
        eprintln!("  Degree: {}", degree_title(&program.degree));
        eprintln!("  Courses: {}", program.courses.len());
        eprintln!();
    }

    let threshold = config.audit.prerequisite_chain_threshold;
    let audit = Audit::of(
        &program,
        threshold,
        config.audit.prerequisite_share_limits(),
    );
    print_audit_header(&program);
    print_validation_section(&audit);
    print_missing_prereqs_section(&audit);
    print_deep_chains_section(&audit, threshold, verbose);
    print_recorded_prereqs_section(&audit);
    print_findings_section(&audit.score);
    print_audit_summary(&audit, threshold);

    if verbose {
        eprintln!("\n✓ Audit completed successfully");
    }

    Ok(Audited {
        title: degree_title(&program.degree),
        is_valid: audit.validation.errors.is_empty(),
        score: audit.score,
    })
}

/// What an audit says of one document.
struct Audited {
    title: String,
    score: AuditScore,
    is_valid: bool,
}

/// Print what is likely wrong with the document, the most severe first.
fn print_findings_section(score: &AuditScore) {
    println!("5. Document Findings");
    println!("--------------------");
    for line in findings_lines(score) {
        println!("{line}");
    }
    println!();
}

/// The findings, each with its severity, and what they come to.
fn findings_lines(score: &AuditScore) -> Vec<String> {
    if score.findings.is_empty() {
        return vec!["✓ Nothing in the document looks like a mistake (score 0).".to_string()];
    }
    let findings = score.findings.iter().map(|finding| {
        let severity = match finding.severity {
            LIKELY_WRONG => "Likely wrong",
            NEEDS_CHECKING => "Needs checking",
            _ => "Note",
        };
        let line = format!("⚠ {severity} ({}): {}", finding.severity, finding.message);
        one_line(&line)
    });
    let total = format!("  Score {}, the squares of these added up", score.score);
    findings.chain([total]).collect()
}

/// The audited files, those to look at first at the top: the `unread` ones, then by the highest
/// severity, then by score, then in the order given.
fn ranking_lines(audited: &[(String, Audited)], unread: &[String]) -> Vec<String> {
    let mut ranked: Vec<&(String, Audited)> = audited.iter().collect();
    ranked.sort_by_key(|(_, one)| std::cmp::Reverse((one.score.worst_severity, one.score.score)));
    let unread = unread.iter();
    let unread = unread.map(|file| one_line(&format!("    -      -  {file}  could not be read")));
    let rows = ranked.into_iter().map(|(file, one)| {
        let (worst, score) = (one.score.worst_severity, one.score.score);
        one_line(&format!("{worst:>5} {score:>6}  {file}  {}", one.title))
    });
    [
        "Documents to Look at First".to_string(),
        "--------------------------".to_string(),
        "Worst  Score  File".to_string(),
    ]
    .into_iter()
    .chain(unread)
    .chain(rows)
    .collect()
}

/// Print the audit report header
fn print_audit_header(program: &nu_analytics::core::DegreeProgram) {
    println!("Degree Audit Report");
    println!("===================");
    println!("Degree: {}", degree_title(&program.degree));
    if let Some(institution) = &program.degree.institution {
        println!("Institution: {}", one_line(institution));
    }
    println!("Total Courses: {}", program.courses.len());
    println!();
}

fn print_validation_section(audit: &Audit) {
    println!("1. Validation Report");
    println!("--------------------");
    println!("{}", printable(&audit.validation.format_report()));
    println!();
}

fn print_missing_prereqs_section(audit: &Audit) {
    println!("2. Upper-Level Courses Missing Prerequisites");
    println!("--------------------------------------------");
    let missing = &audit.missing_prerequisites;
    if missing.is_empty() {
        println!("✓ All upper-level courses have prerequisites defined.");
    } else {
        println!(
            "⚠ Found {} upper-level course(s) without prerequisites:",
            missing.len()
        );
        println!("  (Lowest course level detected: {})", audit.lowest_level);
        println!();
        for (course, level) in missing {
            println!("  • {} (level {level})", one_line(course));
        }
    }
    println!();
}

fn print_deep_chains_section(audit: &Audit, threshold: usize, verbose: bool) {
    println!("3. Deep Prerequisite Chains");
    println!("---------------------------");
    let deep = &audit.deep_chains.found;
    let not_checked = audit.deep_chains.not_checked;
    if deep.is_empty() {
        if not_checked == 0 {
            println!("✓ No major courses have prerequisite chains >= {threshold} courses.");
        }
    } else {
        println!(
            "⚠ Found {} major course(s) with prerequisite chains >= {threshold}:",
            deep.len()
        );
        println!();
        for entry in deep {
            let course = one_line(&entry.course);
            println!("  • {course} (chains: {})", entry.branch_lengths);
            if verbose {
                println!("    Chain: {}", one_line(&entry.chain));
            }
        }
    }
    if not_checked > 0 {
        println!(
            "⚠ {not_checked} course(s) were not checked: the prerequisites have too many paths."
        );
    }
    println!();
}

/// Print how many courses have a prerequisite recorded, and the remark on a low number.
fn print_recorded_prereqs_section(audit: &Audit) {
    println!("4. Prerequisites Recorded");
    println!("-------------------------");
    let recorded = audit.recorded;
    match (&audit.remark, recorded.share()) {
        (Some(remark), _) => println!("⚠ {}", remark.message),
        (None, Some(share)) => println!(
            "✓ {} of {} courses ({:.1}%) have a prerequisite recorded.",
            recorded.with,
            recorded.defined,
            share * 100.0
        ),
        (None, None) => println!("The document defines no courses."),
    }
    println!();
}

fn print_audit_summary(audit: &Audit, threshold: usize) {
    println!("Audit Summary");
    println!("-------------");
    for line in summary_lines(audit, threshold) {
        println!("{line}");
    }
}

/// Whether the audit passed, and what there is to look at. One that passed can have findings
/// that only need a look.
fn summary_lines(audit: &Audit, threshold: usize) -> Vec<String> {
    let counts = [
        (
            audit.validation.errors.len(),
            "✗ Validation errors".to_string(),
        ),
        (
            audit.validation.warnings.len(),
            "⚠ Validation warnings".to_string(),
        ),
        (
            audit.missing_prerequisites.len(),
            "⚠ Upper-level courses without prerequisites".to_string(),
        ),
        (
            audit.deep_chains.found.len(),
            format!("⚠ Courses with deep chains (≥{threshold})"),
        ),
        (
            audit.deep_chains.not_checked,
            "⚠ Courses whose chain was not checked".to_string(),
        ),
    ];
    let mut lines = Vec::new();
    if audit.passed() {
        lines.push("✓ Audit passed with no critical issues.".to_string());
    }
    let counts = counts.into_iter().filter(|(count, _)| *count > 0);
    lines.extend(counts.map(|(count, what)| format!("  {what}: {count}")));
    let (findings, score) = (audit.score.findings.len(), audit.score.score);
    if findings > 0 {
        lines.push(format!("  ⚠ Document findings: {findings} (score {score})"));
    }
    lines
}

/// Run `degree validate` over one or more files.
///
/// `allow_unmatched_patterns` reports a pattern that matches no listed course as a
/// warning rather than an error.
pub fn run_validate(files: &[PathBuf], allow_unmatched_patterns: bool, verbose: bool) {
    let opts = ValidationOptions {
        allow_unmatched_patterns,
    };
    run_batch(files, |path| validate_degree(path, opts, verbose));
}

/// Run `degree print-graph` over one or more files.
pub fn run_print_graph(files: &[PathBuf], verbose: bool) {
    run_batch(files, |path| print_graph(path, verbose));
}

/// Run `degree audit` over one or more files. Several are ranked at the end by what is likely
/// wrong with each.
pub fn run_audit(files: &[PathBuf], config: &Config, verbose: bool) {
    if let Err(why) = config.audit.prerequisite_share_limits().checked() {
        eprintln!("Error: in the configuration, {why}");
        process::exit(1);
    }
    let mut audited = Vec::new();
    let mut unread = Vec::new();
    let had_failure = each_file(files, |path| {
        let one = audit_degree(path, config, verbose);
        let one = one.inspect_err(|_| unread.push(path.display().to_string()))?;
        let is_valid = one.is_valid;
        audited.push((path.display().to_string(), one));
        if is_valid {
            Ok(())
        } else {
            Err("Audit found validation errors".to_string())
        }
    });
    if audited.len() + unread.len() > 1 {
        print_separator();
        for line in ranking_lines(&audited, &unread) {
            println!("{line}");
        }
    }
    if had_failure {
        process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::degree::tests::SMALL_DEGREE;

    /// The command and `audit_degree` say of one document whether it passed by one rule.
    #[test]
    fn an_audit_that_passed_still_lists_what_needs_a_look() {
        let summary = |total: u32| {
            let yaml = SMALL_DEGREE.replace("total_credits: 3", &format!("total_credits: {total}"));
            let program = nu_analytics::core::degree::parse_degree_yaml(&yaml).expect("reads");
            let limits = nu_analytics::core::degree::audit::PrerequisiteShareLimits {
                warning: 0.0,
                note: 0.0,
            };
            summary_lines(&Audit::of(&program, 4, limits), 4)
        };
        // One course of one has no prerequisite, which gets a note.
        assert_eq!(
            summary(3),
            [
                "✓ Audit passed with no critical issues.",
                "  ⚠ Document findings: 1 (score 1)"
            ]
        );
        let lines = summary(120);
        assert!(lines[0].contains("Validation warnings"), "{lines:?}");
        assert!(
            lines.last().unwrap().contains("Document findings"),
            "{lines:?}"
        );
    }

    #[test]
    fn test_validate_degree_allows_an_unmatched_pattern_only_when_asked() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("pool.yaml");
        std::fs::write(
            &path,
            r#"
degree: {id: pool, institution: T, program: T, total_credits: 7, gpa_minimum: 2.0}
requirements:
  core: {name: Core, type: all, category: major, courses: [CS101]}
  humanities: {name: Hum, type: select, category: gen_ed, credits: 3, from: {pattern: "HUM:100+"}}
courses:
  CS101: {title: Intro, prefix: CS, number: "101", credits: 4}
"#,
        )
        .expect("write");
        assert!(
            validate_degree(&path, ValidationOptions::default(), false).is_err(),
            "an unmatched pattern is an error by default"
        );
        let allowed = ValidationOptions {
            allow_unmatched_patterns: true,
        };
        assert_eq!(validate_degree(&path, allowed, false), Ok(()));
    }

    /// A document with findings of these severities.
    fn audited(title: &str, severities: &[u8]) -> Audited {
        use nu_analytics::core::degree::audit_score::{Finding, FindingCode};
        let findings = severities.iter().map(|&severity| Finding {
            severity,
            code: FindingCode::CreditGap,
            message: format!("Found\n{severity}."),
        });
        let squares = severities
            .iter()
            .map(|&severity| u32::from(severity).pow(2));
        Audited {
            title: title.to_string(),
            score: AuditScore {
                findings: findings.collect(),
                score: squares.sum(),
                worst_severity: severities.iter().copied().max().unwrap_or(0),
            },
            is_valid: true,
        }
    }

    #[test]
    fn test_findings_are_listed_with_their_severity_and_the_score() {
        assert_eq!(
            findings_lines(&audited("A", &[3, 2, 1]).score),
            [
                "⚠ Likely wrong (3): Found\u{fffd}3.",
                "⚠ Needs checking (2): Found\u{fffd}2.",
                "⚠ Note (1): Found\u{fffd}1.",
                "  Score 14, the squares of these added up",
            ]
        );
        assert_eq!(
            findings_lines(&AuditScore::default()),
            ["✓ Nothing in the document looks like a mistake (score 0)."]
        );
    }

    #[test]
    fn test_audited_files_are_ranked_by_the_worst_finding_and_then_by_score() {
        let files = [
            ("d.yaml", audited("D", &[])),
            ("b.yaml", audited("B", &[2, 2, 2])),
            ("c.yaml", audited("C", &[1])),
            ("a.yaml", audited("A\u{1b}[2J", &[3, 2])),
            ("e.yaml", audited("E", &[3])),
            ("f.yaml", audited("F", &[])),
        ];
        let files = files.map(|(file, one)| (file.to_string(), one));
        assert_eq!(
            ranking_lines(&files, &["x.yaml".to_string()])[2..],
            [
                "Worst  Score  File",
                "    -      -  x.yaml  could not be read",
                "    3     13  a.yaml  A\u{fffd}[2J",
                "    3      9  e.yaml  E",
                "    2     12  b.yaml  B",
                "    1      1  c.yaml  C",
                "    0      0  d.yaml  D",
                "    0      0  f.yaml  F",
            ]
        );
    }
}
