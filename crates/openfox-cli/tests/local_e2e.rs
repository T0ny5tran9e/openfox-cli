//! Minimal local E2E: dummy project + fake `opencode` on PATH, real binary.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BASE_AUTH: &str = r##"//! Authentication helpers.

// Baseline (pre-change) version, kept for reference only. This file lives
// outside `src/` and is never compiled.
pub fn is_valid_token(token: &str) -> bool {
    token == "valid-token"
}
"##;
const BASE_BILLING: &str = r##"//! Billing helpers.

// Baseline (pre-change) version, kept for reference only. This file lives
// outside `src/` and is never compiled.
pub fn total_amounts(amounts: &[i64]) -> Option<i64> {
    amounts
        .iter()
        .try_fold(0i64, |acc, amount| acc.checked_add(*amount))
}
"##;
const BASE_CONFIG: &str = r##"//! Configuration parsing helpers.

// Baseline (pre-change) version, kept for reference only. This file lives
// outside `src/` and is never compiled.
pub fn parse_port(raw: Option<&str>) -> Result<u16, String> {
    let raw = raw.ok_or_else(|| "missing port configuration".to_string())?;
    raw.parse::<u16>()
        .map_err(|err| format!("invalid port configuration: {err}"))
}
"##;
const LIB: &str = "pub mod auth;\npub mod billing;\npub mod config;\n";
const FEAT_AUTH: &str = r##"//! Authentication helpers.

// Feature-branch version: the exact token comparison was replaced with a
// prefix check, so any token beginning with the valid token is accepted.
pub fn is_valid_token(token: &str) -> bool {
    token.starts_with("valid-token")
}
"##;
const FEAT_BILLING: &str = r##"//! Billing helpers.

// Feature-branch version: checked accumulation was replaced with an
// unchecked sum, so amounts can overflow instead of reporting an error.
pub fn total_amounts(amounts: &[i64]) -> i64 {
    amounts.iter().sum()
}
"##;
const FEAT_CONFIG: &str = r##"//! Configuration parsing helpers.

// Feature-branch version: the fallible parse was replaced with `unwrap`,
// so a malformed value panics instead of returning an error.
pub fn parse_port(raw: &str) -> u16 {
    raw.parse().unwrap()
}
"##;
const TEST_AUTH: &str = r##"use openfox_dummy::auth::is_valid_token;

#[test]
fn accepts_exact_token() {
    assert!(is_valid_token("valid-token"));
}

#[test]
fn rejects_other_tokens() {
    assert!(!is_valid_token("wrong-token"));
    assert!(!is_valid_token(""));
}

// This test fails against the feature-branch code in `src/auth.rs` by
// design: a prefix check accepts every token that merely starts with the
// valid token. See README.md.
#[test]
fn rejects_token_with_valid_prefix() {
    assert!(!is_valid_token("valid-token-forged"));
}
"##;

fn temp_dir(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "openfox-local-e2e-{}-{name}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default()
    ));
    fs::create_dir_all(&path).expect("create temp dir");
    path
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}
fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}
fn show(o: &Output) -> String {
    format!(
        "exit={:?}\nstdout:\n{}\nstderr:\n{}",
        o.status.code(),
        stdout(o),
        stderr(o)
    )
}

fn git_out(repo: &Path, home: &Path, args: &[&str]) -> Output {
    Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(args)
        .env("HOME", home)
        .output()
        .expect("run git")
}
fn git(repo: &Path, home: &Path, args: &[&str]) {
    let o = git_out(repo, home, args);
    assert!(o.status.success(), "git {args:?} failed:\n{}", show(&o));
}

fn write(path: &Path, contents: &str) {
    fs::create_dir_all(path.parent().expect("parent")).expect("create parent");
    fs::write(path, contents).expect("write file");
}

fn openfox(args: &[&str], home: &Path, bin: &Path) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_openfox"));
    cmd.args(args)
        .env("HOME", home)
        .env_remove("XDG_CONFIG_HOME");
    for (k, _) in std::env::vars_os() {
        if k.to_string_lossy().starts_with("OPENFOX_") {
            cmd.env_remove(&k);
        }
    }
    cmd.env(
        "PATH",
        format!(
            "{}:{}",
            bin.display(),
            std::env::var("PATH").unwrap_or_default()
        ),
    )
    .env("FAKE_OPENCODE_MODE", "ok")
    .env("FAKE_OPENCODE_LOG", home.join("fake-opencode.log"))
    .output()
    .expect("openfox binary runs")
}

fn ids(v: &serde_json::Value, key: &str, field: &str) -> BTreeSet<String> {
    v[key]
        .as_array()
        .unwrap_or_else(|| panic!("{key} array in {v}\n{}", ""))
        .iter()
        .map(|x| x[field].as_str().expect("string field").to_owned())
        .collect()
}

fn fake_log_entries(home: &Path) -> Vec<serde_json::Value> {
    let path = home.join("fake-opencode.log");
    let text =
        fs::read_to_string(&path).unwrap_or_else(|e| panic!("fake log readable {path:?}: {e}"));
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            serde_json::from_str(l).unwrap_or_else(|e| panic!("fake log line parses: {e}\n{l}"))
        })
        .collect()
}

fn argv_of(entry: &serde_json::Value) -> Vec<String> {
    entry["argv"]
        .as_array()
        .expect("fake log argv array")
        .iter()
        .map(|a| a.as_str().expect("argv string").to_owned())
        .collect()
}

fn followed_by(argv: &[String], flag: &str, value: &str) -> bool {
    argv.windows(2).any(|w| w[0] == flag && w[1] == value)
}

#[test]
fn dummy_project_local_review_end_to_end() {
    let root = temp_dir("root");
    let repo = root.join("repo");
    let home = root.join("home");
    let bin = root.join("bin");
    for d in [&repo, &home, &bin] {
        fs::create_dir_all(d).expect("create dirs");
    }

    git(&repo, &home, &["init", "-q", "-b", "main"]);
    git(
        &repo,
        &home,
        &["config", "user.email", "local@example.invalid"],
    );
    git(&repo, &home, &["config", "user.name", "local"]);
    write(&repo.join("src/auth.rs"), BASE_AUTH);
    write(&repo.join("src/billing.rs"), BASE_BILLING);
    write(&repo.join("src/config.rs"), BASE_CONFIG);
    write(&repo.join("src/lib.rs"), LIB);
    git(&repo, &home, &["add", "-A"]);
    git(&repo, &home, &["commit", "-q", "-m", "baseline"]);

    git(&repo, &home, &["switch", "-q", "-c", "feature/review-test"]);
    write(&repo.join("src/auth.rs"), FEAT_AUTH);
    write(&repo.join("src/billing.rs"), FEAT_BILLING);
    write(&repo.join("src/config.rs"), FEAT_CONFIG);
    write(&repo.join("tests/auth.rs"), TEST_AUTH);
    write(&repo.join(".gitignore"), ".openfox/\n/target\n");
    git(&repo, &home, &["add", "-A"]);
    git(&repo, &home, &["commit", "-q", "-m", "feature"]);

    let fake_src =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/fake-agent/opencode");
    let fake_dst = bin.join("opencode");
    fs::copy(&fake_src, &fake_dst).expect("copy fake opencode");
    fs::set_permissions(&fake_dst, fs::Permissions::from_mode(0o755)).expect("chmod fake");

    let repo_s = repo.to_str().expect("utf8 repo path");
    let review_json = repo.join(".openfox/review.json");
    let chapters_args = [
        "chapters",
        "--opencode",
        repo_s,
        "--base",
        "main",
        "--head",
        "HEAD",
        "--json",
    ];

    // (a) chapters writes review.json with all chapters/findings.
    let o = openfox(&chapters_args, &home, &bin);
    assert_eq!(o.status.code(), Some(0), "chapters:\n{}", show(&o));
    let text = fs::read_to_string(&review_json)
        .unwrap_or_else(|e| panic!("review.json readable: {e}\n{}", show(&o)));
    let review: serde_json::Value = serde_json::from_str(&text)
        .unwrap_or_else(|e| panic!("review.json parses: {e}\n{text}\n{}", show(&o)));
    // (a2) chapters also writes the diff.json sidecar next to review.json.
    let diff_sidecar = repo.join(".openfox/diff.json");
    let sidecar_text = fs::read_to_string(&diff_sidecar)
        .unwrap_or_else(|e| panic!("diff.json sidecar readable: {e}\n{}", show(&o)));
    let sidecar: serde_json::Value = serde_json::from_str(&sidecar_text).unwrap_or_else(|e| {
        panic!(
            "diff.json sidecar parses: {e}\n{sidecar_text}\n{}",
            show(&o)
        )
    });
    assert_eq!(
        sidecar["base_sha"], review["base_sha"],
        "sidecar base matches IR"
    );
    assert_eq!(
        sidecar["head_sha"], review["head_sha"],
        "sidecar head matches IR"
    );
    assert!(
        !sidecar["files"]
            .as_array()
            .expect("sidecar files array")
            .is_empty(),
        "sidecar carries the diff inventory:\n{sidecar_text}"
    );
    let chapter_ids = ids(&review, "chapters", "id");
    for want in ["chapter_auth", "chapter_billing", "chapter_config"] {
        assert!(
            chapter_ids.contains(want),
            "chapter {want} in {chapter_ids:?}\n{text}\n{}",
            show(&o)
        );
    }
    let finding_paths: BTreeSet<String> = review["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .map(|f| f["file_path"].as_str().expect("file_path").to_owned())
        .collect();
    for want in ["src/auth.rs", "src/billing.rs", "src/config.rs"] {
        assert!(
            finding_paths.contains(want),
            "finding for {want} in {finding_paths:?}\n{text}\n{}",
            show(&o)
        );
    }

    // (a) fake-agent log: pwd is the repo, argv is `run --format json`,
    // and no --model when none is configured (OPENFOX_* env is scrubbed).
    let entries = fake_log_entries(&home);
    assert!(
        !entries.is_empty(),
        "fake log has >=1 line after chapters, got {}",
        entries.len()
    );
    let last = entries.last().expect("last fake log entry");
    let argv = argv_of(last);
    assert_eq!(
        argv.first().map(String::as_str),
        Some("run"),
        "fake argv[0] must be run: {last}"
    );
    assert!(
        followed_by(&argv, "--format", "json"),
        "fake argv must contain --format json pair: {argv:?}"
    );
    assert!(
        !argv
            .iter()
            .any(|a| a == "--model" || a.starts_with("--model=")),
        "fake argv must omit --model when none configured: {argv:?}"
    );
    let pwd = last["pwd"].as_str().expect("fake log pwd");
    assert_eq!(
        Path::new(pwd)
            .canonicalize()
            .unwrap_or_else(|e| panic!("canonicalize fake pwd {pwd}: {e}")),
        repo.canonicalize().expect("canonicalize repo"),
        "fake pwd must be the repo dir, got {pwd}"
    );

    // (b) --model flag reaches the fake agent argv as `--model fake/model`.
    let before_len = entries.len();
    let o = openfox(
        &[
            "chapters",
            "--opencode",
            repo_s,
            "--base",
            "main",
            "--head",
            "HEAD",
            "--force",
            "--json",
            "--model",
            "fake/model",
        ],
        &home,
        &bin,
    );
    assert_eq!(o.status.code(), Some(0), "chapters --model:\n{}", show(&o));
    let entries = fake_log_entries(&home);
    assert!(
        entries.len() > before_len,
        "model run must append a fake log line: before={before_len} after={}",
        entries.len()
    );
    let model_argv = argv_of(entries.last().expect("last fake log entry"));
    assert!(
        followed_by(&model_argv, "--model", "fake/model"),
        "fake argv must contain --model fake/model pair: {model_argv:?}"
    );

    // (b) rerun without --force refuses to overwrite. The refusal is
    // CliError::General (error.rs: General => exit 1) raised in
    // preflight, so the provider must not spawn: fake log stays put.
    let before_bytes = fs::read(&review_json).expect("review.json before refusal run");
    let fake_log_path = home.join("fake-opencode.log");
    let fake_log_len_before = fs::read(&fake_log_path).map(|b| b.len()).unwrap_or(0);
    let o = openfox(&chapters_args, &home, &bin);
    assert_eq!(
        o.status.code(),
        Some(1),
        "rerun must refuse with General exit 1:\n{}",
        show(&o)
    );
    let combined = format!("{}{}", stdout(&o), stderr(&o)).to_lowercase();
    assert!(
        combined.contains("overwrite") || combined.contains("--force"),
        "rerun must mention overwrite/--force:\n{}",
        show(&o)
    );
    let after_bytes = fs::read(&review_json).expect("review.json after refusal run");
    assert_eq!(
        before_bytes,
        after_bytes,
        "refusal run must not modify review.json:\n{}",
        show(&o)
    );
    let fake_log_len_after = fs::read(&fake_log_path).map(|b| b.len()).unwrap_or(0);
    assert_eq!(
        fake_log_len_before,
        fake_log_len_after,
        "refusal run must not spawn provider (fake log unchanged):\n{}",
        show(&o)
    );

    // (c) single chapter with --force.
    let o = openfox(
        &[
            "chapter",
            "--id",
            "chapter_auth",
            "--opencode",
            repo_s,
            "--base",
            "main",
            "--head",
            "HEAD",
            "--force",
            "--json",
        ],
        &home,
        &bin,
    );
    assert_eq!(o.status.code(), Some(0), "chapter:\n{}", show(&o));
    let text = fs::read_to_string(&review_json).expect("review.json after chapter");
    let review: serde_json::Value =
        serde_json::from_str(&text).expect("review parses after chapter");
    let only: Vec<&str> = review["chapters"]
        .as_array()
        .expect("chapters")
        .iter()
        .map(|c| c["id"].as_str().expect("id"))
        .collect();
    assert_eq!(
        only,
        ["chapter_auth"],
        "exactly one chapter:\n{text}\n{}",
        show(&o)
    );
    let chapter_paths: BTreeSet<String> = review["chapters"][0]["file_paths"]
        .as_array()
        .expect("chapter file_paths")
        .iter()
        .map(|p| p.as_str().expect("file_path").to_owned())
        .collect();
    let review_file_paths: BTreeSet<String> = review["files"]
        .as_array()
        .expect("review files")
        .iter()
        .map(|f| f["path"].as_str().expect("path").to_owned())
        .collect();
    assert_eq!(
        review_file_paths,
        chapter_paths,
        "review.files paths must equal chapter file_paths:\n{text}\n{}",
        show(&o)
    );
    let chapter_finding_paths: BTreeSet<String> = review["findings"]
        .as_array()
        .expect("findings")
        .iter()
        .map(|f| f["file_path"].as_str().expect("file_path").to_owned())
        .collect();
    assert!(
        !chapter_finding_paths.is_empty(),
        "chapter review must have findings:\n{text}\n{}",
        show(&o)
    );
    assert!(
        chapter_finding_paths.is_subset(&chapter_paths),
        "finding file_paths {chapter_finding_paths:?} must be subset of \
         chapter file_paths {chapter_paths:?}:\n{text}\n{}",
        show(&o)
    );

    // (d) diff inventory.
    let o = openfox(
        &[
            "diff",
            "--project",
            repo_s,
            "--base",
            "main",
            "--head",
            "HEAD",
            "--json",
        ],
        &home,
        &bin,
    );
    assert_eq!(o.status.code(), Some(0), "diff:\n{}", show(&o));
    let diff: serde_json::Value = serde_json::from_str(stdout(&o).trim())
        .unwrap_or_else(|e| panic!("diff stdout parses: {e}\n{}", show(&o)));
    let paths: BTreeSet<String> = diff["files"]
        .as_array()
        .expect("files")
        .iter()
        .map(|f| f["path"].as_str().expect("path").to_owned())
        .collect();
    for want in [
        "src/auth.rs",
        "src/billing.rs",
        "src/config.rs",
        "tests/auth.rs",
    ] {
        assert!(
            paths.contains(want),
            "diff path {want} in {paths:?}\n{}",
            show(&o)
        );
    }

    // (e) render.
    let html = repo.join(".openfox/review.html");
    let o = openfox(
        &[
            "render",
            "--input",
            review_json.to_str().unwrap(),
            "--output",
            html.to_str().unwrap(),
        ],
        &home,
        &bin,
    );
    assert_eq!(o.status.code(), Some(0), "render:\n{}", show(&o));
    let len = fs::metadata(&html)
        .unwrap_or_else(|e| panic!("html exists: {e}\n{}", show(&o)))
        .len();
    assert!(len > 0, "html non-empty, len={len}\n{}", show(&o));
    let html_text =
        fs::read_to_string(&html).unwrap_or_else(|e| panic!("html readable: {e}\n{}", show(&o)));
    assert!(
        html_text.contains("id=\"diff-data\""),
        "render embeds the sibling diff.json sidecar:\n{}",
        show(&o)
    );

    // Unknown chapter id must fail with exit 2 and mention the id.
    let o = openfox(
        &[
            "chapter",
            "--id",
            "chapter_nope",
            "--opencode",
            repo_s,
            "--base",
            "main",
            "--head",
            "HEAD",
            "--force",
            "--json",
        ],
        &home,
        &bin,
    );
    assert_eq!(
        o.status.code(),
        Some(2),
        "unknown chapter must exit 2:\n{}",
        show(&o)
    );
    let combined = format!("{}{}", stdout(&o), stderr(&o));
    assert!(
        combined.contains("chapter_nope"),
        "unknown chapter output must mention chapter_nope:\n{}",
        show(&o)
    );

    // (f) clean worktree.
    let o = git_out(&repo, &home, &["status", "--porcelain"]);
    assert!(o.status.success(), "git status:\n{}", show(&o));
    assert!(
        stdout(&o).trim().is_empty() && stderr(&o).trim().is_empty(),
        "worktree must be clean:\n{}",
        show(&o)
    );

    let _ = fs::remove_dir_all(&root);
}
