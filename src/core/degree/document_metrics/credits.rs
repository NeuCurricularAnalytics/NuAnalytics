//! The credits a requirement lays out, by how much choice they leave.

use std::collections::{HashMap, HashSet};
use std::iter::Sum;
use std::ops::Add;

use super::pool::{is_open, Pool, PoolReader};
use crate::core::degree::course_reference::CourseReference;
use crate::core::models::degree::{Requirement, RequirementType};
use crate::core::statistics::median;

/// Credits in four classes, which add up to all of them.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Credits {
    /// Nothing to choose: named courses, and pools with no more options than are taken.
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

    /// Each class to two decimals.
    pub(super) fn rounded(self) -> Self {
        Self {
            fixed: super::rounded(self.fixed),
            either_or: super::rounded(self.either_or),
            pool: super::rounded(self.pool),
            open: super::rounded(self.open),
        }
    }

    /// The same mix, scaled down to `limit` credits when there are more.
    fn at_most(self, limit: f64) -> Self {
        let total = self.total();
        if total <= limit {
            return self;
        }
        let scale = limit / total;
        Self {
            fixed: self.fixed * scale,
            either_or: self.either_or * scale,
            pool: self.pool * scale,
            open: self.open * scale,
        }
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
    /// Cleared of what adding up fractions leaves behind: twenty courses of 3.3 credits come to
    /// 66 and not to 65.99999999999997, which would fall short of a stated 66.
    fn sum<I: Iterator<Item = Self>>(parts: I) -> Self {
        let sum = parts.fold(Self::default(), Add::add);
        let settle = |credits: f64| (credits * 1e6).round() / 1e6;
        Self {
            fixed: settle(sum.fixed),
            either_or: settle(sum.either_or),
            pool: settle(sum.pool),
            open: settle(sum.open),
        }
    }
}

/// One requirement of the degree and the credits it lays out.
pub(super) struct Part<'a> {
    pub id: &'a str,
    pub req: &'a Requirement,
    pub credits: Credits,
}

/// Every requirement's credits, in id order, with the free-elective blocks sized to what the
/// `stated` total still needs.
pub(super) fn laid_out<'a>(
    reader: &PoolReader<'_>,
    requirements: &'a HashMap<String, Requirement>,
    stated: Option<f64>,
    elective_min_options: usize,
) -> Vec<Part<'a>> {
    let mut by_id: Vec<(&String, &Requirement)> = requirements.iter().collect();
    by_id.sort_by_key(|(id, _)| *id);
    let mut parts: Vec<Part> = by_id
        .into_iter()
        .map(|(id, req)| Part {
            id,
            req,
            credits: of_requirement(reader, req, elective_min_options),
        })
        .collect();

    if let Some(stated) = stated {
        let rest: f64 = parts
            .iter()
            .filter(|part| !part.req.is_fill())
            .map(|part| part.credits.total())
            .sum();
        let mut left = (stated - rest).max(0.0);
        for part in parts.iter_mut().filter(|part| part.req.is_fill()) {
            part.credits = part.credits.at_most(left);
            left -= part.credits.total();
        }
    }
    parts
}

/// The credits `req` states: `credits`, or the least of its `credit_range`.
pub(super) fn stated(req: &Requirement) -> Option<f64> {
    crate::core::degree::requirement_resolver::stated_credits(req).map(f64::from)
}

fn of_requirement(reader: &PoolReader<'_>, req: &Requirement, elective_min: usize) -> Credits {
    if is_open(req) {
        return Credits {
            open: stated(req)
                .or_else(|| req.external_credits.map(f64::from))
                .unwrap_or_else(|| reader.unnamed(req.count.unwrap_or(1))),
            ..Credits::default()
        };
    }
    match req.req_type {
        RequirementType::All => of_list(reader, req),
        RequirementType::Select => of_select(reader, req, elective_min),
        RequirementType::OneOf => of_paths(reader, req, elective_min),
    }
}

/// An `all`: its courses are fixed, and a `{A, B}` among them is a choice of one. An entry
/// written twice is taken once.
fn of_list(reader: &PoolReader<'_>, req: &Requirement) -> Credits {
    let mut seen = HashSet::new();
    let mut credits = Credits::default();
    for entry in req.courses.iter().flatten() {
        let Ok(entry) = CourseReference::parse(entry) else {
            continue;
        };
        let worth = reader.entry_credits(&entry);
        let class = if entry.is_equivalent() && entry.courses().len() > 1 {
            &mut credits.either_or
        } else {
            &mut credits.fixed
        };
        if seen.insert(entry) {
            *class += worth;
        }
    }
    credits
}

fn of_select(reader: &PoolReader<'_>, req: &Requirement, elective_min: usize) -> Credits {
    let Pool { options, picks } = reader.pool(req);
    // A handful of courses, far below where a count stops being exact.
    #[allow(clippy::cast_precision_loss)]
    let worth = stated(req).unwrap_or_else(|| picks as f64 * reader.median_credits(&options));
    let mut credits = Credits::default();
    let class = if options.len() <= picks {
        &mut credits.fixed
    } else if options.len() >= elective_min {
        &mut credits.pool
    } else {
        &mut credits.either_or
    };
    *class = worth;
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
    let middle = |class: fn(&Credits) -> f64| {
        let credits: Vec<f64> = paths.iter().map(class).collect();
        median(&credits).unwrap_or_default()
    };
    Credits {
        fixed: 0.0,
        either_or: middle(|c| c.fixed + c.either_or),
        pool: middle(|c| c.pool),
        open: middle(|c| c.open),
    }
}
