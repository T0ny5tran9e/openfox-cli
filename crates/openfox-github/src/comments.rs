//! Artifact review-comment upsert: find the bot's marker comment, else post new.

use crate::client::{CommentBody, CommentWire, GithubClient, parse_json, validate_segment};
use crate::error::{GithubError, redact};

/// Maximum comment-list pages scanned by [`GithubClient::upsert_review_comment`]
/// at `per_page=100` (1000 comments) before creating a new comment.
pub const MAX_COMMENT_PAGES: u32 = 10;
const COMMENTS_PER_PAGE: u32 = 100;

impl GithubClient {
    /// Post the artifact comment, or update the existing one in place.
    ///
    /// Scans issue comments (`per_page=100`, page by page until the marker
    /// is found, a short page / absent `next` link ends the scan, capped
    /// at [`MAX_COMMENT_PAGES`] pages) for a comment carrying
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
        let payload = CommentBody { body };
        if let Some(comment) = existing {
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
            let url = format!(
                "{}/repos/{owner}/{name}/issues/{pr_number}/comments",
                self.base_url
            );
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
            if exhausted || page >= MAX_COMMENT_PAGES {
                return Ok(None);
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

impl GithubClient {
    /// List PR conversation comments for feedback ingestion: pages of
    /// 100 in order, following `Link` pagination, capped at
    /// [`MAX_COMMENT_PAGES`] pages (see [`GithubClient::upsert_review_comment`]).
    pub async fn list_issue_comments(
        &self,
        owner: &str,
        name: &str,
        pr_number: u64,
    ) -> Result<Vec<IssueComment>, GithubError> {
        validate_segment("owner", owner)?;
        validate_segment("repo", name)?;
        let mut out = Vec::new();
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
            out.extend(comments.into_iter().map(|c| IssueComment {
                id: c.id,
                body: c.body.unwrap_or_default(),
                html_url: c.html_url.unwrap_or_default(),
                author_association: c.author_association,
                user_type: c.user.and_then(|u| u.user_type),
            }));
            let exhausted = !has_next_link && count < COMMENTS_PER_PAGE as usize;
            if exhausted || page >= MAX_COMMENT_PAGES {
                return Ok(out);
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
