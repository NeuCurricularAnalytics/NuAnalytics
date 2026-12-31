//! Metrics aggregation for degree analysis
//!
//! Collects and aggregates curriculum metrics across multiple degree plans,
//! supporting both streaming (memory-efficient) and batch processing modes.
//!
//! # Exact vs Streaming Mode
//!
//! By default, exact mode is used which stores all values for precise quantile
//! computation. For very large plan counts (>100k), consider disabling `exact_mode`
//! to use reservoir sampling (note: reservoir sampling may give biased results
//! if plans are not processed in random order).

// Allow precision loss for metrics-to-f64 conversions - metrics fit in f64 mantissa
#![allow(clippy::cast_precision_loss)]

use super::streaming::{ExactQuantileAccumulator, QuantileReservoir, WelfordAccumulator};
use crate::core::metrics::{ComplexityParts, CourseMetrics};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Configuration for metrics aggregation
#[derive(Debug, Clone)]
pub struct AggregatorConfig {
    /// Reservoir size for approximate quantiles (used when `exact_mode` is false)
    pub reservoir_size: usize,
    /// Whether to track per-course metrics
    pub track_per_course: bool,
    /// Whether to compute exact statistics (stores all values)
    /// Defaults to true for accurate quantile computation
    pub exact_mode: bool,
}

impl Default for AggregatorConfig {
    fn default() -> Self {
        Self {
            reservoir_size: 10000,
            track_per_course: true,
            exact_mode: true, // Default to exact for accurate quantiles
        }
    }
}

/// Per-course streaming statistics
#[derive(Debug, Clone)]
pub struct CourseAggregator {
    /// Complexity accumulator
    pub complexity: WelfordAccumulator,
    /// Centrality accumulator
    pub centrality: WelfordAccumulator,
    /// Delay accumulator
    pub delay: WelfordAccumulator,
    /// Blocking factor accumulator
    pub blocking: WelfordAccumulator,
    /// Chain length accumulator
    pub chain_length: WelfordAccumulator,
    /// Reservoir for complexity quantiles
    pub complexity_reservoir: QuantileReservoir,
}

impl CourseAggregator {
    /// Create a new course aggregator
    #[must_use]
    pub fn new(reservoir_size: usize) -> Self {
        Self {
            complexity: WelfordAccumulator::new(),
            centrality: WelfordAccumulator::new(),
            delay: WelfordAccumulator::new(),
            blocking: WelfordAccumulator::new(),
            chain_length: WelfordAccumulator::new(),
            complexity_reservoir: QuantileReservoir::new(reservoir_size),
        }
    }

    /// Add metrics from a plan
    #[allow(clippy::cast_precision_loss)] // Metrics values fit in f64 mantissa
    pub fn add(&mut self, metrics: &CourseMetrics) {
        self.complexity.push(metrics.complexity as f64);
        self.centrality.push(metrics.centrality as f64);
        self.delay.push(metrics.delay as f64);
        self.blocking.push(metrics.blocking as f64);
        self.chain_length.push(metrics.chain_length as f64);
        self.complexity_reservoir.push(metrics.complexity as f64);
    }

    /// Get the number of plans this course appeared in
    #[must_use]
    #[allow(clippy::missing_const_for_fn)] // WelfordAccumulator::count() is not const
    pub fn plan_count(&self) -> usize {
        self.complexity.count()
    }

    /// Merge another aggregator into this one
    pub fn merge(&mut self, other: &Self) {
        self.complexity.merge(&other.complexity);
        self.centrality.merge(&other.centrality);
        self.delay.merge(&other.delay);
        self.blocking.merge(&other.blocking);
        self.chain_length.merge(&other.chain_length);
        self.complexity_reservoir.merge(&other.complexity_reservoir);
    }
}

impl Default for CourseAggregator {
    fn default() -> Self {
        Self::new(1000)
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

    /// Create from Welford accumulator and quantile reservoir (streaming mode)
    #[must_use]
    fn from_accumulators(welford: &WelfordAccumulator, reservoir: &QuantileReservoir) -> Self {
        Self {
            min: welford.min(),
            max: welford.max(),
            mean: welford.mean(),
            std_dev: welford.std_dev(),
            median: reservoir.median(),
            q1: reservoir.q1(),
            q3: reservoir.q3(),
        }
    }

    /// Create from Welford accumulator and quantile storage (supports exact or streaming)
    #[must_use]
    fn from_welford_and_quantile_storage(
        welford: &WelfordAccumulator,
        storage: &QuantileStorage,
    ) -> Self {
        Self {
            min: welford.min(),
            max: welford.max(),
            mean: welford.mean(),
            std_dev: welford.std_dev(),
            median: storage.median(),
            q1: storage.q1(),
            q3: storage.q3(),
        }
    }

    /// Create from Welford accumulator only (uses mean as median estimate)
    ///
    /// The `mean ± std_dev` quartile estimate is a normal-distribution
    /// approximation: when `std_dev > mean` (sparse courses present in only
    /// a few plans) the raw formula yields negative Q1 values for naturally
    /// non-negative metrics. Clamp Q1 to `welford.min()` and Q3 to
    /// `welford.max()` so the surfaced quartiles never escape the actual
    /// observed range — accuracy is still degraded vs. the reservoir path
    /// but at least the values are no longer impossible.
    ///
    /// TODO: investigate why centrality lands in the Welford-only path —
    /// the reservoir path produces exact quartiles and would also fix this.
    #[must_use]
    fn from_welford_only(welford: &WelfordAccumulator) -> Self {
        let mean = welford.mean();
        let std_dev = welford.std_dev();
        let min = welford.min();
        let max = welford.max();
        Self {
            min,
            max,
            mean,
            std_dev,
            median: mean,
            q1: (mean - std_dev).max(min),
            q3: (mean + std_dev).min(max),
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
    /// The part of the complexity that is blocking.
    pub blocking_share: MetricStats,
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

/// One degree-level metric over the plans, with its quartiles.
#[derive(Debug)]
struct Spread {
    moments: WelfordAccumulator,
    quantiles: QuantileStorage,
}

impl Spread {
    fn new(config: &AggregatorConfig) -> Self {
        Self {
            moments: WelfordAccumulator::new(),
            quantiles: QuantileStorage::new(config.exact_mode, config.reservoir_size),
        }
    }

    fn push(&mut self, value: f64) {
        self.moments.push(value);
        self.quantiles.push(value);
    }

    fn merge(&mut self, other: &Self) {
        self.moments.merge(&other.moments);
        self.quantiles.merge(&other.quantiles);
    }

    fn stats(&self) -> MetricStats {
        MetricStats::from_welford_and_quantile_storage(&self.moments, &self.quantiles)
    }
}

/// Quantile storage mode - either exact or approximate
#[derive(Debug)]
enum QuantileStorage {
    /// Exact mode stores all values
    Exact(ExactQuantileAccumulator),
    /// Streaming mode uses reservoir sampling
    Streaming(QuantileReservoir),
}

impl QuantileStorage {
    /// Create new storage based on exact mode setting
    fn new(exact_mode: bool, reservoir_size: usize) -> Self {
        if exact_mode {
            Self::Exact(ExactQuantileAccumulator::new())
        } else {
            Self::Streaming(QuantileReservoir::new(reservoir_size))
        }
    }

    /// Add a value
    fn push(&mut self, value: f64) {
        match self {
            Self::Exact(acc) => acc.push(value),
            Self::Streaming(res) => res.push(value),
        }
    }

    /// Get median
    fn median(&self) -> f64 {
        match self {
            Self::Exact(acc) => acc.median(),
            Self::Streaming(res) => res.median(),
        }
    }

    /// Get Q1
    fn q1(&self) -> f64 {
        match self {
            Self::Exact(acc) => acc.q1(),
            Self::Streaming(res) => res.q1(),
        }
    }

    /// Get Q3
    fn q3(&self) -> f64 {
        match self {
            Self::Exact(acc) => acc.q3(),
            Self::Streaming(res) => res.q3(),
        }
    }

    /// Merge another storage into this one
    fn merge(&mut self, other: &Self) {
        match (self, other) {
            (Self::Exact(acc), Self::Exact(other_acc)) => acc.merge(other_acc),
            (Self::Streaming(res), Self::Streaming(other_res)) => res.merge(other_res),
            _ => {
                // Mismatched modes - this shouldn't happen in practice
                // but we can handle it by converting streaming to exact
            }
        }
    }
}

/// Main aggregator for collecting metrics across plans
///
/// Thread-safe when wrapped in Arc<Mutex<>>.
#[derive(Debug)]
pub struct MetricsAggregator {
    /// Configuration
    config: AggregatorConfig,
    /// Per-course aggregators
    course_stats: HashMap<String, CourseAggregator>,
    /// Degree-level complexity accumulator (for mean/stddev)
    degree_complexity: WelfordAccumulator,
    /// Degree-level longest delay accumulator (for mean/stddev)
    degree_delay: WelfordAccumulator,
    /// Degree-level credits accumulator
    degree_credits: WelfordAccumulator,
    /// Degree-level average chain length accumulator
    degree_avg_chain_length: WelfordAccumulator,
    /// Degree-level minimum chain length accumulator
    /// Storage for degree complexity quantiles
    degree_complexity_quantiles: QuantileStorage,
    /// Storage for degree delay quantiles
    degree_delay_quantiles: QuantileStorage,
    /// Total delay of each plan
    total_delay: Spread,
    /// Total blocking of each plan
    total_blocking: Spread,
    /// Blocking share of each plan
    blocking_share: Spread,
    /// Total plans processed
    plan_count: usize,
}

impl MetricsAggregator {
    /// Create a new aggregator with the given configuration
    #[must_use]
    pub fn new(config: AggregatorConfig) -> Self {
        let exact_mode = config.exact_mode;
        let reservoir_size = config.reservoir_size;
        Self {
            total_delay: Spread::new(&config),
            total_blocking: Spread::new(&config),
            blocking_share: Spread::new(&config),
            config,
            course_stats: HashMap::new(),
            degree_complexity: WelfordAccumulator::new(),
            degree_delay: WelfordAccumulator::new(),
            degree_credits: WelfordAccumulator::new(),
            degree_avg_chain_length: WelfordAccumulator::new(),
            degree_complexity_quantiles: QuantileStorage::new(exact_mode, reservoir_size),
            degree_delay_quantiles: QuantileStorage::new(exact_mode, reservoir_size),
            plan_count: 0,
        }
    }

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

        // Update Welford accumulators for mean/stddev
        self.degree_complexity.push(total_complexity as f64);
        self.degree_delay.push(longest_delay as f64);
        self.degree_credits.push(total_credits);
        self.degree_avg_chain_length.push(avg_chain_length);

        // Update quantile storage
        self.degree_complexity_quantiles
            .push(total_complexity as f64);
        self.degree_delay_quantiles.push(longest_delay as f64);

        let parts = ComplexityParts::of(course_metrics);
        self.total_delay.push(parts.total_delay as f64);
        self.total_blocking.push(parts.total_blocking as f64);
        self.blocking_share
            .push(parts.blocking_share().unwrap_or(0.0));

        // Track per-course metrics if configured
        if self.config.track_per_course {
            for (course_id, metrics) in course_metrics {
                let aggregator = self
                    .course_stats
                    .entry(course_id.clone())
                    .or_insert_with(|| CourseAggregator::new(self.config.reservoir_size));
                aggregator.add(metrics);
            }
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
            total_complexity: MetricStats::from_welford_and_quantile_storage(
                &self.degree_complexity,
                &self.degree_complexity_quantiles,
            ),
            longest_delay: MetricStats::from_welford_and_quantile_storage(
                &self.degree_delay,
                &self.degree_delay_quantiles,
            ),
            total_credits: MetricStats::from_welford_only(&self.degree_credits),
            avg_chain_length: MetricStats::from_welford_only(&self.degree_avg_chain_length),
            parts: Some(ComplexityStats {
                total_delay: self.total_delay.stats(),
                total_blocking: self.total_blocking.stats(),
                blocking_share: self.blocking_share.stats(),
            }),
        }
    }

    /// Get aggregated statistics for a specific course
    #[must_use]
    pub fn course_stats(&self, course_id: &str) -> Option<AggregatedCourseStats> {
        self.course_stats
            .get(course_id)
            .map(|agg| AggregatedCourseStats {
                course_id: course_id.to_string(),
                plan_count: agg.plan_count(),
                complexity: MetricStats::from_accumulators(
                    &agg.complexity,
                    &agg.complexity_reservoir,
                ),
                centrality: MetricStats::from_welford_only(&agg.centrality),
                delay: MetricStats::from_welford_only(&agg.delay),
                blocking: MetricStats::from_welford_only(&agg.blocking),
                chain_length: MetricStats::from_welford_only(&agg.chain_length),
            })
    }

    /// Get all course IDs that have been tracked
    #[must_use]
    pub fn course_ids(&self) -> Vec<String> {
        self.course_stats.keys().cloned().collect()
    }

    /// Merge another aggregator into this one
    ///
    /// Used for combining results from parallel processing.
    pub fn merge(&mut self, other: &Self) {
        self.plan_count += other.plan_count;
        self.degree_complexity.merge(&other.degree_complexity);
        self.degree_delay.merge(&other.degree_delay);
        self.degree_credits.merge(&other.degree_credits);
        self.degree_avg_chain_length
            .merge(&other.degree_avg_chain_length);
        self.degree_complexity_quantiles
            .merge(&other.degree_complexity_quantiles);
        self.degree_delay_quantiles
            .merge(&other.degree_delay_quantiles);
        self.total_delay.merge(&other.total_delay);
        self.total_blocking.merge(&other.total_blocking);
        self.blocking_share.merge(&other.blocking_share);

        for (course_id, other_agg) in &other.course_stats {
            let agg = self
                .course_stats
                .entry(course_id.clone())
                .or_insert_with(|| CourseAggregator::new(self.config.reservoir_size));
            agg.merge(other_agg);
        }
    }
}

impl Default for MetricsAggregator {
    fn default() -> Self {
        Self::new(AggregatorConfig::default())
    }
}

/// Thread-safe wrapper for parallel aggregation
pub type SharedAggregator = Arc<Mutex<MetricsAggregator>>;

/// Create a new thread-safe aggregator
#[must_use]
pub fn new_shared_aggregator(config: AggregatorConfig) -> SharedAggregator {
    Arc::new(Mutex::new(MetricsAggregator::new(config)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plans of one course each, with these complexities.
    fn stats_of(complexities: &[usize]) -> AggregatedDegreeStats {
        let mut aggregator = MetricsAggregator::new(AggregatorConfig::default());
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
        let of = |plans: &[(usize, usize)], config: AggregatorConfig| {
            let mut aggregator = MetricsAggregator::new(config);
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
        let mut all = of(&plans[..1], AggregatorConfig::default());
        all.merge(&of(&plans[1..], AggregatorConfig::default()));
        for aggregator in [of(&plans, AggregatorConfig::default()), all] {
            let parts = aggregator.degree_stats().parts.expect("a run of now");
            assert_eq!(
                (parts.blocking_share.min, parts.blocking_share.max),
                (0.25, 0.75)
            );
            assert_eq!(
                (parts.blocking_share.median, parts.blocking_share.mean),
                (0.5, 0.5)
            );
            assert_eq!(
                (parts.total_delay.max, parts.total_blocking.max),
                (10.0, 10.0)
            );
        }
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
    fn test_course_aggregator_basic() {
        let mut agg = CourseAggregator::default();
        agg.add(&sample_metrics());
        agg.add(&CourseMetrics {
            complexity: 20,
            centrality: 10,
            delay: 6,
            blocking: 14,
            chain_length: 3,
        });

        assert_eq!(agg.plan_count(), 2);
        assert!((agg.complexity.mean() - 15.0).abs() < f64::EPSILON);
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
    fn test_metrics_aggregator_merge() {
        let mut agg1 = MetricsAggregator::default();
        let mut agg2 = MetricsAggregator::default();

        let mut course_metrics = HashMap::new();
        course_metrics.insert("CS1000".to_string(), sample_metrics());

        agg1.add_plan(&course_metrics, 4.0);
        agg2.add_plan(&course_metrics, 4.0);

        agg1.merge(&agg2);

        assert_eq!(agg1.plan_count(), 2);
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
    fn test_shared_aggregator() {
        let shared = new_shared_aggregator(AggregatorConfig::default());

        {
            let mut agg = shared.lock().unwrap();
            let mut course_metrics = HashMap::new();
            course_metrics.insert("CS1000".to_string(), sample_metrics());
            agg.add_plan(&course_metrics, 4.0);
        }

        let plan_count = shared.lock().unwrap().plan_count();
        assert_eq!(plan_count, 1);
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
    fn test_welford_only_q1_clamped_to_min_for_sparse_non_negative_metric() {
        // Build a Welford accumulator with sparse non-negative samples whose
        // std_dev exceeds the mean. Without the clamp Q1 would land below
        // zero (the field report saw `-0.23` for CS314 centrality). Assert
        // Q1 ≥ min and Q3 ≤ max so the displayed quartiles never escape the
        // observed range.
        let mut w = WelfordAccumulator::new();
        // Mostly zeros with one big value — std_dev ≫ mean.
        for _ in 0..9 {
            w.push(0.0);
        }
        w.push(10.0);

        let stats = MetricStats::from_welford_only(&w);
        assert!(
            stats.mean - stats.std_dev < 0.0,
            "test fixture must produce a raw Q1 below zero; got mean={} std_dev={}",
            stats.mean,
            stats.std_dev
        );
        assert!(
            stats.q1 >= stats.min,
            "Q1 ({}) must not drop below min ({})",
            stats.q1,
            stats.min
        );
        assert!(
            stats.q3 <= stats.max,
            "Q3 ({}) must not exceed max ({})",
            stats.q3,
            stats.max
        );
    }
}
