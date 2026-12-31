//! How likely a degree document is to have mistakes in it, to decide which to look at first.
//!
//! Each check reports at most one finding, with a severity: 3 for what is likely wrong, 2 for
//! what needs a look and 1 for a note. The score is the sum of their squares, so that one
//! serious finding outweighs several notes. It says something of the document and nothing of
//! the degree.

use std::collections::HashMap;

use serde::Serialize;

use super::audit::{prerequisite_remark, PrerequisiteShareLimits, RemarkLevel};
use super::document_metrics::{Extent, RecordedPrerequisites};
use super::validation::{ValidationError, ValidationResult};
use crate::core::models::course::Course;
use crate::core::models::CourseGraphResult;
use crate::core::prerequisite_parser::{parse_to_ast, PrereqExpr};
use crate::core::DegreeProgram;

/// Severity of a finding that is likely a mistake.
pub const LIKELY_WRONG: u8 = 3;
/// Severity of a finding that needs a look.
pub const NEEDS_CHECKING: u8 = 2;
/// Severity of a finding worth knowing.
pub const NOTE: u8 = 1;

/// How far the credits laid out may be from the stated total, of a degree of
/// [`USUAL_TOTAL`] semester credits: up to the first is fine, and from the second on it is
/// likely a mistake.
const CREDITS_OFF: (f64, f64) = (6.0, 15.0);
const USUAL_TOTAL: f64 = 120.0;

/// The most missing prerequisites that are no more than worth a look.
const FEW_MISSING: usize = 3;

/// The courses in a chain that is longer than nearly any degree has terms for.
const LONG_CHAIN: usize = 12;

/// The most names one message gives.
const MOST_NAMES: usize = 5;

/// What a finding is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingCode {
    /// A requirement lists a course the document does not define.
    UndefinedCourse,
    /// A requirement asks for more courses than it lists.
    ShortPool,
    /// The credits laid out are not those stated.
    CreditGap,
    /// A course needs one the document does not define, before or with it, and has no
    /// alternative.
    MissingPrerequisite,
    /// Few courses have a prerequisite recorded.
    FewPrerequisites,
    /// A very long prerequisite chain.
    LongChain,
}

/// Something about a document that is, or may be, a mistake.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    /// 3 for likely wrong, 2 for needs checking, 1 for a note.
    pub severity: u8,
    /// What it is about.
    pub code: FindingCode,
    /// What was found, as a sentence.
    pub message: String,
}

/// The findings on a document and what they come to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct AuditScore {
    /// The findings, the most severe first.
    pub findings: Vec<Finding>,
    /// The sum of their squared severities. 0 for a document without any.
    pub score: u32,
    /// The highest severity, 0 without findings. Look at documents in order of this and then
    /// of `score`.
    pub worst_severity: u8,
}

impl AuditScore {
    /// Check `program`, whose validation and course graph are at hand.
    #[must_use]
    pub fn of(
        program: &DegreeProgram,
        validation: &ValidationResult,
        graph: &CourseGraphResult,
        limits: PrerequisiteShareLimits,
    ) -> Self {
        let extent = Extent::of(program);
        let recorded = RecordedPrerequisites::of(&program.courses);
        let few_prerequisites = prerequisite_remark(recorded, limits).map(|remark| Finding {
            severity: match remark.level {
                RemarkLevel::Warning => NEEDS_CHECKING,
                RemarkLevel::Note => NOTE,
            },
            code: FindingCode::FewPrerequisites,
            message: remark.message,
        });
        let checks = [
            undefined_courses(validation),
            short_pools(&extent),
            credit_gap(&extent),
            missing_prerequisites(validation),
            few_prerequisites,
            long_chain(program, graph),
        ];
        Self::from_findings(checks.into_iter().flatten().collect())
    }

    fn from_findings(mut findings: Vec<Finding>) -> Self {
        findings.sort_by_key(|finding| std::cmp::Reverse(finding.severity));
        let severities = findings.iter().map(|finding| u32::from(finding.severity));
        Self {
            score: severities.map(|severity| severity * severity).sum(),
            worst_severity: findings.first().map_or(0, |finding| finding.severity),
            findings,
        }
    }
}

fn undefined_courses(validation: &ValidationResult) -> Option<Finding> {
    let undefined = names(validation.errors.iter().filter_map(|error| match error {
        ValidationError::MissingCourse { course_key, .. } => Some(course_key.as_str()),
        _ => None,
    }));
    let (number, list) = counted(&undefined, "course")?;
    Some(Finding {
        severity: LIKELY_WRONG,
        code: FindingCode::UndefinedCourse,
        message: format!("Requirements list {number} the document does not define: {list}."),
    })
}

fn short_pools(extent: &Extent) -> Option<Finding> {
    let pools = names(extent.short_pools.iter().map(String::as_str));
    let (number, list) = counted(&pools, "requirement")?;
    let asks = if pools.len() == 1 {
        "asks for more courses than it lists"
    } else {
        "ask for more courses than they list"
    };
    Some(Finding {
        severity: LIKELY_WRONG,
        code: FindingCode::ShortPool,
        message: format!(
            "{number} {asks}: {list}. Options are missing, or one course is to be taken more \
             than once."
        ),
    })
}

fn credit_gap(extent: &Extent) -> Option<Finding> {
    let stated = f64::from(extent.stated_credits.filter(|&stated| stated > 0)?);
    let laid_out = extent.laid_out_credits;
    let scale = if extent.is_in_semester_credits {
        1.0
    } else {
        stated / USUAL_TOTAL
    };
    let gap = (laid_out - stated).abs();
    let severity = if gap >= CREDITS_OFF.1 * scale {
        LIKELY_WRONG
    } else if gap > CREDITS_OFF.0 * scale {
        NEEDS_CHECKING
    } else {
        return None;
    };
    let why = if laid_out > stated {
        "A choice may be written as if all of it were required, or a course counts twice."
    } else {
        "Requirements may be missing."
    };
    Some(Finding {
        severity,
        code: FindingCode::CreditGap,
        message: format!(
            "The requirements lay out {laid_out} credits and the degree states {stated}. {why}"
        ),
    })
}

fn missing_prerequisites(validation: &ValidationResult) -> Option<Finding> {
    let missing = names(validation.errors.iter().filter_map(|error| match error {
        ValidationError::MissingPrerequisite {
            prerequisite_key: key,
            ..
        }
        | ValidationError::MissingCorequisite {
            corequisite_key: key,
            ..
        } => Some(key.as_str()),
        _ => None,
    }));
    let (number, list) = counted(&missing, "course")?;
    Some(Finding {
        severity: if missing.len() > FEW_MISSING {
            LIKELY_WRONG
        } else {
            NEEDS_CHECKING
        },
        code: FindingCode::MissingPrerequisite,
        message: format!(
            "Prerequisites and corequisites name {number} the document does not define: {list}."
        ),
    })
}

fn long_chain(program: &DegreeProgram, graph: &CourseGraphResult) -> Option<Finding> {
    let (course, length) = longest_chain(&program.courses, graph.graph.topological_order()?)?;
    (length >= LONG_CHAIN).then(|| Finding {
        severity: NEEDS_CHECKING,
        code: FindingCode::LongChain,
        message: format!(
            "{course} is the last of a chain of {length} courses that each need the one before, \
             more than nearly any degree has terms for."
        ),
    })
}

/// The course at the end of the longest prerequisite chain, and how many courses that has, it
/// included. Of alternatives the one with the shortest chain counts. `in_order` has every
/// course after those it needs.
///
/// The audit's deep chains are longer: they list everything a course needs, one way or another.
fn longest_chain<'a>(
    courses: &HashMap<String, Course>,
    in_order: &'a [String],
) -> Option<(&'a str, usize)> {
    let mut chains: HashMap<&str, usize> = HashMap::new();
    for key in in_order {
        let needs = courses
            .get(key)
            .and_then(|c| c.prerequisites_raw.as_deref());
        let before = needs.and_then(parse_to_ast);
        let before = before.map_or(0, |expression| chain_before(&expression, &chains));
        chains.insert(key, before + 1);
    }
    let longest = chains.into_iter();
    longest.max_by(|(a, one), (b, other)| one.cmp(other).then_with(|| b.cmp(a)))
}

/// How many courses in a row are needed for `expression`.
fn chain_before(expression: &PrereqExpr, chains: &HashMap<&str, usize>) -> usize {
    match expression {
        // Every course has its chain by now, but for one in a loop.
        PrereqExpr::Course(course) => chains.get(course.as_str()).copied().unwrap_or(1),
        PrereqExpr::All(parts) => {
            let parts = parts.iter().map(|part| chain_before(part, chains));
            parts.max().unwrap_or(0)
        }
        PrereqExpr::Any(parts) => {
            let parts = parts.iter().map(|part| chain_before(part, chains));
            parts.min().unwrap_or(0)
        }
    }
}

/// Each name once, in order.
fn names<'a>(all: impl Iterator<Item = &'a str>) -> Vec<&'a str> {
    let mut names: Vec<&str> = all.collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// "1 course" or "7 courses", and the first few of `names`. `None` when there are none.
fn counted(names: &[&str], unit: &str) -> Option<(String, String)> {
    let plural = if names.len() == 1 { "" } else { "s" };
    let list = names.get(..MOST_NAMES).unwrap_or(names).join(", ");
    let list = match names.len().saturating_sub(MOST_NAMES) {
        0 => list,
        more => format!("{list} and {more} more"),
    };
    (!names.is_empty()).then(|| (format!("{} {unit}{plural}", names.len()), list))
}

#[cfg(test)]
mod tests;
