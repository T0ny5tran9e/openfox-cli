//! Contract tests for the versioned IRs: schema agreement, round-trip fidelity,
//! and named failure cases (all exit-code-4 class).

use openfox_schema::{
    Feedback, Review, SchemaError,
    review::{DiffSide, Severity, stable_finding_id},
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
        "schema_version": "1",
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
    assert_eq!(review.chapters.len(), 1);
}

#[test]
fn unknown_schema_version_fails_closed() {
    let mut value = fixture_value();
    value["schema_version"] = Value::from("2");
    assert_eq!(
        parse_review(&value),
        Err(SchemaError::UnsupportedVersion {
            found: "2".to_owned(),
            expected: "1".to_owned(),
        })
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
fn stable_finding_id_is_deterministic() {
    let a = stable_finding_id("review_abc", "src/model.rs", 20, 24);
    let b = stable_finding_id("review_abc", "src/model.rs", 20, 24);
    assert_eq!(a, b);
    assert_ne!(a, stable_finding_id("review_abc", "src/model.rs", 21, 24));
}
