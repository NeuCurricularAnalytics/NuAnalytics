//! A `one_of` whose options hold several large `select` pools.
//!
//! Indiana University Bloomington's BS in Computer Science has this shape: two
//! specializations of millions of combinations beside one of 2,000. Multiplying each option
//! out needed more memory than the machine had, whatever `max_plans` said.
//!
//! The degree here is smaller on purpose. If a list of combinations ever comes back, these
//! tests get slow and use a couple of gigabytes; they do not take the machine down.

use nu_analytics::core::config::Config;
use nu_analytics::core::degree::analysis::{analyze, AnalysisConfig, DegreeAnalysis};
use nu_analytics::core::degree::{
    parse_degree_auto, ChoiceOption, ChoiceSpace, DegreeProgram, PlanGenerator,
    PlanGeneratorConfig, RequirementResolver,
};
use std::collections::HashSet;
use std::fmt::Write;

/// Combinations in each of the two large options: "choose 3 of 40" is capped at 2,000, then
/// 2 of 12 and 2 of 10.
const LARGE_OPTION: usize = 2_000 * 66 * 45;
/// Combinations in the small option: one of three.
const SMALL_OPTION: usize = 3;

fn program() -> DegreeProgram {
    let mut yaml = String::from(
        "degree: {id: t, institution: T, name: T, total_credits: 60}\n\
         requirements:\n  \
           core: {name: Core, type: all, category: major, courses: [CORE100]}\n  \
           track:\n    name: Track\n    type: one_of\n    category: major\n    options:\n",
    );
    for (option, marker) in [("a", "AREQ100"), ("b", "BREQ100")] {
        write!(
            yaml,
            "      - id: {option}\n        name: {option}\n        requirements:\n          \
             - {{type: all, name: r, courses: [{marker}]}}\n          \
             - {{type: select, name: x, count: 3, from: {{include: [\"BIG:100+\"]}}}}\n          \
             - {{type: select, name: y, count: 2, from: {{include: [\"MID:100+\"]}}}}\n          \
             - {{type: select, name: z, count: 2, from: {{include: [\"LOW:100+\"]}}}}\n"
        )
        .unwrap();
    }
    yaml.push_str(
        "      - id: c\n        name: c\n        requirements:\n          \
         - {type: all, name: r, courses: [CREQ100]}\n          \
         - {type: select, name: x, count: 1, from: {courses: [LOW100, LOW101, LOW102]}}\n\
         courses:\n",
    );
    for (prefix, count) in [
        ("CORE", 1),
        ("AREQ", 1),
        ("BREQ", 1),
        ("CREQ", 1),
        ("BIG", 40),
        ("MID", 12),
        ("LOW", 10),
    ] {
        for number in 100..100 + count {
            writeln!(
                yaml,
                "  {prefix}{number}: {{title: T, prefix: {prefix}, number: \"{number}\", credits: 3}}"
            )
            .unwrap();
        }
    }
    parse_degree_auto(&yaml).expect("the degree parses").0
}

fn run(max_plans: usize) -> DegreeAnalysis {
    run_program(program(), max_plans)
}

fn run_program(program: DegreeProgram, max_plans: usize) -> DegreeAnalysis {
    let config = AnalysisConfig {
        max_plans,
        ..AnalysisConfig::from_config(&Config::from_defaults().degree_analysis)
    };
    analyze(program, &config, &mut |_| {})
}

/// The number of choices a space actually holds in memory.
fn stored(space: &ChoiceSpace) -> usize {
    match space {
        ChoiceSpace::Listed(choices) => choices.len(),
        ChoiceSpace::OneOf(options) => options
            .iter()
            .flat_map(ChoiceOption::parts)
            .map(stored)
            .sum(),
    }
}

#[test]
fn the_pools_are_stored_once_and_never_multiplied_out() {
    let program = program();
    let resolved = RequirementResolver::new(&program.courses).resolve_all(&program.requirements);
    let track = resolved.iter().find(|r| r.id == "track").unwrap();
    assert_eq!(track.choice_count, 2 * LARGE_OPTION + SMALL_OPTION);
    assert_eq!(track.choices.len(), track.choice_count);
    let required = 3;
    assert_eq!(
        stored(&track.choices),
        2 * (2_000 + 66 + 45) + SMALL_OPTION + required
    );
}

#[test]
fn every_option_reaches_the_analysis_and_the_run_is_reported_as_a_sample() {
    let run = run(200);
    assert_eq!(run.stats.total_possible, 2 * LARGE_OPTION + SMALL_OPTION);
    assert!(!run.is_full_population());
    assert_eq!(run.population_size(), run.stats.total_possible);
    assert!((195..=200).contains(&run.plans_processed));

    let plans_with = |course: &str| {
        run.aggregator
            .course_stats(course)
            .map_or(0, |s| s.plan_count)
    };
    assert_eq!(
        plans_with("CREQ100"),
        SMALL_OPTION,
        "all the small option has"
    );
    assert!(plans_with("AREQ100") > 60 && plans_with("BREQ100") > 60);
    for (prefix, count) in [("BIG", 40), ("MID", 12), ("LOW", 10)] {
        assert!(
            (100..100 + count).all(|n| plans_with(&format!("{prefix}{n}")) > 0),
            "the sample draws across all of {prefix}"
        );
    }
}

#[test]
fn two_runs_agree() {
    let (a, b) = (run(300), run(300));
    assert_eq!(a.plans_processed, b.plans_processed);
    let stats =
        |run: &DegreeAnalysis| serde_json::to_string(&run.aggregator.degree_stats()).unwrap();
    assert_eq!(stats(&a), stats(&b));
    let courses = |run: &DegreeAnalysis| {
        let longest = run.selected.longest.as_ref().unwrap();
        longest.variant.courses.clone()
    };
    assert_eq!(courses(&a), courses(&b));
}

/// A degree of `requirements` over a pool of `courses` courses, `CS100` up.
fn cs_degree(requirements: &str, courses: usize) -> DegreeProgram {
    let mut yaml = format!(
        "degree: {{id: t, institution: T, name: T, total_credits: 9}}\n\
         requirements:\n{requirements}courses:\n"
    );
    for number in 100..100 + courses {
        writeln!(
            yaml,
            "  CS{number}: {{title: T, prefix: CS, number: \"{number}\", credits: 3}}"
        )
        .unwrap();
    }
    parse_degree_auto(&yaml).expect("the degree parses").0
}

/// A sample that drops a duplicate ends under the cap; that used to read as "complete".
#[test]
fn a_sample_short_of_its_cap_is_still_a_sample() {
    // Two picks from one pool: `X then Y` and `Y then X` are the same plan.
    let pick = "type: select, category: major, count: 1, from: {include: [\"CS:100+\"]}";
    let requirements = format!("  one: {{name: One, {pick}}}\n  two: {{name: Two, {pick}}}\n");
    let run = run_program(cs_degree(&requirements, 40), 500);
    assert_eq!(run.stats.total_possible, 40 * 40);
    assert!(run.plans_processed < 500, "duplicates were dropped");
    assert!(!run.is_full_population());
    assert_eq!(run.population_size(), 40 * 40);

    let whole = run_program(cs_degree(&requirements, 40), 40 * 40);
    assert!(whole.is_full_population());
    // Unordered pairs, and each course taken by both picks.
    assert_eq!(whole.plans_processed, 40 * 41 / 2);
    assert_eq!(whole.population_size(), whole.plans_processed);
}

/// Six "3 of 40" pools make 2,000^6 combinations, more than a `usize` can count.
#[test]
fn a_space_too_large_to_count_is_reported_as_a_sample() {
    let mut requirements = String::new();
    for n in 0..6 {
        writeln!(
            requirements,
            "  r{n}: {{name: R{n}, type: select, category: major, count: 3, \
             from: {{include: [\"CS:100+\"]}}}}"
        )
        .unwrap();
    }
    let run = run_program(cs_degree(&requirements, 40), 40);
    assert_eq!(run.stats.total_possible, usize::MAX);
    assert_eq!(run.plans_processed, 40);
    assert!(!run.is_full_population());
}

/// A pool with more combinations than are ever listed cannot be enumerated in full, by any
/// cap, wherever in the degree it is.
#[test]
fn a_pool_too_large_to_list_is_never_reported_as_complete() {
    let select = |count| {
        format!("type: select, category: major, count: {count}, from: {{include: [\"CS:100+\"]}}")
    };
    // Of 40 courses, 3 make 9,880 combinations and 1 makes 40.
    for (count, listed, complete) in [(3, 2_000, false), (1, 40, true)] {
        let plain = format!("  r: {{name: R, {}}}\n", select(count));
        let nested = format!(
            "  r:\n    name: R\n    type: one_of\n    category: major\n    options:\n      \
             - {{id: a, name: a, requirements: [{{{}}}]}}\n",
            select(count)
        );
        for requirements in [plain, nested] {
            let run = run_program(cs_degree(&requirements, 40), 2_500);
            assert_eq!(run.stats.total_possible, listed);
            assert_eq!(run.is_full_population(), complete, "{requirements}");
        }
    }
}

#[test]
fn include_and_exclude_narrow_the_pools() {
    let program = program();
    let plans = |include: &[&str], exclude: &[&str]| {
        let config = PlanGeneratorConfig {
            max_plans: 100,
            random_seed: Some(1),
            include_courses: include.iter().map(ToString::to_string).collect(),
            exclude_courses: exclude.iter().map(ToString::to_string).collect(),
            ..Default::default()
        };
        let generator = PlanGenerator::new(&program.requirements, &program.courses, config);
        (generator.estimate_plan_count(), generator.generate_all().0)
    };

    let (total, without) = plans(&[], &["LOW100", "AREQ100"]);
    // Option a needs AREQ100 and is gone; b chooses 2 of 9; c one of two.
    assert_eq!(total, 2_000 * 66 * 36 + 2);
    assert!(!without.is_empty(), "something is left to choose");
    assert!(without
        .iter()
        .all(|p| !p.contains_course("LOW100") && !p.contains_course("AREQ100")));

    // A required course cannot be excluded: the requirement keeps it.
    let (total, kept) = plans(&[], &["CORE100"]);
    assert_eq!(total, 2 * LARGE_OPTION + SMALL_OPTION);
    assert!(!kept.is_empty() && kept.iter().all(|p| p.contains_course("CORE100")));

    // LOW101 alone completes no combination, so nothing is locked.
    assert_eq!(plans(&["LOW101"], &[]).0, 2 * LARGE_OPTION + SMALL_OPTION);

    let (total, only) = plans(&["CREQ100", "LOW101"], &[]);
    assert_eq!(total, 1, "the includes fully satisfy one combination of c");
    let courses: HashSet<&str> = only[0].courses.iter().map(String::as_str).collect();
    assert_eq!(courses, HashSet::from(["CORE100", "CREQ100", "LOW101"]));
}
