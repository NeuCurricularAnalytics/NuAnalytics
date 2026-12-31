//! "Choice and Credits" of the HTML report: what the requirements ask for and leave open.
//!
//! Everything here is drawn from [`DocumentMetrics`], which reads the degree document, so a
//! stored run shows what a fresh one does. The numbers are the metric's own: a chart arranges
//! them and adds none.

mod composition;
mod effective;
mod elective;
mod free_electives;
mod nominal;
mod requirements;

use crate::core::degree::document_metrics::DocumentMetrics;
use crate::core::models::DegreeProgram;
use crate::core::report::charts::{self, Chart};

/// The section with its charts, for a degree and its `metrics`.
#[must_use]
pub fn render(program: &DegreeProgram, metrics: &DocumentMetrics) -> String {
    charts::section("Choice and Credits", &charts_of(program, metrics))
}

/// The cards that "Degree Statistics" has of it.
#[must_use]
pub fn cards(metrics: &DocumentMetrics) -> String {
    [
        elective::card(metrics),
        nominal::card(metrics),
        effective::card(metrics),
    ]
    .concat()
}

/// The charts of the section, in order.
fn charts_of(program: &DegreeProgram, metrics: &DocumentMetrics) -> Vec<Chart> {
    let mut charts = vec![
        composition::chart(metrics),
        elective::chart(metrics),
        requirements::chart(program, metrics),
        free_electives::chart(program, metrics),
        nominal::chart(program, metrics),
    ];
    charts.extend(effective::chart(program, metrics));
    charts
}

/// With more rows than this a table is closed at first.
const MOST_ROWS: usize = 25;

/// Why a degree has no shares.
const NO_CREDITS: &str =
    "Not available: the degree states no credits, and its requirements lay out none.";

/// What the shares are of, as a sentence.
fn whole(metrics: &DocumentMetrics) -> String {
    let all = charts::amount(metrics.degree_credits());
    match metrics.stated_credits.map(f64::from) {
        Some(stated) if stated >= metrics.degree_credits() => {
            format!("Shares are of the {all} credits the degree states.")
        }
        Some(stated) => format!(
            "Shares are of the {all} credits the requirements lay out, which is more than the {} \
             the degree states.",
            charts::amount(stated)
        ),
        None => format!(
            "Shares are of the {all} credits the requirements lay out, as the degree states no \
             total."
        ),
    }
}

/// What to say where the major has no credits.
const NO_MAJOR: &str = "No requirement with credits has the category major or supporting";

/// Which choices count as elective, as a sentence.
fn elective_note(metrics: &DocumentMetrics) -> String {
    format!(
        "Elective credits come from a pool of {} or more options, or can be any course. A choice \
         from fewer options counts as required.",
        metrics.elective_min_options
    )
}

#[cfg(test)]
mod tests;
