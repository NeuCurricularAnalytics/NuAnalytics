//! A stand-in for the database, and a folder whose configuration points at it.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

/// What a stand-in answers to a request with: a JSON body.
pub type Answer = fn(&str) -> String;

fn respond(mut stream: TcpStream, answer: Answer) {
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
    let request = String::from_utf8_lossy(&request);
    let body = answer(&request);
    // A count is what the request for one is answered with.
    let count = if request.to_lowercase().contains("count=exact") {
        format!("Content-Range: 0-0/{body}\r\n")
    } else {
        String::new()
    };
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n{count}Content-Length: {}\r\n\
         Connection: close\r\n\r\n{body}",
        body.len()
    );
}

/// A folder with a configuration that points at a stand-in, signed in to it.
pub struct Place(tempfile::TempDir);

impl Place {
    pub fn new(answer: Answer) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let endpoint = format!("http://{}", listener.local_addr().expect("an address"));
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                respond(stream, answer);
            }
        });
        Self::at(&endpoint)
    }

    /// The same for a backend at `endpoint`, whether there is one or not.
    pub fn at(endpoint: &str) -> Self {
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

    pub fn path(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }

    /// Runs `nuanalytics` in the folder.
    pub fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_nuanalytics"))
            .current_dir(self.0.path())
            .env("XDG_CONFIG_HOME", self.path("config"))
            .env("HOME", self.0.path())
            .args(args)
            .stdin(Stdio::null())
            .output()
            .expect("runs")
    }
}

/// What a command wrote on its standard error.
pub fn errors(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}
