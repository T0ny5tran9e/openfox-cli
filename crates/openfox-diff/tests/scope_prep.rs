//! Integration tests for scope resolution + prep formatting (Wave-1
//! Track B). Fixture repos are built in unique temp dirs with
//! per-command `-c user.name/-c user.email` (never global config) and
//! removed on drop, mirroring `tests/diff.rs`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

use openfox_diff::{
    ContentRef, FileStatus, LineKind, ScopeKind, ScopeKindArg, content_refs, format_prep,
    resolve_scope,
};

static COUNTER: AtomicU32 = AtomicU32::new(0);

struct TestRepo {
    dir: PathBuf,
}

impl TestRepo {
    fn new(name: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "openfox-scope-prep-test-{name}-{}-{n}",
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

fn file_contents<'a>(
    scope: &'a openfox_diff::ResolvedScope,
    path: &str,
    kind: LineKind,
) -> Vec<&'a str> {
    let file = scope
        .snapshot
        .files
        .iter()
        .find(|entry| entry.path == path)
        .unwrap_or_else(|| panic!("{path} in snapshot"));
    file.hunks
        .iter()
        .flat_map(|hunk| hunk.lines.iter())
        .filter(|line| line.kind == kind)
        .map(|line| line.content.as_str())
        .collect()
}

/// (i) Committed fixture: explicit pair resolves merge-base semantics and
/// the prep dual-number block is pinned exactly, column widths included.
/// The change touches lines 11-12 of 12, so hunk ends reach two digits and
/// the column width is 2 (single-digit lines are space-padded).
#[test]
fn committed_pair_resolves_merge_base_and_pins_dual_number_block() {
    let repo = TestRepo::new("committed-dual");
    let base_lines = [
        "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven",
        "twelve",
    ];
    repo.write(
        "nums.txt",
        format!("{}\n", base_lines.join("\n")).as_bytes(),
    );
    repo.commit_all("base");
    let base_sha = repo.rev_parse("main");

    repo.branch("feature/dual");
    let mut head_lines = base_lines;
    head_lines[10] = "ELEVEN";
    head_lines[11] = "TWELVE";
    repo.write(
        "nums.txt",
        format!("{}\n", head_lines.join("\n")).as_bytes(),
    );
    repo.commit_all("change eleven twelve");
    let head_sha = repo.rev_parse("feature/dual");

    let scope = resolve_scope(
        repo.path(),
        ScopeKindArg::Committed,
        Some("main"),
        Some("feature/dual"),
    )
    .expect("resolve committed pair");
    assert_eq!(scope.kind, ScopeKind::Committed);
    assert_eq!(scope.kind.as_str(), "committed");
    assert_eq!(scope.working_tree_ref, None);
    assert_eq!(scope.base_sha, base_sha);
    assert_eq!(scope.merge_base_sha, base_sha);
    assert_eq!(scope.head_sha, head_sha);
    assert_eq!(scope.snapshot.base_sha, base_sha);
    assert_eq!(scope.snapshot.head_sha, head_sha);
    assert_eq!(scope.skipped_untracked, 0);
    assert_eq!(scope.snapshot.files.len(), 1);

    let prep = format_prep(&scope, repo.path(), None).expect("format prep");
    assert!(
        prep.contains("Stats: 1 files, +2/-2 lines (txt)"),
        "prep: {prep}"
    );
    assert!(prep.contains("change eleven twelve"), "prep: {prep}");
    let expected_block = concat!(
        "=== File: nums.txt (modified) +2/-2 | filePath: \"nums.txt\", oldStart: 8 ===\n",
        "=== Hunk @8: @@ -8,5 +8,5 @@ ===\n",
        " 8  8 | eight\n",
        " 9  9 | nine\n",
        "10 10 | ten\n",
        "11    |-eleven\n",
        "12    |-twelve\n",
        "   11 |+ELEVEN\n",
        "   12 |+TWELVE",
    );
    assert!(prep.contains(expected_block), "prep:\n{prep}");
}

/// (ii) Untracked file is included under Auto-dirty/Work and absent under
/// Committed.
#[test]
fn untracked_included_in_work_and_auto_dirty_but_not_committed() {
    let repo = TestRepo::new("untracked");
    repo.write("tracked.txt", b"a\nb\nc\n");
    repo.commit_all("base");

    repo.write("tracked.txt", b"a\nB\nc\n");
    repo.write("untracked.txt", b"hello\nworld\n");

    let auto = resolve_scope(repo.path(), ScopeKindArg::Auto, None, None).expect("resolve auto");
    assert_eq!(auto.kind, ScopeKind::Work);
    assert_eq!(auto.working_tree_ref.as_deref(), Some("work"));
    assert_eq!(auto.skipped_untracked, 0);
    let untracked = auto
        .snapshot
        .files
        .iter()
        .find(|entry| entry.path == "untracked.txt")
        .expect("untracked file in work snapshot");
    assert_eq!(untracked.status, FileStatus::Added);
    assert_eq!((untracked.additions, untracked.deletions), (2, 0));
    assert!(
        auto.snapshot
            .files
            .iter()
            .any(|entry| entry.path == "tracked.txt"),
        "tracked unstaged change also present: {:?}",
        auto.snapshot.files
    );

    let work = resolve_scope(repo.path(), ScopeKindArg::Work, None, None).expect("resolve work");
    assert_eq!(work.kind, ScopeKind::Work);
    assert!(
        work.snapshot
            .files
            .iter()
            .any(|entry| entry.path == "untracked.txt"),
        "explicit work includes untracked: {:?}",
        work.snapshot.files
    );

    let committed =
        resolve_scope(repo.path(), ScopeKindArg::Committed, None, None).expect("resolve committed");
    assert_eq!(committed.kind, ScopeKind::Committed);
    assert!(
        committed.snapshot.files.is_empty(),
        "committed at HEAD has no changes and no untracked: {:?}",
        committed.snapshot.files
    );
}

/// (iii) Staged scope carries the staged change only; the later unstaged
/// edit appears only under Unstaged.
#[test]
fn staged_scope_excludes_unstaged_change() {
    let repo = TestRepo::new("staged");
    repo.write("file.txt", b"one\ntwo\nthree\nfour\nfive\nsix\n");
    repo.commit_all("base");

    repo.write("file.txt", b"one\nTWO staged\nthree\nfour\nfive\nsix\n");
    repo.git_stdout(&["add", "file.txt"]);
    repo.write(
        "file.txt",
        b"one\nTWO staged\nthree\nfour\nFIVE unstaged\nsix\n",
    );

    let staged =
        resolve_scope(repo.path(), ScopeKindArg::Staged, None, None).expect("resolve staged");
    assert_eq!(staged.kind, ScopeKind::Staged);
    assert_eq!(staged.working_tree_ref.as_deref(), Some("staged"));
    assert_eq!(
        file_contents(&staged, "file.txt", LineKind::Add),
        vec!["TWO staged"],
        "staged snapshot must not carry the unstaged edit"
    );

    let unstaged =
        resolve_scope(repo.path(), ScopeKindArg::Unstaged, None, None).expect("resolve unstaged");
    assert_eq!(unstaged.kind, ScopeKind::Unstaged);
    assert_eq!(unstaged.working_tree_ref.as_deref(), Some("unstaged"));
    assert_eq!(
        file_contents(&unstaged, "file.txt", LineKind::Add),
        vec!["FIVE unstaged"]
    );
}

/// (iv) Auto on a clean repo resolves Committed.
#[test]
fn auto_clean_repo_resolves_committed() {
    let repo = TestRepo::new("auto-clean");
    repo.write("a.txt", b"a\n");
    repo.commit_all("base");
    repo.branch("feature/clean");
    repo.write("a.txt", b"a\nb\n");
    repo.commit_all("head");

    let scope = resolve_scope(repo.path(), ScopeKindArg::Auto, None, None).expect("resolve auto");
    assert_eq!(scope.kind, ScopeKind::Committed);
    assert_eq!(scope.working_tree_ref, None);
    assert_eq!(scope.snapshot.files.len(), 1);
    assert_eq!(scope.snapshot.files[0].path, "a.txt");
}

/// (v) Hunk header tuples parsed back out of the prep artifact equal the
/// snapshot's (file_path, old_start) set for non-ignored files.
#[test]
fn prep_hunk_headers_match_snapshot_tuples() {
    let repo = TestRepo::new("hunk-tuples");
    let v1: String = (1..=12).map(|i| format!("line{i:02}\n")).collect();
    repo.write("text.txt", v1.as_bytes());
    repo.write(
        "other.rs",
        b"fn a() {}\nfn b() {}\nfn c() {}\nfn d() {}\nfn e() {}\nfn f() {}\nfn g() {}\n",
    );
    repo.commit_all("base");

    repo.branch("feature/tuples");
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
    repo.write(
        "other.rs",
        b"fn a() {}\nfn b() {}\nfn C() {}\nfn d() {}\nfn e() {}\nfn f() {}\nfn g() {}\n",
    );
    repo.commit_all("head");

    let scope = resolve_scope(
        repo.path(),
        ScopeKindArg::Committed,
        Some("main"),
        Some("feature/tuples"),
    )
    .expect("resolve committed");
    let prep = format_prep(&scope, repo.path(), None).expect("format prep");

    let expected: BTreeSet<(String, u32)> = scope
        .snapshot
        .files
        .iter()
        .filter(|file| !file.ignored)
        .flat_map(|file| {
            file.hunks
                .iter()
                .map(move |hunk| (file.path.clone(), hunk.old_start))
        })
        .collect();
    assert!(
        expected.len() >= 3,
        "fixture needs multiple hunks: {expected:?}"
    );

    let mut parsed: BTreeSet<(String, u32)> = BTreeSet::new();
    for line in prep.lines() {
        let Some(rest) = line.strip_prefix("=== File: ") else {
            continue;
        };
        // `=== File: <path> (<status>) | filePath: "<path>", oldStart: <N> ===`
        let Some((before, _)) = rest.split_once(" | filePath: \"") else {
            continue;
        };
        let path = before.rsplit_once(" (").map_or(before, |(path, _)| path);
        let Some((_, after)) = line.split_once(", oldStart: ") else {
            continue;
        };
        let number: u32 = after
            .trim_end_matches(" ===")
            .trim()
            .parse()
            .expect("oldStart number");
        parsed.insert((path.to_owned(), number));
    }
    assert_eq!(parsed, expected);
}

#[test]
fn content_refs_map_each_kind() {
    assert_eq!(ScopeKindArg::default(), ScopeKindArg::Auto);
    assert_eq!(ScopeKindArg::Auto.as_str(), "auto");
    assert_eq!(
        content_refs("committed", "base-sha", "head-sha"),
        (
            ContentRef::GitSha("base-sha".to_owned()),
            ContentRef::GitSha("head-sha".to_owned())
        )
    );
    assert_eq!(
        content_refs("work", "base-sha", "head-sha"),
        (ContentRef::GitSha("base-sha".to_owned()), ContentRef::Disk)
    );
    assert_eq!(
        content_refs("staged", "base-sha", "head-sha"),
        (ContentRef::GitSha("HEAD".to_owned()), ContentRef::Index)
    );
    assert_eq!(
        content_refs("unstaged", "base-sha", "head-sha"),
        (ContentRef::Index, ContentRef::Disk)
    );
}

#[test]
fn prep_lists_ignored_files_and_binary_markers_and_extra_instructions_last() {
    let repo = TestRepo::new("prep-deviations");
    repo.write("text.txt", b"one\ntwo\nthree\n");
    repo.write("binary.bin", &[0x00, 0x01]);
    repo.commit_all("base");

    repo.branch("feature/deviations");
    repo.write("text.txt", b"one\nTWO\nthree\n");
    repo.write("binary.bin", &[0x00, 0x09, 0x08]);
    repo.write("package-lock.json", b"{}\n");
    repo.commit_all("head");

    let scope = resolve_scope(
        repo.path(),
        ScopeKindArg::Committed,
        Some("main"),
        Some("feature/deviations"),
    )
    .expect("resolve committed");
    let prep = format_prep(&scope, repo.path(), Some("Focus on text.txt.")).expect("format prep");

    assert!(
        prep.contains("Stats: 3 files, +2/-1 lines (bin, json, txt)"),
        "stats cover all files pre-filter: {prep}"
    );
    assert!(
        prep.contains("=== IGNORED FILES ===\npackage-lock.json\n"),
        "ignored inventory section: {prep}"
    );
    assert!(
        !prep.contains("=== File: package-lock.json"),
        "ignored file has no hunk block: {prep}"
    );
    assert!(prep.contains("[binary]"), "binary marker: {prep}");
    assert!(
        prep.ends_with("=== ADDITIONAL INSTRUCTIONS ===\nFocus on text.txt."),
        "extra instructions verbatim last: {prep}"
    );
    // Section order: STATS < COMMIT MESSAGES < IGNORED < HUNKS < ADDITIONAL.
    let positions = [
        prep.find("=== STATS ===").expect("stats"),
        prep.find("=== COMMIT MESSAGES ===").expect("messages"),
        prep.find("=== IGNORED FILES ===").expect("ignored"),
        prep.find("=== HUNKS ===").expect("hunks"),
        prep.find("=== ADDITIONAL INSTRUCTIONS ===")
            .expect("instructions"),
    ];
    assert!(
        positions.windows(2).all(|pair| pair[0] < pair[1]),
        "{positions:?}"
    );
}
