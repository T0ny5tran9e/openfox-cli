//! Binary-level tests for the prep/show/serve pipeline: `prep` dual-number
//! artifact, `show` hard coverage validation + sanitize + synthetic
//! supporting segment + SQLite store + single-HTML export, and `serve`.

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

static COUNTER: AtomicUsize = AtomicUsize::new(0);

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_openfox"))
        .args(args)
        .output()
        .expect("openfox binary runs")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn code(output: &Output) -> i32 {
    output.status.code().expect("process exits with a code")
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

/// Repo with main commit (file.rs + Cargo.lock), feature branch changing
/// line2 of file.rs and Cargo.lock. Returns (dir, base_sha, head_sha).
fn make_repo() -> (PathBuf, String, String) {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir = std::env::temp_dir().join(format!("openfox-show-test-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("repo dir");
    git(&dir, &["init", "-q", "-b", "main"]);
    fs::write(dir.join("file.rs"), "line1\nline2\nline3\n").expect("base file.rs");
    fs::write(dir.join("Cargo.lock"), "version = 1\n").expect("base lock");
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "base"]);
    let base = git(&dir, &["rev-parse", "HEAD"]);
    git(&dir, &["checkout", "-q", "-b", "feat"]);
    fs::write(dir.join("file.rs"), "line1\nCHANGED\nline3\n").expect("feat file.rs");
    fs::write(dir.join("Cargo.lock"), "version = 2\n").expect("feat lock");
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "feat: change line2"]);
    let head = git(&dir, &["rev-parse", "HEAD"]);
    (dir, base, head)
}

/// Repo whose feat branch changes the first `changed_lines` of 25 lines
/// in each of `file_paths` (one hunk per file starting at line 1).
fn make_churn_repo(file_paths: &[&str], changed_lines: usize) -> (PathBuf, String, String) {
    let n = COUNTER.fetch_add(1, Ordering::SeqCst);
    let dir =
        std::env::temp_dir().join(format!("openfox-show-big-test-{}-{n}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("repo dir");
    git(&dir, &["init", "-q", "-b", "main"]);
    let base_content: String = (1..=25).map(|i| format!("line{i:02}\n")).collect();
    for path in file_paths {
        let target = dir.join(path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).expect("repo subdir");
        }
        fs::write(&target, &base_content).expect("base file");
    }
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "base"]);
    let base = git(&dir, &["rev-parse", "HEAD"]);
    git(&dir, &["checkout", "-q", "-b", "feat"]);
    let feat_content: String = (1..=25)
        .map(|i| {
            if i <= changed_lines {
                format!("CHANGED{i:02}\n")
            } else {
                format!("line{i:02}\n")
            }
        })
        .collect();
    for path in file_paths {
        fs::write(dir.join(path), &feat_content).expect("feat file");
    }
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "feat: churn"]);
    let head = git(&dir, &["rev-parse", "HEAD"]);
    (dir, base, head)
}

/// Repo whose feat branch changes 20 of 25 lines in file.rs (one hunk,
/// churn 40): a single-file substantive segment per the D1 floor.
fn make_big_repo() -> (PathBuf, String, String) {
    make_churn_repo(&["file.rs"], 20)
}

/// Single-segment agent output for floor tests: no findings, caller-chosen
/// file paths / hunk refs / inventory / key changes.
fn floor_agent_output(
    base: &str,
    head: &str,
    file_paths_json: &str,
    hunk_refs_json: &str,
    files_json: &str,
    key_changes_json: &str,
) -> String {
    format!(
        r##"{{
  "schema_version": "3",
  "review_id": "review_showfloor1",
  "repository": {{ "owner": "", "name": "local", "id": 0 }},
  "pull_request": {{ "number": 0, "url": "" }},
  "base_sha": "{base}",
  "head_sha": "{head}",
  "generated_at": "2026-01-01T00:00:00Z",
  "summary": {{
    "title": "Show floor test review",
    "prologue": {{ "outcome": "floor fixture changed", "motivation": null, "root_cause": null, "diagram": null, "key_changes": [], "focus_areas": [], "complexity": null }},
    "risk_context": "fixture change"
  }},
  "segments": [{{
    "id": "segment-1",
    "title": "Floor fixture segment",
    "summary": "summary of the fixture change for readers",
    "file_paths": {file_paths_json},
    "hunk_refs": {hunk_refs_json},
    "key_changes": {key_changes_json},
    "risk": "low",
    "risk_reasons": ["trivial"],
    "finding_ids": [],
    "clearance_note": "Checked the changed lines and found them clear."
  }}],
  "files": [{files_json}],
  "findings": [],
  "quality": {{ "status": "full", "warnings": [] }}
}}"##
    )
}

fn run_show_floor(dir: &Path, input_text: &str) -> Output {
    let input = dir.join("agent.json");
    fs::write(&input, input_text).expect("agent output");
    run(&[
        "--json",
        "show",
        input.to_str().expect("utf8 path"),
        "--repo",
        dir.to_str().expect("utf8 dir"),
    ])
}

fn agent_output(base: &str, head: &str, hunk_refs_json: &str, extra_kc_refs: &str) -> String {
    format!(
        r##"{{
  "schema_version": "3",
  "review_id": "review_showtest1",
  "repository": {{ "owner": "", "name": "local", "id": 0 }},
  "pull_request": {{ "number": 0, "url": "" }},
  "base_sha": "{base}",
  "head_sha": "{head}",
  "generated_at": "2026-01-01T00:00:00Z",
  "summary": {{
    "title": "Show test review",
    "prologue": {{ "outcome": "line2 changed", "motivation": null, "root_cause": null, "diagram": null, "key_changes": [], "focus_areas": [], "complexity": null }},
    "risk_context": "small change"
  }},
  "segments": [{{
    "id": "segment-1",
    "title": "Change line2",
    "summary": "summary line1\\nline2 after unescape",
    "file_paths": ["file.rs"],
    "hunk_refs": {hunk_refs_json},
    "key_changes": [{{
      "content": "Is CHANGED the right replacement?",
      "line_refs": [
        {{ "file_path": "file.rs", "side": "additions", "start_line": 2, "end_line": 2 }}{extra_kc_refs}
      ]
    }}],
    "risk": "low",
    "risk_reasons": ["trivial"],
    "finding_ids": []
  }}],
  "files": [
    {{ "path": "Cargo.lock", "status": "modified", "additions": 1, "deletions": 1 }},
    {{ "path": "file.rs", "status": "modified", "additions": 1, "deletions": 1 }}
  ],
  "findings": [],
  "quality": {{ "status": "full", "warnings": [] }}
}}"##
    )
}

fn finding_value(id: &str, title: &str) -> serde_json::Value {
    serde_json::json!({
        "id": id,
        "severity": "warning",
        "title": title,
        "body": "The changed line needs review.",
        "file_path": "file.rs",
        "start_line": 2,
        "end_line": 2,
        "side": "RIGHT",
        "confidence": 0.9,
        "evidence": ["CHANGED"]
    })
}

fn review_value_with_findings(
    base: &str,
    head: &str,
    review_id: &str,
    findings: serde_json::Value,
) -> serde_json::Value {
    let mut value: serde_json::Value = serde_json::from_str(&agent_output(
        base,
        head,
        r##"[{ "file_path": "file.rs", "old_start": 1 }]"##,
        "",
    ))
    .expect("agent output json");
    value["review_id"] = serde_json::json!(review_id);
    let finding_ids: Vec<serde_json::Value> = findings
        .as_array()
        .expect("findings array")
        .iter()
        .map(|finding| finding["id"].clone())
        .collect();
    value["findings"] = findings;
    value["segments"][0]["finding_ids"] = serde_json::Value::Array(finding_ids);
    value
}

fn big_review_value(base: &str, head: &str, review_id: &str) -> serde_json::Value {
    let text = format!(
        r##"{{
  "schema_version": "3",
  "review_id": "{review_id}",
  "repository": {{ "owner": "", "name": "local", "id": 0 }},
  "pull_request": {{ "number": 0, "url": "" }},
  "base_sha": "{base}",
  "head_sha": "{head}",
  "generated_at": "2026-01-01T00:00:00Z",
  "summary": {{
    "title": "Show big test review",
    "prologue": {{ "outcome": "20 lines changed", "motivation": null, "root_cause": null, "diagram": null, "key_changes": [], "focus_areas": [], "complexity": null }},
    "risk_context": "larger change"
  }},
  "segments": [{{
    "id": "segment-1",
    "title": "Change 20 lines",
    "summary": "summary of the big change",
    "file_paths": ["file.rs"],
    "hunk_refs": [{{ "file_path": "file.rs", "old_start": 1 }}],
    "key_changes": [],
    "risk": "low",
    "risk_reasons": ["trivial"],
    "finding_ids": [],
    "clearance_note": "Checked the changed lines and found them clear."
  }}],
  "files": [
    {{ "path": "file.rs", "status": "modified", "additions": 20, "deletions": 20 }}
  ],
  "findings": [],
  "quality": {{ "status": "full", "warnings": [] }}
}}"##
    );
    serde_json::from_str(&text).expect("big review json")
}

fn stored_run_at(dir: &Path, scope_key: &str) -> openfox_store::StoredRun {
    let db_path = dir.join(".openfox").join("openfox.sqlite");
    openfox_store::Store::open(&db_path)
        .expect("store opens")
        .get_run(scope_key)
        .expect("get run")
        .expect("run present")
}

#[test]
fn prep_committed_writes_dual_number_artifact() {
    let (dir, _base, _head) = make_repo();
    let out = run(&[
        "prep",
        "--repo",
        dir.to_str().expect("utf8 dir"),
        "--scope",
        "committed",
        "--base",
        "main",
        "--head",
        "HEAD",
    ]);
    assert_eq!(code(&out), 0, "prep failed: {}", stderr(&out));
    let path_text = stdout(&out).trim().to_owned();
    let artifact = fs::read_to_string(&path_text).expect("prep artifact readable");
    assert!(artifact.contains("=== PATCH ==="), "artifact:\n{artifact}");
    assert!(
        artifact.contains("file.rs [modified] +1/-1 | base line 1"),
        "artifact:\n{artifact}"
    );
    assert!(artifact.contains(" |+CHANGED"), "artifact:\n{artifact}");
    assert!(artifact.contains(" |-line2"), "artifact:\n{artifact}");
    // Ignored lockfile is inventoried, not hunked.
    assert!(artifact.contains("Cargo.lock"), "artifact:\n{artifact}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn show_missing_hunk_fails_hard_and_writes_nothing() {
    let (dir, base, head) = make_repo();
    let input = dir.join("agent.json");
    fs::write(&input, agent_output(&base, &head, "[]", "")).expect("agent output");
    let out = run(&[
        "show",
        input.to_str().expect("utf8 path"),
        "--repo",
        dir.to_str().expect("utf8 dir"),
    ]);
    assert_eq!(
        code(&out),
        4,
        "stdout={} stderr={}",
        stdout(&out),
        stderr(&out)
    );
    assert!(
        stderr(&out).contains("Missing hunks (1)"),
        "stderr: {}",
        stderr(&out)
    );
    assert!(
        stderr(&out).contains("filePath: \"file.rs\", oldStart: 1"),
        "stderr: {}",
        stderr(&out)
    );
    assert!(
        !dir.join(".openfox").join("openfox.sqlite").exists(),
        "store must not be created on coverage failure"
    );
    assert!(
        !dir.join(".openfox").join("review.html").exists(),
        "export must not be written on coverage failure"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn show_success_sanitizes_stores_and_exports_with_other_segment() {
    let (dir, base, head) = make_repo();
    let input = dir.join("agent.json");
    // Valid KC ref line 2 + bogus ref line 999 (dropped by sanitize).
    let extra = r##", { "file_path": "file.rs", "side": "additions", "start_line": 999, "end_line": 999 }"##;
    fs::write(
        &input,
        agent_output(
            &base,
            &head,
            r##"[{ "file_path": "file.rs", "old_start": 1 }]"##,
            extra,
        ),
    )
    .expect("agent output");
    let out = run(&[
        "--json",
        "show",
        input.to_str().expect("utf8 path"),
        "--repo",
        dir.to_str().expect("utf8 dir"),
    ]);
    assert_eq!(
        code(&out),
        0,
        "stdout={} stderr={}",
        stdout(&out),
        stderr(&out)
    );
    let json: serde_json::Value = serde_json::from_str(stdout(&out).trim()).expect("json outcome");
    assert_eq!(json["dropped_refs"], 1, "json: {json}");
    assert_eq!(json["synthetic_other"], true, "json: {json}");
    assert_eq!(json["segments"], 2, "json: {json}");

    let db = dir.join(".openfox").join("openfox.sqlite");
    assert!(db.exists() && fs::metadata(&db).expect("db meta").len() > 0);
    let html_path = dir.join(".openfox").join("review.html");
    let html = fs::read_to_string(&html_path).expect("export html");
    assert!(
        html.contains("Supporting segment"),
        "html missing synthetic segment"
    );
    assert!(html.contains("CHANGED"), "html missing diff code");
    // Literal \n in authored summary was unescaped to a real newline in
    // the stored/exported segment text (run-data JSON escapes it as \\n).
    assert!(
        html.contains("line1\\nline2 after unescape"),
        "unescaped summary not found in export"
    );

    // Serve smoke: export run is live behind the loopback server.
    let scope_key = json["scope_key"].as_str().expect("scope_key").to_owned();
    let mut child = spawn_serve(&dir);
    let startup = read_startup_lines(&mut child);
    assert_eq!(startup.len(), 3, "startup lines: {startup:?}");
    assert!(
        startup[1].starts_with("segments: ") && startup[1].contains("%3A"),
        "segments hint line: {}",
        startup[1]
    );
    assert!(
        startup[2].starts_with("api segments: ") && startup[2].ends_with("/segments"),
        "api segments hint line: {}",
        startup[2]
    );
    let url = startup[0].clone();
    let port = url
        .trim()
        .trim_end_matches('/')
        .rsplit(':')
        .next()
        .expect("port in url")
        .to_owned();
    let page = http_get(&port, "/");
    assert!(page.contains("200 OK"), "GET / response:\n{page}");
    assert!(page.contains("Change line2"), "GET / missing segment");
    let patch = http_get(&port, &format!("/api/runs/{scope_key}/diff.patch"));
    assert!(patch.contains("200 OK"), "diff.patch:\n{patch}");
    assert!(
        patch.contains("CHANGED"),
        "diff.patch missing code:\n{patch}"
    );
    let bad = http_post(
        &port,
        &format!("/api/runs/{scope_key}/viewer-state"),
        r#"{"checkedKeyChangeIds":["bogus-id"]}"#,
    );
    assert!(
        bad.contains("400"),
        "viewer-state bogus id must 400:\n{bad}"
    );
    child.kill().expect("kill serve");
    let _ = child.wait();
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn show_degrades_when_substantive_segment_only_clearance_note() {
    let (dir, base, head) = make_big_repo();
    let input = dir.join("agent.json");
    let big_output = format!(
        r##"{{
  "schema_version": "3",
  "review_id": "review_showbig1",
  "repository": {{ "owner": "", "name": "local", "id": 0 }},
  "pull_request": {{ "number": 0, "url": "" }},
  "base_sha": "{base}",
  "head_sha": "{head}",
  "generated_at": "2026-01-01T00:00:00Z",
  "summary": {{
    "title": "Show big test review",
    "prologue": {{ "outcome": "20 lines changed", "motivation": null, "root_cause": null, "diagram": null, "key_changes": [], "focus_areas": [], "complexity": null }},
    "risk_context": "larger change"
  }},
  "segments": [{{
    "id": "segment-1",
    "title": "Change 20 lines",
    "summary": "summary of the big change",
    "file_paths": ["file.rs"],
    "hunk_refs": [{{ "file_path": "file.rs", "old_start": 1 }}],
    "key_changes": [],
    "risk": "low",
    "risk_reasons": ["trivial"],
    "finding_ids": [],
    "clearance_note": "Checked the changed lines and found them clear."
  }}],
  "files": [
    {{ "path": "file.rs", "status": "modified", "additions": 20, "deletions": 20 }}
  ],
  "findings": [],
  "quality": {{ "status": "full", "warnings": [] }}
}}"##
    );
    fs::write(&input, big_output).expect("agent output");
    let out = run(&[
        "--json",
        "show",
        input.to_str().expect("utf8 path"),
        "--repo",
        dir.to_str().expect("utf8 dir"),
    ]);
    assert_eq!(
        code(&out),
        6,
        "stdout={} stderr={}",
        stdout(&out),
        stderr(&out)
    );
    let json: serde_json::Value = serde_json::from_str(stdout(&out).trim()).expect("json outcome");
    assert_eq!(json["status"], "degraded", "json: {json}");
    assert_eq!(json["code"], 6, "json: {json}");
    assert_eq!(json["error"], "degraded_quality", "json: {json}");
    assert_eq!(json["quality"]["status"], "degraded", "json: {json}");
    let warnings = json["quality"]["warnings"]
        .as_array()
        .expect("quality warnings array");
    assert!(
        warnings.iter().any(|warning| {
            warning
                .as_str()
                .is_some_and(|text| text.contains("segment-1") && text.contains("substantive"))
        }),
        "warnings: {warnings:?}"
    );
    assert_eq!(json["segments"], 1, "json: {json}");
    assert_eq!(json["dropped_refs"], 0, "json: {json}");
    assert_eq!(json["dropped_key_changes"], 0, "json: {json}");
    assert_eq!(json["synthetic_other"], false, "json: {json}");
    assert!(
        json["scope_key"]
            .as_str()
            .is_some_and(|key| !key.is_empty()),
        "json: {json}"
    );
    assert!(json["export"].is_string(), "json: {json}");
    assert!(json["store"].is_string(), "json: {json}");
    let db = dir.join(".openfox").join("openfox.sqlite");
    assert!(
        db.exists() && fs::metadata(&db).expect("db meta").len() > 0,
        "store written"
    );
    let html_path = dir.join(".openfox").join("review.html");
    assert!(html_path.exists(), "export still written on degraded");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn show_docs_only_big_segment_is_full() {
    let (dir, base, head) = make_churn_repo(&["README.md"], 20);
    let out = run_show_floor(
        &dir,
        &floor_agent_output(
            &base,
            &head,
            r##"["README.md"]"##,
            r##"[{ "file_path": "README.md", "old_start": 1 }]"##,
            r##"{ "path": "README.md", "status": "modified", "additions": 20, "deletions": 20 }"##,
            "[]",
        ),
    );
    assert_eq!(
        code(&out),
        0,
        "stdout={} stderr={}",
        stdout(&out),
        stderr(&out)
    );
    let json: serde_json::Value = serde_json::from_str(stdout(&out).trim()).expect("json outcome");
    assert_eq!(json["status"], "ok", "json: {json}");
    assert_eq!(json["error"], "success", "json: {json}");
    assert_eq!(json["segments"], 1, "json: {json}");
    assert_eq!(json["synthetic_other"], false, "json: {json}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn show_solo_exempt_docs_segment_stays_full() {
    // Not substantive (2 lines, 1 file): only the global warning could
    // degrade this review, and it must not fire for a solo exempt segment.
    let (dir, base, head) = make_churn_repo(&["README.md"], 1);
    let out = run_show_floor(
        &dir,
        &floor_agent_output(
            &base,
            &head,
            r##"["README.md"]"##,
            r##"[{ "file_path": "README.md", "old_start": 1 }]"##,
            r##"{ "path": "README.md", "status": "modified", "additions": 1, "deletions": 1 }"##,
            "[]",
        ),
    );
    assert_eq!(
        code(&out),
        0,
        "stdout={} stderr={}",
        stdout(&out),
        stderr(&out)
    );
    let json: serde_json::Value = serde_json::from_str(stdout(&out).trim()).expect("json outcome");
    assert_eq!(json["status"], "ok", "json: {json}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn show_mixed_docs_and_code_segment_degrades() {
    let (dir, base, head) = make_churn_repo(&["README.md", "file.rs"], 20);
    let out = run_show_floor(
        &dir,
        &floor_agent_output(
            &base,
            &head,
            r##"["README.md", "file.rs"]"##,
            r##"[{ "file_path": "README.md", "old_start": 1 }, { "file_path": "file.rs", "old_start": 1 }]"##,
            r##"{ "path": "README.md", "status": "modified", "additions": 20, "deletions": 20 }, { "path": "file.rs", "status": "modified", "additions": 20, "deletions": 20 }"##,
            "[]",
        ),
    );
    assert_eq!(
        code(&out),
        6,
        "stdout={} stderr={}",
        stdout(&out),
        stderr(&out)
    );
    let json: serde_json::Value = serde_json::from_str(stdout(&out).trim()).expect("json outcome");
    assert_eq!(json["quality"]["status"], "degraded", "json: {json}");
    let warnings = json["quality"]["warnings"].as_array().expect("warnings");
    assert!(
        warnings.iter().any(|warning| warning
            .as_str()
            .is_some_and(|text| text.contains("segment-1") && text.contains("substantive"))),
        "warnings: {warnings:?}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn show_toml_only_big_segment_degrades() {
    let (dir, base, head) = make_churn_repo(&["config.toml"], 20);
    let out = run_show_floor(
        &dir,
        &floor_agent_output(
            &base,
            &head,
            r##"["config.toml"]"##,
            r##"[{ "file_path": "config.toml", "old_start": 1 }]"##,
            r##"{ "path": "config.toml", "status": "modified", "additions": 20, "deletions": 20 }"##,
            "[]",
        ),
    );
    assert_eq!(
        code(&out),
        6,
        "stdout={} stderr={}",
        stdout(&out),
        stderr(&out)
    );
    let json: serde_json::Value = serde_json::from_str(stdout(&out).trim()).expect("json outcome");
    assert_eq!(json["quality"]["status"], "degraded", "json: {json}");
    let warnings = json["quality"]["warnings"].as_array().expect("warnings");
    assert!(
        warnings.iter().any(|warning| warning
            .as_str()
            .is_some_and(|text| text.contains("segment-1") && text.contains("substantive"))),
        "warnings: {warnings:?}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn show_blank_key_change_does_not_satisfy_floor() {
    let (dir, base, head) = make_big_repo();
    let out = run_show_floor(
        &dir,
        &floor_agent_output(
            &base,
            &head,
            r##"["file.rs"]"##,
            r##"[{ "file_path": "file.rs", "old_start": 1 }]"##,
            r##"{ "path": "file.rs", "status": "modified", "additions": 20, "deletions": 20 }"##,
            r##"[{ "content": "   ", "line_refs": [{ "file_path": "file.rs", "side": "additions", "start_line": 1, "end_line": 1 }] }]"##,
        ),
    );
    assert_eq!(
        code(&out),
        6,
        "stdout={} stderr={}",
        stdout(&out),
        stderr(&out)
    );
    let json: serde_json::Value = serde_json::from_str(stdout(&out).trim()).expect("json outcome");
    assert_eq!(json["quality"]["status"], "degraded", "json: {json}");
    assert_eq!(
        json["dropped_key_changes"], 0,
        "blank KC with a valid ref survives sanitize: {json}"
    );
    let warnings = json["quality"]["warnings"].as_array().expect("warnings");
    assert!(
        warnings.iter().any(|warning| warning
            .as_str()
            .is_some_and(|text| text.contains("segment-1") && text.contains("substantive"))),
        "warnings: {warnings:?}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn show_names_dropped_bogus_ref_with_reason_and_valid_ranges() {
    let (dir, base, head) = make_repo();
    let input = dir.join("agent.json");
    let extra = r##", { "file_path": "file.rs", "side": "additions", "start_line": 999, "end_line": 999 }"##;
    fs::write(
        &input,
        agent_output(
            &base,
            &head,
            r##"[{ "file_path": "file.rs", "old_start": 1 }]"##,
            extra,
        ),
    )
    .expect("agent output");
    let human_out = run(&[
        "show",
        input.to_str().expect("utf8 path"),
        "--repo",
        dir.to_str().expect("utf8 dir"),
    ]);
    assert_eq!(
        code(&human_out),
        0,
        "stdout={} stderr={}",
        stdout(&human_out),
        stderr(&human_out)
    );
    let human_text = stdout(&human_out);
    let mut human_lines = human_text.lines();
    let line0 = human_lines.next().expect("human line 0");
    assert!(
        line0.starts_with("show ")
            && line0.contains(" segments=2 dropped_refs=1 dropped_key_changes=0 ")
            && line0.contains(" synthetic_other=true export=")
            && !line0.contains("dropped_ref "),
        "human line 0 must be unchanged pre-F2 format: {line0}"
    );
    assert_eq!(
        human_lines.next(),
        Some(
            "dropped_ref segment=segment-1 file=file.rs side=additions 999-999 \
             reason=out_of_hunk valid=1-3"
        ),
        "human detail line: {human_text}"
    );
    assert!(
        !human_text.contains("Is CHANGED the right replacement?"),
        "key-change content must stay out of human lines: {human_text}"
    );
    let out = run(&[
        "--json",
        "show",
        input.to_str().expect("utf8 path"),
        "--repo",
        dir.to_str().expect("utf8 dir"),
    ]);
    assert_eq!(
        code(&out),
        0,
        "stdout={} stderr={}",
        stdout(&out),
        stderr(&out)
    );
    let json: serde_json::Value = serde_json::from_str(stdout(&out).trim()).expect("json outcome");
    assert_eq!(json["dropped_refs"], 1, "json: {json}");
    let details = json["dropped_ref_details"]
        .as_array()
        .expect("dropped_ref_details array");
    assert_eq!(details.len(), 1, "json: {json}");
    let detail = &details[0];
    assert_eq!(detail["segment_id"], "segment-1", "detail: {detail}");
    assert_eq!(
        detail["key_change"], "Is CHANGED the right replacement?",
        "detail: {detail}"
    );
    assert_eq!(detail["file_path"], "file.rs", "detail: {detail}");
    assert_eq!(detail["side"], "additions", "detail: {detail}");
    assert_eq!(detail["start_line"], 999, "detail: {detail}");
    assert_eq!(detail["end_line"], 999, "detail: {detail}");
    assert_eq!(detail["reason"], "out_of_hunk", "detail: {detail}");
    assert_eq!(
        detail["valid_ranges"],
        serde_json::json!(["1-3"]),
        "detail: {detail}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn show_names_duplicate_valid_ref_as_duplicate() {
    let (dir, base, head) = make_repo();
    let input = dir.join("agent.json");
    let extra =
        r##", { "file_path": "file.rs", "side": "additions", "start_line": 2, "end_line": 2 }"##;
    fs::write(
        &input,
        agent_output(
            &base,
            &head,
            r##"[{ "file_path": "file.rs", "old_start": 1 }]"##,
            extra,
        ),
    )
    .expect("agent output");
    let out = run(&[
        "--json",
        "show",
        input.to_str().expect("utf8 path"),
        "--repo",
        dir.to_str().expect("utf8 dir"),
    ]);
    assert_eq!(
        code(&out),
        0,
        "stdout={} stderr={}",
        stdout(&out),
        stderr(&out)
    );
    let json: serde_json::Value = serde_json::from_str(stdout(&out).trim()).expect("json outcome");
    assert_eq!(json["dropped_refs"], 1, "json: {json}");
    let details = json["dropped_ref_details"]
        .as_array()
        .expect("dropped_ref_details array");
    assert_eq!(details.len(), 1, "json: {json}");
    let detail = &details[0];
    assert_eq!(detail["segment_id"], "segment-1", "detail: {detail}");
    assert_eq!(detail["file_path"], "file.rs", "detail: {detail}");
    assert_eq!(detail["side"], "additions", "detail: {detail}");
    assert_eq!(detail["start_line"], 2, "detail: {detail}");
    assert_eq!(detail["end_line"], 2, "detail: {detail}");
    assert_eq!(detail["reason"], "duplicate", "detail: {detail}");
    assert_eq!(
        detail["valid_ranges"],
        serde_json::json!(["1-3"]),
        "detail: {detail}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn show_sole_bogus_ref_substantive_segment_exits_6_with_detail() {
    let (dir, base, head) = make_big_repo();
    let input = dir.join("agent.json");
    let big_output = format!(
        r##"{{
  "schema_version": "3",
  "review_id": "review_showbigbogus1",
  "repository": {{ "owner": "", "name": "local", "id": 0 }},
  "pull_request": {{ "number": 0, "url": "" }},
  "base_sha": "{base}",
  "head_sha": "{head}",
  "generated_at": "2026-01-01T00:00:00Z",
  "summary": {{
    "title": "Show big bogus test review",
    "prologue": {{ "outcome": "20 lines changed", "motivation": null, "root_cause": null, "diagram": null, "key_changes": [], "focus_areas": [], "complexity": null }},
    "risk_context": "larger change"
  }},
  "segments": [{{
    "id": "segment-1",
    "title": "Change 20 lines",
    "summary": "summary of the big change",
    "file_paths": ["file.rs"],
    "hunk_refs": [{{ "file_path": "file.rs", "old_start": 1 }}],
    "key_changes": [{{
      "content": "Is the big change right?",
      "line_refs": [
        {{ "file_path": "file.rs", "side": "additions", "start_line": 999, "end_line": 999 }}
      ]
    }}],
    "risk": "low",
    "risk_reasons": ["trivial"],
    "finding_ids": []
  }}],
  "files": [
    {{ "path": "file.rs", "status": "modified", "additions": 20, "deletions": 20 }}
  ],
  "findings": [],
  "quality": {{ "status": "full", "warnings": [] }}
}}"##
    );
    fs::write(&input, big_output).expect("agent output");
    let human_out = run(&[
        "show",
        input.to_str().expect("utf8 path"),
        "--repo",
        dir.to_str().expect("utf8 dir"),
    ]);
    assert_eq!(
        code(&human_out),
        6,
        "stdout={} stderr={}",
        stdout(&human_out),
        stderr(&human_out)
    );
    let human_text = stdout(&human_out);
    let mut human_lines = human_text.lines();
    let line0 = human_lines.next().expect("human line 0");
    assert!(
        line0.starts_with("show ")
            && line0.contains(" segments=1 dropped_refs=1 dropped_key_changes=1 export=")
            && !line0.contains("synthetic_other")
            && !line0.contains("dropped_ref "),
        "human line 0 must be unchanged pre-F2 exit-6 format: {line0}"
    );
    let line1 = human_lines.next().expect("human detail line");
    assert!(
        line1.starts_with(
            "dropped_ref segment=segment-1 file=file.rs side=additions 999-999 \
             reason=out_of_hunk valid=1-"
        ),
        "human detail line: {line1}"
    );
    assert!(
        !human_text.contains("Is the big change right?"),
        "key-change content must stay out of human lines: {human_text}"
    );
    assert!(
        dir.join(".openfox").join("openfox.sqlite").exists(),
        "store written on degraded"
    );
    assert!(
        dir.join(".openfox").join("review.html").exists(),
        "export written on degraded"
    );
    let out = run(&[
        "--json",
        "show",
        input.to_str().expect("utf8 path"),
        "--repo",
        dir.to_str().expect("utf8 dir"),
    ]);
    assert_eq!(
        code(&out),
        6,
        "stdout={} stderr={}",
        stdout(&out),
        stderr(&out)
    );
    let json: serde_json::Value = serde_json::from_str(stdout(&out).trim()).expect("json outcome");
    assert_eq!(json["status"], "degraded", "json: {json}");
    assert_eq!(json["dropped_refs"], 1, "json: {json}");
    assert_eq!(json["dropped_key_changes"], 1, "json: {json}");
    let details = json["dropped_ref_details"]
        .as_array()
        .expect("dropped_ref_details array");
    assert_eq!(details.len(), 1, "json: {json}");
    let detail = &details[0];
    assert_eq!(detail["segment_id"], "segment-1", "detail: {detail}");
    assert_eq!(
        detail["key_change"], "Is the big change right?",
        "detail: {detail}"
    );
    assert_eq!(detail["file_path"], "file.rs", "detail: {detail}");
    assert_eq!(detail["side"], "additions", "detail: {detail}");
    assert_eq!(detail["start_line"], 999, "detail: {detail}");
    assert_eq!(detail["end_line"], 999, "detail: {detail}");
    assert_eq!(detail["reason"], "out_of_hunk", "detail: {detail}");
    let valid_ranges = detail["valid_ranges"]
        .as_array()
        .expect("valid_ranges array");
    assert!(
        valid_ranges.len() == 1
            && valid_ranges[0]
                .as_str()
                .is_some_and(|range| range.starts_with("1-")),
        "detail: {detail}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn show_overwrites_authored_file_counts_from_snapshot() {
    let (dir, base, head) = make_repo();
    let input = dir.join("agent.json");
    let authored = agent_output(
        &base,
        &head,
        r##"[{ "file_path": "file.rs", "old_start": 1 }]"##,
        "",
    )
    .replace("\"additions\": 1", "\"additions\": 999");
    fs::write(&input, authored).expect("agent output");
    let out = run(&[
        "show",
        input.to_str().expect("utf8 path"),
        "--repo",
        dir.to_str().expect("utf8 dir"),
    ]);
    assert_eq!(
        code(&out),
        0,
        "stdout={} stderr={}",
        stdout(&out),
        stderr(&out)
    );
    let html = fs::read_to_string(dir.join(".openfox").join("review.html")).expect("export html");
    let start = html.find("id=\"run-data\"").expect("run-data block");
    let end = html[start..].find("</script>").expect("run-data end") + start;
    let data: serde_json::Value =
        serde_json::from_str(html[start..end].trim_start_matches(|c| c != '{'))
            .expect("run-data json");
    let file_rs = data["files"]
        .as_array()
        .expect("files array")
        .iter()
        .find(|f| f["path"] == "file.rs")
        .expect("file.rs entry");
    assert_eq!(file_rs["additions"], 1, "snapshot additions win: {file_rs}");
    assert_eq!(file_rs["deletions"], 1, "snapshot deletions win: {file_rs}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn show_finding_on_real_file_omitted_from_authored_files_passes() {
    let (dir, base, head) = make_repo();
    let input = dir.join("agent.json");
    let mut value: serde_json::Value = serde_json::from_str(&agent_output(
        &base,
        &head,
        r##"[{ "file_path": "file.rs", "old_start": 1 }]"##,
        "",
    ))
    .expect("agent output json");
    value["files"] = serde_json::json!([]);
    value["findings"] = serde_json::json!([{
        "id": "finding_unlisted",
        "severity": "warning",
        "title": "Changed line needs review",
        "body": "The changed line is under-reviewed.",
        "file_path": "file.rs",
        "start_line": 2,
        "end_line": 2,
        "side": "RIGHT",
        "confidence": 0.9,
        "evidence": ["CHANGED"]
    }]);
    value["segments"][0]["finding_ids"] = serde_json::json!(["finding_unlisted"]);
    fs::write(&input, value.to_string()).expect("agent output");
    let out = run(&[
        "show",
        input.to_str().expect("utf8 path"),
        "--repo",
        dir.to_str().expect("utf8 dir"),
    ]);
    assert_eq!(
        code(&out),
        0,
        "stdout={} stderr={}",
        stdout(&out),
        stderr(&out)
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn show_same_review_id_different_findings_collides_and_preserves_prior() {
    let (dir, base, head) = make_repo();
    let first = review_value_with_findings(
        &base,
        &head,
        "review_collision1",
        serde_json::json!([finding_value("finding_a", "First finding title")]),
    );
    let out1 = run_show_floor(&dir, &first.to_string());
    assert_eq!(
        code(&out1),
        0,
        "stdout={} stderr={}",
        stdout(&out1),
        stderr(&out1)
    );
    let json1: serde_json::Value =
        serde_json::from_str(stdout(&out1).trim()).expect("json outcome");
    let scope_key = json1["scope_key"].as_str().expect("scope_key").to_owned();
    let html_path = dir.join(".openfox").join("review.html");
    let html_before = fs::read(&html_path).expect("export html");
    let stored_before = stored_run_at(&dir, &scope_key);

    let second = review_value_with_findings(
        &base,
        &head,
        "review_collision1",
        serde_json::json!([finding_value("finding_a", "Second finding title")]),
    );
    let out2 = run_show_floor(&dir, &second.to_string());
    assert_eq!(
        code(&out2),
        4,
        "stdout={} stderr={}",
        stdout(&out2),
        stderr(&out2)
    );
    let json: serde_json::Value = serde_json::from_str(stdout(&out2).trim()).expect("json error");
    assert_eq!(json["code"], 4, "json: {json}");
    assert_eq!(json["error"], "schema", "json: {json}");
    let message = json["message"].as_str().expect("error message");
    assert!(
        message.contains("review_id collision"),
        "message: {message}"
    );
    assert!(message.contains("review_collision1"), "message: {message}");
    assert!(
        message.contains("regenerate review_id from scope+stamp and re-show; prior run untouched"),
        "message: {message}"
    );
    assert_eq!(
        fs::read(&html_path).expect("export html after collision"),
        html_before,
        "prior HTML bytes must be unchanged on collision"
    );
    assert_eq!(
        stored_run_at(&dir, &scope_key),
        stored_before,
        "prior DB row must be unchanged on collision"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn show_same_review_id_generated_at_only_diff_passes() {
    let (dir, base, head) = make_repo();
    let first = review_value_with_findings(&base, &head, "review_genonly1", serde_json::json!([]));
    let out1 = run_show_floor(&dir, &first.to_string());
    assert_eq!(
        code(&out1),
        0,
        "stdout={} stderr={}",
        stdout(&out1),
        stderr(&out1)
    );
    let mut second = first.clone();
    second["generated_at"] = serde_json::json!("2026-01-02T00:00:00Z");
    let out2 = run_show_floor(&dir, &second.to_string());
    assert_eq!(
        code(&out2),
        0,
        "stdout={} stderr={}",
        stdout(&out2),
        stderr(&out2)
    );
    let json: serde_json::Value = serde_json::from_str(stdout(&out2).trim()).expect("json outcome");
    assert_eq!(json["status"], "ok", "json: {json}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn show_same_review_id_warnings_only_diff_passes() {
    let (dir, base, head) = make_repo();
    let first = review_value_with_findings(&base, &head, "review_warnonly1", serde_json::json!([]));
    let out1 = run_show_floor(&dir, &first.to_string());
    assert_eq!(
        code(&out1),
        0,
        "stdout={} stderr={}",
        stdout(&out1),
        stderr(&out1)
    );
    let mut second = first.clone();
    second["quality"]["warnings"] = serde_json::json!(["advisory only"]);
    let out2 = run_show_floor(&dir, &second.to_string());
    assert_eq!(
        code(&out2),
        0,
        "stdout={} stderr={}",
        stdout(&out2),
        stderr(&out2)
    );
    let json: serde_json::Value = serde_json::from_str(stdout(&out2).trim()).expect("json outcome");
    assert_eq!(json["status"], "ok", "json: {json}");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn show_same_review_id_summary_only_diff_collides() {
    let (dir, base, head) = make_repo();
    let first =
        review_value_with_findings(&base, &head, "review_summaryonly1", serde_json::json!([]));
    let out1 = run_show_floor(&dir, &first.to_string());
    assert_eq!(
        code(&out1),
        0,
        "stdout={} stderr={}",
        stdout(&out1),
        stderr(&out1)
    );
    let mut second = first.clone();
    second["summary"]["title"] = serde_json::json!("Different summary title");
    let out2 = run_show_floor(&dir, &second.to_string());
    assert_eq!(
        code(&out2),
        4,
        "stdout={} stderr={}",
        stdout(&out2),
        stderr(&out2)
    );
    let json: serde_json::Value = serde_json::from_str(stdout(&out2).trim()).expect("json error");
    assert_eq!(json["code"], 4, "json: {json}");
    let message = json["message"].as_str().expect("error message");
    assert!(
        message.contains("review_id collision"),
        "message: {message}"
    );
    assert!(
        message.contains("review_summaryonly1"),
        "message: {message}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn show_identical_reshow_passes_with_prior_finding_ids() {
    let (dir, base, head) = make_repo();
    let text = review_value_with_findings(
        &base,
        &head,
        "review_identical1",
        serde_json::json!([finding_value("finding_a", "First finding title")]),
    )
    .to_string();
    let out1 = run_show_floor(&dir, &text);
    assert_eq!(
        code(&out1),
        0,
        "stdout={} stderr={}",
        stdout(&out1),
        stderr(&out1)
    );
    let json1: serde_json::Value =
        serde_json::from_str(stdout(&out1).trim()).expect("json outcome");
    assert!(
        json1.get("prior_finding_ids").is_none(),
        "first show must omit prior_finding_ids: {json1}"
    );
    let out2 = run_show_floor(&dir, &text);
    assert_eq!(
        code(&out2),
        0,
        "stdout={} stderr={}",
        stdout(&out2),
        stderr(&out2)
    );
    let json2: serde_json::Value =
        serde_json::from_str(stdout(&out2).trim()).expect("json outcome");
    assert_eq!(
        json2["prior_finding_ids"],
        serde_json::json!([{
            "id": "finding_a",
            "title": "First finding title",
            "file_path": "file.rs"
        }]),
        "json: {json2}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn show_prior_finding_ids_absent_first_present_second_success() {
    let (dir, base, head) = make_repo();
    let first = review_value_with_findings(
        &base,
        &head,
        "review_priorok1",
        serde_json::json!([
            finding_value("finding_b", "Beta finding title"),
            finding_value("finding_a", "Alpha finding title")
        ]),
    );
    let out1 = run_show_floor(&dir, &first.to_string());
    assert_eq!(
        code(&out1),
        0,
        "stdout={} stderr={}",
        stdout(&out1),
        stderr(&out1)
    );
    let json1: serde_json::Value =
        serde_json::from_str(stdout(&out1).trim()).expect("json outcome");
    assert!(
        json1.get("prior_finding_ids").is_none(),
        "first show must omit prior_finding_ids: {json1}"
    );
    let mut second = first.clone();
    second["review_id"] = serde_json::json!("review_priorok2");
    let out2 = run_show_floor(&dir, &second.to_string());
    assert_eq!(
        code(&out2),
        0,
        "stdout={} stderr={}",
        stdout(&out2),
        stderr(&out2)
    );
    let json2: serde_json::Value =
        serde_json::from_str(stdout(&out2).trim()).expect("json outcome");
    assert_eq!(json2["status"], "ok", "json: {json2}");
    assert_eq!(
        json2["prior_finding_ids"],
        serde_json::json!([
            {
                "id": "finding_a",
                "title": "Alpha finding title",
                "file_path": "file.rs"
            },
            {
                "id": "finding_b",
                "title": "Beta finding title",
                "file_path": "file.rs"
            }
        ]),
        "json: {json2}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn show_prior_finding_ids_absent_first_present_second_degraded() {
    let (dir, base, head) = make_big_repo();
    let mut first = big_review_value(&base, &head, "review_priorbig1");
    first["findings"] = serde_json::json!([finding_value("finding_a", "Big finding title")]);
    first["segments"][0]["finding_ids"] = serde_json::json!(["finding_a"]);
    let out1 = run_show_floor(&dir, &first.to_string());
    assert_eq!(
        code(&out1),
        0,
        "stdout={} stderr={}",
        stdout(&out1),
        stderr(&out1)
    );
    let json1: serde_json::Value =
        serde_json::from_str(stdout(&out1).trim()).expect("json outcome");
    assert!(
        json1.get("prior_finding_ids").is_none(),
        "first show must omit prior_finding_ids: {json1}"
    );
    let second = big_review_value(&base, &head, "review_priorbig2");
    let out2 = run_show_floor(&dir, &second.to_string());
    assert_eq!(
        code(&out2),
        6,
        "stdout={} stderr={}",
        stdout(&out2),
        stderr(&out2)
    );
    let json2: serde_json::Value =
        serde_json::from_str(stdout(&out2).trim()).expect("json outcome");
    assert_eq!(json2["status"], "degraded", "json: {json2}");
    assert_eq!(
        json2["prior_finding_ids"],
        serde_json::json!([{
            "id": "finding_a",
            "title": "Big finding title",
            "file_path": "file.rs"
        }]),
        "json: {json2}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn show_corrupt_prior_review_json_exits_4() {
    let (dir, base, head) = make_repo();
    let text = review_value_with_findings(
        &base,
        &head,
        "review_corrupt1",
        serde_json::json!([finding_value("finding_a", "First finding title")]),
    )
    .to_string();
    let out1 = run_show_floor(&dir, &text);
    assert_eq!(
        code(&out1),
        0,
        "stdout={} stderr={}",
        stdout(&out1),
        stderr(&out1)
    );
    let json1: serde_json::Value =
        serde_json::from_str(stdout(&out1).trim()).expect("json outcome");
    let scope_key = json1["scope_key"].as_str().expect("scope_key").to_owned();
    let html_path = dir.join(".openfox").join("review.html");
    let html_before = fs::read(&html_path).expect("export html");

    let db_path = dir.join(".openfox").join("openfox.sqlite");
    let store = openfox_store::Store::open(&db_path).expect("store opens");
    let stored = store
        .get_run(&scope_key)
        .expect("get run")
        .expect("run present");
    let mut run = stored.run.clone();
    run.review_json = "{ not json".to_owned();
    store
        .insert_run(&run, &stored.segments)
        .expect("rewrite run with corrupt review_json");

    let out2 = run_show_floor(&dir, &text);
    assert_eq!(
        code(&out2),
        4,
        "stdout={} stderr={}",
        stdout(&out2),
        stderr(&out2)
    );
    let json: serde_json::Value = serde_json::from_str(stdout(&out2).trim()).expect("json error");
    assert_eq!(json["code"], 4, "json: {json}");
    let message = json["message"].as_str().expect("error message");
    assert!(
        message.contains("prior stored review_json is unparseable"),
        "message: {message}"
    );
    assert_eq!(
        fs::read(&html_path).expect("export html after corrupt prior"),
        html_before,
        "prior HTML bytes must be unchanged when prior is corrupt"
    );
    assert_eq!(
        stored_run_at(&dir, &scope_key).run.review_json,
        "{ not json",
        "corrupt prior row must be untouched by the failed show"
    );
    let _ = fs::remove_dir_all(&dir);
}

fn spawn_serve(dir: &Path) -> Child {
    Command::new(env!("CARGO_BIN_EXE_openfox"))
        .args([
            "serve",
            "--repo",
            dir.to_str().expect("utf8 dir"),
            "--port",
            "0",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("serve spawns")
}

fn read_startup_lines(child: &mut Child) -> Vec<String> {
    // Startup lines arrive in one write; read the URL line plus the hint
    // lines (two segments hints, or one no-runs line) without blocking
    // for a further line the server never sends.
    let stdout = child.stdout.take().expect("serve stdout");
    let mut reader = BufReader::new(stdout);
    let mut lines = Vec::new();
    let mut line = String::new();
    reader.read_line(&mut line).expect("url line");
    lines.push(line.trim().to_owned());
    line.clear();
    reader.read_line(&mut line).expect("second startup line");
    lines.push(line.trim().to_owned());
    if lines[1].starts_with("segments: ") {
        line.clear();
        reader.read_line(&mut line).expect("third startup line");
        lines.push(line.trim().to_owned());
    }
    lines
}

fn http_exchange(port: &str, request: &str) -> String {
    let mut stream = TcpStream::connect(format!("127.0.0.1:{port}")).expect("connect serve");
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(10)))
        .expect("timeout");
    stream.write_all(request.as_bytes()).expect("write request");
    let mut response = String::new();
    stream.read_to_string(&mut response).expect("read response");
    response
}

fn http_get(port: &str, path: &str) -> String {
    http_exchange(
        port,
        &format!("GET {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n"),
    )
}

fn http_post(port: &str, path: &str, body: &str) -> String {
    http_exchange(
        port,
        &format!(
            "POST {path} HTTP/1.1\r\nHost: localhost\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        ),
    )
}

#[cfg(unix)]
#[test]
fn show_host_html_publishes_export_and_reports_url() {
    use std::os::unix::fs::PermissionsExt;
    let (dir, base, head) = make_repo();
    let input = dir.join("agent.json");
    fs::write(
        &input,
        agent_output(
            &base,
            &head,
            r##"[{ "file_path": "file.rs", "old_start": 1 }]"##,
            "",
        ),
    )
    .expect("agent output");

    let fake_root = std::env::temp_dir().join(format!(
        "openfox-show-test-{}-host-fake-surge",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&fake_root);
    let bin_dir = fake_root.join("bin");
    fs::create_dir_all(&bin_dir).expect("fake surge bin dir");
    let args_file = fake_root.join("args.txt");
    let index_file = fake_root.join("index.html");
    let surge_bin = bin_dir.join("surge");
    fs::write(
        &surge_bin,
        r##"#!/bin/sh
printf '%s\n' "$@" >> "$FAKE_SURGE_ARGS"
cp "$1/index.html" "$FAKE_SURGE_INDEX"
echo "   Success! - Published to $2"
"##,
    )
    .expect("fake surge script");
    fs::set_permissions(&surge_bin, fs::Permissions::from_mode(0o755))
        .expect("fake surge executable");
    let path_env = format!(
        "{}:{}",
        bin_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );

    let out = Command::new(env!("CARGO_BIN_EXE_openfox"))
        .args([
            "--json",
            "show",
            input.to_str().expect("utf8 path"),
            "--repo",
            dir.to_str().expect("utf8 dir"),
            "--host-html",
            "my-show.surge.sh",
        ])
        .env("PATH", &path_env)
        .env("FAKE_SURGE_ARGS", &args_file)
        .env("FAKE_SURGE_INDEX", &index_file)
        .output()
        .expect("openfox binary runs");
    assert_eq!(
        code(&out),
        0,
        "stdout={} stderr={}",
        stdout(&out),
        stderr(&out)
    );
    let json: serde_json::Value = serde_json::from_str(stdout(&out).trim()).expect("json outcome");
    assert_eq!(json["host_url"], "https://my-show.surge.sh", "json: {json}");

    let args_text = fs::read_to_string(&args_file).expect("fake surge args recorded");
    let recorded: Vec<&str> = args_text.lines().collect();
    assert_eq!(recorded.len(), 2, "surge args: {recorded:?}");
    assert_eq!(recorded[1], "my-show.surge.sh");
    let export = dir.join(".openfox").join("review.html");
    assert_eq!(
        fs::read(&index_file).expect("staged index.html recorded"),
        fs::read(&export).expect("exported html")
    );
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&fake_root);
}

#[test]
fn serve_theme_from_config_and_invalid_fails_fast_and_500s() {
    let (dir, base, head) = make_repo();
    let input = dir.join("agent.json");
    fs::write(
        &input,
        agent_output(
            &base,
            &head,
            r##"[{ "file_path": "file.rs", "old_start": 1 }]"##,
            "",
        ),
    )
    .expect("agent output");
    let out = run(&[
        "--json",
        "show",
        input.to_str().expect("utf8 path"),
        "--repo",
        dir.to_str().expect("utf8 dir"),
    ]);
    assert_eq!(
        code(&out),
        0,
        "stdout={} stderr={}",
        stdout(&out),
        stderr(&out)
    );
    let json: serde_json::Value = serde_json::from_str(stdout(&out).trim()).expect("json outcome");
    let scope_key = json["scope_key"].as_str().expect("scope_key").to_owned();

    let cfg = dir.join(".openfox").join("config.toml");
    let write_cfg = |text: &str| fs::write(&cfg, text).expect("theme config");
    fn port_of(url_line: &str) -> String {
        url_line
            .trim()
            .trim_end_matches('/')
            .rsplit(':')
            .next()
            .expect("port in url")
            .to_owned()
    }

    // v1 config: the HTML route renders the TUI template.
    write_cfg("[theme]\nversion = \"v1\"\n");
    let mut child = spawn_serve(&dir);
    let startup = read_startup_lines(&mut child);
    let port = port_of(&startup[0]);
    let page = http_get(&port, "/");
    assert!(page.contains("200 OK"), "GET / response:\n{page}");
    assert!(
        page.contains("id=\"tabs\""),
        "v1 chrome from config:\n{page}"
    );
    child.kill().expect("kill serve");
    let _ = child.wait();

    // Invalid config: startup fails fast (exit 2), never binds.
    write_cfg("[theme]\nversion = \"v9\"\n");
    let out = run(&[
        "--json",
        "serve",
        "--repo",
        dir.to_str().expect("utf8 dir"),
        "--port",
        "0",
    ]);
    assert_eq!(code(&out), 2, "stderr: {}", stderr(&out));
    assert!(
        stderr(&out).contains("unknown theme version 'v9'"),
        "stderr: {}",
        stderr(&out)
    );
    let refusal: serde_json::Value =
        serde_json::from_str(stdout(&out).trim()).expect("json refusal outcome");
    assert_eq!(refusal["status"], "error", "json: {refusal}");
    assert_eq!(refusal["code"], 2, "json: {refusal}");

    // Live edit to invalid while running: HTML route 500s, API still 200.
    write_cfg("[theme]\nversion = \"v1\"\n");
    let mut child = spawn_serve(&dir);
    let startup = read_startup_lines(&mut child);
    let port = port_of(&startup[0]);
    write_cfg("[theme]\nversion = \"v9\"\n");
    let page = http_get(&port, "/");
    assert!(page.contains("500"), "live-invalid HTML route:\n{page}");
    let api = http_get(&port, &format!("/api/runs/{scope_key}/segments"));
    assert!(api.contains("200 OK"), "segments API unaffected:\n{api}");
    child.kill().expect("kill serve");
    let _ = child.wait();

    // show with invalid theme config exits 2 before storing/exporting.
    let out = run(&[
        "--json",
        "show",
        input.to_str().expect("utf8 path"),
        "--repo",
        dir.to_str().expect("utf8 dir"),
    ]);
    assert_eq!(code(&out), 2, "stderr: {}", stderr(&out));
    let _ = fs::remove_dir_all(&dir);
}
