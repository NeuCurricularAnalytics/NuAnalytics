//! Charts for the HTML report: static SVG, so that the page needs no script and prints as it
//! looks.
//!
//! A chart is a [`Chart`]: a title that states the result, one of the drawings below, a legend
//! and its numbers in a table. A drawing has a `<title>` on every mark for hover, and a value
//! that is missing is a sentence and never a 0.
//!
//! | Drawing | For |
//! |---|---|
//! | [`SegmentedBars`] | one whole in parts, or several rows of them |

//! | [`Dots`] | a few values for each row, joined by a line |
//! | [`Lines`] | values over years |
//! | [`Spreads`] | how far values lie from their mean, as box plots on their side |
//! | [`Ledger`] | many rows, each a name, an amount and a bar of parts, as a table |

mod colors;
mod dots;
mod labels;
mod ledger;
mod lines;
mod plot;
mod segments;
mod spread;

use std::fmt::Write as _;

use crate::core::report::markup::escape_html;

pub use colors::Color;
pub use dots::{Dot, DotFill, DotRow, Dots};
pub use labels::RequirementLabels;
pub(super) use labels::{and, written};
pub use ledger::{Ledger, LedgerGroup, LedgerRow};
pub use lines::{Line, Lines, Point};
pub use plot::{amount, percent, Axis, Reference};
pub use segments::{Fill, Segment, SegmentedBars, SegmentedRow};
pub use spread::{Spread, SpreadRow, Spreads};

/// A drawing, in units that are pixels at the report's full width.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawing {
    /// Its height. The width is always [`plot::WIDTH`].
    height: f64,
    /// The SVG elements in it.
    marks: String,
    /// What it shows, in words.
    description: String,
}

/// What a chart shows.
#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    /// A drawing.
    Drawing(Drawing),
    /// A table with a bar in each row, as HTML.
    Rows(String),
    /// Why there is none.
    Sentence(String),
}

/// One entry of a legend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LegendEntry {
    /// The style of its sign.
    sign: String,
    name: String,
}

impl LegendEntry {
    /// `name`, which is what is filled like this.
    #[must_use]
    pub fn new(fill: Fill, name: impl Into<String>) -> Self {
        Self {
            sign: fill.style(),
            name: name.into(),
        }
    }

    /// `name`, which is what a dot like this is.
    #[must_use]
    pub fn of_dot(fill: DotFill, name: impl Into<String>) -> Self {
        Self {
            sign: fill.style(),
            name: name.into(),
        }
    }
}

/// The numbers of a chart.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Table {
    /// What the reader opens it by.
    pub name: String,
    /// The name of each column.
    pub columns: Vec<String>,
    /// The rows.
    pub rows: Vec<Vec<String>>,
}

impl Table {
    /// A table with these `columns` and no rows.
    #[must_use]
    pub fn new(columns: &[&str]) -> Self {
        Self {
            name: "Numbers".to_string(),
            columns: columns.iter().map(ToString::to_string).collect(),
            rows: Vec::new(),
        }
    }

    fn render(&self) -> String {
        let mut html = String::from("<table class=\"metrics-table\">\n<thead>");
        write_row(&mut html, "th", &self.columns);
        html.push_str("</thead>\n<tbody>\n");
        for row in &self.rows {
            write_row(&mut html, "td", row);
        }
        html.push_str("</tbody>\n</table>");
        html
    }
}

/// Add a row with a `tag` for each of `cells`.
fn write_row(html: &mut String, tag: &str, cells: &[String]) {
    html.push_str("<tr>");
    for cell in cells {
        let _ = write!(html, "<{tag}>{}</{tag}>", escape_html(cell));
    }
    html.push_str("</tr>\n");
}

/// A chart of the report.
#[derive(Debug, Clone, PartialEq)]
pub struct Chart {
    /// The result, as a sentence.
    pub title: String,
    /// What a reader has to know to read it, a paragraph each.
    pub notes: Vec<String>,
    /// What it shows.
    pub body: Body,
    /// What its colors mean. Leave it empty when there is one color.
    pub legend: Vec<LegendEntry>,
    /// Its numbers.
    pub numbers: Table,
}

impl Chart {
    /// A chart that shows `body` and says `title`.
    #[must_use]
    pub fn new(title: impl Into<String>, body: Body) -> Self {
        Self {
            title: title.into(),
            notes: Vec::new(),
            body,
            legend: Vec::new(),
            numbers: Table::default(),
        }
    }

    /// The chart as HTML.
    #[must_use]
    pub fn render(&self) -> String {
        let mut html = format!(
            "<figure class=\"chart{}\">\n<figcaption><h3>{}</h3>",
            // One with many rows may break across two pages, and a drawing may not.
            if matches!(self.body, Body::Rows(_)) {
                " chart-long"
            } else {
                ""
            },
            escape_html(&self.title)
        );
        for note in &self.notes {
            let _ = write!(html, "<p class=\"chart-note\">{}</p>", escape_html(note));
        }
        html.push_str("</figcaption>\n");
        match &self.body {
            Body::Sentence(sentence) => {
                let _ = writeln!(
                    html,
                    "<p class=\"chart-empty\">{}</p>",
                    escape_html(sentence)
                );
            }
            Body::Rows(table) => {
                let _ = writeln!(html, "<div class=\"chart-drawing\">{table}</div>");
            }
            Body::Drawing(drawing) => {
                let _ = writeln!(
                    html,
                    "<div class=\"chart-drawing\"><svg viewBox=\"0 0 {} {}\" role=\"img\" aria-label=\"{}\">\n{}</svg></div>",
                    plot::WIDTH,
                    plot::at(drawing.height),
                    escape_html(&drawing.description),
                    drawing.marks
                );
            }
        }
        if !self.legend.is_empty() {
            html.push_str("<ul class=\"chart-legend\">");
            for entry in &self.legend {
                let _ = write!(
                    html,
                    "<li><span class=\"swatch\" style=\"{}\"></span>{}</li>",
                    entry.sign,
                    escape_html(&entry.name)
                );
            }
            html.push_str("</ul>\n");
        }
        if !self.numbers.rows.is_empty() {
            let _ = writeln!(
                html,
                "<details class=\"chart-numbers\"><summary aria-label=\"{0}: {1}\">{0}</summary>\n{2}\n</details>",
                escape_html(&self.numbers.name),
                escape_html(&self.title),
                self.numbers.render()
            );
        }
        html.push_str("</figure>\n");
        html
    }
}

/// A section of the report that says these `notes`, a paragraph each, before its `charts`. It
/// opens and closes as the others do.
#[must_use]
pub fn section(title: &str, notes: &[String], charts: &[Chart]) -> String {
    let mut about = String::new();
    for note in notes {
        let _ = writeln!(about, "<p class=\"chart-note\">{}</p>", escape_html(note));
    }
    format!(
        "<details class=\"report-section\" open>\n<summary><h2>{}</h2></summary>\n{about}{}</details>\n",
        escape_html(title),
        group(charts)
    )
}

/// These `charts` one below the other, for a section that has more than them.
#[must_use]
pub fn group(charts: &[Chart]) -> String {
    let charts: String = charts.iter().map(Chart::render).collect();
    format!("<div class=\"charts\">\n{charts}</div>\n")
}

/// A card for a number: what it is, the number, and up to a few lines below it.
#[must_use]
pub fn stat_card(label: &str, value: &str, details: &[String]) -> String {
    let mut html = format!(
        "<div class=\"stat-card\">\n    <div class=\"label\">{}</div>\n    <div class=\"value\">{}</div>\n",
        escape_html(label),
        escape_html(value)
    );
    for line in details {
        let _ = writeln!(
            html,
            "    <div class=\"detail\">{}</div>",
            escape_html(line)
        );
    }
    html.push_str("</div>\n");
    html
}

#[cfg(test)]
mod tests;
