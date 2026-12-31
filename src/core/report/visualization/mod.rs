//! Visualization generation for curriculum graphs.
//!
//! Provides:
//! - [`CurriculumGraphSpec`] — canonical data format (the
//!   "intermediate format" between the analysis pipeline and the renderer).
//! - [`VanillaJsRenderer`] — converts a spec to self-contained HTML.
//! - [`MermaidGenerator`] — Mermaid flowchart syntax for Markdown reports.

pub mod curriculum_graph;
pub mod mermaid;
pub mod renderer;

pub use super::markup::escape_html;
pub use curriculum_graph::{
    spec_from_report_context, spec_from_scored_plan, CourseNode, CurriculumGraphSpec, EdgeType,
    GraphEdge, Overall, TermGroup,
};
pub use mermaid::MermaidGenerator;
pub(super) use renderer::complexity_level;
pub use renderer::VanillaJsRenderer;
