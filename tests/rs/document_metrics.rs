//! What the document metrics say about the eight Colorado State concentrations.
//!
//! The expected values were worked out from the same documents by a separate program, not
//! read back from this one.

use nu_analytics::core::degree::document_metrics::{DocumentMetrics, DEFAULT_ELECTIVE_MIN_OPTIONS};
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
fn the_composition_of_two_concentrations_matches_the_published_example() {
    // Major required, major elective, other elective and other required, of 120 credits.
    for (name, parts) in [
        ("computer science", [44.0, 33.0, 40.0, 3.0]),
        ("computer science education", [74.0, 15.0, 28.0, 3.0]),
    ] {
        let composition = metrics_of(name).credit_composition.expect(name);
        assert_close(composition.major_required, parts[0] / 120.0, name);
        assert_close(composition.major_elective, parts[1] / 120.0, name);
        assert_close(composition.other_elective, parts[2] / 120.0, name);
        assert_close(composition.other_required, parts[3] / 120.0, name);
        assert_close(composition.not_modeled, 0.0, name);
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
    }
}
