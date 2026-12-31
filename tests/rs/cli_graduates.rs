//! `--include-demographics` on the command line, against a stand-in for the database.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

/// What the stand-in answers to a request: one school, one IPEDS year, nobody who graduated,
/// and one stored program.
fn answer(request: &str) -> String {
    let line = request.lines().next().unwrap_or_default();
    let has = |part: &str| line.contains(part);
    if has("/rpc/") {
        return r#"[{"unitid":5,"name":"Example University","year":2025,"rows":[],"baseline":null}]"#
            .to_string();
    }
    if has("/institution_completion_totals") {
        return r#"[{"year":2025}]"#.to_string();
    }
    if has("/institutions") && has("unitid=eq.5") {
        return r#"[{"unitid":5,"name":"Example University"}]"#.to_string();
    }
    if has("/programs") && has("document") {
        let document = degree("Stored", "11.0701", None);
        return format!(
            r#"[{{"program_key":"prog:5|x","degree_id":"stored","name":"Sto\u001b[31m\u009b2J\nred","unitid":5,"document":{document}}}]"#
        );
    }
    if has("/programs") && has("select=unitid&") {
        return r#"[{"unitid":5}]"#.to_string();
    }
    "[]".to_string()
}

fn respond(mut stream: TcpStream) {
    let mut request = Vec::new();
    let mut part = [0; 4096];
    loop {
        let read = stream.read(&mut part).unwrap_or(0);
        request.extend_from_slice(&part[..read]);
        let text = String::from_utf8_lossy(&request);
        let body = text.split_once("\r\n\r\n").map(|(head, body)| {
            let lengths = head.lines().filter_map(|line| line.split_once(':'));
            let mut lengths =
                lengths.filter(|(name, _)| name.eq_ignore_ascii_case("content-length"));
            let length = lengths
                .next()
                .and_then(|(_, value)| value.trim().parse().ok());
            body.len() >= length.unwrap_or(0)
        });
        if read == 0 || body == Some(true) {
            break;
        }
    }
    let body = answer(&String::from_utf8_lossy(&request));
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
}

/// A degree of one course, as JSON.
fn degree(name: &str, cip: &str, unitid: Option<i32>) -> String {
    serde_json::json!({
        "degree": {
            "id": name.to_lowercase(), "name": name, "degree_type": "BS", "institution": "Example",
            "system_type": "semester", "total_credits": 3, "cip_code": cip, "unitid": unitid,
        },
        "requirements": { "core": { "type": "all", "category": "major", "courses": ["CS1"] } },
        "courses": { "CS1": { "name": "CS1", "prefix": "CS", "number": "1", "credit_hours": 3 } },
    })
    .to_string()
}

/// A folder with a configuration that points at a stand-in, and where reports go.
struct Place(tempfile::TempDir);

impl Place {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let endpoint = format!("http://{}", listener.local_addr().expect("an address"));
        std::thread::spawn(move || listener.incoming().flatten().for_each(respond));
        let place = Self(tempfile::tempdir().expect("a folder"));
        let settings = format!(
            "[database]\nendpoint = \"{endpoint}\"\nanon_key = \"anon\"\nauth_file = \"session.json\"\n"
        );
        std::fs::write(place.path("nuanalytics.toml"), settings).expect("writes");
        let signed_in = serde_json::json!({
            "endpoint": endpoint, "access_token": "jwt", "refresh_token": "r",
            "expires_at": 9_999_999_999_i64, "user_email": null,
        });
        std::fs::write(place.path("session.json"), signed_in.to_string()).expect("writes");
        place
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }

    /// Writes a degree and gives its name.
    fn degree(&self, name: &str, cip: &str, unitid: Option<i32>) -> String {
        let file = format!("{name}.json");
        std::fs::write(self.path(&file), degree(name, cip, unitid)).expect("writes");
        file
    }

    fn analyze(&self, args: &[&str]) -> Output {
        let folder: &Path = self.0.path();
        Command::new(env!("CARGO_BIN_EXE_nuanalytics"))
            .current_dir(folder)
            .env("XDG_CONFIG_HOME", self.path("config"))
            .env("HOME", folder)
            .args(["degree", "analyze", "--no-metrics", "--report-dir", "out"])
            .args(args)
            .stdin(Stdio::null())
            .output()
            .expect("runs")
    }

    fn report(&self, name: &str) -> String {
        std::fs::read_to_string(self.path(&format!("out/{name}-analysis.html")))
            .expect("the report")
    }
}

fn errors(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// Each has the reason for its own code, so the pool gave each worker its own answer.
#[test]
fn every_file_of_a_pool_has_its_own_graduates() {
    let place = Place::new();
    let files = [("a", "11.0701"), ("b", "11.0101"), ("c", "52.0201")];
    let names = files.map(|(name, cip)| place.degree(name, cip, Some(5)));
    let names = names.each_ref().map(String::as_str);
    let run = place.analyze(&[&names[..], &["--include-demographics", "-j", "2"]].concat());
    assert!(run.status.success(), "{}", errors(&run));
    for (name, cip) in files {
        let page = place.report(name);
        assert!(page.contains("<h2>Graduates</h2>"), "{name}");
        let says = format!("no graduates of Example University under CIP {cip}");
        assert!(page.contains(&says), "{name}");
    }
    // Without the option there is no section.
    let run = place.analyze(&["a.json"]);
    assert!(run.status.success() && !place.report("a").contains("<h2>Graduates</h2>"));
}

#[test]
fn what_is_wrong_with_a_school_is_said_of_every_file_before_the_analysis() {
    let place = Place::new();
    for (name, unitid) in [
        ("known", Some(5)),
        ("other", None),
        ("third", None),
        ("wrong", Some(9)),
    ] {
        place.degree(name, "11.0701", unitid);
    }
    let run = place.analyze(&[
        "known.json",
        "other.json",
        "third.json",
        "--include-demographics",
    ]);
    let said = errors(&run);
    assert_eq!(run.status.code(), Some(1), "{said}");
    assert!(
        said.contains("• other.json") && said.contains("• third.json"),
        "{said}"
    );
    assert!(!said.contains("• known.json"), "{said}");
    let run = place.analyze(&["known.json", "wrong.json", "--include-demographics"]);
    let said = errors(&run);
    assert_eq!(run.status.code(), Some(1), "{said}");
    assert!(
        said.contains("✗ wrong.json: no institution has the IPEDS code 9"),
        "{said}"
    );
    // A code without the = sign is a file that is not there.
    let run = place.analyze(&["known.json", "--include-demographics", "126818"]);
    let said = errors(&run);
    assert_eq!(run.status.code(), Some(1), "{said}");
    assert!(said.contains("--include-demographics=126818"), "{said}");
    assert!(!place.path("out").exists(), "nothing was analyzed");
    // With it, the code is for all of them.
    let run = place.analyze(&["other.json", "--include-demographics=5"]);
    assert!(run.status.success(), "{}", errors(&run));
    assert!(place.report("other").contains("under CIP 11.0701"));
}

/// The document names no school, and the program is stored for one.
#[test]
fn a_stored_program_is_counted_at_the_school_it_is_stored_for() {
    let place = Place::new();
    let run = place.analyze(&["--from-db", "prog:5|x", "--include-demographics"]);
    assert!(run.status.success(), "{}", errors(&run));
    // The name of the row is someone else's text.
    let said = errors(&run);
    assert!(said.contains("Loaded stored program: Sto"), "{said}");
    let steering = said.chars().find(|c| c.is_control() && *c != '\n');
    assert_eq!(steering, None, "{said:?}");
    assert!(!said.contains("\nred"), "{said:?}");
    let page = place.report("stored");
    assert!(
        page.contains("no graduates of Example University under CIP 11.0701"),
        "{page}"
    );
}
