//! Forge abstraction: PR metadata/diff/comments/review submission.
//!
//! Security: tokens are env-only and never logged. Review identity and
//! head SHAs come from forge API responses, never from model output
//! (ADR-0032). Inline comments use line/side anchoring, never the
//! deprecated `position` field.

pub mod anchor;
pub mod azure;
pub mod bitbucket;
pub mod error;
pub mod gitea;
pub mod github;
pub mod gitlab;
pub mod ticket;

pub use error::ForgeError;

use serde::{Deserialize, Serialize};

/// Default hidden marker carried by the bot's summary/review comment.
pub const REVIEW_MARKER: &str = "<!-- openfox:review -->";

/// Repository coordinates.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoRef {
    /// Owner / namespace.
    pub owner: String,
    /// Repository name.
    pub name: String,
}

/// Pull-request metadata resolved from the forge API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrMeta {
    /// PR/MR number.
    pub number: u64,
    /// Full head SHA from the API.
    pub head_sha: String,
    /// Full base SHA from the API.
    pub base_sha: String,
    /// PR state as returned by the API (`open`, `closed`, ...).
    pub state: String,
    /// Web URL.
    pub html_url: String,
}

/// One changed file in a pull request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PrFile {
    /// Path as reported by the forge.
    pub path: String,
    /// Unified diff patch for the file, when available.
    pub patch: Option<String>,
}

/// A fetched issue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    /// Issue number.
    pub number: u64,
    /// Title.
    pub title: String,
    /// Body (empty when absent).
    pub body: String,
    /// State as returned by the API.
    pub state: String,
}

/// Diff side for an inline comment anchor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum CommentSide {
    /// Left (old) side.
    Left,
    /// Right (new) side.
    Right,
}

impl CommentSide {
    /// Wire string (`LEFT` / `RIGHT`).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Left => "LEFT",
            Self::Right => "RIGHT",
        }
    }
}

impl std::fmt::Display for CommentSide {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// One inline comment to submit as part of a review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewComment {
    /// File path.
    pub path: String,
    /// Comment body.
    pub body: String,
    /// End line of the comment (new or old file line, per `side`).
    pub line: u64,
    /// Side of the diff the comment anchors to. Required.
    pub side: CommentSide,
    /// First line of a multi-line comment.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_line: Option<u64>,
    /// Side of `start_line`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_side: Option<CommentSide>,
}

/// A bulk review submission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForgeReview {
    /// Commit SHA the review anchors to (must match PR head).
    pub commit_id: String,
    /// Top-level review body.
    pub body: String,
    /// Review event (e.g. `COMMENT`).
    pub event: ReviewEvent,
    /// Inline comments. Only anchored comments belong here.
    pub comments: Vec<ReviewComment>,
}

/// Review event kind. GitHub impl uses `Comment`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum ReviewEvent {
    /// Leave a comment review (never APPROVE/REQUEST_CHANGES/PENDING).
    Comment,
}

impl ReviewEvent {
    /// Wire string.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Comment => "COMMENT",
        }
    }
}

/// An existing comment visible on the PR.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExistingComment {
    /// Comment ID.
    pub id: u64,
    /// Body.
    pub body: String,
    /// Whether the author is a bot or a collaborator (trusted for marker ownership).
    pub bot_or_collaborator: bool,
    /// Web URL.
    pub html_url: String,
}

/// A marker hit parsed from a trusted comment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarkerHit {
    /// Comment ID carrying the marker.
    pub comment_id: u64,
    /// Head SHA recorded in the marker, when present.
    pub head_sha: Option<String>,
    /// Fingerprints recorded in the marker, when present.
    pub fingerprints: Vec<String>,
}

/// A review thread (forge-specific; GitHub threads may be unsupported).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewThread {
    /// Thread identifier.
    pub id: String,
    /// Whether the thread is resolved.
    pub resolved: bool,
}

/// Outcome of submitting a review.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmittedReview {
    /// Review identifier (forge-specific).
    pub id: u64,
    /// Web URL, when available.
    pub html_url: String,
}

/// Outcome of an upserted summary comment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpsertedComment {
    /// Comment ID.
    pub id: u64,
    /// Web URL.
    pub html_url: String,
    /// True when newly created, false when updated.
    pub created: bool,
}

/// Forge operations required by the CI review pipeline.
///
/// All methods are required. Forges that cannot support an operation return
/// [`ForgeError::Unsupported`].
pub trait Forge {
    /// Fetch pull-request metadata (identity/head/base from API response).
    fn get_pr_meta(
        &self,
        repo: &RepoRef,
        number: u64,
    ) -> impl std::future::Future<Output = Result<PrMeta, ForgeError>>;

    /// Fetch the unified diff for a pull request.
    fn get_pr_diff(
        &self,
        repo: &RepoRef,
        number: u64,
    ) -> impl std::future::Future<Output = Result<String, ForgeError>>;

    /// List changed files in a pull request.
    fn list_pr_files(
        &self,
        repo: &RepoRef,
        number: u64,
    ) -> impl std::future::Future<Output = Result<Vec<PrFile>, ForgeError>>;

    /// Fetch an issue by number.
    fn fetch_issue(
        &self,
        repo: &RepoRef,
        number: u64,
    ) -> impl std::future::Future<Output = Result<Issue, ForgeError>>;

    /// Search code (best-effort; may return Unsupported).
    fn search_code(
        &self,
        repo: &RepoRef,
        query: &str,
    ) -> impl std::future::Future<Output = Result<Vec<String>, ForgeError>>;

    /// Create or update a trusted marker comment.
    fn upsert_summary_comment(
        &self,
        repo: &RepoRef,
        pr_number: u64,
        marker: &str,
        body: &str,
    ) -> impl std::future::Future<Output = Result<UpsertedComment, ForgeError>>;

    /// Submit a bulk review (inline comments + body).
    fn submit_review(
        &self,
        repo: &RepoRef,
        pr_number: u64,
        review: &ForgeReview,
    ) -> impl std::future::Future<Output = Result<SubmittedReview, ForgeError>>;

    /// List existing PR comments (issue + review comments as applicable).
    fn list_comments(
        &self,
        repo: &RepoRef,
        pr_number: u64,
    ) -> impl std::future::Future<Output = Result<Vec<ExistingComment>, ForgeError>>;

    /// Read a marker hit from trusted comments.
    fn read_marker(
        &self,
        repo: &RepoRef,
        pr_number: u64,
        marker_name: &str,
    ) -> impl std::future::Future<Output = Result<Option<MarkerHit>, ForgeError>>;

    /// List review threads.
    fn list_threads(
        &self,
        repo: &RepoRef,
        pr_number: u64,
    ) -> impl std::future::Future<Output = Result<Vec<ReviewThread>, ForgeError>>;

    /// Resolve a review thread.
    fn resolve_thread(
        &self,
        repo: &RepoRef,
        thread_id: &str,
    ) -> impl std::future::Future<Output = Result<(), ForgeError>>;

    /// Resolve the repository default branch name (e.g. `main`).
    fn get_default_branch(
        &self,
        repo: &RepoRef,
    ) -> impl std::future::Future<Output = Result<String, ForgeError>>;

    /// Fetch UTF-8 file content at a git ref (branch/SHA). Read-only.
    fn get_file_content(
        &self,
        repo: &RepoRef,
        path: &str,
        git_ref: &str,
    ) -> impl std::future::Future<Output = Result<String, ForgeError>>;
}
