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
