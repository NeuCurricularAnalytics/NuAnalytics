//! CLI command handlers and utilities for `NuAnalytics`.
//!
//! This module provides handlers for CLI subcommands and shared utilities.
//!
//! ## Command Handlers
//! - [`config`] - Configuration management
//! - [`degree`] - Degree programs: validate, audit, analyze, convert
//! - [`init`] - Scaffold a research project directory
//! - [`planner`] - Curriculum CSVs: metrics and reports
//! - [`db`] - The database backend (feature-gated)
//! - [`cip`] - `db cip`, the confirmed CIP codes (feature-gated)
//! - [`mcp`] - MCP server for AI model integration (feature-gated)
//!
//! ## Shared by several commands
//! - [`report`] - The report of a curriculum CSV
//! - [`graduates`] - Who completes a program, for its report (feature-gated)

pub mod config;
pub mod degree;
pub mod init;
pub mod planner;
pub mod report;

#[cfg(feature = "mcp")]
pub mod mcp;

#[cfg(feature = "database")]
pub mod cip;
#[cfg(feature = "database")]
pub mod db;
#[cfg(feature = "database")]
pub mod graduates;

use nu_analytics::core::untrusted::is_steering;

/// `text` with every character replaced that steers a terminal, but the line break. A degree or a
/// database row can hold any text, and such a character in it could move the cursor or recolour
/// the terminal. JSON escapes only some of them.
pub fn printable(text: &str) -> String {
    text.replace(|c: char| is_steering(c) && c != '\n', "\u{fffd}")
}

/// [`printable`] for a name or an id, which has no line breaks: one in it would let a degree
/// write lines of its own into the output.
pub fn one_line(text: &str) -> String {
    text.replace(is_steering, "\u{fffd}")
}
