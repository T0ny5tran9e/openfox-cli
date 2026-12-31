//! Review orchestration (spec §10 pipeline).
//!
//! Deterministic outside the LLM call: acquire the diff via
//! `openfox_diff`, build the prompt, call the provider only through
//! the bounded wrapper (`generate_review_bounded`), then parse and
//! post-validate the untrusted output before emitting a Review IR.
//! An empty diff never reaches the provider: it produces a
//! deterministic empty review directly.
//!
//! Identity invariants: repository, PR, SHAs, review ID, and
//! timestamp come only from [`OrchestrationInput`] and the
//! acquired snapshot. Model output that disagrees is rejected as
//! `SchemaClass`; it is never silently corrected or rendered.

use std::path::PathBuf;

use openfox_agent::{BoundedExecution, ProviderResponse, ReviewProvider, ReviewRequest};
use openfox_diff::{ChangedFile, DiffSnapshot, format_prep_snapshot};
use openfox_schema::{
    EffortMode, Feedback, FileEntry, Finding, Prologue, PullRequest, QualityReport, QualityStatus,
    Repository, Review, RiskLevel, Segment, Summary,
};
use serde_json::{Map, Value};

use crate::error::ReviewError;
use crate::normalize::{ExpectedIdentity, sanitize_suggestions, validate_against_snapshot};
use crate::prompt::{PromptContext, build_consolidation_prompt, build_repair_prompt};
use crate::state::ReviewerState;

/// Title of the deterministic empty-diff review.
pub const EMPTY_REVIEW_TITLE: &str = "No changes";
/// Prologue of the deterministic empty-diff review.
pub const EMPTY_REVIEW_PROLOGUE: &str =
    "No changes were found between the base and head revisions.";
/// Risk context of the deterministic empty-diff review.
pub const EMPTY_REVIEW_RISK_CONTEXT: &str = "No changes were found between the base and head revisions, so there is no change risk to assess.";
/// Formatted-diff size above which generation switches to the
/// segmented path: one bounded call per deterministic file chunk,
/// then consolidation, existing validation, and bounded repair.
/// Small diffs keep the proven single-shot path byte-identical.
pub const SEGMENTED_DIFF_BYTES_THRESHOLD: usize = 32 * 1024;
/// Per-chunk formatted-diff byte budget in segmented mode.
const CHUNK_DIFF_BYTES_BUDGET: usize = 24 * 1024;
/// Hard cap on whole-review repair rounds in segmented mode.
const MAX_REPAIR_ATTEMPTS: usize = 2;

/// Everything `run_review` needs besides the provider itself.
///
/// All identity values are caller-supplied plain values; the model
/// never supplies them. `generated_at` is the caller's clock string —
/// this crate never reads the system clock.
#[derive(Debug, Clone, PartialEq)]
pub struct OrchestrationInput {
    /// Repository worktree path passed to `openfox_diff::acquire`.
    pub repo: PathBuf,
    /// Base ref (branch, SHA, …) resolved by openfox-diff.
    pub base_ref: String,
    /// Head ref (branch, SHA, …) resolved by openfox-diff.
    pub head_ref: String,
    /// Explicitly configured model ID (never defaulted here).
    pub model_id: String,
    /// Caller-supplied timestamp string for `generated_at` and
    /// reviewer-state timestamps.
    pub generated_at: String,
    /// Review generation; `None` (or `Some(0)`) means generation 1.
    pub generation: Option<u64>,
    /// Immutable GitHub repository ID.
    pub repository_id: u64,
    /// Repository owner login.
    pub repository_owner: String,
    /// Repository name.
    pub repository_name: String,
    /// Pull-request number.
    pub pull_request_number: u64,
    /// Pull-request URL.
    pub pull_request_url: String,
    /// Timeout/output bounds for the provider call.
    pub bounds: BoundedExecution,
    /// Optional prior feedback context, framed as data in the
    /// prompt (Todo 22 passes it; `None` until then).
    pub feedback: Option<Feedback>,
    /// Linked-spec issues (fetched, budget-fitted). Framed as untrusted prompt data.
    pub linked_specs: Vec<crate::prompt::LinkedSpec>,
    /// When true, a missing spec produces a deterministic info `requirement_gap` finding.
    pub emit_no_spec_gap: bool,
    /// Deterministic blast radius (pipeline-stamped, never model-authored).
    /// When `Some`, it overrides any model value on the final review.
    pub blast_radius: Option<openfox_schema::BlastRadius>,
    /// Deterministic effort estimate (pipeline-stamped, pre-LLM).
    /// When `Some`, it overrides any model value on the final review.
    pub effort: Option<openfox_schema::ReviewEffort>,
    /// Requested effort mode (config/flag). `Auto` picks by blast+churn.
    pub effort_requested: openfox_schema::EffortMode,
    /// `[ci] research_preview=true` gate for deep mode.
    pub research_preview: bool,
    /// `[graph] effort_auto_churn_lines` threshold.
    pub auto_churn_lines: usize,
    /// `[graph] blast_sensitive_boost` (levels).
    pub sensitive_boost: u32,
    /// Optional prebuilt graph context section (T15). DATA ONLY, framed by prompt builder.
    pub graph_context: Option<String>,
}

/// Successful pipeline output: the validated IR, its §8.2 state,
/// the acquired snapshot, and the provider response when a
/// provider call happened (`None` on the empty-diff path).
#[derive(Debug, Clone, PartialEq)]
pub struct ReviewOutcome {
    /// Validated Review IR.
    pub review: Review,
    /// Review state with status `Complete`.
    pub state: ReviewerState,
    /// Diff snapshot the review was validated against.
    pub snapshot: DiffSnapshot,
    /// Bounded provider response, when the provider was called.
    pub provider_response: Option<ProviderResponse>,
}

/// Deterministic review ID from caller/snapshot values only:
/// `stable_id("review", [repository_id, pull_request_number,
/// base_sha, head_sha, generation, provider_id, model_id])`.
#[must_use]
pub fn compute_review_id(
    repository_id: u64,
    pull_request_number: u64,
    base_sha: &str,
    head_sha: &str,
    generation: u64,
    provider_id: &str,
    model_id: &str,
) -> String {
    openfox_core::ids::stable_id(
        "review",
        &[
            &repository_id.to_string(),
            &pull_request_number.to_string(),
            base_sha,
            head_sha,
            &generation.to_string(),
            provider_id,
            model_id,
        ],
    )
}

fn generation_or_default(input: &OrchestrationInput) -> u64 {
    match input.generation {
        Some(generation) if generation > 0 => generation,
        _ => 1,
    }
}

fn validate_input(input: &OrchestrationInput) -> Result<(), ReviewError> {
    // model_id may be empty: subprocess agents then use their own
    // configured model.
    for (field, value) in [
        ("generated_at", &input.generated_at),
        ("repository_owner", &input.repository_owner),
        ("repository_name", &input.repository_name),
        ("pull_request_url", &input.pull_request_url),
    ] {
        if value.trim().is_empty() {
            return Err(ReviewError::schema_class(format!(
                "input field {field} must not be empty"
            )));
        }
    }
    Ok(())
}

/// Build the deterministic empty-diff Review IR (zero segments,
/// zero findings, status handled by the caller).
fn empty_review(input: &OrchestrationInput, snapshot: &DiffSnapshot, review_id: &str) -> Review {
    Review {
        schema_version: openfox_schema::SCHEMA_VERSION.to_owned(),
        review_id: review_id.to_owned(),
        repository: Repository {
            owner: input.repository_owner.clone(),
            name: input.repository_name.clone(),
            id: input.repository_id,
        },
        pull_request: PullRequest {
            number: input.pull_request_number,
            url: input.pull_request_url.clone(),
        },
        base_sha: snapshot.base_sha.clone(),
        head_sha: snapshot.head_sha.clone(),
        generated_at: input.generated_at.clone(),
        summary: Summary {
            title: EMPTY_REVIEW_TITLE.to_owned(),
            prologue: Prologue {
                outcome: Some(EMPTY_REVIEW_PROLOGUE.to_owned()),
                ..Prologue::default()
            },
            risk_context: EMPTY_REVIEW_RISK_CONTEXT.to_owned(),
            requirement_coverage: Vec::new(),
        },
        segments: Vec::new(),
        files: Vec::<FileEntry>::new(),
        findings: Vec::new(),
        quality: QualityReport::default(),
        blast_radius: input.blast_radius.clone(),
        effort: input.effort.clone(),
        cross_repo: None,
    }
}

fn retain_only(map: &mut Map<String, Value>, allowed: &[&str]) {
    map.retain(|key, _| allowed.contains(&key.as_str()));
}

/// Pipeline-stamped fields: model never sets blast radius / effort.
fn stamp_pipeline_fields(review: &mut Review, input: &OrchestrationInput) {
    review.blast_radius = input.blast_radius.clone();
    review.effort = input.effort.clone();
}
/// Sanitize untrusted model output before strict parsing: retain only
/// the known `Review` keys at every level, normalize finding severity
/// aliases, and rescue a segment that used `files` (strings or
/// `{path}` objects) instead of `file_paths`.
/// Non-JSON input passes through unchanged so the existing parse
/// error surfaces identically. Model-output-only: file/CLI inputs
/// keep `deny_unknown_fields` strictness in the schema.
fn sanitize_model_review_json(text: &str) -> String {
    let Ok(mut value) = serde_json::from_str::<Value>(text) else {
        return text.to_owned();
    };
    let Some(root) = value.as_object_mut() else {
        return text.to_owned();
    };
    retain_only(
        root,
        &[
            "schema_version",
            "review_id",
            "repository",
            "pull_request",
            "base_sha",
            "head_sha",
            "generated_at",
            "summary",
            "segments",
            "files",
            "findings",
            "quality",
            "blast_radius",
            "effort",
        ],
    );
    if let Some(repository) = root.get_mut("repository").and_then(Value::as_object_mut) {
        retain_only(repository, &["owner", "name", "id"]);
    }
    if let Some(pull_request) = root.get_mut("pull_request").and_then(Value::as_object_mut) {
        retain_only(pull_request, &["number", "url"]);
    }
    if let Some(summary) = root.get_mut("summary").and_then(Value::as_object_mut) {
        retain_only(
            summary,
            &["title", "prologue", "risk_context", "requirement_coverage"],
        );
        // Rescue a v1-shaped bare-string prologue as the v2 outcome.
        if let Some(prologue) = summary.get_mut("prologue")
            && let Value::String(text) = prologue
        {
            let mut object = Map::new();
            object.insert("outcome".to_owned(), Value::String(std::mem::take(text)));
            *prologue = Value::Object(object);
        }
        if let Some(prologue) = summary.get_mut("prologue").and_then(Value::as_object_mut) {
            retain_only(
                prologue,
                &[
                    "motivation",
                    "root_cause",
                    "outcome",
                    "diagram",
                    "key_changes",
                    "focus_areas",
                    "complexity",
                ],
            );
            if let Some(key_changes) = prologue
                .get_mut("key_changes")
                .and_then(Value::as_array_mut)
            {
                for key_change in key_changes {
                    if let Some(key_change) = key_change.as_object_mut() {
                        retain_only(key_change, &["summary", "description"]);
                    }
                }
            }
            if let Some(focus_areas) = prologue
                .get_mut("focus_areas")
                .and_then(Value::as_array_mut)
            {
                for area in focus_areas {
                    if let Some(area) = area.as_object_mut() {
                        retain_only(
                            area,
                            &["type", "severity", "title", "description", "locations"],
                        );
                        // Focus-area severity uses its own vocabulary
                        // (critical|high|medium|info), which differs from
                        // finding severity (critical|warning|info); models
                        // conflate them, so alias the finding words here.
                        let normalized =
                            area.get("severity")
                                .and_then(Value::as_str)
                                .and_then(|severity| {
                                    match severity.to_ascii_lowercase().as_str() {
                                        "error" | "err" | "critical" => Some("critical"),
                                        "high" | "severe" => Some("high"),
                                        "warning" | "warn" | "moderate" => Some("medium"),
                                        "info" | "information" | "low" => Some("info"),
                                        _ => None,
                                    }
                                });
                        if let Some(severity) = normalized {
                            area.insert("severity".to_owned(), Value::String(severity.to_owned()));
                        }
                    }
                }
            }
            if let Some(focus_areas) = prologue
                .get_mut("focus_areas")
                .and_then(Value::as_array_mut)
            {
                focus_areas.retain(|area| {
                    let valid = |key: &str, allowed: &[&str]| {
                        area.get(key).and_then(Value::as_str).is_some_and(|v| {
                            allowed.contains(&v.trim().to_ascii_lowercase().as_str())
                        })
                    };
                    valid(
                        "type",
                        &[
                            "security",
                            "breaking-change",
                            "complexity-risk",
                            "data-integrity",
                            "unfamiliar-approach",
                            "architecture",
                            "performance",
                            "missing-test-coverage",
                        ],
                    ) && valid("severity", &["critical", "high", "medium", "info"])
                });
            }
            if let Some(complexity) = prologue
                .get_mut("complexity")
                .and_then(Value::as_object_mut)
            {
                retain_only(complexity, &["level", "reasoning"]);
            }
            let complexity_valid = prologue
                .get("complexity")
                .and_then(|c| c.get("level"))
                .and_then(Value::as_str)
                .is_some_and(|l| {
                    ["low", "medium", "high", "very-high"]
                        .contains(&l.trim().to_ascii_lowercase().as_str())
                });
            if !complexity_valid {
                prologue.remove("complexity");
            }
        }
    }
    if let Some(quality) = root.get_mut("quality").and_then(Value::as_object_mut) {
        retain_only(quality, &["status", "warnings"]);
    }
    if let Some(segments) = root.get_mut("segments").and_then(Value::as_array_mut) {
        for segment in segments {
            let Some(segment) = segment.as_object_mut() else {
                continue;
            };
            let rescued = if segment.contains_key("file_paths") {
                None
            } else {
                segment.get("files").and_then(Value::as_array).map(|files| {
                    files
                        .iter()
                        .filter_map(|entry| match entry {
                            Value::String(path) => Some(Value::String(path.clone())),
                            _ => entry
                                .get("path")
                                .and_then(Value::as_str)
                                .map(str::to_owned)
                                .map(Value::String),
                        })
                        .collect::<Vec<Value>>()
                })
            };
            if let Some(paths) = rescued {
                segment.insert("file_paths".to_owned(), Value::Array(paths));
            }
            retain_only(
                segment,
                &[
                    "id",
                    "title",
                    "summary",
                    "file_paths",
                    "hunk_refs",
                    "key_changes",
                    "risk",
                    "risk_reasons",
                    "finding_ids",
                    "clearance_note",
                ],
            );
            if let Some(hunk_refs) = segment.get_mut("hunk_refs").and_then(Value::as_array_mut) {
                for hunk_ref in hunk_refs {
                    if let Some(hunk_ref) = hunk_ref.as_object_mut() {
                        retain_only(hunk_ref, &["file_path", "old_start"]);
                    }
                }
            }
            if let Some(key_changes) = segment.get_mut("key_changes").and_then(Value::as_array_mut)
            {
                for key_change in key_changes {
                    if let Some(key_change) = key_change.as_object_mut() {
                        retain_only(key_change, &["content", "line_refs"]);
                        if let Some(line_refs) = key_change
                            .get_mut("line_refs")
                            .and_then(Value::as_array_mut)
                        {
                            line_refs.retain_mut(|line_ref| {
                                let Some(line_ref) = line_ref.as_object_mut() else {
                                    return false;
                                };
                                retain_only(
                                    line_ref,
                                    &["file_path", "side", "start_line", "end_line"],
                                );
                                let side =
                                    line_ref.get("side").and_then(Value::as_str).map(|s| {
                                        match s.trim().to_ascii_lowercase().as_str() {
                                            "additions" | "addition" | "right" | "added"
                                            | "new" => Some("additions"),
                                            "deletions" | "deletion" | "left" | "deleted"
                                            | "old" => Some("deletions"),
                                            _ => None,
                                        }
                                    });
                                match side {
                                    Some(Some(side)) => {
                                        line_ref.insert(
                                            "side".to_owned(),
                                            Value::String(side.to_owned()),
                                        );
                                        true
                                    }
                                    _ => false,
                                }
                            });
                        }
                    }
                }
            }
            let normalized_risk = segment
                .get("risk")
                .and_then(Value::as_str)
                .and_then(|risk| match risk.trim().to_ascii_lowercase().as_str() {
                    "low" => Some("low"),
                    "medium" => Some("medium"),
                    "high" => Some("high"),
                    _ => None,
                })
                .map(str::to_owned);
            if let Some(risk) = normalized_risk {
                segment.insert("risk".to_owned(), Value::String(risk));
            } else if segment.contains_key("risk") {
                segment.remove("risk");
            }
        }
    }
    if let Some(files) = root.get_mut("files").and_then(Value::as_array_mut) {
        for file in files {
            if let Some(file) = file.as_object_mut() {
                retain_only(file, &["path", "status", "additions", "deletions"]);
            }
        }
    }
    if let Some(findings) = root.get_mut("findings").and_then(Value::as_array_mut) {
        for finding in findings {
            if let Some(finding) = finding.as_object_mut() {
                retain_only(
                    finding,
                    &[
                        "id",
                        "severity",
                        "title",
                        "body",
                        "file_path",
                        "start_line",
                        "end_line",
                        "side",
                        "confidence",
                        "evidence",
                        "category",
                        "suggestion",
                        "fingerprint",
                        "source",
                    ],
                );
                let normalized =
                    finding
                        .get("severity")
                        .and_then(Value::as_str)
                        .and_then(|severity| match severity.to_ascii_lowercase().as_str() {
                            "error" | "err" | "critical" | "high" => Some("critical"),
                            "warn" | "warning" | "medium" => Some("warning"),
                            "info" | "information" | "low" => Some("info"),
                            _ => None,
                        });
                if let Some(severity) = normalized {
                    finding.insert("severity".to_owned(), Value::String(severity.to_owned()));
                }
            }
        }
    }
    serde_json::to_string(&value).unwrap_or_else(|_| text.to_owned())
}

fn sub_snapshot(snapshot: &DiffSnapshot, files: Vec<ChangedFile>) -> DiffSnapshot {
    DiffSnapshot {
        base_sha: snapshot.base_sha.clone(),
        head_sha: snapshot.head_sha.clone(),
        files,
    }
}

fn file_diff_bytes(snapshot: &DiffSnapshot, file: &ChangedFile) -> usize {
    format_prep_snapshot(&sub_snapshot(snapshot, vec![file.clone()])).len()
}

/// Deterministically chunk the non-ignored files by formatted-diff
/// bytes, preserving snapshot order. A single oversized file forms
/// its own chunk. Ignored files never enter a chunk (inventory-only).
fn chunk_snapshots(snapshot: &DiffSnapshot) -> Vec<DiffSnapshot> {
    let mut chunks: Vec<DiffSnapshot> = Vec::new();
    let mut current: Vec<ChangedFile> = Vec::new();
    let mut current_bytes = 0usize;
    for file in snapshot.files.iter().filter(|f| !f.ignored) {
        let bytes = file_diff_bytes(snapshot, file);
        if !current.is_empty() && current_bytes + bytes > CHUNK_DIFF_BYTES_BUDGET {
            chunks.push(sub_snapshot(snapshot, std::mem::take(&mut current)));
            current_bytes = 0;
        }
        current_bytes += bytes;
        current.push(file.clone());
    }
    if !current.is_empty() {
        chunks.push(sub_snapshot(snapshot, current));
    }
    chunks
}

fn use_segmented(snapshot: &DiffSnapshot) -> bool {
    format_prep_snapshot(snapshot).len() > SEGMENTED_DIFF_BYTES_THRESHOLD
}

fn first_hunk_anchor(
    snapshot: &DiffSnapshot,
) -> Option<(String, u64, u64, openfox_schema::DiffSide)> {
    for file in &snapshot.files {
        if file.binary || file.ignored {
            continue;
        }
        for hunk in &file.hunks {
            if let Some(line) = hunk
                .lines
                .iter()
                .find(|line| line.kind == openfox_diff::LineKind::Add)
                .and_then(|line| line.new_line)
                .or(Some(hunk.new_start.max(1)))
            {
                let has_add = hunk
                    .lines
                    .iter()
                    .any(|line| line.kind == openfox_diff::LineKind::Add);
                if has_add {
                    return Some((
                        file.path.clone(),
                        u64::from(line.max(1)),
                        u64::from(line.max(1)),
                        openfox_schema::DiffSide::Right,
                    ));
                }
            }
            if let Some(line) = hunk
                .lines
                .iter()
                .find(|line| line.kind == openfox_diff::LineKind::Delete)
                .and_then(|line| line.old_line)
            {
                return Some((
                    file.path.clone(),
                    u64::from(line.max(1)),
                    u64::from(line.max(1)),
                    openfox_schema::DiffSide::Left,
                ));
            }
        }
    }
    snapshot.files.iter().find(|f| !f.binary).and_then(|file| {
        file.hunks.first().map(|hunk| {
            (
                file.path.clone(),
                u64::from(hunk.new_start.max(1)),
                u64::from(hunk.new_start.max(1)),
                openfox_schema::DiffSide::Right,
            )
        })
    })
}

fn apply_requirement_gap_postprocess(
    review: &mut Review,
    snapshot: &DiffSnapshot,
    linked_specs: &[crate::prompt::LinkedSpec],
    emit_no_spec_gap: bool,
) {
    let mut rows: Vec<openfox_schema::RequirementCoverage> = Vec::new();
    let mut any_criteria = false;
    for spec in linked_specs {
        let criteria = crate::prompt::parse_acceptance_criteria(&spec.body);
        if criteria.is_empty() {
            rows.push(openfox_schema::RequirementCoverage {
                criterion: format!("Issue #{}: (no parseable acceptance criteria)", spec.number),
                status: openfox_schema::RequirementStatus::Unclear,
                evidence: vec![format!(
                    "linked issue #{} had no parseable criteria",
                    spec.number
                )],
            });
        } else {
            any_criteria = true;
            for criterion in criteria {
                rows.push(openfox_schema::RequirementCoverage {
                    criterion,
                    status: openfox_schema::RequirementStatus::Unclear,
                    evidence: Vec::new(),
                });
            }
        }
    }

    if linked_specs.is_empty() {
        if emit_no_spec_gap {
            let has_gap = review.findings.iter().any(|finding| {
                finding.category == openfox_schema::FindingCategory::RequirementGap
                    && finding.title == "requirement_gap: no linked spec"
            });
            if !has_gap && let Some((file_path, start, end, side)) = first_hunk_anchor(snapshot) {
                let id = format!(
                    "req-gap-{}",
                    review.review_id.chars().take(8).collect::<String>()
                );
                review.findings.push(Finding {
                    id,
                    severity: openfox_schema::Severity::Info,
                    title: "requirement_gap: no linked spec".to_owned(),
                    body: "No linked issue/spec was found for this change; requirement coverage could not be assessed.".to_owned(),
                    file_path,
                    start_line: start,
                    end_line: end,
                    side,
                    confidence: 1.0,
                    evidence: vec![
                        "no linked spec found from PR branch/title/body".to_owned(),
                    ],
                    category: openfox_schema::FindingCategory::RequirementGap,
                    suggestion: None,
                    fingerprint: None,
                    source: openfox_schema::FindingSource::Llm,
                });
            }
            review.summary.requirement_coverage.clear();
        }
        return;
    }

    // Specs present but no parseable criteria: deterministic unclear rows, never invented.
    // If criteria exist but the model left coverage empty, fill unclear defaults.
    if !any_criteria || review.summary.requirement_coverage.is_empty() {
        review.summary.requirement_coverage = rows;
    }
}

/// Build the segmented candidate base document: the deterministic
/// skeleton the merged model output is parsed against. Always stamped
/// with the current [`openfox_schema::SCHEMA_VERSION`] so the finalize
/// path can never see a stale major (the historical `"2"` skew).
fn segment_candidate(
    input: &OrchestrationInput,
    snapshot: &DiffSnapshot,
    review_id: &str,
    summary: Value,
    segments: &[Segment],
    files_json: Vec<Value>,
    findings: &[Finding],
) -> Value {
    serde_json::json!({
        "schema_version": openfox_schema::SCHEMA_VERSION,
        "review_id": review_id,
        "repository": {
            "owner": input.repository_owner,
            "name": input.repository_name,
            "id": input.repository_id,
        },
        "pull_request": {
            "number": input.pull_request_number,
            "url": input.pull_request_url,
        },
        "base_sha": snapshot.base_sha,
        "head_sha": snapshot.head_sha,
        "generated_at": input.generated_at,
        "summary": summary,
        "segments": serde_json::to_value(segments).unwrap_or(Value::Array(Vec::new())),
        "files": files_json,
        "findings": serde_json::to_value(findings).unwrap_or(Value::Array(Vec::new())),
        "quality": {"status": "full", "warnings": []},
    })
}

/// Segmented generation: bounded per-chunk calls (each chunk's
/// segments/findings are merged with chunk-scoped ID remapping), one
/// consolidation call for the summary, deterministic file inventory,
/// then the same sanitize/parse/validate finalize as single-shot
/// with at most [`MAX_REPAIR_ATTEMPTS`] repair rounds on failure.
async fn run_segmented_review<P: ReviewProvider + ?Sized>(
    provider: &P,
    input: &OrchestrationInput,
    snapshot: &DiffSnapshot,
    context: &PromptContext<'_>,
    review_id: &str,
    mut state: ReviewerState,
) -> Result<ReviewOutcome, ReviewError> {
    let chunks = chunk_snapshots(snapshot);
    let total = chunks.len();
    let mut segments: Vec<Segment> = Vec::new();
    let mut findings: Vec<Finding> = Vec::new();

    for (index, chunk) in chunks.iter().enumerate() {
        let batch = index + 1;
        let prompt = crate::prompt::build_chunk_prompt_with_linked_specs(
            chunk,
            context,
            batch,
            total,
            &input.linked_specs,
        );
        let response = provider
            .generate_review_bounded(
                ReviewRequest {
                    model_id: input.model_id.clone(),
                    prompt,
                },
                &input.bounds,
            )
            .await?;
        let sanitized = sanitize_model_review_json(&response.text);
        let mut chunk_review = Review::parse(&sanitized)
            .map_err(|error| ReviewError::schema_class(error.to_string()))?;
        let mut id_map: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        for finding in &mut chunk_review.findings {
            let renamed = format!("{}-b{batch}", finding.id);
            id_map.insert(finding.id.clone(), renamed.clone());
            finding.id = renamed;
        }
        for segment in &mut chunk_review.segments {
            segment.id = format!("{}-b{batch}", segment.id);
            segment.finding_ids = segment
                .finding_ids
                .iter()
                .map(|id| id_map.get(id).cloned().unwrap_or_else(|| id.clone()))
                .collect();
        }
        segments.extend(chunk_review.segments);
        findings.extend(chunk_review.findings);
    }

    // Ignored files are inventory-only: any the model never placed
    // get one deterministic support segment (chunk prompts never
    // see ignored files, so this is the normal path for them).
    let covered: std::collections::HashSet<String> = segments
        .iter()
        .flat_map(|s| s.file_paths.iter().cloned())
        .collect();
    let ignored_paths: Vec<String> = snapshot
        .files
        .iter()
        .filter(|f| f.ignored && !covered.contains(&f.path))
        .map(|f| f.path.clone())
        .collect();
    if !ignored_paths.is_empty() {
        segments.push(Segment {
            id: "other-support".to_owned(),
            title: "Other / support".to_owned(),
            summary: "Inventory-only files excluded from content review by ignore rules."
                .to_owned(),
            file_paths: ignored_paths,
            hunk_refs: Vec::new(),
            key_changes: Vec::new(),
            risk: Some(RiskLevel::Low),
            risk_reasons: vec!["Ignored files are not content-reviewed.".to_owned()],
            finding_ids: Vec::new(),
            clearance_note: Some(
                "Ignored files are inventory-only; no content findings were made for them."
                    .to_owned(),
            ),
        });
    }

    let consolidation_prompt =
        build_consolidation_prompt(&segments, &findings, input.feedback.as_ref());
    let response = provider
        .generate_review_bounded(
            ReviewRequest {
                model_id: input.model_id.clone(),
                prompt: consolidation_prompt,
            },
            &input.bounds,
        )
        .await?;
    let summary_value: Value = serde_json::from_str(&sanitize_model_review_json(&response.text))
        .map_err(|error| {
            ReviewError::schema_class(format!("consolidation response is not JSON: {error}"))
        })?;
    let summary = summary_value
        .get("summary")
        .cloned()
        .or_else(|| summary_value.get("prologue").map(|_| summary_value.clone()))
        .filter(|v| v.is_object())
        .ok_or_else(|| {
            ReviewError::schema_class("consolidation response missing summary object".to_owned())
        })?;
    let mut last_response = Some(response);

    let files_json: Vec<Value> = snapshot
        .files
        .iter()
        .map(|f| {
            serde_json::json!({
                "path": f.path,
                "status": f.status.as_str(),
                "additions": f.additions,
                "deletions": f.deletions,
            })
        })
        .collect();
    let mut candidate = segment_candidate(
        input, snapshot, review_id, summary, &segments, files_json, &findings,
    );

    let expected = ExpectedIdentity {
        review_id,
        generated_at: &input.generated_at,
        repository_owner: &input.repository_owner,
        repository_name: &input.repository_name,
        repository_id: input.repository_id,
        pull_request_number: input.pull_request_number,
        pull_request_url: &input.pull_request_url,
    };
    let mut attempt = 0usize;
    loop {
        let sanitized = sanitize_model_review_json(&candidate.to_string());
        let result = Review::parse(&sanitized)
            .map_err(|error| ReviewError::schema_class(error.to_string()))
            .map(|mut review| {
                apply_requirement_gap_postprocess(
                    &mut review,
                    snapshot,
                    &input.linked_specs,
                    input.emit_no_spec_gap,
                );
                review
            })
            .and_then(|mut review| {
                validate_against_snapshot(&mut review, snapshot, &expected).map(|()| review)
            });
        match result {
            Ok(mut review) => {
                stamp_pipeline_fields(&mut review, input);
                state.mark_complete(&input.generated_at);
                return Ok(ReviewOutcome {
                    review,
                    state,
                    snapshot: snapshot.clone(),
                    provider_response: last_response,
                });
            }
            Err(error) => {
                if attempt >= MAX_REPAIR_ATTEMPTS {
                    state.mark_failed(&input.generated_at);
                    return Err(error);
                }
                attempt += 1;
                let prompt = build_repair_prompt(context, &candidate, &error.to_string());
                let response = provider
                    .generate_review_bounded(
                        ReviewRequest {
                            model_id: input.model_id.clone(),
                            prompt,
                        },
                        &input.bounds,
                    )
                    .await?;
                candidate = serde_json::from_str(&sanitize_model_review_json(&response.text))
                    .map_err(|parse_error| {
                        ReviewError::schema_class(format!(
                            "repair response is not JSON: {parse_error}"
                        ))
                    })?;
                last_response = Some(response);
            }
        }
    }
}

/// Run the full review pipeline for `input` against `provider`.
///
/// Large diffs (formatted diff over [`SEGMENTED_DIFF_BYTES_THRESHOLD`])
/// use segmented generation; smaller diffs keep the single-shot path.
///
/// # Errors
/// - [`ReviewError::Diff`] when the diff cannot be acquired (exit 5).
/// - [`ReviewError::Provider`] when the bounded provider call fails (exit 3).
/// - [`ReviewError::SchemaClass`] when model output fails parsing or
///   post-validation (exit 4); no IR is emitted on this path.
///
/// An empty diff is terminal and deterministic: no provider call is
/// made, and a valid IR with zero segments/findings and `Complete`
/// state is returned.
fn resolved_effort_mode(input: &OrchestrationInput) -> EffortMode {
    input
        .effort
        .as_ref()
        .map(|e| e.mode)
        .unwrap_or(match input.effort_requested {
            EffortMode::Auto => EffortMode::Balanced,
            other => other,
        })
}

fn scaled_bounds(bounds: &BoundedExecution, rounds: u32) -> BoundedExecution {
    let mut out = bounds.clone();
    out.timeout = bounds.timeout.saturating_mul(rounds.max(1));
    out
}

fn deep_target_files(review: &Review, snapshot: &DiffSnapshot) -> Vec<ChangedFile> {
    let mut paths: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for finding in &review.findings {
        paths.insert(finding.file_path.clone());
    }
    let blast_high = matches!(
        review.blast_radius.as_ref().map(|b| b.level),
        Some(openfox_schema::BlastRadiusLevel::Large)
    );
    if blast_high {
        for file in &snapshot.files {
            if !file.ignored {
                paths.insert(file.path.clone());
            }
        }
    }
    if paths.is_empty() {
        for file in &snapshot.files {
            if !file.ignored {
                paths.insert(file.path.clone());
            }
        }
    }
    snapshot
        .files
        .iter()
        .filter(|f| paths.contains(&f.path))
        .cloned()
        .collect()
}

fn finding_anchor_valid(
    finding: &Finding,
    by_path: &std::collections::BTreeMap<&str, &openfox_diff::ChangedFile>,
) -> bool {
    let Some(file) = by_path.get(finding.file_path.as_str()) else {
        return false;
    };
    let Ok(start) = u32::try_from(finding.start_line) else {
        return false;
    };
    let Ok(end) = u32::try_from(finding.end_line) else {
        return false;
    };
    if start == 0 || end < start {
        return false;
    }
    match finding.side {
        openfox_schema::DiffSide::Right => file
            .hunks
            .iter()
            .any(|h| h.contains_new(start) && h.contains_new(end)),
        openfox_schema::DiffSide::Left => file
            .hunks
            .iter()
            .any(|h| h.contains_old(start) && h.contains_old(end)),
    }
}

/// Deep round 3 (reflection): deterministic anchor/evidence/suggestion verification.
/// Drops invalid-anchor findings and demotes invalid suggestions. Reuses T9 sanitizer.
fn reflection_verify_findings(review: &mut Review, snapshot: &DiffSnapshot) -> usize {
    let by_path: std::collections::BTreeMap<&str, &openfox_diff::ChangedFile> = snapshot
        .files
        .iter()
        .map(|f| (f.path.as_str(), f))
        .collect();
    let before = review.findings.len();
    review
        .findings
        .retain(|f| finding_anchor_valid(f, &by_path));
    let mut dropped = before.saturating_sub(review.findings.len());
    // Reuse T9 suggestion validation.
    dropped += sanitize_suggestions(review, snapshot);
    let before2 = review.findings.len();
    review.findings.retain(|f| {
        !f.title.trim().is_empty() && !f.body.trim().is_empty() && !f.evidence.is_empty()
    });
    dropped += before2.saturating_sub(review.findings.len());
    dropped
}

fn merge_targeted_findings(base: &mut Review, mut extra: Review) {
    let mut seen: std::collections::BTreeSet<String> =
        base.findings.iter().map(|f| f.id.clone()).collect();
    for mut finding in extra.findings.drain(..) {
        if seen.contains(&finding.id) {
            let mut i = 2usize;
            loop {
                let cand = format!("{}-r2-{i}", finding.id);
                if !seen.contains(&cand) {
                    finding.id = cand;
                    break;
                }
                i += 1;
            }
        }
        let dup = base.findings.iter().any(|b| {
            b.file_path == finding.file_path
                && b.start_line == finding.start_line
                && b.end_line == finding.end_line
                && b.side == finding.side
                && b.title == finding.title
        });
        seen.insert(finding.id.clone());
        if !dup {
            base.findings.push(finding);
        }
    }
}

fn compute_blast_and_effort(
    input: &OrchestrationInput,
    snapshot: &DiffSnapshot,
) -> Result<(openfox_schema::BlastRadius, openfox_schema::ReviewEffort), ReviewError> {
    use openfox_graph::impact::{
        BlastInput, BlastThresholds, EffortInput, assess_blast, count_sensitive_hits,
        estimate_effort,
    };

    let changed_files = snapshot.files.len();
    let churn_lines: usize = snapshot
        .files
        .iter()
        .map(|f| (f.additions as usize) + (f.deletions as usize))
        .sum();
    let sensitive_hits = count_sensitive_hits(snapshot.files.iter().map(|f| f.path.as_str()));
    let thresholds = BlastThresholds {
        churn_bump_lines: input.auto_churn_lines,
        sensitive_boost: input.sensitive_boost as u8,
        ..BlastThresholds::default()
    };
    let blast_input = BlastInput {
        max_depth: 0,
        direct: 0,
        indirect: 0,
        transitive: 0,
        changed_files,
        churn_lines,
        sensitive_hits,
        extra_risky_hits: 0,
        graph_available: false,
    };
    let assessment = assess_blast(&blast_input, &thresholds);

    let requested = match input.effort_requested {
        openfox_schema::EffortMode::Auto => openfox_graph::impact::EffortMode::Auto,
        openfox_schema::EffortMode::Fast => openfox_graph::impact::EffortMode::Fast,
        openfox_schema::EffortMode::Balanced => openfox_graph::impact::EffortMode::Balanced,
        openfox_schema::EffortMode::Deep => openfox_graph::impact::EffortMode::Deep,
    };
    let effort_input = EffortInput {
        requested,
        blast: assessment.level,
        churn_lines,
        changed_files,
        auto_churn_lines: input.auto_churn_lines,
        research_preview: input.research_preview,
    };
    let decision =
        estimate_effort(&effort_input).map_err(|e| ReviewError::schema_class(e.to_string()))?;

    let blast = openfox_schema::BlastRadius {
        level: match assessment.level {
            openfox_graph::impact::BlastLevel::Small => openfox_schema::BlastRadiusLevel::Small,
            openfox_graph::impact::BlastLevel::Medium => openfox_schema::BlastRadiusLevel::Medium,
            openfox_graph::impact::BlastLevel::Large => openfox_schema::BlastRadiusLevel::Large,
        },
        reasons: assessment.reasons,
    };
    let effort = openfox_schema::ReviewEffort {
        mode: match decision.mode {
            openfox_graph::impact::EffortMode::Auto => openfox_schema::EffortMode::Auto,
            openfox_graph::impact::EffortMode::Fast => openfox_schema::EffortMode::Fast,
            openfox_graph::impact::EffortMode::Balanced => openfox_schema::EffortMode::Balanced,
            openfox_graph::impact::EffortMode::Deep => openfox_schema::EffortMode::Deep,
        },
        estimated_calls: decision.estimated_calls,
        estimated_tokens: decision.estimated_tokens,
    };
    Ok((blast, effort))
}

pub async fn run_review<P: ReviewProvider + ?Sized>(
    provider: &P,
    input: &OrchestrationInput,
) -> Result<ReviewOutcome, ReviewError> {
    validate_input(input)?;

    let snapshot = openfox_diff::acquire(&input.repo, &input.base_ref, &input.head_ref)?;
    // Pre-LLM deterministic blast+effort (model never sets blast radius).
    let mut input = input.clone();
    let (blast, effort) = compute_blast_and_effort(&input, &snapshot)?;
    input.blast_radius = Some(blast);
    input.effort = Some(effort);
    let input = &input;
    let generation = generation_or_default(input);
    let review_id = compute_review_id(
        input.repository_id,
        input.pull_request_number,
        &snapshot.base_sha,
        &snapshot.head_sha,
        generation,
        provider.id(),
        &input.model_id,
    );
    let mut state = ReviewerState::running(
        review_id.clone(),
        input.repository_id,
        input.pull_request_number,
        snapshot.base_sha.clone(),
        snapshot.head_sha.clone(),
        generation,
        &input.generated_at,
    );

    if snapshot.is_empty() {
        let mut review = empty_review(input, &snapshot, &review_id);
        stamp_pipeline_fields(&mut review, input);
        review.validate().map_err(|error| {
            ReviewError::schema_class(format!("empty-diff review failed validation: {error}"))
        })?;
        state.mark_complete(&input.generated_at);
        return Ok(ReviewOutcome {
            review,
            state,
            snapshot,
            provider_response: None,
        });
    }

    let context = PromptContext {
        base_sha: &snapshot.base_sha,
        head_sha: &snapshot.head_sha,
        review_id: &review_id,
        generated_at: &input.generated_at,
        repository_owner: &input.repository_owner,
        repository_name: &input.repository_name,
        repository_id: input.repository_id,
        pull_request_number: input.pull_request_number,
        pull_request_url: &input.pull_request_url,
    };
    let mode = resolved_effort_mode(input);
    match mode {
        EffortMode::Fast => {
            run_single_shot_review(provider, input, &snapshot, &context, &review_id, state).await
        }
        EffortMode::Deep => {
            run_deep_review(provider, input, &snapshot, &context, &review_id, state).await
        }
        EffortMode::Balanced | EffortMode::Auto => {
            if use_segmented(&snapshot) {
                run_segmented_review(provider, input, &snapshot, &context, &review_id, state).await
            } else {
                run_single_shot_review(provider, input, &snapshot, &context, &review_id, state)
                    .await
            }
        }
    }
}

async fn run_single_shot_review<P: ReviewProvider + ?Sized>(
    provider: &P,
    input: &OrchestrationInput,
    snapshot: &DiffSnapshot,
    context: &PromptContext<'_>,
    review_id: &str,
    mut state: ReviewerState,
) -> Result<ReviewOutcome, ReviewError> {
    let prompt = crate::prompt::build_prompt_with_graph_context(
        snapshot,
        context,
        input.feedback.as_ref(),
        None,
        &input.linked_specs,
        true,
        input.graph_context.as_deref(),
    );
    let request = ReviewRequest {
        model_id: input.model_id.clone(),
        prompt,
    };
    let response = provider
        .generate_review_bounded(request, &input.bounds)
        .await?;

    let sanitized = sanitize_model_review_json(&response.text);
    let mut review =
        Review::parse(&sanitized).map_err(|error| ReviewError::schema_class(error.to_string()))?;
    apply_requirement_gap_postprocess(
        &mut review,
        snapshot,
        &input.linked_specs,
        input.emit_no_spec_gap,
    );
    let expected = ExpectedIdentity {
        review_id,
        generated_at: &input.generated_at,
        repository_owner: &input.repository_owner,
        repository_name: &input.repository_name,
        repository_id: input.repository_id,
        pull_request_number: input.pull_request_number,
        pull_request_url: &input.pull_request_url,
    };
    if let Err(error) = validate_against_snapshot(&mut review, snapshot, &expected) {
        state.mark_failed(&input.generated_at);
        return Err(error);
    }

    stamp_pipeline_fields(&mut review, input);
    state.mark_complete(&input.generated_at);
    Ok(ReviewOutcome {
        review,
        state,
        snapshot: snapshot.clone(),
        provider_response: Some(response),
    })
}

async fn run_balanced_round1<P: ReviewProvider + ?Sized>(
    provider: &P,
    input: &OrchestrationInput,
    snapshot: &DiffSnapshot,
    context: &PromptContext<'_>,
    review_id: &str,
    state: ReviewerState,
) -> Result<ReviewOutcome, ReviewError> {
    if use_segmented(snapshot) {
        run_segmented_review(provider, input, snapshot, context, review_id, state).await
    } else {
        run_single_shot_review(provider, input, snapshot, context, review_id, state).await
    }
}

async fn run_deep_review<P: ReviewProvider + ?Sized>(
    provider: &P,
    input: &OrchestrationInput,
    snapshot: &DiffSnapshot,
    context: &PromptContext<'_>,
    review_id: &str,
    state: ReviewerState,
) -> Result<ReviewOutcome, ReviewError> {
    // Round 1: existing balanced generation (segmented/single-shot).
    let mut outcome =
        run_balanced_round1(provider, input, snapshot, context, review_id, state).await?;
    let mut extra_warnings: Vec<String> = Vec::new();

    // Round 2: targeted re-review of files with findings / blast-high files.
    let targets = deep_target_files(&outcome.review, snapshot);
    if !targets.is_empty() {
        let target_snapshot = sub_snapshot(snapshot, targets);
        let round2_bounds = scaled_bounds(&input.bounds, 3);
        let mut round2_input = input.clone();
        round2_input.bounds = round2_bounds;
        let prompt = crate::prompt::build_prompt_with_graph_context(
            &target_snapshot,
            context,
            input.feedback.as_ref(),
            None,
            &input.linked_specs,
            true,
            input.graph_context.as_deref(),
        );
        let request = ReviewRequest {
            model_id: input.model_id.clone(),
            prompt,
        };
        match provider
            .generate_review_bounded(request, &round2_input.bounds)
            .await
        {
            Ok(response) => {
                let sanitized = sanitize_model_review_json(&response.text);
                match Review::parse(&sanitized) {
                    Ok(mut extra) => {
                        apply_requirement_gap_postprocess(
                            &mut extra,
                            &target_snapshot,
                            &input.linked_specs,
                            false, // do not duplicate no-spec gap in round 2
                        );
                        // Merge findings only; reflection+final validation gate the result.
                        // (Do not require extra to fully validate as a whole review.)
                        merge_targeted_findings(&mut outcome.review, extra);
                        stamp_pipeline_fields(&mut outcome.review, input);
                    }
                    Err(_) => {
                        extra_warnings.push(
                            "deep round 2 produced unparseable review; kept round 1 result"
                                .to_owned(),
                        );
                    }
                }
            }
            Err(err) => {
                // Plan: provider fails round 2 -> round-1 result with degraded quality + warning (exit 6 path), never partial IR.
                outcome.review.quality.status = QualityStatus::Degraded;
                outcome.review.quality.warnings.push(format!(
                    "deep round 2 provider failed; kept round 1 result: {err}"
                ));
                outcome.state.mark_complete(&input.generated_at);
                return Ok(outcome);
            }
        }
    }

    // Round 3: deterministic reflection (anchors/evidence/suggestions). No provider call.
    let dropped = reflection_verify_findings(&mut outcome.review, snapshot);
    if dropped > 0 {
        extra_warnings.push(format!(
            "deep reflection dropped/demoted {dropped} invalid finding(s)/suggestion(s)"
        ));
    }
    // Final validation/floor gates must still pass (hard tier fail closed).
    let expected = ExpectedIdentity {
        review_id,
        generated_at: &input.generated_at,
        repository_owner: &input.repository_owner,
        repository_name: &input.repository_name,
        repository_id: input.repository_id,
        pull_request_number: input.pull_request_number,
        pull_request_url: &input.pull_request_url,
    };
    stamp_pipeline_fields(&mut outcome.review, input);
    validate_against_snapshot(&mut outcome.review, snapshot, &expected)?;
    if !extra_warnings.is_empty() {
        outcome.review.quality.warnings.extend(extra_warnings);
        outcome.review.quality.status = QualityStatus::Degraded;
    }
    outcome.state.mark_complete(&input.generated_at);
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate_input() -> OrchestrationInput {
        OrchestrationInput {
            repo: PathBuf::from("."),
            base_ref: "main".to_owned(),
            head_ref: "feature".to_owned(),
            model_id: "provider/model".to_owned(),
            generated_at: "2026-01-01T00:00:00Z".to_owned(),
            generation: None,
            repository_id: 123,
            repository_owner: "octo".to_owned(),
            repository_name: "demo".to_owned(),
            pull_request_number: 42,
            pull_request_url: "https://example.invalid/octo/demo/pull/42".to_owned(),
            bounds: BoundedExecution::new(std::time::Duration::from_secs(1), 1_000),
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
        }
    }

    /// The segmented candidate must be stamped with the current schema
    /// version: a stale literal here would migrate silently and mask a
    /// prompt/parse skew (the historical `"2"` bug).
    #[test]
    fn segment_candidate_stamps_current_schema_version() {
        let input = candidate_input();
        let snapshot = DiffSnapshot {
            base_sha: "1111111111111111111111111111111111111111".to_owned(),
            head_sha: "2222222222222222222222222222222222222222".to_owned(),
            files: Vec::new(),
        };
        let candidate = segment_candidate(
            &input,
            &snapshot,
            "review_test",
            serde_json::json!({"title": "x", "prologue": {}, "risk_context": "x"}),
            &[],
            Vec::new(),
            &[],
        );
        assert_eq!(candidate["schema_version"], openfox_schema::SCHEMA_VERSION);
        assert_eq!(candidate["schema_version"], "4");
        // The candidate must parse through the strict native arm: a
        // version drift would let migration paper over a shape error.
        let text = serde_json::to_string(&candidate).expect("candidate serializes");
        let review = Review::parse(&text).expect("candidate parses natively");
        assert_eq!(review.schema_version, "4");
    }

    #[test]
    fn no_spec_emits_deterministic_requirement_gap_finding() {
        let snapshot = DiffSnapshot {
            base_sha: "1111111111111111111111111111111111111111".to_owned(),
            head_sha: "2222222222222222222222222222222222222222".to_owned(),
            files: vec![openfox_diff::ChangedFile {
                path: "src/lib.rs".to_owned(),
                previous_path: None,
                status: openfox_diff::FileStatus::Modified,
                additions: 1,
                deletions: 0,
                binary: false,
                hunks: vec![openfox_diff::Hunk {
                    old_start: 1,
                    old_count: 0,
                    new_start: 1,
                    new_count: 1,
                    lines: vec![openfox_diff::DiffLine {
                        kind: openfox_diff::LineKind::Add,
                        content: "fn hi() {}".to_owned(),
                        old_line: None,
                        new_line: Some(1),
                        no_newline_at_eof: false,
                    }],
                }],
                ignored: false,
            }],
        };
        let mut review = openfox_schema::Review::parse(&serde_json::to_string(&segment_candidate(
            &candidate_input(),
            &snapshot,
            "review_test",
            serde_json::json!({"title":"x","prologue":{"outcome":"x"},"risk_context":"x","requirement_coverage":[]}),
            &[],
            vec![serde_json::json!({"path":"src/lib.rs","status":"modified","additions":1,"deletions":0})],
            &[],
        )).expect("serializes")).expect("parses");

        super::apply_requirement_gap_postprocess(&mut review, &snapshot, &[], true);

        let gap = review
            .findings
            .iter()
            .find(|f| f.title == "requirement_gap: no linked spec")
            .expect("no-spec info finding");
        assert_eq!(gap.severity, openfox_schema::Severity::Info);
        assert_eq!(
            gap.category,
            openfox_schema::FindingCategory::RequirementGap
        );
        assert_eq!(gap.file_path, "src/lib.rs");
        assert_eq!(gap.side, openfox_schema::DiffSide::Right);
        assert!(review.summary.requirement_coverage.is_empty());
    }

    #[test]
    fn zero_criteria_spec_yields_unclear_rows_never_invented() {
        let mut review = openfox_schema::Review::parse(&serde_json::to_string(&segment_candidate(
            &candidate_input(),
            &DiffSnapshot {
                base_sha: "1111111111111111111111111111111111111111".to_owned(),
                head_sha: "2222222222222222222222222222222222222222".to_owned(),
                files: vec![],
            },
            "review_test",
            serde_json::json!({"title":"x","prologue":{"outcome":"x"},"risk_context":"x","requirement_coverage":[]}),
            &[],
            Vec::new(),
            &[],
        )).expect("serializes")).expect("parses");
        let snapshot = DiffSnapshot {
            base_sha: "b".into(),
            head_sha: "h".into(),
            files: Vec::new(),
        };
        let specs = vec![crate::prompt::LinkedSpec {
            number: 5,
            title: "Spec".into(),
            body: "No criteria here, just text.".into(),
        }];

        super::apply_requirement_gap_postprocess(&mut review, &snapshot, &specs, true);

        assert_eq!(review.summary.requirement_coverage.len(), 1);
        assert_eq!(
            review.summary.requirement_coverage[0].status,
            openfox_schema::RequirementStatus::Unclear
        );
        assert!(
            review.summary.requirement_coverage[0]
                .criterion
                .contains("no parseable acceptance criteria")
        );
        // no invented criteria
        assert!(
            !review
                .summary
                .requirement_coverage
                .iter()
                .any(|r| r.criterion == "No criteria here, just text.")
        );
    }
}
