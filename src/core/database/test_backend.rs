//! A stub `PostgREST` for tests: answers each request from a route table, counts the
//! writes, and keeps what each function call sent.
//!
//! Reads every request in full — headers, then `Content-Length` bytes of body — before
//! answering. A stub that answered after one read and closed would reset the connection
//! under a client still sending a large `PATCH`.

use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::DbClient;

/// A stub backend. `GET`s and function calls (`/rpc/`) answer with the body of the first
/// route whose text appears in the request line (else `[]`); every other request is a
/// write, answered with an empty body and `Content-Range: */1`.
pub struct Backend {
    /// The client pointed at it.
    pub client: DbClient,
    /// The request lines of the writes so far.
    writes: Arc<Mutex<Vec<String>>>,
    /// The JSON body of each function call so far.
    calls: Arc<Mutex<Vec<serde_json::Value>>>,
}

impl Backend {
    /// How many writes it has answered.
    pub fn write_count(&self) -> usize {
        self.requests().len()
    }

    /// The request line of each write, in order.
    pub fn requests(&self) -> Vec<String> {
        self.writes.lock().expect("no panic while held").clone()
    }

    /// The `params` each function call bound, in order.
    pub fn params_sent(&self) -> Vec<serde_json::Value> {
        let calls = self.calls.lock().expect("no panic while held");
        calls.iter().map(|body| body["params"].clone()).collect()
    }

    /// The SQL each function call sent, in order.
    pub fn queries_sent(&self) -> Vec<String> {
        let calls = self.calls.lock().expect("no panic while held");
        let sql = |body: &serde_json::Value| body["q"].as_str().unwrap_or_default().to_string();
        calls.iter().map(sql).collect()
    }
}

async fn read_request(stream: &mut tokio::net::TcpStream) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    while let Ok(n) = stream.read(&mut chunk).await {
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
        let text = String::from_utf8_lossy(&buf);
        if let Some(end) = text.find("\r\n\r\n") {
            let length = text[..end]
                .lines()
                .find_map(|l| {
                    let (name, value) = l.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().ok())?
                })
                .unwrap_or(0);
            if buf.len() >= end + 4 + length {
                break;
            }
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

/// The extra headers and body for one request: a `GET` or a function call answered from the
/// first route in its request line (else `[]`), anything else recorded as a write.
fn respond(
    request: &str,
    routes: &[(&'static str, String)],
    writes: &Mutex<Vec<String>>,
    calls: &Mutex<Vec<serde_json::Value>>,
) -> (&'static str, String) {
    let line = request.lines().next().unwrap_or("");
    let is_call = line.contains("/rpc/");
    if is_call {
        let body = request.split_once("\r\n\r\n").map_or("", |(_, body)| body);
        calls
            .lock()
            .expect("no panic while held")
            .push(serde_json::from_str(body).expect("a function call sends JSON"));
    }
    if is_call || line.starts_with("GET ") {
        let body = routes
            .iter()
            .find(|(path, _)| line.contains(path))
            .map_or_else(|| "[]".to_string(), |(_, b)| b.clone());
        ("", body)
    } else {
        writes
            .lock()
            .expect("no panic while held")
            .push(line.to_string());
        ("Content-Range: */1\r\n", String::new())
    }
}

/// Start a stub serving `routes` — `(text in the request line, JSON body)` pairs.
pub async fn routed(routes: Vec<(&'static str, String)>) -> Backend {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind ephemeral port");
    let url = format!("http://{}", listener.local_addr().expect("local addr"));
    let writes = Arc::new(Mutex::new(Vec::new()));
    let counter = writes.clone();
    let calls = Arc::new(Mutex::new(Vec::new()));
    let recorder = calls.clone();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let request = read_request(&mut stream).await;
            let (extra, body) = respond(&request, &routes, &counter, &recorder);
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n{extra}\
                 Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes()).await;
        }
    });
    Backend {
        client: DbClient::new(&url, "anon", "jwt".to_string()).expect("stub client"),
        writes,
        calls,
    }
}

/// A client nothing answers: reaching the network fails, so a test that gets a refusal
/// instead proves the refusal came first.
pub fn unreachable() -> DbClient {
    DbClient::new("http://127.0.0.1:9", "anon", "jwt".to_string()).expect("client")
}
