//! What the complexity of each selected plan is made of.

use super::RunOrigin;
use crate::core::degree::plan_selector::ScoredPlan;
use crate::core::metrics::ComplexityParts;
use crate::core::report::charts::{
    amount, percent, Axis, Body, Chart, Color, Fill, LegendEntry, Segment, SegmentedBars,
    SegmentedRow, Table,
};
use crate::core::statistics::aggregator::AggregatedDegreeStats;

/// What the chart is of, where there is no result to state.
const TITLE: &str = "Delay and blocking in each selected plan";

/// The first version whose fresh runs say what a plan's complexity is made of.
const SINCE: &str = "0.9";

/// The selected `plans` with the names their tabs have, each as delay and blocking.
#[must_use]
pub fn chart(
    plans: &[(&str, &ScoredPlan)],
    stats: &AggregatedDegreeStats,
    origin: RunOrigin<'_>,
) -> Chart {
    let mean = stats.parts.as_ref();
    let mean = mean.and_then(|parts| parts.blocking_share.as_ref());
    let mean = mean.map(|share| {
        format!(
            "Over all the plans that were analyzed, blocking is {} of complexity on average.{}",
            percent(share.mean),
            highest(stats)
        )
    });
    let known: Vec<(&str, &ComplexityParts)> = plans
        .iter()
        .filter_map(|(name, plan)| Some((*name, plan.score.parts.as_ref()?)))
        .collect();
    if known.is_empty() {
        let why = match origin {
            RunOrigin::Fresh => "Not available: no plan was selected.".to_string(),
            RunOrigin::Stored { version } => {
                let made = version.map_or_else(
                    || "Which version made this one is not recorded.".to_string(),
                    |version| format!("Version {version} made this one."),
                );
                format!(
                    "Not available: a stored run does not keep the delay and the blocking of each \
                     plan. {made} The report of nuanalytics degree analyze, version {SINCE} or \
                     later, has them."
                )
            }
        };
        let why = [Some(why), mean].into_iter().flatten().collect::<Vec<_>>();
        return Chart::new(TITLE, Body::Sentence(why.join(" ")));
    }
    let most = known.iter().map(|(_, parts)| count(total(parts)));
    let bars = SegmentedBars {
        rows: known.iter().map(|(name, parts)| row(name, parts)).collect(),
        axis: Axis::from_zero(most.fold(0.0, f64::max), amount),
        reference: None,
    };
    let mut chart = Chart::new(title(&known), bars.draw());
    chart.notes = vec![
        "A bar is the complexity of a plan. Delay is from courses on long sequences, and blocking \
         from courses that hold up later ones. The share after it is the part that is blocking. \
         The shortest and the longest plan are those with the fewest and the most terms, not the \
         least and the most complexity."
            .to_string(),
    ];
    chart.notes.extend(mean);
    chart.legend = KINDS
        .iter()
        .map(|(name, color)| LegendEntry::new(Fill::Solid(*color), *name))
        .collect();
    chart.numbers = Table::new(&[
        "Plan",
        "Total delay",
        "Total blocking",
        "Complexity",
        "Blocking share",
        "Holds up the most courses",
    ]);
    chart.numbers.rows = known
        .iter()
        .map(|(name, parts)| {
            let highest = parts.highest_blocking.as_ref();
            vec![
                (*name).to_string(),
                amount(count(parts.total_delay)),
                amount(count(parts.total_blocking)),
                amount(count(total(parts))),
                share(parts),
                highest.map_or_else(
                    || "none".to_string(),
                    |course| format!("{} ({})", course.course, course.blocking),
                ),
            ]
        })
        .collect();
    chart
}

/// Which course most often holds up the most others, as a sentence.
fn highest(stats: &AggregatedDegreeStats) -> String {
    let parts = stats.parts.as_ref();
    let course = parts.and_then(|parts| parts.highest_blocking_course.as_ref());
    course.map_or_else(String::new, |of| {
        format!(
            " {} is most often the course that holds up the most others: in {} of the {} plans, {} \
             on average.",
            of.course,
            amount(count(of.plans)),
            amount(count(stats.plan_count)),
            amount((of.blocking * 10.0).round() / 10.0)
        )
    })
}

const KINDS: [(&str, Color); 2] = [("Delay", Color::Delay), ("Blocking", Color::Blocking)];

const fn total(parts: &ComplexityParts) -> usize {
    parts.total_delay + parts.total_blocking
}

/// A sum over the courses of one plan, as a number to draw.
#[allow(clippy::cast_precision_loss)] // Far below where an f64 stops being exact.
const fn count(sum: usize) -> f64 {
    sum as f64
}

fn share(parts: &ComplexityParts) -> String {
    parts
        .blocking_share()
        .map_or_else(|| "no courses".to_string(), percent)
}

/// The blocking share of the shortest and the longest plan, or of the first there is.
fn title(plans: &[(&str, &ComplexityParts)]) -> String {
    let known = plans.iter().filter(|(_, parts)| total(parts) > 0);
    let known: Vec<_> = known.collect();
    let of = |name: &str| known.iter().find(|(own, _)| *own == name);
    match (of("Shortest Path"), of("Longest Path"), known.as_slice()) {
        (Some((_, short)), Some((_, long)), _) if share(short) == share(long) => format!(
            "Blocking is {} of complexity in the plan with the fewest terms and in the one with the \
             most",
            share(short)
        ),
        (Some((_, short)), Some((_, long)), _) => format!(
            "Blocking is {} of complexity in the plan with the fewest terms and {} in the one with \
             the most",
            share(short),
            share(long)
        ),
        (_, _, [(name, parts), ..]) => {
            format!("Blocking is {} of complexity in {name}", share(parts))
        }
        _ => TITLE.to_string(),
    }
}

fn row(name: &str, parts: &ComplexityParts) -> SegmentedRow {
    let values = [parts.total_delay, parts.total_blocking];
    let segments = KINDS
        .iter()
        .zip(values)
        .map(|((kind, color), value)| Segment {
            value: count(value),
            fill: Fill::Solid(*color),
            label: amount(count(value)),
            says: format!("{kind}: {}", amount(count(value))),
        });
    SegmentedRow {
        name: name.to_string(),
        parts: Ok(segments.collect()),
        end: share(parts),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::degree::plan_selector::PlanScore;
    use crate::core::degree::plan_variant::PlanVariant;
    use crate::core::metrics::BlockingCourse;
    use crate::core::report::term_scheduler::TermPlan;
    use crate::core::statistics::aggregator::{ComplexityStats, MetricStats};
    use std::collections::HashMap;

    fn plan(parts: Option<(usize, usize)>) -> ScoredPlan {
        ScoredPlan {
            variant: PlanVariant::from_parts(Vec::new(), HashMap::new(), 0.0),
            score: PlanScore {
                parts: parts.map(|(total_delay, total_blocking)| ComplexityParts {
                    total_delay,
                    total_blocking,
                    highest_blocking: (total_blocking > 0).then(|| BlockingCourse {
                        course: "CS163".to_string(),
                        blocking: 13,
                    }),
                }),
                ..PlanScore::default()
            },
            schedule: TermPlan {
                terms: Vec::new(),
                is_quarter_system: false,
                target_credits: 0.0,
                unscheduled: Vec::new(),
            },
            course_metrics: HashMap::new(),
        }
    }

    fn stats(blocking_share: Option<f64>) -> AggregatedDegreeStats {
        let of = |mean: f64| MetricStats {
            min: 0.0,
            max: 1.0,
            mean,
            std_dev: 0.0,
            median: 0.9,
            q1: 0.0,
            q3: 1.0,
        };
        AggregatedDegreeStats {
            plan_count: 9,
            total_complexity: of(1.0),
            longest_delay: of(1.0),
            total_credits: of(1.0),
            avg_chain_length: of(1.0),
            parts: blocking_share.map(|mean| ComplexityStats {
                total_delay: of(1.0),
                total_blocking: of(1.0),
                blocking_share: Some(of(mean)),
                highest_blocking_course: None,
            }),
        }
    }

    #[test]
    fn a_plan_is_a_bar_of_delay_and_blocking() {
        let plans = [
            plan(Some((88, 39))),
            plan(Some((152, 100))),
            plan(Some((9, 0))),
        ];
        let named = [
            ("Shortest Path", &plans[0]),
            ("Longest Path", &plans[1]),
            ("Sample 1", &plans[2]),
        ];
        let chart = chart(&named, &stats(Some(0.374)), RunOrigin::Fresh);
        assert_eq!(
            chart.title,
            "Blocking is 30.7% of complexity in the plan with the fewest terms and 39.7% in the one \
             with the most"
        );
        let rows: Vec<String> = chart
            .numbers
            .rows
            .iter()
            .map(|row| row.join(" | "))
            .collect();
        assert_eq!(
            rows,
            [
                "Shortest Path | 88 | 39 | 127 | 30.7% | CS163 (13)",
                "Longest Path | 152 | 100 | 252 | 39.7% | CS163 (13)",
                "Sample 1 | 9 | 0 | 9 | 0.0% | none"
            ]
        );
        let page = chart.render();
        // 480 wide for 300: 1.6 for each.
        assert!(page.contains("<title>Delay: 88</title><rect x=\"230\" y=\"27\" width=\"138.8\""));
        assert!(page.contains("<title>Blocking: 39</title><rect x=\"370.8\""));
        assert!(page.contains("blocking is 37.4% of complexity on average"));
        assert!(!page.contains("Blocking: 0"), "nothing is drawn for 0");
    }

    #[test]
    fn the_title_has_what_plans_there_are() {
        let (short, long) = (plan(Some((3, 1))), plan(Some((6, 2))));
        let title =
            |plans: &[(&str, &ScoredPlan)]| chart(plans, &stats(None), RunOrigin::Fresh).title;
        assert_eq!(
            title(&[("Shortest Path", &short), ("Longest Path", &long)]),
            "Blocking is 25.0% of complexity in the plan with the fewest terms and in the one with the \
             most"
        );
        // A plan without courses has no share to state.
        let empty = plan(Some((0, 0)));
        assert_eq!(
            title(&[("Shortest Path", &empty), ("Longest Path", &long)]),
            "Blocking is 25.0% of complexity in Longest Path"
        );
        assert_eq!(title(&[("Shortest Path", &empty)]), super::TITLE);
        assert_eq!(
            title(&[("Sample 1", &short)]),
            "Blocking is 25.0% of complexity in Sample 1"
        );
    }

    #[test]
    fn a_stored_run_says_why_it_has_none_and_which_version_made_it() {
        let stored = plan(None);
        let said = |version, stats: &AggregatedDegreeStats| {
            let origin = RunOrigin::Stored { version };
            match chart(&[("Shortest Path", &stored)], stats, origin).body {
                Body::Sentence(said) => said,
                other => panic!("{other:?}"),
            }
        };
        let old = said(Some("0.8.0"), &stats(None));
        assert!(old.contains(
            "Version 0.8.0 made this one. The report of nuanalytics degree analyze, version 0.9 or"
        ));
        assert!(!old.contains("on average"));
        let new = said(None, &stats(Some(0.374)));
        assert!(new.contains("Which version made this one is not recorded."));
        assert!(new.ends_with("blocking is 37.4% of complexity on average."));
        let none = chart(&[], &stats(None), RunOrigin::Fresh);
        assert_eq!(
            none.body,
            Body::Sentence("Not available: no plan was selected.".to_string())
        );
    }
}
