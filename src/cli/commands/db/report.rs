//! `db report`: render a stored analysis run as HTML.

use super::{connect_or_exit, fail, runtime_or_exit, with_next_steps};
use crate::commands::one_line;
use nu_analytics::config::Config;
use nu_analytics::core::query::graduates::AtSchool;
use nu_analytics::core::query::report_source::LoadError;
use nu_analytics::core::statistics::aggregator::Typical;
use nu_analytics::core::untrusted::write_result;
use nu_analytics::database::DbClient;
use std::sync::Arc;

/// A stored program, as listed when asking which one to report on.
#[derive(Debug, serde::Deserialize)]
struct ReportCandidate {
    program_key: String,
    name: Option<String>,
    unitid: Option<i32>,
    catalog_year: Option<String>,
    degree_type: Option<String>,
    institution_raw: Option<String>,
}

impl ReportCandidate {
    /// One line describing this program, for a numbered menu.
    fn label(&self) -> String {
        let name = self.name.as_deref().unwrap_or("(unnamed)");
        let mut parts = vec![name.to_string()];
        if let Some(dt) = &self.degree_type {
            parts.push(dt.clone());
        }
        if let Some(cy) = &self.catalog_year {
            parts.push(cy.clone());
        }
        match (&self.institution_raw, self.unitid) {
            (Some(inst), Some(id)) => parts.push(format!("{inst} [{id}]")),
            (Some(inst), None) => parts.push(inst.clone()),
            // A name search can span institutions, so the unitid is what tells two
            // identically-named programs apart.
            (None, Some(id)) => parts.push(format!("unitid {id}")),
            (None, None) => {}
        }
        parts.join("  ·  ")
    }
}

/// Columns needed to list and then load a candidate program.
const REPORT_CANDIDATE_COLS: &str =
    "program_key,name,unitid,catalog_year,degree_type,institution_raw";

/// Ask the user to choose from `items`, or explain why it cannot.
///
/// Returns `Err` with a ready-to-print message when there is no terminal to prompt on —
/// a script piping this command must fail with the candidates listed rather than block
/// on a read that will never be answered.
fn choose<T>(prompt: &str, items: Vec<T>, label: impl Fn(&T) -> String) -> Result<T, String> {
    use std::io::{IsTerminal as _, Write as _};

    let mut items = items;
    match items.len() {
        0 => return Err("nothing to choose from".to_string()),
        1 => return Ok(items.remove(0)),
        _ => {}
    }

    if !std::io::stdin().is_terminal() {
        let listed = items
            .iter()
            .map(|i| format!("  • {}", one_line(&label(i))))
            .collect::<Vec<_>>()
            .join("\n");
        return Err(format!(
            "{prompt} — {} candidates, and there is no terminal to ask on:\n{listed}",
            items.len()
        ));
    }

    eprintln!("\n{prompt}");
    for (i, item) in items.iter().enumerate() {
        eprintln!("  {:>2}) {}", i + 1, one_line(&label(item)));
    }
    loop {
        eprint!("Choose 1-{} (q to quit): ", items.len());
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line).is_err() {
            return Err("could not read a choice".to_string());
        }
        let trimmed = line.trim();
        if trimmed.eq_ignore_ascii_case("q") {
            return Err("cancelled".to_string());
        }
        match trimmed.parse::<usize>() {
            Ok(n) if n >= 1 && n <= items.len() => return Ok(items.remove(n - 1)),
            // Re-ask rather than exit: a typo should not cost the whole lookup.
            _ => eprintln!("  not a choice on the list"),
        }
    }
}

/// The most institutions a part of a name is matched against, and the most programs listed.
const MOST_SCHOOLS: usize = 500;

const MOST_CANDIDATES: usize = 200;

/// The program with exactly the key `degree`, which needs no school to be found.
async fn program_with_key(
    client: &DbClient,
    degree: &str,
) -> Result<Option<ReportCandidate>, String> {
    use nu_analytics::database::{tables, QueryFilters};

    let filters = QueryFilters::new().eq("program_key", Some(degree.trim()));
    let rows = client
        .select(tables::PROGRAMS, REPORT_CANDIDATE_COLS, &filters, Some(1))
        .await
        .map_err(|e| with_next_steps(&e, client.endpoint()))?;
    Ok(nu_analytics::core::json::parse_first(&rows))
}

/// The `institution_ref`s a `--school` value means: an IPEDS unitid or a reference such as
/// `ca:university-of-toronto` as it is, else every institution with it in its name.
async fn institutions_named(client: &DbClient, school: &str) -> Result<Vec<String>, String> {
    use nu_analytics::database::{tables, QueryFilters};
    #[derive(serde::Deserialize)]
    struct Inst {
        unitid: i32,
    }

    if let Ok((reference, _)) = nu_analytics::database::cips::parse_school(school) {
        return Ok(vec![reference]);
    }
    let filters = QueryFilters::new().ilike("name", Some(school));
    let limit = Some(MOST_SCHOOLS + 1);
    let rows = client
        .select(tables::INSTITUTIONS, "unitid", &filters, limit)
        .await
        .map_err(|e| with_next_steps(&e, client.endpoint()))?;
    let rows: Vec<Inst> = nu_analytics::core::json::parse_json_array(&rows);
    match rows.len() {
        0 => Err(format!("no institution matches '{school}'")),
        n if n > MOST_SCHOOLS => Err(format!(
            "more than {MOST_SCHOOLS} institutions match '{school}'; give more of the name"
        )),
        _ => Ok(rows.iter().map(|inst| inst.unitid.to_string()).collect()),
    }
}

/// The stored programs at `school`, of those that `degree` names when it is given.
async fn report_candidates(
    client: &DbClient,
    school: &str,
    degree: Option<&str>,
) -> Result<Vec<ReportCandidate>, String> {
    use nu_analytics::database::{tables, QueryFilters};

    let refs = institutions_named(client, school).await?;
    let at_school = || QueryFilters::new().in_list("institution_ref", &refs);
    let limit = MOST_CANDIDATES + 1;
    let found = match degree.map(str::trim) {
        // `--degree` as promised: a program key, a degree id, or part of the name.
        Some(pattern) => {
            nu_analytics::core::query::degrees::find_programs(
                client,
                REPORT_CANDIDATE_COLS,
                at_school,
                pattern,
                limit,
            )
            .await
        }
        None => client
            .select(
                tables::PROGRAMS,
                REPORT_CANDIDATE_COLS,
                &at_school(),
                Some(limit),
            )
            .await
            .map(|rows| nu_analytics::core::json::parse_json_array(&rows)),
    };
    let mut found: Vec<ReportCandidate> = found.map_err(|e| {
        let e = with_next_steps(&e, client.endpoint());
        format!("searching the stored programs at '{school}': {e}")
    })?;
    if nu_analytics::core::json::cut_to(&mut found, MOST_CANDIDATES) {
        eprintln!(
            "⚠ only {MOST_CANDIDATES} of the programs at '{school}' are listed; narrow them with \
             --degree"
        );
    }
    Ok(found)
}

/// Variants that actually have a stored run for `program_key`, newest first.
async fn stored_variants(client: &DbClient, program_key: &str) -> Result<Vec<String>, String> {
    nu_analytics::core::query::metrics::run_variants(client, program_key)
        .await
        .map_err(|e| {
            let e = with_next_steps(&e, client.endpoint());
            format!("reading the analysis runs of {program_key}: {e}")
        })
}

/// Resolve `-o` to the file to write.
///
/// A path ending in `.html` is taken literally; anything else is a directory that will
/// hold `<degree-id>-analysis.html`, matching what `degree analyze --report-dir` writes.
fn resolve_report_path(output: Option<&std::path::Path>, degree_id: &str) -> std::path::PathBuf {
    let default_name = nu_analytics::core::report::report_file_name(degree_id);
    match output {
        Some(p)
            if p.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("html")) =>
        {
            p.to_path_buf()
        }
        Some(dir) => dir.join(default_name),
        None => std::path::PathBuf::from(default_name),
    }
}

/// The program to report on, asking for what is missing or ambiguous. Also says whether it had
/// to ask.
fn choose_program(
    rt: &tokio::runtime::Runtime,
    client: &DbClient,
    school: Option<&str>,
    degree: Option<&str>,
) -> Result<(ReportCandidate, bool), String> {
    if let Some(key) = degree.filter(|_| school.is_none()) {
        if let Some(program) = rt.block_on(program_with_key(client, key))? {
            return Ok((program, false));
        }
    }
    let named = match school {
        Some(school) => school.to_string(),
        None => prompt_line(
            "Which school? (IPEDS unitid, a reference such as ca:university-of-toronto, or \
             part of the name): ",
        )?,
    };
    let candidates = rt.block_on(report_candidates(client, &named, degree))?;
    if candidates.is_empty() {
        let matching = degree.map_or(String::new(), |d| format!(" matching '{d}'"));
        return Err(format!("no stored program at '{named}'{matching}"));
    }
    let was_asked = school.is_none() || candidates.len() > 1;
    let chosen = choose("Which degree?", candidates, ReportCandidate::label)?;
    Ok((chosen, was_asked))
}

/// Run `db report`.
pub(super) fn run_report(
    config: &Config,
    school: Option<&str>,
    degree: Option<&str>,
    variant: Option<&str>,
    output: Option<&std::path::Path>,
    include_demographics: Option<AtSchool>,
) {
    let rt = runtime_or_exit();
    let client = Arc::new(connect_or_exit(&rt, config));
    let (chosen, mut has_asked) = match choose_program(&rt, &client, school, degree) {
        Ok(chosen) => chosen,
        Err(e) => fail(&e),
    };

    let variant = variant.map_or_else(
        || {
            let (variant, was_asked) = choose_variant(&rt, &client, &chosen.program_key);
            has_asked |= was_asked;
            variant
        },
        ToString::to_string,
    );
    let school = school_of_graduates(include_demographics, has_asked, || {
        wants_demographics(chosen.unitid)
    });

    let mut stored = match rt.block_on(nu_analytics::core::query::report_source::load(
        &client,
        &chosen.program_key,
        Some(&variant),
    )) {
        Ok(s) => s,
        Err(LoadError::Backend { op, error }) => {
            let e = with_next_steps(&error, client.endpoint());
            fail(&format!("{op}: {e}"))
        }
        Err(e) => fail(&e.to_string()),
    };

    let path = resolve_report_path(output, &stored.program.degree.degree_id());
    let graduates = school.map(|school| {
        let key = Some(chosen.program_key.as_str());
        crate::commands::graduates::of_degree(&rt, &client, &stored.program.degree, school, key)
    });
    let settings = &config.degree_analysis;
    let typical = Typical::from_setting(&settings.calc_strategy);
    stored.stats = stored.stats.showing(typical);
    let html = match stored.render_html(settings.elective_min_options, graduates.as_ref()) {
        Ok(h) => h,
        Err(e) => fail(&e),
    };
    if let Err(e) = write_result(&path, html) {
        fail(&format!("could not write {}: {e}", path.display()));
    }

    eprintln!(
        "✓ {}  ·  {} run {}{}",
        one_line(&chosen.label()),
        one_line(&stored.run.variant),
        stored.run.created_at.as_deref().unwrap_or("(undated)"),
        stored
            .run
            .analyzer_version
            .as_deref()
            .map_or(String::new(), |v| format!("  ·  analyzer {v}")),
    );
    println!("{}", path.display());
}

/// The school whose graduates to add: the one `given`, or the program's own when `ask` says yes.
/// A command that had all it needed, so that nothing else `was_asked`, runs without a question,
/// as in a script.
fn school_of_graduates(
    given: Option<AtSchool>,
    was_asked: bool,
    ask: impl FnOnce() -> bool,
) -> Option<AtSchool> {
    given.or_else(|| (was_asked && ask()).then_some(AtSchool::Own))
}

/// Ask whether to add the graduates to a report on a program of the school `unitid`.
fn wants_demographics(unitid: Option<i32>) -> bool {
    use std::io::Write as _;

    if unitid.is_none() {
        eprintln!("No graduate demographics: IPEDS has no code for the school of this program.");
        return false;
    }
    eprint!("Include graduate demographics from IPEDS? [y/N]: ");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    // Anything but a yes is a no, the end of the input included.
    std::io::stdin().read_line(&mut line).is_ok() && is_yes(&line)
}

/// Whether an answer to a yes-or-no question is a yes. Nothing entered is not.
fn is_yes(answer: &str) -> bool {
    matches!(answer.trim().to_lowercase().as_str(), "y" | "yes")
}

/// Ask which stored variant to report on, exiting when there is none to choose. Also says
/// whether there was a choice to ask about.
fn choose_variant(
    rt: &tokio::runtime::Runtime,
    client: &DbClient,
    program_key: &str,
) -> (String, bool) {
    let variants = match rt.block_on(stored_variants(client, program_key)) {
        Ok(v) if v.is_empty() => fail(&format!(
            "no analysis run stored for {program_key} — import it first"
        )),
        Ok(v) => v,
        Err(e) => fail(&e),
    };
    let was_asked = variants.len() > 1;
    match choose("Which variant?", variants, Clone::clone) {
        Ok(v) => (v, was_asked),
        Err(e) => fail(&e),
    }
}

/// Read one trimmed line, refusing when there is no terminal to read from.
fn prompt_line(prompt: &str) -> Result<String, String> {
    use std::io::{IsTerminal as _, Write as _};
    if !std::io::stdin().is_terminal() {
        return Err(format!(
            "{prompt}— no terminal to ask on; pass the flag instead"
        ));
    }
    eprint!("{prompt}");
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    std::io::stdin()
        .read_line(&mut line)
        .map_err(|e| format!("could not read input: {e}"))?;
    let trimmed = line.trim().to_string();
    if trimmed.is_empty() {
        return Err("nothing entered".to_string());
    }
    Ok(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_yes_is_a_yes_and_a_school_without_a_code_is_not_asked_about() {
        for (answer, yes) in [
            ("y\n", true),
            (" YES ", true),
            ("\n", false),
            ("", false),
            ("n", false),
            ("yep", false),
        ] {
            assert_eq!(is_yes(answer), yes, "{answer:?}");
        }
        assert!(!wants_demographics(None), "without reading an answer");
    }

    #[test]
    fn graduates_are_asked_about_only_beside_another_question() {
        let asks = |given, was_asked, says| {
            let mut asked = false;
            let school = school_of_graduates(given, was_asked, || {
                asked = true;
                says
            });
            (school, asked)
        };
        assert_eq!(asks(None, false, true), (None, false));
        assert_eq!(asks(None, true, true), (Some(AtSchool::Own), true));
        assert_eq!(asks(None, true, false), (None, true));
        let given = Some(AtSchool::Code(5));
        assert_eq!(asks(given, true, false), (given, false));
        assert_eq!(asks(given, false, false), (given, false));
    }

    fn candidate(name: Option<&str>, unitid: Option<i32>, inst: Option<&str>) -> ReportCandidate {
        ReportCandidate {
            program_key: "prog:1".to_string(),
            name: name.map(ToString::to_string),
            unitid,
            catalog_year: Some("2024-2025".to_string()),
            degree_type: Some("BS".to_string()),
            institution_raw: inst.map(ToString::to_string),
        }
    }

    #[test]
    fn test_report_candidate_label_carries_what_tells_two_programs_apart() {
        let label = candidate(Some("BS in CS"), Some(141_574), Some("UH Manoa")).label();
        for part in ["BS in CS", "BS", "2024-2025", "UH Manoa", "141574"] {
            assert!(label.contains(part), "{part} missing from {label}");
        }
    }

    #[test]
    fn test_report_candidate_label_survives_missing_fields() {
        // A name search can span institutions, so the unitid must still show even when
        // the program carries no institution string.
        let label = candidate(None, Some(141_574), None).label();
        assert!(label.contains("(unnamed)"), "{label}");
        assert!(label.contains("141574"), "unitid lost: {label}");

        let bare = ReportCandidate {
            program_key: "prog:1".to_string(),
            name: None,
            unitid: None,
            catalog_year: None,
            degree_type: None,
            institution_raw: None,
        };
        assert_eq!(bare.label(), "(unnamed)");
    }

    #[test]
    fn test_resolve_report_path_treats_an_html_path_as_the_file() {
        let path = resolve_report_path(Some(std::path::Path::new("/tmp/x/out.html")), "deg");
        assert_eq!(path, std::path::Path::new("/tmp/x/out.html"));
    }

    #[test]
    fn test_resolve_report_path_treats_anything_else_as_a_directory() {
        let dir = std::env::temp_dir().join("nuanalytics-report-dir-test");
        let path = resolve_report_path(Some(&dir), "my-degree");
        assert_eq!(path, dir.join("my-degree-analysis.html"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_resolve_report_path_defaults_to_the_current_directory() {
        let path = resolve_report_path(None, "my-degree");
        assert_eq!(path, std::path::Path::new("my-degree-analysis.html"));
    }

    #[test]
    fn test_resolve_report_path_is_case_insensitive_about_the_extension() {
        let path = resolve_report_path(Some(std::path::Path::new("/tmp/x/OUT.HTML")), "deg");
        assert_eq!(path, std::path::Path::new("/tmp/x/OUT.HTML"));
    }

    #[test]
    fn test_choose_takes_the_only_option_without_asking() {
        // Tests run without a terminal, so reaching the prompt would fail here — which
        // is exactly the property being pinned: one candidate must not prompt.
        let picked = choose("pick", vec!["only"], |s| (*s).to_string()).expect("auto-selected");
        assert_eq!(picked, "only");
    }

    #[test]
    fn test_choose_without_a_terminal_lists_the_candidates_instead_of_blocking() {
        // A script piping this command must fail with the options visible rather than
        // block forever on a read nothing will answer.
        let err = choose("Which degree?", vec!["alpha", "beta"], |s| (*s).to_string())
            .expect_err("must refuse");
        assert!(err.contains("Which degree?"), "{err}");
        assert!(err.contains("no terminal"), "{err}");
        assert!(err.contains("alpha") && err.contains("beta"), "{err}");
    }

    #[test]
    fn test_choose_with_nothing_to_offer_says_so() {
        let err = choose("pick", Vec::<&str>::new(), |s| (*s).to_string()).expect_err("empty");
        assert!(err.contains("nothing to choose"), "{err}");
    }
}
