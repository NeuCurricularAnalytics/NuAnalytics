//! Complexity and curriculum metrics

use crate::core::models::DAG;
use std::collections::{HashMap, HashSet, VecDeque};

/// Delay factor per course keyed by course code (e.g., "CS2510").
pub type DelayByCourse = HashMap<String, usize>;

/// Blocking factor per course keyed by course code (e.g., "CS2510").
pub type BlockingByCourse = HashMap<String, usize>;

/// Structural complexity per course keyed by course code (e.g., "CS2510").
pub type ComplexityByCourse = HashMap<String, usize>;

/// Centrality per course keyed by course code (e.g., "CS2510").
pub type CentralityByCourse = HashMap<String, usize>;

/// Chain length per course keyed by course code (e.g., "CS2510").
///
/// Chain length is the number of courses in the longest incoming prerequisite
/// chain up to and including the course itself. A standalone course has a
/// chain length of 1; a course with one prerequisite has a chain length of 2,
/// and so on. This answers "how many semesters deep into the program is this
/// course?" independent of what comes after it.
pub type ChainLengthByCourse = HashMap<String, usize>;

/// A course that holds up others, and how many.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct BlockingCourse {
    /// Its key.
    pub course: String,
    /// How many courses it holds up.
    pub blocking: usize,
}

/// What a plan's complexity is made of. Two plans with the same complexity can be hard for
/// different reasons: courses on long sequences, or courses that hold up many others.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComplexityParts {
    /// The delay factors of all courses added up. Not the longest delay, which is that of the
    /// longest single chain.
    pub total_delay: usize,
    /// The blocking factors of all courses added up.
    pub total_blocking: usize,
    /// The course that holds up the most others. The first by name where several hold up as
    /// many, and none where no course holds up another.
    pub highest_blocking: Option<BlockingCourse>,
}

impl ComplexityParts {
    /// The parts of a plan with these courses.
    #[must_use]
    pub fn of(courses: &CurriculumMetrics) -> Self {
        let blocking = courses.iter().map(|(key, course)| (key, course.blocking));
        let highest = blocking.max_by(|(a, more), (b, less)| more.cmp(less).then(b.cmp(a)));
        Self {
            total_delay: courses.values().map(|course| course.delay).sum(),
            total_blocking: courses.values().map(|course| course.blocking).sum(),
            highest_blocking: highest.filter(|(_, blocking)| *blocking > 0).map(
                |(key, blocking)| BlockingCourse {
                    course: key.clone(),
                    blocking,
                },
            ),
        }
    }

    /// The part of the complexity that comes from courses holding up others. `None` for a
    /// plan without courses.
    #[must_use]
    pub fn blocking_share(&self) -> Option<f64> {
        let complexity = self.total_delay + self.total_blocking;
        // Sums over the courses of one plan, far below where an f64 stops being exact.
        #[allow(clippy::cast_precision_loss)]
        (complexity > 0).then(|| self.total_blocking as f64 / complexity as f64)
    }

    /// These as the outputs give them for a plan.
    #[must_use]
    pub fn report(&self) -> ComplexityPartsReport {
        ComplexityPartsReport {
            total_delay: self.total_delay,
            total_blocking: self.total_blocking,
            blocking_share: self.blocking_share(),
            highest_blocking_course: self.highest_blocking.clone(),
        }
    }
}

/// [`ComplexityParts`] as the outputs give them for a plan.
#[derive(Debug, Clone, serde::Serialize)]
pub struct ComplexityPartsReport {
    /// The delay factors of all courses added up.
    pub total_delay: usize,
    /// The blocking factors of all courses added up.
    pub total_blocking: usize,
    /// The part of the complexity that is blocking.
    pub blocking_share: Option<f64>,
    /// The course that holds up the most others.
    pub highest_blocking_course: Option<BlockingCourse>,
}

/// Metrics for a single course
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CourseMetrics {
    /// Delay factor (longest requisite path length in vertices)
    pub delay: usize,
    /// Blocking factor (number of courses blocked)
    pub blocking: usize,
    /// Structural complexity (delay + blocking)
    pub complexity: usize,
    /// Centrality (sum of path lengths through this course)
    pub centrality: usize,
    /// Chain length (longest incoming prerequisite chain, including this course)
    pub chain_length: usize,
}

impl CourseMetrics {
    /// Get all metrics as a tuple for convenient unpacking.
    ///
    /// # Returns
    /// A tuple of (complexity, blocking, delay, centrality) in export order.
    #[must_use]
    pub const fn as_export_tuple(&self) -> (usize, usize, usize, usize) {
        (self.complexity, self.blocking, self.delay, self.centrality)
    }
}

/// All metrics for a curriculum, keyed by course code
pub type CurriculumMetrics = HashMap<String, CourseMetrics>;

/// Compute all metrics for every course in the requisite graph.
///
/// # Errors
///
/// Returns an error if the graph contains a cycle.
pub fn compute_all_metrics(dag: &DAG) -> Result<CurriculumMetrics, String> {
    let delay = compute_delay(dag)?;
    let blocking = compute_blocking(dag)?;
    let complexity = compute_complexity(&delay, &blocking)?;
    let centrality = compute_centrality(dag)?;
    let chain_length = compute_chain_length(dag)?;

    let mut metrics = CurriculumMetrics::new();

    for course in &dag.courses {
        let delay_val = delay.get(course).copied().unwrap_or(0);
        let blocking_val = blocking.get(course).copied().unwrap_or(0);
        let complexity_val = complexity.get(course).copied().unwrap_or(0);
        let centrality_val = centrality.get(course).copied().unwrap_or(0);
        let chain_length_val = chain_length.get(course).copied().unwrap_or(1);

        metrics.insert(
            course.clone(),
            CourseMetrics {
                delay: delay_val,
                blocking: blocking_val,
                complexity: complexity_val,
                centrality: centrality_val,
                chain_length: chain_length_val,
            },
        );
    }

    Ok(metrics)
}

/// Compute the delay factor for every course in the requisite graph.
///
/// The delay factor of a course is the length (in vertices) of the longest
/// path in the requisite DAG that contains that course. Both prerequisites
/// and corequisites are treated as edges when forming paths.
///
/// # Errors
///
/// Returns an error if the graph contains a cycle because longest-path
/// computation assumes a DAG.
pub fn compute_delay(dag: &DAG) -> Result<DelayByCourse, String> {
    let outgoing = build_outgoing_edges(dag);
    let indegree = build_indegree_counts(dag);

    let topo_order = topological_order(&dag.courses, &outgoing, &indegree)
        .map_err(|e| format!("cannot compute delay factors: {e}"))?;
    let longest_to = longest_paths_to(&topo_order, dag);
    let longest_from = longest_paths_from(&topo_order, &outgoing);

    let delays = dag
        .courses
        .iter()
        .map(|course| {
            let to_len = longest_to.get(course).copied().unwrap_or(0);
            let from_len = longest_from.get(course).copied().unwrap_or(0);
            (course.clone(), to_len + from_len + 1)
        })
        .collect();

    Ok(delays)
}

/// The courses of the longest path, from its first to its last: as many as the longest delay.
///
/// It starts at the course of that delay that blocks the most, ties going to the first key.
/// A delay is that of the longest path *through* a course, so the course after next can have the
/// same one: only its chain length tells the next course of the path from a shortcut.
#[must_use]
pub fn longest_chain(dag: &DAG, metrics: &CurriculumMetrics) -> Vec<String> {
    let longest = metrics.values().map(|m| m.delay).max().unwrap_or(0);
    let mut next = metrics
        .iter()
        .filter(|(_, m)| m.delay == longest)
        .max_by(|(ka, ma), (kb, mb)| ma.blocking.cmp(&mb.blocking).then_with(|| kb.cmp(ka)));
    let mut chain = Vec::new();
    while let Some((course, at)) = next {
        chain.push(course.clone());
        let needed_by = [dag.get_dependents(course), dag.get_coreq_dependents(course)];
        let needed_by = needed_by.into_iter().flatten().flatten();
        next = needed_by
            .filter_map(|dependent| metrics.get_key_value(dependent))
            .filter(|(_, m)| m.delay == longest && m.chain_length == at.chain_length + 1)
            // By key and not by place: the courses of a curriculum CSV come in no fixed order.
            .max_by(|(one, _), (other, _)| one.cmp(other));
    }
    chain
}

/// Compute the blocking factor for every course in the requisite graph.
///
/// The blocking factor of a course is the number of other courses in the
/// curriculum that are reachable from it (i.e., courses that have this course
/// somewhere in their prerequisite or corequisite chain). A high blocking factor
/// indicates a gateway course that blocks access to many other courses.
///
/// # Errors
///
/// Returns an error if the graph contains a cycle (though blocking factor
/// computation itself doesn't strictly require acyclicity, we verify it for
/// consistency with other metrics).
pub fn compute_blocking(dag: &DAG) -> Result<BlockingByCourse, String> {
    let outgoing = build_outgoing_edges(dag);
    let indegree = build_indegree_counts(dag);

    // Verify DAG is acyclic
    let _ = topological_order(&dag.courses, &outgoing, &indegree)
        .map_err(|e| format!("cannot compute blocking factors: {e}"))?;

    let blocking = dag
        .courses
        .iter()
        .map(|course| {
            let reachable_count = count_reachable(course, &outgoing);
            (course.clone(), reachable_count)
        })
        .collect();

    Ok(blocking)
}

/// Compute the structural complexity for every course.
///
/// Structural complexity is defined as the sum of delay factor and blocking
/// factor. It captures both the length of prerequisite chains leading to a
/// course (delay) and the number of courses that depend on it (blocking).
///
/// # Errors
///
/// Returns an error if the input maps have mismatched keys.
pub fn compute_complexity(
    delay: &DelayByCourse,
    blocking: &BlockingByCourse,
) -> Result<ComplexityByCourse, String> {
    let mut complexity = HashMap::new();

    for (course, delay_val) in delay {
        let blocking_val = blocking
            .get(course)
            .ok_or_else(|| format!("Course '{course}' missing from blocking map"))?;

        complexity.insert(course.clone(), delay_val + blocking_val);
    }

    Ok(complexity)
}

/// Compute the centrality for every course in the requisite graph.
///
/// Centrality of a course is the sum of the lengths of all source-to-sink paths
/// that pass through that course. Source and sink vertices have centrality 0.
/// This metric identifies courses that are central to many pathways through
/// the curriculum.
///
/// The paths are counted and not walked: a ladder of 24 levels, each needing both courses of
/// the one before, has 16 million of them. A sum too large for a `usize` is the largest one.
///
/// # Errors
///
/// Returns an error if the graph contains a cycle.
pub fn compute_centrality(dag: &DAG) -> Result<CentralityByCourse, String> {
    let outgoing = build_outgoing_edges(dag);
    let incoming = build_incoming_edges(dag);
    let indegree = build_indegree_counts(dag);

    let order = topological_order(&dag.courses, &outgoing, &indegree)
        .map_err(|e| format!("cannot compute centrality: {e}"))?;
    let up_to = count_paths(order.iter(), &incoming);
    let on_from = count_paths(order.iter().rev(), &outgoing);

    let is_between = |course: &String| {
        let has = |edges: &HashMap<String, Vec<String>>| {
            edges.get(course).is_some_and(|others| !others.is_empty())
        };
        has(&incoming) && has(&outgoing)
    };
    let centrality = dag.courses.iter().map(|course| {
        let through = match (up_to.get(course), on_from.get(course)) {
            (Some(before), Some(after)) if is_between(course) => before.joined_courses(after),
            _ => 0,
        };
        (course.clone(), through)
    });
    Ok(centrality.collect())
}

/// The paths that start or end at one course.
#[derive(Debug, Clone, Copy)]
struct Paths {
    /// How many there are.
    count: u64,
    /// How many courses they have in all, that one counted in each.
    courses: u64,
}

impl Paths {
    /// Courses, in all, on the paths that go on along one of `after` where one of these ends.
    /// The course they meet at is in both.
    fn joined_courses(&self, after: &Self) -> usize {
        let [count, courses] = [self.count, self.courses].map(u128::from);
        let [after_count, after_courses] = [after.count, after.courses].map(u128::from);
        // Taken off first, so that nothing wraps: each path has the course itself.
        let before = (courses - count) * after_count;
        usize::try_from(before.saturating_add(count * after_courses)).unwrap_or(usize::MAX)
    }
}

/// The paths between each course and the far ends of the graph, by way of `neighbors`. The
/// courses come in an `order` that has the neighbors of each before it.
fn count_paths<'a>(
    order: impl Iterator<Item = &'a String>,
    neighbors: &HashMap<String, Vec<String>>,
) -> HashMap<&'a String, Paths> {
    let mut counted: HashMap<&String, Paths> = HashMap::new();
    for course in order {
        let nearer = neighbors.get(course).into_iter().flatten();
        let through: Vec<Paths> = nearer.filter_map(|c| counted.get(c).copied()).collect();
        let sum = |of: fn(&Paths) -> u64| through.iter().map(of).fold(0, u64::saturating_add);
        let count = if through.is_empty() {
            1
        } else {
            sum(|p| p.count)
        };
        let courses = sum(|p| p.courses).saturating_add(count);
        counted.insert(course, Paths { count, courses });
    }
    counted
}

/// Compute the chain length for every course in the requisite graph.
///
/// Chain length is the number of courses in the longest incoming prerequisite
/// chain ending at (and including) the course. A standalone course with no
/// prerequisites has a chain length of 1; a course one step deep has 2; etc.
///
/// This differs from delay factor, which measures the longest *full* path
/// through the course (both incoming prerequisites and outgoing dependents).
/// Chain length only looks backwards — it answers "how far into the program
/// must a student get before they can take this course?"
///
/// # Errors
///
/// Returns an error if the graph contains a cycle.
pub fn compute_chain_length(dag: &DAG) -> Result<ChainLengthByCourse, String> {
    let outgoing = build_outgoing_edges(dag);
    let indegree = build_indegree_counts(dag);
    let topo_order = topological_order(&dag.courses, &outgoing, &indegree)
        .map_err(|e| format!("cannot compute chain lengths: {e}"))?;
    let longest_to = longest_paths_to(&topo_order, dag);

    let chain_lengths = dag
        .courses
        .iter()
        .map(|course| {
            let incoming_edges = longest_to.get(course).copied().unwrap_or(0);
            (course.clone(), incoming_edges + 1)
        })
        .collect();

    Ok(chain_lengths)
}

/// Collect related courses (prerequisites and corequisites) for a given course.
///
/// This is a helper function used by `build_incoming_edges()`, `build_outgoing_edges()`,
/// and `build_indegree_counts()` to centralize the logic of extracting prerequisite and
/// corequisite relationships from different parts of the DAG structure.
///
/// # Arguments
/// * `course` - The course key to get relationships for
/// * `primary_map` - First map to check (usually dependencies or dependents)
/// * `secondary_map` - Second map to check (usually corequisites or `coreq_dependents`)
///
/// # Returns
/// A sorted vector of all related course keys
fn collect_and_sort_related_courses(
    course: &str,
    primary_map: &HashMap<String, Vec<String>>,
    secondary_map: &HashMap<String, Vec<String>>,
) -> Vec<String> {
    let mut neighbors: HashSet<String> = HashSet::new();

    if let Some(related) = primary_map.get(course) {
        neighbors.extend(related.iter().cloned());
    }

    if let Some(related) = secondary_map.get(course) {
        neighbors.extend(related.iter().cloned());
    }

    let mut sorted: Vec<String> = neighbors.into_iter().collect();
    sorted.sort();
    sorted
}

/// Count the number of courses reachable from a given course via breadth-first search
///
/// # Arguments
/// * `start` - The course key to start from
/// * `outgoing` - Map of outgoing edges from each course
///
/// # Returns
/// The count of reachable courses (excluding the start course itself)
fn count_reachable(start: &str, outgoing: &HashMap<String, Vec<String>>) -> usize {
    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();

    queue.push_back(start.to_string());
    visited.insert(start.to_string());

    while let Some(course) = queue.pop_front() {
        if let Some(neighbors) = outgoing.get(&course) {
            for neighbor in neighbors {
                if visited.insert(neighbor.clone()) {
                    queue.push_back(neighbor.clone());
                }
            }
        }
    }

    // Subtract 1 because we don't count the starting course itself
    visited.len() - 1
}

/// Build a map of incoming edges (prerequisites and corequisites) for each course
///
/// # Arguments
/// * `dag` - The directed acyclic graph of course prerequisites
///
/// # Returns
/// A map from each course to its sorted list of prerequisite and corequisite courses
fn build_incoming_edges(dag: &DAG) -> HashMap<String, Vec<String>> {
    let mut incoming = HashMap::new();

    for course in &dag.courses {
        let related =
            collect_and_sort_related_courses(course, &dag.dependencies, &dag.corequisites);
        incoming.insert(course.clone(), related);
    }

    incoming
}

/// Build a map of outgoing edges (dependents) for each course
///
/// Creates the reverse graph where edges point from prerequisites to courses that require them.
///
/// # Arguments
/// * `dag` - The directed acyclic graph of course prerequisites
///
/// # Returns
/// A map from each course to its sorted list of dependent courses
fn build_outgoing_edges(dag: &DAG) -> HashMap<String, Vec<String>> {
    let mut outgoing = HashMap::new();

    for course in &dag.courses {
        let related =
            collect_and_sort_related_courses(course, &dag.dependents, &dag.coreq_dependents);
        outgoing.insert(course.clone(), related);
    }

    outgoing
}

/// Calculate the in-degree (number of incoming edges) for each course
///
/// The in-degree represents how many prerequisites and corequisites a course has.
///
/// # Arguments
/// * `dag` - The directed acyclic graph of course prerequisites
///
/// # Returns
/// A map from each course to its in-degree count
fn build_indegree_counts(dag: &DAG) -> HashMap<String, usize> {
    let mut indegree = HashMap::new();

    for course in &dag.courses {
        let related =
            collect_and_sort_related_courses(course, &dag.dependencies, &dag.corequisites);
        indegree.insert(course.clone(), related.len());
    }

    indegree
}

/// Compute a topological ordering of courses using Kahn's algorithm
///
/// # Arguments
/// * `courses` - List of all course keys
/// * `outgoing` - Map of outgoing edges from each course
/// * `indegree` - Map of in-degree counts for each course
///
/// # Returns
/// A topologically sorted list of courses
///
/// # Errors
/// Returns an error if a cycle is detected in the graph
fn topological_order(
    courses: &[String],
    outgoing: &HashMap<String, Vec<String>>,
    indegree: &HashMap<String, usize>,
) -> Result<Vec<String>, String> {
    let mut indegree_mut = indegree.clone();
    let mut queue: VecDeque<String> = courses
        .iter()
        .filter(|c| indegree_mut.get(*c).copied().unwrap_or(0) == 0)
        .cloned()
        .collect();

    let mut order = Vec::with_capacity(courses.len());

    while let Some(course) = queue.pop_front() {
        order.push(course.clone());

        if let Some(children) = outgoing.get(&course) {
            for child in children {
                let entry = indegree_mut
                    .get_mut(child)
                    .ok_or_else(|| format!("Course '{child}' missing from indegree map"))?;

                if *entry > 0 {
                    *entry -= 1;
                }

                if *entry == 0 {
                    queue.push_back(child.clone());
                }
            }
        }
    }

    if order.len() != courses.len() {
        // Names the unorderable courses and stays operation-free: this helper serves
        // delay, blocking, centrality and chain-length, so claiming "cannot compute
        // delay factors" misreported three of its four callers. Each caller adds its
        // own verb.
        const MAX_LISTED: usize = 10;
        let ordered: std::collections::HashSet<&String> = order.iter().collect();
        let mut unordered: Vec<&str> = courses
            .iter()
            .filter(|c| !ordered.contains(c))
            .map(String::as_str)
            .collect();
        unordered.sort_unstable();
        let listed = if unordered.len() > MAX_LISTED {
            format!(
                "{}, … and {} more",
                unordered[..MAX_LISTED].join(", "),
                unordered.len() - MAX_LISTED
            )
        } else {
            unordered.join(", ")
        };
        return Err(format!(
            "cycle detected in requisite graph: {} of {} courses could not be ordered ({listed})",
            unordered.len(),
            courses.len()
        ));
    }

    Ok(order)
}

/// Compute the longest path length from any root to each course
///
/// Uses dynamic programming over the topological order to find the longest
/// incoming path to each course.
///
/// # Arguments
/// * `topo_order` - Topologically sorted list of courses
/// * `dag` - The directed acyclic graph of course prerequisites
///
/// # Returns
/// A map from each course to its longest incoming path length
fn longest_paths_to(topo_order: &[String], dag: &DAG) -> HashMap<String, usize> {
    let mut longest = HashMap::new();

    for course in topo_order {
        let mut best = 0usize;

        if let Some(prereqs) = dag.dependencies.get(course) {
            for parent in prereqs {
                let candidate = longest.get(parent).copied().unwrap_or(0) + 1;
                if candidate > best {
                    best = candidate;
                }
            }
        }

        if let Some(coreqs) = dag.corequisites.get(course) {
            for parent in coreqs {
                let candidate = longest.get(parent).copied().unwrap_or(0) + 1;
                if candidate > best {
                    best = candidate;
                }
            }
        }

        longest.insert(course.clone(), best);
    }

    longest
}

/// Compute the longest path length from each course to any leaf
///
/// Uses dynamic programming over the reverse topological order to find the
/// longest outgoing path from each course.
///
/// # Arguments
/// * `topo_order` - Topologically sorted list of courses
/// * `outgoing` - Map of outgoing edges from each course
///
/// # Returns
/// A map from each course to its longest outgoing path length
fn longest_paths_from(
    topo_order: &[String],
    outgoing: &HashMap<String, Vec<String>>,
) -> HashMap<String, usize> {
    let mut longest = HashMap::new();

    for course in topo_order.iter().rev() {
        let mut best = 0usize;

        if let Some(children) = outgoing.get(course) {
            for child in children {
                let candidate = longest.get(child).copied().unwrap_or(0) + 1;
                if candidate > best {
                    best = candidate;
                }
            }
        }

        longest.insert(course.clone(), best);
    }

    longest
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::planner::parse_curriculum_csv;

    /// Path to the canonical sample curriculum used by the `matches_sample_*`
    /// regression tests. Lives under `samples/planner-output/correct/` after
    /// the directory was reorganised (commit `cb9c82a`).
    const SAMPLE_CURRICULUM_CSV: &str =
        "samples/planner-output/correct/Colostate_CSDegree_w_metrics.csv";

    /// Parse the canonical sample CSV.  Used by the four `matches_sample_*`
    /// tests; centralised so the path lives in one place.
    fn sample_school() -> crate::core::models::School {
        parse_curriculum_csv(SAMPLE_CURRICULUM_CSV).expect("parse sample curriculum")
    }

    /// Fresh `HashMap`s iterate in different orders; the answer must not.
    #[test]
    fn the_longest_chain_breaks_a_tie_by_blocking_and_then_by_key() {
        let tied = CourseMetrics {
            delay: 3,
            blocking: 2,
            complexity: 5,
            centrality: 0,
            chain_length: 1,
        };
        for _ in 0..32 {
            let mut metrics: CurriculumMetrics = ["CS300", "CS200", "CS100"]
                .into_iter()
                .map(|course| (course.to_string(), tied.clone()))
                .collect();
            // Blocking decides before the key: CS050 sorts first but blocks less.
            let less = CourseMetrics {
                blocking: 1,
                ..tied.clone()
            };
            metrics.insert("CS050".to_string(), less);
            assert_eq!(longest_chain(&DAG::new(), &metrics), ["CS100"]);
        }
    }

    /// CS102 needs CS101, and CS103 needs both: all three have delay 3, and the path is not
    /// CS101 to CS103.
    #[test]
    fn the_longest_chain_does_not_take_a_shortcut() {
        let mut dag = DAG::new();
        for (course, prerequisite) in [("CS102", "CS101"), ("CS103", "CS101"), ("CS103", "CS102")] {
            dag.add_course(course.to_string());
            dag.add_course(prerequisite.to_string());
            dag.add_prerequisite(course.to_string(), prerequisite);
        }
        let metrics = compute_all_metrics(&dag).expect("no cycle");
        assert_eq!(longest_chain(&dag, &metrics), ["CS101", "CS102", "CS103"]);

        // Two courses that would do as the next one, added in either order.
        for order in [["B", "C"], ["C", "B"]] {
            let mut dag = DAG::new();
            for course in order {
                dag.add_course(course.to_string());
                dag.add_course("A".to_string());
                dag.add_prerequisite(course.to_string(), "A");
            }
            let metrics = compute_all_metrics(&dag).expect("no cycle");
            assert_eq!(longest_chain(&dag, &metrics), ["A", "C"]);
        }
        crate::test_util::assert_empty(&longest_chain(&DAG::new(), &CurriculumMetrics::new()));
    }

    #[test]
    fn computes_delay_on_simple_dag() {
        let mut dag = DAG::new();
        dag.add_prerequisite("B".to_string(), "A");
        dag.add_prerequisite("D".to_string(), "B");
        dag.add_prerequisite("C".to_string(), "A");

        let delays = compute_delay(&dag).expect("delay factors");

        assert_eq!(delays.get("A"), Some(&3));
        assert_eq!(delays.get("B"), Some(&3));
        assert_eq!(delays.get("C"), Some(&2));
        assert_eq!(delays.get("D"), Some(&3));
    }

    #[test]
    fn counts_corequisites_as_edges() {
        let mut dag = DAG::new();
        dag.add_corequisite("B".to_string(), "A");
        dag.add_prerequisite("C".to_string(), "B");

        let delays = compute_delay(&dag).expect("delay factors");

        assert_eq!(delays.get("A"), Some(&3));
        assert_eq!(delays.get("B"), Some(&3));
        assert_eq!(delays.get("C"), Some(&3));
    }

    #[test]
    fn matches_sample_delay_values() {
        let school = sample_school();
        let dag = school.build_dag();
        let delays = compute_delay(&dag).expect("delay factors");

        assert_eq!(delays.get("MATH156"), Some(&3));
        assert_eq!(delays.get("CS165"), Some(&6));
        assert_eq!(delays.get("CO150"), Some(&2));
        assert_eq!(delays.get("CS320"), Some(&4));
    }

    #[test]
    fn computes_blocking_on_simple_dag() {
        let mut dag = DAG::new();
        dag.add_prerequisite("B".to_string(), "A");
        dag.add_prerequisite("D".to_string(), "B");
        dag.add_prerequisite("C".to_string(), "A");

        let blocking = compute_blocking(&dag).expect("blocking factors");

        // A blocks B, C, D (3 courses)
        assert_eq!(blocking.get("A"), Some(&3));
        // B blocks D (1 course)
        assert_eq!(blocking.get("B"), Some(&1));
        // C blocks nothing
        assert_eq!(blocking.get("C"), Some(&0));
        // D blocks nothing
        assert_eq!(blocking.get("D"), Some(&0));
    }

    #[test]
    fn blocking_counts_corequisites() {
        let mut dag = DAG::new();
        dag.add_corequisite("B".to_string(), "A");
        dag.add_prerequisite("C".to_string(), "B");

        let blocking = compute_blocking(&dag).expect("blocking factors");

        // A blocks B and C (via coreq edge to B)
        assert_eq!(blocking.get("A"), Some(&2));
        // B blocks C
        assert_eq!(blocking.get("B"), Some(&1));
        // C blocks nothing
        assert_eq!(blocking.get("C"), Some(&0));
    }

    #[test]
    fn matches_sample_blocking_values() {
        let school = sample_school();
        let dag = school.build_dag();
        let blocking = compute_blocking(&dag).expect("blocking factors");

        assert_eq!(blocking.get("MATH156"), Some(&6));
        assert_eq!(blocking.get("CS150B"), Some(&16));
        assert_eq!(blocking.get("CS165"), Some(&11));
        assert_eq!(blocking.get("CS220"), Some(&2));
    }

    #[test]
    fn computes_complexity_from_delay_and_blocking() {
        let mut dag = DAG::new();
        dag.add_prerequisite("B".to_string(), "A");
        dag.add_prerequisite("C".to_string(), "B");

        let delay = compute_delay(&dag).expect("delay");
        let blocking = compute_blocking(&dag).expect("blocking");
        let complexity = compute_complexity(&delay, &blocking).expect("complexity");

        // A: delay=3, blocking=2, complexity=5
        assert_eq!(complexity.get("A"), Some(&5));
        // B: delay=3, blocking=1, complexity=4
        assert_eq!(complexity.get("B"), Some(&4));
        // C: delay=3, blocking=0, complexity=3
        assert_eq!(complexity.get("C"), Some(&3));
    }

    #[test]
    fn matches_sample_complexity_values() {
        let school = sample_school();
        let dag = school.build_dag();

        let delay = compute_delay(&dag).expect("delay");
        let blocking = compute_blocking(&dag).expect("blocking");
        let complexity = compute_complexity(&delay, &blocking).expect("complexity");

        // MATH156: delay=3, blocking=6, complexity=9
        assert_eq!(complexity.get("MATH156"), Some(&9));
        // CS150B: delay=6, blocking=16, complexity=22
        assert_eq!(complexity.get("CS150B"), Some(&22));
        // CS165: delay=6, blocking=11, complexity=17
        assert_eq!(complexity.get("CS165"), Some(&17));
        // CS220: delay=3, blocking=2, complexity=5
        assert_eq!(complexity.get("CS220"), Some(&5));
    }

    #[test]
    fn computes_centrality_simple_chain() {
        let mut dag = DAG::new();
        dag.add_prerequisite("B".to_string(), "A");
        dag.add_prerequisite("C".to_string(), "B");

        let centrality = compute_centrality(&dag).expect("centrality");

        // One path A->B->C of length 3
        // A: source, centrality=0
        assert_eq!(centrality.get("A"), Some(&0));
        // B: intermediate node in path A->B->C (length 3)
        assert_eq!(centrality.get("B"), Some(&3));
        // C: sink, centrality=0
        assert_eq!(centrality.get("C"), Some(&0));
    }

    #[test]
    fn computes_centrality_with_fork() {
        let mut dag = DAG::new();
        dag.add_prerequisite("B".to_string(), "A");
        dag.add_prerequisite("C".to_string(), "A");
        dag.add_prerequisite("D".to_string(), "B");

        let centrality = compute_centrality(&dag).expect("centrality");

        // Paths: A->B->D (length 3), A->C (length 2)
        // A: source, centrality=0
        assert_eq!(centrality.get("A"), Some(&0));
        // B: intermediate in path A->B->D (length 3)
        assert_eq!(centrality.get("B"), Some(&3));
        // C: sink (in path A->C), centrality=0
        assert_eq!(centrality.get("C"), Some(&0));
        // D: sink, centrality=0
        assert_eq!(centrality.get("D"), Some(&0));
    }

    /// Centrality by its definition: walk every path from a source to a sink, and add its
    /// length to each course between.
    fn centrality_by_walking(dag: &DAG) -> HashMap<String, usize> {
        fn walk(
            path: &mut Vec<String>,
            outgoing: &HashMap<String, Vec<String>>,
            sums: &mut HashMap<String, usize>,
        ) {
            let next = &outgoing[&path[path.len() - 1]];
            if next.is_empty() {
                let length = path.len();
                for course in path.iter().take(length - 1).skip(1) {
                    *sums.get_mut(course).expect("a course") += length;
                }
            }
            for course in next {
                path.push(course.clone());
                walk(path, outgoing, sums);
                path.pop();
            }
        }
        let (outgoing, incoming) = (build_outgoing_edges(dag), build_incoming_edges(dag));
        let mut sums: HashMap<String, usize> = dag.courses.iter().map(|c| (c.clone(), 0)).collect();
        for source in dag.courses.iter().filter(|c| incoming[*c].is_empty()) {
            walk(&mut vec![source.clone()], &outgoing, &mut sums);
        }
        sums
    }

    #[test]
    fn centrality_is_the_sum_over_every_path_on_random_graphs() {
        // A small fixed generator, so that a failure can be seen again.
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        let mut random = |below: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % below
        };
        let mut most = 0;
        for _ in 0..400 {
            let size = 1 + random(14);
            let mut dag = DAG::new();
            for course in 0..size {
                dag.add_course(format!("C{course}"));
                for earlier in 0..course {
                    match random(6) {
                        0 | 1 => dag.add_prerequisite(format!("C{course}"), &format!("C{earlier}")),
                        2 => dag.add_corequisite(format!("C{course}"), &format!("C{earlier}")),
                        _ => {}
                    }
                }
            }
            let walked = centrality_by_walking(&dag);
            most = most.max(walked.values().copied().max().unwrap_or(0));
            assert_eq!(compute_centrality(&dag).expect("no cycle"), walked);
        }
        assert!(most > 1_000, "the graphs have many paths: {most}");
    }

    #[test]
    fn centrality_of_a_long_ladder_is_counted_at_once() {
        // Each level has two courses that need both of the level before.
        let ladder = |levels: usize| {
            let mut dag = DAG::new();
            for level in 1..levels {
                for (side, below) in [("A", "A"), ("A", "B"), ("B", "A"), ("B", "B")] {
                    dag.add_prerequisite(
                        format!("{side}{level}"),
                        &format!("{below}{}", level - 1),
                    );
                }
            }
            compute_centrality(&dag).expect("no cycle")
        };
        // 2^30 paths of 30 courses, half of them through each course between the ends.
        let thirty = ladder(30);
        assert_eq!((thirty["A0"], thirty["B15"]), (0, 30 << 29));
        assert_eq!(ladder(200)["A100"], usize::MAX);
    }

    #[test]
    fn matches_sample_centrality_values() {
        let school = sample_school();
        let dag = school.build_dag();
        let centrality = compute_centrality(&dag).expect("centrality");

        // Sources and sinks should have centrality 0
        assert_eq!(centrality.get("MATH156"), Some(&0));
        assert_eq!(centrality.get("CS150B"), Some(&0));
        assert_eq!(centrality.get("CO150"), Some(&0));

        // Intermediate courses should have non-zero centrality
        assert_eq!(centrality.get("CS164"), Some(&44));
        assert_eq!(centrality.get("CS220"), Some(&12));
    }

    #[test]
    fn the_same_complexity_can_be_sequences_or_courses_that_hold_up_others() {
        // Issue 33: each course with its prerequisites.
        let parts = |courses: &[(&str, &[&str])]| {
            let mut dag = DAG::new();
            for (course, needs) in courses {
                dag.add_course((*course).to_string());
                for needed in *needs {
                    dag.add_prerequisite((*course).to_string(), needed);
                }
            }
            ComplexityParts::of(&compute_all_metrics(&dag).expect("no cycle"))
        };
        let chain = parts(&[("A", &[]), ("B", &["A"]), ("C", &["B"])]);
        assert_eq!((chain.total_delay, chain.total_blocking), (9, 3));
        assert_eq!(chain.blocking_share(), Some(0.25));
        let top = BlockingCourse {
            course: "A".to_string(),
            blocking: 2,
        };
        assert_eq!(chain.highest_blocking, Some(top.clone()));

        let gates = parts(&[
            ("A", &[]),
            ("B", &[]),
            ("C", &["A", "B"]),
            ("D", &["A", "B"]),
        ]);
        assert_eq!((gates.total_delay, gates.total_blocking), (8, 4));
        assert_eq!(gates.blocking_share(), Some(4.0 / 12.0));
        // Both hold up two courses, so the first by name.
        assert_eq!(gates.highest_blocking, Some(top));

        let apart = parts(&[("A", &[]), ("B", &[]), ("C", &[])]);
        assert_eq!((apart.total_delay, apart.total_blocking), (3, 0));
        assert_eq!(apart.blocking_share(), Some(0.0));
        assert_eq!(apart.highest_blocking, None);
        assert_eq!(parts(&[]).blocking_share(), None, "no courses");
    }

    #[test]
    fn compute_all_metrics_combines_all_metrics() {
        let mut dag = DAG::new();
        dag.add_prerequisite("B".to_string(), "A");
        dag.add_prerequisite("C".to_string(), "B");

        let all_metrics = compute_all_metrics(&dag).expect("all metrics");

        // Check A
        let a_metrics = all_metrics.get("A").expect("A metrics");
        assert_eq!(a_metrics.delay, 3);
        assert_eq!(a_metrics.blocking, 2);
        assert_eq!(a_metrics.complexity, 5);
        assert_eq!(a_metrics.centrality, 0);
        assert_eq!(a_metrics.chain_length, 1);

        // Check B
        let b_metrics = all_metrics.get("B").expect("B metrics");
        assert_eq!(b_metrics.delay, 3);
        assert_eq!(b_metrics.blocking, 1);
        assert_eq!(b_metrics.complexity, 4);
        assert_eq!(b_metrics.centrality, 3);
        assert_eq!(b_metrics.chain_length, 2);

        // Check C
        let c_metrics = all_metrics.get("C").expect("C metrics");
        assert_eq!(c_metrics.delay, 3);
        assert_eq!(c_metrics.blocking, 0);
        assert_eq!(c_metrics.complexity, 3);
        assert_eq!(c_metrics.centrality, 0);
        assert_eq!(c_metrics.chain_length, 3);
    }

    #[test]
    fn computes_chain_length_on_simple_chain() {
        // CS1 -> CS2 -> CS3: lengths should be 1, 2, 3
        let mut dag = DAG::new();
        dag.add_prerequisite("CS2".to_string(), "CS1");
        dag.add_prerequisite("CS3".to_string(), "CS2");

        let chain = compute_chain_length(&dag).expect("chain lengths");

        assert_eq!(chain.get("CS1"), Some(&1));
        assert_eq!(chain.get("CS2"), Some(&2));
        assert_eq!(chain.get("CS3"), Some(&3));
    }

    #[test]
    fn chain_length_standalone_course_is_one() {
        let mut dag = DAG::new();
        dag.add_course("A".to_string());

        let chain = compute_chain_length(&dag).expect("chain lengths");
        assert_eq!(chain.get("A"), Some(&1));
    }

    #[test]
    fn chain_length_diamond_uses_longest_incoming_path() {
        // A -> B, A -> C, B -> D, C -> D
        // D has two paths from A: length 3 via either B or C
        let mut dag = DAG::new();
        dag.add_prerequisite("B".to_string(), "A");
        dag.add_prerequisite("C".to_string(), "A");
        dag.add_prerequisite("D".to_string(), "B");
        dag.add_prerequisite("D".to_string(), "C");

        let chain = compute_chain_length(&dag).expect("chain lengths");

        assert_eq!(chain.get("A"), Some(&1));
        assert_eq!(chain.get("B"), Some(&2));
        assert_eq!(chain.get("C"), Some(&2));
        assert_eq!(chain.get("D"), Some(&3));
    }

    #[test]
    fn chain_length_counts_corequisites_as_edges() {
        let mut dag = DAG::new();
        dag.add_corequisite("B".to_string(), "A");
        dag.add_prerequisite("C".to_string(), "B");

        let chain = compute_chain_length(&dag).expect("chain lengths");

        assert_eq!(chain.get("A"), Some(&1));
        assert_eq!(chain.get("B"), Some(&2));
        assert_eq!(chain.get("C"), Some(&3));
    }

    #[test]
    fn test_delay_empty_dag() {
        let dag = DAG::new();
        let delay = compute_delay(&dag).expect("empty dag");
        assert!(delay.is_empty(), "Empty DAG should produce no delays");
    }

    #[test]
    fn test_blocking_empty_dag() {
        let dag = DAG::new();
        let blocking = compute_blocking(&dag).expect("empty dag");
        assert!(
            blocking.is_empty(),
            "Empty DAG should produce no blocking factors"
        );
    }

    #[test]
    fn test_delay_single_course() {
        let mut dag = DAG::new();
        dag.add_course("A".to_string());

        let delay = compute_delay(&dag).expect("single course");
        assert_eq!(
            delay.get("A"),
            Some(&1),
            "Single course with no prerequisites should have delay of 1"
        );
    }

    #[test]
    fn test_blocking_single_course() {
        let mut dag = DAG::new();
        dag.add_course("A".to_string());

        let blocking = compute_blocking(&dag).expect("single course");
        assert_eq!(
            blocking.get("A"),
            Some(&0),
            "Single course with no dependents should have blocking of 0"
        );
    }

    #[test]
    fn test_corequisites_cycle_detection() {
        let mut dag = DAG::new();
        dag.add_corequisite("A".to_string(), "B");
        dag.add_corequisite("B".to_string(), "A");

        // This creates a cycle through corequisites, which should be detected
        let delay_result = compute_delay(&dag);
        assert!(
            delay_result.is_err(),
            "Should detect cycle through corequisites"
        );
        let message = delay_result.unwrap_err();
        assert!(
            message.to_lowercase().contains("cycle"),
            "error must mention the cycle: {message}"
        );
        assert!(
            message.contains("delay factors"),
            "error must name the operation the caller was performing: {message}"
        );
        assert!(
            message.contains('A') && message.contains('B'),
            "error must name the courses that could not be ordered: {message}"
        );

        // The same cycle reported through a different caller must name that caller's
        // operation, not delay factors — the whole point of moving the verb out of the
        // shared helper.
        let blocking = compute_blocking(&dag).expect_err("cycle must be detected");
        assert!(
            blocking.contains("blocking factors"),
            "blocking must not be reported as a delay-factor failure: {blocking}"
        );
    }

    #[test]
    fn test_course_metrics_export_tuple() {
        let metrics = CourseMetrics {
            delay: 5,
            blocking: 3,
            complexity: 8,
            centrality: 10,
            chain_length: 4,
        };

        let (complexity, blocking, delay, centrality) = metrics.as_export_tuple();
        assert_eq!(complexity, 8);
        assert_eq!(blocking, 3);
        assert_eq!(delay, 5);
        assert_eq!(centrality, 10);
    }
}
