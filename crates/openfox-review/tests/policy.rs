use std::fs;
use std::path::PathBuf;

use openfox_agent::config_file::IgnoreSection;
use openfox_diff::DiffSnapshot;
use openfox_review::policy::{
    MAX_EXTRA_INSTRUCTIONS_CHARS, MAX_PER_DIRECTORY_CONFIGS, PrMetadata, ReviewPolicy,
    cap_extra_instructions, confidence_to_config_scale, discover_per_directory_configs,
    ignored_review_outcome, resolve_extra_instructions, route_findings, should_ignore_pr,
};
use openfox_review::{OrchestrationInput, ReviewStatus};
use openfox_schema::{DiffSide, Finding, FindingCategory, FindingSource, Severity};

fn finding(id: &str, severity: Severity, confidence: f64) -> Finding {
    Finding {
        id: id.to_owned(),
        severity,
        title: id.to_owned(),
        body: "body".to_owned(),
        file_path: "src/lib.rs".to_owned(),
        start_line: 1,
        end_line: 1,
        side: DiffSide::Right,
        confidence,
        evidence: vec!["evidence".to_owned()],
        category: FindingCategory::Other,
        suggestion: None,
        fingerprint: None,
        source: FindingSource::Llm,
    }
}

#[test]
fn routing_keeps_top_6_by_band_then_confidence() {
    let findings = vec![
        finding("i1", Severity::Info, 0.9),
        finding("w1", Severity::Warning, 0.4),
        finding("c1", Severity::Critical, 0.2),
        finding("w2", Severity::Warning, 0.9),
        finding("c2", Severity::Critical, 0.9),
        finding("i2", Severity::Info, 0.99),
        finding("w3", Severity::Warning, 0.8),
        finding("c3", Severity::Critical, 0.5),
    ];
    let policy = ReviewPolicy {
        min_severity: Severity::Info,
        min_confidence: 0,
        max_findings: 6,
        profile: openfox_agent::config_file::ReviewProfile::Chill,
    };
    let report = route_findings(&findings, &policy);
    let ids: Vec<String> = report.inline.iter().map(|f| f.id.clone()).collect();
    // criticals first by confidence desc, then warnings, then infos
    assert_eq!(ids, vec!["c2", "c3", "c1", "w2", "w3", "w1"]);
    assert_eq!(report.summary_only.len(), 2);
    let sum_ids: Vec<String> = report.summary_only.iter().map(|f| f.id.clone()).collect();
    assert_eq!(sum_ids, vec!["i2", "i1"]);
}

#[test]
fn routing_drops_below_min_severity_and_confidence() {
    let findings = vec![
        finding("info", Severity::Info, 0.9),
        finding("warn", Severity::Warning, 0.3), // below min confidence 5
        finding("crit", Severity::Critical, 0.9),
    ];
    let policy = ReviewPolicy {
        min_severity: Severity::Warning,
        min_confidence: 5,
        max_findings: 6,
        profile: openfox_agent::config_file::ReviewProfile::Chill,
    };
    let report = route_findings(&findings, &policy);
    let ids: Vec<String> = report.inline.iter().map(|f| f.id.clone()).collect();
    assert_eq!(ids, vec!["crit"]);
    assert_eq!(report.dropped.len(), 2);
}

#[test]
fn confidence_normalization_contract() {
    // IR 0.0..=1.0 * 10.0 -> config 0..=10
    assert_eq!(confidence_to_config_scale(0.0), 0);
    assert_eq!(confidence_to_config_scale(0.49), 5);
    assert_eq!(confidence_to_config_scale(0.5), 5);
    assert_eq!(confidence_to_config_scale(1.0), 10);
    assert_eq!(confidence_to_config_scale(0.74), 7);
}

#[test]
fn profile_quiet_maps_low_confidence_warning_to_hidden() {
    let findings = vec![
        finding("wlow", Severity::Warning, 0.6),
        finding("whi", Severity::Warning, 0.9),
        finding("crit", Severity::Critical, 0.2),
    ];
    let policy = ReviewPolicy {
        min_severity: Severity::Warning,
        min_confidence: 0,
        max_findings: 6,
        profile: openfox_agent::config_file::ReviewProfile::Quiet,
    };
    let report = route_findings(&findings, &policy);
    let ids: Vec<String> = report.inline.iter().map(|f| f.id.clone()).collect();
    // quiet hides warning below 8 (0.6*10=6)
    assert_eq!(ids, vec!["crit", "whi"]);
    assert!(report.dropped.iter().any(|f| f.id == "wlow"));
}

#[test]
fn pr_title_ignore_matches_and_reports_rule() {
    let meta = PrMetadata {
        title: "[Auto] bump deps".into(),
        ..Default::default()
    };
    let ignore = IgnoreSection {
        pr_title: vec!["^\\[Auto\\]".into()],
        ..Default::default()
    };
    let m = should_ignore_pr(&meta, &ignore).unwrap().expect("match");
    assert_eq!(m.rule, "pr_title");
    assert!(m.to_string().contains("pr_title"));
}

#[test]
fn include_labels_non_match_is_ignored() {
    let meta = PrMetadata {
        labels: vec!["docs".into()],
        ..Default::default()
    };
    let ignore = IgnoreSection {
        include_labels: vec!["^review$".into()],
        ..Default::default()
    };
    let m = should_ignore_pr(&meta, &ignore).unwrap().expect("match");
    assert_eq!(m.rule, "include_labels");
}

#[test]
fn ignored_pr_produces_empty_review_with_zero_provider_calls() {
    let meta = PrMetadata {
        title: "[Auto] stuff".into(),
        ..Default::default()
    };
    let ignore = IgnoreSection {
        pr_title: vec!["^\\[Auto\\]".into()],
        ..Default::default()
    };
    let matched = should_ignore_pr(&meta, &ignore)
        .unwrap()
        .expect("should match");

    let snapshot = DiffSnapshot {
        base_sha: "b".into(),
        head_sha: "h".into(),
        files: vec![],
    };
    let input = OrchestrationInput {
        repo: PathBuf::from("."),
        base_ref: "main".into(),
        head_ref: "HEAD".into(),
        model_id: "m".into(),
        generated_at: "2026-01-01T00:00:00Z".into(),
        generation: Some(1),
        repository_id: 1,
        repository_owner: "o".into(),
        repository_name: "r".into(),
        pull_request_number: 1,
        pull_request_url: "https://example.invalid/pr/1".into(),
        bounds: openfox_agent::BoundedExecution::new(std::time::Duration::from_secs(1), 1024),
        feedback: None,
        linked_specs: Vec::new(),
        emit_no_spec_gap: false,
        blast_radius: None,
        effort: None,
        effort_requested: openfox_schema::EffortMode::Auto,
        research_preview: false,
        auto_churn_lines: 200,
        sensitive_boost: 1,
        graph_context: None,
    };

    // The ignore check happens before provider call; we never call provider.
    let outcome = ignored_review_outcome(&input, &snapshot, &matched).unwrap();
    assert!(outcome.provider_response.is_none());
    assert!(matches!(outcome.state.status, ReviewStatus::Complete));
    assert_eq!(
        outcome.review.summary.title,
        "Review skipped by ignore rule"
    );
    assert!(
        outcome
            .review
            .summary
            .prologue
            .outcome
            .unwrap()
            .contains("pr_title")
    );
}

#[test]
fn extra_instructions_capped_at_4000() {
    let long = "a".repeat(5000);
    let capped = cap_extra_instructions(&long);
    assert_eq!(capped.chars().count(), MAX_EXTRA_INSTRUCTIONS_CHARS);
    let resolved = resolve_extra_instructions(Some(&long), None).unwrap();
    assert_eq!(resolved.chars().count(), 4000);
}

#[test]
fn per_directory_config_discovery_deepest_wins_and_caps() {
    let tmp = std::env::temp_dir().join(format!("ofx-policy-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(tmp.join("a/b/c/.openfox")).unwrap();
    fs::create_dir_all(tmp.join("a/b/.openfox")).unwrap();
    fs::create_dir_all(tmp.join("a/.openfox")).unwrap();
    for p in [
        "a/b/c/.openfox/config.toml",
        "a/b/.openfox/config.toml",
        "a/.openfox/config.toml",
    ] {
        fs::write(tmp.join(p), "[review]\nverbosity = 1\n").unwrap();
    }
    let changed = vec!["a/b/c/file.rs".to_owned()];
    let found = discover_per_directory_configs(&tmp, &changed);
    assert!(!found.capped);
    assert_eq!(found.paths.len(), 3);
    // deepest first
    assert!(found.paths[0].ends_with("a/b/c/.openfox/config.toml"));
    assert!(found.paths[1].ends_with("a/b/.openfox/config.toml"));
    assert!(found.paths[2].ends_with("a/.openfox/config.toml"));

    // cap at 20
    let tmp2 = std::env::temp_dir().join(format!("ofx-policy-cap-{}", std::process::id()));
    let _ = fs::remove_dir_all(&tmp2);
    let mut changed_many = Vec::new();
    for i in 0..25 {
        let dir = tmp2.join(format!("d{i}/.openfox"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("config.toml"), "[review]\nverbosity = 1\n").unwrap();
        changed_many.push(format!("d{i}/x.rs"));
    }
    let found2 = discover_per_directory_configs(&tmp2, &changed_many);
    assert_eq!(found2.paths.len(), MAX_PER_DIRECTORY_CONFIGS);
    assert!(found2.capped);
    let _ = fs::remove_dir_all(&tmp);
    let _ = fs::remove_dir_all(&tmp2);
}
