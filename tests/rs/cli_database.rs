//! Commands that read the database, against a stand-in for it.

use super::stand_in::{errors, Place};

/// A program outside the US and one stored in two dated versions, none with a run.
fn answer(request: &str) -> String {
    let line = request.lines().next().unwrap_or_default();
    let has = |part: &str| line.contains(part);
    let abroad = r#"[{"program_key":"prog:ca:uni|2025|BS|cs","name":"CS","unitid":null}]"#;
    let document = r#"{"degree":{"id":"twice","name":"T","degree_type":"BS","system_type":"semester",
        "total_credits":3},"requirements":{"core":{"type":"all","courses":["CS1"]}},
        "courses":{"CS1":{"name":"CS1","prefix":"CS","number":"1","credit_hours":3}}}"#;
    if has("/programs") && has("program_key=eq.prog%3Aca%3Auni") {
        return abroad.to_string();
    }
    if has("/programs") && has("degree_id=eq.twice") {
        return format!(
            r#"[{{"program_key":"prog:5|2025|BS|twice","name":"T","document":{document}}},
                {{"program_key":"prog:5|2025|BS|twice|v2026-03-15","version_date":"2026-03-15",
                  "name":"T","document":{document}}}]"#
        );
    }
    if has("/programs") && has("institution_ref=in.") && has("ca%3Auni") {
        return abroad.to_string();
    }
    // Three runs are counted and two come back: the row limit cut the third.
    if request.to_lowercase().contains("count=exact") {
        return "3".to_string();
    }
    if has("/analysis_runs") && has("run_key%2Cprogram_key") {
        return r#"[{"run_key":"a","program_key":"p","variant":"full"},
                   {"run_key":"b","program_key":"p","variant":"full"}]"#
            .to_string();
    }
    "[]".to_string()
}

/// `db report` found programs by unitid only, so one of a school outside the US had no report.
#[test]
fn a_program_outside_the_us_can_be_reported_on_by_its_key_or_its_school() {
    let place = Place::new(answer);
    let key = "prog:ca:uni|2025|BS|cs";
    for named in [
        &["--degree", key][..],
        &["--school", "ca:uni"],
        &["--school", "ca:uni", "--degree", key],
    ] {
        let run = place.run(&[&["db", "report", "--variant", "full"], named].concat());
        let said = errors(&run);
        assert_eq!(run.status.code(), Some(1), "{said}");
        let found = format!("no `full` analysis run stored for {key}");
        assert!(said.contains(&found), "{named:?}: {said}");
    }
    // A key that is none still needs a school.
    let said = errors(&place.run(&["db", "report", "--degree", "nothing"]));
    assert!(said.contains("Which school?"), "{said}");
}

#[test]
fn the_newest_dated_version_of_a_program_is_the_one_analyzed() {
    let place = Place::new(answer);
    let run = place.run(&["degree", "analyze", "--from-db", "twice", "--no-metrics"]);
    let said = errors(&run);
    assert!(run.status.success(), "{said}");
    assert!(
        said.contains("program_key prog:5|2025|BS|twice|v2026-03-15"),
        "{said}"
    );
}

/// With two of three runs read, `--keep 1` would have kept one it was asked to drop.
#[test]
fn runs_are_not_pruned_from_a_list_that_was_cut_short() {
    let run = Place::new(answer).run(&["db", "prune", "--keep", "1", "--dry-run"]);
    let said = errors(&run);
    assert_eq!(run.status.code(), Some(1), "{said}");
    assert!(
        said.contains("read 2 of the 3 analysis_runs rows"),
        "{said}"
    );
}

/// Three commands gave the bare error, and nothing on what to do about it.
#[test]
fn every_command_says_what_to_do_about_a_backend_that_does_not_answer() {
    let place = Place::at("http://127.0.0.1:9");
    std::fs::write(place.path("HD2024.csv"), "UNITID,INSTNM\n1,A\n").expect("writes");
    for args in [
        &["db", "prune", "--keep", "1"][..],
        &["db", "validate", "HD2024.csv", "--year", "2024"],
        &["db", "report", "--school", "5"],
        &["degree", "analyze", "--from-db", "x"],
        &["db", "query", "schools"],
    ] {
        let run = place.run(args);
        let said = format!("{}{}", errors(&run), String::from_utf8_lossy(&run.stdout));
        assert_eq!(run.status.code(), Some(1), "{args:?}: {said}");
        assert!(
            said.contains("could not reach http://127.0.0.1:9"),
            "{args:?}: {said}"
        );
    }
}

/// The token removed is that of the backend that issued it, whatever is configured now.
#[test]
fn signing_out_names_the_backend_the_session_was_for() {
    let place = Place::at("https://was.example.org");
    let settings = std::fs::read_to_string(place.path("nuanalytics.toml")).expect("reads");
    let settings = settings.replace("was.example.org", "is.example.org");
    std::fs::write(place.path("nuanalytics.toml"), settings).expect("writes");
    let said = place.run(&["db", "logout"]).stdout;
    let said = String::from_utf8_lossy(&said);
    assert!(
        said.contains("stays valid at https://was.example.org"),
        "{said}"
    );
}

/// A program with one stored run, whose medians are 1 and whose means are 2.
fn one_run(request: &str) -> String {
    let line = request.lines().next().unwrap_or_default();
    let metric = r#"{"min":0,"max":9,"mean":2,"std_dev":1,"median":1,"q1":1,"q3":1}"#;
    let all = |names: &[&str]| {
        let metrics = names.iter().map(|name| format!(r#""{name}":{metric}"#));
        metrics.collect::<Vec<_>>().join(",")
    };
    if line.contains("/programs") {
        return r#"[{"program_key":"prog:5|2025|BS|one","degree_id":"one","name":"One","unitid":5,
            "document":{"degree":{"id":"one","name":"One","degree_type":"BS","total_credits":3},
            "requirements":{"core":{"type":"all","courses":["CS1"]}},
            "courses":{"CS1":{"name":"CS1","prefix":"CS","number":"1","credit_hours":3}}}}]"#
            .to_string();
    }
    if line.contains("/analysis_runs") {
        let metrics = all(&["complexity", "delay", "credits", "avg_chain_length"]);
        return format!(
            r#"[{{"run_key":"r","variant":"full","created_at":"2026-12-31","variations_run":2,
                "analyzer_version":"0.9.0","degree_metrics":{{{metrics}}}}}]"#
        );
    }
    if line.contains("/analysis_course_metrics") {
        let metrics = all(&[
            "complexity",
            "centrality",
            "delay",
            "blocking",
            "chain_length",
        ]);
        return format!(r#"[{{"course_code":"CS1","plan_count":2,"metrics":{{{metrics}}}}}]"#);
    }
    "[]".to_string()
}

/// The setting was only recorded with a run, and a report showed one or the other by the column.
#[test]
fn a_report_shows_the_median_or_the_mean_as_the_configuration_says() {
    for (setting, heading, figure) in [("median", "Median", "1.0"), ("mean", "Mean", "2.0")] {
        let place = Place::new(one_run);
        let file = place.path("nuanalytics.toml");
        let settings = std::fs::read_to_string(&file).expect("reads");
        let settings = format!("{settings}[degree_analysis]\ncalc_strategy = \"{setting}\"\n");
        std::fs::write(&file, settings).expect("writes");
        let key = "prog:5|2025|BS|one";
        let run = place.run(&[
            "db",
            "report",
            "--degree",
            key,
            "--variant",
            "full",
            "-o",
            "x.html",
        ]);
        assert!(run.status.success(), "{}", errors(&run));
        let page = std::fs::read_to_string(place.path("x.html")).expect("the report");
        let columns = format!("<th>{heading} / Min / Max</th>");
        assert_eq!(page.matches(&columns).count(), 4, "{setting}");
        let cell = format!("<td>{figure} / 0.0 / 9.0</td>");
        assert_eq!(page.matches(&cell).count(), 4, "{setting}");
        assert!(
            page.contains(&format!("Complexity ({heading})")),
            "{setting}"
        );
    }
}
