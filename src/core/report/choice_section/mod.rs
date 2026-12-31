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

use crate::core::degree::document_metrics::{DocumentMetrics, RequirementCredits};
use crate::core::models::DegreeProgram;
use crate::core::report::charts::{self, Chart, RequirementLabels};

/// The section with its charts, for a degree and its `metrics`.
#[must_use]
pub fn render(program: &DegreeProgram, metrics: &DocumentMetrics) -> String {
    let about =
        "These charts are made from the degree's requirements as they were entered, not from \
                 its plans. Where one is missing or entered wrongly, they are wrong too."
            .to_string();
    charts::section("Choice and Credits", &[about], &charts_of(program, metrics))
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
    let facts = Facts::of(program, metrics);
    let mut charts = vec![
        composition::chart(metrics),
        elective::chart(metrics),
        requirements::chart(&facts),
        free_electives::chart(&facts),
        nominal::chart(&facts),
    ];
    charts.extend(effective::chart(&facts));
    charts
}

/// What the charts of single requirements are made from, worked out once.
struct Facts<'a> {
    program: &'a DegreeProgram,
    metrics: &'a DocumentMetrics,
    /// The credits of every requirement, by id.
    credits: Vec<RequirementCredits>,
    /// What to call each.
    labels: RequirementLabels,
}

impl<'a> Facts<'a> {
    fn of(program: &'a DegreeProgram, metrics: &'a DocumentMetrics) -> Self {
        Self {
            program,
            metrics,
            credits: RequirementCredits::of(program, metrics.elective_min_options),
            labels: RequirementLabels::of(&program.requirements),
        }
    }
}

/// `credits`, or 0 when it is no more than what rounding to two decimals leaves.
fn above_rounding(credits: f64) -> f64 {
    if credits > 0.011 {
        credits
    } else {
        0.0
    }
}

/// Credits the degree states and no requirement has.
fn missing(metrics: &DocumentMetrics) -> f64 {
    above_rounding(metrics.degree_credits() - metrics.laid_out_credits)
}

/// The verb for a number of credits: `one` for a single one.
fn verb(number: f64, one: &'static str, more: &'static str) -> &'static str {
    if charts::amount(number) == "1" {
        one
    } else {
        more
    }
}

/// With more rows than this a table is closed at first.
const MOST_ROWS: usize = 25;

/// Why a degree has no shares.
const NO_CREDITS: &str =
    "Not available: the degree states no credits, and its requirements have none.";

/// What the shares are of, as a sentence.
fn whole(metrics: &DocumentMetrics) -> String {
    let all = charts::amount(metrics.degree_credits());
    match metrics.stated_credits.map(f64::from) {
        Some(stated) if stated >= metrics.degree_credits() => {
            format!("Shares are of the {all} credits the degree states.")
        }
        Some(stated) => format!(
            "Shares are of the {all} credits of all the requirements, which is more than the {} \
             the degree states.",
            charts::amount(stated)
        ),
        None => format!(
            "Shares are of the {all} credits of all the requirements, as the degree states no \
             total."
        ),
    }
}

/// What to say where the major has no credits.
const NO_MAJOR: &str = "No requirement with credits has the category major or supporting";

/// Which choices count as elective, as a sentence.
fn elective_note(metrics: &DocumentMetrics) -> String {
    format!(
        "Elective is what a student picks from {} or more options, and what is open. A choice \
         from fewer options counts as required. {OPEN}",
        metrics.elective_min_options
    )
}

/// What open credits are.
const OPEN: &str = "Open credits are those the requirements list no courses for: free electives \
                    and most general education.";

/// `1 credit`, `22 credits`.
fn credits(number: f64) -> String {
    let number = charts::amount(number);
    let unit = if number == "1" { "credit" } else { "credits" };
    format!("{number} {unit}")
}

#[cfg(test)]
mod tests;
