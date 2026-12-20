//! Regenerate the committed JSON Schemas and the canonical review fixture.
//!
//! Run from the workspace root:
//!   cargo run -p openfox-schema --example gen_artifacts

use openfox_schema::review::stable_finding_id;
use openfox_schema::{
    Chapter, DiffSide, Feedback, FileEntry, Finding, PullRequest, Repository, Review, Severity,
    Summary,
};
use schemars::schema_for;

const BASE_SHA: &str = "1111111111111111111111111111111111111111";
const HEAD_SHA: &str = "2222222222222222222222222222222222222222";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    std::fs::create_dir_all("schemas")?;
    std::fs::create_dir_all("fixtures/reviews")?;

    write_json("schemas/review-ir.schema.json", &schema_for!(Review))?;
    write_json("schemas/feedback.schema.json", &schema_for!(Feedback))?;

    let review_id =
        openfox_core::ids::stable_id("review", &["example/project", "42", BASE_SHA, HEAD_SHA]);
    let finding_one = stable_finding_id(&review_id, "src/model.rs", 20, 24);
    let finding_two = stable_finding_id(&review_id, "src/main.rs", 5, 5);

    let review = Review {
        schema_version: openfox_schema::SCHEMA_VERSION.to_owned(),
        review_id,
        repository: Repository {
            owner: "example".to_owned(),
            name: "project".to_owned(),
            id: 123,
        },
        pull_request: PullRequest {
            number: 42,
            url: "https://github.com/example/project/pull/42".to_owned(),
        },
        base_sha: BASE_SHA.to_owned(),
        head_sha: HEAD_SHA.to_owned(),
        generated_at: "2026-01-01T00:00:00Z".to_owned(),
        summary: Summary {
            title: "Review summary".to_owned(),
            prologue: "What changed and why".to_owned(),
            risk_context: "Areas requiring attention".to_owned(),
        },
        chapters: vec![Chapter {
            id: "chapter_001".to_owned(),
            title: "Data model changes".to_owned(),
            summary: "Introduces the new model".to_owned(),
            file_paths: vec!["src/model.rs".to_owned(), "src/main.rs".to_owned()],
            risk: "medium".to_owned(),
            finding_ids: vec![finding_one.clone(), finding_two.clone()],
        }],
        files: vec![
            FileEntry {
                path: "src/model.rs".to_owned(),
                status: "modified".to_owned(),
                additions: 12,
                deletions: 4,
            },
            FileEntry {
                path: "src/main.rs".to_owned(),
                status: "modified".to_owned(),
                additions: 3,
                deletions: 1,
            },
        ],
        findings: vec![
            Finding {
                id: finding_one,
                severity: Severity::Warning,
                title: "Potential invalid state".to_owned(),
                body: "Explain the issue and evidence.".to_owned(),
                file_path: "src/model.rs".to_owned(),
                start_line: 20,
                end_line: 24,
                side: DiffSide::Right,
                confidence: 0.84,
                evidence: vec!["Relevant code or diff evidence".to_owned()],
            },
            Finding {
                id: finding_two,
                severity: Severity::Critical,
                title: "Unchecked boundary".to_owned(),
                body: "The new call site skips validation.".to_owned(),
                file_path: "src/main.rs".to_owned(),
                start_line: 5,
                end_line: 5,
                side: DiffSide::Left,
                confidence: 0.95,
                evidence: vec!["Removed guard in the old revision".to_owned()],
            },
        ],
    };

    review.validate()?;
    let text = serde_json::to_string_pretty(&review)?;
    std::fs::write("fixtures/reviews/valid-review.json", text)?;
    Ok(())
}

fn write_json<T: serde::Serialize>(
    path: &str,
    value: &T,
) -> Result<(), Box<dyn std::error::Error>> {
    let text = serde_json::to_string_pretty(value)?;
    std::fs::write(path, text)?;
    Ok(())
}
