//! Values over years.

use std::fmt::Write as _;

use super::colors::Color;
use super::plot::{at, muted, text, Anchor, Axis, Reference, LINE, WIDTH};
use super::{Body, Drawing};
use crate::core::report::markup::escape_html;

/// A line of [`Lines`].
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// What it is of.
    pub name: String,
    /// Its color.
    pub color: Color,
    /// Its value in each of the years, or `None` where there is none. The line has a gap there.
    pub values: Vec<Option<f64>>,
}

/// Lines over the same years.
#[derive(Debug, Clone)]
pub struct Lines {
    /// The years, in order.
    pub years: Vec<i32>,
    /// The lines.
    pub lines: Vec<Line>,
    /// The scale they share, which goes up.
    pub axis: Axis,
    /// A value to compare them with.
    pub reference: Option<Reference>,
    /// Puts a value into words.
    pub write: fn(f64) -> String,
}

const HEIGHT: f64 = 220.0;
const LEFT: f64 = 56.0;
/// The space for the names after the lines.
const NAMES: f64 = 150.0;

impl Lines {
    /// The lines as a drawing.
    #[must_use]
    pub fn draw(&self) -> Body {
        let (left, right) = (LEFT, WIDTH - NAMES);
        let (top, bottom) = (LINE, LINE + HEIGHT);
        let steps = u32::try_from(self.years.len().saturating_sub(1)).unwrap_or(u32::MAX);
        let place = |year: u32| {
            if steps == 0 {
                f64::midpoint(left, right)
            } else {
                (f64::from(year) / f64::from(steps)).mul_add(right - left - 16.0, left + 8.0)
            }
        };
        let mut marks = self.axis.draw_up(left, right, top, bottom);
        for (year, number) in self.years.iter().zip(0..) {
            let (x, y) = (place(number), LINE.mul_add(0.8, bottom));
            marks += &text(x, y, Anchor::Middle, muted(), &year.to_string());
        }
        if let Some(reference) = &self.reference {
            let y = self.axis.place(reference.value, bottom, top);
            marks += &reference.draw((left, y), (right, y));
            marks += &text(right + 8.0, y, Anchor::Start, muted(), &reference.says);
        }
        let mut said = Vec::new();
        for line in &self.lines {
            let points = line.values.iter().zip(0_u32..);
            let points: Vec<Option<(f64, f64, f64)>> = points
                .map(|(value, year)| {
                    let value = (*value)?;
                    Some((place(year), self.axis.place(value, bottom, top), value))
                })
                .collect();
            marks += &self.line(line, &points);
            let values = self.years.iter().zip(&line.values).map(|(year, value)| {
                let value = value.map_or_else(|| "not available".to_string(), self.write);
                format!("{value} in {year}")
            });
            let values: Vec<String> = values.collect();
            said.push(format!("{}: {}", line.name, values.join(", ")));
        }
        Body::Drawing(Drawing {
            height: LINE.mul_add(2.0, bottom),
            marks,
            description: said.join(". "),
        })
    }

    /// One line through its `points`, where each has a place and a value.
    fn line(&self, line: &Line, points: &[Option<(f64, f64, f64)>]) -> String {
        let mut marks = String::new();
        let color = line.color.hex();
        for joined in points.split(Option::is_none) {
            let path: Vec<String> = joined
                .iter()
                .flatten()
                .map(|(x, y, _)| format!("{},{}", at(*x), at(*y)))
                .collect();
            if path.len() > 1 {
                let _ = writeln!(
                    marks,
                    "<polyline points=\"{}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"2\" stroke-linejoin=\"round\" stroke-linecap=\"round\"/>",
                    path.join(" ")
                );
            }
        }
        for (point, year) in points.iter().zip(&self.years) {
            if let Some((x, y, value)) = point {
                let _ = writeln!(
                    marks,
                    "<g><title>{}, {year}: {}</title><circle cx=\"{x}\" cy=\"{y}\" r=\"4\" fill=\"{color}\" stroke=\"#ffffff\" stroke-width=\"2\"/><circle cx=\"{x}\" cy=\"{y}\" r=\"12\" fill=\"#ffffff\" fill-opacity=\"0\"/></g>",
                    escape_html(&line.name),
                    escape_html(&(self.write)(*value)),
                    x = at(*x),
                    y = at(*y),
                );
            }
        }
        marks
    }
}
