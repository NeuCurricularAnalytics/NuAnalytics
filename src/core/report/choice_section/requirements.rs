//! The credits of every requirement, by the kind of choice they leave.

use std::cmp::Reverse;
use std::fmt::Write as _;

use super::{verb, Facts, MOST_ROWS, OPEN};
use crate::core::degree::document_metrics::RequirementCredits;
use crate::core::report::charts::{
    amount, Body, Chart, Color, Fill, Ledger, LedgerGroup, LedgerRow, LegendEntry,
    RequirementLabels, Segment, Table,
};

/// The kinds of choice, with their name and color.
const KINDS: [(&str, Color); 4] = [
    ("Fixed", Color::Fixed),
    ("Either/or", Color::EitherOr),
    ("Pool", Color::Pool),
    ("Open", Color::Open),
];

/// Every requirement with its credits, in the major and outside it, the largest first.
pub(super) fn chart(facts: &Facts<'_>) -> Chart {
    let Facts {
        metrics, labels, ..
    } = facts;
    let mut credits: Vec<&RequirementCredits> = facts.credits.iter().collect();
    if credits.is_empty() {
        let title = "The credits of each requirement";
        let none = "Not available: the document has no requirements.";
        return Chart::new(title, Body::Sentence(none.to_string()));
    }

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
        columns: ["Requirement", "Credits", "Kind of choice", "Size"]
            .map(str::to_string)
            .to_vec(),
        groups: groups
            .map(|(name, sum, rows)| LedgerGroup {
                name: format!("{name}: {}", super::credits(sum)),
                rows: rows.into_iter().map(|of| row(of, labels)).collect(),
            })
            .collect(),
        most_open: MOST_ROWS,
    };
    let totals = [
        metrics.fixed_credits,
        metrics.either_or_credits,
        metrics.pool_credits,
        metrics.open_credits,
    ];
    let mut title = format!(
        "{} of {} {} nothing to choose",
        amount(totals[0]),
        super::credits(metrics.laid_out_credits),
        verb(totals[0], "leaves", "leave")
    );
    if totals[1] > 0.0 {
        let _ = write!(title, ", and {} a choice from a few", amount(totals[1]));
    }
    let mut chart = Chart::new(title, ledger.draw());
    chart.notes = vec![format!(
        "Fixed credits leave nothing to choose. Either/or is a choice from fewer than {} options, \
         and a pool has that many or more. {OPEN} All bars have one scale. Where a requirement \
         offers whole paths, its credits are the median of the paths.",
        metrics.elective_min_options
    )];
    chart.legend = KINDS
        .iter()
        .zip(totals)
        .map(|((name, color), sum)| {
            LegendEntry::new(Fill::Solid(*color), format!("{name}: {}", amount(sum)))
        })
        .collect();
    chart.numbers = numbers(&credits, labels, totals, metrics.laid_out_credits);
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
        let needed = match amount(of.total()).as_str() {
            "0" => "none is".to_string(),
            "1" => "1 is".to_string(),
            more => format!("{more} are"),
        };
        format!(
            "Stated as {}, of which {needed} needed to reach the total",
            super::credits(stated)
        )
    });
    let used_up = of
        .is_used_up
        .then(|| "It lists no more courses than are to be taken".to_string());
    let kinds = KINDS.iter().zip(classes(of));
    let kinds: Vec<&str> = kinds
        .filter(|(_, credits)| *credits > 0.0)
        .map(|((name, _), _)| *name)
        .collect();
    LedgerRow {
        name: labels.label(&of.requirement).to_string(),
        remark: remark.or(used_up).unwrap_or_default(),
        amounts: vec![amount(of.total()), kinds.join(" + ")],
        parts: parts.collect(),
    }
}

/// Every requirement again, with a column for each kind, and all of them added up.
fn numbers(
    credits: &[&RequirementCredits],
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
