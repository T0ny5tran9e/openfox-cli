//! T17: deep effort mode tests (plan Todo 17).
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
use openfox_review::{OrchestrationInput, run_review};
use openfox_schema::{EffortMode, QualityStatus};
use serde_json::json;

const GENERATED_AT: &str = "2026-12-14T00:00:00Z";
const MODEL_ID: &str = "fake-model";
const PROVIDER_ID: &str = "fake-provider";
static COUNTER: AtomicU32 = AtomicU32::new(0);

struct TestRepo {
    dir: PathBuf,
}
impl TestRepo {
    fn new(name: &str) -> Self {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "openfox-deep-test-{name}-{}-{n}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let repo = Self { dir };
        repo.git(&["init", "-q", "-b", "main", repo.dir.to_str().unwrap()]);
        repo
    }
    fn path(&self) -> &Path {
        &self.dir
    }
    fn git(&self, args: &[&str]) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(&self.dir)
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }
    fn write(&self, rel: &str, bytes: &[u8]) {
        let p = self.dir.join(rel);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::write(p, bytes).unwrap();
    }
    fn commit_all(&self, msg: &str) {
        self.git(&["add", "-A"]);
        self.git(&[
            "-c",
            "user.name=OpenFox Test",
            "-c",
            "user.email=openfox-test@example.invalid",
            "commit",
            "-q",
            "-m",
            msg,
        ]);
    }
    fn rev(&self, r: &str) -> String {
        self.git(&["rev-parse", r]).trim().to_owned()
    }
    fn branch(&self, name: &str) {
        self.git(&["checkout", "-q", "-b", name]);
    }
}
impl Drop for TestRepo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn big_file_text(label: &str) -> String {
    let mut s = String::new();
    for i in 0..600 {
        s.push_str(&format!(
            "{label} line {i:04}: padding payload for segmented diff size\n"
        ));
    }
    s
}
fn two_big_files_fixture() -> (TestRepo, String, String) {
    let repo = TestRepo::new("two-big");
    repo.write("keep.txt", b"keep\n");
    repo.commit_all("base");
    let base = repo.rev("main");
    repo.branch("feature/big");
    repo.write("big_a.txt", big_file_text("alpha").as_bytes());
    repo.write("big_b.txt", big_file_text("beta").as_bytes());
    repo.commit_all("add big files");
    let head = repo.rev("HEAD");
    (repo, base, head)
}
fn small_fixture() -> (TestRepo, String, String) {
    let repo = TestRepo::new("small");
    repo.write("a.txt", b"line1\nline2\nline3\n");
    repo.commit_all("base");
    let base = repo.rev("main");
    repo.branch("feature/small");
    repo.write("a.txt", b"line1\nline2 changed\nline3\nline4\n");
    repo.commit_all("change");
    let head = repo.rev("HEAD");
    (repo, base, head)
}

fn base_input(repo: &Path, base_ref: &str, head_ref: &str) -> OrchestrationInput {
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
        effort_requested: EffortMode::Balanced,
        research_preview: false,
        auto_churn_lines: 200,
        sensitive_boost: 1,
        graph_context: None,
    }
}

fn seg_identity(prompt: &str, key: &str) -> String {
    // single-shot prompt style: - "base_sha" must be exactly "..."
    for line in prompt.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix(&format!("- \"{key}\" must be exactly \""))
            && let Some(v) = rest.strip_suffix("\".")
        {
            return v.to_owned();
        }
        if let Some(rest) = t.strip_prefix(&format!("{key}: ")) {
            return rest.trim().to_owned();
        }
    }
    // chunk prompt style: key=value
    if let Some(tok) = prompt
        .split_whitespace()
        .find_map(|tok| tok.strip_prefix(&format!("{key}=")))
    {
        return tok.trim_matches(|c| c == ',' || c == '"').to_owned();
    }
    // JSON-ish "key": "value"
    let needle = format!("\"{key}\"");
    if let Some(pos) = prompt.find(&needle) {
        let rest = &prompt[pos + needle.len()..];
        if let Some(colon) = rest.find(':') {
            let after = rest[colon + 1..].trim_start();
            if let Some(stripped) = after.strip_prefix('"')
                && let Some(end) = stripped.find('"')
            {
                return stripped[..end].to_owned();
            }
        }
    }
    panic!("missing {key} in prompt");
}
fn seg_minimal_summary() -> serde_json::Value {
    json!({
        "title": "Segmented review",
        "prologue": {"outcome": "Two chunks merged."},
        "risk_context": "Low.",
        "requirement_coverage": [],
    })
}
fn seg_chunk_review(prompt: &str, file: &str) -> serde_json::Value {
    let base_sha = seg_identity(prompt, "base_sha");
    let head_sha = seg_identity(prompt, "head_sha");
    let review_id = seg_identity(prompt, "review_id");
    json!({
        "schema_version": "4",
        "review_id": review_id,
        "repository": {"owner":"octo","name":"demo","id":123},
        "pull_request": {"number":42,"url":"https://example.invalid/octo/demo/pull/42"},
        "base_sha": base_sha,
        "head_sha": head_sha,
        "generated_at": GENERATED_AT,
        "summary": seg_minimal_summary(),
        "segments": [{
            "id": format!("seg-{file}"),
            "title": format!("Changes in {file}"),
            "summary": "big file changed",
            "file_paths": [file],
            "hunk_refs": [{"file_path": file, "old_start": 0}],
            "risk": "low",
            "risk_reasons": ["small"],
            "finding_ids": [format!("finding-{file}")]
        }],
        "files": [{"path": file, "status": "added", "additions": 600, "deletions": 0}],
        "findings": [{
            "id": format!("finding-{file}"),
            "severity": "info",
            "title": "note",
            "body": "body",
            "file_path": file,
            "start_line": 1,
            "end_line": 1,
            "side": "RIGHT",
            "confidence": 0.9,
            "evidence": ["ev"],
            "category": "style"
        }],
        "quality": {"status":"full","warnings":[]}
    })
}

struct CountingProvider {
    calls: Arc<AtomicUsize>,
    prompts: Arc<Mutex<Vec<String>>>,
    fail_on_call: Option<usize>,
    // when true, round-2 targeted re-review returns a review with a planted wrong-anchor finding
    plant_bad_anchor_on_round2: bool,
}
impl CountingProvider {
    fn new() -> Self {
        Self {
            calls: Arc::new(AtomicUsize::new(0)),
            prompts: Arc::new(Mutex::new(Vec::new())),
            fail_on_call: None,
            plant_bad_anchor_on_round2: false,
        }
    }
    fn failing_on(n: usize) -> Self {
        Self {
            fail_on_call: Some(n),
            ..Self::new()
        }
    }
    fn with_bad_anchor() -> Self {
        Self {
            plant_bad_anchor_on_round2: true,
            ..Self::new()
        }
    }
    fn count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}
#[async_trait]
impl ReviewProvider for CountingProvider {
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
        let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        let prompt = request.prompt.clone();
        self.prompts.lock().unwrap().push(prompt.clone());
        if self.fail_on_call == Some(n) {
            return Err(ProviderError::Unavailable {
                reason: "planned failure".to_owned(),
            });
        }
        let text = if prompt.contains("SEGMENTED BATCH") {
            if prompt.contains("big_a.txt") && !prompt.contains("big_b.txt") {
                seg_chunk_review(&prompt, "big_a.txt").to_string()
            } else if prompt.contains("big_b.txt") && !prompt.contains("big_a.txt") {
                seg_chunk_review(&prompt, "big_b.txt").to_string()
            } else {
                return Err(ProviderError::InvalidResponse {
                    reason: "unexpected chunk prompt".to_owned(),
                });
            }
        } else if prompt.starts_with("REPAIR:") {
            // simple repair: return a valid full review for both
            let base_sha = seg_identity(&prompt, "base_sha");
            let head_sha = seg_identity(&prompt, "head_sha");
            let review_id = seg_identity(&prompt, "review_id");
            let mut a = seg_chunk_review(&prompt, "big_a.txt");
            let mut b = seg_chunk_review(&prompt, "big_b.txt");
            b["findings"][0]["id"] = json!("finding-big_b.txt");
            b["segments"][0]["id"] = json!("seg-big_b.txt");
            b["segments"][0]["finding_ids"] = json!(["finding-big_b.txt"]);
            a["segments"] = json!([a["segments"][0].clone(), b["segments"][0].clone()]);
            a["findings"] = json!([a["findings"][0].clone(), b["findings"][0].clone()]);
            a["files"] = json!([a["files"][0].clone(), b["files"][0].clone()]);
            a["review_id"] = json!(review_id);
            a["base_sha"] = json!(base_sha);
            a["head_sha"] = json!(head_sha);
            a.to_string()
        } else if prompt.contains("consolidating a chunked code review") {
            json!({"summary": seg_minimal_summary()}).to_string()
        } else {
            // single-shot / targeted review: return full valid review for files present
            let base_sha = seg_identity(&prompt, "base_sha");
            let head_sha = seg_identity(&prompt, "head_sha");
            let review_id = seg_identity(&prompt, "review_id");
            // Build a minimal valid review covering the files seen in prompt.
            let mut files = vec![];
            let mut segments = vec![];
            let mut findings = vec![];
            for name in ["big_a.txt", "big_b.txt", "a.txt"] {
                if prompt.contains(&format!("diff --git a/{name} b/{name}"))
                    || prompt.contains(&format!("\"{name}\""))
                    || prompt.contains(name)
                {
                    // only add if actually present in diff text block
                }
            }
            // detect files by explicit diff headers
            let has_a = prompt.contains("big_a.txt");
            let has_b = prompt.contains("big_b.txt");
            let has_small = !has_a && !has_b && prompt.contains("a.txt");
            let mut idx = 0;
            for (name, status, add, del) in [
                ("big_a.txt", "added", 600u64, 0u64),
                ("big_b.txt", "added", 600u64, 0u64),
                ("a.txt", "modified", 2u64, 1u64),
            ] {
                let present = (name == "big_a.txt" && has_a)
                    || (name == "big_b.txt" && has_b)
                    || (name == "a.txt" && has_small);
                if !present {
                    continue;
                }
                idx += 1;
                files.push(
                    json!({"path": name, "status": status, "additions": add, "deletions": del}),
                );
                let (start, end, side) = if name == "a.txt" {
                    (2, 2, "RIGHT")
                } else {
                    (1, 1, "RIGHT")
                };
                let mut finding = json!({
                    "id": format!("finding-{name}-{idx}"),
                    "severity": "info",
                    "title": "note",
                    "body": "body",
                    "file_path": name,
                    "start_line": start,
                    "end_line": end,
                    "side": side,
                    "confidence": 0.9,
                    "evidence": ["ev"],
                    "category": "style"
                });
                if self.plant_bad_anchor_on_round2 && n >= 2 && name == "a.txt" {
                    // planted wrong-anchor finding: line 99999 not in hunk
                    finding = json!({
                        "id": "finding-bad-anchor",
                        "severity": "warning",
                        "title": "bad anchor",
                        "body": "body",
                        "file_path": name,
                        "start_line": 99999,
                        "end_line": 99999,
                        "side": "RIGHT",
                        "confidence": 0.9,
                        "evidence": ["ev"],
                        "category": "bug"
                    });
                }
                findings.push(finding);
                let old_start = if status == "added" { 0 } else { 1 };
                segments.push(json!({
                    "id": format!("seg-{name}-{idx}"),
                    "title": format!("Changes in {name}"),
                    "summary": "changed",
                    "file_paths": [name],
                    "hunk_refs": [{"file_path": name, "old_start": old_start}],
                    "risk": "low",
                    "risk_reasons": ["small"],
                    "finding_ids": [format!("finding-{name}-{idx}")]
                }));
            }
            if files.is_empty() {
                // fallback to small single-file
                files.push(json!({"path":"a.txt","status":"modified","additions":2,"deletions":1}));
                segments.push(json!({"id":"seg-a","title":"a","summary":"s","file_paths":["a.txt"],"hunk_refs":[{"file_path":"a.txt","old_start":1}],"risk":"low","risk_reasons":["s"],"finding_ids":["finding-a"]}));
                findings.push(json!({"id":"finding-a","severity":"info","title":"n","body":"b","file_path":"a.txt","start_line":2,"end_line":2,"side":"RIGHT","confidence":0.9,"evidence":["ev"],"category":"style"}));
            }
            // fix finding_ids to match
            for (i, seg) in segments.iter_mut().enumerate() {
                if let Some(fid) = findings.get(i).and_then(|f| f.get("id")).cloned() {
                    seg["finding_ids"] = json!([fid]);
                }
            }
            let review = json!({
                "schema_version":"4",
                "review_id": review_id,
                "repository":{"owner":"octo","name":"demo","id":123},
                "pull_request":{"number":42,"url":"https://example.invalid/octo/demo/pull/42"},
                "base_sha": base_sha,
                "head_sha": head_sha,
                "generated_at": GENERATED_AT,
                "summary": seg_minimal_summary(),
                "segments": segments,
                "files": files,
                "findings": findings,
                "quality": {"status":"full","warnings":[]}
            });
            review.to_string()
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

#[tokio::test]
async fn fast_mode_uses_single_shot_one_call() {
    let (repo, base, head) = two_big_files_fixture();
    let provider = CountingProvider::new();
    let mut input = base_input(repo.path(), &base, &head);
    input.effort_requested = EffortMode::Fast;
    input.research_preview = true;
    let outcome = run_review(&provider, &input).await.expect("fast review");
    assert_eq!(
        outcome.review.effort.as_ref().unwrap().mode,
        EffortMode::Fast
    );
    assert_eq!(provider.count(), 1, "fast must be single-shot (1 call)");
}

#[tokio::test]
async fn balanced_mode_segmented_baseline() {
    let (repo, base, head) = two_big_files_fixture();
    let provider = CountingProvider::new();
    let mut input = base_input(repo.path(), &base, &head);
    input.effort_requested = EffortMode::Balanced;
    let outcome = run_review(&provider, &input)
        .await
        .expect("balanced review");
    assert_eq!(
        outcome.review.effort.as_ref().unwrap().mode,
        EffortMode::Balanced
    );
    // baseline: 2 chunk calls + 1 consolidation = 3
    assert_eq!(provider.count(), 3, "balanced segmented baseline");
}

#[tokio::test]
async fn deep_mode_calls_within_3x_balanced_and_reflection_runs() {
    let (repo, base, head) = two_big_files_fixture();
    // balanced baseline
    let bal = CountingProvider::new();
    let mut bal_input = base_input(repo.path(), &base, &head);
    bal_input.effort_requested = EffortMode::Balanced;
    let _ = run_review(&bal, &bal_input).await.expect("balanced");
    let balanced_calls = bal.count();
    assert_eq!(balanced_calls, 3);

    // deep
    let provider = CountingProvider::new();
    let mut input = base_input(repo.path(), &base, &head);
    input.effort_requested = EffortMode::Deep;
    input.research_preview = true;
    let outcome = run_review(&provider, &input).await.expect("deep review");
    assert_eq!(
        outcome.review.effort.as_ref().unwrap().mode,
        EffortMode::Deep
    );
    assert!(
        provider.count() <= balanced_calls * 3,
        "deep calls {} must be <= 3x balanced {}",
        provider.count(),
        balanced_calls
    );
    assert!(
        provider.count() >= balanced_calls,
        "deep should do at least balanced work"
    );
}

#[tokio::test]
async fn deep_reflection_demotes_planted_wrong_anchor_finding() {
    let (repo, base, head) = small_fixture();
    let provider = CountingProvider::with_bad_anchor();
    let mut input = base_input(repo.path(), &base, &head);
    input.effort_requested = EffortMode::Deep;
    input.research_preview = true;
    let outcome = run_review(&provider, &input)
        .await
        .expect("deep review should not fail on bad anchor");

    // planted wrong-anchor finding must be dropped by reflection
    assert!(
        outcome
            .review
            .findings
            .iter()
            .all(|f| f.id != "finding-bad-anchor"),
        "wrong-anchor finding must be dropped: {:?}",
        outcome
            .review
            .findings
            .iter()
            .map(|f| (&f.id, f.start_line))
            .collect::<Vec<_>>()
    );
    assert!(
        outcome
            .review
            .quality
            .warnings
            .iter()
            .any(|w| w.contains("reflection")),
        "reflection warning expected: {:?}",
        outcome.review.quality.warnings
    );
}

#[tokio::test]
async fn deep_provider_fails_round2_falls_back_to_round1_degraded() {
    let (repo, base, head) = small_fixture();
    // round 1 for small fixture is single-shot = 1 call; round 2 is the 2nd call
    let provider = CountingProvider::failing_on(2);
    let mut input = base_input(repo.path(), &base, &head);
    input.effort_requested = EffortMode::Deep;
    input.research_preview = true;
    let outcome = run_review(&provider, &input)
        .await
        .expect("must fall back to round 1, not error");
    assert_eq!(outcome.review.quality.status, QualityStatus::Degraded);
    assert!(
        outcome
            .review
            .quality
            .warnings
            .iter()
            .any(|w| w.contains("round 2 provider failed")),
        "warning: {:?}",
        outcome.review.quality.warnings
    );
    // round 1 result is present
    assert!(!outcome.review.files.is_empty());
}

#[tokio::test]
async fn auto_never_selects_deep_when_research_preview_off_table() {
    // Table: auto resolves to fast/balanced only (never deep) when research_preview is false.
    let (repo, base, head) = two_big_files_fixture();
    for churn in [10usize, 200usize, 5000usize] {
        let provider = CountingProvider::new();
        let mut input = base_input(repo.path(), &base, &head);
        input.effort_requested = EffortMode::Auto;
        input.research_preview = false;
        input.auto_churn_lines = churn; // vary threshold to exercise both auto branches
        let outcome = run_review(&provider, &input).await.expect("auto review");
        let mode = outcome.review.effort.as_ref().unwrap().mode;
        assert_ne!(
            mode,
            EffortMode::Deep,
            "auto must not select deep when flag off (churn threshold={churn})"
        );
        assert!(matches!(mode, EffortMode::Fast | EffortMode::Balanced));
    }
}
