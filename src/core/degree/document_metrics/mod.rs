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

//!
//! ## Nominal choice
//!
//! The number of ways to fill the requirements of the major, kept as a base-2 logarithm:
//!
//! | Requirement | Ways |
//! |---|---|
//! | `all` | the number of courses in each `{A, B}`, multiplied |
//! | `select` | the sets of `picks` options |
//! | `select` with groups | the sets of `picks` options with `per_group` from each of `groups_required` groups |
//! | `one_of` | its options' ways, added up |
//! | open slot | 1, since it cannot be counted |

mod choice;
mod credits;
mod effective;
mod effects;
mod extent;
mod filling;
mod lists;
mod needs;
mod pool;
mod prerequisites;
mod reach;
mod requisites;
mod usable;
mod wording;

use serde::Serialize;

use crate::core::models::degree::Requirement;
use crate::core::models::DegreeProgram;
use choice::Ways;
pub use choice::{ways_in_words, RequirementChoice};
pub use credits::RequirementCredits;
use credits::{Credits, Part};
pub use effective::ChoiceMethod;
use effective::EffectiveChoice;
pub use extent::Extent;
use pool::{is_open, PoolReader};
pub(super) use prerequisites::names_a_course;
pub use prerequisites::RecordedPrerequisites;
pub use usable::{Because, LimitedOption, SetAside, UsableOptions, Works};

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
    /// The part of the degree any course can fill, outside general education and the major:
    /// `free_elective_credits` over the same total as `elective_share`. `None` with them.
    pub free_elective_share: Option<f64>,
    /// Credits of the degree's own open slots in the `elective` category, so without general
    /// education or the major. One inside a `one_of` is not counted, as only some students
    /// have it. `None` when the degree has no such slot and does not say it is complete, its
    /// requirements falling short of the stated total or no total being stated.
    pub free_elective_credits: Option<f64>,
    /// Ids of the free-elective slots that do not say whether they are there only to reach the
    /// total (`fills_to_total`). Their credits are taken as stated, which may be too many.
    pub undecided_elective_blocks: Vec<String>,
    /// The whole degree in five parts. `None` with `elective_share`.
    pub credit_composition: Option<CreditComposition>,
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
    /// The number of ways to fill the requirements of the major, 1 when they leave nothing to
    /// choose. An estimate: they are counted as if none depended on another, so a course in two
    /// pools counts in both. `None` when no requirement is tagged for the major, or the number
    /// is too large to write.
    pub nominal_choice_ways: Option<f64>,
    /// The base-2 logarithm of that, which compares better: each bit doubles the ways.
    pub nominal_choice_bits: Option<f64>,
    /// Credits of the major any course can fill. Their choice cannot be counted, so it is not
    /// in `nominal_choice_ways`.
    pub major_open_credits: f64,
    /// Ids of the major's requirements with a pool of fewer options than it asks for. Such a
    /// pool counts as one way. The document leaves options out, or one course is to be taken
    /// more than once.
    pub short_pools: Vec<String>,
    /// The number of ways to fill the major in which every course has its requisites, so that
    /// no course has to be added. Where there is none, the ways that need the fewest courses
    /// more. `None` when it could not be found.
    pub effective_choice_ways: Option<f64>,
    /// The base-2 logarithm of that.
    pub effective_choice_bits: Option<f64>,
    /// Whether they were counted or estimated.
    pub effective_choice_method: Option<ChoiceMethod>,
    /// The 95% margin of an estimate, in bits. `None` for an exact count.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effective_choice_error_bits: Option<f64>,
    /// The part of the ways that can be used: `effective_choice_ways` over
    /// `nominal_choice_ways`, at most 1.
    pub usable_choice_share: Option<f64>,
    /// The fewest courses a student has to add to the degree's, whatever they choose, for every
    /// course to have its requisites. The ways counted are those that need no more. `None`
    /// when it could not be found.
    pub courses_to_add: Option<usize>,
    /// The needs of courses every student takes that those are for.
    pub needs_set_aside: Vec<SetAside>,
    /// Ids of the major's requirements that those are for: no way to fill one of them does
    /// without a course more.
    pub incomplete_requirements: Vec<String>,
    /// Whether something is missing from `needs_set_aside`, `incomplete_requirements` or
    /// `usable_options`, as it would take too much work or text.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub effective_choice_cut: bool,
    /// The part of the degree's courses that have a prerequisite recorded. It says how
    /// complete the document is: where few have one, complexity is close to a count of
    /// courses. `None` when the document defines no courses.
    pub prerequisite_share: Option<f64>,
    /// The courses with a prerequisite recorded.
    pub courses_with_prerequisites: usize,
    /// The courses the document defines.
    pub courses_defined: usize,
    /// The choice of each requirement, for a look at one degree. `None` in
    /// [`Self::figures_of`].
    #[serde(flatten)]
    pub by_requirement: Option<ChoiceByRequirement>,
}

/// Where the choice of a major is, requirement by requirement.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct ChoiceByRequirement {
    /// The requirements of the major that leave a choice, the widest first. Their bits add up
    /// to `nominal_choice_bits`.
    pub nominal_choice_by_requirement: Vec<RequirementChoice>,
    /// For each of them, which options can be used.
    pub usable_options: Vec<UsableOptions>,
}

/// A degree's credits in five parts, each a share of the same total as
/// [`DocumentMetrics::elective_share`], so that together they are 1.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CreditComposition {
    /// Fixed and either/or credits of the major: requirements tagged `major` or `supporting`.
    pub major_required: f64,
    /// The major's credits chosen from a pool or an open slot.
    pub major_elective: f64,
    /// The same outside the major: general education and free electives.
    pub other_elective: f64,
    /// Fixed and either/or credits of every other requirement, untagged ones included.
    pub other_required: f64,
    /// Credits the degree states and its requirements do not lay out. A large part means the
    /// document leaves something out. A small one can come from counting a choice at its
    /// smallest or its median. Always 0 when no total is stated.
    pub not_modeled: f64,
}

impl CreditComposition {
    fn new(major: Credits, other: Credits, degree: f64) -> Option<Self> {
        let laid_out = (major + other).total();
        Some(Self {
            major_required: share(major.required(), degree)?,
            major_elective: share(major.elective(), degree)?,
            other_elective: share(other.elective(), degree)?,
            other_required: share(other.required(), degree)?,
            not_modeled: share(degree - laid_out, degree)?,
        })
    }
}

impl DocumentMetrics {
    /// Read `program`'s requirements. A choice from fewer than `elective_min_options` options
    /// is not elective; [`DEFAULT_ELECTIVE_MIN_OPTIONS`] is the usual value.
    #[must_use]
    pub fn of(program: &DegreeProgram, elective_min_options: usize) -> Self {
        Self::read(program, elective_min_options, true)
    }

    /// [`Self::of`] without what is said of each requirement, which is long, to compare
    /// degrees by.
    #[must_use]
    pub fn figures_of(program: &DegreeProgram, elective_min_options: usize) -> Self {
        Self::read(program, elective_min_options, false)
    }

    fn read(program: &DegreeProgram, elective_min_options: usize, by_requirement: bool) -> Self {
        let stated_credits = program.degree.total_credits;
        let reader = PoolReader::new(&program.courses, &program.requirements);
        let parts = credits::laid_out(
            &reader,
            &program.requirements,
            stated_credits.map(f64::from),
            elective_min_options,
        );
        let (of_major, others): (Vec<&Part>, Vec<&Part>) =
            parts.iter().partition(|part| in_category(part.req, &MAJOR));
        let sum = |parts: &[&Part]| parts.iter().map(|part| part.credits).sum::<Credits>();
        let (major, other) = (sum(&of_major), sum(&others));
        let whole = major + other;
        let free: Vec<&Part> = parts
            .iter()
            .filter(|part| is_free_elective(part.req))
            .collect();
        let degree = degree_credits(stated_credits, whole.total());
        // The classes as given, so that they add up to the total as given.
        let (shown, shown_major) = (whole.rounded(), major.rounded());
        let is_complete =
            stated_credits.is_some_and(|stated| f64::from(stated) <= rounded(whole.total()));
        let free_electives = (!free.is_empty() || is_complete)
            // Folded from 0, as the sum of no numbers is -0.
            .then(|| free.iter().fold(0.0, |sum, part| sum + part.credits.open));
        let choices: Vec<(&Part, Ways)> = of_major
            .iter()
            .map(|part| (*part, choice::of_requirement(&reader, part.req, part.limit)))
            .collect();
        let bits = choices.iter().fold(0.0, |sum, (_, ways)| sum + ways.bits);
        let bits = Some(bits).filter(|bits| !choices.is_empty() && bits.is_finite());
        let recorded = RecordedPrerequisites::of(&program.courses);
        // Where the ways are too many to count, so are those that can be used.
        let unknown = || EffectiveChoice {
            is_cut: !choices.is_empty(),
            ..EffectiveChoice::default()
        };
        let effective = bits.map_or_else(unknown, |bits| {
            effective::of(program, &reader, &of_major, &others, bits, by_requirement)
        });
        let effective_bits = effective.bits.map(|(bits, _)| bits);
        Self {
            elective_share: share(whole.elective(), degree),
            major_elective_share: share(major.elective(), major.total()),
            major_elective_credits: rounded(shown_major.elective()),
            major_credits: rounded(shown_major.total()),
            free_elective_share: free_electives.and_then(|credits| share(credits, degree)),
            free_elective_credits: free_electives.map(rounded),
            undecided_elective_blocks: free
                .iter()
                .filter(|part| part.req.fills_to_total.is_none())
                .map(|part| part.id.to_string())
                .collect(),
            credit_composition: CreditComposition::new(major, other, degree),
            fixed_credits: shown.fixed,
            either_or_credits: shown.either_or,
            pool_credits: shown.pool,
            open_credits: shown.open,
            laid_out_credits: rounded(shown.total()),
            stated_credits,
            elective_min_options,
            nominal_choice_ways: bits.and_then(choice::count_of),
            nominal_choice_bits: bits,
            major_open_credits: shown_major.open,
            short_pools: choices
                .iter()
                .filter(|(_, ways)| ways.is_short)
                .map(|(part, _)| part.id.to_string())
                .collect(),
            effective_choice_ways: effective_bits.and_then(choice::count_of),
            effective_choice_bits: effective_bits,
            effective_choice_method: effective.bits.map(|(_, method)| method),
            effective_choice_error_bits: effective.error_bits,
            usable_choice_share: effective_bits
                .zip(bits)
                .map(|(effective, nominal)| (effective - nominal).exp2().min(1.0)),
            courses_to_add: effective.courses_to_add,
            needs_set_aside: effective.set_aside,
            incomplete_requirements: effective.incomplete,
            effective_choice_cut: effective.is_cut,
            prerequisite_share: recorded.share(),
            courses_with_prerequisites: recorded.with,
            courses_defined: recorded.defined,
            by_requirement: by_requirement.then(|| ChoiceByRequirement {
                nominal_choice_by_requirement: choice::by_requirement(&choices),
                usable_options: effective.options,
            }),
        }
    }

    /// The credits `elective_share` is of: the stated total, or what the requirements lay out
    /// when that is more.
    #[must_use]
    pub fn degree_credits(&self) -> f64 {
        degree_credits(self.stated_credits, self.laid_out_credits)
    }
}

/// The categories of the major, with the courses that support it.
const MAJOR: [&str; 2] = ["major", "supporting"];

/// Whether a requirement is in one of `categories`. What is nested in a requirement belongs
/// where it does.
fn in_category(req: &Requirement, categories: &[&str]) -> bool {
    req.category.as_deref().is_some_and(|own| {
        categories
            .iter()
            .any(|category| own.eq_ignore_ascii_case(category))
    })
}

/// Whether any course can fill a requirement, outside general education and the major.
fn is_free_elective(req: &Requirement) -> bool {
    in_category(req, &["elective"]) && is_open(req)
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

#[cfg(test)]
mod effective_tests;
