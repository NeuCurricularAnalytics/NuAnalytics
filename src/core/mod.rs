//! Core module for common functionality across all targets

pub mod config;
pub mod degree;
pub mod init_assets;
pub mod json;
pub mod metrics;
pub mod metrics_export;
pub mod models;
pub mod planner;
pub mod prerequisite_parser;
pub mod report;
pub mod statistics;

/// Text and paths that someone else may have written.
pub mod untrusted;

// Re-export degree module types for convenience
pub use degree::{
    load_degree_from_yaml, parse_degree_yaml, save_degree_to_yaml, serialize_degree_yaml,
    validate_degree_program, validate_degree_program_with_options, DegreeParseError, DegreeProgram,
    ValidationError, ValidationOptions, ValidationResult, ValidationWarning,
};

// Re-export statistics types for convenience
pub use statistics::{CalculationStrategy, DescriptiveStats, MeanStrategy, MedianStrategy};

// Database integration (feature-gated)
#[cfg(feature = "database")]
pub mod database;

/// Read-only query engines shared by the CLI and the MCP server.
#[cfg(feature = "database")]
pub mod query;

/// Returns the current version of the `NuAnalytics` crate
#[must_use]
pub const fn get_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

// The `logger` module moved to standalone crate; use `logger` directly.
