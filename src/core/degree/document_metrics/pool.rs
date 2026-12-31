//! What a `select` requirement asks for: how many of which options.
//!
//! This reads the document as written. Plan generation resolves the same pools into the
//! course lists it enumerates (`RequirementResolver`), with limits and orderings that a
//! count of options must not have.

use std::collections::{HashMap, HashSet};

use crate::core::degree::course_pattern::{is_unrestricted, ExactNumber, PatternSet, StatedCourse};
use crate::core::degree::course_reference::{courses_named, CourseReference};
use crate::core::models::course::Course;
use crate::core::models::degree::{FromClause, Requirement, RequirementType};
use crate::core::statistics::median;

/// Credits of a course nothing is known about, in a degree that counts credits.
const USUAL_CREDITS: f64 = 3.0;

/// What a `select` asks for: `picks` of its options.
pub(super) struct Pool {
    /// The options. A bundle, or a set of alternatives, is one.
    pub options: Vec<CourseReference>,
    /// How many are taken: at least 1, unless there is no room for any.
    pub picks: usize,
    /// The credits it comes to.
    pub credits: f64,
}

/// A pool split in groups. Its picks must hold `per_group` options from each of `required`
/// groups.
pub(super) struct Groups {
    /// The options of each group.
    pub options: Vec<Vec<CourseReference>>,
    /// The options that are in no group.
    pub others: Vec<CourseReference>,
    /// How many of the groups are taken from.
    pub required: usize,
    /// How many options are taken from each of those, at least.
    pub per_group: usize,
}

impl Groups {
    /// Whether `picks` options can be taken with enough from enough groups.
    pub(super) fn can_be_filled(&self, picks: usize) -> bool {
        let sizes = || self.options.iter().map(Vec::len);
        let large = sizes().filter(|&size| size >= self.per_group).count();
        large >= self.required && picks <= sizes().sum::<usize>() + self.others.len()
    }
}

/// Reads requirements against one degree's courses.
pub(super) struct PoolReader<'a> {
    courses: &'a HashMap<String, Course>,
    /// Courses every student takes, which `exclude_used` keeps out of a pool.
    required: HashSet<String>,
    /// Every course as it states itself, in key order.
    stated: Vec<(&'a str, StatedCourse)>,
    /// Credits of a course nothing is known about: [`USUAL_CREDITS`], or 1 in a degree that
    /// counts courses and not credits, where the usual course carries 1.
    unknown_credits: f64,
    /// Credits of the median course, or [`USUAL_CREDITS`] when none has any.
    usual_credits: f64,
}

impl<'a> PoolReader<'a> {
    pub(super) fn new(
        courses: &'a HashMap<String, Course>,
        requirements: &HashMap<String, Requirement>,
    ) -> Self {
        let required = requirements
            .values()
            .filter(|req| req.req_type == RequirementType::All)
            .flat_map(|req| req.courses.iter().flatten())
            .filter(|entry| !entry.trim_start().starts_with('{'))
            .flat_map(|entry| courses_named(entry))
            .collect();
        let carrying: Vec<f64> = courses
            .values()
            .map(credits_of)
            .filter(|&credits| credits > 0.0)
            .collect();
        let usual_credits = median(&carrying).unwrap_or(USUAL_CREDITS);
        let mut stated: Vec<(&str, StatedCourse)> = courses
            .iter()
            .map(|(key, course)| (key.as_str(), StatedCourse::new(key, course)))
            .collect();
        stated.sort_unstable_by_key(|(key, _)| *key);
        Self {
            courses,
            required,
            stated,
            unknown_credits: if usual_credits <= 1.0 {
                1.0
            } else {
                USUAL_CREDITS
            },
            usual_credits,
        }
    }

    /// The courses every student takes: those the degree's `all` requirements name.
    pub(super) const fn required(&self) -> &HashSet<String> {
        &self.required
    }

    /// Credits of the usual course.
    pub(super) const fn usual_credits(&self) -> f64 {
        self.usual_credits
    }

    /// Credits of `count` courses the document does not name.
    pub(super) fn unnamed(&self, count: u32) -> f64 {
        f64::from(count) * self.unknown_credits
    }

    fn course_credits(&self, key: &str) -> f64 {
        self.courses
            .get(key)
            .map_or(self.unknown_credits, credits_of)
    }

    /// Credits of one entry: a bundle's together, the least of a set of alternatives, since
    /// that is all the entry is sure to give. Plan generation counts the first alternative,
    /// which is the one it takes (`reference_credits`).
    pub(super) fn entry_credits(&self, entry: &CourseReference) -> f64 {
        let credits = entry
            .courses()
            .into_iter()
            .map(|key| self.course_credits(key));
        if entry.is_equivalent() {
            credits.fold(f64::INFINITY, f64::min)
        } else {
            credits.sum()
        }
    }

    /// The median of the options' credits, or an unknown course's when there are none.
    pub(super) fn median_credits(&self, options: &[CourseReference]) -> f64 {
        let credits: Vec<f64> = options.iter().map(|o| self.entry_credits(o)).collect();
        median(&credits).unwrap_or(self.unknown_credits)
    }

    /// Read a `select` that is not [`is_open`], taking at most `limit` credits.
    pub(super) fn pool(&self, req: &Requirement, limit: f64) -> Pool {
        let options = req.from.iter().flat_map(|from| self.options(from));
        let options = self.without_used(req, options);
        let mut picks = self.picks(req, &options);
        // A handful of courses, far below where a count stops being exact.
        #[allow(clippy::cast_precision_loss)]
        let mut credits = super::credits::stated(req)
            .unwrap_or_else(|| picks as f64 * self.median_credits(&options));
        if credits > limit {
            credits = limit;
            // While there is room it takes something, and never more than the whole block.
            let cut = self.picks_worth(limit, &options);
            let cut = cut.map_or(picks, |cut| cut.clamp(1, picks));
            picks = if limit > 0.0 { cut } else { 0 };
        }
        Pool {
            options,
            picks,
            credits,
        }
    }

    /// The groups of a `select` whose `pool` has some. One cut to fewer options than its groups
    /// ask for, as there are no more credits to fill, is a pool without groups.
    pub(super) fn groups(&self, req: &Requirement, pool: &Pool) -> Option<Groups> {
        let from = req.from.as_ref()?;
        let (required, per_group) = groups_asked(from)?;
        if pool.picks < required.saturating_mul(per_group) {
            return None;
        }
        let options = from.groups.iter().flatten().map(|group| {
            let mut seen = HashSet::new();
            let options = self
                .defined(&group.courses)
                .filter(|option| seen.insert(option.clone()));
            self.without_used(req, options)
        });
        let options: Vec<Vec<CourseReference>> = options.collect();
        let grouped: HashSet<&CourseReference> = options.iter().flatten().collect();
        let others = pool.options.iter().filter(|o| !grouped.contains(o));
        let others = others.cloned().collect();
        Some(Groups {
            options,
            others,
            required,
            per_group,
        })
    }

    /// `options` without the courses the degree requires, where `req` says `exclude_used`: of
    /// a `{A, B}` those that are left, which can be an option already, and a `[A, B]` unless
    /// all of it is required.
    fn without_used(
        &self,
        req: &Requirement,
        options: impl Iterator<Item = CourseReference>,
    ) -> Vec<CourseReference> {
        let constraints = req.constraints.as_ref();
        if !constraints.and_then(|c| c.exclude_used).unwrap_or(false) {
            return options.collect();
        }
        let is_left = |key: &str| !self.required.contains(key);
        let mut seen = HashSet::new();
        options
            .filter_map(|option| {
                if option.is_equivalent() {
                    plain(option, is_left)
                } else {
                    let is_any_left = option.courses().into_iter().any(is_left);
                    is_any_left.then_some(option)
                }
            })
            .filter(|option| seen.insert(option.clone()))
            .collect()
    }

    /// The options written in `entries`, with only the courses the document defines.
    fn defined<'e>(
        &'e self,
        entries: impl IntoIterator<Item = &'e String> + 'e,
    ) -> impl Iterator<Item = CourseReference> + 'e {
        entries
            .into_iter()
            .filter_map(|entry| CourseReference::parse(entry).ok())
            .filter_map(|option| plain(option, |key| self.courses.contains_key(key)))
    }

    /// The options of a pool: its courses and groups, then the catalog's courses that match
    /// its patterns. `exclude` takes courses from the patterns only: a course the pool lists
    /// stays, as the format says. An option the document defines no course of is left out,
    /// since nothing is known about it.
    fn options(&self, from: &FromClause) -> Vec<CourseReference> {
        let groups = from
            .groups
            .iter()
            .flatten()
            .flat_map(|group| &group.courses);
        let listed: Vec<CourseReference> = self
            .defined(from.courses.iter().flatten().chain(groups))
            .collect();

        let excluded_keys: HashSet<&str> =
            from.exclude.iter().flatten().map(String::as_str).collect();
        // In `exclude`, `CS:399` is that one course.
        let excluded = PatternSet::new(excluded_keys.iter().copied(), ExactNumber::Course);
        let included = from.pattern.iter().chain(from.include.iter().flatten());
        let included = PatternSet::new(included.map(String::as_str), ExactNumber::Thousand);
        let named: HashSet<&str> = listed.iter().flat_map(CourseReference::courses).collect();
        let matched: Vec<CourseReference> = self
            .stated
            .iter()
            .filter(|(key, course)| {
                included.matches(course)
                    && !excluded.matches(course)
                    && !named.contains(key)
                    && !excluded_keys.contains(key)
            })
            .map(|(key, _)| CourseReference::Single((*key).to_string()))
            .collect();

        let mut seen = HashSet::new();
        listed
            .into_iter()
            .chain(matched)
            .filter(|option| seen.insert(option.clone()))
            .collect()
    }

    /// How many options a `select` takes: its count, else what its credits come to, a plan
    /// having to reach them. Never fewer than its groups ask for.
    fn picks(&self, req: &Requirement, options: &[CourseReference]) -> usize {
        let from_groups = req.from.as_ref().and_then(groups_asked);
        let from_groups = from_groups.map(|(required, each)| required.saturating_mul(each));
        let from_credits =
            super::credits::stated(req).and_then(|credits| self.picks_worth(credits, options));
        let own = req.count.map(|count| count as usize).or(from_credits);
        own.max(from_groups).unwrap_or(1).max(1)
    }

    /// How many options come to `credits` at the median one, a half rounding up. `None` when
    /// the options carry no credits.
    fn picks_worth(&self, credits: f64, options: &[CourseReference]) -> Option<usize> {
        let each = self.median_credits(options);
        // Small and not negative: credits of one requirement over credits of one course.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        (each > 0.0).then(|| (credits / each).round() as usize)
    }
}

/// How many of a pool's groups are taken from, all unless it says, and how many options each,
/// 1 unless it says. `None` for a pool without groups.
fn groups_asked(from: &FromClause) -> Option<(usize, usize)> {
    let groups = from.groups.as_ref()?;
    let required = from.groups_required.map_or(groups.len(), |n| n as usize);
    Some((required, from.per_group.unwrap_or(1) as usize))
}

/// Whether a requirement can be filled with any course, or outside the program. An external
/// `all` or `one_of` that lists its courses is worth those instead.
pub(super) fn is_open(req: &Requirement) -> bool {
    let external = req.external_requirement == Some(true);
    match req.req_type {
        RequirementType::All => external && req.courses.as_ref().is_none_or(Vec::is_empty),
        RequirementType::OneOf => external && req.options.as_ref().is_none_or(Vec::is_empty),
        RequirementType::Select => {
            let unrestricted = req.from.as_ref().is_some_and(|from| {
                let include = from.include.iter().flatten();
                from.pattern
                    .iter()
                    .chain(include)
                    .any(|p| is_unrestricted(p))
            });
            unrestricted || external
        }
    }
}

/// A course's credits, without the digits an `f32` adds to one like 3.3. A document can say
/// anything, so what is no amount of credits counts as none.
fn credits_of(course: &Course) -> f64 {
    let credits = f64::from(course.actual_credits());
    if credits.is_finite() && credits > 0.0 {
        (credits * 1e4).round() / 1e4
    } else {
        0.0
    }
}

/// `option` with only the courses `is_known` accepts and written one way, so that the same
/// option listed twice is the same: a group's courses in order, and a group of one as that
/// course. `None` when no course is left.
fn plain(option: CourseReference, is_known: impl Fn(&str) -> bool) -> Option<CourseReference> {
    let is_equivalent = option.is_equivalent();
    let mut courses = match option {
        CourseReference::Single(course) => vec![course],
        CourseReference::Bundle(courses) | CourseReference::Equivalent(courses) => courses,
    };
    courses.retain(|course| is_known(course));
    courses.sort_unstable();
    courses.dedup();
    match courses.len() {
        0 => None,
        1 => courses.pop().map(CourseReference::Single),
        _ if is_equivalent => Some(CourseReference::Equivalent(courses)),
        _ => Some(CourseReference::Bundle(courses)),
    }
}
