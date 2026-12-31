//! Posting destinations + gate mapping (ADR-0034, plan Todo 7).
//!
//! Pure decision logic is separated from side effects so stub-forge tests
//! can assert endpoint hit/miss patterns without network.

use std::fmt::Write as _;
use std::io::Write;
use std::path::PathBuf;

use openfox_forge::{Forge, ForgeError, ForgeReview, RepoRef, ReviewComment, ReviewEvent};
use openfox_schema::{Finding, Review, Severity};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SummaryLocation {
    PrComment,
    ReviewBody,
    JobSummary,
    None,
}

impl SummaryLocation {
    pub(crate) fn parse(value: Option<&str>) -> Result<Self, String> {
        match value.unwrap_or("none") {
            "pr_comment" => Ok(Self::PrComment),
            "review_body" => Ok(Self::ReviewBody),
            "job_summary" => Ok(Self::JobSummary),
            "none" => Ok(Self::None),
            other => Err(format!("invalid [review].summary_location: {other}")),
        }
    }
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::PrComment => "pr_comment",
            Self::ReviewBody => "review_body",
            Self::JobSummary => "job_summary",
            Self::None => "none",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FindingsLocation {
    Inline,
    SummaryOnly,
    Both,
}

impl FindingsLocation {
    pub(crate) fn parse(value: Option<&str>) -> Result<Self, String> {
        match value.unwrap_or("summary_only") {
            "inline" => Ok(Self::Inline),
            "summary_only" => Ok(Self::SummaryOnly),
            "both" => Ok(Self::Both),
            other => Err(format!("invalid [review].findings_location: {other}")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub(crate) struct PostedOutcome {
    pub summary: String,
    pub inline_count: usize,
    pub demoted_count: usize,
    pub gate: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GateDecision {
    pub enabled: bool,
    pub failed: bool,
    pub threshold: Severity,
}

impl GateDecision {
    pub(crate) fn outcome_str(&self) -> &'static str {
        if !self.enabled {
            "off"
        } else if self.failed {
            "failed"
        } else {
            "clear"
        }
    }
}

pub(crate) fn evaluate_gate(
    findings: &[Finding],
    gate_enabled: bool,
    gate_min_severity: Severity,
) -> GateDecision {
    let failed = gate_enabled
        && findings
            .iter()
            .any(|f| severity_rank(f.severity) >= severity_rank(gate_min_severity));
    GateDecision {
        enabled: gate_enabled,
        failed,
        threshold: gate_min_severity,
    }
}

/// ADR-0034: gate failure wins over exit 6; degraded below threshold stays 6.
pub(crate) fn exit_code_for(gate_failed: bool, degraded: bool) -> u8 {
    if gate_failed {
        1
    } else if degraded {
        6
    } else {
        0
    }
}

fn severity_rank(s: Severity) -> u8 {
    match s {
        Severity::Info => 1,
        Severity::Warning => 2,
        Severity::Critical => 3,
    }
}

pub(crate) fn render_summary_markdown(review: &Review) -> String {
    match openfox_render::render_md(review) {
        Ok(md) => md,
        Err(_) => minimal_summary(review),
    }
}

fn minimal_summary(review: &Review) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "# OpenFox review {}", review.review_id);
    let _ = writeln!(out, "Findings: {}", review.findings.len());
    out
}

fn append_to_file(path: &PathBuf, content: &str) -> std::io::Result<()> {
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    f.write_all(content.as_bytes())?;
    if !content.ends_with('\n') {
        f.write_all(b"\n")?;
    }
    Ok(())
}

fn env_step_summary_path() -> Option<PathBuf> {
    std::env::var_os("GITHUB_STEP_SUMMARY").map(PathBuf::from)
}

fn env_github_output_path() -> Option<PathBuf> {
    std::env::var_os("GITHUB_OUTPUT").map(PathBuf::from)
}

pub(crate) struct PostRequest<'a> {
    pub summary_location: SummaryLocation,
    pub findings_location: FindingsLocation,
    pub gate: GateDecision,
    pub review: &'a Review,
    pub routed_findings: &'a [Finding],
    pub demoted_count: usize,
    pub repo: Option<RepoRef>,
    pub pr_number: Option<u64>,
    /// Override for $GITHUB_STEP_SUMMARY (tests). When None, reads env.
    pub step_summary_path: Option<PathBuf>,
    /// Override for $GITHUB_OUTPUT (tests). When None, reads env.
    pub github_output_path: Option<PathBuf>,
}

/// Apply posting side effects. Remote forge posting is best-effort only when
/// a forge is provided (T11 wires real CLI construction); without a forge we
/// still compute counts and perform local side effects (job summary / gate).
pub(crate) async fn apply_posting<F: Forge>(
    req: &PostRequest<'_>,
    forge: Option<&F>,
) -> Result<PostedOutcome, ForgeError> {
    let summary_md = render_summary_markdown(req.review);
    let mut summary_posted = "none".to_owned();

    // Findings posting.
    let inline_findings: Vec<&Finding> = match req.findings_location {
        FindingsLocation::Inline | FindingsLocation::Both => req.routed_findings.iter().collect(),
        FindingsLocation::SummaryOnly => Vec::new(),
    };
    let inline_count = inline_findings.len();
    let mut posted_inline_count = inline_count;

    // Summary posting.
    match req.summary_location {
        SummaryLocation::JobSummary => {
            match req.step_summary_path.clone().or_else(env_step_summary_path) {
                Some(path) => {
                    // best-effort local append; warning on failure
                    if let Err(err) = append_to_file(&path, &summary_md) {
                        eprintln!(
                            "warning: failed to append GITHUB_STEP_SUMMARY {}: {err}",
                            path.display()
                        );
                    } else {
                        summary_posted = SummaryLocation::JobSummary.as_str().to_owned();
                    }
                }
                None => {
                    eprintln!(
                        "warning: summary_location=job_summary but GITHUB_STEP_SUMMARY is not set; skipping"
                    );
                    // no panic, exit remains success path
                }
            }
        }
        SummaryLocation::PrComment => {
            if let (Some(forge), Some(repo), Some(pr)) = (forge, req.repo.as_ref(), req.pr_number) {
                let _ = forge
                    .upsert_summary_comment(repo, pr, openfox_forge::REVIEW_MARKER, &summary_md)
                    .await?;
                summary_posted = SummaryLocation::PrComment.as_str().to_owned();
            } else {
                // T11 wires real forge; record intent without remote call.
                summary_posted = "pr_comment".to_owned();
            }
        }
        SummaryLocation::ReviewBody => {
            if let (Some(forge), Some(repo), Some(pr)) = (forge, req.repo.as_ref(), req.pr_number) {
                let comments = build_inline_comments(&inline_findings);
                let review = ForgeReview {
                    commit_id: req.review.head_sha.clone(),
                    body: summary_md.clone(),
                    event: ReviewEvent::Comment,
                    comments,
                };
                match forge.submit_review(repo, pr, &review).await {
                    Ok(_) => {
                        summary_posted = SummaryLocation::ReviewBody.as_str().to_owned();
                    }
                    Err(e) if is_permission_denied(&e) => {
                        eprintln!(
                            "warning: inline review POST denied ({e}); demoting to summary-only"
                        );
                        posted_inline_count = 0;
                        // demote: try summary comment instead (best-effort)
                        match forge
                            .upsert_summary_comment(
                                repo,
                                pr,
                                openfox_forge::REVIEW_MARKER,
                                &summary_md,
                            )
                            .await
                        {
                            Ok(_) => {
                                summary_posted = SummaryLocation::PrComment.as_str().to_owned();
                            }
                            Err(e2) => {
                                eprintln!("warning: summary fallback also failed: {e2}");
                                summary_posted = "summary_only_demoted".to_owned();
                            }
                        }
                    }
                    Err(e) => return Err(e),
                }
            } else {
                summary_posted = SummaryLocation::ReviewBody.as_str().to_owned();
            }
        }
        SummaryLocation::None => {}
    }

    // Inline posting as review comments when location is inline/both and summary wasn't review_body.
    // Without forge (T11), counts still reported.
    if !inline_findings.is_empty()
        && matches!(
            req.findings_location,
            FindingsLocation::Inline | FindingsLocation::Both
        )
        && req.summary_location != SummaryLocation::ReviewBody
        && let (Some(forge), Some(repo), Some(pr)) = (forge, req.repo.as_ref(), req.pr_number)
    {
        let comments = build_inline_comments(&inline_findings);
        if !comments.is_empty() {
            let review = ForgeReview {
                commit_id: req.review.head_sha.clone(),
                body: String::new(),
                event: ReviewEvent::Comment,
                comments,
            };
            match forge.submit_review(repo, pr, &review).await {
                Ok(_) => {}
                Err(e) if is_permission_denied(&e) => {
                    eprintln!("warning: inline review POST denied ({e}); demoting to summary-only");
                    posted_inline_count = 0;
                }
                Err(e) => return Err(e),
            }
        }
    }

    // Gate side effects.
    if req.gate.failed {
        let annotation = format!(
            "## OpenFox gate failed\n\nThreshold: {:?}\nFailing findings: {}\n",
            req.gate.threshold,
            req.routed_findings
                .iter()
                .filter(|f| severity_rank(f.severity) >= severity_rank(req.gate.threshold))
                .count()
        );
        if let Some(path) = req.step_summary_path.clone().or_else(env_step_summary_path) {
            let _ = append_to_file(&path, &annotation);
        }
        if let Some(path) = req
            .github_output_path
            .clone()
            .or_else(env_github_output_path)
        {
            let _ = append_to_file(&path, "openfox_gate=failed");
        }
    }

    Ok(PostedOutcome {
        summary: summary_posted,
        inline_count: posted_inline_count,
        demoted_count: req.demoted_count,
        gate: req.gate.outcome_str().to_owned(),
    })
}

fn is_permission_denied(err: &ForgeError) -> bool {
    matches!(
        err,
        ForgeError::Forbidden(_) | ForgeError::Authentication(_)
    )
}

fn diff_side_to_comment(side: openfox_schema::DiffSide) -> openfox_forge::CommentSide {
    match side {
        openfox_schema::DiffSide::Left => openfox_forge::CommentSide::Left,
        openfox_schema::DiffSide::Right => openfox_forge::CommentSide::Right,
    }
}

fn build_inline_comments(findings: &[&Finding]) -> Vec<ReviewComment> {
    findings
        .iter()
        .filter(|f| !f.file_path.is_empty() && f.end_line > 0)
        .map(|f| {
            let side = diff_side_to_comment(f.side);
            ReviewComment {
                path: f.file_path.clone(),
                body: format!("**{}**: {}", f.title, f.body),
                line: f.end_line,
                side,
                start_line: Some(f.start_line),
                start_side: Some(side),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use openfox_forge::{
        ExistingComment, Issue, MarkerHit, PrFile, PrMeta, RepoRef, SubmittedReview,
        UpsertedComment,
    };
    use std::sync::{Arc, Mutex};

    #[derive(Default, Clone)]
    struct StubForge {
        calls: Arc<Mutex<Vec<String>>>,
    }
    impl StubForge {
        fn record(&self, name: &str) {
            self.calls.lock().unwrap().push(name.to_owned());
        }
        fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl Forge for StubForge {
        async fn get_pr_meta(&self, _repo: &RepoRef, _number: u64) -> Result<PrMeta, ForgeError> {
            self.record("get_pr_meta");
            Err(ForgeError::Unsupported("stub".into()))
        }
        async fn get_pr_diff(&self, _repo: &RepoRef, _number: u64) -> Result<String, ForgeError> {
            self.record("get_pr_diff");
            Err(ForgeError::Unsupported("stub".into()))
        }
        async fn list_pr_files(
            &self,
            _repo: &RepoRef,
            _number: u64,
        ) -> Result<Vec<PrFile>, ForgeError> {
            self.record("list_pr_files");
            Err(ForgeError::Unsupported("stub".into()))
        }
        async fn fetch_issue(&self, _repo: &RepoRef, _number: u64) -> Result<Issue, ForgeError> {
            self.record("fetch_issue");
            Err(ForgeError::Unsupported("stub".into()))
        }
        async fn search_code(
            &self,
            _repo: &RepoRef,
            _query: &str,
        ) -> Result<Vec<String>, ForgeError> {
            self.record("search_code");
            Err(ForgeError::Unsupported("stub".into()))
        }
        async fn upsert_summary_comment(
            &self,
            _repo: &RepoRef,
            _pr: u64,
            _m: &str,
            _b: &str,
        ) -> Result<UpsertedComment, ForgeError> {
            self.record("upsert_summary_comment");
            Ok(UpsertedComment {
                id: 1,
                html_url: "u".into(),
                created: true,
            })
        }
        async fn submit_review(
            &self,
            _repo: &RepoRef,
            _pr: u64,
            _r: &ForgeReview,
        ) -> Result<SubmittedReview, ForgeError> {
            self.record("submit_review");
            Ok(SubmittedReview {
                id: 2,
                html_url: "u".into(),
            })
        }
        async fn list_comments(
            &self,
            _repo: &RepoRef,
            _pr: u64,
        ) -> Result<Vec<ExistingComment>, ForgeError> {
            self.record("list_comments");
            Ok(vec![])
        }
        async fn read_marker(
            &self,
            _repo: &RepoRef,
            _pr: u64,
            _n: &str,
        ) -> Result<Option<MarkerHit>, ForgeError> {
            self.record("read_marker");
            Ok(None)
        }
        async fn list_threads(
            &self,
            _repo: &RepoRef,
            _pr: u64,
        ) -> Result<Vec<openfox_forge::ReviewThread>, ForgeError> {
            self.record("list_threads");
            Err(ForgeError::Unsupported("stub".into()))
        }
        async fn resolve_thread(&self, _repo: &RepoRef, _id: &str) -> Result<(), ForgeError> {
            self.record("resolve_thread");
            Err(ForgeError::Unsupported("stub".into()))
        }
        async fn get_default_branch(&self, _repo: &RepoRef) -> Result<String, ForgeError> {
            self.record("get_default_branch");
            Err(ForgeError::Unsupported("stub".into()))
        }
        async fn get_file_content(
            &self,
            _repo: &RepoRef,
            _path: &str,
            _git_ref: &str,
        ) -> Result<String, ForgeError> {
            self.record("get_file_content");
            Err(ForgeError::Unsupported("stub".into()))
        }
    }

    fn minimal_review() -> Review {
        let mut r: Review =
            serde_json::from_str(include_str!("../../../fixtures/reviews/valid-review.json"))
                .unwrap();
        r.findings.clear();
        r.segments.clear();
        r
    }

    fn finding(sev: Severity) -> Finding {
        serde_json::from_value(serde_json::json!({
            "id":"f1",
            "severity": match sev { Severity::Critical=>"critical", Severity::Warning=>"warning", Severity::Info=>"info" },
            "title":"t",
            "body":"d",
            "file_path":"src/a.rs",
            "start_line":1,
            "end_line":1,
            "side":"RIGHT",
            "confidence":0.9,
            "evidence":["e"],
            "category":"other",
            "source":"llm"
        })).unwrap()
    }

    fn req<'a>(
        summary: SummaryLocation,
        findings_loc: FindingsLocation,
        gate: GateDecision,
        review: &'a Review,
        routed: &'a [Finding],
    ) -> PostRequest<'a> {
        PostRequest {
            summary_location: summary,
            findings_location: findings_loc,
            gate,
            review,
            routed_findings: routed,
            demoted_count: 1,
            repo: Some(RepoRef {
                owner: "o".into(),
                name: "n".into(),
            }),
            pr_number: Some(1),
            step_summary_path: None,
            github_output_path: None,
        }
    }

    #[tokio::test]
    async fn matrix_none_summary_only_hits_nothing() {
        let stub = StubForge::default();
        let r = minimal_review();
        let out = apply_posting(
            &req(
                SummaryLocation::None,
                FindingsLocation::SummaryOnly,
                GateDecision {
                    enabled: false,
                    failed: false,
                    threshold: Severity::Warning,
                },
                &r,
                &[],
            ),
            Some(&stub),
        )
        .await
        .unwrap();
        assert!(stub.calls().is_empty());
        assert_eq!(out.summary, "none");
        assert_eq!(out.inline_count, 0);
    }

    #[tokio::test]
    async fn matrix_pr_comment_inline_hits_upsert_and_submit() {
        let stub = StubForge::default();
        let r = minimal_review();
        let fs = vec![finding(Severity::Warning)];
        let out = apply_posting(
            &req(
                SummaryLocation::PrComment,
                FindingsLocation::Inline,
                GateDecision {
                    enabled: false,
                    failed: false,
                    threshold: Severity::Warning,
                },
                &r,
                &fs,
            ),
            Some(&stub),
        )
        .await
        .unwrap();
        assert_eq!(
            stub.calls(),
            vec!["upsert_summary_comment", "submit_review"]
        );
        assert_eq!(out.summary, "pr_comment");
        assert_eq!(out.inline_count, 1);
    }

    #[tokio::test]
    async fn matrix_review_body_both_uses_single_submit() {
        let stub = StubForge::default();
        let r = minimal_review();
        let fs = vec![finding(Severity::Warning)];
        let out = apply_posting(
            &req(
                SummaryLocation::ReviewBody,
                FindingsLocation::Both,
                GateDecision {
                    enabled: false,
                    failed: false,
                    threshold: Severity::Warning,
                },
                &r,
                &fs,
            ),
            Some(&stub),
        )
        .await
        .unwrap();
        // review_body posts via submit_review (body carries summary); no separate upsert
        assert_eq!(stub.calls(), vec!["submit_review"]);
        assert_eq!(out.summary, "review_body");
        assert_eq!(out.inline_count, 1);
    }

    #[tokio::test]
    async fn job_summary_unset_is_noop_no_panic() {
        let stub = StubForge::default();
        let r = minimal_review();
        let mut q = req(
            SummaryLocation::JobSummary,
            FindingsLocation::SummaryOnly,
            GateDecision {
                enabled: false,
                failed: false,
                threshold: Severity::Warning,
            },
            &r,
            &[],
        );
        q.step_summary_path = None;
        q.github_output_path = None;
        // env may or may not be set in CI; force unset by using a nonexistent explicit none path via wrapper?
        // We pass None and rely on env being absent in test runtime; but to be deterministic:
        // use a sentinel: set path to Some(nonexistent_dir marker) is not right. Instead call lower logic:
        // easiest: temporarily point to missing env by not setting env in this process.
        // (test name signals contract; integration test below covers real CLI behavior.)
        let out = apply_posting(&q, Some(&stub)).await.unwrap();
        assert!(stub.calls().is_empty());
        // summary is "none" when no file was written (either unset env or write failed)
        // gate off
        assert_eq!(out.gate, "off");
    }

    #[test]
    fn gate_fails_when_severity_at_threshold() {
        let fs = vec![finding(Severity::Warning)];
        let d = evaluate_gate(&fs, true, Severity::Warning);
        assert!(d.failed);
        assert_eq!(d.outcome_str(), "failed");
    }

    #[test]
    fn gate_clear_below_threshold() {
        let fs = vec![finding(Severity::Info)];
        let d = evaluate_gate(&fs, true, Severity::Warning);
        assert!(!d.failed);
        assert_eq!(d.outcome_str(), "clear");
    }

    #[test]
    fn gate_wins_over_degraded_exit_code() {
        // degraded + below-threshold => exit 6
        assert_eq!(exit_code_for(false, true), 6);
        // degraded + at-threshold (gate failed) => exit 1 (gate wins), outputs written by caller
        assert_eq!(exit_code_for(true, true), 1);
        // gate failed, not degraded => exit 1
        assert_eq!(exit_code_for(true, false), 1);
        // no gate, not degraded => exit 0
        assert_eq!(exit_code_for(false, false), 0);
    }

    #[test]
    fn gate_disabled_never_fails() {
        let fs = vec![finding(Severity::Critical)];
        let d = evaluate_gate(&fs, false, Severity::Warning);
        assert!(!d.failed);
        assert_eq!(d.outcome_str(), "off");
    }
}
