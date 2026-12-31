//! What the tools that present an analysis read, whether it ran now or was stored.
//!
//! A degree pulled from the database means its stored run. Its plans were enumerated when it
//! was imported, and enumerating them again would give a second, different answer to a
//! question the corpus has already answered. So `analyze_degree`, `render_degree_report`,
//! `render_plan_graph` and `get_course_detail` read an [`AnalysisView`], which a fresh
//! [`DegreeAnalysis`] and a [`StoredAnalysis`] both provide, and re-enumerate a stored
//! program only when the caller passes `fresh=true`.
//!
//! A view offers reduced statistics — [`ReportStats`] — and nothing more, because that is
//! all the database keeps: the aggregator's per-plan observations are never stored.

use crate::core::degree::analysis::{DegreeAnalysis, TargetCourseStats};
use crate::core::degree::{PlanGenerator, PlanGeneratorConfig, SelectedPlans};
use crate::core::models::{CourseGraph, School};
use crate::core::query::report_source::{StoredReport, StoredRun};
use crate::core::report::inputs::{build_report_inputs, Equivalences};
use crate::core::report::plan_export::PlanGraphSource;
use crate::core::report::ReportStats;
use crate::core::DegreeProgram;

/// An analysis, fresh or stored, as the presenting tools read it.
#[derive(Clone, Copy)]
pub struct AnalysisView<'a> {
    /// The degree analyzed.
    pub program: &'a DegreeProgram,
    /// Its prerequisite graph, cycles broken.
    pub graph: &'a CourseGraph,
    /// Its courses, keyed by document key.
    pub school: &'a School,
    /// Each course's equivalents.
    pub equivalences: &'a Equivalences,
    /// Degree- and course-level five-number summaries.
    pub stats: &'a ReportStats,
    /// Shortest, longest, calc-ready and Random Sample plans.
    pub selected: &'a SelectedPlans,
    /// Which kind of run, and what only that kind records.
    pub run: Run<'a>,
}

/// Where a view's analysis came from.
#[derive(Clone, Copy)]
pub enum Run<'a> {
    /// Enumerated by this call (or an earlier one sharing the cache).
    Fresh(&'a DegreeAnalysis),
    /// Read from `analysis_runs` and its child tables.
    Stored {
        /// What the run recorded about itself.
        run: &'a StoredRun,
        /// Whether its cap covered every plan the degree has.
        complete: bool,
    },
}

impl<'a> AnalysisView<'a> {
    /// The view of a run enumerated now.
    pub const fn fresh(analysis: &'a DegreeAnalysis) -> Self {
        Self {
            program: &analysis.program,
            graph: &analysis.graph,
            school: &analysis.school,
            equivalences: &analysis.equivalences,
            stats: &analysis.report_stats,
            selected: &analysis.selected,
            run: Run::Fresh(analysis),
        }
    }

    /// The fresh run behind this view, if it is one.
    pub const fn fresh_run(&self) -> Option<&'a DegreeAnalysis> {
        match self.run {
            Run::Fresh(analysis) => Some(analysis),
            Run::Stored { .. } => None,
        }
    }

    /// What says which prerequisites each plan's courses have in it. A stored run does not keep
    /// the courses it took into every plan.
    pub fn plan_graphs(&self) -> PlanGraphSource<'a> {
        PlanGraphSource {
            graph: self.graph,
            equivalences: self.equivalences,
            include_courses: self
                .fresh_run()
                .map_or(&[], |run| &run.gen_config.include_courses),
        }
    }

    /// Plans the run analyzed.
    pub const fn plans_analyzed(&self) -> usize {
        match self.run {
            Run::Fresh(analysis) => analysis.plans_processed,
            Run::Stored { .. } => self.stats.degree_stats().plan_count,
        }
    }

    /// Whether the run saw every distinct plan.
    ///
    /// A stored run records its cap but not the population's size, so the size is worked out
    /// from the degree, without enumerating it. How many plans were analyzed says nothing: a
    /// sample drops its duplicates and ends below its cap.
    pub const fn is_full_population(&self) -> bool {
        match self.run {
            Run::Fresh(analysis) => analysis.is_full_population(),
            Run::Stored { complete, .. } => complete,
        }
    }

    /// The number of distinct plans, when known; otherwise the plans analyzed.
    ///
    /// A fresh run estimates the population from the requirement choices. A stored run did
    /// not record that estimate, so a sampled stored run reports the plans it analyzed.
    pub const fn population_size(&self) -> usize {
        match self.run {
            Run::Fresh(analysis) => analysis.population_size(),
            Run::Stored { .. } => self.plans_analyzed(),
        }
    }

    /// The seed the run enumerated with, or 0 when a stored run did not record one.
    pub fn seed_used(&self) -> u64 {
        match self.run {
            Run::Fresh(analysis) => analysis.seed_used,
            Run::Stored { run, .. } => run
                .random_seed
                .as_deref()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0),
        }
    }

    /// Whether the wall-clock limit stopped enumeration. Never, for a stored run.
    pub const fn time_limit_reached(&self) -> bool {
        match self.run {
            Run::Fresh(analysis) => analysis.time_limit_reached,
            Run::Stored { .. } => false,
        }
    }

    /// Milliseconds this call spent enumerating: 0 for a stored run, which enumerates
    /// nothing.
    pub const fn time_elapsed_ms(&self) -> u64 {
        match self.run {
            Run::Fresh(analysis) => analysis.time_elapsed_ms,
            Run::Stored { .. } => 0,
        }
    }

    /// Where the target course landed, when a fresh run was asked for one.
    pub const fn target_course_stats(&self) -> Option<&'a TargetCourseStats> {
        match self.run {
            Run::Fresh(analysis) => analysis.target_course_stats.as_ref(),
            Run::Stored { .. } => None,
        }
    }
}

/// A stored run, with the course graph, school and equivalences its view borrows.
///
/// These are derived from the degree as they are for a fresh run — the same builders, so a
/// stored report's page and a fresh one's differ only in the statistics they carry.
pub struct StoredAnalysis {
    report: StoredReport,
    graph: CourseGraph,
    school: School,
    equivalences: Equivalences,
    complete: bool,
}

impl StoredAnalysis {
    /// Derive what a view needs from a loaded stored run.
    pub fn new(report: StoredReport) -> Self {
        let (graph, _) = CourseGraph::from_degree_program(&report.program).into_acyclic();
        let (school, equivalences) = build_report_inputs(&report.program);
        let complete = cap_covers_every_plan(&report);
        Self {
            report,
            graph,
            school,
            equivalences,
            complete,
        }
    }

    /// The run this was read from.
    pub const fn run(&self) -> &StoredRun {
        &self.report.run
    }

    /// The stored run as the presenting tools read it.
    pub const fn view(&self) -> AnalysisView<'_> {
        AnalysisView {
            program: &self.report.program,
            graph: &self.graph,
            school: &self.school,
            equivalences: &self.equivalences,
            stats: &self.report.stats,
            selected: &self.report.selected,
            run: Run::Stored {
                run: &self.report.run,
                complete: self.complete,
            },
        }
    }
}

/// Whether the run's cap was at least the number of plans its degree has. A run that did not
/// record its cap is not known to be complete.
fn cap_covers_every_plan(report: &StoredReport) -> bool {
    let Some(cap) = report.run.max_plans.and_then(|cap| cap.try_into().ok()) else {
        return false;
    };
    let program = &report.program;
    PlanGenerator::new(
        &program.requirements,
        &program.courses,
        PlanGeneratorConfig::default(),
    )
    .get_stats()
    .fits_within(cap)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::degree::document_metrics::DEFAULT_ELECTIVE_MIN_OPTIONS;
    use crate::core::degree::ScoredPlan;
    use crate::mcp::tools::{analyze, course_detail, plan_graph, report};
    use std::fmt::Write;

    const TINY: &str = "degree: {id: t, institution: T, program: T, total_credits: 7, gpa_minimum: 2.0}\n\
        requirements:\n  core: {name: Core, type: all, category: major, courses: [CS101, CS201]}\n\
        courses:\n  CS101: {title: Intro, prefix: CS, number: \"101\", credits: 3}\n  \
        CS201: {title: Next, prefix: CS, number: \"201\", credits: 4, prerequisites_raw: \"CS101\"}\n";

    const CAP: usize = 40;

    /// Every selected plan.
    fn plans_of(selected: &mut SelectedPlans) -> impl Iterator<Item = &mut ScoredPlan> {
        let named = [
            selected.shortest.as_mut(),
            selected.longest.as_mut(),
            selected.calc_ready_shortest.as_mut(),
        ];
        let named = named.into_iter().flatten();
        named.chain(&mut selected.random_samples)
    }

    /// A stored run holding what the database keeps of `fresh`: not the metrics of each plan's
    /// courses, nor what the complexity of a plan is made of.
    fn stored_copy(fresh: &DegreeAnalysis) -> StoredReport {
        let mut selected = fresh.selected.clone();
        for plan in plans_of(&mut selected) {
            plan.score.parts = None;
            plan.course_metrics.clear();
        }
        StoredReport {
            program: fresh.program.clone(),
            stats: fresh.report_stats.clone(),
            selected,
            run: StoredRun {
                run_key: "run-1".to_string(),
                variant: "full".to_string(),
                created_at: None,
                analyzer_version: Some(env!("CARGO_PKG_VERSION").to_string()),
                variations_run: i64::try_from(fresh.plans_processed).ok(),
                max_plans: i64::try_from(CAP).ok(),
                random_seed: Some(fresh.seed_used.to_string()),
            },
        }
    }

    /// Take out of a fresh run's `plans` what the database does not keep of a plan.
    fn drop_not_kept(plans: &mut serde_json::Value) {
        for plan in plans.as_array_mut().expect("plans") {
            let plan = plan.as_object_mut().expect("a plan");
            for not_kept in [
                "total_delay",
                "total_blocking",
                "blocking_share",
                "highest_blocking_course",
            ] {
                assert!(plan.remove(not_kept).is_some(), "{not_kept}");
            }
        }
    }

    /// A report without what needs the delay and blocking of each plan, and the chart of them.
    fn apart(page: &str) -> (String, String) {
        let last = page.rfind("<figure class=\"chart\">").expect("charts");
        let end = last + page[last..].find("</figure>").expect("a whole one");
        let mut rest = [&page[..last], &page[end..]].concat();
        let card = "<div class=\"stat-card\">\n    <div class=\"label\">Blocking Share</div>";
        while let Some(start) = rest.find(card) {
            let end = "</div>\n</div>\n";
            let length = rest[start..].find(end).expect("a whole one") + end.len();
            rest.replace_range(start..start + length, "");
        }
        (rest, page[last..end].to_string())
    }

    fn json(text: &str) -> serde_json::Value {
        serde_json::from_str(text).expect("tool output is JSON")
    }

    /// A stored run is presented exactly as the run it was stored from: every tool reads
    /// only the view, so given the same statistics and plans they cannot tell the two
    /// apart — except where a stored run records less (its population size) or must not
    /// offer to enumerate again.
    #[test]
    fn a_stored_run_is_presented_as_the_fresh_run_it_came_from() {
        let csu = crate::mcp::tools::samples::yaml_for_key("csu").expect("csu sample");
        for (name, text) in [("sampled", csu), ("fully enumerated", TINY)] {
            let mut fresh = analyze::build_artifacts(text, Some(CAP), None, None, None, None)
                .expect("analyzes");
            let stored = StoredAnalysis::new(stored_copy(&fresh));

            for plan in plans_of(&mut fresh.selected) {
                plan.course_metrics.clear();
            }
            let (f, s) = (AnalysisView::fresh(&fresh), stored.view());

            let inline = report::ReportOutput {
                output_dir: None,
                write_plan_csvs: None,
                write_jsonl_summary: None,
                write_index_csv: None,
                return_html_inline: Some(true),
                overwrite: false,
                graduates: None,
            };
            let page = report::present(&s, &inline).html_content;
            let fresh_page = report::present(&f, &inline).html_content;
            // Only what the database does not keep of each plan is missing, and said to be.
            let (stored_rest, stored_chart) = apart(page.as_ref().expect("renders"));
            let (fresh_rest, fresh_chart) = apart(fresh_page.as_ref().expect("renders"));
            assert!(
                stored_rest == fresh_rest,
                "{name}: the report but for one chart"
            );
            assert!(fresh_chart.contains("of complexity in the plan with the fewest terms"));
            let version = concat!("Version ", env!("CARGO_PKG_VERSION"), " made this one.");
            assert!(stored_chart.contains(version), "{stored_chart}");
            assert_eq!(
                page,
                stored_copy(&fresh)
                    .render_html(DEFAULT_ELECTIVE_MIN_OPTIONS, None)
                    .ok(),
                "{name}: the page `db report` renders"
            );

            let options = analyze::AnalyzeOptions {
                include_per_course_metrics: true,
                elective_min_options: Some(2),
                ..Default::default()
            };
            let (mut fa, sa) = (
                json(&analyze::view_json(&f, &options)),
                json(&analyze::view_json(&s, &options)),
            );
            drop_not_kept(&mut fa["selected_plans"]);
            for key in [
                "complexity",
                "longest_delay",
                "total_credits",
                "avg_chain_length",
                "total_delay",
                "total_blocking",
                "blocking_share",
                "highest_blocking_course",
                "document_metrics",
                "selected_plans",
                "per_course_metrics",
                "plans_analyzed",
                "is_full_population",
                "was_truncated",
                "seed_used",
                "total_courses",
            ] {
                assert_eq!(fa[key], sa[key], "{name}: analyze_degree {key}");
            }
            assert_eq!(sa["document_metrics"]["elective_min_options"], 2, "{name}");
            assert_eq!(sa["population_size"], sa["plans_analyzed"], "{name}");
            assert!(sa["recommended_max_plans"].is_null(), "{name}");
            assert!(
                sa["tool_followups"]
                    .as_array()
                    .is_some_and(|f| f.iter().all(|f| f["tool"] != "analyze_degree")),
                "{name}: a stored run never suggests enumerating again: {}",
                sa["tool_followups"]
            );
            assert!(sa["notes"][0].as_str().is_some_and(|n| n.contains("run-1")));

            let shortest = plan_graph::PlanGraphOptions {
                plan_category: Some("shortest"),
                ..Default::default()
            };
            assert_eq!(
                plan_graph::present(&s, &shortest).html,
                plan_graph::present(&f, &shortest).html,
                "{name}: plan graph"
            );
            assert_eq!(
                course_detail::present_json("CS201", &s),
                course_detail::present_json("CS201", &f),
                "{name}: course detail"
            );
            // A stored run is presented without the tool's own check on the course, so the
            // presentation must refuse one the degree does not have.
            let absent = json(&course_detail::present_json("CS999", &s));
            assert_eq!(absent["success"], false, "{name}: {absent}");
            assert_eq!(absent["code"], "source_not_found", "{name}: {absent}");
        }
    }

    /// It drew every course with a complexity of 0.
    #[test]
    fn the_graph_of_a_stored_plan_does_not_state_what_is_not_stored() {
        let fresh = analyze::build_artifacts(TINY, Some(CAP), None, None, None, None);
        let fresh = fresh.expect("analyzes");
        let stored = StoredAnalysis::new(stored_copy(&fresh));
        let badges = |view: &AnalysisView<'_>| {
            let shortest = plan_graph::PlanGraphOptions {
                plan_category: Some("shortest"),
                ..Default::default()
            };
            let page = plan_graph::present(view, &shortest).html.expect("a graph");
            page.matches("class=\"complexity-badge").count()
        };
        assert_eq!(badges(&AnalysisView::fresh(&fresh)), 2);
        assert_eq!(badges(&stored.view()), 0);
    }

    /// Completeness is judged on the plans the degree has, so a stored sample that dropped
    /// duplicates and ended below its cap is still a sample.
    #[test]
    fn a_stored_run_is_complete_only_when_its_cap_covers_the_degree() {
        let complete = |report| StoredAnalysis::new(report).view().is_full_population();
        let with_cap = |fresh: &DegreeAnalysis, max_plans| {
            let mut report = stored_copy(fresh);
            report.run.max_plans = max_plans;
            report
        };
        // One plan, so even a cap of one covers it.
        let tiny = analyze::build_artifacts(TINY, Some(CAP), None, None, None, None).unwrap();
        assert!(complete(with_cap(&tiny, Some(1))));
        assert!(!complete(with_cap(&tiny, None)), "an unrecorded cap");

        // Two picks from one pool of 12: 144 combinations, 78 distinct plans.
        let mut courses = String::new();
        for n in 100..112 {
            writeln!(
                courses,
                "  CS{n}: {{title: T, prefix: CS, number: \"{n}\", credits: 3}}"
            )
            .unwrap();
        }
        let pick = "type: select, category: major, count: 1, from: {include: [\"CS:100+\"]}";
        let text = format!(
            "degree: {{id: t, institution: T, name: T, total_credits: 6}}\nrequirements:\n  \
             one: {{name: One, {pick}}}\n  two: {{name: Two, {pick}}}\ncourses:\n{courses}"
        );
        let sampled = analyze::build_artifacts(&text, Some(120), None, None, None, None).unwrap();
        assert!(sampled.plans_processed < 120, "duplicates were dropped");
        assert!(!complete(with_cap(&sampled, Some(120))));
        assert!(complete(with_cap(&sampled, Some(144))));
    }

    /// A stored run's seed is the one it recorded; one it did not record, or recorded as
    /// something that is not a `u64`, reads as 0 rather than failing.
    #[test]
    fn a_stored_seed_is_read_back_or_zero() {
        let fresh = analyze::build_artifacts(TINY, Some(CAP), None, None, None, None).unwrap();
        for (stored, want) in [
            (Some(u64::MAX.to_string()), u64::MAX),
            (None, 0),
            (Some("not a seed".to_string()), 0),
        ] {
            let mut report = stored_copy(&fresh);
            report.run.random_seed = stored;
            assert_eq!(StoredAnalysis::new(report).view().seed_used(), want);
        }
    }
}
