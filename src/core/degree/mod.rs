//! Degree module for loading and representing complete degree programs
//!
//! This module provides:
//! - YAML degree schema structures (`models`)
//! - YAML parsing functions (`yaml_parser`)
//! - Direct conversion to unified `Degree` and `Course` models for metrics/plans
//! - Plan generation for degree analysis
//! - Plan selection for identifying special plans (shortest, longest, etc.)
//! - Gen-ed tracking for cross-category course sharing
//!
//! # Example
//! ```no_run
//! use nu_analytics::core::degree::{load_degree_from_yaml, DegreeProgram};
//!
//! // Load from file
//! let program = load_degree_from_yaml("path/to/degree.yaml").unwrap();
//!
//! // Access metadata and process courses
//! println!("Program: {}", program.degree.name);
//! for (key, course) in program.courses {
//!     println!("{}: {}", key, course.name);
//! }
//! ```

pub mod analysis;
pub mod audit;
pub mod audit_score;
pub mod choice_space;
mod course_pattern;
pub mod course_reference;
mod credit_choices;
pub mod document_metrics;
pub mod fill_electives;
pub mod gen_ed_tracker;
pub mod group_choice;
pub mod json_parser;
pub mod landscape_convert;
pub mod normalize;
pub mod placeholder;
pub mod plan_dag;
pub mod plan_generator;
mod plan_order;
pub mod plan_selector;
pub mod plan_validation;
pub mod plan_variant;
mod prerequisite_depth;
pub mod requirement_resolver;
#[cfg(test)]
pub(crate) mod test_degrees;
pub mod trim;
pub mod validation;
pub mod yaml_parser;

// Re-export degree structure
pub use crate::core::models::degree::Degree;

// Re-export requirement-related types from unified models
pub use crate::core::models::degree::{
    CourseGroup, FromClause, Requirement, RequirementConstraints, RequirementOption,
    RequirementType,
};

// Re-export course credit range
pub use crate::core::models::course::CreditRange;

// Re-export the DegreeProgram structure (top-level degree container)
pub use crate::core::models::DegreeProgram;

pub use yaml_parser::{
    load_degree_from_yaml, parse_degree_yaml, save_degree_to_yaml, serialize_degree_yaml,
    DegreeParseError,
};

// JSON input/output (unified format) and ai-landscape conversion
pub use json_parser::{
    from_unified_value, load_degree_from_json, parse_degree_auto, parse_degree_json,
    parse_degree_json_with_warnings, save_degree_to_json, serialize_degree_json, to_unified_value,
    unified_value_to_string,
};
pub use landscape_convert::{
    convert_landscape, convert_landscape_str, extract_cluster_programs, ConversionResult,
    LandscapeProgram,
};

// Re-export course reference types
pub use course_reference::CourseReference;

// Re-export validation types
pub use validation::{
    validate_degree_program, validate_degree_program_with_options, ValidationError,
    ValidationOptions, ValidationResult, ValidationWarning,
};

// Re-export the shared per-plan DAG builder
pub use plan_dag::build_plan_dag;

// Re-export plan generation types
pub use choice_space::{Choice, ChoiceOption, ChoiceSpace, Selection};
pub use plan_generator::{
    default_seed_for_document, default_seed_for_program, is_placeholder_course,
    PlanGenerationStats, PlanGenerator, PlanGeneratorConfig, SamplingStrategy,
};
pub use plan_variant::PlanVariant;
pub use requirement_resolver::{RequirementResolver, ResolvedRequirement};

// Re-export plan selection types
pub use plan_selector::{
    PlanCategory, PlanScore, PlanSelector, PlanSelectorConfig, ScoredPlan, SelectedPlans,
};

// Re-export trim types
pub use trim::{trim_program, TrimOptions, TrimReport};

// Re-export plan validation types
pub use plan_validation::{
    PlanValidationError, PlanValidationResult, PlanValidationStats, PlanValidationWarning,
    PlanValidator, PlanValidatorConfig,
};

// Re-export gen-ed tracking types
pub use gen_ed_tracker::{GenEdSummary, GenEdTracker};

// Re-export normalize types
pub use normalize::{normalize_program, NormalizedCourse, NormalizedProgram};
