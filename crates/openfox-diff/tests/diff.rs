//! Hermetic integration tests: fixture repos are built in unique temp
//! dirs with per-command `-c user.name/-c user.email` (never global
//! config) and removed on drop.
// allow: SIZE_OK — one hermetic suite: shared TestRepo builder + 7 scenario tests

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

use openfox_diff::{DiffError, FileStatus, LineKind, acquire, resolve_ref};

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
