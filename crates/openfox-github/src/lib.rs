//! GitHub API client: PR identity, diff acquisition, comments, events.
//!
//! Security spine (spec §12.2): repository/PR identity and SHAs come only
//! from API responses, never from model output. The `GITHUB_TOKEN` is
//! least-privilege per job, is never a general LLM credential, and is
//! stored in a redacted wrapper so it cannot leak via `Debug`, error
//! `Display`, or logs. Workflows revalidate PR state and head SHA
//! immediately before publishing (spec §12.2); the pure guards here
//! ([`is_collaborator`], [`pr_is_open`], [`feedback_matches`]) support
//! that revalidation.
//!
//! Marker formats (spec §12.1 names the concepts; this crate fixes the
//! literal strings):
//! - Artifact comment: first line [`REVIEW_MARKER`], then the artifact URL
//!   and generation metadata (see [`format_artifact_comment`]).
//! - Feedback comment: [`FEEDBACK_MARKER`] followed by a ```json fenced
//!   Feedback IR payload (see [`parse_feedback_comment`]).

pub mod client;
pub mod comments;
pub mod error;
pub mod feedback;

pub use client::GithubClient;
pub use comments::{IssueComment, PullRequestCommentRequest, ReviewComment};
pub use error::GithubError;
pub use feedback::parse_feedback_comment;

use openfox_schema::Feedback;

/// Hidden HTML-comment marker carried by the bot's artifact comment.
pub const REVIEW_MARKER: &str = "<!-- openfox:review -->";
/// Hidden HTML-comment marker that gates feedback-comment parsing.
pub const FEEDBACK_MARKER: &str = "<!-- openfox:feedback -->";
/// Default GitHub REST API base URL.
pub const DEFAULT_BASE_URL: &str = "https://api.github.com";
/// Environment variable callers read the token from (spec §12.2).
pub const TOKEN_ENV_VAR: &str = "GITHUB_TOKEN";

/// Repository identity resolved via the API (immutable numeric `id`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    /// Immutable GitHub repository ID.
    pub id: u64,
    /// Repository owner login, as returned by the API.
    pub owner: String,
    /// Repository name, as returned by the API.
    pub name: String,
    /// `owner/name`, as returned by the API.
    pub full_name: String,
    /// Web URL of the repository.
    pub html_url: String,
}

/// Pull-request identity resolved via the API.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequest {
    /// PR number.
    pub number: u64,
    /// Web URL of the PR.
    pub html_url: String,
    /// PR state as returned by the API (`open`, `closed`, ...).
    pub state: String,
    /// Full base SHA from the API.
    pub base_sha: String,
    /// Full head SHA from the API.
    pub head_sha: String,
    /// Base branch ref.
    pub base_ref: String,
    /// Head branch ref.
    pub head_ref: String,
    /// `author_association` of the PR author, as returned by the API.
    pub author_association: String,
}

/// One row of a pull-request list response (state scans, e.g. reconcile).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PullRequestSummary {
    /// PR number.
    pub number: u64,
    /// Web URL of the PR.
    pub html_url: String,
    /// PR state as returned by the API (`open`, `closed`, ...).
    pub state: String,
    /// Full head SHA from the API.
    pub head_sha: String,
}

/// True for OWNER/MEMBER/COLLABORATOR associations (case-insensitive).
pub fn is_collaborator(author_association: &str) -> bool {
    matches!(
        author_association.to_ascii_uppercase().as_str(),
        "OWNER" | "MEMBER" | "COLLABORATOR"
    )
}

/// True when the API reports the PR state as `open` (case-insensitive).
pub fn pr_is_open(state: &str) -> bool {
    state.eq_ignore_ascii_case("open")
}

/// True when feedback references exactly the expected generation and head.
///
/// Stale feedback (older `review_id`, or a different `head_sha`) returns
/// false and must be classified rejectable *before* any regeneration or
/// job dispatch (spec §8.2, §12.1).
pub fn feedback_matches(
    feedback: &Feedback,
    expected_review_id: &str,
    expected_head_sha: &str,
) -> bool {
    feedback.review_id == expected_review_id && feedback.head_sha == expected_head_sha
}

/// Render the artifact comment body: marker, URL, generation metadata.
#[must_use]
pub fn format_artifact_comment(
    artifact_url: &str,
    generation: u64,
    review_id: &str,
    head_sha: &str,
) -> String {
    format!(
        "{REVIEW_MARKER}\nOpenFox review ready: {artifact_url}\n\n- Artifact: {artifact_url}\n- Generation: {generation}\n- Review ID: {review_id}\n- Head SHA: {head_sha}\n"
    )
}
