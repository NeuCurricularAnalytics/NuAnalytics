//! What `degree analyze` prints of its result.

use super::analyze::AnalysisContext;
use super::degree_title;
use crate::commands::one_line;
use nu_analytics::core::statistics::aggregator::{ComplexityStats, MetricStats, Typical};

/// Print summary of selected plans
pub(super) fn print_selection_summary(
    selected: &nu_analytics::core::degree::SelectedPlans,
    plans_processed: usize,
) {
    eprintln!("✓ Processed {plans_processed} plans");
    eprintln!();
    eprintln!("Selected Plans:");
    eprintln!(
        "  Shortest: {} terms",
        selected
            .shortest
            .as_ref()
            .map_or_else(|| "N/A".to_string(), |p| p.score.terms_required.to_string())
    );
    eprintln!(
        "  Longest: {} terms",
        selected
            .longest
            .as_ref()
            .map_or_else(|| "N/A".to_string(), |p| p.score.terms_required.to_string())
    );
    eprintln!(
        "  Calc-Ready: {}",
        if selected.calc_ready_shortest.is_some() {
            "found"
        } else {
            "N/A"
        }
    );
    eprintln!("  Random Samples: {}", selected.random_samples.len());
}

/// Print final analysis summary
pub(super) fn print_analysis_summary(ctx: &AnalysisContext<'_>, plans_processed: usize) {
    println!();
    println!("Degree Analysis Complete");
    println!("========================");
    println!("Degree: {}", degree_title(&ctx.program.degree));
    println!("Plans analyzed: {plans_processed}");

    let degree_stats = ctx.report_stats.degree_stats();
    let typical = Typical::from_setting(&ctx.calc_strategy);
    println!();
    println!("Degree Statistics (across all plans):");
    let plans = degree_stats.plan_count;
    println!(
        "{}",
        statistics_line("Complexity", &degree_stats.total_complexity, plans, typical)
    );
    println!(
        "{}",
        statistics_line("Longest Delay", &degree_stats.longest_delay, plans, typical)
    );
    if let Some(parts) = &degree_stats.parts {
        if let Some(line) = blocking_line(parts, plans, typical) {
            println!("{line}");
        }
    }
    println!();
    println!("Degree Requirements:");
    for line in document_summary(&ctx.document) {
        println!("  {line}");
    }
}

/// A metric over the plans: its median or mean, its range and, where plans can differ, how much
/// they do.
fn statistics_line(name: &str, metric: &MetricStats, plans: usize, typical: Typical) -> String {
    let varies = metric.cv(plans).map_or_else(String::new, |cv| {
        format!(", coefficient of variation {:.1}%", cv * 100.0)
    });
    format!(
        "  {name}: {} {:.1}, range {:.1}-{:.1}{varies}",
        typical.name(),
        typical.of(metric),
        metric.min,
        metric.max
    )
}

/// How much of the complexity is courses holding up others, and which is most often the one
/// that holds up the most. `None` when the plans have no courses.
fn blocking_line(parts: &ComplexityStats, plans: usize, typical: Typical) -> Option<String> {
    let share = parts.blocking_share.as_ref()?;
    let percent = |part: f64| part * 100.0;
    let highest = parts.highest_blocking_course.as_ref();
    let most = highest.map_or_else(String::new, |highest| {
        let course = one_line(&highest.course);
        let of = if highest.plans == plans {
            "every plan".to_string()
        } else {
            format!("{} of {plans} plans", highest.plans)
        };
        format!(
            "; {course} holds up the most in {of}, {:.1} courses",
            highest.blocking
        )
    });
    Some(format!(
        "  Blocking share of complexity: {} {:.1}%, range {:.1}%-{:.1}%{most}",
        typical.name(),
        percent(typical.of(share)),
        percent(share.min),
        percent(share.max)
    ))
}

/// What the requirements leave open: the credits by class, then the elective shares.
fn document_summary(
    document: &nu_analytics::core::degree::document_metrics::DocumentMetrics,
) -> Vec<String> {
    let Some(elective) = document.elective_share else {
        return vec!["No credits are laid out".to_string()];
    };
    let mut lines = vec![
        format!(
            "Credits: {} fixed, {} either/or, {} from pools, {} open",
            document.fixed_credits,
            document.either_or_credits,
            document.pool_credits,
            document.open_credits
        ),
        format!(
            "Elective: {:.1}% of {} credits, {}",
            elective * 100.0,
            document.degree_credits(),
            document.major_elective_share.map_or_else(
                || "and no credits tagged major or supporting".to_string(),
                |share| format!(
                    "{:.1}% of the major's {}",
                    share * 100.0,
                    document.major_credits
                )
            )
        ),
    ];
    lines.push(
        match (document.free_elective_credits, document.free_elective_share) {
            (Some(credits), Some(share)) => {
                format!("Free electives: {credits} credits, {:.1}%", share * 100.0)
            }
            _ => "Free electives: unknown, the document does not say".to_string(),
        },
    );
    if !document.undecided_elective_blocks.is_empty() {
        lines.push(format!(
            "  As stated, since fills_to_total is not set: {}",
            one_line(&document.undecided_elective_blocks.join(", "))
        ));
    }
    if let Some(parts) = &document.credit_composition {
        lines.push(composition_line(parts));
    }
    lines.extend(choice_line(document));
    lines.extend(usable_choice_lines(document));
    if !document.short_pools.is_empty() {
        lines.push(format!(
            "  Counted as one way, since they list fewer options than they ask for: {}",
            one_line(&document.short_pools.join(", "))
        ));
    }
    lines
}

/// The most needs to name one by one in the terminal. The report has them all.
const MOST_NEEDS_SHOWN: usize = 5;

/// How many of the ways to fill the major need no extra course, or as few as any, and what
/// those are for. Nothing when there is nothing to choose and nothing to add.
fn usable_choice_lines(
    document: &nu_analytics::core::degree::document_metrics::DocumentMetrics,
) -> Vec<String> {
    let to_add = document.courses_to_add.unwrap_or(0);
    let Some(nominal) = document.nominal_choice_bits else {
        return Vec::new();
    };
    if nominal <= 0.0 && to_add == 0 {
        return Vec::new();
    }
    let courses = if to_add == 1 { "course" } else { "courses" };
    let extra = if to_add == 0 {
        "Without an extra course".to_string()
    } else {
        format!("Every way needs at least {to_add} extra {courses}. With no more than that")
    };
    let found = document
        .effective_choice_bits
        .zip(document.usable_choice_share);
    let found = found.map_or_else(
        || "too much to work out".to_string(),
        |(bits, share)| {
            let margin = document
                .effective_choice_error_bits
                .map_or_else(String::new, |margin| format!(" (estimated, ±{margin:.2})"));
            let share = match share * 100.0 {
                small if small < 0.05 => "less than 0.1%".to_string(),
                share => format!("{share:.1}%"),
            };
            format!("{}, {bits:.1} bits{margin}, {share} of them", ways_of(bits))
        },
    );
    let mut lines = vec![if nominal > 0.0 {
        format!("  {extra}: {found}")
    } else {
        format!("  Every student needs {to_add} extra {courses}")
    }];
    let set_aside = document.needs_set_aside.iter();
    let set_aside = set_aside.map(|aside| format!("    {}", aside.in_words()));
    lines.extend(set_aside.take(MOST_NEEDS_SHOWN));
    if let Some(more) = document.needs_set_aside.len().checked_sub(MOST_NEEDS_SHOWN) {
        if more > 0 {
            lines.push(format!("    and {more} more in the report"));
        }
    }
    if !document.incomplete_requirements.is_empty() {
        lines.push(format!(
            "    Cannot be filled without one: {}",
            document.incomplete_requirements.join(", ")
        ));
    } else if to_add > 0 && document.needs_set_aside.is_empty() {
        lines.push("    Requirements need courses that cannot be taken together".to_string());
    }
    lines.iter().map(|line| one_line(line)).collect()
}

/// A number of ways, given as its base-2 logarithm.
fn ways_of(bits: f64) -> String {
    let ways = nu_analytics::core::degree::document_metrics::ways_in_words(bits);
    let unit = if ways == "1" { "way" } else { "ways" };
    format!("{ways} {unit}")
}

/// How many ways there are to fill the major. Nothing when no requirement is tagged for it.
fn choice_line(
    document: &nu_analytics::core::degree::document_metrics::DocumentMetrics,
) -> Option<String> {
    let bits = document.nominal_choice_bits?;
    let open = match document.major_open_credits {
        credits if credits > 0.0 => format!(", not counting {credits} open credits"),
        _ => String::new(),
    };
    Some(if bits > 0.0 {
        format!(
            "Choice in the major: {}, {bits:.1} bits{open}",
            ways_of(bits)
        )
    } else {
        format!("Choice in the major: none{open}")
    })
}

/// The whole degree in its parts, with what the document leaves out only when there is some.
fn composition_line(
    parts: &nu_analytics::core::degree::document_metrics::CreditComposition,
) -> String {
    let mut named = vec![
        (parts.major_required, "major required"),
        (parts.major_elective, "major elective"),
        (parts.other_elective, "other elective"),
        (parts.other_required, "other required"),
    ];
    // Less would print as 0.0%.
    if parts.not_modeled >= 0.0005 {
        named.push((parts.not_modeled, "not modeled"));
    }
    let named: Vec<String> = named
        .into_iter()
        .map(|(share, name)| format!("{:.1}% {name}", share * 100.0))
        .collect();
    format!("Composition: {}", named.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the Software Engineering concentration could look like, with half a credit missing.
    fn document_metrics() -> nu_analytics::core::degree::document_metrics::DocumentMetrics {
        use nu_analytics::core::degree::document_metrics::{
            ChoiceMethod, CreditComposition, DocumentMetrics,
        };
        DocumentMetrics {
            elective_share: Some(73.0 / 120.0),
            major_elective_share: Some(33.0 / 77.0),
            major_elective_credits: 33.0,
            major_credits: 77.0,
            credit_composition: Some(CreditComposition {
                major_required: 44.0 / 120.0,
                major_elective: 33.0 / 120.0,
                other_elective: 40.0 / 120.0,
                other_required: 2.5 / 120.0,
                not_modeled: 0.5 / 120.0,
            }),
            free_elective_share: Some(22.0 / 120.0),
            free_elective_credits: Some(22.0),
            undecided_elective_blocks: Vec::new(),
            fixed_credits: 23.0,
            either_or_credits: 23.5,
            pool_credits: 31.0,
            open_credits: 42.0,
            laid_out_credits: 119.5,
            stated_credits: Some(120),
            elective_min_options: 5,
            nominal_choice_ways: Some(263_424.0),
            nominal_choice_bits: Some(263_424_f64.log2()),
            major_open_credits: 0.0,
            short_pools: Vec::new(),
            effective_choice_ways: Some(32_760.0),
            effective_choice_bits: Some(32_760_f64.log2()),
            effective_choice_method: Some(ChoiceMethod::Exact),
            effective_choice_error_bits: None,
            usable_choice_share: Some(32_760.0 / 263_424.0),
            courses_to_add: Some(0),
            needs_set_aside: Vec::new(),
            incomplete_requirements: Vec::new(),
            effective_choice_cut: false,
            prerequisite_share: Some(50.0 / 89.0),
            courses_with_prerequisites: 50,
            courses_defined: 89,
            by_requirement: None,
        }
    }

    #[test]
    fn test_blocking_line_names_the_course_that_most_often_holds_up_the_most() {
        use nu_analytics::core::statistics::aggregator::HighestBlockingCourse;
        let stats = |value: f64| MetricStats {
            min: value - 0.1,
            max: value + 0.1,
            mean: value,
            std_dev: 0.1,
            median: value,
            q1: value,
            q3: value,
        };
        let mut parts = ComplexityStats {
            total_delay: stats(60.0),
            total_blocking: stats(40.0),
            blocking_share: Some(stats(0.4)),
            highest_blocking_course: Some(HighestBlockingCourse {
                course: "CS\n163".to_string(),
                plans: 351,
                blocking: 15.94,
            }),
        };
        let share = "  Blocking share of complexity: median 40.0%, range 30.0%-50.0%";
        assert_eq!(
            blocking_line(&parts, 1000, Typical::Median),
            Some(format!(
                "{share}; CS\u{fffd}163 holds up the most in 351 of 1000 plans, 15.9 courses"
            ))
        );
        assert_eq!(
            blocking_line(&parts, 351, Typical::Median),
            Some(format!(
                "{share}; CS\u{fffd}163 holds up the most in every plan, 15.9 courses"
            ))
        );
        parts.highest_blocking_course = None;
        assert_eq!(
            blocking_line(&parts, 351, Typical::Median),
            Some(share.to_string())
        );
        parts.blocking_share = None;
        assert_eq!(blocking_line(&parts, 0, Typical::Median), None);
    }

    #[test]
    fn test_statistics_line_says_how_much_a_metric_varies() {
        let stats = MetricStats {
            min: 100.0,
            max: 120.0,
            mean: 110.0,
            std_dev: 8.165,
            median: 110.0,
            q1: 105.0,
            q3: 115.0,
        };
        assert_eq!(
            statistics_line("Complexity", &stats, 3, Typical::Median),
            "  Complexity: median 110.0, range 100.0-120.0, coefficient of variation 7.4%"
        );
        // One plan cannot vary.
        assert_eq!(
            statistics_line("Complexity", &stats, 1, Typical::Median),
            "  Complexity: median 110.0, range 100.0-120.0"
        );
        let stats = MetricStats {
            mean: 108.0,
            ..stats
        };
        assert_eq!(
            statistics_line("Complexity", &stats, 1, Typical::Mean),
            "  Complexity: mean 108.0, range 100.0-120.0"
        );
    }

    #[test]
    fn test_document_summary_gives_the_classes_and_the_shares() {
        use nu_analytics::core::degree::document_metrics::DocumentMetrics;
        let document = document_metrics();
        assert_eq!(
            document_summary(&document),
            [
                "Credits: 23 fixed, 23.5 either/or, 31 from pools, 42 open",
                "Elective: 60.8% of 120 credits, 42.9% of the major's 77",
                "Free electives: 22 credits, 18.3%",
                "Composition: 36.7% major required, 27.5% major elective, 33.3% other elective, \
                 2.1% other required, 0.4% not modeled",
                "Choice in the major: about 263,000 ways, 18.0 bits",
                "  Without an extra course: about 33,000 ways, 15.0 bits, 12.4% of them",
            ]
        );
        let with = |change: fn(&mut DocumentMetrics)| {
            let mut changed = document.clone();
            change(&mut changed);
            document_summary(&changed)
        };
        let undecided = with(|d| d.undecided_elective_blocks = vec!["free".into(), "open".into()]);
        assert_eq!(
            undecided[3],
            "  As stated, since fills_to_total is not set: free, open"
        );
        let hostile = with(|d| {
            d.undecided_elective_blocks = vec!["a\u{1b}[31m\u{7}\rb\nPlans analyzed: 9".into()];
        });
        assert!(!hostile[3].chars().any(char::is_control), "{hostile:?}");
        let unknown = with(|d| (d.free_elective_share, d.free_elective_credits) = (None, None));
        assert!(
            unknown[2].starts_with("Free electives: unknown"),
            "{unknown:?}"
        );
        let whole = with(|d| {
            if let Some(parts) = &mut d.credit_composition {
                parts.not_modeled = 0.0004;
            }
        });
        assert!(whole[3].ends_with("2.1% other required"), "{whole:?}");
        assert_eq!(
            with(|d| (d.major_elective_share, d.major_credits) = (None, 0.0))[1],
            "Elective: 60.8% of 120 credits, and no credits tagged major or supporting"
        );
        assert_eq!(
            with(|d| d.elective_share = None),
            ["No credits are laid out"]
        );
    }

    #[test]
    fn test_document_summary_says_what_every_way_to_fill_the_major_needs_more() {
        use nu_analytics::core::degree::document_metrics::{DocumentMetrics, SetAside};
        let with = |change: fn(&mut DocumentMetrics)| {
            let mut changed = document_metrics();
            change(&mut changed);
            let lines = document_summary(&changed).into_iter();
            lines.skip(5).collect::<Vec<_>>()
        };
        let needs = |of: &str, needs: &[&str], outside_degree| SetAside {
            of: of.into(),
            needs: needs.iter().map(ToString::to_string).collect(),
            outside_degree,
            outside: Vec::new(),
        };
        let set_aside = |d: &mut DocumentMetrics, number: usize| {
            let some = [
                needs("R1", &["X1", "X2 | X3"], true),
                needs("a\nb", &["A1"], false),
            ];
            d.needs_set_aside = some.into_iter().cycle().take(number).collect();
        };
        let two: fn(&mut DocumentMetrics) = |d| d.courses_to_add = Some(2);
        assert_eq!(
            with(two),
            [
                "  Every way needs at least 2 extra courses. With no more than that: about 33,000 ways, 15.0 bits, 12.4% of them",
                "    Requirements need courses that cannot be taken together",
            ]
        );

        let mut changed = document_metrics();
        changed.courses_to_add = Some(1);
        set_aside(&mut changed, 2);
        assert_eq!(
            document_summary(&changed)[5..],
            [
                "  Every way needs at least 1 extra course. With no more than that: about 33,000 ways, 15.0 bits, 12.4% of them",
                "    R1 needs X1 & (X2 | X3), which no requirement offers",
                "    a\u{fffd}b needs A1, which not every one of these ways has",
            ]
        );
        set_aside(&mut changed, 5);
        assert_eq!(document_summary(&changed).len(), 5 + 1 + 5);
        set_aside(&mut changed, 8);
        let many = document_summary(&changed);
        assert_eq!(many[5 + 1 + 5..], ["    and 3 more in the report"]);

        // What a course the degree offers needs from outside is said too.
        changed.needs_set_aside = vec![needs("R1", &["G1 | G2"], false)];
        for (outside, said) in [
            (vec!["X1"], "X1, and no requirement offers that"),
            (
                vec!["X1", "X2"],
                "one or more of X1, X2, and no requirement offers those",
            ),
        ] {
            changed.needs_set_aside[0].outside = outside.into_iter().map(Into::into).collect();
            let line = document_summary(&changed).split_off(6);
            assert_eq!(
                line,
                [format!("    R1 needs G1 | G2, which in turn needs {said}")]
            );
        }

        // One that is long is cut, and a small share is not 0.
        changed.needs_set_aside = vec![needs("R1", &["é".repeat(300).as_str()], true)];
        let long = document_summary(&changed).split_off(6);
        assert_eq!(long[0].matches('é').count(), 200);
        assert!(long[0].ends_with("é…, which no requirement offers"));
        let small = with(|d| d.usable_choice_share = Some(0.0004));
        assert!(small[0].ends_with(" bits, less than 0.1% of them"));

        // Nothing to choose, and still a course to add.
        let fixed = with(|d| {
            (d.nominal_choice_bits, d.courses_to_add) = (Some(0.0), Some(1));
        });
        assert_eq!(
            fixed,
            [
                "  Every student needs 1 extra course",
                "    Requirements need courses that cannot be taken together",
            ]
        );
        assert_eq!(with(|d| d.nominal_choice_bits = Some(0.0)).len(), 0);
        assert_eq!(with(|d| d.nominal_choice_bits = None).len(), 0);

        changed.needs_set_aside.clear();
        changed.incomplete_requirements = vec!["calculus".into(), "a\u{1b}b".into()];
        assert_eq!(
            document_summary(&changed)[6..],
            ["    Cannot be filled without one: calculus, a\u{fffd}b"]
        );
    }

    #[test]
    fn test_document_summary_says_how_many_ways_there_are_to_fill_the_major() {
        use nu_analytics::core::degree::document_metrics::DocumentMetrics;
        let document = document_metrics();
        let with = |change: fn(&mut DocumentMetrics)| {
            let mut changed = document.clone();
            change(&mut changed);
            document_summary(&changed).split_off(4)
        };
        let estimated = with(|d| d.effective_choice_error_bits = Some(0.284));
        assert_eq!(
            estimated[1],
            "  Without an extra course: about 33,000 ways, 15.0 bits (estimated, ±0.28), 12.4% of them"
        );
        let unknown = with(|d| (d.effective_choice_bits, d.usable_choice_share) = (None, None));
        assert_eq!(
            unknown[1],
            "  Without an extra course: too much to work out"
        );
        let choice = |bits: Option<f64>, open: f64| {
            let mut changed = document.clone();
            (changed.nominal_choice_bits, changed.major_open_credits) = (bits, open);
            document_summary(&changed).get(4).cloned()
        };
        assert_eq!(
            choice(Some(1.0), 8.0).as_deref(),
            Some("Choice in the major: 2 ways, 1.0 bits, not counting 8 open credits")
        );
        assert_eq!(
            choice(Some(0.0), 0.0).as_deref(),
            Some("Choice in the major: none")
        );
        assert_eq!(choice(None, 0.0), None);
        let short = with(|d| d.short_pools = vec!["seminar".into(), "a\u{1b}[31m".into()]);
        assert_eq!(
            short[2],
            "  Counted as one way, since they list fewer options than they ask for: seminar, \
             a\u{fffd}[31m"
        );
    }
}
