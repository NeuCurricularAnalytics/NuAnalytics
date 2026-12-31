//! A table with a bar in each row, for more rows than a drawing should have: a page can break
//! between them, and a long name takes a second line.

use std::fmt::Write as _;

use super::plot::{at, Axis};
use super::segments::{bar, Segment};
use super::Body;
use crate::core::report::markup::escape_html;

/// A row of a [`Ledger`].
#[derive(Debug, Clone, PartialEq)]
pub struct LedgerRow {
    /// What it is of.
    pub name: String,
    /// A remark below the name. Empty for none.
    pub remark: String,
    /// Its amount, as text.
    pub amount: String,
    /// Its parts, on the scale all rows share.
    pub parts: Vec<Segment>,
}

/// Rows under one heading.
#[derive(Debug, Clone, PartialEq)]
pub struct LedgerGroup {
    /// The heading.
    pub name: String,
    /// The rows, from the top.
    pub rows: Vec<LedgerRow>,
}

/// Groups of rows, each with a name, an amount and a bar of parts.
#[derive(Debug, Clone, PartialEq)]
pub struct Ledger {
    /// What the names, the amounts and the bars are.
    pub columns: [String; 3],
    /// The groups, from the top.
    pub groups: Vec<LedgerGroup>,
    /// With more rows than this it is closed at first.
    pub most_open: usize,
}

/// The size of a bar and the space around it. It is as wide as its column on the page.
const PLOT: f64 = 420.0;
const HEIGHT: f64 = 18.0;
const BAR: f64 = 12.0;
/// The most characters of a name.
const MOST_LETTERS: usize = 100;

impl Ledger {
    /// The table.
    #[must_use]
    pub fn draw(&self) -> Body {
        let rows = || self.groups.iter().flat_map(|group| &group.rows);
        let lengths = rows().map(|row| row.parts.iter().map(|part| part.value).sum());
        let axis = Axis::whole(lengths.fold(0.0, f64::max));
        let mut html = String::from("<table class=\"chart-ledger\">\n<thead><tr>");
        for column in &self.columns {
            let _ = write!(html, "<th scope=\"col\">{}</th>", escape_html(column));
        }
        html.push_str("</tr></thead>\n");
        for group in &self.groups {
            let _ = writeln!(
                html,
                "<tbody>\n<tr class=\"group\"><th colspan=\"3\" scope=\"rowgroup\">{}</th></tr>",
                escape_html(&group.name)
            );
            for row in &group.rows {
                html += &row.draw(&axis);
            }
            html.push_str("</tbody>\n");
        }
        html.push_str("</table>\n");
        let count = rows().count();
        if count > self.most_open {
            html = format!(
                "<details class=\"chart-numbers\"><summary>All {count} rows</summary>\n{html}</details>\n"
            );
        }
        Body::Rows(html)
    }
}

impl LedgerRow {
    fn draw(&self, axis: &Axis) -> String {
        let remark = if self.remark.is_empty() {
            String::new()
        } else {
            format!(
                "<span class=\"remark\">{}</span>",
                escape_html(&self.remark)
            )
        };
        let shown = self.parts.iter().filter(|part| part.value > 0.0);
        let says: Vec<&str> = shown.map(|part| part.says.as_str()).collect();
        let drawing = if says.is_empty() {
            String::new()
        } else {
            format!(
                "<svg viewBox=\"0 0 {} {}\" preserveAspectRatio=\"none\" role=\"img\" aria-label=\"{}\">{}</svg>",
                at(PLOT),
                at(HEIGHT),
                escape_html(&says.join(", ")),
                bar(&self.parts, axis, (0.0, PLOT), HEIGHT / 2.0, BAR)
            )
        };
        format!(
            "<tr><td>{}{remark}</td><td class=\"amount\">{}</td><td>{drawing}</td></tr>\n",
            named(&self.name),
            escape_html(&self.amount)
        )
    }
}

/// The name of a row, or the words of it that have room. All of it shows on hover.
fn named(name: &str) -> String {
    let Some((end, _)) = name.char_indices().nth(MOST_LETTERS) else {
        return escape_html(name);
    };
    let start = &name[..end];
    let start = start.rsplit_once(' ').map_or(start, |(words, _)| words);
    format!(
        "<span title=\"{}\">{}…</span>",
        escape_html(name),
        escape_html(start)
    )
}
