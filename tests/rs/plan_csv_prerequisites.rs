//! An exported plan file adds up: its prerequisites give the complexity, blocking and delay it
//! states for each course (issue 61).
//!
//! The exporter chose among alternatives by a rule of its own, so a file could name a course
//! the metrics had not used, and reading it back gave another complexity.

use nu_analytics::core::config::Config;
use nu_analytics::core::degree::analysis::{analyze, AnalysisConfig};
use nu_analytics::core::degree::parse_degree_auto;
use nu_analytics::core::metrics::compute_all_metrics;
use nu_analytics::core::models::DAG;
use nu_analytics::core::planner::parse_curriculum_csv;
use nu_analytics::core::report::plan_export::{
    export_selected_plans, PlanExportConfig, PlanGraphSource,
};
use tempfile::TempDir;

use super::degree_fixtures::{BOWDOIN, CSU_CALC_READY, LIBERTY, NMSU, SYRACUSE, WKU};

/// A row's course, with its stated complexity, blocking and delay.
type Stated = (String, [usize; 3]);

/// The columns of an exported file that can be worked out from its prerequisites. The columns
/// after the canonical name hold no commas, so they are counted from the end.
fn stated(file: &str) -> Vec<Stated> {
    let text = std::fs::read_to_string(file).expect("the file");
    let rows = text
        .lines()
        .skip_while(|line| !line.starts_with("Course ID,"));
    rows.skip(1)
        .map(|line| {
            let columns: Vec<&str> = line.split(',').collect();
            let number = |from_end: usize| {
                let column = columns[columns.len() - from_end].trim_end_matches(".0");
                column.parse().unwrap_or_else(|e| panic!("{e}: {line}"))
            };
            let row = line.split(',').next().expect("a row number");
            (row.to_string(), [number(4), number(3), number(2)])
        })
        .collect()
}

/// The same from the file's prerequisite column alone.
fn from_prerequisites(file: &str) -> Vec<Stated> {
    let text = std::fs::read_to_string(file).expect("the file");
    let rows = text
        .lines()
        .skip_while(|line| !line.starts_with("Course ID,"));
    let mut dag = DAG::new();
    let mut order = Vec::new();
    for line in rows.skip(1) {
        // Row, "name", "prefix", "number", "prerequisites", …
        let row = line.split(',').next().expect("a row number").to_string();
        let quoted: Vec<&str> = line.split('"').collect();
        dag.add_course(row.clone());
        for prerequisite in quoted[7].split(';').filter(|p| !p.is_empty()) {
            dag.add_prerequisite(row.clone(), prerequisite);
        }
        order.push(row);
    }
    let metrics = compute_all_metrics(&dag).expect("no cycle");
    let of = |row: String| {
        let m = &metrics[&row];
        let stated = [m.complexity, m.blocking, m.delay];
        (row, stated)
    };
    order.into_iter().map(of).collect()
}

#[test]
fn the_prerequisites_of_an_exported_plan_give_the_metrics_it_states() {
    let (_, software) = CSU_CALC_READY[6];
    for (name, text) in [
        ("Bowdoin", BOWDOIN),
        ("CSU Software Engineering", software),
        ("Liberty", LIBERTY),
        ("New Mexico State", NMSU),
        ("Syracuse", SYRACUSE),
        ("Western Kentucky", WKU),
    ] {
        let (program, _) = parse_degree_auto(text).expect("the fixture parses");
        let config = AnalysisConfig {
            max_plans: 60,
            sample_count: 60,
            ..AnalysisConfig::from_config(&Config::from_defaults().degree_analysis)
        };
        let analysis = analyze(program, &config, &mut |_| {});
        let folder = TempDir::new().expect("a folder");
        let files = export_selected_plans(
            &analysis.school,
            &analysis.program.degree,
            &analysis.selected,
            PlanGraphSource {
                graph: &analysis.graph,
                equivalences: &analysis.equivalences,
                include_courses: &analysis.gen_config.include_courses,
            },
            &PlanExportConfig {
                base_dir: folder.path().to_string_lossy().into_owned(),
                create_dirs: true,
            },
        )
        .expect("exports");
        assert!(files.len() > 10, "{name}: {} files", files.len());
        for file in &files {
            assert_eq!(from_prerequisites(file), stated(file), "{name}: {file}");
            // `planner` reads them the same, and counts corequisites as well, which a degree's
            // metrics do not. A file without any gives the complexity it states.
            let read = parse_curriculum_csv(file).expect("reads back");
            if read
                .courses()
                .iter()
                .all(|course| course.corequisites.is_empty())
            {
                let metrics = compute_all_metrics(&read.build_dag()).expect("no cycle");
                let total: usize = metrics.values().map(|m| m.complexity).sum();
                let expected: usize = stated(file).iter().map(|(_, [c, ..])| c).sum();
                assert_eq!(total, expected, "{name}: {file} read back");
            }
        }
    }
}
