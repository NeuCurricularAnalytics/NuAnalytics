//! How many ways the requirements of a major can be filled.
//!
//! Numbers of ways multiply into the trillions, so they are kept as base-2 logarithms, bits:
//! the bits of independent requirements add up, and each further one doubles the ways. No way
//! at all is minus infinity.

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
    fn of_pool(bits: f64) -> Self {
        let is_short = bits == f64::NEG_INFINITY;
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

/// The ways to fill `req` with at most `limit` credits. An open slot cannot be counted, and
/// adds none.
pub(super) fn of_requirement(reader: &PoolReader<'_>, req: &Requirement, limit: f64) -> Ways {
    if is_open(req) {
        return Ways::default();
    }
    match req.req_type {
        RequirementType::All => of_list(req),
        RequirementType::Select => {
            let pool = reader.pool(req, limit);
            Ways::of_pool(reader.groups(req, &pool).map_or_else(
                || bits_of_picks(pool.options.len(), pool.picks),
                |groups| bits_of_groups(&groups, pool.picks),
            ))
        }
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
            .map(|nested| of_requirement(reader, nested, f64::INFINITY))
            .fold(Ways::default(), Ways::and)
    });
    paths
        .reduce(|a, b| Ways {
            bits: bits_of_sum(a.bits, b.bits),
            is_short: a.is_short || b.is_short,
        })
        .unwrap_or_default()
}

/// The most steps [`bits_of_groups`] takes. A real pool needs some thousands.
const MOST_GROUP_STEPS: usize = 10_000_000;

/// The ways to take `picks` options of which `per_group` are from each of `required` groups:
/// where no more are taken than the groups need, the ways of every such set of groups, added
/// up. Infinite when there are too many groups to count.
fn bits_of_groups(groups: &Groups, picks: usize) -> f64 {
    let sizes = || {
        let grouped = groups.options.iter().map(|options| (options.len(), true));
        grouped.chain([(groups.others.len(), false)])
    };
    let available: usize = sizes().map(|(size, _)| size).sum();
    if groups.required > groups.options.len() || picks > available {
        return f64::NEG_INFINITY;
    }
    // Every group, for each number of groups done with, for each number of picks: from each
    // of those, any number of the group's options.
    let table = (groups.required + 1).saturating_mul(picks + 1);
    if table.saturating_mul(available + groups.options.len()) > MOST_GROUP_STEPS {
        return f64::INFINITY;
    }
    let at = |done: usize, taken: usize| done * (picks + 1) + taken;
    let mut ways = vec![f64::NEG_INFINITY; table];
    ways[0] = 0.0;
    for (size, counts) in sizes() {
        let own: Vec<f64> = (0..=size).map(|n| bits_of_picks(size, n)).collect();
        let mut next = vec![f64::NEG_INFINITY; table];
        for done in 0..=groups.required {
            for taken in 0..=picks {
                let before = ways[at(done, taken)];
                if before == f64::NEG_INFINITY {
                    continue;
                }
                for (n, own) in own.iter().enumerate().take(picks - taken + 1) {
                    let is_done = counts && n >= groups.per_group;
                    let done = groups.required.min(done + usize::from(is_done));
                    let slot = &mut next[at(done, taken + n)];
                    *slot = bits_of_sum(*slot, before + own);
                }
            }
        }
        ways = next;
    }
    ways[at(groups.required, picks)]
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
        .filter(|(_, ways)| ways.bits > 0.0 && ways.bits.is_finite())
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
        |unit| match power % 3 {
            0 => format!("about {leading} {unit}"),
            tens => format!("about {:.0} {unit}", leading * 10_f64.powi(tens)),
        },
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
