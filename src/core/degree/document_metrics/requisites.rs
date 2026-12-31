//! What each course of a degree needs before or with it, as far as a choice can meet it.
//!
//! A course's prerequisites and corequisites are read as a list of needs that must all be met,
//! each by any one of some courses: "A and (B or C)" is the needs A, and B or C. What every
//! student takes anyway is met. Of the rest, a need that no requirement offers a course for
//! can only be met from outside the degree.

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::ops::{BitAnd, BitOr};

use super::credits::Part;
use super::pool::{is_open, PoolReader};
use crate::core::degree::course_reference::{courses_named, CourseReference};
use crate::core::models::course::Course;
use crate::core::models::degree::{Requirement, RequirementType};
use crate::core::prerequisite_parser::{parse_to_ast, PrereqExpr};
use crate::core::report::inputs::build_equivalence_map;

/// The most different needs a degree can have here. Real ones have up to about sixty.
const MOST_NEEDS: usize = 256;

/// The most needs one course's requisites may come to: "(A and B) or (C and D)" is four, and
/// every further alternative multiplies them.
const MOST_NEEDS_OF_ONE: usize = 1_000;

/// How many comparisons of two needs one degree may take, which keeps a made-up one short.
/// Real ones take some thousands.
const MOST_COMPARISONS: usize = 10_000_000;

/// A set of needs, one bit for each.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct Needs([u64; MOST_NEEDS / 64]);

impl Needs {
    pub(super) const NONE: Self = Self([0; MOST_NEEDS / 64]);
    pub(super) const ALL: Self = Self([u64::MAX; MOST_NEEDS / 64]);

    const fn add(&mut self, need: usize) {
        self.0[need / 64] |= 1 << (need % 64);
    }

    pub(super) fn without(self, others: Self) -> Self {
        Self(std::array::from_fn(|i| self.0[i] & !others.0[i]))
    }

    const fn has(self, need: usize) -> bool {
        self.0[need / 64] >> (need % 64) & 1 == 1
    }

    /// Each of the needs on its own.
    pub(super) fn each(self) -> impl Iterator<Item = Self> {
        (0..MOST_NEEDS)
            .filter(move |&need| self.has(need))
            .map(|need| {
                let mut one = Self::default();
                one.add(need);
                one
            })
    }

    pub(super) fn are_none(self) -> bool {
        self == Self::default()
    }

    pub(super) fn are_within(self, others: Self) -> bool {
        self.without(others).are_none()
    }
}

impl BitOr for Needs {
    type Output = Self;

    fn bitor(self, others: Self) -> Self {
        Self(std::array::from_fn(|i| self.0[i] | others.0[i]))
    }
}

impl BitAnd for Needs {
    type Output = Self;

    fn bitand(self, others: Self) -> Self {
        Self(std::array::from_fn(|i| self.0[i] & others.0[i]))
    }
}

/// What one course needs beyond what every student takes.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct CourseNeeds {
    /// The needs a choice of the degree can meet.
    pub open: Needs,
    /// Whether it needs something from outside the degree as well.
    pub outside: bool,
}

/// The requisites of a degree's courses.
pub(super) struct Requisites<'a> {
    courses: &'a HashMap<String, Course>,
    /// Every course's equivalents, itself included.
    equivalents: HashMap<String, HashSet<String>>,
    /// Courses every student takes.
    everyone: HashSet<String>,
    /// Courses some requirement offers or requires.
    offered: HashSet<String>,
    needs: HashMap<String, CourseNeeds>,
    /// The needs each course meets.
    meets: HashMap<String, Needs>,
    /// The courses every student takes that a choice has to meet a need of, in name order.
    needs_of_everyone: Vec<(String, Needs)>,
    /// The courses that meet each need, by its number.
    numbered: Vec<BTreeSet<String>>,
    /// The needs that only courses meet which need something from outside the degree.
    blocked: Needs,
}

impl<'a> Requisites<'a> {
    /// Read the requisites of a degree with these `parts`, of which `is_major` tells the
    /// major's. `None` when they are too many or too tangled to keep apart.
    pub(super) fn new(
        courses: &'a HashMap<String, Course>,
        requirements: &HashMap<String, Requirement>,
        reader: &PoolReader<'_>,
        parts: &[Part<'_>],
        is_major: impl Fn(&Requirement) -> bool,
    ) -> Option<Self> {
        let mut read = Self {
            courses,
            equivalents: build_equivalence_map(requirements),
            everyone: reader.required().clone(),
            offered: HashSet::new(),
            needs: HashMap::new(),
            meets: HashMap::new(),
            needs_of_everyone: Vec::new(),
            numbered: Vec::new(),
            blocked: Needs::NONE,
        };
        for part in parts {
            offered(reader, part.req, &mut read.offered);
            if !is_major(part.req) {
                read.everyone.extend(always_taken(reader, part));
            }
        }
        read.number_needs()?;
        read.blocked = read.blocked_needs();
        Some(read)
    }

    /// Give every need a number, in an order that does not change from run to run.
    fn number_needs(&mut self) -> Option<()> {
        let concerned: BTreeSet<String> = self.offered.union(&self.everyone).cloned().collect();
        let mut numbers: HashMap<BTreeSet<String>, usize> = HashMap::new();
        let mut left = MOST_COMPARISONS;
        for course in &concerned {
            let mut needs = CourseNeeds::default();
            let unmet = self.unmet(course, &mut left)?;
            let can_be_met: Vec<BTreeSet<String>> = unmet
                .into_iter()
                .filter_map(|mut need| {
                    need.retain(|other| self.offered.contains(other));
                    needs.outside |= need.is_empty();
                    (!need.is_empty()).then_some(need)
                })
                .collect();
            for need in smallest(can_be_met, &mut left)? {
                let next = numbers.len();
                let number = *numbers.entry(need).or_insert(next);
                if number >= MOST_NEEDS {
                    return None;
                }
                needs.open.add(number);
            }
            self.needs.insert(course.clone(), needs);
            if self.everyone.contains(course) && !needs.open.are_none() {
                self.needs_of_everyone.push((course.clone(), needs.open));
            }
        }
        self.numbered = vec![BTreeSet::new(); numbers.len()];
        for (need, number) in numbers {
            for course in &need {
                self.meets.entry(course.clone()).or_default().add(number);
            }
            self.numbered[number] = need;
        }
        Some(())
    }

    /// The needs of `course` that nothing every student takes meets, each as the courses that
    /// would. `None` when it takes more comparisons than are `left`.
    fn unmet(&self, course: &str, left: &mut usize) -> Option<Vec<BTreeSet<String>>> {
        let mut needs = Vec::new();
        for expression in self.expressions(course) {
            needs.extend(self.all_of(&expression, course, left)?);
        }
        let mut needs = smallest(needs, left)?;
        needs.retain(|need| !need.iter().any(|other| self.everyone.contains(other)));
        Some(needs)
    }

    /// What a course states it needs before or with it.
    fn expressions(&self, course: &str) -> Vec<PrereqExpr> {
        let Some(course) = self.courses.get(course) else {
            return Vec::new();
        };
        let before = course.prerequisites_raw.iter();
        let with = course
            .corequisites
            .iter()
            .chain(&course.strict_corequisites);
        before
            .chain(with)
            .filter_map(|raw| parse_to_ast(raw))
            .collect()
    }

    /// `expression` as needs that must all be met. An equivalent of a course does as well as
    /// the course, but `dependent`, whose requisite it is, never meets its own.
    fn all_of(
        &self,
        expression: &PrereqExpr,
        dependent: &str,
        left: &mut usize,
    ) -> Option<Vec<BTreeSet<String>>> {
        match expression {
            PrereqExpr::Course(course) if course == dependent => Some(Vec::new()),
            PrereqExpr::Course(course) => {
                let mut any = self.equivalents.get(course).cloned().unwrap_or_default();
                any.insert(course.clone());
                any.remove(dependent);
                Some(vec![any.into_iter().collect()])
            }
            PrereqExpr::All(parts) => {
                let mut needs = Vec::new();
                for part in parts {
                    needs.extend(self.all_of(part, dependent, left)?);
                }
                smallest(needs, left)
            }
            PrereqExpr::Any(parts) => {
                let mut needs = vec![BTreeSet::new()];
                for part in parts {
                    let others = self.all_of(part, dependent, left)?;
                    if needs.len().saturating_mul(others.len()) > MOST_NEEDS_OF_ONE {
                        return None;
                    }
                    let either = needs
                        .iter()
                        .flat_map(|need| others.iter().map(move |o| need | o));
                    needs = smallest(either.collect(), left)?;
                }
                Some(needs)
            }
        }
    }

    /// Whether no course needs anything that a choice would have to meet.
    pub(super) fn are_none(&self) -> bool {
        let mut needs = self.needs.values();
        needs.all(|needs| needs.open.are_none() && !needs.outside)
    }

    /// What a course needs beyond what every student takes.
    pub(super) fn needs(&self, course: &str) -> CourseNeeds {
        self.needs.get(course).copied().unwrap_or_default()
    }

    /// The needs a course meets.
    pub(super) fn meets(&self, course: &str) -> Needs {
        self.meets.get(course).copied().unwrap_or_default()
    }

    /// Whether every student takes the course.
    pub(super) fn is_everyones(&self, course: &str) -> bool {
        self.everyone.contains(course)
    }

    /// The courses every student takes, in name order.
    pub(super) fn everyones(&self) -> BTreeSet<&str> {
        self.everyone.iter().map(String::as_str).collect()
    }

    /// The courses every student takes that a choice has to meet a need of, in name order.
    pub(super) fn needs_of_everyone(&self) -> &[(String, Needs)] {
        &self.needs_of_everyone
    }

    /// What `courses`, taken together, need beyond what every student takes: everything that
    /// must be met, such as `MATH256 | MATH261`. Where a choice of the degree can meet a need,
    /// courses from outside the degree are left out of it.
    pub(super) fn what_is_needed(&self, courses: &[&str]) -> Vec<PrereqExpr> {
        let mut needed: Vec<PrereqExpr> = Vec::new();
        for course in courses {
            for expression in self.expressions(course) {
                let each = match self.what_is_left(&expression, course, courses) {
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

    /// `expression` without what is met. `None` when all of it is.
    fn what_is_left(
        &self,
        expression: &PrereqExpr,
        dependent: &str,
        taken: &[&str],
    ) -> Option<PrereqExpr> {
        match expression {
            PrereqExpr::Course(course) => {
                let is_met = |by: &str| {
                    let is_there = self.is_everyones(by) || taken.contains(&by);
                    is_there && by != dependent
                };
                let equivalents = self.equivalents.get(course).into_iter().flatten();
                let met = course == dependent
                    || is_met(course)
                    || equivalents.map(String::as_str).any(is_met);
                (!met).then(|| expression.clone())
            }
            PrereqExpr::All(parts) => {
                let left = parts
                    .iter()
                    .filter_map(|part| self.what_is_left(part, dependent, taken));
                let left: Vec<PrereqExpr> = left.collect();
                (!left.is_empty()).then(|| joined(left, PrereqExpr::All))
            }
            PrereqExpr::Any(parts) => {
                let left = parts
                    .iter()
                    .map(|part| self.what_is_left(part, dependent, taken));
                let mut left = left.collect::<Option<Vec<PrereqExpr>>>()?;
                if left.iter().any(|part| self.can_be_met(part)) {
                    left.retain(|part| self.can_be_met(part));
                }
                (!left.is_empty()).then(|| joined(left, PrereqExpr::Any))
            }
        }
    }

    /// Whether some need of `courses`, taken together, can only be met from outside the
    /// degree: one of their own, or one of a course they cannot do without.
    fn are_blocked(&self, courses: &[&str]) -> bool {
        let met = courses
            .iter()
            .fold(Needs::NONE, |met, course| met | self.meets(course));
        courses.iter().any(|course| {
            let needs = self.needs(course);
            needs.outside || !(needs.open & self.blocked).without(met).are_none()
        })
    }

    /// What `taken`, of which a student takes one, needs from outside the degree, itself or by
    /// way of a course it needs. Nothing when one of them can do without.
    pub(super) fn outside(&self, taken: &[Vec<&str>]) -> Vec<String> {
        let mut found: Vec<String> = Vec::new();
        if taken.is_empty() || !taken.iter().all(|courses| self.are_blocked(courses)) {
            return found;
        }
        let mut seen: HashSet<&str> = taken.iter().flatten().copied().collect();
        let mut waiting: VecDeque<&str> = taken.iter().flatten().copied().collect();
        while let Some(course) = waiting.pop_front() {
            for need in self.what_is_needed(&[course]) {
                let text = need.to_expression_string();
                if !self.can_be_met(&need) && !found.contains(&text) {
                    found.push(text);
                }
            }
            for (number, need) in self.numbered.iter().enumerate() {
                let is_blocked = (self.needs(course).open & self.blocked).has(number);
                if is_blocked {
                    waiting.extend(need.iter().map(String::as_str).filter(|c| seen.insert(c)));
                }
            }
        }
        found
    }

    /// The needs that every course that meets them has a blocked need of its own.
    fn blocked_needs(&self) -> Needs {
        let mut blocked = Needs::NONE;
        loop {
            let before = blocked;
            for (number, need) in self.numbered.iter().enumerate() {
                let is_blocked = |course: &String| {
                    let needs = self.needs(course);
                    needs.outside || !(needs.open & blocked).are_none()
                };
                if !blocked.has(number) && need.iter().all(is_blocked) {
                    blocked.add(number);
                }
            }
            if blocked == before {
                return blocked;
            }
        }
    }

    /// Whether the degree offers what `expression` asks for.
    pub(super) fn can_be_met(&self, expression: &PrereqExpr) -> bool {
        match expression {
            PrereqExpr::Course(course) => {
                let mut equivalents = self.equivalents.get(course).into_iter().flatten();
                self.offered.contains(course) || equivalents.any(|c| self.offered.contains(c))
            }
            PrereqExpr::All(parts) => parts.iter().all(|part| self.can_be_met(part)),
            PrereqExpr::Any(parts) => parts.iter().any(|part| self.can_be_met(part)),
        }
    }
}

/// `parts` as one expression, which a single one already is.
pub(super) fn joined(
    mut parts: Vec<PrereqExpr>,
    all: fn(Vec<PrereqExpr>) -> PrereqExpr,
) -> PrereqExpr {
    if parts.len() == 1 {
        parts.remove(0)
    } else {
        all(parts)
    }
}

/// `needs` without those that another one implies: who has B has "A or B". `None` when it
/// takes more comparisons than are `left`.
fn smallest(mut needs: Vec<BTreeSet<String>>, left: &mut usize) -> Option<Vec<BTreeSet<String>>> {
    *left = left.checked_sub(needs.len().saturating_mul(needs.len()))?;
    needs.sort_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));
    let mut kept: Vec<BTreeSet<String>> = Vec::new();
    for need in needs {
        if !kept.iter().any(|smaller| smaller.is_subset(&need)) {
            kept.push(need);
        }
    }
    Some(kept)
}

/// Add every course a requirement offers or requires to `found`. An open slot offers none by
/// name.
fn offered(reader: &PoolReader<'_>, req: &Requirement, found: &mut HashSet<String>) {
    if is_open(req) {
        return;
    }
    match req.req_type {
        RequirementType::All => {
            let entries = req.courses.iter().flatten();
            found.extend(entries.flat_map(|entry| courses_named(entry)));
        }
        RequirementType::Select => {
            let options = reader.pool(req, f64::INFINITY).options;
            let courses = options.iter().flat_map(CourseReference::courses);
            found.extend(courses.map(str::to_string));
        }
        RequirementType::OneOf => {
            for option in req.options.iter().flatten() {
                for nested in &option.requirements {
                    offered(reader, nested, found);
                }
            }
        }
    }
}

/// The courses of a pool that takes all it has.
fn always_taken(reader: &PoolReader<'_>, part: &Part<'_>) -> Vec<String> {
    if part.req.req_type != RequirementType::Select || is_open(part.req) {
        return Vec::new();
    }
    let pool = reader.pool(part.req, part.limit);
    if reader.groups(part.req, &pool).is_some() || pool.options.len() > pool.picks {
        return Vec::new();
    }
    let sure = pool.options.iter().filter(|option| !option.is_equivalent());
    let courses = sure.flat_map(CourseReference::courses);
    courses.map(str::to_string).collect()
}
