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

/// Name, then fixed, either/or, pool and open credits. Each degree lays out 120.
const CLASSES: [(&str, [f64; 4]); 8] = [
    ("computer science", [23.0, 24.0, 31.0, 42.0]),
    ("artificial intelligence", [26.0, 40.0, 20.0, 34.0]),
    ("computing for creatives", [30.0, 23.5, 27.0, 39.5]),
    ("computer science education", [45.0, 32.0, 18.0, 25.0]),
    ("human-centered computing", [26.0, 36.0, 23.0, 35.0]),
    ("networks and security", [34.0, 28.0, 20.0, 38.0]),
    ("software engineering", [40.0, 24.0, 18.0, 38.0]),
    ("computing systems", [23.0, 28.0, 32.0, 37.0]),
];

#[test]
fn the_credits_and_the_elective_share_match_the_values_worked_out_separately() {
    for (name, [fixed, either_or, pool, open]) in CLASSES {
        let metrics = metrics_of(name);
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

/// Name, then the credits of the major that are elective, and all of the major's.
const MAJOR_ELECTIVES: [(&str, f64, f64); 8] = [
    ("computer science", 33.0, 77.0),
    ("artificial intelligence", 17.0, 80.0),
    ("computing for creatives", 21.0, 71.5),
    ("computer science education", 15.0, 89.0),
    ("human-centered computing", 20.0, 79.0),
    ("networks and security", 17.0, 76.0),
    ("software engineering", 15.0, 76.0),
    ("computing systems", 29.0, 77.0),
];

#[test]
fn the_majors_own_electives_match_the_values_worked_out_separately() {
    for (name, elective, major) in MAJOR_ELECTIVES {
        let metrics = metrics_of(name);
        assert_close(metrics.major_elective_credits, elective, name);
        assert_close(metrics.major_credits, major, name);
        assert_close(
            metrics.major_elective_share.expect(name),
            elective / major,
            name,
        );
    }
}
