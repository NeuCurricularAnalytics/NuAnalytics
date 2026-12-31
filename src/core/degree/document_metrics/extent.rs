//! How much of a degree a document lays out, to check it against what it states.

use super::credits::{self, Credits};
use super::pool::{is_open, PoolReader};
use super::{in_category, rounded, DEFAULT_ELECTIVE_MIN_OPTIONS, MAJOR};
use crate::core::degree::course_reference::{courses_named, CourseReference};
use crate::core::models::course::Course;
use crate::core::models::degree::{Requirement, RequirementType};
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
    /// Ids of the requirements that cannot be filled with the courses they list.
    pub unfillable: Vec<String>,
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
        let unfillable = parts.iter().filter(|part| {
            let is_major = in_category(part.req, &MAJOR);
            !can_be_filled(program, &reader, part.req, is_major)
        });
        Self {
            laid_out_credits: rounded(whole.total()),
            stated_credits,
            is_in_semester_credits: !is_quarter && (2.0..=5.0).contains(&reader.usual_credits()),
            unfillable: unfillable.map(|part| part.id.to_string()).collect(),
        }
    }
}

/// Whether a requirement can be filled with the courses it lists, each as often as it can be
/// taken. One that lists a course the document does not define can, since that is another
/// mistake, and so can one outside the major that lists none, as a general-education pool that
/// says only which subjects count.
fn can_be_filled(
    program: &DegreeProgram,
    reader: &PoolReader<'_>,
    req: &Requirement,
    is_major: bool,
) -> bool {
    if is_open(req) || req.req_type == RequirementType::All {
        return true;
    }
    if req.req_type == RequirementType::OneOf {
        let paths = req.options.iter().flatten();
        let mut nested = paths.flat_map(|path| &path.requirements);
        return nested.all(|nested| can_be_filled(program, reader, nested, is_major));
    }
    let from = req.from.iter();
    let listed: Vec<&String> = from
        .flat_map(|from| {
            let groups = from.groups.iter().flatten();
            let grouped = groups.flat_map(|group| &group.courses);
            from.courses.iter().flatten().chain(grouped)
        })
        .collect();
    let is_defined = |course: &String| program.courses.contains_key(course);
    if !listed
        .iter()
        .all(|entry| courses_named(entry).iter().all(is_defined))
    {
        return true;
    }
    let pool = reader.pool(req, f64::INFINITY);
    if pool.options.is_empty() && listed.is_empty() {
        return !is_major;
    }
    if let Some(groups) = reader.groups(req, &pool) {
        if !groups.can_be_filled(groups.required.saturating_mul(groups.per_group)) {
            return false;
        }
    }
    let most = |of: &dyn Fn(&Course) -> f64, option: &CourseReference| {
        let courses = option.courses().into_iter();
        let each = courses.filter_map(|key| program.courses.get(key)).map(of);
        if option.is_equivalent() {
            each.fold(0.0, f64::max)
        } else {
            each.sum()
        }
    };
    if let Some(count) = req.count {
        // A bundle is one option, however many courses it has.
        let times = |option: &CourseReference| {
            let courses = option.courses().into_iter();
            let each = courses
                .filter_map(|key| program.courses.get(key))
                .map(times);
            each.fold(1.0, f64::max)
        };
        return f64::from(count) <= pool.options.iter().map(times).sum::<f64>();
    }
    credits::stated(req).is_none_or(|credits| {
        let options = pool
            .options
            .iter()
            .map(|option| most(&most_credits, option));
        // A course without credits says nothing of what it is worth.
        let options: Vec<f64> = options.collect();
        options.contains(&0.0) || credits <= options.iter().sum::<f64>() + 0.01
    })
}

/// How many times a course can be taken.
fn times(course: &Course) -> f64 {
    let credits = f64::from(course.actual_credits());
    match (course.repeatable, course.max_repeat_credits) {
        (Some(true), Some(most)) if credits > 0.0 => (f64::from(most) / credits).floor().max(1.0),
        (Some(true), _) => f64::INFINITY,
        _ => 1.0,
    }
}

/// The most credits a course can give, taken as often as it can be.
fn most_credits(course: &Course) -> f64 {
    let range = course.credit_range.as_ref();
    let once = f64::from(course.actual_credits());
    let once = range.map_or(once, |range| once.max(f64::from(range.max)));
    match (course.repeatable, course.max_repeat_credits) {
        (Some(true), Some(most)) => once.max(f64::from(most)),
        (Some(true), None) => f64::INFINITY,
        _ => once,
    }
}
