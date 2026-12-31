//! Values over years.

use std::fmt::Write as _;

use super::colors::Color;
use super::plot::{at, text, Anchor, Axis, Reference, INK, LINE, MUTED, WIDTH};
use super::{Body, Drawing};
use crate::core::report::markup::escape_html;

/// The value of a line in one year.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    /// The value.
    pub value: f64,
    /// Whether it says little, which makes it hollow.
    pub is_weak: bool,
}

/// A line of [`Lines`].
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    /// What it is of.
    pub name: String,
    /// Its color.
    pub color: Color,
    /// Its value in each of the years, or `None` where there is none. The line has a gap there.
    pub points: Vec<Option<Point>>,
}

/// Lines over the same years.
#[derive(Debug, Clone)]
pub struct Lines {
    /// The years, in order.
    pub years: Vec<i32>,
    /// The lines. In each year the value of the upper one is written above it, and those of the
    /// others below them.
    pub lines: Vec<Line>,
    /// The years from which on something else is counted, with what. No line goes across.
    pub breaks: Vec<(i32, String)>,
    /// The scale they share, which goes up.
    pub axis: Axis,
    /// A value to compare them with.
    pub reference: Option<Reference>,
    /// Puts a value into words.
    pub write: fn(f64) -> String,
}

/// A point where it is drawn.
struct Placed {
    x: f64,
    y: f64,
    point: Point,
    /// Whether no line is above it in its year.
    is_upper: bool,
}

const HEIGHT: f64 = 220.0;
const LEFT: f64 = 56.0;
/// The space for the names after the lines.
const NAMES: f64 = 190.0;
/// How far below the plot the years are: a value can be written below a point at its bottom.
const YEARS: f64 = 34.0;
/// With more years than this the values are not written at the points.
const MOST_WRITTEN: usize = 12;

impl Lines {
    /// The lines as a drawing.
    #[must_use]
    pub fn draw(&self) -> Body {
        let (left, right) = (LEFT, WIDTH - NAMES);
        // What a break is says so above the plot.
        let above = if self.breaks.is_empty() { 1.0 } else { 2.0 };
        let top = f64::mul_add(above, LINE, 8.0);
        let bottom = top + HEIGHT;
        let mut marks = self.axis.draw_up(left, right, top, bottom);
        for (year, number) in self.years.iter().zip(0..) {
            let (x, y) = (self.place(number, left, right), bottom + YEARS);
            marks += &text(x, y, Anchor::Middle, MUTED, &year.to_string());
        }
        let mut said = Vec::new();
        for (year, what) in &self.breaks {
            let Some(number) = self.years.iter().position(|own| own == year) else {
                continue;
            };
            let number = u32::try_from(number).unwrap_or(u32::MAX);
            // Between that year and the one before.
            let x = f64::midpoint(
                self.place(number.saturating_sub(1), left, right),
                self.place(number, left, right),
            );
            let line = Reference {
                value: 0.0,
                says: what.clone(),
            };
            marks += &line.draw((x, top - 2.0), (x, bottom));
            marks += &line.name_at(x, LINE * 0.6, left, right);
            said.push(format!("{what} from {year}"));
        }
        if let Some(reference) = &self.reference {
            let y = self.axis.place(reference.value, bottom, top);
            marks += &reference.draw((left, y), (right, y));
            marks += &text(right + 8.0, y, Anchor::Start, MUTED, &reference.says);
            said.push(format!("A line marks {}", reference.says));
        }
        // The highest value of each year.
        let highest = (0..self.years.len()).map(|year| {
            let values = self.lines.iter().filter_map(|line| line.points.get(year));
            values
                .flatten()
                .map(|point| point.value)
                .fold(f64::MIN, f64::max)
        });
        let highest: Vec<f64> = highest.collect();
        let mut names = Vec::new();
        for (order, line) in self.lines.iter().enumerate() {
            let points = line.points.iter().zip(0_u32..);
            let points: Vec<Option<Placed>> = points
                .map(|(point, year)| {
                    let point = (*point)?;
                    let y = self.axis.place(point.value, bottom, top);
                    let before = self.lines[..order].iter();
                    let mut before = before.filter_map(|line| line.points.get(year as usize));
                    // Of two at the same height, the first is the upper one.
                    let is_first =
                        !before.any(|other| other.is_some_and(|o| o.value >= point.value));
                    let is_upper = is_first && point.value >= highest[year as usize];
                    let x = self.place(year, left, right);
                    Some(Placed {
                        x,
                        y,
                        point,
                        is_upper,
                    })
                })
                .collect();
            marks += &self.line(line, &points);
            if let Some(last) = points.iter().rev().flatten().next() {
                names.push((last.x, last.y, line.name.as_str()));
            }
            let values = self.years.iter().zip(&line.points).map(|(year, point)| {
                let value =
                    point.map_or_else(|| "not available".to_string(), |of| (self.write)(of.value));
                format!("{value} in {year}")
            });
            let values: Vec<String> = values.collect();
            said.push(format!("{}: {}", line.name, values.join(", ")));
        }
        // A name is at the end of its line, so that no color has to be told from another.
        if self.lines.len() > 1 {
            names.sort_by(|a, b| a.1.total_cmp(&b.1));
            // Two that would be on each other move apart by half each.
            for place in 1..names.len() {
                let short = LINE - (names[place].1 - names[place - 1].1);
                if short > 0.0 {
                    names[place - 1].1 -= short / 2.0;
                    names[place].1 += short / 2.0;
                }
            }
            for (x, y, name) in names {
                marks += &text(x + 14.0, y, Anchor::Start, INK, name);
            }
        }
        Body::Drawing(Drawing {
            height: bottom + YEARS + LINE,
            marks,
            description: said.join(". "),
        })
    }

    /// Where the year with this number is, in a plot from `left` to `right`.
    fn place(&self, year: u32, left: f64, right: f64) -> f64 {
        let steps = u32::try_from(self.years.len().saturating_sub(1)).unwrap_or(u32::MAX);
        if steps == 0 {
            return f64::midpoint(left, right);
        }
        (f64::from(year) / f64::from(steps)).mul_add(right - left - 32.0, left + 16.0)
    }

    /// One line through its `points`, with a gap where there is none and at a break.
    fn line(&self, line: &Line, points: &[Option<Placed>]) -> String {
        let mut marks = String::new();
        let color = line.color.hex();
        let mut joined: Vec<String> = Vec::new();
        let finish = |joined: &mut Vec<String>, marks: &mut String| {
            if joined.len() > 1 {
                let _ = writeln!(
                    marks,
                    "<polyline points=\"{}\" fill=\"none\" stroke=\"{color}\" stroke-width=\"2\" stroke-linejoin=\"round\" stroke-linecap=\"round\"/>",
                    joined.join(" ")
                );
            }
            joined.clear();
        };
        for (point, year) in points.iter().zip(&self.years) {
            if self.breaks.iter().any(|(from, _)| from == year) {
                finish(&mut joined, &mut marks);
            }
            match point {
                Some(Placed { x, y, .. }) => joined.push(format!("{},{}", at(*x), at(*y))),
                None => finish(&mut joined, &mut marks),
            }
        }
        finish(&mut joined, &mut marks);
        for (point, year) in points.iter().zip(&self.years) {
            let Some(Placed {
                x,
                y,
                point,
                is_upper,
            }) = point
            else {
                continue;
            };
            let (fill, edge) = if point.is_weak {
                ("#ffffff", color)
            } else {
                (color, "#ffffff")
            };
            let says = (self.write)(point.value);
            let _ = writeln!(
                marks,
                "<g><title>{}, {year}: {}</title><circle cx=\"{x}\" cy=\"{y}\" r=\"5\" fill=\"{fill}\" stroke=\"{edge}\" stroke-width=\"2\"/><circle cx=\"{x}\" cy=\"{y}\" r=\"12\" fill=\"#ffffff\" fill-opacity=\"0\"/></g>",
                escape_html(&line.name),
                escape_html(&says),
                x = at(*x),
                y = at(*y),
            );
            if self.years.len() <= MOST_WRITTEN {
                let beside = if *is_upper { -14.0 } else { 15.0 };
                marks += &text(*x, y + beside, Anchor::Middle, INK, &says);
            }
        }
        marks
    }
}
