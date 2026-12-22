//! ContentsStore tests against a loopback stub of the GitHub contents
//! API: optimistic-concurrency conflict on the first PUT, then success.
//! No real network or credentials (fake token only).

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use openfox_deploy::{ContentsStore, DeploymentRecord, DeploymentStatus, RegistryStore};

const FAKE_TOKEN: &str = "fake-github-token-for-contents-stub-0123456789";

#[derive(Default)]
struct StubState {
    gets: usize,
    puts: usize,
    put_bodies: Vec<String>,
    stored_json: String,
    sha: String,
    conflict_first_put: bool,
    missing: bool,
}

struct StubServer {
    base_url: String,
    state: Arc<Mutex<StubState>>,
    shutdown: Arc<AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl StubServer {
    fn start(state: StubState) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind stub");
        listener.set_nonblocking(true).expect("nonblocking");
        let addr = listener.local_addr().expect("stub addr");
        let shared = Arc::new(Mutex::new(state));
        let shutdown = Arc::new(AtomicBool::new(false));
        let thread_state = Arc::clone(&shared);
        let thread_shutdown = Arc::clone(&shutdown);
        let handle = std::thread::spawn(move || {
            while !thread_shutdown.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));
                        handle_connection(&mut stream, &thread_state);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(std::time::Duration::from_millis(2));
                    }
                    Err(_) => break,
                }
            }
        });
        Self {
            base_url: format!("http://{addr}"),
            state: shared,
            shutdown,
            handle: Some(handle),
        }
    }
}

impl Drop for StubServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn read_request(stream: &mut std::net::TcpStream) -> Option<(String, String)> {
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end;
    loop {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return None,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if let Some(pos) = find(&buf, b"\r\n\r\n") {
                    header_end = pos + 4;
                    break;
                }
                if buf.len() > 64 * 1024 {
                    return None;
                }
            }
        }
    }
    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let mut content_length = 0usize;
    for line in head.lines() {
        if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            content_length = v.trim().parse().unwrap_or(0);
        }
    }
    while buf.len() - header_end < content_length {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    let body = String::from_utf8_lossy(&buf[header_end..]).into_owned();
    Some((head, body))
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn respond(stream: &mut std::net::TcpStream, status: u16, reason: &str, body: &str) {
    let text = format!(
        "HTTP/1.1 {status} {reason}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(text.as_bytes());
    let _ = stream.flush();
}

fn handle_connection(stream: &mut std::net::TcpStream, state: &Arc<Mutex<StubState>>) {
    let Some((head, body)) = read_request(stream) else {
        return;
    };
    let request_line = head.lines().next().unwrap_or_default().to_owned();
    let mut guard = state.lock().expect("stub state");
    if request_line.starts_with("GET ") {
        guard.gets += 1;
        if guard.missing {
            respond(stream, 404, "Not Found", r#"{"message":"Not Found"}"#);
            return;
        }
        let wire = serde_json::json!({
            "sha": guard.sha,
            "content": base64::engine::general_purpose::STANDARD.encode(guard.stored_json.as_bytes()),
            "encoding": "base64",
        });
        respond(stream, 200, "OK", &wire.to_string());
    } else if request_line.starts_with("PUT ") {
        guard.puts += 1;
        if guard.conflict_first_put && guard.puts == 1 {
            respond(
                stream,
                409,
                "Conflict",
                r#"{"message":"sha does not match"}"#,
            );
            return;
        }
        guard.put_bodies.push(body.clone());
        let parsed: serde_json::Value = serde_json::from_str(&body).expect("put body is json");
        let content_b64 = parsed["content"].as_str().expect("content field");
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(content_b64)
            .expect("content is base64");
        guard.stored_json = String::from_utf8(decoded).expect("content utf8");
        guard.sha = "sha2".to_owned();
        respond(stream, 200, "OK", r#"{"content":{"sha":"sha2"}}"#);
    } else {
        respond(stream, 405, "Method Not Allowed", r#"{"message":"nope"}"#);
    }
}

fn sample_record() -> DeploymentRecord {
    DeploymentRecord {
        repository_id: 4242,
        pr_number: 42,
        review_id: "review_test_1".to_owned(),
        head_sha: "a".repeat(40),
        domain: "pr-42-0123456789abcdef0123456789abcdef.surge.sh".to_owned(),
        deployment_id: "0123456789abcdef0123456789abcdef".to_owned(),
        status: DeploymentStatus::Active,
        created_at: "2026-12-14T10:00:00Z".to_owned(),
        updated_at: "2026-12-14T10:00:00Z".to_owned(),
    }
}

#[tokio::test]
async fn put_retries_on_conflict_and_commits_with_machine_message() {
    let server = StubServer::start(StubState {
        stored_json: "[]\n".to_owned(),
        sha: "sha1".to_owned(),
        conflict_first_put: true,
        ..StubState::default()
    });
    let store = ContentsStore::new(FAKE_TOKEN, server.base_url.clone(), "owner", "repo")
        .expect("contents store");

    let new_sha = store
        .put(&[sample_record()], Some("sha1"))
        .await
        .expect("put succeeds after one conflict retry");
    assert_eq!(new_sha.as_deref(), Some("sha2"));

    let guard = server.state.lock().expect("stub state");
    assert_eq!(guard.puts, 2, "first PUT 409, retry PUT succeeds");
    assert_eq!(guard.gets, 1, "one re-GET between attempts");
    let last_put: serde_json::Value =
        serde_json::from_str(guard.put_bodies.last().expect("put body")).expect("put json");
    assert_eq!(
        last_put["message"].as_str(),
        Some("openfox: registry update"),
        "exact machine-commit message"
    );
    assert_eq!(
        last_put["sha"].as_str(),
        Some("sha1"),
        "fresh sha precondition"
    );
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(last_put["content"].as_str().expect("content"))
        .expect("base64");
    let records: Vec<DeploymentRecord> =
        serde_json::from_slice(&decoded).expect("registry records");
    assert_eq!(records, vec![sample_record()]);
}

#[tokio::test]
async fn load_missing_registry_file_is_empty() {
    let server = StubServer::start(StubState {
        missing: true,
        ..StubState::default()
    });
    let store = ContentsStore::new(FAKE_TOKEN, server.base_url.clone(), "owner", "repo")
        .expect("contents store");
    let (records, sha) = store.load().await.expect("404 loads as empty");
    assert!(records.is_empty());
    assert_eq!(sha, None);
    assert_eq!(server.state.lock().expect("stub state").gets, 1);
}

#[tokio::test]
async fn load_decodes_existing_registry_and_sha() {
    let existing = serde_json::to_string_pretty(&[sample_record()]).expect("serialize");
    let server = StubServer::start(StubState {
        stored_json: existing,
        sha: "blobsha".to_owned(),
        ..StubState::default()
    });
    let store = ContentsStore::new(FAKE_TOKEN, server.base_url.clone(), "owner", "repo")
        .expect("contents store");
    let (records, sha) = store.load().await.expect("load");
    assert_eq!(records, vec![sample_record()]);
    assert_eq!(sha.as_deref(), Some("blobsha"));
}
