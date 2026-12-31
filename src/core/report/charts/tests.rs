//! Each drawing with ordinary, zero and missing values, and the frame around them.

use super::*;
use crate::core::degree::parse_degree_auto;
use crate::core::report::markup::HOSTILE;

/// The marks of a drawing.
fn marks(body: &Body) -> &str {
    match body {
        Body::Drawing(drawing) => &drawing.marks,
        Body::Sentence(other) | Body::Rows(other) => panic!("no drawing: {other}"),
    }
}

fn description(body: &Body) -> &str {
    match body {
        Body::Drawing(drawing) => &drawing.description,
        Body::Sentence(other) | Body::Rows(other) => other,
    }
}

/// The value of each `name="…"` in `marks`, as a number, of the elements that start with `tag`.
fn numbers(marks: &str, tag: &str, name: &str) -> Vec<f64> {
    let start = format!("<{tag} ");
    let elements = marks.split(&start).skip(1);
    let values = elements.filter_map(|element| {
        let element = element.split('>').next()?;
        let (_, rest) = element.split_once(&format!("{name}=\""))?;
        rest.split('"').next()?.parse().ok()
    });
    values.collect()
}

fn segment(value: f64, color: Color, name: &str) -> Segment {
    Segment {
        value,
        fill: Fill::Solid(color),
        label: amount(value),
        says: format!("{name}: {} credits", amount(value)),
    }
}

fn row(name: &str, parts: Vec<Segment>) -> SegmentedRow {
    SegmentedRow {
        name: name.to_string(),
        parts: Ok(parts),
        end: String::new(),
    }
}

#[test]
fn the_parts_of_a_bar_are_as_long_as_their_values() {
    let bars = SegmentedBars {
        rows: vec![row(
            "",
            vec![
                segment(30.0, Color::Pool, "pool"),
                segment(0.0, Color::EitherOr, "either/or"),
                segment(90.0, Color::Fixed, "fixed"),
            ],
        )],
        axis: Axis::whole(120.0),
        reference: None,
    };
    let body = bars.draw();
    // 860 wide, with 2 between two parts. One of 0 is not there.
    assert_eq!(numbers(marks(&body), "rect", "width"), [213.0, 643.0]);
    assert_eq!(numbers(marks(&body), "rect", "x"), [0.0, 215.0]);
    assert_eq!(description(&body), "pool: 30 credits, fixed: 90 credits");
    assert!(marks(&body).contains("<title>pool: 30 credits</title>"));
    assert!(!marks(&body).contains("either"));
}

#[test]
fn a_part_too_short_for_its_label_has_none_and_is_still_there() {
    let bars = SegmentedBars {
        rows: vec![row(
            "Major",
            vec![
                segment(1.0, Color::Pool, "pool"),
                segment(999.0, Color::Fixed, "fixed"),
            ],
        )],
        axis: Axis::whole(1000.0),
        reference: None,
    };
    let body = bars.draw();
    let widths = numbers(marks(&body), "rect", "width");
    assert_eq!(widths.len(), 2);
    assert!(widths[0] >= 1.0);
    assert!(!marks(&body).contains(">1</text>") && marks(&body).contains(">999</text>"));
    // Rows with a name leave room for it.
    assert!(numbers(marks(&body), "rect", "x")[0] > 200.0);
}

#[test]
fn a_label_is_beside_a_line_that_crosses_its_part() {
    let places = |line: f64| {
        let bars = SegmentedBars {
            rows: vec![row("", vec![segment(100.0, Color::Pool, "All")])],
            axis: Axis::whole(100.0),
            reference: Some(Reference {
                value: line,
                says: "x".to_string(),
            }),
        };
        // The name of the line is the last text.
        numbers(marks(&bars.draw()), "text", "x")[0]
    };
    // The bar is 858 wide.
    assert_eq!(places(10.0), 429.0, "in the middle");
    assert_eq!(places(50.0), 215.0, "left of it");
    assert_eq!(places(49.0), 639.7, "the larger side");
}

#[test]
fn a_row_without_a_value_says_so_and_is_not_drawn_as_0() {
    let why = "no requirement is tagged for the major".to_string();
    let bars = SegmentedBars {
        rows: vec![
            row("Degree", vec![segment(60.0, Color::Pool, "pool")]),
            SegmentedRow {
                name: "Major".to_string(),
                parts: Err(why.clone()),
                end: String::new(),
            },
        ],
        axis: Axis::percent(120.0),
        reference: Some(Reference {
            value: 60.0,
            says: "half".to_string(),
        }),
    };
    let body = bars.draw();
    assert_eq!(numbers(marks(&body), "rect", "x").len(), 1);
    assert!(marks(&body).contains("not available: no requirement is tagged for the major"));
    assert!(description(&body).ends_with(
        "Major: not available, no requirement is tagged for the major. A line marks half"
    ));
    // The reference is a dashed line where its value is, with its name.
    assert!(marks(&body).contains("stroke-dasharray=\"6 4\"><title>half</title>"));
    assert!(marks(&body).contains(">half</text>") && marks(&body).contains(">50%</text>"));

    let one = |dots: Result<Vec<Dot>, String>| DotRow {
        name: "Row".to_string(),
        is_part: false,
        dots,
        end: String::new(),
    };
    let dots = Dots {
        rows: vec![
            one(Ok(vec![dot(50.0)])),
            one(Ok(vec![dot(0.0)])),
            one(Err(why)),
        ],
        axis: Axis::from_zero(100.0, amount),
        reference: Some(Reference {
            value: 50.0,
            says: "parity".to_string(),
        }),
    };
    let body = dots.draw();
    let places = numbers(marks(&body), "circle", "cx");
    assert_eq!(places, [470.0, 230.0], "half way and at the start");
    assert_eq!(marks(&body).matches("not available").count(), 1);
}

fn dot(value: f64) -> Dot {
    Dot {
        value,
        fill: DotFill::Solid(Color::Women),
        says: format!("{value} it is"),
    }
}

#[test]
fn dots_of_a_row_are_joined_and_one_beyond_the_axis_is_an_arrow() {
    let hollow = Dot {
        fill: DotFill::Hollow(Color::Women),
        ..dot(20.0)
    };
    let dots = Dots {
        rows: vec![
            DotRow {
                name: "Whole".to_string(),
                is_part: false,
                dots: Ok(vec![dot(5.0), hollow]),
                end: String::new(),
            },
            DotRow {
                name: "Part".to_string(),
                is_part: true,
                dots: Ok(vec![dot(20.5)]),
                end: "20.5".to_string(),
            },
        ],
        axis: Axis::from_zero(20.0, amount),
        reference: None,
    };
    let body = dots.draw();
    // 480 for 20.
    assert_eq!(numbers(marks(&body), "circle", "cx"), [350.0, 710.0]);
    assert!(marks(&body).contains("x1=\"350\" y1=\"35\" x2=\"710\" y2=\"35\" stroke=\"#666666\""));
    assert!(
        marks(&body).contains("fill=\"#ffffff\" stroke=\"#6a4ce2\""),
        "only its edge"
    );
    assert_eq!(
        marks(&body).matches("<path d=\"M704 ").count(),
        1,
        "at the end"
    );
    let starts = numbers(marks(&body), "text", "x");
    assert!(starts.contains(&0.0) && starts.contains(&12.0), "set in");
    assert_eq!(
        description(&body),
        "Whole: 5 it is, 20 it is. Part: 20.5 it is, 20.5"
    );
}

#[test]
fn a_line_has_a_gap_where_a_year_has_no_value() {
    let line = |values: &[Option<f64>]| Line {
        name: "Women".to_string(),
        color: Color::Women,
        points: values
            .iter()
            .map(|value| {
                value.map(|value| Point {
                    value,
                    is_weak: value > 50.0,
                })
            })
            .collect(),
    };
    let lines = |values: &[Option<f64>]| Lines {
        years: vec![2020, 2021, 2022, 2023, 2024],
        lines: vec![line(values)],
        breaks: Vec::new(),
        axis: Axis::from_zero(60.0, amount),
        reference: Some(Reference {
            value: 50.0,
            says: "parity 50".to_string(),
        }),
        write: amount,
    };
    let body = lines(&[Some(10.0), Some(0.0), None, Some(30.0), Some(60.0)]).draw();
    assert_eq!(marks(&body).matches("<polyline ").count(), 2);
    // Two circles for each value: the dot, and a larger one to point at.
    assert_eq!(numbers(marks(&body), "circle", "cx").len(), 2 * 4);
    assert!(marks(&body).contains("<title>Women, 2021: 0</title>"));
    assert!(description(&body).contains("0 in 2021, not available in 2022, 30 in 2023"));
    assert!(marks(&body).contains(">parity 50</text>"));
    let heights = numbers(marks(&body), "circle", "cy");
    assert!(
        heights[0] < heights[2] && heights[6] < heights[4],
        "more is higher"
    );
    // Nothing at all is an empty plot and not an error.
    let none = lines(&[None; 5]).draw();
    assert_eq!(marks(&none).matches("<circle ").count(), 0);
    // One year is in the middle.
    let one = Lines {
        years: vec![2024],
        lines: vec![line(&[Some(30.0)])],
        breaks: Vec::new(),
        axis: Axis::from_zero(60.0, amount),
        reference: None,
        write: amount,
    };
    assert_eq!(numbers(marks(&one.draw()), "circle", "cx")[0], 363.0);
    assert!(!marks(&one.draw()).contains("<polyline"));
}

#[test]
fn a_line_ends_where_something_else_is_counted_and_says_what() {
    let line = |name: &str, values: &[f64]| Line {
        name: name.to_string(),
        color: Color::Women,
        points: values
            .iter()
            .map(|value| {
                Some(Point {
                    value: *value,
                    is_weak: *value < 3.0,
                })
            })
            .collect(),
    };
    let lines = Lines {
        years: vec![2020, 2021, 2022, 2023],
        lines: vec![
            line("Men", &[9.0, 8.0, 7.0, 9.0]),
            line("Women", &[1.0, 4.0, 5.0, 6.0]),
        ],
        breaks: vec![
            (2022, "CIP 11.0103".to_string()),
            (1999, "never".to_string()),
        ],
        axis: Axis::from_zero(10.0, amount),
        reference: None,
        write: amount,
    };
    let body = lines.draw();
    let marks = marks(&body);
    // Two years before and two after, for each line.
    assert_eq!(marks.matches("<polyline ").count(), 4);
    // The middle of 2021 and 2022, which are at 268.7 and 465.3.
    assert!(
        marks.contains("<line x1=\"363\" y1=\"42\" x2=\"363\"")
            && marks.contains(">CIP 11.0103</text>")
    );
    assert!(!marks.contains("never"));
    // Only the first of the women is a small number.
    assert_eq!(
        marks.matches("fill=\"#ffffff\" stroke=\"#6a4ce2\"").count(),
        1
    );
    // The names are at the ends, and the values beside the points.
    assert!(marks.contains(">Men</text>") && marks.contains(">Women</text>"));
    assert_eq!(marks.matches(">9</text>").count(), 2);
    assert!(description(&body).starts_with("CIP 11.0103 from 2022. Men: 9 in 2020"));
}

#[test]
fn a_chart_has_a_title_a_legend_and_its_numbers_in_a_table() {
    let mut chart = Chart::new(
        "60.8% of the degree is elective",
        Body::Sentence("None.".into()),
    );
    chart.notes = vec!["One.".into(), "Two.".into()];
    chart.legend = vec![
        LegendEntry::new(Fill::Solid(Color::Pool), "pool"),
        LegendEntry::new(Fill::Outline, "not modeled"),
    ];
    chart.numbers = Table::new(&["Part", "Credits"]);
    chart.numbers.rows.push(vec!["Pool".into(), "31".into()]);
    let html = chart.render();
    for part in [
        "<h3>60.8% of the degree is elective</h3>",
        "<p class=\"chart-note\">One.</p><p class=\"chart-note\">Two.</p>",
        "<p class=\"chart-empty\">None.</p>",
        "style=\"background:#257de0\"></span>pool</li>",
        "style=\"border:1.5px dashed #7d8791\"></span>not modeled</li>",
        // Collapsed by default.
        "<details class=\"chart-numbers\"><summary aria-label=\"Numbers: 60.8% of the degree is elective\">Numbers</summary>",
        "<th>Part</th><th>Credits</th>",
        "<td>Pool</td><td>31</td>",
    ] {
        assert!(html.contains(part), "{part} in {html}");
    }
    let plain = Chart::new("A", Body::Sentence("B".into())).render();
    assert!(!plain.contains("chart-legend") && !plain.contains("chart-numbers"));
}

#[test]
fn a_drawing_says_what_it_shows_to_who_cannot_see_it() {
    let bars = SegmentedBars {
        rows: vec![row("Major", vec![segment(3.0, Color::Pool, "pool")])],
        axis: Axis::whole(3.0),
        reference: None,
    };
    let html = Chart::new("A", bars.draw()).render();
    assert!(html.contains(
        "<svg viewBox=\"0 0 860 40\" role=\"img\" aria-label=\"Major: pool: 3 credits\">"
    ));
}

#[test]
fn a_section_opens_as_the_others_do_and_says_what_it_is_about() {
    let html = section(
        "Choice",
        &["About it".to_string()],
        &[Chart::new("A", Body::Sentence("b".to_string()))],
    );
    assert!(html.starts_with("<details class=\"report-section\" open>\n<summary><h2>Choice</h2>"));
    assert!(
        html.contains("</summary>\n<p class=\"chart-note\">About it</p>\n<div class=\"charts\">")
    );
    assert!(html.contains("<p class=\"chart-empty\">b</p>") && html.ends_with("</details>\n"));
}

#[test]
fn a_card_has_a_label_a_value_and_lines_below() {
    let card = stat_card(
        "Elective share",
        "60.8%",
        &["73 of 120 credits".into(), "Major: 42.9%".into()],
    );
    assert_eq!(card.matches("class=\"detail\"").count(), 2);
    assert!(card.contains("<div class=\"value\">60.8%</div>"));
}

#[test]
fn a_row_of_a_table_is_a_name_an_amount_and_a_bar() {
    let row = |name: &str, remark: &str, parts| LedgerRow {
        name: name.to_string(),
        remark: remark.to_string(),
        amounts: vec!["9".to_string()],
        parts,
    };
    let long = "A requirement with a name that explains itself at length, ".repeat(4);
    let ledger = Ledger {
        columns: ["Name", "Credits", "Kind"].map(str::to_string).to_vec(),
        groups: vec![LedgerGroup {
            name: "Major".to_string(),
            rows: vec![
                row(
                    "Core",
                    "",
                    vec![
                        segment(8.0, Color::Pool, "Pool"),
                        segment(2.0, Color::Open, "Open"),
                    ],
                ),
                row("Half", "Why", vec![segment(5.0, Color::Pool, "Pool")]),
                row(&long, "", vec![segment(0.0, Color::Pool, "Pool")]),
            ],
        }],
        most_open: 3,
    };
    let page = Chart::new("T", ledger.draw()).render();
    // On one scale of 10, 420 wide, with 2 of each part left as a space.
    assert_eq!(numbers(&page, "rect", "width"), [334.0, 82.0, 208.0]);
    assert!(page.contains(
        "<th scope=\"row\">Half<span class=\"remark\">Why</span></th><td class=\"amount\">9</td>"
    ));
    assert!(page.contains(
        "name that explains itself at length, A requirement with a name that explains…</span>"
    ));
    assert!(page.contains(&format!("title=\"{long}\"")));
    assert_eq!(page.matches("<svg").count(), 2, "nothing is drawn for 0");
    assert!(!page.contains("<details"));
}

#[test]
fn no_name_from_a_degree_is_read_as_markup() {
    let part = |name: &str| Segment {
        value: 1.0,
        fill: Fill::Outline,
        label: name.to_string(),
        says: name.to_string(),
    };
    let segmented = SegmentedBars {
        rows: vec![SegmentedRow {
            name: HOSTILE.into(),
            parts: Ok(vec![part(HOSTILE)]),
            end: HOSTILE.into(),
        }],
        axis: Axis::from_zero(1.0, |_| HOSTILE.to_string()),
        reference: Some(Reference {
            value: 1.0,
            says: HOSTILE.into(),
        }),
    };
    let mut chart = Chart::new(HOSTILE, segmented.draw());
    chart.notes = vec![HOSTILE.into()];
    chart.legend = vec![LegendEntry::new(Fill::Outline, HOSTILE)];
    chart.numbers = Table::new(&[HOSTILE]);
    chart.numbers.rows.push(vec![HOSTILE.into()]);
    let dots = Dots {
        rows: vec![DotRow {
            name: HOSTILE.into(),
            is_part: false,
            dots: Ok(vec![Dot {
                value: 1.0,
                fill: DotFill::Hollow(Color::Pool),
                says: HOSTILE.into(),
            }]),
            end: HOSTILE.into(),
        }],
        axis: Axis::whole(1.0),
        reference: None,
    };
    let spreads = Spreads {
        rows: vec![SpreadRow {
            name: HOSTILE.into(),
            value: Err(HOSTILE.into()),
            end: HOSTILE.into(),
            says: HOSTILE.into(),
        }],
        write: |_| HOSTILE.to_string(),
    };
    let lines = Lines {
        years: vec![2024],
        lines: vec![Line {
            name: HOSTILE.into(),
            color: Color::Men,
            points: vec![Some(Point {
                value: 1.0,
                is_weak: true,
            })],
        }],
        breaks: vec![(2024, HOSTILE.to_string())],
        axis: Axis::from_zero(1.0, amount),
        reference: None,
        write: |_| HOSTILE.to_string(),
    };
    // A name that is cut has all of it in an attribute.
    let long = HOSTILE.repeat(9) + "\" onmouseover=\"x";
    let ledger = Ledger {
        columns: [HOSTILE; 3].map(str::to_string).to_vec(),
        groups: vec![LedgerGroup {
            name: HOSTILE.into(),
            rows: vec![LedgerRow {
                name: long,
                remark: HOSTILE.into(),
                amounts: vec![HOSTILE.into()],
                parts: vec![part("\" onload=\"x")],
            }],
        }],
        most_open: 0,
    };
    let others = [dots.draw(), spreads.draw(), lines.draw(), ledger.draw()]
        .map(|body| Chart::new("A", body));
    let html = section(
        HOSTILE,
        &[HOSTILE.into()],
        &[&[chart], &others[..]].concat(),
    );
    let card = stat_card(HOSTILE, HOSTILE, &[HOSTILE.into()]);
    for html in [html, card] {
        assert!(
            !html.contains("<img")
                && !html.contains("</script")
                && !html.contains("\" onmouseover")
                && !html.contains("\" onload"),
            "{html}"
        );
        assert!(html.contains("&lt;/script&gt;"));
    }
}

/// The labels of a degree with these `requirements`, in order of their ids.
fn labels(requirements: &str) -> Vec<String> {
    let text = format!(
        "degree: {{ name: T, degree_type: BS, system_type: semester }}\nrequirements:\n{requirements}courses:\n  CS1: {{ name: A, prefix: CS, number: '1', credits: 3 }}\n"
    );
    let (program, _) = parse_degree_auto(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    let labels = RequirementLabels::of(&program.requirements);
    let mut ids: Vec<&String> = program.requirements.keys().collect();
    ids.sort_unstable();
    ids.into_iter()
        .map(|id| labels.label(id).to_string())
        .collect()
}

#[test]
fn a_requirement_is_called_by_its_name_or_by_what_it_offers() {
    let pool = |id: &str, name: &str, courses: &str| {
        format!("  {id}: {{ type: select, count: 1, name: {name}, from: {{ courses: [{courses}] }} }}\n")
    };
    let same = "Select one course from the following";
    let found = labels(
        &[
            pool("a", "Technical Electives", "CS1, CS2"),
            pool("b", same, "CS250, CS270"),
            pool("c", same, "CS414, CS415, CS416, CS417"),
            pool("d", same, "'[MATH156, MATH256]', '{CS1, CS2}', CS3"),
            // The same name twice, though it says something.
            pool("e", "Capstone", "CS401"),
            pool("f", "Capstone", "CS402, CS403"),
            // What it says beside the list it points at.
            pool(
                "g",
                "'Laboratory Science (Complete 8 hours of the following)'",
                "PH1, PH2",
            ),
            pool(
                "h",
                "'Select one of the following (Philosophy of Mind)'",
                "PL1, PL2",
            ),
            pool(
                "i",
                "'Select one group from the following - Technology Focus or Minor:'",
                "TF1, TF2",
            ),
            // An instruction is not a name.
            pool(
                "j",
                "'Select two of the following (one course must have a laboratory):'",
                "BZ1, BZ2",
            ),
            pool("k", "'Choose Two of the Following (10 credits)'", "GE1, GE2"),
            pool("l", "Select one", "FL1, FL2"),
            pool("m", "'Choose One From (3 credits)'", "NF1, NF2"),
            pool("n", "'Core: select one of the following'", "NJ1, NJ2"),
            // It says how many, and of what.
            pool("o", "Choose Two Science Courses", "SC1, SC2"),
            "  p: { type: select, count: 2, name: Select two, from: { courses: [KE1, KE2, KE3, KE4] } }\n".to_string(),
            "  q: { type: select, credits: 6, from: { courses: [KE1, KE2] } }\n".to_string(),
        ]
        .concat(),
    );
    assert_eq!(
        found,
        [
            "Technical Electives",
            "CS250 or CS270",
            "CS414 or 3 others",
            "MATH156 + MATH256, CS1/CS2 or CS3",
            "CS401",
            "CS402 or CS403",
            "Laboratory Science",
            "Philosophy of Mind",
            "Technology Focus or Minor",
            "BZ1 or BZ2",
            "GE1 or GE2",
            "FL1 or FL2",
            "NF1 or NF2",
            "Core",
            "Choose Two Science Courses",
            "2 of KE1 and 3 others",
            "6 credits of KE1 and KE2",
        ]
    );
    let path = |id: &str, courses: &str| {
        format!("{{ id: {id}, name: Group {id}, requirements: [{{ type: all, courses: [{courses}] }}] }}")
    };
    // A pattern beside the courses means that there are more.
    let found = labels("  a: { type: select, count: 1, from: { courses: [CS1], include: ['CS:300+'] } }\n  b: { type: select, count: 2, from: { courses: [CS1], include: ['CS:300+'] } }\n  c: { type: select, count: 1, from: { include: ['CS:300+'] } }\n");
    assert_eq!(found, ["CS1 or others", "2 of CS1 and others", "c"]);
    // Three are written out while they are short.
    let long = "'[MATH156, MATH256]', '[MATH160, MATH161]', '[MATH155, MATH255]'";
    let found = labels(&format!(
        "  a: {{ type: select, count: 1, from: {{ courses: [{long}] }} }}\n"
    ));
    assert_eq!(found, ["MATH156 + MATH256 or 2 others"]);
    // The same options twice, and paths that start alike.
    let found = labels("  a: { type: select, count: 1, from: { courses: [CS1, CS2] } }\n  b_2: { type: select, count: 1, from: { courses: [CS1, CS2] } }\n  c: { type: one_of, options: [{ id: x, name: Long, requirements: [{ type: all, courses: [CS1, CS3] }] }, { id: y, name: Short, requirements: [{ type: all, courses: [CS1] }] }] }\n");
    assert_eq!(
        found,
        ["CS1 or CS2 (a)", "CS1 or CS2 (b 2)", "Long or Short"]
    );
    // A name can be as long as anyone likes, and is in a page several times.
    let found = labels(&format!(
        "  a: {{ type: all, name: {}, courses: [CS1] }}\n",
        "é".repeat(500)
    ));
    assert_eq!(found, [format!("{}…", "é".repeat(400))]);
    // A path is called by the first course it names, in a list or in a pool.
    let pools = "{ id: C, name: Group C, requirements: [{ type: select, count: 1, from: { courses: [CS162, CS164] } }] }";
    let found = labels(&format!(
        "  a: {{ type: one_of, options: [{}, {}, {pools}] }}\n  b: {{ type: all, courses: [CS1, CS2, CS3] }}\n  free_electives: {{ type: select, credits: 9, from: {{ include: ['*:*'] }} }}\n",
        path("A", "CS150A, CS150B"),
        path("B", "CS152"),
    ));
    assert_eq!(
        found,
        [
            "CS150A, CS152 or CS162",
            "CS1, CS2 and CS3",
            "free electives"
        ]
    );
    // One that no one named keeps its id.
    assert_eq!(RequirementLabels::default().label("m1"), "m1");
}
