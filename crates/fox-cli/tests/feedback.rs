// allow: SIZE_OK — single shared hermetic harness (seeded registry + feedback fixtures) for all feedback CLI cases
//! Binary-level tests for real `feedback validate` / `inspect` and
//! the `review --feedback` seam (Todo 22). Hermetic: temp dirs,
//! scrubbed env, seeded registry files (FileStore seam shape).

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const REVIEW_1: &str = "review_2873449c0ed7dde9";
const REVIEW_2: &str = "review_1111111111111111111111";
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

fn record(review_id: &str, deployment_id: &str) -> String {
    format!(
        "{{\"repository_id\":123,\"pr_number\":42,\"review_id\":\"{review_id}\",\
         \"head_sha\":\"{HEAD_SHA}\",\"domain\":\"pr-42-{deployment_id}.surge.sh\",\
         \"deployment_id\":\"{deployment_id}\",\"status\":\"active\",\
         \"created_at\":\"2026-01-01T00:00:00Z\",\"updated_at\":\"2026-01-01T00:00:00Z\"}}"
    )
}

fn seed_registry(dir: &Path, records: &[String]) -> PathBuf {
    let path = dir.join("registry.json");
    fs::write(&path, format!("[{}]\n", records.join(","))).expect("write registry");
    path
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
fn validate_registry_gen1_happy_next_generation_two() {
    let dir = temp_dir("reg-happy");
    let home = temp_dir("reg-happy-home");
    let fb = write_feedback(&dir, REVIEW_1, HEAD_SHA);
    let registry = seed_registry(
        &dir,
        &[record(REVIEW_1, "0123456789abcdef0123456789abcdef")],
    );
    let output = run(
        &[
            "feedback".to_owned(),
            "validate".to_owned(),
            "--input".to_owned(),
            fb.to_str().unwrap().to_owned(),
            "--registry-file".to_owned(),
            registry.to_str().unwrap().to_owned(),
            "--json".to_owned(),
        ],
        &dir,
        &home,
    );
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let value: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("stdout is one JSON object");
    assert_eq!(value["generation"], 1);
    assert_eq!(value["next_generation"], 2);
    assert_eq!(value["entries"], 1);
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn validate_registry_older_generation_same_sha_is_stale_exit8() {
    let dir = temp_dir("reg-stale");
    let home = temp_dir("reg-stale-home");
    let fb = write_feedback(&dir, REVIEW_1, HEAD_SHA);
    let registry = seed_registry(
        &dir,
        &[
            record(REVIEW_1, "0123456789abcdef0123456789abcdef"),
            record(REVIEW_2, "fedcba9876543210fedcba9876543210"),
        ],
    );
    let output = run(
        &s(&[
            "feedback",
            "validate",
            "--input",
            fb.to_str().unwrap(),
            "--registry-file",
            registry.to_str().unwrap(),
        ]),
        &dir,
        &home,
    );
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
fn validate_registry_latest_generation_happy_next_three() {
    let dir = temp_dir("reg-latest");
    let home = temp_dir("reg-latest-home");
    let fb = write_feedback(&dir, REVIEW_2, HEAD_SHA);
    let registry = seed_registry(
        &dir,
        &[
            record(REVIEW_1, "0123456789abcdef0123456789abcdef"),
            record(REVIEW_2, "fedcba9876543210fedcba9876543210"),
        ],
    );
    let output = run(
        &s(&[
            "feedback",
            "validate",
            "--input",
            fb.to_str().unwrap(),
            "--registry-file",
            registry.to_str().unwrap(),
            "--json",
        ]),
        &dir,
        &home,
    );
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let value: serde_json::Value =
        serde_json::from_str(stdout(&output).trim()).expect("stdout is one JSON object");
    assert_eq!(value["generation"], 2);
    assert_eq!(value["next_generation"], 3);
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&home);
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
