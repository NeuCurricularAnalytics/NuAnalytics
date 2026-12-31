//! CSV export for selected degree plans
//!
//! Exports selected plans (shortest, longest, calc-ready, random samples)
//! to CSV format compatible with the existing planner export.
//!
//! Also provides JSONL (JSON Lines) and index CSV formats for aggregating
//! multiple degree analyses.

use crate::core::degree::placeholder::ELECTIVE_PREFIX;
use crate::core::degree::plan_dag::build_plan_dag;
use crate::core::degree::plan_selector::{PlanCategory, ScoredPlan, SelectedPlans};
use crate::core::models::{Course, CourseGraph, Degree, Plan, School, DAG};
use crate::core::planner::csv_format::{field, quoted};
use crate::core::report::inputs::Equivalences;
use crate::core::report::report_stats::ReportStats;
use crate::core::statistics::aggregator::{AggregatedDegreeStats, MetricStats};
use crate::core::untrusted::{is_steering, refuse_link};
use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

/// Configuration for plan CSV export
#[derive(Debug, Clone)]
pub struct PlanExportConfig {
    /// Base directory for exports
    pub base_dir: String,
    /// Whether to create parent directories
    pub create_dirs: bool,
}

impl Default for PlanExportConfig {
    fn default() -> Self {
        Self {
            base_dir: "metrics/plans".to_string(),
            create_dirs: true,
        }
    }
}

/// Export selected plans to CSV files
///
/// Creates directory structure: `{base_dir}/{degree_id}/{plan_category}.csv`
///
/// # Arguments
/// * `school` - School containing course catalog
/// * `degree` - Degree being analyzed
/// * `selected` - Selected plans to export
/// * `config` - Export configuration
///
/// # Errors
/// Returns an error if directory creation or file writing fails
pub fn export_selected_plans(
    school: &School,
    degree: &Degree,
    selected: &SelectedPlans,
    graph: PlanGraphSource<'_>,
    config: &PlanExportConfig,
) -> Result<Vec<String>, Box<dyn Error>> {
    let degree_dir = format!(
        "{}/{}",
        config.base_dir,
        sanitize_filename(&degree.degree_id())
    );

    if config.create_dirs {
        fs::create_dir_all(&degree_dir)?;
    }

    let mut exported_files = Vec::new();
    let mut sample_index = 0;

    for (category, plan) in selected.iter() {
        let filename = match category {
            PlanCategory::RandomSample => {
                sample_index += 1;
                format!("{}-{}.csv", category.file_name(), sample_index)
            }
            _ => format!("{}.csv", category.file_name()),
        };

        let path = format!("{degree_dir}/{filename}");
        export_plan_csv(school, degree, plan, graph, &category, &path)?;
        exported_files.push(path);
    }

    Ok(exported_files)
}

/// Export a single plan to CSV format
///
/// # Arguments
/// * `school` - School containing course catalog
/// * `degree` - Degree being analyzed
/// * `plan` - Scored plan to export
/// * `graph` - What its prerequisites are read from
/// * `category` - Plan category for metadata
/// * `output_path` - Path to write CSV file
///
/// # Errors
/// Returns an error if file writing fails
pub fn export_plan_csv(
    school: &School,
    degree: &Degree,
    plan: &ScoredPlan,
    graph: PlanGraphSource<'_>,
    category: &PlanCategory,
    output_path: &str,
) -> Result<(), Box<dyn Error>> {
    refuse_link(Path::new(output_path))?;
    let mut file = File::create(output_path)?;

    let institution = &school.name;
    let degree_type = &degree.degree_type;
    let cip_code = degree.cip_code.as_deref().unwrap_or("");
    let system_type = &degree.system_type;
    let scale_factor = degree.complexity_scale_factor();

    // Header section
    let curriculum = format!("{} - {}", degree.name, category.display_name());
    writeln!(file, "Curriculum,{}", field(&curriculum))?;
    writeln!(file, "Institution,{}", field(institution))?;
    writeln!(file, "Degree Type,{}", quoted(degree_type))?;
    writeln!(file, "System Type,{}", field(system_type))?;
    writeln!(file, "CIP,{}", quoted(cip_code))?;

    // Plan-specific summary
    #[allow(clippy::cast_precision_loss)]
    let scaled_complexity = plan.score.total_complexity as f64 * scale_factor;
    writeln!(file, "Total Structural Complexity,{scaled_complexity:.1}")?;
    writeln!(file, "Longest Delay,{}", plan.score.longest_delay)?;

    // Output longest delay chain if available
    if !plan.score.longest_delay_chain.is_empty() {
        let chain_str = plan.score.longest_delay_chain.join(" → ");
        writeln!(file, "Longest Delay Chain,{}", quoted(&chain_str))?;
    }

    writeln!(file, "Terms Required,{}", plan.score.terms_required)?;

    // Courses section
    writeln!(file, "Courses")?;
    writeln!(
        file,
        "Course ID,Course Name,Prefix,Number,Prerequisites,Corequisites,Strict-Corequisites,Credit Hours,Institution,Canonical Name,Complexity,Blocking,Delay,Centrality"
    )?;

    // Sort courses by term, then alphabetically
    let mut courses: Vec<_> = plan.variant.courses.iter().collect();
    courses.sort();

    // Build course key to row ID mapping (1-indexed for CSV output)
    let course_to_row: std::collections::HashMap<&str, usize> = courses
        .iter()
        .enumerate()
        .map(|(idx, key)| (key.as_str(), idx + 1))
        .collect();

    // Build a set of courses in this plan for filtering prerequisites
    let plan_courses: std::collections::HashSet<&str> =
        plan.variant.courses.iter().map(String::as_str).collect();

    let plan_dag = graph.of(plan);
    for (idx, course_key) in courses.iter().enumerate() {
        let course = school.get_course(course_key);
        let metrics = plan.course_metrics.get(*course_key);

        // Determine course type and properties based on key pattern
        let course_info = classify_course_key(course_key, course);

        let canonical = course
            .and_then(|c| c.canonical_name.as_deref())
            .unwrap_or("");

        // The rows of what it needs in this plan
        let prereqs = prerequisite_rows(course_key, &plan_dag, &course_to_row);
        let coreqs = filter_coreqs_for_plan_as_ids(course, &plan_courses, &course_to_row);
        let strict_coreqs =
            filter_strict_coreqs_for_plan_as_ids(course, &plan_courses, &course_to_row);

        let (complexity, blocking, delay, centrality) = metrics.map_or((0, 0, 0, 0), |m| {
            (m.complexity, m.blocking, m.delay, m.centrality)
        });

        #[allow(clippy::cast_precision_loss)]
        let scaled_complexity = complexity as f64 * scale_factor;

        writeln!(
            file,
            "{},{},{},{},{},{},{},{},{},{},{:.1},{},{},{}",
            idx + 1,
            quoted(&course_info.name),
            quoted(&course_info.prefix),
            quoted(&course_info.number),
            quoted(&prereqs),
            quoted(&coreqs),
            quoted(&strict_coreqs),
            course_info.credits,
            quoted(institution),
            quoted(canonical),
            scaled_complexity,
            blocking,
            delay,
            centrality
        )?;
    }

    Ok(())
}

/// What says which prerequisites a plan's courses have in that plan, as its metrics took them.
#[derive(Debug, Clone, Copy)]
pub struct PlanGraphSource<'a> {
    /// The degree's course graph, cycles broken.
    pub graph: &'a CourseGraph,
    /// Every course's equivalents.
    pub equivalences: &'a Equivalences,
    /// Courses the run took into every plan.
    pub include_courses: &'a [String],
}

impl PlanGraphSource<'_> {
    /// The graph of one plan: where a course has alternatives, the one its metrics used.
    fn of(&self, plan: &ScoredPlan) -> DAG {
        let include: HashSet<String> = self.include_courses.iter().cloned().collect();
        build_plan_dag(
            &plan.variant.courses,
            self.graph,
            self.equivalences,
            &include,
        )
    }
}

/// The rows of a course's prerequisites in the plan.
fn prerequisite_rows(course: &str, plan_dag: &DAG, rows: &HashMap<&str, usize>) -> String {
    let prerequisites = plan_dag.dependencies.get(course).into_iter().flatten();
    let mut rows: Vec<usize> = prerequisites
        .filter_map(|prerequisite| rows.get(prerequisite.as_str()).copied())
        .collect();
    rows.sort_unstable();
    rows.dedup();
    let rows: Vec<String> = rows.iter().map(usize::to_string).collect();
    rows.join(";")
}

/// Filter corequisites to only include courses that are in the plan
/// and convert to row IDs for CSV output.
fn filter_coreqs_for_plan_as_ids(
    course: Option<&Course>,
    plan_courses: &std::collections::HashSet<&str>,
    course_to_row: &std::collections::HashMap<&str, usize>,
) -> String {
    let Some(c) = course else {
        return String::new();
    };

    let filtered: Vec<String> = c
        .corequisites
        .iter()
        .map(String::as_str)
        .filter(|coreq| plan_courses.contains(coreq))
        .filter_map(|coreq| course_to_row.get(coreq).map(usize::to_string))
        .collect();

    filtered.join(";")
}

/// Filter strict corequisites to only include courses that are in the plan
/// and convert to row IDs for CSV output.
fn filter_strict_coreqs_for_plan_as_ids(
    course: Option<&Course>,
    plan_courses: &std::collections::HashSet<&str>,
    course_to_row: &std::collections::HashMap<&str, usize>,
) -> String {
    let Some(c) = course else {
        return String::new();
    };

    let filtered: Vec<String> = c
        .strict_corequisites
        .iter()
        .map(String::as_str)
        .filter(|coreq| plan_courses.contains(coreq))
        .filter_map(|coreq| course_to_row.get(coreq).map(usize::to_string))
        .collect();

    filtered.join(";")
}

/// Classification info for a course (real or placeholder)
struct CourseInfo {
    name: String,
    prefix: String,
    number: String,
    credits: f32,
}

/// Classify a course key to determine its type and properties
///
/// Handles:
/// - Real courses from the catalog
/// - ELEC### placeholder electives
/// - Requirement placeholder courses (e.g., WRTC01 for `writing_composition`)
fn classify_course_key(course_key: &str, course: Option<&Course>) -> CourseInfo {
    // Check if it's a real course from the catalog
    if let Some(c) = course {
        return CourseInfo {
            name: c.name.clone(),
            prefix: c.prefix.clone(),
            number: c.number.clone(),
            credits: c.credit_hours,
        };
    }

    // Check for ELEC### pattern (free electives)
    if let Some(suffix) = course_key.strip_prefix(ELECTIVE_PREFIX) {
        return CourseInfo {
            name: "Free Elective".to_string(),
            prefix: ELECTIVE_PREFIX.to_string(),
            number: suffix.to_string(),
            credits: crate::core::degree::placeholder::placeholder_credits(course_key),
        };
    }

    // Check for requirement placeholder pattern (uppercase letters followed by digits)
    // e.g., WRTC01, AUCC01S, etc.
    let prefix: String = course_key
        .chars()
        .take_while(|c| c.is_alphabetic())
        .collect();
    let number: String = course_key
        .chars()
        .skip_while(|c| c.is_alphabetic())
        .collect();

    if !prefix.is_empty() && !number.is_empty() {
        let name = humanize_placeholder_prefix(&prefix);
        return CourseInfo {
            credits: crate::core::degree::placeholder::placeholder_credits(course_key),
            name,
            prefix,
            number,
        };
    }

    // Unknown course
    CourseInfo {
        name: "Unknown".to_string(),
        prefix: String::new(),
        number: course_key.to_string(),
        credits: 3.0,
    }
}

/// Convert a placeholder prefix back to a human-readable name
///
/// Maps common prefixes to descriptive names
fn humanize_placeholder_prefix(prefix: &str) -> String {
    match prefix {
        ELECTIVE_PREFIX | "FE" => "Free Elective".to_string(),
        "WRTC" | "WC" => "Writing/Composition".to_string(),
        "AUCC" | "AC" => "Gen Ed Citizenship".to_string(),
        "AW" => "Advanced Writing".to_string(),
        "NS" => "Natural Science".to_string(),
        "SB" => "Social/Behavioral Science".to_string(),
        "HP" => "Historical Perspectives".to_string(),
        _ => format!("{prefix} Elective"),
    }
}

/// Export a plan as a Plan model for use with existing reporters
///
/// # Arguments
/// * `scored_plan` - The scored plan to convert
/// * `degree` - Degree for the plan
/// * `category` - Plan category for naming
///
/// # Returns
/// A Plan model compatible with existing report infrastructure
#[must_use]
pub fn scored_plan_to_model(
    scored_plan: &ScoredPlan,
    degree: &Degree,
    category: &PlanCategory,
) -> Plan {
    let name = format!("{} - {}", degree.name, category.display_name());
    let mut plan = Plan::new(name, degree.degree_id());

    for course in &scored_plan.variant.courses {
        plan.add_course(course.clone());
    }

    plan
}

/// Replace the characters of `s` that a path would read as something else, spaces and control
/// characters with `_`, so it can be used as a filename component.
#[must_use]
pub fn sanitize_filename(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | ' ' => '_',
            c if is_steering(c) => '_',
            _ => c,
        })
        .collect()
}

/// Export summary statistics to a CSV file
///
/// # Arguments
/// * `degree` - Degree being analyzed
/// * `selected` - Selected plans
/// * `output_path` - Path to write summary CSV
///
/// # Errors
/// Returns an error if file writing fails
pub fn export_summary_csv(
    degree: &Degree,
    selected: &SelectedPlans,
    output_path: &Path,
) -> Result<(), Box<dyn Error>> {
    refuse_link(output_path)?;
    let mut file = File::create(output_path)?;

    writeln!(file, "Degree Analysis Summary")?;
    writeln!(file, "Degree,{}", field(&degree.name))?;
    writeln!(file, "Degree ID,{}", field(&degree.degree_id()))?;
    writeln!(file, "Total Plans Analyzed,{}", selected.total_plans_seen)?;
    writeln!(file)?;

    writeln!(file, "Plan Category,Terms,Complexity,Longest Delay")?;

    for (category, plan) in selected.iter() {
        writeln!(
            file,
            "{},{},{},{}",
            category.display_name(),
            plan.score.terms_required,
            plan.score.total_complexity,
            plan.score.longest_delay
        )?;
    }

    Ok(())
}

/// Degree summary data for JSONL export
///
/// Contains all data needed to regenerate box plots and combine multiple degree analyses.
/// Uses JSON Lines format (one JSON object per line) for easy streaming and concatenation.
#[derive(Debug, Clone)]
pub struct DegreeSummary {
    /// Degree identifier
    pub degree_id: String,
    /// Degree name
    pub degree_name: String,
    /// Degree type (e.g., "BS", "BA")
    pub degree_type: String,
    /// Institution name
    pub institution: String,
    /// CIP code if available
    pub cip_code: Option<String>,
    /// System type (semester/quarter)
    pub system_type: String,
    /// Total number of plans analyzed
    pub plans_analyzed: usize,
    /// Degree-level statistics
    pub stats: AggregatedDegreeStats,
    /// Selected plan summaries
    pub selected_plans: Vec<PlanSummary>,
    /// Timestamp of analysis
    pub timestamp: String,
}

/// Summary of a single selected plan for JSONL export
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PlanSummary {
    /// Plan category name
    pub category: String,
    /// Terms required
    pub terms_required: usize,
    /// Total complexity
    pub total_complexity: usize,
    /// Longest delay factor
    pub longest_delay: usize,
    /// Is calc-ready
    pub is_calc_ready: bool,
}

impl DegreeSummary {
    /// Create a new degree summary from analysis results
    ///
    /// # Arguments
    /// * `school` - School containing course catalog
    /// * `degree` - Degree being analyzed
    /// * `stats` - The run's reduced statistics
    /// * `selected` - Selected plans
    #[must_use]
    pub fn from_analysis(
        school: &School,
        degree: &Degree,
        stats: &ReportStats,
        selected: &SelectedPlans,
    ) -> Self {
        let selected_plans = selected
            .iter()
            .map(|(cat, plan)| PlanSummary {
                category: cat.display_name().to_string(),
                terms_required: plan.score.terms_required,
                total_complexity: plan.score.total_complexity,
                longest_delay: plan.score.longest_delay,
                is_calc_ready: plan.score.is_calc_ready,
            })
            .collect();

        Self {
            degree_id: degree.degree_id(),
            degree_name: degree.name.clone(),
            degree_type: degree.degree_type.clone(),
            institution: school.name.clone(),
            cip_code: degree.cip_code.clone(),
            system_type: degree.system_type.clone(),
            plans_analyzed: stats.degree_stats().plan_count,
            stats: stats.degree_stats().clone(),
            selected_plans,
            timestamp: chrono::Utc::now().to_rfc3339(),
        }
    }

    /// Convert to JSON string (single line)
    ///
    /// # Errors
    /// Returns an error if serialization fails
    pub fn to_json_line(&self) -> Result<String, Box<dyn Error>> {
        Ok(format!(
            r#"{{"degree_id":"{}","degree_name":"{}","degree_type":"{}","institution":"{}","cip_code":{},"system_type":"{}","plans_analyzed":{},"stats":{},"selected_plans":{},"timestamp":"{}"}}"#,
            escape_json(&self.degree_id),
            escape_json(&self.degree_name),
            escape_json(&self.degree_type),
            escape_json(&self.institution),
            self.cip_code
                .as_ref()
                .map_or_else(|| "null".to_string(), |c| format!("\"{}\"", escape_json(c))),
            escape_json(&self.system_type),
            self.plans_analyzed,
            metric_stats_to_json(&self.stats),
            plans_to_json(&self.selected_plans),
            self.timestamp
        ))
    }
}

/// Convert aggregated degree stats to JSON
fn metric_stats_to_json(stats: &AggregatedDegreeStats) -> String {
    format!(
        r#"{{"plan_count":{},"complexity":{},"delay":{},"credits":{}}}"#,
        stats.plan_count,
        single_metric_to_json(&stats.total_complexity),
        single_metric_to_json(&stats.longest_delay),
        single_metric_to_json(&stats.total_credits)
    )
}

/// Convert a single metric stats to JSON
fn single_metric_to_json(m: &MetricStats) -> String {
    format!(
        r#"{{"min":{},"max":{},"mean":{},"std_dev":{},"median":{},"q1":{},"q3":{}}}"#,
        m.min, m.max, m.mean, m.std_dev, m.median, m.q1, m.q3
    )
}

/// Convert plan summaries to JSON array
fn plans_to_json(plans: &[PlanSummary]) -> String {
    let items: Vec<String> = plans
        .iter()
        .map(|p| {
            format!(
                r#"{{"category":"{}","terms_required":{},"total_complexity":{},"longest_delay":{},"is_calc_ready":{}}}"#,
                escape_json(&p.category),
                p.terms_required,
                p.total_complexity,
                p.longest_delay,
                p.is_calc_ready
            )
        })
        .collect();
    format!("[{}]", items.join(","))
}

/// Escape JSON string characters
fn escape_json(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

/// Export degree summary to JSONL format
///
/// JSONL (JSON Lines) format stores one JSON object per line, making it easy to:
/// - Stream large datasets without loading everything into memory
/// - Concatenate multiple files with simple `cat file1.jsonl file2.jsonl > combined.jsonl`
/// - Process line by line in any language
///
/// The filename includes the degree ID for easy identification:
/// `{degree_id}_summary.jsonl`
///
/// # Arguments
/// * `school` - School containing course catalog
/// * `degree` - Degree being analyzed
/// * `stats` - The run's reduced statistics
/// * `selected` - Selected plans
/// * `output_dir` - Directory to write JSONL file
///
/// # Returns
/// Path to the generated JSONL file
///
/// # Errors
/// Returns an error if file writing fails
pub fn export_degree_summary_jsonl(
    school: &School,
    degree: &Degree,
    stats: &ReportStats,
    selected: &SelectedPlans,
    output_dir: &Path,
) -> Result<std::path::PathBuf, Box<dyn Error>> {
    let summary = DegreeSummary::from_analysis(school, degree, stats, selected);
    let json_line = summary.to_json_line()?;

    let filename = format!("{}_summary.jsonl", sanitize_filename(&degree.degree_id()));
    let output_path = output_dir.join(&filename);

    // Create directory if needed
    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent)?;
    }

    refuse_link(&output_path)?;
    let mut file = File::create(&output_path)?;
    writeln!(file, "{json_line}")?;

    Ok(output_path)
}

/// Append degree summary to an existing JSONL file
///
/// Useful for building up a combined analysis file across multiple degrees.
///
/// # Arguments
/// * `school` - School containing course catalog
/// * `degree` - Degree being analyzed
/// * `stats` - The run's reduced statistics
/// * `selected` - Selected plans
/// * `output_path` - Path to JSONL file to append to
///
/// # Errors
/// Returns an error if file writing fails
pub fn append_degree_summary_jsonl(
    school: &School,
    degree: &Degree,
    stats: &ReportStats,
    selected: &SelectedPlans,
    output_path: &Path,
) -> Result<(), Box<dyn Error>> {
    let summary = DegreeSummary::from_analysis(school, degree, stats, selected);
    let json_line = summary.to_json_line()?;

    append_line(output_path, None, &json_line)?;
    Ok(())
}

/// Add `line` to the end of a file that other processes may be writing too, creating it if
/// need be. A `header` goes above it when the file is empty.
///
/// The file is locked meanwhile, so that only one writer finds it empty. Everything goes in
/// one write, which on a local disk keeps rows whole even without the lock.
fn append_line(path: &Path, header: Option<&str>, line: &str) -> std::io::Result<()> {
    refuse_link(path)?;
    // Read access as well, because Windows cannot lock a file opened only to append.
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(path)?;
    lock_if_possible(&file);
    let header = header.filter(|_| file.metadata().is_ok_and(|m| m.len() == 0));
    let text: String = header
        .into_iter()
        .chain([line])
        .flat_map(|l| [l, "\n"])
        .collect();
    file.write_all(text.as_bytes())
}

/// Hold a file's lock until it is closed. Some network file systems have no locks, and
/// writing without one is better than failing.
fn lock_if_possible(file: &File) {
    let _ = file.lock();
}

/// Index CSV header for multi-degree analysis
const INDEX_CSV_HEADER: &str = "degree_id,degree_name,degree_type,institution,cip_code,system_type,plans_analyzed,complexity_min,complexity_max,complexity_median,complexity_mean,complexity_std_dev,complexity_q1,complexity_q3,delay_min,delay_max,delay_median,delay_mean,delay_std_dev,delay_q1,delay_q3,shortest_terms,shortest_complexity,longest_terms,longest_complexity,timestamp";

/// Export degree summary to index CSV format
///
/// Creates a single-row CSV entry for this degree that can be combined with other
/// degree analyses into a master index. Ideal for spreadsheet analysis.
///
/// # Arguments
/// * `school` - School containing course catalog
/// * `degree` - Degree being analyzed
/// * `stats` - The run's reduced statistics
/// * `selected` - Selected plans
/// * `output_dir` - Directory to write index.csv file
///
/// # Returns
/// Path to the generated index.csv file
///
/// # Errors
/// Returns an error if file writing fails
pub fn export_index_csv(
    school: &School,
    degree: &Degree,
    stats: &ReportStats,
    selected: &SelectedPlans,
    output_dir: &Path,
) -> Result<std::path::PathBuf, Box<dyn Error>> {
    let output_path = output_dir.join("index.csv");

    // Create directory if needed
    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent)?;
    }

    let row = format_index_csv_row(school, degree, stats, selected);
    append_line(&output_path, Some(INDEX_CSV_HEADER), &row)?;

    Ok(output_path)
}

/// (Re)create `index.csv` in `output_dir` containing only the header row.
///
/// A batch runner calls it once before its workers start, to drop the rows of an earlier
/// batch. A batch that is still running keeps adding its own. [`export_index_csv`] writes the
/// header itself when nobody has.
///
/// # Errors
/// Returns an error if the file cannot be created or written.
pub fn write_index_csv_header(output_dir: &Path) -> Result<std::path::PathBuf, Box<dyn Error>> {
    let output_path = output_dir.join("index.csv");
    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent)?;
    }
    refuse_link(&output_path)?;
    // Emptied under the lock and not on opening: a row added between the two would be
    // overwritten. Not opened to append, because Windows cannot shorten such a file.
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&output_path)?;
    lock_if_possible(&file);
    file.set_len(0)?;
    file.write_all(format!("{INDEX_CSV_HEADER}\n").as_bytes())?;
    Ok(output_path)
}

/// Format a single row for the index CSV
fn format_index_csv_row(
    school: &School,
    degree: &Degree,
    stats: &ReportStats,
    selected: &SelectedPlans,
) -> String {
    let plans_analyzed = stats.degree_stats().plan_count;
    let stats = stats.degree_stats();
    let timestamp = chrono::Utc::now().to_rfc3339();

    // Get shortest and longest plan stats
    let (shortest_terms, shortest_complexity) = selected.shortest.as_ref().map_or((0, 0), |p| {
        (p.score.terms_required, p.score.total_complexity)
    });
    let (longest_terms, longest_complexity) = selected.longest.as_ref().map_or((0, 0), |p| {
        (p.score.terms_required, p.score.total_complexity)
    });

    format!(
        "{},{},{},{},{},{},{},{:.1},{:.1},{:.1},{:.1},{:.1},{:.1},{:.1},{:.1},{:.1},{:.1},{:.1},{:.1},{:.1},{:.1},{},{},{},{},{}",
        quoted(&degree.degree_id()),
        quoted(&degree.name),
        quoted(&degree.degree_type),
        quoted(&school.name),
        quoted(degree.cip_code.as_deref().unwrap_or("")),
        quoted(&degree.system_type),
        plans_analyzed,
        stats.total_complexity.min,
        stats.total_complexity.max,
        stats.total_complexity.median,
        stats.total_complexity.mean,
        stats.total_complexity.std_dev,
        stats.total_complexity.q1,
        stats.total_complexity.q3,
        stats.longest_delay.min,
        stats.longest_delay.max,
        stats.longest_delay.median,
        stats.longest_delay.mean,
        stats.longest_delay.std_dev,
        stats.longest_delay.q1,
        stats.longest_delay.q3,
        shortest_terms,
        shortest_complexity,
        longest_terms,
        longest_complexity,
        quoted(&timestamp)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::degree::plan_selector::PlanScore;
    use crate::core::degree::plan_variant::PlanVariant;
    use crate::core::metrics::CourseMetrics;
    use crate::core::models::Course;
    use crate::core::report::term_scheduler::TermPlan;
    use crate::core::statistics::aggregator::{AggregatorConfig, MetricsAggregator};
    use std::collections::HashMap;
    use tempfile::TempDir;

    fn create_test_school() -> School {
        let mut school = School::new("Test University".to_string());
        let course = Course::new(
            "Intro to CS".to_string(),
            "CS".to_string(),
            "1000".to_string(),
            3.0,
        );
        school.add_course(course);
        school
    }

    fn create_test_degree() -> Degree {
        Degree::new(
            "Computer Science".to_string(),
            "BS".to_string(),
            Some("11.0701".to_string()),
            "semester".to_string(),
        )
    }

    /// A degree whose courses need nothing.
    #[derive(Default)]
    struct NoGraph {
        graph: CourseGraph,
        equivalences: Equivalences,
    }

    impl NoGraph {
        const fn source(&self) -> PlanGraphSource<'_> {
            PlanGraphSource {
                graph: &self.graph,
                equivalences: &self.equivalences,
                include_courses: &[],
            }
        }
    }

    fn create_test_plan() -> ScoredPlan {
        let mut metrics = HashMap::new();
        metrics.insert(
            "CS1000".to_string(),
            CourseMetrics {
                complexity: 10,
                centrality: 5,
                delay: 3,
                blocking: 2,
                chain_length: 2,
            },
        );

        ScoredPlan {
            variant: PlanVariant::from_parts(vec!["CS1000".to_string()], HashMap::new(), 3.0),
            score: PlanScore {
                terms_required: 8,
                total_complexity: 100,
                longest_delay: 5,
                longest_delay_chain: Vec::new(),
                is_calc_ready: false,
                avg_chain_length: 0.0,
                parts: None,
            },
            schedule: TermPlan::new(8, false, 15.0),
            course_metrics: metrics,
        }
    }

    fn create_test_selected() -> SelectedPlans {
        SelectedPlans {
            shortest: Some(create_test_plan()),
            longest: None,
            calc_ready_shortest: None,
            random_samples: vec![],
            total_plans_seen: 10,
            calc_ready_suppressed: false,
        }
    }

    /// A folder that someone else made can have links where the results go.
    #[test]
    #[cfg(unix)]
    fn no_result_is_written_through_a_link() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().expect("a folder");
        let victim = dir.path().join("victim");
        std::fs::write(&victim, "mine").expect("writes");
        let index = dir.path().join("index.csv");
        symlink(&victim, &index).expect("links");
        let refused = append_line(&index, Some("header"), "row").expect_err("a link");
        assert!(refused.to_string().contains("is a link"), "{refused}");
        assert!(write_index_csv_header(dir.path()).is_err());
        assert_eq!(std::fs::read_to_string(&victim).expect("reads"), "mine");
        std::fs::remove_file(&index).expect("removes");
        write_index_csv_header(dir.path()).expect("writes its own");
    }

    #[test]
    fn test_sanitize_filename() {
        assert_eq!(sanitize_filename("CS BS 2024"), "CS_BS_2024");
        assert_eq!(sanitize_filename("a/b\\c:d"), "a_b_c_d");
        assert_eq!(
            sanitize_filename("Computer Science (BS): A/B"),
            "Computer_Science_(BS)__A_B"
        );
        assert_eq!(sanitize_filename("CS-BS_2024"), "CS-BS_2024");
    }

    #[test]
    fn test_export_plan_csv() {
        let no_graph = NoGraph::default();
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("test.csv");

        let school = create_test_school();
        let degree = create_test_degree();
        let plan = create_test_plan();

        let result = export_plan_csv(
            &school,
            &degree,
            &plan,
            no_graph.source(),
            &PlanCategory::Shortest,
            path.to_str().unwrap(),
        );
        assert!(result.is_ok());

        let contents = fs::read_to_string(&path).unwrap();
        assert!(contents.contains("Curriculum"));
        assert!(contents.contains("Shortest Path"));
        assert!(contents.contains("Total Structural Complexity"));
    }

    #[test]
    fn test_export_selected_plans() {
        let no_graph = NoGraph::default();
        let tmp = TempDir::new().unwrap();
        let config = PlanExportConfig {
            base_dir: tmp.path().to_str().unwrap().to_string(),
            create_dirs: true,
        };

        let school = create_test_school();
        let degree = create_test_degree();
        let selected = create_test_selected();

        let result = export_selected_plans(&school, &degree, &selected, no_graph.source(), &config);
        assert!(result.is_ok());

        let files = result.unwrap();
        assert_eq!(files.len(), 1); // Only shortest plan
        assert!(Path::new(&files[0]).exists());
    }

    #[test]
    fn test_scored_plan_to_model() {
        let degree = create_test_degree();
        let scored = create_test_plan();

        let plan = scored_plan_to_model(&scored, &degree, &PlanCategory::Shortest);

        assert!(plan.name.contains("Shortest Path"));
        assert!(plan.courses.contains(&"CS1000".to_string()));
    }

    #[test]
    fn test_export_summary_csv() {
        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("summary.csv");

        let degree = create_test_degree();
        let selected = create_test_selected();

        let result = export_summary_csv(&degree, &selected, &path);
        assert!(result.is_ok());

        let contents = fs::read_to_string(&path).unwrap();
        assert!(contents.contains("Degree Analysis Summary"));
        assert!(contents.contains("Total Plans Analyzed"));
    }

    #[test]
    fn test_default_config() {
        let config = PlanExportConfig::default();
        assert!(config.base_dir.contains("metrics/plans"));
        assert!(config.create_dirs);
    }

    fn create_test_stats() -> ReportStats {
        let mut agg = MetricsAggregator::new(AggregatorConfig::default());
        let mut metrics = HashMap::new();
        metrics.insert(
            "CS1000".to_string(),
            CourseMetrics {
                complexity: 10,
                centrality: 5,
                delay: 3,
                blocking: 2,
                chain_length: 2,
            },
        );
        agg.add_plan(&metrics, 120.0);
        ReportStats::from_aggregator(&agg)
    }

    #[test]
    fn test_escape_json() {
        assert_eq!(escape_json("hello"), "hello");
        assert_eq!(escape_json("hello\"world"), "hello\\\"world");
        assert_eq!(escape_json("line1\nline2"), "line1\\nline2");
        assert_eq!(escape_json("tab\there"), "tab\\there");
    }

    /// The planner reads what this writes. A name with a comma used to shift every column
    /// after it, and an institution with one lost what followed.
    #[test]
    fn test_an_exported_plan_reads_back_with_commas_and_quotes_in_its_names() {
        let no_graph = NoGraph::default();
        let mut school = School::new("University of California, Berkeley".to_string());
        let mut course = Course::new(
            "Creativity, Innovation, and \"Value\" Creation".to_string(),
            "CS".to_string(),
            "1000".to_string(),
            3.0,
        );
        course.canonical_name = Some("Creativity, Innovation".to_string());
        school.add_course(course.clone());
        let mut degree = create_test_degree();
        degree.name = "Business, Technology".to_string();

        let tmp = TempDir::new().unwrap();
        let path = tmp.path().join("plan.csv");
        export_plan_csv(
            &school,
            &degree,
            &create_test_plan(),
            no_graph.source(),
            &PlanCategory::Shortest,
            path.to_str().unwrap(),
        )
        .unwrap();

        let read = crate::core::planner::parse_curriculum_csv(&path).unwrap();
        assert_eq!(read.name, school.name);
        assert_eq!(read.plans[0].name, "Business, Technology - Shortest Path");
        let read_course = read.get_course("CS1000").expect("CS1000");
        assert_eq!(read_course.name, course.name);
        assert_eq!(read_course.canonical_name, course.canonical_name);
        assert!((read_course.credit_hours - 3.0).abs() < f32::EPSILON);
    }

    /// Every text column of the batch index is quoted, the CIP code included.
    #[test]
    fn test_index_csv_row_quotes_every_text_column() {
        let mut degree = create_test_degree();
        degree.cip_code = Some("11.0701, \"inferred\"".to_string());
        let row = format_index_csv_row(
            &create_test_school(),
            &degree,
            &create_test_stats(),
            &create_test_selected(),
        );
        assert!(
            row.contains(r#","11.0701, ""inferred""","semester","#),
            "{row}"
        );
        assert_eq!(
            crate::core::planner::csv_format::split_line(&row).len(),
            INDEX_CSV_HEADER.split(',').count()
        );
    }

    #[test]
    fn test_degree_summary_creation() {
        let school = create_test_school();
        let degree = create_test_degree();
        let stats = create_test_stats();
        let selected = create_test_selected();

        let summary = DegreeSummary::from_analysis(&school, &degree, &stats, &selected);

        assert_eq!(summary.degree_name, "Computer Science");
        assert_eq!(summary.degree_type, "BS");
        assert_eq!(summary.institution, "Test University");
        assert_eq!(summary.plans_analyzed, 1);
        assert_ne!(summary.timestamp, "");
    }

    #[test]
    fn test_degree_summary_to_json_line() {
        let school = create_test_school();
        let degree = create_test_degree();
        let stats = create_test_stats();
        let selected = create_test_selected();

        let summary = DegreeSummary::from_analysis(&school, &degree, &stats, &selected);
        let json_line = summary.to_json_line().unwrap();

        // Verify it's valid JSON
        assert!(json_line.starts_with('{'));
        assert!(json_line.ends_with('}'));
        assert!(json_line.contains("\"degree_id\":"));
        assert!(json_line.contains("\"plans_analyzed\":1"));
        assert!(json_line.contains("\"stats\":"));
    }

    #[test]
    fn test_export_degree_summary_jsonl() {
        let tmp = TempDir::new().unwrap();

        let school = create_test_school();
        let degree = create_test_degree();
        let stats = create_test_stats();
        let selected = create_test_selected();

        let result = export_degree_summary_jsonl(&school, &degree, &stats, &selected, tmp.path());
        assert!(result.is_ok());

        let path = result.unwrap();
        assert!(path.exists());
        assert!(path.to_string_lossy().contains("_summary.jsonl"));

        let contents = fs::read_to_string(&path).unwrap();
        assert!(contents.contains("\"degree_id\":"));
        assert!(contents.ends_with('\n'));
    }

    #[test]
    fn test_append_degree_summary_jsonl() {
        let tmp = TempDir::new().unwrap();
        let output_path = tmp.path().join("combined.jsonl");

        let school = create_test_school();
        let degree = create_test_degree();
        let stats = create_test_stats();
        let selected = create_test_selected();

        // Append twice
        append_degree_summary_jsonl(&school, &degree, &stats, &selected, &output_path).unwrap();
        append_degree_summary_jsonl(&school, &degree, &stats, &selected, &output_path).unwrap();

        let contents = fs::read_to_string(&output_path).unwrap();
        assert_eq!(contents.lines().count(), 2);
    }

    #[test]
    fn test_export_index_csv() {
        let tmp = TempDir::new().unwrap();

        let school = create_test_school();
        let degree = create_test_degree();
        let stats = create_test_stats();
        let selected = create_test_selected();

        let result = export_index_csv(&school, &degree, &stats, &selected, tmp.path());
        assert!(result.is_ok());

        let path = result.unwrap();
        assert!(path.exists());
        assert!(path.to_string_lossy().contains("index.csv"));

        let contents = fs::read_to_string(&path).unwrap();
        assert!(contents.contains("degree_id,degree_name")); // Header
        assert!(contents.contains("Computer Science")); // Data
    }

    #[test]
    fn test_export_index_csv_appends() {
        let tmp = TempDir::new().unwrap();

        let school = create_test_school();
        let degree = create_test_degree();
        let stats = create_test_stats();
        let selected = create_test_selected();

        // Export twice - second should append without header
        export_index_csv(&school, &degree, &stats, &selected, tmp.path()).unwrap();
        export_index_csv(&school, &degree, &stats, &selected, tmp.path()).unwrap();

        let path = tmp.path().join("index.csv");
        let contents = fs::read_to_string(&path).unwrap();

        // Should have 1 header + 2 data rows
        assert_eq!(contents.lines().count(), 3);
        // Header should only appear once
        assert_eq!(
            contents.matches("degree_id,degree_name").count(),
            1,
            "Header should appear exactly once"
        );
    }

    #[test]
    fn test_export_index_csv_keeps_rows_whole_when_workers_share_the_file() {
        const WORKERS: usize = 8;
        const ROWS_EACH: usize = 200;
        let tmp = TempDir::new().unwrap();
        write_index_csv_header(tmp.path()).unwrap();
        std::thread::scope(|scope| {
            for _ in 0..WORKERS {
                scope.spawn(|| {
                    let (school, degree) = (create_test_school(), create_test_degree());
                    let (stats, selected) = (create_test_stats(), create_test_selected());
                    for _ in 0..ROWS_EACH {
                        export_index_csv(&school, &degree, &stats, &selected, tmp.path()).unwrap();
                    }
                });
            }
        });
        let contents = fs::read_to_string(tmp.path().join("index.csv")).unwrap();
        let columns = INDEX_CSV_HEADER.split(',').count();
        let broken = contents
            .lines()
            .filter(|line| line.split(',').count() != columns)
            .count();
        assert_eq!(broken, 0, "rows run together or are blank");
        assert_eq!(contents.lines().count(), 1 + WORKERS * ROWS_EACH);
    }

    #[test]
    fn test_workers_sharing_a_new_folder_write_one_header_first() {
        // `scripts/analyze-batch.sh` runs one process a file and nothing writes the header.
        let (school, degree) = (create_test_school(), create_test_degree());
        let (stats, selected) = (create_test_stats(), create_test_selected());
        for round in 0..200 {
            let tmp = TempDir::new().unwrap();
            let start = std::sync::Barrier::new(4);
            std::thread::scope(|scope| {
                for _ in 0..4 {
                    scope.spawn(|| {
                        start.wait();
                        export_index_csv(&school, &degree, &stats, &selected, tmp.path()).unwrap();
                    });
                }
            });
            let contents = fs::read_to_string(tmp.path().join("index.csv")).unwrap();
            assert!(
                contents.starts_with(INDEX_CSV_HEADER),
                "round {round}: {contents}"
            );
            assert_eq!(contents.matches("degree_id,").count(), 1, "round {round}");
            assert_eq!(contents.lines().count(), 5, "round {round}");
        }
    }

    #[test]
    fn test_starting_the_index_again_leaves_no_broken_rows() {
        // A second batch into the same folder empties the index while the first is still
        // adding to it.
        let (school, degree) = (create_test_school(), create_test_degree());
        let (stats, selected) = (create_test_stats(), create_test_selected());
        // The rows are the same but for the time in their last column.
        let row = format_index_csv_row(&school, &degree, &stats, &selected);
        let same = &row[..=row.rfind(',').unwrap()];
        for round in 0..50 {
            let tmp = TempDir::new().unwrap();
            let index = write_index_csv_header(tmp.path()).unwrap();
            let header_only = fs::metadata(&index).unwrap().len();
            std::thread::scope(|scope| {
                for _ in 0..4 {
                    scope.spawn(|| {
                        for _ in 0..50 {
                            export_index_csv(&school, &degree, &stats, &selected, tmp.path())
                                .unwrap();
                        }
                    });
                }
                let give_up = std::time::Instant::now() + std::time::Duration::from_secs(10);
                while fs::metadata(&index).unwrap().len() <= header_only {
                    assert!(std::time::Instant::now() < give_up, "no row was written");
                    std::thread::yield_now();
                }
                write_index_csv_header(tmp.path()).unwrap();
            });
            let contents = fs::read_to_string(&index).unwrap();
            assert!(
                contents.starts_with(INDEX_CSV_HEADER),
                "round {round}: {contents}"
            );
            for line in contents.lines().skip(1) {
                assert!(line.starts_with(same), "round {round}: {line}");
            }
        }
    }

    #[test]
    fn test_write_index_csv_header_writes_only_header() {
        let tmp = TempDir::new().unwrap();
        let path = write_index_csv_header(tmp.path()).unwrap();

        assert_eq!(path, tmp.path().join("index.csv"));
        let contents = fs::read_to_string(&path).unwrap();
        assert_eq!(contents.trim_end(), INDEX_CSV_HEADER);
        assert_eq!(contents.lines().count(), 1, "header only, no data rows");
    }

    #[test]
    fn test_write_index_csv_header_creates_missing_parent_dirs() {
        let tmp = TempDir::new().unwrap();
        let nested = tmp.path().join("a").join("b");
        let path = write_index_csv_header(&nested).unwrap();
        assert!(path.exists(), "header file created under a new directory");
    }

    #[test]
    fn test_write_index_csv_header_then_append_gives_one_header() {
        // The parallel-batch contract: pre-write the header, then workers only
        // append rows (export_index_csv must not add a second header).
        let tmp = TempDir::new().unwrap();
        write_index_csv_header(tmp.path()).unwrap();

        let school = create_test_school();
        let degree = create_test_degree();
        let stats = create_test_stats();
        let selected = create_test_selected();
        export_index_csv(&school, &degree, &stats, &selected, tmp.path()).unwrap();

        let contents = fs::read_to_string(tmp.path().join("index.csv")).unwrap();
        assert_eq!(contents.lines().count(), 2, "header + one appended row");
        assert_eq!(
            contents.matches("degree_id,degree_name").count(),
            1,
            "pre-written header must not be duplicated by the append"
        );
    }
}
