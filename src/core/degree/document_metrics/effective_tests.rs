//! Effective choice against a check of every path, and on degrees worked out by hand.

use fastrand::Rng;

use super::credits::{laid_out, Part};
use super::effective::{requisites_of, Major};
use super::lists::Lists;
use super::pool::PoolReader;
use super::{
    Because, ChoiceByRequirement, ChoiceMethod, DocumentMetrics, Works,
    DEFAULT_ELECTIVE_MIN_OPTIONS,
};
use crate::core::degree::parse_degree_auto;
use crate::test_util::assert_empty;

/// The metrics of a degree with these `requirements` over 3-credit `courses`, each with its
/// prerequisites.
fn metrics(requirements: &str, courses: &[(&str, &str)]) -> DocumentMetrics {
    let courses: Vec<String> = courses
        .iter()
        .map(|(key, needs)| {
            format!("  {key}: {{ name: C, prefix: C, number: '1', credits: 3, prerequisites: '{needs}' }}\n")
        })
        .collect();
    read(&format!(
        "degree: {{ name: T, degree_type: BS, system_type: semester, total_credits: 120 }}\nrequirements:\n{requirements}courses:\n{}",
        courses.concat()
    ))
}

fn read(text: &str) -> DocumentMetrics {
    let (program, _) = parse_degree_auto(text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    DocumentMetrics::of(&program, DEFAULT_ELECTIVE_MIN_OPTIONS)
}

/// What is said of each requirement.
fn by_requirement(metrics: &DocumentMetrics) -> &ChoiceByRequirement {
    metrics.by_requirement.as_ref().expect("asked for")
}

/// A pool of the major.
fn pool(id: &str, count: usize, courses: &str) -> String {
    format!("  {id}: {{ type: select, category: major, count: {count}, from: {{ courses: [{courses}] }} }}\n")
}

/// Each requirement's options that work with every, some and no other choice.
fn usable(metrics: &DocumentMetrics) -> Vec<(&str, usize, usize, usize)> {
    let rows = by_requirement(metrics).usable_options.iter();
    rows.map(|row| (row.id.as_str(), row.every, row.some, row.no))
        .collect()
}

/// The ways that count and the courses each of them needs more.
fn counted(metrics: &DocumentMetrics) -> (f64, usize) {
    let ways = metrics.effective_choice_ways.expect("counted");
    (ways, metrics.courses_to_add.expect("counted"))
}

/// What is said of each option that does not always work, on one line.
fn limited(metrics: &DocumentMetrics) -> Vec<String> {
    let rows = by_requirement(metrics).usable_options.iter();
    let said = rows.flat_map(|row| &row.limited).map(|one| {
        let (works, because) = (json(&one.works), json(&one.because));
        let needs = one.needs.iter().map(|needs| format!("; needs {needs}"));
        let outside = Some(one.outside.join(", ")).filter(|outside| !outside.is_empty());
        let outside = outside.iter().map(|outside| format!("; outside {outside}"));
        let why: String = needs.chain(outside).collect();
        format!("{} {works} {because}{why}", one.option)
    });
    said.collect()
}

/// A word as the report has it.
fn json(word: &impl serde::Serialize) -> String {
    let text = serde_json::to_value(word).expect("a word");
    text.as_str().expect("a word").to_string()
}

/// The needs of each course every student takes that are not met, on one line.
fn set_aside(metrics: &DocumentMetrics) -> Vec<String> {
    let each = metrics.needs_set_aside.iter().map(|aside| {
        let whence = if aside.outside_degree {
            "outside"
        } else {
            "offered"
        };
        format!("{} needs {} ({whence})", aside.of, aside.needs.join("; "))
    });
    each.collect()
}

#[test]
fn choices_that_depend_on_each_other_are_34_ways_of_60() {
    // Issue 26, example 1.
    let m = metrics(
        &[
            pool("a", 1, "A1, A2, A3"),
            pool("b", 1, "B1, B2, B3, B4"),
            pool("c", 1, "C1, C2, C3, C4, C5"),
        ]
        .concat(),
        &[
            ("A1", ""),
            ("A2", ""),
            ("A3", ""),
            ("B1", ""),
            ("B2", ""),
            ("B3", "A1"),
            ("B4", "A2"),
            ("C1", ""),
            ("C2", ""),
            ("C3", ""),
            ("C4", ""),
            ("C5", "A3"),
        ],
    );
    assert_eq!(
        (m.nominal_choice_ways, m.effective_choice_ways),
        (Some(60.0), Some(34.0))
    );
    assert_eq!(m.effective_choice_method, Some(ChoiceMethod::Exact));
    assert_eq!(m.effective_choice_error_bits, None);
    let bits = m.effective_choice_bits.expect("bits");
    assert!((bits - 34_f64.log2()).abs() < 1e-12, "{bits}");
    let share = m.usable_choice_share.expect("share");
    assert!((share - 34.0 / 60.0).abs() < 1e-12, "{share}");
    assert_empty(&m.needs_set_aside);
    assert_eq!(usable(&m), [("a", 3, 0, 0), ("b", 2, 2, 0), ("c", 4, 1, 0)]);
    assert_eq!(m.courses_to_add, Some(0));
    assert_eq!(
        limited(&m),
        [
            "B3 some other_choice; needs A1",
            "B4 some other_choice; needs A2",
            "C5 some other_choice; needs A3"
        ]
    );
}

#[test]
fn a_pick_can_meet_the_need_of_another_from_the_same_pool() {
    let courses = [
        ("D1", ""),
        ("D2", "D1"),
        ("D3", "X9"),
        ("D4", ""),
        ("X9", ""),
    ];
    // D1 and D2, or D1 and D4. X9 is in no requirement.
    let m = metrics(&pool("d", 2, "D1, D2, D3, D4"), &courses);
    assert_eq!(
        (m.nominal_choice_ways, m.effective_choice_ways),
        (Some(6.0), Some(2.0))
    );
    assert_eq!(usable(&m), [("d", 2, 1, 1)]);
    assert_eq!(
        limited(&m),
        [
            "D2 some other_choice; needs D1",
            "D3 no outside_degree; needs X9; outside X9"
        ]
    );

    // With one pick, D2 competes with what it needs, which is in the degree.
    let one = metrics(&pool("d", 1, "D1, D2, D3, D4"), &courses);
    assert_eq!(counted(&one), (2.0, 0));
    assert_eq!(limited(&one)[0], "D2 no not_together; needs D1");
}

#[test]
fn a_choice_that_leaves_a_required_course_without_its_prerequisite_is_not_complete() {
    let required = "  r: { type: all, category: major, courses: [R1, E1] }\n";
    let m = metrics(
        &[pool("m", 1, "M1, M2"), required.to_string()].concat(),
        &[("M1", ""), ("M2", ""), ("R1", "M1"), ("E1", "R1")],
    );
    assert_eq!(
        (m.nominal_choice_ways, m.effective_choice_ways),
        (Some(2.0), Some(1.0))
    );
    assert_eq!(usable(&m), [("m", 1, 0, 1)]);
    assert_eq!(limited(&m), ["M2 no leaves_out_needed"]);
}

#[test]
fn a_general_education_option_can_meet_a_need_and_free_electives_cannot() {
    let courses = [
        ("A1", ""),
        ("A2", "G1"),
        ("G1", ""),
        ("G2", ""),
        ("G3", "Z"),
        ("Z", ""),
    ];
    let with = |other: &str| {
        let m = metrics(&format!("{}{other}", pool("a", 1, "A1, A2")), &courses);
        m.effective_choice_ways.expect("ways")
    };
    assert_eq!(with(""), 1.0, "G1 is outside the degree");
    assert_eq!(
        with("  g: { type: select, category: gen_ed, count: 1, from: { courses: [G1, G2] } }\n"),
        2.0
    );
    assert_eq!(
        with("  g: { type: select, category: elective, credits: 9, from: { include: ['*:*'] } }\n"),
        1.0
    );
    // Two needs that the same general-education pick would have to meet.
    let both = metrics(
        &format!(
            "{}{}",
            pool("a", 2, "A1, A2, A3"),
            "  g: { type: select, category: gen_ed, count: 1, from: { courses: [G1, G2] } }\n"
        ),
        &[
            ("A1", ""),
            ("A2", "G1"),
            ("A3", "G2"),
            ("G1", ""),
            ("G2", ""),
        ],
    );
    assert_eq!(
        both.effective_choice_ways,
        Some(2.0),
        "A2 and A3 not together"
    );
    // G3 has a need of its own that nothing meets, so it is of no use.
    let useless = metrics(
        &format!(
            "{}{}",
            pool("a", 1, "A1, A2"),
            "  g: { type: select, category: gen_ed, count: 1, from: { courses: [G3, G2] } }\n"
        ),
        &[("A1", ""), ("A2", "G3"), ("G2", ""), ("G3", "Z"), ("Z", "")],
    );
    assert_eq!(useless.effective_choice_ways, Some(1.0));
}

#[test]
fn a_corequisite_counts_as_a_prerequisite_does_and_so_does_one_nobody_defines() {
    let text = |field: &str| {
        format!(
            "degree: {{ name: T, degree_type: BS, system_type: semester, total_credits: 120 }}
requirements:
  a: {{ type: select, category: major, count: 1, from: {{ courses: [A1, A2] }} }}
courses:
  A1: {{ name: A, prefix: A, number: '1', credits: 3 }}
  A2: {{ name: A, prefix: A, number: '2', credits: 3, {field} }}
  X1: {{ name: X, prefix: X, number: '1', credits: 3 }}
"
        )
    };
    for field in [
        "corequisites: [X1]",
        "strict_corequisites: [X1]",
        "prerequisites: X1",
        "prerequisites: GONE",
    ] {
        let m = read(&text(field));
        assert_eq!(m.effective_choice_ways, Some(1.0), "{field}");
        let limited = &by_requirement(&m).usable_options[0].limited[0];
        assert_eq!(
            (limited.because, limited.outside.len()),
            (Because::OutsideDegree, 1),
            "{field}"
        );
    }
    assert_eq!(
        read(&text("prerequisites: A2")).effective_choice_ways,
        Some(2.0),
        "itself"
    );
}

#[test]
fn an_equivalent_course_meets_a_need_but_never_its_own() {
    // B1 needs A2, and A1 is interchangeable with it.
    let list = "  a: { type: all, category: major, courses: ['{A1, A2}'] }\n";
    let m = metrics(
        &format!("{list}{}", pool("b", 1, "B1, B2")),
        &[("A1", ""), ("A2", ""), ("B1", "A2"), ("B2", "")],
    );
    assert_eq!(m.effective_choice_ways, Some(4.0));
    // A2 needs A1, which it cannot stand in for: only A1 can be chosen.
    let own = metrics(list, &[("A1", ""), ("A2", "A1")]);
    assert_eq!(
        (own.nominal_choice_ways, own.effective_choice_ways),
        (Some(2.0), Some(1.0))
    );
    // In a pool the two are one option, and a student takes the one that works.
    let pooled = metrics(
        &pool("p", 1, "'{A1, A2}', B2"),
        &[("A1", ""), ("A2", "A1"), ("B2", "")],
    );
    assert_eq!(pooled.effective_choice_ways, Some(2.0));
}

#[test]
fn a_course_that_every_way_needs_more_is_added_for_all() {
    // R1 needs X1 from outside. With it, B1 can be taken as well, and A1 is still needed.
    let required = "  r: { type: all, category: major, courses: [R1] }\n";
    let m = metrics(
        &format!(
            "{required}{}{}",
            pool("a", 1, "A1, A2"),
            pool("b", 1, "B1, B2")
        ),
        &[
            ("R1", "X1 & A1"),
            ("A1", ""),
            ("A2", ""),
            ("B1", "X1"),
            ("B2", "X1 & A2"),
            ("X1", "X2"),
        ],
    );
    assert_eq!(counted(&m), (1.0, 1));
    assert_eq!(set_aside(&m), ["R1 needs X1 (outside)"]);
    // Everyone has X1 then, so nothing is said of it.
    assert_eq!(
        limited(&m),
        [
            "A2 no leaves_out_needed",
            "B2 no leaves_out_needed; needs A2"
        ]
    );

    // One of two would do, and so do both of what else needs one of them.
    let m = metrics(
        &format!("{required}{}", pool("a", 1, "A1, A2, A3, A4")),
        &[
            ("R1", "X1 | X2"),
            ("A1", "X1"),
            ("A2", "X2 | X1"),
            ("A3", "X1 | X2 | X3"),
            ("A4", "X3"),
        ],
    );
    assert_eq!(counted(&m), (3.0, 1));
    assert_eq!(set_aside(&m), ["R1 needs X1 | X2 (outside)"]);
    assert_eq!(
        limited(&m),
        [
            "A1 some outside_degree; needs X1; outside X1",
            "A4 no outside_degree; needs X3; outside X3"
        ]
    );
}

#[test]
fn where_no_way_is_complete_those_that_need_the_fewest_courses_more_count() {
    // Each option of the first pool needs a course from outside. A2 needs B1 as well, and A3
    // needs two courses.
    let m = metrics(
        &format!("{}{}", pool("a", 1, "A1, A2, A3"), pool("b", 1, "B1, B2")),
        &[
            ("A1", "X1"),
            ("A2", "X2 & B1"),
            ("A3", "X1 & X2"),
            ("B1", ""),
            ("B2", ""),
        ],
    );
    assert_eq!((m.nominal_choice_ways, counted(&m)), (Some(6.0), (3.0, 1)));
    assert_empty(&m.needs_set_aside);
    assert_eq!(m.incomplete_requirements, ["a"]);
    assert_eq!(usable(&m), [("a", 0, 2, 1), ("b", 2, 0, 0)]);
    assert_eq!(
        limited(&m)[2],
        "A3 no outside_degree; needs X1 & X2; outside X1, X2"
    );

    // Four of six need nothing, and five are taken: any of the other two will do.
    let courses = [
        ("A1", ""),
        ("A2", ""),
        ("A3", ""),
        ("A4", ""),
        ("A5", "X1"),
        ("A6", "X2"),
    ];
    let ways = |count| {
        counted(&metrics(
            &pool("a", count, "A1, A2, A3, A4, A5, A6"),
            &courses,
        ))
    };
    assert_eq!([3, 4, 5].map(ways), [(4.0, 0), (1.0, 0), (2.0, 1)]);

    // The same course for two options is added once, wherever they are offered.
    let twice = metrics(
        &[
            pool("a", 1, "A1, '[A1, A2]'"),
            pool("b", 1, "A1, B1"),
            pool("c", 2, "C1, C2, C3"),
        ]
        .concat(),
        &[
            ("A1", "X1"),
            ("A2", ""),
            ("B1", "X2"),
            ("C1", "X1"),
            ("C2", "X1"),
            ("C3", "X2"),
        ],
    );
    assert_eq!(counted(&twice), (2.0, 1), "A1 twice, C1 and C2");
}

#[test]
fn a_need_that_an_added_course_meets_is_not_counted_again() {
    let list = "  r: { type: all, category: major, courses: [R1] }\n";
    let either = pool("e", 1, "E1, E2");
    // X1 alone does for R1, whichever of E1 and E2 is taken.
    let m = metrics(
        &format!("{list}{either}"),
        &[("R1", "X1 | (X2 & E1)"), ("E1", ""), ("E2", "")],
    );
    assert_eq!((counted(&m), usable(&m)), ((2.0, 1), vec![("e", 2, 0, 0)]));
    // Four needs in a chain, two in each pool: X2 and X4 do for all.
    let chain = [
        ("A1", "(X1 | X2) & (X2 | X3)"),
        ("A2", "(X1 | X2) & (X2 | X3)"),
        ("B1", "(X3 | X4) & (X4 | X5)"),
        ("B2", "(X3 | X4) & (X4 | X5)"),
    ];
    let pools = format!("{}{}", pool("a", 1, "A1, A2"), pool("b", 1, "B1, B2"));
    assert_eq!(counted(&metrics(&pools, &chain)), (4.0, 2));
    // X1 meets the need of E2 too.
    let m = metrics(&either, &[("E1", "X1"), ("E2", "X1 | E1")]);
    assert_eq!(counted(&m), (2.0, 1));
}

#[test]
fn a_required_course_that_not_every_way_has_room_for_is_said() {
    // R1 needs both options of one pick, so one of them is added, and R2 needs the first.
    let required = "  r: { type: all, category: major, courses: [R1, R2] }\n";
    let m = metrics(
        &format!("{required}{}", pool("a", 1, "A1, A2")),
        &[("R1", "A1 & A2"), ("R2", "A1"), ("A1", ""), ("A2", "")],
    );
    assert_eq!((counted(&m), usable(&m)), ((2.0, 1), vec![("a", 2, 0, 0)]));
    assert_eq!(
        set_aside(&m),
        ["R1 needs A1; A2 (offered)", "R2 needs A1 (offered)"]
    );
    assert_empty(&m.incomplete_requirements);
    // R2 needs what general education gives: no way that counts is without it.
    let gen_ed = "  g: { type: select, category: gen_ed, count: 1, from: { courses: [G1, G2] } }\n";
    let m = metrics(
        &format!("{required}{gen_ed}{}", pool("a", 1, "A1, A2")),
        &[
            ("R1", "A1 & A2"),
            ("R2", "G1"),
            ("A1", ""),
            ("A2", ""),
            ("G1", ""),
            ("G2", ""),
        ],
    );
    assert_eq!(set_aside(&m), ["R1 needs A1; A2 (offered)"]);
    // One that needs a course more on some way only when that way needs another as well.
    let required = "  r: { type: all, category: major, courses: [R1, R2, R3] }\n";
    let m = metrics(
        &format!("{required}{}", pool("a", 1, "A1, A2, A3")),
        &[
            ("R1", "A1 & A2"),
            ("R2", "A1 | A2"),
            ("R3", "X1"),
            ("A1", ""),
            ("A2", ""),
            ("A3", ""),
        ],
    );
    assert_eq!(counted(&m), (2.0, 2), "X1, and A1 or A2");
    assert_eq!(
        set_aside(&m),
        ["R1 needs A1; A2 (offered)", "R3 needs X1 (outside)"]
    );
}

#[test]
fn an_option_that_never_works_says_why() {
    let only = |requirements: String, courses: &[(&str, &str)]| {
        let m = metrics(&requirements, courses);
        (counted(&m), limited(&m))
    };
    let one = |line: &str| vec![line.to_string()];
    let required = "  r: { type: all, category: major, courses: [R1] }\n";
    // It takes the place of what the rest needs. Of a pair, one course needs nothing itself.
    assert_eq!(
        only(
            format!("{required}{}", pool("e", 1, "E1, '{E2, E3}'")),
            &[("R1", "E1"), ("E1", ""), ("E2", "X1"), ("E3", "")]
        ),
        ((1.0, 0), one("{E2, E3} no leaves_out_needed"))
    );
    // A course from outside would do, and so would one in the degree that needs another.
    assert_eq!(
        only(
            pool("e", 1, "E1, E2, E3"),
            &[("E1", "X1"), ("E2", "E1 | X2"), ("E3", "")]
        ),
        (
            (1.0, 0),
            vec![
                "E1 no outside_degree; needs X1; outside X1".to_string(),
                "E2 no outside_degree; needs E1 | X2; outside X1, X2".to_string()
            ]
        )
    );
    // What needs one is not itself needed, but comes with it.
    let path = |id: &str, courses: &str| {
        format!("{{ id: {id}, name: {id}, requirements: [{{ type: all, courses: [{courses}] }}] }}")
    };
    let paths = |category: &str, first: &str| {
        let options = [path("p", first), path("q", "Q1")].join(", ");
        format!("  o: {{ type: one_of, category: {category}, options: [{options}] }}\n")
    };
    let courses = [
        ("E1", "G1"),
        ("E2", ""),
        ("G1", ""),
        ("G2", "X1"),
        ("Q1", ""),
    ];
    let never = one("E1 no outside_degree; needs G1; outside X1");
    let either = pool("e", 1, "E1, E2");
    for with_g1 in [
        paths("gen_ed", "G1, G2"),
        "  g: { type: select, category: gen_ed, count: 1, from: { courses: ['[G1, G2]', Q1] } }\n"
            .to_string(),
    ] {
        assert_eq!(
            only(format!("{either}{with_g1}"), &courses),
            ((1.0, 0), never.clone()),
            "{with_g1}"
        );
    }
    // A path names what it takes in more than one way.
    assert_eq!(
        only(paths("major", "'[G1, G2]'"), &courses),
        ((1.0, 0), one("p no outside_degree; needs X1; outside X1"))
    );
    // Nothing a path leaves to choose does without one.
    let choice = "  o: { type: one_of, category: major, options: [{ id: p, name: p, requirements: [{ type: select, count: 1, from: { courses: [G2, G3] } }] }, { id: q, name: q, requirements: [{ type: all, courses: [Q1] }] }] }\n";
    assert_eq!(
        only(choice.into(), &[("G2", "X1"), ("G3", "X2"), ("Q1", "")]),
        ((1.0, 0), one("p no outside_degree; outside X1, X2"))
    );
    // What a path names comes with all that can be chosen inside it, however deep.
    for inside in [
        "{ type: select, count: 1, from: { courses: [G1, G3] } }",
        "{ type: one_of, options: [{ id: s, name: s, requirements: [{ type: all, courses: [G1] }] }, { id: t, name: t, requirements: [{ type: all, courses: [G3] }] }] }",
    ] {
        let path = format!("{{ id: p, name: p, requirements: [{{ type: all, courses: [G2] }}, {inside}] }}");
        let paths = format!("  o: {{ type: one_of, category: gen_ed, options: [{path}] }}\n");
        let m = metrics(
            &format!("{either}{paths}"),
            &[("E1", "G1"), ("E2", ""), ("G1", ""), ("G2", "X1"), ("G3", "")],
        );
        assert_eq!(limited(&m), never, "{inside}");
    }
    // The groups take all the picks, so there is no room for E3.
    let groups = "  g: { type: select, category: major, from: { courses: [E3], groups: [{ id: a, courses: [E1, E2] }] } }\n";
    assert_eq!(
        only(groups.into(), &[("E1", ""), ("E2", ""), ("E3", "")]),
        ((2.0, 0), one("E3 no not_together"))
    );
}

#[test]
fn a_choice_outside_the_major_is_a_choice_too() {
    // Everyone takes one of two, and E1 needs one of the same two.
    let either = pool("e", 1, "E1, E2");
    let gen_ed =
        |entry: &str| format!("  g: {{ type: all, category: gen_ed, courses: [{entry}] }}\n");
    let courses = [("E1", "G1 | G2"), ("E2", "G1"), ("G1", ""), ("G2", "")];
    let m = metrics(&format!("{either}{}", gen_ed("'{G1, G2}'")), &courses);
    assert_eq!(counted(&m), (2.0, 0));
    // Not always so for E2, but G2 is interchangeable with G1.
    assert_eq!(usable(&m), [("e", 2, 0, 0)]);
    let pick = "  g: { type: select, category: gen_ed, count: 1, from: { courses: [G1, G2] } }\n";
    let m = metrics(&format!("{either}{pick}"), &courses);
    assert_eq!(limited(&m), ["E2 some other_choice; needs G1"]);
    // G1 comes with whatever is chosen, by way of the path or inside it.
    let path = |inside: &str| {
        format!("  g: {{ type: one_of, category: gen_ed, options: [{{ id: p, name: p, requirements: [{{ type: {inside} }}] }}] }}\n")
    };
    for inside in [
        "all, courses: [G1]",
        "select, count: 1, from: { courses: ['[G1, G2]', '[G1, G3]'] }",
    ] {
        let m = metrics(
            &format!("{either}{}", path(inside)),
            &[("E1", "G1"), ("E2", ""), ("G1", ""), ("G2", ""), ("G3", "")],
        );
        assert_eq!(usable(&m), [("e", 2, 0, 0)], "{inside}");
    }
    // Groups without room for a choice are taken by every student.
    let groups = "  g: { type: select, category: gen_ed, count: 2, from: { groups: [{ id: a, courses: [G1] }, { id: b, courses: [G2] }] } }\n";
    let m = metrics(&format!("{either}{groups}"), &courses);
    assert_eq!(usable(&m), [("e", 2, 0, 0)]);
}

#[test]
fn a_report_on_more_options_than_it_has_room_for_is_cut_and_says_so() {
    let names: Vec<String> = (0..80).map(|i| format!("B{i}")).collect();
    let needs: Vec<String> = (0..80).map(|i| format!("X{i} | Y{i} | Z{i}")).collect();
    let mut courses: Vec<(&str, &str)> = names
        .iter()
        .zip(&needs)
        .map(|(name, needs)| (name.as_str(), needs.as_str()))
        .collect();
    courses.push(("A1", ""));
    let pools = |number: usize| {
        let pools =
            (0..number).map(|i| pool(&format!("p{i:02}"), 1, &format!("A1, {}", names.join(", "))));
        metrics(&pools.collect::<Vec<_>>().concat(), &courses)
    };
    let cut = |m: &DocumentMetrics| {
        let rows = by_requirement(m);
        (rows.usable_options.len(), rows.usable_options_cut)
    };
    assert_eq!(cut(&pools(5)), (5, false));
    let many = pools(40);
    let (rows, is_cut) = cut(&many);
    assert!(is_cut && rows > 5 && rows < 40, "{rows}");
    assert_eq!(counted(&many), (1.0, 0));
}

#[test]
fn a_major_without_a_choice_has_one_way_and_a_degree_without_a_major_none() {
    let fixed = metrics(
        "  r: { type: all, category: major, courses: [R1] }\n",
        &[("R1", "")],
    );
    assert_eq!(
        (fixed.effective_choice_ways, fixed.effective_choice_bits),
        (Some(1.0), Some(0.0))
    );
    assert_eq!(fixed.usable_choice_share, Some(1.0));
    assert_empty(&by_requirement(&fixed).usable_options);
    let none = metrics(
        "  r: { type: all, category: gen_ed, courses: [R1] }\n",
        &[("R1", "")],
    );
    assert_eq!(
        (none.effective_choice_ways, none.effective_choice_method),
        (None, None)
    );
    assert_eq!(none.usable_choice_share, None);
}

#[test]
fn an_option_that_works_only_with_some_choices_says_what_it_needs() {
    let courses = [
        ("M1", ""),
        ("M2", ""),
        ("P1", "M1 | X1"),
        ("P2", "(M1 & X1) | M2"),
        ("P3", "M1 & (M2 | X1)"),
        ("P4", ""),
        ("X1", ""),
        ("P5", "P4 & M1"),
    ];
    let m = metrics(
        &format!(
            "{}{}",
            pool("m", 1, "M1, M2"),
            pool("p", 1, "P1, P2, P3, '[P4, P5]', '{P1, P4}'")
        ),
        &courses,
    );
    assert_eq!(usable(&m)[1], ("p", 1, 3, 1));
    let said: Vec<_> = by_requirement(&m).usable_options[1]
        .limited
        .iter()
        .map(|l| {
            (
                l.option.as_str(),
                l.works,
                l.needs.as_deref().unwrap_or("-"),
            )
        })
        .collect();
    assert_eq!(
        said,
        [
            // From outside the degree only where nothing in it would do.
            ("P1", Works::Some, "M1"),
            ("P2", Works::Some, "M2"),
            ("P3", Works::No, "M1 & M2"),
            ("[P4, P5]", Works::Some, "M1"),
        ]
    );
}

/// Courses by number, one bit for each.
type Courses = u32;

/// A small major, as the text of its degree and as sets to check it by.
struct RandomMajor {
    text: String,
    /// How many courses there are.
    size: usize,
    /// Every way to fill each requirement.
    ways: Vec<Vec<Courses>>,
    /// What each course needs: any one of each of these.
    needs: Vec<Vec<Courses>>,
}

impl RandomMajor {
    /// The fewest courses that make `path` complete, by trying every set of them.
    fn to_add(&self, path: Courses) -> usize {
        let taken = (0..self.size).filter(|course| path >> course & 1 == 1);
        let needs: Vec<Courses> = taken
            .flat_map(|course| self.needs[course].clone())
            .collect();
        let is_enough = |added: &Courses| needs.iter().all(|any| any & (path | added) != 0);
        let sets = (0..1 << self.size).filter(is_enough);
        sets.map(|added: Courses| added.count_ones() as usize)
            .min()
            .expect("all of them are enough")
    }
}

/// The needs of a course: none, one or two, each met by any of one or two other courses.
fn random_needs(random: &mut Rng, course: usize, size: usize) -> Vec<Courses> {
    let count = [0, 0, 1, 1, 2][random.usize(0..5)];
    let needs = (0..count).map(|_| {
        let others = (0..random.usize(1..3)).map(|_| random.usize(0..size));
        let others = others.filter(|&other| other != course);
        others.fold(0, |any, other| any | 1 << other)
    });
    needs.filter(|&need| need != 0).collect()
}

/// A requirement: one of two lists, or a number of courses from a pool.
fn random_requirement(random: &mut Rng, place: usize, size: usize) -> (String, Vec<Courses>) {
    let mut courses: Vec<usize> = (0..size).collect();
    random.shuffle(&mut courses);
    courses.truncate(random.usize(2..6));
    let set_of = |courses: &[usize]| courses.iter().fold(0, |set, course| set | 1 << course);
    let names: Vec<String> = courses.iter().map(|course| format!("C{course}")).collect();
    if random.usize(0..4) == 0 {
        let path = |id: &str, names: &[String]| {
            format!(
                "{{ id: {id}, name: {id}, requirements: [{{ type: all, courses: [{}] }}] }}",
                names.join(", ")
            )
        };
        let (first, others) = (path("a", &names[..1]), path("b", &names[1..]));
        let text = format!(
            "  r{place}: {{ type: one_of, category: major, options: [{first}, {others}] }}\n"
        );
        return (text, vec![set_of(&courses[..1]), set_of(&courses[1..])]);
    }
    let picks = random.usize(1..courses.len());
    let names = names.join(", ");
    let text = format!("  r{place}: {{ type: select, category: supporting, count: {picks}, from: {{ courses: [{names}] }} }}\n");
    let whole = set_of(&courses);
    let sets = (0..=whole).filter(|set| set & !whole == 0 && set.count_ones() as usize == picks);
    (text, sets.collect())
}

fn random_major(random: &mut Rng) -> RandomMajor {
    let size = random.usize(6..11);
    let needs: Vec<_> = (0..size)
        .map(|course| random_needs(random, course, size))
        .collect();
    let (requirements, ways): (Vec<String>, Vec<_>) = (0..random.usize(2..5))
        .map(|place| random_requirement(random, place, size))
        .unzip();
    let any = |need: &Courses| {
        let courses = (0..size).filter(|course| need >> course & 1 == 1);
        let courses: Vec<String> = courses.map(|course| format!("C{course}")).collect();
        format!("({})", courses.join(" | "))
    };
    let courses = needs.iter().enumerate().map(|(course, needs)| {
        let needs: Vec<String> = needs.iter().map(any).collect();
        let needs = needs.join(" & ");
        format!("  C{course}: {{ name: C, prefix: C, number: '{course}', credits: 3, prerequisites: '{needs}' }}\n")
    });
    let text = format!(
        "degree: {{ name: T, degree_type: BS, system_type: semester }}\nrequirements:\n{}courses:\n{}",
        requirements.concat(),
        courses.collect::<Vec<_>>().concat()
    );
    RandomMajor {
        text,
        size,
        ways,
        needs,
    }
}

#[test]
fn the_count_is_that_of_every_path_checked_one_by_one() {
    let mut random = Rng::with_seed(2026);
    let mut by_courses_to_add = [0; 4];
    for _ in 0..2_000 {
        let major = random_major(&mut random);
        let mut paths = vec![0];
        for each in &major.ways {
            let longer = paths
                .iter()
                .flat_map(|path| each.iter().map(move |way| path | way));
            paths = longer.collect();
        }
        // Many paths are the same courses, picked for other requirements.
        let mut known = std::collections::HashMap::new();
        let to_add = paths
            .iter()
            .map(|&path| *known.entry(path).or_insert_with(|| major.to_add(path)));
        let to_add: Vec<usize> = to_add.collect();
        let fewest = *to_add.iter().min().expect("a path");
        let number = |paths: usize| u32::try_from(paths).ok().map(f64::from);
        let counting = to_add.iter().filter(|&&added| added == fewest).count();
        let (m, text) = (read(&major.text), &major.text);
        assert_eq!(m.nominal_choice_ways, number(paths.len()), "{text}");
        assert_eq!(m.courses_to_add, Some(fewest), "{text}");
        assert_eq!(m.effective_choice_ways, number(counting), "{text}");
        by_courses_to_add[fewest.min(3)] += 1;
    }
    let [none, one, two, _] = by_courses_to_add;
    assert!(
        none > 1_000 && one > 300 && two > 10,
        "{by_courses_to_add:?} degrees by courses to add"
    );
}

/// A degree whose count is known, estimated as if it were too large to count.
fn estimated(text: &str) -> (f64, f64) {
    let (program, _) = parse_degree_auto(text).expect("parses");
    let reader = PoolReader::new(&program.courses, &program.requirements);
    let parts = laid_out(&reader, &program.requirements, None, 5);
    let is_major = |part: &&Part| {
        let category = part.req.category.as_deref();
        category != Some("gen_ed") && category != Some("elective")
    };
    let (of_major, others): (Vec<&Part>, Vec<&Part>) = parts.iter().partition(is_major);
    let lists = Lists::read(&reader, &parts);
    let all: Vec<&Part> = parts.iter().collect();
    let requisites = requisites_of(&program, &reader, &lists, &all).expect("few enough needs");
    let major = Major::new(&requisites, &lists, &of_major, &others);
    let mut major = major.expect("not too many");
    major.allow_the_fewest().expect("not too many");
    let estimate = major.estimate().expect("not too many");
    estimate.expect("enough hits")
}

#[test]
fn an_estimate_is_within_its_margin_of_the_count_and_the_same_every_time() {
    let of = |name: &str| {
        let file = format!(
            "tests/assets/degrees/colorado-state-university-{name}-calc-ready.unified.json"
        );
        std::fs::read_to_string(file).expect("the fixture")
    };
    for (name, ways) in [
        ("artificial-intelligence-machine-learning", 6_063_552.0_f64),
        ("computer-science", 831_508_713_720.0),
        ("human-centered-computing", 184_514_760.0),
        ("software-engineering", 32_760.0),
    ] {
        let text = of(name);
        let (bits, margin) = estimated(&text);
        // Twice the 95% margin, which a right one passes 9,999 times of 10,000.
        assert!(
            (bits - ways.log2()).abs() < 2.0 * margin,
            "{name}: {bits} ± {margin}, not {}",
            ways.log2()
        );
        assert!(margin > 0.0 && margin < 0.1, "{name}: {margin}");
        assert_eq!(estimated(&text), (bits, margin), "{name}");
    }
}

#[test]
fn an_option_says_what_the_courses_it_needs_need_from_outside_the_degree() {
    let courses = [
        ("A1", ""),
        ("A2", "A3"),
        ("A3", "X1 & A1"),
        ("A4", "A3 | A1"),
        ("A5", "A6 & X2"),
        ("A6", "A5"),
        ("A7", "A3 | A5"),
        ("X1", ""),
        ("X2", ""),
    ];
    let m = metrics(
        &pool("a", 2, "A1, A2, A3, A4, A5, A6, A7, '[A2, A3]'"),
        &courses,
    );
    let row = &by_requirement(&m).usable_options[0];
    assert_eq!((row.every, row.some, row.no), (1, 1, 6));
    let said = row
        .limited
        .iter()
        .map(|l| (l.option.as_str(), l.outside.join("; ")));
    let said: Vec<_> = said.collect();
    let expected = [
        ("A2", "X1"),
        ("A3", "X1"),
        ("A4", ""),
        // Each needs the other, and one of them X2.
        ("A5", "X2"),
        ("A6", "X2"),
        ("A7", "X1; X2"),
        ("[A2, A3]", "X1"),
    ];
    assert_eq!(
        said,
        expected.map(|(option, outside)| (option, outside.to_string()))
    );
}

#[test]
fn groups_are_counted_with_the_needs_of_their_options() {
    let courses = [
        ("A1", ""),
        ("A2", ""),
        ("A3", ""),
        ("B1", "A1"),
        ("B2", ""),
        ("C1", ""),
    ];
    let groups = |rest: &str, c: &str| {
        let group = |id: &str, courses: &str| format!("{{ id: {id}, courses: [{courses}] }}");
        let groups = [group("a", "A1, A2"), group("b", "B1, B2"), group("c", c)].join(", ");
        metrics(
            &format!("  g: {{ type: select, category: major, {rest} }} }}\n")
                .replace("GROUPS", &format!("groups: [{groups}]")),
            &courses,
        )
    };
    // One from each of two groups. B1 needs A1, which two groups have: 3 of the 4 ways with a
    // and b, all 4 with a and c, and 3 of 4 with b and c.
    let two = groups("from: { GROUPS, groups_required: 2", "A1, C1");
    assert_eq!(
        (two.nominal_choice_ways, two.effective_choice_ways),
        (Some(12.0), Some(10.0))
    );
    assert_eq!(usable(&two), [("g", 4, 1, 0)]);
    // Any three of the six entries. Without A1 in either group, B1 has 3 pairs beside it.
    let three = groups("count: 3, from: { GROUPS, groups_required: 1", "A1, C1");
    assert_eq!(
        (three.nominal_choice_ways, three.effective_choice_ways),
        (Some(20.0), Some(17.0))
    );

    // Two from the same group: C1 is alone in its group, so it is never taken.
    let alone = groups("from: { GROUPS, groups_required: 1, per_group: 2", "C1");
    assert_eq!(
        (alone.nominal_choice_ways, alone.effective_choice_ways),
        (Some(2.0), Some(1.0))
    );
    assert_eq!(usable(&alone), [("g", 2, 0, 3)]);
}

#[test]
fn a_list_with_nothing_to_choose_is_taken_by_every_student() {
    // G1 needs A1, so a student who picks A2 lacks something for it.
    let gen_ed = "  g: { type: select, category: gen_ed, count: 1, from: { courses: [G1] } }\n";
    let m = metrics(
        &format!("{}{gen_ed}", pool("a", 1, "A1, A2")),
        &[("A1", ""), ("A2", ""), ("G1", "A1")],
    );
    assert_eq!(m.effective_choice_ways, Some(1.0));
}

#[test]
fn a_general_education_option_is_of_use_whatever_the_others_in_its_list_lack() {
    // Two of three, of which only G1 has what it needs.
    let gen_ed =
        "  g: { type: select, category: gen_ed, count: 2, from: { courses: [G1, G2, G3] } }\n";
    let m = metrics(
        &format!("{}{gen_ed}", pool("a", 1, "A1, A2")),
        &[
            ("A1", ""),
            ("A2", "G1"),
            ("G1", ""),
            ("G2", "X1"),
            ("G3", "X1"),
            ("X1", ""),
        ],
    );
    assert_eq!(m.effective_choice_ways, Some(2.0));
}

#[test]
fn an_option_with_two_forms_that_need_the_same_course_needs_it() {
    // Without M1 a student has N1, and one of N1 and N2 in any case.
    let m = metrics(
        &[
            pool("m", 1, "M1, N1"),
            pool("n", 1, "N1, N2"),
            pool("p", 1, "'{P1, P2}', P3"),
        ]
        .concat(),
        &[
            ("M1", ""),
            ("N1", ""),
            ("N2", ""),
            ("P1", "M1 & N1"),
            ("P2", "M1 & N2"),
            ("P3", ""),
        ],
    );
    assert_eq!(
        (m.nominal_choice_ways, m.effective_choice_ways),
        (Some(8.0), Some(6.0))
    );
    assert_eq!(usable(&m)[2], ("p", 1, 1, 0));
    assert_eq!(
        limited(&m),
        ["{P1, P2} some other_choice; needs M1 & N1 | M1 & N2"]
    );
    // What both need is said once.
    let m = metrics(
        &format!("{}{}", pool("m", 1, "M1, N1"), pool("p", 1, "'{P1, P2}'")),
        &[("M1", ""), ("N1", ""), ("P1", "M1"), ("P2", "M1")],
    );
    assert_eq!(limited(&m), ["N1 no leaves_out_needed"]);
    let m = metrics(
        &format!(
            "{}{}",
            pool("m", 1, "M1, N1"),
            pool("p", 1, "'{P1, P2}', P3")
        ),
        &[
            ("M1", ""),
            ("N1", ""),
            ("P1", "M1"),
            ("P2", "M1"),
            ("P3", ""),
        ],
    );
    assert_eq!(limited(&m), ["{P1, P2} some other_choice; needs M1"]);
}

#[test]
fn courses_of_two_pairs_in_a_list_are_told_apart() {
    // Both need A2: A1 takes its place, and B1 is beside it.
    let m = metrics(
        "  r: { type: all, category: major, courses: ['{A1, A2}', '{B1, B2}'] }\n",
        &[("A1", "A3"), ("A2", ""), ("B1", "A3"), ("B2", "")],
    );
    assert_eq!(
        limited(&m),
        [
            "A1 no outside_degree; needs A3; outside A3",
            "B1 no outside_degree; needs A3; outside A3"
        ]
    );
    // R1 needs C1 or D1, and R2 takes the pick that D1 is in, so A1 leaves R1 without. B1 does
    // no more for the rest than A1 does, and is not in the way.
    let pair_and_pair =
        "  r: { type: all, category: major, courses: [R1, R2, '{A1, C1}', '{B1, B2}'] }\n";
    let m = metrics(
        &format!("{pair_and_pair}{}", pool("p", 1, "'{C1, D1}', P1")),
        &[
            ("R1", "D1"),
            ("R2", "P1"),
            ("A1", ""),
            ("B1", ""),
            ("B2", ""),
            ("C1", ""),
            ("D1", ""),
            ("P1", ""),
        ],
    );
    assert_eq!(
        limited(&m),
        ["{C1, D1} no leaves_out_needed", "A1 no leaves_out_needed"]
    );
}

#[test]
fn a_pool_with_more_sets_than_a_number_holds_is_drawn_from() {
    // 100 of 200 is 195.8 bits. Of the other pick, one option of two needs a course from
    // outside, so half of the ways are left, whichever are drawn.
    let names: Vec<String> = (0..200).map(|i| format!("B{i}")).collect();
    let mut courses: Vec<(&str, &str)> = names.iter().map(|name| (name.as_str(), "")).collect();
    courses.extend([("A1", ""), ("A2", "X1"), ("X1", "")]);
    let m = metrics(
        &format!(
            "{}{}",
            pool("a", 1, "A1, A2"),
            pool("b", 100, &names.join(", "))
        ),
        &courses,
    );
    assert_eq!(m.effective_choice_method, Some(ChoiceMethod::Sampled));
    assert_eq!(m.effective_choice_error_bits, Some(0.0));
    let share = m.usable_choice_share.expect("share");
    assert!((share - 0.5).abs() < 1e-9, "{share}");
    assert_eq!(usable(&m), [("a", 1, 0, 1), ("b", 200, 0, 0)]);

    // One option of the large pool needs another one of it. Both are picked in a quarter of the
    // ways, and the first alone in a quarter, near enough: 100/200 * 100/199.
    courses[0].1 = "B1";
    courses.push(("C1", "X1"));
    let m = metrics(&pool("b", 100, &names.join(", ")), &courses);
    let share = m.usable_choice_share.expect("share");
    let margin = m.effective_choice_error_bits.expect("an estimate");
    let expected = 1.0 - 0.5 * 100.0 / 199.0;
    assert!(
        (share.log2() - f64::log2(expected)).abs() < 2.0 * margin && margin < 0.01,
        "{share} ± {margin} bits"
    );
}

#[test]
fn only_the_whole_of_a_free_elective_is_cut_to_the_credits_left() {
    // The list in it takes the two it asks for, as it does when the ways are counted on paper.
    let list = "{ type: select, count: 2, from: { courses: [A1, A2, A3, A4] } }";
    let m = metrics(
        &format!("  o: {{ type: one_of, category: major, fills_to_total: true, credits: 200, options: [{{ id: p, name: p, requirements: [{list}] }}] }}\n  r: {{ type: select, category: gen_ed, count: 1, credits: 118, from: {{ courses: [G1] }} }}\n"),
        &[
            ("A1", ""),
            ("A2", ""),
            ("A3", "A1"),
            ("A4", ""),
            ("G1", ""),
        ],
    );
    assert_eq!((m.nominal_choice_ways, counted(&m)), (Some(6.0), (4.0, 0)));
}
