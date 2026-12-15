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
use openfox_diff::acquire;
use openfox_review::{
    OrchestrationInput, PromptContext, ReviewError, ReviewStatus, build_prompt, run_review,
};
use openfox_schema::{Feedback, FeedbackEntry, FeedbackKind, Severity, Target};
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
    }
}

/// Canned model JSON authored to the three-file fixture: one
/// finding inside the first a.txt hunk (RIGHT line 3), chapters
/// covering all three changed files.
fn canned_review(base_sha: &str, head_sha: &str) -> Value {
    json!({
        "schema_version": "1",
        "review_id": expected_review_id(base_sha, head_sha),
        "repository": {"owner": "octo", "name": "demo", "id": 123},
        "pull_request": {"number": 42, "url": "https://example.invalid/octo/demo/pull/42"},
        "base_sha": base_sha,
        "head_sha": head_sha,
        "generated_at": GENERATED_AT,
        "summary": {
            "title": "Fixture review",
            "prologue": "Three files changed across two areas.",
            "risk_context": "Text and binary edits; no credentials involved."
        },
        "chapters": [
            {
                "id": "chapter-1", "title": "Edited text", "summary": "a.txt edits",
                "file_paths": ["a.txt"], "risk": "low", "finding_ids": ["finding_001"]
            },
            {
                "id": "chapter-2", "title": "Added and binary", "summary": "new and binary files",
                "file_paths": ["added.txt", "binary.bin"], "risk": "low", "finding_ids": []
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
        ]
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
    assert!(!outcome.review.summary.prologue.trim().is_empty());
    assert!(!outcome.review.summary.risk_context.trim().is_empty());
    assert_eq!(outcome.snapshot.files.len(), 3);
    assert_eq!(outcome.review.files.len(), 3);

    let covered: std::collections::BTreeSet<&str> = outcome
        .review
        .chapters
        .iter()
        .flat_map(|chapter| chapter.file_paths.iter().map(String::as_str))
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
async fn qa_sanitizes_unknown_keys_and_rescues_chapter_files() {
    let (repo, base_sha, head_sha) = three_file_fixture();
    let mut value = canned_review(&base_sha, &head_sha);
    value["unexpected_top_level"] = json!("drop me");
    let chapter_one = value["chapters"][0]
        .as_object_mut()
        .expect("chapter object");
    chapter_one.remove("file_paths");
    chapter_one.insert("files".to_owned(), json!([{"path": "a.txt"}]));
    let chapter_two = value["chapters"][1]
        .as_object_mut()
        .expect("chapter object");
    chapter_two.remove("file_paths");
    chapter_two.insert("files".to_owned(), json!(["added.txt", "binary.bin"]));
    value["findings"][0]["unexpected_finding_key"] = json!(true);
    value["findings"][0]["severity"] = json!("error");
    let mut second_finding = value["findings"][0].clone();
    second_finding["id"] = json!("finding_002");
    second_finding["severity"] = json!("WARN");
    value["findings"]
        .as_array_mut()
        .expect("findings array")
        .push(second_finding);
    value["chapters"][0]["finding_ids"]
        .as_array_mut()
        .expect("finding_ids array")
        .push(json!("finding_002"));

    let provider = FakeProvider::responding(value.to_string());
    let input = input(repo.path(), "main", "feature/review-example");

    let outcome = run_review(&provider, &input)
        .await
        .expect("sanitized model output must pass strict parse");

    assert_eq!(
        outcome.review.chapters[0].file_paths,
        vec!["a.txt".to_owned()]
    );
    assert_eq!(
        outcome.review.chapters[1].file_paths,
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
    assert!(outcome.review.chapters.is_empty());
    assert!(outcome.review.findings.is_empty());
    assert!(outcome.review.files.is_empty());
    assert!(
        outcome.review.summary.prologue.contains("No changes"),
        "prologue: {}",
        outcome.review.summary.prologue
    );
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
        prompt.contains("\"schema_version\" must be \"1\""),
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
        schema_version: "1".to_owned(),
        review_id: review_id.clone(),
        repository_id: 123,
        pull_request_number: 42,
        head_sha: head_sha.clone(),
        feedback: vec![FeedbackEntry {
            id: "feedback_001".to_owned(),
            kind: FeedbackKind::GeneralComment,
            target: Target {
                file_path: "a.txt".to_owned(),
                finding_id: None,
                start_line: 3,
                end_line: 3,
            },
            body: "FEEDBACK_BODY_MARKER please check the edge case".to_owned(),
            created_at: GENERATED_AT.to_owned(),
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
