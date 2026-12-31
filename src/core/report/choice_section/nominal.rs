//! Where the choice of a major is: the ways to fill each of its requirements.

use std::collections::HashMap;

use super::{MOST_ROWS, NO_MAJOR};
use crate::core::degree::document_metrics::{
    ways_in_words, DocumentMetrics, RequirementChoice, RequirementCredits,
};
use crate::core::models::DegreeProgram;
use crate::core::report::charts::{
    amount, stat_card, Body, Chart, Color, Fill, Ledger, LedgerGroup, LedgerRow, RequirementLabels,
    Segment, Table,
};

/// The remark on a requirement that asks for more options than it lists.
const fn short(bits: f64) -> &'static str {
    if bits > 0.0 {
        "A list in it has fewer options than are to be taken, which counts as one way"
    } else {
        "It lists fewer options than are to be taken, which counts as one way"
    }
}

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
pub fn chart(program: &DegreeProgram, metrics: &DocumentMetrics) -> Chart {
    let title = "How many ways there are to fill the major";
    let Some(bits) = metrics.nominal_choice_bits else {
        return Chart::new(title, Body::Sentence(unknown(metrics)));
    };
    let choices: &[RequirementChoice] = metrics
        .by_requirement
        .as_ref()
        .map_or(&[], |by| &by.nominal_choice_by_requirement);
    let left_out = left_out(program, metrics, choices);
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
    let labels = RequirementLabels::of(&program.requirements);
    let is_short = |id: &String| metrics.short_pools.contains(id);
    let listed: HashMap<&String, f64> = choices.iter().map(|of| (&of.id, of.bits)).collect();
    let others = metrics.short_pools.iter();
    let others = others.filter(|id| !listed.contains_key(id));
    let rows: Vec<(&String, f64)> = choices
        .iter()
        .map(|of| (&of.id, of.bits))
        .chain(others.map(|id| (id, 0.0)))
        .collect();
    let ledger = Ledger {
        columns: ["Requirement", "Ways", "Bits", ""]
            .map(str::to_string)
            .to_vec(),
        groups: vec![LedgerGroup {
            name: String::new(),
            rows: rows
                .iter()
                .map(|(id, bits)| LedgerRow {
                    name: labels.label(id).to_string(),
                    remark: if is_short(id) { short(*bits) } else { "" }.to_string(),
                    amounts: vec![ways_in_words(*bits), format!("{bits:.1}")],
                    parts: vec![Segment {
                        value: *bits,
                        fill: Fill::Solid(Color::MajorElective),
                        label: String::new(),
                        says: format!("{bits:.1} bits, {}", ways(*bits)),
                    }],
                })
                .collect(),
        }],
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
    chart.numbers = Table::new(&["Requirement", "Ways", "Bits"]);
    let line =
        |name: &str, bits: f64| vec![name.to_string(), ways_in_words(bits), format!("{bits:.2}")];
    let lines = rows.iter().map(|(id, bits)| line(labels.label(id), *bits));
    chart.numbers.rows = lines.collect();
    chart.numbers.rows.push(line("All together", bits));
    chart
}

/// What of the major is not in the chart.
fn left_out(
    program: &DegreeProgram,
    metrics: &DocumentMetrics,
    choices: &[RequirementChoice],
) -> String {
    let credits = RequirementCredits::of(program, metrics.elective_min_options);
    let without = credits.iter().filter(|of| {
        let id = &of.requirement;
        of.is_major
            && of.open <= 0.0
            && !choices.iter().any(|choice| choice.id == *id)
            && !metrics.short_pools.contains(id)
    });
    let without = match without.count() {
        0 => String::new(),
        1 => "1 requirement offers no choice.".to_string(),
        count => format!("{count} requirements offer no choice."),
    };
    let open = if metrics.major_open_credits > 0.0 {
        format!(
            "Any course can fill {} credits of the major. That choice cannot be counted and is not \
             in these figures.",
            amount(metrics.major_open_credits)
        )
    } else {
        String::new()
    };
    [without, open].join(" ").trim().to_string()
}
