//! How the whole degree divides.

use super::{elective_note, whole, NO_CREDITS, NO_MAJOR};
use crate::core::degree::document_metrics::DocumentMetrics;
use crate::core::report::charts::{
    amount, percent, Axis, Body, Chart, Color, Fill, LegendEntry, Segment, SegmentedBars,
    SegmentedRow, Table,
};

/// One bar with the parts of the degree in a fixed order, so that two reports compare side by
/// side.
pub fn chart(metrics: &DocumentMetrics) -> Chart {
    let Some(parts) = &metrics.credit_composition else {
        let title = "How the degree's credits divide";
        return Chart::new(title, Body::Sentence(NO_CREDITS.to_string()));
    };
    let solid = Fill::Solid;
    let mut shown = vec![
        (
            "Major required",
            parts.major_required,
            solid(Color::MajorRequired),
        ),
        (
            "Major elective",
            parts.major_elective,
            solid(Color::MajorElective),
        ),
        (
            "Other elective",
            parts.other_elective,
            solid(Color::OtherElective),
        ),
        (
            "Other required",
            parts.other_required,
            solid(Color::OtherRequired),
        ),
    ];
    // What rounding leaves is not something the document lacks.
    let is_whole = parts.not_modeled < 0.0005;
    if !is_whole {
        shown.push(("Not modeled", parts.not_modeled, Fill::Outline));
    }
    let credits = |share: f64| amount(share * metrics.degree_credits());
    let segments = shown.iter().map(|(name, share, fill)| Segment {
        value: *share,
        fill: *fill,
        label: percent(*share),
        says: format!("{name}: {} credits, {}", credits(*share), percent(*share)),
    });
    let bars = SegmentedBars {
        rows: vec![SegmentedRow {
            name: String::new(),
            parts: Ok(segments.collect()),
            end: String::new(),
        }],
        axis: Axis::whole(1.0),
        reference: None,
    };
    let mut chart = Chart::new(
        title(metrics, parts.major_required, parts.major_elective),
        bars.draw(),
    );
    chart.notes = vec![format!("{} {}", whole(metrics), elective_note(metrics))];
    if metrics.major_credits <= 0.0 {
        chart.notes.push(format!(
            "{NO_MAJOR}, so all of the degree counts as outside the major."
        ));
    }
    if !is_whole {
        chart.notes.push(format!(
            "The requirements lay out {} credits less than the degree states. One or two can come \
             from how a choice is counted. More means that the document leaves something out.",
            credits(parts.not_modeled)
        ));
    }
    let legend = shown.iter();
    chart.legend = legend
        .map(|(name, share, fill)| LegendEntry::new(*fill, format!("{name}: {}", percent(*share))))
        .collect();
    chart.numbers = Table::new(&["Part", "Credits", "Share"]);
    let rows = shown.iter();
    chart.numbers.rows = rows
        .map(|(name, share, _)| vec![(*name).to_string(), credits(*share), percent(*share)])
        .collect();
    chart
}

/// What the bar shows, in a sentence.
fn title(metrics: &DocumentMetrics, required: f64, elective: f64) -> String {
    if metrics.major_credits <= 0.0 {
        return "How the degree's credits divide".to_string();
    }
    format!(
        "The major takes {} of the degree for required courses and {} for electives",
        percent(required),
        percent(elective)
    )
}
