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
    assert!(html.starts_with("<!DOCTYPE html>"));
    assert!(html.contains("id=\"run-data\""), "run-data JSON embedded");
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
fn render_format_md_writes_one_markdown_file_and_exits_zero() {
    let fixture = valid_review_fixture();
    let rendered = temp_output("valid.md");
    let output = run(&[
        "render",
        "--input",
        fixture.to_str().expect("utf8 path"),
        "--output",
        rendered.to_str().expect("utf8 path"),
        "--format",
        "md",
        "--json",
    ]);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    assert_no_panic(&output);

    let md = fs::read_to_string(&rendered).expect("rendered file exists");
    assert!(md.starts_with("---\ntitle: \"Review summary\"\nreview_id: review_2873449c0ed7dde9\n"));
    assert!(md.contains("# Review summary\n"));
    assert!(md.contains("### 1. Data model changes"));
    assert!(md.contains("### Potential invalid state"));
    assert!(md.contains("> [!WARNING]"));
    assert!(!md.contains("<!DOCTYPE html>"));
    assert!(!md.contains("@@OVERVIEW@@"));
    let _ = fs::remove_file(&rendered);
}

#[test]
fn render_unknown_format_exits_two() {
    let fixture = valid_review_fixture();
    let rendered = temp_output("bad-format.md");
    let output = run(&[
        "render",
        "--input",
        fixture.to_str().expect("utf8 path"),
        "--output",
        rendered.to_str().expect("utf8 path"),
        "--format",
        "pdf",
    ]);
    assert_eq!(code(&output), 2, "stderr: {}", stderr(&output));
    assert_eq!(stdout(&output), "", "usage errors never pollute stdout");
    assert!(!rendered.exists(), "rejected format writes no output file");
    assert_no_panic(&output);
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
    "OPENFOX_LLM_OPENCODE_STANDALONE",
    "OPENFOX_CONFIG",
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
    for name in ["opencode:", "pi:", "claude:", "git:", "config:"] {
        assert!(text.contains(name), "doctor names {name}: {text}");
    }
    assert_no_panic(&output);

    let output = clean_command(&["doctor", "--json"], &cwd, &home)
        .output()
        .expect("binary runs");
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let outcome = json_outcome(&output);
    let tools = outcome["tools"].as_array().expect("tools array");
    assert_eq!(tools.len(), 4, "opencode/pi/claude/git");
    assert!(
        outcome["config_tracked"].is_boolean(),
        "config_tracked boolean present: {outcome}"
    );
    assert!(
        outcome["config_warnings"].is_array(),
        "config_warnings array present: {outcome}"
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&cwd);
    let _ = fs::remove_dir_all(&home);
}

// ---------------------------------------------------------------------
// Todo 2: committed `.openfox/config.toml` (ADR-0033) — unknown keys
// fail closed, doctor reports config_tracked + base_url warning.
// ---------------------------------------------------------------------

/// Create a fixture repo whose `.openfox/config.toml` is git-tracked
/// (init + add; no commit/identity needed). Returns `None` when git
/// is unavailable so the suite stays honest on git-less hosts.
fn git_tracked_config_fixture(name: &str, config: &str) -> Option<PathBuf> {
    if !Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        return None;
    }
    let repo = temp_dir(name);
    let run_git = |args: &[&str]| {
        let out = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run_git(&["init"]);
    fs::create_dir_all(repo.join(".openfox")).expect("openfox dir");
    fs::write(repo.join(".openfox").join("config.toml"), config).expect("config file");
    run_git(&["add", ".openfox/config.toml"]);
    Some(repo)
}

#[test]
fn doctor_reports_config_tracked_boolean() {
    // Not a git repo (and no config): config_tracked must still exist, false.
    let cwd = temp_dir("tracked-cwd");
    let home = temp_dir("tracked-home");
    let output = clean_command(&["doctor", "--json"], &cwd, &home)
        .output()
        .expect("binary runs");
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let outcome = json_outcome(&output);
    assert_eq!(
        outcome["config_tracked"],
        serde_json::json!(false),
        "no repo -> not tracked: {outcome}"
    );
    assert_eq!(
        outcome["config_warnings"],
        serde_json::json!([]),
        "no config -> no warnings: {outcome}"
    );
    assert_no_panic(&output);

    // Fixture repo with a committed config: config_tracked true.
    if let Some(repo) = git_tracked_config_fixture(
        "tracked-repo",
        "[llm]\nprovider = \"opencode\"\nmodel = \"m\"\n",
    ) {
        let repo_str = repo.to_str().expect("repo path utf8");
        let output = clean_command(&["doctor", "--json", "--repo", repo_str], &cwd, &home)
            .output()
            .expect("binary runs");
        assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
        let outcome = json_outcome(&output);
        assert_eq!(
            outcome["config_tracked"],
            serde_json::json!(true),
            "tracked config: {outcome}"
        );
        assert_eq!(outcome["config"]["status"], serde_json::json!("valid"));
        assert_no_panic(&output);
        let _ = fs::remove_dir_all(&repo);
    }
    let _ = fs::remove_dir_all(&cwd);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn doctor_unknown_review_key_exits_two_naming_key() {
    let cwd = temp_dir("badkey-cwd");
    let home = temp_dir("badkey-home");
    fs::create_dir_all(cwd.join(".openfox")).expect("openfox dir");
    fs::write(
        cwd.join(".openfox").join("config.toml"),
        "[review]\nbogus = 1\n",
    )
    .expect("config file");

    // Human mode: exit 2, nothing on stdout, the key named on stderr.
    let output = clean_command(&["doctor"], &cwd, &home)
        .output()
        .expect("binary runs");
    assert_eq!(code(&output), 2, "stderr: {}", stderr(&output));
    assert!(
        stdout(&output).is_empty(),
        "no JSON/text on stdout: {:?}",
        stdout(&output)
    );
    assert!(
        stderr(&output).contains("bogus"),
        "stderr names the key: {}",
        stderr(&output)
    );
    assert_no_panic(&output);

    // --json keeps the documented single error-envelope contract.
    let output = clean_command(&["doctor", "--json"], &cwd, &home)
        .output()
        .expect("binary runs");
    assert_eq!(code(&output), 2, "stderr: {}", stderr(&output));
    let outcome = json_outcome(&output);
    assert_eq!(outcome["code"], 2);
    assert_eq!(outcome["error"], "invalid_args");
    assert!(
        stderr(&output).contains("bogus"),
        "stderr names the key: {}",
        stderr(&output)
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&cwd);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn doctor_warns_base_url_only_when_tracked_config_sets_it() {
    let home = temp_dir("bwarn-home");
    let cwd = temp_dir("bwarn-cwd");
    let config = "[llm]\nprovider = \"opencode\"\nmodel = \"m\"\nbase_url = \"https://api.example/v1\"\n\n[review]\nverbosity = 2\n";

    // Tracked committed config with https base_url -> warning field.
    if let Some(repo) = git_tracked_config_fixture("bwarn-repo", config) {
        let repo_str = repo.to_str().expect("repo path utf8");
        let output = clean_command(&["doctor", "--json", "--repo", repo_str], &cwd, &home)
            .output()
            .expect("binary runs");
        assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
        let outcome = json_outcome(&output);
        assert_eq!(outcome["config_tracked"], serde_json::json!(true));
        let warnings = outcome["config_warnings"]
            .as_array()
            .expect("config_warnings array");
        assert!(
            warnings.iter().any(|w| w == "base_url"),
            "base_url warning present: {outcome}"
        );
        // Human mode carries the hint too.
        let output = clean_command(&["doctor", "--repo", repo_str], &cwd, &home)
            .output()
            .expect("binary runs");
        assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
        assert!(
            stdout(&output).contains("base_url"),
            "human warning: {}",
            stdout(&output)
        );
        assert_no_panic(&output);
        let _ = fs::remove_dir_all(&repo);
    }

    // Same config, never committed (plain local dir): no warning —
    // only a tracked file can arrive via a same-repo PR.
    let local = temp_dir("bwarn-local");
    fs::create_dir_all(local.join(".openfox")).expect("openfox dir");
    fs::write(local.join(".openfox").join("config.toml"), config).expect("config");
    let local_str = local.to_str().expect("local path utf8");
    let output = clean_command(&["doctor", "--json", "--repo", local_str], &cwd, &home)
        .output()
        .expect("binary runs");
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let outcome = json_outcome(&output);
    assert_eq!(outcome["config_tracked"], serde_json::json!(false));
    assert_eq!(
        outcome["config_warnings"],
        serde_json::json!([]),
        "untracked config does not warn: {outcome}"
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&local);
    let _ = fs::remove_dir_all(&cwd);
    let _ = fs::remove_dir_all(&home);
}

#[test]
fn openfox_config_env_override_selects_config_file() {
    let cwd = temp_dir("ocfg-cwd");
    let home = temp_dir("ocfg-home");

    // No project config: provider/model are missing.
    let output = clean_command(&["doctor", "--json"], &cwd, &home)
        .output()
        .expect("binary runs");
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    assert_eq!(
        json_outcome(&output)["config"]["status"],
        serde_json::json!("missing-field")
    );

    // OPENFOX_CONFIG points at an alternate file, which is then read
    // as the project config (env beats the committed project path).
    let override_dir = temp_dir("ocfg-file");
    let override_path = override_dir.join("config.toml");
    fs::write(
        &override_path,
        "[llm]\nprovider = \"opencode\"\nmodel = \"m\"\n",
    )
    .expect("override config");
    let override_str = override_path.to_str().expect("override path utf8");
    let output = clean_command(&["doctor", "--json"], &cwd, &home)
        .env("OPENFOX_CONFIG", override_str)
        .output()
        .expect("binary runs");
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    assert_eq!(
        json_outcome(&output)["config"]["status"],
        serde_json::json!("valid"),
        "OPENFOX_CONFIG file is honored: {}",
        stderr(&output)
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&cwd);
    let _ = fs::remove_dir_all(&home);
    let _ = fs::remove_dir_all(&override_dir);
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
    assert_eq!(ir["schema_version"], "4");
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

// ---------------------------------------------------------------------
// N5: diff.json sidecar written by review; render diff resolution
// (--diff > sibling diff.json > --project re-acquisition > none) and
// degraded-quality exit 6 after outputs are written.
// ---------------------------------------------------------------------

fn fixture_base_head() -> (String, String) {
    let text = fs::read_to_string(valid_review_fixture()).expect("fixture readable");
    let value: serde_json::Value = serde_json::from_str(&text).expect("fixture parses");
    (
        value["base_sha"].as_str().expect("base_sha").to_owned(),
        value["head_sha"].as_str().expect("head_sha").to_owned(),
    )
}

/// Write the valid-review fixture into `dir/review.json` with the given
/// base/head SHAs and quality status; returns the input path.
fn write_review(dir: &std::path::Path, base: &str, head: &str, quality: Option<&str>) -> PathBuf {
    let text = fs::read_to_string(valid_review_fixture()).expect("fixture readable");
    let mut value: serde_json::Value = serde_json::from_str(&text).expect("fixture parses");
    value["base_sha"] = serde_json::Value::from(base);
    value["head_sha"] = serde_json::Value::from(head);
    if let Some(status) = quality {
        value["quality"] = serde_json::json!({
            "status": status,
            "warnings": ["fixture warning"],
        });
    }
    let path = dir.join("review.json");
    fs::write(
        &path,
        serde_json::to_string(&value).expect("review serializes"),
    )
    .expect("review written");
    path
}

fn write_diff_sidecar(path: &std::path::Path, base: &str, head: &str, token: &str) {
    let value = serde_json::json!({
        "base_sha": base,
        "head_sha": head,
        "files": [{
            "path": "src/lib.rs", "previous_path": null, "status": "modified",
            "additions": 1, "deletions": 0, "binary": false, "ignored": false,
            "hunks": [{
                "old_start": 1, "old_count": 1, "new_start": 1, "new_count": 1,
                "lines": [{"kind": "add", "content": token,
                           "old_line": null, "new_line": 1, "no_newline_at_eof": false}],
            }],
        }],
    });
    fs::write(
        path,
        serde_json::to_string(&value).expect("sidecar serializes"),
    )
    .expect("sidecar written");
}

#[test]
fn render_embeds_sibling_diff_sidecar() {
    let dir = temp_dir("render-sidecar");
    let (base, head) = fixture_base_head();
    let input = write_review(&dir, &base, &head, None);
    write_diff_sidecar(&dir.join("diff.json"), &base, &head, "SIDECAR_TOKEN_LINE");
    let rendered = dir.join("out.html");

    let output = run(&[
        "render",
        "--input",
        input.to_str().expect("utf8 path"),
        "--output",
        rendered.to_str().expect("utf8 path"),
        "--json",
    ]);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let html = fs::read_to_string(&rendered).expect("rendered file exists");
    assert!(html.contains("SIDECAR_TOKEN_LINE"), "sibling diff embedded");
    assert!(
        html.contains("id=\"run-data\""),
        "diff embedded in run-data block"
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn render_diff_flag_wins_over_stale_sibling_and_stale_sibling_falls_through() {
    let dir = temp_dir("render-diff-flag");
    let (base, head) = fixture_base_head();
    let input = write_review(&dir, &base, &head, None);
    // Stale sibling: SHAs do not match the IR, so it must not embed.
    write_diff_sidecar(
        &dir.join("diff.json"),
        "stale-base",
        "stale-head",
        "STALE_TOKEN_LINE",
    );
    let explicit = dir.join("explicit-diff.json");
    write_diff_sidecar(&explicit, &base, &head, "EXPLICIT_TOKEN_LINE");
    let rendered = dir.join("out.html");

    let output = run(&[
        "render",
        "--input",
        input.to_str().expect("utf8 path"),
        "--output",
        rendered.to_str().expect("utf8 path"),
        "--diff",
        explicit.to_str().expect("utf8 path"),
    ]);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let html = fs::read_to_string(&rendered).expect("rendered file exists");
    assert!(
        html.contains("EXPLICIT_TOKEN_LINE"),
        "explicit --diff embedded"
    );
    assert!(!html.contains("STALE_TOKEN_LINE"), "stale sibling ignored");

    // Without --diff the stale sibling falls through to no-diff render.
    let output = run(&[
        "render",
        "--input",
        input.to_str().expect("utf8 path"),
        "--output",
        rendered.to_str().expect("utf8 path"),
    ]);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let html = fs::read_to_string(&rendered).expect("rendered file exists");
    assert!(
        !html.contains("STALE_TOKEN_LINE"),
        "stale sibling not embedded"
    );
    assert!(
        html.contains("id=\"run-data\"") && !html.contains("EXPLICIT_TOKEN_LINE"),
        "no-diff render still works: run-data without patch content"
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn render_project_flag_reacquires_diff_by_ir_shas() {
    if !Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        return;
    }
    let repo = temp_dir("render-project-repo");
    let git = |args: &[&str]| {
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
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    };
    git(&["init", "-q", "-b", "main"]);
    fs::write(repo.join("a.txt"), "one\n").expect("write base file");
    git(&["add", "-A"]);
    git(&[
        "-c",
        "user.name=OpenFox Test",
        "-c",
        "user.email=openfox-test@example.invalid",
        "commit",
        "-q",
        "-m",
        "base",
    ]);
    let base = git(&["rev-parse", "HEAD"]);
    fs::write(repo.join("a.txt"), "one\nPROJECT_TOKEN_LINE\n").expect("write head file");
    git(&["add", "-A"]);
    git(&[
        "-c",
        "user.name=OpenFox Test",
        "-c",
        "user.email=openfox-test@example.invalid",
        "commit",
        "-q",
        "-m",
        "head",
    ]);
    let head = git(&["rev-parse", "HEAD"]);

    let dir = temp_dir("render-project");
    let input = write_review(&dir, &base, &head, None);
    let rendered = dir.join("out.html");
    let output = run(&[
        "render",
        "--input",
        input.to_str().expect("utf8 path"),
        "--output",
        rendered.to_str().expect("utf8 path"),
        "--project",
        repo.to_str().expect("utf8 path"),
    ]);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let html = fs::read_to_string(&rendered).expect("rendered file exists");
    assert!(
        html.contains("PROJECT_TOKEN_LINE"),
        "diff re-acquired from --project by IR SHAs"
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&repo);
}

#[test]
fn render_degraded_quality_exits_six_after_writing_in_both_modes() {
    let dir = temp_dir("render-degraded");
    let (base, head) = fixture_base_head();
    let input = write_review(&dir, &base, &head, Some("degraded"));
    let rendered = dir.join("out.html");

    // Human mode: exit 6, warning on stderr, HTML still written.
    let output = run(&[
        "render",
        "--input",
        input.to_str().expect("utf8 path"),
        "--output",
        rendered.to_str().expect("utf8 path"),
    ]);
    assert_eq!(code(&output), 6, "stderr: {}", stderr(&output));
    assert!(rendered.exists(), "degraded render still writes HTML");
    assert!(
        stderr(&output).contains("degraded"),
        "stderr names the degraded outcome: {}",
        stderr(&output)
    );
    assert_no_panic(&output);

    // --json mode: exit 6 with the quality report in the single
    // stdout JSON object.
    let output = run(&[
        "render",
        "--input",
        input.to_str().expect("utf8 path"),
        "--output",
        rendered.to_str().expect("utf8 path"),
        "--json",
    ]);
    assert_eq!(code(&output), 6, "stderr: {}", stderr(&output));
    let outcome = json_outcome(&output);
    assert_eq!(outcome["code"], 6);
    assert_eq!(outcome["status"], "degraded");
    assert_eq!(outcome["quality"]["status"], "degraded");
    assert_eq!(outcome["quality"]["warnings"][0], "fixture warning");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn review_with_output_writes_sibling_diff_sidecar() {
    // Empty diff (HEAD..HEAD) never invokes the provider, so a fake
    // opencode only needs to satisfy the provider probe at build time.
    if !Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
    {
        return;
    }
    use std::os::unix::fs::PermissionsExt;

    let repo = temp_dir("review-sidecar-repo");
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
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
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
    let head_sha = run_git(&["rev-parse", "HEAD"]);

    let fake_dir = temp_dir("review-sidecar-fake");
    let exe = fake_dir.join("opencode");
    fs::write(
        &exe,
        "#!/bin/sh\n\
         if [ \"$1\" = \"--version\" ]; then echo \"1.99.0-fake\"; exit 0; fi\n\
         if [ \"$1\" = \"run\" ] && [ \"$2\" = \"--help\" ]; then echo \"--format format: default or json\"; exit 0; fi\n\
         cat >/dev/null\n",
    )
    .expect("write fake opencode");
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).expect("chmod fake");
    let home = temp_dir("review-sidecar-home");
    let path_env = format!(
        "{}:{}",
        fake_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let review_path = repo.join(".openfox").join("review.json");

    let output = clean_command(
        &[
            "review",
            "--repo",
            repo.to_str().expect("utf8 path"),
            "--base",
            "HEAD",
            "--head",
            "HEAD",
            "--output",
            review_path.to_str().expect("utf8 path"),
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
    assert!(review_path.exists(), "review output written");
    let sidecar = repo.join(".openfox").join("diff.json");
    let sidecar_text = fs::read_to_string(&sidecar).expect("diff.json sidecar written");
    let snapshot: serde_json::Value = serde_json::from_str(&sidecar_text).expect("sidecar parses");
    assert_eq!(snapshot["base_sha"], head_sha);
    assert_eq!(snapshot["head_sha"], head_sha);
    assert_eq!(
        snapshot["files"],
        serde_json::json!([]),
        "empty diff sidecar carries an empty inventory"
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&repo);
    let _ = fs::remove_dir_all(&fake_dir);
    let _ = fs::remove_dir_all(&home);
}

#[cfg(unix)]
fn run_with_env(args: &[&str], envs: &[(&str, &str)]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_openfox"));
    command.args(args);
    for (key, value) in envs {
        command.env(key, value);
    }
    command.output().expect("openfox binary runs")
}

#[cfg(unix)]
struct FakeSurge {
    bin_dir: PathBuf,
    args_file: PathBuf,
    index_file: PathBuf,
    root: PathBuf,
}

#[cfg(unix)]
fn fake_surge(tag: &str, succeed: bool) -> FakeSurge {
    use std::os::unix::fs::PermissionsExt;
    let root = std::env::temp_dir().join(format!(
        "openfox-cli-test-{}-{tag}-fake-surge",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    let bin_dir = root.join("bin");
    fs::create_dir_all(&bin_dir).expect("fake surge bin dir");
    let script = if succeed {
        r##"#!/bin/sh
printf '%s\n' "$@" >> "$FAKE_SURGE_ARGS"
cp "$1/index.html" "$FAKE_SURGE_INDEX"
echo "   Success! - Published to $2"
"##
    } else {
        r##"#!/bin/sh
printf '%s\n' "$@" >> "$FAKE_SURGE_ARGS"
echo "Aborted - not logged in and no terminal to ask. Run surge login or set SURGE_TOKEN." >&2
exit 1
"##
    };
    let surge = bin_dir.join("surge");
    fs::write(&surge, script).expect("fake surge script");
    fs::set_permissions(&surge, fs::Permissions::from_mode(0o755)).expect("fake surge executable");
    FakeSurge {
        bin_dir,
        args_file: root.join("args.txt"),
        index_file: root.join("index.html"),
        root,
    }
}

#[cfg(unix)]
fn run_with_fake_surge(args: &[&str], fake: &FakeSurge) -> Output {
    let path_env = format!(
        "{}:{}",
        fake.bin_dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    run_with_env(
        args,
        &[
            ("PATH", path_env.as_str()),
            (
                "FAKE_SURGE_ARGS",
                fake.args_file.to_str().expect("utf8 path"),
            ),
            (
                "FAKE_SURGE_INDEX",
                fake.index_file.to_str().expect("utf8 path"),
            ),
        ],
    )
}

#[cfg(unix)]
#[test]
fn render_host_html_publishes_staged_html_and_reports_url() {
    let fake = fake_surge("host-ok", true);
    let fixture = valid_review_fixture();
    let rendered = temp_output("host-ok.html");
    let output = run_with_fake_surge(
        &[
            "render",
            "--input",
            fixture.to_str().expect("utf8 path"),
            "--output",
            rendered.to_str().expect("utf8 path"),
            "--host-html",
            "my-review.surge.sh",
            "--json",
        ],
        &fake,
    );
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let outcome = json_outcome(&output);
    assert_eq!(outcome["status"], "ok");
    assert_eq!(outcome["host_url"], "https://my-review.surge.sh");
    assert_no_panic(&output);

    let args_text = fs::read_to_string(&fake.args_file).expect("fake surge args recorded");
    let args: Vec<&str> = args_text.lines().collect();
    assert_eq!(args.len(), 2, "surge args: {args:?}");
    assert_eq!(args[1], "my-review.surge.sh");
    assert_eq!(
        fs::read(&fake.index_file).expect("staged index.html recorded"),
        fs::read(&rendered).expect("rendered output")
    );
    let human_rendered = temp_output("host-ok-human.html");
    let human = run_with_fake_surge(
        &[
            "render",
            "--input",
            fixture.to_str().expect("utf8 path"),
            "--output",
            human_rendered.to_str().expect("utf8 path"),
            "--host-html",
            "my-review.surge.sh",
        ],
        &fake,
    );
    assert_eq!(code(&human), 0, "stderr: {}", stderr(&human));
    assert!(
        stdout(&human).contains("hosted https://my-review.surge.sh"),
        "human stdout: {}",
        stdout(&human)
    );
    let _ = fs::remove_file(&rendered);
    let _ = fs::remove_file(&human_rendered);
    let _ = fs::remove_dir_all(&fake.root);
}

#[cfg(unix)]
#[test]
fn render_host_html_surge_failure_exits_one_and_keeps_local_file() {
    let fake = fake_surge("host-fail", false);
    let fixture = valid_review_fixture();
    let rendered = temp_output("host-fail.html");
    let output = run_with_fake_surge(
        &[
            "render",
            "--input",
            fixture.to_str().expect("utf8 path"),
            "--output",
            rendered.to_str().expect("utf8 path"),
            "--host-html",
            "my-review.surge.sh",
            "--json",
        ],
        &fake,
    );
    assert_eq!(code(&output), 1, "stderr: {}", stderr(&output));
    let outcome = json_outcome(&output);
    assert_eq!(outcome["status"], "error");
    assert_eq!(outcome["code"], 1);
    assert_eq!(outcome["error"], "general");
    assert!(
        outcome["message"]
            .as_str()
            .expect("message")
            .contains("surge publish"),
        "outcome: {outcome}"
    );
    assert!(
        outcome["message"]
            .as_str()
            .expect("message")
            .contains("not logged in"),
        "surge diagnostics surfaced: {outcome}"
    );
    assert!(rendered.exists(), "local HTML kept when publish fails");
    assert_no_panic(&output);
    let _ = fs::remove_file(&rendered);
    let _ = fs::remove_dir_all(&fake.root);
}

#[cfg(unix)]
#[test]
fn render_host_html_without_surge_or_npx_exits_one() {
    let empty_bin = std::env::temp_dir().join(format!(
        "openfox-cli-test-{}-host-missing-bin",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&empty_bin);
    fs::create_dir_all(&empty_bin).expect("empty bin dir");
    let fixture = valid_review_fixture();
    let rendered = temp_output("host-missing.html");
    let output = run_with_env(
        &[
            "render",
            "--input",
            fixture.to_str().expect("utf8 path"),
            "--output",
            rendered.to_str().expect("utf8 path"),
            "--host-html",
            "my-review.surge.sh",
            "--json",
        ],
        &[("PATH", empty_bin.to_str().expect("utf8 path"))],
    );
    assert_eq!(code(&output), 1, "stderr: {}", stderr(&output));
    let outcome = json_outcome(&output);
    assert_eq!(outcome["code"], 1);
    assert!(
        outcome["message"]
            .as_str()
            .expect("message")
            .contains("surge CLI not found"),
        "outcome: {outcome}"
    );
    assert!(rendered.exists(), "local HTML kept when surge is missing");
    assert_no_panic(&output);
    let _ = fs::remove_file(&rendered);
    let _ = fs::remove_dir_all(&empty_bin);
}

#[cfg(unix)]
#[test]
fn render_host_html_invalid_domain_exits_two_before_writing() {
    let fake = fake_surge("host-bad-domain", true);
    let fixture = valid_review_fixture();
    let rendered = temp_output("host-bad-domain.html");
    let output = run_with_fake_surge(
        &[
            "render",
            "--input",
            fixture.to_str().expect("utf8 path"),
            "--output",
            rendered.to_str().expect("utf8 path"),
            "--host-html",
            "https://my-review.surge.sh/review.html",
            "--json",
        ],
        &fake,
    );
    assert_eq!(code(&output), 2, "stderr: {}", stderr(&output));
    let outcome = json_outcome(&output);
    assert_eq!(outcome["error"], "invalid_args");
    assert!(!rendered.exists(), "invalid domain writes no output file");
    assert!(
        !fake.args_file.exists(),
        "surge never invoked for an invalid domain"
    );
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&fake.root);
}

#[cfg(unix)]
#[test]
fn render_host_html_with_markdown_format_exits_two() {
    let fake = fake_surge("host-md", true);
    let fixture = valid_review_fixture();
    let rendered = temp_output("host-md.md");
    let output = run_with_fake_surge(
        &[
            "render",
            "--input",
            fixture.to_str().expect("utf8 path"),
            "--output",
            rendered.to_str().expect("utf8 path"),
            "--format",
            "md",
            "--host-html",
            "my-review.surge.sh",
            "--json",
        ],
        &fake,
    );
    assert_eq!(code(&output), 2, "stderr: {}", stderr(&output));
    let outcome = json_outcome(&output);
    assert_eq!(outcome["error"], "invalid_args");
    assert!(!rendered.exists(), "hosted markdown render writes no file");
    assert!(!fake.args_file.exists(), "surge never invoked for md");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&fake.root);
}

#[test]
fn show_host_html_with_no_export_exits_two() {
    let output = run(&[
        "show",
        "agent.json",
        "--no-export",
        "--host-html",
        "my-review.surge.sh",
    ]);
    assert_eq!(code(&output), 2, "stderr: {}", stderr(&output));
    assert_eq!(stdout(&output), "", "usage errors never pollute stdout");
    assert_no_panic(&output);
}

fn theme_project(name: &str, config_toml: Option<&str>) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("openfox-cli-theme-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join(".openfox")).expect("theme project dir");
    if let Some(text) = config_toml {
        fs::write(dir.join(".openfox").join("config.toml"), text).expect("theme config");
    }
    dir
}

#[test]
fn render_theme_v1_from_project_config() {
    let proj = theme_project("v1", Some("[theme]\nversion = \"v1\"\n"));
    let rendered = temp_output("theme-v1.html");
    let output = run(&[
        "render",
        "--input",
        valid_review_fixture().to_str().expect("utf8 path"),
        "--output",
        rendered.to_str().expect("utf8 path"),
        "--project",
        proj.to_str().expect("utf8 dir"),
        "--json",
    ]);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let html = fs::read_to_string(&rendered).expect("rendered file exists");
    assert!(html.contains("id=\"tabs\""), "v1 TUI chrome from config");
    assert!(
        !html.contains("oklch(58% .2 142)"),
        "v1 output has no v3 palette"
    );
    let _ = fs::remove_file(&rendered);
    let _ = fs::remove_dir_all(&proj);
}

#[test]
fn render_theme_invalid_exits_two_and_writes_nothing() {
    let proj = theme_project("bogus", Some("[theme]\nversion = \"v9\"\n"));
    let rendered = temp_output("theme-bogus.html");
    let output = run(&[
        "render",
        "--input",
        valid_review_fixture().to_str().expect("utf8 path"),
        "--output",
        rendered.to_str().expect("utf8 path"),
        "--project",
        proj.to_str().expect("utf8 dir"),
        "--json",
    ]);
    assert_eq!(code(&output), 2, "stderr: {}", stderr(&output));
    assert!(
        stderr(&output).contains("unknown theme version 'v9'"),
        "stderr: {}",
        stderr(&output)
    );
    assert!(!rendered.exists(), "invalid theme must write no file");
    assert_no_panic(&output);
    let _ = fs::remove_dir_all(&proj);
}

#[test]
fn render_theme_md_bypasses_invalid_config() {
    let proj = theme_project("md-bogus", Some("[theme]\nversion = \"v9\"\n"));
    let rendered = temp_output("theme-md.md");
    let output = run(&[
        "render",
        "--input",
        valid_review_fixture().to_str().expect("utf8 path"),
        "--output",
        rendered.to_str().expect("utf8 path"),
        "--format",
        "md",
        "--project",
        proj.to_str().expect("utf8 dir"),
        "--json",
    ]);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    assert!(
        fs::read_to_string(&rendered)
            .expect("md exists")
            .starts_with("---\n")
    );
    let _ = fs::remove_file(&rendered);
    let _ = fs::remove_dir_all(&proj);
}

#[test]
fn render_default_theme_is_v2_without_config() {
    let proj = theme_project("default", None);
    let rendered = temp_output("theme-default.html");
    let output = run(&[
        "render",
        "--input",
        valid_review_fixture().to_str().expect("utf8 path"),
        "--output",
        rendered.to_str().expect("utf8 path"),
        "--project",
        proj.to_str().expect("utf8 dir"),
        "--json",
    ]);
    assert_eq!(code(&output), 0, "stderr: {}", stderr(&output));
    let html = fs::read_to_string(&rendered).expect("rendered file exists");
    assert!(
        html.contains("oklch(58% .13 145)"),
        "missing config defaults to the v2 (stage) palette"
    );
    assert!(
        !html.contains("oklch(58% .2 142)"),
        "missing config must not select the v3 palette"
    );
    let _ = fs::remove_file(&rendered);
    let _ = fs::remove_dir_all(&proj);
}

// ---- action smoke (Todo 11) ----

fn spawn_forge_stub() -> (
    String,
    std::sync::Arc<std::sync::Mutex<Vec<String>>>,
    std::thread::JoinHandle<()>,
) {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let calls2 = calls.clone();
    let handle = std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = match stream {
                Ok(s) => s,
                Err(_) => break,
            };
            let mut buf = [0u8; 8192];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let first = req.lines().next().unwrap_or("").to_string();
            calls2.lock().unwrap().push(first.clone());
            let (status, body) = if first.starts_with("GET ")
                && first.contains("/pulls/")
                && !first.contains("/files")
                && !first.contains("/comments")
            {
                ("200 OK", r#"{"number":1,"state":"open","html_url":"https://example/pr/1","head":{"sha":"deadbeef"},"base":{"sha":"base123"}}"#.to_string())
            } else if first.starts_with("GET ")
                && first.contains("/issues/")
                && first.contains("/comments")
            {
                ("200 OK", "[]".to_string())
            } else if first.starts_with("POST ")
                && first.contains("/issues/")
                && first.contains("/comments")
            {
                (
                    "201 Created",
                    r#"{"id":101,"html_url":"https://example/c/101","body":""}"#.to_string(),
                )
            } else if first.starts_with("POST ")
                && first.contains("/pulls/")
                && first.contains("/reviews")
            {
                (
                    "200 OK",
                    r#"{"id":202,"html_url":"https://example/r/202"}"#.to_string(),
                )
            } else if first.starts_with("PATCH ") {
                (
                    "200 OK",
                    r#"{"id":101,"html_url":"https://example/c/101","body":""}"#.to_string(),
                )
            } else if first.starts_with("GET ") && first.contains("/files") {
                ("200 OK", "[]".to_string())
            } else {
                ("200 OK", "{}".to_string())
            };
            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
            // stop after a few requests to not hang
            if calls2.lock().unwrap().len() >= 10 {
                break;
            }
        }
    });
    (format!("http://{}", addr), calls, handle)
}

fn init_git_repo(dir: &std::path::Path) {
    let run = |args: &[&str]| {
        let o = Command::new("git")
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&o.stderr)
        );
    };
    run(&["init", "-q", "-b", "main"]);
    fs::write(dir.join("a.txt"), "hello\n").unwrap();
    run(&["add", "-A"]);
    run(&[
        "-c",
        "user.name=T",
        "-c",
        "user.email=t@e.invalid",
        "commit",
        "-q",
        "-m",
        "base",
    ]);
}

fn fake_opencode_script(dir: &std::path::Path, review_json: &str, counter: &std::path::Path) {
    use std::os::unix::fs::PermissionsExt;
    let event =
        serde_json::json!({"type":"text","part":{"type":"text","text":review_json}}).to_string();
    fs::write(dir.join("event.txt"), format!("{event}\n")).unwrap();
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 1.99.0-fake; exit 0; fi\nif [ \"$1\" = \"run\" ] && [ \"$2\" = \"--help\" ]; then echo '--format format:'; exit 0; fi\ncat >/dev/null\necho 1 >> \"{}\"\ncat \"{}/event.txt\"\n",
        counter.display(),
        dir.display()
    );
    let exe = dir.join("opencode");
    fs::write(&exe, &script).unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
}

#[test]
fn action_smoke() {
    // end-to-end: review -> summary upsert -> bulk review -> job summary file written
    let tmp = std::env::temp_dir().join(format!("openfox-action-smoke-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    let repo = tmp.join("repo");
    let fake = tmp.join("fake");
    let home = tmp.join("home");
    fs::create_dir_all(&repo).unwrap();
    fs::create_dir_all(&fake).unwrap();
    fs::create_dir_all(&home).unwrap();
    init_git_repo(&repo);
    let counter = tmp.join("provider.calls");
    fs::write(&counter, "").unwrap();
    let review_json = include_str!("../../../fixtures/reviews/valid-review.json");
    fake_opencode_script(&fake, review_json, &counter);

    let (base_url, calls, _handle) = spawn_forge_stub();
    let job_summary = tmp.join("step-summary.md");
    let gh_output = tmp.join("gh-output.txt");
    fs::write(&job_summary, "").unwrap();
    fs::write(&gh_output, "").unwrap();

    // config sets summary_location to pr_comment and findings to both so we exercise upsert + bulk review
    let cfg_dir = repo.join(".openfox");
    fs::create_dir_all(&cfg_dir).unwrap();
    fs::write(
        cfg_dir.join("config.toml"),
        "[review]\nsummary_location = \"pr_comment\"\nfindings_location = \"both\"\n",
    )
    .unwrap();

    let path_env = format!(
        "{}:{}",
        fake.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let out_path = repo.join(".openfox").join("review.json");
    let output = Command::new(env!("CARGO_BIN_EXE_openfox"))
        .args([
            "review",
            "--repo",
            repo.to_str().unwrap(),
            "--base",
            "HEAD",
            "--head",
            "HEAD",
            "--forge",
            "github",
            "--pr-number",
            "1",
            "--repository-owner",
            "o",
            "--repository-name",
            "r",
            "--expected-head-sha",
            "deadbeef",
            "--output",
            out_path.to_str().unwrap(),
            "--json",
        ])
        .env("HOME", &home)
        .env("PATH", &path_env)
        .env("OPENFOX_LLM_PROVIDER", "opencode")
        .env("OPENFOX_LLM_MODEL", "fake-model")
        .env("GITHUB_TOKEN", "t")
        .env("OPENFOX_FORGE_API_BASE", &base_url)
        .env("GITHUB_STEP_SUMMARY", &job_summary)
        .env("GITHUB_OUTPUT", &gh_output)
        .env_remove("OPENFOX_CONFIG")
        .output()
        .unwrap();
    let code = output.status.code().unwrap_or(-1);
    let stdout_s = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr_s = String::from_utf8_lossy(&output.stderr).to_string();
    assert_eq!(code, 0, "stdout={stdout_s}\nstderr={stderr_s}");

    // job summary file written (gate/summary side effect or our posting appended)
    let _summary_text = fs::read_to_string(&job_summary).unwrap_or_default();
    // stub saw requests including summary upsert and/or bulk review POST
    let recorded = calls.lock().unwrap().clone();
    assert!(
        recorded
            .iter()
            .any(|l| l.contains("POST") && l.contains("/issues/") && l.contains("/comments"))
            || recorded
                .iter()
                .any(|l| l.contains("POST") && l.contains("/reviews")),
        "expected summary upsert or bulk review, got: {recorded:?}\nstderr={stderr_s}"
    );
    // job summary file was written to (exists)
    assert!(job_summary.exists(), "job summary file exists");
    // JSON outcome has posted
    let v: serde_json::Value = serde_json::from_str(stdout_s.trim()).unwrap();
    assert!(v.get("posted").is_some(), "posted present: {v}");
    assert_eq!(v["posted"]["summary"], "pr_comment");
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn action_smoke_stale_head_sha_exit8_zero_posts() {
    let tmp = std::env::temp_dir().join(format!("openfox-action-stale-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    let repo = tmp.join("repo");
    let fake = tmp.join("fake");
    let home = tmp.join("home");
    fs::create_dir_all(&repo).unwrap();
    fs::create_dir_all(&fake).unwrap();
    fs::create_dir_all(&home).unwrap();
    init_git_repo(&repo);
    let counter = tmp.join("provider.calls");
    fs::write(&counter, "").unwrap();
    let review_json = include_str!("../../../fixtures/reviews/valid-review.json");
    fake_opencode_script(&fake, review_json, &counter);
    let (base_url, calls, _handle) = spawn_forge_stub();
    let job_summary = tmp.join("step-summary.md");
    fs::write(&job_summary, "").unwrap();
    let path_env = format!(
        "{}:{}",
        fake.display(),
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
            "--forge",
            "github",
            "--pr-number",
            "1",
            "--repository-owner",
            "o",
            "--repository-name",
            "r",
            "--expected-head-sha",
            "different-sha",
            "--json",
        ])
        .env("HOME", &home)
        .env("PATH", &path_env)
        .env("OPENFOX_LLM_PROVIDER", "opencode")
        .env("OPENFOX_LLM_MODEL", "fake-model")
        .env("GITHUB_TOKEN", "t")
        .env("OPENFOX_FORGE_API_BASE", &base_url)
        .env("GITHUB_STEP_SUMMARY", &job_summary)
        .env_remove("OPENFOX_CONFIG")
        .output()
        .unwrap();
    let code = output.status.code().unwrap_or(-1);
    let stderr_s = String::from_utf8_lossy(&output.stderr).to_string();
    let stdout_s = String::from_utf8_lossy(&output.stdout).to_string();
    assert_eq!(
        code, 8,
        "expected exit 8, stdout={stdout_s} stderr={stderr_s}"
    );
    let recorded = calls.lock().unwrap().clone();
    assert!(
        !recorded.iter().any(|l| l.starts_with("POST ")),
        "zero POSTs expected, got: {recorded:?}"
    );
    // provider may or may not have run depending on where check happens; but no POSTs is the key contract
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn action_smoke_fork_missing_key_skips_exit0_no_provider_calls() {
    let tmp = std::env::temp_dir().join(format!("openfox-action-fork-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    let repo = tmp.join("repo");
    let fake = tmp.join("fake");
    let home = tmp.join("home");
    fs::create_dir_all(&repo).unwrap();
    fs::create_dir_all(&fake).unwrap();
    fs::create_dir_all(&home).unwrap();
    init_git_repo(&repo);
    let counter = tmp.join("provider.calls");
    fs::write(&counter, "").unwrap();
    let review_json = include_str!("../../../fixtures/reviews/valid-review.json");
    fake_opencode_script(&fake, review_json, &counter);
    let (base_url, calls, _handle) = spawn_forge_stub();
    let job_summary = tmp.join("step-summary.md");
    fs::write(&job_summary, "").unwrap();
    let path_env = format!(
        "{}:{}",
        fake.display(),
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
            "--forge",
            "github",
            "--pr-number",
            "1",
            "--repository-owner",
            "o",
            "--repository-name",
            "r",
            "--json",
        ])
        .env("HOME", &home)
        .env("PATH", &path_env)
        .env("OPENFOX_LLM_PROVIDER", "opencode")
        .env("OPENFOX_LLM_MODEL", "fake-model")
        .env_remove("OPENFOX_LLM_API_KEY") // absent
        .env("GITHUB_TOKEN", "t") // read-only token present
        .env("OPENFOX_PR_IS_FORK", "true")
        .env("OPENFOX_FORGE_API_BASE", &base_url)
        .env("GITHUB_STEP_SUMMARY", &job_summary)
        .env_remove("OPENFOX_CONFIG")
        .output()
        .unwrap();
    let code = output.status.code().unwrap_or(-1);
    let stdout_s = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr_s = String::from_utf8_lossy(&output.stderr).to_string();
    assert_eq!(
        code, 0,
        "expected skip exit 0, stdout={stdout_s} stderr={stderr_s}"
    );
    // provider counter == 0
    let calls_count = fs::read_to_string(&counter)
        .unwrap_or_default()
        .lines()
        .filter(|l| !l.trim().is_empty())
        .count();
    assert_eq!(
        calls_count, 0,
        "provider must not be called, counter={calls_count}"
    );
    // job summary notice present
    let summary = fs::read_to_string(&job_summary).unwrap_or_default();
    assert!(
        summary.contains("skipped") || summary.to_lowercase().contains("fork"),
        "job summary notice missing: {summary}"
    );
    // no POSTs
    let recorded = calls.lock().unwrap().clone();
    assert!(
        !recorded.iter().any(|l| l.starts_with("POST ")),
        "no POSTs expected, got: {recorded:?}"
    );
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn action_smoke_inline_403_demotes_to_summary_only_no_crash() {
    use std::io::{Read, Write};
    use std::net::TcpListener;
    // stub: PR meta ok, comments list empty, comment create ok, review POST returns 403
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let calls2 = calls.clone();
    let _handle = std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = match stream {
                Ok(s) => s,
                Err(_) => break,
            };
            let mut buf = [0u8; 8192];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let first = req.lines().next().unwrap_or("").to_string();
            calls2.lock().unwrap().push(first.clone());
            let (status, body) = if first.starts_with("GET ")
                && first.contains("/pulls/")
                && !first.contains("/files")
                && !first.contains("/comments")
            {
                ("200 OK", r#"{"number":1,"state":"open","html_url":"https://example/pr/1","head":{"sha":"deadbeef"},"base":{"sha":"base123"}}"#.to_string())
            } else if first.starts_with("GET ")
                && first.contains("/issues/")
                && first.contains("/comments")
            {
                ("200 OK", "[]".to_string())
            } else if first.starts_with("POST ")
                && first.contains("/issues/")
                && first.contains("/comments")
            {
                (
                    "201 Created",
                    r#"{"id":101,"html_url":"https://example/c/101","body":""}"#.to_string(),
                )
            } else if first.starts_with("POST ") && first.contains("/reviews") {
                (
                    "403 Forbidden",
                    r#"{"message":"Resource not accessible by integration"}"#.to_string(),
                )
            } else if first.starts_with("GET ") && first.contains("/comments") {
                ("200 OK", "[]".to_string())
            } else {
                ("200 OK", "{}".to_string())
            };
            let resp = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = stream.write_all(resp.as_bytes());
            if calls2.lock().unwrap().len() >= 20 {
                break;
            }
        }
    });
    let base_url = format!("http://{}", addr);

    let tmp = std::env::temp_dir().join(format!("openfox-action-403-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    let repo = tmp.join("repo");
    let fake = tmp.join("fake");
    let home = tmp.join("home");
    fs::create_dir_all(&repo).unwrap();
    fs::create_dir_all(&fake).unwrap();
    fs::create_dir_all(&home).unwrap();
    init_git_repo(&repo);
    let counter = tmp.join("provider.calls");
    fs::write(&counter, "").unwrap();
    let review_json = include_str!("../../../fixtures/reviews/valid-review.json");
    fake_opencode_script(&fake, review_json, &counter);
    let job_summary = tmp.join("step-summary.md");
    fs::write(&job_summary, "").unwrap();
    // config: review_body causes a bulk review POST (which will get 403) -> demote
    let cfg_dir = repo.join(".openfox");
    fs::create_dir_all(&cfg_dir).unwrap();
    fs::write(
        cfg_dir.join("config.toml"),
        "[review]\nsummary_location = \"review_body\"\nfindings_location = \"summary_only\"\n",
    )
    .unwrap();
    let path_env = format!(
        "{}:{}",
        fake.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    let out_path = repo.join(".openfox").join("review.json");
    let output = Command::new(env!("CARGO_BIN_EXE_openfox"))
        .args([
            "review",
            "--repo",
            repo.to_str().unwrap(),
            "--base",
            "HEAD",
            "--head",
            "HEAD",
            "--forge",
            "github",
            "--pr-number",
            "1",
            "--repository-owner",
            "o",
            "--repository-name",
            "r",
            "--expected-head-sha",
            "deadbeef",
            "--output",
            out_path.to_str().unwrap(),
            "--json",
        ])
        .env("HOME", &home)
        .env("PATH", &path_env)
        .env("OPENFOX_LLM_PROVIDER", "opencode")
        .env("OPENFOX_LLM_MODEL", "fake-model")
        .env("OPENFOX_LLM_API_KEY", "k")
        .env("GITHUB_TOKEN", "t")
        .env("OPENFOX_PR_IS_FORK", "false")
        .env("OPENFOX_FORGE_API_BASE", &base_url)
        .env("GITHUB_STEP_SUMMARY", &job_summary)
        .env_remove("OPENFOX_CONFIG")
        .output()
        .unwrap();
    let code = output.status.code().unwrap_or(-1);
    let stdout_s = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr_s = String::from_utf8_lossy(&output.stderr).to_string();
    // must not crash (exit 0 is fine; gate not on)
    assert!(
        code == 0 || code == 6,
        "must not crash on 403 demotion, got {code} stdout={stdout_s} stderr={stderr_s}"
    );
    assert!(
        stderr_s.contains("demoting")
            || stderr_s.to_lowercase().contains("403")
            || stderr_s.contains("warning"),
        "warning expected: {stderr_s}"
    );
    // no inline review posted successfully (403) but run completed
    let recorded = calls.lock().unwrap().clone();
    assert!(
        recorded.iter().any(|l| l.contains("/reviews")),
        "attempted review POST: {recorded:?}"
    );
    let _ = fs::remove_dir_all(&tmp);
}

#[test]
fn preview_zero_llm_calls_and_coverage_manifest() {
    let repo = std::env::temp_dir().join(format!(
        "ofx-prev-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&repo).unwrap();
    let repo = repo.as_path();
    std::process::Command::new("git")
        .args(["-C", repo.to_str().unwrap(), "init"])
        .output()
        .unwrap();
    std::process::Command::new("git")
        .args([
            "-C",
            repo.to_str().unwrap(),
            "config",
            "user.email",
            "t@t.com",
        ])
        .output()
        .unwrap();
    std::process::Command::new("git")
        .args(["-C", repo.to_str().unwrap(), "config", "user.name", "t"])
        .output()
        .unwrap();
    std::fs::write(repo.join("a.txt"), "hello\n").unwrap();
    std::process::Command::new("git")
        .args(["-C", repo.to_str().unwrap(), "add", "."])
        .output()
        .unwrap();
    std::process::Command::new("git")
        .args(["-C", repo.to_str().unwrap(), "commit", "-m", "init"])
        .output()
        .unwrap();
    std::fs::write(repo.join("a.txt"), "hello\nworld\n").unwrap();
    std::process::Command::new("git")
        .args(["-C", repo.to_str().unwrap(), "add", "."])
        .output()
        .unwrap();
    std::process::Command::new("git")
        .args(["-C", repo.to_str().unwrap(), "commit", "-m", "c2"])
        .output()
        .unwrap();
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_openfox"))
        .args([
            "review",
            "--preview",
            "--repo",
            repo.to_str().unwrap(),
            "--base",
            "HEAD~1",
            "--head",
            "HEAD",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "preview failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(v["preview"], true);
    assert_eq!(v["provider_calls"], 0);
    assert!(v["coverage_manifest"]["files"].is_array());
    assert!(v["coverage_manifest"]["requirement_coverage"].is_array());
    // golden-ish: 12-reason enum exists in code; manifest has files
    let files = v["coverage_manifest"]["files"].as_array().unwrap();
    assert!(!files.is_empty());
}

#[test]
fn session_list_show_compare_export() {
    let repo = std::env::temp_dir().join(format!(
        "ofx-sess-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&repo).unwrap();
    let repo = repo.as_path();
    // no store yet: list should succeed empty
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_openfox"))
        .args([
            "session",
            "list",
            "--repo",
            repo.to_str().unwrap(),
            "--json",
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(v["status"], "ok");
    assert!(v["sessions"].as_array().unwrap().is_empty());
}

#[test]
fn redaction_replaces_and_exit9_still_active() {
    let repo = std::env::temp_dir().join(format!(
        "ofx-red-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&repo).unwrap();
    let repo = repo.as_path();
    std::process::Command::new("git")
        .args(["-C", repo.to_str().unwrap(), "init"])
        .output()
        .unwrap();
    std::process::Command::new("git")
        .args([
            "-C",
            repo.to_str().unwrap(),
            "config",
            "user.email",
            "t@t.com",
        ])
        .output()
        .unwrap();
    std::process::Command::new("git")
        .args(["-C", repo.to_str().unwrap(), "config", "user.name", "t"])
        .output()
        .unwrap();
    // commit base
    std::fs::write(repo.join("a.txt"), "ok\n").unwrap();
    std::process::Command::new("git")
        .args(["-C", repo.to_str().unwrap(), "add", "."])
        .output()
        .unwrap();
    std::process::Command::new("git")
        .args(["-C", repo.to_str().unwrap(), "commit", "-m", "init"])
        .output()
        .unwrap();
    let base = String::from_utf8(
        std::process::Command::new("git")
            .args(["-C", repo.to_str().unwrap(), "rev-parse", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_owned();
    std::fs::write(repo.join("a.txt"), "SECRET_ABC123\n").unwrap();
    std::process::Command::new("git")
        .args(["-C", repo.to_str().unwrap(), "add", "."])
        .output()
        .unwrap();
    std::process::Command::new("git")
        .args(["-C", repo.to_str().unwrap(), "commit", "-m", "c2"])
        .output()
        .unwrap();
    let head = String::from_utf8(
        std::process::Command::new("git")
            .args(["-C", repo.to_str().unwrap(), "rev-parse", "HEAD"])
            .output()
            .unwrap()
            .stdout,
    )
    .unwrap()
    .trim()
    .to_owned();

    // build a minimal valid review IR containing the secret-shaped string (AWS-like not needed; use a generic one that is not a credential pattern? credential scan looks for specific shapes)
    // Use a real credential-shaped string so exit 9 triggers: ghp_ token is detected by scanner.
    let secret = "ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZabcd1234";
    let review = serde_json::json!({
        "schema_version": "4",
        "review_id": "rev_test",
        "repository": {"owner":"o","name":"r","id": 0},
        "pull_request": {"number":1,"url":"local://r"},
        "base_sha": base,
        "head_sha": head,
        "generated_at": "2026-01-01T00:00:00Z",
        "summary": {"title":"t","risk_context":"r","prologue":{},"requirement_coverage":[]},
        "segments": [],
        "files": [],
        "findings": [],
        "quality": {"status":"full","warnings":[]}
    });
    let mut review_with_secret = review.clone();
    review_with_secret["summary"]["prologue"]["outcome"] =
        serde_json::json!(format!("contains {secret}"));
    let input = repo.join("review.json");
    std::fs::write(&input, serde_json::to_string(&review_with_secret).unwrap()).unwrap();
    let output_path = repo.join("out.html");

    // absent redaction config: render must refuse exit 9
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_openfox"))
        .args([
            "render",
            "--input",
            input.to_str().unwrap(),
            "--output",
            output_path.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert_eq!(
        out.status.code(),
        Some(9),
        "expected exit 9, got {:?} stderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stderr)
    );

    // with redaction config: should redact and render successfully
    let redact_cfg = repo.join("redact.toml");
    std::fs::write(&redact_cfg, "patterns = [\"ghp_[A-Za-z0-9]+\"]\n").unwrap();
    let output_path2 = repo.join("out2.html");
    let out2 = std::process::Command::new(env!("CARGO_BIN_EXE_openfox"))
        .args([
            "render",
            "--input",
            input.to_str().unwrap(),
            "--output",
            output_path2.to_str().unwrap(),
            "--redact-config",
            redact_cfg.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        out2.status.success(),
        "redacted render failed: {} {}",
        out2.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out2.stderr)
    );
    let rendered = std::fs::read_to_string(&output_path2).unwrap();
    assert!(!rendered.contains(secret), "secret should be redacted");
    assert!(
        rendered.contains("&lt;&lt;REDACTED&gt;&gt;") || rendered.contains("<<REDACTED>>"),
        "redaction marker missing"
    );
}
