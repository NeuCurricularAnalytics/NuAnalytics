//! Effective choice on small random degrees, against answers worked out by a separate program
//! that lists every way to fill the major and tries every set of courses to add.
//!
//! The degrees have paths in paths, groups, `[A, B]`, `{A, B}`, general education and requisites
//! of every kind, in combinations no one would think of. `limited` has, for each option that
//! does not always work, whether it works at all and why not always.

use nu_analytics::core::degree::document_metrics::{DocumentMetrics, UsableOptions};
use nu_analytics::core::degree::parse_degree_json;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Deserialize)]
struct Case {
    degree: Value,
    /// Ways to fill the major, those that count, and the courses each of them needs more.
    nominal: f64,
    ways: f64,
    to_add: usize,
    incomplete: Vec<String>,
    options: BTreeMap<String, Options>,
}

/// The options of one requirement.
#[derive(Debug, PartialEq, Deserialize)]
struct Options {
    every: usize,
    limited: Vec<String>,
}

impl From<&UsableOptions> for Options {
    fn from(row: &UsableOptions) -> Self {
        let word = |value: Value| value.as_str().map(str::to_string).unwrap_or_default();
        let limited = row.limited.iter().map(|one| {
            let works = serde_json::to_value(one.works).expect("a word");
            let because = serde_json::to_value(one.because).expect("a word");
            format!("{} {}", word(works), word(because))
        });
        let mut limited: Vec<String> = limited.collect();
        limited.sort_unstable();
        Self {
            every: row.every,
            limited,
        }
    }
}

#[test]
fn effective_choice_is_that_of_every_way_listed() {
    let cases = include_str!("../assets/effective-choice-cases.json");
    let cases: Vec<Case> = serde_json::from_str(cases).expect("the cases");
    assert!(cases.len() >= 150);
    for case in cases {
        let text = case.degree.to_string();
        let program = parse_degree_json(&text).expect("a degree");
        let metrics = DocumentMetrics::of(&program, 5);
        assert_eq!(metrics.nominal_choice_ways, Some(case.nominal), "{text}");
        assert_eq!(metrics.effective_choice_ways, Some(case.ways), "{text}");
        assert_eq!(metrics.courses_to_add, Some(case.to_add), "{text}");
        assert_eq!(metrics.incomplete_requirements, case.incomplete, "{text}");
        let rows = metrics.by_requirement.expect("asked for").usable_options;
        let rows = rows.iter().map(|row| (row.id.clone(), Options::from(row)));
        assert_eq!(rows.collect::<BTreeMap<_, _>>(), case.options, "{text}");
    }
}
