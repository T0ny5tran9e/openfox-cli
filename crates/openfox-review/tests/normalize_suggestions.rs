use openfox_diff::{ChangedFile, DiffLine, DiffSnapshot, FileStatus, Hunk, LineKind};
use openfox_review::normalize::{
    ExpectedIdentity, sanitize_suggestions, validate_against_snapshot,
};
use openfox_schema::{
    BlastRadius, BlastRadiusLevel, Complexity, ComplexityLevel, DiffSide, FileEntry, Finding,
    FindingCategory, FindingSource, HunkRef, LineRef, LineRefSide, Prologue, QualityReport, Review,
    RiskLevel, Segment, Severity, Summary,
};

fn hunk() -> Hunk {
    Hunk {
        old_start: 1,
        old_count: 1,
        new_start: 1,
        new_count: 2,
        lines: vec![
            DiffLine {
                kind: LineKind::Delete,
                content: "let total = compute_total(items);".to_owned(),
                old_line: Some(1),
                new_line: None,
                no_newline_at_eof: false,
            },
            DiffLine {
                kind: LineKind::Add,
                content: "let total = computeTotal(items);".to_owned(),
                old_line: None,
                new_line: Some(1),
                no_newline_at_eof: false,
            },
            DiffLine {
                kind: LineKind::Add,
                content: "println!(\"{total}\");".to_owned(),
                old_line: None,
                new_line: Some(2),
                no_newline_at_eof: false,
            },
        ],
    }
}

fn snapshot() -> DiffSnapshot {
    DiffSnapshot {
        base_sha: "base".to_owned(),
        head_sha: "head".to_owned(),
        files: vec![ChangedFile {
            path: "src/main.rs".to_owned(),
            previous_path: None,
            status: FileStatus::Modified,
            additions: 2,
            deletions: 1,
            binary: false,
            hunks: vec![hunk()],
            ignored: false,
        }],
    }
}

fn finding(suggestion: Option<String>) -> Finding {
    Finding {
        id: "F1".to_owned(),
        severity: Severity::Warning,
        title: "use computeTotal".to_owned(),
        body: "rename call".to_owned(),
        file_path: "src/main.rs".to_owned(),
        start_line: 1,
        end_line: 1,
        side: DiffSide::Right,
        confidence: 0.9,
        evidence: vec!["e".to_owned()],
        category: FindingCategory::Bug,
        suggestion,
        fingerprint: None,
        source: FindingSource::Llm,
    }
}

fn review(f: Finding) -> Review {
    // minimal review; we only exercise sanitize_suggestions directly for most tests
    Review {
        schema_version: openfox_schema::SCHEMA_VERSION.to_owned(),
        review_id: "r1".to_owned(),
        repository: openfox_schema::Repository {
            owner: "o".to_owned(),
            name: "n".to_owned(),
            id: 1,
        },
        pull_request: openfox_schema::PullRequest {
            number: 1,
            url: "https://example.test/pr/1".to_owned(),
        },
        base_sha: "base".to_owned(),
        head_sha: "head".to_owned(),
        generated_at: "2026-01-01T00:00:00Z".to_owned(),
        summary: Summary {
            title: "t".to_owned(),
            prologue: Prologue {
                motivation: None,
                root_cause: None,
                outcome: Some("o".to_owned()),
                diagram: None,
                key_changes: vec![],
                focus_areas: vec![],
                complexity: Some(Complexity {
                    level: ComplexityLevel::Low,
                    reasoning: "r".to_owned(),
                }),
            },
            risk_context: "r".to_owned(),
            requirement_coverage: vec![],
        },
        segments: vec![Segment {
            id: "s1".to_owned(),
            title: "s".to_owned(),
            summary: "s".to_owned(),
            file_paths: vec!["src/main.rs".to_owned()],
            hunk_refs: vec![HunkRef {
                file_path: "src/main.rs".to_owned(),
                old_start: 1,
            }],
            key_changes: vec![openfox_schema::KeyChange {
                content: "c".to_owned(),
                line_refs: vec![LineRef {
                    file_path: "src/main.rs".to_owned(),
                    side: LineRefSide::Additions,
                    start_line: 1,
                    end_line: 1,
                }],
            }],
            risk: Some(RiskLevel::Low),
            risk_reasons: vec![],
            finding_ids: vec![f.id.clone()],
            clearance_note: None,
        }],
        files: vec![FileEntry {
            path: "src/main.rs".to_owned(),
            status: "modified".to_owned(),
            additions: 2,
            deletions: 1,
        }],
        findings: vec![f],
        quality: QualityReport::default(),
        blast_radius: Some(BlastRadius {
            level: BlastRadiusLevel::Small,
            reasons: vec![],
        }),
        effort: None,
        cross_repo: None,
    }
}

#[test]
fn drops_suggestion_outside_hunk_unified_diff() {
    let mut r = review(finding(Some("@@ -1,1 +99,1 @@\n-old\n+new\n".to_owned())));
    let dropped = sanitize_suggestions(&mut r, &snapshot());
    assert_eq!(dropped, 1);
    assert_eq!(r.findings[0].suggestion, None);
}

#[test]
fn keeps_plain_replacement_suggestion_inside_anchored_hunk() {
    let mut r = review(finding(Some("let total = computeTotal(items);".to_owned())));
    let dropped = sanitize_suggestions(&mut r, &snapshot());
    assert_eq!(dropped, 0);
    assert_eq!(
        r.findings[0].suggestion.as_deref(),
        Some("let total = computeTotal(items);")
    );
}

#[test]
fn drops_irrelevant_plain_suggestion() {
    let mut r = review(finding(Some(
        "completely unrelated database migration string zzzqqq".to_owned(),
    )));
    let dropped = sanitize_suggestions(&mut r, &snapshot());
    assert_eq!(dropped, 1);
    assert_eq!(r.findings[0].suggestion, None);
}

#[test]
fn drops_blank_suggestion() {
    let mut r = review(finding(Some("   \n  ".to_owned())));
    let dropped = sanitize_suggestions(&mut r, &snapshot());
    assert_eq!(dropped, 1);
    assert_eq!(r.findings[0].suggestion, None);
}

#[test]
fn valid_unified_diff_inside_hunk_kept() {
    let mut r = review(finding(Some(
        "@@ -1,1 +1,1 @@\n-let total = compute_total(items);\n+let total = computeTotal(items);\n"
            .to_owned(),
    )));
    let dropped = sanitize_suggestions(&mut r, &snapshot());
    assert_eq!(dropped, 0);
    assert!(r.findings[0].suggestion.is_some());
}

#[test]
fn validate_reports_dropped_suggestion_count() {
    let mut r = review(finding(Some("@@ -1,1 +99,1 @@\n-old\n+new\n".to_owned())));
    let snap = snapshot();
    let expected = ExpectedIdentity {
        review_id: "r1",
        generated_at: "2026-01-01T00:00:00Z",
        repository_owner: "o",
        repository_name: "n",
        repository_id: 1,
        pull_request_number: 1,
        pull_request_url: "https://example.test/pr/1",
    };
    validate_against_snapshot(&mut r, &snap, &expected).expect("valid review");
    assert_eq!(r.findings[0].suggestion, None);
    assert!(
        r.quality
            .warnings
            .iter()
            .any(|w| w.contains("dropped 1 invalid suggestion"))
    );
}

#[test]
fn validate_stamps_canonical_fingerprint_overwriting_model_value() {
    use openfox_schema::finding_fingerprint;
    let mut f = finding(None);
    f.fingerprint = Some("badbadbadbad".to_owned());
    let mut r = review(f);
    let snap = snapshot();
    let expected = ExpectedIdentity {
        review_id: "r1",
        generated_at: "2026-01-01T00:00:00Z",
        repository_owner: "o",
        repository_name: "n",
        repository_id: 1,
        pull_request_number: 1,
        pull_request_url: "https://example.test/pr/1",
    };
    validate_against_snapshot(&mut r, &snap, &expected).expect("valid review");
    let expected_fp = finding_fingerprint("src/main.rs", 1, "rename call");
    assert_eq!(
        r.findings[0].fingerprint.as_deref(),
        Some(expected_fp.as_str())
    );
    assert_eq!(expected_fp.len(), 12);
}
