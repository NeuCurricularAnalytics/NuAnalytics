//! Integration tests for plan generation
//!
//! Tests the plan generation functionality using realistic degree requirements.

use nu_analytics::core::degree::{
    load_degree_from_yaml, parse_degree_auto, PlanGenerator, PlanGeneratorConfig, PlanVariant,
    RequirementResolver,
};
use std::path::PathBuf;

/// Get the path to sample degrees directory
fn samples_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("samples/degrees")
}

/// Test plan generation with a real degree file
#[test]
fn test_plan_generation_from_yaml() {
    let degree_path = samples_dir().join("neu-khoury-bscs-boston.yaml");
    assert!(
        degree_path.exists(),
        "fixture missing: {} — a missing fixture is a broken test, not a skip",
        degree_path.display()
    );

    let program = load_degree_from_yaml(&degree_path).expect("Failed to load degree");

    // Create generator with limited plans for testing
    let config = PlanGeneratorConfig {
        max_plans: 100,
        ignore_duplicates: false,
        sample_count: 5,
        ..Default::default()
    };

    let generator = PlanGenerator::new(&program.requirements, &program.courses, config);

    // Check that we can estimate plan count
    let estimated = generator.estimate_plan_count();
    assert!(estimated > 0, "Should estimate at least one plan");

    // Check stats
    let stats = generator.get_stats();
    assert!(
        stats.variable_requirements > 0,
        "NEU degree should have variable requirements"
    );

    // Generate some plans
    let plans: Vec<PlanVariant> = generator.generate().take(10).collect();
    assert!(!plans.is_empty(), "Should generate at least one plan");

    // Each plan should have courses
    for plan in &plans {
        assert!(plan.course_count() > 0, "Plan should have courses");
        assert!(plan.total_credits > 0.0, "Plan should have credits");
    }
}

/// Test that requirement resolver handles different requirement types
#[test]
fn test_requirement_resolver_types() {
    let degree_path = samples_dir().join("neu-khoury-bscs-boston.yaml");
    assert!(
        degree_path.exists(),
        "fixture missing: {} — a missing fixture is a broken test, not a skip",
        degree_path.display()
    );

    let program = load_degree_from_yaml(&degree_path).expect("Failed to load degree");
    let mut req_resolver = RequirementResolver::new(&program.courses);

    let resolved_reqs = req_resolver.resolve_all(&program.requirements);

    // Should have resolved requirements
    assert!(
        !resolved_reqs.is_empty(),
        "Should have resolved requirements"
    );

    // Check for fixed requirements (type: all)
    let fixed_reqs: Vec<_> = resolved_reqs.iter().filter(|r| !r.is_variable).collect();
    assert!(
        !fixed_reqs.is_empty(),
        "Should have some fixed requirements"
    );

    // Check for variable requirements (type: select or one_of)
    let var_reqs: Vec<_> = resolved_reqs.iter().filter(|r| r.is_variable).collect();
    assert!(
        !var_reqs.is_empty(),
        "Should have some variable requirements"
    );

    // Print stats for debugging
    println!("Fixed requirements: {}", fixed_reqs.len());
    println!("Variable requirements: {}", var_reqs.len());
    for req in &var_reqs {
        println!("  {}: {} choices", req.id, req.choice_count);
    }
}

/// Test plan generation statistics accuracy
#[test]
fn test_plan_generation_stats() {
    let degree_path = samples_dir().join("csu-cs-bscs-general.yaml");
    assert!(
        degree_path.exists(),
        "fixture missing: {} — a missing fixture is a broken test, not a skip",
        degree_path.display()
    );

    let program = load_degree_from_yaml(&degree_path).expect("Failed to load degree");

    let config = PlanGeneratorConfig {
        max_plans: 1000,
        ignore_duplicates: false,
        sample_count: 5,
        ..Default::default()
    };

    let generator = PlanGenerator::new(&program.requirements, &program.courses, config);
    let (plans, stats) = generator.generate_all();

    // Stats should reflect actual generation
    assert_eq!(
        stats.plans_generated,
        plans.len(),
        "Stats should match actual plans"
    );

    // If we hit the limit, truncation should be detected
    if plans.len() >= 1000 {
        assert!(stats.was_truncated(), "Should detect truncation");
    }

    println!("Generated {} plans", stats.plans_generated);
    println!("Total possible: {}", stats.total_possible);
    println!("Variable requirements: {}", stats.variable_requirements);
}

/// Test plan variant deduplication
#[test]
fn test_plan_deduplication() {
    use std::collections::HashMap;

    // Create simple test data
    let mut courses = HashMap::new();
    courses.insert(
        "CS1000".to_string(),
        nu_analytics::core::models::course::Course {
            credit_hours: 4.0,
            ..Default::default()
        },
    );
    courses.insert(
        "CS2000".to_string(),
        nu_analytics::core::models::course::Course {
            credit_hours: 4.0,
            ..Default::default()
        },
    );

    // Create two equivalent plans with different requirement orderings
    let mut choices1 = HashMap::new();
    choices1.insert("req1".to_string(), vec!["CS1000".to_string()]);
    choices1.insert("req2".to_string(), vec!["CS2000".to_string()]);

    let mut choices2 = HashMap::new();
    choices2.insert("req2".to_string(), vec!["CS2000".to_string()]);
    choices2.insert("req1".to_string(), vec!["CS1000".to_string()]);

    let credits: HashMap<String, f32> = courses
        .iter()
        .map(|(k, c)| (k.clone(), c.credit_hours))
        .collect();

    let plan1 = PlanVariant::new(choices1, &credits);
    let plan2 = PlanVariant::new(choices2, &credits);

    // Plans should be equivalent
    assert!(
        plan1.is_equivalent_to(&plan2),
        "Plans with same courses should be equivalent"
    );
    assert_eq!(plan1.fingerprint(), plan2.fingerprint());
}

/// Two different sets of choices can come to the same courses, when a course sits in two
/// pools. `ignore_duplicates` skips the repeat; without it, both plans are kept.
#[test]
fn test_ignore_duplicates_decides_whether_a_repeated_plan_is_kept() {
    let (program, _) = parse_degree_auto(
        r"
degree:
  name: Two pools with the same courses
  degree_type: BS
  system_type: semester
requirements:
  first: { type: select, category: major, count: 1, from: { courses: [CS1, CS2, CS3] } }
  second: { type: select, category: major, count: 1, from: { courses: [CS1, CS2, CS3] } }
courses:
  CS1: { name: One, prefix: CS, number: '1', credit_hours: 3 }
  CS2: { name: Two, prefix: CS, number: '2', credit_hours: 3 }
  CS3: { name: Three, prefix: CS, number: '3', credit_hours: 3 }
",
    )
    .expect("parses");
    let plans = |ignore_duplicates| {
        let config = PlanGeneratorConfig {
            ignore_duplicates,
            ..Default::default()
        };
        let (plans, _) =
            PlanGenerator::new(&program.requirements, &program.courses, config).generate_all();
        let mut courses: Vec<_> = plans.iter().map(PlanVariant::fingerprint).collect();
        courses.sort_unstable();
        courses
    };
    let kept = plans(false);
    let mut distinct = kept.clone();
    distinct.dedup();
    // Choosing CS1 then CS2 is the same plan as CS2 then CS1.
    assert!(kept.len() > distinct.len(), "no plan repeated: {kept:?}");
    assert_eq!(plans(true), distinct);
}

/// Test plan score comparison logic
#[test]
fn test_plan_score_comparison() {
    use nu_analytics::core::degree::PlanScore;

    let score1 = PlanScore {
        terms_required: 8,
        total_complexity: 150,
        longest_delay: 6,
        longest_delay_chain: Vec::new(),
        is_calc_ready: false,
        avg_chain_length: 2.5,
        parts: None,
    };

    let score2 = PlanScore {
        terms_required: 9,
        total_complexity: 160,
        longest_delay: 7,
        longest_delay_chain: Vec::new(),
        is_calc_ready: false,
        avg_chain_length: 3.0,
        parts: None,
    };

    let score3 = PlanScore {
        terms_required: 8,
        total_complexity: 140,
        longest_delay: 5,
        longest_delay_chain: Vec::new(),
        is_calc_ready: false,
        avg_chain_length: 2.0,
        parts: None,
    };

    // Basic comparison
    assert!(score1.is_shorter_than(&score2));
    assert!(score2.is_longer_than(&score1));

    // Same terms, different complexity
    assert!(score3.has_lower_complexity(&score1));
    assert!(!score1.has_lower_complexity(&score3));
}

/// Test plan category utilities
#[test]
fn test_plan_category_utilities() {
    use nu_analytics::core::degree::PlanCategory;

    assert_eq!(PlanCategory::Shortest.display_name(), "Shortest Path");
    assert_eq!(PlanCategory::Shortest.file_name(), "shortest");

    assert_eq!(PlanCategory::Longest.display_name(), "Longest Path");
    assert_eq!(PlanCategory::Longest.file_name(), "longest");

    assert_eq!(
        PlanCategory::CalcReadyShortest.display_name(),
        "Calculus-Ready Shortest"
    );
    assert_eq!(
        PlanCategory::CalcReadyShortest.file_name(),
        "calc-ready-shortest"
    );

    assert_eq!(PlanCategory::RandomSample.display_name(), "Random Sample");
    assert_eq!(PlanCategory::RandomSample.file_name(), "random-sample");
}

/// Debug test: Print resolved requirements for CSU to verify 400-level handling
#[test]
fn test_csu_major_requirements_resolve_to_expected_shapes() {
    // Was a println!-only scratchpad. The figures below are measured, and they are the
    // ones the scratchpad was written to inspect: that the CSU sample's 400-level
    // requirements resolve at all, and that the elective pool really is 400-level CS.
    let degree_path = samples_dir().join("csu-cs-bscs-general.yaml");
    assert!(
        degree_path.exists(),
        "fixture missing: {}",
        degree_path.display()
    );

    let program = load_degree_from_yaml(&degree_path).expect("Failed to load degree");
    let mut req_resolver = RequirementResolver::new(&program.courses);
    let resolved = req_resolver.resolve_all(&program.requirements);

    let major_count = resolved
        .iter()
        .filter(|r| r.category.as_deref() == Some("major"))
        .count();
    assert!(
        major_count > 0,
        "the CSU sample must resolve at least one major requirement"
    );

    let capstone = resolved
        .iter()
        .find(|r| r.id == "capstone")
        .expect("the CSU sample defines a `capstone` requirement");
    assert!(
        capstone.choice_count > 0,
        "capstone must offer at least one choice"
    );
    assert_eq!(
        capstone.choice_count,
        capstone.choices.len(),
        "capstone choice_count must match the enumerated choices"
    );

    let electives = resolved
        .iter()
        .find(|r| r.id == "cs_400_electives")
        .expect("the CSU sample defines a `cs_400_electives` requirement");
    let pool: std::collections::HashSet<String> = electives.choices.iter().flatten().collect();
    assert!(
        pool.len() >= 20,
        "the 400-level elective pool should be substantial, got {} courses",
        pool.len()
    );
    assert!(
        pool.iter().all(|c| c.starts_with("CS4")),
        "every course in cs_400_electives must be a 400-level CS course, got {:?}",
        pool.iter()
            .filter(|c| !c.starts_with("CS4"))
            .collect::<Vec<_>>()
    );

    let tech_focus = resolved
        .iter()
        .find(|r| r.id.contains("tech_focus"))
        .expect("the CSU sample defines a tech-focus requirement");
    assert!(
        tech_focus.choice_count > 0,
        "tech focus must offer at least one choice"
    );
}

/// Test selected plans collection
#[test]
fn test_selected_plans_collection() {
    use nu_analytics::core::degree::{PlanScore, ScoredPlan, SelectedPlans};
    use nu_analytics::core::report::term_scheduler::TermPlan;
    use std::collections::HashMap;

    #[allow(clippy::cast_precision_loss)]
    let create_scored_plan = |courses: &[&str]| ScoredPlan {
        variant: PlanVariant::from_parts(
            courses
                .iter()
                .map(std::string::ToString::to_string)
                .collect(),
            HashMap::new(),
            courses.len() as f32 * 3.0,
        ),
        score: PlanScore::default(),
        schedule: TermPlan::new(8, false, 15.0),
        course_metrics: HashMap::new(),
    };

    let selected = SelectedPlans {
        shortest: Some(create_scored_plan(&["CS1000", "CS2000"])),
        longest: Some(create_scored_plan(&["CS1000", "CS2000", "CS3000"])),
        calc_ready_shortest: None,
        random_samples: vec![
            create_scored_plan(&["CS1000"]),
            create_scored_plan(&["CS2000"]),
        ],
        total_plans_seen: 100,
        calc_ready_suppressed: false,
    };

    assert_eq!(selected.special_plan_count(), 2);
    assert_eq!(selected.total_count(), 4);

    // Test iteration
    assert_eq!(selected.iter().count(), 4);
}

/// Test plan generation with `include_courses`
#[test]
fn test_plan_generation_with_includes() {
    let degree_path = samples_dir().join("csu-cs-bscs-general.yaml");
    assert!(
        degree_path.exists(),
        "fixture missing: {} — a missing fixture is a broken test, not a skip",
        degree_path.display()
    );

    let program = load_degree_from_yaml(&degree_path).expect("Failed to load degree");

    // Generate plans with include courses
    let config = PlanGeneratorConfig {
        max_plans: 100,
        ignore_duplicates: false,
        sample_count: 5,
        include_courses: vec!["CS150B".to_string(), "MATH156".to_string()],
        ..Default::default()
    };

    let generator = PlanGenerator::new(&program.requirements, &program.courses, config);
    let plans: Vec<PlanVariant> = generator.generate().take(50).collect();

    // All plans should contain the included courses
    for plan in &plans {
        assert!(
            plan.courses.contains(&"CS150B".to_string()),
            "All plans should include CS150B"
        );
        assert!(
            plan.courses.contains(&"MATH156".to_string()),
            "All plans should include MATH156"
        );
    }
}

/// Test plan generation with `exclude_courses`
#[test]
fn test_plan_generation_with_excludes() {
    let degree_path = samples_dir().join("csu-cs-bscs-general.yaml");
    assert!(
        degree_path.exists(),
        "fixture missing: {} — a missing fixture is a broken test, not a skip",
        degree_path.display()
    );

    let program = load_degree_from_yaml(&degree_path).expect("Failed to load degree");

    // Generate plans with excluded courses
    let config = PlanGeneratorConfig {
        max_plans: 100,
        ignore_duplicates: false,
        sample_count: 5,
        exclude_courses: vec!["MATH160".to_string(), "MATH161".to_string()],
        ..Default::default()
    };

    let generator = PlanGenerator::new(&program.requirements, &program.courses, config);
    let plans: Vec<PlanVariant> = generator.generate().take(50).collect();

    // No plan should contain the excluded courses
    for plan in &plans {
        assert!(
            !plan.courses.contains(&"MATH160".to_string()),
            "No plan should contain excluded course MATH160"
        );
        assert!(
            !plan.courses.contains(&"MATH161".to_string()),
            "No plan should contain excluded course MATH161"
        );
    }
}

/// An include locks the requirements it satisfies and no others.
#[test]
fn test_includes_lock_only_what_they_satisfy() {
    let program = load_degree_from_yaml(samples_dir().join("csu-cs-bscs-general.yaml"))
        .expect("Failed to load degree");
    let choices = |include: &str, requirement: &str| {
        let config = PlanGeneratorConfig {
            include_courses: vec![include.to_string()],
            ..Default::default()
        };
        PlanGenerator::new(&program.requirements, &program.courses, config)
            .get_stats()
            .requirement_choices
            .into_iter()
            .find_map(|(id, count)| (id == requirement).then_some(count))
    };
    assert_eq!(choices("MATH156", "capstone"), Some(19));
    assert_eq!(choices("CS410", "capstone"), None, "one choice left");

    // The technology focus, 6 credits beside one computer science course, and the minor, which
    // lists no course. Any include used to lock it to the minor.
    let focus_or_minor = 1_403 * 21 + 1;
    for include in ["MATH156", "CS410"] {
        assert_eq!(
            choices(include, "tech_focus_or_minor"),
            Some(focus_or_minor),
            "{include}"
        );
    }
}
