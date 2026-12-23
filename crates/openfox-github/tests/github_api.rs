//! Hermetic GitHub API tests against a loopback stub HTTP server.
//! No real network or credentials: the stub is a `TcpListener` on
//! 127.0.0.1 speaking just enough HTTP/1.1 for reqwest, and the token is
//! an obviously fake string.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use openfox_github::{
    FEEDBACK_MARKER, GithubClient, GithubError, PullRequestCommentRequest, REVIEW_MARKER,
    feedback_matches, format_artifact_comment, is_collaborator, parse_feedback_comment, pr_is_open,
};

const FAKE_TOKEN: &str = "ghp_FAKESECRET1234567890do-not-use";
const BASE_SHA: &str = "1111111111111111111111111111111111111111";
const HEAD_SHA: &str = "2222222222222222222222222222222222222222";

// ---------- loopback stub server ----------

#[derive(Debug, Clone)]
struct Recorded {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl Recorded {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }
    fn sent_fake_auth(&self) -> bool {
        self.header("authorization")
            .is_some_and(|v| v == format!("Bearer {FAKE_TOKEN}"))
    }
}

struct StubResponse {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl StubResponse {
    fn json(status: u16, body: impl Into<String>) -> Self {
        Self {
            status,
            headers: vec![("content-type".into(), "application/json".into())],
            body: body.into(),
        }
    }
}

type Handler = Arc<dyn Fn(&Recorded) -> StubResponse + Send + Sync>;

struct StubServer {
    base_url: String,
    requests: Arc<Mutex<Vec<Recorded>>>,
    shutdown: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl StubServer {
    fn start(handler: Handler) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback stub");
        listener
            .set_nonblocking(true)
            .expect("nonblocking listener");
        let port = listener.local_addr().expect("stub addr").port();
        let requests: Arc<Mutex<Vec<Recorded>>> = Arc::new(Mutex::new(Vec::new()));
        let shutdown = Arc::new(AtomicBool::new(false));
        let thread_requests = Arc::clone(&requests);
        let thread_shutdown = Arc::clone(&shutdown);
        let handle = std::thread::spawn(move || {
            while !thread_shutdown.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        if let Some(recorded) = read_request(&mut stream) {
                            let response = handler(&recorded);
                            thread_requests.lock().expect("record mutex").push(recorded);
                            let _ = write_response(&mut stream, &response);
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
            requests,
            shutdown,
            handle: Some(handle),
        }
    }

    fn recorded(&self) -> Vec<Recorded> {
        self.requests.lock().expect("record mutex").clone()
    }

    fn client(&self) -> GithubClient {
        GithubClient::new(FAKE_TOKEN, self.base_url.clone()).expect("stub client")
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

fn read_request(stream: &mut TcpStream) -> Option<Recorded> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = find_subsequence(&buf, b"\r\n\r\n") {
            break pos;
        }
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => return None,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    };
    let header_text = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let content_length: usize = header_text
        .lines()
        .filter_map(|l| l.split_once(':'))
        .find(|(k, _)| k.trim().eq_ignore_ascii_case("content-length"))
        .and_then(|(_, v)| v.trim().parse().ok())
        .unwrap_or(0);
    let body_start = header_end + 4;
    while buf.len() < body_start + content_length {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
        }
    }
    let mut lines = header_text.lines();
    let first = lines.next()?;
    let mut parts = first.split_whitespace();
    let method = parts.next()?.to_owned();
    let path = parts.next()?.to_owned();
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_owned()))
        .collect();
    let body_end = (body_start + content_length).min(buf.len());
    let body = String::from_utf8_lossy(&buf[body_start..body_end]).into_owned();
    Some(Recorded {
        method,
        path,
        headers,
        body,
    })
}

fn write_response(stream: &mut TcpStream, response: &StubResponse) -> std::io::Result<()> {
    let reason = match response.status {
        200 => "OK",
        201 => "Created",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        429 => "Too Many Requests",
        _ => "Status",
    };
    let mut head = format!(
        "HTTP/1.1 {} {}\r\ncontent-length: {}\r\nconnection: close\r\n",
        response.status,
        reason,
        response.body.len()
    );
    for (k, v) in &response.headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    stream.write_all(response.body.as_bytes())
}

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

// ---------- fixtures ----------

const REPO_JSON: &str = r#"{
  "id": 987654321,
  "name": "demo",
  "full_name": "octo/demo",
  "html_url": "https://github.example/octo/demo",
  "owner": {"login": "octo", "id": 42, "type": "User"}
}"#;

const PR_JSON: &str = r#"{
  "number": 42,
  "html_url": "https://github.example/octo/demo/pull/42",
  "state": "open",
  "author_association": "COLLABORATOR",
  "base": {"ref": "main", "sha": "1111111111111111111111111111111111111111"},
  "head": {"ref": "feature/deep", "sha": "2222222222222222222222222222222222222222"}
}"#;

fn bot_review_comments_json() -> String {
    format!(
        r#"[{{"id": 55, "body": "{REVIEW_MARKER}\nold", "html_url": "https://github.example/c/55", "author_association": "CONTRIBUTOR", "user": {{"login": "github-actions[bot]", "type": "Bot"}}}}]"#
    )
}

fn feedback_comment_json(review_id: &str, head_sha: &str) -> String {
    let payload = valid_feedback_body(review_id, head_sha);
    format!("{FEEDBACK_MARKER}\n```json\n{payload}\n```")
}

fn valid_feedback_body(review_id: &str, head_sha: &str) -> String {
    format!(
        r#"{{"schema_version": "1", "review_id": "{review_id}", "repository_id": 987654321, "pull_request_number": 42, "head_sha": "{head_sha}", "feedback": [{{"id": "feedback_001", "kind": "text_annotation", "target": {{"file_path": "src/model.rs", "finding_id": "finding_001", "start_line": 20, "end_line": 24}}, "body": "Please explain this edge case.", "created_at": "2026-01-01T00:00:00Z"}}]}}"#
    )
}

// ---------- QA happy: metadata + comment flows ----------

#[tokio::test]
async fn resolves_repository_and_pull_request_identity_from_api() {
    let stub = StubServer::start(Arc::new(|req| {
        if req.path == "/repos/octo/demo" {
            StubResponse::json(200, REPO_JSON)
        } else if req.path == "/repos/octo/demo/pulls/42" {
            StubResponse::json(200, PR_JSON)
        } else {
            StubResponse::json(404, r#"{"message":"Not Found"}"#)
        }
    }));
    let client = stub.client();

    let repo = client
        .resolve_repository("octo", "demo")
        .await
        .expect("repo");
    assert_eq!(repo.id, 987_654_321);
    assert_eq!(repo.owner, "octo");
    assert_eq!(repo.full_name, "octo/demo");

    let pr = client
        .get_pull_request("octo", "demo", 42)
        .await
        .expect("pr");
    assert_eq!(pr.number, 42);
    assert_eq!(pr.base_sha, BASE_SHA);
    assert_eq!(pr.head_sha.len(), 40);
    assert_eq!(pr.head_sha, HEAD_SHA);
    assert!(pr_is_open(&pr.state));
    assert!(is_collaborator(&pr.author_association));

    let recorded = stub.recorded();
    assert_eq!(recorded.len(), 2);
    assert!(recorded.iter().all(|r| r.sent_fake_auth()));
    assert!(recorded.iter().all(|r| r.method == "GET"));
}

#[tokio::test]
async fn diff_acquisition_uses_diff_accept_header() {
    let stub = StubServer::start(Arc::new(|req| {
        let is_diff = req
            .header("accept")
            .is_some_and(|v| v.contains("application/vnd.github.diff"));
        if is_diff {
            StubResponse {
                status: 200,
                headers: vec![("content-type".into(), "application/vnd.github.diff".into())],
                body: "diff --git a/src/a.rs b/src/a.rs\n+hello\n".into(),
            }
        } else {
            StubResponse::json(200, PR_JSON)
        }
    }));
    let diff = stub
        .client()
        .get_pull_request_diff("octo", "demo", 42)
        .await
        .expect("diff");
    assert!(diff.contains("+hello"));
    assert!(stub.recorded()[0].sent_fake_auth());
}

#[tokio::test]
async fn upsert_patches_existing_bot_review_comment() {
    let stub = StubServer::start(Arc::new(|req| {
        match (
            req.method.as_str(),
            req.path.split('?').next().unwrap_or_default(),
        ) {
            ("GET", "/repos/octo/demo/issues/42/comments") => {
                StubResponse::json(200, bot_review_comments_json())
            }
            ("PATCH", "/repos/octo/demo/issues/comments/55") => StubResponse::json(
                200,
                r#"{"id": 55, "html_url": "https://github.example/c/55", "body": "updated"}"#,
            ),
            _ => StubResponse::json(500, r#"{"message":"unexpected"}"#),
        }
    }));
    let body = format_artifact_comment("https://surge.example/x.surge.sh", 3, "review_3", HEAD_SHA);
    let outcome = stub
        .client()
        .upsert_review_comment("octo", "demo", 42, &body)
        .await
        .expect("upsert");
    assert!(!outcome.created);
    assert_eq!(outcome.id, 55);

    let recorded = stub.recorded();
    let patch = recorded
        .iter()
        .find(|r| r.method == "PATCH")
        .expect("PATCH sent");
    assert!(patch.sent_fake_auth());
    assert!(patch.body.contains(REVIEW_MARKER));
    assert!(patch.body.contains("https://surge.example/x.surge.sh"));
    assert!(patch.body.contains("Generation: 3"));
    assert!(patch.body.contains(HEAD_SHA));
}

#[tokio::test]
async fn upsert_posts_new_comment_when_no_marker_exists() {
    let stub = StubServer::start(Arc::new(|req| match req.method.as_str() {
        "GET" => StubResponse::json(200, "[]"),
        "POST" if req.path == "/repos/octo/demo/issues/42/comments" => StubResponse::json(
            201,
            r#"{"id": 99, "html_url": "https://github.example/c/99"}"#,
        ),
        _ => StubResponse::json(500, r#"{"message":"unexpected"}"#),
    }));
    let body = format_artifact_comment("https://surge.example/y.surge.sh", 1, "review_1", HEAD_SHA);
    let outcome = stub
        .client()
        .upsert_review_comment("octo", "demo", 42, &body)
        .await
        .expect("upsert");
    assert!(outcome.created);
    assert_eq!(outcome.id, 99);
    let recorded = stub.recorded();
    assert!(
        recorded
            .iter()
            .any(|r| r.method == "POST" && r.sent_fake_auth())
    );
    assert!(!recorded.iter().any(|r| r.method == "PATCH"));
}

#[tokio::test]
async fn upsert_ignores_user_planted_marker_and_posts_new() {
    let planted = format!(
        r#"[{{"id": 7, "body": "{REVIEW_MARKER} fake", "html_url": "https://github.example/c/7", "author_association": "NONE", "user": {{"login": "mallory", "type": "User"}}}}]"#
    );
    let stub = StubServer::start(Arc::new(move |req| match req.method.as_str() {
        "GET" => StubResponse::json(200, planted.clone()),
        "POST" => StubResponse::json(
            201,
            r#"{"id": 100, "html_url": "https://github.example/c/100"}"#,
        ),
        _ => StubResponse::json(500, r#"{"message":"unexpected"}"#),
    }));
    let body = format_artifact_comment("https://surge.example/z.surge.sh", 1, "review_1", HEAD_SHA);
    let outcome = stub
        .client()
        .upsert_review_comment("octo", "demo", 42, &body)
        .await
        .expect("upsert");
    assert!(outcome.created);
    assert_eq!(outcome.id, 100);
    assert!(!stub.recorded().iter().any(|r| r.method == "PATCH"));
}

#[tokio::test]
async fn upsert_paginates_comment_scan_to_find_marker() {
    let fillers: Vec<String> = (0..100)
        .map(|i| {
            format!(
                r#"{{"id": {}, "body": "filler {i}", "html_url": "https://github.example/c/{i}", "author_association": "NONE", "user": {{"login": "human", "type": "User"}}}}"#,
                1000 + i
            )
        })
        .collect();
    let page1 = format!("[{}]", fillers.join(","));
    let stub = StubServer::start(Arc::new(move |req| {
        if req.method == "GET" && req.path.ends_with("page=1") {
            StubResponse {
                status: 200,
                headers: vec![
                    ("content-type".into(), "application/json".into()),
                    (
                        "link".into(),
                        "<http://stub/repos/octo/demo/issues/42/comments?page=2>; rel=\"next\""
                            .into(),
                    ),
                ],
                body: page1.clone(),
            }
        } else if req.method == "GET" && req.path.ends_with("page=2") {
            StubResponse::json(200, bot_review_comments_json())
        } else if req.method == "PATCH" {
            StubResponse::json(
                200,
                r#"{"id": 55, "html_url": "https://github.example/c/55"}"#,
            )
        } else {
            StubResponse::json(500, r#"{"message":"unexpected"}"#)
        }
    }));
    let body = format_artifact_comment("https://surge.example/p.surge.sh", 2, "review_2", HEAD_SHA);
    let outcome = stub
        .client()
        .upsert_review_comment("octo", "demo", 42, &body)
        .await
        .expect("upsert");
    assert!(!outcome.created);
    assert_eq!(outcome.id, 55);
    let gets = stub.recorded().iter().filter(|r| r.method == "GET").count();
    assert_eq!(gets, 2);
}

#[tokio::test]
async fn list_paginates_beyond_ten_pages_to_completion() {
    let stub = StubServer::start(Arc::new(move |req| {
        let page: u32 = req
            .path
            .rsplit("page=")
            .next()
            .and_then(|p| p.parse().ok())
            .unwrap_or(1);
        if req.method != "GET" || page > 11 {
            return StubResponse::json(500, r#"{"message":"unexpected"}"#);
        }
        if page == 11 {
            return StubResponse::json(
                200,
                r#"[{"id": 11001, "body": "tail-marker", "html_url": "https://github.example/c/11001", "author_association": "NONE", "user": {"login": "human", "type": "User"}}]"#,
            );
        }
        let fillers: Vec<String> = (0..100)
            .map(|i| {
                format!(
                    r#"{{"id": {}, "body": "filler {i}", "html_url": "https://github.example/c/{i}", "author_association": "NONE", "user": {{"login": "human", "type": "User"}}}}"#,
                    page * 100 + i
                )
            })
            .collect();
        StubResponse {
            status: 200,
            headers: vec![
                ("content-type".into(), "application/json".into()),
                (
                    "link".into(),
                    format!(
                        "<http://stub/repos/octo/demo/issues/42/comments?page={}>; rel=\"next\"",
                        page + 1
                    ),
                ),
            ],
            body: format!("[{}]", fillers.join(",")),
        }
    }));
    let comments = stub
        .client()
        .list_issue_comments("octo", "demo", 42)
        .await
        .expect("list follows pagination to completion");
    assert_eq!(comments.len(), 1001);
    assert_eq!(comments.last().expect("last comment").body, "tail-marker");
}

#[tokio::test]
async fn list_incomplete_scan_errors_instead_of_partial_ok() {
    let fillers: Vec<String> = (0..100)
        .map(|i| {
            format!(
                r#"{{"id": {}, "body": "filler {i}", "html_url": "https://github.example/c/{i}", "author_association": "NONE", "user": {{"login": "human", "type": "User"}}}}"#,
                2000 + i
            )
        })
        .collect();
    let page1 = format!("[{}]", fillers.join(","));
    let stub = StubServer::start(Arc::new(move |req| {
        if req.method == "GET" && req.path.ends_with("page=1") {
            StubResponse {
                status: 200,
                headers: vec![
                    ("content-type".into(), "application/json".into()),
                    (
                        "link".into(),
                        "<http://stub/repos/octo/demo/issues/42/comments?page=2>; rel=\"next\""
                            .into(),
                    ),
                ],
                body: page1.clone(),
            }
        } else {
            StubResponse::json(500, r#"{"message":"boom"}"#)
        }
    }));
    let result = stub.client().list_issue_comments("octo", "demo", 42).await;
    assert!(
        matches!(result, Err(GithubError::Server { .. })),
        "incomplete scan must error, got: {result:?}",
    );
}

// ---------- pull request inline comments ----------

fn inline_comment_request(
    start_line: Option<u64>,
    start_side: Option<&str>,
) -> PullRequestCommentRequest {
    PullRequestCommentRequest {
        body: "Please fix this".into(),
        commit_id: HEAD_SHA.into(),
        path: "src/lib.rs".into(),
        line: 24,
        side: "RIGHT".into(),
        start_line,
        start_side: start_side.map(str::to_owned),
    }
}

#[tokio::test]
async fn create_pull_request_comment_posts_multiline_inline_comment() {
    let stub = StubServer::start(Arc::new(|req| {
        if req.method == "POST" && req.path == "/repos/octo/demo/pulls/42/comments" {
            StubResponse::json(
                201,
                r#"{"id": 123, "html_url": "https://github.example/c/123"}"#,
            )
        } else {
            StubResponse::json(500, r#"{"message":"unexpected"}"#)
        }
    }));
    let request = inline_comment_request(Some(20), Some("RIGHT"));
    let outcome = stub
        .client()
        .create_pull_request_comment("octo", "demo", 42, &request)
        .await
        .expect("create pull request comment");
    assert!(outcome.created);
    assert_eq!(outcome.id, 123);
    assert_eq!(outcome.html_url, "https://github.example/c/123");

    let recorded = stub.recorded();
    assert_eq!(recorded.len(), 1);
    let post = &recorded[0];
    assert_eq!(post.method, "POST");
    assert_eq!(post.path, "/repos/octo/demo/pulls/42/comments");
    assert!(post.sent_fake_auth());
    assert!(
        post.body.contains(r#""body":"Please fix this""#),
        "{}",
        post.body
    );
    assert!(
        post.body.contains(&format!(r#""commit_id":"{HEAD_SHA}""#)),
        "{}",
        post.body
    );
    assert!(
        post.body.contains(r#""path":"src/lib.rs""#),
        "{}",
        post.body
    );
    assert!(post.body.contains(r#""line":24"#), "{}", post.body);
    assert!(post.body.contains(r#""side":"RIGHT""#), "{}", post.body);
    assert!(post.body.contains(r#""start_line":20"#), "{}", post.body);
    assert!(
        post.body.contains(r#""start_side":"RIGHT""#),
        "{}",
        post.body
    );
    assert!(!post.body.contains("position"), "{}", post.body);
}

#[tokio::test]
async fn create_pull_request_comment_single_line_omits_start_fields() {
    let stub = StubServer::start(Arc::new(|req| {
        if req.method == "POST" && req.path == "/repos/octo/demo/pulls/42/comments" {
            StubResponse::json(
                201,
                r#"{"id": 124, "html_url": "https://github.example/c/124"}"#,
            )
        } else {
            StubResponse::json(500, r#"{"message":"unexpected"}"#)
        }
    }));
    let request = inline_comment_request(None, None);
    let outcome = stub
        .client()
        .create_pull_request_comment("octo", "demo", 42, &request)
        .await
        .expect("create pull request comment");
    assert!(outcome.created);
    assert_eq!(outcome.id, 124);

    let recorded = stub.recorded();
    assert_eq!(recorded.len(), 1);
    let post = &recorded[0];
    assert_eq!(post.method, "POST");
    assert_eq!(post.path, "/repos/octo/demo/pulls/42/comments");
    assert!(post.body.contains(r#""line":24"#), "{}", post.body);
    assert!(post.body.contains(r#""side":"RIGHT""#), "{}", post.body);
    assert!(!post.body.contains("start_line"), "{}", post.body);
    assert!(!post.body.contains("start_side"), "{}", post.body);
    assert!(!post.body.contains("position"), "{}", post.body);
}

#[tokio::test]
async fn create_issue_comment_posts_to_issues_path() {
    let stub = StubServer::start(Arc::new(|req| {
        if req.method == "POST" && req.path == "/repos/octo/demo/issues/42/comments" {
            StubResponse::json(
                201,
                r#"{"id": 77, "html_url": "https://github.example/c/77"}"#,
            )
        } else {
            StubResponse::json(500, r#"{"message":"unexpected"}"#)
        }
    }));
    let outcome = stub
        .client()
        .create_issue_comment("octo", "demo", 42, "general note")
        .await
        .expect("create issue comment");
    assert!(outcome.created);
    assert_eq!(outcome.id, 77);

    let recorded = stub.recorded();
    assert_eq!(recorded.len(), 1);
    let post = &recorded[0];
    assert_eq!(post.method, "POST");
    assert_eq!(post.path, "/repos/octo/demo/issues/42/comments");
    assert!(post.sent_fake_auth());
    assert_eq!(post.body, r#"{"body":"general note"}"#);
}

#[tokio::test]
async fn list_pull_request_comments_parses_array() {
    let stub = StubServer::start(Arc::new(|req| {
        if req.method == "GET" && req.path.starts_with("/repos/octo/demo/pulls/42/comments?") {
            StubResponse::json(
                200,
                r#"[
                    {"id": 301, "body": "inline one", "html_url": "https://github.example/c/301", "author_association": "COLLABORATOR", "user": {"login": "octo", "type": "User"}},
                    {"id": 302, "body": "inline two", "html_url": "https://github.example/c/302", "author_association": "NONE", "user": {"login": "github-actions[bot]", "type": "Bot"}}
                ]"#,
            )
        } else {
            StubResponse::json(500, r#"{"message":"unexpected"}"#)
        }
    }));
    let comments = stub
        .client()
        .list_pull_request_comments("octo", "demo", 42)
        .await
        .expect("list pull request comments");
    assert_eq!(comments.len(), 2);
    assert_eq!(comments[0].id, 301);
    assert_eq!(comments[0].body, "inline one");
    assert_eq!(comments[0].html_url, "https://github.example/c/301");
    assert_eq!(
        comments[0].author_association.as_deref(),
        Some("COLLABORATOR")
    );
    assert_eq!(comments[0].user_type.as_deref(), Some("User"));
    assert_eq!(comments[1].id, 302);
    assert_eq!(comments[1].body, "inline two");
    assert_eq!(comments[1].user_type.as_deref(), Some("Bot"));

    let recorded = stub.recorded();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].method, "GET");
    assert_eq!(
        recorded[0].path,
        "/repos/octo/demo/pulls/42/comments?per_page=100&page=1"
    );
    assert!(recorded[0].sent_fake_auth());
}

#[tokio::test]
async fn create_pull_request_comment_422_maps_to_unexpected_status() {
    let stub = StubServer::start(Arc::new(|req| {
        if req.method == "POST" && req.path == "/repos/octo/demo/pulls/42/comments" {
            StubResponse::json(422, r#"{"message":"Validation Failed"}"#)
        } else {
            StubResponse::json(500, r#"{"message":"unexpected"}"#)
        }
    }));
    let request = inline_comment_request(Some(20), Some("RIGHT"));
    let err = stub
        .client()
        .create_pull_request_comment("octo", "demo", 42, &request)
        .await
        .expect_err("422 must err");
    assert!(
        matches!(err, GithubError::UnexpectedStatus { status: 422, .. }),
        "{err:?}"
    );
    assert_eq!(stub.recorded().len(), 1);
}

#[tokio::test]
async fn create_pull_request_comment_half_pair_is_invalid_input_and_sends_nothing() {
    let stub = StubServer::start(Arc::new(|req| {
        if req.method == "POST" && req.path == "/repos/octo/demo/pulls/42/comments" {
            StubResponse::json(
                201,
                r#"{"id": 125, "html_url": "https://github.example/c/125"}"#,
            )
        } else {
            StubResponse::json(500, r#"{"message":"unexpected"}"#)
        }
    }));
    let client = stub.client();
    for request in [
        inline_comment_request(Some(20), None),
        inline_comment_request(None, Some("RIGHT")),
    ] {
        let err = client
            .create_pull_request_comment("octo", "demo", 42, &request)
            .await
            .expect_err("half-pair must err");
        assert!(matches!(err, GithubError::InvalidInput(_)), "{err:?}");
    }
    let mut bad_side = inline_comment_request(None, None);
    bad_side.side = "right".into();
    let bad_start_side = inline_comment_request(Some(20), Some("right"));
    for request in [bad_side, bad_start_side] {
        let err = client
            .create_pull_request_comment("octo", "demo", 42, &request)
            .await
            .expect_err("invalid side must err");
        assert!(matches!(err, GithubError::InvalidInput(_)), "{err:?}");
    }
    assert!(stub.recorded().is_empty());
}

// ---------- feedback parsing + guards ----------

#[test]
fn parses_feedback_comment_with_marker_preserving_identity() {
    let body = format!(
        "{FEEDBACK_MARKER}\n```json\n{}\n```",
        valid_feedback_body("review_abc", HEAD_SHA)
    );
    let feedback = parse_feedback_comment(&body).expect("parse").expect("some");
    assert_eq!(feedback.review_id, "review_abc");
    assert_eq!(feedback.head_sha, HEAD_SHA);
    assert_eq!(feedback.repository_id, 987_654_321);
    assert_eq!(feedback.pull_request_number, 42);
    assert!(feedback_matches(&feedback, "review_abc", HEAD_SHA));
}

#[test]
fn feedback_without_marker_is_none_not_error() {
    let parsed = parse_feedback_comment("just a normal comment").expect("ok none");
    assert!(parsed.is_none());
}

#[test]
fn feedback_with_marker_and_malformed_json_is_rejectable() {
    let body = format!("{FEEDBACK_MARKER}\n```json\n{{not json}}\n```");
    let err = parse_feedback_comment(&body).expect_err("malformed must err");
    assert!(matches!(err, GithubError::InvalidFeedback(_)));
    let missing_fence = format!("{FEEDBACK_MARKER}\nno payload here");
    let err = parse_feedback_comment(&missing_fence).expect_err("missing payload must err");
    assert!(matches!(err, GithubError::InvalidFeedback(_)));
}

#[test]
fn qa_failure_non_collaborator_is_rejectable() {
    // Classification before dispatch: a feedback comment whose author is
    // not a collaborator must not be dispatched (Todo 22 composes these
    // same guards; here they are proven to reject).
    let feedback = parse_feedback_comment(&format!(
        "{FEEDBACK_MARKER}\n```json\n{}\n```",
        valid_feedback_body("review_abc", HEAD_SHA)
    ))
    .expect("parse")
    .expect("some");
    for association in ["NONE", "FIRST_TIMER", "CONTRIBUTOR", "MANNEQUIN"] {
        let acceptable =
            is_collaborator(association) && feedback_matches(&feedback, "review_abc", HEAD_SHA);
        assert!(!acceptable, "{association} must be rejectable");
    }
}

#[test]
fn qa_failure_stale_feedback_is_rejectable() {
    let body = feedback_comment_json("review_old", "3333333333333333333333333333333333333333");
    let feedback = parse_feedback_comment(&body)
        .expect("parse still succeeds")
        .expect("some");
    // Stale head SHA: rejectable even though the payload parses.
    assert!(!feedback_matches(&feedback, "review_old", HEAD_SHA));
    // Older generation at the expected head SHA: also stale (spec §8.2).
    assert!(!feedback_matches(
        &feedback,
        "review_newer",
        "3333333333333333333333333333333333333333"
    ));
    // Sanity: the current generation at the expected SHA matches.
    assert!(feedback_matches(
        &feedback,
        "review_old",
        "3333333333333333333333333333333333333333"
    ));
}

#[test]
fn guards_association_and_pr_state() {
    for ok in ["OWNER", "MEMBER", "COLLABORATOR", "owner", "Collaborator"] {
        assert!(is_collaborator(ok), "{ok}");
    }
    for no in [
        "NONE",
        "FIRST_TIMER",
        "FIRST_TIME_CONTRIBUTOR",
        "CONTRIBUTOR",
        "",
        "BOT",
    ] {
        assert!(!is_collaborator(no), "{no}");
    }
    assert!(pr_is_open("open"));
    assert!(pr_is_open("Open"));
    assert!(!pr_is_open("closed"));
    assert!(!pr_is_open("draft"));
}

// ---------- error mapping + token hygiene ----------

#[tokio::test]
async fn error_statuses_map_to_typed_variants_exit_seven() {
    let stub = StubServer::start(Arc::new(|req| {
        let (status, headers) = if req.path.contains("bad401") {
            (401, vec![])
        } else if req.path.contains("bad403") {
            (403, vec![])
        } else if req.path.contains("bad404") {
            (404, vec![])
        } else if req.path.contains("bad429") {
            (429, vec![("retry-after".to_string(), "7".to_string())])
        } else {
            (500, vec![])
        };
        let mut all_headers = vec![("content-type".to_string(), "application/json".to_string())];
        all_headers.extend(headers);
        StubResponse {
            status,
            headers: all_headers,
            body: r#"{"message":"synthetic failure"}"#.into(),
        }
    }));
    let client = stub.client();

    let e401 = client
        .resolve_repository("bad401", "demo")
        .await
        .expect_err("401");
    assert!(matches!(e401, GithubError::Authentication(_)), "{e401:?}");
    let e403 = client
        .resolve_repository("bad403", "demo")
        .await
        .expect_err("403");
    assert!(matches!(e403, GithubError::Forbidden(_)), "{e403:?}");
    let e404 = client
        .resolve_repository("bad404", "demo")
        .await
        .expect_err("404");
    assert!(matches!(e404, GithubError::NotFound(_)), "{e404:?}");
    let e429 = client
        .resolve_repository("bad429", "demo")
        .await
        .expect_err("429");
    assert!(
        matches!(
            e429,
            GithubError::RateLimited {
                retry_after_secs: Some(7),
                ..
            }
        ),
        "{e429:?}"
    );
    let e500 = client
        .resolve_repository("boom", "demo")
        .await
        .expect_err("500");
    assert!(
        matches!(e500, GithubError::Server { status: 500, .. }),
        "{e500:?}"
    );
    for err in [&e401, &e403, &e404, &e429, &e500] {
        assert_eq!(err.exit_code(), 7);
    }
}

#[tokio::test]
async fn rate_limited_403_derives_retry_after_from_x_ratelimit_reset() {
    let reset = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system time after epoch")
        .as_secs()
        + 120;
    let reset_header = reset.to_string();
    let stub = StubServer::start(Arc::new(move |_req| StubResponse {
        status: 403,
        headers: vec![
            ("content-type".into(), "application/json".into()),
            ("x-ratelimit-remaining".into(), "0".into()),
            ("x-ratelimit-reset".into(), reset_header.clone()),
        ],
        body: r#"{"message":"API rate limit exceeded"}"#.into(),
    }));
    let err = stub
        .client()
        .resolve_repository("octo", "demo")
        .await
        .expect_err("403 must be rate limited");
    match err {
        GithubError::RateLimited {
            retry_after_secs: Some(secs),
            ..
        } => assert!(
            (118..=121).contains(&secs),
            "retry_after_secs={secs} must be ~120"
        ),
        other => panic!("expected RateLimited with retry_after_secs, got {other:?}"),
    }
}

#[tokio::test]
async fn token_absent_from_errors_and_debug() {
    let stub = StubServer::start(Arc::new(|_req| {
        StubResponse::json(401, r#"{"message":"Bad credentials"}"#)
    }));
    let client = stub.client();
    let client_debug = format!("{client:?}");
    assert!(!client_debug.contains(FAKE_TOKEN));
    assert!(!client_debug.contains("ghp_FAKESECRET"));

    let err = client
        .resolve_repository("octo", "demo")
        .await
        .expect_err("401");
    let shown = format!("{err}|{err:?}");
    assert!(!shown.contains(FAKE_TOKEN));
    assert!(!shown.contains("ghp_FAKESECRET"));

    // The token WAS sent (as the Authorization header), never printed.
    assert!(stub.recorded()[0].sent_fake_auth());
}

#[test]
fn empty_token_is_missing_token_error() {
    let err = GithubClient::new("", "https://api.github.com").expect_err("empty token");
    assert!(matches!(err, GithubError::MissingToken));
    assert_eq!(err.exit_code(), 7);
}
