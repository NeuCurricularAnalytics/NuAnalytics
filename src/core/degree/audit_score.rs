//! How likely a degree document is to have mistakes in it, to decide which to look at first.
//!
//! Each check reports at most one finding, with a severity: 3 for what is likely wrong, 2 for
//! what needs a look and 1 for a note. The score is the sum of their squares, so that one
//! serious finding outweighs several notes. It says something of the document and nothing of
//! the degree.

use std::collections::{BTreeMap, HashMap, HashSet};

use serde::Serialize;

use super::audit::{Remark, RemarkLevel};
use super::document_metrics::{names_a_course, Extent};
use super::validation::{ValidationError, ValidationResult};
use crate::core::models::course::Course;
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

/// The most rounds to look for the end of a chain in a loop. Real ones take fewer than ten.
const MOST_ROUNDS: usize = 100;

/// The most names one message gives.
const MOST_NAMES: usize = 5;

/// What a finding is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FindingCode {
    /// A requirement lists a course the document does not define.
    UndefinedCourse,
    /// A requirement cannot be filled with the courses it lists.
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
    /// Another error that validation finds, such as a prerequisite loop.
    Invalid,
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
    /// Check `program`, whose `validation` is at hand, as is what there is to say of how many
    /// of its courses have a prerequisite recorded ([`super::audit::prerequisite_remark`]).
    #[must_use]
    pub fn of(
        program: &DegreeProgram,
        validation: &ValidationResult,
        few_prerequisites: Option<Remark>,
    ) -> Self {
        let extent = Extent::of(program);
        let few_prerequisites = few_prerequisites.map(|remark| Finding {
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
            missing_prerequisites(&program.courses),
            other_errors(validation),
            few_prerequisites,
            long_chain(&program.courses),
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
        message: format!(
            "Requirements list {number} the document does not define: {list}. Add them under \
             `courses`, or correct the key."
        ),
    })
}

fn short_pools(extent: &Extent) -> Option<Finding> {
    let pools = names(extent.unfillable.iter().map(String::as_str));
    let (number, list) = counted(&pools, "requirement")?;
    Some(Finding {
        severity: LIKELY_WRONG,
        code: FindingCode::ShortPool,
        message: format!(
            "{number} cannot be filled with the courses listed: {list}. Add the missing options, \
             or mark a course that is taken more than once as `repeatable`."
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
        "Look for a choice written as if all of it were required, or a course that counts twice."
    } else {
        "Look for requirements that are missing, such as free electives."
    };
    Some(Finding {
        severity,
        code: FindingCode::CreditGap,
        message: format!(
            "The requirements lay out {laid_out} credits and the degree states {stated}. {why}"
        ),
    })
}

fn missing_prerequisites(courses: &HashMap<String, Course>) -> Option<Finding> {
    let needs = courses.values().flat_map(|course| {
        let before = course.prerequisites_raw.iter();
        let with = course
            .corequisites
            .iter()
            .chain(&course.strict_corequisites);
        before.chain(with).filter_map(|raw| parse_to_ast(raw))
    });
    let missing: Vec<String> = needs
        .flat_map(|need| undefined_in(&need, courses))
        .collect();
    let missing = names(missing.iter().map(String::as_str));
    let (number, list) = counted(&missing, "course")?;
    Some(Finding {
        severity: if missing.len() > FEW_MISSING {
            LIKELY_WRONG
        } else {
            NEEDS_CHECKING
        },
        code: FindingCode::MissingPrerequisite,
        message: format!(
            "Courses need {number} the document does not define, before or with them: {list}. \
             Add them under `courses`, or an alternative that is there."
        ),
    })
}

/// The courses that have to be defined for `expression` to be met, and are not: of
/// alternatives, those of the one that lacks the fewest. Text that names no course can be met.
fn undefined_in(expression: &PrereqExpr, courses: &HashMap<String, Course>) -> Vec<String> {
    match expression {
        PrereqExpr::Course(name) => {
            let is_missing = names_a_course(name, courses) && !courses.contains_key(name);
            is_missing.then(|| name.clone()).into_iter().collect()
        }
        PrereqExpr::All(parts) => {
            let parts = parts.iter();
            parts.flat_map(|part| undefined_in(part, courses)).collect()
        }
        PrereqExpr::Any(parts) => {
            let parts = parts.iter().map(|part| undefined_in(part, courses));
            parts.min_by_key(Vec::len).unwrap_or_default()
        }
    }
}

/// What validation finds and no other check here does.
fn other_errors(validation: &ValidationResult) -> Option<Finding> {
    let others = validation.errors.iter().filter(|error| {
        !matches!(
            error,
            ValidationError::MissingCourse { .. }
                | ValidationError::MissingPrerequisite { .. }
                | ValidationError::MissingCorequisite { .. }
                // A pool can say which subjects count without listing their courses.
                | ValidationError::PatternMatchesNoCourses { .. }
        )
    });
    let count = others.count();
    let unit = if count == 1 { "error" } else { "errors" };
    (count > 0).then(|| Finding {
        severity: LIKELY_WRONG,
        code: FindingCode::Invalid,
        message: format!(
            "Validation finds {count} other {unit}, such as a prerequisite loop. The validation \
             report says which."
        ),
    })
}

fn long_chain(courses: &HashMap<String, Course>) -> Option<Finding> {
    let (course, length) = longest_chain(courses)?;
    (length >= LONG_CHAIN).then(|| Finding {
        severity: NEEDS_CHECKING,
        code: FindingCode::LongChain,
        message: format!(
            "{course} is the last of a chain of {length} courses that each need the one before, \
             more than nearly any degree has terms for. Check the prerequisites along it for one \
             that should be an alternative."
        ),
    })
}

/// The course at the end of the longest prerequisite chain, and how many courses that has, it
/// included. Of alternatives the one with the shortest chain counts. A course in a loop that no
/// alternative avoids has no chain, and neither has one that needs it.
///
/// The audit's deep chains are longer: they list everything a course needs, one way or another.
fn longest_chain(courses: &HashMap<String, Course>) -> Option<(String, usize)> {
    let needs: BTreeMap<&str, Option<PrereqExpr>> = courses
        .iter()
        .map(|(key, course)| {
            let raw = course.prerequisites_raw.as_deref();
            (key.as_str(), raw.and_then(parse_to_ast))
        })
        .collect();
    // Each course after those it names, as far as there is such an order.
    let mut waits_for: HashMap<&str, usize> = HashMap::new();
    let mut named_by: HashMap<&str, Vec<&str>> = HashMap::new();
    for (key, expression) in &needs {
        let mut named = HashSet::new();
        if let Some(expression) = expression {
            add_courses(expression, &mut named);
        }
        named.retain(|course| *course != *key && needs.contains_key(course));
        waits_for.insert(key, named.len());
        for course in named {
            named_by.entry(course).or_default().push(key);
        }
    }
    let mut chains: HashMap<&str, usize> = HashMap::new();
    let mut ready: Vec<&str> = needs
        .keys()
        .copied()
        .filter(|key| waits_for[key] == 0)
        .collect();
    while let Some(key) = ready.pop() {
        chains.insert(key, chain_to(needs[key].as_ref(), &chains));
        for course in named_by.get(key).into_iter().flatten() {
            let left = waits_for.entry(course).or_default();
            *left -= 1;
            if *left == 0 {
                ready.push(course);
            }
        }
    }
    // The rest is in a loop or needs a course in one. A chain that some alternative keeps short
    // is found in as many rounds as it is long, and one that has no end grows in every round.
    let rest: Vec<&str> = needs
        .keys()
        .copied()
        .filter(|key| !chains.contains_key(key))
        .collect();
    chains.extend(rest.iter().map(|key| (*key, 1)));
    let mut growing = rest.clone();
    for _ in 0..MOST_ROUNDS {
        growing = rest
            .iter()
            .copied()
            .filter(|key| {
                let length = chain_to(needs[key].as_ref(), &chains);
                chains.insert(key, length) != Some(length)
            })
            .collect();
        if growing.is_empty() {
            break;
        }
    }
    for key in growing {
        chains.remove(key);
    }
    let longest = chains.into_iter();
    let longest = longest.max_by(|(a, one), (b, other)| one.cmp(other).then_with(|| b.cmp(a)));
    longest.map(|(course, length)| (course.to_string(), length))
}

/// How many courses in a row end with one that needs `expression`.
fn chain_to(expression: Option<&PrereqExpr>, chains: &HashMap<&str, usize>) -> usize {
    1 + expression.map_or(0, |expression| chain_before(expression, chains))
}

/// How many courses in a row are needed for `expression`.
fn chain_before(expression: &PrereqExpr, chains: &HashMap<&str, usize>) -> usize {
    match expression {
        // One the document does not define is at least one course.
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

/// Add the courses that `expression` names to `named`.
fn add_courses<'e>(expression: &'e PrereqExpr, named: &mut HashSet<&'e str>) {
    match expression {
        PrereqExpr::Course(course) => {
            named.insert(course);
        }
        PrereqExpr::All(parts) | PrereqExpr::Any(parts) => {
            for part in parts {
                add_courses(part, named);
            }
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
