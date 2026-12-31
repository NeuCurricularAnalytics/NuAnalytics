//! Metrics read from a degree document alone, without enumerating its plans.
//!
//! They describe what the degree asks for and leaves open, so they do not depend on
//! sampling or `max_plans`, and a stored program gives the same values as its file.
//!
//! ## Credits
//!
//! Every credit the requirements lay out falls into one of four classes: fixed, either/or
//! (a choice from a few alternatives), pool (a choice from many) and open (any course).
//! A requirement is worth:
//!
//! | Requirement | Credits |
//! |---|---|
//! | `all` | its courses' |
//! | `select` | those it states, else its picks at the median of its options |
//! | open slot, `*:*` or external | those it states, else 3 a course, or 1 where the degree counts courses, not credits |
//! | `one_of` | the median over its options, for each class on its own |
//! | free electives, `fills_to_total` | what is needed to reach the stated total, at most those it states |

mod credits;
mod pool;

use serde::Serialize;

use crate::core::models::degree::Requirement;
use crate::core::models::DegreeProgram;
use credits::Credits;
use pool::PoolReader;

/// How many options a pool needs for its credits to count as elective. A choice from fewer
/// is an either/or, which rarely lets a student shape the degree.
pub const DEFAULT_ELECTIVE_MIN_OPTIONS: usize = 5;

/// What a degree document asks for and leaves open.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DocumentMetrics {
    /// The part of the degree's credits a student fills by choosing from a pool or an open
    /// slot: `pool_credits` and `open_credits` over the larger of `stated_credits` and
    /// `laid_out_credits`. `None` when both are 0.
    pub elective_share: Option<f64>,
    /// The same share within the major: `major_elective_credits` over `major_credits`. `None`
    /// when the major has no credits, as when no requirement is tagged for it.
    pub major_elective_share: Option<f64>,
    /// Credits of the major chosen from a pool or an open slot.
    pub major_elective_credits: f64,
    /// Credits of the requirements whose category is `major` or `supporting`.
    pub major_credits: f64,
    /// Credits with nothing to choose: named courses, and lists with no more options than are
    /// taken.
    pub fixed_credits: f64,
    /// Credits of a small choice: a `select` from fewer than `elective_min_options` options, a
    /// `{A, B}` in a list however many it names, and the courses each option of a `one_of`
    /// fixes.
    pub either_or_credits: f64,
    /// Credits chosen from pools of at least `elective_min_options` options.
    pub pool_credits: f64,
    /// Credits any course can fill, general education and free electives included.
    pub open_credits: f64,
    /// Credits of all the requirements together: the four classes added up, with free electives
    /// sized to the stated total.
    pub laid_out_credits: f64,
    /// The degree's own `total_credits`.
    pub stated_credits: Option<u32>,
    /// The number of options at which a choice counted as a pool.
    pub elective_min_options: usize,
}

impl DocumentMetrics {
    /// Read `program`'s requirements. A choice from fewer than `elective_min_options` options
    /// is not elective; [`DEFAULT_ELECTIVE_MIN_OPTIONS`] is the usual value.
    #[must_use]
    pub fn of(program: &DegreeProgram, elective_min_options: usize) -> Self {
        let stated_credits = program.degree.total_credits;
        let reader = PoolReader::new(&program.courses, &program.requirements);
        let parts = credits::laid_out(
            &reader,
            &program.requirements,
            stated_credits.map(f64::from),
            elective_min_options,
        );
        let whole: Credits = parts.iter().map(|part| part.credits).sum();
        let major: Credits = parts
            .iter()
            .filter(|part| is_major(part.req))
            .map(|part| part.credits)
            .sum();
        let degree = degree_credits(stated_credits, whole.total());
        // The classes as given, so that they add up to the total as given.
        let (shown, shown_major) = (whole.rounded(), major.rounded());
        Self {
            elective_share: share(whole.elective(), degree),
            major_elective_share: share(major.elective(), major.total()),
            major_elective_credits: rounded(shown_major.elective()),
            major_credits: rounded(shown_major.total()),
            fixed_credits: shown.fixed,
            either_or_credits: shown.either_or,
            pool_credits: shown.pool,
            open_credits: shown.open,
            laid_out_credits: rounded(shown.total()),
            stated_credits,
            elective_min_options,
        }
    }

    /// The credits `elective_share` is of: the stated total, or what the requirements lay out
    /// when that is more.
    #[must_use]
    pub fn degree_credits(&self) -> f64 {
        degree_credits(self.stated_credits, self.laid_out_credits)
    }
}

/// Whether a requirement belongs to the major, with the courses that support it. What is nested
/// in a requirement belongs where it does.
fn is_major(req: &Requirement) -> bool {
    req.category.as_deref().is_some_and(|category| {
        ["major", "supporting"]
            .iter()
            .any(|major| category.eq_ignore_ascii_case(major))
    })
}

fn degree_credits(stated: Option<u32>, laid_out: f64) -> f64 {
    laid_out.max(stated.map_or(0.0, f64::from))
}

/// Credits to two decimals, which clears what adding up fractions leaves behind.
fn rounded(credits: f64) -> f64 {
    (credits * 100.0).round() / 100.0
}

/// `part` of `whole`, or `None` when there is no whole.
fn share(part: f64, whole: f64) -> Option<f64> {
    (whole > 0.0).then(|| part / whole)
}

#[cfg(test)]
mod tests;
