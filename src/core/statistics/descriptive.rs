//! Descriptive statistics for metrics aggregation
//!
//! Provides computation of standard descriptive statistics including
//! min, max, quartiles, mean, and standard deviation.

/// Descriptive statistics for a collection of values
///
/// All 0 for no values.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize)]
pub struct DescriptiveStats {
    /// Minimum value
    pub min: f64,
    /// First quartile (25th percentile)
    pub q1: f64,
    /// Median (50th percentile)
    pub median: f64,
    /// Third quartile (75th percentile)
    pub q3: f64,
    /// Maximum value
    pub max: f64,
    /// Arithmetic mean
    pub mean: f64,
    /// Standard deviation (population)
    pub std_dev: f64,
    /// Number of values
    pub count: usize,
}

impl DescriptiveStats {
    /// Compute descriptive statistics from a slice of values
    ///
    /// # Arguments
    /// * `values` - Slice of values to analyze
    ///
    /// # Returns
    /// `DescriptiveStats` with all computed measures
    #[must_use]
    #[allow(clippy::cast_precision_loss)]
    pub fn from_values(values: &[f64]) -> Self {
        if values.is_empty() {
            return Self::default();
        }

        let count = values.len();
        let mut sorted: Vec<f64> = values.to_vec();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));

        let min = sorted[0];
        let max = sorted[count - 1];
        let median = super::compute_percentile(&sorted, 50.0);
        let q1 = super::compute_percentile(&sorted, 25.0);
        let q3 = super::compute_percentile(&sorted, 75.0);

        let mean = values.iter().sum::<f64>() / count as f64;
        let variance = values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / count as f64;
        let std_dev = variance.sqrt();

        Self {
            min,
            q1,
            median,
            q3,
            max,
            mean,
            std_dev,
            count,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_descriptive_stats_basic() {
        let values = vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0];
        let stats = DescriptiveStats::from_values(&values);

        assert!((stats.min - 1.0).abs() < f64::EPSILON);
        assert!((stats.max - 10.0).abs() < f64::EPSILON);
        assert!((stats.mean - 5.5).abs() < f64::EPSILON);
        assert!((stats.median - 5.5).abs() < f64::EPSILON);
        assert_eq!(stats.count, 10);
    }

    #[test]
    fn test_descriptive_stats_quartiles() {
        // Using values 1-12 for clear quartile boundaries
        let values: Vec<f64> = (1..=12).map(f64::from).collect();
        let stats = DescriptiveStats::from_values(&values);

        // Q1 should be around 3.75, Q3 around 9.25
        assert!(stats.q1 > 3.0 && stats.q1 < 4.0);
        assert!(stats.q3 > 9.0 && stats.q3 < 10.0);
    }

    #[test]
    fn test_descriptive_stats_empty() {
        let values: Vec<f64> = vec![];
        let stats = DescriptiveStats::from_values(&values);

        assert_eq!(stats.count, 0);
        assert!((stats.min - 0.0).abs() < f64::EPSILON);
        assert!((stats.max - 0.0).abs() < f64::EPSILON);
    }

    #[test]
    fn test_descriptive_stats_single_value() {
        let values = vec![42.0];
        let stats = DescriptiveStats::from_values(&values);

        assert!((stats.min - 42.0).abs() < f64::EPSILON);
        assert!((stats.max - 42.0).abs() < f64::EPSILON);
        assert!((stats.median - 42.0).abs() < f64::EPSILON);
        assert!((stats.mean - 42.0).abs() < f64::EPSILON);
        assert!((stats.std_dev - 0.0).abs() < f64::EPSILON);
        assert_eq!(stats.count, 1);
    }

    #[test]
    fn test_std_dev() {
        // Values with known standard deviation
        let values = vec![2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0];
        let stats = DescriptiveStats::from_values(&values);

        // Population std dev should be 2.0
        assert!((stats.std_dev - 2.0).abs() < 0.001);
    }

    #[test]
    fn test_percentile_single_value() {
        // This tests the single-value branch in compute_percentile
        let values = vec![42.0];
        let stats = DescriptiveStats::from_values(&values);

        // All quartiles should equal the single value
        assert!((stats.q1 - 42.0).abs() < f64::EPSILON);
        assert!((stats.median - 42.0).abs() < f64::EPSILON);
        assert!((stats.q3 - 42.0).abs() < f64::EPSILON);
    }
}
