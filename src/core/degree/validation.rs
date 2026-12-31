//! Validation framework for degree programs

use super::audit::collect_from_requirement;
use super::course_pattern::{self, is_unrestricted, ExactNumber};
use super::course_reference::{expand_course_list, for_each_pattern, CourseReference};
use super::RequirementResolver;
use crate::core::models::course::Course;
use crate::core::models::dag::DAG;
use crate::core::models::degree::{FromClause, Requirement, RequirementType};
use crate::core::models::DegreeProgram;
use crate::core::prerequisite_parser::{self, PrereqExpr};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::{self, Write as _};

// ============================================================================
// Helper Functions - Common validation operations
// ============================================================================

/// The entries of `map` in key order, so findings list the same way in every run.
fn in_key_order<T>(map: &HashMap<String, T>) -> Vec<(&String, &T)> {
    let mut entries: Vec<(&String, &T)> = map.iter().collect();
    entries.sort_unstable_by_key(|(key, _)| *key);
    entries
}

/// The courses `course` cannot be taken without, in key order. An alternative is not one:
/// `(A | B) & C` strictly requires C.
fn strict_prerequisites(course: &Course) -> Vec<String> {
    let mut strict = course.prerequisites_raw.as_ref().map_or_else(
        || course.prerequisites.clone(),
        |raw| {
            prerequisite_parser::extract_strict_prerequisites(raw)
                .into_iter()
                .collect()
        },
    );
    strict.sort_unstable();
    strict
}

/// Validate a course reference string and check all referenced courses exist
///
/// Parses the course reference (handling bundles and equivalents) and validates
/// that all referenced courses exist in the course catalog.
///
/// # Arguments
/// * `course_key` - Course reference string to validate
/// * `req_id` - Requirement ID for error reporting
/// * `courses` - Course catalog to check against
/// * `result` - Validation result to add errors to
fn validate_course_reference(
    course_key: &str,
    req_id: &str,
    courses: &HashMap<String, Course>,
    result: &mut ValidationResult,
) {
    // Left as written by the parser: in a position it does not expand, malformed, or too
    // large. Named for what it is, not reported as a course called `[MATH141`.
    if let Some(reason) = super::group_choice::describe_unexpanded(course_key) {
        result.add_error(ValidationError::InvalidRequirement {
            requirement_id: req_id.to_string(),
            reason,
        });
        return;
    }
    match CourseReference::parse(course_key) {
        Ok(course_ref) => {
            for course in course_ref.courses() {
                if !courses.contains_key(course) {
                    result.add_error(ValidationError::MissingCourse {
                        course_key: course.to_string(),
                        requirement_id: req_id.to_string(),
                    });
                }
            }
        }
        Err(err) => {
            result.add_error(ValidationError::InvalidRequirement {
                requirement_id: req_id.to_string(),
                reason: format!("Invalid course reference '{course_key}': {err}"),
            });
        }
    }
}

/// Validate a list of course references
///
/// Iterates over a list of course reference strings and validates each one.
fn validate_course_list(
    course_list: &[String],
    req_id: &str,
    courses: &HashMap<String, Course>,
    result: &mut ValidationResult,
) {
    for course_key in course_list {
        validate_course_reference(course_key, req_id, courses, result);
    }
}

/// Result of validating a degree program
#[derive(Debug, Clone)]
pub struct ValidationResult {
    /// Whether the degree program is valid
    pub is_valid: bool,

    /// List of errors found
    pub errors: Vec<ValidationError>,

    /// List of warnings (non-fatal issues)
    pub warnings: Vec<ValidationWarning>,
}

/// Types of validation errors
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidationError {
    /// Circular prerequisite dependency detected
    CircularPrerequisite {
        /// The cycle path
        cycle: Vec<String>,
    },

    /// Course referenced in requirements doesn't exist
    MissingCourse {
        /// Course key that's missing
        course_key: String,
        /// Requirement ID that references it
        requirement_id: String,
    },

    /// Pattern in requirement doesn't match any courses
    PatternMatchesNoCourses {
        /// The pattern that matched nothing
        pattern: String,
        /// Requirement ID containing the pattern
        requirement_id: String,
    },

    /// Malformed pattern syntax
    InvalidPattern {
        /// The invalid pattern
        pattern: String,
        /// Why it's invalid
        reason: String,
        /// Requirement ID containing the pattern
        requirement_id: String,
    },

    /// Course prerequisite references non-existent course
    MissingPrerequisite {
        /// Course that has the prerequisite
        course_key: String,
        /// The missing prerequisite
        prerequisite_key: String,
    },

    /// Course corequisite references non-existent course
    MissingCorequisite {
        /// Course that has the corequisite
        course_key: String,
        /// The missing corequisite
        corequisite_key: String,
    },

    /// Requirement has invalid configuration
    InvalidRequirement {
        /// Requirement ID
        requirement_id: String,
        /// What's wrong with it
        reason: String,
    },

    /// Cross-listing is not bidirectional
    UnidirectionalCrossListing {
        /// Course that lists cross-listing
        course_key: String,
        /// Cross-listed course that doesn't list it back
        cross_listed_key: String,
    },
}

/// Types of validation warnings
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidationWarning {
    /// Course is defined but never referenced in requirements
    UnreferencedCourse {
        /// Course key that's not referenced
        course_key: String,
    },

    /// Cross-listed course doesn't exist
    MissingCrossListedCourse {
        /// Course that has the cross-listing
        course_key: String,
        /// Missing cross-listed course
        cross_listed_key: String,
    },

    /// Pattern could be more specific
    BroadPattern {
        /// The overly broad pattern
        pattern: String,
        /// Requirement ID
        requirement_id: String,
        /// Number of courses matched
        match_count: usize,
    },

    /// Course is implicitly required (prerequisite of a required course)
    HiddenRequirement {
        /// The implicit course
        course_key: String,
        /// The required course that depends on it (immediate parent)
        required_by: String,
        /// The chain of courses leading to this requirement (e.g., "A -> B -> C")
        dependency_chain: Vec<String>,
    },

    /// A required course has a prerequisite choice where none of the options are listed in the degree
    HiddenRequirementOption {
        /// The list of options (e.g., `["MATH120", "MATH124"]`)
        options: Vec<String>,
        /// The required course that triggers this choice
        required_by: String,
    },

    /// Pattern matched no enumerated courses, but the caller opted in to
    /// `allow_unmatched_patterns` so it's surfaced as a warning instead of
    /// an error. Common for external gen-ed pools (`*:100+`, `POLS:100+`)
    /// that aren't enumerated locally.
    PatternMatchesNoCoursesAllowed {
        /// The pattern that didn't match any enumerated course
        pattern: String,
        /// Requirement ID containing the pattern
        requirement_id: String,
    },

    /// An elective course requires another course that is itself only in an
    /// optional pool — students who pick the elective implicitly consume an
    /// additional pool slot. Could be intentional (a sequence within an
    /// elective bundle) but worth surfacing for advising review.
    ImpliedElectiveConstraint {
        /// The elective course that triggers the constraint
        elective: String,
        /// The prerequisite course that is also optional
        requires: String,
    },

    /// A course appears in two or more top-level requirements while the
    /// program has `allow_double_counting: false`. The plan generator does
    /// not currently enforce this flag, so it's a warning rather than an
    /// error — but the dual membership is almost certainly unintentional
    /// when the flag is set.
    DuplicateRequirementMembership {
        /// The duplicated course key
        course_key: String,
        /// IDs of the top-level requirements where the course appears
        requirement_ids: Vec<String>,
    },

    /// The fixed (`all`-requirement) credits plus the minimum credits any
    /// `select` requirement could contribute already exceed the program's
    /// stated `total_credits`. The stated total is unreachable from the
    /// requirements as written.
    CreditTotalUnreachable {
        /// `degree.total_credits` as written
        stated_total: u32,
        /// Sum of fixed (`all`) + minimum select-requirement credits
        minimum_required: u32,
    },

    /// The fixed credits plus the maximum any `select` requirement could
    /// contribute still falls below the stated `total_credits`. Students
    /// would need ungoverned electives to hit the total — worth confirming.
    CreditTotalImplausible {
        /// `degree.total_credits` as written
        stated_total: u32,
        /// Sum of fixed (`all`) + maximum select-requirement credits
        maximum_possible: u32,
    },
}

/// Options that adjust validation behavior.
///
/// Defaults preserve the original strict behavior; callers opt in to looser
/// modes when the YAML intentionally leaves some pools un-enumerated.
#[derive(Debug, Default, Clone, Copy)]
pub struct ValidationOptions {
    /// Treat `PatternMatchesNoCourses` as a warning instead of an error.
    /// Useful when a degree YAML references external pools (e.g. `*:100+`,
    /// `POLS:100+`) that aren't enumerated in the local `courses:` block.
    pub allow_unmatched_patterns: bool,
}

impl ValidationResult {
    /// Create a new validation result
    #[must_use]
    pub const fn new() -> Self {
        Self {
            is_valid: true,
            errors: Vec::new(),
            warnings: Vec::new(),
        }
    }

    /// Add an error to the result
    pub fn add_error(&mut self, error: ValidationError) {
        self.is_valid = false;
        self.errors.push(error);
    }

    /// Add a warning to the result
    pub fn add_warning(&mut self, warning: ValidationWarning) {
        self.warnings.push(warning);
    }

    /// Format errors and warnings as a human-readable string
    #[must_use]
    pub fn format_report(&self) -> String {
        let mut report = String::new();

        if self.is_valid {
            report.push_str("✓ Degree program is valid\n");
        } else {
            report.push_str("✗ Degree program has errors\n");
        }

        if !self.errors.is_empty() {
            let _ = write!(report, "\nErrors ({}): \n", self.errors.len());
            for (i, error) in self.errors.iter().enumerate() {
                let _ = writeln!(report, "  {}. {error}", i + 1);
            }
        }

        if !self.warnings.is_empty() {
            let _ = write!(report, "\nWarnings ({}): \n", self.warnings.len());

            // Group warnings by type
            let mut unreferenced = Vec::new();
            let mut missing_cross_listed = Vec::new();
            let mut broad_pattern = Vec::new();
            let mut hidden_req = Vec::new();
            let mut hidden_opts = Vec::new();
            let mut unmatched_patterns = Vec::new();
            let mut implied_elective = Vec::new();
            let mut duplicate_membership = Vec::new();
            let mut credit_total = Vec::new();

            for warning in &self.warnings {
                match warning {
                    ValidationWarning::UnreferencedCourse { .. } => unreferenced.push(warning),
                    ValidationWarning::MissingCrossListedCourse { .. } => {
                        missing_cross_listed.push(warning);
                    }
                    ValidationWarning::BroadPattern { .. } => broad_pattern.push(warning),
                    ValidationWarning::HiddenRequirement { .. } => hidden_req.push(warning),
                    ValidationWarning::HiddenRequirementOption { .. } => hidden_opts.push(warning),
                    ValidationWarning::PatternMatchesNoCoursesAllowed { .. } => {
                        unmatched_patterns.push(warning);
                    }
                    ValidationWarning::ImpliedElectiveConstraint { .. } => {
                        implied_elective.push(warning);
                    }
                    ValidationWarning::DuplicateRequirementMembership { .. } => {
                        duplicate_membership.push(warning);
                    }
                    ValidationWarning::CreditTotalUnreachable { .. }
                    | ValidationWarning::CreditTotalImplausible { .. } => {
                        credit_total.push(warning);
                    }
                }
            }

            // Helper to print a group
            let mut print_group = |title: &str, warnings: &[&ValidationWarning]| {
                if !warnings.is_empty() {
                    let _ = writeln!(report, "\n  {title}:");
                    for warning in warnings {
                        let _ = writeln!(report, "    - {warning}");
                    }
                }
            };

            print_group("Unreferenced Courses", &unreferenced);
            print_group("Hidden Requirements (Implicitly Required)", &hidden_req);
            print_group("Hidden Requirement Options (Implicit Choice)", &hidden_opts);
            print_group("Missing Cross-Listed Courses", &missing_cross_listed);
            print_group("Broad Patterns", &broad_pattern);
            print_group("Unmatched Patterns (External Pools)", &unmatched_patterns);
            print_group("Implied Elective Constraints", &implied_elective);
            print_group("Duplicate Requirement Membership", &duplicate_membership);
            print_group("Credit Total Plausibility", &credit_total);
        }

        report
    }
}

impl Default for ValidationResult {
    fn default() -> Self {
        Self::new()
    }
}

/// Validate a complete degree program with default options.
///
/// Performs comprehensive validation including:
/// - Circular prerequisite detection
/// - Course reference validation
/// - Pattern matching validation
/// - Requirement configuration validation
///
/// Equivalent to `validate_degree_program_with_options(program,
/// ValidationOptions::default())`. Use the `_with_options` variant to
/// loosen specific checks (e.g. allow patterns that match no enumerated
/// courses, for external gen-ed pools).
#[must_use]
pub fn validate_degree_program(program: &DegreeProgram) -> ValidationResult {
    validate_degree_program_with_options(program, ValidationOptions::default())
}

/// Validate a complete degree program with caller-supplied options.
#[must_use]
pub fn validate_degree_program_with_options(
    program: &DegreeProgram,
    opts: ValidationOptions,
) -> ValidationResult {
    let mut result = ValidationResult::new();

    // Build DAG for prerequisite validation (Strict only for cycle detection)
    let strict_dag = build_strict_dag_from_courses(&program.courses);

    // 1. Check for circular prerequisites
    validate_no_cycles(&strict_dag, &mut result);

    // 2. Validate course references in prerequisites and corequisites
    validate_course_prerequisites(&program.courses, &mut result);

    // 3. Validate requirements reference valid courses
    validate_requirements(&program.requirements, &program.courses, opts, &mut result);

    // 4. Validate cross-listing relationships
    validate_cross_listing(&program.courses, &mut result);

    // 5. Check for unreferenced courses
    check_unreferenced_courses(&program.requirements, &program.courses, &mut result);

    // 6. Catalog-correctness sweeps (Round 3): duplicate top-level
    //    requirement membership when `allow_double_counting=false`, implied
    //    elective constraints, and credit-total plausibility. Each is
    //    skipped quietly when its preconditions don't apply.
    check_duplicate_requirement_membership(program, &mut result);
    check_implied_elective_constraints(program, &mut result);
    check_credit_total_plausibility(program, &mut result);

    result
}

/// Build a DAG from course prerequisites (Strict dependencies only)
fn build_strict_dag_from_courses(courses: &HashMap<String, Course>) -> DAG {
    let mut dag = DAG::new();

    for (key, course) in in_key_order(courses) {
        dag.add_course(key.clone());

        for prereq in strict_prerequisites(course) {
            // Only add if prereq exists (to avoid polluting DAG with invalid nodes,
            // though missing prereqs are caught by other checks)
            if courses.contains_key(&prereq) {
                dag.add_prerequisite(key.clone(), &prereq);
            }
        }

        // Corequisites are usually strict dependencies
        for coreq in &course.corequisites {
            if courses.contains_key(coreq) {
                dag.add_corequisite(key.clone(), coreq);
            }
        }

        for coreq in &course.strict_corequisites {
            if courses.contains_key(coreq) {
                dag.add_corequisite(key.clone(), coreq);
            }
        }
    }

    dag
}

/// The single-course alternatives of a prerequisite that is a choice: `A` and `B` of
/// `(A | B)`, `C` of `(A & B) | C`; none when it is not a choice.
///
/// An alternative of several courses is left out: a reader is offered one course to add.
fn single_course_options(raw: &str) -> Vec<String> {
    let Some(PrereqExpr::Any(alternatives)) = prerequisite_parser::parse_to_ast(raw) else {
        return Vec::new();
    };
    alternatives
        .into_iter()
        .filter_map(|alternative| match alternative {
            PrereqExpr::Course(course) => Some(course),
            PrereqExpr::All(_) | PrereqExpr::Any(_) => None,
        })
        .collect()
}

/// Detect cycles in prerequisite graph
fn validate_no_cycles(dag: &DAG, result: &mut ValidationResult) {
    let mut visited = HashSet::new();
    let mut path = Vec::new();

    for course in &dag.courses {
        if !visited.contains(course) {
            find_cycles(course, dag, &mut visited, &mut path, result);
        }
    }
}

/// Depth-first search from `course`, reporting each cycle it closes.
///
/// `path` holds the courses between the root and `course`, and is left as it was found:
/// one still holding the courses of a reported cycle would close a false one with every
/// later course that requires any of them.
fn find_cycles(
    course: &str,
    dag: &DAG,
    visited: &mut HashSet<String>,
    path: &mut Vec<String>,
    result: &mut ValidationResult,
) {
    visited.insert(course.to_string());
    path.push(course.to_string());

    for prereq in dag.get_prerequisites(course).into_iter().flatten() {
        if !visited.contains(prereq) {
            find_cycles(prereq, dag, visited, path, result);
        } else if let Some(start) = path.iter().position(|c| c == prereq) {
            let mut cycle = path[start..].to_vec();
            cycle.push(prereq.clone());
            result.add_error(ValidationError::CircularPrerequisite { cycle });
        }
    }

    path.pop();
}

/// Validate that all prerequisites and corequisites reference existing courses
fn validate_course_prerequisites(courses: &HashMap<String, Course>, result: &mut ValidationResult) {
    for (key, course) in in_key_order(courses) {
        // Check prerequisites (Strict only)
        // We only require that STRICT prerequisites exist.
        // Optional prerequisites (in OR clauses) are allowed to be external/missing
        // to support "alternate but equivalent" scenarios without errors.
        for prereq in strict_prerequisites(course) {
            if !courses.contains_key(&prereq) {
                result.add_error(ValidationError::MissingPrerequisite {
                    course_key: key.clone(),
                    prerequisite_key: prereq,
                });
            }
        }

        // Check corequisites
        for coreq in &course.corequisites {
            if !courses.contains_key(coreq) {
                result.add_error(ValidationError::MissingCorequisite {
                    course_key: key.clone(),
                    corequisite_key: coreq.clone(),
                });
            }
        }

        // Check strict corequisites
        for coreq in &course.strict_corequisites {
            if !courses.contains_key(coreq) {
                result.add_error(ValidationError::MissingCorequisite {
                    course_key: key.clone(),
                    corequisite_key: coreq.clone(),
                });
            }
        }
    }
}

/// Validate requirements reference valid courses and patterns
fn validate_requirements(
    requirements: &HashMap<String, Requirement>,
    courses: &HashMap<String, Course>,
    opts: ValidationOptions,
    result: &mut ValidationResult,
) {
    for (req_id, req) in in_key_order(requirements) {
        match req.req_type {
            RequirementType::All => {
                if let Some(course_list) = &req.courses {
                    validate_course_list(course_list, req_id, courses, result);
                }
            }
            RequirementType::Select => {
                validate_select_requirement(req, req_id, courses, opts, result);
            }
            RequirementType::OneOf => {
                validate_oneof_requirement(req, req_id, courses, opts, result);
            }
        }
    }
}

/// Validate a Select requirement's from clause and selection specification
fn validate_select_requirement(
    req: &Requirement,
    req_id: &str,
    courses: &HashMap<String, Course>,
    opts: ValidationOptions,
    result: &mut ValidationResult,
) {
    // Only validate if there's a 'from' clause present
    if let Some(from) = &req.from {
        validate_from_clause(from, req_id, courses, opts, result);

        // Validate count, credits, or groups_required are specified when using 'from'
        let has_selection_spec = req.count.is_some()
            || req.credits.is_some()
            || req.credit_range.is_some()
            || from.groups_required.is_some()
            || from.per_group.is_some();

        if !has_selection_spec {
            result.add_error(ValidationError::InvalidRequirement {
                requirement_id: req_id.to_string(),
                reason:
                    "Select requirement with 'from' must specify count, credits, credit_range, groups_required, or per_group"
                        .to_string(),
            });
        }
    }
    // If no 'from' clause, it might be an external requirement or use 'courses' directly
}

/// Validate a `OneOf` requirement's options and nested requirements
fn validate_oneof_requirement(
    req: &Requirement,
    req_id: &str,
    courses: &HashMap<String, Course>,
    opts: ValidationOptions,
    result: &mut ValidationResult,
) {
    if let Some(options) = &req.options {
        for option in options {
            // Recursively validate nested requirements
            let nested_reqs: HashMap<String, Requirement> = option
                .requirements
                .iter()
                .enumerate()
                .map(|(i, r)| (format!("{req_id}:{}:{i}", option.id), r.clone()))
                .collect();
            validate_requirements(&nested_reqs, courses, opts, result);
        }
    } else {
        result.add_error(ValidationError::InvalidRequirement {
            requirement_id: req_id.to_string(),
            reason: "OneOf requirement missing 'options'".to_string(),
        });
    }
}

/// Validate a from clause (courses, patterns, groups)
fn validate_from_clause(
    from: &FromClause,
    req_id: &str,
    courses: &HashMap<String, Course>,
    opts: ValidationOptions,
    result: &mut ValidationResult,
) {
    // Validate explicit course list
    if let Some(course_list) = &from.courses {
        validate_course_list(course_list, req_id, courses, result);
    }

    // Validate pattern
    if let Some(pattern) = &from.pattern {
        validate_pattern(pattern, req_id, courses, opts, result);
    }

    // Validate included patterns
    if let Some(patterns) = &from.include {
        for pattern in patterns {
            validate_pattern(pattern, req_id, courses, opts, result);
        }
    }

    // Validate groups
    if let Some(groups) = &from.groups {
        for group in groups {
            let group_req_id = format!("{req_id}:group:{}", group.id);
            validate_course_list(&group.courses, &group_req_id, courses, result);
        }
    }
}

/// Validate a course pattern and check if it matches any courses
fn validate_pattern(
    pattern: &str,
    req_id: &str,
    courses: &HashMap<String, Course>,
    opts: ValidationOptions,
    result: &mut ValidationResult,
) {
    // Parse pattern: "PREFIX:LEVEL" where LEVEL can be "*", "300+", "100-299", etc.
    let parts: Vec<&str> = pattern.split(':').collect();

    if parts.len() != 2 {
        result.add_error(ValidationError::InvalidPattern {
            pattern: pattern.to_string(),
            reason: "Pattern must be in format 'PREFIX:LEVEL' (e.g., 'ICS:400+', 'CS:*')"
                .to_string(),
            requirement_id: req_id.to_string(),
        });
        return;
    }

    let prefix = parts[0];
    let level_spec = parts[1];

    // Allow *:* as a wildcard pattern (matches all courses)
    if prefix == "*" && level_spec == "*" {
        // Valid wildcard - skip validation since it intentionally matches everything
        return;
    }

    // Validate level specification
    if !course_pattern::is_level(level_spec) {
        result.add_error(ValidationError::InvalidPattern {
            pattern: pattern.to_string(),
            reason: format!(
                "Invalid level specification '{level_spec}'. Valid formats: '*', '300+', '100-299'"
            ),
            requirement_id: req_id.to_string(),
        });
        return;
    }

    // Check if pattern matches any courses
    let matches = matching_courses(pattern, courses);

    if matches.is_empty() {
        if opts.allow_unmatched_patterns {
            result.add_warning(ValidationWarning::PatternMatchesNoCoursesAllowed {
                pattern: pattern.to_string(),
                requirement_id: req_id.to_string(),
            });
        } else {
            result.add_error(ValidationError::PatternMatchesNoCourses {
                pattern: pattern.to_string(),
                requirement_id: req_id.to_string(),
            });
        }
    } else if matches.len() > 50 {
        // Warn if pattern is too broad
        result.add_warning(ValidationWarning::BroadPattern {
            pattern: pattern.to_string(),
            requirement_id: req_id.to_string(),
            match_count: matches.len(),
        });
    }
}

/// The catalog courses a pattern matches, in key order.
fn matching_courses(pattern: &str, courses: &HashMap<String, Course>) -> Vec<String> {
    let mut matched: Vec<String> = courses
        .keys()
        .filter(|key| course_pattern::matches(pattern, key, ExactNumber::Course))
        .cloned()
        .collect();
    matched.sort_unstable();
    matched
}

/// Validate cross-listing relationships between courses
///
/// Checks that:
/// 1. Cross-listed courses exist
/// 2. Cross-listing is bidirectional (if A lists B, B should list A)
fn validate_cross_listing(courses: &HashMap<String, Course>, result: &mut ValidationResult) {
    for (course_key, course) in in_key_order(courses) {
        if let Some(cross_listed) = &course.cross_listed_as {
            for cross_listed_key in cross_listed {
                // Check if cross-listed course exists
                if !courses.contains_key(cross_listed_key) {
                    result.add_warning(ValidationWarning::MissingCrossListedCourse {
                        course_key: course_key.clone(),
                        cross_listed_key: cross_listed_key.clone(),
                    });
                    continue;
                }

                // Check if cross-listing is bidirectional
                if let Some(other_course) = courses.get(cross_listed_key) {
                    let is_bidirectional = other_course
                        .cross_listed_as
                        .as_ref()
                        .is_some_and(|list| list.contains(course_key));

                    if !is_bidirectional {
                        result.add_error(ValidationError::UnidirectionalCrossListing {
                            course_key: course_key.clone(),
                            cross_listed_key: cross_listed_key.clone(),
                        });
                    }
                }
            }
        }
    }
}

/// Check for courses that are defined but never referenced in requirements
fn check_unreferenced_courses(
    requirements: &HashMap<String, Requirement>,
    courses: &HashMap<String, Course>,
    result: &mut ValidationResult,
) {
    let mut explicitly_referenced = HashSet::new();
    for req in requirements.values() {
        collect_from_requirement(req, &mut explicitly_referenced);
        for_each_pattern(req, &mut |pattern| {
            if !is_unrestricted(pattern) {
                explicitly_referenced.extend(matching_courses(pattern, courses));
            }
        });
    }

    // Now identify implicitly referenced courses (prerequisites of referenced courses)
    // Two DFS passes (both use a Vec as a LIFO work stack, not a queue). Note the
    // consequence for `compute_strictly_reachable`: it records a path on first
    // discovery, so the `dependency_chain` in a HiddenRequirement warning is the first
    // path found, not the shortest.
    //
    // 1. All reachable courses (Weak + Strict) -> To mark as "Referenced" (avoid Unreferenced warning)
    let weakly_reachable = compute_weakly_reachable(&explicitly_referenced, courses);

    // 2. Strictly reachable courses (Strict only) -> To mark as "Hidden Requirement" (Warn if not explicit)
    let (implicit_paths, mut implicit_options) =
        compute_strictly_reachable(&explicitly_referenced, courses, &weakly_reachable);

    // Add warnings (sorted by key for deterministic output)
    let mut sorted_keys: Vec<_> = courses.keys().collect();
    sorted_keys.sort();

    // Add implicit option warnings
    // Sort implicit options for deterministic output
    implicit_options.sort_by(|a, b| a.0.cmp(&b.0));

    for (required_by, options) in implicit_options {
        result.add_warning(ValidationWarning::HiddenRequirementOption {
            required_by,
            options,
        });
    }

    for key in sorted_keys {
        if !weakly_reachable.contains(key) {
            result.add_warning(ValidationWarning::UnreferencedCourse {
                course_key: key.clone(),
            });
        } else if !explicitly_referenced.contains(key) {
            // It IS reachable, but not explicitly referenced.
            // Only warn if it is STRICTLY reachable (Hidden Requirement)
            if let Some(path) = implicit_paths.get(key) {
                // Format path: Root -> Parent -> Key
                // We want to show: Key is required by ...
                // Let's store the full path for the warning
                let parent = if path.len() >= 2 {
                    path[path.len() - 2].clone()
                } else {
                    String::from("Unknown")
                };

                result.add_warning(ValidationWarning::HiddenRequirement {
                    course_key: key.clone(),
                    required_by: parent,
                    dependency_chain: path.clone(),
                });
            }
            // If weakly reachable but not strict, it's an optional alternative.
            // We consider it "Referenced" enough to suppress Unreferenced warning,
            // but "Optional" enough to suppress Hidden Requirement warning.
        }
    }
}

/// Compute all courses reachable from the explicit set (Weak + Strict prerequisites)
fn compute_weakly_reachable(
    explicitly_referenced: &HashSet<String>,
    courses: &HashMap<String, Course>,
) -> HashSet<String> {
    let mut weakly_reachable = explicitly_referenced.clone();
    let mut work_queue: Vec<String> = explicitly_referenced.iter().cloned().collect();

    while let Some(current_key) = work_queue.pop() {
        if let Some(course) = courses.get(&current_key) {
            // Check all prerequisites (including optional)
            for prereq in &course.prerequisites {
                if !weakly_reachable.contains(prereq) {
                    weakly_reachable.insert(prereq.clone());
                    work_queue.push(prereq.clone());
                }
            }
            // Check corequisites
            for coreq in &course.corequisites {
                if !weakly_reachable.contains(coreq) {
                    weakly_reachable.insert(coreq.clone());
                    work_queue.push(coreq.clone());
                }
            }
            // Check strict corequisites
            for coreq in &course.strict_corequisites {
                if !weakly_reachable.contains(coreq) {
                    weakly_reachable.insert(coreq.clone());
                    work_queue.push(coreq.clone());
                }
            }
        }
    }
    weakly_reachable
}

/// Compute strictly reachable courses and identify implicit options
#[allow(clippy::type_complexity)]
fn compute_strictly_reachable(
    explicitly_referenced: &HashSet<String>,
    courses: &HashMap<String, Course>,
    weakly_reachable: &HashSet<String>,
) -> (HashMap<String, Vec<String>>, Vec<(String, Vec<String>)>) {
    let mut strictly_reachable = explicitly_referenced.clone();

    // Queue stores (course_key, path_to_course)
    // For explicit courses, path is just [course_key]
    // Roots in key order: the first path found is the one a warning reports, and a
    // hash-ordered start named a different requiring course from one process to the next.
    let mut roots: Vec<&String> = explicitly_referenced.iter().collect();
    roots.sort_unstable();
    let mut work_queue: Vec<(String, Vec<String>)> = roots
        .into_iter()
        .map(|k| (k.clone(), vec![k.clone()]))
        .collect();

    let mut implicit_paths: HashMap<String, Vec<String>> = HashMap::new();
    let mut implicit_options: Vec<(String, Vec<String>)> = Vec::new();

    while let Some((current_key, current_path)) = work_queue.pop() {
        if let Some(course) = courses.get(&current_key) {
            // Check strict prerequisites only
            for prereq in strict_prerequisites(course) {
                if courses.contains_key(&prereq) {
                    // Ensure exists
                    if !strictly_reachable.contains(&prereq) {
                        strictly_reachable.insert(prereq.clone());

                        let mut new_path = current_path.clone();
                        new_path.push(prereq.clone());

                        work_queue.push((prereq.clone(), new_path.clone()));
                        implicit_paths.insert(prereq, new_path);
                    }
                }
            }

            // Detect implicit choices (OR groups)
            // If a required course has prerequisites like (A | B), and neither A nor B is referenced,
            // then we have a "Hidden Option".
            if let Some(raw) = &course.prerequisites_raw {
                let options = single_course_options(raw);
                if options.len() > 1 {
                    // Check if ANY of the options are already reachable/referenced
                    let any_referenced = options.iter().any(|opt| weakly_reachable.contains(opt));

                    if !any_referenced {
                        // None of the options are referenced. This is a hidden choice.
                        // Filter to only include options that actually exist in the course catalog
                        let valid_options: Vec<String> = options
                            .into_iter()
                            .filter(|opt| courses.contains_key(opt))
                            .collect();

                        if !valid_options.is_empty() {
                            implicit_options.push((current_key.clone(), valid_options));
                        }
                    }
                }
            }

            // Corequisites are usually strict
            for coreq in &course.corequisites {
                if !strictly_reachable.contains(coreq) {
                    strictly_reachable.insert(coreq.clone());

                    let mut new_path = current_path.clone();
                    new_path.push(coreq.clone());

                    work_queue.push((coreq.clone(), new_path.clone()));
                    implicit_paths.insert(coreq.clone(), new_path);
                }
            }
            for coreq in &course.strict_corequisites {
                if !strictly_reachable.contains(coreq) {
                    strictly_reachable.insert(coreq.clone());

                    let mut new_path = current_path.clone();
                    new_path.push(coreq.clone());

                    work_queue.push((coreq.clone(), new_path.clone()));
                    implicit_paths.insert(coreq.clone(), new_path);
                }
            }
        }
    }

    (implicit_paths, implicit_options)
}

impl ValidationError {
    /// What kind of error it is, as `validate_degree` names it in `error_type`.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::CircularPrerequisite { .. } => "CircularPrerequisite",
            Self::MissingCourse { .. } => "MissingCourse",
            Self::PatternMatchesNoCourses { .. } => "PatternMatchesNoCourses",
            Self::InvalidPattern { .. } => "InvalidPattern",
            Self::MissingPrerequisite { .. } => "MissingPrerequisite",
            Self::MissingCorequisite { .. } => "MissingCorequisite",
            Self::InvalidRequirement { .. } => "InvalidRequirement",
            Self::UnidirectionalCrossListing { .. } => "UnidirectionalCrossListing",
        }
    }
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CircularPrerequisite { cycle } => {
                write!(f, "Circular prerequisite: {}", cycle.join(" → "))
            }
            Self::MissingCourse {
                course_key,
                requirement_id,
            } => write!(
                f,
                "Course '{course_key}' referenced in requirement '{requirement_id}' does not exist"
            ),
            Self::PatternMatchesNoCourses {
                pattern,
                requirement_id,
            } => write!(
                f,
                "Pattern '{pattern}' in requirement '{requirement_id}' matches no courses"
            ),
            Self::InvalidPattern {
                pattern,
                reason,
                requirement_id,
            } => write!(
                f,
                "Invalid pattern '{pattern}' in requirement '{requirement_id}': {reason}"
            ),
            Self::MissingPrerequisite {
                course_key,
                prerequisite_key,
            } => write!(
                f,
                "Course '{course_key}' has prerequisite '{prerequisite_key}' which does not exist"
            ),
            Self::MissingCorequisite {
                course_key,
                corequisite_key,
            } => write!(
                f,
                "Course '{course_key}' has corequisite '{corequisite_key}' which does not exist"
            ),
            Self::InvalidRequirement {
                requirement_id,
                reason,
            } => write!(f, "Requirement '{requirement_id}' is invalid: {reason}"),
            Self::UnidirectionalCrossListing {
                course_key,
                cross_listed_key,
            } => write!(
                f,
                "Course '{course_key}' lists '{cross_listed_key}' as cross-listed, but \
                 '{cross_listed_key}' does not list '{course_key}' back"
            ),
        }
    }
}

impl ValidationWarning {
    /// What kind of warning it is, as `validate_degree` names it in `warning_type`.
    #[must_use]
    pub const fn kind(&self) -> &'static str {
        match self {
            Self::UnreferencedCourse { .. } => "UnreferencedCourse",
            Self::MissingCrossListedCourse { .. } => "MissingCrossListedCourse",
            Self::BroadPattern { .. } => "BroadPattern",
            Self::HiddenRequirement { .. } => "HiddenRequirement",
            Self::HiddenRequirementOption { .. } => "HiddenRequirementOption",
            Self::PatternMatchesNoCoursesAllowed { .. } => "PatternMatchesNoCoursesAllowed",
            Self::ImpliedElectiveConstraint { .. } => "ImpliedElectiveConstraint",
            Self::DuplicateRequirementMembership { .. } => "DuplicateRequirementMembership",
            Self::CreditTotalUnreachable { .. } => "CreditTotalUnreachable",
            Self::CreditTotalImplausible { .. } => "CreditTotalImplausible",
        }
    }
}

impl fmt::Display for ValidationWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnreferencedCourse { course_key } => write!(
                f,
                "Course '{course_key}' is defined but never referenced in requirements"
            ),
            Self::BroadPattern {
                pattern,
                requirement_id,
                match_count,
            } => write!(
                f,
                "Pattern '{pattern}' in requirement '{requirement_id}' matches {match_count} \
                 courses (very broad)"
            ),
            Self::MissingCrossListedCourse {
                course_key,
                cross_listed_key,
            } => write!(
                f,
                "Course '{course_key}' lists '{cross_listed_key}' as cross-listed, but \
                 '{cross_listed_key}' does not exist"
            ),
            // The chain ends in the course and begins with a listed one, so it is never empty.
            Self::HiddenRequirement {
                course_key,
                required_by: _,
                dependency_chain,
            } => write!(
                f,
                "Course '{course_key}' is implicitly required: {}",
                dependency_chain.join(" -> ")
            ),
            Self::HiddenRequirementOption {
                options,
                required_by,
            } => write!(
                f,
                "One of [{}] is implicitly required by '{required_by}' (prerequisite choice)",
                options.join(", ")
            ),
            Self::PatternMatchesNoCoursesAllowed {
                pattern,
                requirement_id,
            } => write!(
                f,
                "Pattern '{pattern}' in requirement '{requirement_id}' matches no enumerated \
                 courses (allowed via allow_unmatched_patterns)"
            ),
            Self::ImpliedElectiveConstraint { elective, requires } => write!(
                f,
                "Elective '{elective}' requires '{requires}'; both sit in optional pools, so \
                 selecting '{elective}' forces an additional pool slot for '{requires}'"
            ),
            Self::DuplicateRequirementMembership {
                course_key,
                requirement_ids,
            } => write!(
                f,
                "Course '{course_key}' appears in multiple top-level requirements [{}] with \
                 allow_double_counting=false",
                requirement_ids.join(", ")
            ),
            Self::CreditTotalUnreachable {
                stated_total,
                minimum_required,
            } => write!(
                f,
                "Minimum required credits ({minimum_required}) already exceed \
                 degree.total_credits ({stated_total}); the stated total is unreachable"
            ),
            Self::CreditTotalImplausible {
                stated_total,
                maximum_possible,
            } => write!(
                f,
                "Maximum credits computable from declared requirements ({maximum_possible}) \
                 falls below degree.total_credits ({stated_total}); students would need \
                 ungoverned electives to reach the stated total"
            ),
        }
    }
}

// ============================================================================
// Catalog-correctness checks (Round 3)
// ============================================================================

/// Tally every course that appears in each top-level requirement (walking
/// `from.courses`, `from.groups`, `courses`, and nested `options[].requirements`
/// — but **not** expanding `from.pattern`). When the program has
/// `allow_double_counting=false` and a course shows up in two or more
/// distinct top-level requirement IDs, emit a
/// [`ValidationWarning::DuplicateRequirementMembership`].
///
/// Surfaced as a warning rather than an error because the plan generator
/// does not currently honour `allow_double_counting` — flipping it to true
/// or fixing the YAML is the author's call. Permissive when
/// `allow_double_counting` is `None` or `Some(true)`.
fn check_duplicate_requirement_membership(program: &DegreeProgram, result: &mut ValidationResult) {
    if program.degree.allow_double_counting != Some(false) {
        return;
    }

    // BTreeMap so the emitted-warning order is stable across runs.
    let mut tallies: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (req_id, req) in &program.requirements {
        let mut courses_here: HashSet<String> = HashSet::new();
        collect_from_requirement(req, &mut courses_here);
        for course in courses_here {
            tallies.entry(course).or_default().insert(req_id.clone());
        }
    }
    for (course_key, req_ids) in tallies {
        if req_ids.len() >= 2 {
            let requirement_ids: Vec<String> = req_ids.into_iter().collect();
            result.add_warning(ValidationWarning::DuplicateRequirementMembership {
                course_key,
                requirement_ids,
            });
        }
    }
}

/// Classify each course as `required` (in some `all` requirement, possibly
/// nested under `one_of` options) or `optional` (in some `select`/`one_of`
/// `from` pool). A course can land in both sets; the implied-elective check
/// uses set membership to decide whether a prereq is satisfied unconditionally.
fn classify_required_vs_optional(program: &DegreeProgram) -> (HashSet<String>, HashSet<String>) {
    let mut required = HashSet::new();
    let mut optional = HashSet::new();
    let mut resolver = RequirementResolver::new(&program.courses);
    for req in program.requirements.values() {
        classify_walk(req, &mut resolver, &mut required, &mut optional);
    }
    (required, optional)
}

fn classify_walk(
    req: &Requirement,
    resolver: &mut RequirementResolver<'_>,
    required: &mut HashSet<String>,
    optional: &mut HashSet<String>,
) {
    match req.req_type {
        RequirementType::All => {
            if let Some(courses) = &req.courses {
                for entry in courses {
                    // Every course of a bundle is required, and none of `{A, B}` is.
                    match CourseReference::parse(entry) {
                        Ok(bundle) if bundle.is_bundle() => {
                            required.extend(bundle.courses().into_iter().map(str::to_string));
                        }
                        _ => {
                            required.insert(entry.clone());
                        }
                    }
                }
            }
        }
        RequirementType::Select | RequirementType::OneOf => {
            if let Some(courses) = &req.courses {
                for c in courses {
                    optional.insert(c.clone());
                }
            }
            if let Some(from) = &req.from {
                for c in resolver.resolve_pool(from) {
                    optional.insert(c);
                }
            }
        }
    }
    if let Some(options) = &req.options {
        for option in options {
            for nested in &option.requirements {
                classify_walk(nested, resolver, required, optional);
            }
        }
    }
}

/// Surface electives whose prerequisites are themselves only optional.
/// Picking such an elective forces an additional optional-pool slot to be
/// consumed by the prereq — could be intentional but worth flagging.
fn check_implied_elective_constraints(program: &DegreeProgram, result: &mut ValidationResult) {
    let (required, optional) = classify_required_vs_optional(program);
    // Sort for deterministic warning order.
    let mut keys: Vec<&String> = optional.iter().collect();
    keys.sort();
    for elective in keys {
        if required.contains(elective) {
            // A course that is both required and optional is satisfied by the
            // `all` requirement — no implicit constraint to surface.
            continue;
        }
        let Some(course) = program.courses.get(elective) else {
            continue;
        };
        let mut prereqs = course.prerequisites.clone();
        prereqs.sort();
        prereqs.dedup();
        for prereq in &prereqs {
            if optional.contains(prereq) && !required.contains(prereq) {
                result.add_warning(ValidationWarning::ImpliedElectiveConstraint {
                    elective: elective.clone(),
                    requires: prereq.clone(),
                });
            }
        }
    }
}

/// Compare `degree.total_credits` against the minimum / maximum credits the
/// declared requirements could contribute. Emit
/// [`ValidationWarning::CreditTotalUnreachable`] when the floor already
/// exceeds the stated total, and
/// [`ValidationWarning::CreditTotalImplausible`] when the ceiling falls below
/// it.
///
/// Skipped quietly when:
/// - `degree.total_credits` is `None`, or
/// - any requirement is a `one_of` (the min/max under nested options needs
///   its own walker — out of scope for this round), or
/// - any `select` requirement states neither credits nor (`count` + `from`).
fn check_credit_total_plausibility(program: &DegreeProgram, result: &mut ValidationResult) {
    let Some(stated_total) = program.degree.total_credits else {
        return;
    };

    let mut fixed = 0u32;
    let mut min_select = 0u32;
    let mut max_select = 0u32;
    let mut resolver = RequirementResolver::new(&program.courses);

    for req in program.requirements.values() {
        match req.req_type {
            RequirementType::All => {
                if let Some(courses) = &req.courses {
                    fixed = courses
                        .iter()
                        .filter_map(|entry| entry_credits(entry, &program.courses))
                        .fold(fixed, u32::saturating_add);
                }
            }
            RequirementType::Select => {
                if let Some(credits) = req.stated_credits() {
                    // A block that fills the degree to its total takes what is left, if any.
                    let least = if req.is_fill() { 0 } else { credits };
                    let range = req.credit_range.as_ref().map(|range| range.max);
                    min_select = min_select.saturating_add(least);
                    max_select = max_select.saturating_add(req.credits.or(range).unwrap_or(0));
                } else if let Some(count) = req.count {
                    let Some(from) = &req.from else {
                        return; // can't compute without a pool
                    };
                    let pool = resolver.resolve_pool(from);
                    if pool.is_empty() {
                        return;
                    }
                    let credits: Vec<u32> = pool
                        .iter()
                        .filter_map(|entry| entry_credits(entry, &program.courses))
                        .collect();
                    let Some(&pool_min) = credits.iter().min() else {
                        return;
                    };
                    let Some(&pool_max) = credits.iter().max() else {
                        return;
                    };
                    min_select = min_select.saturating_add(pool_min.saturating_mul(count));
                    max_select = max_select.saturating_add(pool_max.saturating_mul(count));
                } else {
                    // Neither credits nor `count+from` — we don't know the
                    // sizing of this requirement, so the plausibility math
                    // can't be sound. Skip the whole check.
                    return;
                }
            }
            RequirementType::OneOf => {
                // `one_of` ranges across option branches; their min/max needs
                // a separate walker. Bail out of the entire check rather
                // than emit half-truths.
                return;
            }
        }
    }

    let minimum_required = fixed.saturating_add(min_select);
    let maximum_possible = fixed.saturating_add(max_select);
    if minimum_required > stated_total {
        result.add_warning(ValidationWarning::CreditTotalUnreachable {
            stated_total,
            minimum_required,
        });
    } else if maximum_possible < stated_total {
        result.add_warning(ValidationWarning::CreditTotalImplausible {
            stated_total,
            maximum_possible,
        });
    }
}

/// Credits of one course-list entry: all of a bundle, the first of a set of equivalents.
/// `None` when the catalog has none of them.
fn entry_credits(entry: &String, courses: &HashMap<String, Course>) -> Option<u32> {
    expand_course_list(std::slice::from_ref(entry))
        .iter()
        .filter_map(|key| courses.get(key))
        .map(|course| round_credits(course.credit_hours))
        .reduce(u32::saturating_add)
}

/// Round half-credits to the nearest whole number for the plausibility math.
/// Courses with negative or NaN credit hours collapse to zero.
fn round_credits(credit_hours: f32) -> u32 {
    if !credit_hours.is_finite() || credit_hours <= 0.0 {
        return 0;
    }
    // Credit hours are small integers (1-5 typical, 12 max for thesis-like
    // entries); the cast won't truncate or sign-flip. Floor to a u32 after
    // the explicit `> 0.0` check above guarantees the cast preserves value.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let rounded = credit_hours.round() as u32;
    rounded
}

// ============================================================================
// Tests for Round 3 catalog-correctness checks
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::degree::parse_degree_yaml;

    /// Validate a degree whose one `all` requirement is `required`, with four-credit
    /// courses given as `(key, prerequisites)`.
    fn validate(required: &str, courses: &[(&str, &str)]) -> ValidationResult {
        let mut yaml = format!(
            "degree: {{id: t, name: T, degree_type: BS, system_type: semester}}\n\
             requirements:\n  core: {{type: all, category: major, courses: [{required}]}}\n\
             courses:\n"
        );
        for (key, prerequisites) in courses {
            let (prefix, number) = key.split_at(2);
            let _ = writeln!(
                yaml,
                "  {key}: {{prefix: {prefix}, number: \"{number}\", name: T, credits: 4, \
                 prerequisites: \"{prerequisites}\"}}"
            );
        }
        validate_degree_program(&parse_degree_yaml(&yaml).expect("a degree"))
    }

    fn cycles(result: &ValidationResult) -> Vec<String> {
        result
            .errors
            .iter()
            .filter_map(|e| match e {
                ValidationError::CircularPrerequisite { cycle } => Some(cycle.join(" ")),
                _ => None,
            })
            .collect()
    }

    /// `|` binds loosest, so nothing in `A & B | C` is needed by every student. Reading it
    /// as `A & (B | C)` closed a cycle through A and reported A as a hidden requirement.
    /// The unified form of a prerequisite reads back without its parentheses, so a file
    /// written with them failed too once it was converted.
    #[test]
    fn test_an_and_group_beside_an_alternative_is_not_required() {
        let with = |prerequisites| {
            validate(
                "CS300, CS120",
                &[
                    ("CS100", ""),
                    ("CS110", "CS300"),
                    ("CS120", ""),
                    ("CS300", prerequisites),
                ],
            )
        };
        for raw in ["CS110 & CS100 | CS120", "(CS110 & CS100) | CS120"] {
            let result = with(raw);
            assert!(result.is_valid, "{raw}: {}", result.format_report());
            crate::test_util::assert_empty(&result.warnings);
        }
        assert_eq!(cycles(&with("CS110 & (CS100 | CS120)")).len(), 1);
    }

    /// Three courses that need one half of a cycle are not in a cycle themselves.
    #[test]
    fn test_only_the_courses_of_a_cycle_are_reported_as_one() {
        let result = validate(
            "CS101, CS102, CS201, CS202, CS203",
            &[
                ("CS101", "CS102"),
                ("CS102", "CS101"),
                ("CS201", "CS101"),
                ("CS202", "CS101"),
                ("CS203", "CS101"),
            ],
        );
        assert_eq!(cycles(&result), ["CS101 CS102 CS101"]);
    }

    /// Two cycles through one course are both reported.
    #[test]
    fn test_cycles_sharing_a_course_are_each_reported() {
        let result = validate(
            "CS101, CS102, CS103",
            &[
                ("CS101", "CS102 & CS103"),
                ("CS102", "CS101"),
                ("CS103", "CS101"),
            ],
        );
        assert_eq!(cycles(&result), ["CS101 CS102 CS101", "CS101 CS103 CS101"]);
    }

    /// A choice is offered whether or not it is written in parentheses, and only its
    /// single-course alternatives are.
    #[test]
    fn test_single_course_options() {
        for (raw, options) in [
            ("CS1 | CS2[C]", &["CS1", "CS2"][..]),
            ("(CS1 | CS2)", &["CS1", "CS2"]),
            ("CS1 & CS2 | CS3", &["CS3"]),
            ("(CS1 | CS2) & CS3", &[]),
            ("CS1", &[]),
        ] {
            assert_eq!(single_course_options(raw), options, "{raw}");
        }
    }

    /// `*` names every subject here as it does when plans are generated.
    #[test]
    fn test_a_pattern_over_every_subject_matches_the_catalog() {
        let program = parse_degree_yaml(
            "degree: {id: t, name: T, degree_type: BS, system_type: semester}\n\
             requirements:\n  upper: {type: select, category: elective, count: 1, from: \
             {pattern: \"*:300+\"}}\n\
             courses:\n  HIST310: {prefix: HIST, number: \"310\", name: T, credits: 3}\n",
        )
        .expect("a degree");
        let result = validate_degree_program(&program);
        assert!(result.is_valid, "{}", result.format_report());
        crate::test_util::assert_empty(&result.warnings);
    }

    /// Free electives do not name the courses they could be: with `*:*` in the degree, a
    /// course nothing asks for and one only a prerequisite asks for are still pointed out.
    #[test]
    fn test_free_electives_reference_no_course() {
        let program = parse_degree_yaml(
            "degree: {id: t, name: T, degree_type: BS, system_type: semester}\n\
             requirements:\n  core: {type: all, category: major, courses: [CS200]}\n  \
             free: {type: select, category: elective, credits: 6, from: {pattern: \"*:*\"}}\n\
             courses:\n  CS100: {prefix: CS, number: \"100\", name: T, credits: 3}\n  \
             CS200: {prefix: CS, number: \"200\", name: T, credits: 3, prerequisites: CS100}\n  \
             CS300: {prefix: CS, number: \"300\", name: T, credits: 3}\n",
        )
        .expect("a degree");
        let warnings = validate_degree_program(&program).warnings;
        assert!(
            matches!(
                warnings.as_slice(),
                [
                    ValidationWarning::HiddenRequirement { course_key: hidden, .. },
                    ValidationWarning::UnreferencedCourse { course_key: unused },
                ] if hidden == "CS100" && unused == "CS300"
            ),
            "{warnings:?}"
        );
    }

    /// A bundle in an `all` list counts its courses toward the total.
    #[test]
    fn test_bundled_courses_count_toward_the_credit_total() {
        let program = parse_degree_yaml(
            "degree: {id: t, name: T, degree_type: BS, system_type: semester, \
             total_credits: 5}\n\
             requirements:\n  lab: {type: all, category: major, courses: \
             [\"[CH111, CH111L]\"]}\n\
             courses:\n  CH111: {prefix: CH, number: \"111\", name: T, credits: 4}\n  \
             CH111L: {prefix: CH, number: 111L, name: T, credits: 1}\n",
        )
        .expect("a degree");
        crate::test_util::assert_empty(&validate_degree_program(&program).warnings);
    }
}

#[cfg(test)]
mod round3_tests {
    use super::*;
    use crate::core::degree::parse_degree_yaml;

    #[test]
    fn test_duplicate_requirement_membership_warns_when_double_counting_false() {
        let yaml = r#"
degree:
  id: dup
  institution: T
  program: T
  total_credits: 12
  gpa_minimum: 2.0
  allow_double_counting: false

requirements:
  core_cs:
    name: Core CS
    type: all
    category: major
    courses: [CS101]
  cs_electives:
    name: CS Electives
    type: all
    category: major
    courses: [CS101]

courses:
  CS101:
    title: Intro
    prefix: CS
    number: "101"
    credits: 4
"#;
        let program = parse_degree_yaml(yaml).unwrap();
        let result = validate_degree_program(&program);
        assert!(
            result.warnings.iter().any(|w| matches!(
                w,
                ValidationWarning::DuplicateRequirementMembership { course_key, .. } if course_key == "CS101"
            )),
            "expected DuplicateRequirementMembership warning for CS101; got {:?}",
            result.warnings
        );
        // Should NOT block validity — engine doesn't enforce double-counting.
        assert!(
            result.errors.is_empty(),
            "duplicate-membership is a warning, not an error; errors: {:?}",
            result.errors
        );
    }

    #[test]
    fn test_duplicate_requirement_membership_silent_when_double_counting_unspecified() {
        let yaml = r#"
degree:
  id: dup-permissive
  institution: T
  program: T
  total_credits: 12
  gpa_minimum: 2.0

requirements:
  core_cs:
    name: Core CS
    type: all
    category: major
    courses: [CS101]
  cs_electives:
    name: CS Electives
    type: all
    category: major
    courses: [CS101]

courses:
  CS101:
    title: Intro
    prefix: CS
    number: "101"
    credits: 4
"#;
        let program = parse_degree_yaml(yaml).unwrap();
        let result = validate_degree_program(&program);
        assert!(
            !result.warnings.iter().any(|w| matches!(
                w,
                ValidationWarning::DuplicateRequirementMembership { .. }
            )),
            "duplicate-membership check must skip when allow_double_counting is unset; warnings: {:?}",
            result.warnings
        );
    }

    /// Both courses of a bundle in an `all` list are taken by everybody.
    #[test]
    fn a_course_of_a_required_bundle_is_not_optional() {
        let of = |entry: &str| {
            let yaml = format!(
                "degree: {{id: t, name: T, degree_type: BS, system_type: semester}}\n\
                 requirements:\n  core: {{type: all, courses: [\"{entry}\"]}}\n  \
                 pick: {{type: select, count: 1, from: {{courses: [CHEM111, CHEM200]}}}}\n\
                 courses:\n  CHEM111: {{title: A, prefix: CHEM, number: \"111\", credits: 3}}\n  \
                 CHEM112: {{title: B, prefix: CHEM, number: \"112\", credits: 1}}\n  \
                 CHEM200: {{title: C, prefix: CHEM, number: \"200\", credits: 3, prerequisites: CHEM111}}\n"
            );
            let result = validate_degree_program(&parse_degree_yaml(&yaml).expect("reads"));
            let mut warnings = result.warnings.iter();
            warnings.any(|w| matches!(w, ValidationWarning::ImpliedElectiveConstraint { .. }))
        };
        assert!(!of("[CHEM111, CHEM112]") && !of("CHEM111"));
        assert!(of("{CHEM111, CHEM112}") && of("CHEM112"));
    }

    #[test]
    fn test_implied_elective_constraint_flags_same_pool_dependency() {
        let yaml = r#"
degree:
  id: implied
  institution: T
  program: T
  total_credits: 16
  gpa_minimum: 2.0

requirements:
  core:
    name: Core
    type: all
    category: major
    courses: [CS101]
  cs_400_electives:
    name: 400 Electives
    type: select
    category: major
    count: 2
    from:
      courses: [CS430, CS435]

courses:
  CS101:
    title: Intro
    prefix: CS
    number: "101"
    credits: 4
  CS430:
    title: DB
    prefix: CS
    number: "430"
    credits: 4
    prerequisites_raw: "CS101"
  CS435:
    title: Big Data
    prefix: CS
    number: "435"
    credits: 4
    prerequisites_raw: "CS430"
"#;
        let program = parse_degree_yaml(yaml).unwrap();
        let result = validate_degree_program(&program);
        assert!(
            result.warnings.iter().any(|w| matches!(
                w,
                ValidationWarning::ImpliedElectiveConstraint { elective, requires }
                    if elective == "CS435" && requires == "CS430"
            )),
            "expected ImpliedElectiveConstraint(CS435 → CS430); got {:?}",
            result.warnings
        );
    }

    #[test]
    fn test_implied_elective_skips_when_prereq_is_required() {
        let yaml = r#"
degree:
  id: implied-required
  institution: T
  program: T
  total_credits: 12
  gpa_minimum: 2.0

requirements:
  core:
    name: Core
    type: all
    category: major
    courses: [CS101, CS430]
  electives:
    name: Electives
    type: select
    category: major
    count: 1
    from:
      courses: [CS435]

courses:
  CS101:
    title: Intro
    prefix: CS
    number: "101"
    credits: 4
  CS430:
    title: DB
    prefix: CS
    number: "430"
    credits: 4
    prerequisites_raw: "CS101"
  CS435:
    title: Big Data
    prefix: CS
    number: "435"
    credits: 4
    prerequisites_raw: "CS430"
"#;
        let program = parse_degree_yaml(yaml).unwrap();
        let result = validate_degree_program(&program);
        assert!(
            !result
                .warnings
                .iter()
                .any(|w| matches!(w, ValidationWarning::ImpliedElectiveConstraint { .. })),
            "required prereqs must suppress implied-constraint warning; got {:?}",
            result.warnings
        );
    }

    #[test]
    fn test_credit_total_unreachable_when_minimum_exceeds_stated() {
        // Min required = 12 (CS101 × 3 fixed) + 8 (2 × 4-credit electives) = 20.
        // Stated total = 16 → unreachable.
        let yaml = r#"
degree:
  id: unreachable
  institution: T
  program: T
  total_credits: 16
  gpa_minimum: 2.0

requirements:
  core:
    name: Core
    type: all
    category: major
    courses: [CS101, CS102, CS103]
  electives:
    name: Electives
    type: select
    category: major
    count: 2
    from:
      courses: [CS200, CS201]

courses:
  CS101:
    title: A
    prefix: CS
    number: "101"
    credits: 4
  CS102:
    title: B
    prefix: CS
    number: "102"
    credits: 4
  CS103:
    title: C
    prefix: CS
    number: "103"
    credits: 4
  CS200:
    title: D
    prefix: CS
    number: "200"
    credits: 4
    prerequisites_raw: "CS101"
  CS201:
    title: E
    prefix: CS
    number: "201"
    credits: 4
    prerequisites_raw: "CS101"
"#;
        let program = parse_degree_yaml(yaml).unwrap();
        let result = validate_degree_program(&program);
        assert!(
            result.warnings.iter().any(|w| matches!(
                w,
                ValidationWarning::CreditTotalUnreachable {
                    stated_total: 16,
                    minimum_required: 20
                }
            )),
            "expected CreditTotalUnreachable(16, 20); got {:?}",
            result.warnings
        );
    }

    #[test]
    fn test_credit_total_implausible_when_maximum_below_stated() {
        // Max possible = 4 + 4 = 8, stated total = 120 → implausible.
        let yaml = r#"
degree:
  id: implausible
  institution: T
  program: T
  total_credits: 120
  gpa_minimum: 2.0

requirements:
  core:
    name: Core
    type: all
    category: major
    courses: [CS101]
  electives:
    name: Electives
    type: select
    category: major
    count: 1
    from:
      courses: [CS200]

courses:
  CS101:
    title: A
    prefix: CS
    number: "101"
    credits: 4
  CS200:
    title: B
    prefix: CS
    number: "200"
    credits: 4
    prerequisites_raw: "CS101"
"#;
        let program = parse_degree_yaml(yaml).unwrap();
        let result = validate_degree_program(&program);
        assert!(
            result.warnings.iter().any(|w| matches!(
                w,
                ValidationWarning::CreditTotalImplausible {
                    stated_total: 120,
                    maximum_possible: 8
                }
            )),
            "expected CreditTotalImplausible(120, 8); got {:?}",
            result.warnings
        );
    }

    /// What the credit check says of a degree with 40 required credits, a stated `total` and one
    /// free-elective block.
    fn credit_check(total: u32, block: &str) -> Vec<&'static str> {
        let yaml = format!(
            "degree: {{id: t, name: T, degree_type: BS, system_type: semester, \
             total_credits: {total}}}\nrequirements:\n  \
             core: {{type: all, category: major, courses: [CS100]}}\n  \
             free: {{type: select, category: elective, from: {{include: [\"*:*\"]}}, {block}}}\n\
             courses:\n  CS100: {{title: A, prefix: CS, number: \"100\", credits: 40}}\n"
        );
        let result = validate_degree_program(&super::super::parse_degree_yaml(&yaml).unwrap());
        let kinds = result.warnings.iter().map(ValidationWarning::kind);
        kinds
            .filter(|kind| kind.starts_with("CreditTotal"))
            .collect()
    }

    /// A block that fills the degree to its total asks for no credits of its own: 40 and up to
    /// 30 of 60 is a degree of 60.
    #[test]
    fn a_block_that_fills_the_total_does_not_make_it_unreachable() {
        assert_eq!(credit_check(60, "credits: 30"), ["CreditTotalUnreachable"]);
        let fill = "credits: 30, fills_to_total: true";
        crate::test_util::assert_empty(&credit_check(60, fill));
        assert_eq!(credit_check(80, fill), ["CreditTotalImplausible"]);
    }

    #[test]
    fn a_block_with_a_range_of_credits_is_counted_by_both_ends() {
        let range = "credit_range: {min: 10, max: 20}";
        crate::test_util::assert_empty(&credit_check(55, range));
        assert_eq!(credit_check(45, range), ["CreditTotalUnreachable"]);
        assert_eq!(credit_check(65, range), ["CreditTotalImplausible"]);
    }

    #[test]
    fn test_credit_total_silent_when_total_unset() {
        let yaml = r#"
degree:
  id: notot
  institution: T
  program: T
  gpa_minimum: 2.0

requirements:
  core:
    name: Core
    type: all
    category: major
    courses: [CS101]

courses:
  CS101:
    title: A
    prefix: CS
    number: "101"
    credits: 4
"#;
        let program = parse_degree_yaml(yaml).unwrap();
        let result = validate_degree_program(&program);
        assert!(!result.warnings.iter().any(|w| matches!(
            w,
            ValidationWarning::CreditTotalUnreachable { .. }
                | ValidationWarning::CreditTotalImplausible { .. }
        )));
    }
}
