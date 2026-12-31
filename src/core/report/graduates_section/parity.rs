//! How each racial and ethnic group is represented, with the underrepresented ones together.

use super::{
    graduates_in_words, people, short, GraduateGroup, GraduateYear, Graduates, MEN, WOMEN,
};
use crate::core::report::charts::{
    and, Axis, Chart, Color, Dot, DotFill, DotRow, Dots, LegendEntry, Reference, Table,
};

const COLOR: Color = Color::Delay;

/// The end of the axis. A ratio of 0 is common in a small program, so the axis has it, and is not
/// a logarithm.
const MOST: f64 = 2.0;

/// A ratio, as text.
fn ratio(value: f64) -> String {
    format!("{value:.2}")
}

/// What a row of the pooled group is called.
fn pooled_name(group: &GraduateGroup) -> String {
    format!("{}, pooled", group.group)
}

/// The ratio of each group's share of the field to its share of the school, in the newest year.
pub fn chart(graduates: &Graduates) -> Option<Chart> {
    let latest = graduates.latest()?;
    let groups = latest.groups.iter();
    let groups = groups.filter(|of| of.group != WOMEN && of.group != MEN);
    let (pooled, single): (Vec<_>, Vec<_>) = groups.partition(|of| of.is_pooled);
    let (parts, others): (Vec<_>, Vec<_>) = single
        .into_iter()
        .partition(|of| graduates.urm_groups.contains(&of.group));
    // The pooled one, those it adds up, and the rest.
    let rows: Vec<(&GraduateGroup, bool)> = pooled
        .iter()
        .map(|of| (*of, false))
        .chain(parts.iter().map(|of| (*of, true)))
        .chain(others.iter().map(|of| (*of, false)))
        .collect();
    let dots = Dots {
        rows: rows
            .iter()
            .map(|(of, is_part)| row(graduates, latest, of, *is_part))
            .collect(),
        axis: Axis::from_zero(MOST, |value| format!("{value:.1}")),
        reference: Some(Reference {
            value: 1.0,
            says: "1.0: as in the school".to_string(),
        }),
    };
    let telling = pooled.first().filter(|of| !graduates.is_small(latest, of));
    let title = telling.and_then(|of| of.ratio).map_or_else(
        || {
            format!(
                "How each group is represented, compared with the school ({})",
                latest.year
            )
        },
        |value| {
            format!(
                "URM graduates are represented at {} of the school's rate ({})",
                ratio(value),
                latest.year
            )
        },
    );
    let mut chart = Chart::new(title, dots.draw());
    let names: Vec<&str> = graduates.urm_groups.iter().map(String::as_str).collect();
    chart.notes = vec![format!(
        "The ratio is a group's share of this field's graduates over its share of all of the \
         school's. URM, the underrepresented minorities, adds up {}. Nonresident graduates and \
         those of unknown race count in the totals and are not part of it.",
        and(&names)
    )];
    if rows.iter().any(|(of, _)| graduates.is_small(latest, of)) {
        chart.legend = vec![
            LegendEntry::of_dot(DotFill::Solid(COLOR), "Ratio"),
            LegendEntry::of_dot(DotFill::Hollow(COLOR), graduates.weak_says("graduates")),
        ];
    }
    chart.numbers = Table::new(&[
        "Group",
        "Year",
        "In the field",
        "Expected at the school's rate",
        "Ratio",
    ]);
    let newest = rows.iter().map(|(of, _)| {
        let name = if of.is_pooled {
            pooled_name(of)
        } else {
            of.group.clone()
        };
        line(name, latest, of)
    });
    let earlier = graduates
        .years
        .iter()
        .rev()
        .filter(|year| year.year < latest.year);
    let earlier = earlier.filter_map(|year| {
        let of = year.groups.iter().find(|of| of.is_pooled)?;
        Some(line(pooled_name(of), year, of))
    });
    chart.numbers.rows = newest.chain(earlier).collect();
    Some(chart)
}

fn row(graduates: &Graduates, year: &GraduateYear, of: &GraduateGroup, is_part: bool) -> DotRow {
    let dots = of.ratio.map(|value| {
        let fill = if graduates.is_small(year, of) {
            DotFill::Hollow(COLOR)
        } else {
            DotFill::Solid(COLOR)
        };
        let expected = year.expected(of).unwrap_or_default();
        vec![Dot {
            value,
            fill,
            says: format!(
                "{}, {expected:.1} expected at the school's rate, ratio {}",
                graduates_in_words(of.count),
                ratio(value)
            ),
        }]
    });
    DotRow {
        name: if of.is_pooled {
            pooled_name(of)
        } else {
            short(&of.group)
        },
        is_part,
        dots: dots.ok_or_else(|| "the school has no graduates of this group".to_string()),
        end: of.ratio.map_or_else(String::new, ratio),
    }
}

/// A line of the table.
fn line(name: String, year: &GraduateYear, of: &GraduateGroup) -> Vec<String> {
    let expected = year.expected(of);
    vec![
        name,
        year.year.to_string(),
        people(of.count),
        expected.map_or_else(String::new, |expected| format!("{expected:.1}")),
        of.ratio.map_or_else(|| "not available".to_string(), ratio),
    ]
}
