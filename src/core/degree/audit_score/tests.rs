//! Each check, and the issue's examples of what the findings come to.

use super::*;
use crate::core::degree::audit::{prerequisite_remark, PrerequisiteShareLimits};
use crate::core::degree::document_metrics::RecordedPrerequisites;
use crate::core::degree::parse_degree_auto;
use crate::core::validate_degree_program;
use crate::test_util::assert_empty;

/// The score of a degree with this `head`, `requirements` and `courses`.
fn score(head: &str, requirements: &str, courses: &str) -> AuditScore {
    let text = format!(
        "degree: {{ name: T, degree_type: BS, {head} }}\nrequirements:\n{requirements}courses:\n{courses}"
    );
    let (program, _) = parse_degree_auto(&text).unwrap_or_else(|e| panic!("{e}\n{text}"));
    let validation = validate_degree_program(&program);
    let recorded = RecordedPrerequisites::of(&program.courses);
    let remark = prerequisite_remark(recorded, PrerequisiteShareLimits::default());
    AuditScore::of(&program, &validation, remark)
}

/// `CS{from}` to `CS{to}` of `credits` each, every one but the first needing the one before.
fn chain(from: usize, to: usize, credits: usize) -> String {
    let courses = (from..=to).map(|n| {
        let needs = if n == from {
            String::new()
        } else {
            format!(", prerequisites: CS{}", n - 1)
        };
        format!("  CS{n}: {{ name: C, prefix: CS, number: '{n}', credits: {credits}{needs} }}\n")
    });
    courses.collect()
}

/// A list of `CS{from}` to `CS{to}`.
fn list(id: &str, from: usize, to: usize) -> String {
    let names: Vec<String> = (from..=to).map(|n| format!("CS{n}")).collect();
    format!(
        "  {id}: {{ type: all, category: major, courses: [{}] }}\n",
        names.join(", ")
    )
}

fn found(score: &AuditScore) -> Vec<(u8, FindingCode)> {
    let findings = score.findings.iter();
    findings.map(|one| (one.severity, one.code)).collect()
}

/// A finding on its own, for its severity.
fn of_severity(severity: u8) -> Finding {
    Finding {
        severity,
        code: FindingCode::CreditGap,
        message: String::new(),
    }
}

#[test]
fn one_serious_finding_outweighs_several_small_ones() {
    // The issue's examples.
    let score = |severities: &[u8]| {
        let findings = severities.iter().map(|&severity| of_severity(severity));
        let score = AuditScore::from_findings(findings.collect());
        (score.worst_severity, score.score)
    };
    let (a, b) = (score(&[2, 3]), score(&[2, 2, 2]));
    assert_eq!(
        [a, b, score(&[1]), score(&[])],
        [(3, 13), (2, 12), (1, 1), (0, 0)]
    );
    assert!(a > b, "looked at first");
    let sorted = AuditScore::from_findings([1, 3, 2].map(of_severity).to_vec());
    let severities: Vec<u8> = sorted.findings.iter().map(|one| one.severity).collect();
    assert_eq!(severities, [3, 2, 1]);
}

#[test]
fn a_clean_document_scores_0() {
    let clean = score(
        "system_type: semester, total_credits: 15",
        &list("r", 1, 5),
        &chain(1, 5, 3),
    );
    assert_empty(&clean.findings);
    assert_eq!((clean.score, clean.worst_severity), (0, 0));
}

#[test]
fn courses_and_prerequisites_the_document_does_not_define_are_found() {
    let courses = chain(1, 5, 3);
    let of =
        |requirements: &str, courses: &str| score("system_type: semester", requirements, courses);
    let undefined = of(
        "  r: { type: all, category: major, courses: [CS1, CS2, CS3, CS4, CS5, X1, X2, X1] }\n",
        &courses,
    );
    assert_eq!(found(&undefined), [(3, FindingCode::UndefinedCourse)]);
    assert_eq!(
        undefined.findings[0].message,
        "Requirements list 2 courses the document does not define: X1, X2. Add them under \
         `courses`, or correct the key."
    );
    let missing = |needs: &str| {
        let last = format!(
            "  CS6: {{ name: C, prefix: CS, number: '6', credits: 3, prerequisites: '{needs}' }}\n"
        );
        of(&list("r", 1, 6), &format!("{courses}{last}"))
    };
    let few = missing("X1 & X2 & X3");
    assert_eq!(found(&few), [(2, FindingCode::MissingPrerequisite)]);
    assert_eq!(
        few.findings[0].message,
        "Courses need 3 courses the document does not define, before or with them: X1, X2, X3. \
         Add them under `courses`, or an alternative that is there."
    );
    assert_eq!(
        found(&missing("X1 & X2 & X3 & X4")),
        [(3, FindingCode::MissingPrerequisite)]
    );
    let many = missing("X1 & X2 & X3 & X4 & X5 & X6 & X7");
    assert!(many.findings[0]
        .message
        .contains("X1, X2, X3, X4, X5 and 2 more. "));
    // One that is to be taken along with it counts the same.
    let last =
        "  CS6: { name: C, prefix: CS, number: '6', credits: 3, corequisites: [X1], prerequisites: 'CS5' }\n";
    let along = of(&list("r", 1, 6), &format!("{courses}{last}"));
    assert_eq!(found(&along), [(2, FindingCode::MissingPrerequisite)]);
    // Another course would do, so it can be left out.
    assert_empty(&missing("X1 | CS5").findings);
    // With none that is there, one of them has to be added: the way that lacks the fewest.
    let either = missing("(X1 & X2) | X3");
    assert_eq!(found(&either), [(2, FindingCode::MissingPrerequisite)]);
    assert!(either.findings[0]
        .message
        .starts_with("Courses need 1 course "));
    assert!(either.findings[0].message.contains(": X3. "));
    // Text is no course.
    assert_empty(&missing("consent of instructor & CS5").findings);
}

/// A `select` of the major or another category that asks for `what` from `from`.
fn pool(id: &str, category: &str, what: &str, from: &str) -> String {
    format!("  {id}: {{ type: select, category: {category}, {what}, from: {{ {from} }} }}\n")
}

#[test]
fn a_requirement_that_its_courses_cannot_fill_is_found_wherever_it_is() {
    let of = |requirements: &str| score("system_type: semester", requirements, &chain(1, 5, 3));
    let two = "courses: [CS1, CS2]";
    assert_empty(&of(&pool("a", "major", "count: 2", two)).findings);
    let short = of(&[
        pool("a", "major", "count: 3", two),
        pool("b", "gen_ed", "count: 6", two),
    ]
    .concat());
    assert_eq!(found(&short), [(3, FindingCode::ShortPool)]);
    assert_eq!(
        short.findings[0].message,
        "2 requirements cannot be filled with the courses listed: a, b. Add the missing options, \
         or mark a course that is taken more than once as `repeatable`."
    );
    let is_short = |requirement: &str| !of(requirement).findings.is_empty();
    // By credits, all there is has to reach them, and no more than that.
    for (what, expected) in [("credits: 6", false), ("credits: 7", true)] {
        assert_eq!(is_short(&pool("a", "major", what, two)), expected, "{what}");
    }
    // Two of three groups with two each, where only one has two.
    let groups = "groups: [{ id: x, courses: [CS1, CS2] }, { id: y, courses: [CS3] }, { id: z, courses: [CS4] }], groups_required: 2";
    assert!(!is_short(&pool(
        "a",
        "major",
        "count: 2",
        &format!("{groups}, per_group: 1")
    )));
    assert!(is_short(&pool(
        "a",
        "major",
        "count: 4",
        &format!("{groups}, per_group: 2")
    )));
    // In a path of a choice.
    let nested = "{ type: select, count: 3, from: { courses: [CS1, CS2] } }";
    let path = format!("  a: {{ type: one_of, category: major, options: [{{ id: p, name: p, requirements: [{nested}] }}] }}\n");
    assert!(is_short(&path));
    // A subject without its courses says enough in general education, and not in the major.
    let subject = "include: ['HUM:100+']";
    assert!(!is_short(&pool("a", "gen_ed", "credits: 6", subject)));
    assert!(is_short(&pool("a", "major", "credits: 6", subject)));
    // Where the courses left by `exclude_used` are too few.
    let used = [
        list("r", 1, 1),
        pool("a", "major", "count: 2", two)
            .replace(" }\n", ", constraints: { exclude_used: true } }\n"),
    ];
    assert!(is_short(&used.concat()));
}

#[test]
fn a_course_that_can_be_repeated_fills_more_than_one_place() {
    let of = |course: &str, what: &str| {
        let courses = format!(
            "  CS1: {{ name: Seminar, prefix: CS, number: '1', {course} }}\n{}",
            chain(2, 5, 3)
        );
        let pool = pool("a", "major", what, "courses: [CS1]");
        !score("system_type: semester", &pool, &courses)
            .findings
            .is_empty()
    };
    let once = "credits: 1";
    let six = "credits: 1, repeatable: true, max_repeat_credits: 6";
    let always = "credits: 1, repeatable: true";
    for what in ["count: 6", "credits: 6"] {
        assert!(
            of(once, what) && !of(six, what) && !of(always, what),
            "{what}"
        );
    }
    assert!(of(six, "count: 7") && of(six, "credits: 7") && !of(always, "count: 70"));
    // A thesis of 1 to 12 credits, and one that does not say.
    assert!(!of("credit_range: { min: 1, max: 12 }", "credits: 12"));
    assert!(of("credit_range: { min: 1, max: 12 }", "credits: 13"));
    assert!(!of("credits: 0", "credits: 3"));
}

#[test]
fn one_mistake_is_one_finding() {
    // X1 is not defined, so CS1 alone is left of the two that are asked for.
    let one = score(
        "system_type: semester",
        &pool("a", "major", "count: 2", "courses: [CS1, X1]"),
        &chain(1, 5, 3),
    );
    assert_eq!(found(&one), [(3, FindingCode::UndefinedCourse)]);
}

#[test]
fn an_error_that_no_other_check_finds_is_one_too() {
    let looped = "  CS6: { name: C, prefix: CS, number: '6', credits: 3, prerequisites: CS7 }\n  CS7: { name: C, prefix: CS, number: '7', credits: 3, prerequisites: CS6 }\n";
    let looped = score(
        "system_type: semester",
        &list("r", 1, 7),
        &format!("{}{looped}", chain(1, 5, 3)),
    );
    assert_eq!(found(&looped), [(3, FindingCode::Invalid)]);
    assert!(looped.findings[0]
        .message
        .starts_with("Validation finds 1 other error,"));
}

#[test]
fn credits_that_are_not_those_stated_are_found_in_proportion_to_the_degree() {
    let severity = |head: &str, courses: usize, credits: usize| {
        let score = score(head, &list("r", 1, courses), &chain(1, courses, credits));
        let gap = score.findings.iter();
        let mut gap = gap.filter(|one| one.code == FindingCode::CreditGap);
        gap.next().map_or(0, |one| one.severity)
    };
    // 5 courses of 3 credits lay out 15.
    for (stated, expected) in [
        (9, 0),
        (8, 2),
        (15, 0),
        (21, 0),
        (22, 2),
        (29, 2),
        (30, 3),
        (0, 0),
    ] {
        let head = format!("system_type: semester, total_credits: {stated}");
        assert_eq!(severity(&head, 5, 3), expected, "{stated} stated");
    }
    assert_eq!(severity("system_type: semester", 5, 3), 0, "none stated");
    // A quarter credit is smaller: of 190, 9.5 may be off, and of 206, 25.75 are too many.
    for (stated, expected) in [(180, 0), (189, 0), (190, 2), (205, 2), (206, 3)] {
        let head = format!("system_type: quarter, total_credits: {stated}");
        assert_eq!(severity(&head, 45, 4), expected, "{stated} quarter credits");
    }
    // A degree of 32 courses, and one of 8 courses with 12 units each.
    assert_eq!(
        severity("system_type: semester, total_credits: 32", 30, 1),
        2
    );
    assert_eq!(
        severity("system_type: semester, total_credits: 32", 31, 1),
        0
    );
    assert_eq!(
        severity("system_type: semester, total_credits: 32", 28, 1),
        3
    );
    assert_eq!(
        severity("system_type: semester, total_credits: 96", 8, 12),
        0
    );
    assert_eq!(
        severity("system_type: semester, total_credits: 96", 7, 12),
        3
    );

    let few = score(
        "system_type: semester, total_credits: 40",
        &list("r", 1, 5),
        &chain(1, 5, 3),
    );
    assert_eq!(
        few.findings[0].message,
        "The requirements lay out 15 credits and the degree states 40. Look for requirements \
         that are missing, such as free electives."
    );
    let many = score(
        "system_type: semester, total_credits: 8",
        &list("r", 1, 5),
        &chain(1, 5, 3),
    );
    assert!(many.findings[0]
        .message
        .contains("as if all of it were required"));
}

#[test]
fn few_prerequisites_and_a_very_long_chain_are_found() {
    let free = |from: usize, to: usize| -> String {
        let courses = (from..=to)
            .map(|n| format!("  MA{n}: {{ name: M, prefix: MA, number: '{n}', credits: 3 }}\n"));
        courses.collect()
    };
    let with = |others: usize| {
        let courses = format!("{}{}", chain(1, 3, 3), free(1, others));
        found(&score("system_type: semester", &list("r", 1, 3), &courses))
    };
    // 2 of 15, 13, 8 and 7 courses have one: 13.3%, 15.4%, 25% and 28.6%.
    assert_eq!(with(12), [(2, FindingCode::FewPrerequisites)]);
    assert_eq!(with(10), [(1, FindingCode::FewPrerequisites)]);
    assert_eq!(with(5), [(1, FindingCode::FewPrerequisites)]);
    assert_empty(&with(4));

    let chained = |length: usize| {
        score(
            "system_type: semester",
            &list("r", 1, length),
            &chain(1, length, 3),
        )
    };
    assert_empty(&chained(11).findings);
    let long = chained(12);
    assert_eq!(found(&long), [(2, FindingCode::LongChain)]);
    assert!(long.findings[0]
        .message
        .starts_with("CS12 is the last of a chain of 12 courses"));
}

#[test]
fn a_chain_is_courses_in_a_row_and_not_all_that_is_needed() {
    let longest = |needs: &[(&str, &str)]| {
        let courses = needs.iter().map(|(key, needs)| {
            format!("  {key}: {{ name: C, prefix: C, number: '1', credits: 3, prerequisites: '{needs}' }}\n")
        });
        let names: Vec<&str> = needs.iter().map(|(key, _)| *key).collect();
        let text = format!(
            "degree: {{ name: T, degree_type: BS, system_type: semester }}\nrequirements:\n  r: {{ type: all, category: major, courses: [{}] }}\ncourses:\n{}",
            names.join(", "),
            courses.collect::<String>()
        );
        let (program, _) = parse_degree_auto(&text).expect("parses");
        longest_chain(&program.courses)
    };
    let is = |course: &str, length: usize| Some((course.to_string(), length));
    let free = [("A1", ""), ("A2", ""), ("A3", ""), ("A4", "")];
    assert_eq!(longest(&free), is("A1", 1));
    // Four before it and none of those needs another.
    let wide = [&free[..], &[("B1", "A1 & A2 & A3 & A4")]].concat();
    assert_eq!(longest(&wide), is("B1", 2));
    // The shorter of two alternatives, and the longer of two that are both needed.
    let deep = [
        &wide[..],
        &[("C1", "B1"), ("D1", "C1 | A1"), ("D2", "C1 & A1")],
    ]
    .concat();
    assert_eq!(longest(&deep), is("D2", 4));
    assert_eq!(longest(&deep[..7]), is("C1", 3), "D1 needs only A1");
    // One the document does not define is a course too.
    assert_eq!(longest(&[("A1", "X1"), ("A2", "")]), is("A1", 2));
    // The same course twice in one expression is one.
    let twice = [&deep[..], &[("E1", "(D2 & A1) | (D2 & A2)"), ("E2", "E1")]].concat();
    assert_eq!(longest(&twice), is("E2", 6));
    assert_eq!(longest(&[]), None);
}

#[test]
fn a_loop_does_not_hide_a_chain() {
    let longest = |needs: &[(&str, &str)]| {
        let courses = needs.iter().map(|(key, needs)| {
            let mut course = Course::new((*key).to_string(), "C".into(), "1".into(), 3.0);
            course.prerequisites_raw = Some((*needs).to_string()).filter(|raw| !raw.is_empty());
            ((*key).to_string(), course)
        });
        longest_chain(&courses.collect())
    };
    let is = |course: &str, length: usize| Some((course.to_string(), length));
    // L1 and L2 need each other or nothing: a student takes either first.
    let avoidable = [
        ("L1", "L2 | A1"),
        ("L2", "L1 | A1"),
        ("A1", ""),
        ("B1", "L1 & L2"),
        ("B2", "B1"),
    ];
    assert_eq!(longest(&avoidable), is("B2", 4));
    // Without a way out they have no chain, nor has what needs them, and the others do.
    let stuck = [
        ("L1", "L2"),
        ("L2", "L1"),
        ("B1", "L1"),
        ("A1", ""),
        ("A2", "A1"),
        ("A3", "A2"),
    ];
    assert_eq!(longest(&stuck), is("A3", 3));
    assert_eq!(longest(&stuck[..3]), None);
}

#[test]
fn findings_are_written_as_severity_code_and_message() {
    let score = AuditScore::from_findings(vec![Finding {
        severity: LIKELY_WRONG,
        code: FindingCode::ShortPool,
        message: "One.".to_string(),
    }]);
    assert_eq!(
        serde_json::to_value(score).expect("json"),
        serde_json::json!({
            "findings": [{ "severity": 3, "code": "short_pool", "message": "One." }],
            "score": 9,
            "worst_severity": 3,
        })
    );
}
