//! The free electives, and what the rest of the degree leaves them of its total.

use super::NO_CREDITS;
use crate::core::degree::document_metrics::{DocumentMetrics, RequirementCredits};
use crate::core::models::DegreeProgram;
use crate::core::report::charts::{
    amount, percent, Axis, Body, Chart, Color, Fill, LegendEntry, Reference, Segment,
    SegmentedBars, SegmentedRow, Table,
};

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
}

impl Sum {
    fn of(program: &DegreeProgram, metrics: &DocumentMetrics) -> Self {
        let free = metrics.free_elective_credits.unwrap_or_default();
        let credits = RequirementCredits::of(program, metrics.elective_min_options);
        let blocks = credits.iter().filter(|of| of.is_free_elective);
        let stated = blocks.map(|of| of.reduced_from.unwrap_or_else(|| of.total()));
        Self {
            others: metrics.laid_out_credits - free,
            free,
            stated: stated.fold(None, |sum, credits| Some(sum.unwrap_or(0.0) + credits)),
            total: metrics.stated_credits.map(f64::from),
        }
    }

    /// Credits the degree states and no requirement has.
    fn missing(&self) -> f64 {
        let total = self.total.unwrap_or_default();
        above_rounding(total - self.others - self.free)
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

/// `credits`, or 0 when it is no more than what rounding leaves.
fn above_rounding(credits: f64) -> f64 {
    if credits > 0.011 {
        credits
    } else {
        0.0
    }
}

/// `1 credit`, `22 credits`.
fn credits(number: f64) -> String {
    let number = amount(number);
    let unit = if number == "1" { "credit" } else { "credits" };
    format!("{number} {unit}")
}

/// One bar up to the credits to graduate, and a second one with what the document states where
/// that is more.
pub fn chart(program: &DegreeProgram, metrics: &DocumentMetrics) -> Chart {
    let sum = Sum::of(program, metrics);
    if metrics.degree_credits() <= 0.0 {
        let title = "Free electives and the credits to graduate";
        return Chart::new(title, Body::Sentence(NO_CREDITS.to_string()));
    }
    let reduced = sum.reduced_from();
    let mut rows = vec![row(&sum, sum.free, sum.missing())];
    if let Some(stated) = reduced {
        rows[0].name = "Sized to the total".to_string();
        let mut other = row(&sum, stated, 0.0);
        other.name = "As the document states".to_string();
        rows.push(other);
    }
    let longest = sum.others + sum.stated.unwrap_or_default().max(sum.free) + sum.missing();
    let bars = SegmentedBars {
        rows,
        axis: Axis::from_zero(longest, amount),
        reference: sum.total.map(|total| Reference {
            value: total,
            says: format!("{} to graduate", amount(total)),
        }),
    };
    let mut chart = Chart::new(title(&sum, metrics.free_elective_share), bars.draw());
    chart.notes = notes(&sum, metrics);
    let parts = parts(&sum, sum.free, sum.missing());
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
        ("Free electives as the document states", reduced),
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
        ("Other requirements", sum.others, Fill::Solid(Color::Fixed)),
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
    match (sum.stated, sum.total) {
        (Some(_), _) if sum.free > 0.0 => format!(
            "Free electives take {}, {} of the degree",
            credits(sum.free),
            percent(share.unwrap_or_default())
        ),
        (Some(_), Some(total)) => format!(
            "No room for free electives: the other requirements already come to {} of {}",
            amount(sum.others),
            amount(total)
        ),
        _ if sum.missing() > 0.0 => format!(
            "The document has no free electives, and {} are in no requirement",
            credits(sum.missing())
        ),
        _ => "The document has no free electives".to_string(),
    }
}

/// What there is to know about the sizes.
fn notes(sum: &Sum, metrics: &DocumentMetrics) -> Vec<String> {
    let mut notes = vec![
        "Free electives can be any course, outside general education and the major.".to_string(),
    ];
    if let (Some(stated), Some(total)) = (sum.reduced_from(), sum.total) {
        notes.push(format!(
            "The document states {}, and {} are needed to reach {}.",
            amount(stated),
            amount(sum.free),
            amount(total)
        ));
    }
    if !metrics.undecided_elective_blocks.is_empty() {
        notes.push(
            "The document does not say whether its free electives only fill the total \
             (fills_to_total), so they count as stated."
                .to_string(),
        );
    }
    if sum.beyond() > 0.0 {
        notes.push(format!(
            "The other requirements pass the total by {}. One or two can come from how a choice is \
             counted. More can be a mistake in the document, which nuanalytics degree audit checks \
             for.",
            credits(sum.beyond())
        ));
    }
    notes
}
