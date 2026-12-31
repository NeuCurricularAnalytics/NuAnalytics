//! Each group's share of the field's graduates beside its share of the whole school's.

use super::{
    award, graduates_in_words, people, percent, short, GraduateGroup, GraduateYear, Graduates,
    WOMEN,
};
use crate::core::report::charts::{
    amount, Axis, Chart, Color, Dot, DotFill, DotRow, Dots, LegendEntry, Table,
};

const FIELD: DotFill = DotFill::Solid(Color::Delay);
const SCHOOL: DotFill = DotFill::Solid(Color::School);

/// One row for each group of the newest year, a dot for the field and one for the school.
pub fn chart(graduates: &Graduates) -> Option<Chart> {
    let latest = graduates.latest()?;
    let shown: Vec<&GraduateGroup> = latest.groups.iter().filter(|of| !of.is_pooled).collect();
    let shares = shown
        .iter()
        .flat_map(|of| [Some(of.share), of.school_share]);
    let most = shares.flatten().fold(0.0, f64::max);
    let dots = Dots {
        rows: shown.iter().map(|of| row(of)).collect(),
        axis: Axis::from_zero(most, |share| format!("{}%", amount(share))),
        reference: None,
    };
    let mut chart = Chart::new(title(graduates, latest), dots.draw());
    chart.notes = vec![
        "The farther apart the two dots, the less the group's part of this field is like its part \
         of the school."
            .to_string(),
    ];
    if graduates.has_few(latest) {
        chart.notes.push(format!(
            "The field had {}, so one more or less would move its dots far.",
            graduates_in_words(latest.total)
        ));
    }
    chart.legend = vec![
        LegendEntry::of_dot(
            FIELD,
            format!("This field ({})", graduates_in_words(latest.total)),
        ),
        LegendEntry::of_dot(
            SCHOOL,
            format!(
                "Whole school, {} ({})",
                award(graduates.award_level),
                people(latest.school_total)
            ),
        ),
    ];
    chart.numbers = counts(graduates, latest);
    Some(chart)
}

fn title(graduates: &Graduates, latest: &GraduateYear) -> String {
    let women = latest.group(WOMEN).filter(|_| !graduates.has_few(latest));
    women
        .and_then(|women| Some((women.share, women.school_share?)))
        .map_or_else(
            || format!("Who graduated in {}, compared with the school", latest.year),
            |(field, school)| {
                format!(
                    "Women are {} of this field's graduates and {} of the school's ({})",
                    percent(field),
                    percent(school),
                    latest.year
                )
            },
        )
}

fn row(of: &GraduateGroup) -> DotRow {
    let mut dots = Vec::new();
    // The field last, so that it is on top where both are in one place.
    if let Some(school) = of.school_share {
        dots.push(Dot {
            value: school,
            fill: SCHOOL,
            says: format!(
                "Whole school: {}, {}",
                percent(school),
                people(of.school_count.unwrap_or_default())
            ),
        });
    }
    dots.push(Dot {
        value: of.share,
        fill: FIELD,
        says: format!("This field: {}, {}", percent(of.share), people(of.count)),
    });
    let school = of
        .school_share
        .map_or_else(|| "not known".to_string(), percent);
    DotRow {
        name: short(&of.group),
        is_part: false,
        dots: Ok(dots),
        end: format!("{} / {school}", percent(of.share)),
    }
}

/// How many of each group there were in every year, and in the school in the newest one.
fn counts(graduates: &Graduates, latest: &GraduateYear) -> Table {
    let mut columns = vec!["Group".to_string()];
    columns.extend(graduates.years.iter().map(|year| year.year.to_string()));
    columns.push(format!("School, {}", latest.year));
    let of = |count: i64, share: f64| format!("{} ({})", people(count), percent(share));
    let rows = latest.groups.iter().map(|group| {
        let mut row = vec![if group.is_pooled {
            format!("{}: {}", group.group, graduates.urm_groups.join(", "))
        } else {
            group.group.clone()
        }];
        row.extend(graduates.years.iter().map(|year| {
            let same = year.group(&group.group);
            same.map_or_else(|| "0".to_string(), |same| of(same.count, same.share))
        }));
        let school = group.school_count.zip(group.school_share);
        row.push(school.map_or_else(String::new, |(count, share)| of(count, share)));
        row
    });
    let mut rows: Vec<Vec<String>> = rows.collect();
    let mut all = vec!["All graduates".to_string()];
    all.extend(graduates.years.iter().map(|year| people(year.total)));
    all.push(people(latest.school_total));
    rows.push(all);
    Table {
        columns,
        rows,
        ..Table::new(&[])
    }
}
