//! Planner module for curriculum planning and analysis

pub(crate) mod csv_format;
pub mod csv_parser;

pub use csv_parser::parse_curriculum_csv;
