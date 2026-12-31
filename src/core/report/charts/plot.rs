//! What the drawings have in common: sizes, text, axes and reference lines.

use std::fmt::Write as _;

use crate::core::report::markup::escape_html;

/// The width of every drawing.
pub const WIDTH: f64 = 860.0;

/// The width of the column with the names of the rows, and of the one with their values.
pub const LABELS: f64 = 230.0;
pub const ENDS: f64 = 150.0;

/// The size of text, and the space for a line of it.
pub const TEXT: f64 = 13.0;
pub const LINE: f64 = 18.0;

/// The color of text that says a name or a value, and of what explains.
pub const INK: &str = "#333333";
pub const MUTED: &str = "#666666";
const GRID: &str = "#e3e6ea";

/// A coordinate, with as many digits as can be seen.
pub fn at(value: f64) -> String {
    let rounded = format!("{value:.1}");
    rounded.strip_suffix(".0").map_or_else(
        || rounded.clone(),
        |whole| if whole == "-0" { "0" } else { whole }.to_string(),
    )
}

/// An amount as text: `22`, `8.5`, `31.25`, `1,204`. Credits are given to two decimals, so what
/// is written adds up.
#[must_use]
pub fn amount(value: f64) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    let text = format!("{:.2}", rounded.abs());
    let (whole, decimals) = text.split_once('.').unwrap_or((&text, ""));
    let decimals = decimals.trim_end_matches('0');
    let mut grouped = String::new();
    for (place, digit) in whole.chars().enumerate() {
        if place > 0 && (whole.len() - place) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    let sign = if rounded < 0.0 { "-" } else { "" };
    if decimals.is_empty() {
        format!("{sign}{grouped}")
    } else {
        format!("{sign}{grouped}.{decimals}")
    }
}

/// A share of 1 as text: `36.7%`. One too small for that is said to be there.
#[must_use]
pub fn percent(share: f64) -> String {
    of_hundred(share * 100.0)
}

/// [`percent`] of a share that is given in percent.
#[must_use]
pub fn of_hundred(percent: f64) -> String {
    if percent > 0.0 && percent < 0.05 {
        return "under 0.1%".to_string();
    }
    format!("{percent:.1}%")
}

/// About how wide `text` is: a little more than a sans-serif font takes.
pub fn width_of(text: &str) -> f64 {
    let ems = text.chars().map(|letter| match letter {
        'i' | 'j' | 'l' | 't' | 'f' | 'r' | 'I' | '.' | ',' | ' ' | '|' | '(' | ')' | '\''
        | '/' | '-' => 0.36,
        'w' => 0.76,
        'm' | 'M' | 'W' | '%' | '@' => 0.95,
        'A'..='Z' | '&' => 0.72,
        letter if letter.is_ascii() => 0.58,
        _ => 1.0,
    });
    ems.sum::<f64>() * TEXT
}

/// `text`, or as much of its start as is no wider than `width`.
pub fn fitted(text: &str, width: f64) -> String {
    if width_of(text) <= width {
        return text.to_string();
    }
    let mut start = String::new();
    for letter in text.chars() {
        start.push(letter);
        if width_of(&start) + TEXT > width {
            start.pop();
            break;
        }
    }
    format!("{}…", start.trim_end())
}

/// Where text stands to its position.
#[derive(Debug, Clone, Copy)]
pub enum Anchor {
    Start,
    Middle,
    End,
}

/// A line of text with its middle at height `y`.
pub fn text(x: f64, y: f64, anchor: Anchor, color: &str, text: &str) -> String {
    let anchor = match anchor {
        Anchor::Start => "start",
        Anchor::Middle => "middle",
        Anchor::End => "end",
    };
    format!(
        "<text x=\"{}\" y=\"{}\" text-anchor=\"{anchor}\" dominant-baseline=\"central\" font-size=\"{TEXT}\" fill=\"{color}\">{}</text>\n",
        at(x),
        at(y),
        escape_html(text)
    )
}

/// The name of a row, `set_in` from the left and cut where the column ends. All of it shows on
/// hover.
fn row_label(y: f64, set_in: f64, name: &str) -> String {
    let short = fitted(name, LABELS - 8.0 - set_in);
    let line = text(set_in, y, Anchor::Start, INK, &short);
    if short == name {
        line
    } else {
        format!("<g><title>{}</title>{line}</g>\n", escape_html(name))
    }
}

/// What is beside the plot of a row.
pub(super) struct Beside<'a> {
    /// Its name.
    pub name: &'a str,
    /// How far that is set in.
    pub set_in: f64,
    /// What is written after the plot.
    pub end: &'a str,
}

/// Rows from `top` on, `height` each, and what each shows in words. `draw` gives the marks of a
/// row, with its middle at a height, and the words for them, or why there is nothing to draw.
pub(super) fn rows<'r, R>(
    rows: &'r [R],
    (top, height): (f64, f64),
    beside: impl Fn(&'r R) -> Beside<'r>,
    draw: impl Fn(&'r R, f64) -> Result<(String, String), &'r str>,
) -> (String, Vec<String>) {
    let mut marks = String::new();
    let mut said = Vec::new();
    for (row, place) in rows.iter().zip(0_u32..) {
        let y = f64::from(place).mul_add(height, top + height / 2.0);
        let Beside { name, set_in, end } = beside(row);
        if !name.is_empty() {
            marks += &row_label(y, set_in, name);
        }
        let says = match draw(row, y) {
            Ok((drawn, says)) => {
                marks += &drawn;
                says
            }
            Err(why) => {
                marks += &missing(y, why);
                format!("not available, {why}")
            }
        };
        if !end.is_empty() {
            marks += &row_end(y, end);
        }
        let parts = [&says, end].into_iter().filter(|part| !part.is_empty());
        let says = parts.collect::<Vec<_>>().join(", ");
        said.push(if name.is_empty() {
            says
        } else {
            format!("{name}: {says}")
        });
    }
    (marks, said)
}

/// How high `count` rows are together.
pub fn height_of(count: usize, row: f64) -> f64 {
    f64::from(u32::try_from(count).unwrap_or(u32::MAX)) * row
}

/// The value of a row, after its plot.
fn row_end(y: f64, value: &str) -> String {
    text(WIDTH, y, Anchor::End, INK, value)
}

/// What to say in the plot of a row that has no value.
fn missing(y: f64, why: &str) -> String {
    let why = format!("not available: {why}");
    let why = fitted(&why, WIDTH - LABELS);
    // A white edge, as lines of the plot go through it.
    let line = text(LABELS, y, Anchor::Start, MUTED, &why);
    format!("<g stroke=\"#ffffff\" stroke-width=\"5\" paint-order=\"stroke\">{line}</g>\n")
}

/// A horizontal axis across the plot, from `low` to `high`.
#[derive(Debug, Clone, PartialEq)]
pub struct Axis {
    low: f64,
    high: f64,
    /// Where there is a line, and what it says.
    ticks: Vec<(f64, String)>,
}

impl Axis {
    /// From 0 to at least `most`, with round steps that `write` puts into words.
    #[must_use]
    pub fn from_zero(most: f64, write: impl Fn(f64) -> String) -> Self {
        Self::between(0.0, most, write)
    }

    /// From at most `low` to at least `high`, with round steps that `write` puts into words.
    #[must_use]
    pub fn between(low: f64, high: f64, write: impl Fn(f64) -> String) -> Self {
        let high = if high > low { high } else { low + 1.0 };
        let step = round_step((high - low) / 4.0);
        let first = (low / step + 1e-9).floor();
        let last = (high / step - 1e-9).ceil();
        // There are no more than seven.
        let numbers = (0..8).map(|number| first + f64::from(number));
        let values = numbers.take_while(|number| *number < last + 0.5);
        let values = values.map(|number| number * step);
        Self {
            low: first * step,
            high: last * step,
            ticks: values.map(|value| (value, write(value))).collect(),
        }
    }

    /// As far below 0 as above it, and at least to `far`, with round steps on both sides.
    #[must_use]
    pub fn around_zero(far: f64, write: impl Fn(f64) -> String) -> Self {
        let far = if far > 0.0 { far } else { 1.0 };
        let step = round_step(far / 2.0);
        let count = (far / step - 1e-9).ceil();
        // Two on a side, or three where the last step is a little short.
        let numbers = (0..9).map(|number| f64::from(number) - count);
        let values = numbers.take_while(|number| *number < count + 0.5);
        let values = values.map(|number| number * step);
        Self {
            low: -count * step,
            high: count * step,
            ticks: values.map(|value| (value, write(value))).collect(),
        }
    }

    /// From `low`, which is below 0, to at least `far`, with round steps from 0 on.
    #[must_use]
    pub fn from_least(low: f64, far: f64, write: impl Fn(f64) -> String) -> Self {
        let step = round_step(far.max(f64::EPSILON) / 3.0);
        let count = (far / step - 1e-9).ceil();
        // There are no more than eight.
        let numbers = (0..9)
            .map(f64::from)
            .take_while(|number| *number < count + 0.5);
        let values = std::iter::once(low).chain(numbers.map(|number| number * step));
        Self {
            low,
            high: count * step,
            ticks: values.map(|value| (value, write(value))).collect(),
        }
    }

    /// From 0 to `whole` exactly, with no steps: for bars that are parts of a whole.
    #[must_use]
    pub const fn whole(whole: f64) -> Self {
        Self {
            low: 0.0,
            high: whole,
            ticks: Vec::new(),
        }
    }

    /// From 0% to 100% of `whole`.
    #[must_use]
    pub fn percent(whole: f64) -> Self {
        let ticks = [0.0, 25.0, 50.0, 75.0, 100.0];
        Self {
            ticks: ticks.map(|p| (whole * p / 100.0, format!("{p}%"))).to_vec(),
            ..Self::whole(whole)
        }
    }

    /// Where `value` is on it, in a plot from `left` to `right`. What is not on the axis is at
    /// its end.
    pub(super) fn place(&self, value: f64, left: f64, right: f64) -> f64 {
        let span = self.high - self.low;
        let share = if span > 0.0 {
            ((value - self.low) / span).clamp(0.0, 1.0)
        } else {
            0.0
        };
        share.mul_add(right - left, left)
    }

    /// Whether `value` is on it.
    pub(super) fn holds(&self, value: f64) -> bool {
        (self.low..=self.high).contains(&value)
    }

    /// Whether it has steps to write.
    pub(super) const fn has_ticks(&self) -> bool {
        !self.ticks.is_empty()
    }

    /// The steps as lines from `top` to `bottom`, with what they say above.
    pub(super) fn draw(&self, left: f64, right: f64, top: f64, bottom: f64) -> String {
        let mut marks = String::new();
        for (value, says) in &self.ticks {
            let x = self.place(*value, left, right);
            let _ = writeln!(
                marks,
                "<line x1=\"{0}\" y1=\"{1}\" x2=\"{0}\" y2=\"{2}\" stroke=\"{GRID}\"/>",
                at(x),
                at(top),
                at(bottom)
            );
            // The first one stays on the page where the plot starts at its edge.
            let middle = x.max(width_of(says) / 2.0);
            marks += &text(
                middle,
                TEXT.mul_add(-0.75, top),
                Anchor::Middle,
                MUTED,
                says,
            );
        }
        marks
    }

    /// The steps as lines across a plot from `left` to `right`, for an axis that goes up.
    pub(super) fn draw_up(&self, left: f64, right: f64, top: f64, bottom: f64) -> String {
        let mut marks = String::new();
        for (value, says) in &self.ticks {
            let y = self.place(*value, bottom, top);
            let _ = writeln!(
                marks,
                "<line x1=\"{1}\" y1=\"{0}\" x2=\"{2}\" y2=\"{0}\" stroke=\"{GRID}\"/>",
                at(y),
                at(left),
                at(right)
            );
            marks += &text(left - 8.0, y, Anchor::End, MUTED, says);
        }
        marks
    }
}

/// The smallest of 1, 2 or 5 times a power of ten that is at least `step`.
fn round_step(step: f64) -> f64 {
    let power = 10_f64.powf(step.log10().floor());
    let step = [1.0, 2.0, 5.0]
        .map(|times| times * power)
        .into_iter()
        .find(|s| *s >= step * 0.999);
    step.unwrap_or(10.0 * power)
}

/// A value to compare with, as a dashed line.
#[derive(Debug, Clone, PartialEq)]
pub struct Reference {
    /// Where it is on the axis.
    pub value: f64,
    /// Its name and number.
    pub says: String,
}

impl Reference {
    /// The line from one point to another.
    pub(super) fn draw(&self, from: (f64, f64), to: (f64, f64)) -> String {
        format!(
            "<line x1=\"{}\" y1=\"{}\" x2=\"{}\" y2=\"{}\" stroke=\"{MUTED}\" stroke-width=\"1.5\" stroke-dasharray=\"6 4\"><title>{}</title></line>\n",
            at(from.0),
            at(from.1),
            at(to.0),
            at(to.1),
            escape_html(&self.says)
        )
    }

    /// What it says, above a line that goes up at `x`, and inside the plot.
    pub(super) fn name_at(&self, x: f64, y: f64, left: f64, right: f64) -> String {
        let half = width_of(&self.says) / 2.0;
        let x = x.clamp(left + half, (right - half).max(left + half));
        text(x, y, Anchor::Middle, INK, &self.says)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_have_no_more_digits_than_they_need() {
        let said = [22.0, 8.5, 1204.0, 0.0, -0.004, -3.25, 1_234_567.891, 99.996];
        assert_eq!(
            said.map(amount),
            [
                "22",
                "8.5",
                "1,204",
                "0",
                "0",
                "-3.25",
                "1,234,567.89",
                "100"
            ]
        );
        assert_eq!(
            [0.0, 0.0004, 0.0005, 0.367, 1.0].map(percent),
            ["0.0%", "under 0.1%", "0.1%", "36.7%", "100.0%"]
        );
    }

    #[test]
    fn an_axis_has_round_steps_and_holds_all_there_is() {
        let steps = |axis: &Axis| {
            axis.ticks
                .iter()
                .map(|(value, _)| *value)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            steps(&Axis::from_zero(17.0, amount)),
            [0.0, 5.0, 10.0, 15.0, 20.0]
        );
        assert_eq!(
            steps(&Axis::from_zero(20.0, amount)),
            [0.0, 5.0, 10.0, 15.0, 20.0]
        );
        assert_eq!(
            steps(&Axis::between(-38.0, 38.0, amount)),
            [-40.0, -20.0, 0.0, 20.0, 40.0]
        );
        // One side is a mirror of the other.
        assert_eq!(
            steps(&Axis::around_zero(38.0, amount)),
            [-40.0, -20.0, 0.0, 20.0, 40.0]
        );
        assert_eq!(
            steps(&Axis::around_zero(12.0, amount)),
            [-20.0, -10.0, 0.0, 10.0, 20.0]
        );
        assert_eq!(
            steps(&Axis::around_zero(0.0, amount)),
            [-1.0, -0.5, 0.0, 0.5, 1.0]
        );
        // A step can be a little short of half, and then there are three.
        assert_eq!(steps(&Axis::around_zero(40.03, amount)).len(), 7);
        // Nothing to show is an axis all the same.
        assert_eq!(steps(&Axis::from_zero(0.0, amount)), [0.0, 0.5, 1.0]);
        assert_eq!(
            steps(&Axis::from_least(-1.0, 1.9, amount)),
            [-1.0, 0.0, 1.0, 2.0]
        );
        assert_eq!(
            steps(&Axis::from_least(-1.0, 31.0, amount)),
            [-1.0, 0.0, 20.0, 40.0]
        );
        let axis = Axis::percent(80.0);
        assert_eq!(axis.place(20.0, 100.0, 500.0), 200.0);
        assert_eq!(axis.place(900.0, 100.0, 500.0), 500.0, "at the end");
        assert_eq!(Axis::whole(0.0).place(3.0, 100.0, 500.0), 100.0);
    }

    #[test]
    fn a_long_name_is_cut_and_said_in_full_on_hover() {
        let long = "A requirement with a name that goes on & on and says very little";
        let label = row_label(10.0, 0.0, long);
        assert!(label.contains("<title>A requirement with a name that goes on &amp; on"));
        assert!(label.contains("…</text>"));
        assert!(!row_label(10.0, 0.0, "Capstone").contains("<title>"));
        assert!(width_of(&fitted(long, 100.0)) <= 100.0);
    }
}
