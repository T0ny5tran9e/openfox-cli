//! Binary-level contract tests for the `openfox` skeleton (spec §14).
//!
//! Every test drives the real binary via `CARGO_BIN_EXE_openfox` and
//! asserts exit code, the stdout/stderr split, and (in `--json` mode)
//! that stdout parses as exactly one JSON object.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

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

fn assert_no_panic(output: &Output) {
    assert!(
        !stderr(output).contains("panicked"),
        "stderr must not contain a panic: {}",
        stderr(output)
    );
}

/// Parse stdout as a single JSON value; `from_str` rejects trailing data,
/// so success proves stdout held exactly one JSON object and nothing else.
fn json_outcome(output: &Output) -> serde_json::Value {
    let text = stdout(output);
    serde_json::from_str(text.trim()).expect("stdout is exactly one JSON value")
}

fn valid_review_fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/reviews/valid-review.json")
}

fn garbage_file() -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "openfox-cli-test-{}-garbage.json",
        std::process::id()
    ));
    fs::write(&path, "this is not json {{{").expect("garbage fixture written");
    path
}

#[test]
fn help_exits_zero_and_prints_usage() {
    let output = run(&["--help"]);
    assert_eq!(code(&output), 0);
    assert!(stdout(&output).contains("Usage"), "help on stdout");
    assert_no_panic(&output);
}

#[test]
fn version_exits_zero() {
    let output = run(&["--version"]);
    assert_eq!(code(&output), 0);
    assert!(
        stdout(&output).contains("openfox"),
        "version names the binary"
    );
    assert_no_panic(&output);
}

#[test]
fn unknown_flag_exits_two_with_empty_stdout() {
    let output = run(&["--definitely-unknown-flag"]);
    assert_eq!(code(&output), 2);
    assert_eq!(stdout(&output), "", "usage errors never pollute stdout");
    assert_no_panic(&output);
}

fn temp_output(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("openfox-cli-test-{}-{name}", std::process::id()));
    let _ = fs::remove_file(&path);
    path
}

#[test]
fn render_garbage_input_exits_four() {
    let garbage = garbage_file();
    let rendered = temp_output("garbage.html");
    let output = run(&[
        "render",
        "--input",
        garbage.to_str().expect("utf8 path"),
        "--output",
        rendered.to_str().expect("utf8 path"),
        "--json",
    ]);
    assert_eq!(code(&output), 4);
    let outcome = json_outcome(&output);
    assert_eq!(outcome["status"], "error");
    assert_eq!(outcome["code"], 4);
    assert_eq!(outcome["error"], "schema");
    assert!(!rendered.exists(), "failed render writes no output file");
    assert_no_panic(&output);
    let _ = fs::remove_file(&garbage);
}

#[test]
fn render_missing_input_exits_four_schema_class() {
    let missing = std::env::temp_dir().join("openfox-cli-test-definitely-missing.json");
    let rendered = temp_output("missing.html");
    let output = run(&[
        "render",
        "--input",
        missing.to_str().expect("utf8 path"),
        "--output",
        rendered.to_str().expect("utf8 path"),
        "--json",
    ]);
    assert_eq!(code(&output), 4);
    assert_eq!(json_outcome(&output)["code"], 4);
    assert_no_panic(&output);
}

#[test]
fn render_without_output_exits_two() {
    let fixture = valid_review_fixture();
    let output = run(&["render", "--input", fixture.to_str().expect("utf8 path")]);
    assert_eq!(code(&output), 2, "stderr: {}", stderr(&output));
    assert_eq!(stdout(&output), "", "usage errors never pollute stdout");
    assert_no_panic(&output);
}

#[test]
fn render_valid_fixture_writes_one_html_file_and_exits_zero() {
    let fixture = valid_review_fixture();
    let rendered = temp_output("valid.html");
    let output = run(&[
        "render",
        "--input",
        fixture.to_str().expect("utf8 path"),
        "--output",
        rendered.to_str().expect("utf8 path"),
        "--json",
    ]);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let outcome = json_outcome(&output);
    assert_eq!(outcome["status"], "ok");
    assert_eq!(outcome["code"], 0);
    assert_no_panic(&output);

    let html = fs::read_to_string(&rendered).expect("rendered file exists");
    assert!(html.starts_with("<!doctype html>"));
    assert!(html.contains("id=\"review-data\""), "IR JSON embedded");
    assert!(html.contains("example/project"), "header from fixture");
    // Todo 18 added the feedback capture script beside IR +
    // interaction scripts; the exact tag count is render-owned.
    assert!(
        html.matches("</script>").count() >= 2,
        "inline scripts present"
    );
    let _ = fs::remove_file(&rendered);
}

#[test]
fn render_credential_shaped_input_exits_nine_and_writes_nothing() {
    const SECRET: &str = "ghp_1234567890abcdefghij";
    let fixture_text = fs::read_to_string(valid_review_fixture()).expect("fixture readable");
    let poisoned = fixture_text.replace("Explain the issue and evidence.", SECRET);
    assert_ne!(poisoned, fixture_text, "fixture body replaced");
    let input = std::env::temp_dir().join(format!(
        "openfox-cli-test-{}-credential.json",
        std::process::id()
    ));
    fs::write(&input, &poisoned).expect("poisoned fixture written");
    let rendered = temp_output("credential.html");

    let output = run(&[
        "render",
        "--input",
        input.to_str().expect("utf8 path"),
        "--output",
        rendered.to_str().expect("utf8 path"),
        "--json",
    ]);
    assert_eq!(code(&output), 9, "stderr: {}", stderr(&output));
    let outcome = json_outcome(&output);
    assert_eq!(outcome["error"], "security_refusal");
    assert!(!rendered.exists(), "refused render writes no output file");
    assert!(
        !stderr(&output).contains(SECRET),
        "secret never echoed to stderr"
    );
    assert!(!stdout(&output).contains(SECRET), "secret never on stdout");
    assert_no_panic(&output);
    let _ = fs::remove_file(&input);
}

// ---------------------------------------------------------------------
// Todo 14: real review/provider/doctor commands. These tests drive
// the binary with a scrubbed environment (temp HOME + cwd, every
// OPENFOX_LLM_* var removed) so results never depend on the host
// user's real config. Render/feedback/deploy tests above/below keep
// their Todo 6/15 semantics (feedback/deploy still stubs).
// ---------------------------------------------------------------------

const LLM_ENV_VARS: &[&str] = &[
    "OPENFOX_LLM_PROVIDER",
    "OPENFOX_LLM_MODEL",
    "OPENFOX_LLM_BASE_URL",
    "OPENFOX_LLM_API_KEY_ENV",
    "OPENFOX_LLM_TIMEOUT_SECONDS",
    "OPENFOX_LLM_MAX_OUTPUT_BYTES",
    "OPENFOX_LLM_FALLBACK_ENABLED",
    "OPENFOX_LLM_FALLBACK_PROVIDERS",
    "OPENFOX_USER_CONFIG",
    "XDG_CONFIG_HOME",
];

fn temp_dir(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "openfox-cli-test-{}-{name}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default()
    ));
    fs::create_dir_all(&path).expect("create temp dir");
    path
}

fn clean_command(args: &[&str], cwd: &PathBuf, home: &PathBuf) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_openfox"));
    command
        .args(args)
        .current_dir(cwd)
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("OPENFOX_USER_CONFIG");
    for var in LLM_ENV_VARS {
        command.env_remove(var);
    }
    command
}

#[test]
fn provider_list_exits_zero_and_reports_probed_reality() {
    let cwd = temp_dir("list-cwd");
    let home = temp_dir("list-home");
    let output = clean_command(&["provider", "list"], &cwd, &home)
        .output()
        .expect("binary runs");
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let text = stdout(&output);
    for name in ["direct:", "opencode:", "pi:", "claude:"] {
        assert!(text.contains(name), "list names {name}: {text}");
    }
    assert_no_panic(&output);

    let output = clean_command(&["provider", "list", "--json"], &cwd, &home)
        .output()
        .expect("binary runs");
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let outcome = json_outcome(&output);
    let providers = outcome["providers"].as_array().expect("providers array");
    assert_eq!(providers.len(), 4, "one row per known provider");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&cwd);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn provider_check_opencode_matches_probed_reality() {
    let cwd = temp_dir("check-cwd");
    let home = temp_dir("check-home");
    let output = clean_command(&["provider", "check", "opencode"], &cwd, &home)
        .output()
        .expect("binary runs");
    // Exit 0 when the binary probes present, typed 3 when absent or
    // broken — either way the output must name opencode honestly.
    match code(&output) {
        0 => assert!(
            stdout(&output).contains("opencode"),
            "present probe on stdout: {}",
            stdout(&output)
        ),
        3 => assert!(
            stderr(&output).contains("opencode"),
            "absent probe on stderr: {}",
            stderr(&output)
        ),
        other => panic!("unexpected exit {other}: {}", stderr(&output)),
    }
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&cwd);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn provider_check_unknown_name_exits_two() {
    let cwd = temp_dir("check-unknown-cwd");
    let home = temp_dir("check-unknown-home");
    let output = clean_command(&["provider", "check", "bogus"], &cwd, &home)
        .output()
        .expect("binary runs");
    assert_eq!(code(&output), 2);
    assert!(
        stderr(&output).contains("unknown provider 'bogus'"),
        "stderr names the bad value: {}",
        stderr(&output)
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&cwd);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn review_missing_config_exits_two_naming_field() {
    let cwd = temp_dir("review-cfg-cwd");
    let home = temp_dir("review-cfg-home");
    let output = clean_command(&["review", "--json"], &cwd, &home)
        .output()
        .expect("binary runs");
    assert_eq!(code(&output), 2, "stderr: {}", stderr(&output));
    let outcome = json_outcome(&output);
    assert_eq!(outcome["code"], 2);
    assert_eq!(outcome["error"], "invalid_args");
    assert!(
        stderr(&output).contains("missing required llm configuration field: provider"),
        "field named: {}",
        stderr(&output)
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&cwd);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn doctor_exits_zero_with_probed_report() {
    let cwd = temp_dir("doctor-cwd");
    let home = temp_dir("doctor-home");
    let output = clean_command(&["doctor"], &cwd, &home)
        .output()
        .expect("binary runs");
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let text = stdout(&output);
    for name in ["opencode:", "pi:", "claude:", "surge:", "git:", "config:"] {
        assert!(text.contains(name), "doctor names {name}: {text}");
    }
    assert_no_panic(&output);

    let output = clean_command(&["doctor", "--json"], &cwd, &home)
        .output()
        .expect("binary runs");
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let outcome = json_outcome(&output);
    let tools = outcome["tools"].as_array().expect("tools array");
    assert_eq!(tools.len(), 5, "opencode/pi/claude/surge/git");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&cwd);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn review_empty_diff_with_fake_opencode_on_path() {
    // Guard: git is the diff backend; without it there is nothing honest to run.
    if !Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        return;
    }
    use std::os::unix::fs::PermissionsExt;

    let repo = temp_dir("review-repo");
    let run_git = |args: &[&str]| {
        let output = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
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

    // Fake opencode on PATH: generation records a marker, then emits
    // a text event. Empty diff (HEAD..HEAD) must never invoke it.
    let fake_dir = temp_dir("review-fake");
    let marker = fake_dir.join("invoked");
    let fixture = fs::read_to_string(valid_review_fixture()).expect("fixture readable");
    let event = serde_json::json!({
        "type": "text", "part": {"type": "text", "text": fixture}
    })
    .to_string();
    fs::write(fake_dir.join("event.txt"), format!("{event}\n")).expect("write event");
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"--version\" ]; then echo \"1.99.0-fake\"; exit 0; fi\n\
         if [ \"$1\" = \"run\" ] && [ \"$2\" = \"--help\" ]; then echo \"--format format: default or json\"; exit 0; fi\n\
         cat >/dev/null\ntouch \"{}\"\ncat \"{}/event.txt\"\n",
        marker.display(),
        fake_dir.display()
    );
    let exe = fake_dir.join("opencode");
    fs::write(&exe, script).expect("write fake opencode");
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).expect("chmod fake");
    let home = temp_dir("review-home");
    let path_env = format!(
        "{}:{}",
        fake_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );

    let output = clean_command(
        &[
            "review",
            "--repo",
            repo.to_str().expect("utf8 path"),
            "--base",
            "HEAD",
            "--head",
            "HEAD",
            "--json",
        ],
        &repo,
        &home,
    )
    .env("PATH", &path_env)
    .env("OPENFOX_LLM_PROVIDER", "opencode")
    .env("OPENFOX_LLM_MODEL", "provider/model")
    .output()
    .expect("binary runs");
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let ir = json_outcome(&output);
    assert_eq!(ir["schema_version"], "1");
    assert_eq!(
        ir["summary"]["title"], "No changes",
        "empty diff is the deterministic empty review"
    );
    assert!(
        !marker.exists(),
        "empty diff must short-circuit before any provider call"
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&repo);
    let _ = fs::remove_dir_all(&fake_dir);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn feedback_validate_missing_file_exits_four_with_structured_json() {
    // Todo 22 wired feedback validate/inspect (tests/feedback.rs);
    // a missing input file is schema-class exit 4 (Todo 6 decision).
    let cases: &[&[&str]] = &[
        &["feedback", "validate", "--input", "x.json", "--json"],
        &["feedback", "inspect", "--input", "x.json", "--json"],
    ];
    for args in cases {
        let output = run(args);
        assert_eq!(code(&output), 4, "{args:?}");
        assert_eq!(json_outcome(&output)["code"], 4, "{args:?}");
        assert_no_panic(&output);
    }
}

#[test]
fn feedback_validate_without_json_keeps_stdout_empty() {
    let output = run(&["feedback", "validate", "--input", "x.json"]);
    assert_eq!(code(&output), 4);
    assert_eq!(stdout(&output), "", "no --json means no stdout output");
    assert_no_panic(&output);
}
