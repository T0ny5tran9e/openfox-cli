//! Contract tests for the versioned IRs: schema agreement, round-trip fidelity,
//! and named failure cases (all exit-code-4 class).

use openfox_schema::{
    ComplexityLevel, Feedback, FeedbackKind, FocusAreaSeverity, FocusAreaType, LineRefSide,
    QualityStatus, Review, RiskLevel, SCHEMA_VERSION, SchemaError,
    review::{
        DiffSide, FindingCategory, FindingSource, Severity, finding_fingerprint, stable_finding_id,
    },
};
use schemars::{JsonSchema, schema_for};
use serde_json::Value;

const FIXTURE: &str = include_str!("../../../fixtures/reviews/valid-review.json");
const REVIEW_SCHEMA: &str = include_str!("../../../schemas/review-ir.schema.json");
const FEEDBACK_SCHEMA: &str = include_str!("../../../schemas/feedback.schema.json");

fn assert_schema_agreement<T: JsonSchema>(committed: &str, label: &str) {
    let generated = serde_json::to_value(schema_for!(T)).expect("schema serializes");
    let committed: Value = serde_json::from_str(committed).expect("committed schema is JSON");
    assert_eq!(
        generated, committed,
        "{label} schema drifted from the Rust structs"
    );
}

fn fixture_value() -> Value {
    serde_json::from_str(FIXTURE).expect("fixture is valid JSON")
}

fn parse_review(value: &Value) -> Result<Review, SchemaError> {
    let text = serde_json::to_string(value).expect("value serializes");
    Review::parse(&text)
}

fn valid_feedback_value() -> Value {
    serde_json::json!({
        "schema_version": "2",
        "review_id": "review_2873449c0ed7dde9",
        "repository_id": 123,
        "pull_request_number": 42,
        "head_sha": "2222222222222222222222222222222222222222",
        "feedback": [{
            "id": "feedback_001",
            "kind": "text_annotation",
            "target": {
                "file_path": "src/model.rs",
                "finding_id": "finding_001",
                "start_line": 20,
                "end_line": 24
            },
            "body": "Please explain this edge case.",
            "created_at": "2026-01-01T00:00:00Z"
        }]
    })
}

fn parse_feedback(value: &Value) -> Result<Feedback, SchemaError> {
    let text = serde_json::to_string(value).expect("value serializes");
    Feedback::parse(&text)
}

#[test]
fn schema_agreement_review() {
    assert_schema_agreement::<Review>(REVIEW_SCHEMA, "review-ir");
}

#[test]
fn schema_agreement_feedback() {
    assert_schema_agreement::<Feedback>(FEEDBACK_SCHEMA, "feedback");
}

#[test]
fn fixture_round_trip_is_byte_identical() {
    let review = Review::parse(FIXTURE).expect("valid fixture parses");
    let first = serde_json::to_string_pretty(&review).expect("serializes");
    let reparsed = Review::parse(&first).expect("serialized form parses");
    let second = serde_json::to_string_pretty(&reparsed).expect("serializes");
    assert_eq!(first, second);
    assert_eq!(first, FIXTURE);
}

#[test]
fn fixture_exercises_both_severities_and_sides() {
    let review = Review::parse(FIXTURE).expect("valid fixture parses");
    assert_eq!(review.findings.len(), 2);
    assert_eq!(review.findings[0].severity, Severity::Warning);
    assert_eq!(review.findings[0].side, DiffSide::Right);
    assert_eq!(review.findings[1].severity, Severity::Critical);
    assert_eq!(review.findings[1].side, DiffSide::Left);
    assert_eq!(review.files.len(), 2);
    assert_eq!(review.segments.len(), 1);
}

#[test]
fn fixture_exercises_v2_fields() {
    let review = Review::parse(FIXTURE).expect("valid fixture parses");
    assert_eq!(review.schema_version, "4");
    assert_eq!(
        review.summary.prologue.motivation.as_deref(),
        Some("The model layer could represent invalid states.")
    );
    assert_eq!(
        review.summary.prologue.root_cause.as_deref(),
        Some("Validation was scattered across call sites.")
    );
    assert_eq!(
        review.summary.prologue.outcome.as_deref(),
        Some("What changed and why")
    );
    assert!(review.summary.prologue.diagram.is_some());
    assert!(
        !review
            .summary
            .prologue
            .diagram
            .as_deref()
            .unwrap_or_default()
            .contains("```"),
        "diagram fixture is bare Mermaid source without fences"
    );
    assert_eq!(review.summary.prologue.key_changes.len(), 1);
    assert_eq!(
        review.summary.prologue.key_changes[0].summary,
        "Centralized model validation"
    );
    assert_eq!(review.summary.prologue.focus_areas.len(), 1);
    assert_eq!(
        review.summary.prologue.focus_areas[0].r#type,
        FocusAreaType::Security
    );
    assert_eq!(
        review.summary.prologue.focus_areas[0].severity,
        FocusAreaSeverity::High
    );
    assert_eq!(
        review
            .summary
            .prologue
            .complexity
            .as_ref()
            .expect("fixture carries complexity")
            .level,
        ComplexityLevel::Medium
    );

    let segment = &review.segments[0];
    assert_eq!(segment.hunk_refs.len(), 2);
    assert_eq!(segment.hunk_refs[0].file_path, "src/model.rs");
    assert_eq!(segment.hunk_refs[0].old_start, 18);
    assert_eq!(segment.key_changes.len(), 1);
    assert_eq!(segment.key_changes[0].line_refs.len(), 2);
    assert_eq!(
        segment.key_changes[0].line_refs[0].side,
        LineRefSide::Additions
    );
    assert_eq!(
        segment.key_changes[0].line_refs[1].side,
        LineRefSide::Deletions
    );
    assert_eq!(segment.risk, Some(RiskLevel::Medium));
    assert_eq!(segment.risk_reasons.len(), 1);
    assert!(segment.clearance_note.is_some());

    assert_eq!(review.quality.status, QualityStatus::Full);
    assert!(review.quality.warnings.is_empty());
}

const V1_MINIMAL: &str = r#"{
  "schema_version": "1",
  "review_id": "review_v1",
  "repository": {"owner": "example", "name": "project", "id": 123},
  "pull_request": {"number": 42, "url": "https://github.com/example/project/pull/42"},
  "base_sha": "1111111111111111111111111111111111111111",
  "head_sha": "2222222222222222222222222222222222222222",
  "generated_at": "2026-01-01T00:00:00Z",
  "summary": {
    "title": "Review summary",
    "prologue": "What changed and why",
    "risk_context": "Areas requiring attention"
  },
  "segments": [{
    "id": "segment_001",
    "title": "Data model changes",
    "summary": "Introduces the new model",
    "file_paths": ["src/model.rs"],
    "risk": "medium",
    "finding_ids": []
  }],
  "files": [{"path": "src/model.rs", "status": "modified", "additions": 12, "deletions": 4}],
  "findings": []
}"#;

#[test]
fn v1_migrates_to_v4_preserving_prologue_and_risk() {
    let review = Review::parse(V1_MINIMAL).expect("v1 document migrates");
    assert_eq!(review.schema_version, SCHEMA_VERSION);
    assert_eq!(review.schema_version, "4");
    assert_eq!(
        review.summary.prologue.outcome.as_deref(),
        Some("What changed and why")
    );
    assert_eq!(review.summary.prologue.motivation, None);
    assert_eq!(review.summary.prologue.root_cause, None);
    assert_eq!(review.summary.prologue.diagram, None);
    assert!(review.summary.prologue.key_changes.is_empty());
    assert!(review.summary.prologue.focus_areas.is_empty());
    assert_eq!(review.summary.prologue.complexity, None);
    assert_eq!(review.summary.title, "Review summary");
    assert_eq!(review.summary.risk_context, "Areas requiring attention");

    let segment = &review.segments[0];
    assert_eq!(segment.risk, Some(RiskLevel::Medium));
    assert!(segment.hunk_refs.is_empty());
    assert!(segment.key_changes.is_empty());
    assert!(segment.risk_reasons.is_empty());
    assert_eq!(segment.clearance_note, None);
    assert_eq!(segment.file_paths, vec!["src/model.rs".to_owned()]);

    assert_eq!(review.quality.status, QualityStatus::Degraded);
    assert_eq!(
        review.quality.warnings,
        vec!["migrated from schema v1; quality not assessed".to_owned()]
    );

    let serialized = serde_json::to_string(&review).expect("migrated review serializes");
    let reparsed = Review::parse(&serialized).expect("migrated v4 round-trips");
    assert_eq!(reparsed, review);
    assert!(serialized.contains(r#""schema_version":"4""#));
}

#[test]
fn v1_unknown_risk_fails_closed() {
    let doc = V1_MINIMAL.replace(r#""risk": "medium""#, r#""risk": "extreme""#);
    assert!(matches!(
        Review::parse(&doc),
        Err(SchemaError::MalformedJson(_))
    ));
}

#[test]
fn v1_nested_segments_inside_summary_reports_shape_hint() {
    let mut value: Value = serde_json::from_str(V1_MINIMAL).expect("v1 fixture parses as JSON");
    let segments = value
        .as_object_mut()
        .expect("object")
        .remove("segments")
        .expect("v1 segments present");
    value["summary"]
        .as_object_mut()
        .expect("summary object")
        .insert("segments".to_owned(), segments);
    let doc = value.to_string();
    let err = Review::parse(&doc).expect_err("nested v1 segments rejected");
    assert!(
        err.to_string().contains("nested inside"),
        "hint names the nesting mistake: {err}"
    );
}

#[test]
fn v2_unknown_enum_values_fail_closed() {
    let mut value = fixture_value();
    value["segments"][0]["risk"] = Value::from("extreme");
    assert!(matches!(
        parse_review(&value),
        Err(SchemaError::MalformedJson(_))
    ));

    let mut value = fixture_value();
    value["summary"]["prologue"]["focus_areas"][0]["type"] = Value::from("nonsense");
    assert!(matches!(
        parse_review(&value),
        Err(SchemaError::MalformedJson(_))
    ));

    let mut value = fixture_value();
    value["summary"]["prologue"]["complexity"]["level"] = Value::from("extreme");
    assert!(matches!(
        parse_review(&value),
        Err(SchemaError::MalformedJson(_))
    ));

    let mut value = fixture_value();
    value["segments"][0]["key_changes"][0]["line_refs"][0]["side"] = Value::from("both");
    assert!(matches!(
        parse_review(&value),
        Err(SchemaError::MalformedJson(_))
    ));

    let mut value = fixture_value();
    value["quality"]["status"] = Value::from("partial");
    assert!(matches!(
        parse_review(&value),
        Err(SchemaError::MalformedJson(_))
    ));
}

#[test]
fn v2_new_fields_default_when_absent() {
    let mut value = fixture_value();
    value.as_object_mut().expect("object").remove("quality");
    let segment = value["segments"][0].as_object_mut().expect("object");
    segment.remove("hunk_refs");
    segment.remove("key_changes");
    segment.remove("risk_reasons");
    segment.remove("clearance_note");
    segment.insert("risk".to_owned(), Value::Null);

    let review = parse_review(&value).expect("v2 without new fields parses");
    assert_eq!(review.quality.status, QualityStatus::Full);
    assert!(review.quality.warnings.is_empty());
    let segment = &review.segments[0];
    assert!(segment.hunk_refs.is_empty());
    assert!(segment.key_changes.is_empty());
    assert!(segment.risk_reasons.is_empty());
    assert_eq!(segment.clearance_note, None);
    assert_eq!(segment.risk, None);
}

#[test]
fn unknown_schema_version_fails_closed() {
    let mut value = fixture_value();
    value["schema_version"] = Value::from("99");
    assert_eq!(
        parse_review(&value),
        Err(SchemaError::UnsupportedVersion {
            found: "99".to_owned(),
            expected: "4".to_owned(),
        })
    );
}

#[test]
fn v2_document_migrates_to_v4() {
    fn downgrade(value: &mut Value) {
        match value {
            Value::Object(map) => {
                if let Some(segments) = map.remove("segments") {
                    map.insert("chapters".to_owned(), segments);
                }
                if let Some(note) = map.remove("clearance_note") {
                    map.insert("checked_clear".to_owned(), note);
                }
                for slot in map.values_mut() {
                    downgrade(slot);
                }
            }
            Value::Array(items) => items.iter_mut().for_each(downgrade),
            Value::String(text) => {
                *text = match text.as_str() {
                    "unfamiliar-approach" => "new-pattern".to_owned(),
                    "missing-test-coverage" => "testing-gap".to_owned(),
                    "complexity-risk" => "high-complexity".to_owned(),
                    _ => return,
                };
            }
            _ => {}
        }
    }
    let mut value = fixture_value();
    value["summary"]["prologue"]["focus_areas"][0]["type"] = Value::from("unfamiliar-approach");
    downgrade(&mut value);
    value["schema_version"] = Value::from("2");
    let review = parse_review(&value).expect("v2 document migrates");
    assert_eq!(review.schema_version, "4");
    assert_eq!(
        review.summary.prologue.focus_areas[0].r#type,
        FocusAreaType::UnfamiliarApproach
    );
    assert!(review.segments[0].clearance_note.is_some());
}

#[test]
fn v3_document_migrates_to_v4_with_defaults() {
    // Simulate a genuine pre-v4 document: version "3" with every
    // v4-only field absent (v4 is additive over v3).
    let mut value = fixture_value();
    value["schema_version"] = Value::from("3");
    {
        let root = value.as_object_mut().expect("root object");
        root.remove("blast_radius");
        root.remove("effort");
    }
    value["summary"]
        .as_object_mut()
        .expect("summary object")
        .remove("requirement_coverage");
    for finding in value["findings"].as_array_mut().expect("findings array") {
        let finding = finding.as_object_mut().expect("finding object");
        for key in ["category", "suggestion", "fingerprint", "source"] {
            finding.remove(key);
        }
    }

    let review = parse_review(&value).expect("v3 document migrates to v4");
    assert_eq!(review.schema_version, SCHEMA_VERSION);
    assert_eq!(review.schema_version, "4");
    assert_eq!(review.findings[0].category, FindingCategory::Other);
    assert_eq!(review.findings[1].category, FindingCategory::Other);
    assert_eq!(review.findings[0].source, FindingSource::Llm);
    assert_eq!(review.findings[0].suggestion, None);
    assert_eq!(review.findings[0].fingerprint, None);
    assert_eq!(review.blast_radius, None);
    assert_eq!(review.effort, None);
    assert!(review.summary.requirement_coverage.is_empty());

    let serialized = serde_json::to_string(&review).expect("migrated v4 serializes");
    let reparsed = Review::parse(&serialized).expect("migrated v4 round-trips");
    assert_eq!(reparsed, review);
}

#[test]
fn future_major_v5_fails_closed() {
    let mut value = fixture_value();
    value["schema_version"] = Value::from("5");
    assert_eq!(
        parse_review(&value),
        Err(SchemaError::UnsupportedVersion {
            found: "5".to_owned(),
            expected: "4".to_owned(),
        })
    );
}

#[test]
fn native_v4_unknown_field_inside_finding_fails_closed() {
    let mut value = fixture_value();
    value["findings"][0]["mystery"] = Value::from(true);
    assert_eq!(
        parse_review(&value),
        Err(SchemaError::UnknownField {
            field: "mystery".to_owned()
        })
    );
}

#[test]
fn golden_v4_incompatibility_finding_validates() {
    let mut value = fixture_value();
    value["schema_version"] = Value::from("4");
    value["findings"][0]["category"] = Value::from("incompatibility");
    value["findings"][0]["source"] = Value::from("graph");
    let review = parse_review(&value).expect("v4 incompatibility finding validates");
    assert_eq!(review.schema_version, "4");
    assert_eq!(
        review.findings[0].category,
        FindingCategory::Incompatibility
    );
    assert_eq!(review.findings[0].source, FindingSource::Graph);
    assert!(review.validate().is_ok());

    // Unknown spellings in the closed enums fail closed.
    value["findings"][0]["category"] = Value::from("incompatible");
    assert!(matches!(
        parse_review(&value),
        Err(SchemaError::MalformedJson(_))
    ));
    let mut value = fixture_value();
    value["findings"][0]["source"] = Value::from("model");
    assert!(matches!(
        parse_review(&value),
        Err(SchemaError::MalformedJson(_))
    ));
}

#[test]
fn v4_new_fields_survive_native_round_trip() {
    let review = Review::parse(FIXTURE).expect("v4 fixture parses");
    assert_eq!(review.schema_version, "4");
    assert_eq!(
        review.blast_radius.as_ref().map(|b| b.level),
        Some(openfox_schema::BlastRadiusLevel::Large)
    );
    assert!(
        !review
            .blast_radius
            .as_ref()
            .expect("blast radius")
            .reasons
            .is_empty()
    );
    let effort = review.effort.as_ref().expect("effort");
    assert_eq!(effort.estimated_calls, 2);
    assert_eq!(effort.estimated_tokens, 4096);
    assert_eq!(
        review.summary.requirement_coverage.len(),
        1,
        "fixture exercises requirement_coverage"
    );
    assert_eq!(
        review.summary.requirement_coverage[0].criterion,
        "Invalid states are rejected at construction"
    );
    let finding = &review.findings[1];
    assert_eq!(finding.category, FindingCategory::Security);
    assert_eq!(finding.source, FindingSource::Llm);
    assert_eq!(
        finding.suggestion.as_deref(),
        Some("Validate the input at the boundary before constructing the model.")
    );
    let fingerprint = finding.fingerprint.as_deref().expect("fingerprint");
    assert_eq!(
        fingerprint,
        finding_fingerprint(&finding.file_path, finding.start_line, &finding.body),
        "fixture fingerprint is produced by the canonical recipe"
    );
}

#[test]
fn finding_fingerprint_uses_one_canonical_recipe() {
    // sha256("file|line|normalised_body")[:12]; body whitespace-collapsed,
    // lowercased, truncated to 80 chars (PR-Agent inline_comment_dedup).
    let body = "  Explain   the ISSUE\nand evidence.  ";
    let fingerprint = finding_fingerprint("src/model.rs", 20, body);
    assert_eq!(fingerprint, "a189e2a093be");
    assert_eq!(fingerprint.len(), 12);
    assert!(
        fingerprint
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    );

    // Whitespace and case are normalised away.
    assert_eq!(
        fingerprint,
        finding_fingerprint("src/model.rs", 20, "Explain the issue and evidence.")
    );
    // Every ingredient of the key matters.
    assert_ne!(fingerprint, finding_fingerprint("src/main.rs", 20, body));
    assert_ne!(fingerprint, finding_fingerprint("src/model.rs", 21, body));
    assert_ne!(
        fingerprint,
        finding_fingerprint("src/model.rs", 20, "Explain the issue and evidence")
    );
    // The normalised body is truncated to 80 characters.
    let eighty = "x".repeat(80);
    assert_eq!(
        finding_fingerprint("f.rs", 1, &eighty),
        finding_fingerprint("f.rs", 1, &"x".repeat(200)),
        "bodies sharing the first 80 normalised chars fingerprint alike"
    );
    assert_eq!(
        finding_fingerprint("f.rs", 1, &format!("{eighty}a")),
        finding_fingerprint("f.rs", 1, &format!("{eighty}b")),
        "characters past the 80-char cap never affect the fingerprint"
    );
    assert_ne!(
        finding_fingerprint("f.rs", 1, &format!("{}y", "x".repeat(79))),
        finding_fingerprint("f.rs", 1, &eighty),
        "the 80th character still matters"
    );
}

#[test]
fn nested_segments_inside_summary_reports_shape_hint() {
    let mut value = fixture_value();
    let segments = value
        .as_object_mut()
        .expect("object")
        .remove("segments")
        .expect("fixture segments");
    value["summary"]["segments"] = segments;
    let err = parse_review(&value).expect_err("nested segments must fail");
    assert!(
        err.to_string().contains("nested inside"),
        "error must name the nesting mistake, got: {err}"
    );
    assert_eq!(
        err,
        SchemaError::MalformedJson(
            "segments/files/findings/quality nested inside `summary`; move them to the top level"
                .to_owned()
        )
    );
}

#[test]
fn unknown_field_fails_closed() {
    let mut value = fixture_value();
    value["surprise"] = Value::from(true);
    assert_eq!(
        parse_review(&value),
        Err(SchemaError::UnknownField {
            field: "surprise".to_owned()
        })
    );
}

fn malformed_message(input: &str) -> String {
    match Review::parse(input) {
        Err(SchemaError::MalformedJson(message)) => message,
        Err(other) => panic!("expected MalformedJson, got {other:?}"),
        Ok(_) => panic!("expected MalformedJson, got Ok"),
    }
}

#[test]
fn serde_diag_missing_closing_brace_is_eof_with_position() {
    let message = malformed_message("{\"schema_version\": \"2\"");
    assert!(message.contains("line 1 column"), "message: {message}");
    assert!(message.contains("[eof]"), "message: {message}");
}

#[test]
fn serde_diag_missing_closing_bracket_is_eof_with_position() {
    let message = malformed_message("{\"schema_version\": \"2\", \"segments\": [\"segment-1\"");
    assert!(message.contains("line 1 column"), "message: {message}");
    assert!(message.contains("[eof]"), "message: {message}");
}

#[test]
fn serde_diag_unterminated_string_is_eof_with_position() {
    let message = malformed_message("{\"schema_version\": \"2");
    assert!(message.contains("line 1 column"), "message: {message}");
    assert!(message.contains("[eof]"), "message: {message}");
}

#[test]
fn serde_diag_trailing_characters_is_syntax_with_position() {
    let mut input = FIXTURE.to_owned();
    input.push_str("garbage");
    let message = malformed_message(&input);
    assert!(message.contains("line "), "message: {message}");
    assert!(message.contains("column "), "message: {message}");
    assert!(message.contains("[syntax]"), "message: {message}");
}

#[test]
fn serde_diag_control_character_is_syntax_with_position() {
    let message = malformed_message("{\"schema_version\": \"2\u{1}\"}");
    assert!(message.contains("line 1 column"), "message: {message}");
    assert!(message.contains("[syntax]"), "message: {message}");
}

#[test]
fn bad_line_range_fails_closed() {
    let mut value = fixture_value();
    value["findings"][0]["end_line"] = Value::from(19);
    assert_eq!(
        parse_review(&value),
        Err(SchemaError::InvalidLineRange {
            path: "src/model.rs".to_owned(),
            start: 20,
            end: 19,
        })
    );
}

#[test]
fn non_normalized_path_fails_closed() {
    let mut value = fixture_value();
    value["files"][0]["path"] = Value::from("../secret.rs");
    assert!(matches!(
        parse_review(&value),
        Err(SchemaError::InvalidPath { .. })
    ));
}

#[test]
fn non_normalized_interior_segments_fail_closed() {
    for bad in ["src/./model.rs", "src//model.rs", "src/model.rs/"] {
        let mut value = fixture_value();
        value["findings"][0]["file_path"] = Value::from(bad);
        assert!(
            matches!(parse_review(&value), Err(SchemaError::InvalidPath { .. })),
            "path {bad:?} must fail closed"
        );
    }
}

#[test]
fn finding_unknown_file_fails_closed() {
    let mut value = fixture_value();
    value["findings"][0]["file_path"] = Value::from("src/ghost.rs");
    assert_eq!(
        parse_review(&value),
        Err(SchemaError::UnknownFile {
            id: value["findings"][0]["id"].as_str().unwrap().to_owned(),
            path: "src/ghost.rs".to_owned(),
        })
    );
}

#[test]
fn feedback_round_trip_and_validation() {
    let value = valid_feedback_value();
    let feedback = parse_feedback(&value).expect("valid feedback parses");
    let first = serde_json::to_string_pretty(&feedback).expect("serializes");
    let reparsed = Feedback::parse(&first).expect("serialized form parses");
    assert_eq!(feedback, reparsed);

    let mut bad = value.clone();
    bad["schema_version"] = Value::from("99");
    assert!(matches!(
        parse_feedback(&bad),
        Err(SchemaError::UnsupportedVersion { .. })
    ));

    let mut bad = value.clone();
    bad["feedback"][0]["target"]["file_path"] = Value::from("/etc/passwd");
    assert!(matches!(
        parse_feedback(&bad),
        Err(SchemaError::InvalidPath { .. })
    ));

    let mut bad = value;
    bad["feedback"][0]["kind"] = Value::from("unknown_kind");
    assert!(matches!(
        parse_feedback(&bad),
        Err(SchemaError::MalformedJson(_))
    ));
}

#[test]
fn feedback_v1_migrates_to_v2_preserving_entries() {
    let mut value = valid_feedback_value();
    value["schema_version"] = Value::from("1");
    let feedback = parse_feedback(&value).expect("v1 document migrates");
    assert_eq!(feedback.schema_version, "2");
    assert_eq!(feedback.base_sha, None);
    assert_eq!(feedback.review_id, "review_2873449c0ed7dde9");
    assert_eq!(feedback.repository_id, 123);
    assert_eq!(feedback.pull_request_number, 42);
    assert_eq!(
        feedback.head_sha,
        "2222222222222222222222222222222222222222"
    );
    assert_eq!(feedback.feedback.len(), 1);
    let entry = &feedback.feedback[0];
    assert_eq!(entry.id, "feedback_001");
    assert_eq!(entry.kind, FeedbackKind::TextAnnotation);
    assert_eq!(entry.target.file_path, "src/model.rs");
    assert_eq!(entry.target.finding_id.as_deref(), Some("finding_001"));
    assert_eq!(entry.target.side, Some(DiffSide::Right));
    assert_eq!(entry.target.start_line, 20);
    assert_eq!(entry.target.end_line, 24);
    assert_eq!(entry.body, "Please explain this edge case.");
    assert_eq!(entry.created_at, "2026-01-01T00:00:00Z");
    assert_eq!(entry.selected_text, None);
    assert_eq!(entry.anchor_path, None);
    assert_eq!(entry.element_selector, None);

    let serialized = serde_json::to_string(&feedback).expect("migrated feedback serializes");
    assert!(serialized.contains(r#""schema_version":"2""#));
    assert!(
        !serialized.contains("base_sha"),
        "absent base_sha stays absent"
    );
    assert!(
        serialized.contains(r#""side":"RIGHT""#),
        "migrated v1 entries stamp side RIGHT explicitly: {serialized}"
    );
    let reparsed = Feedback::parse(&serialized).expect("migrated v2 round-trips");
    assert_eq!(reparsed, feedback);
}

#[test]
fn feedback_v2_round_trip_preserves_new_fields_and_line_comment() {
    let value = serde_json::json!({
        "schema_version": "2",
        "review_id": "review_2873449c0ed7dde9",
        "repository_id": 123,
        "pull_request_number": 42,
        "base_sha": "1111111111111111111111111111111111111111",
        "head_sha": "2222222222222222222222222222222222222222",
        "feedback": [{
            "id": "feedback_002",
            "kind": "line_comment",
            "target": {
                "file_path": "src/model.rs",
                "finding_id": null,
                "side": "LEFT",
                "start_line": 18,
                "end_line": 18
            },
            "body": "This guard used to live here.",
            "created_at": "2026-01-01T00:00:00Z",
            "selected_text": "raw construction",
            "anchor_path": "src/model.rs",
            "element_selector": "section.segment > article.finding"
        }]
    });
    let feedback = parse_feedback(&value).expect("v2 document parses");
    assert_eq!(
        feedback.base_sha.as_deref(),
        Some("1111111111111111111111111111111111111111")
    );
    let entry = &feedback.feedback[0];
    assert_eq!(entry.kind, FeedbackKind::LineComment);
    assert_eq!(entry.target.side, Some(DiffSide::Left));
    assert_eq!(entry.selected_text.as_deref(), Some("raw construction"));
    assert_eq!(entry.anchor_path.as_deref(), Some("src/model.rs"));
    assert_eq!(
        entry.element_selector.as_deref(),
        Some("section.segment > article.finding")
    );

    let first = serde_json::to_string_pretty(&feedback).expect("serializes");
    let reparsed = Feedback::parse(&first).expect("serialized form parses");
    assert_eq!(feedback, reparsed);
    assert!(first.contains(r#""kind": "line_comment""#));
}

#[test]
fn feedback_unknown_version_99_fails_closed() {
    let mut value = valid_feedback_value();
    value["schema_version"] = Value::from("99");
    assert_eq!(
        parse_feedback(&value),
        Err(SchemaError::UnsupportedVersion {
            found: "99".to_owned(),
            expected: "2".to_owned(),
        })
    );
}

#[test]
fn feedback_duplicate_entry_ids_rejected() {
    let mut value = valid_feedback_value();
    let duplicate = value["feedback"][0].clone();
    value["feedback"]
        .as_array_mut()
        .expect("feedback array")
        .push(duplicate);
    assert_eq!(
        parse_feedback(&value),
        Err(SchemaError::DuplicateId {
            id: "feedback_001".to_owned(),
        })
    );
}

#[test]
fn feedback_v2_rejects_empty_optional_fields() {
    let cases: Vec<(Value, &'static str)> = {
        let mut base_sha = valid_feedback_value();
        base_sha["base_sha"] = Value::from("");
        let mut selected_text = valid_feedback_value();
        selected_text["feedback"][0]["selected_text"] = Value::from("");
        let mut anchor_path = valid_feedback_value();
        anchor_path["feedback"][0]["anchor_path"] = Value::from("");
        let mut element_selector = valid_feedback_value();
        element_selector["feedback"][0]["element_selector"] = Value::from("");
        vec![
            (base_sha, "base_sha"),
            (selected_text, "feedback.selected_text"),
            (anchor_path, "feedback.anchor_path"),
            (element_selector, "feedback.element_selector"),
        ]
    };
    for (value, field) in cases {
        assert_eq!(
            parse_feedback(&value),
            Err(SchemaError::EmptyField { field }),
            "empty {field} must fail closed"
        );
    }
}

#[test]
fn stable_finding_id_is_deterministic() {
    let a = stable_finding_id("review_abc", "src/model.rs", 20, 24);
    let b = stable_finding_id("review_abc", "src/model.rs", 20, 24);
    assert_eq!(a, b);
    assert_ne!(a, stable_finding_id("review_abc", "src/model.rs", 21, 24));
}
