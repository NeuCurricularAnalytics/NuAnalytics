//! What a `select` requirement asks for: how many of which options.
//!
//! This reads the document as written. Plan generation resolves the same pools into the
//! course lists it enumerates (`RequirementResolver`), with limits and orderings that a
//! count of options must not have.

use std::collections::{HashMap, HashSet};

use crate::core::degree::course_pattern::{
    is_unrestricted, ExactNumber, StatedCourse, StatedPattern,
};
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
    /// How many are taken, at least 1.
    pub picks: usize,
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
        let counts_courses = median(&carrying).is_some_and(|usual| usual <= 1.0);
        let mut stated: Vec<(&str, StatedCourse)> = courses
            .iter()
            .map(|(key, course)| (key.as_str(), StatedCourse::new(key, course)))
            .collect();
        stated.sort_unstable_by_key(|(key, _)| *key);
        Self {
            courses,
            required,
            stated,
            unknown_credits: if counts_courses { 1.0 } else { USUAL_CREDITS },
        }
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

    /// Read a `select` that is not [`is_open`].
    pub(super) fn pool(&self, req: &Requirement) -> Pool {
        let exclude_used = req
            .constraints
            .as_ref()
            .and_then(|constraints| constraints.exclude_used)
            .unwrap_or(false);
        let options: Vec<CourseReference> = req
            .from
            .iter()
            .flat_map(|from| self.options(from))
            .filter(|option| !(exclude_used && self.is_required(option)))
            .collect();
        let picks = self.picks(req, &options);
        Pool { options, picks }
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
        let listed: Vec<CourseReference> = from
            .courses
            .iter()
            .flatten()
            .chain(groups)
            .filter_map(|entry| CourseReference::parse(entry).ok())
            .filter_map(|option| plain(option, |key| self.courses.contains_key(key)))
            .collect();

        let excluded: Vec<&String> = from.exclude.iter().flatten().collect();
        let excluded_keys: HashSet<&str> = excluded.iter().map(|entry| entry.as_str()).collect();
        // In `exclude`, `CS:399` is that one course.
        let excluded = patterns(excluded, ExactNumber::Course);
        let included = from.pattern.iter().chain(from.include.iter().flatten());
        let included = patterns(included, ExactNumber::Thousand);
        let named: HashSet<&str> = listed.iter().flat_map(CourseReference::courses).collect();
        let matched: Vec<CourseReference> = self
            .stated
            .iter()
            .filter(|(key, course)| {
                !named.contains(key)
                    && !excluded_keys.contains(key)
                    && included.iter().any(|pattern| pattern.matches(course))
                    && !excluded.iter().any(|pattern| pattern.matches(course))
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

    /// Whether every course of an option is one the degree already requires.
    fn is_required(&self, option: &CourseReference) -> bool {
        option
            .courses()
            .iter()
            .all(|key| self.required.contains(*key))
    }

    /// How many options a `select` takes: its count, else what its credits come to at the
    /// median option, a half rounding up because a plan must reach them. Never fewer than its
    /// groups ask for.
    fn picks(&self, req: &Requirement, options: &[CourseReference]) -> usize {
        let from_groups = req.from.as_ref().and_then(|from| {
            let groups = from.groups.as_ref()?;
            let required = from
                .groups_required
                .map_or(groups.len(), |required| required as usize);
            Some(required.saturating_mul(from.per_group.unwrap_or(1) as usize))
        });
        let each = self.median_credits(options);
        // Small and not negative: credits of one requirement over credits of one course.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let from_credits = super::credits::stated(req)
            .filter(|_| each > 0.0)
            .map(|credits| (credits / each).round() as usize);
        let own = req.count.map(|count| count as usize).or(from_credits);
        own.max(from_groups).unwrap_or(1).max(1)
    }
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

/// `texts` that are patterns, each read once.
fn patterns<'a>(
    texts: impl IntoIterator<Item = &'a String>,
    exact: ExactNumber,
) -> Vec<StatedPattern<'a>> {
    texts
        .into_iter()
        .filter_map(|text| StatedPattern::new(text, exact))
        .collect()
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
