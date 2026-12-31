//! The credits a requirement lays out, by how much choice they leave.

use std::collections::{HashMap, HashSet};
use std::iter::Sum;
use std::ops::Add;

use super::pool::{is_open, Pool, PoolReader};
use crate::core::degree::course_reference::CourseReference;
use crate::core::models::degree::{Requirement, RequirementType};
use crate::core::models::DegreeProgram;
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
        settled(self.fixed + self.either_or + self.pool + self.open)
    }

    /// Credits a student fills from a real pool or an open slot.
    pub(super) fn elective(self) -> f64 {
        settled(self.pool + self.open)
    }

    /// Credits with little or nothing to choose.
    pub(super) fn required(self) -> f64 {
        settled(self.fixed + self.either_or)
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
}

/// A sum cleared of what adding up fractions leaves behind: twenty courses of 3.3 credits come
/// to 66 and not to 65.99999999999997, which would fall short of a stated 66.
fn settled(credits: f64) -> f64 {
    (credits * 1e6).round() / 1e6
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

/// One requirement of the degree and the credits it lays out.
pub(super) struct Part<'a> {
    pub id: &'a str,
    pub req: &'a Requirement,
    /// The most credits it may have: for a free-elective block, those still needed.
    pub limit: f64,
    pub credits: Credits,
}

/// Every requirement's credits. The free-elective blocks come last, in id order, each sized to
/// what the `stated` total still needs.
pub(super) fn laid_out<'a>(
    reader: &PoolReader<'_>,
    requirements: &'a HashMap<String, Requirement>,
    stated: Option<f64>,
    elective_min_options: usize,
) -> Vec<Part<'a>> {
    let mut by_id: Vec<(&String, &Requirement)> = requirements.iter().collect();
    by_id.sort_by_key(|(id, _)| *id);
    let part = |id, req, limit| Part {
        id,
        req,
        limit,
        credits: of_requirement(reader, req, elective_min_options, limit),
    };
    let (fills, others): (Vec<_>, Vec<_>) = by_id.into_iter().partition(|(_, req)| req.is_fill());
    let mut parts: Vec<Part> = others
        .into_iter()
        .map(|(id, req)| part(id, req, f64::INFINITY))
        .collect();

    let rest: Credits = parts.iter().map(|part| part.credits).sum();
    let mut left = stated.map_or(f64::INFINITY, |stated| stated - rest.total());
    for (id, req) in fills {
        left = left.max(0.0);
        let fill = part(id, req, left);
        left -= fill.credits.total();
        parts.push(fill);
    }
    parts
}

/// The credits one requirement of a degree lays out, by how much choice they leave.
#[derive(Debug, Clone, PartialEq)]
pub struct RequirementCredits {
    /// The requirement's id.
    pub requirement: String,
    /// Whether it is of the major: its category is `major` or `supporting`.
    pub is_major: bool,
    /// Whether any course can fill it, outside general education and the major.
    pub is_free_elective: bool,
    /// Whether it is a list to choose from that has no more options than are to be taken, so
    /// that nothing is left to choose. Often the document leaves options out.
    pub is_used_up: bool,
    /// Nothing to choose.
    pub fixed: f64,
    /// A choice from a few alternatives.
    pub either_or: f64,
    /// A choice from a pool.
    pub pool: f64,
    /// Any course.
    pub open: f64,
    /// What it states, for free electives of which the degree's total needs less.
    pub reduced_from: Option<f64>,
}

impl RequirementCredits {
    /// The four classes added up.
    #[must_use]
    pub fn total(&self) -> f64 {
        super::rounded(self.fixed + self.either_or + self.pool + self.open)
    }

    /// The credits of every requirement of `program`, by id. They add up to the classes of
    /// [`super::DocumentMetrics`] with the same `elective_min_options`.
    #[must_use]
    pub fn of(program: &DegreeProgram, elective_min_options: usize) -> Vec<Self> {
        let reader = PoolReader::new(&program.courses, &program.requirements);
        let total = program.degree.total_credits.map(f64::from);
        let parts = laid_out(&reader, &program.requirements, total, elective_min_options);
        let mut credits: Vec<Self> = parts
            .iter()
            .map(|part| {
                let whole = of_requirement(&reader, part.req, elective_min_options, f64::INFINITY);
                let is_reduced = whole.total() > part.credits.total();
                let shown = part.credits.rounded();
                Self {
                    requirement: part.id.to_string(),
                    is_major: super::in_category(part.req, &super::MAJOR),
                    is_free_elective: super::is_free_elective(part.req),
                    is_used_up: part.req.req_type == RequirementType::Select && shown.fixed > 0.0,
                    fixed: shown.fixed,
                    either_or: shown.either_or,
                    pool: shown.pool,
                    open: shown.open,
                    reduced_from: is_reduced.then(|| super::rounded(whole.total())),
                }
            })
            .collect();
        credits.sort_by(|a, b| a.requirement.cmp(&b.requirement));
        credits
    }
}

/// [`Requirement::stated_credits`], to add to the credits of courses.
pub(super) fn stated(req: &Requirement) -> Option<f64> {
    req.stated_credits().map(f64::from)
}

/// A requirement's credits, at most `limit` of them.
fn of_requirement(
    reader: &PoolReader<'_>,
    req: &Requirement,
    elective_min: usize,
    limit: f64,
) -> Credits {
    let credits = if is_open(req) {
        Credits {
            open: stated(req)
                .or_else(|| req.external_credits.map(f64::from))
                .unwrap_or_else(|| reader.unnamed(req.count.unwrap_or(1))),
            ..Credits::default()
        }
    } else {
        match req.req_type {
            RequirementType::All => of_list(reader, req),
            RequirementType::Select => of_select(reader, req, elective_min, limit),
            RequirementType::OneOf => of_paths(reader, req, elective_min),
        }
    };
    credits.at_most(limit)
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

/// A `select`, classed by the options left to choose from at the size it has: a block of 40
/// credits from ten courses takes them all, and the 6 credits of it a degree needs do not.
fn of_select(
    reader: &PoolReader<'_>,
    req: &Requirement,
    elective_min: usize,
    limit: f64,
) -> Credits {
    let Pool {
        options,
        picks,
        credits: worth,
    } = reader.pool(req, limit);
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
                .map(|r| of_requirement(reader, r, elective_min, f64::INFINITY))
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
