//! What the eight Colorado State calculus-ready fixtures promise the tests that use them.
//!
//! The choice and credit metrics are checked against values worked out from these documents
//! by a separate program, so a document that changed would make those checks meaningless.

use nu_analytics::core::degree::analysis::{analyze, AnalysisConfig, AnalysisEvent};
use nu_analytics::core::degree::{parse_degree_json, validate_degree_program, SamplingStrategy};

use super::degree_fixtures::CSU_CALC_READY;

/// Everything Colorado State teaches below the first calculus course.
const PRECALCULUS: [&str; 7] = [
    "MATH117", "MATH118", "MATH120", "MATH124", "MATH125", "MATH126", "MATH127",
];

#[test]
fn every_document_is_valid_and_carries_no_conversion_notes() {
    for (name, body) in CSU_CALC_READY {
        let program = parse_degree_json(body).unwrap_or_else(|e| panic!("{name}: {e}"));
        let result = validate_degree_program(&program);
        assert!(result.errors.is_empty(), "{name}: {:?}", result.errors);
        // The notes in the source documents are private; a refreshed copy must drop them too.
        assert!(
            program.conversion_warnings.is_empty() && program.corrections_applied.is_empty(),
            "{name}: remove the conversion notes before adding a document here"
        );
        assert_eq!(program.degree.total_credits, Some(120), "{name}");
        assert_eq!(program.degree.unitid, Some(126_818), "{name}");
    }
}

#[test]
fn no_plan_takes_a_course_below_calculus() {
    for (name, body) in CSU_CALC_READY {
        let program = parse_degree_json(body).unwrap_or_else(|e| panic!("{name}: {e}"));
        let config = AnalysisConfig {
            max_plans: 100,
            ignore_duplicates: true,
            sample_count: 1,
            sampling_strategy: SamplingStrategy::Shuffled,
            include_courses: Vec::new(),
            random_seed: None,
            time_limit: None,
            target_course: None,
        };
        let mut skipped = Vec::new();
        let analysis = analyze(program, &config, &mut |event| {
            if let AnalysisEvent::PlanSkipped(reason) = event {
                skipped.push(reason.to_owned());
            }
        });
        assert!(skipped.is_empty(), "{name}: plans failed: {skipped:?}");
        assert!(analysis.plans_processed > 90, "{name}: too few plans");
        let taken = analysis.report_stats.course_ids();
        assert!(
            taken.iter().any(|c| c == "CS220"),
            "{name}: every plan takes CS220"
        );
        for course in PRECALCULUS {
            assert!(
                !taken.iter().any(|c| c == course),
                "{name}: a plan takes {course}"
            );
        }
    }
}
