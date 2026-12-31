//! Degree audit tool
//!
//! Provides the `audit_degree` MCP tool that performs a comprehensive audit
//! of a degree YAML: validation, missing prerequisites detection, and deep
//! prerequisite chain analysis.

use crate::core::config::AuditConfig;
use crate::core::degree::audit::{
    find_missing_intermediate_prereqs, Audit, DeepChainResult, MissingIntermediateFinding,
    PrerequisiteShareLimits, Remark,
};
use crate::core::degree::audit_score::AuditScore;
use crate::core::degree::parse_degree_auto;
use crate::core::DegreeProgram;
use crate::mcp::tools::shared::{
    format_degree_parse_error, DegreeSourceArgs, ToolFollowup, TOOL_ANALYZE_DEGREE,
    TOOL_GET_COURSE_DETAIL, TOOL_RENDER_PLAN_GRAPH, TOOL_VALIDATE_DEGREE,
};
use rmcp::schemars;
use serde::{Deserialize, Serialize};

// ============================================================================
// Request/Response Types
// ============================================================================

/// Request parameters for the `audit_degree` tool
///
/// The degree comes from `source`: exactly one of `degree` (a `sample:`, `cache:` or
/// stored reference), `content` (inline) or `path` (a file on the server).
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct AuditDegreeRequest {
    /// Where the degree comes from: exactly one of `degree`, `content`, `path`.
    #[serde(flatten)]
    pub source: DegreeSourceArgs,

    /// Prerequisite chain depth threshold (default: 4, as for `degree audit`)
    #[schemars(description = "Minimum chain length to flag as deep (default: 4)")]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_usize")]
    pub chain_threshold: Option<usize>,

    /// Surface `missing_intermediate_prereqs` findings — heuristic same-subject
    /// "course C declares prereq A, but B (same subject, also prereqs A,
    /// numerically between) may belong in C's chain" warnings. Defaults to
    /// `true`. Turn off when you've vetted the catalog and want a quieter
    /// audit response.
    #[schemars(
        description = "Include missing-intermediate prerequisite findings (default true). Heuristic: flags courses where a same-subject sibling sits numerically between a declared prereq and the consuming course and shares the same prereq."
    )]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_bool")]
    pub include_missing_intermediate_prereqs: Option<bool>,

    /// Below which part of its courses having a prerequisite recorded the degree gets a
    /// warning.
    #[schemars(
        description = "prerequisite_remark warns below this part of courses with a prerequisite recorded (default 0.15)"
    )]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_f64")]
    pub prerequisite_share_warning: Option<f64>,

    /// Up to which part it gets a note.
    #[schemars(description = "prerequisite_remark notes up to this part (default 0.25)")]
    #[serde(default, deserialize_with = "crate::core::json::deserialize_opt_f64")]
    pub prerequisite_share_note: Option<f64>,
}

impl AuditDegreeRequest {
    /// The limits asked for, or the usual ones.
    #[must_use]
    pub fn prerequisite_share_limits(&self) -> PrerequisiteShareLimits {
        let usual = PrerequisiteShareLimits::default();
        PrerequisiteShareLimits {
            warning: self.prerequisite_share_warning.unwrap_or(usual.warning),
            note: self.prerequisite_share_note.unwrap_or(usual.note),
        }
    }
}

/// A course missing expected prerequisites
#[derive(Debug, Serialize)]
pub struct MissingPrereqInfo {
    /// Course key
    pub course: String,
    /// Detected course level (e.g., 2000, 300)
    pub level: u32,
    /// Whether this course belongs to the degree's `major_subjects` set.
    /// `"internal_missing_prereq"` for courses in the program's own subjects
    /// (the actionable signal); `"external_missing_prereq"` for cross-listed
    /// or supporting-department courses that legitimately don't have CS
    /// prereqs (typically noise). `"unknown_scope"` when `major_subjects`
    /// is not declared.
    pub kind: &'static str,
}

/// One branch of a deep prerequisite chain. Lets callers consume the chain
/// as structured data instead of parsing the legacy `chain` string.
#[derive(Debug, Serialize)]
pub struct DeepChainBranch {
    /// Number of courses in this branch
    pub length: usize,
    /// Courses in this branch, in dependency order (leaf → immediate prereq)
    pub path: Vec<String>,
}

/// One possible missing-intermediate prerequisite finding, surfaced as JSON.
///
/// Heuristic only — see [`find_missing_intermediate_prereqs`] for the
/// matching rules and known limitations. Always a soft signal; never a hard
/// error.
#[derive(Debug, Serialize)]
pub struct MissingIntermediateInfo {
    /// Course that may be skipping an intermediary (e.g. `"CS165"`).
    pub course_id: String,
    /// Prereq the course declares directly (e.g. `"CS150B"`).
    pub declared_prereq: String,
    /// Same-subject candidate intermediate course (e.g. `"CS164"`).
    pub suggested_intermediate: String,
    /// Human-readable explanation, ready to surface to a caller.
    pub rationale: String,
}

impl From<DeepChainResult> for DeepChainInfo {
    fn from(entry: DeepChainResult) -> Self {
        let max_depth = entry.max_depth();
        let branches = entry.branches.into_iter().map(|path| DeepChainBranch {
            length: path.len(),
            path,
        });
        Self {
            course: entry.course,
            max_depth,
            branch_lengths: entry.branch_lengths,
            chain: entry.chain,
            branches: branches.collect(),
        }
    }
}

impl From<MissingIntermediateFinding> for MissingIntermediateInfo {
    fn from(f: MissingIntermediateFinding) -> Self {
        Self {
            course_id: f.course_id,
            declared_prereq: f.declared_prereq,
            suggested_intermediate: f.suggested_intermediate,
            rationale: f.rationale,
        }
    }
}

/// A course with a deep prerequisite chain
#[derive(Debug, Serialize)]
pub struct DeepChainInfo {
    /// Course key
    pub course: String,
    /// Maximum chain branch length
    pub max_depth: usize,
    /// Formatted branch lengths (e.g., "5, 3"). Kept for display; for
    /// programmatic use prefer `branches`.
    pub branch_lengths: String,
    /// Formatted chain representation. Kept for display; for programmatic
    /// use prefer `branches`.
    pub chain: String,
    /// Structured branches: each entry has `length` and the ordered course
    /// `path`. Mirrors the data behind `chain` / `branch_lengths`.
    pub branches: Vec<DeepChainBranch>,
}

/// Complete audit response
#[derive(Debug, Default, Serialize)]
pub struct AuditResponse {
    /// Whether the degree has no critical issues ([`Audit::passed`])
    pub passed: bool,
    /// What is likely wrong with the document, with a severity for each finding, and what
    /// they come to. It ranks documents by which to look at first. Not there for text that
    /// cannot be read, which goes before all of them.
    #[serde(flatten)]
    pub score: Option<AuditScore>,
    /// Parse error if YAML couldn't be parsed
    pub parse_error: Option<String>,

    /// Validation errors count
    pub validation_errors: usize,
    /// Validation warnings count
    pub validation_warnings: usize,
    /// Formatted validation report
    pub validation_report: String,

    /// Upper-level courses without prerequisites
    pub missing_prerequisites: Vec<MissingPrereqInfo>,

    /// Possible missing intermediate prerequisites — heuristic findings
    /// where a same-subject sibling course sits numerically between a
    /// declared prereq and the consuming course. Empty (and skipped from
    /// the JSON output) when nothing is detected or the caller passed
    /// `include_missing_intermediate_prereqs=false`.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub missing_intermediate_prereqs: Vec<MissingIntermediateInfo>,

    /// Courses with deep prerequisite chains
    pub deep_chains: Vec<DeepChainInfo>,
    /// Courses whose chain was not looked at, in a degree whose prerequisites have more paths
    /// than the audit follows. Left out where there are none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deep_chains_not_checked: Option<usize>,
    /// Threshold used for deep chain detection
    pub chain_threshold: usize,

    /// Degree context (if parseable)
    pub degree_name: Option<String>,
    /// Institution name
    pub institution: Option<String>,
    /// Total courses defined
    pub total_courses: usize,
    /// The courses with a prerequisite recorded.
    pub courses_with_prerequisites: usize,
    /// Their part of all courses, which says how complete the document is. Null when it
    /// defines no courses.
    pub prerequisite_share: Option<f64>,
    /// What to say of a low share. Null when it is not low.
    pub prerequisite_remark: Option<Remark>,
    /// Structured hints about the next MCP call worth making, based on the
    /// audit outcome (deep chains → render the worst plan, etc.).
    pub tool_followups: Vec<ToolFollowup>,
}

// ============================================================================
// Tool Implementation
// ============================================================================

/// Execute the `audit_degree` tool
#[must_use]
pub fn execute(
    yaml_content: &str,
    chain_threshold: Option<usize>,
    include_missing_intermediate_prereqs: bool,
    limits: PrerequisiteShareLimits,
) -> AuditResponse {
    let threshold =
        chain_threshold.unwrap_or_else(|| AuditConfig::default().prerequisite_chain_threshold);

    // Parse the degree (YAML or unified/ai-landscape JSON, auto-detected).
    let program = match parse_degree_auto(yaml_content) {
        Ok((p, _warnings)) => p,
        Err(e) => {
            return AuditResponse {
                parse_error: Some(format_degree_parse_error(&e)),
                chain_threshold: threshold,
                tool_followups: vec![ToolFollowup {
                    tool: TOOL_VALIDATE_DEGREE,
                    reason: "audit_degree couldn't parse the YAML; validate_degree surfaces the parse error in a more structured form.".to_string(),
                    suggested_args: serde_json::json!({}),
                }],
                ..AuditResponse::default()
            };
        }
    };

    let audit = Audit::of(&program, threshold, limits);
    let passed = audit.passed();
    let missing_prerequisites: Vec<MissingPrereqInfo> = audit
        .missing_prerequisites
        .into_iter()
        .map(|(course, level)| MissingPrereqInfo {
            kind: classify_prereq_scope(&course, &program),
            course,
            level,
        })
        .collect();
    let chains = audit.deep_chains;
    let deep_chains: Vec<DeepChainInfo> =
        chains.found.into_iter().map(DeepChainInfo::from).collect();
    // Heuristic, so they do not count in `passed`.
    let missing_intermediate_prereqs = if include_missing_intermediate_prereqs {
        let found = find_missing_intermediate_prereqs(&program).into_iter();
        found.map(MissingIntermediateInfo::from).collect()
    } else {
        Vec::new()
    };

    AuditResponse {
        passed,
        score: Some(audit.score),
        parse_error: None,
        validation_errors: audit.validation.errors.len(),
        validation_warnings: audit.validation.warnings.len(),
        validation_report: audit.validation.format_report(),
        tool_followups: build_audit_followups(passed, &missing_prerequisites, &deep_chains),
        missing_prerequisites,
        missing_intermediate_prereqs,
        deep_chains,
        deep_chains_not_checked: (chains.not_checked > 0).then_some(chains.not_checked),
        chain_threshold: threshold,
        degree_name: Some(program.degree.name.clone()),
        institution: program.degree.institution.clone(),
        total_courses: program.courses.len(),
        courses_with_prerequisites: audit.recorded.with,
        prerequisite_share: audit.recorded.share(),
        prerequisite_remark: audit.remark,
    }
}

/// Build follow-up suggestions for an audit response.
fn build_audit_followups(
    passed: bool,
    missing_prereqs: &[MissingPrereqInfo],
    deep_chains: &[DeepChainInfo],
) -> Vec<ToolFollowup> {
    let mut followups = Vec::new();
    if let Some(worst) = deep_chains.iter().max_by_key(|d| d.max_depth) {
        followups.push(ToolFollowup {
            tool: TOOL_RENDER_PLAN_GRAPH,
            reason: format!(
                "Deepest chain found on {} ({} steps); the longest path graph shows the chain in context.",
                worst.course, worst.max_depth,
            ),
            suggested_args: serde_json::json!({ "plan_category": "longest" }),
        });
    }
    let internal_missing = missing_prereqs
        .iter()
        .filter(|m| m.kind == "internal_missing_prereq")
        .count();
    if internal_missing > 0 {
        followups.push(ToolFollowup {
            tool: TOOL_GET_COURSE_DETAIL,
            reason: format!(
                "{internal_missing} internal upper-level course(s) lack prerequisites — get_course_detail returns each course's requirement references + dependents so you can decide whether to add them."
            ),
            suggested_args: serde_json::json!({}),
        });
    }
    if passed {
        followups.push(ToolFollowup {
            tool: TOOL_ANALYZE_DEGREE,
            reason: "Audit passed; analyze_degree computes plan-level metrics + selected plans for the report.".to_string(),
            suggested_args: serde_json::json!({}),
        });
    }
    followups
}

/// Execute and serialize the result as JSON
#[must_use]
pub fn execute_json(
    yaml_content: &str,
    chain_threshold: Option<usize>,
    include_missing_intermediate_prereqs: bool,
    limits: PrerequisiteShareLimits,
) -> String {
    let response = execute(
        yaml_content,
        chain_threshold,
        include_missing_intermediate_prereqs,
        limits,
    );
    crate::core::json::to_json_pretty(&response)
}

// ============================================================================
// Audit Helpers
// ============================================================================

/// Tag a missing-prereq finding as internal (subject in `major_subjects`),
/// external (subject not in `major_subjects`), or unknown when the program
/// did not declare its `major_subjects`. Lets callers filter the noisy
/// external-department findings (e.g. cross-listed JTC/MGT courses that
/// legitimately don't carry CS prereqs) without losing internal coverage.
fn classify_prereq_scope(course_key: &str, program: &DegreeProgram) -> &'static str {
    match program.is_of_major(course_key) {
        Some(true) => "internal_missing_prereq",
        Some(false) => "external_missing_prereq",
        None => "unknown_scope",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::degree::audit::RemarkLevel;

    const VALID_YAML: &str = r#"
degree:
  id: test-degree
  institution: Test University
  program: Test Program
  total_credits: 120
  gpa_minimum: 2.0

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

    /// Issue 34: a document of `defined` courses of which `with` have a prerequisite.
    fn degree_with(with: usize, defined: usize) -> String {
        let courses: Vec<String> = (0..defined)
            .map(|i| {
                let needs = if i > 0 && i <= with {
                    ", prerequisites: CS0"
                } else {
                    ""
                };
                format!("  CS{i}: {{ title: C, prefix: CS, number: '{i}', credits: 3{needs} }}\n")
            })
            .collect();
        format!(
            "degree: {{ id: t, name: T }}\nrequirements: {{}}\ncourses:\n{}",
            courses.concat()
        )
    }

    /// By the prefix a course states: `CSCIA200` is a course of CSCI.
    #[test]
    fn a_missing_prerequisite_is_internal_when_the_course_is_of_the_major() {
        let yaml = |subjects: &str| {
            format!(
                "degree: {{ id: t, name: T{subjects} }}\nrequirements: {{}}\ncourses:\n  \
                 CSCIA100: {{ title: A, prefix: CSCI, number: A100, credits: 3 }}\n  \
                 CSCIA200: {{ title: B, prefix: CSCI, number: A200, credits: 3 }}\n  \
                 MATH300: {{ title: C, prefix: MATH, number: '300', credits: 3 }}\n"
            )
        };
        let kinds = |subjects: &str| {
            let usual = PrerequisiteShareLimits::default();
            let missing = execute(&yaml(subjects), None, false, usual).missing_prerequisites;
            missing.iter().map(|of| of.kind).collect::<Vec<_>>()
        };
        assert_eq!(
            kinds(", major_subjects: [CSCI]"),
            ["internal_missing_prereq", "external_missing_prereq"]
        );
        assert_eq!(kinds(""), ["unknown_scope", "unknown_scope"]);
    }

    /// Clients send numbers as text at times, and every other number was read as one.
    #[test]
    fn the_share_limits_are_read_from_text_too() {
        let request: AuditDegreeRequest = serde_json::from_value(serde_json::json!({
            "degree": "sample:csu",
            "chain_threshold": "4",
            "prerequisite_share_warning": "0.1",
            "prerequisite_share_note": 0.2,
        }))
        .expect("reads");
        let limits = request.prerequisite_share_limits();
        assert_eq!((limits.warning, limits.note), (0.1, 0.2));
        assert_eq!(request.chain_threshold, Some(4));
    }

    #[test]
    fn few_recorded_prerequisites_are_remarked_on_by_how_few_they_are() {
        let audit = |with: usize, defined: usize, limits: PrerequisiteShareLimits| {
            let response = execute(&degree_with(with, defined), None, false, limits);
            assert_eq!(response.courses_with_prerequisites, with);
            (
                response.prerequisite_share.expect("courses"),
                response.prerequisite_remark,
            )
        };
        let usual = PrerequisiteShareLimits::default();
        let level = |with, defined| audit(with, defined, usual).1.map(|remark| remark.level);
        // 10%, 14.9%, 15%, 25% and just above.
        assert_eq!(level(4, 40), Some(RemarkLevel::Warning));
        assert_eq!(level(149, 1000), Some(RemarkLevel::Warning));
        assert_eq!(level(15, 100), Some(RemarkLevel::Note));
        assert_eq!(level(25, 100), Some(RemarkLevel::Note));
        assert_eq!(level(26, 100), None);
        let (share, remark) = audit(4, 40, usual);
        assert!((share - 0.1).abs() < 1e-12);
        let message = remark.expect("a warning").message;
        assert!(
            message.starts_with("4 of 40 courses (10.0%) have a prerequisite"),
            "{message}"
        );
        let strict = PrerequisiteShareLimits {
            warning: 0.3,
            note: 0.5,
        };
        let level = |with| audit(with, 10, strict).1.map(|remark| remark.level);
        assert_eq!(level(2), Some(RemarkLevel::Warning));
        assert_eq!((level(3), level(6)), (Some(RemarkLevel::Note), None));

        let none = execute(
            "degree: { id: t, name: T }\nrequirements: {}\ncourses: {}\n",
            None,
            false,
            usual,
        );
        assert_eq!(
            (none.prerequisite_share, none.prerequisite_remark),
            (None, None)
        );
    }

    #[test]
    fn test_audit_valid_degree() {
        let response = execute(VALID_YAML, None, false, PrerequisiteShareLimits::default());
        assert!(response.parse_error.is_none());
        assert_eq!(response.total_courses, 2);
        assert_eq!(response.degree_name, Some("Test Program".to_string()));
    }

    #[test]
    fn test_audit_malformed_yaml() {
        let response = execute(
            "not: valid: yaml: {{",
            None,
            false,
            PrerequisiteShareLimits::default(),
        );
        assert!(!response.passed);
        assert!(response.parse_error.is_some());
    }

    #[test]
    fn test_audit_json_output() {
        let json = execute_json(VALID_YAML, None, false, PrerequisiteShareLimits::default());
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert!(parsed["total_courses"].as_u64().unwrap() > 0);
    }

    #[test]
    fn test_extract_course_level() {
        use crate::core::degree::audit::extract_course_level;
        assert_eq!(extract_course_level("CS1000"), Some(1000));
        assert_eq!(extract_course_level("CS2510"), Some(2000));
        assert_eq!(extract_course_level("MATH156"), Some(100));
        assert_eq!(extract_course_level("CS101"), Some(100));
    }

    /// A degree passed on the command line and failed here, for a chain of three courses.
    #[test]
    fn a_chain_is_as_deep_here_as_for_the_command() {
        let limits = PrerequisiteShareLimits::default();
        let response = execute(VALID_YAML, None, false, limits);
        let command = crate::core::config::Config::from_defaults().audit;
        assert_eq!(
            response.chain_threshold,
            command.prerequisite_chain_threshold
        );
    }

    #[test]
    fn test_audit_with_custom_threshold() {
        let response = execute(
            VALID_YAML,
            Some(1),
            false,
            PrerequisiteShareLimits::default(),
        );
        // With threshold 1, even CS201 (1 prereq) might be flagged
        assert!(response.parse_error.is_none());
        assert_eq!(response.chain_threshold, 1);
    }

    #[test]
    fn test_classify_prereq_scope_uses_major_subjects() {
        // CS101 anchors the lowest level so CS300/MGT340 register as
        // upper-level missing-prereq findings.
        let yaml = r#"
degree:
  id: test
  institution: T
  program: T
  total_credits: 120
  gpa_minimum: 2.0
  major_subjects: ["CS"]

requirements:
  intro:
    name: Intro
    type: all
    category: major
    courses: [CS101, CS300, MGT340]

courses:
  CS101:
    title: Intro CS
    prefix: CS
    number: "101"
    credits: 4
  CS300:
    title: Upper CS
    prefix: CS
    number: "300"
    credits: 4
  MGT340:
    title: External
    prefix: MGT
    number: "340"
    credits: 3
"#;
        let response = execute(yaml, None, false, PrerequisiteShareLimits::default());
        let cs = response
            .missing_prerequisites
            .iter()
            .find(|m| m.course == "CS300")
            .expect("CS300 should be in missing_prerequisites");
        let mgt = response
            .missing_prerequisites
            .iter()
            .find(|m| m.course == "MGT340")
            .expect("MGT340 should be in missing_prerequisites");
        assert_eq!(cs.kind, "internal_missing_prereq");
        assert_eq!(mgt.kind, "external_missing_prereq");
    }

    #[test]
    fn test_classify_prereq_scope_unknown_when_major_subjects_absent() {
        let yaml = r#"
degree:
  id: test
  institution: T
  program: T
  total_credits: 120
  gpa_minimum: 2.0

requirements:
  intro:
    name: Intro
    type: all
    category: major
    courses: [CS101, CS300]

courses:
  CS101:
    title: Intro CS
    prefix: CS
    number: "101"
    credits: 4
  CS300:
    title: Upper CS
    prefix: CS
    number: "300"
    credits: 4
"#;
        let response = execute(yaml, None, false, PrerequisiteShareLimits::default());
        let cs = response
            .missing_prerequisites
            .iter()
            .find(|m| m.course == "CS300")
            .expect("CS300 should be in missing_prerequisites");
        assert_eq!(cs.kind, "unknown_scope");
    }

    /// 40 terms of two courses, each of which needs both before it, have 2^40 paths. The audit
    /// answers, and says how many courses it did not look at.
    #[test]
    fn the_courses_a_search_did_not_get_to_are_counted() {
        let both = (0..40).flat_map(|term| ["A", "B"].map(|side| (side, term)));
        let courses = both.map(|(side, term): (&str, usize)| {
            let before = term.checked_sub(1);
            let needs = before.map(|t| format!(", prerequisites: \"A{t} & B{t}\""));
            format!(
                "  {side}{term}: {{title: C, prefix: {side}, number: \"{term}\", credits: 3{}}}\n",
                needs.unwrap_or_default()
            )
        });
        let courses: String = courses.collect();
        let yaml = format!(
            "degree: {{id: t, name: T, degree_type: BS, system_type: semester, \
             major_subjects: [A, B]}}\nrequirements:\n  core: {{type: all, courses: [A39]}}\n\
             courses:\n{courses}"
        );
        let response = execute(&yaml, None, false, PrerequisiteShareLimits::default());
        assert_eq!(response.parse_error, None);
        let not_checked = response.deep_chains_not_checked.expect("some");
        assert!(response.deep_chains.len() > 4, "{not_checked}");
        assert!((10..75).contains(&not_checked), "{not_checked}");
        assert!(!response.passed);
    }

    #[test]
    fn test_deep_chain_branches_array_present() {
        // A 4-deep chain should appear in deep_chains (threshold defaults to 3)
        // with a structured branches array carrying the path.
        let yaml = r#"
degree:
  id: test
  institution: T
  program: T
  total_credits: 120
  gpa_minimum: 2.0
  major_subjects: ["CS"]

requirements:
  intro:
    name: Intro
    type: all
    category: major
    courses: [CS400]

courses:
  CS100:
    title: A
    prefix: CS
    number: "100"
    credits: 3
  CS200:
    title: B
    prefix: CS
    number: "200"
    credits: 3
    prerequisites_raw: "CS100"
  CS300:
    title: C
    prefix: CS
    number: "300"
    credits: 3
    prerequisites_raw: "CS200"
  CS400:
    title: D
    prefix: CS
    number: "400"
    credits: 3
    prerequisites_raw: "CS300"
"#;
        let response = execute(yaml, Some(3), false, PrerequisiteShareLimits::default());
        let cs400 = response
            .deep_chains
            .iter()
            .find(|d| d.course == "CS400")
            .expect("CS400 should be flagged as a deep chain");
        assert!(
            !cs400.branches.is_empty(),
            "deep_chain entry must include a structured branches array"
        );
        let branch = &cs400.branches[0];
        assert_eq!(branch.length, branch.path.len());
        assert!(branch.length >= 3);
        assert!(
            branch.path.iter().any(|c| c == "CS100"),
            "path should include CS100 leaf"
        );
    }

    #[test]
    fn test_tool_followups_suggest_render_plan_graph_on_deep_chains() {
        // 4-deep chain CS100 → CS200 → CS300 → CS400 triggers the audit
        // deep-chain finder; the response should propose visualising it.
        let yaml = r#"
degree:
  id: t
  institution: T
  program: T
  total_credits: 12
  gpa_minimum: 2.0
  major_subjects: ["CS"]

requirements:
  intro:
    name: Intro
    type: all
    category: major
    courses: [CS400]

courses:
  CS100:
    title: A
    prefix: CS
    number: "100"
    credits: 3
  CS200:
    title: B
    prefix: CS
    number: "200"
    credits: 3
    prerequisites_raw: "CS100"
  CS300:
    title: C
    prefix: CS
    number: "300"
    credits: 3
    prerequisites_raw: "CS200"
  CS400:
    title: D
    prefix: CS
    number: "400"
    credits: 3
    prerequisites_raw: "CS300"
"#;
        let response = execute(yaml, Some(3), false, PrerequisiteShareLimits::default());
        assert!(!response.deep_chains.is_empty());
        assert!(
            response
                .tool_followups
                .iter()
                .any(|f| f.tool == "render_plan_graph"),
            "deep chains must trigger a render_plan_graph followup; got {:?}",
            response.tool_followups
        );
    }

    #[test]
    fn test_tool_followups_suggest_course_detail_on_internal_missing_prereq() {
        // CS300 is upper-level + in major_subjects but declares no prereqs.
        // Audit tags it as internal_missing_prereq → followup should point at
        // get_course_detail so the caller can inspect requirement references.
        let yaml = r#"
degree:
  id: t
  institution: T
  program: T
  total_credits: 8
  gpa_minimum: 2.0
  major_subjects: ["CS"]

requirements:
  intro:
    name: Intro
    type: all
    category: major
    courses: [CS101, CS300]

courses:
  CS101:
    title: Intro CS
    prefix: CS
    number: "101"
    credits: 4
  CS300:
    title: Upper CS
    prefix: CS
    number: "300"
    credits: 4
"#;
        let response = execute(yaml, None, false, PrerequisiteShareLimits::default());
        assert!(response
            .missing_prerequisites
            .iter()
            .any(|m| m.kind == "internal_missing_prereq"));
        assert!(
            response
                .tool_followups
                .iter()
                .any(|f| f.tool == "get_course_detail"),
            "internal missing prereqs must trigger get_course_detail; got {:?}",
            response.tool_followups
        );
    }

    #[test]
    fn test_audit_surfaces_missing_intermediate_when_flag_is_on() {
        // CSU-style chain gap: CS165 declares CS150B; CS164 belongs in
        // between. Audit must surface the heuristic finding when the
        // opt-in flag is set.
        let yaml = r#"
degree:
  id: csu-style
  institution: T
  program: T
  total_credits: 12
  gpa_minimum: 2.0
  major_subjects: ["CS"]

requirements:
  intro:
    name: Intro
    type: all
    category: major
    courses: [CS150B, CS164, CS165]

courses:
  CS150B:
    title: Intro CS
    prefix: CS
    number: "150"
    credits: 4
  CS164:
    title: Data Structures
    prefix: CS
    number: "164"
    credits: 4
    prerequisites_raw: "CS150B"
  CS165:
    title: Algorithms
    prefix: CS
    number: "165"
    credits: 4
    prerequisites_raw: "CS150B"
"#;
        let response = execute(yaml, None, true, PrerequisiteShareLimits::default());
        assert!(
            response
                .missing_intermediate_prereqs
                .iter()
                .any(|f| f.course_id == "CS165"
                    && f.declared_prereq == "CS150B"
                    && f.suggested_intermediate == "CS164"),
            "expected CS165 finding pointing at CS164; got {:?}",
            response.missing_intermediate_prereqs
        );
    }

    #[test]
    fn test_audit_omits_missing_intermediate_when_flag_is_off() {
        // Same YAML; flag off → field empty (and skipped from JSON).
        let yaml = r#"
degree:
  id: csu-style-off
  institution: T
  program: T
  total_credits: 12
  gpa_minimum: 2.0
  major_subjects: ["CS"]

requirements:
  intro:
    name: Intro
    type: all
    category: major
    courses: [CS150B, CS164, CS165]

courses:
  CS150B:
    title: Intro CS
    prefix: CS
    number: "150"
    credits: 4
  CS164:
    title: Data Structures
    prefix: CS
    number: "164"
    credits: 4
    prerequisites_raw: "CS150B"
  CS165:
    title: Algorithms
    prefix: CS
    number: "165"
    credits: 4
    prerequisites_raw: "CS150B"
"#;
        let response = execute(yaml, None, false, PrerequisiteShareLimits::default());
        assert!(response.missing_intermediate_prereqs.is_empty());
        let json = execute_json(yaml, None, false, PrerequisiteShareLimits::default());
        assert!(
            !json.contains("missing_intermediate_prereqs"),
            "field must be skipped from JSON when empty"
        );
    }

    #[test]
    fn test_audit_scores_what_it_finds() {
        let yaml = |courses: &str| {
            format!(
                "degree: {{ name: T, degree_type: BS, system_type: semester, total_credits: 14 }}
requirements:
  r: {{ type: all, category: major, courses: [{courses}] }}
courses:
  CS1: {{ name: A, prefix: CS, number: '1', credits: 3 }}
  CS2: {{ name: B, prefix: CS, number: '2', credits: 3, prerequisites: CS1 }}
"
            )
        };
        let audit = |courses: &str| -> serde_json::Value {
            let limits = PrerequisiteShareLimits::default();
            let response = execute(&yaml(courses), None, true, limits);
            serde_json::to_value(response).expect("json")
        };
        // X1 counts 3 credits, so 9 of 14 are laid out.
        let one = audit("CS1, CS2, X1");
        assert_eq!(one["passed"], false);
        assert_eq!(
            (&one["score"], &one["worst_severity"]),
            (&9.into(), &3.into())
        );
        assert_eq!(one["findings"][0]["code"], "undefined_course");
        let two = audit("CS1, CS2");
        assert_eq!(
            (&two["score"], &two["worst_severity"]),
            (&4.into(), &2.into())
        );
        assert_eq!(two["findings"][0]["code"], "credit_gap");
        assert_eq!(two["findings"].as_array().map(Vec::len), Some(1));
        // A text that is no degree has no score, which would rank it as a clean one.
        let none = serde_json::to_value(execute(
            "no: degree",
            None,
            true,
            PrerequisiteShareLimits::default(),
        ));
        let none = none.expect("json");
        assert!(none.get("score").is_none() && none.get("worst_severity").is_none());
        assert!(none["parse_error"].is_string());
    }

    #[test]
    fn test_audit_detects_missing_course() {
        let yaml = r#"
degree:
  id: test
  institution: Test
  program: Test
  total_credits: 120
  gpa_minimum: 2.0

requirements:
  intro:
    name: Intro
    type: all
    category: major
    courses:
      - CS101
      - CS999

courses:
  CS101:
    title: Intro
    prefix: CS
    number: "101"
    credits: 4
"#;
        let response = execute(yaml, None, false, PrerequisiteShareLimits::default());
        assert!(!response.passed);
        assert!(response.validation_errors > 0);
    }
}
