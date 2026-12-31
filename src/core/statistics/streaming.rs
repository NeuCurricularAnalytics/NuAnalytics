//! Streaming statistics for online computation
//!
//! Provides algorithms for computing statistics incrementally without
//! storing all values. Uses Welford's algorithm for stable online
//! computation of mean and variance.

// Allow precision loss for count-to-f64 conversions - counts fit in f64 mantissa
#![allow(clippy::cast_precision_loss)]

use std::collections::BTreeMap;

/// Online statistics accumulator using Welford's algorithm
///
/// Computes mean, variance, and tracks min/max in a single pass
/// with numerical stability and O(1) memory.
#[derive(Debug, Clone)]
pub struct WelfordAccumulator {
    /// Number of values seen
    count: usize,
    /// Running mean
    mean: f64,
    /// Sum of squared differences from mean (M2 in Welford's)
    m2: f64,
    /// Minimum value seen
    min: f64,
    /// Maximum value seen
    max: f64,
}

impl Default for WelfordAccumulator {
    /// Not derived: the first value has to be under any minimum so far.
    fn default() -> Self {
        Self::new()
    }
}

impl WelfordAccumulator {
    /// Create a new empty accumulator
    #[must_use]
    pub const fn new() -> Self {
        Self {
            count: 0,
            mean: 0.0,
            m2: 0.0,
            min: f64::INFINITY,
            max: f64::NEG_INFINITY,
        }
    }

    /// Add a new value to the accumulator
    ///
    /// Uses Welford's online algorithm for numerical stability.
    pub fn push(&mut self, value: f64) {
        self.count += 1;

        // Update min/max
        if value < self.min {
            self.min = value;
        }
        if value > self.max {
            self.max = value;
        }

        // Welford's algorithm
        let delta = value - self.mean;
        self.mean += delta / self.count as f64;
        let delta2 = value - self.mean;
        self.m2 = delta.mul_add(delta2, self.m2);
    }

    /// Get the current count
    #[must_use]
    pub const fn count(&self) -> usize {
        self.count
    }

    /// Get the current mean
    #[must_use]
    pub const fn mean(&self) -> f64 {
        self.mean
    }

    /// Get the population variance
    #[must_use]
    pub fn variance(&self) -> f64 {
        if self.count < 2 {
            return 0.0;
        }
        self.m2 / self.count as f64
    }

    /// Get the population standard deviation
    #[must_use]
    pub fn std_dev(&self) -> f64 {
        self.variance().sqrt()
    }

    /// Get the minimum value
    #[must_use]
    pub const fn min(&self) -> f64 {
        if self.count == 0 {
            0.0
        } else {
            self.min
        }
    }

    /// Get the maximum value
    #[must_use]
    pub const fn max(&self) -> f64 {
        if self.count == 0 {
            0.0
        } else {
            self.max
        }
    }
}

/// How often each value occurred, for exact quantiles.
///
/// Holds each different value once. Over the plans of a degree a metric takes few: 10,000 plans
/// have some tens of delays.
#[derive(Debug, Clone, Default)]
pub struct Tally {
    counts: BTreeMap<Ordered, u32>,
    total: usize,
}

impl Tally {
    /// Add a value
    pub fn push(&mut self, value: f64) {
        *self.counts.entry(Ordered(value)).or_default() += 1;
        self.total += 1;
    }

    /// The value at a place of the sorted values.
    fn at(&self, index: usize) -> f64 {
        let mut before = 0;
        let mut found = self.counts.iter().filter_map(|(value, &count)| {
            before += count as usize;
            (index < before).then_some(value.0)
        });
        found.next().unwrap_or_default()
    }

    /// The value below which `percentile` percent of the values are, or 0 without values. See
    /// [`compute_percentile`](super::compute_percentile).
    #[must_use]
    pub fn percentile(&self, percentile: f64) -> f64 {
        super::percentile_of(self.total, percentile, |index| self.at(index))
    }
}

/// A value in the order of numbers.
#[derive(Debug, Clone, Copy)]
struct Ordered(f64);

impl Ord for Ordered {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

impl PartialOrd for Ordered {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Ordered {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Ordered {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_welford_basic() {
        let mut acc = WelfordAccumulator::new();
        for i in 1..=10 {
            acc.push(f64::from(i));
        }

        assert_eq!(acc.count(), 10);
        assert!((acc.mean() - 5.5).abs() < f64::EPSILON);
        assert!((acc.min() - 1.0).abs() < f64::EPSILON);
        assert!((acc.max() - 10.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_welford_empty() {
        let acc = WelfordAccumulator::new();
        assert_eq!(acc.count(), 0);
        assert!((acc.mean() - 0.0).abs() < f64::EPSILON);
        assert!((acc.min() - 0.0).abs() < f64::EPSILON);
        assert!((acc.max() - 0.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_welford_single_value() {
        let mut acc = WelfordAccumulator::default();
        acc.push(42.0);
        assert_eq!((acc.min(), acc.max()), (42.0, 42.0));

        assert_eq!(acc.count(), 1);
        assert!((acc.mean() - 42.0).abs() < f64::EPSILON);
        assert!((acc.variance() - 0.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_welford_variance() {
        let mut acc = WelfordAccumulator::new();
        // Values with known standard deviation of 2.0 (population)
        for &v in &[2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0] {
            acc.push(v);
        }

        assert!((acc.std_dev() - 2.0).abs() < 0.001);
    }

    #[test]
    fn a_tally_has_the_quantiles_of_the_sorted_values() {
        let mut rng = fastrand::Rng::with_seed(7);
        for count in [1, 2, 3, 10, 999, 5_000] {
            let mut tally = Tally::default();
            let mut values: Vec<f64> = (0..count).map(|_| f64::from(rng.u8(0..40)) / 4.0).collect();
            for &value in &values {
                tally.push(value);
            }
            values.sort_by(f64::total_cmp);
            for percentile in [0.0, 10.0, 25.0, 50.0, 75.0, 100.0] {
                let expected = super::super::compute_percentile(&values, percentile);
                assert_eq!(
                    tally.percentile(percentile),
                    expected,
                    "{count} {percentile}"
                );
            }
        }
        assert_eq!(Tally::default().percentile(50.0), 0.0);
    }
}
