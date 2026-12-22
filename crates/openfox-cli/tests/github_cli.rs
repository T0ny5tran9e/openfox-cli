//! Binary-level tests for `openfox github ...` against a loopback stub
//! GitHub API (TcpListener, no real network, fake token).

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

const REVIEW_ID: &str = "review_2873449c0ed7dde9";
const HEAD_SHA: &str = "2222222222222222222222222222222222222222";
const FAKE_TOKEN: &str = "ghp_FAKESECRET-for-tests";
const DIFF_TEXT: &str = "diff --git a/src/example.rs b/src/example.rs\n--- a/src/example.rs\n+++ b/src/example.rs\n@@ -1 +1 @@\n-old\n+new\n";

#[derive(Debug, Default)]
struct StubState {
    comments_json: String,
    posted_bodies: Vec<String>,
    patched_bodies: Vec<String>,
}

struct StubServer {
    base_url: String,
    state: Arc<Mutex<StubState>>,
    shutdown: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl StubServer {
    fn start(comments_json: String) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback stub");
        listener.set_nonblocking(true).expect("nonblocking");
        let port = listener.local_addr().expect("stub addr").port();
        let state = Arc::new(Mutex::new(StubState {
            comments_json,
            ..StubState::default()
        }));
        let thread_state = Arc::clone(&state);
        let shutdown = Arc::new(AtomicBool::new(false));
        let thread_shutdown = Arc::clone(&shutdown);
        let handle = std::thread::spawn(move || {
            while !thread_shutdown.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        if let Some(request) = read_request(&mut stream) {
                            let (status, content_type, body) = handle(&thread_state, &request);
                            let _ = write_response(&mut stream, status, content_type, &body);
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    Err(_) => std::thread::sleep(Duration::from_millis(2)),
                }
            }
        });
        Self {
            base_url: format!("http://127.0.0.1:{port}"),
            state,
            shutdown,
            handle: Some(handle),
        }
    }
}

impl Drop for StubServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

struct Recorded {
    method: String,
    path: String,
    accept: String,
    body: String,
}

fn read_request(stream: &mut TcpStream) -> Option<Recorded> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut buffer: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..n]);
        if let Some(pos) = find_subsequence(&buffer, b"\r\n\r\n") {
            break pos;
        }
    };
    let head = String::from_utf8_lossy(&buffer[..header_end]).into_owned();
    let lowered = head.to_ascii_lowercase();
    let content_length: usize = lowered
        .lines()
        .find_map(|line| {
            line.strip_prefix("content-length:")
                .and_then(|v| v.trim().parse().ok())
        })
        .unwrap_or(0);
    while buffer.len() < header_end + 4 + content_length {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            break;
        }
        buffer.extend_from_slice(&chunk[..n]);
    }
    let mut parts = head.split_whitespace();
    let method = parts.next()?.to_owned();
    let path = parts.next()?.to_owned();
    let accept = lowered
        .lines()
        .find_map(|line| line.strip_prefix("accept:").map(|v| v.trim().to_owned()))
        .unwrap_or_default();
    let body = String::from_utf8_lossy(&buffer[header_end + 4..]).into_owned();
    Some(Recorded {
        method,
        path,
        accept,
        body,
    })
}

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn handle(state: &Arc<Mutex<StubState>>, request: &Recorded) -> (u16, &'static str, String) {
    let path = request.path.split('?').next().unwrap_or(&request.path);
    match (request.method.as_str(), path) {
        ("GET", "/repos/example/project") => (
            200,
            "application/json",
            r#"{"id":123,"owner":{"login":"example"},"name":"project","full_name":"example/project","html_url":"https://github.com/example/project"}"#.to_owned(),
        ),
        ("GET", "/repos/example/project/pulls/42") => {
            if request.accept.contains("vnd.github.diff") {
                (200, "text/plain", DIFF_TEXT.to_owned())
            } else {
                (
                    200,
                    "application/json",
                    format!(
                        r#"{{"number":42,"html_url":"https://github.com/example/project/pull/42","state":"open","base":{{"ref":"main","sha":"{}"}},"head":{{"ref":"feat","sha":"{}"}},"author_association":"COLLABORATOR"}}"#,
                        "1".repeat(40),
                        HEAD_SHA
                    ),
                )
            }
        }
        ("GET", "/repos/example/project/issues/42/comments") => {
            let guard = state.lock().expect("state mutex");
            (200, "application/json", guard.comments_json.clone())
        }
        ("POST", "/repos/example/project/issues/42/comments") => {
            state
                .lock()
                .expect("state mutex")
                .posted_bodies
                .push(request.body.clone());
            (
                201,
                "application/json",
                r#"{"id":9001,"html_url":"https://github.com/example/project/pull/42#issuecomment-9001","body":"ok"}"#.to_owned(),
            )
        }
        ("PATCH", "/repos/example/project/issues/comments/9001") => {
            state
                .lock()
                .expect("state mutex")
                .patched_bodies
                .push(request.body.clone());
            (
                200,
                "application/json",
                r#"{"id":9001,"html_url":"https://github.com/example/project/pull/42#issuecomment-9001","body":"ok"}"#.to_owned(),
            )
        }
        _ => (
            404,
            "application/json",
            r#"{"message":"not found"}"#.to_owned(),
        ),
    }
}

fn write_response(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &str,
) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status} X\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn temp_dir(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "openfox-github-test-{}-{name}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default()
    ));
    fs::create_dir_all(&path).expect("create temp dir");
    path
}

fn fixture_review() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/reviews/valid-review.json")
}

fn feedback_comment_json(head_sha: &str) -> String {
    let feedback = serde_json::json!({
        "schema_version": "1",
        "review_id": REVIEW_ID,
        "repository_id": 123,
        "pull_request_number": 42,
        "head_sha": head_sha,
        "feedback": [{
            "id": "fb1",
            "kind": "general_comment",
            "target": {
                "file_path": "src/example.rs",
                "finding_id": null,
                "start_line": 1,
                "end_line": 1
            },
            "body": "please double-check this",
            "created_at": "2026-01-01T00:00:00Z"
        }]
    });
    let body = format!(
        "<!-- openfox:feedback -->\n```json\n{}\n```",
        serde_json::to_string_pretty(&feedback).expect("serialize feedback")
    );
    serde_json::json!([{
        "id": 77,
        "body": body,
        "html_url": "https://github.com/example/project/pull/42#issuecomment-77",
        "author_association": "COLLABORATOR",
        "user": {"type": "User"}
    }])
    .to_string()
}

fn run_github(args: &[String], cwd: &Path, token: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_openfox"));
    command
        .args(args)
        .current_dir(cwd)
        .env("HOME", cwd)
        .env_remove("OPENFOX_USER_CONFIG");
    match token {
        Some(token) => {
            command.env("GITHUB_TOKEN", token);
        }
        None => {
            command.env_remove("GITHUB_TOKEN");
        }
    }
    command.output().expect("openfox binary runs")
}

fn s(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| (*a).to_owned()).collect()
}

fn code(output: &Output) -> i32 {
    output.status.code().expect("process exits with a code")
}
fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}
fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}
fn assert_no_panic(output: &Output) {
    assert!(!stderr(output).contains("panicked"), "{}", stderr(output));
}

#[test]
fn github_repo_resolves_numeric_id() {
    let dir = temp_dir("repo");
    let stub = StubServer::start("[]".to_owned());
    let args = s(&[
        "github",
        "repo",
        "--repo",
        "example/project",
        "--github-base-url",
        &stub.base_url,
        "--json",
    ]);
    let output = run_github(&args, &dir, Some(FAKE_TOKEN));
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let value: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("one JSON object");
    assert_eq!(value["repository_id"], 123);
    assert_eq!(value["full_name"], "example/project");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn github_pr_fetch_and_diff_to_file() {
    let dir = temp_dir("pr");
    let stub = StubServer::start("[]".to_owned());
    let diff_path = dir.join("pr.diff");
    let args = s(&[
        "github",
        "pr",
        "--repo",
        "example/project",
        "--pr",
        "42",
        "--diff-output",
        diff_path.to_str().expect("utf8"),
        "--github-base-url",
        &stub.base_url,
        "--json",
    ]);
    let output = run_github(&args, &dir, Some(FAKE_TOKEN));
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let value: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("one JSON object");
    assert_eq!(value["pr_number"], 42);
    assert_eq!(value["state"], "open");
    assert_eq!(value["head_sha"], HEAD_SHA);
    let written = fs::read_to_string(&diff_path).expect("diff file written");
    assert_eq!(written, DIFF_TEXT);
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn github_comment_posts_artifact_comment() {
    let dir = temp_dir("comment");
    let stub = StubServer::start("[]".to_owned());
    let fixture = fixture_review();
    let args = s(&[
        "github",
        "comment",
        "--repo",
        "example/project",
        "--pr",
        "42",
        "--artifact-url",
        "https://pr-42-abc.surge.sh",
        "--review",
        fixture.to_str().expect("utf8"),
        "--generation",
        "3",
        "--github-base-url",
        &stub.base_url,
        "--json",
    ]);
    let output = run_github(&args, &dir, Some(FAKE_TOKEN));
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let value: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("one JSON object");
    assert_eq!(value["comment_created"], true);
    assert_eq!(value["generation"], 3);
    assert_eq!(value["review_id"], REVIEW_ID);
    let posted = stub
        .state
        .lock()
        .expect("state mutex")
        .posted_bodies
        .clone();
    assert_eq!(posted.len(), 1, "one comment posted");
    assert!(
        posted[0].contains("<!-- openfox:review -->"),
        "{}",
        posted[0]
    );
    assert!(
        posted[0].contains("https://pr-42-abc.surge.sh"),
        "{}",
        posted[0]
    );
    assert!(posted[0].contains(REVIEW_ID), "{}", posted[0]);
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn github_feedback_fetch_matches_review_and_writes_file() {
    let dir = temp_dir("fb");
    let stub = StubServer::start(feedback_comment_json(HEAD_SHA));
    let fixture = fixture_review();
    let out_path = dir.join("feedback.json");
    let args = s(&[
        "github",
        "feedback",
        "--repo",
        "example/project",
        "--pr",
        "42",
        "--review",
        fixture.to_str().expect("utf8"),
        "--output",
        out_path.to_str().expect("utf8"),
        "--github-base-url",
        &stub.base_url,
        "--json",
    ]);
    let output = run_github(&args, &dir, Some(FAKE_TOKEN));
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let value: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("one JSON object");
    assert_eq!(value["feedback_entries"], 1);
    let written: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&out_path).expect("feedback file"))
            .expect("feedback file is JSON");
    assert_eq!(written["review_id"], REVIEW_ID);
    assert_eq!(written["head_sha"], HEAD_SHA);
    assert_eq!(written["feedback"][0]["body"], "please double-check this");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn github_feedback_stale_exits_8() {
    let dir = temp_dir("fb-stale");
    let stub = StubServer::start(feedback_comment_json(&"1".repeat(40)));
    let fixture = fixture_review();
    let args = s(&[
        "github",
        "feedback",
        "--repo",
        "example/project",
        "--pr",
        "42",
        "--review",
        fixture.to_str().expect("utf8"),
        "--github-base-url",
        &stub.base_url,
    ]);
    let output = run_github(&args, &dir, Some(FAKE_TOKEN));
    assert_eq!(code(&output), 8, "stderr: {}", stderr(&output));
    assert!(
        stderr(&output).contains("stale feedback"),
        "{}",
        stderr(&output)
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn github_missing_token_exits_7() {
    let dir = temp_dir("notoken");
    let stub = StubServer::start("[]".to_owned());
    let args = s(&[
        "github",
        "repo",
        "--repo",
        "example/project",
        "--github-base-url",
        &stub.base_url,
        "--json",
    ]);
    let output = run_github(&args, &dir, None);
    assert_eq!(code(&output), 7, "stderr: {}", stderr(&output));
    let value: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("one JSON object");
    assert_eq!(value["error"], "github");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
}
