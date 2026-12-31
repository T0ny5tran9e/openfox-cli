//! GitHub forge implementation (REST API). Uses line/side anchoring, never `position`.

use std::fmt;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::error::{ForgeError, redact, trim_message};
use crate::{
    ExistingComment, Forge, ForgeReview, Issue, MarkerHit, PrFile, PrMeta, RepoRef, ReviewComment,
    ReviewEvent, ReviewThread, SubmittedReview, UpsertedComment,
};

/// Hidden marker name prefix used for marker scanning.
pub const DEFAULT_MARKER: &str = "<!-- openfox:review -->";
const DEFAULT_BASE_URL: &str = "https://api.github.com";
const COMMENTS_PER_PAGE: u32 = 100;
const MAX_COMMENT_PAGES: u32 = 10_000;

/// A redacted token wrapper.
struct GithubToken(String);

impl fmt::Debug for GithubToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("GithubToken(***)")
    }
}

/// GitHub REST API client implementing [`Forge`].
pub struct GithubForge {
    http: reqwest::Client,
    base_url: String,
    token: GithubToken,
}

impl fmt::Debug for GithubForge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GithubForge")
            .field("base_url", &self.base_url)
            .field("token", &self.token)
            .finish_non_exhaustive()
    }
}

impl GithubForge {
    /// Create a client for `base_url` with `token`.
    pub fn new(token: impl Into<String>, base_url: impl Into<String>) -> Result<Self, ForgeError> {
        let token = token.into();
        if token.trim().is_empty() {
            return Err(ForgeError::MissingToken);
        }
        let base_url = base_url.into();
        let base_url = base_url.trim().trim_end_matches('/').to_owned();
        if !(base_url.starts_with("https://") || base_url.starts_with("http://")) {
            return Err(ForgeError::InvalidInput(redact(
                &format!("base_url must be http(s): {base_url}"),
                &token,
            )));
        }
        let http = reqwest::Client::builder()
            .user_agent("openfox")
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| ForgeError::Transport(redact(&e.to_string(), &token)))?;
        Ok(Self {
            http,
            base_url,
            token: GithubToken(token),
        })
    }

    /// Create a client using `GITHUB_TOKEN` and the default base URL.
    pub fn from_env() -> Result<Self, ForgeError> {
        let token = std::env::var("GITHUB_TOKEN")
            .ok()
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
            .ok_or(ForgeError::MissingToken)?;
        Self::new(token, DEFAULT_BASE_URL)
    }

    /// Base URL (no token).
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    fn get(&self, url: &str) -> reqwest::RequestBuilder {
        self.http
            .get(url)
            .bearer_auth(&self.token.0)
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
    }

    async fn get_json<T: DeserializeOwned>(&self, url: &str) -> Result<T, ForgeError> {
        self.execute_json(self.get(url)).await
    }

    async fn execute_json<T: DeserializeOwned>(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<T, ForgeError> {
        let response = self.execute(request).await?;
        let text = response
            .text()
            .await
            .map_err(|e| ForgeError::Transport(redact(&e.to_string(), &self.token.0)))?;
        parse_json(&text, &self.token.0)
    }

    async fn execute(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, ForgeError> {
        let response = request
            .send()
            .await
            .map_err(|e| ForgeError::Transport(redact(&e.to_string(), &self.token.0)))?;
        if response.status().is_success() {
            return Ok(response);
        }
        let status = response.status().as_u16();
        let retry_after_header = response
            .headers()
            .get(reqwest::header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok());
        let remaining = response
            .headers()
            .get("x-ratelimit-remaining")
            .and_then(|v| v.to_str().ok())
            .map(str::to_owned);
        let rate_limited = status == 429
            || (status == 403
                && (retry_after_header.is_some() || remaining.as_deref() == Some("0")));
        let body = response.text().await.unwrap_or_default();
        let message = api_message(&body, &self.token.0);
        Err(if rate_limited {
            let retry_after_secs = retry_after_header.or_else(|| rate_limit_reset_delay(&body));
            ForgeError::RateLimited {
                message,
                retry_after_secs,
            }
        } else {
            match status {
                401 => ForgeError::Authentication(message),
                403 => ForgeError::Forbidden(message),
                404 => ForgeError::NotFound(message),
                500..=599 => ForgeError::Server { status, message },
                _ => ForgeError::UnexpectedStatus { status, message },
            }
        })
    }
}

impl Forge for GithubForge {
    async fn get_pr_meta(&self, repo: &RepoRef, number: u64) -> Result<PrMeta, ForgeError> {
        validate_segment("owner", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        let url = format!(
            "{}/repos/{}/{}/pulls/{number}",
            self.base_url, repo.owner, repo.name
        );
        let wire: PullRequestWire = self.get_json(&url).await?;
        Ok(PrMeta {
            number: wire.number,
            head_sha: wire.head.sha,
            base_sha: wire.base.sha,
            state: wire.state,
            html_url: wire.html_url,
        })
    }

    async fn get_pr_diff(&self, repo: &RepoRef, number: u64) -> Result<String, ForgeError> {
        validate_segment("owner", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        let url = format!(
            "{}/repos/{}/{}/pulls/{number}",
            self.base_url, repo.owner, repo.name
        );
        let request = self
            .http
            .get(&url)
            .bearer_auth(&self.token.0)
            .header(reqwest::header::ACCEPT, "application/vnd.github.diff")
            .header("X-GitHub-Api-Version", "2022-11-28");
        let response = self.execute(request).await?;
        response
            .text()
            .await
            .map_err(|e| ForgeError::Transport(redact(&e.to_string(), &self.token.0)))
    }

    async fn list_pr_files(&self, repo: &RepoRef, number: u64) -> Result<Vec<PrFile>, ForgeError> {
        validate_segment("owner", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        let mut out = Vec::new();
        let mut page = 1u32;
        loop {
            let url = format!(
                "{}/repos/{}/{}/pulls/{number}/files?per_page={COMMENTS_PER_PAGE}&page={page}",
                self.base_url, repo.owner, repo.name
            );
            let response = self.execute(self.get(&url)).await?;
            let has_next = has_next_link(&response);
            let text = response
                .text()
                .await
                .map_err(|e| ForgeError::Transport(redact(&e.to_string(), &self.token.0)))?;
            let rows: Vec<PrFileWire> = parse_json(&text, &self.token.0)?;
            let count = rows.len();
            out.extend(rows.into_iter().map(|r| PrFile {
                path: r.filename,
                patch: r.patch,
            }));
            if (!has_next && count < COMMENTS_PER_PAGE as usize) || page >= MAX_COMMENT_PAGES {
                if has_next && page >= MAX_COMMENT_PAGES {
                    return Err(ForgeError::InvalidInput(
                        "file listing pagination incomplete (safety bound reached)".to_owned(),
                    ));
                }
                return Ok(out);
            }
            page += 1;
        }
    }

    async fn fetch_issue(&self, repo: &RepoRef, number: u64) -> Result<Issue, ForgeError> {
        validate_segment("owner", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        let url = format!(
            "{}/repos/{}/{}/issues/{number}",
            self.base_url, repo.owner, repo.name
        );
        let wire: IssueWire = self.get_json(&url).await?;
        Ok(Issue {
            number: wire.number,
            title: wire.title.unwrap_or_default(),
            body: wire.body.unwrap_or_default(),
            state: wire.state.unwrap_or_default(),
        })
    }

    async fn search_code(&self, repo: &RepoRef, query: &str) -> Result<Vec<String>, ForgeError> {
        validate_segment("owner", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        let q = format!("{query} repo:{}/{}", repo.owner, repo.name);
        let url = format!(
            "{}/search/code?q={}&per_page=20",
            self.base_url,
            urlencoded(&q)
        );
        let request = self.get(&url).header(
            reqwest::header::ACCEPT,
            "application/vnd.github.text-match+json",
        );
        let wire: CodeSearchWire = self.execute_json(request).await?;
        Ok(wire.items.into_iter().map(|i| i.path).collect())
    }

    async fn upsert_summary_comment(
        &self,
        repo: &RepoRef,
        pr_number: u64,
        marker: &str,
        body: &str,
    ) -> Result<UpsertedComment, ForgeError> {
        validate_segment("owner", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        let comments = self.list_issue_comment_wires(repo, pr_number).await?;
        let existing = comments
            .into_iter()
            .find(|c| is_trusted_marker_comment(c, marker));
        if let Some(comment) = existing {
            let url = format!(
                "{}/repos/{}/{}/issues/comments/{}",
                self.base_url, repo.owner, repo.name, comment.id
            );
            let payload = CommentBodyWire { body };
            let request = self
                .http
                .patch(&url)
                .bearer_auth(&self.token.0)
                .header(reqwest::header::ACCEPT, "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28")
                .json(&payload);
            let wire: CommentWire = self.execute_json(request).await?;
            Ok(UpsertedComment {
                id: wire.id,
                html_url: wire.html_url.unwrap_or_default(),
                created: false,
            })
        } else {
            let url = format!(
                "{}/repos/{}/{}/issues/{pr_number}/comments",
                self.base_url, repo.owner, repo.name
            );
            let payload = CommentBodyWire { body };
            let request = self
                .http
                .post(&url)
                .bearer_auth(&self.token.0)
                .header(reqwest::header::ACCEPT, "application/vnd.github+json")
                .header("X-GitHub-Api-Version", "2022-11-28")
                .json(&payload);
            let wire: CommentWire = self.execute_json(request).await?;
            Ok(UpsertedComment {
                id: wire.id,
                html_url: wire.html_url.unwrap_or_default(),
                created: true,
            })
        }
    }

    async fn submit_review(
        &self,
        repo: &RepoRef,
        pr_number: u64,
        review: &ForgeReview,
    ) -> Result<SubmittedReview, ForgeError> {
        validate_segment("owner", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        if review.commit_id.trim().is_empty() {
            return Err(ForgeError::InvalidInput(
                "commit_id must not be empty".to_owned(),
            ));
        }
        if !matches!(review.event, ReviewEvent::Comment) {
            return Err(ForgeError::InvalidInput(
                "only COMMENT review event is supported".to_owned(),
            ));
        }

        // Stale-head guard: never post to a moved PR.
        let pr = self.get_pr_meta(repo, pr_number).await?;
        if pr.head_sha != review.commit_id {
            return Err(ForgeError::StaleHead {
                expected: review.commit_id.clone(),
                actual: pr.head_sha,
            });
        }

        let comments: Vec<ReviewCommentWire> = review
            .comments
            .iter()
            .map(review_comment_wire)
            .collect::<Result<_, _>>()?;

        let url = format!(
            "{}/repos/{}/{}/pulls/{pr_number}/reviews",
            self.base_url, repo.owner, repo.name
        );
        let payload = CreateReviewWire {
            commit_id: &review.commit_id,
            body: &review.body,
            event: review.event.as_str(),
            comments,
        };
        let request = self
            .http
            .post(&url)
            .bearer_auth(&self.token.0)
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .json(&payload);
        let wire: ReviewResponseWire = self.execute_json(request).await?;
        Ok(SubmittedReview {
            id: wire.id,
            html_url: wire.html_url.unwrap_or_default(),
        })
    }

    async fn list_comments(
        &self,
        repo: &RepoRef,
        pr_number: u64,
    ) -> Result<Vec<ExistingComment>, ForgeError> {
        let wires = self.list_issue_comment_wires(repo, pr_number).await?;
        Ok(wires
            .into_iter()
            .map(|c| {
                let bot_or_collaborator = is_trusted_author(&c);
                ExistingComment {
                    id: c.id,
                    body: c.body.unwrap_or_default(),
                    bot_or_collaborator,
                    html_url: c.html_url.unwrap_or_default(),
                }
            })
            .collect())
    }

    async fn read_marker(
        &self,
        repo: &RepoRef,
        pr_number: u64,
        marker_name: &str,
    ) -> Result<Option<MarkerHit>, ForgeError> {
        let wires = self.list_issue_comment_wires(repo, pr_number).await?;
        let found = wires
            .into_iter()
            .find(|c| is_trusted_marker_comment(c, marker_name));
        Ok(found.map(|c| parse_marker_hit(&c, marker_name)))
    }

    async fn list_threads(
        &self,
        _repo: &RepoRef,
        _pr_number: u64,
    ) -> Result<Vec<ReviewThread>, ForgeError> {
        Err(ForgeError::Unsupported(
            "github review thread listing requires GraphQL (not supported)".to_owned(),
        ))
    }

    async fn resolve_thread(&self, _repo: &RepoRef, _thread_id: &str) -> Result<(), ForgeError> {
        Err(ForgeError::Unsupported(
            "github review thread resolve requires GraphQL (not supported)".to_owned(),
        ))
    }

    async fn get_default_branch(&self, repo: &RepoRef) -> Result<String, ForgeError> {
        validate_segment("owner", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        let url = format!("{}/repos/{}/{}", self.base_url, repo.owner, repo.name);
        let wire: RepoWire = self.get_json(&url).await?;
        if wire.default_branch.trim().is_empty() {
            return Err(ForgeError::InvalidInput(
                "repository default_branch missing".to_owned(),
            ));
        }
        Ok(wire.default_branch)
    }

    async fn get_file_content(
        &self,
        repo: &RepoRef,
        path: &str,
        git_ref: &str,
    ) -> Result<String, ForgeError> {
        validate_segment("owner", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        if path.trim().is_empty() || path.starts_with('/') || path.contains("..") {
            return Err(ForgeError::InvalidInput("invalid file path".to_owned()));
        }
        let url = format!(
            "{}/repos/{}/{}/contents/{}?ref={}",
            self.base_url,
            repo.owner,
            repo.name,
            path.trim_start_matches('/'),
            urlencoded(git_ref)
        );
        let request = self
            .http
            .get(&url)
            .bearer_auth(&self.token.0)
            .header(reqwest::header::ACCEPT, "application/vnd.github.raw+json")
            .header("X-GitHub-Api-Version", "2022-11-28");
        let response = self.execute(request).await?;
        response
            .text()
            .await
            .map_err(|e| ForgeError::Transport(redact(&e.to_string(), &self.token.0)))
    }
}

impl GithubForge {
    async fn list_issue_comment_wires(
        &self,
        repo: &RepoRef,
        pr_number: u64,
    ) -> Result<Vec<CommentWire>, ForgeError> {
        validate_segment("owner", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        let mut out = Vec::new();
        let mut page = 1u32;
        loop {
            let url = format!(
                "{}/repos/{}/{}/issues/{pr_number}/comments?per_page={COMMENTS_PER_PAGE}&page={page}",
                self.base_url, repo.owner, repo.name
            );
            let response = self.execute(self.get(&url)).await?;
            let has_next = has_next_link(&response);
            let text = response
                .text()
                .await
                .map_err(|e| ForgeError::Transport(redact(&e.to_string(), &self.token.0)))?;
            let rows: Vec<CommentWire> = parse_json(&text, &self.token.0)?;
            let count = rows.len();
            out.extend(rows);
            if (!has_next && count < COMMENTS_PER_PAGE as usize) || page >= MAX_COMMENT_PAGES {
                if has_next && page >= MAX_COMMENT_PAGES {
                    return Err(ForgeError::InvalidInput(
                        "comment listing pagination incomplete (safety bound reached)".to_owned(),
                    ));
                }
                return Ok(out);
            }
            page += 1;
        }
    }
}

fn has_next_link(response: &reqwest::Response) -> bool {
    response
        .headers()
        .get(reqwest::header::LINK)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.contains("rel=\"next\""))
}

fn review_comment_wire(c: &ReviewComment) -> Result<ReviewCommentWire, ForgeError> {
    if c.line == 0 {
        return Err(ForgeError::InvalidInput(
            "inline comment line must be > 0".to_owned(),
        ));
    }
    if c.start_line.is_some() != c.start_side.is_some() {
        return Err(ForgeError::InvalidInput(
            "start_line and start_side must be set together".to_owned(),
        ));
    }
    if let (Some(sl), Some(_)) = (c.start_line, c.start_side) {
        if sl == 0 {
            return Err(ForgeError::InvalidInput(
                "start_line must be > 0".to_owned(),
            ));
        }
        if sl > c.line {
            return Err(ForgeError::InvalidInput(
                "start_line must be <= line".to_owned(),
            ));
        }
    }
    Ok(ReviewCommentWire {
        path: c.path.clone(),
        body: c.body.clone(),
        line: c.line,
        side: c.side.as_str().to_owned(),
        start_line: c.start_line,
        start_side: c.start_side.map(|s| s.as_str().to_owned()),
    })
}

fn is_trusted_author(comment: &CommentWire) -> bool {
    let assoc = comment
        .author_association
        .as_deref()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let assoc_ok = matches!(assoc.as_str(), "OWNER" | "MEMBER" | "COLLABORATOR");
    let bot = comment
        .user
        .as_ref()
        .and_then(|u| u.kind.as_deref())
        .is_some_and(|k| k.eq_ignore_ascii_case("Bot"));
    assoc_ok || bot
}

fn is_trusted_marker_comment(comment: &CommentWire, marker: &str) -> bool {
    let body = comment.body.as_deref().unwrap_or_default();
    is_trusted_author(comment) && body.contains(marker)
}

fn parse_marker_hit(comment: &CommentWire, marker_name: &str) -> MarkerHit {
    let body = comment.body.as_deref().unwrap_or_default();
    let mut head_sha = None;
    let mut fingerprints = Vec::new();
    for line in body.lines() {
        let trimmed = line.trim();
        if let Some(v) = trimmed.strip_prefix("head_sha:") {
            let v = v.trim();
            if !v.is_empty() {
                head_sha = Some(v.to_owned());
            }
        } else if let Some(v) = trimmed.strip_prefix("fingerprints:") {
            fingerprints = v
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .collect();
        } else if let Some(v) = trimmed.strip_prefix("<!--")
            && trimmed.contains(
                marker_name
                    .trim_start_matches("<!--")
                    .trim_end_matches("-->")
                    .trim(),
            )
        {
            // also support inline <!-- openfox:review head_sha=... fingerprints=... -->
            // keep simple: parse key=value tokens
            let inner = v.trim_end_matches("-->").trim();
            for token in inner.split_whitespace() {
                if let Some((k, val)) = token.split_once('=') {
                    match k {
                        "head_sha" => {
                            if !val.is_empty() {
                                head_sha = Some(val.to_owned());
                            }
                        }
                        "fingerprints" => {
                            fingerprints = val
                                .split(',')
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(ToOwned::to_owned)
                                .collect();
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    MarkerHit {
        comment_id: comment.id,
        head_sha,
        fingerprints,
    }
}

fn parse_json<T: DeserializeOwned>(text: &str, token: &str) -> Result<T, ForgeError> {
    serde_json::from_str(text).map_err(|e| {
        ForgeError::Parse(redact(
            &format!("{e} at {}", &text.chars().take(120).collect::<String>()),
            token,
        ))
    })
}

fn api_message(body: &str, token: &str) -> String {
    let message = serde_json::from_str::<ApiErrorWire>(body)
        .ok()
        .and_then(|e| e.message)
        .unwrap_or_else(|| body.to_owned());
    trim_message(&redact(&message, token))
}

fn rate_limit_reset_delay(_body: &str) -> Option<u64> {
    // Keep minimal: rely on Retry-After header when present.
    None
}

/// Render a GitHub inline suggestion block (committable suggestion).
///
/// The `replacement` is the exact replacement text for the comment's anchored
/// line range. The caller must only attach this to routed-inline findings and
/// must anchor the comment to the exact lines to replace; never auto-apply/push.
#[must_use]
pub fn format_suggestion_github(body: &str, replacement: &str) -> String {
    let body = body.trim_end();
    let replacement = replacement.trim_matches('\n');
    format!("{body}\n\n```suggestion\n{replacement}\n```\n")
}

/// Render a non-GitHub fenced diff suggestion (no apply semantics claimed).
///
/// Used for forges that do not support GitHub `suggestion` blocks. The caller
/// must only attach this to routed-inline findings; never auto-apply/push.
#[must_use]
pub fn format_suggestion_fenced_diff(body: &str, replacement: &str) -> String {
    let body = body.trim_end();
    let replacement = replacement.trim_matches('\n');
    format!("{body}\n\n```diff\n{replacement}\n```\n")
}

fn validate_segment(name: &str, value: &str) -> Result<(), ForgeError> {
    if value.is_empty() {
        return Err(ForgeError::InvalidInput(format!(
            "{name} must not be empty"
        )));
    }
    if value == "." || value == ".." || value.contains('/') || value.contains('\\') {
        return Err(ForgeError::InvalidInput(format!(
            "{name} contains invalid path characters"
        )));
    }
    if value.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(ForgeError::InvalidInput(format!(
            "{name} contains invalid whitespace/control characters"
        )));
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
struct PullRequestWire {
    number: u64,
    html_url: String,
    state: String,
    base: RefWire,
    head: RefWire,
}

#[derive(Debug, Deserialize)]
struct RefWire {
    sha: String,
}

#[derive(Debug, Deserialize)]
struct PrFileWire {
    filename: String,
    patch: Option<String>,
}

#[derive(Debug, Deserialize)]
struct IssueWire {
    number: u64,
    title: Option<String>,
    body: Option<String>,
    state: Option<String>,
}

#[derive(Debug, Deserialize)]
struct CommentWire {
    id: u64,
    body: Option<String>,
    html_url: Option<String>,
    author_association: Option<String>,
    user: Option<CommentUserWire>,
}

#[derive(Debug, Deserialize)]
struct CommentUserWire {
    #[serde(rename = "type")]
    kind: Option<String>,
}

#[derive(Debug, Serialize)]
struct CommentBodyWire<'a> {
    body: &'a str,
}

#[derive(Debug, Serialize)]
struct CreateReviewWire<'a> {
    commit_id: &'a str,
    body: &'a str,
    event: &'a str,
    comments: Vec<ReviewCommentWire>,
}

#[derive(Debug, Serialize)]
struct ReviewCommentWire {
    path: String,
    body: String,
    line: u64,
    side: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    start_line: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    start_side: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ReviewResponseWire {
    id: u64,
    html_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ApiErrorWire {
    message: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RepoWire {
    default_branch: String,
}

#[derive(Debug, Deserialize)]
struct CodeSearchWire {
    #[serde(default)]
    items: Vec<CodeSearchItemWire>,
}

#[derive(Debug, Deserialize)]
struct CodeSearchItemWire {
    path: String,
}

fn urlencoded(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(b));
            }
            b' ' => out.push_str("%20"),
            _ => {
                out.push('%');
                out.push_str(&format!("{b:02X}"));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_suggestion_github_exact_block() {
        let body = "Use the helper instead.";
        let replacement = "let total = compute_total(items);";
        let rendered = format_suggestion_github(body, replacement);
        assert_eq!(
            rendered,
            "Use the helper instead.\n\n```suggestion\nlet total = compute_total(items);\n```\n"
        );
    }

    #[test]
    fn format_suggestion_github_multiline() {
        let body = "Fix both lines.";
        let replacement = "let a = 1;\nlet b = 2;";
        let rendered = format_suggestion_github(body, replacement);
        assert!(rendered.contains("```suggestion\nlet a = 1;\nlet b = 2;\n```"));
        assert!(rendered.starts_with("Fix both lines.\n\n"));
    }

    #[test]
    fn format_suggestion_fenced_diff_no_apply() {
        let body = "Consider this change.";
        let replacement = "-old\n+new";
        let rendered = format_suggestion_fenced_diff(body, replacement);
        assert_eq!(
            rendered,
            "Consider this change.\n\n```diff\n-old\n+new\n```\n"
        );
        assert!(!rendered.contains("```suggestion"));
    }
}
