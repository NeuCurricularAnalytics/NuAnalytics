//! Metrics aggregation for degree analysis
//!
//! Collects curriculum metrics across the plans of a degree. Every metric has its mean and its
//! median, both exact however many plans there are.

// Allow precision loss for metrics-to-f64 conversions - metrics fit in f64 mantissa
#![allow(clippy::cast_precision_loss)]

use super::streaming::{Tally, WelfordAccumulator};
use crate::core::metrics::{ComplexityParts, CourseMetrics};
use std::collections::{BTreeMap, HashMap};

/// The metrics of one course over the plans it is in
#[derive(Debug, Default)]
struct CourseAggregator {
    complexity: Spread,
    centrality: Spread,
    delay: Spread,
    blocking: Spread,
    chain_length: Spread,
}

impl CourseAggregator {
    /// Add metrics from a plan
    fn add(&mut self, metrics: &CourseMetrics) {
        self.complexity.push(metrics.complexity as f64);
        self.centrality.push(metrics.centrality as f64);
        self.delay.push(metrics.delay as f64);
        self.blocking.push(metrics.blocking as f64);
        self.chain_length.push(metrics.chain_length as f64);
    }
}

/// Aggregated statistics for a single course across all plans
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AggregatedCourseStats {
    /// Course identifier
    pub course_id: String,
    /// Number of plans this course appeared in
    pub plan_count: usize,
    /// Complexity statistics
    pub complexity: MetricStats,
    /// Centrality statistics
    pub centrality: MetricStats,
    /// Delay statistics
    pub delay: MetricStats,
    /// Blocking factor statistics
    pub blocking: MetricStats,
    /// Chain length statistics
    pub chain_length: MetricStats,
}

/// Statistics for a single metric
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct MetricStats {
    /// Minimum value
    pub min: f64,
    /// Maximum value
    pub max: f64,
    /// Mean value
    pub mean: f64,
    /// Standard deviation
    pub std_dev: f64,
    /// Median value
    pub median: f64,
    /// First quartile (Q1)
    pub q1: f64,
    /// Third quartile (Q3)
    pub q3: f64,
}

impl MetricStats {
    /// The coefficient of variation over `plans` plans: the standard deviation as a part of
    /// the mean. It says how much a student's choices change the metric, and unlike the
    /// deviation compares between degrees. `None` for a mean of 0, or fewer than 2 plans,
    /// which cannot vary.
    #[must_use]
    pub fn cv(&self, plans: usize) -> Option<f64> {
        (plans >= 2 && self.mean.abs() > f64::EPSILON).then(|| self.std_dev / self.mean.abs())
    }

    /// Whether the median and quartiles are those of the values. A run stored before 0.9 has, for
    /// most metrics, the mean in the place of the median, and the values a standard deviation
    /// from it, or the range where that is nearer, in the place of the quartiles.
    ///
    /// Judged from the numbers, so it also doubts the few true ones that come to the same: half
    /// of the plans with one value and half with another. Their median is their mean.
    #[must_use]
    pub fn has_median(&self) -> bool {
        let near = |a: f64, b: f64| (a - b).abs() <= 1e-9 * b.abs().max(1.0);
        let is_stand_in = near(self.median, self.mean)
            && near(self.q1, (self.mean - self.std_dev).max(self.min))
            && near(self.q3, (self.mean + self.std_dev).min(self.max));
        !is_stand_in || near(self.std_dev, 0.0)
    }
}

/// The figure that stands for a metric where only one is shown: the setting `calc_strategy`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Typical {
    /// The median.
    #[default]
    Median,
    /// The mean.
    Mean,
}

impl Typical {
    /// The one that `calc_strategy` names: `mean`, and the median for anything else.
    #[must_use]
    pub const fn from_setting(calc_strategy: &str) -> Self {
        if calc_strategy.eq_ignore_ascii_case("mean") {
            Self::Mean
        } else {
            Self::Median
        }
    }

    /// This one, or the mean when these metrics of one kind have no median: see
    /// [`MetricStats::has_median`]. One that has it says that the others do.
    #[must_use]
    pub fn known_for<'a>(self, metrics: impl IntoIterator<Item = &'a MetricStats>) -> Self {
        let vary = |stats: &&MetricStats| stats.std_dev > 0.0;
        let mut varying = metrics.into_iter().filter(vary).peekable();
        if varying.peek().is_some() && !varying.any(MetricStats::has_median) {
            Self::Mean
        } else {
            self
        }
    }

    /// The figure of a metric.
    #[must_use]
    pub const fn of(self, stats: &MetricStats) -> f64 {
        match self {
            Self::Median => stats.median,
            Self::Mean => stats.mean,
        }
    }

    /// Its name, in small letters.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Median => "median",
            Self::Mean => "mean",
        }
    }

    /// Its name as a heading.
    #[must_use]
    pub const fn heading(self) -> &'static str {
        match self {
            Self::Median => "Median",
            Self::Mean => "Mean",
        }
    }
}

/// A metric's summary with its coefficient of variation, as the outputs give the
/// degree-level metrics. Worked out when they are written or read, so a stored run has it
/// whatever version analyzed it.
#[derive(Debug, Clone, serde::Serialize)]
pub struct VariedStats {
    /// The summary.
    #[serde(flatten)]
    pub stats: MetricStats,
    /// [`MetricStats::cv`].
    pub cv: Option<f64>,
}

/// Degree-level aggregated statistics
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct AggregatedDegreeStats {
    /// Total plans processed
    pub plan_count: usize,
    /// Degree complexity (sum of course complexities) statistics
    pub total_complexity: MetricStats,
    /// Longest delay factor statistics
    pub longest_delay: MetricStats,
    /// Total credits statistics
    pub total_credits: MetricStats,
    /// Average chain length per plan (mean of per-course chain lengths)
    pub avg_chain_length: MetricStats,
    /// What the complexity is made of. `None` for a run stored before it was kept.
    pub parts: Option<ComplexityStats>,
}

/// What the complexity of a run's plans is made of.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ComplexityStats {
    /// The delay factors of a plan's courses added up.
    pub total_delay: MetricStats,
    /// Their blocking factors added up.
    pub total_blocking: MetricStats,
    /// The part of the complexity that is blocking. `None` when no plan has a course.
    pub blocking_share: Option<MetricStats>,
    /// The course that holds up the most others in the most plans. `None` when no course
    /// holds up another.
    #[serde(default)]
    pub highest_blocking_course: Option<HighestBlockingCourse>,
}

/// The course that is most often the one that holds up the most others of its plan.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HighestBlockingCourse {
    /// Its key.
    pub course: String,
    /// In how many plans it is that one.
    pub plans: usize,
    /// How many courses it holds up in those, on average.
    pub blocking: f64,
}

impl AggregatedDegreeStats {
    /// One of these metrics with its coefficient of variation over the plans.
    #[must_use]
    pub fn varied(&self, stats: &MetricStats) -> VariedStats {
        VariedStats {
            stats: stats.clone(),
            cv: stats.cv(self.plan_count),
        }
    }
}

/// One metric over the plans.
#[derive(Debug, Default)]
struct Spread {
    moments: WelfordAccumulator,
    values: Tally,
}

impl Spread {
    fn push(&mut self, value: f64) {
        self.moments.push(value);
        self.values.push(value);
    }

    fn stats(&self) -> MetricStats {
        MetricStats {
            min: self.moments.min(),
            max: self.moments.max(),
            mean: self.moments.mean(),
            std_dev: self.moments.std_dev(),
            median: self.values.percentile(50.0),
            q1: self.values.percentile(25.0),
            q3: self.values.percentile(75.0),
        }
    }
}

/// Main aggregator for collecting metrics across plans
#[derive(Debug, Default)]
pub struct MetricsAggregator {
    /// Per-course aggregators
    course_stats: HashMap<String, CourseAggregator>,
    /// Complexity of each plan
    complexity: Spread,
    /// Longest delay of each plan
    longest_delay: Spread,
    /// Credits of each plan
    credits: Spread,
    /// Average chain length of each plan
    avg_chain_length: Spread,
    /// Total delay of each plan
    total_delay: Spread,
    /// Total blocking of each plan
    total_blocking: Spread,
    /// Blocking share of each plan that has a course
    blocking_share: Spread,
    /// For each course that holds up the most others of a plan: in how many plans it does, and
    /// how many it holds up in all of those together
    highest_blocking: BTreeMap<String, (usize, usize)>,
    /// Total plans processed
    plan_count: usize,
}

impl MetricsAggregator {
    /// Add metrics from a single plan
    ///
    /// # Arguments
    /// * `course_metrics` - Metrics for each course in the plan
    /// * `total_credits` - Total credits in the plan
    pub fn add_plan(
        &mut self,
        course_metrics: &HashMap<String, CourseMetrics>,
        total_credits: f64,
    ) {
        self.plan_count += 1;

        // Compute degree-level metrics
        let total_complexity: usize = course_metrics.values().map(|m| m.complexity).sum();
        let longest_delay: usize = course_metrics.values().map(|m| m.delay).max().unwrap_or(0);
        let n = course_metrics.len();
        let chain_len_sum: usize = course_metrics.values().map(|m| m.chain_length).sum();
        let avg_chain_length = if n > 0 {
            chain_len_sum as f64 / n as f64
        } else {
            0.0
        };

        self.complexity.push(total_complexity as f64);
        self.longest_delay.push(longest_delay as f64);
        self.credits.push(total_credits);
        self.avg_chain_length.push(avg_chain_length);

        let parts = ComplexityParts::of(course_metrics);
        self.total_delay.push(parts.total_delay as f64);
        self.total_blocking.push(parts.total_blocking as f64);
        if let Some(share) = parts.blocking_share() {
            self.blocking_share.push(share);
        }
        if let Some(highest) = parts.highest_blocking {
            let (plans, blocking) = self.highest_blocking.entry(highest.course).or_default();
            *plans += 1;
            *blocking += highest.blocking;
        }

        for (course_id, metrics) in course_metrics {
            let course = self.course_stats.entry(course_id.clone()).or_default();
            course.add(metrics);
        }
    }

    /// Get the number of plans processed
    #[must_use]
    pub const fn plan_count(&self) -> usize {
        self.plan_count
    }

    /// Get degree-level aggregated statistics
    #[must_use]
    pub fn degree_stats(&self) -> AggregatedDegreeStats {
        AggregatedDegreeStats {
            plan_count: self.plan_count,
            total_complexity: self.complexity.stats(),
            longest_delay: self.longest_delay.stats(),
            total_credits: self.credits.stats(),
            avg_chain_length: self.avg_chain_length.stats(),
            parts: Some(ComplexityStats {
                total_delay: self.total_delay.stats(),
                total_blocking: self.total_blocking.stats(),
                blocking_share: (self.blocking_share.moments.count() > 0)
                    .then(|| self.blocking_share.stats()),
                highest_blocking_course: self.highest_blocking_course(),
            }),
        }
    }

    /// The course that holds up the most others in the most plans. Of two in as many, the one
    /// that holds up more, and then the first by name.
    fn highest_blocking_course(&self) -> Option<HighestBlockingCourse> {
        let courses = self.highest_blocking.iter();
        let (course, &(plans, blocking)) = courses.max_by(|(a, one), (b, other)| {
            let by_number = (one.0, one.1).cmp(&(other.0, other.1));
            by_number.then_with(|| b.cmp(a))
        })?;
        Some(HighestBlockingCourse {
            course: course.clone(),
            plans,
            blocking: blocking as f64 / plans as f64,
        })
    }

    /// Get aggregated statistics for a specific course
    #[must_use]
    pub fn course_stats(&self, course_id: &str) -> Option<AggregatedCourseStats> {
        self.course_stats
            .get(course_id)
            .map(|agg| AggregatedCourseStats {
                course_id: course_id.to_string(),
                plan_count: agg.complexity.moments.count(),
                complexity: agg.complexity.stats(),
                centrality: agg.centrality.stats(),
                delay: agg.delay.stats(),
                blocking: agg.blocking.stats(),
                chain_length: agg.chain_length.stats(),
            })
    }

    /// Get all course IDs that have been tracked
    #[must_use]
    pub fn course_ids(&self) -> Vec<String> {
        self.course_stats.keys().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plans of one course each, with these complexities.
    fn stats_of(complexities: &[usize]) -> AggregatedDegreeStats {
        let mut aggregator = MetricsAggregator::default();
        for &complexity in complexities {
            let course = CourseMetrics {
                complexity,
                ..sample_metrics()
            };
            aggregator.add_plan(&HashMap::from([("CS1".to_string(), course)]), 120.0);
        }
        aggregator.degree_stats()
    }

    #[test]
    fn the_coefficient_of_variation_is_the_deviation_over_the_mean() {
        // Issue 32: a mean of 110 and a deviation of 8.16.
        let cv = |complexities: &[usize]| {
            let stats = stats_of(complexities);
            stats.varied(&stats.total_complexity).cv
        };
        let expected = (200.0_f64 / 3.0).sqrt() / 110.0;
        for plans in [&[100, 110, 120], &[200, 220, 240]] {
            let cv = cv(plans).expect("three plans");
            assert!((cv - expected).abs() < 1e-12, "{cv}");
        }
        assert_eq!(cv(&[7, 7]), Some(0.0), "plans that do not differ");
        assert_eq!(cv(&[7]), None, "one plan cannot vary");
        assert_eq!(cv(&[]), None);
        assert_eq!(cv(&[0, 0]), None, "a mean of 0");
        // Three times the same credits: 0, and not unknown.
        let stats = stats_of(&[1, 2, 3]);
        assert_eq!(stats.total_credits.cv(stats.plan_count), Some(0.0));
    }

    #[test]
    fn the_blocking_share_is_worked_out_for_each_plan_and_then_summarized() {
        // 1 of 4, 1 of 2 and 3 of 4: the median of the shares, and not the share of the sums.
        let plans = [(3, 1), (10, 10), (1, 3)];
        let of = |plans: &[(usize, usize)]| {
            let mut aggregator = MetricsAggregator::default();
            for &(delay, blocking) in plans {
                let course = CourseMetrics {
                    delay,
                    blocking,
                    complexity: delay + blocking,
                    ..sample_metrics()
                };
                aggregator.add_plan(&HashMap::from([("CS1".to_string(), course)]), 3.0);
            }
            aggregator
        };
        let parts = of(&plans).degree_stats().parts.expect("a run of now");
        let share = parts.blocking_share.expect("the plans have courses");
        assert_eq!((share.min, share.max), (0.25, 0.75));
        assert_eq!((share.median, share.mean), (0.5, 0.5));
        assert_eq!(
            (parts.total_delay.max, parts.total_blocking.max),
            (10.0, 10.0)
        );
        // A plan without courses has no share, and does not count as 0.
        let mut with_empty = of(&plans[1..2]);
        with_empty.add_plan(&HashMap::new(), 0.0);
        let parts = with_empty.degree_stats().parts.expect("a run of now");
        assert_eq!(parts.blocking_share.expect("one has").min, 0.5);
        let none = of(&[]);
        let parts = none.degree_stats().parts.expect("a run of now");
        assert!(parts.blocking_share.is_none() && parts.highest_blocking_course.is_none());
    }

    #[test]
    fn the_highest_blocking_course_is_the_top_one_of_the_most_plans() {
        let of = |plans: &[&[(&str, usize)]]| {
            let mut aggregator = MetricsAggregator::default();
            for plan in plans {
                let courses = plan.iter().map(|(course, blocking)| {
                    let metrics = CourseMetrics {
                        blocking: *blocking,
                        ..sample_metrics()
                    };
                    ((*course).to_string(), metrics)
                });
                aggregator.add_plan(&courses.collect(), 12.0);
            }
            aggregator
        };
        let highest = |aggregator: &MetricsAggregator| {
            let parts = aggregator.degree_stats().parts.expect("a run of now");
            let highest = parts.highest_blocking_course;
            highest.map(|one| (one.course, one.plans, one.blocking))
        };
        // C is in every plan and never at the top, as A or B is.
        let plans: [&[(&str, usize)]; 3] = [
            &[("A", 9), ("C", 8)],
            &[("B", 12), ("C", 8)],
            &[("A", 10), ("C", 8)],
        ];
        assert_eq!(highest(&of(&plans)), Some(("A".to_string(), 2, 9.5)));
        // In as many plans: the one that holds up more, and then the first by name.
        assert_eq!(highest(&of(&plans[..2])), Some(("B".to_string(), 1, 12.0)));
        let same = of(&[&[("Z", 4)], &[("Y", 4)]]);
        assert_eq!(highest(&same), Some(("Y".to_string(), 1, 4.0)));
        assert_eq!(highest(&of(&[&[("A", 0)]])), None);
    }

    fn sample_metrics() -> CourseMetrics {
        CourseMetrics {
            complexity: 10,
            centrality: 5,
            delay: 3,
            blocking: 7,
            chain_length: 2,
        }
    }

    #[test]
    fn test_metrics_aggregator_single_plan() {
        let mut agg = MetricsAggregator::default();
        let mut course_metrics = HashMap::new();
        course_metrics.insert("CS1000".to_string(), sample_metrics());

        agg.add_plan(&course_metrics, 4.0);

        assert_eq!(agg.plan_count(), 1);
        let degree_stats = agg.degree_stats();
        assert_eq!(degree_stats.plan_count, 1);
    }

    #[test]
    fn test_metrics_aggregator_multiple_plans() {
        let mut agg = MetricsAggregator::default();

        for i in 1..=10 {
            let mut course_metrics = HashMap::new();
            course_metrics.insert(
                "CS1000".to_string(),
                CourseMetrics {
                    complexity: i * 10,
                    centrality: i * 5,
                    delay: i * 2,
                    blocking: i * 3,
                    chain_length: i,
                },
            );
            agg.add_plan(&course_metrics, (i * 4) as f64);
        }

        assert_eq!(agg.plan_count(), 10);

        let course_stats = agg.course_stats("CS1000").expect("Course should exist");
        assert_eq!(course_stats.plan_count, 10);
        assert!((course_stats.complexity.mean - 55.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_degree_stats_computation() {
        let mut agg = MetricsAggregator::default();

        for i in 1..=100 {
            let mut course_metrics = HashMap::new();
            course_metrics.insert(
                "CS1000".to_string(),
                CourseMetrics {
                    complexity: i,
                    centrality: i / 2,
                    delay: i % 10 + 1,
                    blocking: i / 3,
                    chain_length: 1,
                },
            );
            course_metrics.insert(
                "CS2000".to_string(),
                CourseMetrics {
                    complexity: i * 2,
                    centrality: i,
                    delay: (i % 10) + 2,
                    blocking: i / 2,
                    chain_length: 2,
                },
            );
            agg.add_plan(&course_metrics, 8.0);
        }

        let stats = agg.degree_stats();
        assert_eq!(stats.plan_count, 100);

        // Total complexity should be sum of both courses
        // Mean of (i + 2*i) = 3*i for i=1..100 => mean = 3 * 50.5 = 151.5
        assert!((stats.total_complexity.mean - 151.5).abs() < 0.1);
    }

    #[test]
    fn test_course_ids() {
        let mut agg = MetricsAggregator::default();
        let mut course_metrics = HashMap::new();
        course_metrics.insert("CS1000".to_string(), sample_metrics());
        course_metrics.insert("CS2000".to_string(), sample_metrics());
        agg.add_plan(&course_metrics, 8.0);

        let ids = agg.course_ids();
        assert_eq!(ids.len(), 2);
        assert!(ids.contains(&"CS1000".to_string()));
        assert!(ids.contains(&"CS2000".to_string()));
    }

    #[test]
    fn every_metric_has_a_true_median_and_its_mean() {
        let mut aggregator = MetricsAggregator::default();
        // Nine plans of 1 and one of 11: the mean is 2 and the median 1.
        for value in [1, 1, 1, 1, 1, 1, 1, 1, 1, 11] {
            let metrics = CourseMetrics {
                complexity: value,
                centrality: value,
                delay: value,
                blocking: value,
                chain_length: value,
            };
            aggregator.add_plan(&HashMap::from([("CS1".to_string(), metrics)]), value as f64);
        }
        let (degree, course) = (aggregator.degree_stats(), aggregator.course_stats("CS1"));
        let (course, parts) = (
            course.expect("it is there"),
            degree.parts.expect("a run of now"),
        );
        for stats in [
            &degree.total_complexity,
            &degree.longest_delay,
            &degree.total_credits,
            &degree.avg_chain_length,
            &parts.total_delay,
            &parts.total_blocking,
            &course.complexity,
            &course.centrality,
            &course.delay,
            &course.blocking,
            &course.chain_length,
        ] {
            assert_eq!(
                (stats.median, stats.q1, stats.q3),
                (1.0, 1.0, 1.0),
                "{stats:?}"
            );
            assert!((stats.mean - 2.0).abs() < 1e-12, "{stats:?}");
            assert!(stats.has_median());
            assert_eq!(Typical::Median.known_for([stats]).of(stats), 1.0);
            assert_eq!(Typical::from_setting("mean").of(stats), stats.mean);
        }
    }

    #[test]
    fn the_mean_is_shown_where_an_older_run_has_no_median() {
        // As 0.8 stored a course's delay: the mean, and a deviation from it within the range.
        let old = MetricStats {
            min: 0.0,
            max: 10.0,
            mean: 1.0,
            std_dev: 3.0,
            median: 1.0,
            q1: 0.0,
            q3: 4.0,
        };
        let same = |value| MetricStats {
            min: value,
            max: value,
            mean: value,
            std_dev: 0.0,
            median: value,
            q1: value,
            q3: value,
        };
        assert!(!old.has_median());
        assert_eq!(Typical::Median.known_for([&same(1.0), &old]), Typical::Mean);
        assert_eq!(Typical::Median.known_for([]), Typical::Median);
        // Of one value, the mean is the median.
        assert_eq!(Typical::Median.known_for([&same(4.0)]), Typical::Median);
        assert_eq!(Typical::Mean.known_for([&same(4.0)]), Typical::Mean);
        assert_eq!(Typical::from_setting("median"), Typical::Median);
        // One course with a median says that the run has them.
        let mut varied = old.clone();
        varied.median = 0.5;
        assert_eq!(Typical::Median.known_for([&old, &varied]), Typical::Median);
    }
}
