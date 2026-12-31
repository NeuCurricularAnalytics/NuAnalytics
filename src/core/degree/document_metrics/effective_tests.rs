//! Effective choice against a check of every path, and on degrees worked out by hand.

use std::collections::BTreeSet;

use fastrand::Rng;

use super::{
    ChoiceByRequirement, ChoiceMethod, DocumentMetrics, Works, DEFAULT_ELECTIVE_MIN_OPTIONS,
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
    let limited = &by_requirement(&m).usable_options[2].limited[0];
    assert_eq!(
        (limited.option.as_str(), limited.works),
        ("C5", Works::Some)
    );
    assert_eq!(
        (limited.needs.as_deref(), limited.outside_degree),
        (Some("A3"), false)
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
    let limited: Vec<_> = by_requirement(&m).usable_options[0]
        .limited
        .iter()
        .map(|l| (l.option.as_str(), l.outside_degree))
        .collect();
    assert_eq!(limited, [("D2", false), ("D3", true)]);

    // With one pick, D2 competes with what it needs, which is in the degree.
    let one = metrics(&pool("d", 1, "D1, D2, D3, D4"), &courses);
    assert_eq!(one.effective_choice_ways, Some(2.0));
    let d2 = &by_requirement(&one).usable_options[0].limited[0];
    assert_eq!(
        (d2.option.as_str(), d2.works, d2.outside_degree),
        ("D2", Works::No, false)
    );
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
        assert!(
            by_requirement(&m).usable_options[0].limited[0].outside_degree,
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
fn what_every_path_needs_is_set_aside_and_said() {
    let set_aside = |m: &DocumentMetrics| {
        let each = m.needs_set_aside.iter();
        each.map(|a| (a.of.clone(), a.needs.join("; "), a.outside_degree))
            .collect::<Vec<_>>()
    };
    let owned = |of: &str, needs: &str, outside: bool| (of.to_string(), needs.to_string(), outside);

    // A required course needs X1 from outside: every student pays, whatever they choose.
    let required = "  r: { type: all, category: major, courses: [R1] }\n";
    let m = metrics(
        &format!("{required}{}", pool("a", 1, "A1, A2")),
        &[("R1", "X1 & A1"), ("A1", ""), ("A2", ""), ("X1", "")],
    );
    assert_eq!(m.effective_choice_ways, Some(1.0), "A1 is still needed");
    assert_eq!(set_aside(&m), [owned("R1", "X1", true)]);

    // Every option of the pool needs something from outside. A2's other need still counts.
    let m = metrics(
        &format!("{}{}", pool("a", 1, "A1, A2"), pool("b", 1, "B1, B2")),
        &[
            ("A1", "X1"),
            ("A2", "X2 & B1"),
            ("B1", ""),
            ("B2", ""),
            ("X1", ""),
            ("X2", ""),
        ],
    );
    assert_eq!(
        (m.nominal_choice_ways, m.effective_choice_ways),
        (Some(4.0), Some(3.0))
    );
    assert_eq!(set_aside(&m), [owned("a", "X1; X2", true)]);

    // A required course needs both options of one pick, so no student has them.
    let m = metrics(
        &format!("{required}{}", pool("a", 1, "A1, A2")),
        &[("R1", "A1 & A2"), ("A1", ""), ("A2", "")],
    );
    assert_eq!(m.effective_choice_ways, Some(2.0));
    assert_eq!(set_aside(&m), [owned("R1", "A1; A2", false)]);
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

/// Courses by number.
type Courses = BTreeSet<usize>;

/// A small major, as the text of its degree and as sets to check it by.
struct RandomMajor {
    text: String,
    /// Every way to fill each requirement.
    ways: Vec<Vec<Courses>>,
    /// What each course needs: any one of each of these.
    needs: Vec<Vec<Courses>>,
}

/// The needs of a course: none, one or two, each met by any of one or two other courses.
fn random_needs(random: &mut Rng, course: usize, size: usize) -> Vec<Courses> {
    let count = [0, 0, 1, 1, 2][random.usize(0..5)];
    let needs = (0..count).map(|_| {
        let others = (0..random.usize(1..3)).map(|_| random.usize(0..size));
        others.filter(|&other| other != course).collect::<Courses>()
    });
    needs.filter(|need| !need.is_empty()).collect()
}

/// A requirement: one of two lists, or a number of courses from a pool.
fn random_requirement(random: &mut Rng, place: usize, size: usize) -> (String, Vec<Courses>) {
    let mut courses: Vec<usize> = (0..size).collect();
    random.shuffle(&mut courses);
    courses.truncate(random.usize(2..6));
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
        let others = courses[1..].iter().copied().collect();
        return (text, vec![Courses::from([courses[0]]), others]);
    }
    let picks = random.usize(1..courses.len());
    let names = names.join(", ");
    let text = format!("  r{place}: {{ type: select, category: supporting, count: {picks}, from: {{ courses: [{names}] }} }}\n");
    let sets = (0_u32..1 << courses.len()).filter(|set| set.count_ones() as usize == picks);
    let ways = sets.map(|set| {
        let taken = courses
            .iter()
            .enumerate()
            .filter(|(i, _)| set >> i & 1 == 1);
        taken.map(|(_, course)| *course).collect()
    });
    (text, ways.collect())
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
        let courses: Vec<String> = need.iter().map(|course| format!("C{course}")).collect();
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
    RandomMajor { text, ways, needs }
}

#[test]
fn the_count_is_that_of_every_path_checked_one_by_one() {
    let mut random = Rng::with_seed(2026);
    let (mut some, mut none) = (0, 0);
    for _ in 0..2_000 {
        let RandomMajor { text, ways, needs } = random_major(&mut random);
        let mut paths = vec![Courses::new()];
        for each in &ways {
            let longer = paths
                .iter()
                .flat_map(|path| each.iter().map(move |way| path | way));
            paths = longer.collect();
        }
        let is_complete = |path: &&Courses| {
            let mut needs = path.iter().flat_map(|&course| &needs[course]);
            needs.all(|any| any.iter().any(|course| path.contains(course)))
        };
        let number = |paths: usize| u32::try_from(paths).ok().map(f64::from);
        let complete = paths.iter().filter(is_complete).count();
        let m = read(&text);
        assert_eq!(m.nominal_choice_ways, number(paths.len()), "{text}");
        if complete == 0 {
            none += 1;
            assert!(!m.needs_set_aside.is_empty(), "{text}");
        } else {
            some += 1;
            assert_eq!(m.effective_choice_ways, number(complete), "{text}");
            assert_empty(&m.needs_set_aside);
        }
    }
    assert!(
        some > 1_000 && none > 100,
        "{some} with a complete path, {none} without"
    );
}
