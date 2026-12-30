//! What a `select` requirement asks for: how many of which options.
//!
//! This reads the document as written. Plan generation resolves the same pools into the
//! course lists it enumerates (`RequirementResolver`), with limits and orderings that a
//! count of options must not have.

use std::collections::{HashMap, HashSet};

use crate::core::degree::course_pattern::{self, is_unrestricted, ExactNumber};
use crate::core::degree::course_reference::CourseReference;
use crate::core::models::course::Course;
use crate::core::models::degree::{FromClause, Requirement, RequirementType};

/// Credits an unnamed course counts for in a degree that counts credits, and a named one
/// the document does not define.
const USUAL_CREDITS: f64 = 3.0;

/// What a `select` asks for.
pub(super) enum Ask {
    /// Any course at all, or a block satisfied outside the program: there is nothing to
    /// count.
    Open,
    /// `picks` of the options.
    Pool {
        /// The options. A bundle, or a set of alternatives, is one.
        options: Vec<CourseReference>,
        /// How many are taken, at least 1.
        picks: usize,
    },
}

/// Reads requirements against one degree's courses.
pub(super) struct PoolReader<'a> {
    courses: &'a HashMap<String, Course>,
    /// Courses every student takes, which `exclude_used` keeps out of a pool.
    required: HashSet<String>,
    /// Credits of an unnamed course: [`USUAL_CREDITS`], or less where the degree's courses
    /// typically carry less, as they do when it counts courses and not credits.
    unnamed_credits: f64,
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
            .filter_map(|entry| CourseReference::parse(entry).ok())
            .filter(|reference| !reference.is_equivalent())
            .flat_map(|reference| owned(&reference))
            .collect();
        let carrying = courses
            .values()
            .map(|course| f64::from(course.actual_credits()))
            .filter(|&credits| credits > 0.0);
        let typical = median(carrying.collect()).unwrap_or(USUAL_CREDITS);
        Self {
            courses,
            required,
            unnamed_credits: typical.min(USUAL_CREDITS),
        }
    }

    /// Credits of `count` courses the document does not name.
    pub(super) fn unnamed(&self, count: u32) -> f64 {
        f64::from(count) * self.unnamed_credits
    }

    /// Credits of one course.
    pub(super) fn course_credits(&self, key: &str) -> f64 {
        self.courses
            .get(key)
            .map_or(USUAL_CREDITS, |course| f64::from(course.actual_credits()))
    }

    /// Credits of one entry: a bundle's together, the least of a set of alternatives.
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

    /// The median of the options' credits, or an unnamed course's when there are none.
    pub(super) fn median_credits(&self, options: &[CourseReference]) -> f64 {
        median(options.iter().map(|o| self.entry_credits(o)).collect()).unwrap_or(USUAL_CREDITS)
    }

    /// Read a `select`.
    pub(super) fn ask(&self, req: &Requirement) -> Ask {
        if is_open(req) {
            return Ask::Open;
        }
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
        Ask::Pool { options, picks }
    }

    /// The options of a pool: its courses and groups, then the catalog's courses that match
    /// its patterns, less what it excludes. An option the document defines no course of is
    /// left out, since nothing is known about it.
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
            .collect();
        let named: HashSet<String> = listed.iter().flat_map(owned).collect();
        let patterns: Vec<&String> = from
            .pattern
            .iter()
            .chain(from.include.iter().flatten())
            .collect();
        let mut matched: Vec<&String> = self
            .courses
            .keys()
            .filter(|key| !named.contains(*key) && patterns.iter().any(|p| self.is_matched(p, key)))
            .collect();
        matched.sort();

        let excluded = |key: &str| {
            let mut entries = from.exclude.iter().flatten();
            entries.any(|entry| entry == key || self.is_matched(entry, key))
        };
        let mut seen = Vec::new();
        for option in listed
            .into_iter()
            .chain(matched.into_iter().cloned().map(CourseReference::Single))
        {
            let kept = keep(option, |key| {
                self.courses.contains_key(key) && !excluded(key)
            });
            if let Some(option) = kept.filter(|option| !seen.contains(option)) {
                seen.push(option);
            }
        }
        seen
    }

    /// Whether `pattern` names the course `key`.
    fn is_matched(&self, pattern: &str, key: &str) -> bool {
        self.courses
            .get(key)
            .is_some_and(|c| course_pattern::matches_course(pattern, key, c, ExactNumber::Thousand))
    }

    /// Whether every course of an option is one the degree already requires.
    fn is_required(&self, option: &CourseReference) -> bool {
        option
            .courses()
            .iter()
            .all(|key| self.required.contains(*key))
    }

    /// How many options a `select` takes: its count, what its groups ask for when that is
    /// more, or what its credits come to at the median option. A half rounds up, as a plan
    /// must reach the credits.
    fn picks(&self, req: &Requirement, options: &[CourseReference]) -> usize {
        let from_groups = req.from.as_ref().and_then(|from| {
            let groups = from.groups.as_ref()?;
            let required = from
                .groups_required
                .map_or(groups.len(), |required| required as usize);
            Some(required * from.per_group.unwrap_or(1) as usize)
        });
        let count = req.count.map(|count| count as usize);
        if let Some(picks) = count.max(from_groups) {
            return picks.max(1);
        }
        let each = self.median_credits(options);
        let wanted = super::credits::stated(req).unwrap_or(each);
        if each <= 0.0 {
            return 1;
        }
        // Small and not negative: credits of one requirement over credits of one course.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let picks = (wanted / each).round() as usize;
        picks.max(1)
    }
}

/// Whether a `select` can be filled with any course, or outside the program.
fn is_open(req: &Requirement) -> bool {
    let unrestricted = req.from.as_ref().is_some_and(|from| {
        let include = from.include.iter().flatten();
        from.pattern
            .iter()
            .chain(include)
            .any(|p| is_unrestricted(p))
    });
    unrestricted || req.external_requirement == Some(true)
}

fn owned(reference: &CourseReference) -> Vec<String> {
    reference
        .courses()
        .into_iter()
        .map(str::to_string)
        .collect()
}

/// `option` with only the courses `is_kept` accepts, or `None` when that leaves none.
fn keep(option: CourseReference, is_kept: impl Fn(&str) -> bool) -> Option<CourseReference> {
    let left = |courses: Vec<String>| -> Option<Vec<String>> {
        let left: Vec<String> = courses.into_iter().filter(|c| is_kept(c)).collect();
        (!left.is_empty()).then_some(left)
    };
    match option {
        CourseReference::Single(key) => is_kept(&key).then_some(CourseReference::Single(key)),
        CourseReference::Bundle(courses) => left(courses).map(CourseReference::Bundle),
        CourseReference::Equivalent(courses) => left(courses).map(CourseReference::Equivalent),
    }
}

/// The middle value, or the mean of the middle two. `None` for no values.
pub(super) fn median(mut values: Vec<f64>) -> Option<f64> {
    values.sort_by(f64::total_cmp);
    let middle = values.len() / 2;
    let upper = *values.get(middle)?;
    Some(if values.len().is_multiple_of(2) {
        f64::midpoint(values[middle - 1], upper)
    } else {
        upper
    })
}
