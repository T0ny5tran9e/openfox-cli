// allow: SIZE_OK — single shared hermetic harness (seeded registry + feedback fixtures) for all feedback CLI cases
//! Binary-level tests for real `feedback validate` / `inspect` and
//! the `review --feedback` seam (Todo 22). Hermetic: temp dirs,
//! scrubbed env, seeded registry files (FileStore seam shape).

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const REVIEW_1: &str = "review_2873449c0ed7dde9";
const HEAD_SHA: &str = "2222222222222222222222222222222222222222";

fn temp_dir(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "openfox-feedback-test-{}-{name}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default()
    ));
    fs::create_dir_all(&path).expect("create temp dir");
    path
}

fn feedback_json(review_id: &str, head_sha: &str) -> String {
    format!(
        "{{\"schema_version\":\"1\",\"review_id\":\"{review_id}\",\"repository_id\":123,\
         \"pull_request_number\":42,\"head_sha\":\"{head_sha}\",\"feedback\":[\
         {{\"id\":\"fb1\",\"kind\":\"general_comment\",\"target\":{{\"file_path\":\"src/model.rs\",\
         \"finding_id\":null,\"start_line\":1,\"end_line\":1}},\"body\":\"looks fine\",\
         \"created_at\":\"2026-01-01T00:00:00Z\"}}]}}\n"
    )
}

fn run(args: &[String], cwd: &Path, home: &Path) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_openfox"));
    cmd.args(args)
        .current_dir(cwd)
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("OPENFOX_USER_CONFIG")
        .env_remove("GITHUB_TOKEN")
        .env_remove("SURGE_TOKEN");
    for var in [
        "OPENFOX_LLM_PROVIDER",
        "OPENFOX_LLM_MODEL",
        "OPENFOX_LLM_BASE_URL",
        "OPENFOX_LLM_API_KEY_ENV",
        "OPENFOX_LLM_TIMEOUT_SECONDS",
        "OPENFOX_LLM_MAX_OUTPUT_BYTES",
        "OPENFOX_LLM_FALLBACK_ENABLED",
        "OPENFOX_LLM_FALLBACK_PROVIDERS",
    ] {
        cmd.env_remove(var);
    }
    cmd.output().expect("openfox binary runs")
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

fn write_feedback(dir: &Path, review_id: &str, head_sha: &str) -> PathBuf {
    let path = dir.join("feedback.json");
    fs::write(&path, feedback_json(review_id, head_sha)).expect("write feedback");
    path
}

#[test]
fn validate_expected_flags_happy_and_stale_head() {
    let dir = temp_dir("exp");
    let home = temp_dir("exp-home");
    let fb = write_feedback(&dir, REVIEW_1, HEAD_SHA);
    let mut happy = s(&[
        "feedback",
        "validate",
        "--input",
        fb.to_str().unwrap(),
        "--expected-review-id",
        REVIEW_1,
        "--expected-head-sha",
        HEAD_SHA,
        "--repository-id",
        "123",
        "--pull-request-number",
        "42",
    ]);
    let output = run(&happy, &dir, &home);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let at = happy
        .iter()
        .position(|a| a == "--expected-head-sha")
        .unwrap();
    happy[at + 1] = "1111111111111111111111111111111111111111".to_owned();
    let output = run(&happy, &dir, &home);
    assert_eq!(code(&output), 8, "stderr: {}", stderr(&output));
    assert!(
        stderr(&output).contains("stale feedback"),
        "{}",
        stderr(&output)
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn validate_garbage_and_unknown_kind_exit4() {
    let dir = temp_dir("garbage");
    let home = temp_dir("garbage-home");
    for body in [
        "not json\n",
        &feedback_json(REVIEW_1, HEAD_SHA).replace("general_comment", "bogus_kind"),
    ] {
        let path = dir.join("bad.json");
        fs::write(&path, body).expect("write bad feedback");
        let output = run(
            &s(&["feedback", "validate", "--input", path.to_str().unwrap()]),
            &dir,
            &home,
        );
        assert_eq!(code(&output), 4, "stderr: {}", stderr(&output));
        assert_no_panic(&output);
    }
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn validate_partial_expected_flags_exit2() {
    let dir = temp_dir("partial");
    let home = temp_dir("partial-home");
    let fb = write_feedback(&dir, REVIEW_1, HEAD_SHA);
    let output = run(
        &s(&[
            "feedback",
            "validate",
            "--input",
            fb.to_str().unwrap(),
            "--expected-review-id",
            REVIEW_1,
        ]),
        &dir,
        &home,
    );
    assert_eq!(code(&output), 2, "stderr: {}", stderr(&output));
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn inspect_reports_per_file_counts() {
    let dir = temp_dir("inspect");
    let home = temp_dir("inspect-home");
    let fb = write_feedback(&dir, REVIEW_1, HEAD_SHA);
    let output = run(
        &s(&["feedback", "inspect", "--input", fb.to_str().unwrap()]),
        &dir,
        &home,
    );
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    assert!(
        stdout(&output).contains("src/model.rs: 1"),
        "{}",
        stdout(&output)
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn review_feedback_garbage_exits4_before_config() {
    let dir = temp_dir("rev-garbage");
    let home = temp_dir("rev-garbage-home");
    let bad = dir.join("bad.json");
    fs::write(&bad, "not json\n").expect("write bad feedback");
    let output = run(
        &s(&[
            "review",
            "--feedback",
            bad.to_str().unwrap(),
            "--repo",
            dir.to_str().unwrap(),
        ]),
        &dir,
        &home,
    );
    assert_eq!(code(&output), 4, "stderr: {}", stderr(&output));
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn review_feedback_valid_empty_diff_never_calls_provider() {
    if !Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        return;
    }
    let repo = temp_dir("rev-repo");
    let run_git = |args: &[&str]| {
        let output = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .output()
            .expect("run git");
        assert!(output.status.success(), "git {args:?}");
    };
    run_git(&["init", "-q", "-b", "main"]);
    fs::write(repo.join("a.txt"), "hello\n").expect("write fixture");
    run_git(&["add", "-A"]);
    run_git(&[
        "-c",
        "user.name=OpenFox Test",
        "-c",
        "user.email=openfox-test@example.invalid",
        "commit",
        "-q",
        "-m",
        "base",
    ]);
    let fake_dir = temp_dir("rev-fake");
    let marker = fake_dir.join("invoked");
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo \"1.99.0-fake\"; exit 0; fi\n\
         if [ \"$1\" = \"run\" ] && [ \"$2\" = \"--help\" ]; then echo \"--format format: default or json\"; exit 0; fi\n\
         cat >/dev/null\ntouch \"{}\"\nexit 0\n",
        marker.display()
    );
    let exe = fake_dir.join("opencode");
    fs::write(&exe, script).expect("write fake opencode");
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).expect("chmod fake");
    let home = temp_dir("rev-home");
    let fb = write_feedback(&repo, REVIEW_1, HEAD_SHA);
    let path_env = format!(
        "{}:{}",
        fake_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let output = Command::new(env!("CARGO_BIN_EXE_openfox"))
        .args([
            "review",
            "--repo",
            repo.to_str().unwrap(),
            "--base",
            "HEAD",
            "--head",
            "HEAD",
            "--generation",
            "2",
            "--feedback",
            fb.to_str().unwrap(),
            "--json",
        ])
        .current_dir(&repo)
        .env("HOME", &home)
        .env("PATH", &path_env)
        .env("OPENFOX_LLM_PROVIDER", "opencode")
        .env("OPENFOX_LLM_MODEL", "provider/model")
        .output()
        .expect("binary runs");
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let value: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("stdout is one JSON object");
    assert_eq!(value["summary"]["title"], "No changes");
    assert!(
        !marker.exists(),
        "empty diff must short-circuit before provider"
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&repo);
    let _ = fs::remove_dir_all(&fake_dir);
    let _ = fs::remove_dir_all(&home);
}

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

const SUBMIT_TOKEN: &str = "ghp_FAKESECRET-submit-tests";
const SUBMIT_DIFF: &str = "diff --git a/src/example.rs b/src/example.rs\n\
--- a/src/example.rs\n+++ b/src/example.rs\n@@ -1,3 +1,4 @@\n one\n-old two\n\
+new two\n+new three\n four\n";

#[derive(Debug)]
struct SubmitStubState {
    head_sha: String,
    issue_comments: Vec<(u64, String)>,
    pull_comments: Vec<(u64, String)>,
    issue_posts: Vec<String>,
    pull_posts: Vec<String>,
    first_pull_post_rate_limited: bool,
    first_pull_post_server_after_record: bool,
    list_fail_from_page: Option<u32>,
    post_garbage_body: bool,
    post_garbage_records: bool,
    next_id: u64,
}

struct SubmitStub {
    base_url: String,
    state: Arc<Mutex<SubmitStubState>>,
    shutdown: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

struct SubmitRecorded {
    method: String,
    path: String,
    accept: String,
    body: String,
}

impl SubmitStub {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback stub");
        listener.set_nonblocking(true).expect("nonblocking");
        let port = listener.local_addr().expect("stub addr").port();
        let state = Arc::new(Mutex::new(SubmitStubState {
            head_sha: HEAD_SHA.to_owned(),
            issue_comments: Vec::new(),
            pull_comments: Vec::new(),
            issue_posts: Vec::new(),
            pull_posts: Vec::new(),
            first_pull_post_rate_limited: false,
            first_pull_post_server_after_record: false,
            list_fail_from_page: None,
            post_garbage_body: false,
            post_garbage_records: false,
            next_id: 9000,
        }));
        let thread_state = Arc::clone(&state);
        let shutdown = Arc::new(AtomicBool::new(false));
        let thread_shutdown = Arc::clone(&shutdown);
        let handle = std::thread::spawn(move || {
            while !thread_shutdown.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        if let Some(request) = submit_read_request(&mut stream) {
                            let (status, content_type, body, extra) =
                                submit_handle(&thread_state, &request);
                            let _ = submit_write_response(
                                &mut stream,
                                status,
                                content_type,
                                &body,
                                &extra,
                            );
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

    fn pull_posts(&self) -> Vec<serde_json::Value> {
        self.state
            .lock()
            .expect("state mutex")
            .pull_posts
            .iter()
            .map(|body| serde_json::from_str(body).expect("pull post body is JSON"))
            .collect()
    }

    fn issue_posts(&self) -> Vec<String> {
        self.state.lock().expect("state mutex").issue_posts.clone()
    }

    fn post_count(&self) -> usize {
        let guard = self.state.lock().expect("state mutex");
        guard.pull_posts.len() + guard.issue_posts.len()
    }
}

impl Drop for SubmitStub {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn submit_read_request(stream: &mut TcpStream) -> Option<SubmitRecorded> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let mut buffer: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 {
            return None;
        }
        buffer.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buffer.windows(4).position(|w| w == b"\r\n\r\n") {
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
    Some(SubmitRecorded {
        method,
        path,
        accept,
        body,
    })
}

fn submit_list_page(
    request: &SubmitRecorded,
    comments: &[(u64, String)],
    fail_from_page: Option<u32>,
) -> (u16, &'static str, String, String) {
    let page: u32 = request
        .path
        .split('?')
        .nth(1)
        .unwrap_or_default()
        .split('&')
        .find_map(|kv| kv.strip_prefix("page="))
        .and_then(|p| p.parse().ok())
        .unwrap_or(1)
        .max(1);
    if fail_from_page.is_some_and(|from| page >= from) {
        return (
            500,
            "application/json",
            r#"{"message":"boom"}"#.to_owned(),
            String::new(),
        );
    }
    let start = ((page - 1) * 100) as usize;
    let end = (start + 100).min(comments.len());
    let slice: &[(u64, String)] = if start >= comments.len() {
        &[]
    } else {
        &comments[start..end]
    };
    let extra = if end < comments.len() {
        format!(
            "Link: <http://stub/comments?page={}>; rel=\"next\"\r\n",
            page + 1
        )
    } else {
        String::new()
    };
    (200, "application/json", submit_comments_json(slice), extra)
}

fn submit_comments_json(comments: &[(u64, String)]) -> String {
    serde_json::json!(
        comments
            .iter()
            .map(|(id, body)| serde_json::json!({
                "id": id,
                "body": body,
                "html_url": format!("https://example.invalid/comments/{id}"),
            }))
            .collect::<Vec<_>>()
    )
    .to_string()
}

fn submit_inner_body(raw: &str) -> String {
    serde_json::from_str::<serde_json::Value>(raw)
        .ok()
        .and_then(|value| {
            value
                .get("body")
                .and_then(serde_json::Value::as_str)
                .map(ToOwned::to_owned)
        })
        .unwrap_or_else(|| raw.to_owned())
}

fn submit_created_json(id: u64, kind: &str) -> String {
    serde_json::json!({
        "id": id,
        "html_url": format!("https://example.invalid/{kind}-{id}"),
        "body": "ok",
    })
    .to_string()
}

fn submit_handle(
    state: &Arc<Mutex<SubmitStubState>>,
    request: &SubmitRecorded,
) -> (u16, &'static str, String, String) {
    let path = request.path.split('?').next().unwrap_or(&request.path);
    match (request.method.as_str(), path) {
        ("GET", "/repos/example/project") => (
            200,
            "application/json",
            r#"{"id":123,"owner":{"login":"example"},"name":"project","full_name":"example/project","html_url":"https://github.com/example/project"}"#
                .to_owned(),
            String::new(),
        ),
        ("GET", "/repos/example/project/pulls/42") => {
            if request.accept.contains("vnd.github.diff") {
                (200, "text/plain", SUBMIT_DIFF.to_owned(), String::new())
            } else {
                let head_sha = state.lock().expect("state mutex").head_sha.clone();
                (
                    200,
                    "application/json",
                    format!(
                        r#"{{"number":42,"html_url":"https://github.com/example/project/pull/42","state":"open","base":{{"ref":"main","sha":"{}"}},"head":{{"ref":"feat","sha":"{}"}},"author_association":"COLLABORATOR"}}"#,
                        "1".repeat(40),
                        head_sha
                    ),
                    String::new(),
                )
            }
        }
        ("GET", "/repos/example/project/issues/42/comments") => {
            let guard = state.lock().expect("state mutex");
            submit_list_page(request, &guard.issue_comments, guard.list_fail_from_page)
        }
        ("GET", "/repos/example/project/pulls/42/comments") => {
            let guard = state.lock().expect("state mutex");
            submit_list_page(request, &guard.pull_comments, guard.list_fail_from_page)
        }
        ("POST", "/repos/example/project/issues/42/comments") => {
            let mut guard = state.lock().expect("state mutex");
            guard.next_id += 1;
            let id = guard.next_id;
            guard.issue_posts.push(request.body.clone());
            if guard.post_garbage_body {
                if guard.post_garbage_records {
                    guard
                        .issue_comments
                        .push((id, submit_inner_body(&request.body)));
                }
                return (
                    201,
                    "application/json",
                    "not-json{{{".to_owned(),
                    String::new(),
                );
            }
            guard.issue_comments.push((id, submit_inner_body(&request.body)));
            (
                201,
                "application/json",
                submit_created_json(id, "issuecomment"),
                String::new(),
            )
        }
        ("POST", "/repos/example/project/pulls/42/comments") => {
            let mut guard = state.lock().expect("state mutex");
            let attempt = guard.pull_posts.len() + 1;
            guard.pull_posts.push(request.body.clone());
            if guard.first_pull_post_rate_limited && attempt == 1 {
                return (
                    403,
                    "application/json",
                    r#"{"message":"rate limited"}"#.to_owned(),
                    "Retry-After: 0\r\n".to_owned(),
                );
            }
            if guard.post_garbage_body {
                if guard.post_garbage_records {
                    guard.next_id += 1;
                    let gid = guard.next_id;
                    guard
                        .pull_comments
                        .push((gid, submit_inner_body(&request.body)));
                }
                return (
                    201,
                    "application/json",
                    "not-json{{{".to_owned(),
                    String::new(),
                );
            }
            guard.next_id += 1;
            let id = guard.next_id;
            guard.pull_comments.push((id, submit_inner_body(&request.body)));
            if guard.first_pull_post_server_after_record && attempt == 1 {
                return (
                    500,
                    "application/json",
                    r#"{"message":"boom"}"#.to_owned(),
                    String::new(),
                );
            }
            (
                201,
                "application/json",
                submit_created_json(id, "pullrequestreviewcomment"),
                String::new(),
            )
        }
        _ => (
            404,
            "application/json",
            r#"{"message":"not found"}"#.to_owned(),
            String::new(),
        ),
    }
}

fn submit_write_response(
    stream: &mut TcpStream,
    status: u16,
    content_type: &str,
    body: &str,
    extra_headers: &str,
) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status} X\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\n{extra_headers}connection: close\r\n\r\n{body}",
        body.len()
    )
}

fn run_submit(args: &[String], cwd: &Path, home: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_openfox"))
        .args(args)
        .current_dir(cwd)
        .env("HOME", home)
        .env("GITHUB_TOKEN", SUBMIT_TOKEN)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("OPENFOX_USER_CONFIG")
        .output()
        .expect("openfox binary runs")
}

#[allow(clippy::too_many_arguments)]
fn submit_entry_full(
    id: &str,
    kind: &str,
    start_line: u64,
    end_line: u64,
    body: &str,
    side: Option<&str>,
    selected_text: Option<&str>,
    anchor_path: Option<&str>,
) -> serde_json::Value {
    let mut value = serde_json::json!({
        "id": id,
        "kind": kind,
        "target": {
            "file_path": "src/example.rs",
            "finding_id": null,
            "start_line": start_line,
            "end_line": end_line,
        },
        "body": body,
        "created_at": "2026-01-01T00:00:00Z",
    });
    if let Some(side) = side {
        value["target"]["side"] = serde_json::json!(side);
    }
    if let Some(selected_text) = selected_text {
        value["selected_text"] = serde_json::json!(selected_text);
    }
    if let Some(anchor_path) = anchor_path {
        value["anchor_path"] = serde_json::json!(anchor_path);
    }
    value
}

fn submit_entry(
    id: &str,
    kind: &str,
    start_line: u64,
    end_line: u64,
    body: &str,
) -> serde_json::Value {
    let side = if matches!(
        kind,
        "general_comment" | "request_clarification" | "dismiss_finding"
    ) {
        None
    } else {
        Some("RIGHT")
    };
    submit_entry_full(id, kind, start_line, end_line, body, side, None, None)
}

fn write_submit_doc(dir: &Path, entries: serde_json::Value, repository_id: u64) -> PathBuf {
    write_submit_doc_inner(dir, entries, repository_id, None)
}

fn write_submit_doc_with_base_sha(
    dir: &Path,
    entries: serde_json::Value,
    repository_id: u64,
    base_sha: &str,
) -> PathBuf {
    write_submit_doc_inner(dir, entries, repository_id, Some(base_sha))
}

fn write_submit_doc_inner(
    dir: &Path,
    entries: serde_json::Value,
    repository_id: u64,
    base_sha: Option<&str>,
) -> PathBuf {
    let mut doc = serde_json::json!({
        "schema_version": "2",
        "review_id": REVIEW_1,
        "repository_id": repository_id,
        "pull_request_number": 42,
        "head_sha": HEAD_SHA,
        "feedback": entries,
    });
    if let Some(base_sha) = base_sha {
        doc["base_sha"] = serde_json::json!(base_sha);
    }
    let path = dir.join("feedback.json");
    fs::write(
        &path,
        serde_json::to_string_pretty(&doc).expect("serialize feedback doc"),
    )
    .expect("write feedback doc");
    path
}

fn submit_args(input: &Path, base_url: &str) -> Vec<String> {
    s(&[
        "feedback",
        "submit",
        input.to_str().expect("utf8 input path"),
        "--repo",
        "example/project",
        "--github-base-url",
        base_url,
        "--min-interval-secs",
        "0",
    ])
}

fn submit_marker(id: &str) -> String {
    format!("<!-- openfox-feedback:{id} -->")
}

fn find_post<'a>(posts: &'a [serde_json::Value], id: &str) -> &'a serde_json::Value {
    let marker = submit_marker(id);
    posts
        .iter()
        .find(|post| {
            post["body"]
                .as_str()
                .is_some_and(|body| body.contains(&marker))
        })
        .unwrap_or_else(|| panic!("post with marker {marker}"))
}

#[test]
fn submit_happy_mixed_inline_and_general() {
    let dir = temp_dir("submit-happy");
    let home = temp_dir("submit-happy-home");
    let stub = SubmitStub::start();
    let entries = serde_json::json!([
        submit_entry("inline1", "finding_comment", 2, 2, "check this line"),
        submit_entry_full(
            "multi1",
            "finding_comment",
            3,
            4,
            "spans two lines",
            Some("RIGHT"),
            None,
            None
        ),
        submit_entry_full(
            "text1",
            "text_annotation",
            2,
            2,
            "clarify this",
            Some("RIGHT"),
            Some("old two"),
            Some("src/example.rs")
        ),
        submit_entry("general1", "general_comment", 1, 1, "overall looks good"),
    ]);
    let input = write_submit_doc(&dir, entries, 123);
    let output = run_submit(&submit_args(&input, &stub.base_url), &dir, &home);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let out = stdout(&output);
    assert!(
        out.contains(
            "summary: submitted=4 already_submitted=0 failed=0 invalid_anchor=0 uncertain=0 total=4"
        ),
        "{out}"
    );
    assert!(!out.contains(SUBMIT_TOKEN), "token leaked: {out}");
    assert!(!stderr(&output).contains(SUBMIT_TOKEN), "token leaked");

    let pulls = stub.pull_posts();
    assert_eq!(pulls.len(), 3, "inline posts: {pulls:?}");
    let inline = find_post(&pulls, "inline1");
    assert_eq!(inline["commit_id"], HEAD_SHA);
    assert_eq!(inline["path"], "src/example.rs");
    assert_eq!(inline["line"], 2);
    assert_eq!(inline["side"], "RIGHT");
    assert!(
        inline.get("start_line").is_none_or(|v| v.is_null()),
        "single-line post must omit start_line: {inline}"
    );
    assert!(
        inline["body"]
            .as_str()
            .expect("body")
            .contains("check this line")
    );
    assert!(
        inline["body"]
            .as_str()
            .expect("body")
            .contains(&submit_marker("inline1"))
    );

    let multi = find_post(&pulls, "multi1");
    assert_eq!(multi["start_line"], 3);
    assert_eq!(multi["start_side"], "RIGHT");
    assert_eq!(multi["line"], 4);
    assert_eq!(multi["side"], "RIGHT");
    assert_eq!(multi["commit_id"], HEAD_SHA);

    let text = find_post(&pulls, "text1");
    let text_body = text["body"].as_str().expect("body");
    assert!(text_body.contains("\nSelected: old two"), "{text_body}");
    assert!(
        text_body.contains("\nAnchor: src/example.rs"),
        "{text_body}"
    );
    assert!(text_body.contains(&submit_marker("text1")), "{text_body}");

    let issues = stub.issue_posts();
    assert_eq!(issues.len(), 1, "general posts: {issues:?}");
    assert!(issues[0].contains("overall looks good"), "{}", issues[0]);
    assert!(
        issues[0].contains(&submit_marker("general1")),
        "{}",
        issues[0]
    );

    let ledger = dir.join("feedback.json.openfox-ledger.json");
    assert!(ledger.exists(), "default ledger written next to input");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn submit_stale_head_exits8_no_posts() {
    let dir = temp_dir("submit-stale");
    let home = temp_dir("submit-stale-home");
    let stub = SubmitStub::start();
    stub.state.lock().expect("state mutex").head_sha = "1".repeat(40);
    let entries = serde_json::json!([submit_entry("inline1", "finding_comment", 2, 2, "hi")]);
    let input = write_submit_doc(&dir, entries, 123);
    let output = run_submit(&submit_args(&input, &stub.base_url), &dir, &home);
    assert_eq!(code(&output), 8, "stderr: {}", stderr(&output));
    assert!(stderr(&output).contains("stale"), "{}", stderr(&output));
    assert_eq!(stub.post_count(), 0, "stale submit must not post");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn submit_wrong_repository_id_exits8_no_posts() {
    let dir = temp_dir("submit-wrong-repo");
    let home = temp_dir("submit-wrong-repo-home");
    let stub = SubmitStub::start();
    let entries = serde_json::json!([submit_entry("inline1", "finding_comment", 2, 2, "hi")]);
    let input = write_submit_doc(&dir, entries, 999);
    let output = run_submit(&submit_args(&input, &stub.base_url), &dir, &home);
    assert_eq!(code(&output), 8, "stderr: {}", stderr(&output));
    assert_eq!(stub.post_count(), 0, "stale submit must not post");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn submit_invalid_anchor_partial_exit1() {
    let dir = temp_dir("submit-invalid");
    let home = temp_dir("submit-invalid-home");
    let stub = SubmitStub::start();
    let entries = serde_json::json!([
        submit_entry("good1", "finding_comment", 2, 2, "fine"),
        submit_entry("bad1", "finding_comment", 99, 99, "nowhere"),
    ]);
    let input = write_submit_doc(&dir, entries, 123);
    let output = run_submit(&submit_args(&input, &stub.base_url), &dir, &home);
    assert_eq!(code(&output), 1, "stderr: {}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("bad1: invalid_anchor"), "{out}");
    assert!(out.contains("good1: submitted"), "{out}");
    assert!(
        out.contains(
            "summary: submitted=1 already_submitted=0 failed=0 invalid_anchor=1 uncertain=0 total=2"
        ),
        "{out}"
    );
    let pulls = stub.pull_posts();
    assert_eq!(pulls.len(), 1, "only the valid anchor posts: {pulls:?}");
    assert!(
        find_post(&pulls, "good1")["body"]
            .as_str()
            .expect("body")
            .contains("fine")
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn submit_duplicate_second_run_already_submitted() {
    let dir = temp_dir("submit-dup");
    let home = temp_dir("submit-dup-home");
    let stub = SubmitStub::start();
    let entries = serde_json::json!([
        submit_entry("inline1", "finding_comment", 2, 2, "check"),
        submit_entry("general1", "general_comment", 1, 1, "overall"),
    ]);
    let input = write_submit_doc(&dir, entries, 123);
    let args = submit_args(&input, &stub.base_url);
    let first = run_submit(&args, &dir, &home);
    assert_eq!(code(&first), 0, "stderr: {}", stderr(&first));
    assert_eq!(stub.post_count(), 2);

    let mut json_args = args.clone();
    json_args.push("--json".to_owned());
    let second = run_submit(&json_args, &dir, &home);
    assert_eq!(code(&second), 0, "stderr: {}", stderr(&second));
    let value: serde_json::Value =
        serde_json::from_str(stdout(&second).trim()).expect("one JSON object");
    assert_eq!(value["already_submitted"], 2, "{value}");
    assert_eq!(value["review_id_verified"], false, "{value}");
    assert_eq!(value["total"], 2, "{value}");
    for result in value["results"].as_array().expect("results array") {
        assert_eq!(result["status"], "already_submitted", "{result}");
    }
    assert_eq!(stub.post_count(), 2, "second run must not post again");
    assert_no_panic(&second);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn submit_reconcile_after_server_error_no_second_post() {
    let dir = temp_dir("submit-reconcile");
    let home = temp_dir("submit-reconcile-home");
    let stub = SubmitStub::start();
    stub.state
        .lock()
        .expect("state mutex")
        .first_pull_post_server_after_record = true;
    let entries = serde_json::json!([submit_entry("solo1", "finding_comment", 2, 2, "check")]);
    let input = write_submit_doc(&dir, entries, 123);
    let output = run_submit(&submit_args(&input, &stub.base_url), &dir, &home);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("solo1: already_submitted"), "{out}");
    assert_eq!(stub.pull_posts().len(), 1, "reconcile must not repost");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn submit_rate_limited_retries_then_submitted() {
    let dir = temp_dir("submit-ratelimit");
    let home = temp_dir("submit-ratelimit-home");
    let stub = SubmitStub::start();
    stub.state
        .lock()
        .expect("state mutex")
        .first_pull_post_rate_limited = true;
    let entries = serde_json::json!([submit_entry("solo1", "finding_comment", 2, 2, "check")]);
    let input = write_submit_doc(&dir, entries, 123);
    let output = run_submit(&submit_args(&input, &stub.base_url), &dir, &home);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("solo1: submitted"), "{out}");
    assert_eq!(stub.pull_posts().len(), 2, "rate-limited post retried once");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn submit_never_prints_token_on_error() {
    let dir = temp_dir("submit-token");
    let home = temp_dir("submit-token-home");
    let stub = SubmitStub::start();
    stub.state.lock().expect("state mutex").head_sha = "1".repeat(40);
    let entries = serde_json::json!([submit_entry("inline1", "finding_comment", 2, 2, "hi")]);
    let input = write_submit_doc(&dir, entries, 123);
    let mut args = submit_args(&input, &stub.base_url);
    args.push("--json".to_owned());
    let output = run_submit(&args, &dir, &home);
    assert_eq!(code(&output), 8, "stderr: {}", stderr(&output));
    assert!(!stdout(&output).contains(SUBMIT_TOKEN), "token in stdout");
    assert!(!stderr(&output).contains(SUBMIT_TOKEN), "token in stderr");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn submit_dry_run_posts_nothing_and_writes_no_ledger() {
    let dir = temp_dir("submit-dry");
    let home = temp_dir("submit-dry-home");
    let stub = SubmitStub::start();
    let entries = serde_json::json!([
        submit_entry("inline1", "finding_comment", 2, 2, "check"),
        submit_entry("bad1", "finding_comment", 99, 99, "nowhere"),
    ]);
    let input = write_submit_doc(&dir, entries, 123);
    let mut args = submit_args(&input, &stub.base_url);
    args.push("--dry-run".to_owned());
    let output = run_submit(&args, &dir, &home);
    assert_eq!(code(&output), 1, "stderr: {}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("inline1: would_submit"), "{out}");
    assert!(out.contains("bad1: invalid_anchor"), "{out}");
    assert_eq!(stub.post_count(), 0, "dry-run must not post");
    assert!(
        !dir.join("feedback.json.openfox-ledger.json").exists(),
        "dry-run must not write a ledger"
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn submit_fallback_general_posts_issue_comment_with_target_prefix() {
    let dir = temp_dir("submit-fallback");
    let home = temp_dir("submit-fallback-home");
    let stub = SubmitStub::start();
    let entries = serde_json::json!([submit_entry("bad1", "finding_comment", 99, 99, "nowhere")]);
    let input = write_submit_doc(&dir, entries, 123);
    let mut args = submit_args(&input, &stub.base_url);
    args.push("--fallback-general".to_owned());
    let output = run_submit(&args, &dir, &home);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("bad1: submitted (fallback_general)"), "{out}");
    assert_eq!(stub.pull_posts().len(), 0);
    let issues = stub.issue_posts();
    assert_eq!(
        issues.len(),
        1,
        "fallback posts one issue comment: {issues:?}"
    );
    assert!(
        issues[0].contains("src/example.rs:99-99: nowhere"),
        "{}",
        issues[0]
    );
    assert!(issues[0].contains(&submit_marker("bad1")), "{}", issues[0]);
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn submit_seeded_uncertain_fallback_reconciles_via_issue_list() {
    let dir = temp_dir("submit-seeded-uncertain");
    let home = temp_dir("submit-seeded-uncertain-home");
    let stub = SubmitStub::start();
    // The entry was previously posted as a general (issue) comment via
    // --fallback-general, but its outcome was recorded `uncertain`. The
    // rerun must find the marker on the ISSUE list, not the pull list.
    stub.state
        .lock()
        .expect("state mutex")
        .issue_comments
        .push((
            7001,
            format!("src/example.rs:99-99: nowhere\n{}", submit_marker("bad1")),
        ));
    let entries = serde_json::json!([submit_entry("bad1", "finding_comment", 99, 99, "nowhere")]);
    let input = write_submit_doc(&dir, entries, 123);
    fs::write(
        dir.join("feedback.json.openfox-ledger.json"),
        serde_json::json!({
            "entries": {
                "bad1": {
                    "id": "bad1",
                    "status": "uncertain",
                    "github_id": null,
                    "html_url": null,
                    "error": "transport: timed out",
                    "updated_at": "2026-01-01T00:00:00Z",
                }
            }
        })
        .to_string(),
    )
    .expect("write seeded ledger");
    let mut args = submit_args(&input, &stub.base_url);
    args.push("--fallback-general".to_owned());
    args.push("--json".to_owned());
    let output = run_submit(&args, &dir, &home);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let value: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("one JSON object");
    assert_eq!(
        value["results"][0]["status"], "already_submitted",
        "{value}"
    );
    assert_eq!(stub.post_count(), 0, "reconciled entry must not repost");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn submit_unwritable_ledger_fails_before_any_post() {
    let dir = temp_dir("submit-ledger-preflight");
    let home = temp_dir("submit-ledger-preflight-home");
    let stub = SubmitStub::start();
    let entries = serde_json::json!([submit_entry("inline1", "finding_comment", 2, 2, "check")]);
    let input = write_submit_doc(&dir, entries, 123);
    let mut args = submit_args(&input, &stub.base_url);
    args.push("--ledger".to_owned());
    args.push(
        dir.join("missing-dir")
            .join("ledger.json")
            .to_str()
            .expect("utf8 ledger path")
            .to_owned(),
    );
    let output = run_submit(&args, &dir, &home);
    assert_eq!(code(&output), 1, "stderr: {}", stderr(&output));
    assert_eq!(stub.post_count(), 0, "preflight must fail before posting");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn submit_missing_side_invalid_anchor_no_post() {
    let dir = temp_dir("submit-missing-side");
    let home = temp_dir("submit-missing-side-home");
    let stub = SubmitStub::start();
    let entries = serde_json::json!([submit_entry_full(
        "noside1",
        "finding_comment",
        2,
        2,
        "no side known",
        None,
        None,
        None
    )]);
    let input = write_submit_doc(&dir, entries, 123);
    let output = run_submit(&submit_args(&input, &stub.base_url), &dir, &home);
    assert_eq!(code(&output), 1, "stderr: {}", stderr(&output));
    let out = stdout(&output);
    assert!(
        out.contains("noside1: invalid_anchor (missing_side)"),
        "{out}"
    );
    assert_eq!(stub.post_count(), 0, "missing side must not post");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn submit_missing_side_fallback_general_posts_issue_comment() {
    let dir = temp_dir("submit-missing-side-fallback");
    let home = temp_dir("submit-missing-side-fallback-home");
    let stub = SubmitStub::start();
    let entries = serde_json::json!([submit_entry_full(
        "noside1",
        "finding_comment",
        2,
        2,
        "no side known",
        None,
        None,
        None
    )]);
    let input = write_submit_doc(&dir, entries, 123);
    let mut args = submit_args(&input, &stub.base_url);
    args.push("--fallback-general".to_owned());
    let output = run_submit(&args, &dir, &home);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let out = stdout(&output);
    assert!(
        out.contains("noside1: submitted (fallback_general)"),
        "{out}"
    );
    assert!(
        out.contains("note: review_id taken from document; pass --expected-review-id"),
        "{out}"
    );
    assert_eq!(stub.pull_posts().len(), 0);
    let issues = stub.issue_posts();
    assert_eq!(
        issues.len(),
        1,
        "fallback posts one issue comment: {issues:?}"
    );
    assert!(
        issues[0].contains("src/example.rs:2-2: no side known"),
        "{}",
        issues[0]
    );
    assert!(
        issues[0].contains(&submit_marker("noside1")),
        "{}",
        issues[0]
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn submit_base_sha_mismatch_exits8_no_posts() {
    let dir = temp_dir("submit-base-sha");
    let home = temp_dir("submit-base-sha-home");
    let stub = SubmitStub::start();
    let entries = serde_json::json!([submit_entry("inline1", "finding_comment", 2, 2, "hi")]);
    let doc_base_sha = "9".repeat(40);
    let pr_base_sha = "1".repeat(40);
    let input = write_submit_doc_with_base_sha(&dir, entries, 123, &doc_base_sha);
    let output = run_submit(&submit_args(&input, &stub.base_url), &dir, &home);
    assert_eq!(code(&output), 8, "stderr: {}", stderr(&output));
    assert!(
        stderr(&output).contains(&doc_base_sha),
        "{}",
        stderr(&output)
    );
    assert!(
        stderr(&output).contains(&pr_base_sha),
        "{}",
        stderr(&output)
    );
    assert_eq!(stub.post_count(), 0, "base_sha mismatch must not post");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn submit_expected_review_id_mismatch_exits8_no_posts() {
    let dir = temp_dir("submit-expected-review-mismatch");
    let home = temp_dir("submit-expected-review-mismatch-home");
    let stub = SubmitStub::start();
    let entries = serde_json::json!([submit_entry("inline1", "finding_comment", 2, 2, "hi")]);
    let input = write_submit_doc(&dir, entries, 123);
    let mut args = submit_args(&input, &stub.base_url);
    args.push("--expected-review-id".to_owned());
    args.push("review_other0000000000".to_owned());
    let output = run_submit(&args, &dir, &home);
    assert_eq!(code(&output), 8, "stderr: {}", stderr(&output));
    assert!(stderr(&output).contains("stale"), "{}", stderr(&output));
    assert_eq!(stub.post_count(), 0, "review_id mismatch must not post");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn submit_expected_review_id_match_submits_verified() {
    let dir = temp_dir("submit-expected-review-match");
    let home = temp_dir("submit-expected-review-match-home");
    let stub = SubmitStub::start();
    let entries = serde_json::json!([submit_entry("inline1", "finding_comment", 2, 2, "hi")]);
    let input = write_submit_doc(&dir, entries, 123);
    let mut args = submit_args(&input, &stub.base_url);
    args.push("--expected-review-id".to_owned());
    args.push(REVIEW_1.to_owned());
    args.push("--json".to_owned());
    let output = run_submit(&args, &dir, &home);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let value: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("one JSON object");
    assert_eq!(value["review_id_verified"], true, "{value}");
    assert_eq!(value["submitted"], 1, "{value}");
    assert_eq!(stub.post_count(), 1, "matching review_id submits");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn submit_ledger_conflict_fingerprint_blocks_entry_others_submit() {
    let dir = temp_dir("submit-ledger-conflict");
    let home = temp_dir("submit-ledger-conflict-home");
    let stub = SubmitStub::start();
    let entries = serde_json::json!([
        submit_entry("conflict1", "finding_comment", 2, 2, "original body"),
        submit_entry("ok1", "finding_comment", 2, 2, "fine"),
    ]);
    let input = write_submit_doc(&dir, entries, 123);
    fs::write(
        dir.join("feedback.json.openfox-ledger.json"),
        serde_json::json!({
            "entries": {
                "conflict1": {
                    "id": "conflict1",
                    "status": "submitted",
                    "github_id": 4321,
                    "html_url": "https://example.invalid/pullrequestreviewcomment-4321",
                    "error": null,
                    "updated_at": "2026-01-01T00:00:00Z",
                    "repository_id": 123,
                    "pull_request_number": 42,
                    "head_sha": HEAD_SHA,
                    "fingerprint": "v1:0000000000000000",
                }
            }
        })
        .to_string(),
    )
    .expect("write seeded ledger");
    let output = run_submit(&submit_args(&input, &stub.base_url), &dir, &home);
    assert_eq!(code(&output), 1, "stderr: {}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("conflict1: failed (ledger_conflict:"), "{out}");
    assert!(out.contains("ok1: submitted"), "{out}");
    assert_eq!(stub.post_count(), 1, "only the non-conflicting entry posts");
    let pulls = stub.pull_posts();
    assert!(
        find_post(&pulls, "ok1")["body"]
            .as_str()
            .expect("body")
            .contains("fine")
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn submit_spoofed_marker_midline_not_reconciled_posts() {
    let dir = temp_dir("submit-spoofed-marker");
    let home = temp_dir("submit-spoofed-marker-home");
    let stub = SubmitStub::start();
    stub.state
        .lock()
        .expect("state mutex")
        .issue_comments
        .push((7002, format!("see {} here", submit_marker("spoof1"))));
    let entries = serde_json::json!([submit_entry("spoof1", "finding_comment", 2, 2, "real body")]);
    let input = write_submit_doc(&dir, entries, 123);
    fs::write(
        dir.join("feedback.json.openfox-ledger.json"),
        serde_json::json!({
            "entries": {
                "spoof1": {
                    "id": "spoof1",
                    "status": "uncertain",
                    "github_id": null,
                    "html_url": null,
                    "error": "transport: timed out",
                    "updated_at": "2026-01-01T00:00:00Z",
                }
            }
        })
        .to_string(),
    )
    .expect("write seeded ledger");
    let output = run_submit(&submit_args(&input, &stub.base_url), &dir, &home);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("spoof1: submitted"), "{out}");
    assert!(!out.contains("spoof1: already_submitted"), "{out}");
    assert_eq!(
        stub.pull_posts().len(),
        1,
        "spoofed marker must not reconcile; entry posts"
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn submit_duplicate_id_exits4_no_posts() {
    let dir = temp_dir("submit-duplicate-id");
    let home = temp_dir("submit-duplicate-id-home");
    let stub = SubmitStub::start();
    let entries = serde_json::json!([
        submit_entry("dup1", "finding_comment", 2, 2, "first"),
        submit_entry("dup1", "finding_comment", 2, 2, "second"),
    ]);
    let input = write_submit_doc(&dir, entries, 123);
    let output = run_submit(&submit_args(&input, &stub.base_url), &dir, &home);
    assert_eq!(code(&output), 4, "stderr: {}", stderr(&output));
    assert!(stderr(&output).contains("duplicate"), "{}", stderr(&output));
    assert_eq!(stub.post_count(), 0, "duplicate-id doc must not post");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

fn seed_legacy_submitted_ledger(dir: &Path) -> PathBuf {
    let path = dir.join("feedback.json.openfox-ledger.json");
    fs::write(
        &path,
        serde_json::json!({
            "entries": {
                "legacy1": {
                    "id": "legacy1",
                    "status": "submitted",
                    "github_id": 4321,
                    "html_url": "https://example.invalid/pullrequestreviewcomment-4321",
                    "error": null,
                    "updated_at": "2026-01-01T00:00:00Z",
                }
            }
        })
        .to_string(),
    )
    .expect("write seeded legacy ledger");
    path
}

#[test]
fn submit_legacy_submitted_upgrades_binding_and_fingerprint() {
    let dir = temp_dir("submit-legacy-upgrade");
    let home = temp_dir("submit-legacy-upgrade-home");
    let stub = SubmitStub::start();
    let entries = serde_json::json!([submit_entry("legacy1", "finding_comment", 2, 2, "check")]);
    let input = write_submit_doc(&dir, entries, 123);
    let ledger_path = seed_legacy_submitted_ledger(&dir);
    let output = run_submit(&submit_args(&input, &stub.base_url), &dir, &home);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("legacy1: already_submitted"), "{out}");
    assert_eq!(stub.post_count(), 0, "legacy submitted must not repost");
    let ledger_text = fs::read_to_string(&ledger_path).expect("read upgraded ledger");
    let value: serde_json::Value =
        serde_json::from_str(&ledger_text).expect("upgraded ledger is JSON");
    let record = &value["entries"]["legacy1"];
    let fingerprint = record["fingerprint"].as_str().expect("fingerprint bound");
    assert!(
        fingerprint.starts_with("v1:"),
        "upgraded fingerprint must carry v1: prefix: {ledger_text}"
    );
    assert_eq!(record["repository_id"], 123, "{record}");
    assert_eq!(record["pull_request_number"], 42, "{record}");
    assert_eq!(record["head_sha"], HEAD_SHA, "{record}");
    assert_eq!(record["status"], "submitted", "{record}");
    assert_eq!(record["github_id"], 4321, "{record}");
    assert_eq!(
        record["html_url"], "https://example.invalid/pullrequestreviewcomment-4321",
        "{record}"
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn submit_legacy_submitted_dry_run_leaves_ledger_byte_identical() {
    let dir = temp_dir("submit-legacy-dry-run");
    let home = temp_dir("submit-legacy-dry-run-home");
    let stub = SubmitStub::start();
    let entries = serde_json::json!([submit_entry("legacy1", "finding_comment", 2, 2, "check")]);
    let input = write_submit_doc(&dir, entries, 123);
    let ledger_path = seed_legacy_submitted_ledger(&dir);
    let before = fs::read(&ledger_path).expect("read seeded ledger");
    let mut args = submit_args(&input, &stub.base_url);
    args.push("--dry-run".to_owned());
    let output = run_submit(&args, &dir, &home);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("legacy1: already_submitted"), "{out}");
    assert_eq!(stub.post_count(), 0, "dry-run must not post");
    let after = fs::read(&ledger_path).expect("read ledger after dry-run");
    assert_eq!(
        before, after,
        "dry-run must leave the ledger byte-identical"
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn submit_failed_record_with_edited_body_retries_not_conflict() {
    let dir = temp_dir("submit-failed-retry");
    let home = temp_dir("submit-failed-retry-home");
    let stub = SubmitStub::start();
    let entries = serde_json::json!([submit_entry(
        "retry1",
        "finding_comment",
        2,
        2,
        "edited body"
    )]);
    let input = write_submit_doc(&dir, entries, 123);
    fs::write(
        dir.join("feedback.json.openfox-ledger.json"),
        serde_json::json!({
            "entries": {
                "retry1": {
                    "id": "retry1",
                    "status": "failed",
                    "github_id": null,
                    "html_url": null,
                    "error": "validation_failed: boom",
                    "updated_at": "2026-01-01T00:00:00Z",
                    "repository_id": 123,
                    "pull_request_number": 42,
                    "head_sha": HEAD_SHA,
                    "fingerprint": "v1:0000000000000000",
                }
            }
        })
        .to_string(),
    )
    .expect("write seeded ledger");
    let output = run_submit(&submit_args(&input, &stub.base_url), &dir, &home);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("retry1: submitted"), "{out}");
    assert!(!out.contains("ledger_conflict"), "{out}");
    assert_eq!(stub.pull_posts().len(), 1, "failed entry must repost once");
    let pulls = stub.pull_posts();
    assert!(
        find_post(&pulls, "retry1")["body"]
            .as_str()
            .expect("body")
            .contains("edited body")
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn validate_side_less_inline_warns_but_exits0() {
    let dir = temp_dir("validate-side-less");
    let home = temp_dir("validate-side-less-home");
    let entries = serde_json::json!([
        submit_entry_full(
            "noside1",
            "finding_comment",
            2,
            2,
            "no side known",
            None,
            None,
            None
        ),
        submit_entry("general1", "general_comment", 1, 1, "overall"),
    ]);
    let input = write_submit_doc(&dir, entries, 123);
    let human_output = run(
        &s(&["feedback", "validate", "--input", input.to_str().unwrap()]),
        &dir,
        &home,
    );
    assert_eq!(code(&human_output), 0, "stderr: {}", stderr(&human_output));
    let out = stdout(&human_output);
    assert!(
        out.contains(
            "warning: 1 inline entries without side will fail submission (missing_side): noside1"
        ),
        "{out}"
    );
    let mut json_args = s(&["feedback", "validate", "--input", input.to_str().unwrap()]);
    json_args.push("--json".to_owned());
    let json_output = run(&json_args, &dir, &home);
    assert_eq!(code(&json_output), 0, "stderr: {}", stderr(&json_output));
    let value: serde_json::Value =
        serde_json::from_str(stdout(&json_output).trim()).expect("one JSON object");
    assert_eq!(
        value["side_less_inline_ids"],
        serde_json::json!(["noside1"]),
        "{value}"
    );
    assert_no_panic(&json_output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

fn seed_uncertain_ledger(dir: &Path, id: &str) {
    fs::write(
        dir.join("feedback.json.openfox-ledger.json"),
        serde_json::json!({
            "entries": {
                id: {
                    "id": id,
                    "status": "uncertain",
                    "github_id": null,
                    "html_url": null,
                    "error": "transport: timed out",
                    "updated_at": "2026-01-01T00:00:00Z",
                }
            }
        })
        .to_string(),
    )
    .expect("write seeded ledger");
}

fn ledger_status(dir: &Path, id: &str) -> String {
    let raw = fs::read_to_string(dir.join("feedback.json.openfox-ledger.json"))
        .expect("ledger exists after submit");
    let value: serde_json::Value = serde_json::from_str(&raw).expect("ledger is JSON");
    value["entries"][id]["status"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

#[test]
fn submit_reconcile_finds_marker_beyond_first_1000_comments() {
    let dir = temp_dir("submit-marker-past-1000");
    let home = temp_dir("submit-marker-past-1000-home");
    let stub = SubmitStub::start();
    {
        let mut guard = stub.state.lock().expect("state mutex");
        for i in 0..1000u64 {
            guard
                .pull_comments
                .push((20_000 + i, format!("filler {i}")));
        }
        guard.pull_comments.push((
            31_001,
            format!("src/example.rs:2-2: x\n{}", submit_marker("fb1")),
        ));
    }
    let input = write_feedback(&dir, REVIEW_1, HEAD_SHA);
    seed_uncertain_ledger(&dir, "fb1");
    let mut args = submit_args(&input, &stub.base_url);
    args.push("--json".to_owned());
    let output = run_submit(&args, &dir, &home);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let value: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("one JSON object");
    assert_eq!(
        value["results"][0]["status"], "already_submitted",
        "{value}"
    );
    assert_eq!(stub.post_count(), 0, "marker past page 10 must not repost");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn submit_reconcile_incomplete_scan_stays_uncertain_without_repost() {
    let dir = temp_dir("submit-incomplete-scan");
    let home = temp_dir("submit-incomplete-scan-home");
    let stub = SubmitStub::start();
    {
        let mut guard = stub.state.lock().expect("state mutex");
        for i in 0..100u64 {
            guard
                .pull_comments
                .push((40_000 + i, format!("filler {i}")));
        }
        guard.list_fail_from_page = Some(2);
    }
    let input = write_feedback(&dir, REVIEW_1, HEAD_SHA);
    seed_uncertain_ledger(&dir, "fb1");
    let mut args = submit_args(&input, &stub.base_url);
    args.push("--json".to_owned());
    let output = run_submit(&args, &dir, &home);
    assert_eq!(code(&output), 1, "stderr: {}", stderr(&output));
    let value: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("one JSON object");
    assert_eq!(value["results"][0]["status"], "uncertain", "{value}");
    assert_eq!(stub.post_count(), 0, "incomplete scan must never repost");
    assert_eq!(ledger_status(&dir, "fb1"), "uncertain");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn submit_post_garbage_body_reconciles_to_already_submitted() {
    let dir = temp_dir("submit-garbage-recorded");
    let home = temp_dir("submit-garbage-recorded-home");
    let stub = SubmitStub::start();
    {
        let mut guard = stub.state.lock().expect("state mutex");
        guard.post_garbage_body = true;
        guard.post_garbage_records = true;
    }
    let input = write_feedback(&dir, REVIEW_1, HEAD_SHA);
    let mut args = submit_args(&input, &stub.base_url);
    args.push("--json".to_owned());
    let output = run_submit(&args, &dir, &home);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let value: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("one JSON object");
    assert_eq!(
        value["results"][0]["status"], "already_submitted",
        "{value}"
    );
    assert_eq!(
        stub.issue_posts().len(),
        1,
        "recorded garbage must not repost"
    );
    assert_eq!(ledger_status(&dir, "fb1"), "submitted");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn submit_post_garbage_body_without_record_stays_uncertain_after_retry() {
    let dir = temp_dir("submit-garbage-unrecorded");
    let home = temp_dir("submit-garbage-unrecorded-home");
    let stub = SubmitStub::start();
    {
        let mut guard = stub.state.lock().expect("state mutex");
        guard.post_garbage_body = true;
        guard.post_garbage_records = false;
    }
    let input = write_feedback(&dir, REVIEW_1, HEAD_SHA);
    let mut args = submit_args(&input, &stub.base_url);
    args.push("--json".to_owned());
    let output = run_submit(&args, &dir, &home);
    assert_eq!(code(&output), 1, "stderr: {}", stderr(&output));
    let value: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("one JSON object");
    assert_eq!(value["results"][0]["status"], "uncertain", "{value}");
    let detail = value["results"][0]["detail"].as_str().unwrap_or_default();
    assert!(detail.contains("ambiguous_parse"), "detail: {detail}");
    assert_eq!(
        stub.issue_posts().len(),
        2,
        "one initial POST plus one reconciled retry, no more"
    );
    assert_eq!(ledger_status(&dir, "fb1"), "uncertain");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}
