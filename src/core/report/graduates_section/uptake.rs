//! How often women and men choose the field, year by year.

use super::{percent, GraduateYear, Graduates, MEN, WOMEN};
use crate::core::report::charts::{
    amount, Axis, Body, Chart, Color, DotFill, LegendEntry, Line, Lines, Point, Table,
};

/// The part of all women graduates, and of all men, that earned a degree in the field, in every
/// year. Unlike a share it grows when both groups grow.
pub fn chart(graduates: &Graduates) -> Chart {
    let years = &graduates.years;
    let points = |name: &str| {
        let of = |year: &GraduateYear| {
            let group = year.group(name)?;
            Some(Point {
                value: group.uptake?,
                is_weak: graduates.is_small(year, group),
            })
        };
        years.iter().map(of).collect::<Vec<_>>()
    };
    let (women, men) = (points(WOMEN), points(MEN));
    let newest = years.iter().zip(women.iter().zip(&men)).rev();
    let mut newest = newest.filter_map(|(year, (women, men))| Some((year, (*women)?, (*men)?)));
    let Some((year, of_women, of_men)) = newest.next() else {
        let why = "Not available: there is no year with graduates of the field and both women and \
                   men among the school's.";
        return Chart::new(
            "How often women and men choose the field",
            Body::Sentence(why.to_string()),
        );
    };
    let known = women.iter().chain(&men).flatten();
    let has_weak = known.clone().any(|point| point.is_weak);
    let most = known.map(|point| point.value).fold(0.0, f64::max);
    let line = |name: &str, color: Color, points: Vec<Option<Point>>| Line {
        name: name.to_string(),
        color,
        points,
    };
    let mut lines = vec![line(MEN, Color::Men, men), line(WOMEN, Color::Women, women)];
    // The upper one first, as its values are written above it.
    if of_women.value > of_men.value {
        lines.reverse();
    }
    let drawing = Lines {
        years: years.iter().map(|year| year.year).collect(),
        lines,
        breaks: graduates.breaks(),
        axis: Axis::from_zero(most, |share| format!("{}%", amount(share))),
        reference: None,
        write: percent,
    };
    let mut chart = Chart::new(
        format!(
            "{} of women and {} of men graduates earned a degree in this field in {}",
            percent(of_women.value),
            percent(of_men.value),
            year.year
        ),
        drawing.draw(),
    );
    chart.notes = vec![format!(
        "Of all women who graduated from the school in a year, the part that did so in this field, \
         and the same for men. {}",
        compared(year)
    )];
    chart.notes.extend(graduates.about_breaks());
    chart.legend = vec![
        LegendEntry::of_dot(DotFill::Solid(Color::Women), WOMEN),
        LegendEntry::of_dot(DotFill::Solid(Color::Men), MEN),
    ];
    if has_weak {
        let says = graduates.weak_says("graduates");
        chart
            .legend
            .push(LegendEntry::of_dot(DotFill::Hollow(Color::AllElse), says));
    }
    chart.numbers = Table::new(&["Year", WOMEN, MEN, "Men's rate over women's"]);
    chart.numbers.rows = years.iter().map(numbers).collect();
    chart
}

/// The rate of men over that of women in one year, in a sentence.
fn compared(year: &GraduateYear) -> String {
    match year.uptake_ratio_men_women {
        None => format!("In {} no woman graduated in it.", year.year),
        Some(ratio) if ratio >= 1.0 => format!(
            "In {} men chose it {ratio:.1} times as often as women.",
            year.year
        ),
        // Worked out again, as one over a rounded number can be far off.
        Some(ratio) if ratio > 0.0 => format!(
            "In {} women chose it {:.1} times as often as men.",
            year.year,
            women_over_men(year).unwrap_or(1.0 / ratio)
        ),
        Some(_) => format!("In {} no man graduated in it.", year.year),
    }
}

/// The rate of women over that of men, from the numbers of people.
#[allow(clippy::cast_precision_loss)] // No school has so many graduates.
fn women_over_men(year: &GraduateYear) -> Option<f64> {
    let rate = |name: &str| {
        let group = year.group(name)?;
        let of_school = group.school_count.filter(|count| *count > 0)?;
        Some(group.count as f64 / of_school as f64)
    };
    Some(rate(WOMEN)? / rate(MEN).filter(|rate| *rate > 0.0)?)
}

/// A line of the table.
fn numbers(year: &GraduateYear) -> Vec<String> {
    let uptake = |name: &str| {
        let uptake = year.group(name).and_then(|group| group.uptake);
        uptake.map(|share| format!("{share:.2}%"))
    };
    let (women, men) = (uptake(WOMEN), uptake(MEN));
    let ratio = match year.uptake_ratio_men_women {
        Some(ratio) => format!("{ratio:.1}"),
        None if women.is_some() => "no women graduates".to_string(),
        None => String::new(),
    };
    let none = || "no graduates".to_string();
    vec![
        year.year.to_string(),
        women.unwrap_or_else(none),
        men.unwrap_or_else(none),
        ratio,
    ]
}
