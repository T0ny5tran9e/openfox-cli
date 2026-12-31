use openfox_render::{RenderPolicy, render_md_with_policy};
use openfox_schema::{
    DiffSide, FileEntry, Finding, FindingCategory, FindingSource, Prologue, PullRequest,
    QualityReport, Repository, Review, Severity, Summary,
};

fn sample_review() -> Review {
    Review {
        schema_version: openfox_schema::SCHEMA_VERSION.to_owned(),
        review_id: "r1".into(),
        repository: Repository {
            owner: "o".into(),
            name: "n".into(),
            id: 1,
        },
        pull_request: PullRequest {
            number: 1,
            url: "https://example.invalid/pr/1".into(),
        },
        base_sha: "b".into(),
        head_sha: "h".into(),
        generated_at: "2026-01-01T00:00:00Z".into(),
        summary: Summary {
            title: "t".into(),
            prologue: Prologue {
                outcome: Some("out".into()),
                ..Default::default()
            },
            risk_context: "rc".into(),
            requirement_coverage: vec![],
        },
        segments: vec![],
        files: vec![FileEntry {
            path: "src/lib.rs".into(),
            status: "modified".into(),
            additions: 1,
            deletions: 0,
        }],
        findings: vec![Finding {
            id: "f1".into(),
            severity: Severity::Warning,
            title: "t".into(),
            body: "body".into(),
            file_path: "src/lib.rs".into(),
            start_line: 1,
            end_line: 1,
            side: DiffSide::Right,
            confidence: 0.9,
            evidence: vec!["secret-evidence-line".into()],
            category: FindingCategory::Other,
            suggestion: None,
            fingerprint: None,
            source: FindingSource::Llm,
        }],
        quality: QualityReport::default(),
        blast_radius: None,
        effort: None,
        cross_repo: None,
    }
}

#[test]
fn verbosity_0_hides_evidence_lines_verbosity_2_shows_them() {
    let review = sample_review();
    let v0 = render_md_with_policy(&review, RenderPolicy { verbosity: 0 }).unwrap();
    let v2 = render_md_with_policy(&review, RenderPolicy { verbosity: 2 }).unwrap();
    assert!(
        !v0.contains("secret-evidence-line"),
        "v0 should hide evidence: {v0}"
    );
    assert!(!v0.contains("Evidence"), "v0 should hide evidence block");
    assert!(
        v2.contains("secret-evidence-line"),
        "v2 should show evidence: {v2}"
    );
    assert!(v2.contains("Evidence"));
}
