//! The section on the numbers of the issue's own example.

use super::*;

/// The graduates of a computer science program in one year.
#[allow(clippy::cast_precision_loss)] // Small numbers.
pub(super) fn year(year: i32, women: i64, men: i64, hispanic: i64) -> GraduateYear {
    let (school_women, school_men, school_hispanic) = (3069, 2423, 784);
    let (total, school_total) = (women + men, school_women + school_men);
    let part = |count: i64, all: i64| (count * 10_000 / all) as f64 / 100.0;
    let group = |name: &str, count: i64, school: i64| GraduateGroup {
        group: name.to_string(),
        count,
        share: part(count, total),
        school_share: Some(part(school, school_total)),
        school_count: Some(school),
        ratio: Some(part(count, total) / part(school, school_total)),
        uptake: Some(part(count, school)),
        normalized: None,
        is_pooled: name == "URM",
    };
    GraduateYear {
        year,
        cip_code: "11.0101".to_string(),
        cip_title: Some("Computer and Information Sciences, General".to_string()),
        is_confirmed: true,
        total,
        school_total,
        groups: vec![
            group("Women", women, school_women),
            group("Men", men, school_men),
            group("Hispanic/Latino", hispanic, school_hispanic),
            group("URM", hispanic, school_hispanic),
        ],
    }
}

pub(super) fn graduates(years: Vec<GraduateYear>) -> Graduates {
    Graduates {
        school: SchoolFound {
            unitid: 1,
            name: "Example State University".to_string(),
        },
        is_stored_program: true,
        award_level: 5,
        years,
        cip_changes: Vec::new(),
        shared_with: Vec::new(),
        remarks: Vec::new(),
        urm_groups: vec!["Hispanic/Latino".to_string()],
        small_n_cutoff: 10,
    }
}

/// The section on the issue's example: 44 women of 276, and 4 years on file.
fn example() -> Graduates {
    let mut graduates = graduates(vec![year(2024, 51, 164, 30), year(2025, 44, 232, 35)]);
    graduates.shared_with = vec!["Networks".to_string(), "Education".to_string()];
    graduates
}

#[test]
fn a_group_has_a_dot_for_the_field_and_one_for_the_school() {
    let html = render(&GraduatesAnswer::Known(example()));
    assert!(html.contains("<h2>Graduates</h2>"));
    assert!(html.contains(
        "<h3>Women are 15.9% of this field&#39;s graduates and 55.9% of the school&#39;s (2025)</h3>"
    ));
    // The axis ends at 100% for men: 480 wide, and 4.8 for each percent.
    assert!(html.contains("<title>Whole school: 55.9%, 3,069</title><circle cx=\"498.2\""));
    assert!(html.contains("<title>This field: 15.9%, 44</title><circle cx=\"306.5\""));
    assert!(html.contains(">15.9% / 55.9%</text>"));
    assert!(
        html.contains("This field (276 graduates)</li>")
            && html.contains("Whole school, bachelor&#39;s degrees (5,492)</li>")
    );
    // One is as solid as the other, and hollow is for what says little.
    assert!(html.contains("fill=\"#257de0\"") && html.contains("fill=\"#7d8791\""));
    // The pooled group is in the table and not in the drawing.
    let first = html.split("</figure>").next().expect("a chart");
    assert_eq!(first.matches("<circle ").count(), 2 * 3);
    assert!(html.contains("<td>URM: Hispanic/Latino</td><td>30 (13.9%)</td><td>35 (12.7%)</td>"));
    assert!(html.contains("<td>All graduates</td><td>215</td><td>276</td><td>5,492</td>"));
    assert!(html.contains("<th>School, 2025</th>"));
}

/// One woman of 3,069 is not none of them, and the table beside it says 0.03%.
#[test]
fn a_share_too_small_to_show_is_not_none() {
    let html = render(&GraduatesAnswer::Known(graduates(vec![year(
        2025, 1, 275, 35,
    )])));
    let title = "<h3>under 0.1% of women and 11.3% of men graduates earned a degree";
    assert!(html.contains(title), "{html}");
    assert!(html.contains("<td>0.03%</td>") && !html.contains(">0.0%"));
}

#[test]
fn the_section_says_who_is_counted() {
    let html = render(&GraduatesAnswer::Known(example()));
    assert!(html.contains(
        "Example State University, Computer and Information Sciences, General (CIP 11.0101), \
         bachelor&#39;s degrees, first majors. The school&#39;s graduates are those of the same \
         award level in every field. Source: IPEDS completions"
    ));
    assert!(html.contains(
        "The database has 2 other programs of this school under this code: Networks; Education."
    ));
    assert!(!html.contains("not confirmed") && !html.contains("no such program"));

    let mut other = example();
    other.shared_with.truncate(1);
    other.years[1].is_confirmed = false;
    let html = render(&GraduatesAnswer::Known(other.clone()));
    assert!(html.contains("has 1 other program of this school under this code"));
    assert!(html.contains("is not confirmed"));
    // What was found beside the numbers comes right after who is counted.
    other.remarks = vec!["Another 7 completed it.".to_string()];
    other.cip_changes = vec![CipChange {
        from_year: 2025,
        from: "11.0701".to_string(),
        to: "11.0101".to_string(),
    }];
    let html = render(&GraduatesAnswer::Known(other.clone()));
    assert!(html.contains("under one of these codes"));
    let at = |what: &str| html.find(what).expect("is there");
    assert!(at("Source: IPEDS") < at("Another 7") && at("Another 7") < at("not confirmed"));
    other.is_stored_program = false;
    let html = render(&GraduatesAnswer::Known(other));
    assert!(html.contains("The database has no such program at this school"));
    assert!(!html.contains("is not confirmed"), "one reason is enough");
}

#[test]
fn an_award_level_has_a_name() {
    for (level, name) in [
        (1, "certificates of award level 1"),
        (3, "associate's degrees"),
        (5, "bachelor's degrees"),
        (7, "master's degrees"),
        (17, "doctoral degrees"),
        (19, "doctoral degrees"),
        (9, "award level 9"),
    ] {
        assert_eq!(award(level), name);
    }
}

/// With a handful of graduates each of them moves everything, so no title states a result.
#[test]
fn the_titles_of_a_small_program_state_no_result() {
    let mut graduates = graduates(vec![year(2025, 0, 1, 1)]);
    graduates.years[0].groups[0].normalized = Some(0.0);
    let titles: Vec<String> = charts_of(&graduates).into_iter().map(|c| c.title).collect();
    assert_eq!(
        titles,
        [
            "Who graduated in 2025, compared with the school",
            "Women's representation by year (50% matches the school)",
            "How each group is represented, compared with the school (2025)",
            "How often women and men choose the field, by year",
        ]
    );
    let html = render(&GraduatesAnswer::Known(graduates));
    assert!(html.contains("The field had 1 graduate, so one more or less"));
    assert!(html.contains("This field (1 graduate)</li>"));
    assert!(html.contains("<title>1 graduate, 0.1 expected") && !html.contains("1 graduates"));
    // Nor does the text under one.
    assert!(html.contains("The numbers of 2025 are too small to compare the two."));
    assert!(!html.contains("graduated in it") && !html.contains("times as often"));
    // Nine are few, and ten are not.
    for (men, few) in [(8, true), (9, false)] {
        let of = self::graduates(vec![year(2025, 1, men, 0)]);
        let chart = field_and_school::chart(&of).expect("a chart");
        assert_eq!(chart.title.starts_with("Who graduated"), few, "{men} men");
        assert_eq!(chart.notes.len(), if few { 2 } else { 1 });
    }
}

#[test]
fn the_newest_year_with_graduates_is_drawn() {
    let mut graduates = example();
    graduates.years.push(GraduateYear {
        year: 2026,
        total: 0,
        groups: Vec::new(),
        ..year(2026, 1, 1, 0)
    });
    let html = render(&GraduatesAnswer::Known(graduates));
    assert!(html.contains("of the school&#39;s (2025)</h3>"));
    assert!(
        html.contains("<td>35 (12.7%)</td><td>0</td>"),
        "none in 2026"
    );
}

#[test]
fn without_numbers_the_section_is_the_reason() {
    let html = render(&GraduatesAnswer::Unknown("A <b> minor.".to_string()));
    assert!(html.contains("<h2>Graduates</h2>") && html.contains("A &lt;b&gt; minor.</p>"));
    assert!(!html.contains("<figure"));
}

/// A year with the shares of the issue about women: of field and school.
fn women(year: i32, field: (i64, i64), school: (i64, i64), normalized: f64) -> GraduateYear {
    let mut of = self::year(year, field.0, field.1 - field.0, 0);
    of.school_total = school.1;
    of.groups[0].school_count = Some(school.0);
    of.groups[0].normalized = Some(normalized);
    of
}

#[test]
fn women_are_drawn_against_a_field_that_is_like_its_school() {
    let graduates = graduates(vec![
        women(2024, (51, 215), (551, 1000), 21.5),
        women(2025, (44, 276), (559, 1000), 14.26),
    ]);
    let chart = women::chart(&graduates);
    assert_eq!(
        chart.title,
        "Women's representation: 14.3% in 2025 (50% matches the school)"
    );
    let html = chart.render();
    // The axis starts at 0 and has 50, so that how far it is to that can be seen.
    assert!(html.contains(">0%</text>") && html.contains(">50%: as in the school</text>"));
    assert_eq!(html.matches("<polyline ").count(), 1);
    assert!(html.contains("<title>Normalized % women, 2025: 14.3%</title>"));
    assert!(html.contains("<td>2025</td><td>15.9% (44 of 276)</td><td>55.9%</td><td>14.3%</td>"));
    assert!(!html.contains("chart-legend") && !html.contains("under CIP"));
    // More than half is on the axis too.
    let mut many = graduates;
    many.years[1].groups[0].normalized = Some(83.0);
    assert!(women::chart(&many).render().contains(">100%</text>"));
}

#[test]
fn a_small_year_is_hollow_and_a_year_without_graduates_is_a_gap() {
    let mut graduates = graduates(vec![
        women(2023, (1, 12), (500, 1000), 8.3),
        year(2024, 1, 1, 0),
        women(2025, (3, 20), (500, 1000), 15.0),
    ]);
    // 6 women are expected in 2023 and 10 in 2025.
    graduates.years[1] = GraduateYear {
        total: 0,
        groups: Vec::new(),
        ..graduates.years[1].clone()
    };
    let html = women::chart(&graduates).render();
    assert_eq!(
        html.matches("fill=\"#ffffff\" stroke=\"#6a4ce2\"").count(),
        1
    );
    assert!(html.contains("Fewer than 10 women expected at the school&#39;s rate</li>"));
    assert!(!html.contains("<polyline "), "nothing to join");
    assert!(html.contains("<td>2024</td><td>no graduates</td><td></td><td></td>"));
}

#[test]
fn one_year_is_a_point_and_another_cip_breaks_the_line() {
    let one = graduates(vec![women(2025, (44, 276), (559, 1000), 14.26)]);
    let html = women::chart(&one).render();
    assert!(!html.contains("<polyline ") && html.contains("14.3% in 2025"));
    assert!(html.contains("<td>2025</td>"));

    let mut changed = graduates(vec![
        women(2023, (40, 200), (559, 1000), 16.0),
        women(2024, (40, 200), (559, 1000), 16.0),
        women(2025, (44, 276), (559, 1000), 14.26),
    ]);
    changed.cip_changes = vec![CipChange {
        from_year: 2025,
        from: "11.0701".to_string(),
        to: "11.0103".to_string(),
    }];
    let html = women::chart(&changed).render();
    // 2023 and 2024 are joined, and 2025 stands alone.
    assert_eq!(html.matches("<polyline ").count(), 1);
    assert!(html.contains(">CIP 11.0103</text>"));
    assert!(html.contains(
        "The program is counted from 2025 on under CIP 11.0103, and before that under 11.0701."
    ));
}

#[test]
fn a_school_without_women_has_no_normalized_share() {
    let mut graduates = example();
    for year in &mut graduates.years {
        year.groups[0].normalized = None;
    }
    let chart = women::chart(&graduates);
    assert!(matches!(chart.body, charts::Body::Sentence(why) if why.starts_with("Not available")));
}

/// The groups of the issue about race and ethnicity: how many of 276, and of the school's 5,492.
fn by_race() -> Graduates {
    let mut year = year(2025, 44, 232, 0);
    let template = year.groups[2].clone();
    year.groups.truncate(2);
    let groups = [
        ("Hispanic/Latino", 35, Some((784, 0.89))),
        ("Black or African American", 4, Some((94, 0.85))),
        ("Asian", 14, Some((165, 1.69))),
        ("American Indian/Alaska Native", 0, Some((22, 0.0))),
        ("Unknown Race/Ethnicity", 4, Some((38, 2.1))),
        ("Two or More Races", 3, None),
        ("URM", 39, Some((909, 0.85))),
    ];
    year.groups
        .extend(groups.map(|(name, count, school)| GraduateGroup {
            group: name.to_string(),
            count,
            school_count: Some(school.map_or(0, |(count, _)| count)),
            ratio: school.map(|(_, ratio)| ratio),
            is_pooled: name == "URM",
            ..template.clone()
        }));
    let mut before = year.clone();
    before.year = 2024;
    before.groups.last_mut().expect("pooled").ratio = Some(0.78);
    let mut graduates = graduates(vec![before, year]);
    graduates.urm_groups = [
        "Hispanic/Latino",
        "Black or African American",
        "American Indian/Alaska Native",
    ]
    .map(str::to_string)
    .to_vec();
    graduates
}

#[test]
fn the_pooled_group_is_first_and_those_it_adds_up_are_set_in_below_it() {
    let graduates = by_race();
    let chart = parity::chart(&graduates).expect("a chart");
    assert_eq!(
        chart.title,
        "URM graduates are represented at 0.85 of the school's rate (2025)"
    );
    let rows: Vec<String> = chart
        .numbers
        .rows
        .iter()
        .map(|row| row.join(" | "))
        .collect();
    assert_eq!(
        rows,
        [
            "URM, pooled | 2025 | 39 | 45.7 | 0.85",
            "Hispanic/Latino | 2025 | 35 | 39.4 | 0.89",
            "Black or African American | 2025 | 4 | 4.7 | 0.85",
            "American Indian/Alaska Native | 2025 | 0 | 1.1 | 0.00",
            "Asian | 2025 | 14 | 8.3 | 1.69",
            "Unknown Race/Ethnicity | 2025 | 4 | 1.9 | 2.10",
            "Two or More Races | 2025 | 3 | 0.0 | not available",
            "URM, pooled | 2024 | 39 | 45.7 | 0.78",
        ]
    );
    let html = chart.render();
    // Three are set in, and the axis is 480 for 2.
    assert_eq!(html.matches("<text x=\"12\" ").count(), 3);
    assert!(html.contains("<title>39 graduates, 45.7 expected at the school&#39;s rate, ratio 0.85</title><circle cx=\"434\""));
    // A ratio of 0 is on the axis, and one above 2 is an arrow at its end with its value.
    assert!(html.contains("ratio 0.00</title><circle cx=\"230\""));
    assert_eq!(html.matches("<path d=\"M704 ").count(), 1);
    assert!(html.contains(">2.10</text>") && html.contains(">2.0</text>"));
    assert!(html.contains(">1.0: as in the school</text>"));
    // Where fewer than 10 are expected the dot is hollow: four with a ratio.
    assert_eq!(
        html.matches("fill=\"#ffffff\" stroke=\"#257de0\"").count(),
        4
    );
    assert!(html.contains("Fewer than 10 graduates expected at the school&#39;s rate</li>"));
    assert!(html.contains("not available: the school has no graduates of this group"));
    assert!(html.contains(
        "adds up Hispanic/Latino, Black or African American and American Indian/Alaska Native."
    ));
    assert!(!html.contains(">Women<") && !html.contains(">Men<"));
    // A year after the newest with graduates has no line in the table.
    let mut later = graduates;
    let mut empty = later.years[1].clone();
    (empty.year, empty.total) = (2026, 0);
    later.years.push(empty);
    let rows = parity::chart(&later).expect("a chart").numbers.rows;
    assert!(rows.iter().all(|row| row[1] != "2026"), "{rows:?}");
}

#[test]
fn other_groups_can_be_the_pooled_ones() {
    let mut graduates = by_race();
    graduates.urm_groups = vec!["Asian".to_string()];
    let html = parity::chart(&graduates).expect("a chart").render();
    assert_eq!(html.matches("<text x=\"12\" ").count(), 1);
    assert!(html.contains("adds up Asian."));
    // Without a ratio for it the title is about all of them.
    graduates.years[1].groups.last_mut().expect("pooled").ratio = None;
    let chart = parity::chart(&graduates).expect("a chart");
    assert_eq!(
        chart.title,
        "How each group is represented, compared with the school (2025)"
    );
}

/// A year in which these parts of women and men chose the field.
fn chose(year: i32, women: f64, men: f64) -> GraduateYear {
    let mut of = self::year(year, 44, 232, 0);
    for (group, uptake) in of.groups.iter_mut().zip([women, men]) {
        group.uptake = Some(uptake);
        if uptake == 0.0 {
            group.count = 0;
        }
    }
    of
}

/// The height of a text in a drawing.
fn height_of(html: &str, says: &str) -> f64 {
    let before = html.split(&format!(">{says}</text>")).next();
    let y = before.and_then(|text| Some(text.rsplit_once(" y=\"")?.1.split_once('"')?.0));
    y.expect("a text").parse().expect("a number")
}

#[test]
fn women_and_men_are_two_lines_with_their_names_at_the_ends() {
    let graduates = graduates(vec![chose(2024, 1.86, 7.31), chose(2025, 1.43, 9.57)]);
    let chart = uptake::chart(&graduates);
    assert_eq!(
        chart.title,
        "1.4% of women and 9.6% of men graduates earned a degree in this field in 2025"
    );
    let html = chart.render();
    assert_eq!(html.matches("<polyline ").count(), 2);
    assert!(
        html.contains(">0%</text>")
            && html.contains(">Women</text>")
            && html.contains(">Men</text>")
    );
    assert!(html.contains("<title>Men, 2025: 9.6%</title>"));
    assert!(html.contains("stroke=\"#6a4ce2\"") && html.contains("stroke=\"#00b894\""));
    assert!(html.contains("In 2025 men chose it 6.7 times as often as women."));
    assert!(html.contains("<td>2024</td><td>1.86%</td><td>7.31%</td><td>3.9</td>"));
    assert!(html.contains("Women</li>") && !html.contains("Fewer than"));
    assert!(html.contains(
        "Of all women who earned one of the school&#39;s bachelor&#39;s degrees in a year"
    ));
}

/// Where the lines cross, each value is on the outer side of its own point. The axis ends at 6%:
/// 220 high from 26 on, so 5% is at 62.7 and 4% at 99.3.
#[test]
fn the_values_of_lines_that_cross_do_not_touch_the_other_line() {
    let crossing = graduates(vec![chose(2024, 4.0, 5.0), chose(2025, 5.0, 4.02)]);
    let html = uptake::chart(&crossing).render();
    let first = |says: &str| height_of(&html, says);
    assert!(
        (first("4.0%") - (99.3 + 15.0)).abs() < 1.0,
        "{}",
        first("4.0%")
    );
    assert!(
        (first("5.0%") - (62.7 - 14.0)).abs() < 0.1,
        "{}",
        first("5.0%")
    );
    let last = html.rsplit_once(">5.0%</text>").expect("in 2025").0;
    assert!(
        last.contains(">5.0%</text>"),
        "also in 2024, above the men's point"
    );
    assert!(html.contains("In 2025 women chose it 1.2 times as often as men."));
    // Two that end in one place have their names one above the other.
    let close = graduates(vec![chose(2025, 5.0, 5.01)]);
    let html = uptake::chart(&close).render();
    let apart = height_of(&html, "Women") - height_of(&html, "Men");
    assert!((apart - 18.0).abs() < 0.2, "{apart}");
    assert!(html.contains("In 2025 men and women chose it about as often."));
    // Two equal values are on both sides of their one point, at 26 + 220 / 6.
    let html = uptake::chart(&graduates(vec![chose(2025, 5.0, 5.0)])).render();
    let (_, last) = html.split_once(">5.0%</text>").expect("one");
    assert!((height_of(&html, "5.0%") - 48.7).abs() < 0.1);
    assert!((height_of(last, "5.0%") - 77.7).abs() < 0.1);
    // A value of 0 is written between its point and the year.
    let html = uptake::chart(&graduates(vec![chose(2025, 0.0, 0.2)])).render();
    let (value, year) = (height_of(&html, "0.0%"), height_of(&html, "2025"));
    assert!(year - value > 16.0, "{value} and {year}");
}

/// The rate of one group alone is a title only when the school has none of the other.
#[test]
fn a_rate_stands_alone_only_without_the_other_group() {
    let mut year = chose(2025, 7.5, 3.0);
    // So few men that their rate says little.
    year.groups[1].school_count = Some(5);
    let title = uptake::chart(&graduates(vec![year.clone()])).title;
    assert_eq!(title, "How often women and men choose the field, by year");
    let mut other = year;
    other.groups[1].school_count = Some(2423);
    other.groups[0].school_count = Some(5);
    let title = uptake::chart(&graduates(vec![other])).title;
    assert_eq!(title, "How often women and men choose the field, by year");
}

#[test]
fn a_school_without_men_or_women_says_so() {
    let mut year = chose(2025, 7.54, 0.0);
    year.groups[1].school_count = Some(0);
    year.groups[1].uptake = None;
    let mut one = graduates(vec![chose(2024, 7.0, 8.0), year]);
    let chart = uptake::chart(&one);
    assert_eq!(
        chart.title,
        "7.5% of women graduates earned a degree in this field in 2025"
    );
    let html = chart.render();
    assert!(html.contains("<td>2025</td><td>7.54%</td><td>no men at the school</td><td></td>"));
    assert!(html.contains("In 2025 no man graduated from the school."));
    // And the other way around.
    one.years[1].groups.swap(0, 1);
    one.years[1].groups[0].group = "Women".to_string();
    one.years[1].groups[1].group = "Men".to_string();
    let chart = uptake::chart(&one);
    assert!(chart.title.starts_with("7.5% of men graduates"));
    let html = chart.render();
    assert!(html.contains("<td>no women at the school</td><td>7.54%</td><td></td>"));
    assert!(html.contains("In 2025 no woman graduated from the school."));
}

#[test]
fn a_year_without_women_has_no_ratio_and_one_year_is_two_points() {
    let one = graduates(vec![chose(2025, 0.0, 4.0)]);
    let html = uptake::chart(&one).render();
    assert!(html.contains("0.0% of women and 4.0% of men"));
    assert!(html.contains("In 2025 no woman graduated in it."));
    assert!(html.contains("<td>2025</td><td>0.00%</td><td>4.00%</td><td>no women graduates</td>"));
    assert!(!html.contains("<polyline ") && html.contains("<title>Women, 2025: 0.0%</title>"));
    let one = graduates(vec![chose(2025, 4.0, 0.0)]);
    assert!(uptake::chart(&one)
        .render()
        .contains("In 2025 no man graduated in it."));
    // A small rate is not written as none.
    let one = graduates(vec![chose(2025, 10.0, 0.4)]);
    let html = uptake::chart(&one).render();
    assert!(html.contains("<td>0.04</td>"));
    assert!(html.contains("women chose it 25.0 times as often as men"));
}

#[test]
fn small_years_changes_and_gaps_are_as_in_the_chart_of_women() {
    let mut few = chose(2024, 1.0, 1.0);
    few.total = 8;
    let mut none = chose(2025, 1.0, 1.0);
    (none.total, none.groups) = (0, Vec::new());
    let mut graduates = graduates(vec![chose(2023, 1.0, 2.0), few, none]);
    graduates.cip_changes = vec![CipChange {
        from_year: 2024,
        from: "11.0701".to_string(),
        to: "11.0103".to_string(),
    }];
    let html = uptake::chart(&graduates).render();
    // Both of 2024 are hollow, and nothing is joined across the change.
    assert_eq!(html.matches("fill=\"#ffffff\" stroke=\"#").count(), 2);
    assert!(html.contains("Fewer than 10 graduates expected") && !html.contains("<polyline "));
    assert!(
        html.contains("choose the field, by year</h3>")
            && html.contains("from 2024 on under CIP 11.0103, and before that under 11.0701")
    );
    assert!(html.contains("<td>2025</td><td>no graduates</td><td>no graduates</td><td></td>"));
    graduates.years.clear();
    assert!(uptake::chart(&graduates).render().contains("Not available"));
}
