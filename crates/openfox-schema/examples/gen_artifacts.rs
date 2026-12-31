//! Regenerate the committed JSON Schemas and the canonical review fixture.
//!
//! Run from the workspace root:
//!   cargo run -p openfox-schema --example gen_artifacts

use openfox_schema::review::{finding_fingerprint, stable_finding_id};
use openfox_schema::{
    BlastRadius, BlastRadiusLevel, Complexity, ComplexityLevel, DiffSide, EffortMode, Feedback,
    FileEntry, Finding, FindingCategory, FindingSource, FocusArea, FocusAreaSeverity,
    FocusAreaType, HunkRef, KeyChange, LineRef, LineRefSide, Prologue, PrologueKeyChange,
    PullRequest, QualityReport, QualityStatus, Repository, RequirementCoverage, RequirementStatus,
    Review, ReviewEffort, RiskLevel, Segment, Severity, Summary,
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
            prologue: Prologue {
                motivation: Some("The model layer could represent invalid states.".to_owned()),
                root_cause: Some("Validation was scattered across call sites.".to_owned()),
                outcome: Some("What changed and why".to_owned()),
                diagram: Some("flowchart LR\n    main --> model".to_owned()),
                key_changes: vec![PrologueKeyChange {
                    summary: "Centralized model validation".to_owned(),
                    description: "The new model type rejects invalid states at construction."
                        .to_owned(),
                }],
                focus_areas: vec![FocusArea {
                    r#type: FocusAreaType::Security,
                    severity: FocusAreaSeverity::High,
                    title: "Unchecked raw construction".to_owned(),
                    description: "Call sites that bypass the validating constructor.".to_owned(),
                    locations: vec!["src/model.rs".to_owned()],
                }],
                complexity: Some(Complexity {
                    level: ComplexityLevel::Medium,
                    reasoning: "Two files changed with one new invariant.".to_owned(),
                }),
            },
            risk_context: "Areas requiring attention".to_owned(),
            requirement_coverage: vec![RequirementCoverage {
                criterion: "Invalid states are rejected at construction".to_owned(),
                status: RequirementStatus::Satisfied,
                evidence: vec![
                    "src/model.rs:20-24 validates inputs at construction".to_owned(),
                    "finding_001 covers the unchecked boundary".to_owned(),
                ],
            }],
        },
        segments: vec![Segment {
            id: "segment_001".to_owned(),
            title: "Data model changes".to_owned(),
            summary: "Introduces the new model".to_owned(),
            file_paths: vec!["src/model.rs".to_owned(), "src/main.rs".to_owned()],
            hunk_refs: vec![
                HunkRef {
                    file_path: "src/model.rs".to_owned(),
                    old_start: 18,
                },
                HunkRef {
                    file_path: "src/main.rs".to_owned(),
                    old_start: 1,
                },
            ],
            key_changes: vec![KeyChange {
                content: "Does the new constructor reject every invalid state?".to_owned(),
                line_refs: vec![
                    LineRef {
                        file_path: "src/model.rs".to_owned(),
                        side: LineRefSide::Additions,
                        start_line: 20,
                        end_line: 24,
                    },
                    LineRef {
                        file_path: "src/main.rs".to_owned(),
                        side: LineRefSide::Deletions,
                        start_line: 5,
                        end_line: 5,
                    },
                ],
            }],
            risk: Some(RiskLevel::Medium),
            risk_reasons: vec!["Invalid states reached production paths.".to_owned()],
            finding_ids: vec![finding_one.clone(), finding_two.clone()],
            clearance_note: Some(
                "The remaining hunks in this segment were checked and are clear.".to_owned(),
            ),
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
                category: FindingCategory::Bug,
                suggestion: None,
                fingerprint: Some(finding_fingerprint(
                    "src/model.rs",
                    20,
                    "Explain the issue and evidence.",
                )),
                source: FindingSource::Llm,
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
                category: FindingCategory::Security,
                suggestion: Some(
                    "Validate the input at the boundary before constructing the model.".to_owned(),
                ),
                fingerprint: Some(finding_fingerprint(
                    "src/main.rs",
                    5,
                    "The new call site skips validation.",
                )),
                source: FindingSource::Llm,
            },
        ],
        quality: QualityReport {
            status: QualityStatus::Full,
            warnings: Vec::new(),
        },
        blast_radius: Some(BlastRadius {
            level: BlastRadiusLevel::Large,
            reasons: vec![
                "Invalid states reached production paths.".to_owned(),
                "Two call sites bypass the validating constructor.".to_owned(),
            ],
        }),
        effort: Some(ReviewEffort {
            mode: EffortMode::Balanced,
            estimated_calls: 2,
            estimated_tokens: 4096,
        }),
        cross_repo: None,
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
