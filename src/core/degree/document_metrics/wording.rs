//! What courses need, as a reader would write it.

use std::collections::HashSet;

use super::reach::Reach;
use super::requisites::Requisites;
use super::usable::SetAside;
use crate::core::prerequisite_parser::PrereqExpr;

impl SetAside {
    /// The course, what it needs, and why not every student has that: `MATH156 needs MATH118,
    /// which no requirement offers`. A long list is cut short.
    #[must_use]
    pub fn in_words(&self) -> String {
        let needs = shortened(&all_of(&self.needs));
        let why = match (self.outside_degree, self.outside.as_slice()) {
            (true, _) => "which no requirement offers".to_string(),
            (_, []) => "which not every one of these ways has".to_string(),
            (_, [one]) => format!("which in turn needs {one}, and no requirement offers that"),
            (_, several) => {
                let several = shortened(&several.join(", "));
                format!(
                    "which in turn needs one or more of {several}, and no requirement offers those"
                )
            }
        };
        format!("{} needs {needs}, {why}", self.of)
    }
}

/// The most characters of what a course needs to show in a sentence.
const MOST_SHOWN: usize = 200;

/// Needs that must all be met, as one expression.
fn all_of(needs: &[String]) -> String {
    let each = needs.iter().map(|need| {
        if needs.len() > 1 && need.contains('|') {
            format!("({need})")
        } else {
            need.clone()
        }
    });
    each.collect::<Vec<_>>().join(" & ")
}

/// `text`, or the start of a long one.
fn shortened(text: &str) -> String {
    let mut start: String = text.chars().take(MOST_SHOWN).collect();
    if start.len() < text.len() {
        start.push('…');
    }
    start
}

/// Puts needs into words.
pub(super) struct Wording<'a>(pub &'a Requisites<'a>);

impl Wording<'_> {
    /// What an option needs that not every student has, such as `MATH256 | MATH261`, where a
    /// student takes one of `alternatives`: some courses together. `None` when one of them
    /// needs nothing. Where the degree can meet a need, by its `reach`, courses from outside are
    /// left out of it.
    pub(super) fn needs_of(&self, alternatives: &[Vec<&str>], reach: &Reach) -> Option<String> {
        let has = |course: &str| self.0.everyone_has(course);
        let can = |course: &str| reach.is_within(course);
        let mut any = Vec::new();
        for courses in alternatives {
            let needs = self.what_is_left(courses, &has, &can);
            if needs.is_empty() {
                return None;
            }
            let needs = joined(needs, PrereqExpr::All);
            if !any.contains(&needs) {
                any.push(needs);
            }
        }
        (!any.is_empty()).then(|| joined(any, PrereqExpr::Any).to_expression_string())
    }

    /// What a course that every student takes needs and no requirement offers.
    pub(super) fn not_offered_to(&self, course: &str) -> Vec<String> {
        let has = |course: &str| self.0.is_everyones(course);
        let can = |course: &str| self.0.is_in_degree(course);
        let needs = self.what_is_left(&[course], &has, &can);
        let needs = needs.iter().filter(|need| !self.can_be_met(need, &can));
        needs.map(PrereqExpr::to_expression_string).collect()
    }

    /// The courses that `course` states it needs, one way or another, each once.
    pub(super) fn stated_by(&self, course: &str) -> Vec<String> {
        let mut stated = Vec::new();
        for expression in self.0.expressions(course) {
            add_named_in(&expression, &mut stated);
        }
        let mut seen = HashSet::new();
        stated.retain(|course| seen.insert(course.clone()));
        stated
    }

    /// One need by its number, as those of the `stated` courses that would do.
    pub(super) fn need_of(&self, stated: &[String], need: usize) -> String {
        let would_do = self.0.courses_for(need);
        let stated = stated.iter().filter(|course| would_do.contains(*course));
        stated.map(String::as_str).collect::<Vec<_>>().join(" | ")
    }

    /// What `courses`, taken together, need that nobody `has`: everything that must be met. Of
    /// alternatives, only those are named that `can` be met, if any can.
    fn what_is_left(
        &self,
        courses: &[&str],
        has: &impl Fn(&str) -> bool,
        can: &impl Fn(&str) -> bool,
    ) -> Vec<PrereqExpr> {
        let mut needed: Vec<PrereqExpr> = Vec::new();
        let taken: HashSet<&str> = courses.iter().copied().collect();
        for dependent in courses {
            let has = |by: &str| (has(by) || taken.contains(by)) && by != *dependent;
            for expression in self.0.expressions(dependent) {
                let each = match self.left_of(&expression, dependent, &has, can) {
                    None => Vec::new(),
                    Some(PrereqExpr::All(parts)) => parts,
                    Some(other) => vec![other],
                };
                for need in each {
                    if !needed.contains(&need) {
                        needed.push(need);
                    }
                }
            }
        }
        needed
    }

    /// `expression` without what one `has`. `None` when that is all of it.
    fn left_of(
        &self,
        expression: &PrereqExpr,
        dependent: &str,
        has: &impl Fn(&str) -> bool,
        can: &impl Fn(&str) -> bool,
    ) -> Option<PrereqExpr> {
        match expression {
            PrereqExpr::Course(course) => {
                let is_met =
                    course == dependent || has(course) || self.0.equivalents_of(course).any(has);
                (!is_met).then(|| expression.clone())
            }
            PrereqExpr::All(parts) => {
                let left = parts
                    .iter()
                    .filter_map(|part| self.left_of(part, dependent, has, can));
                let left: Vec<PrereqExpr> = left.collect();
                (!left.is_empty()).then(|| joined(left, PrereqExpr::All))
            }
            PrereqExpr::Any(parts) => {
                let left = parts
                    .iter()
                    .map(|part| self.left_of(part, dependent, has, can));
                let mut left = left.collect::<Option<Vec<PrereqExpr>>>()?;
                if left.iter().any(|part| self.can_be_met(part, can)) {
                    left.retain(|part| self.can_be_met(part, can));
                }
                (!left.is_empty()).then(|| joined(left, PrereqExpr::Any))
            }
        }
    }

    /// Whether courses that one `can` have meet `expression`.
    fn can_be_met(&self, expression: &PrereqExpr, can: &impl Fn(&str) -> bool) -> bool {
        match expression {
            PrereqExpr::Course(course) => can(course) || self.0.equivalents_of(course).any(can),
            PrereqExpr::All(parts) => parts.iter().all(|part| self.can_be_met(part, can)),
            PrereqExpr::Any(parts) => parts.iter().any(|part| self.can_be_met(part, can)),
        }
    }
}

/// Add the courses that `expression` names to `named`.
fn add_named_in(expression: &PrereqExpr, named: &mut Vec<String>) {
    match expression {
        PrereqExpr::Course(course) => named.push(course.clone()),
        PrereqExpr::All(parts) | PrereqExpr::Any(parts) => {
            for part in parts {
                add_named_in(part, named);
            }
        }
    }
}

/// `parts` as one expression, which a single one already is.
fn joined(mut parts: Vec<PrereqExpr>, all: fn(Vec<PrereqExpr>) -> PrereqExpr) -> PrereqExpr {
    if parts.len() == 1 {
        parts.remove(0)
    } else {
        all(parts)
    }
}
