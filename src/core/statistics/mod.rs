//! Statistics module for degree analysis
//!
//! Provides descriptive statistics and streaming aggregation for collecting
//! metrics across multiple degree plans.

pub mod aggregator;
pub mod descriptive;
pub mod streaming;

pub use aggregator::{
    AggregatedCourseStats, AggregatedDegreeStats, MetricStats, MetricsAggregator, Typical,
};
pub use descriptive::DescriptiveStats;

/// The middle value when sorted, or the mean of the middle two. `None` for no values.
#[must_use]
pub fn median(values: &[f64]) -> Option<f64> {
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let middle = sorted.len() / 2;
    let upper = *sorted.get(middle)?;
    Some(if sorted.len().is_multiple_of(2) {
        f64::midpoint(sorted[middle - 1], upper)
    } else {
        upper
    })
}

/// Compute a percentile from a pre-sorted slice using linear interpolation
///
/// # Arguments
/// * `sorted` - A pre-sorted (ascending) slice of f64 values
/// * `percentile` - The percentile to compute (0.0 to 100.0)
///
/// # Returns
/// The interpolated value at the given percentile, or 0.0 for empty slices
#[must_use]
pub fn compute_percentile(sorted: &[f64], percentile: f64) -> f64 {
    percentile_of(sorted.len(), percentile, |index| sorted[index])
}

/// [`compute_percentile`] of `count` sorted values, read by their place.
#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn percentile_of(count: usize, percentile: f64, at: impl Fn(usize) -> f64) -> f64 {
    let Some(last) = count.checked_sub(1) else {
        return 0.0;
    };
    let rank = (percentile / 100.0) * last as f64;
    let lower = (rank.floor() as usize).min(last);
    let (value, next) = (at(lower), at((lower + 1).min(last)));
    (rank - lower as f64).mul_add(next - value, value)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_median() {
        for (values, middle) in [
            (&[1.0, 3.0, 2.0, 5.0, 4.0][..], Some(3.0)),
            (&[1.0, 2.0, 4.0, 3.0], Some(2.5)),
            (&[42.0], Some(42.0)),
            (&[], None),
        ] {
            assert_eq!(median(values), middle, "{values:?}");
        }
    }

    #[test]
    fn test_compute_percentile_empty() {
        assert!((compute_percentile(&[], 50.0) - 0.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_compute_percentile_single() {
        assert!((compute_percentile(&[42.0], 50.0) - 42.0).abs() < f64::EPSILON);
        assert!((compute_percentile(&[42.0], 0.0) - 42.0).abs() < f64::EPSILON);
        assert!((compute_percentile(&[42.0], 100.0) - 42.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_compute_percentile_two_values() {
        let values = vec![10.0, 20.0];
        assert!((compute_percentile(&values, 0.0) - 10.0).abs() < f64::EPSILON);
        assert!((compute_percentile(&values, 50.0) - 15.0).abs() < f64::EPSILON);
        assert!((compute_percentile(&values, 100.0) - 20.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_compute_percentile_quartiles() {
        let values: Vec<f64> = (1..=100).map(f64::from).collect();
        let median = compute_percentile(&values, 50.0);
        let q1 = compute_percentile(&values, 25.0);
        let q3 = compute_percentile(&values, 75.0);

        assert!((median - 50.5).abs() < 0.01);
        assert!(q1 > 25.0 && q1 < 26.0);
        assert!(q3 > 75.0 && q3 < 76.0);
    }
}
