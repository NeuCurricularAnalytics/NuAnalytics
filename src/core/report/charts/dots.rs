//! A few values for each row, on one axis.

use std::fmt::Write as _;

use super::colors::Color;
use super::plot::{
    at, height_of, rows, Axis, Beside, Reference, ENDS, LABELS, LINE, MUTED, TEXT, WIDTH,
};
use super::{Body, Drawing};
use crate::core::report::markup::escape_html;

/// How a dot looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DotFill {
    /// This color.
    Solid(Color),
    /// Only its edge.
    Hollow(Color),
}

impl DotFill {
    fn attributes(self) -> String {
        match self {
            Self::Solid(color) => {
                format!("fill=\"{}\" stroke=\"#ffffff\"", color.hex())
            }
            Self::Hollow(color) => {
                format!("fill=\"#ffffff\" stroke=\"{}\"", color.hex())
            }
        }
    }

    /// The style of its sign in a legend.
    pub(super) fn style(self) -> String {
        match self {
            Self::Solid(color) => {
                format!("background:{};border-radius:50%;width:12px", color.hex())
            }
            Self::Hollow(color) => {
                format!(
                    "border:2px solid {};border-radius:50%;width:12px",
                    color.hex()
                )
            }
        }
    }
}

/// A value of a row.
#[derive(Debug, Clone, PartialEq)]
pub struct Dot {
    /// Where it is. One beyond the axis is an arrow at its end.
    pub value: f64,
    /// How it looks.
    pub fill: DotFill,
    /// What it is, for hover and for who cannot see it.
    pub says: String,
}

/// A row of [`Dots`].
#[derive(Debug, Clone, PartialEq)]
pub struct DotRow {
    /// What it is of.
    pub name: String,
    /// Whether it is a part of the row above, to be set in.
    pub is_part: bool,
    /// Its values, joined by a line, or why there are none.
    pub dots: Result<Vec<Dot>, String>,
    /// What to write after it.
    pub end: String,
}

/// Rows of dots on one axis.
#[derive(Debug, Clone, PartialEq)]
pub struct Dots {
    /// The rows, from the top.
    pub rows: Vec<DotRow>,
    /// The scale they share.
    pub axis: Axis,
    /// A value to compare them with.
    pub reference: Option<Reference>,
}

const ROW: f64 = 26.0;
/// The space a part of the row above is set in by.
const SET_IN: f64 = 12.0;

impl Dots {
    /// The dots as a drawing.
    #[must_use]
    pub fn draw(&self) -> Body {
        let (left, right) = (LABELS, WIDTH - ENDS);
        // Two lines of text above the plot, where the axis and the reference both say something.
        let lines = if self.reference.is_some() { 2.0 } else { 1.0 };
        let top = f64::mul_add(lines, LINE, 4.0);
        let bottom = top + height_of(self.rows.len(), ROW);
        let mut marks = self.axis.draw(left, right, top, bottom);
        if let Some(reference) = &self.reference {
            let x = self.axis.place(reference.value, left, right);
            marks += &reference.draw((x, top - 2.0), (x, bottom));
            marks += &reference.name_at(x, TEXT * 0.8, left, right);
        }
        let (dots, mut said) = rows(
            &self.rows,
            (top, ROW),
            |row| Beside {
                name: &row.name,
                set_in: if row.is_part { SET_IN } else { 0.0 },
                end: &row.end,
            },
            |row, y| {
                let dots = row.dots.as_ref().map_err(String::as_str)?;
                let says: Vec<&str> = dots.iter().map(|dot| dot.says.as_str()).collect();
                Ok((self.row(dots, y, left, right), says.join(", ")))
            },
        );
        marks += &dots;
        if let Some(reference) = &self.reference {
            said.push(format!("A line marks {}", reference.says));
        }
        Body::Drawing(Drawing {
            height: bottom + 2.0,
            marks,
            description: said.join(". "),
        })
    }

    /// The dots of a row on the line that joins them.
    fn row(&self, dots: &[Dot], y: f64, left: f64, right: f64) -> String {
        let mut marks = String::new();
        let places: Vec<f64> = dots
            .iter()
            .map(|dot| self.axis.place(dot.value, left, right))
            .collect();
        let from = places.iter().copied().fold(f64::INFINITY, f64::min);
        let to = places.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        if to > from {
            let _ = writeln!(
                marks,
                "<line x1=\"{0}\" y1=\"{1}\" x2=\"{2}\" y2=\"{1}\" stroke=\"{3}\" stroke-width=\"1.5\"/>",
                at(from),
                at(y),
                at(to),
                MUTED
            );
        }
        for (dot, x) in dots.iter().zip(places) {
            let shape = if self.axis.holds(dot.value) {
                format!("<circle cx=\"{}\" cy=\"{}\" r=\"6\"", at(x), at(y))
            } else {
                format!("<path d=\"M{} {}l10 7l-10 7z\"", at(x - 6.0), at(y - 7.0))
            };
            let _ = writeln!(
                marks,
                "<g><title>{}</title>{shape} {} stroke-width=\"2\"/></g>",
                escape_html(&dot.says),
                dot.fill.attributes()
            );
        }
        marks
    }
}
