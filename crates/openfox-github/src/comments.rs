//! Artifact review-comment upsert: find the bot's marker comment, else post new.

use serde::Serialize;

use crate::client::{CommentBody, CommentWire, GithubClient, parse_json, validate_segment};
use crate::error::{GithubError, redact};

/// Safety bound on comment-list pagination at `per_page=100`. Scans follow
/// pagination to completion; hitting this bound without exhausting the
/// list is an error, never a silently truncated partial result (callers
/// that reconcile by marker scan must treat it as uncertain, not absent).
pub const MAX_COMMENT_PAGES: u32 = 10_000;
const COMMENTS_PER_PAGE: u32 = 100;

impl GithubClient {
    /// Post the artifact comment, or update the existing one in place.
    ///
    /// Scans issue comments (`per_page=100`, page by page until the marker
    /// is found or the list is exhausted; exceeding the
    /// [`MAX_COMMENT_PAGES`] safety bound errors instead of truncating)
    /// for a comment carrying
    /// [`crate::REVIEW_MARKER`] authored by a bot or a collaborator. A
    /// marker planted by an unrelated user is ignored, never patched.
    /// Found: `PATCH` it. Not found: `POST` a new comment.
    pub async fn upsert_review_comment(
        &self,
        owner: &str,
        name: &str,
        pr_number: u64,
        body: &str,
    ) -> Result<ReviewComment, GithubError> {
        validate_segment("owner", owner)?;
        validate_segment("repo", name)?;
        let existing = self.find_review_comment(owner, name, pr_number).await?;
        if let Some(comment) = existing {
            let payload = CommentBody { body };
            let url = format!(
                "{}/repos/{owner}/{name}/issues/comments/{}",
                self.base_url, comment.id
            );
            let request = self
                .http
                .patch(&url)
                .bearer_auth(&self.token.0)
                .header(reqwest::header::ACCEPT, "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28")
                .json(&payload);
            let wire: CommentWire = self.execute_json(request).await?;
            Ok(ReviewComment {
                id: wire.id,
                html_url: wire.html_url.unwrap_or_default(),
                created: false,
            })
        } else {
            self.create_issue_comment(owner, name, pr_number, body)
                .await
        }
    }

    /// Post a general conversation comment on a pull request (or issue):
    /// `POST /repos/{owner}/{repo}/issues/{number}/comments`.
    pub async fn create_issue_comment(
        &self,
        owner: &str,
        name: &str,
        pr_number: u64,
        body: &str,
    ) -> Result<ReviewComment, GithubError> {
        validate_segment("owner", owner)?;
        validate_segment("repo", name)?;
        let url = format!(
            "{}/repos/{owner}/{name}/issues/{pr_number}/comments",
            self.base_url
        );
        let payload = CommentBody { body };
        let request = self
            .http
            .post(&url)
            .bearer_auth(&self.token.0)
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .json(&payload);
        let wire: CommentWire = self.execute_json(request).await?;
        Ok(ReviewComment {
            id: wire.id,
            html_url: wire.html_url.unwrap_or_default(),
            created: true,
        })
    }

    /// Post an inline review comment on a pull request:
    /// `POST /repos/{owner}/{repo}/pulls/{number}/comments`.
    ///
    /// Sends `line`/`side` (and `start_line`/`start_side` when set); the
    /// deprecated `position` field is never sent. A half-set
    /// `start_line`/`start_side` pair, or a `side`/`start_side` other than
    /// `LEFT`/`RIGHT`, is rejected with [`GithubError::InvalidInput`]
    /// before any request is sent.
    pub async fn create_pull_request_comment(
        &self,
        owner: &str,
        name: &str,
        pr_number: u64,
        request_body: &PullRequestCommentRequest,
    ) -> Result<ReviewComment, GithubError> {
        validate_segment("owner", owner)?;
        validate_segment("repo", name)?;
        if request_body.start_line.is_some() != request_body.start_side.is_some() {
            return Err(GithubError::InvalidInput(
                "start_line and start_side must be set together".to_owned(),
            ));
        }
        if !matches!(request_body.side.as_str(), "LEFT" | "RIGHT") {
            return Err(GithubError::InvalidInput(
                "side must be LEFT or RIGHT".to_owned(),
            ));
        }
        if let Some(start_side) = request_body.start_side.as_deref()
            && !matches!(start_side, "LEFT" | "RIGHT")
        {
            return Err(GithubError::InvalidInput(
                "start_side must be LEFT or RIGHT".to_owned(),
            ));
        }
        let url = format!(
            "{}/repos/{owner}/{name}/pulls/{pr_number}/comments",
            self.base_url
        );
        let request = self
            .http
            .post(&url)
            .bearer_auth(&self.token.0)
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .json(request_body);
        let wire: CommentWire = self.execute_json(request).await?;
        Ok(ReviewComment {
            id: wire.id,
            html_url: wire.html_url.unwrap_or_default(),
            created: true,
        })
    }

    async fn find_review_comment(
        &self,
        owner: &str,
        name: &str,
        pr_number: u64,
    ) -> Result<Option<CommentWire>, GithubError> {
        let mut page = 1u32;
        loop {
            let url = format!(
                "{}/repos/{owner}/{name}/issues/{pr_number}/comments?per_page={COMMENTS_PER_PAGE}&page={page}",
                self.base_url
            );
            let request = self
                .http
                .get(&url)
                .bearer_auth(&self.token.0)
                .header(reqwest::header::ACCEPT, "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28");
            let response = self.execute(request).await?;
            let has_next_link = response
                .headers()
                .get(reqwest::header::LINK)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.contains("rel=\"next\""));
            let text = response
                .text()
                .await
                .map_err(|e| GithubError::Transport(redact(&e.to_string(), &self.token.0)))?;
            let comments: Vec<CommentWire> = parse_json(&text, &self.token.0)?;
            let count = comments.len();
            if let Some(found) = comments.into_iter().find(is_own_review_comment) {
                return Ok(Some(found));
            }
            let exhausted = !has_next_link && count < COMMENTS_PER_PAGE as usize;
            if exhausted {
                return Ok(None);
            }
            if page >= MAX_COMMENT_PAGES {
                return Err(scan_incomplete_error());
            }
            page += 1;
        }
    }
}

/// One issue/PR conversation comment as fetched for feedback ingestion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueComment {
    /// Comment ID.
    pub id: u64,
    /// Comment body (empty when the API omits it).
    pub body: String,
    /// Web URL of the comment.
    pub html_url: String,
    /// Author association as returned by the API, when present.
    pub author_association: Option<String>,
    /// Author kind (`User`, `Bot`, ...) as returned by the API, when present.
    pub user_type: Option<String>,
}

/// Request body for [`GithubClient::create_pull_request_comment`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PullRequestCommentRequest {
    /// Comment text.
    pub body: String,
    /// Commit SHA the comment anchors to.
    pub commit_id: String,
    /// Path of the file being commented on.
    pub path: String,
    /// Line number in `path` (the end line for a multi-line comment).
    pub line: u64,
    /// Side of the diff: `LEFT` or `RIGHT`.
    pub side: String,
    /// First line of a multi-line comment; omitted from the wire when `None`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_line: Option<u64>,
    /// Side of `start_line`; omitted from the wire when `None`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub start_side: Option<String>,
}

impl GithubClient {
    /// List PR conversation comments for feedback ingestion: pages of
    /// 100 in order, following `Link` pagination to completion (see
    /// [`GithubClient::upsert_review_comment`]); exceeding the
    /// [`MAX_COMMENT_PAGES`] safety bound is an error, not a partial list.
    pub async fn list_issue_comments(
        &self,
        owner: &str,
        name: &str,
        pr_number: u64,
    ) -> Result<Vec<IssueComment>, GithubError> {
        validate_segment("owner", owner)?;
        validate_segment("repo", name)?;
        let base = format!(
            "{}/repos/{owner}/{name}/issues/{pr_number}/comments",
            self.base_url
        );
        self.list_comments(&base).await
    }

    /// List inline PR review comments: pages of 100 in order, following
    /// `Link` pagination to completion (see
    /// [`GithubClient::list_issue_comments`]); exceeding the
    /// [`MAX_COMMENT_PAGES`] safety bound is an error, not a partial list.
    pub async fn list_pull_request_comments(
        &self,
        owner: &str,
        name: &str,
        pr_number: u64,
    ) -> Result<Vec<IssueComment>, GithubError> {
        validate_segment("owner", owner)?;
        validate_segment("repo", name)?;
        let base = format!(
            "{}/repos/{owner}/{name}/pulls/{pr_number}/comments",
            self.base_url
        );
        self.list_comments(&base).await
    }

    async fn list_comments(
        &self,
        comments_base_url: &str,
    ) -> Result<Vec<IssueComment>, GithubError> {
        let mut out = Vec::new();
        let mut page = 1u32;
        loop {
            let url = format!("{comments_base_url}?per_page={COMMENTS_PER_PAGE}&page={page}");
            let request = self
                .http
                .get(&url)
                .bearer_auth(&self.token.0)
                .header(reqwest::header::ACCEPT, "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28");
            let response = self.execute(request).await?;
            let has_next_link = response
                .headers()
                .get(reqwest::header::LINK)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.contains("rel=\"next\""));
            let text = response
                .text()
                .await
                .map_err(|e| GithubError::Transport(redact(&e.to_string(), &self.token.0)))?;
            let comments: Vec<CommentWire> = parse_json(&text, &self.token.0)?;
            let count = comments.len();
            out.extend(comments.into_iter().map(|c| IssueComment {
                id: c.id,
                body: c.body.unwrap_or_default(),
                html_url: c.html_url.unwrap_or_default(),
                author_association: c.author_association,
                user_type: c.user.and_then(|u| u.user_type),
            }));
            let exhausted = !has_next_link && count < COMMENTS_PER_PAGE as usize;
            if exhausted {
                return Ok(out);
            }
            if page >= MAX_COMMENT_PAGES {
                return Err(scan_incomplete_error());
            }
            page += 1;
        }
    }
}

/// Outcome of [`GithubClient::upsert_review_comment`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewComment {
    /// Comment ID.
    pub id: u64,
    /// Web URL of the comment.
    pub html_url: String,
    /// True when a new comment was posted; false when one was updated.
    pub created: bool,
}

fn scan_incomplete_error() -> GithubError {
    GithubError::Transport(format!(
        "comment scan incomplete: exceeded {MAX_COMMENT_PAGES} pages"
    ))
}

fn is_own_review_comment(comment: &CommentWire) -> bool {
    let body = comment.body.as_deref().unwrap_or_default();
    if !body.contains(crate::REVIEW_MARKER) {
        return false;
    }
    let is_bot = comment
        .user
        .as_ref()
        .and_then(|u| u.user_type.as_deref())
        .is_some_and(|t| t.eq_ignore_ascii_case("Bot"));
    let is_collaborator = comment
        .author_association
        .as_deref()
        .is_some_and(crate::is_collaborator);
    is_bot || is_collaborator
}
