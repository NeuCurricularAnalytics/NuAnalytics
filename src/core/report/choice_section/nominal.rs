//! Where the choice of a major is: the ways to fill each of its requirements.

use std::collections::{HashMap, HashSet};

use super::{Facts, MOST_ROWS, NO_MAJOR};
use crate::core::degree::document_metrics::{ways_in_words, DocumentMetrics, RequirementChoice};
use crate::core::models::degree::RequirementType;
use crate::core::report::charts::{
    stat_card, Body, Chart, Color, Fill, Ledger, LedgerGroup, LedgerRow, Segment,
};

/// The remark on a requirement that asks for more options than it lists.
const SHORT: &str = "It lists fewer options than are to be taken, which counts as one way";
const SHORT_INSIDE: &str =
    "A list in it has fewer options than are to be taken, which counts as one way";

/// `2 ways`, `about 62 trillion ways`.
pub(super) fn ways(bits: f64) -> String {
    let ways = ways_in_words(bits);
    let unit = if ways == "1" { "way" } else { "ways" };
    format!("{ways} {unit}")
}

/// Why the choice of the major is not known.
fn unknown(metrics: &DocumentMetrics) -> String {
    if metrics.major_credits > 0.0 {
        "Not available: the ways to fill the major are too many to count.".to_string()
    } else {
        format!("Not available: {}.", NO_MAJOR.replacen('N', "n", 1))
    }
}

/// The card for "Degree Statistics".
pub fn card(metrics: &DocumentMetrics) -> String {
    let (value, detail) = metrics.nominal_choice_bits.map_or_else(
        || {
            let why = if metrics.major_credits > 0.0 {
                "too many ways to count"
            } else {
                "no requirement is tagged for it"
            };
            ("not available".to_string(), why.to_string())
        },
        |bits| (ways(bits), format!("{bits:.1} bits")),
    );
    stat_card("Choice in the major", &value, &[detail])
}

/// The requirements of the major that offer a choice, the widest first.
pub(super) fn chart(facts: &Facts<'_>) -> Chart {
    let Facts {
        metrics, labels, ..
    } = facts;
    let title = "How many ways there are to fill the major";
    let Some(bits) = metrics.nominal_choice_bits else {
        return Chart::new(title, Body::Sentence(unknown(metrics)));
    };
    let choices: &[RequirementChoice] = metrics
        .by_requirement
        .as_ref()
        .map_or(&[], |by| &by.nominal_choice_by_requirement);
    let listed: HashMap<&String, f64> = choices.iter().map(|of| (&of.id, of.bits)).collect();
    let short_pools: HashSet<&String> = metrics.short_pools.iter().collect();
    let left_out = left_out(facts, |id| {
        listed.contains_key(id) || short_pools.contains(id)
    });
    let title = if bits > 0.0 {
        format!("The major can be filled in {} ({bits:.1} bits)", ways(bits))
    } else if metrics.major_open_credits > 0.0 {
        "The major leaves only open credits to choose".to_string()
    } else {
        "The major leaves nothing to choose".to_string()
    };
    if choices.is_empty() && metrics.short_pools.is_empty() {
        return Chart::new(title, Body::Sentence(left_out));
    }
    // A list inside a path is not the requirement itself.
    let is_paths = |id: &String| {
        let req = facts.program.requirements.get(id);
        req.is_some_and(|req| req.req_type == RequirementType::OneOf)
    };
    let remark = |id: &String| match short_pools.contains(id) {
        true if is_paths(id) => SHORT_INSIDE,
        true => SHORT,
        false => "",
    };

    let others = metrics.short_pools.iter();
    let others = others.filter(|id| !listed.contains_key(id));
    let rows: Vec<(&String, f64)> = choices
        .iter()
        .map(|of| (&of.id, of.bits))
        .chain(others.map(|id| (id, 0.0)))
        .collect();
    let ledger = Ledger {
        columns: [
            "Requirement",
            "Ways",
            "Bits",
            "Bits: one more is twice the ways",
        ]
        .map(str::to_string)
        .to_vec(),
        groups: vec![
            LedgerGroup {
                name: String::new(),
                rows: rows
                    .iter()
                    .map(|(id, bits)| LedgerRow {
                        name: labels.label(id).to_string(),
                        remark: remark(id).to_string(),
                        amounts: vec![ways_in_words(*bits), format!("{bits:.1}")],
                        parts: vec![Segment {
                            value: *bits,
                            fill: Fill::Solid(Color::MajorElective),
                            label: String::new(),
                            says: format!("{bits:.1} bits, {}", ways(*bits)),
                        }],
                    })
                    .collect(),
            },
            LedgerGroup {
                name: String::new(),
                rows: vec![LedgerRow {
                    name: "All together".to_string(),
                    remark: String::new(),
                    amounts: vec![ways_in_words(bits), format!("{bits:.1}")],
                    parts: Vec::new(),
                }],
            },
        ],
        most_open: MOST_ROWS,
    };
    let mut chart = Chart::new(title, ledger.draw());
    chart.notes = vec![
        "The ways of all the requirements multiply, and their bits add up: each extra bit doubles \
         the ways. They are counted as if no course needed another."
            .to_string(),
        left_out,
    ];
    chart.notes.retain(|note| !note.is_empty());
    chart
}

/// What of the major is not among the rows `is_shown` knows.
fn left_out(facts: &Facts<'_>, is_shown: impl Fn(&String) -> bool) -> String {
    let metrics = facts.metrics;
    let without = facts.credits.iter();
    let without = without.filter(|of| of.is_major && of.open <= 0.0 && !is_shown(&of.requirement));
    let without = match without.count() {
        0 => String::new(),
        1 => "1 requirement offers no choice.".to_string(),
        count => format!("{count} requirements offer no choice."),
    };
    let open = if metrics.major_open_credits > 0.0 {
        format!(
            "The major has {} of open credits, whose choice cannot be counted and is not in these \
             figures.",
            super::credits(metrics.major_open_credits)
        )
    } else {
        String::new()
    };
    [without, open].join(" ").trim().to_string()
}
