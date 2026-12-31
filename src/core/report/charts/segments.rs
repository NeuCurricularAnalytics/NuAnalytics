//! One whole in parts, or several rows of them on one scale.

use std::fmt::Write as _;

use super::colors::Color;
use super::plot::{
    at, missing, row_end, row_label, width_of, Axis, Reference, ENDS, LABELS, LINE, TEXT, WIDTH,
};
use super::{Body, Drawing};
use crate::core::report::markup::escape_html;

/// How a part of a bar looks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fill {
    /// This color.
    Solid(Color),
    /// Only its edge, for what is missing or cannot be used.
    Outline,
}

impl Fill {
    /// The style of its square in a legend.
    pub(super) fn style(self) -> String {
        match self {
            Self::Solid(color) => format!("background:{}", color.hex()),
            Self::Outline => "border:1.5px dashed #7d8791".to_string(),
        }
    }

    fn attributes(self) -> String {
        match self {
            Self::Solid(color) => format!("fill=\"{}\"", color.hex()),
            Self::Outline => {
                "fill=\"none\" stroke=\"#7d8791\" stroke-width=\"1.5\" stroke-dasharray=\"4 3\""
                    .to_string()
            }
        }
    }

    fn ink(self) -> &'static str {
        match self {
            Self::Solid(color) => color.ink(),
            Self::Outline => "#333333",
        }
    }
}

/// A part of a bar.
#[derive(Debug, Clone, PartialEq)]
pub struct Segment {
    /// Its size. One of 0 is not drawn.
    pub value: f64,
    /// How it looks.
    pub fill: Fill,
    /// What to write in it, where there is room.
    pub label: String,
    /// What it is, for hover and for who cannot see it: name and amount.
    pub says: String,
}

/// A bar of parts.
#[derive(Debug, Clone, PartialEq)]
pub struct SegmentedRow {
    /// What the bar is of. Empty for a chart of one bar.
    pub name: String,
    /// Its parts, or why there are none to show.
    pub parts: Result<Vec<Segment>, String>,
    /// What to write after it.
    pub end: String,
}

/// Rows of parts on one axis.
#[derive(Debug, Clone, PartialEq)]
pub struct SegmentedBars {
    /// The rows, from the top.
    pub rows: Vec<SegmentedRow>,
    /// The scale they share.
    pub axis: Axis,
    /// A value to compare all of them with.
    pub reference: Option<Reference>,
}

const BAR: f64 = 24.0;
const ROW: f64 = 34.0;
/// The space between two parts, in the color of the page.
const GAP: f64 = 2.0;

impl SegmentedBars {
    /// The bars as a drawing.
    #[must_use]
    pub fn draw(&self) -> Body {
        let has_names = self.rows.iter().any(|row| !row.name.is_empty());
        let has_ends = self.rows.iter().any(|row| !row.end.is_empty());
        let left = if has_names { LABELS } else { 0.0 };
        let right = if has_ends { WIDTH - ENDS } else { WIDTH };
        // The steps of the axis and the name of the reference each take a line above the bars.
        let above = u8::from(self.axis.has_ticks()) + u8::from(self.reference.is_some());
        let top = f64::from(above).mul_add(LINE, 4.0);
        let mut bottom = top;
        for _ in &self.rows {
            bottom += ROW;
        }
        let mut marks = self.axis.draw(left, right, top, bottom);
        let mut said = Vec::new();
        for (row, place) in self.rows.iter().zip(0_u32..) {
            let y = f64::from(place).mul_add(ROW, top + ROW / 2.0);
            if !row.name.is_empty() {
                marks += &row_label(y, &row.name);
            }
            match &row.parts {
                Ok(parts) => {
                    let line = self.reference.as_ref();
                    let line = line.map(|line| self.axis.place(line.value, left, right));
                    marks += &bar(parts, &self.axis, (left, right), (y, BAR), line);
                    let parts = parts.iter().filter(|part| part.value > 0.0);
                    let parts: Vec<&str> = parts.map(|part| part.says.as_str()).collect();
                    said.push(described(&row.name, &parts.join(", ")));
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
        if let Some(reference) = &self.reference {
            let x = self.axis.place(reference.value, left, right);
            marks += &reference.draw((x, top - 2.0), (x, bottom));
            marks += &reference.name_at(x, TEXT * 0.8, left, right);
        }
        Body::Drawing(Drawing {
            height: bottom + 2.0,
            marks,
            description: said.join(". "),
        })
    }
}

/// The `parts` one after the other on an `axis` that spans `plot`, with their middle and height
/// as in `row`. No label is where a `line` crosses the bar.
pub(super) fn bar(
    parts: &[Segment],
    axis: &Axis,
    plot: (f64, f64),
    row: (f64, f64),
    line: Option<f64>,
) -> String {
    let (y, height) = row;
    let mut marks = String::new();
    let mut sum = 0.0;
    for part in parts.iter().filter(|part| part.value > 0.0) {
        let from = axis.place(sum, plot.0, plot.1);
        sum += part.value;
        let to = axis.place(sum, plot.0, plot.1);
        // A part too small for the gap is a line all the same.
        let width = (to - from - GAP).max(1.0);
        let _ = write!(
            marks,
            "<g><title>{}</title><rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" rx=\"3\" {}/>",
            escape_html(&part.says),
            at(from),
            at(y - height / 2.0),
            at(width),
            at(height),
            part.fill.attributes()
        );
        let room = width_of(&part.label) + 12.0;
        let place = label_place((from, from + width), room, line);
        if let Some(middle) = place.filter(|_| !part.label.is_empty()) {
            marks += &super::plot::text(
                middle,
                y,
                super::plot::Anchor::Middle,
                part.fill.ink(),
                &part.label,
            );
        }
        marks += "</g>\n";
    }
    marks
}

/// The middle of a label that takes `room` in a part of a bar: that of the part, or of the larger
/// side of a `line` that would cross the label. `None` where there is no room.
fn label_place((from, to): (f64, f64), room: f64, line: Option<f64>) -> Option<f64> {
    let middle = f64::midpoint(from, to);
    let (from, to) = match line {
        Some(line) if (line - middle).abs() < room / 2.0 && from < line && line < to => {
            if line - from > to - line {
                (from, line)
            } else {
                (line, to)
            }
        }
        _ => (from, to),
    };
    (room <= to - from).then(|| f64::midpoint(from, to))
}

/// What a row shows, in words.
pub(super) fn described(name: &str, says: &str) -> String {
    if name.is_empty() {
        says.to_string()
    } else {
        format!("{name}: {says}")
    }
}
