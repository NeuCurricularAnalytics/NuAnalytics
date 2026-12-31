//! How much of a degree a document lays out, to check it against what it states.

use super::choice;
use super::credits::{self, Credits};
use super::pool::PoolReader;
use super::{rounded, DEFAULT_ELECTIVE_MIN_OPTIONS};
use crate::core::models::DegreeProgram;

/// What a document lays out and what it states.
#[derive(Debug, Clone, PartialEq)]
pub struct Extent {
    /// Credits of all the requirements together, with free electives sized to the total.
    pub laid_out_credits: f64,
    /// The degree's own `total_credits`.
    pub stated_credits: Option<u32>,
    /// Whether they are semester credits, of which the usual course has 2 to 5. A quarter
    /// credit is smaller, and some schools count courses, or units of 9 or 12 a course.
    pub is_in_semester_credits: bool,
    /// Ids of the requirements with a pool that has fewer options than are to be taken.
    pub short_pools: Vec<String>,
}

impl Extent {
    /// Read `program`'s requirements.
    #[must_use]
    pub fn of(program: &DegreeProgram) -> Self {
        let stated_credits = program.degree.total_credits;
        let reader = PoolReader::new(&program.courses, &program.requirements);
        let parts = credits::laid_out(
            &reader,
            &program.requirements,
            stated_credits.map(f64::from),
            DEFAULT_ELECTIVE_MIN_OPTIONS,
        );
        let whole: Credits = parts.iter().map(|part| part.credits).sum();
        let is_quarter = program.degree.system_type.eq_ignore_ascii_case("quarter");
        let is_short =
            |part: &&credits::Part| choice::of_requirement(&reader, part.req, part.limit).is_short;
        Self {
            laid_out_credits: rounded(whole.total()),
            stated_credits,
            is_in_semester_credits: !is_quarter && (2.0..=5.0).contains(&reader.usual_credits()),
            short_pools: parts
                .iter()
                .filter(is_short)
                .map(|part| part.id.to_string())
                .collect(),
        }
    }
}
