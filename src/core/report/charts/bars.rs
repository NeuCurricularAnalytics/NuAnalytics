//! One amount for each row, from 0.

use std::fmt::Write as _;

use super::colors::Color;
use super::plot::{at, missing, row_end, row_label, Axis, ENDS, LABELS, LINE, WIDTH};
use super::segments::described;
use super::{Body, Drawing};
use crate::core::report::markup::escape_html;

/// A row of [`Bars`].
#[derive(Debug, Clone, PartialEq)]
pub struct Bar {
    /// What it is of.
    pub name: String,
    /// Its amount, or why there is none.
    pub value: Result<f64, String>,
    /// A second amount, a part of the first, drawn inside it.
    pub inside: Option<f64>,
    /// What to write after it.
    pub end: String,
    /// What it is, for hover and for who cannot see it.
    pub says: String,
}

/// One bar for each row, on one axis from 0.
#[derive(Debug, Clone, PartialEq)]
pub struct Bars {
    /// The rows, from the top.
    pub rows: Vec<Bar>,
    /// The scale they share.
    pub axis: Axis,
    /// Their color. The amount inside is drawn in it too, on a light one of the whole.
    pub color: Color,
}

const BAR: f64 = 16.0;
const ROW: f64 = 26.0;

impl Bars {
    /// The bars as a drawing.
    #[must_use]
    pub fn draw(&self) -> Body {
        let (left, right) = (LABELS, WIDTH - ENDS);
        let top = if self.axis.has_ticks() {
            LINE + 4.0
        } else {
            2.0
        };
        let mut bottom = top;
        for _ in &self.rows {
            bottom += ROW;
        }
        let mut marks = self.axis.draw(left, right, top, bottom);
        let mut said = Vec::new();
        for (row, place) in self.rows.iter().zip(0_u32..) {
            let y = f64::from(place).mul_add(ROW, top + ROW / 2.0);
            marks += &row_label(y, &row.name);
            match &row.value {
                Ok(value) => {
                    let _ = write!(marks, "<g><title>{}</title>", escape_html(&row.says));
                    let whole = if row.inside.is_some() { 0.3 } else { 1.0 };
                    marks += &self.bar(*value, y, BAR, whole);
                    if let Some(inside) = row.inside {
                        marks += &self.bar(inside.min(*value), y, BAR * 0.6, 1.0);
                    }
                    marks += "</g>\n";
                    said.push(described(&row.name, &row.says));
                }
                Err(why) => {
                    marks += &missing(y, why);
                    said.push(described(&row.name, &format!("not available, {why}")));
                }
            }
            if !row.end.is_empty() {
                marks += &row_end(y, &row.end);
            }
        }
        Body::Drawing(Drawing {
            height: bottom + 2.0,
            marks,
            description: said.join(". "),
        })
    }

    /// A bar of `value`, square where it starts and round where it ends. None for 0.
    fn bar(&self, value: f64, y: f64, height: f64, opacity: f64) -> String {
        if value <= 0.0 {
            return String::new();
        }
        let left = LABELS;
        let width = (self.axis.place(value, left, WIDTH - ENDS) - left).max(1.0);
        let round = (width / 2.0).min(4.0);
        format!(
            "<path d=\"M{x} {top}h{straight}q{round} 0 {round} {round}v{side}q0 {round} -{round} {round}h-{straight}z\" fill=\"{color}\" fill-opacity=\"{opacity}\"/>",
            x = at(left),
            top = at(y - height / 2.0),
            straight = at(width - round),
            round = at(round),
            side = at(2.0f64.mul_add(-round, height)),
            color = self.color.hex(),
        )
    }
}
