//! How much of the degree, and of the major, a student fills by choosing.

use std::fmt::Write as _;
use std::iter::once;

use super::{credits, missing, verb, NO_CREDITS, NO_MAJOR, OPEN};
use crate::core::degree::document_metrics::DocumentMetrics;
use crate::core::report::charts::{
    amount, percent, stat_card, Axis, Body, Chart, Color, Fill, LegendEntry, Segment,
    SegmentedBars, SegmentedRow, Table,
};

/// The part of a degree that has to be missing for its share to be called a least one.
const MUCH: f64 = 0.05;

/// Credits by whether a student chooses them.
struct Chosen {
    /// What they are of.
    name: &'static str,
    /// From a pool.
    pool: f64,
    /// Any course.
    open: f64,
    /// Credits the document does not account for.
    missing: f64,
    /// All of them.
    all: f64,
}

impl Chosen {
    /// The parts that make up the whole, with their name and look.
    fn parts(&self) -> [(&'static str, f64, Fill); 4] {
        let rest = self.all - self.pool - self.open - self.missing;
        [
            ("Pool", self.pool, Fill::Solid(Color::Pool)),
            ("Open", self.open, Fill::Solid(Color::Open)),
            (
                "Required or a small choice",
                rest.max(0.0),
                Fill::Solid(Color::Fixed),
            ),
            ("Not modeled", self.missing, Fill::Outline),
        ]
    }

    /// `73 of 120 credits`.
    fn says(&self) -> String {
        let elective = amount(self.pool + self.open);
        format!("{elective} of {}", credits(self.all))
    }
}

/// The credits of the whole degree, or `None` when it has none.
fn of_degree(metrics: &DocumentMetrics) -> Option<Chosen> {
    let all = metrics.degree_credits();
    (all > 0.0).then_some(Chosen {
        name: "Whole degree",
        pool: metrics.pool_credits,
        open: metrics.open_credits,
        missing: missing(metrics),
        all,
    })
}

/// The credits of the major, or `None` when it has none.
fn of_major(metrics: &DocumentMetrics) -> Option<Chosen> {
    (metrics.major_credits > 0.0).then_some(Chosen {
        name: "Major only",
        pool: metrics.major_elective_credits - metrics.major_open_credits,
        open: metrics.major_open_credits,
        missing: 0.0,
        all: metrics.major_credits,
    })
}

/// The card for "Degree Statistics".
pub fn card(metrics: &DocumentMetrics) -> String {
    let (value, detail) = match (metrics.elective_share, of_degree(metrics)) {
        (Some(share), Some(degree)) => (percent(share), degree.says()),
        _ => (
            "not available".to_string(),
            "no credits are stated".to_string(),
        ),
    };
    let major = metrics.major_elective_share;
    let major = major.map(|share| format!("Major: {}", percent(share)));
    let details: Vec<String> = once(detail).chain(major).collect();
    stat_card("Elective share", &value, &details)
}

/// One bar from 0% to 100% of the degree, and one of the major below it.
pub fn chart(metrics: &DocumentMetrics) -> Chart {
    let (Some(share), Some(degree)) = (metrics.elective_share, of_degree(metrics)) else {
        let title = "How much of the degree is elective";
        return Chart::new(title, Body::Sentence(NO_CREDITS.to_string()));
    };
    // What is not entered could be elective as well.
    let is_least = degree.missing / degree.all >= MUCH && share >= 0.0005;
    let least = if is_least { "At least " } else { "" };
    let mut title = format!("{least}{} of the degree is elective", percent(share));
    if let Some(share) = metrics.major_elective_share {
        let _ = write!(title, ", and {} of the major", percent(share));
    }
    let rows: Vec<Chosen> = once(degree).chain(of_major(metrics)).collect();
    let bars = SegmentedBars {
        rows: rows.iter().map(row).collect(),
        axis: Axis::percent(1.0),
        reference: None,
    };
    let mut chart = Chart::new(title, bars.draw());
    chart.notes = vec![format!(
        "A pool has {} or more options. {OPEN}{}",
        metrics.elective_min_options,
        covers(metrics)
    )];
    if rows[0].missing > 0.0 {
        chart.notes.push(format!(
            "Not modeled: {} of the degree {} in no requirement, and could be elective too.",
            credits(rows[0].missing),
            verb(rows[0].missing, "is", "are")
        ));
    }
    if rows.len() < 2 {
        chart
            .notes
            .push(format!("{NO_MAJOR}, so there is no bar for the major."));
    }
    let is_shown = |place: usize| place < 3 || rows.iter().any(|row| row.missing > 0.0);
    let legend = rows[0].parts().into_iter().enumerate();
    chart.legend = legend
        .filter(|(place, _)| is_shown(*place))
        .map(|(_, (name, _, fill))| LegendEntry::new(fill, name))
        .collect();
    chart.numbers = Table::new(&["Credits of", "Part", "Credits", "Share"]);
    chart.numbers.rows = rows
        .iter()
        .flat_map(|row| {
            let parts = row.parts().into_iter().enumerate();
            let parts = parts.filter(|(place, _)| is_shown(*place));
            parts.map(|(_, (name, number, _))| {
                let of = row.name.to_string();
                vec![
                    of,
                    name.to_string(),
                    amount(number),
                    percent(number / row.all),
                ]
            })
        })
        .collect();
    chart
}

/// What the bar covers, where that is not the total the degree states.
fn covers(metrics: &DocumentMetrics) -> String {
    let all = amount(metrics.degree_credits());
    match metrics.stated_credits.map(f64::from) {
        Some(stated) if stated >= metrics.degree_credits() => String::new(),
        Some(stated) => format!(
            " The bar covers the {all} credits of all the requirements, more than the {} the \
             degree states.",
            amount(stated)
        ),
        None => format!(" The bar covers the {all} credits of all the requirements."),
    }
}

/// The bar of `chosen`, each part a share of its own total.
fn row(chosen: &Chosen) -> SegmentedRow {
    let parts = chosen.parts().into_iter().map(|(name, number, fill)| {
        let share = number / chosen.all;
        Segment {
            value: share,
            fill,
            label: amount(number),
            says: format!("{name}: {}, {}", credits(number), percent(share)),
        }
    });
    SegmentedRow {
        name: chosen.name.to_string(),
        parts: Ok(parts.collect()),
        end: chosen.says(),
    }
}
