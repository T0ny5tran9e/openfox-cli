//! Hermetic tests for cross-run finding state (plan Todo 10): compare
//! buckets ported from OCR `session/compare.go`, dedup markers, the
//! hidden fingerprint block, the since-last-review section, and the
//! capped prior-findings prompt context.
//!
//! Bucket goldens mirror OCR `compare_test.go` case names so the two
//! suites can be diffed for port fidelity.

use std::collections::{HashMap, HashSet};

use openfox_diff::{ChangedFile, FileStatus};
use openfox_review::compare::{
    CompareResult, PriorState, compare, dedup_marker, extract_dedup_fingerprints, finding_key,
    hidden_fingerprint_block, prior_findings_context, rename_map, reviewed_paths,
    since_last_review, stamp_fingerprints,
};
use openfox_schema::{
    DiffSide, Finding, FindingCategory, FindingSource, Severity, finding_fingerprint,
};

/// Compact finding builder mirroring OCR's `cmt` helper: path, line,
/// category, title, body.
fn f(path: &str, line: u64, category: FindingCategory, title: &str, body: &str) -> Finding {
    Finding {
        id: format!("id:{path}:{line}:{title}"),
        severity: Severity::Warning,
        title: title.to_owned(),
        body: body.to_owned(),
        file_path: path.to_owned(),
        start_line: line,
        end_line: line,
        side: DiffSide::Right,
        confidence: 0.9,
        evidence: Vec::new(),
        category,
        suggestion: None,
        fingerprint: None,
        source: FindingSource::Llm,
    }
}

/// Bucket membership as "path:startline" so a case pins membership and
/// order at once (OCR `ids`).
fn ids(findings: &[Finding]) -> Vec<String> {
    findings
        .iter()
        .map(|finding| format!("{}:{}", finding.file_path, finding.start_line))
        .collect()
}

fn set(paths: &[&str]) -> HashSet<String> {
    paths.iter().map(|p| (*p).to_owned()).collect()
}

fn renamed(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(old, new)| ((*old).to_owned(), (*new).to_owned()))
        .collect()
}

fn buckets(
    before: &[Finding],
    after: &[Finding],
    reviewed: Option<HashSet<String>>,
    renamed: HashMap<String, String>,
) -> (Vec<String>, Vec<String>, Vec<String>, Vec<String>) {
    let result = compare(before, after, reviewed.as_ref(), &renamed);
    (
        ids(&result.new),
        ids(&result.persisting),
        ids(&result.resolved),
        ids(&result.not_reviewed),
    )
}

// ---------------------------------------------------------------------------
// compare bucket goldens (OCR compare_test.go cases)
// ---------------------------------------------------------------------------

#[test]
fn line_drift_keeps_the_finding_persisting() {
    let before = [f("a.txt", 40, FindingCategory::Bug, "t", "x := 1")];
    let after = [f("a.txt", 52, FindingCategory::Bug, "t", "x := 1")];
    let (new, persisting, resolved, not_reviewed) = buckets(&before, &after, None, HashMap::new());
    assert!(new.is_empty(), "{new:?}");
    assert_eq!(
        persisting,
        ["a.txt:52"],
        "persisting carries the after copy"
    );
    assert!(resolved.is_empty(), "{resolved:?}");
    assert!(not_reviewed.is_empty(), "{not_reviewed:?}");
}

#[test]
fn reindented_snippet_keeps_the_finding_persisting() {
    let before = [f("a.txt", 40, FindingCategory::Bug, "t", "x := 1\ny := 2")];
    let after = [f(
        "a.txt",
        41,
        FindingCategory::Bug,
        "t",
        "\t\tx := 1\n\t\ty := 2",
    )];
    let (_, persisting, resolved, _) = buckets(&before, &after, None, HashMap::new());
    assert_eq!(persisting, ["a.txt:41"]);
    assert!(resolved.is_empty());
}

#[test]
fn reworded_title_with_the_same_body_persists() {
    // OpenFox has no separate code-snippet field: the body is the
    // identity, the title is decorative (OCR's ExistingCode/Content split
    // maps to body/title fallback).
    let before = [f("a.txt", 40, FindingCategory::Bug, "unused var", "x := 1")];
    let after = [f("a.txt", 40, FindingCategory::Bug, "never read", "x := 1")];
    let (_, persisting, resolved, _) = buckets(&before, &after, None, HashMap::new());
    assert_eq!(persisting, ["a.txt:40"]);
    assert!(resolved.is_empty());
}

#[test]
fn reworded_body_splits_into_new_and_resolved() {
    let before = [f(
        "a.txt",
        40,
        FindingCategory::Bug,
        "t",
        "missing error check",
    )];
    let after = [f(
        "a.txt",
        40,
        FindingCategory::Bug,
        "t",
        "the error is dropped",
    )];
    let (new, _, resolved, _) = buckets(&before, &after, None, HashMap::new());
    assert_eq!(new, ["a.txt:40"]);
    assert_eq!(resolved, ["a.txt:40"]);
}

#[test]
fn changed_category_splits_into_new_and_resolved() {
    let before = [f("a.txt", 40, FindingCategory::Bug, "t", "x := 1")];
    let after = [f("a.txt", 40, FindingCategory::Style, "t", "x := 1")];
    let (new, _, resolved, _) = buckets(&before, &after, None, HashMap::new());
    assert_eq!(new, ["a.txt:40"]);
    assert_eq!(resolved, ["a.txt:40"]);
}

#[test]
fn changed_snippet_splits_into_new_and_resolved() {
    let before = [f("a.txt", 40, FindingCategory::Bug, "t", "x := 1")];
    let after = [f("a.txt", 40, FindingCategory::Bug, "t", "x := 2")];
    let (new, _, resolved, _) = buckets(&before, &after, None, HashMap::new());
    assert_eq!(new, ["a.txt:40"]);
    assert_eq!(resolved, ["a.txt:40"]);
}

#[test]
fn two_before_and_one_after_leaves_one_resolved() {
    let before = [
        f("a.txt", 10, FindingCategory::Bug, "t", "x := 1"),
        f("a.txt", 20, FindingCategory::Bug, "t", "x := 1"),
    ];
    let after = [f("a.txt", 11, FindingCategory::Bug, "t", "x := 1")];
    let (new, persisting, resolved, _) = buckets(&before, &after, None, HashMap::new());
    assert!(new.is_empty(), "{new:?}");
    assert_eq!(persisting, ["a.txt:11"]);
    assert_eq!(resolved, ["a.txt:20"], "multiset match consumes one copy");
}

#[test]
fn two_before_and_three_after_leaves_one_new() {
    let before = [
        f("a.txt", 10, FindingCategory::Bug, "t", "x := 1"),
        f("a.txt", 20, FindingCategory::Bug, "t", "x := 1"),
    ];
    let after = [
        f("a.txt", 11, FindingCategory::Bug, "t", "x := 1"),
        f("a.txt", 21, FindingCategory::Bug, "t", "x := 1"),
        f("a.txt", 31, FindingCategory::Bug, "t", "x := 1"),
    ];
    let (new, persisting, resolved, _) = buckets(&before, &after, None, HashMap::new());
    assert_eq!(new, ["a.txt:31"]);
    assert_eq!(persisting, ["a.txt:11", "a.txt:21"]);
    assert!(resolved.is_empty(), "{resolved:?}");
}

#[test]
fn blank_body_falls_back_to_title() {
    let before = [f(
        "a.txt",
        40,
        FindingCategory::Bug,
        "missing error check",
        "",
    )];
    let after = [f(
        "a.txt",
        77,
        FindingCategory::Bug,
        "missing   error check",
        "",
    )];
    let (_, persisting, resolved, _) = buckets(&before, &after, None, HashMap::new());
    assert_eq!(persisting, ["a.txt:77"], "title whitespace collapses");
    assert!(resolved.is_empty());
}

#[test]
fn blank_body_reworded_splits_into_new_and_resolved() {
    let before = [f(
        "a.txt",
        40,
        FindingCategory::Bug,
        "missing error check",
        "",
    )];
    let after = [f(
        "a.txt",
        40,
        FindingCategory::Bug,
        "the error is dropped",
        "",
    )];
    let (new, _, resolved, _) = buckets(&before, &after, None, HashMap::new());
    assert_eq!(new, ["a.txt:40"]);
    assert_eq!(resolved, ["a.txt:40"]);
}

#[test]
fn empty_before_makes_everything_new() {
    let after = [f("a.txt", 5, FindingCategory::Bug, "t", "x := 1")];
    let (new, persisting, resolved, _) = buckets(&[], &after, None, HashMap::new());
    assert_eq!(new, ["a.txt:5"]);
    assert!(persisting.is_empty());
    assert!(resolved.is_empty());
}

#[test]
fn empty_after_makes_everything_resolved() {
    let before = [f("a.txt", 5, FindingCategory::Bug, "t", "x := 1")];
    let reviewed = set(&["a.txt"]);
    let (_, _, resolved, not_reviewed) = buckets(&before, &[], Some(reviewed), HashMap::new());
    assert_eq!(resolved, ["a.txt:5"]);
    assert!(not_reviewed.is_empty());
}

#[test]
fn a_file_the_after_run_skipped_is_not_resolved() {
    // Load-bearing: a prior finding whose file is outside the new diff
    // scope must land in not_reviewed, never be claimed as addressed.
    let before = [
        f("a.txt", 5, FindingCategory::Bug, "t", "x := 1"),
        f("skipped.txt", 9, FindingCategory::Bug, "t", "y := 2"),
    ];
    let reviewed = set(&["a.txt"]);
    let (_, _, resolved, not_reviewed) = buckets(&before, &[], Some(reviewed), HashMap::new());
    assert_eq!(resolved, ["a.txt:5"]);
    assert_eq!(not_reviewed, ["skipped.txt:9"]);
}

#[test]
fn a_nil_reviewed_set_restores_naive_resolved() {
    let before = [
        f("a.txt", 5, FindingCategory::Bug, "t", "x := 1"),
        f("skipped.txt", 9, FindingCategory::Bug, "t", "y := 2"),
    ];
    let (_, _, resolved, not_reviewed) = buckets(&before, &[], None, HashMap::new());
    assert_eq!(resolved, ["a.txt:5", "skipped.txt:9"]);
    assert!(not_reviewed.is_empty());
}

#[test]
fn reviewed_paths_match_across_path_spellings() {
    let before = [f(
        "./pkg/../pkg/a.txt",
        5,
        FindingCategory::Bug,
        "t",
        "x := 1",
    )];
    let reviewed = set(&["pkg/a.txt"]);
    let (_, _, resolved, not_reviewed) = buckets(&before, &[], Some(reviewed), HashMap::new());
    assert_eq!(resolved, ["./pkg/../pkg/a.txt:5"]);
    assert!(not_reviewed.is_empty());
}

#[test]
fn renamed_path_matches_findings_across_runs() {
    // Before finding sits on the old path; the after run reviewed the new
    // path. The rename map must bridge them or the finding would be
    // misfiled as new + not_reviewed.
    let before = [f("old/a.txt", 10, FindingCategory::Bug, "t", "x := 1")];
    let after = [f("new/a.txt", 12, FindingCategory::Bug, "t", "x := 1")];
    let reviewed = set(&["new/a.txt"]);
    let renames = renamed(&[("old/a.txt", "new/a.txt")]);
    let (new, persisting, resolved, not_reviewed) =
        buckets(&before, &after, Some(reviewed), renames);
    assert!(new.is_empty(), "{new:?}");
    assert_eq!(persisting, ["new/a.txt:12"]);
    assert!(resolved.is_empty(), "{resolved:?}");
    assert!(not_reviewed.is_empty(), "{not_reviewed:?}");
}

#[test]
fn renamed_path_prior_finding_outside_new_scope_is_not_reviewed() {
    let before = [f("old/a.txt", 10, FindingCategory::Bug, "t", "x := 1")];
    let renames = renamed(&[("old/a.txt", "new/a.txt")]);
    let reviewed = set(&["unrelated.txt"]);
    let (_, _, resolved, not_reviewed) = buckets(&before, &[], Some(reviewed), renames);
    assert!(resolved.is_empty(), "{resolved:?}");
    assert_eq!(not_reviewed, ["old/a.txt:10"]);
}

#[test]
fn a_pathless_finding_is_not_reviewed_not_resolved() {
    let before = [f("", 0, FindingCategory::Bug, "t", "whole diff")];
    let reviewed = set(&["a.txt"]);
    let (_, _, resolved, not_reviewed) = buckets(&before, &[], Some(reviewed), HashMap::new());
    assert!(
        resolved.is_empty(),
        "a pathless finding cannot be claimed fixed"
    );
    assert_eq!(not_reviewed, [":0"]);
}

#[test]
fn buckets_sort_deterministically_by_path_line_category_title_body() {
    let before = [
        f("z.txt", 3, FindingCategory::Bug, "b", "body"),
        f("a.txt", 90, FindingCategory::Style, "s", "body"),
        f("a.txt", 7, FindingCategory::Bug, "a", "gone-a7"),
        f("a.txt", 7, FindingCategory::Bug, "z", "gone-z7"),
    ];
    let after = [
        f("m.txt", 4, FindingCategory::Bug, "m", "fresh"),
        f("b.txt", 12, FindingCategory::Bug, "b12", "fresh"),
        f("b.txt", 2, FindingCategory::Bug, "b2", "fresh"),
    ];
    let reviewed = set(&["a.txt", "b.txt", "m.txt", "z.txt"]);
    let (new, _, resolved, _) = buckets(&before, &after, Some(reviewed), HashMap::new());
    assert_eq!(new, ["b.txt:2", "b.txt:12", "m.txt:4"]);
    assert_eq!(
        resolved,
        ["a.txt:7", "a.txt:7", "a.txt:90", "z.txt:3"],
        "stable sort: path, then line, then category, then title"
    );
}

#[test]
fn two_empty_sessions_produce_four_empty_buckets() {
    let (new, persisting, resolved, not_reviewed) =
        buckets(&[], &[], Some(HashSet::new()), HashMap::new());
    assert!(new.is_empty() && persisting.is_empty() && resolved.is_empty());
    assert!(not_reviewed.is_empty());
}

#[test]
fn finding_key_excludes_line_and_normalises_path_category_and_body() {
    let a = f("./a.txt", 1, FindingCategory::Bug, "t", "x  =\n1");
    let b = f("a.txt", 99, FindingCategory::Bug, "t", "x = 1");
    assert_eq!(finding_key(&a, "./a.txt"), finding_key(&b, "a.txt"));
    let c = f("a.txt", 1, FindingCategory::Security, "t", "x = 1");
    assert_ne!(finding_key(&a, "a.txt"), finding_key(&c, "a.txt"));
}

// ---------------------------------------------------------------------------
// fingerprint stamping
// ---------------------------------------------------------------------------

#[test]
fn stamp_fingerprints_overwrites_model_authored_values() {
    let mut findings = vec![
        f("a.txt", 10, FindingCategory::Bug, "t", "x := 1"),
        f("b.txt", 20, FindingCategory::Style, "s", "y := 2"),
    ];
    findings[0].fingerprint = Some("modelmade12hex".to_owned());
    stamp_fingerprints(&mut findings);
    assert_eq!(
        findings[0].fingerprint.as_deref(),
        Some(finding_fingerprint("a.txt", 10, "x := 1").as_str()),
        "pipeline recipe wins over any model-authored value"
    );
    assert_eq!(
        findings[1].fingerprint.as_deref(),
        Some(finding_fingerprint("b.txt", 20, "y := 2").as_str())
    );
}

// ---------------------------------------------------------------------------
// dedup markers + hidden fingerprint block
// ---------------------------------------------------------------------------

#[test]
fn dedup_marker_is_the_twelve_hex_html_comment() {
    assert_eq!(
        dedup_marker("abc123def456"),
        "<!-- openfox:dedup abc123def456 -->"
    );
}

#[test]
fn extract_dedup_fingerprints_reads_every_marker_in_a_body() {
    let body = format!(
        "**t**: d\n{}\nnoise\n{}\n",
        dedup_marker("aaaaaaaaaaaa"),
        dedup_marker("bbbbbbbbbbbb")
    );
    assert_eq!(
        extract_dedup_fingerprints(&body),
        ["aaaaaaaaaaaa", "bbbbbbbbbbbb"]
    );
    assert!(extract_dedup_fingerprints("no markers here").is_empty());
}

#[test]
fn hidden_block_round_trips_prior_state() {
    let findings = vec![
        f("src/a.rs", 10, FindingCategory::Bug, "t", "x = 1"),
        f(
            "src/b.rs",
            3,
            FindingCategory::Style,
            "s",
            "body with --> arrow",
        ),
    ];
    let block = hidden_fingerprint_block("deadbeefcafe", &findings);

    assert!(block.contains("<!-- openfox:review -->"), "upsert identity");
    assert!(block.contains("head_sha: deadbeefcafe"));
    assert!(block.contains("fingerprints: "));
    // The arrow inside the stored body must be sanitised so the metadata
    // stays inside one HTML comment: exactly two `-->` remain (marker
    // line + comment terminator).
    assert_eq!(
        block.matches("-->").count(),
        2,
        "body arrow must not terminate the hidden comment early: {block}"
    );

    let state = PriorState::from_bodies([block.as_str()]).expect("prior block parses");
    assert_eq!(state.head_sha.as_deref(), Some("deadbeefcafe"));
    assert_eq!(state.findings.len(), 2);
    for original in &findings {
        let round_tripped = state
            .findings
            .iter()
            .find(|finding| finding.file_path == original.file_path)
            .expect("finding round-trips");
        assert_eq!(
            finding_key(round_tripped, &round_tripped.file_path),
            finding_key(original, &original.file_path),
            "compare identity survives the block round trip"
        );
    }
    for finding in &findings {
        assert!(state.fingerprints.contains(&finding_fingerprint(
            &finding.file_path,
            finding.start_line,
            &finding.body
        )));
    }
}

#[test]
fn prior_state_merges_marker_hit_and_inline_dedup_markers() {
    let mut state = PriorState::default();
    state.merge_marker(
        Some("cafebabe".to_owned()),
        ["aaaaaaaaaaaa".to_owned(), "bbbbbbbbbbbb".to_owned()],
    );
    let inline = format!("body {}", dedup_marker("cccccccccccc"));
    let from_inline =
        PriorState::from_bodies([inline.as_str()]).expect("dedup marker is prior art");
    state.merge_marker(None, from_inline.fingerprints);
    assert_eq!(state.head_sha.as_deref(), Some("cafebabe"));
    assert_eq!(state.fingerprints.len(), 3);
}

#[test]
fn from_bodies_returns_none_without_prior_artifacts() {
    assert!(PriorState::from_bodies(["just a comment"]).is_none());
    assert!(PriorState::from_bodies(std::iter::empty::<&str>()).is_none());
}

#[test]
fn from_bodies_reads_dedup_markers_without_a_hidden_block() {
    let body = format!("**t**: d\n{}", dedup_marker("dddddddddddd"));
    let state = PriorState::from_bodies([body.as_str()]).expect("marker is prior art");
    assert!(state.head_sha.is_none());
    assert!(state.findings.is_empty());
    assert!(state.fingerprints.contains("dddddddddddd"));
}

// ---------------------------------------------------------------------------
// since-last-review section
// ---------------------------------------------------------------------------

fn demo_result() -> CompareResult {
    let before = [
        f("a.txt", 10, FindingCategory::Bug, "kept", "x := 1"),
        f("b.txt", 20, FindingCategory::Style, "fixed", "y := 2"),
        f("c.txt", 5, FindingCategory::Bug, "gone", "z := 3"),
    ];
    let after = [
        f("a.txt", 11, FindingCategory::Bug, "kept", "x := 1"),
        f("d.txt", 7, FindingCategory::Bug, "fresh", "w := 4"),
    ];
    let reviewed = set(&["a.txt", "b.txt", "d.txt"]);
    compare(&before, &after, Some(&reviewed), &HashMap::new())
}

#[test]
fn since_last_review_renders_the_counts_line() {
    let section = since_last_review(&demo_result(), 10).expect("non-zero activity");
    assert_eq!(
        section.lines().next().unwrap(),
        "Since last review: 1 new, 1 persisting, 1 addressed, 1 not rechecked"
    );
    assert!(section.contains("Addressed (1):"), "{section}");
    assert!(section.contains("- b.txt:20 fixed"), "{section}");
    assert!(section.contains("Not rechecked (1):"), "{section}");
    assert!(section.contains("- c.txt:5 gone"), "{section}");
}

#[test]
fn since_last_review_never_says_addressed_when_nothing_was_rechecked_in_scope() {
    // Failure case from the plan: the prior file is outside the new diff
    // scope, so everything unmatched is not-rechecked. The summary must
    // not claim "addressed".
    let before = [f("skipped.txt", 9, FindingCategory::Bug, "t", "y := 2")];
    let reviewed = set(&["a.txt"]);
    let result = compare(&before, &[], Some(&reviewed), &HashMap::new());
    let section = since_last_review(&result, 10).expect("counts exist");
    assert!(
        !section.contains("addressed"),
        "not-rechecked must never be reported as addressed: {section}"
    );
    assert!(section.contains("1 not rechecked"), "{section}");
}

#[test]
fn resolved_visible_max_caps_addressed_and_not_rechecked_rows() {
    let before = [
        f("a.txt", 1, FindingCategory::Bug, "one", "b1"),
        f("b.txt", 2, FindingCategory::Bug, "two", "b2"),
        f("c.txt", 3, FindingCategory::Bug, "three", "b3"),
        f("x.txt", 1, FindingCategory::Bug, "four", "b4"),
        f("y.txt", 2, FindingCategory::Bug, "five", "b5"),
        f("z.txt", 3, FindingCategory::Bug, "six", "b6"),
    ];
    let reviewed = set(&["a.txt", "b.txt", "c.txt"]);
    let result = compare(&before, &[], Some(&reviewed), &HashMap::new());
    let section = since_last_review(&result, 2).expect("counts exist");
    let addressed_rows = section
        .lines()
        .filter(|line| line.starts_with("- "))
        .count();
    assert_eq!(
        addressed_rows, 4,
        "exactly 2 addressed + 2 not-rechecked rows: {section}"
    );
    assert_eq!(
        section.lines().filter(|l| *l == "+1 more").count(),
        2,
        "one overflow line per capped block: {section}"
    );
    assert_eq!(
        section
            .lines()
            .filter(|l| l.starts_with("- "))
            .filter(|l| l.contains("a.txt") || l.contains("b.txt") || l.contains("c.txt"))
            .count(),
        2,
        "addressed block capped at resolved_visible_max=2: {section}"
    );
}

#[test]
fn since_last_review_is_none_when_all_buckets_are_empty() {
    let result = compare(&[], &[], Some(&HashSet::new()), &HashMap::new());
    assert!(since_last_review(&result, 10).is_none());
}

// ---------------------------------------------------------------------------
// prior-findings prompt context
// ---------------------------------------------------------------------------

#[test]
fn prior_findings_context_lists_findings_and_respects_the_cap() {
    let findings = vec![
        f("a.txt", 10, FindingCategory::Bug, "one", "x := 1"),
        f("b.txt", 20, FindingCategory::Style, "two", "y := 2"),
    ];
    let context = prior_findings_context(&findings, 8000);
    assert!(context.starts_with("PREVIOUS FINDINGS"), "{context}");
    assert!(context.contains("a.txt:10"), "{context}");
    assert!(context.contains("b.txt:20"), "{context}");

    let capped = prior_findings_context(&findings, 60);
    assert!(
        capped.len() <= 60,
        "cap is strict, got {}: {capped}",
        capped.len()
    );
    assert!(capped.ends_with("[truncated]"), "{capped}");
    assert!(prior_findings_context(&[], 8000).is_empty());
}

// ---------------------------------------------------------------------------
// reviewed paths / renames from a diff snapshot
// ---------------------------------------------------------------------------

fn changed(path: &str, previous: Option<&str>, status: FileStatus) -> ChangedFile {
    ChangedFile {
        path: path.to_owned(),
        previous_path: previous.map(str::to_owned),
        status,
        additions: 1,
        deletions: 0,
        binary: false,
        hunks: Vec::new(),
        ignored: false,
    }
}

#[test]
fn reviewed_paths_normalises_snapshot_paths() {
    let files = vec![changed("./a.txt", None, FileStatus::Modified)];
    assert_eq!(reviewed_paths(&files), set(&["a.txt"]));
}

#[test]
fn rename_map_bridges_old_and_new_paths_for_renames_only() {
    let files = vec![
        changed("new/a.txt", Some("old/a.txt"), FileStatus::Renamed),
        changed("b.txt", Some("old/b.txt"), FileStatus::Modified),
        changed("c.txt", None, FileStatus::Added),
    ];
    let map = rename_map(&files);
    assert_eq!(map.get("old/a.txt").map(String::as_str), Some("new/a.txt"));
    assert!(
        !map.contains_key("old/b.txt"),
        "only renames/copies bridge paths"
    );
    assert!(map.is_empty() || !map.contains_key("c.txt"));
}
