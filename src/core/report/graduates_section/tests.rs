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
        uptake_ratio_men_women: Some(6.7),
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
            && html.contains("Whole school (5,492)</li>")
    );
    // The pooled group is in the table and not in the drawing.
    assert_eq!(html.matches("<circle ").count(), 2 * 3);
    assert!(html.contains("<td>URM: Hispanic/Latino</td><td>30 (13.9%)</td><td>35 (12.7%)</td>"));
    assert!(html.contains("<td>All graduates</td><td>215</td><td>276</td><td>5,492</td>"));
    assert!(html.contains("<th>School, 2025</th>"));
}

#[test]
fn the_section_says_who_is_counted() {
    let html = render(&GraduatesAnswer::Known(example()));
    assert!(html.contains(
        "Example State University, Computer and Information Sciences, General (CIP 11.0101), \
         bachelor&#39;s degrees, first majors. Source: IPEDS completions"
    ));
    assert!(html.contains(
        "so 2 other programs of this school are in the same numbers: Networks; Education."
    ));
    assert!(!html.contains("not confirmed") && !html.contains("no such program"));

    let mut other = example();
    other.shared_with.truncate(1);
    other.years[1].is_confirmed = false;
    let html = render(&GraduatesAnswer::Known(other.clone()));
    assert!(html.contains("so 1 other program of this school is in the same numbers"));
    assert!(html.contains("is not confirmed"));
    other.is_stored_program = false;
    let html = render(&GraduatesAnswer::Known(other));
    assert!(html.contains("The database has no such program at this school"));
    assert!(!html.contains("is not confirmed"), "one reason is enough");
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
    assert!(!html.contains("chart-legend") && !html.contains("CIP code of the program changed"));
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
    assert!(html.contains("The CIP code of the program changed in 2025 from 11.0701 to 11.0103."));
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
