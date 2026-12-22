//! Hermetic integration tests: fixture repos are built in unique temp
//! dirs with per-command `-c user.name/-c user.email` (never global
//! config) and removed on drop.
// allow: SIZE_OK — one hermetic suite: shared TestRepo builder + 7 scenario tests

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

use openfox_diff::{
    DiffError, DiffFileSection, DiffSnapshot, FileStatus, LineKind, acquire, parse_unified_diff,
    resolve_ref,
};

static COUNTER: AtomicU32 = AtomicU32::new(0);

struct TestRepo {
    dir: PathBuf,
}

impl TestRepo {
    fn new(name: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "openfox-diff-test-{name}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp repo dir");
        let repo = Self { dir };
        repo.git_stdout(&[
            "init",
            "-q",
            "-b",
            "main",
            repo.dir.to_str().expect("utf8 path"),
        ]);
        repo
    }

    fn path(&self) -> &Path {
        &self.dir
    }

    fn git_stdout(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(&self.dir)
            .args(args)
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn write(&self, relative: &str, bytes: &[u8]) {
        let target = self.dir.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).expect("create parent dir");
        }
        std::fs::write(target, bytes).expect("write fixture file");
    }

    fn commit_all(&self, message: &str) {
        self.git_stdout(&["add", "-A"]);
        self.git_stdout(&[
            "-c",
            "user.name=OpenFox Test",
            "-c",
            "user.email=openfox-test@example.invalid",
            "commit",
            "-q",
            "-m",
            message,
        ]);
    }

    fn rev_parse(&self, reference: &str) -> String {
        self.git_stdout(&["rev-parse", reference]).trim().to_owned()
    }

    fn branch(&self, name: &str) {
        self.git_stdout(&["checkout", "-q", "-b", name]);
    }
}

impl Drop for TestRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Primary fixture (Todo 7 QA happy): branch `feature/review-example`
/// off `main` with exactly 3 changed files — `text.txt` modified
/// (+2/-1 across two hunks), `added.txt` added, `binary.bin` modified —
/// plus an unchanged `keep.txt` that must not appear in the inventory.
fn three_file_fixture() -> (TestRepo, String, String) {
    let repo = TestRepo::new("three-file");
    let v1: String = (1..=12).map(|i| format!("line{i:02}\n")).collect();
    repo.write("text.txt", v1.as_bytes());
    repo.write("binary.bin", &[0x00, 0x01, 0x02, 0xfe]);
    repo.write("keep.txt", b"keep\n");
    repo.commit_all("base");
    let base_sha = repo.rev_parse("main");

    repo.branch("feature/review-example");
    let v2: String = (1..=12)
        .map(|i| {
            if i == 3 {
                "CHANGED03\n".to_owned()
            } else {
                format!("line{i:02}\n")
            }
        })
        .chain(std::iter::once("line13\n".to_owned()))
        .collect();
    repo.write("text.txt", v2.as_bytes());
    repo.write("added.txt", b"new1\nnew2\n");
    repo.write("binary.bin", &[0x00, 0x09, 0x08, 0xff, 0x00]);
    repo.commit_all("head");
    let head_sha = repo.rev_parse("feature/review-example");
    (repo, base_sha, head_sha)
}

#[test]
fn three_file_fixture_matches_git_numstat_ground_truth() {
    let (repo, base_sha, head_sha) = three_file_fixture();

    let numstat = repo.git_stdout(&["diff", "--numstat", "main", "feature/review-example", "--"]);
    assert!(numstat.contains("2\t1\ttext.txt"), "numstat: {numstat}");
    assert!(numstat.contains("2\t0\tadded.txt"), "numstat: {numstat}");
    assert!(numstat.contains("-\t-\tbinary.bin"), "numstat: {numstat}");

    let snapshot = acquire(repo.path(), "main", "feature/review-example").expect("acquire");
    assert_eq!(snapshot.base_sha, base_sha);
    assert_eq!(snapshot.head_sha, head_sha);
    assert_eq!(snapshot.base_sha.len(), 40);
    assert_eq!(snapshot.files.len(), 3, "files: {:?}", snapshot.files);

    let text = snapshot
        .files
        .iter()
        .find(|f| f.path == "text.txt")
        .expect("text.txt in inventory");
    assert_eq!(text.status, FileStatus::Modified);
    assert_eq!(text.status.as_str(), "modified");
    assert_eq!(text.previous_path, None);
    assert_eq!((text.additions, text.deletions), (2, 1));
    assert!(!text.binary);
    assert_eq!(text.hunks.len(), 2);
    assert_eq!(
        (
            text.hunks[0].old_start,
            text.hunks[0].old_count,
            text.hunks[0].new_start,
            text.hunks[0].new_count
        ),
        (1, 6, 1, 6)
    );
    assert_eq!(
        (
            text.hunks[1].old_start,
            text.hunks[1].old_count,
            text.hunks[1].new_start,
            text.hunks[1].new_count
        ),
        (10, 3, 10, 4)
    );
    let deleted: Vec<_> = text
        .hunks
        .iter()
        .flat_map(|h| h.lines.iter())
        .filter(|l| l.kind == LineKind::Delete)
        .collect();
    assert_eq!(deleted.len(), 1);
    assert_eq!(deleted[0].content, "line03");
    assert_eq!(deleted[0].old_line, Some(3));
    assert_eq!(deleted[0].new_line, None);
    let inserted: Vec<_> = text
        .hunks
        .iter()
        .flat_map(|h| h.lines.iter())
        .filter(|l| l.kind == LineKind::Add)
        .collect();
    assert_eq!(inserted.len(), 2);
    assert!(
        inserted
            .iter()
            .any(|l| l.content == "CHANGED03" && l.new_line == Some(3))
    );
    assert!(
        inserted
            .iter()
            .any(|l| l.content == "line13" && l.new_line == Some(13))
    );
    assert!(text.hunks[0].contains_old(3));
    assert!(!text.hunks[0].contains_new(13));
    assert!(text.hunks[1].contains_new(13));

    let added = snapshot
        .files
        .iter()
        .find(|f| f.path == "added.txt")
        .expect("added.txt in inventory");
    assert_eq!(added.status, FileStatus::Added);
    assert_eq!(added.status.as_str(), "added");
    assert_eq!((added.additions, added.deletions), (2, 0));
    assert!(!added.binary);
    assert_eq!(added.hunks.len(), 1);
    assert_eq!((added.hunks[0].old_start, added.hunks[0].old_count), (0, 0));
    assert_eq!((added.hunks[0].new_start, added.hunks[0].new_count), (1, 2));
    assert_eq!(added.hunks[0].lines[0].new_line, Some(1));
    assert_eq!(added.hunks[0].lines[1].new_line, Some(2));

    let binary = snapshot
        .files
        .iter()
        .find(|f| f.path == "binary.bin")
        .expect("binary.bin in inventory");
    assert_eq!(binary.status, FileStatus::Modified);
    assert!(binary.binary);
    assert_eq!((binary.additions, binary.deletions), (0, 0));
    assert!(binary.hunks.is_empty());
}

#[test]
fn resolve_ref_gives_full_shas_for_branch_and_head() {
    let (repo, base_sha, head_sha) = three_file_fixture();
    assert_eq!(
        resolve_ref(repo.path(), "main").expect("main resolves"),
        base_sha
    );
    assert_eq!(
        resolve_ref(repo.path(), "feature/review-example").expect("branch resolves"),
        head_sha
    );
    assert_eq!(
        resolve_ref(repo.path(), "HEAD").expect("HEAD resolves"),
        head_sha
    );
    assert_eq!(
        resolve_ref(repo.path(), &head_sha).expect("sha resolves"),
        head_sha
    );
}

#[test]
fn rename_with_spaces_retains_old_and_new_path() {
    let repo = TestRepo::new("rename");
    repo.write("old name.txt", b"one\ntwo\nthree\nfour\nfive\nsix\n");
    repo.commit_all("base");
    repo.branch("feature/review-example");
    repo.git_stdout(&["mv", "old name.txt", "renamed file.txt"]);
    repo.write("renamed file.txt", b"one\ntwo\nTHREE\nfour\nfive\nsix\n");
    repo.commit_all("head");

    let snapshot = acquire(repo.path(), "main", "feature/review-example").expect("acquire");
    assert_eq!(snapshot.files.len(), 1);
    let file = &snapshot.files[0];
    assert_eq!(file.status, FileStatus::Renamed);
    assert_eq!(file.status.as_str(), "renamed");
    assert_eq!(file.path, "renamed file.txt");
    assert_eq!(file.previous_path.as_deref(), Some("old name.txt"));
    assert_eq!((file.additions, file.deletions), (1, 1));
    assert!(!file.binary);
    assert_eq!(file.hunks.len(), 1);
}

#[test]
fn empty_diff_is_explicit_empty_inventory() {
    let repo = TestRepo::new("empty");
    repo.write("a.txt", b"a\n");
    repo.commit_all("base");
    let head_sha = repo.rev_parse("main");

    let snapshot = acquire(repo.path(), "main", "main").expect("empty diff acquires");
    assert!(snapshot.files.is_empty());
    assert!(snapshot.is_empty());
    assert_eq!(snapshot.base_sha, head_sha);
    assert_eq!(snapshot.head_sha, head_sha);
}

#[test]
fn bogus_ref_is_typed_error_without_env_leakage() {
    let repo = TestRepo::new("bogus");
    repo.write("a.txt", b"a\n");
    repo.commit_all("base");
    let sentinel = "sentinel-do-not-leak-9f3a";
    // SAFETY: this test process is the only writer of this variable and no
    // other test asserts on the environment; the value must simply never
    // appear in formatted errors.
    unsafe { std::env::set_var("FOX_DIFF_TEST_SENTINEL", sentinel) };

    let err = acquire(repo.path(), "main", "no-such-ref-xyz").expect_err("bogus head ref");
    match &err {
        DiffError::RefNotFound { reference, .. } => {
            assert_eq!(reference, "no-such-ref-xyz");
        }
        other => panic!("expected RefNotFound, got {other:?}"),
    }
    assert_eq!(err.exit_code(), 5);
    let display = err.to_string();
    assert!(display.contains("no-such-ref-xyz"), "display: {display}");
    assert!(!display.contains(sentinel), "display leaked env: {display}");
    assert!(!format!("{err:?}").contains(sentinel));

    let err = acquire(repo.path(), "missing-base-ref", "main").expect_err("bogus base ref");
    assert!(matches!(err, DiffError::RefNotFound { .. }));
    assert!(!err.to_string().contains(sentinel));
}

#[test]
fn leading_dash_and_empty_refs_rejected_before_git_runs() {
    let repo = TestRepo::new("dash");
    repo.write("a.txt", b"a\n");
    repo.commit_all("base");

    for bad in ["--upload-pack=touch pwned", "-x", ""] {
        let err = acquire(repo.path(), bad, "main").expect_err("bad base ref");
        assert!(
            matches!(err, DiffError::InvalidRef { .. }),
            "ref {bad:?}: {err:?}"
        );
        let err = acquire(repo.path(), "main", bad).expect_err("bad head ref");
        assert!(
            matches!(err, DiffError::InvalidRef { .. }),
            "ref {bad:?}: {err:?}"
        );
    }
    assert!(!repo.path().join("pwned").exists());
}

#[test]
fn no_newline_and_mode_only_changes_are_represented() {
    let repo = TestRepo::new("nonewline");
    repo.write("nonl.txt", b"one\ntwo");
    repo.write("script.sh", b"echo hi\n");
    repo.commit_all("base");
    repo.branch("feature/review-example");
    repo.write("nonl.txt", b"one\nTWO");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            repo.path().join("script.sh"),
            std::fs::Permissions::from_mode(0o755),
        )
        .expect("chmod +x");
    }
    repo.commit_all("head");

    let snapshot = acquire(repo.path(), "main", "feature/review-example").expect("acquire");
    assert_eq!(snapshot.files.len(), 2);

    let nonl = snapshot
        .files
        .iter()
        .find(|f| f.path == "nonl.txt")
        .expect("nonl.txt in inventory");
    assert_eq!((nonl.additions, nonl.deletions), (1, 1));
    assert_eq!(nonl.hunks.len(), 1);
    let deleted = nonl.hunks[0]
        .lines
        .iter()
        .find(|l| l.kind == LineKind::Delete)
        .expect("delete line");
    assert_eq!(deleted.content, "two");
    assert!(deleted.no_newline_at_eof);
    let inserted = nonl.hunks[0]
        .lines
        .iter()
        .find(|l| l.kind == LineKind::Add)
        .expect("add line");
    assert_eq!(inserted.content, "TWO");
    assert!(inserted.no_newline_at_eof);

    let script = snapshot
        .files
        .iter()
        .find(|f| f.path == "script.sh")
        .expect("script.sh in inventory");
    assert_eq!(script.status, FileStatus::Modified);
    assert_eq!((script.additions, script.deletions), (0, 0));
    assert!(!script.binary);
    assert!(script.hunks.is_empty());
}

fn ignored_of<'a>(snapshot: &'a DiffSnapshot, path: &str) -> (bool, &'a openfox_diff::ChangedFile) {
    let file = snapshot
        .files
        .iter()
        .find(|f| f.path == path)
        .unwrap_or_else(|| panic!("{path} in inventory"));
    (file.ignored, file)
}

/// Repo whose head adds `added` paths over a one-file base; the
/// working-tree `.openfoxignore` (when given) is written after the
/// head commit — `acquire` reads it from the repo root on disk.
fn ignore_fixture(
    name: &str,
    added: &[&str],
    openfoxignore: Option<&str>,
) -> (TestRepo, DiffSnapshot) {
    let repo = TestRepo::new(name);
    repo.write("src/app.rs", b"fn main() {}\n");
    repo.commit_all("base");
    repo.branch("feature/review-example");
    for path in added {
        repo.write(path, b"content\n");
    }
    repo.commit_all("head");
    if let Some(text) = openfoxignore {
        repo.write(".openfoxignore", text.as_bytes());
    }
    let snapshot = acquire(repo.path(), "main", "feature/review-example").expect("acquire");
    (repo, snapshot)
}

#[test]
fn default_patterns_mark_lockfiles_ignored_but_keep_them_in_snapshot() {
    let (_repo, snapshot) = ignore_fixture(
        "ignore-defaults",
        &[
            "package-lock.json",
            "packages/Cargo.lock",
            "logo.svg",
            "src/other.rs",
        ],
        None,
    );
    assert_eq!(
        snapshot.files.len(),
        4,
        "ignored files are marked, not dropped"
    );
    assert!(ignored_of(&snapshot, "package-lock.json").0);
    assert!(ignored_of(&snapshot, "packages/Cargo.lock").0);
    assert!(ignored_of(&snapshot, "logo.svg").0);
    assert!(!ignored_of(&snapshot, "src/other.rs").0);
}

#[test]
fn openfoxignore_negation_reincludes_a_default_pattern() {
    let (_repo, snapshot) = ignore_fixture(
        "ignore-negation",
        &["package-lock.json", "yarn.lock"],
        Some("!package-lock.json\n"),
    );
    assert!(
        !ignored_of(&snapshot, "package-lock.json").0,
        "negation re-includes the default-ignored lockfile"
    );
    assert!(
        ignored_of(&snapshot, "yarn.lock").0,
        "non-negated defaults stay ignored"
    );
}

#[test]
fn openfoxignore_anchored_and_parent_directory_patterns_match() {
    let (_repo, snapshot) = ignore_fixture(
        "ignore-anchored",
        &["generated.txt", "sub/generated.txt", "build/out.js"],
        Some("/generated.txt\nbuild/\n"),
    );
    assert!(ignored_of(&snapshot, "generated.txt").0, "anchored at root");
    assert!(
        !ignored_of(&snapshot, "sub/generated.txt").0,
        "anchored pattern does not match nested paths"
    );
    assert!(
        ignored_of(&snapshot, "build/out.js").0,
        "ignored parent directory ignores its contents"
    );
}

#[test]
fn bang_and_caret_classes_are_positive_sets() {
    let (_repo, snapshot) = ignore_fixture(
        "ignore-bang-class",
        &["a.txt", "b.txt", "!.txt"],
        Some("[!a].txt\n"),
    );
    assert!(ignored_of(&snapshot, "a.txt").0, "[!a] contains a");
    assert!(ignored_of(&snapshot, "!.txt").0, "[!a] contains !");
    assert!(!ignored_of(&snapshot, "b.txt").0, "[!a] excludes b");

    let (_repo, snapshot) = ignore_fixture(
        "ignore-caret-class",
        &["a.txt", "b.txt", "^.txt"],
        Some("[^a].txt\n"),
    );
    assert!(ignored_of(&snapshot, "a.txt").0, "[^a] contains a");
    assert!(ignored_of(&snapshot, "^.txt").0, "[^a] contains ^");
    assert!(!ignored_of(&snapshot, "b.txt").0, "[^a] excludes b");
}

#[test]
fn dot_slash_pattern_never_matches() {
    let (_repo, snapshot) = ignore_fixture(
        "ignore-dot-slash",
        &["generated.txt", "other.txt"],
        Some("./generated.txt\n"),
    );
    assert!(
        !ignored_of(&snapshot, "generated.txt").0,
        "./x patterns never match a repo-relative path"
    );
    assert!(!ignored_of(&snapshot, "other.txt").0);
}

#[test]
fn star_log_pattern_matches_case_insensitively() {
    let (_repo, snapshot) = ignore_fixture(
        "ignore-star-log",
        &["lower.log", "UPPER.LOG", "keep.txt"],
        Some("*.LOG\n"),
    );
    assert!(
        ignored_of(&snapshot, "lower.log").0,
        "*.LOG matches lower.log"
    );
    assert!(
        ignored_of(&snapshot, "UPPER.LOG").0,
        "*.LOG matches UPPER.LOG"
    );
    assert!(!ignored_of(&snapshot, "keep.txt").0);
}

#[test]
fn invalid_bracket_pattern_is_skipped_not_an_error() {
    let (_repo, snapshot) = ignore_fixture(
        "ignore-invalid-class",
        &["x.log", "keep.txt"],
        Some("[invalid\n*.log\n"),
    );
    assert!(
        ignored_of(&snapshot, "x.log").0,
        "patterns after the invalid one still apply"
    );
    assert!(!ignored_of(&snapshot, "keep.txt").0);
}

#[test]
fn escaped_bracket_bang_is_literal() {
    let (_repo, snapshot) = ignore_fixture(
        "ignore-escaped-bang",
        &["[!a].txt", "[a].txt", "a.txt"],
        Some("\\[!a].txt\n"),
    );
    assert!(
        ignored_of(&snapshot, "[!a].txt").0,
        "\\[!a].txt matches the literal filename"
    );
    assert!(
        !ignored_of(&snapshot, "[a].txt").0,
        "escaped class does not become a character class"
    );
    assert!(!ignored_of(&snapshot, "a.txt").0);
}

#[test]
fn snapshot_serde_round_trips_and_legacy_files_default_ignored_false() {
    let (_repo, base_sha, head_sha) = three_file_fixture();
    let snapshot = acquire(_repo.path(), "main", "feature/review-example").expect("acquire");
    let text = serde_json::to_string(&snapshot).expect("serialize snapshot");
    let back: DiffSnapshot = serde_json::from_str(&text).expect("deserialize snapshot");
    assert_eq!(back, snapshot);
    assert_eq!(
        (back.base_sha.as_str(), back.head_sha.as_str()),
        (base_sha.as_str(), head_sha.as_str())
    );

    // Legacy sidecars written before the `ignored` field existed must
    // still parse, with every file defaulting to not-ignored.
    let mut value: serde_json::Value = serde_json::from_str(&text).expect("parse value");
    for file in value["files"].as_array_mut().expect("files array") {
        file.as_object_mut().expect("file object").remove("ignored");
    }
    let legacy: DiffSnapshot = serde_json::from_value(value).expect("legacy snapshot parses");
    assert!(legacy.files.iter().all(|f| !f.ignored));
    assert_eq!(legacy, snapshot);
}

#[test]
fn parse_unified_diff_multi_file_paths_and_hunks() {
    let patch = r#"diff --git a/src/a.rs b/src/a.rs
index 1111111..2222222 100644
--- a/src/a.rs
+++ b/src/a.rs
@@ -1,2 +1,2 @@
 one
-two
+TWO
diff --git a/src/b.rs b/src/b.rs
index 3333333..4444444 100644
--- a/src/b.rs
+++ b/src/b.rs
@@ -1 +1,2 @@
 one
+added
"#;
    let sections: Vec<DiffFileSection> = parse_unified_diff(patch).expect("parse unified diff");
    assert_eq!(sections.len(), 2);
    assert_eq!(sections[0].path, "src/a.rs");
    assert!(!sections[0].binary);
    assert_eq!(sections[0].hunks.len(), 1);
    assert!(sections[0].hunks[0].contains_old(2));
    assert!(sections[0].hunks[0].contains_new(2));
    assert_eq!(sections[1].path, "src/b.rs");
    assert_eq!(sections[1].hunks.len(), 1);
    assert_eq!(sections[1].hunks[0].lines.len(), 2);
}

#[test]
fn parse_unified_diff_rename_uses_new_path() {
    let patch = r#"diff --git a/old.txt b/new.txt
similarity index 90%
rename from old.txt
rename to new.txt
index 1111111..2222222 100644
--- a/old.txt
+++ b/new.txt
@@ -1 +1 @@
-one
+ONE
"#;
    let sections = parse_unified_diff(patch).expect("parse rename diff");
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].path, "new.txt");
    assert_eq!(sections[0].hunks.len(), 1);

    // Pure rename: no hunks and no ---/+++ pair, so the path must come
    // from `rename to` alone.
    let pure = "diff --git a/old.txt b/new.txt\n\
        similarity index 100%\n\
        rename from old.txt\n\
        rename to new.txt\n";
    let sections = parse_unified_diff(pure).expect("parse pure rename diff");
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].path, "new.txt");
    assert!(sections[0].hunks.is_empty());
}

#[test]
fn parse_unified_diff_deletion_uses_old_path() {
    let patch = r#"diff --git a/gone.txt b/gone.txt
deleted file mode 100644
index 1111111..0000000
--- a/gone.txt
+++ /dev/null
@@ -1,2 +0,0 @@
-one
-two
"#;
    let sections = parse_unified_diff(patch).expect("parse deletion diff");
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].path, "gone.txt");
    assert_eq!(sections[0].hunks.len(), 1);
    assert_eq!(sections[0].hunks[0].old_count, 2);
}

#[test]
fn parse_unified_diff_binary_section_and_empty_input() {
    let patch = "diff --git a/logo.bin b/logo.bin\n\
        index 1111111..2222222 100644\n\
        Binary files a/logo.bin and b/logo.bin differ\n";
    let sections = parse_unified_diff(patch).expect("parse binary diff");
    assert_eq!(sections.len(), 1);
    assert_eq!(sections[0].path, "logo.bin");
    assert!(sections[0].binary);
    assert!(sections[0].hunks.is_empty());
    assert!(parse_unified_diff("").expect("empty diff").is_empty());
}

#[test]
fn parse_unified_diff_malformed_input_is_parse_error() {
    for bad in [
        "not a diff\n",
        "diff --git a/f.txt b/f.txt\n@@ nonsense @@\n",
        "diff --git \n",
    ] {
        let err = parse_unified_diff(bad).expect_err("malformed input must fail");
        assert!(
            matches!(err, DiffError::Parse { .. }),
            "{bad:?}: expected Parse, got {err:?}"
        );
    }
}
