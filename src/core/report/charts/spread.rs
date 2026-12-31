//! How far values lie from their mean, a row for each metric.

use std::fmt::Write as _;

use super::colors::Color;
use super::plot::{at, ink, missing, muted, row_end, row_label, Axis, ENDS, LABELS, LINE, WIDTH};
use super::segments::described;
use super::{Body, Drawing};
use crate::core::report::markup::escape_html;

/// The values of one metric, each as its difference from their mean.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spread {
    /// The least and the most.
    pub range: (f64, f64),
    /// First quartile, median and third quartile. `None` where they are not known.
    pub quartiles: Option<(f64, f64, f64)>,
}

/// A row of [`Spreads`].
#[derive(Debug, Clone, PartialEq)]
pub struct SpreadRow {
    /// The metric.
    pub name: String,
    /// Its values, or why there are none.
    pub value: Result<Spread, String>,
    /// What to write after it.
    pub end: String,
    /// What it is, for hover and for who cannot see it.
    pub says: String,
}

/// Box plots on their side, on one axis that is as long on both sides of the mean.
#[derive(Debug, Clone)]
pub struct Spreads {
    /// The rows, from the top.
    pub rows: Vec<SpreadRow>,
    /// Puts a difference from the mean into words.
    pub write: fn(f64) -> String,
}

const ROW: f64 = 38.0;
const BOX: f64 = 20.0;
const CAP: f64 = 10.0;

impl Spreads {
    /// The rows as a drawing.
    #[must_use]
    pub fn draw(&self) -> Body {
        let (left, right) = (LABELS, WIDTH - ENDS);
        let known = self.rows.iter().filter_map(|row| row.value.as_ref().ok());
        let far = known.map(|value| value.range.0.abs().max(value.range.1.abs()));
        let far = far.fold(0.0, f64::max);
        let axis = Axis::around_zero(far, self.write);
        let top = LINE + 4.0;
        let mut bottom = top;
        for _ in &self.rows {
            bottom += ROW;
        }
        let mut marks = axis.draw(left, right, top, bottom);
        let mut said = Vec::new();
        for (row, place) in self.rows.iter().zip(0_u32..) {
            let y = f64::from(place).mul_add(ROW, top + ROW / 2.0);
            marks += &row_label(y, &row.name);
            match &row.value {
                Ok(value) => {
                    let _ = write!(marks, "<g><title>{}</title>", escape_html(&row.says));
                    marks += &value.draw(y, |value| axis.place(value, left, right));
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
}

impl Spread {
    /// A line over the range with an end on both sides, the box of the quartiles on it, and a
    /// thick line at the median, or at the mean where the quartiles are not known.
    fn draw(&self, y: f64, place: impl Fn(f64) -> f64) -> String {
        let color = Color::Delay.hex();
        let line = |x1: f64, x2: f64, half: f64, color: &str, width: f64| {
            format!(
                "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{color}\" stroke-width=\"{width}\"/>",
                at(x1),
                at(y - half),
                at(x2),
                at(y + half)
            )
        };
        let (low, high) = (place(self.range.0), place(self.range.1));
        let mut marks = String::new();
        // Nothing to hover over but thin lines needs more room than they take.
        let _ = write!(
            marks,
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{BOX}\" fill=\"#ffffff\" fill-opacity=\"0\"/>",
            at(low - 4.0),
            at(y - BOX / 2.0),
            at(high - low + 8.0)
        );
        if high - low >= 0.1 {
            marks += &line(low, high, 0.0, muted(), 1.5);
            for end in [low, high] {
                marks += &line(end, end, CAP / 2.0, muted(), 1.5);
            }
        }
        let middle = self.quartiles.map_or(0.0, |(_, median, _)| median);
        if let Some((from, _, to)) = self.quartiles {
            let (from, to) = (place(from), place(to));
            if to - from >= 0.1 {
                let _ = write!(
                    marks,
                    "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{BOX}\" rx=\"3\" fill=\"{color}\"/>",
                    at(from),
                    at(y - BOX / 2.0),
                    at(to - from)
                );
            }
        }
        // Light under dark, to be seen on the box and beside it.
        let middle = place(middle);
        marks += &line(middle, middle, BOX / 2.0, "#ffffff", 5.0);
        marks += &line(middle, middle, BOX / 2.0, ink(), 2.5);
        marks
    }
}
