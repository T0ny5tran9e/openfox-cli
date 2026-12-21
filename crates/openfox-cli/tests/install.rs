//! Binary-level contract tests for the `openfox install` subcommand.
//!
//! Every test drives the real binary via `CARGO_BIN_EXE_openfox` in a
//! fresh temp project + home and asserts exit code, the `--json`
//! envelope, and the files on disk immediately after the synchronous
//! `.output()` wait returns.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn run_in(args: &[String], cwd: &Path, home: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_openfox"))
        .args(args)
        .current_dir(cwd)
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME")
        .env_remove("OPENFOX_USER_CONFIG")
        .output()
        .expect("openfox binary runs")
}

fn run_in_xdg(args: &[String], cwd: &Path, home: &Path, xdg: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_openfox"))
        .args(args)
        .current_dir(cwd)
        .env("HOME", home)
        .env("XDG_CONFIG_HOME", xdg)
        .env_remove("OPENFOX_USER_CONFIG")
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

/// Parse stdout as a single JSON value; `from_str` rejects trailing data,
/// so success proves stdout held exactly one JSON object and nothing else.
fn json_outcome(output: &Output) -> serde_json::Value {
    let text = stdout(output);
    serde_json::from_str(text.trim()).expect("stdout is exactly one JSON value")
}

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

#[test]
fn install_opencode_project_writes_command_files() {
    let proj = temp_dir("install-opencode-proj");
    let home = temp_dir("install-opencode-home");
    let args: Vec<String> = vec![
        "install".to_owned(),
        "opencode".to_owned(),
        "--project".to_owned(),
        proj.to_string_lossy().into_owned(),
        "--json".to_owned(),
    ];
    let out = run_in(&args, &proj, &home);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let json = json_outcome(&out);
    assert_eq!(json["agent"], "opencode");
    assert_eq!(json["scope"], "project");
    assert_eq!(json["skill"], "openfox-review");
    let installed = json["installed"].as_array().expect("installed is array");
    assert_eq!(installed.len(), 2);

    let segment = proj.join(".opencode/commands/openfox-partition.md");
    let segment_text = fs::read_to_string(&segment).expect("openfox-partition.md exists");
    assert!(
        !segment_text.is_empty(),
        "openfox-partition.md is non-empty"
    );
    assert!(
        segment_text.contains("# OpenFox segment"),
        "openfox-partition.md contains its heading"
    );
    let resolve = proj.join(".opencode/commands/openfox-resolve.md");
    let resolve_text = fs::read_to_string(&resolve).expect("openfox-resolve.md exists");
    assert!(!resolve_text.is_empty(), "openfox-resolve.md is non-empty");
    assert!(
        resolve_text.contains("# OpenFox resolve"),
        "openfox-resolve.md contains its heading"
    );
}

#[test]
fn install_claude_code_project_writes_skill() {
    let proj = temp_dir("install-claude-proj");
    let home = temp_dir("install-claude-home");
    let args: Vec<String> = vec![
        "install".to_owned(),
        "claude-code".to_owned(),
        "--project".to_owned(),
        proj.to_string_lossy().into_owned(),
        "--json".to_owned(),
    ];
    let out = run_in(&args, &proj, &home);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));

    let skill = proj.join(".claude/skills/openfox-review/SKILL.md");
    let text = fs::read_to_string(&skill).expect("SKILL.md exists");
    assert!(
        text.contains("name: openfox-review"),
        "SKILL.md carries the openfox-review frontmatter name"
    );
}

#[test]
fn install_pi_project_writes_skill() {
    let proj = temp_dir("install-pi-proj");
    let home = temp_dir("install-pi-home");
    let args: Vec<String> = vec![
        "install".to_owned(),
        "pi".to_owned(),
        "--project".to_owned(),
        proj.to_string_lossy().into_owned(),
        "--json".to_owned(),
    ];
    let out = run_in(&args, &proj, &home);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));

    let skill = proj.join(".agents/skills/openfox-review/SKILL.md");
    let text = fs::read_to_string(&skill).expect("SKILL.md exists");
    assert!(
        text.contains("name: openfox-review"),
        "SKILL.md carries the openfox-review frontmatter name"
    );
}

#[test]
fn install_cursor_project_writes_rule() {
    let proj = temp_dir("install-cursor-proj");
    let home = temp_dir("install-cursor-home");
    let args: Vec<String> = vec![
        "install".to_owned(),
        "cursor".to_owned(),
        "--project".to_owned(),
        proj.to_string_lossy().into_owned(),
        "--json".to_owned(),
    ];
    let out = run_in(&args, &proj, &home);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));

    let rule = proj.join(".cursor/rules/openfox-review.mdc");
    let text = fs::read_to_string(&rule).expect("openfox-review.mdc exists");
    assert!(text.contains("description:"), "rule has a description");
    assert!(text.contains("alwaysApply: false"), "rule is opt-in");
    assert!(
        text.contains("# OpenFox review"),
        "rule carries the skill body"
    );
}

#[test]
fn install_global_writes_under_home() {
    for agent in ["opencode", "claude-code", "pi", "cursor"] {
        let proj_name = format!("install-global-{agent}-proj");
        let home_name = format!("install-global-{agent}-home");
        let proj = temp_dir(&proj_name);
        let home = temp_dir(&home_name);
        let args: Vec<String> = vec![
            "install".to_owned(),
            agent.to_owned(),
            "--scope".to_owned(),
            "global".to_owned(),
            "--project".to_owned(),
            proj.to_string_lossy().into_owned(),
        ];
        let out = run_in(&args, &proj, &home);
        assert_eq!(code(&out), 0, "agent {agent} stderr: {}", stderr(&out));

        let target = match agent {
            "opencode" => home.join(".config/opencode/commands/openfox-partition.md"),
            "claude-code" => home.join(".claude/skills/openfox-review/SKILL.md"),
            "pi" => home.join(".agents/skills/openfox-review/SKILL.md"),
            "cursor" => home.join(".cursor/rules/openfox-review.mdc"),
            other => panic!("unexpected agent {other}"),
        };
        assert!(target.exists(), "{agent} installs {target:?} under home");
        for stray in [".opencode", ".claude", ".agents", ".cursor"] {
            assert!(
                !proj.join(stray).exists(),
                "{agent} global install writes nothing into project {stray}"
            );
        }
    }
}

#[test]
fn install_global_opencode_honors_xdg_config_home() {
    let proj = temp_dir("install-xdg-proj");
    let home = temp_dir("install-xdg-home");
    let root = temp_dir("install-xdg-root");
    let xdg = root.join("xdgcfg");
    fs::create_dir_all(&xdg).expect("create xdg dir");
    let args: Vec<String> = vec![
        "install".to_owned(),
        "opencode".to_owned(),
        "--scope".to_owned(),
        "global".to_owned(),
        "--project".to_owned(),
        proj.to_string_lossy().into_owned(),
        "--json".to_owned(),
    ];
    let out = run_in_xdg(&args, &proj, &home, &xdg);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));

    assert!(
        xdg.join("opencode/commands/openfox-partition.md").exists(),
        "opencode global install honors XDG_CONFIG_HOME"
    );
    assert!(
        !home.join(".config/opencode").exists(),
        "opencode global install does not fall back to ~/.config/opencode"
    );
}

#[test]
fn install_dry_run_writes_nothing() {
    let proj = temp_dir("install-dry-run-proj");
    let home = temp_dir("install-dry-run-home");
    let args: Vec<String> = vec![
        "install".to_owned(),
        "opencode".to_owned(),
        "--project".to_owned(),
        proj.to_string_lossy().into_owned(),
        "--dry-run".to_owned(),
        "--json".to_owned(),
    ];
    let out = run_in(&args, &proj, &home);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let json = json_outcome(&out);
    assert_eq!(json["dry_run"], true);
    let installed = json["installed"].as_array().expect("installed is array");
    assert_eq!(installed.len(), 2);
    assert_eq!(installed[0]["action"], "create");
    assert!(
        !proj.join(".opencode").exists(),
        "dry run writes nothing into the project"
    );
}

#[test]
fn install_existing_without_force_refuses() {
    let proj = temp_dir("install-refuse-proj");
    let home = temp_dir("install-refuse-home");
    let target = proj.join(".claude/skills/openfox-review/SKILL.md");
    fs::create_dir_all(target.parent().expect("target has a parent"))
        .expect("create sentinel parent dir");
    fs::write(&target, "sentinel\n").expect("write sentinel");

    let args: Vec<String> = vec![
        "install".to_owned(),
        "claude-code".to_owned(),
        "--project".to_owned(),
        proj.to_string_lossy().into_owned(),
        "--json".to_owned(),
    ];
    let out = run_in(&args, &proj, &home);
    assert_eq!(code(&out), 1, "stdout: {}", stdout(&out));
    let json = json_outcome(&out);
    assert_eq!(json["code"], 1);
    assert_eq!(json["error"], "general");
    let message = json["message"].as_str().expect("message is a string");
    assert!(
        message.contains("refusing to overwrite"),
        "message explains the refusal: {message}"
    );
    assert_eq!(
        fs::read_to_string(&target).expect("sentinel still readable"),
        "sentinel\n"
    );
}

#[test]
fn install_force_overwrites_existing() {
    let proj = temp_dir("install-force-proj");
    let home = temp_dir("install-force-home");
    let target = proj.join(".claude/skills/openfox-review/SKILL.md");
    fs::create_dir_all(target.parent().expect("target has a parent"))
        .expect("create sentinel parent dir");
    fs::write(&target, "sentinel\n").expect("write sentinel");

    let args: Vec<String> = vec![
        "install".to_owned(),
        "claude-code".to_owned(),
        "--project".to_owned(),
        proj.to_string_lossy().into_owned(),
        "--force".to_owned(),
        "--json".to_owned(),
    ];
    let out = run_in(&args, &proj, &home);
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));

    let text = fs::read_to_string(&target).expect("SKILL.md exists");
    assert_ne!(text, "sentinel\n");
    assert!(
        text.contains("name: openfox-review"),
        "SKILL.md carries the openfox-review frontmatter name"
    );
}

#[test]
fn install_unknown_agent_exit_2() {
    let proj = temp_dir("install-unknown-agent-proj");
    let home = temp_dir("install-unknown-agent-home");
    let args: Vec<String> = vec!["install".to_owned(), "wat".to_owned(), "--json".to_owned()];
    let out = run_in(&args, &proj, &home);
    assert_eq!(code(&out), 2, "stdout: {}", stdout(&out));
    let json = json_outcome(&out);
    assert_eq!(json["code"], 2);
    assert_eq!(json["error"], "invalid_args");
}

#[test]
fn install_unknown_skill_exit_2() {
    let proj = temp_dir("install-unknown-skill-proj");
    let home = temp_dir("install-unknown-skill-home");
    let args: Vec<String> = vec![
        "install".to_owned(),
        "opencode".to_owned(),
        "--skill".to_owned(),
        "nope".to_owned(),
        "--json".to_owned(),
    ];
    let out = run_in(&args, &proj, &home);
    assert_eq!(code(&out), 2, "stdout: {}", stdout(&out));
    let json = json_outcome(&out);
    assert_eq!(json["code"], 2);
    assert_eq!(json["error"], "invalid_args");
}

#[test]
fn install_preflight_refuses_before_any_write() {
    let proj = temp_dir("install-preflight-proj");
    let home = temp_dir("install-preflight-home");
    let sentinel = proj.join(".opencode/commands/openfox-resolve.md");
    fs::create_dir_all(sentinel.parent().expect("sentinel has a parent"))
        .expect("create sentinel parent dir");
    fs::write(&sentinel, "sentinel\n").expect("write sentinel");

    let args: Vec<String> = vec![
        "install".to_owned(),
        "opencode".to_owned(),
        "--project".to_owned(),
        proj.to_string_lossy().into_owned(),
        "--json".to_owned(),
    ];
    let out = run_in(&args, &proj, &home);
    assert_eq!(code(&out), 1, "stdout: {}", stdout(&out));
    assert!(
        !proj
            .join(".opencode/commands/openfox-partition.md")
            .exists(),
        "preflight refusal writes no command files at all"
    );
    assert_eq!(
        fs::read_to_string(&sentinel).expect("sentinel still readable"),
        "sentinel\n"
    );
}
