//! How many ways the requirements of a major can be filled.
//!
//! Numbers of ways multiply into the trillions, so they are kept as base-2 logarithms, bits:
//! the ways of independent requirements add up, and each further bit doubles them. No way at
//! all is minus infinity.

use std::collections::HashSet;

use serde::Serialize;

use super::credits::Part;
use super::pool::{is_open, Groups, PoolReader};
use crate::core::degree::course_reference::CourseReference;
use crate::core::models::degree::{Requirement, RequirementType};

/// The choice one requirement offers.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RequirementChoice {
    /// The requirement's id.
    pub id: String,
    /// Its name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The number of ways to fill it. `None` when it is too large for a number.
    pub ways: Option<f64>,
    /// The base-2 logarithm of that.
    pub bits: f64,
}

/// The ways to fill a requirement.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Ways {
    /// Their base-2 logarithm.
    pub bits: f64,
    /// Whether a pool in it has fewer options than are to be taken. Such a pool counts as one
    /// way, since a degree nobody can finish is not what the document means.
    pub is_short: bool,
}

impl Ways {
    /// `bits` for a pool, which can be minus infinity.
    const fn of_pool(bits: f64) -> Self {
        let is_short = !bits.is_finite();
        Self {
            bits: if is_short { 0.0 } else { bits },
            is_short,
        }
    }

    fn and(self, other: Self) -> Self {
        Self {
            bits: self.bits + other.bits,
            is_short: self.is_short || other.is_short,
        }
    }
}

/// The ways to fill `req`. An open slot cannot be counted, and adds none.
pub(super) fn of_requirement(reader: &PoolReader<'_>, req: &Requirement) -> Ways {
    if is_open(req) {
        return Ways::default();
    }
    match req.req_type {
        RequirementType::All => of_list(req),
        RequirementType::Select => Ways::of_pool(reader.groups(req).map_or_else(
            || {
                let pool = reader.pool(req);
                bits_of_picks(pool.options.len(), pool.picks)
            },
            |groups| bits_of_groups(&groups),
        )),
        RequirementType::OneOf => of_paths(reader, req),
    }
}

/// An `all`: a choice of one for each `{A, B}` in it. An entry written twice is one.
fn of_list(req: &Requirement) -> Ways {
    let mut seen = HashSet::new();
    let entries = req.courses.iter().flatten();
    let bits = entries
        .filter_map(|entry| CourseReference::parse(entry).ok())
        .filter(CourseReference::is_equivalent)
        .filter(|entry| seen.insert(entry.clone()))
        .map(|entry| {
            let courses: HashSet<&str> = entry.courses().into_iter().collect();
            bits_of_picks(courses.len(), 1)
        })
        .sum();
    Ways {
        bits,
        is_short: false,
    }
}

/// A `one_of`: the ways of its options, added up.
fn of_paths(reader: &PoolReader<'_>, req: &Requirement) -> Ways {
    let paths = req.options.iter().flatten().map(|option| {
        let nested = option.requirements.iter();
        nested
            .map(|nested| of_requirement(reader, nested))
            .fold(Ways::default(), Ways::and)
    });
    paths
        .reduce(|a, b| Ways {
            bits: bits_of_sum(a.bits, b.bits),
            is_short: a.is_short || b.is_short,
        })
        .unwrap_or_default()
}

/// `per_group` from each of `required` groups: the ways of every such set of groups, added
/// up, one group at a time.
fn bits_of_groups(groups: &Groups) -> f64 {
    // Of the groups so far, the ways to have taken from `i` of them.
    let mut taken = vec![f64::NEG_INFINITY; groups.required.min(groups.options.len()) + 1];
    taken[0] = 0.0;
    for options in &groups.options {
        let own = bits_of_picks(options.len(), groups.per_group);
        for i in (1..taken.len()).rev() {
            taken[i] = bits_of_sum(taken[i], taken[i - 1] + own);
        }
    }
    // More groups than there are cannot be taken from.
    let all = taken.get(groups.required);
    all.copied().unwrap_or(f64::NEG_INFINITY)
}

/// The ways to take `picks` of `options`.
fn bits_of_picks(options: usize, picks: usize) -> f64 {
    let Some(left) = options.checked_sub(picks) else {
        return f64::NEG_INFINITY;
    };
    // Counts of courses, far below where an f64 stops being exact.
    #[allow(clippy::cast_precision_loss)]
    let ratio = |i: usize| (options - i) as f64 / (i + 1) as f64;
    (0..picks.min(left)).map(|i| ratio(i).log2()).sum()
}

/// The logarithm of 2^`a` + 2^`b`.
fn bits_of_sum(a: f64, b: f64) -> f64 {
    let (less, more) = if a < b { (a, b) } else { (b, a) };
    if less == f64::NEG_INFINITY {
        return more;
    }
    more + (less - more).exp2().ln_1p() / std::f64::consts::LN_2
}

/// The requirements that leave a choice, the widest first.
pub(super) fn by_requirement(choices: &[(&Part, Ways)]) -> Vec<RequirementChoice> {
    let mut found: Vec<RequirementChoice> = choices
        .iter()
        .filter(|(_, ways)| ways.bits > 0.0)
        .map(|(part, ways)| RequirementChoice {
            id: part.id.to_string(),
            name: part.req.name.clone(),
            ways: count_of(ways.bits),
            bits: ways.bits,
        })
        .collect();
    found.sort_by(|a, b| b.bits.total_cmp(&a.bits));
    found
}

/// The number of ways `bits` stand for, a whole one. `None` when it is too large for a number.
pub(super) fn count_of(bits: f64) -> Option<f64> {
    Some(bits.exp2().round()).filter(|ways| ways.is_finite())
}

/// 2^`bits` ways as text: `300`, `about 263,000`, `about 62 trillion`. Requirements are counted
/// as if none depended on another, so a large number is an estimate and says so.
#[must_use]
pub fn ways_in_words(bits: f64) -> String {
    const UNITS: [&str; 4] = ["million", "billion", "trillion", "quadrillion"];
    let ways = bits.exp2();
    if ways < 9_999.5 {
        return grouped(ways);
    }
    if ways < 999_500.0 {
        return format!("about {}", grouped((ways / 1e3).round() * 1e3));
    }
    // Two digits and a power of ten, from the logarithm, since the number itself may be too
    // large for an f64.
    let digits = bits * std::f64::consts::LOG10_2;
    #[allow(clippy::cast_possible_truncation)] // At most the number of courses.
    let mut power = digits.floor() as i32;
    let mut leading = (10_f64.powf(digits - digits.floor()) * 10.0).round() / 10.0;
    if leading >= 10.0 {
        (leading, power) = (1.0, power + 1);
    }
    let unit = usize::try_from(power / 3 - 2)
        .ok()
        .and_then(|i| UNITS.get(i));
    unit.map_or_else(
        || format!("about {leading} x 10^{power}"),
        |unit| format!("about {} {unit}", leading * 10_f64.powi(power % 3)),
    )
}

/// A whole number with a comma between thousands.
fn grouped(number: f64) -> String {
    let digits = format!("{number:.0}");
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, digit) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(digit);
    }
    out
}
