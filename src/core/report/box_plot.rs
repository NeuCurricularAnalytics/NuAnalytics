//! A box plot of one metric over the plans, as SVG.

use std::fmt::Write as _;

use super::markup::escape_html;
use crate::core::statistics::aggregator::MetricStats;

const WIDTH: f64 = 400.0;
const HEIGHT: f64 = 200.0;
/// Where the plot starts from the left, and the space around its other sides.
const LEFT: f64 = 60.0;
const RIGHT: f64 = 30.0;
const TOP: f64 = 30.0;
const BOTTOM: f64 = 40.0;
/// How high and how wide the plot is.
const PLOT_HEIGHT: f64 = HEIGHT - TOP - BOTTOM;
const PLOT_WIDTH: f64 = WIDTH - LEFT - RIGHT;
/// The box takes half of it.
const BOX: f64 = PLOT_WIDTH / 2.0;
const TEXT: f64 = 12.0;

const LINES: &str = "#424242";
const GRID: &str = "#e0e0e0";
const MEDIAN: &str = "#d32f2f";
/// How many steps the axis has.
const STEPS: u32 = 5;

/// A line, without its end, so that a caller can add to it.
fn line(x1: f64, y1: f64, x2: f64, y2: f64, color: &str, width: f64) -> String {
    format!(
        "<line x1=\"{x1:.1}\" y1=\"{y1:.1}\" x2=\"{x2:.1}\" y2=\"{y2:.1}\" stroke=\"{color}\" stroke-width=\"{width}\""
    )
}

/// The least, the quartiles and the most of a metric, with a diamond at its mean. `label` is
/// below the box, and `title` above the plot.
pub(super) fn box_plot(title: &str, label: &str, stats: &MetricStats) -> String {
    let padding = (stats.max - stats.min) * 0.1;
    // No metric is below 0.
    let low = (stats.min - padding).max(0.0);
    let span = stats.max + padding - low;
    // Every plan can have the same value, as when a degree has one plan.
    let span = if span < f64::EPSILON { 1.0 } else { span };
    let height_of = |value: f64| ((value - low) / span).mul_add(-PLOT_HEIGHT, TOP + PLOT_HEIGHT);

    let mut svg = format!(
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 {WIDTH:.0} {HEIGHT:.0}\" width=\"{WIDTH:.0}\" height=\"{HEIGHT:.0}\">\
         <rect width=\"{WIDTH:.0}\" height=\"{HEIGHT:.0}\" fill=\"white\"/>\
         <text x=\"{:.1}\" y=\"{:.1}\" font-family=\"sans-serif\" font-size=\"{:.0}\" font-weight=\"bold\" text-anchor=\"middle\">{}</text>",
        WIDTH / 2.0,
        TOP / 2.0 + 5.0,
        TEXT + 2.0,
        escape_html(title)
    );
    svg += &axis(low, span, height_of);

    let middle = 0.5f64.mul_add(PLOT_WIDTH, LEFT);
    let (left, right) = (middle - BOX / 2.0, middle + BOX / 2.0);
    let (q1, q3) = (height_of(stats.q1), height_of(stats.q3));
    let (least, most) = (height_of(stats.min), height_of(stats.max));
    let cap = BOX / 3.0;
    for (from, to, end) in [(least, q1, least), (q3, most, most)] {
        svg += &(line(middle, from, middle, to, LINES, 1.5) + "/>");
        svg += &(line(middle - cap, end, middle + cap, end, LINES, 1.5) + "/>");
    }
    let _ = write!(
        svg,
        "<rect x=\"{left:.1}\" y=\"{q3:.1}\" width=\"{BOX:.1}\" height=\"{:.1}\" fill=\"#e3f2fd\" stroke=\"#1976d2\" stroke-width=\"2\"/>",
        (q1 - q3).abs()
    );
    let median = height_of(stats.median);
    svg += &(line(left, median, right, median, MEDIAN, 2.5) + "/>");
    let (mean, size) = (height_of(stats.mean), 4.0);
    let _ = write!(
        svg,
        "<polygon points=\"{middle:.1},{:.1} {:.1},{mean:.1} {middle:.1},{:.1} {:.1},{mean:.1}\" fill=\"#4caf50\" stroke=\"#388e3c\" stroke-width=\"1\"/>",
        mean - size,
        middle + size,
        mean + size,
        middle - size
    );
    let _ = write!(
        svg,
        "<text x=\"{middle:.1}\" y=\"{:.1}\" font-family=\"sans-serif\" font-size=\"{TEXT:.0}\" text-anchor=\"middle\">{}</text></svg>",
        HEIGHT - BOTTOM / 3.0,
        escape_html(label)
    );
    svg
}

/// The axis on the left, its steps, and a line across the plot at all but the first and last.
fn axis(low: f64, span: f64, height_of: impl Fn(f64) -> f64) -> String {
    let mut svg = line(LEFT, TOP, LEFT, TOP + PLOT_HEIGHT, LINES, 1.0) + "/>";
    let step = span / f64::from(STEPS);
    for number in 0..=STEPS {
        let value = f64::from(number).mul_add(step, low);
        let y = height_of(value);
        svg += &(line(LEFT - 5.0, y, LEFT, y, LINES, 1.0) + "/>");
        let _ = write!(
            svg,
            "<text x=\"{:.1}\" y=\"{y:.1}\" font-family=\"sans-serif\" font-size=\"{:.0}\" text-anchor=\"end\" dominant-baseline=\"middle\">{value:.1}</text>",
            LEFT - 8.0,
            TEXT - 2.0
        );
        if number > 0 && number < STEPS {
            svg += &(line(LEFT, y, WIDTH - RIGHT, y, GRID, 1.0) + " stroke-dasharray=\"3,3\"/>");
        }
    }
    svg
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_box_is_between_the_quartiles_and_the_line_at_the_median() {
        let stats = MetricStats {
            min: 0.0,
            max: 100.0,
            mean: 55.0,
            std_dev: 20.0,
            median: 50.0,
            q1: 25.0,
            q3: 75.0,
        };
        // The axis goes from 0 to 110, over 130 units from 160 up to 30.
        let svg = box_plot("A <title>", "A <label>", &stats);
        assert!(
            svg.contains("<rect x=\"137.5\" y=\"71.4\" width=\"155.0\" height=\"59.1\""),
            "{svg}"
        );
        assert!(svg.contains(
            "<line x1=\"137.5\" y1=\"100.9\" x2=\"292.5\" y2=\"100.9\" stroke=\"#d32f2f\""
        ));
        assert!(svg.contains(">110.0</text>"));
        assert!(svg.contains("A &lt;title&gt;") && svg.contains("A &lt;label&gt;"));
    }

    /// Every plan of a degree can have the same longest delay. The ticks were placed by
    /// dividing by the spread, and came out as `y1="NaN"`.
    #[test]
    fn a_metric_with_no_spread_still_gets_an_axis() {
        let same = MetricStats {
            min: 5.0,
            max: 5.0,
            mean: 5.0,
            std_dev: 0.0,
            median: 5.0,
            q1: 5.0,
            q3: 5.0,
        };
        let svg = box_plot("Delay", "Delay", &same);
        assert!(!svg.contains("NaN"), "{svg}");
        assert!(svg.contains(">5.0</text>"), "{svg}");
    }
}
