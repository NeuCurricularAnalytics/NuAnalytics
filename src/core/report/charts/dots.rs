//! One value for each row, on an axis that need not start at 0.

use std::fmt::Write as _;

use super::colors::Color;
use super::plot::{
    at, missing, row_end, row_label, Axis, Reference, ENDS, LABELS, LINE, TEXT, WIDTH,
};
use super::segments::described;
use super::{Body, Drawing};
use crate::core::report::markup::escape_html;

/// A row of [`Dots`].
#[derive(Debug, Clone, PartialEq)]
pub struct Dot {
    /// What it is of.
    pub name: String,
    /// Its value, or why there is none.
    pub value: Result<f64, String>,
    /// What to write after it.
    pub end: String,
    /// What it is, for hover and for who cannot see it.
    pub says: String,
}

/// One dot for each row, on one axis.
#[derive(Debug, Clone, PartialEq)]
pub struct Dots {
    /// The rows, from the top.
    pub rows: Vec<Dot>,
    /// The scale they share.
    pub axis: Axis,
    /// A value to compare them with. Each dot has a line to it.
    pub reference: Option<Reference>,
    /// Their color.
    pub color: Color,
}

const ROW: f64 = 26.0;

impl Dots {
    /// The dots as a drawing.
    #[must_use]
    pub fn draw(&self) -> Body {
        let (left, right) = (LABELS, WIDTH - ENDS);
        // Two lines of text above the plot, where the axis and the reference both say something.
        let top = if self.reference.is_some() {
            2.0 * LINE
        } else {
            LINE
        } + 4.0;
        let mut bottom = top;
        for _ in &self.rows {
            bottom += ROW;
        }
        let mut marks = self.axis.draw(left, right, top, bottom);
        if let Some(reference) = &self.reference {
            let x = self.axis.place(reference.value, left, right);
            marks += &reference.draw((x, top - 2.0), (x, bottom));
            marks += &reference.name_at(x, TEXT * 0.8, left, right);
        }
        let mut said = Vec::new();
        for (row, place) in self.rows.iter().zip(0_u32..) {
            let y = f64::from(place).mul_add(ROW, top + ROW / 2.0);
            marks += &row_label(y, &row.name);
            match &row.value {
                Ok(value) => {
                    let x = self.axis.place(*value, left, right);
                    let _ = write!(marks, "<g><title>{}</title>", escape_html(&row.says));
                    if let Some(reference) = &self.reference {
                        let from = self.axis.place(reference.value, left, right);
                        let _ = write!(
                            marks,
                            "<line x1=\"{0}\" y1=\"{1}\" x2=\"{2}\" y2=\"{1}\" stroke=\"{3}\" stroke-width=\"2\" stroke-opacity=\"0.4\"/>",
                            at(from), at(y), at(x), self.color.hex()
                        );
                    }
                    let _ = writeln!(
                        marks,
                        "<circle cx=\"{}\" cy=\"{}\" r=\"6\" fill=\"{}\" stroke=\"#ffffff\" stroke-width=\"2\"/></g>",
                        at(x), at(y), self.color.hex()
                    );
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
