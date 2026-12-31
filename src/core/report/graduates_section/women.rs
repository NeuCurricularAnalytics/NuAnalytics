//! How well women are represented in the field, year by year.

use super::{people, percent, Graduates, WOMEN};
use crate::core::report::charts::{
    amount, Axis, Body, Chart, Color, DotFill, LegendEntry, Line, Lines, Point, Reference, Table,
};

/// The normalized share at which a group is as common in the field as in the school.
const PARITY: f64 = 50.0;

/// The normalized percentage of women in every year, with a line where the field is like its
/// school.
pub fn chart(graduates: &Graduates) -> Chart {
    let years = &graduates.years;
    let of = |year: &super::GraduateYear| {
        let women = year.group(WOMEN)?;
        Some(Point {
            value: women.normalized?,
            is_weak: graduates.is_small(year, women),
        })
    };
    let points: Vec<Option<Point>> = years.iter().map(of).collect();
    let newest = years.iter().zip(&points).rev();
    let newest = newest.filter_map(|(year, point)| Some((year.year, (*point)?)));
    let Some((year, last)) = newest.into_iter().next() else {
        let why = "Not available: there is no year with graduates of the field and women among \
                   the school's.";
        return Chart::new("Women's representation", Body::Sentence(why.to_string()));
    };
    let known = points.iter().flatten();
    let has_weak = known.clone().any(|point| point.is_weak);
    let most = known.map(|point| point.value).fold(PARITY, f64::max);
    let lines = Lines {
        years: years.iter().map(|year| year.year).collect(),
        lines: vec![Line {
            name: "Normalized % women".to_string(),
            color: Color::Women,
            points,
        }],
        breaks: graduates.breaks(),
        axis: Axis::from_zero(most, |share| format!("{}%", amount(share))),
        reference: Some(Reference {
            value: PARITY,
            says: "50%: as in the school".to_string(),
        }),
        write: percent,
    };
    let mut chart = Chart::new(
        if last.is_weak {
            "Women's representation by year (50% matches the school)".to_string()
        } else {
            format!(
                "Women's representation: {} in {year} (50% matches the school)",
                percent(last.value)
            )
        },
        lines.draw(),
    );
    chart.notes = vec![
        "This is the normalized percentage of women, which takes out how many women the school \
         has. At 50% women are as common among this field's graduates as among all of the \
         school's. Below that they are underrepresented. It is an index and not a share, so it can \
         pass 100%."
            .to_string(),
    ];
    chart.notes.extend(graduates.about_breaks());
    if has_weak {
        chart.legend = vec![
            LegendEntry::of_dot(DotFill::Solid(Color::Women), "Normalized % women"),
            LegendEntry::of_dot(DotFill::Hollow(Color::Women), graduates.weak_says("women")),
        ];
    }
    chart.numbers = Table::new(&[
        "Year",
        "Women in the field",
        "Women in the school",
        "Normalized",
    ]);
    chart.numbers.rows = years
        .iter()
        .map(|year| {
            let women = year.group(WOMEN);
            let none = || "no graduates".to_string();
            let field = women.map_or_else(none, |of| {
                format!(
                    "{} ({} of {})",
                    percent(of.share),
                    people(of.count),
                    people(year.total)
                )
            });
            let share = |share: Option<f64>| share.map_or_else(String::new, percent);
            vec![
                year.year.to_string(),
                field,
                share(women.and_then(|of| of.school_share)),
                share(women.and_then(|of| of.normalized)),
            ]
        })
        .collect();
    chart
}
