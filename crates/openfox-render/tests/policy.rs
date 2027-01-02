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

#[test]
fn v4_fields_render_in_md_and_html() {
    use openfox_render::render;
    use openfox_schema::{
        BlastRadius, BlastRadiusLevel, CrossRepoConflict, CrossRepoReport, EffortMode,
        RequirementCoverage, RequirementStatus, ReviewEffort,
    };
    let mut review = sample_review();
    review.blast_radius = Some(BlastRadius {
        level: BlastRadiusLevel::Large,
        reasons: vec!["sensitive_paths: 1 hit(s)".to_owned()],
    });
    review.effort = Some(ReviewEffort {
        mode: EffortMode::Fast,
        estimated_calls: 1,
        estimated_tokens: 2820,
    });
    review.summary.requirement_coverage = vec![RequirementCoverage {
        criterion: "the widget must frobnicate".to_owned(),
        status: RequirementStatus::Missing,
        evidence: vec!["no frobnicate path".to_owned()],
    }];
    review.cross_repo = Some(CrossRepoReport {
        repos_checked: vec!["sibling/repo".to_owned()],
        conflicts: vec![CrossRepoConflict {
            repo: "sibling/repo".to_owned(),
            symbol: "removed_fn".to_owned(),
            primary_path: "src/lib.rs".to_owned(),
            evidence: "sibling still calls removed_fn".to_owned(),
        }],
        warnings: vec![],
    });
    let f = &mut review.findings[0];
    f.category = FindingCategory::Bug;
    f.source = FindingSource::Lint;
    f.suggestion = Some("let total = computeTotal(items);".to_owned());
    f.fingerprint = Some("abc123abc123".to_owned());

    let md = render_md_with_policy(&review, RenderPolicy::default()).unwrap();
    for needle in [
        "Blast radius",
        "large",
        "sensitive_paths: 1 hit(s)",
        "Effort:",
        "fast",
        "category: bug",
        "source: lint",
        "fingerprint: `abc123abc123`",
        "Suggestion",
        "let total = computeTotal(items);",
        "Requirement coverage",
        "the widget must frobnicate",
        "Cross-repository conflicts",
        "removed_fn",
    ] {
        assert!(md.contains(needle), "md missing {needle}:\n{md}");
    }

    let html = render(&review).unwrap();
    // Template-only literals (headings built by JS) prove the themes render
    // the v4 fields; data values ride in #run-data.
    for needle in [
        "Blast radius",
        "Requirement coverage",
        "Cross-repository conflicts",
        "Suggestion",
        "sensitive_paths: 1 hit(s)",
        "let total = computeTotal(items);",
        "abc123abc123",
        "category: ",
    ] {
        assert!(html.contains(needle), "html missing {needle}");
    }
}

#[test]
fn absent_v4_fields_render_no_empty_sections_in_md() {
    let md = render_md_with_policy(&sample_review(), RenderPolicy::default()).unwrap();
    assert!(!md.contains("Blast radius"), "md:\n{md}");
    assert!(!md.contains("Requirement coverage"), "md:\n{md}");
    assert!(!md.contains("Cross-repository conflicts"), "md:\n{md}");
}
