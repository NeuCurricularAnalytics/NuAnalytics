//! CLI command handlers and utilities for `NuAnalytics`.
//!
//! This module provides handlers for CLI subcommands and shared utilities.
//!
//! ## Command Handlers
//! - [`config`] - Configuration management
//! - [`degree`] - Degree program validation
//! - [`init`] - Scaffold a research project directory
//! - [`planner`] - Curriculum planning and CSV export
//! - [`mcp`] - MCP server for AI model integration (feature-gated)
//!
//! ## Utilities
//! - [`report`] - Report generation utilities (used by multiple commands)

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

/// `text` with every control character but the line break replaced. A degree or a database
/// row can hold any text, and a control character in it could move the cursor or recolour the
/// terminal. JSON escapes only some of them.
pub fn printable(text: &str) -> String {
    text.replace(|c: char| c.is_control() && c != '\n', "\u{fffd}")
}
