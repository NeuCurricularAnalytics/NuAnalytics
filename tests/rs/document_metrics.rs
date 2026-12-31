//! What the document metrics say about the eight Colorado State concentrations.
//!
//! The expected values were worked out from the same documents by a separate program, not
//! read back from this one.

use nu_analytics::core::degree::document_metrics::{
    ways_in_words, Because, ChoiceByRequirement, ChoiceMethod, DocumentMetrics, Works,
    DEFAULT_ELECTIVE_MIN_OPTIONS,
};
use nu_analytics::core::degree::parse_degree_json;

use super::degree_fixtures::CSU_CALC_READY;

fn metrics_of(name: &str) -> DocumentMetrics {
    let (_, body) = CSU_CALC_READY
        .into_iter()
        .find(|(fixture, _)| *fixture == name)
        .unwrap_or_else(|| panic!("no fixture {name}"));
    let program = parse_degree_json(body).unwrap_or_else(|e| panic!("{name}: {e}"));
    DocumentMetrics::of(&program, DEFAULT_ELECTIVE_MIN_OPTIONS)
}

/// What is said of each requirement.
fn by_requirement(metrics: &DocumentMetrics) -> &ChoiceByRequirement {
    metrics.by_requirement.as_ref().expect("asked for")
}

#[track_caller]
fn assert_close(actual: f64, expected: f64, what: &str) {
    assert!(
        (actual - expected).abs() < 1e-9,
        "{what}: {actual} is not {expected}"
    );
}

/// What was worked out for one degree.
struct Expected {
    name: &'static str,
    /// Fixed, either/or, pool and open. Each degree lays out 120.
    classes: [f64; 4],
    /// The major's elective credits, and all of its credits.
    major: [f64; 2],
    /// Free electives: what the degree still needs after everything else, not what its
    /// document states.
    free: f64,
}

const EXPECTED: [Expected; 8] = [
    Expected {
        name: "computer science",
        classes: [23.0, 24.0, 31.0, 42.0],
        major: [33.0, 77.0],
        free: 22.0,
    },
    Expected {
        name: "artificial intelligence",
        classes: [26.0, 40.0, 20.0, 34.0],
        major: [17.0, 80.0],
        free: 19.0,
    },
    Expected {
        name: "computing for creatives",
        classes: [30.0, 23.5, 27.0, 39.5],
        major: [21.0, 71.5],
        free: 27.5,
    },
    Expected {
        name: "computer science education",
        classes: [45.0, 32.0, 18.0, 25.0],
        major: [15.0, 89.0],
        free: 13.0,
    },
    Expected {
        name: "human-centered computing",
        classes: [26.0, 36.0, 23.0, 35.0],
        major: [20.0, 79.0],
        free: 20.0,
    },
    Expected {
        name: "networks and security",
        classes: [34.0, 28.0, 20.0, 38.0],
        major: [17.0, 76.0],
        free: 23.0,
    },
    Expected {
        name: "software engineering",
        classes: [40.0, 24.0, 18.0, 38.0],
        major: [15.0, 76.0],
        free: 23.0,
    },
    Expected {
        name: "computing systems",
        classes: [23.0, 28.0, 32.0, 37.0],
        major: [29.0, 77.0],
        free: 22.0,
    },
];

#[test]
fn the_credits_and_the_elective_share_match_the_values_worked_out_separately() {
    for Expected { name, classes, .. } in EXPECTED {
        let metrics = metrics_of(name);
        let [fixed, either_or, pool, open] = classes;
        assert_close(metrics.fixed_credits, fixed, name);
        assert_close(metrics.either_or_credits, either_or, name);
        assert_close(metrics.pool_credits, pool, name);
        assert_close(metrics.open_credits, open, name);
        assert_close(metrics.laid_out_credits, 120.0, name);
        assert_eq!(metrics.stated_credits, Some(120), "{name}");
        let share = metrics.elective_share.expect(name);
        assert_close(share, (pool + open) / 120.0, name);
    }
}

#[test]
fn the_majors_own_electives_match_the_values_worked_out_separately() {
    for Expected { name, major, .. } in EXPECTED {
        let metrics = metrics_of(name);
        let [elective, all] = major;
        assert_close(metrics.major_elective_credits, elective, name);
        assert_close(metrics.major_credits, all, name);
        let share = metrics.major_elective_share.expect(name);
        assert_close(share, elective / all, name);
    }
}

#[test]
fn free_electives_match_the_values_worked_out_separately() {
    for Expected { name, free, .. } in EXPECTED {
        let metrics = metrics_of(name);
        assert_close(metrics.free_elective_credits.expect(name), free, name);
        let share = metrics.free_elective_share.expect(name);
        assert_close(share, free / 120.0, name);
        assert!(metrics.undecided_elective_blocks.is_empty(), "{name}");
    }
}

#[test]
fn every_composition_follows_from_the_credits_worked_out_separately() {
    for expected in EXPECTED {
        let name = expected.name;
        let [fixed, either_or, pool, open] = expected.classes;
        let [major_elective, major] = expected.major;
        let composition = metrics_of(name).credit_composition.expect(name);
        let major_required = major - major_elective;
        for (part, credits) in [
            (composition.major_required, major_required),
            (composition.major_elective, major_elective),
            (composition.other_elective, pool + open - major_elective),
            (
                composition.other_required,
                fixed + either_or - major_required,
            ),
        ] {
            assert_close(part, credits / 120.0, name);
        }
        assert_close(composition.not_modeled, 0.0, name);
    }
}

/// The base-2 logarithm of the ways to fill each major, and that number in words.
const NOMINAL_CHOICE: [(&str, f64, &str); 8] = [
    ("computer science", 45.809_027_932_843, "about 62 trillion"),
    (
        "artificial intelligence",
        25.928_564_638_467,
        "about 64 million",
    ),
    (
        "computing for creatives",
        26.905_844_561_967,
        "about 130 million",
    ),
    (
        "computer science education",
        24.013_453_536_053,
        "about 17 million",
    ),
    (
        "human-centered computing",
        35.089_673_612_257,
        "about 37 billion",
    ),
    (
        "networks and security",
        30.956_880_026_368,
        "about 2.1 billion",
    ),
    ("software engineering", 18.007_027_266_894, "about 263,000"),
    ("computing systems", 34.886_128_416_324, "about 32 billion"),
];

#[test]
fn nominal_choice_matches_the_values_worked_out_separately() {
    for (name, bits, words) in NOMINAL_CHOICE {
        let metrics = metrics_of(name);
        let counted = metrics.nominal_choice_bits.expect(name);
        assert_close(counted, bits, name);
        assert_eq!(ways_in_words(counted), words, "{name}");
        let rows = &by_requirement(&metrics).nominal_choice_by_requirement;
        assert_close(rows.iter().map(|row| row.bits).sum(), bits, name);
        assert!(metrics.short_pools.is_empty(), "{name}");
    }
    let software = metrics_of("software engineering").nominal_choice_ways;
    assert_eq!(software, Some(263_424.0));
}

/// The ways to fill each major without an extra course.
const EFFECTIVE_CHOICE: [(&str, f64); 8] = [
    ("computer science", 831_508_713_720.0),
    ("artificial intelligence", 6_063_552.0),
    ("computing for creatives", 19_848_240.0),
    ("computer science education", 3_445_200.0),
    ("human-centered computing", 184_514_760.0),
    ("networks and security", 66_313_080.0),
    ("software engineering", 32_760.0),
    ("computing systems", 310_107_364.0),
];

#[test]
fn effective_choice_matches_the_values_worked_out_separately() {
    for (name, ways) in EFFECTIVE_CHOICE {
        let metrics = metrics_of(name);
        assert_eq!(metrics.effective_choice_ways, Some(ways), "{name}");
        assert_eq!(metrics.effective_choice_method, Some(ChoiceMethod::Exact));
        let share = metrics.usable_choice_share.expect(name);
        assert_close(share, ways / metrics.nominal_choice_ways.expect(name), name);
        assert_eq!(metrics.courses_to_add, Some(0), "{name}");
        assert!(metrics.needs_set_aside.is_empty(), "{name}");
        assert!(metrics.incomplete_requirements.is_empty(), "{name}");
        assert!(!metrics.effective_choice_cut, "{name}");
    }
}

#[test]
fn the_usable_options_of_the_ai_concentration_match_the_values_worked_out_separately() {
    // Issues 26 and 43.
    let metrics = metrics_of("artificial intelligence");
    let options = &by_requirement(&metrics).usable_options;
    let of = |name: &str| {
        let found = options.iter().find(|row| {
            row.name
                .as_deref()
                .is_some_and(|full| full.starts_with(name))
        });
        found.unwrap_or_else(|| panic!("no requirement {name}"))
    };
    for (name, every, some, no) in [
        ("CS course numbered 300", 20, 3, 1),
        ("Technical Electives", 3, 6, 3),
        ("Additional Computer Science", 9, 1, 0),
        ("Systems Elective", 2, 1, 0),
        ("Capstone Courses", 3, 0, 0),
    ] {
        let row = of(name);
        assert_eq!((row.every, row.some, row.no), (every, some, no), "{name}");
        assert_eq!(row.limited.len(), some + no, "{name}");
    }
    let limited = |name: &str, option: &str| {
        let found = of(name).limited.iter().find(|one| one.option == option);
        let one = found.unwrap_or_else(|| panic!("{option} works"));
        let needs = one.needs.as_deref().unwrap_or_default();
        (one.works, one.because, needs, one.outside.join(", "))
    };
    let electives = "Technical Electives";
    assert_eq!(
        limited(electives, "MATH450"),
        (
            Works::Some,
            Because::OtherChoice,
            "MATH256 | MATH261",
            String::new()
        )
    );
    assert_eq!(
        limited(electives, "MATH430"),
        (
            Works::No,
            Because::OutsideDegree,
            "MATH340",
            "MATH340".into()
        )
    );
    // Its prerequisite is in the same pool, and needs one that is not in the degree.
    assert_eq!(
        limited(electives, "STAT342"),
        (
            Works::No,
            Because::OutsideDegree,
            "STAT341",
            "STAT158".into()
        )
    );
    // This one is offered in the same pool, for the same pick.
    assert_eq!(
        limited("CS course numbered 300", "CS456"),
        (Works::No, Because::NotTogether, "CS356", String::new())
    );
}

#[test]
fn an_option_that_takes_the_place_of_a_needed_course_says_so() {
    let metrics = metrics_of("computing for creatives");
    let options = &by_requirement(&metrics).usable_options;
    let limited = options.iter().flat_map(|row| &row.limited);
    let math269 = limited.clone().find(|one| one.option == "MATH269");
    let math269 = math269.expect("it does not work");
    assert_eq!(
        (math269.works, math269.because),
        (Works::No, Because::LeavesOutNeeded)
    );
    // Whatever does not work with any other choice has a reason that names the cause.
    for one in limited.filter(|one| one.works == Works::No) {
        assert_eq!(
            one.because == Because::OutsideDegree,
            !one.outside.is_empty(),
            "{}",
            one.option
        );
    }
}

/// The courses of each document that have a prerequisite recorded, and all of its courses.
const RECORDED_PREREQUISITES: [(&str, usize, usize); 8] = [
    ("computer science", 126, 197),
    ("artificial intelligence", 66, 107),
    ("computing for creatives", 52, 98),
    ("computer science education", 56, 98),
    ("human-centered computing", 78, 144),
    ("networks and security", 129, 201),
    ("software engineering", 50, 89),
    ("computing systems", 126, 197),
];

#[test]
fn recorded_prerequisites_match_the_values_worked_out_separately() {
    for (name, with, defined) in RECORDED_PREREQUISITES {
        let metrics = metrics_of(name);
        assert_eq!(metrics.courses_with_prerequisites, with, "{name}");
        assert_eq!(metrics.courses_defined, defined, "{name}");
        assert!(metrics.prerequisite_share.expect(name) > 0.5, "{name}");
    }
}
