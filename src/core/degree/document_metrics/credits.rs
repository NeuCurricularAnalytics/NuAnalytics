//! The credits a requirement lays out, by how much choice they leave.

use std::collections::HashMap;
use std::iter::Sum;
use std::ops::Add;

use super::pool::{median, Ask, PoolReader};
use crate::core::degree::course_reference::CourseReference;
use crate::core::models::course::Course;
use crate::core::models::degree::{Requirement, RequirementType};

/// Credits in four classes, which add up to all of them.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Credits {
    /// Courses every student takes.
    pub fixed: f64,
    /// A choice from a few alternatives.
    pub either_or: f64,
    /// A choice from a pool with at least the threshold's number of options.
    pub pool: f64,
    /// Any course at all, or a block satisfied outside the program.
    pub open: f64,
}

impl Credits {
    pub(super) fn total(self) -> f64 {
        self.fixed + self.either_or + self.pool + self.open
    }

    /// Credits a student fills from a real pool or an open slot.
    pub(super) fn elective(self) -> f64 {
        self.pool + self.open
    }
}

impl Add for Credits {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            fixed: self.fixed + other.fixed,
            either_or: self.either_or + other.either_or,
            pool: self.pool + other.pool,
            open: self.open + other.open,
        }
    }
}

impl Sum for Credits {
    fn sum<I: Iterator<Item = Self>>(parts: I) -> Self {
        parts.fold(Self::default(), Add::add)
    }
}

/// The credits each requirement lays out, in id order, with the free-elective blocks sized
/// to what `stated` total they are there to reach.
pub(super) fn laid_out<'a>(
    requirements: &'a HashMap<String, Requirement>,
    courses: &HashMap<String, Course>,
    stated: Option<f64>,
    elective_min_options: usize,
) -> Vec<(&'a Requirement, Credits)> {
    let reader = PoolReader::new(courses, requirements);
    let mut ids: Vec<&String> = requirements.keys().collect();
    ids.sort();
    let mut parts: Vec<(&Requirement, Credits)> = ids
        .into_iter()
        .map(|id| {
            let req = &requirements[id];
            (req, of_requirement(&reader, req, elective_min_options))
        })
        .collect();

    if let Some(stated) = stated {
        let rest: f64 = parts
            .iter()
            .filter(|(req, _)| !fills_to_total(req))
            .map(|(_, credits)| credits.total())
            .sum();
        let mut left = (stated - rest).max(0.0);
        for (_, credits) in parts.iter_mut().filter(|(req, _)| fills_to_total(req)) {
            credits.open = credits.open.min(left);
            left -= credits.open;
        }
    }
    parts
}

/// Whether a block is there only to bring the degree to its total. The document says so:
/// `degree convert` decides it, and nothing here reads the block's name.
fn fills_to_total(req: &Requirement) -> bool {
    req.fills_to_total == Some(true)
}

/// The credits `req` states: `credits`, or the least of its `credit_range`.
pub(super) fn stated(req: &Requirement) -> Option<f64> {
    crate::core::degree::requirement_resolver::stated_credits(req).map(f64::from)
}

fn of_requirement(reader: &PoolReader<'_>, req: &Requirement, elective_min: usize) -> Credits {
    match req.req_type {
        RequirementType::All => of_list(reader, req),
        RequirementType::Select => of_select(reader, req, elective_min),
        RequirementType::OneOf => of_paths(reader, req, elective_min),
    }
}

/// An `all`: its courses are fixed, and a `{A, B}` among them is a choice of one.
fn of_list(reader: &PoolReader<'_>, req: &Requirement) -> Credits {
    let entries = req.courses.iter().flatten();
    entries
        .filter_map(|entry| CourseReference::parse(entry).ok())
        .map(|entry| {
            let credits = reader.entry_credits(&entry);
            if entry.is_equivalent() && entry.courses().len() > 1 {
                Credits {
                    either_or: credits,
                    ..Credits::default()
                }
            } else {
                Credits {
                    fixed: credits,
                    ..Credits::default()
                }
            }
        })
        .sum()
}

fn of_select(reader: &PoolReader<'_>, req: &Requirement, elective_min: usize) -> Credits {
    let mut credits = Credits::default();
    match reader.ask(req) {
        Ask::Open => {
            credits.open = stated(req)
                .or_else(|| req.external_credits.map(f64::from))
                .unwrap_or_else(|| reader.unnamed(req.count.unwrap_or(1)));
        }
        Ask::Pool { options, picks } => {
            // A handful of courses, far below where a count stops being exact.
            #[allow(clippy::cast_precision_loss)]
            let worth =
                stated(req).unwrap_or_else(|| picks as f64 * reader.median_credits(&options));
            let class = if options.len() <= picks {
                &mut credits.fixed
            } else if options.len() >= elective_min {
                &mut credits.pool
            } else {
                &mut credits.either_or
            };
            *class = worth;
        }
    }
    credits
}

/// A `one_of`: the median of its options, for each class of credit on its own. What an option
/// fixes is still one of several ways, so it counts as either/or.
fn of_paths(reader: &PoolReader<'_>, req: &Requirement, elective_min: usize) -> Credits {
    let paths: Vec<Credits> = req
        .options
        .iter()
        .flatten()
        .map(|option| {
            let nested = option.requirements.iter();
            nested
                .map(|r| of_requirement(reader, r, elective_min))
                .sum()
        })
        .collect();
    let middle =
        |class: fn(&Credits) -> f64| median(paths.iter().map(class).collect()).unwrap_or_default();
    Credits {
        fixed: 0.0,
        either_or: middle(|c| c.fixed + c.either_or),
        pool: middle(|c| c.pool),
        open: middle(|c| c.open),
    }
}
