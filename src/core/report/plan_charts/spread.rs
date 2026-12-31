//! Which figure of a degree changes most with a student's choices.

use super::RunOrigin;
use crate::core::report::charts::{
    amount, percent, Body, Chart, Spread, SpreadRow, Spreads, Table,
};
use crate::core::statistics::aggregator::{AggregatedDegreeStats, MetricStats, Typical};

/// A difference from the mean, a part of it, as text.
fn difference(share: f64) -> String {
    let rounded = (share * 1000.0).round() / 10.0;
    match rounded {
        0.0 => "mean".to_string(),
        more if more > 0.0 => format!("+{}%", amount(more)),
        less => format!("{}%", amount(less)),
    }
}

/// Complexity, longest delay and credits on one axis: how far the plans are from the mean of
/// each.
#[must_use]
pub fn chart(stats: &AggregatedDegreeStats, origin: RunOrigin<'_>) -> Chart {
    let plans = stats.plan_count;
    // Of credits, a run stored before 0.9 has only the range, the mean and the deviation.
    let credits = &stats.total_credits;
    let has_quartiles = matches!(origin, RunOrigin::Fresh)
        || Typical::Median.known_for([credits, &stats.avg_chain_length]) == Typical::Median;
    let metrics = [
        ("Complexity", &stats.total_complexity, true),
        ("Longest delay", &stats.longest_delay, true),
        ("Credits", credits, has_quartiles),
    ];
    if plans < 2 {
        let title = "How much a student's choices change";
        let none = if plans == 1 {
            "Not available: only one plan was analyzed."
        } else {
            "Not available: no plan was analyzed."
        };
        return Chart::new(title, Body::Sentence(none.to_string()));
    }
    let title = title(metrics.map(|(name, metric, _)| (name, metric)), plans);
    let rows = metrics
        .iter()
        .map(|(name, metric, has_quartiles)| row(name, metric, *has_quartiles, plans));
    let drawing = Spreads {
        rows: rows.collect(),
        write: difference,
    };
    let mut chart = Chart::new(title, drawing.draw());
    #[allow(clippy::cast_precision_loss)] // No run has so many plans.
    let plans = amount(plans as f64);
    let credits_known = if has_quartiles {
        ""
    } else {
        "For credits the thick line is the mean, as only that and the range are known. "
    };
    chart.notes = vec![format!(
        "Each row shows the {plans} plans that were analyzed, a sample where the degree has more, \
         by their difference from the mean. Plans do not vary every choice there is. The box is the middle \
         half of them, the thick line the median, and the thin line runs from the least to the \
         most. {credits_known}CV is the standard deviation as a part of the mean."
    )];
    chart.numbers = Table::new(&[
        "",
        "Min",
        "Q1",
        "Median",
        "Q3",
        "Max",
        "Mean",
        "Std. dev.",
        "CV",
    ]);
    chart.numbers.rows = metrics
        .iter()
        .map(|(name, metric, has_quartiles)| {
            let known = |value: f64| {
                if *has_quartiles {
                    amount(value)
                } else {
                    "not known".to_string()
                }
            };
            vec![
                (*name).to_string(),
                amount(metric.min),
                known(metric.q1),
                known(metric.median),
                known(metric.q3),
                amount(metric.max),
                amount(metric.mean),
                amount(metric.std_dev),
                metric
                    .cv(stats.plan_count)
                    .map_or_else(|| "not available".to_string(), percent),
            ]
        })
        .collect();
    chart
}

/// The metrics that vary most, or that none does.
fn title(metrics: [(&str, &MetricStats); 3], plans: usize) -> String {
    let varied = metrics.iter().filter(|(_, metric)| metric.max > metric.min);
    let varied = varied.filter_map(|(name, metric)| Some((name.to_lowercase(), metric.cv(plans)?)));
    let varied: Vec<(String, f64)> = varied.collect();
    let most = varied.iter().map(|(_, cv)| *cv).fold(0.0, f64::max);
    // Those that read the same are the same to who reads them.
    let same = varied
        .iter()
        .filter(|(_, cv)| percent(*cv) == percent(most));
    let same: Vec<&str> = same.map(|(name, _)| name.as_str()).collect();
    if same.is_empty() {
        return "Every plan has the same complexity, longest delay and credits".to_string();
    }
    format!(
        "A student's choices change {} most (coefficient of variation {})",
        same.join(" and "),
        percent(most)
    )
}

fn row(name: &str, metric: &MetricStats, has_quartiles: bool, plans: usize) -> SpreadRow {
    let Some(cv) = metric.cv(plans) else {
        return SpreadRow {
            name: name.to_string(),
            value: Err("its mean is 0".to_string()),
            end: String::new(),
            says: String::new(),
        };
    };
    let part = |value: f64| (value - metric.mean) / metric.mean;
    let middle = if has_quartiles {
        format!(
            "half of the plans from {} to {}, median {}, ",
            amount(metric.q1),
            amount(metric.q3),
            amount(metric.median)
        )
    } else {
        String::new()
    };
    SpreadRow {
        name: name.to_string(),
        value: Ok(Spread {
            range: (part(metric.min), part(metric.max)),
            quartiles: has_quartiles
                .then(|| (part(metric.q1), part(metric.median), part(metric.q3))),
        }),
        end: format!("CV {}", percent(cv)),
        says: format!(
            "{} to {}, {middle}mean {}",
            amount(metric.min),
            amount(metric.max),
            amount(metric.mean)
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metric(
        range: (f64, f64),
        quartiles: (f64, f64, f64),
        mean: f64,
        std_dev: f64,
    ) -> MetricStats {
        MetricStats {
            min: range.0,
            max: range.1,
            mean,
            std_dev,
            median: quartiles.1,
            q1: quartiles.0,
            q3: quartiles.2,
        }
    }

    fn stats(plan_count: usize, credits: MetricStats) -> AggregatedDegreeStats {
        AggregatedDegreeStats {
            plan_count,
            total_complexity: metric((60.0, 130.0), (80.0, 110.0, 120.0), 100.0, 25.0),
            longest_delay: metric((4.0, 6.0), (5.0, 5.0, 5.0), 5.0, 0.5),
            total_credits: credits,
            avg_chain_length: metric((1.0, 1.0), (1.0, 1.0, 1.0), 1.0, 0.0),
            parts: None,
        }
    }

    fn fixed(value: f64) -> MetricStats {
        metric((value, value), (value, value, value), value, 0.0)
    }

    #[test]
    fn each_metric_is_drawn_by_its_difference_from_its_own_mean() {
        let chart = chart(&stats(1_200, fixed(120.0)), RunOrigin::Fresh);
        assert_eq!(
            chart.title,
            "A student's choices change complexity most (coefficient of variation 25.0%)"
        );
        let page = chart.render();
        // The plot runs from 230 to 710, for -40% to +40%, so 1% is 6 wide and the mean at 470.
        for tick in ["-40%", "-20%", ">mean<", "+20%", "+40%"] {
            assert!(page.contains(tick), "{tick}");
        }
        assert!(
            page.contains("x1=\"230\"") && page.contains("x2=\"650\""),
            "60 to 130"
        );
        assert!(
            page.contains("<rect x=\"350\" y=\"31\" width=\"240\""),
            "80 to 120"
        );
        assert!(page.contains("x1=\"530\""), "the median, 110");
        assert!(page.contains("60 to 130, half of the plans from 80 to 120, median 110, mean 100"));
        assert!(page.contains("the 1,200 plans"));
        assert!(
            page.contains(">CV 25.0%<")
                && page.contains(">CV 10.0%<")
                && page.contains(">CV 0.0%<")
        );
        assert_eq!(
            chart.numbers.rows[0].join(" "),
            "Complexity 60 80 110 120 130 100 25 25.0%"
        );
    }

    #[test]
    fn credits_of_an_older_run_have_no_quartiles_and_say_so() {
        // What 0.8 stored as their quartiles is the mean less and plus the deviation.
        let credits = metric((118.0, 126.0), (119.0, 120.0, 121.0), 120.0, 1.0);
        let stats = stats(50, credits);
        let fresh = chart(&stats, RunOrigin::Fresh);
        assert_eq!(
            fresh.numbers.rows[2].join(" "),
            "Credits 118 119 120 121 126 120 1 0.8%"
        );
        assert!(!fresh.notes[0].contains("For credits"));
        let chart = chart(&stats, RunOrigin::Stored { version: None });
        assert!(chart.notes[0].contains("For credits the thick line is the mean"));
        assert_eq!(
            chart.numbers.rows[2].join(" "),
            "Credits 118 not known not known not known 126 120 1 0.8%"
        );
        let page = chart.render();
        assert!(page.contains("<title>118 to 126, mean 120</title>"));
        assert!(!page.contains("119") && !page.contains("121"));
    }

    #[test]
    fn a_metric_that_does_not_vary_is_a_line_at_the_mean() {
        let mut same = stats(3, fixed(120.0));
        same.total_complexity = fixed(90.0);
        same.longest_delay = fixed(5.0);
        let chart = chart(&same, RunOrigin::Fresh);
        assert_eq!(
            chart.title,
            "Every plan has the same complexity, longest delay and credits"
        );
        let page = chart.render();
        // Three thick lines, no box and no thin line.
        assert_eq!(page.matches("stroke-width=\"2.5\"").count(), 3);
        assert!(!page.contains("rx=\"3\"") && !page.contains("stroke-width=\"1.5\""));
        assert!(!page.contains("NaN") && !page.contains("inf"));
    }

    #[test]
    fn a_small_difference_is_one_and_a_tie_names_both() {
        let mut close = stats(1_000, fixed(120.0));
        close.longest_delay = fixed(5.0);
        close.total_complexity = metric((140.0, 141.0), (140.0, 140.0, 140.0), 140.002, 0.04);
        assert_eq!(
            chart(&close, RunOrigin::Fresh).title,
            "A student's choices change complexity most (coefficient of variation under 0.1%)"
        );
        close.total_complexity = metric((80.0, 120.0), (90.0, 100.0, 110.0), 100.0, 10.0);
        close.longest_delay = metric((4.0, 6.0), (5.0, 5.0, 5.0), 5.0, 0.5001);
        assert_eq!(
            chart(&close, RunOrigin::Fresh).title,
            "A student's choices change complexity and longest delay most (coefficient of \
             variation 10.0%)"
        );
        // Nothing is more than 100% below its mean, so there the axis ends.
        close.total_complexity = metric((0.0, 390.0), (90.0, 100.0, 110.0), 100.0, 10.0);
        let page = chart(&close, RunOrigin::Fresh).render();
        assert!(page.contains(">-100%<") && page.contains(">+300%<") && !page.contains(">-200%<"));
    }

    #[test]
    fn what_cannot_be_compared_says_why() {
        let page = chart(&stats(40, fixed(0.0)), RunOrigin::Fresh).render();
        assert!(page.contains("not available: its mean is 0"));
        for (plans, why) in [
            (1, "only one plan was analyzed"),
            (0, "no plan was analyzed"),
        ] {
            let chart = chart(&stats(plans, fixed(120.0)), RunOrigin::Fresh);
            assert!(matches!(&chart.body, Body::Sentence(said) if said.contains(why)));
        }
    }
}
