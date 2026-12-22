//! Binary-level tests for real `deploy publish` / `deploy teardown`
//! (Todo 21). Hermetic: `--registry-file` FileStore seam, fake surge
//! executable recording argv + token presence as boolean only, and
//! the committed valid-review fixture (example/project id 123, PR 42).
// allow: SIZE_OK — single shared hermetic harness (fake surge + seeded registry) for all deploy CLI cases

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const SENTINEL: &str = "sentinel-token-value-for-test";
const HEAD_SHA: &str = "2222222222222222222222222222222222222222";
const DEPLOYMENT_ID: &str = "0123456789abcdef0123456789abcdef";
const DOMAIN: &str = "pr-42-0123456789abcdef0123456789abcdef.surge.sh";

fn temp_dir(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "openfox-deploy-test-{}-{name}-{}",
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

fn fake_surge(dir: &Path) -> (PathBuf, PathBuf) {
    let marker = dir.join("surge-marker.txt");
    let script = format!(
        "#!/bin/sh\nfor a in \"$@\"; do printf '%s\\n' \"$a\" >> \"{}\"; done\n\
         if [ -n \"${{SURGE_TOKEN:-}}\" ]; then echo token-present >> \"{}\"; \
         else echo token-absent >> \"{}\"; fi\nexit 0\n",
        marker.display(),
        marker.display(),
        marker.display()
    );
    let exe = dir.join("surge");
    fs::write(&exe, script).expect("write fake surge");
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).expect("chmod fake surge");
    (exe, marker)
}

fn seed_registry(dir: &Path) -> PathBuf {
    let path = dir.join("registry.json");
    fs::write(
        &path,
        format!(
            "[{{\"repository_id\":123,\"pr_number\":42,\"review_id\":\"review_2873449c0ed7dde9\",\
             \"head_sha\":\"{HEAD_SHA}\",\"domain\":\"{DOMAIN}\",\"deployment_id\":\"{DEPLOYMENT_ID}\",\
             \"status\":\"active\",\"created_at\":\"2026-01-01T00:00:00Z\",\
             \"updated_at\":\"2026-01-01T00:00:00Z\"}}]\n"
        ),
    )
    .expect("write registry");
    path
}

fn run(args: &[String], cwd: &Path, home: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_openfox"))
        .args(args)
        .current_dir(cwd)
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("OPENFOX_USER_CONFIG")
        .env_remove("GITHUB_TOKEN")
        .env_remove("SURGE_TOKEN")
        .env("OPENFOX_SURGE_BASE_DOMAIN", "previews.example.com")
        .output()
        .expect("openfox binary runs")
}

fn s(args: &[&str]) -> Vec<String> {
    args.iter().map(|a| (*a).to_owned()).collect()
}

fn publish_args(html: &Path, registry: &Path, surge: &Path, extra: &[&str]) -> Vec<String> {
    let fixture = fixture_review();
    let mut out = s(&[
        "deploy",
        "publish",
        "--input",
        html.to_str().expect("utf8"),
        "--review",
        fixture.to_str().expect("utf8"),
        "--repo",
        "example/project",
        "--pr",
        "42",
        "--registry-file",
        registry.to_str().expect("utf8"),
        "--surge-executable",
        surge.to_str().expect("utf8"),
    ]);
    out.extend(extra.iter().map(|e| (*e).to_owned()));
    out
}

fn teardown_args(registry: &Path, surge: &Path, extra: &[&str]) -> Vec<String> {
    let mut out = s(&[
        "deploy",
        "teardown",
        "--repo",
        "example/project",
        "--pr",
        "42",
        "--deployment-id",
        DEPLOYMENT_ID,
        "--domain",
        DOMAIN,
        "--registry-file",
        registry.to_str().expect("utf8"),
        "--surge-executable",
        surge.to_str().expect("utf8"),
    ]);
    out.extend(extra.iter().map(|e| (*e).to_owned()));
    out
}

fn html_file(dir: &Path) -> PathBuf {
    let path = dir.join("review.html");
    fs::write(&path, "<!doctype html><html><body>review</body></html>\n").expect("write html");
    path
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
fn publish_dry_run_prints_plan_without_mutation_or_token() {
    let dir = temp_dir("pub-dry");
    let home = temp_dir("pub-dry-home");
    let html = html_file(&dir);
    let registry = dir.join("registry.json");
    let (surge, marker) = fake_surge(&dir);
    let mut args = publish_args(&html, &registry, &surge, &["--dry-run"]);
    // Sentinel planted in env: must never reach stdout/stderr.
    let output = Command::new(env!("CARGO_BIN_EXE_openfox"))
        .args(&args)
        .current_dir(&dir)
        .env("HOME", &home)
        .env("SURGE_TOKEN", SENTINEL)
        .env("OPENFOX_SURGE_BASE_DOMAIN", "previews.example.com")
        .env_remove("GITHUB_TOKEN")
        .output()
        .expect("openfox binary runs");
    args.clear();
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let out = stdout(&output);
    assert!(out.contains("dry-run"), "plan on stdout: {out}");
    assert!(out.contains("pr-42-"), "minted domain in plan: {out}");
    assert!(
        out.contains("-project.previews.example.com"),
        "domain ends with repo name + base domain: {out}"
    );
    assert!(out.contains("generation: 1"), "generation 1: {out}");
    assert!(!out.contains(SENTINEL), "token never printed");
    assert!(!stderr(&output).contains(SENTINEL), "token never on stderr");
    assert!(!registry.exists(), "dry-run writes no registry");
    assert!(!marker.exists(), "dry-run spawns no surge");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn publish_dry_run_json_is_single_object_with_generation() {
    let dir = temp_dir("pub-json");
    let home = temp_dir("pub-json-home");
    let html = html_file(&dir);
    let registry = dir.join("registry.json");
    let (surge, _) = fake_surge(&dir);
    let output = run(
        &publish_args(&html, &registry, &surge, &["--dry-run", "--json"]),
        &dir,
        &home,
    );
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let value: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("stdout is one JSON object");
    assert_eq!(value["status"], "ok");
    assert_eq!(value["dry_run"], true);
    assert_eq!(value["generation"], 1);
    let domain = value["domain"].as_str().expect("domain string");
    assert!(domain.starts_with("pr-42-"), "{domain}");
    assert!(
        domain.ends_with("-project.previews.example.com"),
        "{domain}"
    );
    let deployment_id = value["deployment_id"]
        .as_str()
        .expect("deployment_id string");
    assert_eq!(deployment_id.len(), 32, "{deployment_id}");
    assert!(
        deployment_id
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        "{deployment_id}"
    );
    assert!(domain.contains(deployment_id), "{domain}");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn publish_real_mode_spawns_and_records_before_comment_token_failure() {
    // Real publish: spawn+record succeed; comment step fails closed (exit 7) without GITHUB_TOKEN.
    let dir = temp_dir("pub-real");
    let home = temp_dir("pub-real-home");
    let html = html_file(&dir);
    let registry = dir.join("registry.json");
    let (surge, marker) = fake_surge(&dir);
    let output = Command::new(env!("CARGO_BIN_EXE_openfox"))
        .args(publish_args(&html, &registry, &surge, &[]))
        .current_dir(&dir)
        .env("HOME", &home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("OPENFOX_USER_CONFIG")
        .env("SURGE_TOKEN", SENTINEL)
        .env("OPENFOX_SURGE_BASE_DOMAIN", "previews.example.com")
        .env_remove("GITHUB_TOKEN")
        .output()
        .expect("openfox binary runs");
    assert_eq!(code(&output), 7, "stderr: {}", stderr(&output));
    assert!(!stdout(&output).contains(SENTINEL), "token never printed");
    assert!(!stderr(&output).contains(SENTINEL), "token never on stderr");
    let marker_text = fs::read_to_string(&marker).expect("fake surge marker");
    assert!(marker_text.contains("token-present"), "{marker_text}");
    let domain = marker_text
        .lines()
        .find(|line| line.ends_with("-project.previews.example.com"))
        .expect("spawned domain line")
        .to_owned();
    let registry_text = fs::read_to_string(&registry).expect("registry written");
    let records: serde_json::Value =
        serde_json::from_str(&registry_text).expect("registry is JSON");
    let records = records.as_array().expect("registry is an array");
    assert_eq!(records.len(), 1, "{registry_text}");
    assert_eq!(records[0]["status"], "active", "{registry_text}");
    assert_eq!(records[0]["domain"], domain, "{registry_text}");
    assert_eq!(records[0]["repository_id"], 123, "{registry_text}");
    assert_eq!(records[0]["pr_number"], 42, "{registry_text}");
    let deployment_id = records[0]["deployment_id"]
        .as_str()
        .expect("deployment_id string");
    assert_eq!(deployment_id.len(), 32, "{deployment_id}");
    assert!(domain.contains(deployment_id), "{domain}");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn publish_generation_advances_from_seeded_registry() {
    let dir = temp_dir("pub-gen");
    let home = temp_dir("pub-gen-home");
    let html = html_file(&dir);
    let registry = seed_registry(&dir);
    let (surge, _) = fake_surge(&dir);
    let output = run(
        &publish_args(&html, &registry, &surge, &["--dry-run"]),
        &dir,
        &home,
    );
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    assert!(
        stdout(&output).contains("generation: 2"),
        "{}",
        stdout(&output)
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn publish_pr_mismatch_exits_8_stale() {
    let dir = temp_dir("pub-pr");
    let home = temp_dir("pub-pr-home");
    let html = html_file(&dir);
    let registry = dir.join("registry.json");
    let (surge, marker) = fake_surge(&dir);
    let mut args = publish_args(&html, &registry, &surge, &["--dry-run"]);
    // Point --pr at 43 (fixture says 42).
    let at = args.iter().position(|a| a == "--pr").expect("--pr present");
    args[at + 1] = "43".to_owned();
    let output = run(&args, &dir, &home);
    assert_eq!(code(&output), 8, "stderr: {}", stderr(&output));
    assert!(
        stderr(&output).contains("pull-request mismatch"),
        "{}",
        stderr(&output)
    );
    assert!(
        !registry.exists() && !marker.exists(),
        "refusal mutates nothing"
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn publish_expected_head_mismatch_exits_8_stale() {
    let dir = temp_dir("pub-head");
    let home = temp_dir("pub-head-home");
    let html = html_file(&dir);
    let registry = dir.join("registry.json");
    let (surge, _) = fake_surge(&dir);
    let args = publish_args(
        &html,
        &registry,
        &surge,
        &[
            "--dry-run",
            "--expected-head-sha",
            "1111111111111111111111111111111111111111",
        ],
    );
    let output = run(&args, &dir, &home);
    assert_eq!(code(&output), 8, "stderr: {}", stderr(&output));
    assert!(
        stderr(&output).contains("head_sha mismatch"),
        "{}",
        stderr(&output)
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn publish_missing_review_exits_4() {
    let dir = temp_dir("pub-missing");
    let home = temp_dir("pub-missing-home");
    let html = html_file(&dir);
    let registry = dir.join("registry.json");
    let (surge, _) = fake_surge(&dir);
    let args = s(&[
        "deploy",
        "publish",
        "--input",
        html.to_str().expect("utf8"),
        "--review",
        dir.join("nope.json").to_str().expect("utf8"),
        "--repo",
        "example/project",
        "--pr",
        "42",
        "--registry-file",
        registry.to_str().expect("utf8"),
        "--surge-executable",
        surge.to_str().expect("utf8"),
        "--dry-run",
        "--json",
    ]);
    let output = run(&args, &dir, &home);
    assert_eq!(code(&output), 4, "stderr: {}", stderr(&output));
    let value: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("stdout is one JSON object");
    assert_eq!(value["error"], "schema");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn teardown_dry_run_happy_no_spawn_no_write() {
    let dir = temp_dir("td-dry");
    let home = temp_dir("td-dry-home");
    let registry = seed_registry(&dir);
    let before = fs::read_to_string(&registry).expect("registry readable");
    let (surge, marker) = fake_surge(&dir);
    let output = run(
        &teardown_args(&registry, &surge, &["--dry-run"]),
        &dir,
        &home,
    );
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    assert!(stdout(&output).contains(DOMAIN), "{}", stdout(&output));
    assert!(stdout(&output).contains("dry-run"), "{}", stdout(&output));
    assert!(!marker.exists(), "dry-run spawns no surge");
    assert_eq!(
        fs::read_to_string(&registry).expect("reread"),
        before,
        "registry unchanged"
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn teardown_foreign_repository_refused_before_spawn() {
    let dir = temp_dir("td-foreign");
    let home = temp_dir("td-foreign-home");
    let registry = seed_registry(&dir);
    let before = fs::read_to_string(&registry).expect("registry readable");
    let (surge, marker) = fake_surge(&dir);
    let args = teardown_args(&registry, &surge, &["--dry-run", "--repository-id", "999"]);
    let output = run(&args, &dir, &home);
    assert_eq!(code(&output), 1, "stderr: {}", stderr(&output));
    assert!(
        stderr(&output).contains("foreign deployment refused"),
        "{}",
        stderr(&output)
    );
    assert!(!marker.exists(), "foreign refusal spawns nothing");
    assert_eq!(fs::read_to_string(&registry).expect("reread"), before);
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn teardown_domain_mismatch_refused_before_spawn() {
    let dir = temp_dir("td-domain");
    let home = temp_dir("td-domain-home");
    let registry = seed_registry(&dir);
    let (surge, marker) = fake_surge(&dir);
    let mut args = teardown_args(&registry, &surge, &["--dry-run"]);
    let at = args
        .iter()
        .position(|a| a == "--domain")
        .expect("--domain present");
    args[at + 1] = "pr-42-ffffffffffffffffffffffffffffffff.surge.sh".to_owned();
    let output = run(&args, &dir, &home);
    assert_eq!(code(&output), 1, "stderr: {}", stderr(&output));
    assert!(!marker.exists(), "mismatch refusal spawns nothing");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn teardown_unknown_deployment_exits_1() {
    let dir = temp_dir("td-unknown");
    let home = temp_dir("td-unknown-home");
    let registry = seed_registry(&dir);
    let (surge, marker) = fake_surge(&dir);
    let mut args = teardown_args(&registry, &surge, &["--dry-run"]);
    let at = args
        .iter()
        .position(|a| a == "--deployment-id")
        .expect("id present");
    args[at + 1] = "deadbeefdeadbeefdeadbeefdeadbeef".to_owned();
    let output = run(&args, &dir, &home);
    assert_eq!(code(&output), 1, "stderr: {}", stderr(&output));
    assert!(
        stderr(&output).contains("unknown deployment"),
        "{}",
        stderr(&output)
    );
    assert!(!marker.exists());
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn teardown_real_fake_surge_marks_cleaned_and_rerun_noops() {
    let dir = temp_dir("td-real");
    let home = temp_dir("td-real-home");
    let registry = seed_registry(&dir);
    let (surge, marker) = fake_surge(&dir);
    let run_td = |extra: &[&str]| {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_openfox"));
        cmd.args(teardown_args(&registry, &surge, extra))
            .current_dir(&dir)
            .env("HOME", &home)
            .env("SURGE_TOKEN", SENTINEL)
            .env_remove("OPENFOX_SURGE_BASE_DOMAIN")
            .env_remove("GITHUB_TOKEN");
        cmd.output().expect("openfox binary runs")
    };
    let output = run_td(&[]);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let marked = fs::read_to_string(&marker).expect("marker written");
    let lines: Vec<&str> = marked.lines().collect();
    assert_eq!(
        lines,
        vec![DOMAIN, "teardown", "token-present"],
        "argv+token presence: {marked}"
    );
    assert!(!marked.contains(SENTINEL), "token value never in marker");
    let after = fs::read_to_string(&registry).expect("registry readable");
    assert!(after.contains("\"cleaned\""), "record cleaned: {after}");

    let output = run_td(&[]);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    assert!(
        stdout(&output).contains("already cleaned"),
        "no-op reported: {}",
        stdout(&output)
    );
    let marked2 = fs::read_to_string(&marker).expect("marker reread");
    assert_eq!(marked2, marked, "second teardown spawns nothing");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn publish_local_default_review_with_repository_id_dry_runs() {
    let dir = temp_dir("pub-local");
    let home = temp_dir("pub-local-home");
    let html = html_file(&dir);
    let registry = dir.join("registry.json");
    let (surge, marker) = fake_surge(&dir);
    // Local-default stamps (owner "local", ids 0): the flags + explicit
    // --repository-id supply the remote identity, no API call needed.
    let fixture = fs::read_to_string(fixture_review()).expect("fixture readable");
    let mut value: serde_json::Value = serde_json::from_str(&fixture).expect("fixture is JSON");
    value["repository"] = serde_json::json!({
        "owner": "local", "name": "project", "id": 0
    });
    value["pull_request"] = serde_json::json!({
        "number": 0, "url": "local://project"
    });
    let local_review = dir.join("local-review.json");
    fs::write(
        &local_review,
        serde_json::to_string_pretty(&value).expect("serialize"),
    )
    .expect("write local review");
    let args = s(&[
        "deploy",
        "publish",
        "--input",
        html.to_str().expect("utf8"),
        "--review",
        local_review.to_str().expect("utf8"),
        "--repo",
        "example/project",
        "--pr",
        "42",
        "--repository-id",
        "123",
        "--registry-file",
        registry.to_str().expect("utf8"),
        "--surge-executable",
        surge.to_str().expect("utf8"),
        "--dry-run",
        "--json",
    ]);
    let output = run(&args, &dir, &home);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let value: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("stdout is one JSON object");
    assert_eq!(value["status"], "ok");
    assert_eq!(value["dry_run"], true);
    let domain = value["domain"].as_str().expect("domain string");
    assert!(domain.starts_with("pr-42-"), "{domain}");
    assert!(
        domain.ends_with("-project.previews.example.com"),
        "{domain}"
    );
    assert!(!marker.exists(), "dry-run spawns no surge");
    assert!(!registry.exists(), "dry-run writes no registry");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn reconcile_dry_run_then_real_tears_down_only_closed_pr() {
    let dir = temp_dir("rec");
    let home = temp_dir("rec-home");
    let registry = dir.join("registry.json");
    let other_id = "fedcba9876543210fedcba9876543210";
    let other_domain = format!("pr-43-{other_id}.surge.sh");
    fs::write(
        &registry,
        format!(
            "[{{\"repository_id\":123,\"pr_number\":42,\"review_id\":\"review_2873449c0ed7dde9\",\
             \"head_sha\":\"{HEAD_SHA}\",\"domain\":\"{DOMAIN}\",\"deployment_id\":\"{DEPLOYMENT_ID}\",\
             \"status\":\"active\",\"created_at\":\"2026-01-01T00:00:00Z\",\
             \"updated_at\":\"2026-01-01T00:00:00Z\"}},\
             {{\"repository_id\":123,\"pr_number\":43,\"review_id\":\"review_other\",\
             \"head_sha\":\"{HEAD_SHA}\",\"domain\":\"{other_domain}\",\"deployment_id\":\"{other_id}\",\
             \"status\":\"active\",\"created_at\":\"2026-01-01T00:00:00Z\",\
             \"updated_at\":\"2026-01-01T00:00:00Z\"}}]\n"
        ),
    )
    .expect("write registry");
    let (surge, marker) = fake_surge(&dir);
    let base = s(&[
        "deploy",
        "reconcile",
        "--repo",
        "example/project",
        "--closed-pr",
        "42",
        "--registry-file",
        registry.to_str().expect("utf8"),
        "--surge-executable",
        surge.to_str().expect("utf8"),
    ]);
    let before = fs::read_to_string(&registry).expect("registry readable");

    let mut dry = base.clone();
    dry.push("--dry-run".to_owned());
    let output = run(&dry, &dir, &home);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    assert!(
        stdout(&output).contains(&format!("would tear down {DOMAIN}")),
        "{}",
        stdout(&output)
    );
    assert!(
        !stdout(&output).contains(&other_domain),
        "open PR deployment untouched in plan: {}",
        stdout(&output)
    );
    assert!(!marker.exists(), "dry-run spawns no surge");
    assert_eq!(fs::read_to_string(&registry).expect("reread"), before);
    assert_no_panic(&output);

    let output = Command::new(env!("CARGO_BIN_EXE_openfox"))
        .args(&base)
        .current_dir(&dir)
        .env("HOME", &home)
        .env("SURGE_TOKEN", SENTINEL)
        .env_remove("OPENFOX_SURGE_BASE_DOMAIN")
        .env_remove("GITHUB_TOKEN")
        .output()
        .expect("openfox binary runs");
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    assert!(
        stdout(&output).contains(&format!("tore down {DOMAIN}")),
        "{}",
        stdout(&output)
    );
    let marked = fs::read_to_string(&marker).expect("marker written");
    assert!(marked.contains("teardown"), "surge teardown ran: {marked}");
    assert!(!marked.contains(SENTINEL), "token value never in marker");
    let after = fs::read_to_string(&registry).expect("registry readable");
    assert!(after.contains("\"cleaned\""), "record cleaned: {after}");
    assert!(
        after.contains(&other_domain),
        "other deployment record kept: {after}"
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn publish_missing_base_domain_env_dry_run_exits_2_without_mutation() {
    let dir = temp_dir("pub-nobase");
    let home = temp_dir("pub-nobase-home");
    let html = html_file(&dir);
    let registry = dir.join("registry.json");
    let (surge, marker) = fake_surge(&dir);
    let output = Command::new(env!("CARGO_BIN_EXE_openfox"))
        .args(publish_args(&html, &registry, &surge, &["--dry-run"]))
        .current_dir(&dir)
        .env("HOME", &home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("OPENFOX_USER_CONFIG")
        .env_remove("GITHUB_TOKEN")
        .env_remove("SURGE_TOKEN")
        .env_remove("OPENFOX_SURGE_BASE_DOMAIN")
        .output()
        .expect("openfox binary runs");
    assert_eq!(code(&output), 2, "stderr: {}", stderr(&output));
    assert!(
        stderr(&output).contains("OPENFOX_SURGE_BASE_DOMAIN"),
        "{}",
        stderr(&output)
    );
    assert!(!registry.exists(), "refusal writes no registry");
    assert!(!marker.exists(), "refusal spawns no surge");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn publish_invalid_base_domain_env_exits_2() {
    for bad in [
        "https://bad.example/x",
        "*.openfox.surge.sh",
        "previews..example.com",
        "   ",
    ] {
        let dir = temp_dir("pub-badbase");
        let home = temp_dir("pub-badbase-home");
        let html = html_file(&dir);
        let registry = dir.join("registry.json");
        let (surge, marker) = fake_surge(&dir);
        let output = Command::new(env!("CARGO_BIN_EXE_openfox"))
            .args(publish_args(&html, &registry, &surge, &["--dry-run"]))
            .current_dir(&dir)
            .env("HOME", &home)
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("OPENFOX_USER_CONFIG")
            .env_remove("GITHUB_TOKEN")
            .env_remove("SURGE_TOKEN")
            .env("OPENFOX_SURGE_BASE_DOMAIN", bad)
            .output()
            .expect("openfox binary runs");
        assert_eq!(code(&output), 2, "{bad:?}: stderr: {}", stderr(&output));
        assert!(!registry.exists(), "{bad:?}: refusal writes no registry");
        assert!(!marker.exists(), "{bad:?}: refusal spawns no surge");
        assert_no_panic(&output);
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&home);
    }
}

#[test]
fn teardown_legacy_record_succeeds_with_different_base_domain_env() {
    let dir = temp_dir("td-legacybase");
    let home = temp_dir("td-legacybase-home");
    let registry = seed_registry(&dir);
    let (surge, marker) = fake_surge(&dir);
    let output = Command::new(env!("CARGO_BIN_EXE_openfox"))
        .args(teardown_args(&registry, &surge, &[]))
        .current_dir(&dir)
        .env("HOME", &home)
        .env("SURGE_TOKEN", SENTINEL)
        .env("OPENFOX_SURGE_BASE_DOMAIN", "other.example.org")
        .env_remove("GITHUB_TOKEN")
        .output()
        .expect("openfox binary runs");
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let marked = fs::read_to_string(&marker).expect("marker written");
    let lines: Vec<&str> = marked.lines().collect();
    assert_eq!(
        lines,
        vec![DOMAIN, "teardown", "token-present"],
        "persisted legacy domain used, env base ignored: {marked}"
    );
    let after = fs::read_to_string(&registry).expect("registry readable");
    assert!(after.contains("\"cleaned\""), "record cleaned: {after}");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}
