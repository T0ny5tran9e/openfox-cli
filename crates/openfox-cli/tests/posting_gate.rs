use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static COUNTER: AtomicU64 = AtomicU64::new(0);
fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "openfox-pg-{label}-{}-{nanos}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}
fn clean_command(args: &[&str], cwd: &Path, home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_openfox"));
    cmd.args(args)
        .current_dir(cwd)
        .env("HOME", home)
        .env_remove("OPENFOX_CONFIG")
        .env_remove("OPENFOX_LLM_PROVIDER")
        .env_remove("OPENFOX_LLM_MODEL")
        .env_remove("OPENFOX_LLM_BASE_URL")
        .env_remove("OPENFOX_LLM_API_KEY_ENV")
        .env_remove("OPENFOX_LLM_TIMEOUT_SECONDS")
        .env_remove("OPENFOX_LLM_MAX_OUTPUT_BYTES")
        .env_remove("OPENFOX_LLM_FALLBACK_ENABLED")
        .env_remove("OPENFOX_LLM_FALLBACK_PROVIDERS")
        .env_remove("GITHUB_STEP_SUMMARY")
        .env_remove("GITHUB_OUTPUT");
    cmd
}
fn code(o: &Output) -> i32 {
    o.status.code().unwrap_or(-1)
}
fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}
fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}
fn has_git() -> bool {
    Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success())
}

fn init_repo() -> PathBuf {
    let repo = temp_dir("repo");
    let run = |args: &[&str]| {
        let o = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    };
    run(&["init", "-q", "-b", "main"]);
    fs::write(repo.join("a.txt"), "hello\n").unwrap();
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
    repo
}

fn fake_opencode(review_json: &str) -> (PathBuf, String) {
    use std::os::unix::fs::PermissionsExt;
    let dir = temp_dir("fake");
    let event =
        serde_json::json!({"type":"text","part":{"type":"text","text":review_json}}).to_string();
    fs::write(dir.join("event.txt"), format!("{event}\n")).unwrap();
    let script = format!(
        "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 1.99.0-fake; exit 0; fi\nif [ \"$1\" = \"run\" ] && [ \"$2\" = \"--help\" ]; then echo '--format format:'; exit 0; fi\ncat >/dev/null\ncat \"{}/event.txt\"\n",
        dir.display()
    );
    let exe = dir.join("opencode");
    fs::write(&exe, script).unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
    let path_env = format!(
        "{}:{}",
        dir.display(),
        std::env::var("PATH").unwrap_or_default()
    );
    (dir, path_env)
}

#[test]
fn file_output_json_contains_posted_and_stdout_is_raw_ir() {
    if !has_git() {
        return;
    }
    let repo = init_repo();
    let home = temp_dir("home");
    let (fake_dir, path_env) =
        fake_opencode(include_str!("../../../fixtures/reviews/valid-review.json"));
    let out_path = repo.join(".openfox").join("review.json");
    // file-output mode
    let out = clean_command(
        &[
            "review",
            "--repo",
            repo.to_str().unwrap(),
            "--base",
            "HEAD",
            "--head",
            "HEAD",
            "--output",
            out_path.to_str().unwrap(),
            "--json",
        ],
        &repo,
        &home,
    )
    .env("PATH", &path_env)
    .env("OPENFOX_LLM_PROVIDER", "opencode")
    .output()
    .unwrap();
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    let v: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(v["status"], "ok");
    assert!(v["posted"].is_object(), "file-output must have posted: {v}");
    assert_eq!(v["posted"]["gate"], "off");
    assert_eq!(v["posted"]["inline_count"], 0);

    // stdout mode (raw IR, no outcome keys)
    let out2 = clean_command(
        &[
            "review",
            "--repo",
            repo.to_str().unwrap(),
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
    .output()
    .unwrap();
    assert_eq!(code(&out2), 0, "stderr: {}", stderr(&out2));
    let v2: serde_json::Value = serde_json::from_str(&stdout(&out2)).unwrap();
    assert!(v2.get("schema_version").is_some(), "raw IR");
    assert!(
        v2.get("posted").is_none(),
        "stdout must NOT have posted: {v2}"
    );
    assert!(
        v2.get("status").is_none(),
        "stdout must NOT have outcome status: {v2}"
    );
    let _ = fs::remove_dir_all(fake_dir);
    let _ = fs::remove_dir_all(repo);
    let _ = fs::remove_dir_all(home);
}

#[test]
fn gate_off_file_output_has_posted_gate_off() {
    if !has_git() {
        return;
    }
    let repo = init_repo();
    let home = temp_dir("home");
    let (fake_dir, path_env) =
        fake_opencode(include_str!("../../../fixtures/reviews/valid-review.json"));
    let out_path = repo.join(".openfox").join("review.json");
    let out = clean_command(
        &[
            "review",
            "--repo",
            repo.to_str().unwrap(),
            "--base",
            "HEAD",
            "--head",
            "HEAD",
            "--output",
            out_path.to_str().unwrap(),
            "--gate",
            "--json",
        ],
        &repo,
        &home,
    )
    .env("PATH", &path_env)
    .env("OPENFOX_LLM_PROVIDER", "opencode")
    .output()
    .unwrap();
    // empty diff => no findings => gate clear => exit 0 (not a pass, just clear)
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    assert!(out_path.exists(), "output must be written");
    let v: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(v["posted"]["gate"], "clear"); // gate enabled but no findings meet threshold
    assert_eq!(v["posted"]["summary"], "none");
    let _ = fs::remove_dir_all(fake_dir);
    let _ = fs::remove_dir_all(repo);
    let _ = fs::remove_dir_all(home);
}

#[test]
fn job_summary_unset_warns_and_exits_0() {
    if !has_git() {
        return;
    }
    let repo = init_repo();
    let home = temp_dir("home");
    let (fake_dir, path_env) =
        fake_opencode(include_str!("../../../fixtures/reviews/valid-review.json"));
    // configure summary_location=job_summary
    fs::create_dir_all(repo.join(".openfox")).unwrap();
    fs::write(
        repo.join(".openfox/config.toml"),
        "[review]\nsummary_location = \"job_summary\"\n",
    )
    .unwrap();
    let out_path = repo.join(".openfox").join("review.json");
    let out = clean_command(
        &[
            "review",
            "--repo",
            repo.to_str().unwrap(),
            "--base",
            "HEAD",
            "--head",
            "HEAD",
            "--output",
            out_path.to_str().unwrap(),
            "--json",
        ],
        &repo,
        &home,
    )
    .env("PATH", &path_env)
    .env("OPENFOX_LLM_PROVIDER", "opencode")
    .output()
    .unwrap();
    assert_eq!(code(&out), 0, "stderr: {}", stderr(&out));
    assert!(
        stderr(&out).contains("GITHUB_STEP_SUMMARY"),
        "should warn: {}",
        stderr(&out)
    );
    let v: serde_json::Value = serde_json::from_str(&stdout(&out)).unwrap();
    assert_eq!(v["posted"]["summary"], "none");
    let _ = fs::remove_dir_all(fake_dir);
    let _ = fs::remove_dir_all(repo);
    let _ = fs::remove_dir_all(home);
}
