//! Gitea/Forgejo forge implementation (REST API v1).
//!
//! Uses diff `new_position`/`old_position` (commentable diff line index),
//! never GitHub `line/side` fields. Positions are computed via the anchor
//! port's position mode (`map_line_to_position`).

use std::fmt;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::anchor::{DemotedComment, map_line_to_position, render_demoted_section};
use crate::error::{ForgeError, redact, trim_message};
use crate::{
    CommentSide, ExistingComment, Forge, ForgeReview, Issue, MarkerHit, PrFile, PrMeta, RepoRef,
    ReviewComment, ReviewEvent, ReviewThread, SubmittedReview, UpsertedComment,
};

const DEFAULT_BASE_URL: &str = "https://gitea.com";
const PER_PAGE: u32 = 50;
const MAX_PAGES: u32 = 10_000;

/// A redacted token wrapper.
struct GiteaToken(String);

impl fmt::Debug for GiteaToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("GiteaToken(***)")
    }
}

/// Gitea/Forgejo REST API client implementing [`Forge`].
///
/// One implementation serves both Gitea and Forgejo (same API surface for the
/// operations used here). The `base_url` points at the instance origin (no
/// `/api/v1` suffix).
pub struct GiteaForge {
    http: reqwest::Client,
    base_url: String,
    token: GiteaToken,
}

impl fmt::Debug for GiteaForge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GiteaForge")
            .field("base_url", &self.base_url)
            .field("token", &self.token)
            .finish_non_exhaustive()
    }
}

impl GiteaForge {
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
            token: GiteaToken(token),
        })
    }

    /// Create a client using `FORGEJO_TOKEN` or `GITEA_TOKEN` and the default base URL.
    pub fn from_env() -> Result<Self, ForgeError> {
        let token = std::env::var("FORGEJO_TOKEN")
            .ok()
            .or_else(|| std::env::var("GITEA_TOKEN").ok())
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
            .header("Authorization", format!("token {}", self.token.0))
            .header(reqwest::header::ACCEPT, "application/json")
    }

    fn post(&self, url: &str) -> reqwest::RequestBuilder {
        self.http
            .post(url)
            .header("Authorization", format!("token {}", self.token.0))
            .header(reqwest::header::ACCEPT, "application/json")
    }

    fn patch(&self, url: &str) -> reqwest::RequestBuilder {
        self.http
            .patch(url)
            .header("Authorization", format!("token {}", self.token.0))
            .header(reqwest::header::ACCEPT, "application/json")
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
        let body = response.text().await.unwrap_or_default();
        let message = api_message(&body, &self.token.0);
        Err(if status == 429 {
            ForgeError::RateLimited {
                message,
                retry_after_secs: retry_after_header,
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
impl Forge for GiteaForge {
    async fn get_pr_meta(&self, repo: &RepoRef, number: u64) -> Result<PrMeta, ForgeError> {
        validate_segment("owner", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        let url = format!(
            "{}/api/v1/repos/{}/{}/pulls/{number}",
            self.base_url, repo.owner, repo.name
        );
        let wire: PullRequestWire = self.execute_json(self.get(&url)).await?;
        Ok(PrMeta {
            number: wire.number.unwrap_or(number),
            head_sha: wire
                .head
                .as_ref()
                .and_then(|h| h.sha.clone())
                .unwrap_or_default(),
            base_sha: wire
                .base
                .as_ref()
                .and_then(|b| b.sha.clone())
                .unwrap_or_default(),
            state: wire.state.unwrap_or_default(),
            html_url: wire.html_url.unwrap_or_default(),
        })
    }

    async fn get_pr_diff(&self, repo: &RepoRef, number: u64) -> Result<String, ForgeError> {
        validate_segment("owner", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        let url = format!(
            "{}/api/v1/repos/{}/{}/pulls/{number}.diff",
            self.base_url, repo.owner, repo.name
        );
        let response = self.execute(self.get(&url)).await?;
        response
            .text()
            .await
            .map_err(|e| ForgeError::Transport(redact(&e.to_string(), &self.token.0)))
    }

    async fn list_pr_files(&self, repo: &RepoRef, number: u64) -> Result<Vec<PrFile>, ForgeError> {
        validate_segment("owner", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        // Gitea exposes PR files; keep it simple and fetch once (most PRs small).
        let mut out = Vec::new();
        let mut page = 1u32;
        loop {
            let url = format!(
                "{}/api/v1/repos/{}/{}/pulls/{number}/files?limit={PER_PAGE}&page={page}",
                self.base_url, repo.owner, repo.name
            );
            let rows: Vec<PrFileWire> = self.execute_json(self.get(&url)).await?;
            let count = rows.len();
            out.extend(rows.into_iter().map(|r| PrFile {
                path: r.filename.unwrap_or_default(),
                patch: r.patch,
            }));
            if count < PER_PAGE as usize || page >= MAX_PAGES {
                if count >= PER_PAGE as usize && page >= MAX_PAGES {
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
            "{}/api/v1/repos/{}/{}/issues/{number}",
            self.base_url, repo.owner, repo.name
        );
        let wire: IssueWire = self.execute_json(self.get(&url)).await?;
        Ok(Issue {
            number: wire.number.unwrap_or(number),
            title: wire.title.unwrap_or_default(),
            body: wire.body.unwrap_or_default(),
            state: wire.state.unwrap_or_default(),
        })
    }

    async fn search_code(&self, _repo: &RepoRef, _query: &str) -> Result<Vec<String>, ForgeError> {
        Err(ForgeError::Unsupported(
            "gitea code search not supported by this adapter".to_owned(),
        ))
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
                "{}/api/v1/repos/{}/{}/issues/comments/{}",
                self.base_url, repo.owner, repo.name, comment.id
            );
            let payload = CommentBodyWire { body };
            let wire: CommentWire = self.execute_json(self.patch(&url).json(&payload)).await?;
            Ok(UpsertedComment {
                id: wire.id,
                html_url: wire.html_url.unwrap_or_default(),
                created: false,
            })
        } else {
            let url = format!(
                "{}/api/v1/repos/{}/{}/issues/{pr_number}/comments",
                self.base_url, repo.owner, repo.name
            );
            let payload = CommentBodyWire { body };
            let wire: CommentWire = self.execute_json(self.post(&url).json(&payload)).await?;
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

        // Fetch file patches so we can compute diff positions.
        let files = self.list_pr_files(repo, pr_number).await?;

        let mut anchored: Vec<GiteaReviewCommentWire> = Vec::new();
        let mut demoted: Vec<DemotedComment> = Vec::new();

        for c in &review.comments {
            match anchor_to_gitea_position(c, &files) {
                Ok(wire) => anchored.push(wire),
                Err(reason) => demoted.push(DemotedComment {
                    path: c.path.clone(),
                    line: c.line,
                    side: Some(c.side),
                    body: c.body.clone(),
                    reason,
                }),
            }
        }

        let mut body = review.body.clone();
        let demoted_section = render_demoted_section(&demoted);
        if !demoted_section.is_empty() {
            body.push_str(&demoted_section);
        }

        let url = format!(
            "{}/api/v1/repos/{}/{}/pulls/{pr_number}/reviews",
            self.base_url, repo.owner, repo.name
        );
        let payload = CreateReviewWire {
            body,
            commit_id: review.commit_id.clone(),
            event: review.event.as_str().to_owned(),
            comments: anchored,
        };
        let wire: ReviewResponseWire = self.execute_json(self.post(&url).json(&payload)).await?;
        Ok(SubmittedReview {
            id: wire.id.unwrap_or(0),
            html_url: wire.html_url.unwrap_or_else(|| pr.html_url.clone()),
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
            "gitea review thread listing not supported by this adapter".to_owned(),
        ))
    }

    async fn resolve_thread(&self, _repo: &RepoRef, _thread_id: &str) -> Result<(), ForgeError> {
        Err(ForgeError::Unsupported(
            "gitea review thread resolve not supported by this adapter".to_owned(),
        ))
    }

    async fn get_default_branch(&self, repo: &RepoRef) -> Result<String, ForgeError> {
        validate_segment("owner", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        let url = format!(
            "{}/api/v1/repos/{}/{}",
            self.base_url, repo.owner, repo.name
        );
        let wire: RepoWire = self.execute_json(self.get(&url)).await?;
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
        let encoded_path = urlencoded_path(path.trim_start_matches('/'));
        let url = format!(
            "{}/api/v1/repos/{}/{}/raw/{}?ref={}",
            self.base_url,
            repo.owner,
            repo.name,
            encoded_path,
            urlencoded(git_ref)
        );
        let response = self.execute(self.get(&url)).await?;
        response
            .text()
            .await
            .map_err(|e| ForgeError::Transport(redact(&e.to_string(), &self.token.0)))
    }
}

impl GiteaForge {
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
                "{}/api/v1/repos/{}/{}/issues/{pr_number}/comments?limit={PER_PAGE}&page={page}",
                self.base_url, repo.owner, repo.name
            );
            let rows: Vec<CommentWire> = self.execute_json(self.get(&url)).await?;
            let count = rows.len();
            out.extend(rows);
            if count < PER_PAGE as usize || page >= MAX_PAGES {
                if count >= PER_PAGE as usize && page >= MAX_PAGES {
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

/// Map a review comment to a Gitea position-anchored wire comment.
///
/// Returns `Err(reason)` when the comment cannot be anchored and must be
/// demoted to the summary body.
fn anchor_to_gitea_position(
    c: &ReviewComment,
    files: &[PrFile],
) -> Result<GiteaReviewCommentWire, String> {
    if c.line == 0 {
        return Err("invalid_line".to_owned());
    }
    if c.start_line.is_some() != c.start_side.is_some() {
        return Err("start_line_start_side_mismatch".to_owned());
    }

    let patch = files
        .iter()
        .find(|f| f.path == c.path)
        .and_then(|f| f.patch.as_deref())
        .ok_or_else(|| "patch_not_found".to_owned())?;

    // Verify optional start line is commentable (Gitea has no range wire field,
    // but we must not place an anchor whose declared range is invalid).
    if let (Some(start_line), Some(start_side)) = (c.start_line, c.start_side) {
        if start_line > c.line {
            return Err("start_line_after_end_line".to_owned());
        }
        if map_line_to_position(patch, start_line, start_side).is_none() {
            return Err("start_line_not_commentable".to_owned());
        }
    }

    let pos = map_line_to_position(patch, c.line, c.side)
        .ok_or_else(|| "line_not_commentable".to_owned())?;

    let (new_position, old_position) = match c.side {
        CommentSide::Right => (pos, 0),
        CommentSide::Left => (0, pos),
    };

    Ok(GiteaReviewCommentWire {
        body: c.body.clone(),
        path: c.path.clone(),
        new_position,
        old_position,
    })
}

fn is_trusted_author(c: &CommentWire) -> bool {
    c.user
        .as_ref()
        .is_some_and(|u| u.is_bot() || u.is_trusted_assoc())
}

fn is_trusted_marker_comment(c: &CommentWire, marker: &str) -> bool {
    let body = c.body.as_deref().unwrap_or("");
    body.contains(marker) && is_trusted_author(c)
}

fn parse_marker_hit(c: &CommentWire, marker_name: &str) -> MarkerHit {
    let body = c.body.as_deref().unwrap_or("");
    let mut head_sha = None;
    let mut fingerprints = Vec::new();
    for line in body.lines() {
        let line = line.trim();
        if let Some(v) = line.strip_prefix("head_sha:") {
            let v = v.trim();
            if !v.is_empty() {
                head_sha = Some(v.to_owned());
            }
        } else if let Some(v) = line.strip_prefix("fingerprints:") {
            fingerprints = v
                .split(',')
                .map(|s| s.trim().to_owned())
                .filter(|s| !s.is_empty())
                .collect();
        }
    }
    let _ = marker_name;
    MarkerHit {
        comment_id: c.id,
        head_sha,
        fingerprints,
    }
}

fn validate_segment(name: &str, value: &str) -> Result<(), ForgeError> {
    if value.is_empty() {
        return Err(ForgeError::InvalidInput(format!(
            "{name} must not be empty"
        )));
    }
    if value == "." || value == ".." {
        return Err(ForgeError::InvalidInput(format!(
            "{name} must not be a dot path"
        )));
    }
    if value.contains('/') || value.contains('\\') {
        return Err(ForgeError::InvalidInput(format!(
            "{name} must be a single path segment"
        )));
    }
    if value.chars().any(|c| c.is_control()) {
        return Err(ForgeError::InvalidInput(format!(
            "{name} must not contain control characters"
        )));
    }
    Ok(())
}

fn urlencoded(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(b))
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn urlencoded_path(s: &str) -> String {
    // Encode segments but preserve '/' separators.
    s.split('/').map(urlencoded).collect::<Vec<_>>().join("/")
}

fn api_message(body: &str, token: &str) -> String {
    #[derive(Deserialize)]
    struct Msg {
        message: Option<serde_json::Value>,
        error: Option<String>,
    }
    if let Ok(m) = serde_json::from_str::<Msg>(body) {
        if let Some(v) = m.message {
            let s = match v {
                serde_json::Value::String(s) => s,
                other => other.to_string(),
            };
            return trim_message(&redact(&s, token));
        }
        if let Some(e) = m.error {
            return trim_message(&redact(&e, token));
        }
    }
    trim_message(&redact(body, token))
}

fn parse_json<T: DeserializeOwned>(text: &str, token: &str) -> Result<T, ForgeError> {
    serde_json::from_str(text)
        .map_err(|e| ForgeError::Parse(redact(&format!("{e}: {}", trim_message(text)), token)))
}

// ---- wire types (Gitea/Forgejo) ----
// Separate from GitHub wire structs: NEVER send line/side.

#[derive(Debug, Deserialize)]
struct PullRequestWire {
    number: Option<u64>,
    state: Option<String>,
    html_url: Option<String>,
    head: Option<RefWire>,
    base: Option<RefWire>,
}

#[derive(Debug, Deserialize)]
struct RefWire {
    sha: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PrFileWire {
    filename: Option<String>,
    #[serde(default)]
    patch: Option<String>,
}

#[derive(Debug, Deserialize)]
struct IssueWire {
    number: Option<u64>,
    title: Option<String>,
    body: Option<String>,
    state: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RepoWire {
    default_branch: String,
}

#[derive(Debug, Deserialize, Clone)]
struct CommentWire {
    id: u64,
    body: Option<String>,
    html_url: Option<String>,
    user: Option<UserWire>,
}

#[derive(Debug, Deserialize, Clone)]
struct UserWire {
    login: Option<String>,
    #[serde(default)]
    is_admin: Option<bool>,
    #[serde(default)]
    bot: Option<bool>,
}

impl UserWire {
    fn is_bot(&self) -> bool {
        if self.bot == Some(true) {
            return true;
        }
        let login = self.login.as_deref().unwrap_or("").to_ascii_lowercase();
        login == "openfox-bot" || login.ends_with("[bot]") || login.ends_with("-bot")
    }

    fn is_trusted_assoc(&self) -> bool {
        self.is_admin == Some(true)
    }
}

#[derive(Debug, Serialize)]
struct CommentBodyWire<'a> {
    body: &'a str,
}

#[derive(Debug, Serialize)]
struct CreateReviewWire {
    body: String,
    commit_id: String,
    event: String,
    comments: Vec<GiteaReviewCommentWire>,
}

/// Gitea inline review comment wire. Position-based only (no line/side).
#[derive(Debug, Serialize)]
struct GiteaReviewCommentWire {
    body: String,
    path: String,
    new_position: u64,
    old_position: u64,
}

#[derive(Debug, Deserialize)]
struct ReviewResponseWire {
    id: Option<u64>,
    html_url: Option<String>,
}
