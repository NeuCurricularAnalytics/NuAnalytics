//! How often women and men choose the field, year by year.

use super::{award, percent, GraduateYear, Graduates, MEN, WOMEN};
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
    let mut newest = newest.filter(|(_, (women, men))| women.is_some() || men.is_some());
    let Some((year, (&of_women, &of_men))) = newest.next() else {
        let why = "Not available: there is no year with graduates of the field.";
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
    let lines = vec![line(MEN, Color::Men, men), line(WOMEN, Color::Women, women)];
    let drawing = Lines {
        years: years.iter().map(|year| year.year).collect(),
        lines,
        breaks: graduates.breaks(),
        axis: Axis::from_zero(most, |share| format!("{}%", amount(share))),
        reference: None,
        write: percent,
    };
    let mut chart = Chart::new(title(year, of_women, of_men), drawing.draw());
    chart.notes = vec![format!(
        "Of all women who earned one of the school's {} in a year, the part that earned it in this \
         field, and the same for men. {}",
        award(graduates.award_level),
        compared(graduates, year)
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

/// What the newest year shows, unless it says little.
fn title(year: &GraduateYear, of_women: Option<Point>, of_men: Option<Point>) -> String {
    let telling = |point: Option<Point>| point.filter(|point| !point.is_weak);
    let earned = format!("earned a degree in this field in {}", year.year);
    match (telling(of_women), telling(of_men)) {
        (Some(women), Some(men)) => format!(
            "{} of women and {} of men graduates {earned}",
            percent(women.value),
            percent(men.value)
        ),
        (Some(women), None) if of_men.is_none() => {
            format!("{} of women graduates {earned}", percent(women.value))
        }
        (None, Some(men)) if of_women.is_none() => {
            format!("{} of men graduates {earned}", percent(men.value))
        }
        _ => "How often women and men choose the field, by year".to_string(),
    }
}

/// How often one group chose the field for each time another did.
fn times(ratio: f64) -> String {
    if ratio < 0.1 {
        format!("{ratio:.2}")
    } else {
        format!("{ratio:.1}")
    }
}

/// Whether the school has graduates of a group in a year with graduates of the field.
fn has_none_of(year: &GraduateYear, name: &str) -> bool {
    let group = year.group(name);
    group.is_some_and(|group| group.school_count == Some(0))
}

/// The rate of men over that of women in one year, in a sentence. Where so few are expected that
/// it says little, that is what is said, as the title then states nothing either.
fn compared(graduates: &Graduates, year: &GraduateYear) -> String {
    let when = year.year;
    if has_none_of(year, WOMEN) {
        return format!("In {when} no woman graduated from the school.");
    }
    if has_none_of(year, MEN) {
        return format!("In {when} no man graduated from the school.");
    }
    let says_little = |name: &str| {
        let group = year.group(name);
        group.is_some_and(|group| graduates.is_small(year, group))
    };
    if says_little(WOMEN) || says_little(MEN) {
        return format!("The numbers of {when} are too small to compare the two.");
    }
    match year.uptake_men_over_women() {
        None => format!("In {when} no woman graduated in it."),
        // As written, so that nobody is said to choose it 1.0 times as often.
        Some(ratio) if times(ratio) == "1.0" => {
            format!("In {when} men and women chose it about as often.")
        }
        Some(ratio) if ratio > 1.0 => format!(
            "In {when} men chose it {} times as often as women.",
            times(ratio)
        ),
        Some(ratio) if ratio > 0.0 => format!(
            "In {when} women chose it {} times as often as men.",
            times(1.0 / ratio)
        ),
        Some(_) => format!("In {when} no man graduated in it."),
    }
}

/// A line of the table.
fn numbers(year: &GraduateYear) -> Vec<String> {
    let uptake = |name: &str| {
        let uptake = year.group(name).and_then(|group| group.uptake);
        uptake.map_or_else(
            || {
                if has_none_of(year, name) {
                    format!("no {} at the school", name.to_lowercase())
                } else {
                    "no graduates".to_string()
                }
            },
            |share| format!("{share:.2}%"),
        )
    };
    let has_no_women = year.group(WOMEN).is_some_and(|women| women.count == 0);
    let ratio = match year.uptake_men_over_women() {
        Some(ratio) => times(ratio),
        None if has_no_women && !has_none_of(year, WOMEN) => "no women graduates".to_string(),
        None => String::new(),
    };
    vec![year.year.to_string(), uptake(WOMEN), uptake(MEN), ratio]
}
