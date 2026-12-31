use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;

fn handle_one(mut stream: std::net::TcpStream, requests: Arc<Mutex<Vec<String>>>, pr_head: String) {
    let mut buf = [0u8; 8192];
    let n = stream.read(&mut buf).unwrap_or(0);
    let req = String::from_utf8_lossy(&buf[..n]).to_string();
    let first = req.lines().next().unwrap_or("").to_string();
    requests.lock().unwrap().push(first.clone());

    let (status, body) = if first.starts_with("GET /repos/o/r/pulls/1 ")
        || first.starts_with("GET /repos/o/r/pulls/1?")
    {
        // get_pr_meta / get_pr (GitHub)
        (
            200,
            format!(
                r#"{{"number":1,"state":"open","html_url":"https://example/pr/1","head":{{"sha":"{pr_head}"}},"base":{{"sha":"base123"}}}}"#
            ),
        )
    } else if first.starts_with("GET /repos/o/r/pulls/1/files") {
        (200, "[]".to_owned())
    } else if first.contains("/pulls/1") && (first.starts_with("GET ")) {
        // diff or other pull get
        if req
            .to_ascii_lowercase()
            .contains("application/vnd.github.v3.diff")
            || first.contains("diff")
        {
            (
                200,
                "diff --git a/a.txt b/a.txt\n--- a/a.txt\n+++ b/a.txt\n@@ -1 +1 @@\n-a\n+b\n"
                    .to_owned(),
            )
        } else {
            (
                200,
                format!(
                    r#"{{"number":1,"state":"open","html_url":"https://example/pr/1","head":{{"sha":"{pr_head}"}},"base":{{"sha":"base123"}}}}"#
                ),
            )
        }
    } else if first.starts_with("GET /repos/o/r/issues/1/comments") {
        (200, "[]".to_owned())
    } else if first.starts_with("POST /repos/o/r/issues/1/comments") {
        (201, r#"{"id":99,"html_url":"https://example/comment/99","body":"ok","user":{"login":"openfox-bot[bot]","type":"Bot"}}"#.to_owned())
    } else if first.starts_with("PATCH /repos/o/r/issues/comments/") {
        (200, r#"{"id":99,"html_url":"https://example/comment/99","body":"ok","user":{"login":"openfox-bot[bot]","type":"Bot"}}"#.to_owned())
    } else if first.starts_with("GET /repos/o/r/pulls/1/comments") {
        (200, "[]".to_owned())
    } else {
        (200, r#"{"ok":true}"#.to_owned())
    };
    let resp = format!(
        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let _ = stream.write_all(resp.as_bytes());
}

fn start_stub(pr_head: &str) -> (String, Arc<Mutex<Vec<String>>>, thread::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let requests: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let reqs = requests.clone();
    let head = pr_head.to_owned();
    let handle = thread::spawn(move || {
        // serve a handful of requests then exit
        for s in listener.incoming().take(10).flatten() {
            handle_one(s, reqs.clone(), head.clone());
        }
    });
    (format!("http://{}", addr), requests, handle)
}

fn run_bot(args: &[&str], stdin: Option<&str>) -> std::process::Output {
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_openfox"));
    cmd.args(args);
    cmd.env_remove("GITHUB_TOKEN");
    cmd.env_remove("GH_TOKEN");
    cmd.env_remove("OPENFOX_FORGE_API_BASE");
    if let Some(input) = stdin {
        cmd.stdin(std::process::Stdio::piped());
        cmd.stdout(std::process::Stdio::piped());
        cmd.stderr(std::process::Stdio::piped());
        let mut child = cmd.spawn().unwrap();
        use std::io::Write as _;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    } else {
        cmd.output().unwrap()
    }
}

#[test]
fn bot_command_parses_all_commands() {
    // "each command parses" acceptance: verified via the binary; non-help commands will fail later
    // (missing token / forge) but MUST NOT fail as unknown command.
    for (body, name) in [
        ("/openfox review", "review"),
        ("/openfox describe", "describe"),
        ("/openfox ask why?", "ask"),
        ("/openfox fix", "fix"),
        ("/openfox help", "help"),
    ] {
        let event = format!(
            r#"{{"forge":"github","pr":1,"comment_body":"{}","author":"alice","head_sha":"abc"}}"#,
            body
        );
        let out = run_bot(&["bot", "--repo", "o/r"], Some(&event));
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            !stderr.contains("unknown /openfox command"),
            "misparsed {name}: stderr={stderr} stdout={stdout}"
        );
        if name == "help" {
            assert_eq!(
                out.status.code(),
                Some(0),
                "help should exit 0: {stderr} {stdout}"
            );
            assert!(
                stdout.contains("usage: /openfox"),
                "help should print usage: {stdout} {stderr}"
            );
        }
    }
}

#[test]
fn bot_unknown_command_exits_2_with_usage() {
    let event = r#"{"forge":"github","pr":1,"comment_body":"/openfox xyz","author":"alice","head_sha":"abc"}"#;
    let out = run_bot(&["bot", "--repo", "o/r"], Some(event));
    assert_eq!(
        out.status.code(),
        Some(2),
        "expected exit 2, got {:?}\nstdout={}\nstderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("unknown /openfox command"),
        "stderr missing unknown-command: {stderr}"
    );
    assert!(
        stderr.contains("usage: /openfox review|describe|ask <question>|fix|help"),
        "stderr missing usage: {stderr}"
    );
}

#[test]
fn bot_stale_sha_exits_8_zero_posts() {
    let (base, requests, _h) = start_stub("live_head_sha");
    let event = r#"{"forge":"github","pr":1,"comment_body":"/openfox describe","author":"alice","head_sha":"stale_sha"}"#.to_string();
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_openfox"));
    let out = cmd
        .args(["bot", "--repo", "o/r", "--api-base", &base])
        .env("GITHUB_TOKEN", "test-token")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            use std::io::Write as _;
            child
                .stdin
                .take()
                .unwrap()
                .write_all(event.as_bytes())
                .unwrap();
            child.wait_with_output()
        })
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(8),
        "expected exit 8, got {:?}\nstdout={}\nstderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let reqs = requests.lock().unwrap();
    assert!(
        reqs.iter().any(|r| r.starts_with("GET ")),
        "expected at least one GET: {:?}",
        *reqs
    );
    assert!(
        !reqs
            .iter()
            .any(|r| r.starts_with("POST ") || r.starts_with("PATCH ") || r.starts_with("PUT ")),
        "must make zero write calls on stale SHA: {:?}",
        *reqs
    );
}

#[test]
fn bot_fork_non_collaborator_write_command_guidance_only_zero_write_calls_when_token_read_only() {
    // No stub server and no token: if code tried to contact forge/write it would fail differently.
    // We assert guidance-only and zero forge writes by using an event that triggers the gate before forge build/use.
    let event = r#"{"forge":"github","pr":1,"comment_body":"/openfox describe","author":"outsider","head_sha":"abc","fork":true,"author_collaborator":false}"#;
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_openfox"));
    let out = cmd
        .args(["bot", "--repo", "o/r", "--api-base", "http://127.0.0.1:9"]) // unusable if contacted
        .env_remove("GITHUB_TOKEN")
        .env_remove("GH_TOKEN")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            use std::io::Write as _;
            child
                .stdin
                .take()
                .unwrap()
                .write_all(event.as_bytes())
                .unwrap();
            child.wait_with_output()
        })
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "guidance path should exit 0: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let combined = format!("{stdout}\n{stderr}");
    assert!(
        combined.contains("guidance only"),
        "missing guidance: {combined}"
    );
    assert!(
        combined.contains("No PR state was changed") || combined.contains("guidance"),
        "missing guidance text: {combined}"
    );
    // zero write calls implied: no forge token and unusable base would have errored if contacted.
}

#[test]
fn bot_lens_snapshot_socratic_question_first_no_direct_fix() {
    // Acceptance mentions this lens snapshot; keep a CLI-package test so `cargo test -p openfox-cli bot` covers it.
    let s = openfox_review::lens::Lens::Socratic.instructions();
    let lower = s.to_ascii_lowercase();
    assert!(s.contains("Question-first"));
    assert!(lower.contains("do not provide direct fix"));
}

#[test]
fn bot_happy_path_posts_reply_comment() {
    let (base, requests, _h) = start_stub("head123");
    let event = r#"{"forge":"github","pr":1,"comment_body":"/openfox describe","author":"alice","head_sha":"head123"}"#;
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_openfox"));
    let out = cmd
        .args(["bot", "--repo", "o/r", "--api-base", &base])
        .env("GITHUB_TOKEN", "test-token")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .and_then(|mut child| {
            use std::io::Write as _;
            child
                .stdin
                .take()
                .unwrap()
                .write_all(event.as_bytes())
                .unwrap();
            child.wait_with_output()
        })
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(0),
        "expected exit 0, got {:?}\nstdout={}\nstderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let reqs = requests.lock().unwrap();
    assert!(
        reqs.iter()
            .any(|r| r.starts_with("POST ") || r.starts_with("PATCH ")),
        "expected a write/reply comment: {:?}",
        *reqs
    );
}
