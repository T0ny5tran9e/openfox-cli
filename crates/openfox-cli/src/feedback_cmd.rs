//! Real `feedback validate` / `feedback inspect` (Todo 22; spec
//! §12.1 feedback.yml responsibilities, §14.2 exits 4/8).
//!
//! Validation modes (exactly one per invocation):
//! - schema-only: parse + `Feedback::validate` (exit 4 on failure).
//! - expected-generation: all four `--expected-*`/`--repository-id`/
//!   `--pull-request-number` flags, checked via
//!   `openfox_feedback::validate_feedback` (exit 4 schema, exit 8 stale).
// allow: SIZE_OK — validate/inspect/submit share this one CLI module by task file scope
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use openfox_feedback::{
    ExpectedGeneration, FeedbackError, LedgerBinding, SubmissionLedger, SubmissionRecord,
    SubmissionStatus, entry_fingerprint, marker_for,
};
use openfox_github::{GithubClient, GithubError, PullRequestCommentRequest};
use openfox_schema::{DiffSide, Feedback, FeedbackEntry, FeedbackKind};

use crate::CmdOutcome;
use crate::error::CliError;

#[derive(Debug, Clone, clap::Args)]
pub(crate) struct FeedbackCheckArgs {
    /// Path to a feedback JSON document.
    #[arg(long)]
    pub(crate) input: PathBuf,
    /// Expected current review_id (requires all expected-* flags).
    #[arg(long)]
    pub(crate) expected_review_id: Option<String>,
    /// Expected PR head SHA (requires all expected-* flags).
    #[arg(long)]
    pub(crate) expected_head_sha: Option<String>,
    /// Expected immutable GitHub repository ID.
    #[arg(long)]
    pub(crate) repository_id: Option<u64>,
    /// Expected pull-request number.
    #[arg(long)]
    pub(crate) pull_request_number: Option<u64>,
}

struct Checked {
    feedback: Feedback,
    generation: Option<u64>,
    next_generation: Option<u64>,
}

fn map_feedback_error(err: FeedbackError) -> CliError {
    match err.exit_code() {
        4 => CliError::SchemaClass(err.to_string()),
        8 => CliError::StaleSha(err.to_string()),
        _ => CliError::General(err.to_string()),
    }
}

async fn load_and_validate(args: &FeedbackCheckArgs) -> Result<Checked, CliError> {
    let has_expected = args.expected_review_id.is_some()
        || args.expected_head_sha.is_some()
        || args.repository_id.is_some()
        || args.pull_request_number.is_some();
    let text = fs::read_to_string(&args.input).map_err(|err| CliError::InputUnreadable {
        path: args.input.clone(),
        reason: err.to_string(),
    })?;
    let feedback = Feedback::parse(&text)?;
    if has_expected {
        let (Some(review_id), Some(head_sha), Some(repository_id), Some(pr_number)) = (
            &args.expected_review_id,
            &args.expected_head_sha,
            args.repository_id,
            args.pull_request_number,
        ) else {
            return Err(CliError::InvalidArgs(
                "expected-generation validation requires all of --expected-review-id, \
                 --expected-head-sha, --repository-id, --pull-request-number"
                    .to_owned(),
            ));
        };
        openfox_feedback::validate_feedback(
            &feedback,
            &ExpectedGeneration {
                review_id: review_id.clone(),
                head_sha: head_sha.clone(),
                repository_id,
                pull_request_number: pr_number,
            },
        )
        .map_err(map_feedback_error)?;
    } else {
        feedback
            .validate()
            .map_err(|err| CliError::SchemaClass(err.to_string()))?;
    }
    Ok(Checked {
        feedback,
        generation: None,
        next_generation: None,
    })
}

pub(crate) async fn run_feedback_validate(
    args: &FeedbackCheckArgs,
) -> Result<CmdOutcome, CliError> {
    let checked = load_and_validate(args).await?;
    let f = &checked.feedback;
    let side_less_inline_ids: Vec<&str> = f
        .feedback
        .iter()
        .filter(|entry| {
            matches!(
                entry.kind,
                FeedbackKind::FindingComment
                    | FeedbackKind::TextAnnotation
                    | FeedbackKind::ElementAnnotation
                    | FeedbackKind::LineComment
            ) && entry.target.side.is_none()
        })
        .map(|entry| entry.id.as_str())
        .collect();
    let mut human = format!(
        "valid feedback: review_id={} head_sha={} entries={} generation={} next_generation={}",
        f.review_id,
        f.head_sha,
        f.feedback.len(),
        checked
            .generation
            .map_or("schema-only".to_owned(), |g| g.to_string()),
        checked
            .next_generation
            .map_or("schema-only".to_owned(), |g| g.to_string()),
    );
    if !side_less_inline_ids.is_empty() {
        human.push_str(&format!(
            "\nwarning: {} inline entries without side will fail submission (missing_side): {}",
            side_less_inline_ids.len(),
            side_less_inline_ids.join(", ")
        ));
    }
    Ok(CmdOutcome {
        human,
        json: serde_json::json!({
            "status": "ok", "code": 0, "error": "success",
            "message": "valid feedback",
            "review_id": f.review_id,
            "head_sha": f.head_sha,
            "repository_id": f.repository_id,
            "pull_request_number": f.pull_request_number,
            "entries": f.feedback.len(),
            "generation": checked.generation,
            "next_generation": checked.next_generation,
            "side_less_inline_ids": side_less_inline_ids,
        })
        .to_string(),
        exit_code: 0,
    })
}

pub(crate) async fn run_feedback_inspect(args: &FeedbackCheckArgs) -> Result<CmdOutcome, CliError> {
    let checked = load_and_validate(args).await?;
    let f = &checked.feedback;
    let mut by_file: BTreeMap<&str, usize> = BTreeMap::new();
    for entry in &f.feedback {
        *by_file.entry(entry.target.file_path.as_str()).or_default() += 1;
    }
    let mut human = format!(
        "feedback review_id={} head_sha={} entries={}\n",
        f.review_id,
        f.head_sha,
        f.feedback.len()
    );
    for (path, count) in &by_file {
        human.push_str(&format!("{path}: {count}\n"));
    }
    Ok(CmdOutcome {
        human,
        json: serde_json::json!({
            "status": "ok", "code": 0, "error": "success",
            "message": "valid feedback",
            "review_id": f.review_id,
            "head_sha": f.head_sha,
            "repository_id": f.repository_id,
            "pull_request_number": f.pull_request_number,
            "entries": f.feedback.len(),
            "generation": checked.generation,
            "next_generation": checked.next_generation,
            "files": by_file.iter().map(|(p, c)| serde_json::json!({"file_path": p, "entries": c})).collect::<Vec<_>>(),
        })
        .to_string(),
        exit_code: 0,
    })
}

/// Arguments for `feedback submit` (docs/feedback-phase1-plan.md §CLI submit).
#[derive(Debug, Clone, clap::Args)]
pub(crate) struct FeedbackSubmitArgs {
    /// Path to a feedback JSON document.
    pub(crate) input: PathBuf,
    /// Repository as owner/name (required: the document carries only the
    /// numeric repository id).
    #[arg(long)]
    pub(crate) repo: String,
    /// Pull-request number (default: document value; mismatch is stale).
    #[arg(long)]
    pub(crate) pr: Option<u64>,
    /// Expected current review_id (default: document value, unverified).
    #[arg(long)]
    pub(crate) expected_review_id: Option<String>,
    /// GitHub API base URL (loopback stubs in tests).
    #[arg(long, default_value = "https://api.github.com")]
    pub(crate) github_base_url: String,
    /// Submission ledger path. Default: `<input>.openfox-ledger.json`.
    #[arg(long)]
    pub(crate) ledger: Option<PathBuf>,
    /// Minimum seconds between mutative GitHub calls.
    #[arg(long, default_value_t = 1)]
    pub(crate) min_interval_secs: u64,
    /// Fall back to a general issue comment when an inline anchor is invalid.
    #[arg(long)]
    pub(crate) fallback_general: bool,
    /// Report what would be posted without posting or writing the ledger.
    #[arg(long)]
    pub(crate) dry_run: bool,
}

/// One per-item submit result, rendered human + JSON.
struct ItemResult {
    id: String,
    kind: &'static str,
    status: &'static str,
    detail: Option<String>,
    github_id: Option<u64>,
    html_url: Option<String>,
}

impl ItemResult {
    fn new(id: &str, kind: &'static str, status: &'static str) -> Self {
        Self {
            id: id.to_owned(),
            kind,
            status,
            detail: None,
            github_id: None,
            html_url: None,
        }
    }
}

fn kind_name(kind: FeedbackKind) -> &'static str {
    match kind {
        FeedbackKind::GeneralComment => "general_comment",
        FeedbackKind::FindingComment => "finding_comment",
        FeedbackKind::TextAnnotation => "text_annotation",
        FeedbackKind::ElementAnnotation => "element_annotation",
        FeedbackKind::RequestClarification => "request_clarification",
        FeedbackKind::DismissFinding => "dismiss_finding",
        FeedbackKind::LineComment => "line_comment",
    }
}

fn is_general_kind(kind: FeedbackKind) -> bool {
    matches!(
        kind,
        FeedbackKind::GeneralComment
            | FeedbackKind::RequestClarification
            | FeedbackKind::DismissFinding
    )
}

fn side_of(entry: &FeedbackEntry) -> Option<DiffSide> {
    entry.target.side
}

fn side_str(side: DiffSide) -> &'static str {
    match side {
        DiffSide::Left => "LEFT",
        DiffSide::Right => "RIGHT",
    }
}

/// Why an inline anchor cannot be posted, or `Ok(())` when both range
/// endpoints are commentable on `side` within one hunk of the target file.
fn anchor_reason(
    sections: &[openfox_diff::DiffFileSection],
    entry: &FeedbackEntry,
    side: DiffSide,
) -> Result<(), &'static str> {
    let Some(section) = sections
        .iter()
        .find(|section| section.path == entry.target.file_path)
    else {
        return Err("file not in diff");
    };
    if section.binary {
        return Err("binary file");
    }
    if section.hunks.is_empty() {
        return Err("no hunks");
    }
    let (Ok(start), Ok(end)) = (
        u32::try_from(entry.target.start_line),
        u32::try_from(entry.target.end_line),
    ) else {
        return Err("line out of range");
    };
    let commentable = section.hunks.iter().any(|hunk| match side {
        DiffSide::Right => hunk.contains_new(start) && hunk.contains_new(end),
        DiffSide::Left => hunk.contains_old(start) && hunk.contains_old(end),
    });
    if commentable {
        Ok(())
    } else {
        Err("line not in diff")
    }
}

/// Posted body: entry body (+ target-context prefix for general fallbacks),
/// context lines from structured fields when present, then the marker line.
fn build_body(entry: &FeedbackEntry, fallback: bool) -> String {
    let mut text = if fallback {
        format!(
            "{}:{}-{}: {}",
            entry.target.file_path, entry.target.start_line, entry.target.end_line, entry.body
        )
    } else {
        entry.body.clone()
    };
    if let Some(selected) = &entry.selected_text {
        text.push_str(&format!("\nSelected: {selected}"));
    }
    if let Some(anchor) = &entry.anchor_path {
        text.push_str(&format!("\nAnchor: {anchor}"));
    }
    if let Some(selector) = &entry.element_selector {
        text.push_str(&format!("\nSelector: {selector}"));
    }
    text.push('\n');
    text.push_str(&marker_for(&entry.id));
    text
}

fn default_ledger_path(input: &Path) -> PathBuf {
    let mut path = input.as_os_str().to_owned();
    path.push(".openfox-ledger.json");
    PathBuf::from(path)
}

fn now_stamp() -> String {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or_else(
        |_| "0".to_owned(),
        |duration| duration.as_secs().to_string(),
    )
}

fn non_empty_url(url: String) -> Option<String> {
    if url.is_empty() { None } else { Some(url) }
}

/// Fields of a ledger update (grouped so `put_record` stays small).
/// ponytail: `SubmissionRecord` field access lives only in `put_record` and
/// `record_links` — the frozen sibling interface; a signature drift is a
/// two-site fix.
struct LedgerUpdate {
    github_id: Option<u64>,
    html_url: Option<String>,
    error: Option<String>,
}

/// Why an existing record may not be trusted for this run, if so. Legacy
/// records with `None` binding/fingerprint fields pass (pre-binding era).
/// Only `Submitted`/`Uncertain` records are enforced: a `Failed` record may
/// be retried (edited body posts, `put_record` overwrites it).
fn ledger_conflict(
    ledger: &SubmissionLedger,
    entry: &FeedbackEntry,
    binding: &LedgerBinding,
) -> Option<String> {
    let record = ledger.entries.get(&entry.id)?;
    if !matches!(
        record.status,
        SubmissionStatus::Submitted | SubmissionStatus::Uncertain
    ) {
        return None;
    }
    if !record.binding_matches(binding) {
        return Some(format!(
            "binding mismatch: record repository_id={:?} pull_request_number={:?} head_sha={:?} \
             != current repository_id={} pull_request_number={} head_sha={}",
            record.repository_id,
            record.pull_request_number,
            record.head_sha,
            binding.repository_id,
            binding.pull_request_number,
            binding.head_sha
        ));
    }
    if !record.fingerprint_matches(&entry_fingerprint(entry)) {
        return Some("fingerprint mismatch".to_owned());
    }
    None
}

fn put_record(
    ledger: &mut SubmissionLedger,
    entry: &FeedbackEntry,
    binding: &LedgerBinding,
    status: SubmissionStatus,
    update: LedgerUpdate,
) {
    ledger.entries.insert(
        entry.id.clone(),
        SubmissionRecord {
            id: entry.id.clone(),
            status,
            github_id: update.github_id,
            html_url: update.html_url,
            error: update.error,
            repository_id: Some(binding.repository_id),
            pull_request_number: Some(binding.pull_request_number),
            head_sha: Some(binding.head_sha.clone()),
            fingerprint: Some(entry_fingerprint(entry)),
            updated_at: now_stamp(),
        },
    );
}

fn ledger_status(ledger: &SubmissionLedger, id: &str) -> Option<SubmissionStatus> {
    ledger.entries.get(id).map(|record| match &record.status {
        SubmissionStatus::Submitted => SubmissionStatus::Submitted,
        SubmissionStatus::Failed => SubmissionStatus::Failed,
        SubmissionStatus::Uncertain => SubmissionStatus::Uncertain,
    })
}

fn record_links(ledger: &SubmissionLedger, id: &str) -> (Option<u64>, Option<String>) {
    match ledger.entries.get(id) {
        Some(record) => (record.github_id, record.html_url.clone()),
        None => (None, None),
    }
}

fn save_ledger(ledger: &SubmissionLedger, path: &Path) -> Result<(), CliError> {
    ledger.save(path).map_err(map_feedback_error)
}

/// Scan the route-appropriate comment list for the entry marker.
async fn reconcile_find(
    client: &GithubClient,
    owner: &str,
    name: &str,
    pr_number: u64,
    general_route: bool,
    marker: &str,
) -> Result<Option<(u64, String)>, GithubError> {
    let comments = if general_route {
        client.list_issue_comments(owner, name, pr_number).await?
    } else {
        client
            .list_pull_request_comments(owner, name, pr_number)
            .await?
    };
    Ok(comments
        .iter()
        .find(|comment| comment.body.lines().any(|line| line.trim() == marker))
        .map(|comment| (comment.id, comment.html_url.clone())))
}

/// Scan both comment lists for the marker (cross-run `Uncertain` entries
/// whose posted route — inline vs general fallback — the ledger does not
/// record). A find in either list wins; an error is reported only when
/// neither list produced a hit.
async fn reconcile_find_both(
    client: &GithubClient,
    owner: &str,
    name: &str,
    pr_number: u64,
    marker: &str,
) -> Result<Option<(u64, String)>, GithubError> {
    let mut first_err: Option<GithubError> = None;
    for general_route in [true, false] {
        match reconcile_find(client, owner, name, pr_number, general_route, marker).await {
            Ok(Some(found)) => return Ok(Some(found)),
            Ok(None) => {}
            Err(err) => {
                if first_err.is_none() {
                    first_err = Some(err);
                }
            }
        }
    }
    match first_err {
        Some(err) => Err(err),
        None => Ok(None),
    }
}

/// Sleep until at least `min_interval_secs` has passed since the last
/// mutative call (no sleep before the first), then stamp the next slot.
async fn pace(last: &mut Option<tokio::time::Instant>, min_interval_secs: u64) {
    if min_interval_secs > 0
        && let Some(previous) = *last
        && let Some(deadline) = previous.checked_add(Duration::from_secs(min_interval_secs))
    {
        let now = tokio::time::Instant::now();
        if deadline > now {
            tokio::time::sleep(deadline - now).await;
        }
    }
    *last = Some(tokio::time::Instant::now());
}

fn finish_created(
    ctx: &SubmitCtx<'_>,
    ledger: &mut SubmissionLedger,
    entry: &FeedbackEntry,
    kind: &'static str,
    created: &openfox_github::ReviewComment,
    fallback: bool,
    halted: &mut bool,
) -> Result<ItemResult, CliError> {
    put_record(
        ledger,
        entry,
        ctx.binding,
        SubmissionStatus::Submitted,
        LedgerUpdate {
            github_id: Some(created.id),
            html_url: non_empty_url(created.html_url.clone()),
            error: None,
        },
    );
    // A failed save after a successful POST must not abort the run or lose
    // the created comment: report uncertain (ids retained), halt posting.
    if let Err(err) = save_ledger(ledger, ctx.ledger_path) {
        *halted = true;
        let mut result = ItemResult::new(&entry.id, kind, "uncertain");
        result.detail = Some(format!("ledger_save_failed: {err}"));
        result.github_id = Some(created.id);
        result.html_url = non_empty_url(created.html_url.clone());
        return Ok(result);
    }
    let mut result = ItemResult::new(&entry.id, kind, "submitted");
    result.github_id = Some(created.id);
    result.html_url = non_empty_url(created.html_url.clone());
    if fallback {
        result.detail = Some("fallback_general".to_owned());
    }
    Ok(result)
}

fn finish_failed(
    ctx: &SubmitCtx<'_>,
    ledger: &mut SubmissionLedger,
    entry: &FeedbackEntry,
    kind: &'static str,
    detail: String,
    halted: &mut bool,
) -> Result<ItemResult, CliError> {
    put_record(
        ledger,
        entry,
        ctx.binding,
        SubmissionStatus::Failed,
        LedgerUpdate {
            github_id: None,
            html_url: None,
            error: Some(detail.clone()),
        },
    );
    let detail = match save_ledger(ledger, ctx.ledger_path) {
        Ok(()) => detail,
        Err(err) => {
            *halted = true;
            format!("{detail}; ledger_save_failed: {err}")
        }
    };
    let mut result = ItemResult::new(&entry.id, kind, "failed");
    result.detail = Some(detail);
    Ok(result)
}

enum UncertainAction {
    /// Marker absent from the route list: the caller may retry the POST once.
    Retry,
    /// Terminal result (reconciled, or the scan itself failed).
    Done(ItemResult),
}

struct SubmitCtx<'a> {
    client: &'a GithubClient,
    owner: &'a str,
    name: &'a str,
    pr_number: u64,
    ledger_path: &'a Path,
    binding: &'a LedgerBinding,
}

/// Transport/server failure or ambiguous POST outcome (unreadable 2xx
/// body) on POST: persist `Uncertain`, then reconcile by marker scan
/// (found → submitted; absent → caller retries once; scan failure →
/// stays uncertain).
async fn handle_uncertain_post(
    ctx: &SubmitCtx<'_>,
    ledger: &mut SubmissionLedger,
    entry: &FeedbackEntry,
    kind: &'static str,
    general_route: bool,
    detail: String,
    halted: &mut bool,
) -> Result<UncertainAction, CliError> {
    put_record(
        ledger,
        entry,
        ctx.binding,
        SubmissionStatus::Uncertain,
        LedgerUpdate {
            github_id: None,
            html_url: None,
            error: Some(detail.clone()),
        },
    );
    // A failed save here must not abort before reconciliation runs; the
    // caller checks `halted` before any retry POST.
    if save_ledger(ledger, ctx.ledger_path).is_err() {
        *halted = true;
    }
    match reconcile_find(
        ctx.client,
        ctx.owner,
        ctx.name,
        ctx.pr_number,
        general_route,
        &marker_for(&entry.id),
    )
    .await
    {
        Ok(Some((github_id, html_url))) => {
            let url = non_empty_url(html_url);
            put_record(
                ledger,
                entry,
                ctx.binding,
                SubmissionStatus::Submitted,
                LedgerUpdate {
                    github_id: Some(github_id),
                    html_url: url.clone(),
                    error: None,
                },
            );
            let mut detail_text = "reconciled".to_owned();
            if let Err(err) = save_ledger(ledger, ctx.ledger_path) {
                *halted = true;
                detail_text = format!("reconciled; ledger_save_failed: {err}");
            }
            let mut result = ItemResult::new(&entry.id, kind, "already_submitted");
            result.detail = Some(detail_text);
            result.github_id = Some(github_id);
            result.html_url = url;
            Ok(UncertainAction::Done(result))
        }
        Ok(None) => Ok(UncertainAction::Retry),
        Err(err) => {
            let mut result = ItemResult::new(&entry.id, kind, "uncertain");
            result.detail = Some(format!("{detail}; reconcile_failed: {err}"));
            Ok(UncertainAction::Done(result))
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Route {
    General,
    Inline,
}

pub(crate) async fn run_feedback_submit(args: &FeedbackSubmitArgs) -> Result<CmdOutcome, CliError> {
    let (owner, name) = crate::deploy_cmd::common::parse_repo(&args.repo)?;
    let text = fs::read_to_string(&args.input).map_err(|err| CliError::InputUnreadable {
        path: args.input.clone(),
        reason: err.to_string(),
    })?;
    let doc = Feedback::parse(&text)?;
    if let Some(pr_override) = args.pr
        && pr_override != doc.pull_request_number
    {
        return Err(CliError::StaleSha(format!(
            "stale feedback: pull_request_number is {:?}, expected {:?}",
            doc.pull_request_number, pr_override
        )));
    }
    let client = crate::deploy_cmd::common::github_client(&args.github_base_url)?;
    let repo = client
        .resolve_repository(&owner, &name)
        .await
        .map_err(crate::deploy_cmd::common::map_github)?;
    let pr_number = args.pr.unwrap_or(doc.pull_request_number);
    let pr = client
        .get_pull_request(&owner, &name, pr_number)
        .await
        .map_err(crate::deploy_cmd::common::map_github)?;
    if let Some(doc_base_sha) = &doc.base_sha
        && *doc_base_sha != pr.base_sha
    {
        return Err(CliError::StaleSha(format!(
            "stale feedback: base_sha is {doc_base_sha}, expected {} (pull request base_sha)",
            pr.base_sha
        )));
    }
    let review_id_verified = args.expected_review_id.is_some();
    let expected = ExpectedGeneration {
        review_id: args
            .expected_review_id
            .clone()
            .unwrap_or_else(|| doc.review_id.clone()),
        head_sha: pr.head_sha.clone(),
        repository_id: repo.id,
        pull_request_number: pr.number,
    };
    let binding = LedgerBinding {
        repository_id: repo.id,
        pull_request_number: pr.number,
        head_sha: pr.head_sha.clone(),
    };
    openfox_feedback::validate_feedback(&doc, &expected).map_err(map_feedback_error)?;
    let diff_text = client
        .get_pull_request_diff(&owner, &name, pr.number)
        .await
        .map_err(crate::deploy_cmd::common::map_github)?;
    let sections = openfox_diff::parse_unified_diff(&diff_text)
        .map_err(|err| CliError::GitDiff(err.to_string()))?;
    let ledger_path = args
        .ledger
        .clone()
        .unwrap_or_else(|| default_ledger_path(&args.input));
    // Read-only load even for --dry-run (reports already-submitted); the
    // dry-run path below simply never saves.
    let mut ledger = SubmissionLedger::load(&ledger_path).map_err(map_feedback_error)?;
    // Preflight: an unwritable ledger path must fail before any POST, not
    // after a comment has been created.
    if !args.dry_run {
        save_ledger(&ledger, &ledger_path)?;
    }
    let ctx = SubmitCtx {
        client: &client,
        owner: &owner,
        name: &name,
        pr_number: pr.number,
        ledger_path: &ledger_path,
        binding: &binding,
    };

    let mut results: Vec<ItemResult> = Vec::new();
    let mut last_post: Option<tokio::time::Instant> = None;
    let mut ledger_halted = false;
    for entry in &doc.feedback {
        let kind = kind_name(entry.kind);
        let general_kind = is_general_kind(entry.kind);
        let marker = marker_for(&entry.id);
        if let Some(reason) = ledger_conflict(&ledger, entry, &binding) {
            let mut result = ItemResult::new(&entry.id, kind, "failed");
            result.detail = Some(format!("ledger_conflict: {reason}"));
            results.push(result);
            continue;
        }
        match ledger_status(&ledger, &entry.id) {
            Some(SubmissionStatus::Submitted) => {
                let (github_id, html_url) = record_links(&ledger, &entry.id);
                let needs_upgrade = ledger.entries.get(&entry.id).is_some_and(|record| {
                    record
                        .fingerprint
                        .as_deref()
                        .is_none_or(|fingerprint| !fingerprint.starts_with("v1:"))
                        || record.repository_id.is_none()
                        || record.pull_request_number.is_none()
                        || record.head_sha.is_none()
                });
                if needs_upgrade && !args.dry_run && !ledger_halted {
                    put_record(
                        &mut ledger,
                        entry,
                        &binding,
                        SubmissionStatus::Submitted,
                        LedgerUpdate {
                            github_id,
                            html_url: html_url.clone(),
                            error: None,
                        },
                    );
                    if let Err(err) = save_ledger(&ledger, &ledger_path) {
                        ledger_halted = true;
                        let mut result = ItemResult::new(&entry.id, kind, "uncertain");
                        result.detail = Some(format!("ledger_save_failed: {err}"));
                        result.github_id = github_id;
                        result.html_url = html_url.filter(|url| !url.is_empty());
                        results.push(result);
                        continue;
                    }
                }
                let mut result = ItemResult::new(&entry.id, kind, "already_submitted");
                result.github_id = github_id;
                result.html_url = html_url.filter(|url| !url.is_empty());
                results.push(result);
                continue;
            }
            Some(SubmissionStatus::Uncertain) => {
                match reconcile_find_both(&client, &owner, &name, pr.number, &marker).await {
                    Ok(Some((github_id, html_url))) => {
                        let url = non_empty_url(html_url);
                        let mut detail_text = "reconciled".to_owned();
                        if !args.dry_run {
                            put_record(
                                &mut ledger,
                                entry,
                                &binding,
                                SubmissionStatus::Submitted,
                                LedgerUpdate {
                                    github_id: Some(github_id),
                                    html_url: url.clone(),
                                    error: None,
                                },
                            );
                            if let Err(err) = save_ledger(&ledger, &ledger_path) {
                                ledger_halted = true;
                                detail_text = format!("reconciled; ledger_save_failed: {err}");
                            }
                        }
                        let mut result = ItemResult::new(&entry.id, kind, "already_submitted");
                        result.detail = Some(detail_text);
                        result.github_id = Some(github_id);
                        result.html_url = url;
                        results.push(result);
                        continue;
                    }
                    Ok(None) => {}
                    Err(err) => {
                        let mut result = ItemResult::new(&entry.id, kind, "uncertain");
                        result.detail = Some(format!("reconcile_failed: {err}"));
                        results.push(result);
                        continue;
                    }
                }
            }
            Some(SubmissionStatus::Failed) | None => {}
        }

        let side = side_of(entry);
        let mut fallback = false;
        if !general_kind {
            let anchor_failure: Option<&str> = match side {
                Some(side) => anchor_reason(&sections, entry, side).err(),
                None => Some("missing_side"),
            };
            if let Some(reason) = anchor_failure {
                if args.fallback_general {
                    fallback = true;
                } else {
                    let mut result = ItemResult::new(&entry.id, kind, "invalid_anchor");
                    result.detail = Some(reason.to_owned());
                    results.push(result);
                    continue;
                }
            }
        }
        let route = if general_kind || fallback {
            Route::General
        } else {
            Route::Inline
        };
        if args.dry_run {
            let mut result = ItemResult::new(&entry.id, kind, "would_submit");
            if fallback {
                result.detail = Some("fallback_general".to_owned());
            }
            results.push(result);
            continue;
        }
        if ledger_halted {
            let mut result = ItemResult::new(&entry.id, kind, "uncertain");
            result.detail = Some("halted: ledger_save_failed".to_owned());
            results.push(result);
            continue;
        }

        let body = build_body(entry, fallback);
        let mut rate_attempts: u32 = 0;
        let mut uncertain_retry_used = false;
        loop {
            pace(&mut last_post, args.min_interval_secs).await;
            let attempt = match route {
                Route::General => {
                    client
                        .create_issue_comment(&owner, &name, pr.number, &body)
                        .await
                }
                Route::Inline => {
                    // ponytail: Inline only reached with Some(side) above.
                    let post_side = side.expect("inline route requires a verified side");
                    let multi_line = entry.target.end_line > entry.target.start_line;
                    let request = PullRequestCommentRequest {
                        body: body.clone(),
                        commit_id: pr.head_sha.clone(),
                        path: entry.target.file_path.clone(),
                        line: entry.target.end_line,
                        side: side_str(post_side).to_owned(),
                        start_line: multi_line.then_some(entry.target.start_line),
                        start_side: multi_line.then_some(side_str(post_side).to_owned()),
                    };
                    client
                        .create_pull_request_comment(&owner, &name, pr.number, &request)
                        .await
                }
            };
            match attempt {
                Ok(created) => {
                    results.push(finish_created(
                        &ctx,
                        &mut ledger,
                        entry,
                        kind,
                        &created,
                        fallback,
                        &mut ledger_halted,
                    )?);
                    break;
                }
                Err(GithubError::RateLimited {
                    message,
                    retry_after_secs,
                }) => {
                    rate_attempts += 1;
                    if rate_attempts >= 3 {
                        results.push(finish_failed(
                            &ctx,
                            &mut ledger,
                            entry,
                            kind,
                            format!("rate_limited: {message}"),
                            &mut ledger_halted,
                        )?);
                        break;
                    }
                    tokio::time::sleep(Duration::from_secs(
                        retry_after_secs.unwrap_or_else(|| args.min_interval_secs.max(1)),
                    ))
                    .await;
                }
                Err(err)
                    if matches!(
                        err,
                        GithubError::Transport(_)
                            | GithubError::Server { .. }
                            | GithubError::Parse(_)
                    ) =>
                {
                    // Parse on a mutative POST is ambiguous: the comment may
                    // already exist server-side, so it takes the same
                    // persist-Uncertain-then-reconcile path as transport and
                    // server failures, never a blind Failed+repost.
                    let detail = match &err {
                        GithubError::Transport(message) => format!("transport: {message}"),
                        GithubError::Server { status, message } => {
                            format!("server {status}: {message}")
                        }
                        GithubError::Parse(message) => format!("ambiguous_parse: {message}"),
                        _ => format!("failed: {err}"),
                    };
                    match handle_uncertain_post(
                        &ctx,
                        &mut ledger,
                        entry,
                        kind,
                        route == Route::General,
                        detail.clone(),
                        &mut ledger_halted,
                    )
                    .await?
                    {
                        UncertainAction::Retry if !uncertain_retry_used && !ledger_halted => {
                            uncertain_retry_used = true;
                        }
                        UncertainAction::Retry => {
                            let mut result = ItemResult::new(&entry.id, kind, "uncertain");
                            result.detail = Some(detail);
                            results.push(result);
                            break;
                        }
                        UncertainAction::Done(result) => {
                            results.push(result);
                            break;
                        }
                    }
                }
                Err(GithubError::UnexpectedStatus {
                    status: 422,
                    message,
                }) => {
                    results.push(finish_failed(
                        &ctx,
                        &mut ledger,
                        entry,
                        kind,
                        format!("validation_failed: {message}"),
                        &mut ledger_halted,
                    )?);
                    break;
                }
                Err(GithubError::UnexpectedStatus { status, message }) => {
                    results.push(finish_failed(
                        &ctx,
                        &mut ledger,
                        entry,
                        kind,
                        format!("unexpected_status {status}: {message}"),
                        &mut ledger_halted,
                    )?);
                    break;
                }
                Err(GithubError::Authentication(message)) => {
                    results.push(finish_failed(
                        &ctx,
                        &mut ledger,
                        entry,
                        kind,
                        format!("authentication: {message}"),
                        &mut ledger_halted,
                    )?);
                    break;
                }
                Err(GithubError::Forbidden(message)) => {
                    results.push(finish_failed(
                        &ctx,
                        &mut ledger,
                        entry,
                        kind,
                        format!("forbidden: {message}"),
                        &mut ledger_halted,
                    )?);
                    break;
                }
                Err(GithubError::NotFound(message)) => {
                    results.push(finish_failed(
                        &ctx,
                        &mut ledger,
                        entry,
                        kind,
                        format!("not_found: {message}"),
                        &mut ledger_halted,
                    )?);
                    break;
                }
                Err(other) => {
                    results.push(finish_failed(
                        &ctx,
                        &mut ledger,
                        entry,
                        kind,
                        format!("failed: {other}"),
                        &mut ledger_halted,
                    )?);
                    break;
                }
            }
        }
    }

    let total = results.len();
    let count = |status: &str| results.iter().filter(|r| r.status == status).count();
    let submitted = count("submitted");
    let already_submitted = count("already_submitted");
    let failed = count("failed");
    let invalid_anchor = count("invalid_anchor");
    let uncertain = count("uncertain");
    let would_submit = count("would_submit");
    let exit_code: u8 = if failed == 0 && invalid_anchor == 0 && uncertain == 0 {
        0
    } else {
        1
    };

    let mut human = String::new();
    for result in &results {
        human.push_str(&format!("{}: {}", result.id, result.status));
        if let Some(detail) = &result.detail {
            human.push_str(&format!(" ({detail})"));
        }
        human.push('\n');
    }
    // ponytail: dry-run counts would-submit under submitted= in the fixed
    // summary line; the extra would_submit= token disambiguates.
    let submitted_shown = submitted + would_submit;
    let mut summary = format!(
        "summary: submitted={submitted_shown} already_submitted={already_submitted} \
         failed={failed} invalid_anchor={invalid_anchor} uncertain={uncertain}"
    );
    if would_submit > 0 {
        summary.push_str(&format!(" would_submit={would_submit}"));
    }
    summary.push_str(&format!(" total={total}"));
    human.push_str(&summary);
    if !review_id_verified {
        human.push_str(
            "\nnote: review_id taken from document; pass --expected-review-id to verify independently",
        );
    }

    let mut result_values = Vec::new();
    for result in &results {
        let mut object = serde_json::Map::new();
        object.insert(
            "id".to_owned(),
            serde_json::Value::String(result.id.clone()),
        );
        object.insert(
            "kind".to_owned(),
            serde_json::Value::String(result.kind.to_owned()),
        );
        object.insert(
            "status".to_owned(),
            serde_json::Value::String(result.status.to_owned()),
        );
        if let Some(detail) = &result.detail {
            object.insert(
                "detail".to_owned(),
                serde_json::Value::String(detail.clone()),
            );
        }
        if let Some(github_id) = result.github_id {
            object.insert(
                "github_id".to_owned(),
                serde_json::Value::Number(github_id.into()),
            );
        }
        if let Some(html_url) = &result.html_url {
            object.insert(
                "html_url".to_owned(),
                serde_json::Value::String(html_url.clone()),
            );
        }
        result_values.push(serde_json::Value::Object(object));
    }
    Ok(CmdOutcome {
        human,
        json: serde_json::json!({
            "status": if exit_code == 0 { "ok" } else { "partial" },
            "code": exit_code,
            "error": if exit_code == 0 { "success" } else { "partial_failure" },
            "results": result_values,
            "submitted": submitted,
            "already_submitted": already_submitted,
            "failed": failed,
            "invalid_anchor": invalid_anchor,
            "uncertain": uncertain,
            "would_submit": would_submit,
            "total": total,
            "repository_id": repo.id,
            "pull_request_number": pr.number,
            "review_id_verified": review_id_verified,
            "ledger": ledger_path.display().to_string(),
        })
        .to_string(),
        exit_code,
    })
}
