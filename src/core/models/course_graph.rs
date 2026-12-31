//! Course prerequisite graph
//!
//! This module provides a graph structure for representing course prerequisite
//! relationships. Unlike the DAG which is used for plan validation, this graph
//! represents all courses in a degree program and their prerequisite chains.
//!
//! # Key Features
//! - Builds graph from all courses in a `DegreeProgram`
//! - Handles circular prerequisites (detected and reported)
//! - Tracks both required (AND) and optional (OR) prerequisites
//! - Computes full prerequisite chains for any course

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use super::Course;
use crate::core::models::DegreeProgram;
use crate::core::prerequisite_parser;

// ============================================================================
// Helper Functions - Common operations used throughout the module
// ============================================================================

/// Check if an edge is a true prerequisite (not a corequisite)
///
/// Corequisites are taken concurrently and don't count for prerequisite chains.
#[inline]
fn is_true_prerequisite(edge: &PrerequisiteEdge) -> bool {
    edge.prereq_type != PrerequisiteType::Corequisite
        && edge.prereq_type != PrerequisiteType::StrictCorequisite
}

/// Filter prerequisite edges to only include true prerequisites (exclude corequisites)
fn filter_true_prerequisites(edges: &[PrerequisiteEdge]) -> Vec<&PrerequisiteEdge> {
    edges.iter().filter(|e| is_true_prerequisite(e)).collect()
}

/// Deduplicate a vector while preserving insertion order
///
/// Returns the same vector with duplicates removed, keeping the first occurrence.
fn deduplicate_preserving_order(items: &mut Vec<String>) {
    let mut seen = HashSet::new();
    items.retain(|c| seen.insert(c.clone()));
}

/// Collect direct required prerequisites from edges, merged with sibling context
///
/// Used for passing sibling context to recursive chain building.
fn collect_direct_required_prereqs(
    prereq_edges: &[&PrerequisiteEdge],
    sibling_required: &HashSet<String>,
) -> HashSet<String> {
    let mut direct_required: HashSet<String> = sibling_required.clone();
    for edge in prereq_edges {
        if edge.prereq_type == PrerequisiteType::Required {
            direct_required.insert(edge.prerequisite.clone());
        }
    }
    direct_required
}

/// Represents a prerequisite relationship type
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PrerequisiteType {
    /// Required prerequisite (must be taken)
    Required,
    /// Optional prerequisite (one of several choices)
    Optional,
    /// Corequisite (must be taken concurrently or before)
    Corequisite,
    /// Strict corequisite (must be taken concurrently)
    StrictCorequisite,
}

/// An edge in the course graph representing a prerequisite relationship
#[derive(Debug, Clone)]
pub struct PrerequisiteEdge {
    /// The prerequisite course key
    pub prerequisite: String,
    /// Type of prerequisite relationship
    pub prereq_type: PrerequisiteType,
    /// If optional, which OR-group does this belong to (same group = alternatives)
    pub or_group: Option<usize>,
}

/// OR-groups by id — each a list of (course key, chain) — **ordered**: each group's choice feeds the next (a course picked for one
/// group counts as already required for the rest), so a hash-ordered walk resolved the same
/// prerequisites differently from one process to the next.
type OrGroupsMap = BTreeMap<usize, Vec<(String, PrerequisiteChain)>>;

/// Result type for structured chain edge processing: (required branches, OR-groups)
type StructuredChainEdgeResult = (Vec<Vec<String>>, OrGroupsMap);

/// Represents a structured prerequisite chain with parallel branches
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrerequisiteChain {
    /// Parallel branches that must all be satisfied (AND relationship)
    /// Each branch is an ordered list from leaf to immediate prereq
    pub branches: Vec<Vec<String>>,
    /// Total unique courses in the chain
    pub total_courses: usize,
}

impl PrerequisiteChain {
    /// Create an empty prerequisite chain (no prerequisites)
    #[must_use]
    pub const fn empty() -> Self {
        Self {
            branches: Vec::new(),
            total_courses: 0,
        }
    }

    /// Format the chain for display in a readable format
    ///
    /// Shows parallel branches (AND requirements) wrapped in parentheses and
    /// separated by " & ". Each branch shows courses in dependency order
    /// connected by " → ".
    ///
    /// Example: `(MATH117 → MATH118) & (CS150B → CS165)`
    #[must_use]
    pub fn format(&self) -> String {
        if self.branches.is_empty() {
            return String::from("(none)");
        }

        // Filter out empty branches and format each
        let formatted: Vec<String> = self
            .branches
            .iter()
            .filter(|b| !b.is_empty())
            .map(|branch| {
                if branch.len() == 1 {
                    branch[0].clone()
                } else {
                    format!("({})", branch.join(" → "))
                }
            })
            .collect();

        if formatted.is_empty() {
            return String::from("(none)");
        }

        formatted.join(" & ")
    }

    /// Get the lengths of each branch
    ///
    /// Returns a vector of branch lengths for display purposes.
    #[must_use]
    pub fn branch_lengths(&self) -> Vec<usize> {
        self.branches.iter().map(Vec::len).collect()
    }

    /// Format branch lengths for display
    ///
    /// Returns a string like "3, 2" for two branches with 3 and 2 courses.
    #[must_use]
    pub fn format_lengths(&self) -> String {
        let lengths = self.branch_lengths();
        if lengths.is_empty() {
            return String::from("0");
        }
        if lengths.len() == 1 {
            return lengths[0].to_string();
        }
        lengths
            .iter()
            .map(std::string::ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// Get all unique courses in topologically sorted order
    #[must_use]
    pub fn sorted_courses(&self) -> Vec<String> {
        let mut all: Vec<String> = self.branches.iter().flatten().cloned().collect();
        // Deduplicate while preserving order (first occurrence wins)
        let mut seen = HashSet::new();
        all.retain(|c| seen.insert(c.clone()));
        all
    }
}

/// A node in the course graph
#[derive(Debug, Clone)]
pub struct CourseNode {
    /// Course key (e.g., "CS2510")
    pub key: String,
    /// Reference to the course data (if available in the degree)
    pub has_course_data: bool,
    /// Incoming edges (prerequisites of this course) - flat list for graph traversal
    pub prerequisites: Vec<PrerequisiteEdge>,
    /// Prerequisite paths in DNF form (OR of ANDs)
    /// Each inner Vec represents a valid path (all courses in the path must be taken)
    /// Outer Vec represents alternatives (any one path satisfies the requirement)
    /// Empty means no prerequisites
    pub prerequisite_paths: Vec<Vec<String>>,
    /// The branches of each OR-group that has an alternative of more than one course — the
    /// courses each alternative needs — keyed by the group id its edges carry. A group not
    /// listed has only single-course alternatives, which its edges express completely; a
    /// listed one is resolved per plan by branch; a plan that completes no branch falls
    /// back to one member (`plan_dag::build_plan_dag`).
    pub or_branches: prerequisite_parser::OrBranches,
    /// Outgoing edges (courses that require this course)
    pub dependents: Vec<String>,
    /// Credit hours (copied from course for convenience)
    pub credits: f32,
    /// Course title (copied from course for convenience)
    pub title: String,
    /// Raw prerequisite expression (for display/debugging)
    pub prerequisites_raw: Option<String>,
}

impl CourseNode {
    /// Create a new course node
    fn new(key: String, course: Option<&Course>) -> Self {
        Self {
            key,
            has_course_data: course.is_some(),
            prerequisites: Vec::new(),
            prerequisite_paths: Vec::new(),
            or_branches: BTreeMap::new(),
            dependents: Vec::new(),
            credits: course.map_or(0.0, |c| c.credit_hours),
            title: course.map_or_else(String::new, |c| c.name.clone()),
            prerequisites_raw: course.and_then(|c| c.prerequisites_raw.clone()),
        }
    }

    /// Check if this course has any required prerequisites
    #[must_use]
    pub fn has_required_prerequisites(&self) -> bool {
        self.prerequisites
            .iter()
            .any(|e| e.prereq_type == PrerequisiteType::Required)
    }

    /// Get all required prerequisites
    #[must_use]
    pub fn required_prerequisites(&self) -> Vec<&str> {
        self.prerequisites
            .iter()
            .filter(|e| e.prereq_type == PrerequisiteType::Required)
            .map(|e| e.prerequisite.as_str())
            .collect()
    }

    /// The branches of OR-group `group` — the courses each alternative needs — when one of
    /// them needs more than one course; `None` when its alternatives are single courses.
    #[must_use]
    pub fn or_group_branches(&self, group: usize) -> Option<&[Vec<String>]> {
        self.or_branches.get(&group).map(Vec::as_slice)
    }

    /// Get all optional prerequisites grouped by OR-group
    #[must_use]
    pub fn optional_prerequisite_groups(&self) -> HashMap<usize, Vec<&str>> {
        let mut groups: HashMap<usize, Vec<&str>> = HashMap::new();
        for edge in &self.prerequisites {
            if edge.prereq_type == PrerequisiteType::Optional {
                if let Some(group) = edge.or_group {
                    groups.entry(group).or_default().push(&edge.prerequisite);
                }
            }
        }
        groups
    }

    /// Get all corequisites
    #[must_use]
    pub fn corequisites(&self) -> Vec<&str> {
        self.prerequisites
            .iter()
            .filter(|e| {
                e.prereq_type == PrerequisiteType::Corequisite
                    || e.prereq_type == PrerequisiteType::StrictCorequisite
            })
            .map(|e| e.prerequisite.as_str())
            .collect()
    }

    /// Format prerequisite paths for display
    /// Returns a string representation like "(A & B) | C" or "A & B"
    #[must_use]
    pub fn format_prerequisite_paths(&self) -> String {
        if self.prerequisite_paths.is_empty() {
            return String::new();
        }

        let path_strs: Vec<String> = self
            .prerequisite_paths
            .iter()
            .map(|path| {
                if path.len() == 1 {
                    path[0].clone()
                } else {
                    format!("({})", path.join(" & "))
                }
            })
            .collect();

        if path_strs.len() == 1 {
            // Single path - don't need outer parens for AND
            if self.prerequisite_paths[0].len() == 1 {
                path_strs[0].clone()
            } else {
                // Multiple courses in single path - show without outer parens
                self.prerequisite_paths[0].join(" & ")
            }
        } else {
            path_strs.join(" | ")
        }
    }
}

/// Result of building a course graph
#[derive(Debug, Clone)]
pub struct CourseGraphResult {
    /// The built graph
    pub graph: CourseGraph,
    /// Any circular dependencies detected (each Vec is a cycle)
    pub cycles: Vec<Vec<String>>,
    /// Courses referenced as prerequisites but not defined in the degree
    pub missing_courses: Vec<String>,
}

impl CourseGraphResult {
    /// The graph with its cycles broken, and the `(course, prerequisite)` edges removed to
    /// break them — none, and the graph untouched, when it had no cycles.
    #[must_use]
    pub fn into_acyclic(mut self) -> (CourseGraph, Vec<(String, String)>) {
        let removed = if self.cycles.is_empty() {
            Vec::new()
        } else {
            self.graph.break_cycles(&self.cycles)
        };
        (self.graph, removed)
    }
}

/// A graph of courses and their prerequisite relationships
#[derive(Debug, Clone, Default)]
pub struct CourseGraph {
    /// All nodes in the graph, keyed by course key
    nodes: HashMap<String, CourseNode>,
    /// Cached topological order (if no cycles), from leaves to roots
    topo_order: Option<Vec<String>>,
}

/// A search through prerequisites: where it is, and what it has found.
struct Walk<T> {
    /// The courses on the way here.
    visiting: HashSet<String>,
    /// How often the way led back to one of them.
    cycles_met: usize,
    /// How many courses were worked out.
    steps: usize,
    /// The answers that do not depend on the way.
    known: HashMap<String, Option<T>>,
    /// Works every answer out again, to compare with.
    #[cfg(test)]
    keeps_nothing: bool,
}

#[cfg(test)]
impl<T> Walk<T> {
    fn that_keeps_nothing() -> Self {
        Self {
            keeps_nothing: true,
            ..Self::default()
        }
    }
}

impl<T> Default for Walk<T> {
    fn default() -> Self {
        Self {
            visiting: HashSet::new(),
            cycles_met: 0,
            steps: 0,
            known: HashMap::new(),
            #[cfg(test)]
            keeps_nothing: false,
        }
    }
}

/// A search whose answer for a course depends on the way to it, so that none can be kept.
#[derive(Default)]
struct StructuredWalk {
    /// The courses on the way here.
    visiting: HashSet<String>,
    /// The work done: the courses looked at, and those in the chains made of them.
    steps: usize,
    /// How much may be done.
    most: usize,
}

/// The most work of a [`StructuredWalk`]. Most real ones take some hundreds of steps, and the
/// longest 31,000.
const MOST_STRUCTURED_STEPS: usize = 100_000;

/// The courses a [`Walk`] works out before it keeps every answer, those a cycle was met for too.
/// Such an answer may not be the shortest, but there can be more ways around a tangle of cycles
/// than anyone can walk. A search in a real degree works out 49 courses at most.
const MOST_STEPS_AROUND_CYCLES: usize = 10_000;

impl CourseGraph {
    /// Build a course graph from a degree program
    ///
    /// This creates a graph of all courses and their prerequisite relationships.
    /// Courses referenced as prerequisites but not defined in the degree are
    /// included as nodes but flagged as missing.
    ///
    /// # Arguments
    /// * `program` - The degree program to build the graph from
    ///
    /// # Returns
    /// A `CourseGraphResult` containing the graph, any detected cycles, and missing courses
    #[must_use]
    pub fn from_degree_program(program: &DegreeProgram) -> CourseGraphResult {
        let mut graph = Self {
            nodes: HashMap::new(),
            topo_order: None,
        };
        let mut missing_courses = HashSet::new();

        // Build graph in multiple passes
        build_initial_nodes(&mut graph, program);
        add_prerequisites(&mut graph, program, &mut missing_courses);
        add_corequisites(&mut graph, program, &mut missing_courses);
        add_missing_nodes(&mut graph, &missing_courses);
        build_reverse_edges(&mut graph);

        // Detect cycles and compute topological order
        let cycles = graph.detect_cycles();
        if cycles.is_empty() {
            graph.topo_order = Some(graph.compute_topological_order());
        }

        CourseGraphResult {
            graph,
            cycles,
            missing_courses: missing_courses.into_iter().collect(),
        }
    }

    /// Break cycles in the graph by removing edges
    ///
    /// When cycles exist (often due to OR-prerequisites creating circular paths), this
    /// method removes one edge from each to create a valid DAG. Prefers removing optional
    /// (OR-group) edges over required edges.
    ///
    /// Cycles can overlap. One that an earlier removal already broke loses nothing more,
    /// and one the first search passed over is found by searching again: `detect_cycles`
    /// visits each course once, so it does not see every way round.
    ///
    /// # Arguments
    /// * `cycles` - The cycles detected in the graph
    ///
    /// # Returns
    /// A vector of edges that were removed: (course, prerequisite)
    pub fn break_cycles(&mut self, cycles: &[Vec<String>]) -> Vec<(String, String)> {
        let mut removed_edges = Vec::new();
        let mut remaining = cycles.to_vec();
        loop {
            let removed_before = removed_edges.len();
            for cycle in &remaining {
                if !self.is_closed(cycle) {
                    continue;
                }
                if let Some((course, prereq)) = self.find_best_edge_to_break(cycle) {
                    self.remove_edge(&course, &prereq);
                    removed_edges.push((course, prereq));
                }
            }
            remaining = self.detect_cycles();
            if remaining.is_empty() || removed_edges.len() == removed_before {
                break;
            }
        }

        // Recompute topological order after breaking cycles
        if remaining.is_empty() {
            self.topo_order = Some(self.compute_topological_order());
        }

        removed_edges
    }

    /// Whether every edge of `cycle`, a path ending where it starts, is still in the graph.
    fn is_closed(&self, cycle: &[String]) -> bool {
        cycle.len() > 1
            && cycle
                .windows(2)
                .all(|edge| self.is_true_prerequisite_of(&edge[1], &edge[0]))
    }

    /// Remove `prereq` from what `course` needs.
    fn remove_edge(&mut self, course: &str, prereq: &str) {
        if let Some(node) = self.nodes.get_mut(course) {
            node.prerequisites.retain(|e| e.prerequisite != prereq);
            // An alternative needing the removed prerequisite can no longer be taken; a
            // group left with none falls back to its remaining edges.
            for branches in node.or_branches.values_mut() {
                branches.retain(|branch| !branch.iter().any(|c| c == prereq));
            }
            node.or_branches.retain(|_, branches| !branches.is_empty());
        }
        if let Some(prereq_node) = self.nodes.get_mut(prereq) {
            prereq_node.dependents.retain(|d| d != course);
        }
    }

    /// Find the best edge to remove from a cycle
    ///
    /// Prefers optional (OR-group) edges over required edges.
    /// Within a cycle A → B → C → A, we look at edges (A,B), (B,C), (C,A).
    fn find_best_edge_to_break(&self, cycle: &[String]) -> Option<(String, String)> {
        // Build list of edges in the cycle with their "removability" score
        // Higher score = more preferable to remove
        let mut edges: Vec<(String, String, i32)> = Vec::new();

        for i in 0..cycle.len() - 1 {
            let course = &cycle[i];
            let prereq = &cycle[i + 1];

            if let Some(node) = self.nodes.get(course) {
                for edge in &node.prerequisites {
                    if &edge.prerequisite == prereq {
                        // Score: optional edges are preferred (higher score)
                        let score = match edge.prereq_type {
                            PrerequisiteType::Optional => 10,
                            PrerequisiteType::Required => 1,
                            PrerequisiteType::Corequisite | PrerequisiteType::StrictCorequisite => {
                                0
                            } // Don't break coreqs
                        };
                        if score > 0 {
                            edges.push((course.clone(), prereq.clone(), score));
                        }
                    }
                }
            }
        }

        // Return edge with highest score
        edges
            .into_iter()
            .max_by_key(|(_, _, score)| *score)
            .map(|(course, prereq, _)| (course, prereq))
    }

    /// Build a graph from nodes directly, for tests elsewhere in the crate.
    ///
    /// `from_degree_program` needs a whole `DegreeProgram`, which is far more than a unit
    /// test of graph traversal should have to construct. It also runs
    /// `build_reverse_edges`, so this does too — a graph whose `dependents` were empty
    /// would let a test pass against an index production always populates. Parity stops
    /// there: `detect_cycles` and `compute_topological_order` are not run, so `topo_order`
    /// stays `None`. Crate-visible and `#[cfg(test)]`-only; production code builds graphs
    /// from a degree.
    #[cfg(test)]
    pub(crate) fn from_nodes(nodes: Vec<CourseNode>) -> Self {
        let mut graph = Self::default();
        for node in nodes {
            graph.nodes.insert(node.key.clone(), node);
        }
        build_reverse_edges(&mut graph);
        graph
    }

    /// Get a course node by key
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&CourseNode> {
        self.nodes.get(key)
    }

    /// Get all course keys in the graph
    #[must_use]
    pub fn course_keys(&self) -> Vec<&str> {
        self.nodes.keys().map(String::as_str).collect()
    }

    /// Get the number of courses in the graph
    #[must_use]
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Check if the graph is empty
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Check if the graph has cycles
    #[must_use]
    pub const fn has_cycles(&self) -> bool {
        self.topo_order.is_none()
    }

    /// Get the topological order (if no cycles)
    ///
    /// Returns courses in order from leaves (no prerequisites) to roots (no dependents)
    #[must_use]
    pub fn topological_order(&self) -> Option<&[String]> {
        self.topo_order.as_deref()
    }

    /// Get all courses that have no prerequisites (entry points)
    #[must_use]
    pub fn leaf_courses(&self) -> Vec<&str> {
        self.nodes
            .iter()
            .filter(|(_, node)| node.prerequisites.is_empty())
            .map(|(key, _)| key.as_str())
            .collect()
    }

    /// Get all courses that no other course depends on (terminal courses)
    #[must_use]
    pub fn terminal_courses(&self) -> Vec<&str> {
        self.nodes
            .iter()
            .filter(|(_, node)| node.dependents.is_empty())
            .map(|(key, _)| key.as_str())
            .collect()
    }

    /// Get the full prerequisite chain for a course (all transitive prerequisites)
    ///
    /// This returns all courses that must be taken before the given course,
    /// following all prerequisite relationships transitively.
    ///
    /// # Arguments
    /// * `course_key` - The course to get prerequisites for
    /// * `include_optional` - Whether to include optional prerequisites
    ///
    /// # Returns
    /// A set of all prerequisite course keys, or None if the course doesn't exist
    #[must_use]
    pub fn prerequisite_chain(
        &self,
        course_key: &str,
        include_optional: bool,
    ) -> Option<HashSet<String>> {
        let node = self.nodes.get(course_key)?;
        let mut chain = HashSet::new();
        let mut visited = HashSet::new();
        let mut queue = VecDeque::new();

        // Start with direct prerequisites
        for edge in &node.prerequisites {
            if include_optional || edge.prereq_type == PrerequisiteType::Required {
                queue.push_back(edge.prerequisite.clone());
            }
        }

        // BFS to collect all transitive prerequisites
        while let Some(prereq) = queue.pop_front() {
            if visited.contains(&prereq) {
                continue;
            }
            visited.insert(prereq.clone());
            chain.insert(prereq.clone());

            if let Some(prereq_node) = self.nodes.get(&prereq) {
                for edge in &prereq_node.prerequisites {
                    if (include_optional || edge.prereq_type == PrerequisiteType::Required)
                        && !visited.contains(&edge.prerequisite)
                    {
                        queue.push_back(edge.prerequisite.clone());
                    }
                }
            }
        }

        Some(chain)
    }

    /// Get the minimum prerequisite chain depth for a course
    ///
    /// This considers OR groups and finds the shortest path through prerequisites.
    /// For courses with multiple prerequisite options (A | B), it takes the minimum.
    /// For courses with required prerequisites (A & B), it takes the maximum of the group.
    ///
    /// # Arguments
    /// * `course_key` - The course to get the chain depth for
    ///
    /// # Returns
    /// The minimum chain depth, or None if the course doesn't exist or has cycles
    #[must_use]
    pub fn min_prerequisite_depth(&self, course_key: &str) -> Option<usize> {
        self.min_depth_recursive(course_key, &mut Walk::default())
    }

    /// [`Self::min_prerequisite_depth`] of several courses, whose ways are searched once for all.
    pub fn min_prerequisite_depths<'a>(
        &self,
        courses: impl IntoIterator<Item = &'a String>,
    ) -> Vec<Option<usize>> {
        let mut walk = Walk::default();
        let courses = courses.into_iter();
        courses
            .map(|course| self.min_depth_recursive(course, &mut walk))
            .collect()
    }

    /// Recursive helper for minimum depth calculation
    ///
    /// Uses cycle detection to compute minimum depth through prerequisites.
    fn min_depth_recursive(&self, course_key: &str, walk: &mut Walk<usize>) -> Option<usize> {
        // Base case: no prerequisites
        self.walk_course(
            course_key,
            walk,
            || 0,
            |edges, _, walk| self.calculate_min_depth_from_edges(edges, walk),
        )
    }

    /// The answer for one course of a search through prerequisites: `empty` for a course without
    /// any, else `search` over its edges. `None` where the way leads back to a course it came
    /// through, or to one that is not there.
    ///
    /// An answer is worked out once for each course, or a search would walk every way to it, of
    /// which twenty terms of two alternatives have a million. One that a cycle was met for is
    /// only right on the way it was met on, and is not kept (see [`MOST_STEPS_AROUND_CYCLES`]).
    fn walk_course<T: Clone>(
        &self,
        course_key: &str,
        walk: &mut Walk<T>,
        empty: impl FnOnce() -> T,
        search: impl FnOnce(
            &[&PrerequisiteEdge],
            &prerequisite_parser::OrBranches,
            &mut Walk<T>,
        ) -> Option<T>,
    ) -> Option<T> {
        if walk.visiting.contains(course_key) {
            walk.cycles_met += 1;
            return None;
        }
        if let Some(known) = walk.known.get(course_key) {
            return known.clone();
        }
        let node = self.nodes.get(course_key)?;
        let prereq_edges = filter_true_prerequisites(&node.prerequisites);
        if prereq_edges.is_empty() {
            return Some(empty());
        }

        let cycles_before = walk.cycles_met;
        walk.steps += 1;
        walk.visiting.insert(course_key.to_string());
        let answer = search(&prereq_edges, &node.or_branches, walk);
        walk.visiting.remove(course_key);
        if walk.cycles_met == cycles_before || walk.steps > MOST_STEPS_AROUND_CYCLES {
            walk.known.insert(course_key.to_string(), answer.clone());
        }
        #[cfg(test)]
        if walk.keeps_nothing {
            walk.known.clear();
        }
        answer
    }

    /// Calculate minimum depth from prerequisite edges
    ///
    /// Groups edges by type and computes:
    /// - Required: max depth (all must be satisfied)
    /// - OR-groups: min depth per group (only one needed), summed
    fn calculate_min_depth_from_edges(
        &self,
        prereq_edges: &[&PrerequisiteEdge],
        walk: &mut Walk<usize>,
    ) -> Option<usize> {
        let mut required_depths = Vec::new();
        let mut or_group_depths: HashMap<usize, Vec<usize>> = HashMap::new();

        for edge in prereq_edges {
            let prereq_depth = self.min_depth_recursive(&edge.prerequisite, walk)?;

            match edge.prereq_type {
                PrerequisiteType::Required => {
                    required_depths.push(prereq_depth);
                }
                PrerequisiteType::Optional => {
                    if let Some(group) = edge.or_group {
                        or_group_depths.entry(group).or_default().push(prereq_depth);
                    }
                }
                _ => {} // Skip corequisites (already filtered, but be safe)
            }
        }

        // Calculate total depth:
        // - For required: take max (all must be satisfied)
        // - For each OR-group: take min (only one needed)
        let required_max = required_depths.into_iter().max().unwrap_or(0);
        let or_groups_contribution: usize = or_group_depths
            .values()
            .filter_map(|depths| depths.iter().min().copied())
            .sum();

        Some(1 + required_max + or_groups_contribution)
    }

    /// Get the minimum prerequisite chain for a course (shortest path through OR alternatives)
    ///
    /// When choosing between OR alternatives, prefers courses with the same subject code.
    /// For example, CS312 with prereqs (CIS340 | CS165) will prefer CS165 since it shares
    /// the CS subject.
    ///
    /// Returns a list of courses in the minimum chain, or None if course doesn't exist
    #[must_use]
    pub fn min_prerequisite_chain(&self, course_key: &str) -> Option<Vec<String>> {
        self.min_prerequisite_chain_with_context(course_key, &HashSet::new())
    }

    /// Get minimum prerequisite chain for a course, preferring courses already in a plan
    ///
    /// This is context-aware: when choosing between OR alternatives, it prefers:
    /// 1. Courses already in the provided `plan_courses` set
    /// 2. Courses with the same subject code
    /// 3. Shortest chain length
    ///
    /// This prevents adding redundant prerequisites when a suitable one already exists.
    #[must_use]
    pub fn min_prerequisite_chain_with_context(
        &self,
        course_key: &str,
        plan_courses: &HashSet<String>,
    ) -> Option<Vec<String>> {
        self.min_prerequisite_chain_with_exclusions(course_key, plan_courses, &HashSet::new())
    }

    /// Get minimum prerequisite chain with both context and exclusions
    ///
    /// Similar to `min_prerequisite_chain_with_context` but also avoids courses
    /// in the exclusion set when choosing between OR alternatives.
    ///
    /// # Arguments
    /// * `course_key` - The course to find prerequisites for
    /// * `plan_courses` - Courses already in the plan (preferred)
    /// * `exclude_courses` - Courses to avoid selecting as prerequisites
    #[must_use]
    pub fn min_prerequisite_chain_with_exclusions(
        &self,
        course_key: &str,
        plan_courses: &HashSet<String>,
        exclude_courses: &HashSet<String>,
    ) -> Option<Vec<String>> {
        let subject = extract_subject(course_key);
        self.min_chain_recursive_with_exclusions(
            course_key,
            subject.as_deref(),
            plan_courses,
            exclude_courses,
            &mut Walk::default(),
        )
    }

    /// Recursive helper for building minimum chain with exclusions
    ///
    /// Uses cycle detection, prefers courses already in the plan,
    /// and avoids excluded courses when choosing OR alternatives.
    fn min_chain_recursive_with_exclusions(
        &self,
        course_key: &str,
        preferred_subject: Option<&str>,
        plan_courses: &HashSet<String>,
        exclude_courses: &HashSet<String>,
        walk: &mut Walk<Vec<String>>,
    ) -> Option<Vec<String>> {
        self.walk_course(course_key, walk, Vec::new, |edges, or_branches, walk| {
            self.collect_min_chain_from_edges_with_exclusions(
                edges,
                or_branches,
                preferred_subject,
                plan_courses,
                exclude_courses,
                walk,
            )
        })
    }

    /// Collect minimum chain from prerequisite edges with exclusions
    ///
    /// Separates required and optional prerequisites, processes each group,
    /// and combines results. For OR groups, prefers courses already in plan
    /// and avoids excluded courses.
    fn collect_min_chain_from_edges_with_exclusions(
        &self,
        prereq_edges: &[&PrerequisiteEdge],
        or_branches: &prerequisite_parser::OrBranches,
        preferred_subject: Option<&str>,
        plan_courses: &HashSet<String>,
        exclude_courses: &HashSet<String>,
        walk: &mut Walk<Vec<String>>,
    ) -> Option<Vec<String>> {
        let mut result_chain = Vec::new();
        // Ordered, so groups resolve in the same order in every process: each chosen chain
        // joins `result_chain`, which the caller then expands in order and whose courses
        // later choices prefer.
        let mut or_groups: BTreeMap<usize, Vec<(String, Vec<String>)>> = BTreeMap::new();

        // Process each edge by type. A chain is computed only where it is used: not for a
        // member of a multi-course group, whose branches are costed below.
        for edge in prereq_edges {
            let chain_of = |walk: &mut Walk<Vec<String>>| {
                self.min_chain_recursive_with_exclusions(
                    &edge.prerequisite,
                    preferred_subject,
                    plan_courses,
                    exclude_courses,
                    walk,
                )
            };

            match edge.prereq_type {
                PrerequisiteType::Required => {
                    // Required prereqs must succeed - if cycle, we fail
                    let chain = chain_of(walk)?;
                    result_chain.push(edge.prerequisite.clone());
                    result_chain.extend(chain);
                }
                PrerequisiteType::Optional => {
                    // Optional prereqs - skip if cycle, try alternatives. A group with
                    // multi-course branches is resolved by branch below, not by member.
                    if let Some(group) = edge.or_group.filter(|g| !or_branches.contains_key(g)) {
                        if let Some(chain) = chain_of(walk) {
                            or_groups
                                .entry(group)
                                .or_default()
                                .push((edge.prerequisite.clone(), chain));
                        }
                    }
                }
                _ => {}
            }
        }

        let mut branch_groups = self.branch_options(
            prereq_edges,
            or_branches,
            preferred_subject,
            plan_courses,
            exclude_courses,
            walk,
        );

        // Select best option from each OR-group, in group order, preferring courses in plan
        // and avoiding excluded courses
        let groups: std::collections::BTreeSet<usize> = or_groups
            .keys()
            .chain(branch_groups.keys())
            .copied()
            .collect();
        for group in groups {
            if let Some(options) = branch_groups.remove(&group) {
                if options.is_empty() {
                    return None; // Every branch of this OR-group led to a cycle
                }
                if let Some((branch, chain)) = select_best_branch_with_exclusions(
                    options,
                    preferred_subject,
                    plan_courses,
                    exclude_courses,
                ) {
                    result_chain.extend(branch);
                    result_chain.extend(chain);
                }
                continue;
            }
            let Some(options) = or_groups.remove(&group) else {
                continue;
            };
            if options.is_empty() {
                return None; // All options in this OR-group led to cycles
            }
            if let Some((best_prereq, best_chain)) = select_best_prerequisite_option_with_exclusions(
                options,
                preferred_subject,
                plan_courses,
                exclude_courses,
            ) {
                result_chain.push(best_prereq);
                result_chain.extend(best_chain);
            }
        }

        deduplicate_preserving_order(&mut result_chain);
        Some(result_chain)
    }

    /// The options of each OR-group with multi-course branches: every branch whose each
    /// course has a chain, carrying its courses and their chains. Only groups the course
    /// still has edges for — a cycle-broken edge takes its branches with it.
    fn branch_options(
        &self,
        prereq_edges: &[&PrerequisiteEdge],
        or_branches: &prerequisite_parser::OrBranches,
        preferred_subject: Option<&str>,
        plan_courses: &HashSet<String>,
        exclude_courses: &HashSet<String>,
        walk: &mut Walk<Vec<String>>,
    ) -> BTreeMap<usize, Vec<BranchOption>> {
        let mut branch_groups: BTreeMap<usize, Vec<BranchOption>> = BTreeMap::new();
        for (group, branches) in or_branches {
            if !prereq_edges.iter().any(|e| e.or_group == Some(*group)) {
                continue;
            }
            let options = branch_groups.entry(*group).or_default();
            for branch in branches {
                let mut chain = Vec::new();
                let complete = branch.iter().all(|course| {
                    self.min_chain_recursive_with_exclusions(
                        course,
                        preferred_subject,
                        plan_courses,
                        exclude_courses,
                        walk,
                    )
                    .map(|c| chain.extend(c))
                    .is_some()
                });
                if complete {
                    options.push((branch.clone(), chain));
                }
            }
        }
        branch_groups
    }

    /// Get a structured prerequisite chain showing parallel branches
    ///
    /// This method returns a `PrerequisiteChain` that properly represents:
    /// - Parallel branches (AND requirements) as separate lists
    /// - Each branch ordered from leaf (no prereqs) to immediate prereq
    /// - Overlapping courses deduplicated across branches
    ///
    /// When choosing between OR alternatives:
    /// 1. Prefers courses with same subject code
    /// 2. Prefers courses that overlap with other required branches
    /// 3. Picks shortest chain among remaining options
    #[must_use]
    pub fn structured_prerequisite_chain(&self, course_key: &str) -> Option<PrerequisiteChain> {
        self.structured_prerequisite_chain_within(course_key, &mut { MOST_STRUCTURED_STEPS })
    }

    /// [`Self::structured_prerequisite_chain`] for one of many courses, which share the work that
    /// may be done: each takes what it needs off `steps_left`. A course that needs more than is
    /// left, or than one course may take, has its shortest chain as one branch.
    #[must_use]
    pub fn structured_prerequisite_chain_within(
        &self,
        course_key: &str,
        steps_left: &mut usize,
    ) -> Option<PrerequisiteChain> {
        let subject = extract_subject(course_key);
        let most = MOST_STRUCTURED_STEPS.min(*steps_left);
        let mut walk = StructuredWalk {
            most,
            ..StructuredWalk::default()
        };
        let chain =
            self.build_structured_chain(course_key, subject.as_deref(), &mut walk, &HashSet::new());
        if walk.steps <= most {
            *steps_left -= walk.steps;
            return chain;
        }
        // Too many ways to look at each: the shortest chain, as one branch.
        let mut shortest = Walk::default();
        let chain = self.min_chain_recursive_with_exclusions(
            course_key,
            subject.as_deref(),
            &HashSet::new(),
            &HashSet::new(),
            &mut shortest,
        );
        *steps_left = steps_left.saturating_sub(walk.steps + shortest.steps);
        let chain = chain?;
        Some(PrerequisiteChain {
            total_courses: chain.len(),
            branches: vec![chain.into_iter().rev().collect()],
        })
    }

    /// Build a structured chain recursively
    ///
    /// # Arguments
    /// * `course_key` - The course to build chain for
    /// * `preferred_subject` - Subject to prefer in OR choices
    /// * `walk` - Courses currently being visited (for cycle detection), and the work done
    /// * `sibling_required` - Courses that are siblings (AND requirements at same level)
    fn build_structured_chain(
        &self,
        course_key: &str,
        preferred_subject: Option<&str>,
        walk: &mut StructuredWalk,
        sibling_required: &HashSet<String>,
    ) -> Option<PrerequisiteChain> {
        walk.steps += 1;
        // Cycle detection
        if walk.visiting.contains(course_key) || walk.steps > walk.most {
            return None;
        }

        let node = self.nodes.get(course_key)?;
        let prereq_edges = filter_true_prerequisites(&node.prerequisites);

        if prereq_edges.is_empty() {
            return Some(PrerequisiteChain::empty());
        }

        walk.visiting.insert(course_key.to_string());
        let result = self.collect_structured_chain_from_edges(
            &prereq_edges,
            preferred_subject,
            walk,
            sibling_required,
        );
        walk.visiting.remove(course_key);

        result
    }

    /// Collect structured chain from prerequisite edges
    ///
    /// Processes required and optional prerequisites, building branches for each.
    fn collect_structured_chain_from_edges(
        &self,
        prereq_edges: &[&PrerequisiteEdge],
        preferred_subject: Option<&str>,
        walk: &mut StructuredWalk,
        sibling_required: &HashSet<String>,
    ) -> Option<PrerequisiteChain> {
        // Collect direct required prereqs as siblings for recursive calls
        let direct_required = collect_direct_required_prereqs(prereq_edges, sibling_required);

        // Process edges into branches and OR-groups
        let (required_branches, or_groups) = self.process_edges_for_structured_chain(
            prereq_edges,
            preferred_subject,
            walk,
            &direct_required,
        )?;

        // Select from OR-groups and build final chain
        let all_branches = self.finalize_structured_branches(
            required_branches,
            or_groups,
            preferred_subject,
            &direct_required,
        )?;

        // Merge overlapping branches and create result
        let merged = merge_overlapping_branches(all_branches);
        let total_courses = merged.iter().flatten().collect::<HashSet<_>>().len();
        walk.steps += total_courses;

        Some(PrerequisiteChain {
            branches: merged,
            total_courses,
        })
    }

    /// Process prerequisite edges into required branches and OR-groups
    ///
    /// Returns `None` if a required prerequisite has a cycle.
    fn process_edges_for_structured_chain(
        &self,
        prereq_edges: &[&PrerequisiteEdge],
        preferred_subject: Option<&str>,
        walk: &mut StructuredWalk,
        direct_required: &HashSet<String>,
    ) -> Option<StructuredChainEdgeResult> {
        let mut required_branches: Vec<Vec<String>> = Vec::new();
        let mut or_groups: OrGroupsMap = BTreeMap::new();

        for edge in prereq_edges {
            let sub_chain = self.build_structured_chain(
                &edge.prerequisite,
                preferred_subject,
                walk,
                direct_required,
            );

            match edge.prereq_type {
                PrerequisiteType::Required => {
                    let chain = sub_chain?; // Required must succeed
                    let mut branch = flatten_chain_to_ordered_branch(&chain, self);
                    branch.push(edge.prerequisite.clone());
                    required_branches.push(branch);
                }
                PrerequisiteType::Optional => {
                    if let (Some(group), Some(chain)) = (edge.or_group, sub_chain) {
                        or_groups
                            .entry(group)
                            .or_default()
                            .push((edge.prerequisite.clone(), chain));
                    }
                }
                _ => {}
            }
        }

        Some((required_branches, or_groups))
    }

    /// Finalize structured branches by selecting from OR-groups
    ///
    /// Selects the best option from each OR-group considering overlap with required courses.
    fn finalize_structured_branches(
        &self,
        mut required_branches: Vec<Vec<String>>,
        or_groups: OrGroupsMap,
        preferred_subject: Option<&str>,
        direct_required: &HashSet<String>,
    ) -> Option<Vec<Vec<String>>> {
        // Build set of all required courses for overlap detection
        let mut all_required: HashSet<String> = direct_required.clone();
        for branch in &required_branches {
            all_required.extend(branch.iter().cloned());
        }

        // Select best option from each OR-group
        for (_group, options) in or_groups {
            if options.is_empty() {
                return None;
            }
            if let Some((best_prereq, best_chain)) =
                select_best_or_option(options, preferred_subject, &all_required)
            {
                let mut branch = flatten_chain_to_ordered_branch(&best_chain, self);
                branch.push(best_prereq);
                all_required.extend(branch.iter().cloned());
                required_branches.push(branch);
            }
        }

        Some(required_branches)
    }

    /// Get the full dependent chain for a course (all courses that transitively depend on it)
    ///
    /// # Arguments
    /// * `course_key` - The course to get dependents for
    ///
    /// # Returns
    /// A set of all dependent course keys, or None if the course doesn't exist
    #[must_use]
    pub fn dependent_chain(&self, course_key: &str) -> Option<HashSet<String>> {
        let node = self.nodes.get(course_key)?;
        let mut chain = HashSet::new();
        let mut visited = HashSet::new();
        let mut queue: VecDeque<String> = node.dependents.iter().cloned().collect();

        while let Some(dep) = queue.pop_front() {
            if visited.contains(&dep) {
                continue;
            }
            visited.insert(dep.clone());
            chain.insert(dep.clone());

            if let Some(dep_node) = self.nodes.get(&dep) {
                for next_dep in &dep_node.dependents {
                    if !visited.contains(next_dep) {
                        queue.push_back(next_dep.clone());
                    }
                }
            }
        }

        Some(chain)
    }

    /// Compute the depth of a course (longest path from any leaf)
    ///
    /// Depth 0 = leaf courses (no prerequisites)
    /// Depth 1 = courses with only leaf prerequisites
    /// etc.
    ///
    /// Returns None if the course doesn't exist or if there are cycles
    /// Note: Corequisites are not counted for depth calculation
    #[must_use]
    pub fn course_depth(&self, course_key: &str) -> Option<usize> {
        if self.has_cycles() {
            return None;
        }

        let node = self.nodes.get(course_key)?;
        let prereq_edges = filter_true_prerequisites(&node.prerequisites);

        if prereq_edges.is_empty() {
            return Some(0);
        }

        // Find max depth among all prerequisites
        prereq_edges
            .iter()
            .filter_map(|edge| self.course_depth(&edge.prerequisite))
            .max()
            .map(|max| max + 1)
    }

    /// Detect all cycles in the graph (only prerequisite edges, not corequisites)
    ///
    /// Corequisites are intentionally bidirectional (A requires B concurrently, B requires A concurrently)
    /// so they are not considered cycles for this detection.
    fn detect_cycles(&self) -> Vec<Vec<String>> {
        let mut cycles = Vec::new();
        let mut visited = HashSet::new();
        let mut rec_stack = Vec::new();
        let mut on_stack = HashSet::new();

        // Roots in key order, not hash order: which node the search enters a cycle from
        // decides the cycle's rotation, and `find_best_edge_to_break` resolves a tie by
        // that rotation — so an unordered walk removed a different edge of the same cycle
        // from one process to the next (CSU's CS152 ↔ CS163, about 1 run in 20).
        let mut keys: Vec<&String> = self.nodes.keys().collect();
        keys.sort_unstable();
        for key in keys {
            if !visited.contains(key) {
                self.dfs_cycles(
                    key,
                    &mut visited,
                    &mut rec_stack,
                    &mut on_stack,
                    &mut cycles,
                );
            }
        }

        cycles
    }

    /// DFS helper for cycle detection (only follows prerequisite edges, not corequisites)
    fn dfs_cycles(
        &self,
        key: &str,
        visited: &mut HashSet<String>,
        rec_stack: &mut Vec<String>,
        on_stack: &mut HashSet<String>,
        cycles: &mut Vec<Vec<String>>,
    ) {
        visited.insert(key.to_string());
        rec_stack.push(key.to_string());
        on_stack.insert(key.to_string());

        if let Some(node) = self.nodes.get(key) {
            for edge in &node.prerequisites {
                if !is_true_prerequisite(edge) {
                    continue;
                }

                let prereq = &edge.prerequisite;

                if !visited.contains(prereq) {
                    self.dfs_cycles(prereq, visited, rec_stack, on_stack, cycles);
                } else if on_stack.contains(prereq) {
                    // Found a cycle - extract it from the recursion stack
                    if let Some(start) = rec_stack.iter().position(|k| k == prereq) {
                        let mut cycle: Vec<String> = rec_stack[start..].to_vec();
                        cycle.push(prereq.clone());
                        cycles.push(cycle);
                    }
                }
            }
        }

        rec_stack.pop();
        on_stack.remove(key);
    }

    /// Compute topological order using Kahn's algorithm
    ///
    /// Only considers prerequisite edges (not corequisites).
    fn compute_topological_order(&self) -> Vec<String> {
        // Initialize in-degrees (only counting true prerequisites)
        let in_degree: HashMap<&str, usize> = self
            .nodes
            .iter()
            .map(|(key, node)| {
                let prereq_count = filter_true_prerequisites(&node.prerequisites).len();
                (key.as_str(), prereq_count)
            })
            .collect();

        self.kahn_topological_sort(in_degree)
    }

    /// Perform Kahn's algorithm for topological sorting
    ///
    /// Starting from nodes with zero in-degree, iteratively process nodes
    /// and decrement the in-degrees of their dependents.
    fn kahn_topological_sort(&self, mut in_degree: HashMap<&str, usize>) -> Vec<String> {
        let mut order = Vec::new();
        let mut queue: VecDeque<&str> = in_degree
            .iter()
            .filter(|(_, &deg)| deg == 0)
            .map(|(&key, _)| key)
            .collect();

        while let Some(key) = queue.pop_front() {
            order.push(key.to_string());

            if let Some(node) = self.nodes.get(key) {
                for dep in &node.dependents {
                    // Only decrement if this dependent has us as a true prereq
                    if self.is_true_prerequisite_of(key, dep) {
                        if let Some(degree) = in_degree.get_mut(dep.as_str()) {
                            *degree -= 1;
                            if *degree == 0 {
                                queue.push_back(dep.as_str());
                            }
                        }
                    }
                }
            }
        }

        order
    }

    /// Check if `prereq` is a true prerequisite (not corequisite) of `course`
    fn is_true_prerequisite_of(&self, prereq: &str, course: &str) -> bool {
        self.nodes.get(course).is_some_and(|node| {
            node.prerequisites
                .iter()
                .any(|e| e.prerequisite == prereq && is_true_prerequisite(e))
        })
    }

    /// Iterate over all nodes in the graph
    pub fn iter(&self) -> impl Iterator<Item = (&String, &CourseNode)> {
        self.nodes.iter()
    }
}

impl std::fmt::Display for CourseGraph {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "Course Graph ({} courses):", self.nodes.len())?;
        writeln!(f)?;

        // Sort for consistent output
        let mut sorted_keys: Vec<_> = self.nodes.keys().collect();
        sorted_keys.sort();

        for key in sorted_keys {
            if let Some(node) = self.nodes.get(key) {
                let prereqs: Vec<String> = node
                    .prerequisites
                    .iter()
                    .map(|e| {
                        let suffix = match e.prereq_type {
                            PrerequisiteType::Required => "",
                            PrerequisiteType::Optional => "?",
                            PrerequisiteType::Corequisite => "(co)",
                            PrerequisiteType::StrictCorequisite => "(strict-co)",
                        };
                        format!("{}{}", e.prerequisite, suffix)
                    })
                    .collect();

                if prereqs.is_empty() {
                    writeln!(f, "  {key} → (no prerequisites)")?;
                } else {
                    writeln!(f, "  {key} → {}", prereqs.join(", "))?;
                }
            }
        }

        Ok(())
    }
}

/// Build initial course nodes from the degree program
fn build_initial_nodes(graph: &mut CourseGraph, program: &DegreeProgram) {
    for (key, course) in &program.courses {
        let node = CourseNode::new(key.clone(), Some(course));
        graph.nodes.insert(key.clone(), node);
    }
}

/// Add prerequisite edges and DNF paths to the graph
fn add_prerequisites(
    graph: &mut CourseGraph,
    program: &DegreeProgram,
    missing_courses: &mut HashSet<String>,
) {
    for (key, course) in &program.courses {
        let (edges, dnf_paths, branches) =
            parse_prerequisites(course, &program.courses, missing_courses);

        if let Some(node) = graph.nodes.get_mut(key) {
            node.prerequisites = edges;
            node.prerequisite_paths = dnf_paths;
            node.or_branches = branches;
        }
    }
}

/// Add corequisite edges to the graph
fn add_corequisites(
    graph: &mut CourseGraph,
    program: &DegreeProgram,
    missing_courses: &mut HashSet<String>,
) {
    for (key, course) in &program.courses {
        add_corequisite_type(
            graph,
            key,
            &course.corequisites,
            PrerequisiteType::Corequisite,
            missing_courses,
        );
        add_corequisite_type(
            graph,
            key,
            &course.strict_corequisites,
            PrerequisiteType::StrictCorequisite,
            missing_courses,
        );
    }
}

/// Add a specific type of corequisite edges
fn add_corequisite_type(
    graph: &mut CourseGraph,
    course_key: &str,
    coreqs: &[String],
    prereq_type: PrerequisiteType,
    missing_courses: &mut HashSet<String>,
) {
    for coreq in coreqs {
        if !graph.nodes.contains_key(coreq) {
            missing_courses.insert(coreq.clone());
            graph
                .nodes
                .insert(coreq.clone(), CourseNode::new(coreq.clone(), None));
        }
        if let Some(node) = graph.nodes.get_mut(course_key) {
            node.prerequisites.push(PrerequisiteEdge {
                prerequisite: coreq.clone(),
                prereq_type,
                or_group: None,
            });
        }
    }
}

/// Add missing course nodes (prerequisites referenced but not defined)
fn add_missing_nodes(graph: &mut CourseGraph, missing_courses: &HashSet<String>) {
    for missing in missing_courses {
        if !graph.nodes.contains_key(missing) {
            graph
                .nodes
                .insert(missing.clone(), CourseNode::new(missing.clone(), None));
        }
    }
}

/// Build reverse edges (dependents) in the graph, each course's in key order: the nodes are a
/// hash map, and walked in its order the list came out differently on every run.
fn build_reverse_edges(graph: &mut CourseGraph) {
    let mut keys: Vec<String> = graph.nodes.keys().cloned().collect();
    keys.sort_unstable();
    for key in &keys {
        let prereqs: Vec<String> = graph.nodes.get(key).map_or_default(|n| {
            n.prerequisites
                .iter()
                .map(|e| e.prerequisite.clone())
                .collect()
        });

        for prereq in prereqs {
            if let Some(prereq_node) = graph.nodes.get_mut(&prereq) {
                if !prereq_node.dependents.contains(key) {
                    prereq_node.dependents.push(key.clone());
                }
            }
        }
    }
}

/// Parse prerequisites from a course into edges and DNF paths
///
/// Uses the shared `prerequisite_parser` module to parse prerequisites.
///
/// Returns both:
/// - A flat list of edges for graph traversal
/// - DNF paths (OR of ANDs) for accurate prerequisite representation
fn parse_prerequisites(
    course: &Course,
    courses: &HashMap<String, Course>,
    missing: &mut HashSet<String>,
) -> (
    Vec<PrerequisiteEdge>,
    Vec<Vec<String>>,
    prerequisite_parser::OrBranches,
) {
    let mut edges = Vec::new();
    let mut dnf_paths = Vec::new();
    let mut branches = BTreeMap::new();

    if let Some(raw) = &course.prerequisites_raw {
        // Parse using shared parser module
        let parsed = prerequisite_parser::parse_prerequisites(raw);
        branches = parsed.branches;

        for (prereq, is_optional, or_group) in parsed.edges {
            // Track missing courses
            if !courses.contains_key(&prereq) {
                missing.insert(prereq.clone());
            }

            edges.push(PrerequisiteEdge {
                prerequisite: prereq,
                prereq_type: if is_optional {
                    PrerequisiteType::Optional
                } else {
                    PrerequisiteType::Required
                },
                or_group,
            });
        }

        // Parse into DNF form using shared parser
        dnf_paths = prerequisite_parser::parse_to_dnf(raw);
    } else if !course.prerequisites.is_empty() {
        // Use the already-parsed prerequisites (all treated as required)
        // This is a single path with all courses required
        let mut path = Vec::new();
        for prereq in &course.prerequisites {
            if !courses.contains_key(prereq) {
                missing.insert(prereq.clone());
            }
            edges.push(PrerequisiteEdge {
                prerequisite: prereq.clone(),
                prereq_type: PrerequisiteType::Required,
                or_group: None,
            });
            path.push(prereq.clone());
        }
        if !path.is_empty() {
            dnf_paths.push(path);
        }
    }

    (edges, dnf_paths, branches)
}

/// Extract the subject code from a course key (e.g., "CS165" -> "CS", "MATH156" -> "MATH")
fn extract_subject(course_key: &str) -> Option<String> {
    let subject: String = course_key
        .chars()
        .take_while(char::is_ascii_alphabetic)
        .collect();
    if subject.is_empty() {
        None
    } else {
        Some(subject)
    }
}

/// Select the best prerequisite option from an OR group
///
/// Prioritizes:
/// 1. Same-subject courses (if `preferred_subject` is provided)
/// 2. Shortest chain length
fn select_best_prerequisite_option(
    options: Vec<(String, Vec<String>)>,
    preferred_subject: Option<&str>,
) -> Option<(String, Vec<String>)> {
    if options.is_empty() {
        return None;
    }

    // Separate same-subject and other options
    let (same_subject, other): (Vec<_>, Vec<_>) = if let Some(subject) = preferred_subject {
        options.into_iter().partition(|(prereq, _)| {
            extract_subject(prereq).is_some_and(|s| s.eq_ignore_ascii_case(subject))
        })
    } else {
        (Vec::new(), options)
    };

    // Prefer same-subject options, then pick shortest chain
    let candidates = if same_subject.is_empty() {
        other
    } else {
        same_subject
    };

    candidates.into_iter().min_by_key(|(_, chain)| chain.len())
}

/// One way to satisfy an OR-group by branch: the branch's courses, and the prerequisite
/// chains they bring.
type BranchOption = (Vec<String>, Vec<String>);

/// Select the branch of an OR-group to satisfy it with — the branch counterpart of
/// [`select_best_prerequisite_option_with_exclusions`], in the same order:
/// 1. A branch the plan already completes (no new courses needed) — the smallest
/// 2. Branches that avoid excluded courses
/// 3. Fewest new courses: the branch's courses and their chains not already in the plan
/// 4. Every course in the preferred subject
/// 5. By name
///
/// So `(MATH124 & MATH126) | MATH127` adds `MATH127` to a plan with neither, and `MATH124`
/// to one that already has `MATH126` — one new course either way, so the name decides.
fn select_best_branch_with_exclusions(
    options: Vec<BranchOption>,
    preferred_subject: Option<&str>,
    plan_courses: &HashSet<String>,
    exclude_courses: &HashSet<String>,
) -> Option<BranchOption> {
    let (complete, incomplete): (Vec<_>, Vec<_>) = options
        .into_iter()
        .partition(|(branch, _)| branch.iter().all(|c| plan_courses.contains(c)));
    if !complete.is_empty() {
        return complete
            .into_iter()
            .min_by(|(a, _), (b, _)| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));
    }

    let touches_excluded = |(branch, chain): &BranchOption| {
        branch
            .iter()
            .chain(chain.iter())
            .any(|c| exclude_courses.contains(c))
    };
    let (allowed, excluded): (Vec<_>, Vec<_>) =
        incomplete.into_iter().partition(|o| !touches_excluded(o));
    let candidates = if allowed.is_empty() {
        excluded
    } else {
        allowed
    };

    let same_subject = |branch: &[String]| {
        preferred_subject.is_some_and(|subject| {
            branch
                .iter()
                .all(|c| extract_subject(c).is_some_and(|s| s.eq_ignore_ascii_case(subject)))
        })
    };
    candidates.into_iter().min_by_key(|(branch, chain)| {
        let new: HashSet<&String> = branch
            .iter()
            .chain(chain.iter())
            .filter(|c| !plan_courses.contains(*c))
            .collect();
        (new.len(), !same_subject(branch), branch.clone())
    })
}

/// Select the best prerequisite option from an OR group with plan context
///
/// Prioritizes:
/// Select best prerequisite option with exclusions
///
/// Priority:
/// 1. Courses already in the plan (no new courses needed)
/// 2. Non-excluded courses (avoid alternatives to included courses)
/// 3. Same-subject courses
/// 4. Shortest chain length
fn select_best_prerequisite_option_with_exclusions(
    options: Vec<(String, Vec<String>)>,
    preferred_subject: Option<&str>,
    plan_courses: &HashSet<String>,
    exclude_courses: &HashSet<String>,
) -> Option<(String, Vec<String>)> {
    if options.is_empty() {
        return None;
    }

    // First priority: courses already in the plan (no new courses needed)
    let (in_plan, not_in_plan): (Vec<_>, Vec<_>) = options
        .into_iter()
        .partition(|(prereq, _)| plan_courses.contains(prereq));

    if !in_plan.is_empty() {
        // If multiple are in plan, prefer same-subject, then shortest
        return select_best_prerequisite_option(in_plan, preferred_subject);
    }

    // Second priority: filter out excluded courses if there are non-excluded alternatives
    let (not_excluded, excluded): (Vec<_>, Vec<_>) =
        not_in_plan.into_iter().partition(|(prereq, chain)| {
            !exclude_courses.contains(prereq) && !chain.iter().any(|c| exclude_courses.contains(c))
        });

    // Use non-excluded options if available, otherwise fall back to excluded ones
    let candidates = if not_excluded.is_empty() {
        excluded
    } else {
        not_excluded
    };

    if candidates.is_empty() {
        return None;
    }

    // Count how many NEW courses each option would add (prereq + chain courses not in plan)
    // Prefer options that add the fewest new courses
    let mut scored_options: Vec<(String, Vec<String>, usize)> = candidates
        .into_iter()
        .map(|(prereq, chain)| {
            let new_count = 1 + chain.iter().filter(|c| !plan_courses.contains(*c)).count();
            (prereq, chain, new_count)
        })
        .collect();

    // Sort by: 1) fewest new courses, 2) same subject preference, 3) alphabetical
    scored_options.sort_by(|(prereq_a, _, count_a), (prereq_b, _, count_b)| {
        // First by new course count
        match count_a.cmp(count_b) {
            std::cmp::Ordering::Equal => {
                // Then by subject preference
                let a_same_subject = preferred_subject.is_some_and(|subj| {
                    extract_subject(prereq_a).is_some_and(|s| s.eq_ignore_ascii_case(subj))
                });
                let b_same_subject = preferred_subject.is_some_and(|subj| {
                    extract_subject(prereq_b).is_some_and(|s| s.eq_ignore_ascii_case(subj))
                });
                match (a_same_subject, b_same_subject) {
                    (true, false) => std::cmp::Ordering::Less,
                    (false, true) => std::cmp::Ordering::Greater,
                    _ => prereq_a.cmp(prereq_b), // Alphabetical as tiebreaker
                }
            }
            other => other,
        }
    });

    scored_options
        .into_iter()
        .next()
        .map(|(prereq, chain, _)| (prereq, chain))
}

/// Flatten a structured chain into a single ordered branch (leaf to root)
fn flatten_chain_to_ordered_branch(chain: &PrerequisiteChain, graph: &CourseGraph) -> Vec<String> {
    if chain.branches.is_empty() {
        return Vec::new();
    }

    // Collect all unique courses from all branches
    let all_courses: HashSet<String> = chain.branches.iter().flatten().cloned().collect();

    // Build a mini dependency graph for ordering. Walked in key order: each course's
    // `dependents` list is filled in walk order and decides the order same-level courses
    // leave the queue, so a hash-ordered walk printed the same chain differently per run.
    let mut in_degree: HashMap<String, usize> = HashMap::new();
    let mut dependents: HashMap<String, Vec<String>> = HashMap::new();
    let mut ordered: Vec<&String> = all_courses.iter().collect();
    ordered.sort_unstable();

    for course in ordered {
        in_degree.entry(course.clone()).or_insert(0);
        if let Some(node) = graph.nodes.get(course) {
            for edge in &node.prerequisites {
                if all_courses.contains(&edge.prerequisite) {
                    *in_degree.entry(course.clone()).or_insert(0) += 1;
                    dependents
                        .entry(edge.prerequisite.clone())
                        .or_default()
                        .push(course.clone());
                }
            }
        }
    }

    // Topological sort: courses with no prereqs (in this set) come first
    let mut result = Vec::new();
    // Sort initial queue for deterministic output
    let mut initial: Vec<String> = in_degree
        .iter()
        .filter(|(_, &deg)| deg == 0)
        .map(|(k, _)| k.clone())
        .collect();
    initial.sort();
    let mut queue: VecDeque<String> = initial.into_iter().collect();

    while let Some(course) = queue.pop_front() {
        result.push(course.clone());
        if let Some(deps) = dependents.get(&course) {
            for dep in deps {
                if let Some(deg) = in_degree.get_mut(dep) {
                    *deg -= 1;
                    if *deg == 0 {
                        queue.push_back(dep.clone());
                    }
                }
            }
        }
    }

    result
}

/// Select the best OR option considering overlap with existing requirements
///
/// Prioritizes:
/// 1. Options where the prereq itself is already in `existing_required`
/// 2. Options that have chain overlap with already-required courses
/// 3. Same-subject courses
/// 4. Shortest chain
fn select_best_or_option(
    options: Vec<(String, PrerequisiteChain)>,
    preferred_subject: Option<&str>,
    existing_required: &HashSet<String>,
) -> Option<(String, PrerequisiteChain)> {
    if options.is_empty() {
        return None;
    }

    // First check: if any option's prereq is already in `existing_required`, use it
    // This handles the case where a sibling also requires the same course
    for (prereq, chain) in &options {
        if existing_required.contains(prereq) {
            return Some((prereq.clone(), chain.clone()));
        }
    }

    // Calculate overlap and chain size for each option
    let scored: Vec<_> = options
        .into_iter()
        .map(|(prereq, chain)| {
            let all_courses: HashSet<_> = chain.branches.iter().flatten().cloned().collect();
            let overlap_count = all_courses.intersection(existing_required).count();
            let is_same_subject = preferred_subject.is_some_and(|s| {
                extract_subject(&prereq).is_some_and(|ps| ps.eq_ignore_ascii_case(s))
            });
            // Score: prioritize overlap, then same-subject, then smaller chains
            // Higher overlap = better, same subject = better, smaller chain = better
            (prereq, chain, overlap_count, is_same_subject)
        })
        .collect();

    // Find max overlap
    let max_overlap = scored.iter().map(|(_, _, o, _)| *o).max().unwrap_or(0);

    // Filter to best overlap options
    let best_overlap: Vec<_> = scored
        .into_iter()
        .filter(|(_, _, o, _)| *o == max_overlap)
        .collect();

    // Among those, prefer same-subject
    let same_subject: Vec<_> = best_overlap
        .iter()
        .filter(|(_, _, _, is_same)| *is_same)
        .cloned()
        .collect();

    let candidates = if same_subject.is_empty() {
        best_overlap
    } else {
        same_subject
    };

    // Pick shortest chain
    candidates
        .into_iter()
        .min_by_key(|(_, chain, _, _)| chain.total_courses)
        .map(|(prereq, chain, _, _)| (prereq, chain))
}

/// Merge overlapping branches by keeping longest chains
///
/// Instead of removing duplicates aggressively, we keep the longest chain
/// that includes each course. This preserves dependency information.
fn merge_overlapping_branches(branches: Vec<Vec<String>>) -> Vec<Vec<String>> {
    if branches.len() <= 1 {
        return branches;
    }

    // Sort branches by length (longest first) so we keep the most complete chains
    let mut sorted_branches = branches;
    sorted_branches.sort_by_key(|b| std::cmp::Reverse(b.len()));

    // Track which courses are already covered by a kept branch
    let mut covered: HashSet<String> = HashSet::new();
    let mut result: Vec<Vec<String>> = Vec::new();

    for branch in sorted_branches {
        // Check if this branch adds any new "leaf" courses (courses at the end)
        // A branch is worth keeping if its last element isn't covered
        if let Some(leaf) = branch.last() {
            if !covered.contains(leaf) {
                // Add all courses in this branch to covered
                covered.extend(branch.iter().cloned());
                result.push(branch);
            }
        }
    }

    // Sort result for consistent output
    result.sort_by(|a, b| a.first().cmp(&b.first()));
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_course_node_required_prereqs() {
        let mut node = CourseNode::new("CS300".to_string(), None);
        node.prerequisites.push(PrerequisiteEdge {
            prerequisite: "CS200".to_string(),
            prereq_type: PrerequisiteType::Required,
            or_group: None,
        });
        node.prerequisites.push(PrerequisiteEdge {
            prerequisite: "CS100".to_string(),
            prereq_type: PrerequisiteType::Optional,
            or_group: Some(0),
        });
        node.prerequisites.push(PrerequisiteEdge {
            prerequisite: "CS101".to_string(),
            prereq_type: PrerequisiteType::Optional,
            or_group: Some(0),
        });

        assert!(node.has_required_prerequisites());
        assert_eq!(node.required_prerequisites(), vec!["CS200"]);

        let opt_groups = node.optional_prerequisite_groups();
        assert_eq!(opt_groups.len(), 1);
        assert!(opt_groups.get(&0).unwrap().contains(&"CS100"));
        assert!(opt_groups.get(&0).unwrap().contains(&"CS101"));
    }

    #[test]
    fn test_format_prerequisite_paths_single() {
        let mut node = CourseNode::new("CS300".to_string(), None);
        node.prerequisite_paths = vec![vec!["CS200".to_string()]];
        assert_eq!(node.format_prerequisite_paths(), "CS200");
    }

    #[test]
    fn test_format_prerequisite_paths_and() {
        let mut node = CourseNode::new("CS300".to_string(), None);
        node.prerequisite_paths = vec![vec!["CS200".to_string(), "CS201".to_string()]];
        assert_eq!(node.format_prerequisite_paths(), "CS200 & CS201");
    }

    #[test]
    fn test_format_prerequisite_paths_or() {
        let mut node = CourseNode::new("CS300".to_string(), None);
        node.prerequisite_paths = vec![vec!["CS200".to_string()], vec!["CS201".to_string()]];
        assert_eq!(node.format_prerequisite_paths(), "CS200 | CS201");
    }

    #[test]
    fn test_format_prerequisite_paths_mixed() {
        let mut node = CourseNode::new("CS300".to_string(), None);
        node.prerequisite_paths = vec![
            vec!["MATH124".to_string(), "MATH126".to_string()],
            vec!["MATH127".to_string()],
        ];
        assert_eq!(
            node.format_prerequisite_paths(),
            "(MATH124 & MATH126) | MATH127"
        );
    }

    #[test]
    fn test_format_prerequisite_paths_empty() {
        let node = CourseNode::new("CS300".to_string(), None);
        assert_eq!(node.format_prerequisite_paths(), "");
    }

    #[test]
    fn test_format_prerequisite_paths_complex() {
        let mut node = CourseNode::new("CS300".to_string(), None);
        node.prerequisite_paths = vec![
            vec!["A".to_string(), "B".to_string(), "C".to_string()],
            vec!["D".to_string()],
            vec!["E".to_string(), "F".to_string()],
        ];
        assert_eq!(
            node.format_prerequisite_paths(),
            "(A & B & C) | D | (E & F)"
        );
    }

    #[test]
    fn test_course_node_no_prerequisites() {
        let node = CourseNode::new("CS100".to_string(), None);
        assert!(!node.has_required_prerequisites());
        crate::test_util::assert_empty(&node.required_prerequisites());
        assert!(node.optional_prerequisite_groups().is_empty());
        crate::test_util::assert_empty(&node.corequisites());
    }

    #[test]
    fn test_course_node_with_corequisites() {
        let mut node = CourseNode::new("CS300".to_string(), None);
        node.prerequisites.push(PrerequisiteEdge {
            prerequisite: "CS301".to_string(),
            prereq_type: PrerequisiteType::Corequisite,
            or_group: None,
        });
        node.prerequisites.push(PrerequisiteEdge {
            prerequisite: "CS302".to_string(),
            prereq_type: PrerequisiteType::StrictCorequisite,
            or_group: None,
        });

        let coreqs = node.corequisites();
        assert_eq!(coreqs.len(), 2);
        assert!(coreqs.contains(&"CS301"));
        assert!(coreqs.contains(&"CS302"));
    }

    #[test]
    fn test_course_node_multiple_or_groups() {
        let mut node = CourseNode::new("CS300".to_string(), None);
        // Group 0: CS100 | CS101
        node.prerequisites.push(PrerequisiteEdge {
            prerequisite: "CS100".to_string(),
            prereq_type: PrerequisiteType::Optional,
            or_group: Some(0),
        });
        node.prerequisites.push(PrerequisiteEdge {
            prerequisite: "CS101".to_string(),
            prereq_type: PrerequisiteType::Optional,
            or_group: Some(0),
        });
        // Group 1: MATH100 | MATH101
        node.prerequisites.push(PrerequisiteEdge {
            prerequisite: "MATH100".to_string(),
            prereq_type: PrerequisiteType::Optional,
            or_group: Some(1),
        });
        node.prerequisites.push(PrerequisiteEdge {
            prerequisite: "MATH101".to_string(),
            prereq_type: PrerequisiteType::Optional,
            or_group: Some(1),
        });

        let groups = node.optional_prerequisite_groups();
        assert_eq!(groups.len(), 2);
        assert_eq!(groups.get(&0).unwrap().len(), 2);
        assert_eq!(groups.get(&1).unwrap().len(), 2);
    }

    #[test]
    fn test_min_prerequisite_depth_no_prereqs() {
        let mut graph = CourseGraph::default();
        graph.nodes.insert(
            "CS100".to_string(),
            CourseNode::new("CS100".to_string(), None),
        );

        assert_eq!(graph.min_prerequisite_depth("CS100"), Some(0));
    }

    #[test]
    fn test_min_prerequisite_depth_simple_chain() {
        let mut graph = CourseGraph::default();

        // CS100 (no prereqs) → CS200 → CS300
        graph.nodes.insert(
            "CS100".to_string(),
            CourseNode::new("CS100".to_string(), None),
        );

        let mut cs200 = CourseNode::new("CS200".to_string(), None);
        cs200.prerequisites.push(PrerequisiteEdge {
            prerequisite: "CS100".to_string(),
            prereq_type: PrerequisiteType::Required,
            or_group: None,
        });
        graph.nodes.insert("CS200".to_string(), cs200);

        let mut cs300 = CourseNode::new("CS300".to_string(), None);
        cs300.prerequisites.push(PrerequisiteEdge {
            prerequisite: "CS200".to_string(),
            prereq_type: PrerequisiteType::Required,
            or_group: None,
        });
        graph.nodes.insert("CS300".to_string(), cs300);

        assert_eq!(graph.min_prerequisite_depth("CS100"), Some(0));
        assert_eq!(graph.min_prerequisite_depth("CS200"), Some(1));
        assert_eq!(graph.min_prerequisite_depth("CS300"), Some(2));
    }

    #[test]
    fn test_min_prerequisite_depth_or_group() {
        let mut graph = CourseGraph::default();

        // CS100 and CS101 (no prereqs) - alternatives for CS200
        graph.nodes.insert(
            "CS100".to_string(),
            CourseNode::new("CS100".to_string(), None),
        );
        graph.nodes.insert(
            "CS101".to_string(),
            CourseNode::new("CS101".to_string(), None),
        );

        // CS200 requires (CS100 | CS101)
        let mut cs200 = CourseNode::new("CS200".to_string(), None);
        cs200.prerequisites.push(PrerequisiteEdge {
            prerequisite: "CS100".to_string(),
            prereq_type: PrerequisiteType::Optional,
            or_group: Some(0),
        });
        cs200.prerequisites.push(PrerequisiteEdge {
            prerequisite: "CS101".to_string(),
            prereq_type: PrerequisiteType::Optional,
            or_group: Some(0),
        });
        graph.nodes.insert("CS200".to_string(), cs200);

        // Should be depth 1 (one prereq needed from OR group)
        assert_eq!(graph.min_prerequisite_depth("CS200"), Some(1));
    }

    #[test]
    fn test_min_prerequisite_chain_simple() {
        let mut graph = CourseGraph::default();

        // CS100 → CS200 → CS300
        graph.nodes.insert(
            "CS100".to_string(),
            CourseNode::new("CS100".to_string(), None),
        );

        let mut cs200 = CourseNode::new("CS200".to_string(), None);
        cs200.prerequisites.push(PrerequisiteEdge {
            prerequisite: "CS100".to_string(),
            prereq_type: PrerequisiteType::Required,
            or_group: None,
        });
        graph.nodes.insert("CS200".to_string(), cs200);

        let mut cs300 = CourseNode::new("CS300".to_string(), None);
        cs300.prerequisites.push(PrerequisiteEdge {
            prerequisite: "CS200".to_string(),
            prereq_type: PrerequisiteType::Required,
            or_group: None,
        });
        graph.nodes.insert("CS300".to_string(), cs300);

        let chain = graph.min_prerequisite_chain("CS300").unwrap();
        assert_eq!(chain.len(), 2);
        assert!(chain.contains(&"CS200".to_string()));
        assert!(chain.contains(&"CS100".to_string()));
    }

    #[test]
    fn test_min_prerequisite_chain_or_selects_shorter() {
        let mut graph = CourseGraph::default();

        // A (no prereqs)
        // B → C (chain of 2)
        // D requires (A | B) - should choose A (shorter)
        graph
            .nodes
            .insert("A".to_string(), CourseNode::new("A".to_string(), None));
        graph
            .nodes
            .insert("C".to_string(), CourseNode::new("C".to_string(), None));

        let mut b = CourseNode::new("B".to_string(), None);
        b.prerequisites.push(PrerequisiteEdge {
            prerequisite: "C".to_string(),
            prereq_type: PrerequisiteType::Required,
            or_group: None,
        });
        graph.nodes.insert("B".to_string(), b);

        let mut d = CourseNode::new("D".to_string(), None);
        d.prerequisites.push(PrerequisiteEdge {
            prerequisite: "A".to_string(),
            prereq_type: PrerequisiteType::Optional,
            or_group: Some(0),
        });
        d.prerequisites.push(PrerequisiteEdge {
            prerequisite: "B".to_string(),
            prereq_type: PrerequisiteType::Optional,
            or_group: Some(0),
        });
        graph.nodes.insert("D".to_string(), d);

        let chain = graph.min_prerequisite_chain("D").unwrap();
        // Should select A (depth 0) over B (depth 1)
        assert_eq!(chain.len(), 1);
        assert!(chain.contains(&"A".to_string()));
    }

    #[test]
    fn test_min_prerequisite_chain_prefers_same_subject() {
        let mut graph = CourseGraph::default();

        // CIS100 (no prereqs) - different subject
        // CS100 (no prereqs) - same subject as CS200
        // CS200 requires (CIS100 | CS100) - should prefer CS100
        graph.nodes.insert(
            "CIS100".to_string(),
            CourseNode::new("CIS100".to_string(), None),
        );
        graph.nodes.insert(
            "CS100".to_string(),
            CourseNode::new("CS100".to_string(), None),
        );

        let mut cs200 = CourseNode::new("CS200".to_string(), None);
        cs200.prerequisites.push(PrerequisiteEdge {
            prerequisite: "CIS100".to_string(),
            prereq_type: PrerequisiteType::Optional,
            or_group: Some(0),
        });
        cs200.prerequisites.push(PrerequisiteEdge {
            prerequisite: "CS100".to_string(),
            prereq_type: PrerequisiteType::Optional,
            or_group: Some(0),
        });
        graph.nodes.insert("CS200".to_string(), cs200);

        let chain = graph.min_prerequisite_chain("CS200").unwrap();
        // Should select CS100 (same subject) over CIS100
        assert_eq!(chain.len(), 1);
        assert!(chain.contains(&"CS100".to_string()));
        assert!(!chain.contains(&"CIS100".to_string()));
    }

    #[test]
    fn test_min_prerequisite_chain_handles_cycles_in_or_group() {
        let mut graph = CourseGraph::default();

        // Create a situation where one OR option leads to a cycle:
        // CS100 → CS101 (cycle back to CS100)
        // MATH100 (no prereqs)
        // CS200 requires (CS100 | MATH100)
        // Should select MATH100 because CS100 leads to cycle

        let mut cs100 = CourseNode::new("CS100".to_string(), None);
        cs100.prerequisites.push(PrerequisiteEdge {
            prerequisite: "CS101".to_string(),
            prereq_type: PrerequisiteType::Optional,
            or_group: Some(0),
        });
        graph.nodes.insert("CS100".to_string(), cs100);

        let mut cs101 = CourseNode::new("CS101".to_string(), None);
        cs101.prerequisites.push(PrerequisiteEdge {
            prerequisite: "CS100".to_string(),
            prereq_type: PrerequisiteType::Optional,
            or_group: Some(0),
        });
        graph.nodes.insert("CS101".to_string(), cs101);

        graph.nodes.insert(
            "MATH100".to_string(),
            CourseNode::new("MATH100".to_string(), None),
        );

        let mut cs200 = CourseNode::new("CS200".to_string(), None);
        cs200.prerequisites.push(PrerequisiteEdge {
            prerequisite: "CS100".to_string(),
            prereq_type: PrerequisiteType::Optional,
            or_group: Some(0),
        });
        cs200.prerequisites.push(PrerequisiteEdge {
            prerequisite: "MATH100".to_string(),
            prereq_type: PrerequisiteType::Optional,
            or_group: Some(0),
        });
        graph.nodes.insert("CS200".to_string(), cs200);

        let chain = graph.min_prerequisite_chain("CS200").unwrap();
        // Should select MATH100 because CS100 path has cycle issues
        assert!(chain.contains(&"MATH100".to_string()) || chain.contains(&"CS100".to_string()));
    }

    use crate::core::degree::test_degrees::MATH156;

    fn chain_for(plan: &[&str], exclude: &[&str]) -> Vec<String> {
        let graph = CourseGraph::from_degree_program(&fresh_program(MATH156)).graph;
        let set = |xs: &[&str]| {
            xs.iter()
                .map(ToString::to_string)
                .collect::<HashSet<String>>()
        };
        let mut chain = graph
            .min_prerequisite_chain_with_exclusions("MATH156", &set(plan), &set(exclude))
            .expect("a chain");
        chain.sort();
        chain
    }

    /// Expansion adds a whole branch — the one adding the fewest new courses — never one
    /// member of the pooled group, which left plans satisfying neither branch.
    #[test]
    fn test_expansion_adds_the_branch_with_fewest_new_courses() {
        assert_eq!(chain_for(&[], &[]), ["MATH127"]);
        // MATH126 is already there: either branch adds one course, and the name decides.
        assert_eq!(chain_for(&["MATH126"], &[]), ["MATH124", "MATH126"]);
        // Complete: nothing new.
        assert_eq!(
            chain_for(&["MATH124", "MATH126"], &[]),
            ["MATH124", "MATH126"]
        );
        // An excluded course rules its branch out.
        assert_eq!(chain_for(&[], &["MATH127"]), ["MATH124", "MATH126"]);
    }

    /// Breaking a cycle through a branch drops that branch, so it is never offered.
    #[test]
    fn test_break_cycles_drops_the_branches_through_a_removed_edge() {
        let yaml = r#"
degree: {id: t, institution: T, program: T, total_credits: 9, gpa_minimum: 2.0}
requirements:
  core: {name: Core, type: all, courses: [AA101, BB101, CC101]}
courses:
  AA101: {title: A, prefix: AA, number: "101", credits: 3, prerequisites_raw: "(BB101 & CC101) | DD101"}
  BB101: {title: B, prefix: BB, number: "101", credits: 3, prerequisites_raw: "AA101"}
  CC101: {title: C, prefix: CC, number: "101", credits: 3}
  DD101: {title: D, prefix: DD, number: "101", credits: 3}
"#;
        let mut result = CourseGraph::from_degree_program(&fresh_program(yaml));
        assert_eq!(result.graph.get("AA101").unwrap().or_branches.len(), 1);
        let removed = result.graph.break_cycles(&result.cycles);
        assert!(
            removed.contains(&("AA101".to_string(), "BB101".to_string())),
            "{removed:?}"
        );
        let branches = &result.graph.get("AA101").unwrap().or_branches;
        assert_eq!(
            branches.values().flatten().collect::<Vec<_>>(),
            [&vec!["DD101".to_string()]],
            "the branch through the removed edge is gone; the other stands"
        );
        assert_eq!(
            result.graph.min_prerequisite_chain_with_exclusions(
                "AA101",
                &HashSet::new(),
                &HashSet::new()
            ),
            Some(vec!["DD101".to_string()])
        );
    }

    /// A degree parsed afresh for each graph: every `HashMap` gets its own hash keys, so
    /// building the graph many times in one process varies its iteration order the way
    /// separate processes do.
    fn fresh_program(yaml: &str) -> crate::core::DegreeProgram {
        crate::core::degree::parse_degree_auto(yaml)
            .expect("parses")
            .0
    }

    const TIED_CYCLE: &str = r#"
degree: {id: t, institution: T, program: T, total_credits: 12, gpa_minimum: 2.0}
requirements:
  core: {name: Core, type: all, courses: [CS152, CS163, CS200, CS300]}
courses:
  MATH127: {title: M, prefix: MATH, number: "127", credits: 3}
  CS152: {title: A, prefix: CS, number: "152", credits: 3, prerequisites_raw: "CS163 | MATH127"}
  CS163: {title: B, prefix: CS, number: "163", credits: 3, prerequisites_raw: "CS152 | MATH127"}
  CS200: {title: C, prefix: CS, number: "200", credits: 3, prerequisites_raw: "CS152"}
  CS300: {title: D, prefix: CS, number: "300", credits: 3, prerequisites_raw: "CS163"}
"#;

    #[test]
    fn test_a_tied_cycle_loses_the_same_edge_however_the_nodes_hash() {
        // CSU's shape: two courses offering each other as one option of an OR, so both
        // edges of the cycle score the same and the tie is decided by traversal order.
        let removed: std::collections::BTreeSet<Vec<(String, String)>> = (0..40)
            .map(|_| {
                let mut result = CourseGraph::from_degree_program(&fresh_program(TIED_CYCLE));
                assert_eq!(result.cycles.len(), 1);
                result.graph.break_cycles(&result.cycles)
            })
            .collect();
        assert_eq!(
            removed.len(),
            1,
            "a different edge was removed between builds: {removed:?}"
        );
    }

    #[test]
    fn test_or_groups_resolve_in_the_same_order_however_the_nodes_hash() {
        let yaml = r#"
degree: {id: t, institution: T, program: T, total_credits: 12, gpa_minimum: 2.0}
requirements:
  core: {name: Core, type: all, courses: [CS400]}
courses:
  A1: {title: A, prefix: A, number: "101", credits: 3}
  B1: {title: B, prefix: B, number: "101", credits: 3}
  C1: {title: C, prefix: C, number: "101", credits: 3}
  D1: {title: D, prefix: D, number: "101", credits: 3}
  E1: {title: E, prefix: E, number: "101", credits: 3}
  F1: {title: F, prefix: F, number: "101", credits: 3}
  CS400: {title: X, prefix: CS, number: "400", credits: 3, prerequisites_raw: "(A1 | B1) & (C1 | D1) & (E1 | F1)"}
"#;
        let chains: std::collections::BTreeSet<Option<Vec<String>>> = (0..40)
            .map(|_| {
                let result = CourseGraph::from_degree_program(&fresh_program(yaml));
                result.graph.min_prerequisite_chain_with_exclusions(
                    "CS400",
                    &HashSet::new(),
                    &HashSet::new(),
                )
            })
            .collect();
        assert_eq!(
            chains.len(),
            1,
            "the chain's order varied between builds: {chains:?}"
        );
    }

    #[test]
    fn test_break_cycles_removes_optional_edge_first() {
        let mut graph = CourseGraph::default();

        // Create a cycle: CS100 → CS200 → CS100
        // CS200 → CS100 is optional, CS100 → CS200 is required
        // Should remove the optional edge
        let mut cs100 = CourseNode::new("CS100".to_string(), None);
        cs100.prerequisites.push(PrerequisiteEdge {
            prerequisite: "CS200".to_string(),
            prereq_type: PrerequisiteType::Required,
            or_group: None,
        });
        graph.nodes.insert("CS100".to_string(), cs100);

        let mut cs200 = CourseNode::new("CS200".to_string(), None);
        cs200.prerequisites.push(PrerequisiteEdge {
            prerequisite: "CS100".to_string(),
            prereq_type: PrerequisiteType::Optional,
            or_group: Some(0),
        });
        graph.nodes.insert("CS200".to_string(), cs200);

        // Build reverse edges
        if let Some(cs100_node) = graph.nodes.get_mut("CS100") {
            cs100_node.dependents.push("CS200".to_string());
        }
        if let Some(cs200_node) = graph.nodes.get_mut("CS200") {
            cs200_node.dependents.push("CS100".to_string());
        }

        let cycles = vec![vec![
            "CS100".to_string(),
            "CS200".to_string(),
            "CS100".to_string(),
        ]];

        let removed = graph.break_cycles(&cycles);

        // Should remove the optional edge (CS200 → CS100)
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0], ("CS200".to_string(), "CS100".to_string()));

        // Graph should now have topological order
        assert!(!graph.has_cycles());
    }

    /// Break the cycles of courses given as `(key, prerequisites)`: the edges removed, and
    /// the graph.
    fn broken(courses: [(&str, &str); 3]) -> (Vec<(String, String)>, CourseGraph) {
        use std::fmt::Write;
        let mut yaml = String::from(
            "degree: {id: t, institution: T, name: T}\n\
             requirements:\n  core: {type: all, courses: [CS101, CS102, CS103]}\ncourses:\n",
        );
        for (key, prerequisites) in courses {
            writeln!(
                yaml,
                "  {key}: {{title: T, prefix: CS, number: \"{}\", credits: 3, \
                 prerequisites_raw: \"{prerequisites}\"}}",
                &key[2..]
            )
            .unwrap();
        }
        let (graph, removed) =
            CourseGraph::from_degree_program(&fresh_program(&yaml)).into_acyclic();
        (removed, graph)
    }

    fn edge(course: &str, prereq: &str) -> (String, String) {
        (course.to_string(), prereq.to_string())
    }

    #[test]
    fn test_dependents_are_listed_in_key_order() {
        use std::fmt::Write;
        let mut yaml = String::from(
            "degree: {id: t, institution: T, name: T}\nrequirements: {}\ncourses:\n  \
             CS100: {title: T, prefix: CS, number: '100', credits: 3}\n",
        );
        for n in 201..=212 {
            writeln!(
                yaml,
                "  CS{n}: {{title: T, prefix: CS, number: '{n}', credits: 3, \
                 prerequisites_raw: CS100}}"
            )
            .unwrap();
        }
        let (graph, _) = CourseGraph::from_degree_program(&fresh_program(&yaml)).into_acyclic();
        let expected: Vec<String> = (201..=212).map(|n| format!("CS{n}")).collect();
        assert_eq!(graph.get("CS100").unwrap().dependents, expected);
    }

    /// Two cycles through CS103: the search closes the longer one first and never goes
    /// round the shorter. It was left in the graph, and every plan with both of its courses
    /// failed its metrics and was skipped.
    #[test]
    fn test_break_cycles_leaves_no_cycle_behind() {
        let (removed, graph) = broken([
            ("CS101", "CS102 | CS103"),
            ("CS102", "CS103"),
            ("CS103", "CS101"),
        ]);
        assert_eq!(removed, [edge("CS101", "CS102"), edge("CS101", "CS103")]);
        assert!(!graph.has_cycles());
        crate::test_util::assert_empty(&graph.detect_cycles());
    }

    /// One edge is in both cycles, so removing it breaks both; the required edge that
    /// closes the second is not taken as well.
    #[test]
    fn test_break_cycles_removes_nothing_from_a_cycle_already_broken() {
        let (removed, graph) = broken([
            ("CS101", "CS102 | CS104"),
            ("CS102", "CS101 & CS103"),
            ("CS103", "CS101"),
        ]);
        assert_eq!(removed, [edge("CS101", "CS102")]);
        assert!(!graph.has_cycles());
        assert!(graph.is_true_prerequisite_of("CS101", "CS103"));
    }

    #[test]
    fn test_break_cycles_handles_multiple_cycles() {
        let mut graph = CourseGraph::default();

        // Create two separate cycles
        // Cycle 1: A → B → A
        // Cycle 2: C → D → C

        let mut a = CourseNode::new("A".to_string(), None);
        a.prerequisites.push(PrerequisiteEdge {
            prerequisite: "B".to_string(),
            prereq_type: PrerequisiteType::Optional,
            or_group: Some(0),
        });
        graph.nodes.insert("A".to_string(), a);

        let mut b = CourseNode::new("B".to_string(), None);
        b.prerequisites.push(PrerequisiteEdge {
            prerequisite: "A".to_string(),
            prereq_type: PrerequisiteType::Optional,
            or_group: Some(0),
        });
        graph.nodes.insert("B".to_string(), b);

        let mut c = CourseNode::new("C".to_string(), None);
        c.prerequisites.push(PrerequisiteEdge {
            prerequisite: "D".to_string(),
            prereq_type: PrerequisiteType::Optional,
            or_group: Some(1),
        });
        graph.nodes.insert("C".to_string(), c);

        let mut d = CourseNode::new("D".to_string(), None);
        d.prerequisites.push(PrerequisiteEdge {
            prerequisite: "C".to_string(),
            prereq_type: PrerequisiteType::Optional,
            or_group: Some(1),
        });
        graph.nodes.insert("D".to_string(), d);

        let cycles = vec![
            vec!["A".to_string(), "B".to_string(), "A".to_string()],
            vec!["C".to_string(), "D".to_string(), "C".to_string()],
        ];

        let removed = graph.break_cycles(&cycles);

        // Should remove one edge from each cycle
        assert_eq!(removed.len(), 2);
    }

    /// The graph of courses with these prerequisites.
    fn graph_of(courses: &[(String, Option<String>)]) -> CourseGraph {
        let courses = courses.iter().map(|(key, needs)| {
            let mut course = Course::new(key.clone(), key.clone(), "1".to_string(), 3.0);
            course.prerequisites_raw.clone_from(needs);
            (key.clone(), course)
        });
        let program = DegreeProgram {
            degree: crate::core::models::Degree::default(),
            requirements: HashMap::new(),
            courses: courses.collect(),
            conversion_warnings: Vec::new(),
            corrections_applied: Vec::new(),
        };
        CourseGraph::from_degree_program(&program).graph
    }

    /// `terms` terms of two courses, each of which needs one of the two before it, or both.
    fn ladder(terms: usize, between: char) -> CourseGraph {
        let courses = (0..terms).flat_map(|term| ["A", "B"].map(|side| (side, term)));
        let courses: Vec<(String, Option<String>)> = courses
            .map(|(side, term)| {
                let before = term.checked_sub(1);
                let needs = before.map(|before| format!("A{before} {between} B{before}"));
                (format!("{side}{term}"), needs)
            })
            .collect();
        graph_of(&courses)
    }

    #[test]
    fn a_course_is_looked_at_once_and_not_on_every_way_to_it() {
        // There are 2^60 ways, so this ends only if they are not walked.
        for (between, courses) in [('|', 59), ('&', 118)] {
            let graph = ladder(60, between);
            assert_eq!(graph.min_prerequisite_depth("A59"), Some(59), "{between}");
            let chain = graph.min_prerequisite_chain("A59").expect("a chain");
            assert_eq!(chain.len(), courses, "{between}");
            let structured = graph.structured_prerequisite_chain("A59").expect("a chain");
            assert_eq!(structured.total_courses, courses, "{between}");
            assert_eq!(structured.branches[0].len(), courses);
            assert_eq!(
                structured.branches[0].last().map(String::as_str),
                Some("A58")
            );
        }
        // A small one has all its branches, as long as there is work left for it.
        let graph = ladder(4, '&');
        let whole = graph.structured_prerequisite_chain("A3").expect("a chain");
        let mut left = 100;
        assert_eq!(
            graph
                .structured_prerequisite_chain_within("A3", &mut left)
                .as_ref(),
            Some(&whole)
        );
        assert!((1..100).contains(&left), "{left}");
        // The work: 15 courses looked at, and chains of 6, of 4 twice and of 2 four times.
        assert_eq!(100 - left, 15 + 6 + 2 * 4 + 4 * 2);
        let mut none = 5;
        let cut = graph
            .structured_prerequisite_chain_within("A3", &mut none)
            .expect("a chain");
        assert_eq!((none, cut.branches.len(), cut.total_courses), (0, 1, 6));
    }

    /// The answers for several courses are those for each of them, with a cycle too.
    #[test]
    fn depths_are_the_same_together_and_apart() {
        let needs = [
            ("A", None),
            ("B", Some("A | C")),
            ("C", Some("B & A")),
            ("D", Some("C")),
        ];
        let needs = needs.map(|(course, needs)| (course.to_string(), needs.map(str::to_string)));
        let graph = graph_of(&needs);
        let courses = ["D", "C", "B", "A", "GONE"].map(str::to_string);
        let apart = courses
            .iter()
            .map(|course| graph.min_prerequisite_depth(course));
        assert_eq!(
            graph.min_prerequisite_depths(&courses),
            apart.collect::<Vec<_>>()
        );
    }

    /// A real search works out up to 49 courses, and one with cycles must not be cut there.
    #[test]
    fn the_limits_are_above_what_a_real_degree_takes() {
        const { assert!(MOST_STEPS_AROUND_CYCLES >= 1_000) };
        const { assert!(MOST_STRUCTURED_STEPS >= 60_000) };
    }

    /// Each course needs any two of the twelve, itself among them, in as many ways as there are.
    #[test]
    fn a_tangle_of_cycles_is_not_walked_every_way() {
        let courses: Vec<(String, Option<String>)> = (0..12)
            .map(|course| {
                let ways = (0..12).map(|a| format!("(T{a} & T{})", (a + course + 1) % 12));
                (
                    format!("T{course}"),
                    Some(ways.collect::<Vec<_>>().join(" | ")),
                )
            })
            .collect();
        let graph = graph_of(&courses);
        // No way ends, so there is no chain.
        assert_eq!(graph.min_prerequisite_chain("T0"), None);
        assert_eq!(graph.min_prerequisite_depth("T0"), None);
        assert_eq!(graph.structured_prerequisite_chain("T0"), None);
    }

    /// Kept answers are the ones that walking every way gives, in graphs with cycles too.
    #[test]
    fn answers_that_are_kept_are_those_of_a_walk_without_keeping() {
        let mut state = 0x2545_F491_4F6C_DD1D_u64;
        let mut below = |most: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            usize::try_from(state % most as u64).expect("small")
        };
        let mut with_cycles = 0;
        for _ in 0..600 {
            let count = 3 + below(5);
            let courses: Vec<(String, Option<String>)> = (0..count)
                .map(|course| {
                    let needs = (0..below(4)).map(|place| {
                        // Mostly one of those before it, and at times any, itself included.
                        let needed = if below(4) == 0 {
                            below(count)
                        } else {
                            below(course.max(1))
                        };
                        let sign = [" & ", " | "][below(2)];
                        format!("{}C{needed}", if place == 0 { "" } else { sign })
                    });
                    let needs: String = needs.collect();
                    (format!("C{course}"), (!needs.is_empty()).then_some(needs))
                })
                .collect();
            let graph = graph_of(&courses);
            with_cycles += usize::from(graph.has_cycles());
            let (plan, exclude) = (
                HashSet::from(["C1".to_string()]),
                HashSet::from(["C2".to_string()]),
            );
            for (course, _) in &courses {
                let depth = |walk: &mut Walk<usize>| graph.min_depth_recursive(course, walk);
                let chain = |walk: &mut Walk<Vec<String>>| {
                    graph.min_chain_recursive_with_exclusions(
                        course,
                        Some("C"),
                        &plan,
                        &exclude,
                        walk,
                    )
                };
                assert_eq!(
                    depth(&mut Walk::default()),
                    depth(&mut Walk::that_keeps_nothing()),
                    "{courses:?}"
                );
                assert_eq!(
                    chain(&mut Walk::default()),
                    chain(&mut Walk::that_keeps_nothing()),
                    "{course} in {courses:?}"
                );
            }
        }
        assert!(with_cycles > 100, "{with_cycles}");
    }
}
