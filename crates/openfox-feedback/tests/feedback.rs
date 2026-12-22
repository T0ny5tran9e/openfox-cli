// SIZE_OK — shared §18.5 entry builders + named QA-failure cases in one suite.
//! Spec section 18.5 feedback tests: fixture = one finding, one file.
//! The §8.3 example target (src/model.rs, lines 20-24) is the finding target.

use openfox_feedback::{
    DiffSide, ExpectedGeneration, FeedbackEntry, FeedbackError, FeedbackKind, LedgerBinding,
    SubmissionLedger, SubmissionRecord, SubmissionStatus, Target, entry_fingerprint,
    export_feedback, marker_for, reimport, reimport_with_state, validate_feedback,
};
use openfox_schema::{Feedback, Review, SchemaError};

const FILE: &str = "src/model.rs";
const OTHER_FILE: &str = "src/main.rs";
const FINDING: &str = "finding_001";
const CREATED: &str = "2026-01-01T00:00:00Z";

fn expected() -> ExpectedGeneration {
    ExpectedGeneration {
        review_id: "review_2873449c0ed7dde9".to_owned(),
        head_sha: "2222222222222222222222222222222222222222".to_owned(),
        repository_id: 123,
        pull_request_number: 42,
    }
}

fn entry(
    id: &str,
    kind: FeedbackKind,
    file_path: &str,
    finding_id: Option<&str>,
    start_line: u64,
    end_line: u64,
    body: &str,
) -> FeedbackEntry {
    FeedbackEntry {
        id: id.to_owned(),
        kind,
        target: Target {
            file_path: file_path.to_owned(),
            finding_id: finding_id.map(str::to_owned),
            side: None,
            start_line,
            end_line,
        },
        body: body.to_owned(),
        created_at: CREATED.to_owned(),
        selected_text: None,
        anchor_path: None,
        element_selector: None,
    }
}

/// §18.5 happy path: export -> validate -> re-import round-trip across all
/// six closed kinds, grouped by file (groups sorted, entries in order).
#[test]
fn qa_happy_section_18_5_round_trip() {
    let entries = vec![
        entry(
            "fb_general",
            FeedbackKind::GeneralComment,
            FILE,
            None,
            1,
            1,
            "Overall this looks sound.",
        ),
        entry(
            "fb_finding",
            FeedbackKind::FindingComment,
            FILE,
            Some(FINDING),
            20,
            24,
            "Please explain this edge case.",
        ),
        entry(
            "fb_text",
            FeedbackKind::TextAnnotation,
            FILE,
            Some(FINDING),
            20,
            24,
            "What does this guard?",
        ),
        entry(
            "fb_element",
            FeedbackKind::ElementAnnotation,
            FILE,
            None,
            1,
            1,
            "Selector: section.segment > article.finding",
        ),
        entry(
            "fb_clarify",
            FeedbackKind::RequestClarification,
            FILE,
            Some(FINDING),
            20,
            24,
            "Is this reachable on the LEFT side?",
        ),
        entry(
            "fb_dismiss",
            FeedbackKind::DismissFinding,
            FILES_OTHER,
            Some(FINDING),
            5,
            5,
            "False positive: guarded above.",
        ),
    ];

    let exported = export_feedback(entries, &expected()).expect("export validates");
    assert_eq!(exported.schema_version, "2");
    assert_eq!(exported.base_sha, None);
    assert_eq!(exported.review_id, expected().review_id);
    assert_eq!(exported.head_sha, expected().head_sha);
    assert_eq!(exported.repository_id, 123);
    assert_eq!(exported.pull_request_number, 42);

    let json = serde_json::to_string(&exported).expect("serialize");
    let reparsed = Feedback::parse(&json).expect("schema-valid JSON");
    assert_eq!(reparsed, exported);
    validate_feedback(&reparsed, &expected()).expect("current generation");

    let imported = reimport(&json, &expected()).expect("re-import");
    assert_eq!(imported.len(), 6);
    assert_eq!(imported.groups.len(), 2);
    // Groups sorted by file path: src/main.rs before src/model.rs.
    assert_eq!(imported.groups[0].file_path, FILES_OTHER);
    assert_eq!(imported.groups[1].file_path, FILE);

    let model_entries: Vec<_> = imported.entries().collect();
    assert!(model_entries.iter().all(|e| e.submitted));
    assert_eq!(model_entries[0].id, "fb_dismiss");
    assert_eq!(model_entries[0].kind, FeedbackKind::DismissFinding);
    assert_eq!(model_entries[0].target.finding_id.as_deref(), Some(FINDING));
    let model_group: Vec<_> = imported.groups[1].entries.iter().collect();
    let kinds: Vec<FeedbackKind> = model_group.iter().map(|e| e.kind).collect();
    assert_eq!(
        kinds,
        vec![
            FeedbackKind::GeneralComment,
            FeedbackKind::FindingComment,
            FeedbackKind::TextAnnotation,
            FeedbackKind::ElementAnnotation,
            FeedbackKind::RequestClarification,
        ]
    );
    assert_eq!(model_group[1].target.start_line, 20);
    assert_eq!(model_group[1].target.end_line, 24);
    assert_eq!(model_group[1].body, "Please explain this edge case.");
    assert_eq!(model_group[1].created_at, CREATED);
}

const FILES_OTHER: &str = OTHER_FILE;

/// QA failure: tampered head_sha is stale (exit-8 class), via both the
/// typed validator and the re-import path.
#[test]
fn qa_failure_tampered_head_sha_is_stale() {
    let mut parsed = export_feedback(
        vec![entry(
            "fb1",
            FeedbackKind::FindingComment,
            FILE,
            Some(FINDING),
            20,
            24,
            "note",
        )],
        &expected(),
    )
    .expect("export");
    parsed.head_sha = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned();

    let err = validate_feedback(&parsed, &expected()).expect_err("stale head_sha");
    assert!(matches!(
        err,
        FeedbackError::StaleFeedback {
            field: "head_sha",
            ..
        }
    ));
    assert_eq!(err.exit_code(), 8);

    let json = serde_json::to_string(&parsed).expect("serialize");
    let err = reimport(&json, &expected()).expect_err("stale head_sha on reimport");
    assert!(matches!(err, FeedbackError::StaleFeedback { .. }));
    assert_eq!(err.exit_code(), 8);
}

/// QA failure: stale review_id is stale (exit-8 class).
#[test]
fn qa_failure_stale_review_id_is_stale() {
    let mut parsed = export_feedback(
        vec![entry(
            "fb1",
            FeedbackKind::GeneralComment,
            FILE,
            None,
            1,
            1,
            "note",
        )],
        &expected(),
    )
    .expect("export");
    parsed.review_id = "review_old".to_owned();

    let err = validate_feedback(&parsed, &expected()).expect_err("stale review_id");
    assert!(matches!(
        err,
        FeedbackError::StaleFeedback {
            field: "review_id",
            ..
        }
    ));
    assert_eq!(err.exit_code(), 8);
}

/// QA failure: unknown kind in raw JSON is rejected at parse (exit-4 class).
#[test]
fn qa_failure_unknown_kind_rejected() {
    let json = format!(
        r#"{{"schema_version":"2","review_id":"{}","repository_id":123,"pull_request_number":42,"head_sha":"{}","feedback":[{{"id":"fb1","kind":"bogus_kind","target":{{"file_path":"{}","finding_id":null,"start_line":1,"end_line":1}},"body":"x","created_at":"{}"}}]}}"#,
        expected().review_id,
        expected().head_sha,
        FILE,
        CREATED
    );
    let err = reimport(&json, &expected()).expect_err("unknown kind rejected");
    assert!(matches!(
        err,
        FeedbackError::Schema(SchemaError::MalformedJson(_))
    ));
    assert_eq!(err.exit_code(), 4);
}

/// QA failure: invalid paths and impossible line ranges rejected (exit-4).
#[test]
fn qa_failure_invalid_path_and_line_range_rejected() {
    let err = export_feedback(
        vec![entry(
            "fb1",
            FeedbackKind::GeneralComment,
            "/etc/passwd",
            None,
            1,
            1,
            "note",
        )],
        &expected(),
    )
    .expect_err("absolute path rejected");
    assert!(matches!(
        err,
        FeedbackError::Schema(SchemaError::InvalidPath { .. })
    ));
    assert_eq!(err.exit_code(), 4);

    let err = export_feedback(
        vec![entry(
            "fb1",
            FeedbackKind::GeneralComment,
            "../escape.rs",
            None,
            1,
            1,
            "note",
        )],
        &expected(),
    )
    .expect_err("traversal path rejected");
    assert!(matches!(
        err,
        FeedbackError::Schema(SchemaError::InvalidPath { .. })
    ));

    let err = export_feedback(
        vec![entry(
            "fb1",
            FeedbackKind::TextAnnotation,
            FILE,
            None,
            0,
            0,
            "note",
        )],
        &expected(),
    )
    .expect_err("zero line range rejected");
    assert!(matches!(
        err,
        FeedbackError::Schema(SchemaError::InvalidLineRange { .. })
    ));
}

/// HTML-bearing bodies survive the model verbatim (escaping is render-time),
/// and the browser capture asset never builds HTML strings from user input.
#[test]
fn html_body_preserved_verbatim_and_js_uses_textcontent_only() {
    let payload = "<script>alert('xss')</script><b>bold</b>";
    let exported = export_feedback(
        vec![entry(
            "fb1",
            FeedbackKind::GeneralComment,
            FILE,
            None,
            1,
            1,
            payload,
        )],
        &expected(),
    )
    .expect("export");
    let json = serde_json::to_string(&exported).expect("serialize");
    let imported = reimport(&json, &expected()).expect("re-import");
    assert_eq!(imported.entries().next().expect("one entry").body, payload);

    // Brittle-but-documented guard: the capture asset must render user text
    // via textContent only. The forbidden substrings must never appear in
    // the file (including its comments).
    let js = include_str!("../../openfox-render/assets/feedback.js");
    assert!(
        !js.contains("innerHTML"),
        "feedback.js must not use innerHTML"
    );
    assert!(!js.contains("eval("), "feedback.js must not use eval");
    assert!(
        js.contains("textContent"),
        "feedback.js renders via textContent"
    );
    assert!(
        js.contains("addEventListener"),
        "feedback.js uses addEventListener"
    );
}

/// Re-import must not mutate source Review/Feedback values (spec §11.3).
#[test]
fn reimport_does_not_mutate_source_review_or_feedback() {
    let review_json = include_str!("../../../fixtures/reviews/valid-review.json");
    let review = Review::parse(review_json).expect("fixture review parses");
    let review_before = review.clone();

    let expected_from_review = ExpectedGeneration {
        review_id: review.review_id.clone(),
        head_sha: review.head_sha.clone(),
        repository_id: review.repository.id,
        pull_request_number: review.pull_request.number,
    };
    let feedback = export_feedback(
        vec![entry(
            "fb1",
            FeedbackKind::FindingComment,
            FILE,
            Some(FINDING),
            20,
            24,
            "note",
        )],
        &expected_from_review,
    )
    .expect("export");
    let feedback_before = feedback.clone();

    let json = serde_json::to_string(&feedback).expect("serialize");
    let _imported = reimport(&json, &expected_from_review).expect("re-import");

    assert_eq!(review, review_before);
    assert_eq!(feedback, feedback_before);
}

/// Draft semantics: stored JSON re-imports submitted; caller-marked drafts
/// stay explicitly unsubmitted in the display model.
#[test]
fn unsubmitted_state_is_explicit_in_display_model() {
    let exported = export_feedback(
        vec![entry(
            "fb1",
            FeedbackKind::GeneralComment,
            FILE,
            None,
            1,
            1,
            "draft note",
        )],
        &expected(),
    )
    .expect("export");
    let json = serde_json::to_string(&exported).expect("serialize");

    let submitted = reimport(&json, &expected()).expect("submitted re-import");
    assert!(submitted.entries().all(|e| e.submitted));

    let drafts = reimport_with_state(&json, &expected(), false).expect("draft re-import");
    assert!(!drafts.is_empty());
    assert!(drafts.entries().all(|e| !e.submitted));
}

fn ledger_path(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!(
        "openfox-feedback-ledger-{name}-{}.json",
        std::process::id()
    ))
}

fn record(
    id: &str,
    status: SubmissionStatus,
    github_id: Option<u64>,
    html_url: Option<&str>,
    error: Option<&str>,
    updated_at: &str,
) -> SubmissionRecord {
    SubmissionRecord {
        id: id.to_owned(),
        status,
        github_id,
        html_url: html_url.map(str::to_owned),
        error: error.map(str::to_owned),
        updated_at: updated_at.to_owned(),
        repository_id: None,
        pull_request_number: None,
        head_sha: None,
        fingerprint: None,
    }
}

#[test]
fn ledger_round_trip_preserves_records() {
    let path = ledger_path("round-trip");
    let _ = std::fs::remove_file(&path);
    let mut ledger = SubmissionLedger::default();
    let mut bound = record(
        "fb1",
        SubmissionStatus::Submitted,
        Some(987),
        Some("https://github.com/o/r/pull/42#issuecomment-987"),
        None,
        "2026-01-01T00:00:00Z",
    );
    bound.repository_id = Some(123);
    bound.pull_request_number = Some(42);
    bound.head_sha = Some("2222222222222222222222222222222222222222".to_owned());
    bound.fingerprint = Some("v1:0123456789abcdef".to_owned());
    ledger.entries.insert("fb1".to_owned(), bound);
    ledger.entries.insert(
        "fb2".to_owned(),
        record(
            "fb2",
            SubmissionStatus::Failed,
            None,
            None,
            Some("422 validation failed"),
            "2026-01-01T00:01:00Z",
        ),
    );
    ledger.entries.insert(
        "fb3".to_owned(),
        record(
            "fb3",
            SubmissionStatus::Uncertain,
            None,
            None,
            Some("response lost"),
            "2026-01-01T00:02:00Z",
        ),
    );

    ledger.save(&path).expect("ledger saves");
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    assert!(
        !std::path::Path::new(&tmp).exists(),
        "no .tmp sibling remains after a successful save"
    );
    let loaded = SubmissionLedger::load(&path).expect("ledger loads");
    assert_eq!(loaded, ledger);
    assert_eq!(loaded.entries["fb1"].github_id, Some(987));
    assert_eq!(loaded.entries["fb1"].repository_id, Some(123));
    assert_eq!(loaded.entries["fb1"].pull_request_number, Some(42));
    assert_eq!(
        loaded.entries["fb1"].head_sha.as_deref(),
        Some("2222222222222222222222222222222222222222")
    );
    assert_eq!(
        loaded.entries["fb1"].fingerprint.as_deref(),
        Some("v1:0123456789abcdef")
    );
    assert_eq!(loaded.entries["fb2"].repository_id, None);
    assert_eq!(loaded.entries["fb2"].pull_request_number, None);
    assert_eq!(loaded.entries["fb2"].head_sha, None);
    assert_eq!(loaded.entries["fb2"].fingerprint, None);
    assert_eq!(loaded.entries["fb2"].status, SubmissionStatus::Failed);
    std::fs::remove_file(&path).expect("cleanup");
}

#[test]
fn ledger_missing_file_loads_empty() {
    let path = ledger_path("missing");
    let _ = std::fs::remove_file(&path);
    let loaded = SubmissionLedger::load(&path).expect("missing file loads empty");
    assert_eq!(loaded, SubmissionLedger::default());
    assert!(loaded.entries.is_empty());
}

#[test]
fn marker_format_is_stable() {
    assert_eq!(marker_for("fb1"), "<!-- openfox-feedback:fb1 -->");
    assert_eq!(
        marker_for("9b1deb4d-3b7d-4bad-9bdd-2b0d7b3dcb6d"),
        "<!-- openfox-feedback:9b1deb4d-3b7d-4bad-9bdd-2b0d7b3dcb6d -->"
    );
}

#[test]
fn entry_fingerprint_stable_for_equal_entries_and_changes_with_body() {
    let a = entry(
        "fb1",
        FeedbackKind::FindingComment,
        FILE,
        Some(FINDING),
        20,
        24,
        "Please explain this edge case.",
    );
    let b = entry(
        "fb1",
        FeedbackKind::FindingComment,
        FILE,
        Some(FINDING),
        20,
        24,
        "Please explain this edge case.",
    );
    assert_eq!(a, b);
    let fingerprint = entry_fingerprint(&a);
    assert_eq!(fingerprint.len(), 19);
    let hex = fingerprint
        .strip_prefix("v1:")
        .expect("fingerprint carries the v1: prefix");
    assert_eq!(hex.len(), 16);
    assert!(
        hex.chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
        "fingerprint is v1: plus 16 lowercase hex chars: {fingerprint}"
    );
    assert_eq!(entry_fingerprint(&b), fingerprint);

    let changed_body = entry(
        "fb1",
        FeedbackKind::FindingComment,
        FILE,
        Some(FINDING),
        20,
        24,
        "Please explain this other edge case.",
    );
    assert_ne!(entry_fingerprint(&changed_body), fingerprint);
}

fn golden_entry() -> FeedbackEntry {
    FeedbackEntry {
        id: "fb_golden".to_owned(),
        kind: FeedbackKind::LineComment,
        target: Target {
            file_path: "src/model.rs".to_owned(),
            finding_id: Some("finding_001".to_owned()),
            side: Some(DiffSide::Right),
            start_line: 20,
            end_line: 24,
        },
        body: "Golden body".to_owned(),
        created_at: "2026-01-01T00:00:00Z".to_owned(),
        selected_text: Some("selected".to_owned()),
        anchor_path: Some("src/anchor.rs".to_owned()),
        element_selector: Some("#selector".to_owned()),
    }
}

#[test]
fn entry_fingerprint_golden_vector_v1() {
    assert_eq!(entry_fingerprint(&golden_entry()), "v1:13dc0340aa057439");
}

#[test]
fn entry_fingerprint_equal_for_shuffled_json_keys() {
    let expected_entry = golden_entry();
    let mut target = serde_json::Map::new();
    target.insert("end_line".to_owned(), serde_json::json!(24));
    target.insert("start_line".to_owned(), serde_json::json!(20));
    target.insert("side".to_owned(), serde_json::json!("RIGHT"));
    target.insert("finding_id".to_owned(), serde_json::json!("finding_001"));
    target.insert("file_path".to_owned(), serde_json::json!("src/model.rs"));

    let mut entry_value = serde_json::Map::new();
    entry_value.insert(
        "element_selector".to_owned(),
        serde_json::json!("#selector"),
    );
    entry_value.insert("anchor_path".to_owned(), serde_json::json!("src/anchor.rs"));
    entry_value.insert("selected_text".to_owned(), serde_json::json!("selected"));
    entry_value.insert(
        "created_at".to_owned(),
        serde_json::json!("2026-01-01T00:00:00Z"),
    );
    entry_value.insert("body".to_owned(), serde_json::json!("Golden body"));
    entry_value.insert("target".to_owned(), serde_json::Value::Object(target));
    entry_value.insert("kind".to_owned(), serde_json::json!("line_comment"));
    entry_value.insert("id".to_owned(), serde_json::json!("fb_golden"));

    let parsed: FeedbackEntry = serde_json::from_value(serde_json::Value::Object(entry_value))
        .expect("reversed-key entry parses");
    assert_eq!(parsed, expected_entry);
    assert_eq!(
        entry_fingerprint(&parsed),
        entry_fingerprint(&expected_entry)
    );
}

fn test_binding() -> LedgerBinding {
    LedgerBinding {
        repository_id: 123,
        pull_request_number: 42,
        head_sha: "2222222222222222222222222222222222222222".to_owned(),
    }
}

#[test]
fn binding_and_fingerprint_match_legacy_none_and_reject_mismatch() {
    let legacy = record(
        "fb_legacy",
        SubmissionStatus::Submitted,
        Some(1),
        None,
        None,
        "2026-01-01T00:00:00Z",
    );
    assert!(legacy.binding_matches(&test_binding()));
    assert!(legacy.fingerprint_matches("v1:0123456789abcdef"));

    // A stored fingerprint without the v1: prefix is legacy-format and
    // matches any incoming fingerprint, like None.
    let mut legacy_format = record(
        "fb_legacy_format",
        SubmissionStatus::Submitted,
        Some(3),
        None,
        None,
        "2026-01-01T00:00:00Z",
    );
    legacy_format.fingerprint = Some("0123456789abcdef".to_owned());
    assert!(legacy_format.fingerprint_matches("v1:fedcba9876543210"));
    assert!(legacy_format.fingerprint_matches("v1:0123456789abcdef"));

    let mut bound = record(
        "fb_bound",
        SubmissionStatus::Submitted,
        Some(2),
        None,
        None,
        "2026-01-01T00:00:00Z",
    );
    bound.repository_id = Some(123);
    bound.pull_request_number = Some(42);
    bound.head_sha = Some("2222222222222222222222222222222222222222".to_owned());
    bound.fingerprint = Some("v1:0123456789abcdef".to_owned());
    assert!(bound.binding_matches(&test_binding()));
    assert!(bound.fingerprint_matches("v1:0123456789abcdef"));
    assert!(!bound.fingerprint_matches("v1:fedcba9876543210"));

    assert!(!bound.binding_matches(&LedgerBinding {
        repository_id: 999,
        ..test_binding()
    }));
    assert!(!bound.binding_matches(&LedgerBinding {
        pull_request_number: 7,
        ..test_binding()
    }));
    assert!(!bound.binding_matches(&LedgerBinding {
        head_sha: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
        ..test_binding()
    }));
}

#[test]
fn ledger_load_missing_binding_fields_is_legacy_none() {
    let path = ledger_path("missing-binding-fields");
    let _ = std::fs::remove_file(&path);
    let json = r#"{"entries":{"fb1":{"id":"fb1","status":"submitted","github_id":987,"html_url":null,"error":null,"updated_at":"2026-01-01T00:00:00Z"}}}"#;
    std::fs::write(&path, json).expect("legacy ledger writes");
    let loaded = SubmissionLedger::load(&path).expect("legacy ledger loads");
    let record = &loaded.entries["fb1"];
    assert_eq!(record.repository_id, None);
    assert_eq!(record.pull_request_number, None);
    assert_eq!(record.head_sha, None);
    assert_eq!(record.fingerprint, None);
    assert!(record.binding_matches(&test_binding()));
    assert!(record.fingerprint_matches("v1:0123456789abcdef"));
    std::fs::remove_file(&path).expect("cleanup");
}
