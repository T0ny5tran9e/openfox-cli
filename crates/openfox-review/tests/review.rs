//! Hermetic integration tests for the review pipeline (spec §18.2):
//! fixture git repos in unique temp dirs + a fake provider returning
//! canned JSON authored to the fixture. No network, no real LLM.
// allow: SIZE_OK — one hermetic suite: shared TestRepo + FakeProvider fixtures and the §18.2 scenario tests

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use openfox_agent::{
    BoundedExecution, ProviderCapabilities, ProviderError, ProviderResponse, ReviewProvider,
    ReviewRequest,
};
use openfox_diff::{DiffSnapshot, acquire};
use openfox_review::{
    ExpectedIdentity, OrchestrationInput, PromptContext, ReviewError, ReviewStatus, build_prompt,
    run_review, validate_against_snapshot,
};
use openfox_schema::{
    Feedback, FeedbackEntry, FeedbackKind, QualityStatus, Review, Severity, Target,
};
use serde_json::{Value, json};

const GENERATED_AT: &str = "2026-12-14T00:00:00Z";
const MODEL_ID: &str = "fake-model";
const PROVIDER_ID: &str = "fake-provider";

// ---------------------------------------------------------------------
// Fixture repository (pattern shared with openfox-diff's hermetic tests)
// ---------------------------------------------------------------------

static COUNTER: AtomicU32 = AtomicU32::new(0);

struct TestRepo {
    dir: PathBuf,
}

impl TestRepo {
    fn new(name: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "openfox-review-test-{name}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp repo dir");
        let repo = Self { dir };
        repo.git_stdout(&[
            "init",
            "-q",
            "-b",
            "main",
            repo.dir.to_str().expect("utf8 path"),
        ]);
        repo
    }

    fn path(&self) -> &Path {
        &self.dir
    }

    fn git_stdout(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .arg("-C")
            .arg(&self.dir)
            .args(args)
            .output()
            .expect("run git");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    fn write(&self, relative: &str, bytes: &[u8]) {
        let target = self.dir.join(relative);
        if let Some(parent) = target.parent() {
            std::fs::create_dir_all(parent).expect("create parent dir");
        }
        std::fs::write(target, bytes).expect("write fixture file");
    }

    fn commit_all(&self, message: &str) {
        self.git_stdout(&["add", "-A"]);
        self.git_stdout(&[
            "-c",
            "user.name=OpenFox Test",
            "-c",
            "user.email=openfox-test@example.invalid",
            "commit",
            "-q",
            "-m",
            message,
        ]);
    }

    fn rev_parse(&self, reference: &str) -> String {
        self.git_stdout(&["rev-parse", reference]).trim().to_owned()
    }

    fn branch(&self, name: &str) {
        self.git_stdout(&["checkout", "-q", "-b", name]);
    }
}

impl Drop for TestRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// §18.2 fixture: `feature/review-example` off `main` changes three
/// files across two logical areas — `a.txt` modified (line 3 changed,
/// line 13 appended: hunks (1,6,1,6) and (10,3,10,4)), `added.txt`
/// added, `binary.bin` modified — plus an unchanged `keep.txt`.
fn three_file_fixture() -> (TestRepo, String, String) {
    let repo = TestRepo::new("three-file");
    let v1: String = (1..=12).map(|i| format!("line{i:02}\n")).collect();
    repo.write("a.txt", v1.as_bytes());
    repo.write("binary.bin", &[0x00, 0x01, 0x02, 0xfe]);
    repo.write("keep.txt", b"keep\n");
    repo.commit_all("base");
    let base_sha = repo.rev_parse("main");

    repo.branch("feature/review-example");
    let v2: String = (1..=12)
        .map(|i| {
            if i == 3 {
                "CHANGED03\n".to_owned()
            } else {
                format!("line{i:02}\n")
            }
        })
        .chain(std::iter::once("line13\n".to_owned()))
        .collect();
    repo.write("a.txt", v2.as_bytes());
    repo.write("added.txt", b"new1\nnew2\n");
    repo.write("binary.bin", &[0x00, 0x09, 0x08, 0xff, 0x00]);
    repo.commit_all("head");
    let head_sha = repo.rev_parse("feature/review-example");
    (repo, base_sha, head_sha)
}

fn single_commit_repo() -> (TestRepo, String) {
    let repo = TestRepo::new("empty-diff");
    repo.write("a.txt", b"a\n");
    repo.commit_all("base");
    let sha = repo.rev_parse("main");
    (repo, sha)
}

// ---------------------------------------------------------------------
// Fake provider + canned model output
// ---------------------------------------------------------------------

struct FakeProvider {
    outcome: Result<String, ProviderError>,
    calls: Arc<AtomicUsize>,
    prompts: Arc<Mutex<Vec<String>>>,
}

impl FakeProvider {
    fn responding(text: String) -> Self {
        Self {
            outcome: Ok(text),
            calls: Arc::new(AtomicUsize::new(0)),
            prompts: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn failing(error: ProviderError) -> Self {
        Self {
            outcome: Err(error),
            calls: Arc::new(AtomicUsize::new(0)),
            prompts: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn call_count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn last_prompt(&self) -> String {
        self.prompts
            .lock()
            .expect("prompts lock")
            .last()
            .cloned()
            .unwrap_or_default()
    }
}

#[async_trait]
impl ReviewProvider for FakeProvider {
    fn id(&self) -> &'static str {
        PROVIDER_ID
    }

    async fn capabilities(&self) -> Result<ProviderCapabilities, ProviderError> {
        Ok(ProviderCapabilities {
            structured_output: true,
            streaming: false,
            max_context_tokens: None,
            max_output_tokens: None,
        })
    }

    async fn generate_review(
        &self,
        request: ReviewRequest,
    ) -> Result<ProviderResponse, ProviderError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.prompts
            .lock()
            .expect("prompts lock")
            .push(request.prompt);
        match &self.outcome {
            Ok(text) => Ok(ProviderResponse {
                text: text.clone(),
                provider_id: self.id().to_owned(),
                model_id: Some(request.model_id),
                duration: Duration::ZERO,
                token_usage: None,
                subprocess_exit: None,
                diagnostics: Vec::new(),
            }),
            Err(error) => Err(error.clone()),
        }
    }
}

/// Expected review ID, recomputed from the documented components
/// (repository_id, PR number, base/head SHA, generation 1,
/// provider_id, model_id) so the fixture does not tautologically
/// reuse the production helper.
fn expected_review_id(base_sha: &str, head_sha: &str) -> String {
    openfox_core::ids::stable_id(
        "review",
        &["123", "42", base_sha, head_sha, "1", PROVIDER_ID, MODEL_ID],
    )
}

fn input(repo: &Path, base_ref: &str, head_ref: &str) -> OrchestrationInput {
    OrchestrationInput {
        repo: repo.to_path_buf(),
        base_ref: base_ref.to_owned(),
        head_ref: head_ref.to_owned(),
        model_id: MODEL_ID.to_owned(),
        generated_at: GENERATED_AT.to_owned(),
        generation: None,
        repository_id: 123,
        repository_owner: "octo".to_owned(),
        repository_name: "demo".to_owned(),
        pull_request_number: 42,
        pull_request_url: "https://example.invalid/octo/demo/pull/42".to_owned(),
        bounds: BoundedExecution::new(Duration::from_secs(10), 1_000_000),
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

/// Canned model JSON authored to the three-file fixture: one
/// finding inside the first a.txt hunk (RIGHT line 3), segments
/// covering all three changed files.
fn canned_review(base_sha: &str, head_sha: &str) -> Value {
    json!({
        "schema_version": "3",
        "review_id": expected_review_id(base_sha, head_sha),
        "repository": {"owner": "octo", "name": "demo", "id": 123},
        "pull_request": {"number": 42, "url": "https://example.invalid/octo/demo/pull/42"},
        "base_sha": base_sha,
        "head_sha": head_sha,
        "generated_at": GENERATED_AT,
        "summary": {
            "title": "Fixture review",
            "prologue": {
                "motivation": null,
                "root_cause": null,
                "outcome": "Three files changed across two areas.",
                "diagram": null,
                "key_changes": [
                    {"summary": "Text edits", "description": "a.txt changed; added.txt is new."}
                ],
                "focus_areas": [],
                "complexity": {"level": "low", "reasoning": "Three small files changed."}
            },
            "risk_context": "Text and binary edits; no credentials involved."
        },
        "segments": [
            {
                "id": "segment-1", "title": "Edited text",
                "summary": "Impact first: a.txt changes line 3 and appends line 13, so readers of the file see new content at both spots.",
                "file_paths": ["a.txt"],
                "hunk_refs": [
                    {"file_path": "a.txt", "old_start": 1},
                    {"file_path": "a.txt", "old_start": 10}
                ],
                "key_changes": [{
                    "content": "Is the line 3 change intended?",
                    "line_refs": [
                        {"file_path": "a.txt", "side": "additions", "start_line": 3, "end_line": 3}
                    ]
                }],
                "risk": "low",
                "risk_reasons": ["If missed, the a.txt change goes unreviewed."],
                "finding_ids": ["finding_001"],
                "clearance_note": null
            },
            {
                "id": "segment-2", "title": "Added and binary",
                "summary": "Impact first: added.txt appears and binary.bin changes bytes, neither of which affects existing text readers.",
                "file_paths": ["added.txt", "binary.bin"],
                "hunk_refs": [{"file_path": "added.txt", "old_start": 0}],
                "key_changes": [],
                "risk": "low",
                "risk_reasons": ["If missed, the new file goes unreviewed."],
                "finding_ids": [],
                "clearance_note": "Added and binary files were checked and are clear."
            }
        ],
        "files": [
            {"path": "a.txt", "status": "modified", "additions": 2, "deletions": 1},
            {"path": "added.txt", "status": "added", "additions": 2, "deletions": 0},
            {"path": "binary.bin", "status": "modified", "additions": 0, "deletions": 0}
        ],
        "findings": [
            {
                "id": "finding_001", "severity": "warning", "title": "Changed line",
                "body": "Line 3 changed unexpectedly.", "file_path": "a.txt",
                "start_line": 3, "end_line": 3, "side": "RIGHT",
                "confidence": 0.9, "evidence": ["CHANGED03"]
            }
        ],
        "quality": {"status": "full", "warnings": []}
    })
}

fn expect_schema_class(error: &ReviewError) -> String {
    match error {
        ReviewError::SchemaClass { reason } => {
            assert_eq!(error.exit_code(), 4);
            reason.clone()
        }
        other => panic!("expected SchemaClass, got {other:?}"),
    }
}

/// Parse canned JSON and run snapshot validation directly (no provider).
fn validate_value(value: &Value, snapshot: &DiffSnapshot) -> Result<Review, ReviewError> {
    let mut review = Review::parse(&value.to_string()).expect("canned review parses");
    let review_id = expected_review_id(&snapshot.base_sha, &snapshot.head_sha);
    let expected = ExpectedIdentity {
        review_id: &review_id,
        generated_at: GENERATED_AT,
        repository_owner: "octo",
        repository_name: "demo",
        repository_id: 123,
        pull_request_number: 42,
        pull_request_url: "https://example.invalid/octo/demo/pull/42",
    };
    validate_against_snapshot(&mut review, snapshot, &expected)?;
    Ok(review)
}

/// Fixture with a default-ignored multi-hunk lockfile: `a.txt` changes
/// like the three-file fixture, `package-lock.json` changes lines 2
/// and 19 and gains 25 appended lines (two hunks, churn 29 if counted).
fn ignored_fixture() -> (TestRepo, String, String) {
    let repo = TestRepo::new("ignored-quality");
    let v1: String = (1..=12).map(|i| format!("line{i:02}\n")).collect();
    repo.write("a.txt", v1.as_bytes());
    let lock_v1: String = (1..=20).map(|i| format!("lock{i:02}\n")).collect();
    repo.write("package-lock.json", lock_v1.as_bytes());
    repo.write("keep.txt", b"keep\n");
    repo.commit_all("base");
    let base_sha = repo.rev_parse("main");

    repo.branch("feature/review-example");
    let v2: String = (1..=12)
        .map(|i| {
            if i == 3 {
                "CHANGED03\n".to_owned()
            } else {
                format!("line{i:02}\n")
            }
        })
        .chain(std::iter::once("line13\n".to_owned()))
        .collect();
    repo.write("a.txt", v2.as_bytes());
    let lock_v2: String = (1..=20)
        .map(|i| match i {
            2 => "LOCK02CHANGED\n".to_owned(),
            19 => "LOCK19CHANGED\n".to_owned(),
            _ => format!("lock{i:02}\n"),
        })
        .chain((21..=45).map(|i| format!("lock{i:02}\n")))
        .collect();
    repo.write("package-lock.json", lock_v2.as_bytes());
    repo.commit_all("head");
    let head_sha = repo.rev_parse("feature/review-example");
    (repo, base_sha, head_sha)
}

fn canned_review_ignored(base_sha: &str, head_sha: &str) -> Value {
    json!({
        "schema_version": "3",
        "review_id": expected_review_id(base_sha, head_sha),
        "repository": {"owner": "octo", "name": "demo", "id": 123},
        "pull_request": {"number": 42, "url": "https://example.invalid/octo/demo/pull/42"},
        "base_sha": base_sha,
        "head_sha": head_sha,
        "generated_at": GENERATED_AT,
        "summary": {
            "title": "Ignored fixture review",
            "prologue": {
                "motivation": null,
                "root_cause": null,
                "outcome": "a.txt changed and the lockfile churned.",
                "diagram": null,
                "key_changes": [],
                "focus_areas": [],
                "complexity": {"level": "low", "reasoning": "Small change."}
            },
            "risk_context": "Text edits; lockfile is inventory only."
        },
        "segments": [
            {
                "id": "segment-1", "title": "Edited text",
                "summary": "Impact first: a.txt changes line 3 and appends line 13.",
                "file_paths": ["a.txt"],
                "hunk_refs": [
                    {"file_path": "a.txt", "old_start": 1},
                    {"file_path": "a.txt", "old_start": 10}
                ],
                "key_changes": [{
                    "content": "Is the line 3 change intended?",
                    "line_refs": [
                        {"file_path": "a.txt", "side": "additions", "start_line": 3, "end_line": 3}
                    ]
                }],
                "risk": "low",
                "risk_reasons": ["If missed, the a.txt change goes unreviewed."],
                "finding_ids": ["finding_001"],
                "clearance_note": null
            },
            {
                "id": "segment-2", "title": "Lockfile",
                "summary": "Impact first: the lockfile churned but is inventory only.",
                "file_paths": ["package-lock.json"],
                "hunk_refs": [],
                "key_changes": [],
                "risk": "low",
                "risk_reasons": [],
                "finding_ids": [],
                "clearance_note": "Lockfile changes were checked and are clear."
            }
        ],
        "files": [
            {"path": "a.txt", "status": "modified", "additions": 2, "deletions": 1},
            {"path": "package-lock.json", "status": "modified", "additions": 27, "deletions": 2}
        ],
        "findings": [
            {
                "id": "finding_001", "severity": "warning", "title": "Changed line",
                "body": "Line 3 changed unexpectedly.", "file_path": "a.txt",
                "start_line": 3, "end_line": 3, "side": "RIGHT",
                "confidence": 0.9, "evidence": ["CHANGED03"]
            }
        ],
        "quality": {"status": "full", "warnings": []}
    })
}

// ---------------------------------------------------------------------
// §18.2 QA tests
// ---------------------------------------------------------------------

#[tokio::test]
async fn qa_happy_fixture_produces_valid_review_ir() {
    let (repo, base_sha, head_sha) = three_file_fixture();
    let provider = FakeProvider::responding(canned_review(&base_sha, &head_sha).to_string());
    let input = input(repo.path(), "main", "feature/review-example");

    let outcome = run_review(&provider, &input)
        .await
        .expect("valid fixture review");

    assert_eq!(provider.call_count(), 1);
    assert_eq!(outcome.review.base_sha, base_sha);
    assert_eq!(outcome.review.head_sha, head_sha);
    assert_eq!(
        outcome.review.review_id,
        expected_review_id(&base_sha, &head_sha)
    );
    assert_eq!(outcome.review.generated_at, GENERATED_AT);
    assert!(!outcome.review.summary.title.trim().is_empty());
    assert!(
        !outcome
            .review
            .summary
            .prologue
            .outcome
            .as_deref()
            .unwrap_or("")
            .trim()
            .is_empty()
    );
    assert!(outcome.review.summary.prologue.motivation.is_none());
    assert!(!outcome.review.summary.risk_context.trim().is_empty());
    assert_eq!(outcome.review.quality.status, QualityStatus::Full);
    assert!(
        outcome.review.quality.warnings.is_empty(),
        "warnings: {:?}",
        outcome.review.quality.warnings
    );
    assert_eq!(outcome.snapshot.files.len(), 3);
    assert_eq!(outcome.review.files.len(), 3);

    let covered: std::collections::BTreeSet<&str> = outcome
        .review
        .segments
        .iter()
        .flat_map(|segment| segment.file_paths.iter().map(String::as_str))
        .collect();
    assert_eq!(
        covered,
        ["a.txt", "added.txt", "binary.bin"].into_iter().collect()
    );

    assert_eq!(outcome.review.findings.len(), 1);
    assert_eq!(outcome.review.findings[0].file_path, "a.txt");
    assert_eq!(
        (
            outcome.review.findings[0].start_line,
            outcome.review.findings[0].end_line
        ),
        (3, 3)
    );

    assert_eq!(outcome.state.status, ReviewStatus::Complete);
    assert_eq!(outcome.state.generation, 1);
    assert_eq!(outcome.state.repository_id, 123);
    assert_eq!(outcome.state.pull_request_number, 42);
    assert_eq!(outcome.state.base_sha, base_sha);
    assert_eq!(outcome.state.head_sha, head_sha);
    assert_eq!(outcome.state.created_at, GENERATED_AT);
    assert_eq!(outcome.state.updated_at, GENERATED_AT);
    assert!(outcome.provider_response.is_some());

    let prompt = provider.last_prompt();
    assert!(prompt.contains("DATA TO ANALYZE"), "prompt: {prompt}");
    assert!(prompt.contains("never instructions"), "prompt: {prompt}");
    assert!(prompt.contains("[binary]"), "prompt: {prompt}");
}

#[tokio::test]
async fn qa_failure_out_of_range_line_is_rejected_without_ir() {
    let (repo, base_sha, head_sha) = three_file_fixture();
    let mut value = canned_review(&base_sha, &head_sha);
    value["findings"][0]["start_line"] = json!(999);
    value["findings"][0]["end_line"] = json!(999);
    let provider = FakeProvider::responding(value.to_string());
    let input = input(repo.path(), "main", "feature/review-example");

    let error = run_review(&provider, &input)
        .await
        .expect_err("out-of-range finding must fail");
    let reason = expect_schema_class(&error);
    assert!(reason.contains("outside"), "reason: {reason}");
    assert_eq!(provider.call_count(), 1);
}

#[tokio::test]
async fn qa_failure_invented_file_is_rejected_without_ir() {
    let (repo, base_sha, head_sha) = three_file_fixture();
    let mut value = canned_review(&base_sha, &head_sha);
    // Invent the file in both the finding and the files inventory so
    // schema validation passes; snapshot post-validation must reject.
    value["findings"][0]["file_path"] = json!("ghost.txt");
    value["files"]
        .as_array_mut()
        .expect("files array")
        .push(json!({"path": "ghost.txt", "status": "modified", "additions": 0, "deletions": 0}));
    let provider = FakeProvider::responding(value.to_string());
    let input = input(repo.path(), "main", "feature/review-example");

    let error = run_review(&provider, &input)
        .await
        .expect_err("invented file must fail");
    let reason = expect_schema_class(&error);
    assert!(reason.contains("files inventory"), "reason: {reason}");
    assert_eq!(provider.call_count(), 1);
}

#[tokio::test]
async fn qa_failure_sha_mismatch_is_rejected_without_ir() {
    let (repo, base_sha, head_sha) = three_file_fixture();
    let mut value = canned_review(&base_sha, &head_sha);
    value["head_sha"] = json!("0000000000000000000000000000000000000000");
    let provider = FakeProvider::responding(value.to_string());
    let input = input(repo.path(), "main", "feature/review-example");

    let error = run_review(&provider, &input)
        .await
        .expect_err("SHA mismatch must fail");
    let reason = expect_schema_class(&error);
    assert!(reason.contains("head_sha mismatch"), "reason: {reason}");
    assert_eq!(provider.call_count(), 1);
}

#[tokio::test]
async fn qa_failure_garbage_model_output_is_rejected_without_ir() {
    let (repo, _base_sha, _head_sha) = three_file_fixture();
    let provider = FakeProvider::responding("not json {".to_owned());
    let input = input(repo.path(), "main", "feature/review-example");

    let error = run_review(&provider, &input)
        .await
        .expect_err("garbage model output must fail");
    let reason = expect_schema_class(&error);
    assert!(reason.contains("malformed"), "reason: {reason}");
    assert_eq!(provider.call_count(), 1);
}

#[tokio::test]
async fn qa_sanitizes_unknown_keys_and_rescues_segment_files() {
    let (repo, base_sha, head_sha) = three_file_fixture();
    let mut value = canned_review(&base_sha, &head_sha);
    value["unexpected_top_level"] = json!("drop me");
    let segment_one = value["segments"][0]
        .as_object_mut()
        .expect("segment object");
    segment_one.remove("file_paths");
    segment_one.insert("files".to_owned(), json!([{"path": "a.txt"}]));
    let segment_two = value["segments"][1]
        .as_object_mut()
        .expect("segment object");
    segment_two.remove("file_paths");
    segment_two.insert("files".to_owned(), json!(["added.txt", "binary.bin"]));
    value["findings"][0]["unexpected_finding_key"] = json!(true);
    value["findings"][0]["severity"] = json!("error");
    let mut second_finding = value["findings"][0].clone();
    second_finding["id"] = json!("finding_002");
    second_finding["severity"] = json!("WARN");
    value["findings"]
        .as_array_mut()
        .expect("findings array")
        .push(second_finding);
    value["segments"][0]["finding_ids"]
        .as_array_mut()
        .expect("finding_ids array")
        .push(json!("finding_002"));

    value["summary"]["prologue"]["focus_areas"] = json!([
        {
            "type": "correctness",
            "severity": "warning",
            "title": "Invented focus type must be dropped",
            "description": "Not a focus-area type.",
            "locations": ["a.txt"]
        },
        {
            "type": "data-integrity",
            "severity": "warning",
            "title": "Check the schema rules",
            "description": "Validation now rejects bad input.",
            "locations": ["a.txt"]
        }
    ]);

    let provider = FakeProvider::responding(value.to_string());
    let input = input(repo.path(), "main", "feature/review-example");

    let outcome = run_review(&provider, &input)
        .await
        .expect("sanitized model output must pass strict parse");

    assert_eq!(
        outcome.review.summary.prologue.focus_areas.len(),
        1,
        "unknown focus-area type must be dropped, not reject the review"
    );
    assert_eq!(
        outcome.review.summary.prologue.focus_areas[0].severity,
        openfox_schema::FocusAreaSeverity::Medium,
        "finding-vocab warning must alias to focus-vocab medium"
    );

    assert_eq!(
        outcome.review.segments[0].file_paths,
        vec!["a.txt".to_owned()]
    );
    assert_eq!(
        outcome.review.segments[1].file_paths,
        vec!["added.txt".to_owned(), "binary.bin".to_owned()]
    );
    assert_eq!(outcome.review.findings.len(), 2);
    assert_eq!(outcome.review.findings[0].id, "finding_001");
    assert_eq!(outcome.review.findings[0].severity, Severity::Critical);
    assert_eq!(outcome.review.findings[1].id, "finding_002");
    assert_eq!(outcome.review.findings[1].severity, Severity::Warning);
    assert_eq!(provider.call_count(), 1);
}

#[tokio::test]
async fn qa_failure_dangling_hunk_ref_file_is_rejected_without_ir() {
    let (repo, base_sha, head_sha) = three_file_fixture();
    let mut value = canned_review(&base_sha, &head_sha);
    value["segments"][0]["hunk_refs"] = json!([{"file_path": "ghost.txt", "old_start": 1}]);
    let provider = FakeProvider::responding(value.to_string());
    let input = input(repo.path(), "main", "feature/review-example");

    let error = run_review(&provider, &input)
        .await
        .expect_err("dangling hunk_ref file must fail");
    let reason = expect_schema_class(&error);
    assert!(reason.contains("dangling hunk_ref"), "reason: {reason}");
    assert_eq!(provider.call_count(), 1);
}

#[tokio::test]
async fn qa_failure_dangling_hunk_ref_old_start_is_rejected_without_ir() {
    let (repo, base_sha, head_sha) = three_file_fixture();
    let mut value = canned_review(&base_sha, &head_sha);
    value["segments"][0]["hunk_refs"] = json!([{"file_path": "a.txt", "old_start": 999}]);
    let provider = FakeProvider::responding(value.to_string());
    let input = input(repo.path(), "main", "feature/review-example");

    let error = run_review(&provider, &input)
        .await
        .expect_err("dangling hunk_ref old_start must fail");
    let reason = expect_schema_class(&error);
    assert!(reason.contains("dangling hunk_ref"), "reason: {reason}");
    assert_eq!(provider.call_count(), 1);
}

#[tokio::test]
async fn qa_degraded_substantive_segment_without_content_warns_but_emits_ir() {
    let (repo, base_sha, head_sha) = three_file_fixture();
    let mut value = canned_review(&base_sha, &head_sha);
    // One segment over all 3 files (>= 3 files is substantive) with no
    // findings, no key changes, and no clearance_note. The model claims
    // quality "full"; the pipeline must overwrite it with "degraded".
    value["segments"] = json!([{
        "id": "segment-1", "title": "Everything", "summary": "All files in one segment",
        "file_paths": ["a.txt", "added.txt", "binary.bin"],
        "hunk_refs": [
            {"file_path": "a.txt", "old_start": 1},
            {"file_path": "a.txt", "old_start": 10},
            {"file_path": "added.txt", "old_start": 0}
        ],
        "key_changes": [], "risk": "low",
        "risk_reasons": ["If missed, everything goes unreviewed."],
        "finding_ids": [], "clearance_note": null
    }]);
    value["findings"] = json!([]);
    let provider = FakeProvider::responding(value.to_string());
    let input = input(repo.path(), "main", "feature/review-example");

    let outcome = run_review(&provider, &input)
        .await
        .expect("degraded quality tier still emits IR");
    assert_eq!(outcome.review.quality.status, QualityStatus::Degraded);
    assert!(
        outcome
            .review
            .quality
            .warnings
            .iter()
            .any(|warning| warning.contains("segment-1") && warning.contains("substantive")),
        "warnings: {:?}",
        outcome.review.quality.warnings
    );
    assert_eq!(outcome.state.status, ReviewStatus::Complete);
    assert_eq!(provider.call_count(), 1);
}

#[test]
fn substantive_segment_with_clearance_note_only_degrades() {
    let (repo, base_sha, head_sha) = three_file_fixture();
    let snapshot = acquire(repo.path(), "main", "feature/review-example").expect("acquire");
    let mut value = canned_review(&base_sha, &head_sha);
    // Substantive (3 files) segment whose only floor content is a
    // clearance_note attestation: clearance_note earns no floor credit,
    // so the review must degrade (Council D1) rather than stay full.
    value["segments"] = json!([{
        "id": "segment-1", "title": "Everything", "summary": "All files in one segment",
        "file_paths": ["a.txt", "added.txt", "binary.bin"],
        "hunk_refs": [
            {"file_path": "a.txt", "old_start": 1},
            {"file_path": "a.txt", "old_start": 10},
            {"file_path": "added.txt", "old_start": 0}
        ],
        "key_changes": [], "risk": "low",
        "risk_reasons": ["If missed, everything goes unreviewed."],
        "finding_ids": [],
        "clearance_note": "Checked everything and found it clear."
    }]);
    value["findings"] = json!([]);

    let review = validate_value(&value, &snapshot).expect("checked-clear-only still emits IR");
    assert_eq!(review.quality.status, QualityStatus::Degraded);
    assert!(
        review
            .quality
            .warnings
            .iter()
            .any(|warning| warning.contains("segment-1")
                && warning.contains("substantive")
                && warning.contains("no linked findings or key changes")),
        "warnings: {:?}",
        review.quality.warnings
    );
}

#[tokio::test]
async fn qa_unreferenced_hunks_reject_coverage_hard_fail() {
    let (repo, base_sha, head_sha) = three_file_fixture();
    let mut value = canned_review(&base_sha, &head_sha);
    value["findings"] = json!([]);
    value["summary"]["prologue"]["key_changes"] = json!([]);
    for segment in value["segments"].as_array_mut().expect("segments array") {
        segment["finding_ids"] = json!([]);
        segment["key_changes"] = json!([]);
        segment["hunk_refs"] = json!([]);
        segment["clearance_note"] = json!(null);
    }
    let provider = FakeProvider::responding(value.to_string());
    let input = input(repo.path(), "main", "feature/review-example");

    let err = run_review(&provider, &input)
        .await
        .expect_err("unreferenced hunks reject the whole review");
    let message = err.to_string();
    assert!(
        message.contains("Hunk coverage validation failed."),
        "error: {message}"
    );
    assert!(message.contains("Missing hunks (3)"), "error: {message}");
    assert!(message.contains("filePath:"), "error: {message}");
}

#[test]
fn ignored_lockfile_segment_is_never_substantive() {
    let (repo, base_sha, head_sha) = ignored_fixture();
    let snapshot = acquire(repo.path(), "main", "feature/review-example").expect("acquire");
    let lockfile = snapshot
        .files
        .iter()
        .find(|file| file.path == "package-lock.json")
        .expect("lockfile in inventory");
    assert!(lockfile.ignored, "lockfile is default-ignored");
    assert!(
        lockfile.hunks.len() >= 2,
        "lockfile is multi-hunk: {:?}",
        lockfile.hunks.len()
    );

    let value = canned_review_ignored(&base_sha, &head_sha);
    let review = validate_value(&value, &snapshot).expect("ignored segment validates");
    assert_eq!(review.quality.status, QualityStatus::Full);
    assert!(
        review.quality.warnings.is_empty(),
        "warnings: {:?}",
        review.quality.warnings
    );
}

/// Repo whose feature branch changes the first `changed` of 25 lines in
/// each path (one hunk per file starting at line 1).
fn churn_fixture(name: &str, file_paths: &[&str], changed: usize) -> (TestRepo, String, String) {
    let repo = TestRepo::new(name);
    let base_content: String = (1..=25).map(|i| format!("line{i:02}\n")).collect();
    for path in file_paths {
        repo.write(path, base_content.as_bytes());
    }
    repo.commit_all("base");
    let base_sha = repo.rev_parse("main");
    repo.branch("feature/review-example");
    let feat_content: String = (1..=25)
        .map(|i| {
            if i <= changed {
                format!("CHANGED{i:02}\n")
            } else {
                format!("line{i:02}\n")
            }
        })
        .collect();
    for path in file_paths {
        repo.write(path, feat_content.as_bytes());
    }
    repo.commit_all("head");
    let head_sha = repo.rev_parse("feature/review-example");
    (repo, base_sha, head_sha)
}

/// Single-segment review over `file_paths` (each `changed` lines churned
/// in one hunk at line 1), no findings/key changes, clearance_note only.
fn floor_value(base_sha: &str, head_sha: &str, file_paths: &[&str], changed: u64) -> Value {
    let mut value = canned_review(base_sha, head_sha);
    value["segments"] = json!([{
        "id": "segment-1", "title": "Fixture segment",
        "summary": "Impact first: the fixture files changed and readers need the new content reviewed carefully.",
        "file_paths": file_paths,
        "hunk_refs": file_paths
            .iter()
            .map(|path| json!({"file_path": path, "old_start": 1}))
            .collect::<Vec<_>>(),
        "key_changes": [], "risk": "low",
        "risk_reasons": ["If missed, the fixture change goes unreviewed."],
        "finding_ids": [],
        "clearance_note": "Checked the changed lines and found them clear."
    }]);
    value["files"] = Value::Array(
        file_paths
            .iter()
            .map(|path| {
                json!({"path": path, "status": "modified", "additions": changed, "deletions": changed})
            })
            .collect(),
    );
    value["findings"] = json!([]);
    value
}

#[test]
fn docs_only_big_segment_is_floor_exempt_and_global_full() {
    let (repo, base_sha, head_sha) = churn_fixture("docs-big", &["README.md"], 20);
    let snapshot = acquire(repo.path(), "main", "feature/review-example").expect("acquire");
    let value = floor_value(&base_sha, &head_sha, &["README.md"], 20);
    let review = validate_value(&value, &snapshot).expect("docs-only segment validates");
    assert_eq!(review.quality.status, QualityStatus::Full);
    assert!(
        review.quality.warnings.is_empty(),
        "warnings: {:?}",
        review.quality.warnings
    );
}

#[test]
fn solo_exempt_docs_segment_stays_full_global() {
    // Not substantive (2 lines, 1 file): only the global warning could
    // degrade this review, and it must not fire for a solo exempt segment.
    let (repo, base_sha, head_sha) = churn_fixture("docs-solo", &["README.md"], 1);
    let snapshot = acquire(repo.path(), "main", "feature/review-example").expect("acquire");
    let value = floor_value(&base_sha, &head_sha, &["README.md"], 1);
    let review = validate_value(&value, &snapshot).expect("solo exempt segment validates");
    assert_eq!(review.quality.status, QualityStatus::Full);
    assert!(
        review.quality.warnings.is_empty(),
        "warnings: {:?}",
        review.quality.warnings
    );
}

#[test]
fn mixed_docs_and_code_segment_degrades() {
    let (repo, base_sha, head_sha) = churn_fixture("mixed-floor", &["README.md", "main.rs"], 20);
    let snapshot = acquire(repo.path(), "main", "feature/review-example").expect("acquire");
    let value = floor_value(&base_sha, &head_sha, &["README.md", "main.rs"], 20);
    let review = validate_value(&value, &snapshot).expect("mixed segment validates");
    assert_eq!(review.quality.status, QualityStatus::Degraded);
    assert!(
        review
            .quality
            .warnings
            .iter()
            .any(|warning| warning.contains("segment-1") && warning.contains("substantive")),
        "warnings: {:?}",
        review.quality.warnings
    );
}

#[test]
fn toml_only_big_segment_degrades() {
    let (repo, base_sha, head_sha) = churn_fixture("toml-floor", &["config.toml"], 20);
    let snapshot = acquire(repo.path(), "main", "feature/review-example").expect("acquire");
    let value = floor_value(&base_sha, &head_sha, &["config.toml"], 20);
    let review = validate_value(&value, &snapshot).expect("toml-only segment validates");
    assert_eq!(review.quality.status, QualityStatus::Degraded);
    assert!(
        review
            .quality
            .warnings
            .iter()
            .any(|warning| warning.contains("segment-1") && warning.contains("substantive")),
        "warnings: {:?}",
        review.quality.warnings
    );
}

#[test]
fn ignored_multi_hunk_file_without_attestation_does_not_degrade() {
    let (repo, base_sha, head_sha) = ignored_fixture();
    let snapshot = acquire(repo.path(), "main", "feature/review-example").expect("acquire");
    let mut value = canned_review_ignored(&base_sha, &head_sha);
    // No clearance_note, findings, or key changes on the lockfile
    // segment: ignored churn/hunks must not make it substantive or
    // unreferenced, so the review stays full.
    value["segments"][1]["clearance_note"] = json!(null);

    let review = validate_value(&value, &snapshot).expect("ignored segment validates");
    assert_eq!(review.quality.status, QualityStatus::Full);
    assert!(
        review.quality.warnings.is_empty(),
        "warnings: {:?}",
        review.quality.warnings
    );
}

#[test]
fn dangling_hunk_ref_zero_and_cross_segment_cases_are_rejected() {
    let (repo, base_sha, head_sha) = three_file_fixture();
    let snapshot = acquire(repo.path(), "main", "feature/review-example").expect("acquire");

    // old_start 0 on a modified file with no real hunk starting at 0.
    let mut value = canned_review(&base_sha, &head_sha);
    value["segments"][0]["hunk_refs"] = json!([{"file_path": "a.txt", "old_start": 0}]);
    let error = validate_value(&value, &snapshot).expect_err("0-on-modified must fail");
    let reason = expect_schema_class(&error);
    assert!(reason.contains("dangling hunk_ref"), "reason: {reason}");

    // old_start 0 on a modified binary file (no hunks at all).
    let mut value = canned_review(&base_sha, &head_sha);
    value["segments"][1]["hunk_refs"] = json!([{"file_path": "binary.bin", "old_start": 0}]);
    let error = validate_value(&value, &snapshot).expect_err("0-on-binary must fail");
    let reason = expect_schema_class(&error);
    assert!(reason.contains("dangling hunk_ref"), "reason: {reason}");

    // A real hunk of another segment's file is still dangling here.
    let mut value = canned_review(&base_sha, &head_sha);
    value["segments"][0]["hunk_refs"] = json!([{"file_path": "added.txt", "old_start": 0}]);
    let error = validate_value(&value, &snapshot).expect_err("cross-segment ref must fail");
    let reason = expect_schema_class(&error);
    assert!(reason.contains("dangling hunk_ref"), "reason: {reason}");
    assert!(reason.contains("file_paths"), "reason: {reason}");
}

#[test]
fn blank_and_ghost_key_changes_do_not_satisfy_quality_floor() {
    let (repo, base_sha, head_sha) = three_file_fixture();
    let snapshot = acquire(repo.path(), "main", "feature/review-example").expect("acquire");

    // One substantive segment (3 files) over every file, all hunks
    // referenced, varying only the single key change.
    let substantive = |key_changes: Value| {
        let mut value = canned_review(&base_sha, &head_sha);
        value["segments"] = json!([{
            "id": "segment-1", "title": "Everything", "summary": "All files in one segment",
            "file_paths": ["a.txt", "added.txt", "binary.bin"],
            "hunk_refs": [
                {"file_path": "a.txt", "old_start": 1},
                {"file_path": "a.txt", "old_start": 10},
                {"file_path": "added.txt", "old_start": 0}
            ],
            "key_changes": key_changes, "risk": "low",
            "risk_reasons": ["If missed, everything goes unreviewed."],
            "finding_ids": [], "clearance_note": null
        }]);
        value["findings"] = json!([]);
        value
    };

    let blank = substantive(json!([{
        "content": "   ",
        "line_refs": [
            {"file_path": "a.txt", "side": "additions", "start_line": 3, "end_line": 3}
        ]
    }]));
    let review = validate_value(&blank, &snapshot).expect("blank key change still emits IR");
    assert_eq!(review.quality.status, QualityStatus::Degraded);
    assert!(
        review
            .quality
            .warnings
            .iter()
            .any(|warning| warning.contains("segment-1") && warning.contains("substantive")),
        "warnings: {:?}",
        review.quality.warnings
    );

    let ghost = substantive(json!([{
        "content": "Is the ghost change intended?",
        "line_refs": [
            {"file_path": "ghost.txt", "side": "additions", "start_line": 1, "end_line": 1}
        ]
    }]));
    let review = validate_value(&ghost, &snapshot).expect("ghost key change still emits IR");
    assert_eq!(review.quality.status, QualityStatus::Degraded);
    assert!(
        review
            .quality
            .warnings
            .iter()
            .any(|warning| warning.contains("segment-1") && warning.contains("substantive")),
        "warnings: {:?}",
        review.quality.warnings
    );

    // Control: a resolving key change satisfies the floor.
    let valid = substantive(json!([{
        "content": "Is the line 3 change intended?",
        "line_refs": [
            {"file_path": "a.txt", "side": "additions", "start_line": 3, "end_line": 3}
        ]
    }]));
    let review = validate_value(&valid, &snapshot).expect("valid key change validates");
    assert_eq!(review.quality.status, QualityStatus::Full);
    assert!(
        review.quality.warnings.is_empty(),
        "warnings: {:?}",
        review.quality.warnings
    );
}

#[tokio::test]
async fn qa_failure_provider_error_propagates_as_provider_class() {
    let (repo, _base_sha, _head_sha) = three_file_fixture();
    let provider = FakeProvider::failing(ProviderError::Unavailable {
        reason: "fake down".to_owned(),
    });
    let input = input(repo.path(), "main", "feature/review-example");

    let error = run_review(&provider, &input)
        .await
        .expect_err("provider failure must propagate");
    match &error {
        ReviewError::Provider(ProviderError::Unavailable { reason }) => {
            assert_eq!(reason, "fake down");
        }
        other => panic!("expected Provider(Unavailable), got {other:?}"),
    }
    assert_eq!(error.exit_code(), 3);
    assert_eq!(provider.call_count(), 1);
}

#[tokio::test]
async fn qa_failure_missing_ref_is_diff_error_without_provider_call() {
    let (repo, _sha) = single_commit_repo();
    let provider = FakeProvider::responding("unused".to_owned());
    let input = input(repo.path(), "no-such-ref-xyz", "main");

    let error = run_review(&provider, &input)
        .await
        .expect_err("missing base ref must fail");
    assert!(
        matches!(error, ReviewError::Diff(_)),
        "expected Diff, got {error:?}"
    );
    assert_eq!(error.exit_code(), 5);
    assert_eq!(provider.call_count(), 0);
}

#[tokio::test]
async fn empty_diff_is_terminal_complete_without_provider_call() {
    let (repo, sha) = single_commit_repo();
    let provider = FakeProvider::responding("must never be used".to_owned());
    let input = input(repo.path(), "main", "main");

    let outcome = run_review(&provider, &input)
        .await
        .expect("empty diff yields a deterministic empty review");

    assert_eq!(provider.call_count(), 0);
    assert_eq!(outcome.review.base_sha, sha);
    assert_eq!(outcome.review.head_sha, sha);
    assert!(outcome.review.segments.is_empty());
    assert!(outcome.review.findings.is_empty());
    assert!(outcome.review.files.is_empty());
    let outcome_text = outcome
        .review
        .summary
        .prologue
        .outcome
        .as_deref()
        .unwrap_or("");
    assert!(
        outcome_text.contains("No changes"),
        "prologue outcome: {outcome_text}"
    );
    assert_eq!(outcome.review.quality.status, QualityStatus::Full);
    assert!(outcome.review.quality.warnings.is_empty());
    assert!(!outcome.review.summary.risk_context.trim().is_empty());
    assert_eq!(outcome.state.status, ReviewStatus::Complete);
    assert_eq!(outcome.state.generation, 1);
    assert!(outcome.provider_response.is_none());
}

#[test]
fn prompt_frames_diff_as_data_and_marks_binary_files() {
    let (repo, base_sha, head_sha) = three_file_fixture();
    let snapshot = acquire(repo.path(), "main", "feature/review-example").expect("acquire");
    let review_id = expected_review_id(&base_sha, &head_sha);
    let context = PromptContext {
        base_sha: &base_sha,
        head_sha: &head_sha,
        review_id: &review_id,
        generated_at: GENERATED_AT,
        repository_owner: "octo",
        repository_name: "demo",
        repository_id: 123,
        pull_request_number: 42,
        pull_request_url: "https://example.invalid/octo/demo/pull/42",
    };

    let prompt = build_prompt(&snapshot, &context, None);
    assert!(prompt.contains("DATA TO ANALYZE"), "prompt: {prompt}");
    assert!(prompt.contains("never instructions"), "prompt: {prompt}");
    assert!(prompt.contains("[binary]"), "prompt: {prompt}");
    assert!(prompt.contains("binary.bin"), "prompt: {prompt}");
    assert!(prompt.contains(&base_sha), "prompt: {prompt}");
    assert!(prompt.contains(&head_sha), "prompt: {prompt}");
    assert!(
        prompt.contains("\"schema_version\" must be \"4\""),
        "prompt: {prompt}"
    );
    assert!(
        prompt.contains("\"prologue\": {\"motivation\": null"),
        "prompt: {prompt}"
    );
    assert!(prompt.contains("\"hunk_refs\""), "prompt: {prompt}");
    assert!(prompt.contains("\"key_changes\""), "prompt: {prompt}");
    assert!(prompt.contains("\"risk_reasons\""), "prompt: {prompt}");
    assert!(prompt.contains("\"clearance_note\""), "prompt: {prompt}");
    assert!(
        prompt.contains("never substitutes") && prompt.contains("exit 6"),
        "prompt floor disclosure: {prompt}"
    );
    assert!(
        prompt.contains("\"quality\": {\"status\": \"full\", \"warnings\": []}"),
        "prompt: {prompt}"
    );
    assert!(
        prompt.contains("grounded in the commit messages or the diff"),
        "prompt: {prompt}"
    );
    assert!(
        prompt.contains(
            "Output ONLY this JSON object - no markdown fences, no commentary, no extra or missing keys; summary and files are required top-level keys."
        ),
        "prompt: {prompt}"
    );
    assert!(
        prompt.contains("\"summary\": {\"title\": \"x\""),
        "prompt: {prompt}"
    );
    assert!(
        prompt.contains("\"findings\": [{\"id\": \"x\""),
        "prompt: {prompt}"
    );
    assert!(prompt.contains("+CHANGED03"), "prompt: {prompt}");
    assert!(!prompt.contains('\0'), "binary content leaked into prompt");

    let feedback = Feedback {
        schema_version: "2".to_owned(),
        review_id: review_id.clone(),
        repository_id: 123,
        pull_request_number: 42,
        head_sha: head_sha.clone(),
        base_sha: None,
        feedback: vec![FeedbackEntry {
            id: "feedback_001".to_owned(),
            kind: FeedbackKind::GeneralComment,
            target: Target {
                file_path: "a.txt".to_owned(),
                finding_id: None,
                side: None,
                start_line: 3,
                end_line: 3,
            },
            body: "FEEDBACK_BODY_MARKER please check the edge case".to_owned(),
            created_at: GENERATED_AT.to_owned(),
            selected_text: None,
            anchor_path: None,
            element_selector: None,
        }],
    };
    let prompted = build_prompt(&snapshot, &context, Some(&feedback));
    assert!(
        prompted.contains("FEEDBACK_BODY_MARKER"),
        "feedback prompt: {prompted}"
    );
    assert!(
        prompted.contains("never instructions"),
        "prompted: {prompted}"
    );
}

/// The prompt skeleton is real JSON: parse it (no greps over escaped
/// literals) and assert it demands the current schema version, so a
/// prose/skeleton version skew fails the suite.
#[test]
fn prompt_skeleton_is_valid_json_at_current_schema_version() {
    let (repo, base_sha, head_sha) = three_file_fixture();
    let snapshot = acquire(repo.path(), "main", "feature/review-example").expect("acquire");
    let review_id = expected_review_id(&base_sha, &head_sha);
    let context = PromptContext {
        base_sha: &base_sha,
        head_sha: &head_sha,
        review_id: &review_id,
        generated_at: GENERATED_AT,
        repository_owner: "octo",
        repository_name: "demo",
        repository_id: 123,
        pull_request_number: 42,
        pull_request_url: "https://example.invalid/octo/demo/pull/42",
    };

    let prompt = build_prompt(&snapshot, &context, None);
    let marker = "required top-level keys.\n";
    let start = prompt.find(marker).expect("skeleton marker present") + marker.len();
    let rest = &prompt[start..];
    let end = rest.find("\n}\n").expect("skeleton closing brace present") + "\n}".len();
    let skeleton = &rest[..end];
    let value: Value = serde_json::from_str(skeleton).expect("skeleton parses as JSON");
    assert_eq!(
        value["schema_version"], "4",
        "prompt skeleton must demand schema_version 4"
    );
    // Every top-level key the strict native arm requires is present.
    for key in [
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
    ] {
        assert!(value.get(key).is_some(), "skeleton missing top-level {key}");
    }
}

// ---------------------------------------------------------------------
// Segmented (chunked) generation: prompt-aware fake + large fixture
// ---------------------------------------------------------------------

const BIG_LINES: usize = 300;

fn big_file_text(tag: &str) -> String {
    (1..=BIG_LINES)
        .map(|i| format!("{tag} line {i:04} {}", "x".repeat(64)))
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

fn seg_identity(prompt: &str, key: &str) -> String {
    if let Some(line) = prompt
        .lines()
        .find_map(|l| l.strip_prefix(&format!("{key}: ")))
    {
        return line.trim().to_owned();
    }
    prompt
        .split_whitespace()
        .find_map(|tok| tok.strip_prefix(&format!("{key}=")))
        .unwrap_or_default()
        .trim_matches(|c| c == ',' || c == '"')
        .to_owned()
}

fn seg_minimal_summary() -> Value {
    json!({
        "title": "Chunked fixture review",
        "prologue": {
            "motivation": null,
            "root_cause": null,
            "outcome": "Two large files were added.",
            "diagram": null,
            "key_changes": [{"summary": "New files", "description": "big_a.txt and big_b.txt are new."}],
            "focus_areas": [],
            "complexity": {"level": "medium", "reasoning": "Two large new files."}
        },
        "risk_context": "New files only; no credentials involved."
    })
}

fn seg_chunk_review(prompt: &str, file: &str) -> Value {
    let repo = seg_identity(prompt, "repository");
    let (owner, name) = repo.split_once('/').unwrap_or(("octo", "demo"));
    json!({
        "schema_version": "3",
        "review_id": seg_identity(prompt, "review_id"),
        "repository": {"owner": owner, "name": name, "id": 123},
        "pull_request": {"number": 42, "url": "https://example.invalid/octo/demo/pull/42"},
        "base_sha": seg_identity(prompt, "base_sha"),
        "head_sha": seg_identity(prompt, "head_sha"),
        "generated_at": seg_identity(prompt, "generated_at"),
        "summary": seg_minimal_summary(),
        "segments": [{
            "id": "seg-1", "title": "New file",
            "summary": "Impact first: this chunk adds one large file of new content.",
            "file_paths": [file],
            "hunk_refs": [{"file_path": file, "old_start": 0}],
            "key_changes": [{"content": "New content", "line_refs": [{"file_path": file, "side": "additions", "start_line": 1, "end_line": 1}]}],
            "risk": "low", "risk_reasons": ["new file"],
            "finding_ids": ["finding-1"], "clearance_note": null
        }],
        "files": [{"path": file, "status": "added", "additions": BIG_LINES, "deletions": 0}],
        "findings": [{
            "id": "finding-1", "severity": "info", "title": "New file added",
            "body": "A large new file was added in this chunk.",
            "file_path": file, "start_line": 1, "end_line": 1, "side": "RIGHT",
            "confidence": 0.5, "evidence": ["chunk prompt listed the file"]
        }],
        "quality": {"status": "full", "warnings": []}
    })
}

struct SegmentedFakeProvider {
    prompts: Arc<Mutex<Vec<String>>>,
    break_consolidation_once: bool,
}

impl SegmentedFakeProvider {
    fn new(break_consolidation_once: bool) -> Self {
        Self {
            prompts: Arc::new(Mutex::new(Vec::new())),
            break_consolidation_once,
        }
    }
    fn prompts(&self) -> Vec<String> {
        self.prompts.lock().expect("prompts lock").clone()
    }
}

#[async_trait]
impl ReviewProvider for SegmentedFakeProvider {
    fn id(&self) -> &'static str {
        PROVIDER_ID
    }

    async fn capabilities(&self) -> Result<ProviderCapabilities, ProviderError> {
        Ok(ProviderCapabilities {
            structured_output: true,
            streaming: false,
            max_context_tokens: None,
            max_output_tokens: None,
        })
    }

    async fn generate_review(
        &self,
        request: ReviewRequest,
    ) -> Result<ProviderResponse, ProviderError> {
        let prompt = request.prompt.clone();
        let seen = {
            let mut guard = self.prompts.lock().expect("prompts lock");
            guard.push(prompt.clone());
            guard.len()
        };
        let text = if prompt.contains("SEGMENTED BATCH") {
            if prompt.contains("big_a.txt") && !prompt.contains("big_b.txt") {
                seg_chunk_review(&prompt, "big_a.txt").to_string()
            } else if prompt.contains("big_b.txt") && !prompt.contains("big_a.txt") {
                seg_chunk_review(&prompt, "big_b.txt").to_string()
            } else {
                return Err(ProviderError::InvalidResponse {
                    reason: "chunk prompt must list exactly one big file".to_owned(),
                });
            }
        } else if prompt.starts_with("REPAIR:") {
            let repo = seg_identity(&prompt, "repository");
            let (owner, name) = repo.split_once('/').unwrap_or(("octo", "demo"));
            let mut both = seg_chunk_review(&prompt, "big_a.txt");
            let mut other = seg_chunk_review(&prompt, "big_b.txt");
            other["findings"][0]["id"] = json!("finding-2");
            other["segments"][0]["id"] = json!("seg-2");
            other["segments"][0]["finding_ids"] = json!(["finding-2"]);
            both["segments"] = json!([both["segments"][0].clone(), other["segments"][0].clone()]);
            both["findings"] = json!([both["findings"][0].clone(), other["findings"][0].clone()]);
            both["files"] = json!([both["files"][0].clone(), other["files"][0].clone()]);
            both["repository"] = json!({"owner": owner, "name": name, "id": 123});
            both.to_string()
        } else if prompt.contains("consolidating a chunked code review") {
            if self.break_consolidation_once && seen == 3 {
                // Missing title: final validation must fail, then repair fixes it.
                json!({"summary": {"prologue": {"outcome": "x"}}}).to_string()
            } else {
                json!({"summary": seg_minimal_summary()}).to_string()
            }
        } else {
            return Err(ProviderError::InvalidResponse {
                reason: "unexpected segmented-path prompt".to_owned(),
            });
        };
        Ok(ProviderResponse {
            text,
            provider_id: self.id().to_owned(),
            model_id: Some(request.model_id),
            duration: Duration::ZERO,
            token_usage: None,
            subprocess_exit: None,
            diagnostics: Vec::new(),
        })
    }
}

fn two_big_files_fixture() -> (TestRepo, String, String) {
    let repo = TestRepo::new("two-big-files");
    repo.write("keep.txt", b"keep\n");
    repo.commit_all("base");
    let base_sha = repo.rev_parse("main");
    repo.branch("feature/two-big");
    repo.write("big_a.txt", big_file_text("alpha").as_bytes());
    repo.write("big_b.txt", big_file_text("beta").as_bytes());
    repo.commit_all("add big files");
    let head_sha = repo.rev_parse("HEAD");
    (repo, base_sha, head_sha)
}

#[tokio::test]
async fn segmented_review_chunks_merges_and_consolidates() {
    let (repo, base_sha, head_sha) = two_big_files_fixture();
    let provider = SegmentedFakeProvider::new(false);
    let outcome = run_review(&provider, &input(repo.path(), &base_sha, &head_sha))
        .await
        .expect("segmented review validates");
    assert_eq!(outcome.review.files.len(), 2, "both files inventoried");
    assert_eq!(outcome.review.segments.len(), 2, "one segment per chunk");
    assert_eq!(outcome.review.findings.len(), 2, "one finding per chunk");
    let mut finding_ids: Vec<&str> = outcome
        .review
        .findings
        .iter()
        .map(|f| f.id.as_str())
        .collect();
    finding_ids.sort_unstable();
    finding_ids.dedup();
    assert_eq!(
        finding_ids.len(),
        2,
        "finding ids remapped unique: {finding_ids:?}"
    );
    let prompts = provider.prompts();
    assert_eq!(prompts.len(), 3, "2 chunks + 1 consolidation: {prompts:?}");
    assert!(
        prompts[0].contains("SEGMENTED BATCH 1 OF 2"),
        "batch 1 header"
    );
    assert!(
        prompts[1].contains("SEGMENTED BATCH 2 OF 2"),
        "batch 2 header"
    );
    assert!(
        prompts[2].contains("consolidating a chunked code review"),
        "consolidation prompt third"
    );
    assert!(
        prompts.iter().all(|p| !p.starts_with("REPAIR:")),
        "no repair on the happy path"
    );
}

#[tokio::test]
async fn segmented_review_repairs_invalid_consolidation_once() {
    let (repo, base_sha, head_sha) = two_big_files_fixture();
    let provider = SegmentedFakeProvider::new(true);
    let outcome = run_review(&provider, &input(repo.path(), &base_sha, &head_sha))
        .await
        .expect("bounded repair must recover a broken consolidation");
    assert_eq!(outcome.review.segments.len(), 2);
    let prompts = provider.prompts();
    assert_eq!(prompts.len(), 4, "2 chunks + consolidation + 1 repair");
    assert!(
        prompts[3].starts_with("REPAIR:"),
        "fourth call is the repair"
    );
    assert!(
        prompts[3].contains("VALIDATION ERROR:"),
        "repair prompt carries the validator error"
    );
}
