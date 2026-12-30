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

/// Name, then pool, open and laid-out credits, and the elective share.
const ELECTIVES: [(&str, f64, f64, f64, f64); 8] = [
    ("computer science", 31.0, 42.0, 120.0, 73.0 / 120.0),
    ("artificial intelligence", 20.0, 34.0, 120.0, 54.0 / 120.0),
    ("computing for creatives", 27.0, 39.5, 120.0, 66.5 / 120.0),
    (
        "computer science education",
        18.0,
        25.0,
        120.0,
        43.0 / 120.0,
    ),
    ("human-centered computing", 23.0, 35.0, 120.0, 58.0 / 120.0),
    ("networks and security", 20.0, 38.0, 120.0, 58.0 / 120.0),
    ("software engineering", 18.0, 38.0, 120.0, 56.0 / 120.0),
    ("computing systems", 32.0, 37.0, 120.0, 69.0 / 120.0),
];

#[test]
fn elective_share_and_its_parts_match_the_values_worked_out_separately() {
    for (name, pool, open, laid_out, share) in ELECTIVES {
        let metrics = metrics_of(name);
        assert_close(metrics.pool_credits, pool, name);
        assert_close(metrics.open_credits, open, name);
        assert_close(metrics.laid_out_credits, laid_out, name);
        assert_close(metrics.elective_share.expect(name), share, name);
        assert_eq!(metrics.stated_credits, Some(120), "{name}");
    }
}

/// Name, then fixed and either/or credits. With the pools and open slots above they are all
/// the credits laid out.
const FIXED_AND_EITHER_OR: [(&str, f64, f64); 8] = [
    ("computer science", 23.0, 24.0),
    ("artificial intelligence", 26.0, 40.0),
    ("computing for creatives", 30.0, 23.5),
    ("computer science education", 45.0, 32.0),
    ("human-centered computing", 26.0, 36.0),
    ("networks and security", 34.0, 28.0),
    ("software engineering", 40.0, 24.0),
    ("computing systems", 23.0, 28.0),
];

#[test]
fn the_four_classes_match_the_values_worked_out_separately_and_add_up() {
    for (name, fixed, either_or) in FIXED_AND_EITHER_OR {
        let metrics = metrics_of(name);
        assert_close(metrics.fixed_credits, fixed, name);
        assert_close(metrics.either_or_credits, either_or, name);
        assert_close(
            metrics.fixed_credits
                + metrics.either_or_credits
                + metrics.pool_credits
                + metrics.open_credits,
            metrics.laid_out_credits,
            name,
        );
    }
}
