//! The credits of every requirement, by the kind of choice they leave.

use std::cmp::Reverse;

use crate::core::degree::document_metrics::{DocumentMetrics, RequirementCredits};
use crate::core::models::DegreeProgram;
use crate::core::report::charts::{
    amount, Body, Chart, Color, Fill, Ledger, LedgerGroup, LedgerRow, LegendEntry,
    RequirementLabels, Segment, Table,
};

/// With more requirements than this the table is closed at first.
const MOST_OPEN: usize = 25;

/// The kinds of choice, with their name and color.
const KINDS: [(&str, Color); 4] = [
    ("Fixed", Color::Fixed),
    ("Either/or", Color::EitherOr),
    ("Pool", Color::Pool),
    ("Open", Color::Open),
];

/// Every requirement with its credits, in the major and outside it, the largest first.
pub fn chart(program: &DegreeProgram, metrics: &DocumentMetrics) -> Chart {
    let mut credits = RequirementCredits::of(program, metrics.elective_min_options);
    if credits.is_empty() {
        let title = "The credits of each requirement";
        let none = "Not available: the document has no requirements.";
        return Chart::new(title, Body::Sentence(none.to_string()));
    }
    let labels = RequirementLabels::of(&program.requirements);
    // Hundredths, as credits cannot be put in order.
    #[allow(clippy::cast_possible_truncation)]
    let size = |of: &RequirementCredits| Reverse((of.total() * 100.0).round() as i64);
    credits.sort_by_cached_key(|of| {
        let label = labels.label(&of.requirement).to_string();
        (!of.is_major, size(of), label, of.requirement.clone())
    });
    let (major, other): (Vec<_>, Vec<_>) = credits.iter().partition(|of| of.is_major);
    let outside = metrics.laid_out_credits - metrics.major_credits;
    let groups = [
        ("Major", metrics.major_credits, major),
        ("Outside the major", outside, other),
    ];
    let groups = groups.into_iter().filter(|(_, _, rows)| !rows.is_empty());
    let ledger = Ledger {
        columns: ["Requirement", "Credits", "By kind of choice"].map(str::to_string),
        groups: groups
            .map(|(name, sum, rows)| LedgerGroup {
                name: format!("{name}: {} credits", amount(sum)),
                rows: rows.into_iter().map(|of| row(of, &labels)).collect(),
            })
            .collect(),
        most_open: MOST_OPEN,
    };
    let totals = [
        metrics.fixed_credits,
        metrics.either_or_credits,
        metrics.pool_credits,
        metrics.open_credits,
    ];
    let title = format!(
        "{} of {} credits leave nothing to choose, and {} a choice from a few",
        amount(totals[0]),
        amount(metrics.laid_out_credits),
        amount(totals[1])
    );
    let mut chart = Chart::new(title, ledger.draw());
    chart.notes = vec![format!(
        "Either/or is a choice from fewer than {} options, a pool has that many or more, and open \
         credits can be any course. All bars have one scale. Where a requirement offers whole paths, \
         its credits are the median of the paths.",
        metrics.elective_min_options
    )];
    chart.legend = KINDS
        .iter()
        .zip(totals)
        .map(|((name, color), sum)| {
            LegendEntry::new(Fill::Solid(*color), format!("{name}: {}", amount(sum)))
        })
        .collect();
    chart.numbers = numbers(&credits, &labels, totals, metrics.laid_out_credits);
    chart
}

/// The classes of a requirement, in the order of [`KINDS`].
const fn classes(of: &RequirementCredits) -> [f64; 4] {
    [of.fixed, of.either_or, of.pool, of.open]
}

fn row(of: &RequirementCredits, labels: &RequirementLabels) -> LedgerRow {
    let parts = KINDS.iter().zip(classes(of));
    let parts = parts.map(|((name, color), credits)| Segment {
        value: credits,
        fill: Fill::Solid(*color),
        label: String::new(),
        says: format!("{name}: {}", amount(credits)),
    });
    let remark = of.reduced_from.map(|stated| {
        format!(
            "The document states {}, and {} are needed to reach the total",
            amount(stated),
            amount(of.total())
        )
    });
    LedgerRow {
        name: labels.label(&of.requirement).to_string(),
        remark: remark.unwrap_or_default(),
        amount: amount(of.total()),
        parts: parts.collect(),
    }
}

/// Every requirement again, with a column for each kind, and all of them added up.
fn numbers(
    credits: &[RequirementCredits],
    labels: &RequirementLabels,
    totals: [f64; 4],
    laid_out: f64,
) -> Table {
    let mut table = Table::new(&[
        "Requirement",
        "Fixed",
        "Either/or",
        "Pool",
        "Open",
        "Credits",
    ]);
    let line = |name: &str, classes: [f64; 4], total: f64| {
        let mut line = vec![name.to_string()];
        line.extend(classes.map(amount));
        line.push(amount(total));
        line
    };
    let rows = credits.iter();
    table.rows = rows
        .map(|of| line(labels.label(&of.requirement), classes(of), of.total()))
        .collect();
    table.rows.push(line("Total", totals, laid_out));
    table
}
