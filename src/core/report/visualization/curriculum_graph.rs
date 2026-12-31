//! Canonical data format for curriculum graph visualization.
//!
//! [`CurriculumGraphSpec`] is the fully-computed description of
//! everything a renderer needs to draw a curriculum graph.  It is constructed
//! from already-computed pipeline outputs (metrics, term plan, DAG) — none of
//! its fields come directly from the degree YAML.
//!
//! It is built in one of two ways, both through `spec_from_components`:
//! - [`spec_from_report_context`] — for the planner's HTML report of one plan
//!   (`ReportContext` already aggregates all computed data).
//! - [`spec_from_scored_plan`] — for degree reports and the `render_plan_graph` MCP tool
//!   (`ScoredPlan` carries its own metrics & schedule).

use std::collections::HashSet;

use crate::core::metrics::{CourseMetrics, CurriculumMetrics};
use crate::core::models::{School, DAG};
use crate::core::report::plan_export::PlanGraphSource;
use crate::core::report::report_stats::ReportStats;
use crate::core::report::term_scheduler::{course_credits_with_fallback, TermPlan};
use crate::core::report::ReportContext;
use crate::core::statistics::aggregator::{AggregatedCourseStats, MetricStats};

// ============================================================================
// Public types
// ============================================================================

/// Whether a graph edge is a hard prerequisite or a corequisite.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EdgeType {
    /// Must be taken before the destination course.
    Prerequisite,
    /// May be taken concurrently with the destination course.
    Corequisite,
}

/// A course node in the visualization graph.
///
/// The per-plan metrics (`complexity`, `delay`, `blocking`) describe this
/// course's position in *this* plan only. They are `None` for the plans of a stored run, which
/// does not keep them.  The fields after `term`
/// carry the same metric over all plans, its median or mean, populated when the spec
/// is built with [`ReportStats`] — from a live aggregator or a stored run; they
/// are `None` for single-plan reports where neither exists.
#[derive(Debug, Clone)]
pub struct CourseNode {
    /// Unique course identifier, e.g. `"CS2500"`.
    pub id: String,
    /// Human-readable course name, e.g. `"Fundamentals of CS 1"`.
    pub name: String,
    /// Credit hours.
    pub credits: f32,
    /// Structural complexity score (delay + blocking). Computed by the analysis
    /// pipeline; not present in the source YAML.
    pub complexity: Option<usize>,
    /// Delay metric: number of courses on the longest prerequisite path through this one.
    pub delay: Option<usize>,
    /// Blocking metric: number of downstream courses gated by this one.
    pub blocking: Option<usize>,
    /// Whether this course lies on the longest-delay (critical) path.
    pub on_critical_path: bool,
    /// 1-indexed term number this course is scheduled into.
    pub term: usize,
    /// Complexity over all plans analysed.
    pub overall_complexity: Option<Overall>,
    /// Delay over all plans analysed.
    pub overall_delay: Option<Overall>,
    /// Blocking over all plans analysed.
    pub overall_blocking: Option<Overall>,
}

/// One figure for a course's metric over all plans.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct Overall {
    /// The figure.
    pub value: f32,
    /// What it is: `median` or `mean`.
    pub kind: &'static str,
}

/// A directed edge between two courses.
#[derive(Debug, Clone)]
pub struct GraphEdge {
    /// Source course ID (the prerequisite or co-taken course).
    pub from: String,
    /// Destination course ID.
    pub to: String,
    /// Relationship type.
    pub edge_type: EdgeType,
}

/// One term column in the visualization.
#[derive(Debug, Clone)]
pub struct TermGroup {
    /// 1-indexed term number.
    pub number: usize,
    /// Ordered list of course IDs in this term.
    pub course_ids: Vec<String>,
}

/// Complete, self-describing specification for a curriculum graph visualization.
///
/// This struct is the "intermediate format" that travels from the analysis
/// pipeline to the renderer.
#[derive(Debug, Clone)]
pub struct CurriculumGraphSpec {
    /// Unique identifier for this graph instance; used as a DOM element ID
    /// prefix.  Use `"main"` for single-plan reports; a kebab-case category
    /// name (e.g., `"shortest-path"`) for degree reports.
    pub graph_id: String,
    /// All course nodes, in display order (follows term order, then term slot
    /// order within each term).
    pub nodes: Vec<CourseNode>,
    /// All edges (prerequisite and corequisite).
    pub edges: Vec<GraphEdge>,
    /// Terms in display order.
    pub terms: Vec<TermGroup>,
    /// IDs of courses on the critical (longest-delay) path.
    pub critical_path_ids: Vec<String>,
}

// ============================================================================
// Primary builder
// ============================================================================

/// Build a [`CurriculumGraphSpec`] from already-computed pipeline outputs.
///
/// * `school` — provides course names and credit hours.
/// * `dag` — provides resolved prerequisite / corequisite edges.
/// * `term_plan` — provides term assignments for each course.
/// * `metrics` — per-course metrics for *this* plan (delay, blocking,
///   complexity), computed by [`crate::core::metrics::compute_all_metrics`].
/// * `critical_path` — ordered list of course IDs on the longest-delay path.
/// * `stats` — the metrics over all plans, for each node. `None` for a single plan.
/// * `graph_id` — DOM ID prefix; `"main"` for single-plan reports.
fn spec_from_components(
    school: &School,
    dag: &DAG,
    term_plan: &TermPlan,
    metrics: &CurriculumMetrics,
    critical_path: &[String],
    stats: Option<&ReportStats>,
    graph_id: &str,
) -> CurriculumGraphSpec {
    let critical_path_ids = expand_critical_path(critical_path);
    let critical_set: HashSet<&str> = critical_path_ids.iter().map(String::as_str).collect();

    // Collect all course IDs in the plan (from all terms).
    let plan_courses: HashSet<&str> = term_plan
        .terms
        .iter()
        .flat_map(|t| t.courses.iter())
        .map(String::as_str)
        .collect();

    let (nodes, terms) = build_nodes_and_terms(school, term_plan, metrics, &critical_set, stats);

    CurriculumGraphSpec {
        graph_id: graph_id.to_string(),
        nodes,
        edges: build_edges_from_dag(dag, &plan_courses),
        terms,
        critical_path_ids,
    }
}

// ============================================================================
// Convenience wrappers
// ============================================================================

/// Build a [`CurriculumGraphSpec`] from a single-plan [`ReportContext`].
///
/// Used by the CLI HTML report generator (`html.rs`), where all computed data
/// is already bundled in the context. There are no other plans to compare with.
#[must_use]
pub fn spec_from_report_context(ctx: &ReportContext, graph_id: &str) -> CurriculumGraphSpec {
    spec_from_components(
        ctx.school,
        ctx.dag,
        ctx.term_plan,
        ctx.metrics,
        &ctx.summary.longest_delay_path,
        None,
        graph_id,
    )
}

/// Build a [`CurriculumGraphSpec`] from a `ScoredPlan`
/// (`crate::core::degree::plan_selector::ScoredPlan`).
///
/// Used by the degree-report HTML generator and the `render_plan_graph` MCP tool.
/// The `ScoredPlan` already carries its own `schedule`, `course_metrics`, and
/// `score.longest_delay_chain`, so no re-computation is needed.
///
/// The lines are the prerequisites the plan's metrics used and its CSV lists, from `graph`.
/// Chosen again here among the alternatives of a course, they were others: a step of the
/// critical path could have no line. The metrics do not count corequisites, so those come
/// from the courses.
#[must_use]
pub fn spec_from_scored_plan(
    school: &School,
    graph: PlanGraphSource<'_>,
    plan: &crate::core::degree::ScoredPlan,
    stats: Option<&ReportStats>,
    graph_id: &str,
) -> CurriculumGraphSpec {
    let mut dag = graph.of(plan);
    for key in &plan.variant.courses {
        let course = school.get_course(key);
        for corequisite in course.iter().flat_map(|course| &course.corequisites) {
            dag.add_corequisite(key.clone(), corequisite);
        }
    }
    spec_from_components(
        school,
        &dag,
        &plan.schedule,
        &plan.course_metrics,
        &plan.score.longest_delay_chain,
        stats,
        graph_id,
    )
}

/// Build the per-term [`CourseNode`] and [`TermGroup`] sequences for a spec.
fn build_nodes_and_terms(
    school: &School,
    term_plan: &TermPlan,
    metrics: &CurriculumMetrics,
    critical_set: &HashSet<&str>,
    stats: Option<&ReportStats>,
) -> (Vec<CourseNode>, Vec<TermGroup>) {
    let mut nodes = Vec::new();
    let mut terms = Vec::new();

    for term in &term_plan.terms {
        if term.courses.is_empty() {
            continue;
        }
        let mut group = TermGroup {
            number: term.number,
            course_ids: Vec::new(),
        };
        for course_key in &term.courses {
            nodes.push(build_course_node(
                school,
                course_key,
                term.number,
                metrics.get(course_key),
                critical_set.contains(course_key.as_str()),
                stats,
            ));
            group.course_ids.push(course_key.clone());
        }
        terms.push(group);
    }

    (nodes, terms)
}

/// Construct a single [`CourseNode`] from already-looked-up pieces.
fn build_course_node(
    school: &School,
    course_key: &str,
    term_number: usize,
    course_metric: Option<&CourseMetrics>,
    on_critical_path: bool,
    stats: Option<&ReportStats>,
) -> CourseNode {
    let name = school
        .get_course(course_key)
        .map_or_else(|| course_key.to_string(), |c| c.name.clone());
    let credits = course_credits_with_fallback(school, course_key);
    let [overall_complexity, overall_delay, overall_blocking] = over_all_plans(stats, course_key);

    CourseNode {
        id: course_key.to_string(),
        name,
        credits,
        complexity: course_metric.map(|m| m.complexity),
        delay: course_metric.map(|m| m.delay),
        blocking: course_metric.map(|m| m.blocking),
        on_critical_path,
        term: term_number,
        overall_complexity,
        overall_delay,
        overall_blocking,
    }
}

/// A course's complexity, delay and blocking over all plans.
///
/// All `None` without statistics, and for a course that is in no analysed plan.
fn over_all_plans(stats: Option<&ReportStats>, course_id: &str) -> [Option<Overall>; 3] {
    let metrics: [fn(&AggregatedCourseStats) -> &MetricStats; 3] = [
        |course| &course.complexity,
        |course| &course.delay,
        |course| &course.blocking,
    ];
    metrics.map(|metric| {
        let stats = stats?;
        let typical = stats.course_typical(metric);
        #[allow(clippy::cast_possible_truncation)]
        let value = typical.of(metric(stats.course_stats(course_id)?)) as f32;
        Some(Overall {
            value,
            kind: typical.name(),
        })
    })
}

// ============================================================================
// Internal helpers
// ============================================================================

/// Expand the critical-path list, splitting grouped corequisite entries like
/// `"(CS1321+CS1321L)"` into individual course IDs.
fn expand_critical_path(path: &[String]) -> Vec<String> {
    let mut result = Vec::new();
    for entry in path {
        let trimmed = entry.trim();
        if trimmed.starts_with('(') && trimmed.ends_with(')') {
            let inner = &trimmed[1..trimmed.len() - 1];
            for id in inner.split('+') {
                result.push(id.trim().to_string());
            }
        } else {
            result.push(trimmed.to_string());
        }
    }
    result
}

/// Build edges from an already-computed `DAG`, keeping only courses in the plan.
///
/// Targets are walked in sorted order because `DAG::dependencies` and
/// `DAG::corequisites` are `HashMap`s: an unordered walk emits the same edges in a
/// different order on every run, and this list is serialised into the report. The inner
/// `Vec`s are already ordered by `core::degree::plan_dag`.
fn build_edges_from_dag(dag: &DAG, plan_courses: &HashSet<&str>) -> Vec<GraphEdge> {
    let mut edges = Vec::new();
    for (map, edge_type) in [
        (&dag.dependencies, EdgeType::Prerequisite),
        (&dag.corequisites, EdgeType::Corequisite),
    ] {
        let mut targets: Vec<&String> = map.keys().collect();
        targets.sort_unstable();
        for course in targets {
            if !plan_courses.contains(course.as_str()) {
                continue;
            }
            for source in &map[course] {
                if plan_courses.contains(source.as_str()) {
                    edges.push(GraphEdge {
                        from: source.clone(),
                        to: course.clone(),
                        edge_type: edge_type.clone(),
                    });
                }
            }
        }
    }
    edges
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn edges_from_a_dag_are_emitted_in_sorted_target_order() {
        // `DAG::dependencies` is a `HashMap`, so an unsorted walk serialises the same
        // edges in a different order on every run of the same plan. Rebuilt each
        // iteration on purpose: a map allocated once keeps one iteration order for the
        // life of the process, so hoisting it would sample a single order.
        let expected = vec![
            ("AAA100".to_string(), "BBB200".to_string()),
            ("BBB200".to_string(), "CCC300".to_string()),
            ("AAA100".to_string(), "DDD400".to_string()),
            ("BBB200".to_string(), "EEE500".to_string()),
        ];
        for i in 0..50 {
            let mut dag = DAG::new();
            for (course, prereq) in [
                ("DDD400", "AAA100"),
                ("BBB200", "AAA100"),
                ("EEE500", "BBB200"),
                ("CCC300", "BBB200"),
            ] {
                dag.add_prerequisite(course.to_string(), prereq);
            }
            let plan: HashSet<&str> = ["AAA100", "BBB200", "CCC300", "DDD400", "EEE500"]
                .into_iter()
                .collect();
            let got: Vec<(String, String)> = build_edges_from_dag(&dag, &plan)
                .into_iter()
                .map(|e| (e.from, e.to))
                .collect();
            assert_eq!(
                got, expected,
                "build {i}: edges must follow sorted target order, not hash order"
            );
        }
    }

    #[test]
    fn test_expand_critical_path_plain() {
        let path = vec!["CS101".to_string(), "CS201".to_string()];
        assert_eq!(expand_critical_path(&path), vec!["CS101", "CS201"]);
    }

    #[test]
    fn test_expand_critical_path_grouped() {
        let path = vec!["CS101".to_string(), "(CS101L+CS102)".to_string()];
        let expanded = expand_critical_path(&path);
        assert_eq!(expanded, vec!["CS101", "CS101L", "CS102"]);
    }

    #[test]
    fn test_expand_critical_path_empty() {
        crate::test_util::assert_empty(&expand_critical_path(&[]));
    }

    #[test]
    fn test_spec_from_components_basic() {
        use crate::core::metrics::CourseMetrics;
        use crate::core::models::{Course, DAG};
        use crate::core::report::term_scheduler::{Term, TermPlan};

        let mut school = School::new("Test".to_string());
        let mut c1 = Course::new(
            "CS101".to_string(),
            "CS".to_string(),
            "101".to_string(),
            4.0,
        );
        c1.prerequisites = vec![];
        let mut c2 = Course::new(
            "CS201".to_string(),
            "CS".to_string(),
            "201".to_string(),
            4.0,
        );
        c2.prerequisites = vec!["CS101".to_string()];
        school.add_course(c1);
        school.add_course(c2);

        let mut dag = DAG::new();
        dag.add_course("CS101".to_string());
        dag.add_course("CS201".to_string());
        dag.add_prerequisite("CS201".to_string(), "CS101");

        let term_plan = TermPlan {
            terms: vec![
                Term {
                    number: 1,
                    courses: vec!["CS101".to_string()],
                    total_credits: 4.0,
                },
                Term {
                    number: 2,
                    courses: vec!["CS201".to_string()],
                    total_credits: 4.0,
                },
            ],
            is_quarter_system: false,
        };

        let mut metrics = CurriculumMetrics::new();
        metrics.insert(
            "CS101".to_string(),
            CourseMetrics {
                delay: 1,
                blocking: 1,
                complexity: 2,
                centrality: 1,
                chain_length: 1,
            },
        );
        metrics.insert(
            "CS201".to_string(),
            CourseMetrics {
                delay: 2,
                blocking: 0,
                complexity: 2,
                centrality: 0,
                chain_length: 2,
            },
        );

        let spec = spec_from_components(
            &school,
            &dag,
            &term_plan,
            &metrics,
            &["CS101".to_string(), "CS201".to_string()],
            None,
            "test",
        );

        assert_eq!(spec.graph_id, "test");
        assert_eq!(spec.nodes.len(), 2);
        assert_eq!(spec.terms.len(), 2);
        assert_eq!(spec.edges.len(), 1);
        assert_eq!(spec.edges[0].from, "CS101");
        assert_eq!(spec.edges[0].to, "CS201");
        assert_eq!(spec.edges[0].edge_type, EdgeType::Prerequisite);
        let cs101 = spec.nodes.iter().find(|n| n.id == "CS101").unwrap();
        assert!(cs101.on_critical_path);
        assert_eq!(cs101.delay, Some(1));
        assert_eq!(cs101.blocking, Some(1));
        assert!(cs101.overall_complexity.is_none());
        assert_eq!(spec.critical_path_ids, vec!["CS101", "CS201"]);
    }

    #[test]
    fn test_spec_from_components_takes_what_there_is_over_all_plans() {
        use crate::core::metrics::CourseMetrics;
        use crate::core::models::{Course, DAG};
        use crate::core::report::term_scheduler::{Term, TermPlan};
        use crate::core::statistics::aggregator::{MetricsAggregator, Typical};

        let mut school = School::new("Test".to_string());
        school.add_course(Course::new(
            "CS101".to_string(),
            "CS".to_string(),
            "101".to_string(),
            4.0,
        ));

        let mut dag = DAG::new();
        dag.add_course("CS101".to_string());

        let term_plan = TermPlan {
            terms: vec![Term {
                number: 1,
                courses: vec!["CS101".to_string()],
                total_credits: 4.0,
            }],
            is_quarter_system: false,
        };

        let mut metrics = CurriculumMetrics::new();
        metrics.insert(
            "CS101".to_string(),
            CourseMetrics {
                delay: 3,
                blocking: 5,
                complexity: 8,
                centrality: 1,
                chain_length: 2,
            },
        );

        // Feed two plans into the aggregator so median is well-defined.
        let mut agg = MetricsAggregator::default();
        agg.add_plan(&metrics, 60.0);
        agg.add_plan(&metrics, 60.0);

        let stats = ReportStats::from_aggregator(&agg);
        let spec = spec_from_components(
            &school,
            &dag,
            &term_plan,
            &metrics,
            &[],
            Some(&stats),
            "agg",
        );

        let cs101 = spec.nodes.iter().find(|n| n.id == "CS101").unwrap();
        let overall = |node: &CourseNode| {
            [
                node.overall_complexity,
                node.overall_delay,
                node.overall_blocking,
            ]
            .map(|overall| overall.map(|overall| (overall.value, overall.kind)))
        };
        let figures = |kind| [Some((8.0, kind)), Some((3.0, kind)), Some((5.0, kind))];
        assert_eq!(overall(cs101), figures("median"));
        // The setting decides which.
        let stats = stats.showing(Typical::Mean);
        let spec = spec_from_components(
            &school,
            &dag,
            &term_plan,
            &metrics,
            &[],
            Some(&stats),
            "agg",
        );
        let cs101 = spec.nodes.iter().find(|n| n.id == "CS101").unwrap();
        assert_eq!(overall(cs101), figures("mean"));
    }

    #[test]
    fn test_spec_from_report_context_basic() {
        use crate::core::metrics::CourseMetrics;
        use crate::core::metrics_export::CurriculumSummary;
        use crate::core::models::{Course, Degree, Plan, DAG};
        use crate::core::report::term_scheduler::{Term, TermPlan};
        use crate::core::report::ReportContext;

        let mut school = School::new("Test".to_string());
        let c = Course::new(
            "CS101".to_string(),
            "CS".to_string(),
            "101".to_string(),
            4.0,
        );
        school.add_course(c);

        let mut dag = DAG::new();
        dag.add_course("CS101".to_string());

        let term_plan = TermPlan {
            terms: vec![Term {
                number: 1,
                courses: vec!["CS101".to_string()],
                total_credits: 4.0,
            }],
            is_quarter_system: false,
        };

        let mut metrics = CurriculumMetrics::new();
        metrics.insert(
            "CS101".to_string(),
            CourseMetrics {
                delay: 1,
                blocking: 0,
                complexity: 1,
                centrality: 0,
                chain_length: 1,
            },
        );

        let summary = CurriculumSummary {
            total_complexity: 1,
            highest_centrality: 0,
            highest_centrality_course: "CS101".to_string(),
            longest_delay: 1,
            longest_delay_course: "CS101".to_string(),
            longest_delay_path: vec!["CS101".to_string()],
        };

        let degree = Degree::new(
            "Test".to_string(),
            "BS".to_string(),
            None,
            "semester".to_string(),
        );
        let mut plan = Plan::new("Plan".to_string(), degree.degree_id());
        plan.add_course("CS101".to_string());

        let ctx = ReportContext::new(
            &school,
            &plan,
            Some(&degree),
            &metrics,
            &summary,
            &dag,
            &term_plan,
        );

        let spec = spec_from_report_context(&ctx, "main");
        assert_eq!(spec.graph_id, "main");
        assert_eq!(spec.nodes.len(), 1);
        assert_eq!(spec.nodes[0].id, "CS101");
        assert!(spec.nodes[0].on_critical_path);
        assert_eq!(spec.terms.len(), 1);
    }

    #[test]
    fn test_over_all_plans_is_none_for_an_unseen_course() {
        use crate::core::statistics::aggregator::MetricsAggregator;
        let agg = MetricsAggregator::default();
        let stats = ReportStats::from_aggregator(&agg);
        assert_eq!(over_all_plans(Some(&stats), "GHOST101"), [None; 3]);
        assert_eq!(over_all_plans(None, "ANY"), [None; 3]);
    }

    /// The step of a chain that has no line is the one a reader looks for.
    #[test]
    fn every_step_of_a_plans_longest_chain_has_a_line() {
        use crate::core::config::Config;
        use crate::core::degree::analysis::{analyze, AnalysisConfig};

        let csu = include_str!("../../../../samples/degrees/csu-cs-bscs-general.yaml");
        let (program, _) = crate::core::degree::parse_degree_auto(csu).expect("parses");
        let config = AnalysisConfig {
            max_plans: 60,
            sample_count: 20,
            ..AnalysisConfig::from_config(&Config::from_defaults().degree_analysis)
        };
        let analysis = analyze(program, &config, &mut |_| {});
        let graph = PlanGraphSource {
            graph: &analysis.graph,
            equivalences: &analysis.equivalences,
            include_courses: &[],
        };
        assert!(analysis.selected.total_count() > 10);
        for (category, plan) in analysis.selected.iter() {
            let spec = spec_from_scored_plan(&analysis.school, graph, plan, None, "g");
            for step in plan.score.longest_delay_chain.windows(2) {
                let is_drawn = |edge: &GraphEdge| edge.from == step[0] && edge.to == step[1];
                assert!(
                    spec.edges.iter().any(is_drawn),
                    "{category:?}: no line for {step:?}"
                );
            }
        }
    }

    /// The metrics of a plan do not count a corequisite, and its line is drawn all the same.
    #[test]
    fn a_plans_corequisites_are_drawn() {
        use crate::core::degree::plan_selector::{PlanScore, ScoredPlan};
        use crate::core::degree::plan_variant::PlanVariant;
        use crate::core::models::{Course, CourseGraph};
        use crate::core::report::inputs::Equivalences;

        let mut school = School::new("T".to_string());
        school.add_course(Course::new("Intro".into(), "CS".into(), "101".into(), 4.0));
        let mut lab = Course::new("Lab".into(), "CS".into(), "101L".into(), 1.0);
        lab.corequisites = vec!["CS101".to_string(), "NOT-TAKEN".to_string()];
        school.add_course(lab);

        let courses = vec!["CS101".to_string(), "CS101L".to_string()];
        let mut schedule = TermPlan::new(1, false);
        schedule.terms[0].courses.clone_from(&courses);
        let plan = ScoredPlan {
            variant: PlanVariant::from_parts(courses, HashMap::new(), 5.0),
            score: PlanScore::default(),
            schedule,
            course_metrics: HashMap::new(),
        };
        let graph = PlanGraphSource {
            graph: &CourseGraph::from_nodes(Vec::new()),
            equivalences: &Equivalences::default(),
            include_courses: &[],
        };
        let spec = spec_from_scored_plan(&school, graph, &plan, None, "g");
        let drawn: Vec<_> = spec.edges.iter().map(|e| (&*e.from, &*e.to)).collect();
        assert_eq!(drawn, [("CS101", "CS101L")]);
        assert_eq!(spec.edges[0].edge_type, EdgeType::Corequisite);
        // A plan without the metrics of its courses says so, and not that they are 0.
        let node = &spec.nodes[0];
        assert_eq!(
            (node.complexity, node.delay, node.blocking),
            (None, None, None)
        );
    }
}
