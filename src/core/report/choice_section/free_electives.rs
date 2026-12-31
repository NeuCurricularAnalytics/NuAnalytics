//! The free electives, and what the rest of the degree leaves them of its total.

use std::fmt::Write as _;

use super::{above_rounding, credits, missing, verb, Facts, NO_CREDITS};

use crate::core::report::charts::{
    amount, percent, Axis, Body, Chart, Color, Fill, LegendEntry, Reference, Segment,
    SegmentedBars, SegmentedRow, Table,
};

/// Up to this many credits can come from how a choice is counted.
const SMALL: f64 = 2.0;

/// The degree as the sum of its free electives and everything else.
struct Sum {
    /// Credits of all the other requirements.
    others: f64,
    /// Credits of the free electives, at the size the total needs.
    free: f64,
    /// What the document states for them. `None` when it has none.
    stated: Option<f64>,
    /// The credits to graduate.
    total: Option<f64>,
    /// Credits the degree states and no requirement has.
    missing: f64,
    /// The names of the requirements that are free electives.
    blocks: Vec<String>,
}

impl Sum {
    fn of(facts: &Facts<'_>) -> Self {
        let metrics = facts.metrics;
        let free = metrics.free_elective_credits.unwrap_or_default();

        let blocks = facts.credits.iter().filter(|of| of.is_free_elective);
        let stated = blocks
            .clone()
            .map(|of| of.reduced_from.unwrap_or_else(|| of.total()));
        let names = blocks.map(|of| facts.labels.label(&of.requirement).to_string());
        Self {
            others: metrics.laid_out_credits - free,
            free,
            stated: stated.fold(None, |sum, credits| Some(sum.unwrap_or(0.0) + credits)),
            total: metrics.stated_credits.map(f64::from),
            missing: missing(metrics),
            blocks: names.collect(),
        }
    }

    /// Credits of the other requirements beyond the total.
    fn beyond(&self) -> f64 {
        self.total
            .map_or(0.0, |total| above_rounding(self.others - total))
    }

    /// The size the document states, where the total needs less.
    fn reduced_from(&self) -> Option<f64> {
        self.stated
            .filter(|stated| above_rounding(stated - self.free) > 0.0)
    }
}

/// One bar up to the credits to graduate, and a second one with what the document states where
/// that is more.
pub(super) fn chart(facts: &Facts<'_>) -> Chart {
    let metrics = facts.metrics;
    let sum = Sum::of(facts);
    if metrics.degree_credits() <= 0.0 {
        let title = "Free electives and the credits to graduate";
        return Chart::new(title, Body::Sentence(NO_CREDITS.to_string()));
    }
    if sum.blocks.is_empty() && sum.missing <= 0.0 && sum.beyond() <= 0.0 {
        let all = format!(
            "The requirements come to {}, none of them for any course a student likes.",
            credits(sum.others)
        );
        return Chart::new(title(&sum, None), Body::Sentence(all));
    }
    let reduced = sum.reduced_from();
    let mut rows = vec![row(&sum, sum.free, sum.missing)];
    if let Some(stated) = reduced {
        rows[0].name = "Sized to the total".to_string();
        let mut other = row(&sum, stated, 0.0);
        other.name = "As stated".to_string();
        rows.push(other);
    }
    let longest = sum.others + sum.stated.unwrap_or_default().max(sum.free) + sum.missing;
    let bars = SegmentedBars {
        rows,
        axis: Axis::from_zero(longest, amount),
        reference: sum.total.map(|total| Reference {
            value: total,
            says: format!("{} to graduate", amount(total)),
        }),
    };
    let mut chart = Chart::new(title(&sum, metrics.free_elective_share), bars.draw());
    chart.notes = notes(&sum, facts);
    let parts = parts(&sum, sum.free, sum.missing);
    let shown = parts
        .iter()
        .filter(|(name, credits, _)| *credits > 0.0 || *name == FREE && sum.stated.is_some());
    chart.legend = shown
        .clone()
        .map(|(name, _, fill)| LegendEntry::new(*fill, *name))
        .collect();
    chart.numbers = Table::new(&["Part", "Credits"]);
    let line = |name: &str, credits: f64| vec![name.to_string(), amount(credits)];
    chart.numbers.rows = shown
        .map(|(name, credits, _)| line(name, *credits))
        .collect();
    let more = [
        ("Free electives as stated", reduced),
        ("To graduate", sum.total),
    ];
    let more = more
        .into_iter()
        .filter_map(|(name, credits)| Some(line(name, credits?)));
    chart.numbers.rows.extend(more);
    chart
}

const FREE: &str = "Free electives";

/// What a bar has, with `free` credits of free electives.
const fn parts(sum: &Sum, free: f64, missing: f64) -> [(&'static str, f64, Fill); 3] {
    [
        (
            "Everything else, choices included",
            sum.others,
            Fill::Solid(Color::AllElse),
        ),
        (FREE, free, Fill::Solid(Color::Open)),
        ("Not modeled", missing, Fill::Outline),
    ]
}

fn row(sum: &Sum, free: f64, missing: f64) -> SegmentedRow {
    let segments = parts(sum, free, missing).into_iter();
    let segments = segments.map(|(name, number, fill)| Segment {
        value: number,
        fill,
        label: amount(number),
        says: format!("{name}: {}", credits(number)),
    });
    SegmentedRow {
        name: String::new(),
        parts: Ok(segments.collect()),
        end: credits(sum.others + free),
    }
}

/// How much is free, or why nothing is.
fn title(sum: &Sum, share: Option<f64>) -> String {
    if sum.free > 0.0 {
        return format!(
            "Free electives take {}, {} of the degree",
            credits(sum.free),
            percent(share.unwrap_or_default())
        );
    }
    let is_there = !sum.blocks.is_empty();
    // Without missing credits the others reach the total.
    if let Some(total) = sum.total.filter(|_| is_there && sum.missing <= 0.0) {
        // A credit or two can come from how a choice is counted.
        let room = if sum.beyond() > SMALL {
            "No"
        } else {
            "Little or no"
        };
        return format!(
            "{room} room for free electives: the other requirements already come to {} of {}",
            amount(sum.others),
            credits(total)
        );
    }
    let mut title = if is_there {
        "Free electives are entered with 0 credits".to_string()
    } else {
        "No requirement is for free electives alone".to_string()
    };
    if sum.missing > 0.0 {
        let _ = write!(
            title,
            ", and {} {} in no requirement",
            credits(sum.missing),
            verb(sum.missing, "is", "are")
        );
    }
    title
}

/// What there is to know about the sizes.
fn notes(sum: &Sum, facts: &Facts<'_>) -> Vec<String> {
    let mut notes = vec![
        "Free electives can be any course, and are neither general education nor the major."
            .to_string(),
    ];
    if sum.blocks.len() > 1 {
        notes.push(format!("They are: {}.", sum.blocks.join("; ")));
    }
    if let (Some(stated), Some(total)) = (sum.reduced_from(), sum.total) {
        let needed = match amount(sum.free).as_str() {
            "0" => "none of them is".to_string(),
            "1" => "1 of them is".to_string(),
            more => format!("{more} of them are"),
        };
        notes.push(format!(
            "The degree states {} of free electives, and {needed} needed to reach {}.",
            credits(stated),
            amount(total)
        ));
    }
    let undecided = facts.metrics.undecided_elective_blocks.iter();
    let undecided: Vec<&str> = undecided.map(|id| facts.labels.label(id)).collect();
    if !undecided.is_empty() {
        let which = if undecided.len() < sum.blocks.len() {
            format!("{} counts", undecided.join("; "))
        } else {
            "They count".to_string()
        };
        notes.push(format!(
            "{which} as stated, since the entry does not say whether that only fills the degree up \
             to its total."
        ));
    }
    if sum.beyond() > 0.0 {
        notes.push(format!(
            "The other requirements pass the total by {}. One or two can come from how a choice is \
             counted. More can be a mistake in how the degree was entered: the command nuanalytics \
             degree audit checks for that.",
            credits(sum.beyond())
        ));
    }
    notes
}
