//! Each rule for a requirement's credits, on degrees small enough to work out by hand.

use super::{ChoiceByRequirement, DocumentMetrics, DEFAULT_ELECTIVE_MIN_OPTIONS};
use crate::core::degree::parse_degree_auto;
use crate::test_util::assert_empty;

/// Metrics of a degree with the given `total_credits` line and requirements, over a catalog
/// of forty 3-credit courses `X1` to `X40`, four 4-credit ones `L1` to `L4`, a 1-credit lab
/// `LAB1`, and `SEM1`, which carries no credit.
fn metrics(total: &str, requirements: &str) -> DocumentMetrics {
    metrics_with(total, requirements, DEFAULT_ELECTIVE_MIN_OPTIONS)
}

fn metrics_with(total: &str, requirements: &str, elective_min: usize) -> DocumentMetrics {
    let course = |prefix: &str, number: usize, credits: f32| {
        format!("  {prefix}{number}: {{ name: C, prefix: {prefix}, number: '{number}', credit_hours: {credits} }}\n")
    };
    let courses: String = (1..=40)
        .map(|n| course("X", n, 3.0))
        .chain((1..=4).map(|n| course("L", n, 4.0)))
        .chain([course("LAB", 1, 1.0), course("SEM", 1, 0.0)])
        .collect();
    let text = format!(
        "degree:\n  name: Test\n  degree_type: BS\n  system_type: semester\n{total}requirements:\n{requirements}courses:\n{courses}"
    );
    let (program, _) = parse_degree_auto(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    DocumentMetrics::of(&program, elective_min)
}

/// What is said of each requirement.
fn by_requirement(metrics: &DocumentMetrics) -> &ChoiceByRequirement {
    metrics.by_requirement.as_ref().expect("asked for")
}

/// `X{from}` to `X{to}`, as a YAML list.
fn courses(from: usize, to: usize) -> String {
    let names: Vec<_> = (from..=to).map(|n| format!("X{n}")).collect();
    format!("[{}]", names.join(", "))
}

const TOTAL_120: &str = "  total_credits: 120\n";

/// The 120-credit degree of issue 27: 60 credits required, 1 of 3 courses, 3 of 20, 18 open
/// credits of general education, and 40 stated credits of free electives, of which 30 are
/// needed.
fn worked_example() -> String {
    format!(
        "  core: {{ type: all, category: major, courses: {} }}
  small: {{ type: select, category: major, count: 1, from: {{ courses: {} }} }}
  large: {{ type: select, category: major, count: 3, from: {{ courses: {} }} }}
  gen_ed: {{ type: select, category: gen_ed, credits: 18, from: {{ include: ['*:*'] }} }}
  free: {{ type: select, category: elective, credits: 40, from: {{ include: ['*:*'] }}, fills_to_total: true }}
",
        courses(1, 20),
        courses(21, 23),
        courses(21, 40),
    )
}

#[test]
fn the_worked_example_is_47_and_a_half_percent_elective() {
    let m = metrics(TOTAL_120, &worked_example());
    assert_eq!((m.pool_credits, m.open_credits), (9.0, 48.0));
    assert_eq!(m.laid_out_credits, 120.0);
    assert_eq!(m.elective_share, Some(57.0 / 120.0));
    assert_eq!((m.fixed_credits, m.either_or_credits), (60.0, 3.0));
}

#[test]
fn the_number_of_options_that_makes_a_pool_can_be_chosen_and_is_reported() {
    // At 3, the choice of 1 of 3 courses counts as a pool too.
    let m = metrics_with(TOTAL_120, &worked_example(), 3);
    assert_eq!((m.pool_credits, m.elective_min_options), (12.0, 3));
    assert_eq!(m.either_or_credits, 0.0);
    let m = metrics(TOTAL_120, &worked_example());
    assert_eq!((m.elective_min_options, m.either_or_credits), (5, 3.0));
}

#[test]
fn a_select_is_worth_its_credits_or_its_picks_at_the_median() {
    for (what, select, pool) in [
        ("stated credits win", "count: 2, credits: 10, from: { courses: [X1, X2, X3, X4, X5] }", 10.0),
        // Four 4s and two 3s: the median is 4.
        ("picks at the median", "count: 2, from: { courses: [X1, X2, L1, L2, L3, L4] }", 8.0),
        // A lecture and its lab are one option of 5 credits, a pair of alternatives the lesser.
        ("a bundle is one option", "count: 1, from: { courses: ['[L1, LAB1]', '[L2, LAB1]', '[L3, LAB1]', '[L4, LAB1]', X1] }", 5.0),
        ("alternatives are one option", "count: 1, from: { courses: ['{L1, X1}', '{L2, X2}', '{L3, X3}', X4, X5] }", 3.0),
        ("a pattern lists the catalog's courses", "count: 2, from: { include: ['X:*'] }", 6.0),
        ("four are left when some are excluded by name and by pattern", "count: 1, from: { include: ['X:*'], exclude: [X1, 'X:6+'] }", 0.0),
        // The format's own rule: `exclude` is for the patterns.
        ("a listed course is never excluded", "count: 1, from: { courses: [X1, X2, X3, X4, X5], exclude: [X1, 'X:2+'] }", 3.0),
        // `X:9` is that course. Read as its thousand it would empty the pool.
        ("one number excludes one course", "count: 1, from: { include: ['X:*'], exclude: ['X:9'] }", 3.0),
    ] {
        let m = metrics(TOTAL_120, &format!("  r: {{ type: select, category: major, {select} }}\n"));
        assert_eq!(m.pool_credits, pool, "{what}");
    }
}

#[test]
fn a_pool_needs_enough_options_and_more_than_are_taken() {
    for (what, count, last, pool) in [
        ("four options", 1, 4, 0.0),
        ("five options", 1, 5, 3.0),
        ("all five taken", 5, 5, 0.0),
        ("four of five taken", 4, 5, 12.0),
    ] {
        let list = courses(1, last);
        let m = metrics(
            TOTAL_120,
            &format!("  r: {{ type: select, category: major, count: {count}, from: {{ courses: {list} }} }}\n"),
        );
        assert_eq!(m.pool_credits, pool, "{what}");
        assert_eq!(m.laid_out_credits, f64::from(count) * 3.0, "{what}");
    }
}

#[test]
fn a_select_by_credits_takes_enough_options_to_reach_them() {
    // 18 credits at a median of 4 is four and a half options, so all five are taken.
    let of = |credits: u32| {
        let m = metrics(
            TOTAL_120,
            &format!("  r: {{ type: select, category: major, credits: {credits}, from: {{ courses: [L1, L2, L3, L4, X1] }} }}\n"),
        );
        (m.pool_credits, m.laid_out_credits)
    };
    assert_eq!(of(18), (0.0, 18.0));
    assert_eq!(of(17), (17.0, 17.0), "four and a quarter is four");
}

#[test]
fn a_course_the_document_does_not_define_is_no_option() {
    let of = |last: &str| {
        let list = format!("[X1, X2, X3, X4, {last}]");
        metrics(
            TOTAL_120,
            &format!(
                "  r: {{ type: select, category: major, count: 1, from: {{ courses: {list} }} }}\n"
            ),
        )
        .pool_credits
    };
    assert_eq!((of("X5"), of("NONE1")), (3.0, 0.0));
}

#[test]
fn a_course_the_degree_already_requires_is_no_option_of_a_pool_that_excludes_used_ones() {
    let degree = |constraint: &str| {
        format!(
            "  core: {{ type: all, category: major, courses: [X1, X2] }}
  pick: {{ type: select, category: major, count: 1, from: {{ courses: {} }}{constraint} }}\n",
            courses(1, 6)
        )
    };
    assert_eq!(metrics(TOTAL_120, &degree("")).pool_credits, 3.0);
    let excluded = metrics(TOTAL_120, &degree(", constraints: { exclude_used: true }"));
    assert_eq!(excluded.pool_credits, 0.0, "four options are left");
}

#[test]
fn groups_count_their_options_together_and_a_count_beside_them_is_the_total() {
    let groups = |amount: &str| {
        let m = metrics(
            TOTAL_120,
            &format!("  r: {{ type: select, category: major, {amount} from: {{ groups: [{{ id: a, courses: [X1, X2, X3] }}, {{ id: b, courses: [X4, X5, X6] }}], groups_required: 2, per_group: 1 }} }}\n"),
        );
        (m.pool_credits, m.laid_out_credits)
    };
    assert_eq!(groups(""), (6.0, 6.0), "one from each of two");
    assert_eq!(groups("count: 4,"), (12.0, 12.0), "four in all");
    assert_eq!(groups("count: 6,"), (0.0, 18.0), "nothing left to choose");
    assert_eq!(
        groups("count: 1,"),
        (6.0, 6.0),
        "a count of groups, not of courses"
    );
    assert_eq!(
        groups("credits: 18,"),
        (0.0, 18.0),
        "credits that take them all"
    );
}

#[test]
fn an_open_slot_is_worth_its_credits_or_three_a_course() {
    for (what, slot, open) in [
        ("stated", "credits: 9, from: { include: ['*:*'] }", 9.0),
        (
            "three a course",
            "count: 2, from: { include: ['*:*'] }",
            6.0,
        ),
        (
            "beside named courses",
            "credits: 6, from: { courses: [X1], include: ['*:*'] }",
            6.0,
        ),
        (
            "satisfied elsewhere",
            "external_requirement: true, external_credits: 12",
            12.0,
        ),
    ] {
        let m = metrics(
            TOTAL_120,
            &format!("  r: {{ type: select, category: gen_ed, {slot} }}\n"),
        );
        assert_eq!((m.open_credits, m.laid_out_credits), (open, open), "{what}");
    }
}

#[test]
fn an_unnamed_course_is_worth_three_credits_or_one_where_the_degree_counts_courses() {
    for (each, slots, whole) in [(1, 7.0, 9.0), (2, 21.0, 27.0), (4, 21.0, 27.0)] {
        let text = format!(
            "degree: {{ name: T, degree_type: AB, system_type: semester, total_credits: 32 }}
requirements:
  open: {{ type: select, category: gen_ed, count: 7, from: {{ include: ['*:*'] }} }}
  empty: {{ type: select, category: major, count: 2, from: {{ include: ['NONE:*'] }} }}
courses:
  A1: {{ name: A, prefix: A, number: '1', credit_hours: {each} }}
  A2: {{ name: B, prefix: A, number: '2', credit_hours: {each} }}
"
        );
        let (program, _) = parse_degree_auto(&text).expect("parses");
        let m = DocumentMetrics::of(&program, DEFAULT_ELECTIVE_MIN_OPTIONS);
        assert_eq!(
            (m.open_credits, m.laid_out_credits),
            (slots, whole),
            "{each} each"
        );
    }
}

#[test]
fn an_external_block_of_any_type_is_open_unless_it_lists_its_courses() {
    for (what, block, open, laid_out) in [
        ("an empty all", "type: all, courses: []", 12.0, 12.0),
        ("an empty one_of", "type: one_of, options: []", 12.0, 12.0),
        (
            "an all with courses",
            "type: all, courses: [X1, X2]",
            0.0,
            6.0,
        ),
    ] {
        let m = metrics(TOTAL_120, &format!("  r: {{ {block}, category: gen_ed, external_requirement: true, external_credits: 12 }}\n"));
        assert_eq!(
            (m.open_credits, m.laid_out_credits),
            (open, laid_out),
            "{what}"
        );
    }
}

#[test]
fn one_option_written_two_ways_is_one_option() {
    // Four options each, however they are written.
    for list in [
        "['[L1, LAB1]', '[LAB1, L1]', X2, X3, X4]",
        "['{X1, NONE1}', X1, X2, X3, X4]",
        "[X1, X1, X2, X3, X4]",
    ] {
        let m = metrics(
            TOTAL_120,
            &format!(
                "  r: {{ type: select, category: major, count: 1, from: {{ courses: {list} }} }}\n"
            ),
        );
        assert_eq!(m.pool_credits, 0.0, "{list}");
    }
    let m = metrics(
        TOTAL_120,
        "  r: { type: all, category: major, courses: [X1, X1, X2] }\n",
    );
    assert_eq!(m.laid_out_credits, 6.0);
}

#[test]
fn a_course_with_an_impossible_number_of_credits_counts_for_none() {
    let text = "degree: { name: T, degree_type: BS, system_type: semester, total_credits: 10 }
requirements:
  r: { type: all, category: major, courses: [A1, A2] }
  p: { type: select, category: major, count: 1, from: { courses: [A1, A2, A3] } }
courses:
  A1: { name: A, prefix: A, number: '1', credit_hours: 3 }
  A2: { name: B, prefix: A, number: '2', credit_hours: 4 }
  A3: { name: C, prefix: A, number: '3', credit_hours: 4 }
";
    for credits in [-30.0, f32::INFINITY, f32::NEG_INFINITY, f32::NAN] {
        let (mut program, _) = parse_degree_auto(text).expect("parses");
        // Refused when a document is read, but a program can be built without one.
        program.courses.get_mut("A1").expect("A1").credit_hours = credits;
        let m = DocumentMetrics::of(&program, DEFAULT_ELECTIVE_MIN_OPTIONS);
        assert_eq!(
            (m.laid_out_credits, m.elective_share),
            (8.0, Some(0.0)),
            "{credits}"
        );
    }
}

/// A document is untrusted, and one of 16 MB is accepted: the work must grow with its size
/// and not with the square of it. Read once, this takes well under a second; comparing each
/// option with every other takes minutes.
#[test]
fn a_very_long_list_of_options_is_read_in_one_pass() {
    let pairs: Vec<String> = (1..=300)
        .flat_map(|a| (a + 1..=300).map(move |b| format!("'[A{a}, A{b}]'")))
        .collect();
    let courses: Vec<String> = (1..=300)
        .map(|n| format!("  A{n}: {{ name: A, prefix: A, number: '{n}', credit_hours: 3 }}"))
        .collect();
    let text = format!(
        "degree: {{ name: T, degree_type: BS, system_type: semester, total_credits: 120 }}
requirements:
  r: {{ type: select, category: major, count: 1, from: {{ courses: [{}] }} }}
courses:
{}",
        pairs.join(", "),
        courses.join("\n")
    );
    let (program, _) = parse_degree_auto(&text).expect("parses");
    let started = std::time::Instant::now();
    let m = DocumentMetrics::of(&program, DEFAULT_ELECTIVE_MIN_OPTIONS);
    assert_eq!(m.pool_credits, 6.0);
    assert!(
        started.elapsed().as_secs() < 10,
        "took {:?}",
        started.elapsed()
    );
}

#[test]
fn a_one_of_is_worth_the_median_of_each_kind_of_credit() {
    // Options worth, in pool credits, 0, 6 and 9, and in open credits 12, 0 and 0.
    let m = metrics(
        TOTAL_120,
        &format!(
            "  r:
    type: one_of
    category: major
    options:
      - {{ id: a, name: A, requirements: [{{ type: select, credits: 12, from: {{ include: ['*:*'] }} }}] }}
      - {{ id: b, name: B, requirements: [{{ type: select, count: 2, from: {{ courses: {0} }} }}] }}
      - {{ id: c, name: C, requirements: [{{ type: select, count: 3, from: {{ courses: {0} }} }}] }}
",
            courses(1, 6)
        ),
    );
    assert_eq!((m.pool_credits, m.open_credits), (6.0, 0.0));
    // The classes' medians added up, not the 9 that is the median of the options' totals.
    assert_eq!(m.laid_out_credits, 6.0);
}

#[test]
fn a_list_adds_its_bundles_and_the_least_of_its_alternatives() {
    let m = metrics(
        TOTAL_120,
        "  r: { type: all, category: major, courses: ['{L1, X1}', '[L2, LAB1]', X2] }\n",
    );
    assert_eq!(m.laid_out_credits, 3.0 + 5.0 + 3.0);
}

#[test]
fn a_free_elective_block_is_sized_whatever_it_is_drawn_from() {
    // "Free electives, upper division": the catalog's courses, so a pool and not an open slot.
    let m = metrics(
        TOTAL_120,
        &format!("  core: {{ type: all, category: major, courses: {} }}
  free: {{ type: select, category: elective, credits: 30, from: {{ include: ['*:1+'] }}, fills_to_total: true }}\n", courses(1, 36)),
    );
    assert_eq!((m.pool_credits, m.laid_out_credits), (12.0, 120.0));
}

#[test]
fn credits_are_given_without_floating_point_leftovers() {
    let text = "degree: { name: T, degree_type: BS, system_type: semester, total_credits: 10 }
requirements:
  r: { type: all, category: major, courses: [A1, A2, A3] }
courses:
  A1: { name: A, prefix: A, number: '1', credit_hours: 3.3 }
  A2: { name: B, prefix: A, number: '2', credit_hours: 3.3 }
  A3: { name: C, prefix: A, number: '3', credit_hours: 3.3 }
";
    let (program, _) = parse_degree_auto(text).expect("parses");
    let m = DocumentMetrics::of(&program, DEFAULT_ELECTIVE_MIN_OPTIONS);
    assert_eq!(serde_json::json!(m.laid_out_credits).to_string(), "9.9");
}

/// (fixed, either/or, pool, open) of a degree with one requirement.
fn classes(requirement: &str) -> (f64, f64, f64, f64) {
    let m = metrics(TOTAL_120, &format!("  r: {{ {requirement} }}\n"));
    (
        m.fixed_credits,
        m.either_or_credits,
        m.pool_credits,
        m.open_credits,
    )
}

#[test]
fn each_kind_of_requirement_goes_to_its_class() {
    for (what, requirement, expected) in [
        (
            "a list",
            "type: all, category: major, courses: [X1, L1]",
            (7.0, 0.0, 0.0, 0.0),
        ),
        (
            "a pair in a list",
            "type: all, category: major, courses: [X1, '{L1, L2}']",
            (3.0, 4.0, 0.0, 0.0),
        ),
        (
            "a bundle in a list",
            "type: all, category: major, courses: ['[L1, LAB1]']",
            (5.0, 0.0, 0.0, 0.0),
        ),
        (
            "1 of 2",
            "type: select, category: major, count: 1, from: { courses: [L1, L2] }",
            (0.0, 4.0, 0.0, 0.0),
        ),
        (
            "1 of 4",
            "type: select, category: major, count: 1, from: { courses: [X1, X2, X3, X4] }",
            (0.0, 3.0, 0.0, 0.0),
        ),
        (
            "1 of 5",
            "type: select, category: major, count: 1, from: { courses: [X1, X2, X3, X4, X5] }",
            (0.0, 0.0, 3.0, 0.0),
        ),
        (
            "2 of 2",
            "type: select, category: major, count: 2, from: { courses: [L1, L2] }",
            (8.0, 0.0, 0.0, 0.0),
        ),
        (
            "any course",
            "type: select, category: gen_ed, credits: 6, from: { include: ['*:*'] }",
            (0.0, 0.0, 0.0, 6.0),
        ),
    ] {
        assert_eq!(classes(requirement), expected, "{what}");
    }
}

/// A `one_of` whose options differ in size: 8 fixed credits, 3 fixed and a pair of 4s, and 3
/// fixed with 9 from a pool.
#[test]
fn what_a_one_of_option_fixes_is_either_or() {
    let m = metrics(
        TOTAL_120,
        &format!(
            "  r:
    type: one_of
    category: major
    options:
      - {{ id: a, name: A, requirements: [{{ type: all, courses: [L1, L2] }}] }}
      - {{ id: b, name: B, requirements: [{{ type: all, courses: [X1, '{{L3, L4}}'] }}] }}
      - {{ id: c, name: C, requirements: [{{ type: all, courses: [X1] }}, {{ type: select, count: 3, from: {{ courses: {} }} }}] }}
",
            courses(2, 9)
        ),
    );
    // Either/or: the median of 8, 7 and 3. Pool: the median of 0, 0 and 9.
    assert_eq!((m.fixed_credits, m.either_or_credits), (0.0, 7.0));
    assert_eq!((m.pool_credits, m.laid_out_credits), (0.0, 7.0));
}

#[test]
fn a_pair_in_a_list_is_either_or_wherever_the_line_is_drawn() {
    let m = metrics_with(
        TOTAL_120,
        "  r: { type: all, category: major, courses: ['{L1, L2, L3}'] }\n",
        2,
    );
    assert_eq!((m.either_or_credits, m.pool_credits), (4.0, 0.0));
}

#[test]
fn a_one_of_inside_a_one_of_takes_the_median_of_medians() {
    // Inside: 3, 4 and 7 either/or credits, so 4. Outside: that 4 and 3 more, against 12.
    let m = metrics(
        TOTAL_120,
        "  r:
    type: one_of
    category: major
    options:
      - id: a
        name: A
        requirements:
          - { type: all, courses: [X1] }
          - type: one_of
            options:
              - { id: x, name: X, requirements: [{ type: all, courses: [X2] }] }
              - { id: y, name: Y, requirements: [{ type: all, courses: [L1] }] }
              - { id: z, name: Z, requirements: [{ type: all, courses: [X3, L2] }] }
      - { id: b, name: B, requirements: [{ type: all, courses: [L1, L2, L3] }] }
",
    );
    assert_eq!((m.either_or_credits, m.laid_out_credits), (9.5, 9.5));
}

#[test]
fn the_classes_add_up_to_the_total_as_they_are_given() {
    // Two classes of 3.375 each: 3.38 and 3.38, and so 6.76 laid out.
    let text = "degree: { name: T, degree_type: BS, system_type: semester, total_credits: 120 }
requirements:
  a: { type: select, category: major, count: 1, from: { courses: [A1, A2] } }
  b: { type: select, category: major, count: 1, from: { courses: [A1, A2, A3, A4, A5] } }
courses:
  A1: { name: A, prefix: A, number: '1', credit_hours: 3.375 }
  A2: { name: A, prefix: A, number: '2', credit_hours: 3.375 }
  A3: { name: A, prefix: A, number: '3', credit_hours: 3.375 }
  A4: { name: A, prefix: A, number: '4', credit_hours: 3.375 }
  A5: { name: A, prefix: A, number: '5', credit_hours: 3.375 }
";
    let (program, _) = parse_degree_auto(text).expect("parses");
    let m = DocumentMetrics::of(&program, DEFAULT_ELECTIVE_MIN_OPTIONS);
    assert_eq!((m.either_or_credits, m.pool_credits), (3.38, 3.38));
    assert_eq!(m.laid_out_credits, 6.76);
}

#[test]
fn free_elective_blocks_share_what_the_rest_leaves_in_order() {
    let degree = |a: u32, b: u32| {
        format!(
            "  core: {{ type: all, category: major, courses: {} }}
  free_a: {{ type: select, category: elective, credits: {a}, from: {{ include: ['*:*'] }}, fills_to_total: true }}
  free_b: {{ type: select, category: elective, credits: {b}, from: {{ include: ['*:*'] }}, fills_to_total: true }}\n",
            courses(1, 36)
        )
    };
    // 108 credits are required, so 12 are left.
    let shared = metrics(TOTAL_120, &degree(10, 10));
    assert_eq!(
        (shared.open_credits, shared.free_elective_credits),
        (12.0, Some(12.0))
    );
    assert_eq!(
        metrics(TOTAL_120, &degree(3, 5)).open_credits,
        8.0,
        "never more than stated"
    );
    let over = metrics("  total_credits: 90\n", &degree(10, 10));
    assert_eq!((over.open_credits, over.laid_out_credits), (0.0, 108.0));
}

#[test]
fn a_requirement_that_states_zero_credits_is_worth_none() {
    // "Life science, satisfied by the science sequence": 0 is a statement, not a gap.
    for slot in [
        "credits: 0, from: { include: ['*:*'] }",
        "credits: 0, from: { courses: [X1, X2] }",
    ] {
        let m = metrics(
            TOTAL_120,
            &format!("  r: {{ type: select, category: gen_ed, {slot} }}\n"),
        );
        assert_eq!(m.laid_out_credits, 0.0, "{slot}");
    }
}

#[test]
fn a_degree_without_a_stated_total_is_measured_against_what_it_lays_out() {
    let m = metrics("", &worked_example());
    assert_eq!(m.stated_credits, None);
    assert_eq!(
        (m.open_credits, m.laid_out_credits),
        (58.0, 130.0),
        "free electives as stated"
    );
    assert_eq!(m.elective_share, Some(67.0 / 130.0));
}

#[test]
fn a_degree_that_lays_out_nothing_has_no_share() {
    let m = metrics(
        "",
        "  none: { type: all, category: major, courses: [SEM1] }\n",
    );
    assert_eq!((m.laid_out_credits, m.elective_share), (0.0, None));
    let m = metrics(
        TOTAL_120,
        "  none: { type: all, category: major, courses: [SEM1] }\n",
    );
    assert_eq!(m.elective_share, Some(0.0));
}

/// The 60-credit major of issue 28: 48 credits required, 3 from a choice of 1 of 3, and 9 from
/// a pool of 20.
#[test]
fn a_major_is_measured_apart_from_the_rest_of_the_degree() {
    let m = metrics(
        TOTAL_120,
        &format!(
            "  core: {{ type: all, category: major, courses: {} }}
  small: {{ type: select, category: supporting, count: 1, from: {{ courses: {} }} }}
  large: {{ type: select, category: Major, count: 3, from: {{ courses: {} }} }}
  gen_ed: {{ type: select, category: gen_ed, credits: 30, from: {{ include: ['*:*'] }} }}
  untagged: {{ type: select, count: 2, from: {{ courses: {} }} }}
",
            courses(1, 16),
            courses(17, 19),
            courses(20, 39),
            courses(1, 10),
        ),
    );
    assert_eq!((m.major_elective_credits, m.major_credits), (9.0, 60.0));
    assert_eq!(m.major_elective_share, Some(0.15));
    assert_eq!(m.elective_share, Some(45.0 / 120.0));
}

#[test]
fn an_open_slot_of_the_major_is_elective() {
    let m = metrics(
        TOTAL_120,
        "  open: { type: select, category: major, credits: 6, from: { include: ['*:*'] } }
  core: { type: all, category: major, courses: [X1, X2] }\n",
    );
    assert_eq!((m.major_elective_credits, m.major_credits), (6.0, 12.0));
}

#[test]
fn what_a_one_of_holds_belongs_to_the_one_ofs_category() {
    let m = metrics(
        TOTAL_120,
        "  paths:
    type: one_of
    category: supporting
    options:
      - { id: a, name: A, requirements: [{ type: all, category: gen_ed, courses: [X1, X2] }] }\n",
    );
    assert_eq!(m.major_credits, 6.0);
}

#[test]
fn a_major_without_credits_has_no_share() {
    for requirement in [
        "{ type: all, category: gen_ed, courses: [X1] }",
        "{ type: all, category: major, courses: [SEM1] }",
    ] {
        let m = metrics(TOTAL_120, &format!("  r: {requirement}\n"));
        assert_eq!(
            (m.major_credits, m.major_elective_share),
            (0.0, None),
            "{requirement}"
        );
    }
}

/// Issue 30's two degrees with 48 elective credits each, of which 3 and 24 are free.
#[test]
fn free_electives_are_counted_apart_from_the_other_open_slots() {
    let degree = |gen_ed: u32, picks: u32, free: u32| {
        metrics(
            TOTAL_120,
            &format!(
                "  core: {{ type: all, category: major, courses: {} }}
  gen_ed: {{ type: select, category: gen_ed, credits: {gen_ed}, from: {{ include: ['*:*'] }} }}
  major: {{ type: select, category: major, count: {picks}, from: {{ courses: {} }} }}
  open_major: {{ type: select, category: major, credits: 3, from: {{ include: ['*:*'] }} }}
  free: {{ type: select, category: elective, credits: {free}, from: {{ include: ['*:*'] }}, fills_to_total: true }}
",
                courses(1, 24),
                courses(25, 40),
            ),
        )
    };
    for (gen_ed, picks, free, share) in [(30, 4, 3, 0.025), (15, 2, 24, 0.2)] {
        let m = degree(gen_ed, picks, free);
        assert_eq!(m.elective_share, Some(0.4));
        assert_eq!(m.free_elective_credits, Some(f64::from(free)));
        assert_eq!(m.free_elective_share, Some(share));
    }
}

#[test]
fn a_block_that_says_it_does_not_fill_the_total_is_still_free_and_not_undecided() {
    let degree = |flag: &str| {
        metrics(
            "  total_credits: 30\n",
            &format!(
                "  core: {{ type: all, category: major, courses: {} }}
  second_field: {{ type: select, category: elective, credits: 20, from: {{ include: ['*:*'] }}{flag} }}\n",
                courses(1, 8)
            ),
        )
    };
    // 24 required and 20 stated: 44 laid out, more than the 30 the degree states.
    let decided = degree(", fills_to_total: false");
    assert_eq!(decided.free_elective_credits, Some(20.0));
    assert_eq!(decided.free_elective_share, Some(20.0 / 44.0));
    assert_eq!(
        (decided.open_credits, decided.laid_out_credits),
        (20.0, 44.0)
    );
    assert_eq!(decided.elective_share, Some(20.0 / 44.0));
    assert_empty(&decided.undecided_elective_blocks);
    let undecided = degree("");
    assert_eq!(
        undecided.free_elective_credits,
        Some(20.0),
        "taken as stated"
    );
    assert_eq!(undecided.undecided_elective_blocks, ["second_field"]);
    let fills = degree(", fills_to_total: true");
    assert_eq!(fills.free_elective_credits, Some(6.0));
    assert_empty(&fills.undecided_elective_blocks);
}

#[test]
fn free_electives_nobody_wrote_down_are_unknown_and_not_zero() {
    let core = |last| {
        format!(
            "  core: {{ type: all, category: major, courses: {} }}\n",
            courses(1, last)
        )
    };
    let short = metrics(TOTAL_120, &core(30));
    assert_eq!(
        (short.free_elective_credits, short.free_elective_share),
        (None, None)
    );
    let full = metrics(TOTAL_120, &core(40));
    assert_eq!(
        (full.free_elective_credits, full.free_elective_share),
        (Some(0.0), Some(0.0))
    );
    // No stated total, so nothing says the degree is complete.
    assert_eq!(metrics("", &core(40)).free_elective_credits, None);
    // An open slot of general education, or a pool, does not say what is free.
    let other = metrics(
        TOTAL_120,
        &format!("{}  gen_ed: {{ type: select, category: gen_ed, credits: 6, from: {{ include: ['*:*'] }} }}
  picks: {{ type: select, category: elective, count: 1, from: {{ courses: {} }} }}\n", core(20), courses(21, 30)),
    );
    assert_eq!(other.free_elective_credits, None);
}

#[test]
fn fractions_of_a_credit_that_add_up_to_the_total_reach_it() {
    let courses: Vec<String> = (1..=20)
        .map(|n| format!("  A{n}: {{ name: A, prefix: A, number: '{n}', credit_hours: 3.3 }}"))
        .collect();
    let names: Vec<String> = (1..=20).map(|n| format!("A{n}")).collect();
    let text = format!(
        "degree: {{ name: T, degree_type: BS, system_type: semester, total_credits: 66 }}
requirements:
  core: {{ type: all, category: major, courses: [{}] }}
  rest: {{ type: all, category: gen_ed, courses: [{}] }}
courses:
{}",
        names[..2].join(", "),
        names[2..].join(", "),
        courses.join("\n")
    );
    let (program, _) = parse_degree_auto(&text).expect("parses");
    let m = DocumentMetrics::of(&program, DEFAULT_ELECTIVE_MIN_OPTIONS);
    assert_eq!(
        (m.laid_out_credits, m.free_elective_credits),
        (66.0, Some(0.0))
    );
    let parts = m.credit_composition.expect("the degree has credits");
    assert_eq!(
        parts.not_modeled.to_bits(),
        0.0_f64.to_bits(),
        "neither -0 nor a trace"
    );
}

#[test]
fn a_free_slot_only_some_students_have_is_not_the_degrees_own() {
    let m = metrics(
        "  total_credits: 9\n",
        "  r:
    type: one_of
    category: elective
    options:
      - { id: a, name: A, requirements: [{ type: select, category: elective, credits: 9, from: { include: ['*:*'] } }] }\n",
    );
    assert_eq!((m.open_credits, m.free_elective_credits), (9.0, Some(0.0)));
}

/// (major required, major elective, other elective, other required, not modeled)
fn composition(m: &DocumentMetrics) -> [f64; 5] {
    let c = m
        .credit_composition
        .as_ref()
        .expect("the degree has credits");
    [
        c.major_required,
        c.major_elective,
        c.other_elective,
        c.other_required,
        c.not_modeled,
    ]
}

/// 100 stated credits, so that each share is its credits.
const HUNDRED: &str = "  total_credits: 100\n";

#[test]
fn each_requirement_goes_to_its_part_of_the_composition() {
    let part =
        |requirement: &str| composition(&metrics(HUNDRED, &format!("  r: {{ {requirement} }}\n")));
    let pool = "count: 1, from: { courses: [X1, X2, X3, X4, X5] }";
    for (requirement, expected) in [
        (
            "type: all, category: major, courses: [X1]".to_string(),
            [0.03, 0.0, 0.0, 0.0, 0.97],
        ),
        (
            "type: select, category: supporting, count: 1, from: { courses: [L1, L2] }".to_string(),
            [0.04, 0.0, 0.0, 0.0, 0.96],
        ),
        (
            format!("type: select, category: major, {pool}"),
            [0.0, 0.03, 0.0, 0.0, 0.97],
        ),
        (
            format!("type: select, category: elective, {pool}"),
            [0.0, 0.0, 0.03, 0.0, 0.97],
        ),
        (
            "type: select, category: gen_ed, credits: 6, from: { include: ['*:*'] }".to_string(),
            [0.0, 0.0, 0.06, 0.0, 0.94],
        ),
        (
            "type: all, category: gen_ed, courses: [X1, '{L1, L2}']".to_string(),
            [0.0, 0.0, 0.0, 0.07, 0.93],
        ),
        (
            "type: all, courses: [X1]".to_string(),
            [0.0, 0.0, 0.0, 0.03, 0.97],
        ),
    ] {
        assert_eq!(part(&requirement), expected, "{requirement}");
    }
}

#[test]
fn a_degree_that_lays_out_more_than_it_states_has_nothing_not_modeled() {
    let m = metrics(
        "  total_credits: 90\n",
        &format!(
            "  core: {{ type: all, category: major, courses: {} }}\n",
            courses(1, 40)
        ),
    );
    assert_eq!(composition(&m), [1.0, 0.0, 0.0, 0.0, 0.0]);
    assert_eq!(
        metrics("", "  r: { type: all, courses: [SEM1] }\n").credit_composition,
        None
    );
}

#[test]
fn a_composition_adds_up_to_the_whole_degree() {
    for degree in [
        worked_example(),
        "  r: { type: all, category: major, courses: [X1] }\n".to_string(),
    ] {
        for total in ["", TOTAL_120, "  total_credits: 7\n"] {
            let sum: f64 = composition(&metrics(total, &degree)).iter().sum();
            assert!((sum - 1.0).abs() < 1e-9, "{total}: {sum}");
        }
    }
}

#[test]
fn shares_of_fractional_credits_are_whole_where_they_should_be() {
    // Three pools of 1.1 credits are all there is, and a full degree leaves nothing to fill.
    let text = "degree: { name: T, degree_type: BS, system_type: semester, total_credits: 3 }
requirements:
  a: { type: select, category: major, count: 1, from: { courses: [A1, A2, A3, A4, A5] } }
  b: { type: select, category: major, count: 1, from: { courses: [A1, A2, A3, A4, A5] } }
  c: { type: select, category: major, count: 1, from: { courses: [A1, A2, A3, A4, A5] } }
  free: { type: select, category: elective, credits: 9, from: { include: ['*:*'] }, fills_to_total: true }
courses:
  A1: { name: A, prefix: A, number: '1', credit_hours: 1.1 }
  A2: { name: A, prefix: A, number: '2', credit_hours: 1.1 }
  A3: { name: A, prefix: A, number: '3', credit_hours: 1.1 }
  A4: { name: A, prefix: A, number: '4', credit_hours: 1.1 }
  A5: { name: A, prefix: A, number: '5', credit_hours: 1.1 }
";
    let (program, _) = parse_degree_auto(text).expect("parses");
    let m = DocumentMetrics::of(&program, DEFAULT_ELECTIVE_MIN_OPTIONS);
    assert_eq!(
        (m.elective_share, m.major_elective_share),
        (Some(1.0), Some(1.0))
    );
    assert_eq!(m.free_elective_share, Some(0.0));
}

/// Whatever a document says, every figure is a number, and none is below 0 or written -0.
#[track_caller]
fn assert_plain_numbers(m: &DocumentMetrics) {
    let text = serde_json::to_string(m).expect("serializes");
    let value: serde_json::Value = serde_json::from_str(&text).expect("parses");
    let mut numbers = vec![&value];
    while let Some(next) = numbers.pop() {
        match next {
            serde_json::Value::Object(fields) => numbers.extend(fields.values()),
            serde_json::Value::Number(n) => {
                let n = n.as_f64().expect("a number");
                assert!(n.is_finite() && n.is_sign_positive(), "{n} in {text}");
            }
            _ => {}
        }
    }
    // A figure that is not a number is written null, so nothing may be null here.
    assert!(!text.contains("null"), "{text}");
}

#[test]
fn a_second_free_block_after_the_total_is_reached_counts_for_nothing() {
    // 64.4 and 55.6 do not add up to exactly 120, which left a trace for the second block.
    let text = "degree: { name: T, degree_type: BS, system_type: semester, total_credits: 120 }
requirements:
  core: { type: all, category: major, courses: [A1] }
  f1: { type: select, category: elective, credits: 60, from: { include: ['*:*'] }, fills_to_total: true }
  f2: { type: select, category: elective, credits: 0, from: { include: ['*:*'] }, fills_to_total: true }
  f3: { type: select, category: elective, credits: 9, from: { include: ['*:*'] }, fills_to_total: true }
courses:
  A1: { name: A, prefix: A, number: '1', credit_hours: 64.4 }
";
    let (program, _) = parse_degree_auto(text).expect("parses");
    let m = DocumentMetrics::of(&program, DEFAULT_ELECTIVE_MIN_OPTIONS);
    assert_plain_numbers(&m);
    assert_eq!(
        (m.laid_out_credits, m.free_elective_credits),
        (120.0, Some(55.6))
    );
}

#[test]
fn a_complete_degree_without_free_electives_has_zero_of_them() {
    let m = metrics(
        "  total_credits: 30\n",
        &format!(
            "  core: {{ type: all, category: major, courses: {} }}\n",
            courses(1, 10)
        ),
    );
    assert_plain_numbers(&m);
    assert_eq!(
        serde_json::json!(m.free_elective_credits).to_string(),
        "0.0"
    );
}

#[test]
fn a_free_block_is_classed_at_the_size_it_has() {
    // 40 credits would take all ten courses. The 6 a full degree still needs are 2 of them.
    let degree = |credits: u32| {
        metrics(
            TOTAL_120,
            &format!(
                "  core: {{ type: all, category: major, courses: {} }}
  more: {{ type: all, category: major, courses: {} }}
  fill: {{ type: select, category: elective, credits: {credits}, from: {{ courses: {} }}, fills_to_total: true }}\n",
                courses(1, 30),
                "[L1, L2, L3, L4, '[X31, X32]', LAB1, LAB1]",
                courses(31, 40),
            ),
        )
    };
    let m = degree(40);
    // 90 and 23 are required, so 7 are left.
    assert_eq!((m.pool_credits, m.fixed_credits), (7.0, 113.0));
    assert_eq!(degree(3).pool_credits, 3.0, "never more than stated");
}

#[test]
fn a_free_block_cut_short_takes_something_and_no_more_than_the_whole_block() {
    // 9 credits are required, and the block has what is left of the total.
    let degree = |total: u32, block: &str| {
        let text = format!(
            "degree: {{ name: T, degree_type: BS, system_type: semester, total_credits: {total} }}
requirements:
  core: {{ type: all, category: major, courses: [A1, A2, A3] }}
  fill: {{ type: select, category: elective, {block}, fills_to_total: true }}
courses:
  A1: {{ name: A, prefix: A, number: '1', credit_hours: 3 }}
  A2: {{ name: A, prefix: A, number: '2', credit_hours: 3 }}
  A3: {{ name: A, prefix: A, number: '3', credit_hours: 3 }}
  B1: {{ name: B, prefix: B, number: '1', credit_hours: 3 }}
  B2: {{ name: B, prefix: B, number: '2', credit_hours: 3 }}
  B3: {{ name: B, prefix: B, number: '3', credit_hours: 3 }}
  B4: {{ name: B, prefix: B, number: '4', credit_hours: 6 }}
"
        );
        let (program, _) = parse_degree_auto(&text).expect("parses");
        let m = DocumentMetrics::of(&program, DEFAULT_ELECTIVE_MIN_OPTIONS);
        (m.fixed_credits, m.either_or_credits)
    };
    // One option is no choice, however little of it is needed.
    assert_eq!(
        degree(10, "credits: 3, from: { courses: [B1] }"),
        (10.0, 0.0)
    );
    // Three of the four, for 12 credits. 11 of them are still three of four.
    let three = "count: 3, credits: 12, from: { courses: [B1, B2, B3, B4] }";
    assert_eq!(degree(21, three), (9.0, 12.0));
    assert_eq!(degree(20, three), (9.0, 11.0));
}

#[test]
fn what_a_block_is_left_carries_no_residue_of_the_sums_before_it() {
    // 1.1 + 3.2 + 3.2 is a hair over 7.5, and what is left of 10 a hair under 2.5: three of
    // the three one-credit options, and not two.
    let text = "degree: { name: T, degree_type: BS, system_type: semester, total_credits: 10 }
requirements:
  core: { type: all, category: major, courses: [A1, A2, A3] }
  fill: { type: select, category: elective, credits: 9, from: { courses: [B1, B2, B3] }, fills_to_total: true }
courses:
  A1: { name: A, prefix: A, number: '1', credit_hours: 1.1 }
  A2: { name: A, prefix: A, number: '2', credit_hours: 3.2 }
  A3: { name: A, prefix: A, number: '3', credit_hours: 3.2 }
  B1: { name: B, prefix: B, number: '1', credit_hours: 1 }
  B2: { name: B, prefix: B, number: '2', credit_hours: 1 }
  B3: { name: B, prefix: B, number: '3', credit_hours: 1 }
";
    let (program, _) = parse_degree_auto(text).expect("parses");
    let m = DocumentMetrics::of(&program, DEFAULT_ELECTIVE_MIN_OPTIONS);
    assert_eq!((m.fixed_credits, m.either_or_credits), (10.0, 0.0));
}

#[test]
fn a_degree_within_a_hundredth_of_a_credit_of_its_total_is_complete() {
    let text = "degree: { name: T, degree_type: BS, system_type: semester, total_credits: 4 }
requirements:
  core: { type: all, category: major, courses: [A1, A2, A3] }
courses:
  A1: { name: A, prefix: A, number: '1', credit_hours: 1.3333 }
  A2: { name: A, prefix: A, number: '2', credit_hours: 1.3333 }
  A3: { name: A, prefix: A, number: '3', credit_hours: 1.3333 }
";
    let (program, _) = parse_degree_auto(text).expect("parses");
    let m = DocumentMetrics::of(&program, DEFAULT_ELECTIVE_MIN_OPTIONS);
    assert_eq!(
        (m.laid_out_credits, m.free_elective_credits),
        (4.0, Some(0.0))
    );
}

/// The choice of a major with one requirement, or more: ways, bits, and the ids of the pools
/// that have too few options.
fn choice(requirements: &str) -> (f64, f64, Vec<String>) {
    let m = metrics(TOTAL_120, requirements);
    let (ways, bits) = (m.nominal_choice_ways, m.nominal_choice_bits);
    (ways.expect("ways"), bits.expect("bits"), m.short_pools)
}

#[test]
fn two_requirements_multiply_to_90_ways() {
    // Issue 25: 1 of 2, and 2 of 10.
    let text = format!(
        "  a: {{ type: select, category: major, count: 1, from: {{ courses: {} }} }}
  b: {{ type: select, category: supporting, name: Second, count: 2, from: {{ courses: {} }} }}\n",
        courses(1, 2),
        courses(3, 12),
    );
    let (ways, bits, short) = choice(&text);
    assert_eq!(ways, 90.0);
    assert!((bits - 6.491_853).abs() < 1e-6, "{bits}");
    assert_empty(&short);
    let m = metrics(TOTAL_120, &text);
    let rows: Vec<_> = by_requirement(&m)
        .nominal_choice_by_requirement
        .iter()
        .map(|row| (row.id.as_str(), row.name.as_deref(), row.ways))
        .collect();
    let widest_first = [("b", Some("Second"), Some(45.0)), ("a", None, Some(2.0))];
    assert_eq!(rows, widest_first);
}

#[test]
fn each_kind_of_requirement_has_its_number_of_ways() {
    let pool = |n: usize| format!("from: {{ courses: {} }}", courses(1, n));
    for (what, requirement, ways) in [
        (
            // Issue 25: 2 x 2, 2, and 1.
            "a one_of adds its options, each of which multiplies",
            "type: one_of, options: [
              { id: a, name: A, requirements: [{ type: all, courses: ['{X1, X2}'] }, { type: select, count: 1, from: { courses: [X3, X4] } }] },
              { id: b, name: B, requirements: [{ type: all, courses: [X5, '{X3, X4}'] }] },
              { id: c, name: C, requirements: [{ type: all, courses: [X6] }] }]".to_string(),
            7.0,
        ),
        ("a one_of without options", "type: one_of".to_string(), 1.0),
        (
            "a list of named courses",
            format!("type: all, courses: {}", courses(1, 9)),
            1.0,
        ),
        (
            "each set of alternatives in a list, one written twice being one",
            "type: all, courses: ['{X1, X2}', '{X3, X4, X5}', '{X1, X2}', '{X6, X6}', '[X7, X8]']"
                .to_string(),
            6.0,
        ),
        (
            "a bundle and a set of alternatives are one option each",
            "type: select, count: 2, from: { courses: [X1, '[X2, X3]', '{X4, X5}', X6] }".to_string(),
            6.0,
        ),
        (
            "all but one of many",
            format!("type: select, count: 39, {}", pool(40)),
            40.0,
        ),
        (
            "every option",
            format!("type: select, count: 4, {}", pool(4)),
            1.0,
        ),
        (
            // 7 credits of 3-credit courses are 2.33, so 2 of 5.
            "credits at the median option",
            format!("type: select, credits: 7, {}", pool(5)),
            10.0,
        ),
        (
            "an open slot",
            "type: select, credits: 9, from: { include: ['*:*'] }".to_string(),
            1.0,
        ),
    ] {
        let (counted, _, short) = choice(&format!("  r: {{ category: major, {requirement} }}\n"));
        assert_eq!(counted, ways, "{what}");
        assert_empty(&short);
    }
}

#[test]
fn a_pool_in_groups_has_the_ways_that_fill_enough_of_them() {
    for (what, requirement, ways) in [
        (
            // {a, b}: 3 x 4, {a, c}: 3 x 2, {b, c}: 4 x 2.
            "one from each of two of three groups",
            "type: select, from: { groups: [{ id: a, courses: [X1, X2, X3] }, { id: b, courses: [X4, X5, X6, X7] }, { id: c, courses: [X8, X9] }], groups_required: 2 }".to_string(),
            26.0,
        ),
        (
            // {a, b}: 3 x 6. The third group has too few, so no set with it can be taken.
            "two from each of two of three groups",
            "type: select, from: { groups: [{ id: a, courses: [X1, X2, X3] }, { id: b, courses: [X4, X5, X6, X7] }, { id: c, courses: [X8] }], groups_required: 2, per_group: 2 }".to_string(),
            18.0,
        ),
        (
            // 5 of 8 with one from each: all 56 but those that miss a group, which 5 cannot.
            "a count beside groups is of all the picks",
            "type: select, count: 5, from: { groups: [{ id: a, courses: [X1, X2, X3, X4] }, { id: b, courses: [X5, X6, X7, X8] }] }".to_string(),
            56.0,
        ),
        (
            // 3 of 8 with one from each: 56 less 4 from the first alone and 4 from the second.
            "and some of them miss a group",
            "type: select, count: 3, from: { groups: [{ id: a, courses: [X1, X2, X3, X4] }, { id: b, courses: [X5, X6, X7, X8] }] }".to_string(),
            48.0,
        ),
        (
            // Five courses, at least one from each of three areas of four: of 792, less
            // 3 x 56 that miss one area.
            "credits beside groups are of all the picks",
            "type: select, credits: 15, from: { groups: [{ id: a, courses: [X1, X2, X3, X4] }, { id: b, courses: [X5, X6, X7, X8] }, { id: c, courses: [X9, X10, X11, X12] }] }".to_string(),
            624.0,
        ),
        (
            // 2 from a, or 1 from a and 1 of the 2 others.
            "courses beside groups can fill what the groups leave",
            "type: select, count: 2, from: { courses: [X4, X5, X1], groups: [{ id: a, courses: [X1, X2, X3] }] }".to_string(),
            9.0,
        ),
        (
            // Any two of the six: one group is enough, and two may have some.
            "more groups than are asked for",
            "type: select, count: 2, from: { groups: [{ id: a, courses: [X1, X2] }, { id: b, courses: [X3, X4] }, { id: c, courses: [X5, X6] }], groups_required: 1 }".to_string(),
            15.0,
        ),
        (
            "no groups at all",
            "type: select, count: 2, from: { groups: [], courses: [X1, X2, X3, X4, X5] }".to_string(),
            10.0,
        ),
        (
            "every option of every group",
            "type: select, count: 6, from: { groups: [{ id: a, courses: [X1, X2, X3] }, { id: b, courses: [X4, X5, X6] }] }".to_string(),
            1.0,
        ),
        (
            "every group unless it says otherwise",
            "type: select, from: { groups: [{ id: a, courses: [X1, X2, X3, X3] }, { id: b, courses: [X4, X5] }] }".to_string(),
            6.0,
        ),
    ] {
        let (counted, _, short) = choice(&format!("  r: {{ category: major, {requirement} }}\n"));
        assert_eq!(counted, ways, "{what}");
        assert_empty(&short);
    }
}

#[test]
fn a_pool_with_too_few_options_counts_as_one_way_and_is_named() {
    let two = "  fine: { type: select, category: major, count: 1, from: { courses: [X1, X2] } }\n";
    for short in [
        "type: select, count: 3, from: { courses: [X1, X2] }",
        "type: select, count: 1, from: { courses: [NONE] }",
        "type: select, from: { groups: [{ id: a, courses: [X1] }], groups_required: 4000000000 }",
        "type: select, from: { groups: [{ id: a, courses: [X1] }], per_group: 2 }",
        "type: one_of, options: [{ id: a, name: A, requirements: [{ type: select, count: 2, from: { courses: [X1] } }] }]",
        "type: select, count: 4000000000, from: { courses: [X1, X2] }",
        "type: select, count: 4, from: { groups: [{ id: a, courses: [X1] }, { id: b, courses: [X2] }] }",
        "type: select, count: 4000000000, from: { groups: [{ id: a, courses: [X1] }] }",
        "type: select, from: { groups: [{ id: a, courses: [X1, X2] }], groups_required: 4000000000, per_group: 0 }",
    ] {
        let (ways, bits, named) = choice(&format!("{two}  r: {{ category: major, {short} }}\n"));
        assert_eq!((ways, bits), (2.0, 1.0), "{short}");
        assert_eq!(named, ["r"], "{short}");
    }
    // Named whichever option it is in, and its option still counts.
    let short = "{ type: select, count: 2, from: { courses: [X1] } }";
    let fine = "{ type: all, courses: [X2] }";
    for (first, second) in [(short, fine), (fine, short)] {
        let (ways, _, named) = choice(&format!(
            "  r: {{ category: major, type: one_of, options: [{{ id: a, name: A, requirements: [{first}] }}, {{ id: b, name: B, requirements: [{second}] }}] }}\n"
        ));
        assert_eq!((ways, named), (2.0, vec!["r".to_string()]), "{first}");
    }
}

#[test]
fn a_course_the_degree_requires_is_no_choice_in_a_group_that_excludes_used_ones() {
    let degree = |constraint: &str| {
        format!(
            "  core: {{ type: all, category: major, courses: [X1, X4] }}
  r: {{ type: select, category: major, {constraint} from: {{ groups: [{{ id: a, courses: [X1, X2, X3] }}, {{ id: b, courses: [X4, X5, X6] }}] }} }}\n"
        )
    };
    assert_eq!(choice(&degree("")).0, 9.0);
    let excluding = degree("constraints: { exclude_used: true },");
    assert_eq!(choice(&excluding).0, 4.0);
}

#[test]
fn only_the_major_is_counted_and_its_open_credits_are_given_apart() {
    let pool = "from: { courses: [X1, X2, X3] }";
    let m = metrics(
        TOTAL_120,
        &format!(
            "  mine: {{ type: select, category: Major, count: 1, {pool} }}
  open: {{ type: select, category: supporting, credits: 8, from: {{ include: ['*:*'] }} }}
  gen_ed: {{ type: select, category: gen_ed, count: 1, {pool} }}
  untagged: {{ type: select, count: 1, {pool} }}
  free: {{ type: select, category: elective, credits: 9, from: {{ include: ['*:*'] }} }}\n"
        ),
    );
    assert_eq!(
        (m.nominal_choice_ways, m.major_open_credits),
        (Some(3.0), 8.0)
    );
    assert_eq!(m.open_credits, 17.0);

    let none = metrics(
        TOTAL_120,
        "  r: { type: all, category: gen_ed, courses: [X1] }\n",
    );
    assert_eq!(
        (none.nominal_choice_ways, none.nominal_choice_bits),
        (None, None)
    );
    assert_empty(&by_requirement(&none).nominal_choice_by_requirement);
    let fixed = metrics(
        TOTAL_120,
        "  r: { type: all, category: major, courses: [X1] }\n",
    );
    let bits = fixed.nominal_choice_bits.expect("a major");
    assert_eq!(
        (fixed.nominal_choice_ways, bits.to_bits()),
        (Some(1.0), 0),
        "0 and not -0"
    );
    assert_empty(&by_requirement(&fixed).nominal_choice_by_requirement);
}

#[test]
fn a_number_of_ways_too_large_to_write_still_has_its_bits() {
    // 200 pools of 20 from 40, each 137,846,528,820 ways or 37.0043 bits.
    let pool = format!("from: {{ courses: {} }}", courses(1, 40));
    let requirements: Vec<String> = (0..200)
        .map(|i| format!("  r{i}: {{ type: select, category: major, count: 20, {pool} }}\n"))
        .collect();
    let m = metrics(TOTAL_120, &requirements.concat());
    assert_eq!(m.nominal_choice_ways, None);
    let bits = m.nominal_choice_bits.expect("bits");
    assert!(
        (bits / 200.0 - 137_846_528_820_f64.log2()).abs() < 1e-9,
        "{bits}"
    );
    assert_eq!(
        by_requirement(&m).nominal_choice_by_requirement[0].ways,
        Some(137_846_528_820.0)
    );
}

#[test]
fn a_number_of_ways_is_written_no_more_exactly_than_it_is_known() {
    for (ways, text) in [
        (1.0, "1"),
        (90.0, "90"),
        (5_565.0, "5,565"),
        (9_999.0, "9,999"),
        (10_400.0, "about 10,000"),
        (263_424.0, "about 263,000"),
        (999_499.0, "about 999,000"),
        (999_999.0, "about 1 million"),
        (6_148_000.0, "about 6.1 million"),
        (63_940_000.0, "about 64 million"),
        (640_000_000.0, "about 640 million"),
        (999_999_999.0, "about 1 billion"),
        (61.6e12, "about 62 trillion"),
        (4.4e15, "about 4.4 quadrillion"),
        (999e15, "about 1 x 10^18"),
        (1.56e24, "about 1.6 x 10^24"),
    ] {
        assert_eq!(super::ways_in_words(f64::log2(ways)), text, "{ways}");
    }
    assert_eq!(super::ways_in_words(4000.0), "about 1.3 x 10^1204");
}

#[test]
fn the_choice_of_a_free_block_is_that_of_the_credits_it_has() {
    // The major needs 6 more credits, so 2 of the 20, or none when it is complete.
    let degree = |required: usize| {
        metrics(
            "  total_credits: 30\n",
            &format!(
                "  core: {{ type: all, category: major, courses: {} }}
  fill: {{ type: select, category: major, credits: 40, from: {{ courses: {} }}, fills_to_total: true }}\n",
                courses(1, required),
                courses(21, 40)
            ),
        )
        .nominal_choice_ways
    };
    assert_eq!((degree(8), degree(10)), (Some(190.0), Some(1.0)));
}

#[test]
fn more_groups_than_can_be_counted_give_no_number() {
    let groups: Vec<String> = (0..400)
        .map(|i| format!("{{ id: g{i}, courses: [X1, X2] }}"))
        .collect();
    let m = metrics(
        TOTAL_120,
        &format!(
            "  r: {{ type: select, category: major, from: {{ groups: [{}], groups_required: 200 }} }}
  s: {{ type: select, category: major, count: 1, from: {{ courses: [X1, X2] }} }}\n",
            groups.join(", ")
        ),
    );
    assert_eq!((m.nominal_choice_ways, m.nominal_choice_bits), (None, None));
    let rows = by_requirement(&m).nominal_choice_by_requirement.iter();
    let rows: Vec<&str> = rows.map(|row| row.id.as_str()).collect();
    assert_eq!(rows, ["s"]);
    assert_empty(&m.short_pools);
}

#[test]
fn a_number_of_ways_never_shows_floating_point_leftovers() {
    for tenths in 10..100_i32 {
        for power in 0..12 {
            let bits = f64::from(power + 5).mul_add(f64::log2(10.0), f64::from(tenths).log2());
            let words = super::ways_in_words(bits);
            let number = words.trim_start_matches("about ").split(' ').next();
            assert!(number.is_some_and(|n| n.len() <= 3), "{words}");
        }
    }
}

#[test]
fn a_prerequisite_counts_when_it_names_a_course() {
    let with = |field: &str| {
        let text = format!(
            "degree: {{ name: T }}\nrequirements: {{}}\ncourses:\n  \
             CS1: {{ title: A, prefix: CS, number: '1', credits: 3 }}\n  \
             lab: {{ title: L, prefix: CS, number: '1', credits: 1 }}\n  \
             CS2: {{ title: B, prefix: CS, number: '2', credits: 3, {field} }}\n"
        );
        let (program, _) = parse_degree_auto(&text).expect("parses");
        let m = DocumentMetrics::of(&program, DEFAULT_ELECTIVE_MIN_OPTIONS);
        assert_eq!(m.courses_defined, 3);
        let share = m.prerequisite_share.expect("three courses") * 3.0;
        assert!(
            (share - f64::from(u8::try_from(m.courses_with_prerequisites).unwrap())).abs() < 1e-12
        );
        m.courses_with_prerequisites
    };
    for names_one in [
        "prerequisites: CS1",
        "prerequisites: 'CS1[C] & consent of instructor'",
        "prerequisites: 'MATH 120 | CS9'",
        "prerequisites: 15-112",
        "prerequisites: lab",
        "prerequisites: { and: [CS1, { or: [CS3, CS4] }] }",
    ] {
        assert_eq!(with(names_one), 1, "{names_one}");
    }
    for names_none in [
        "prerequisites: ''",
        "prerequisites: consent of instructor",
        "prerequisites: '60 credits'",
        "prerequisites: Junior standing | permission",
        "corequisites: [CS1]",
        "strict_corequisites: [CS1]",
    ] {
        assert_eq!(with(names_none), 0, "{names_none}");
    }
}
