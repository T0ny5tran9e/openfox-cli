//! Bitbucket Cloud forge implementation (REST API 2.0).
//!
//! Cloud only (no Bitbucket Server/Data Center). Inline comments use
//! side-aware `inline` payloads; never send both `from` and `to`.

use std::fmt;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::anchor::{DemotedComment, is_commentable_line, render_demoted_section};
use crate::error::{ForgeError, redact, trim_message};
use crate::{
    CommentSide, ExistingComment, Forge, ForgeReview, Issue, MarkerHit, PrFile, PrMeta, RepoRef,
    ReviewComment, ReviewEvent, ReviewThread, SubmittedReview, UpsertedComment,
};

const DEFAULT_BASE_URL: &str = "https://api.bitbucket.org";
const DEFAULT_PAGELEN: u32 = 100;
const MAX_PAGES: u32 = 10_000;

/// A redacted token wrapper.
struct BitbucketToken(String);

impl fmt::Debug for BitbucketToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("BitbucketToken(***)")
    }
}

/// Bitbucket Cloud REST API client implementing [`Forge`].
pub struct BitbucketForge {
    http: reqwest::Client,
    base_url: String,
    token: BitbucketToken,
}

impl fmt::Debug for BitbucketForge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BitbucketForge")
            .field("base_url", &self.base_url)
            .field("token", &self.token)
            .finish_non_exhaustive()
    }
}

impl BitbucketForge {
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
            token: BitbucketToken(token),
        })
    }

    /// Create a client using `BITBUCKET_TOKEN` and the default base URL.
    pub fn from_env() -> Result<Self, ForgeError> {
        let token = std::env::var("BITBUCKET_TOKEN")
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
            .header(reqwest::header::ACCEPT, "application/json")
    }

    fn post(&self, url: &str) -> reqwest::RequestBuilder {
        self.http
            .post(url)
            .bearer_auth(&self.token.0)
            .header(reqwest::header::ACCEPT, "application/json")
    }

    fn put(&self, url: &str) -> reqwest::RequestBuilder {
        self.http
            .put(url)
            .bearer_auth(&self.token.0)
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
impl Forge for BitbucketForge {
    async fn get_pr_meta(&self, repo: &RepoRef, number: u64) -> Result<PrMeta, ForgeError> {
        validate_segment("workspace", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        let url = format!(
            "{}/2.0/repositories/{}/{}/pullrequests/{number}",
            self.base_url, repo.owner, repo.name
        );
        let wire: PrWire = self.execute_json(self.get(&url)).await?;
        let head_sha = wire
            .source
            .as_ref()
            .and_then(|s| s.commit.as_ref())
            .and_then(|c| c.hash.clone())
            .unwrap_or_default();
        let base_sha = wire
            .destination
            .as_ref()
            .and_then(|s| s.commit.as_ref())
            .and_then(|c| c.hash.clone())
            .unwrap_or_default();
        let html_url = wire
            .links
            .as_ref()
            .and_then(|l| l.html.as_ref())
            .and_then(|h| h.href.clone())
            .unwrap_or_default();
        Ok(PrMeta {
            number: wire.id.unwrap_or(number),
            head_sha,
            base_sha,
            state: wire.state.unwrap_or_default(),
            html_url,
        })
    }

    async fn get_pr_diff(&self, repo: &RepoRef, number: u64) -> Result<String, ForgeError> {
        validate_segment("workspace", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        let url = format!(
            "{}/2.0/repositories/{}/{}/pullrequests/{number}/diff",
            self.base_url, repo.owner, repo.name
        );
        let response = self.execute(self.get(&url)).await?;
        response
            .text()
            .await
            .map_err(|e| ForgeError::Transport(redact(&e.to_string(), &self.token.0)))
    }

    async fn list_pr_files(&self, repo: &RepoRef, number: u64) -> Result<Vec<PrFile>, ForgeError> {
        validate_segment("workspace", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        // Fetch diffstat for path list (paginated), then full diff for patches.
        let mut paths: Vec<String> = Vec::new();
        let mut page_url = Some(format!(
            "{}/2.0/repositories/{}/{}/pullrequests/{number}/diffstat?pagelen={DEFAULT_PAGELEN}",
            self.base_url, repo.owner, repo.name
        ));
        let mut pages = 0u32;
        while let Some(url) = page_url {
            pages += 1;
            if pages > MAX_PAGES {
                return Err(ForgeError::InvalidInput(
                    "diffstat pagination incomplete (safety bound reached)".to_owned(),
                ));
            }
            let wire: Paginated<DiffstatWire> = self.execute_json(self.get(&url)).await?;
            for row in wire.values.into_iter() {
                let path = row
                    .new
                    .and_then(|p| p.path)
                    .or_else(|| row.old.and_then(|p| p.path))
                    .unwrap_or_default();
                if !path.is_empty() {
                    paths.push(path);
                }
            }
            page_url = wire.next;
        }

        let diff = self.get_pr_diff(repo, number).await?;
        let patch_map = split_unified_diff_by_path(&diff);

        let files = paths
            .into_iter()
            .map(|path| {
                let patch = patch_map.get(&path).cloned();
                PrFile { path, patch }
            })
            .collect();
        Ok(files)
    }

    async fn fetch_issue(&self, repo: &RepoRef, number: u64) -> Result<Issue, ForgeError> {
        validate_segment("workspace", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        let url = format!(
            "{}/2.0/repositories/{}/{}/issues/{number}",
            self.base_url, repo.owner, repo.name
        );
        let wire: IssueWire = self.execute_json(self.get(&url)).await?;
        let body = wire.content.and_then(|c| c.raw).unwrap_or_default();
        Ok(Issue {
            number: wire.id.unwrap_or(number),
            title: wire.title.unwrap_or_default(),
            body,
            state: wire.state.unwrap_or_default(),
        })
    }

    async fn search_code(&self, _repo: &RepoRef, _query: &str) -> Result<Vec<String>, ForgeError> {
        Err(ForgeError::Unsupported(
            "bitbucket code search not supported by this adapter".to_owned(),
        ))
    }

    async fn upsert_summary_comment(
        &self,
        repo: &RepoRef,
        pr_number: u64,
        marker: &str,
        body: &str,
    ) -> Result<UpsertedComment, ForgeError> {
        validate_segment("workspace", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        let comments = self.list_pr_comment_wires(repo, pr_number).await?;
        let existing = comments
            .into_iter()
            .find(|c| is_trusted_marker_comment(c, marker));
        if let Some(comment) = existing {
            let url = format!(
                "{}/2.0/repositories/{}/{}/pullrequests/{pr_number}/comments/{}",
                self.base_url, repo.owner, repo.name, comment.id
            );
            let payload = CommentBodyWire {
                content: ContentWire { raw: body },
            };
            let wire: CommentWire = self.execute_json(self.put(&url).json(&payload)).await?;
            Ok(UpsertedComment {
                id: wire.id,
                html_url: wire
                    .links
                    .and_then(|l| l.html)
                    .and_then(|h| h.href)
                    .unwrap_or_default(),
                created: false,
            })
        } else {
            let url = format!(
                "{}/2.0/repositories/{}/{}/pullrequests/{pr_number}/comments",
                self.base_url, repo.owner, repo.name
            );
            let payload = CommentBodyWire {
                content: ContentWire { raw: body },
            };
            let wire: CommentWire = self.execute_json(self.post(&url).json(&payload)).await?;
            Ok(UpsertedComment {
                id: wire.id,
                html_url: wire
                    .links
                    .and_then(|l| l.html)
                    .and_then(|h| h.href)
                    .unwrap_or_default(),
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
        validate_segment("workspace", &repo.owner)?;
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

        let files = self.list_pr_files(repo, pr_number).await?;
        let mut demoted: Vec<DemotedComment> = Vec::new();

        for c in &review.comments {
            match build_inline_payload(c, &files) {
                Ok(payload) => {
                    let url = format!(
                        "{}/2.0/repositories/{}/{}/pullrequests/{pr_number}/comments",
                        self.base_url, repo.owner, repo.name
                    );
                    let _wire: CommentWire =
                        self.execute_json(self.post(&url).json(&payload)).await?;
                }
                Err(reason) => {
                    demoted.push(DemotedComment {
                        path: c.path.clone(),
                        line: c.line,
                        side: Some(c.side),
                        body: c.body.clone(),
                        reason,
                    });
                }
            }
        }

        let mut body = review.body.clone();
        let demoted_section = render_demoted_section(&demoted);
        if !demoted_section.is_empty() {
            body.push_str(&demoted_section);
        }

        // Post summary as a general (non-inline) top-level comment.
        let mut summary_id = 0u64;
        let mut summary_url = pr.html_url.clone();
        if !body.trim().is_empty() {
            let url = format!(
                "{}/2.0/repositories/{}/{}/pullrequests/{pr_number}/comments",
                self.base_url, repo.owner, repo.name
            );
            let payload = CommentBodyWire {
                content: ContentWire { raw: &body },
            };
            let wire: CommentWire = self.execute_json(self.post(&url).json(&payload)).await?;
            summary_id = wire.id;
            if let Some(u) = wire.links.and_then(|l| l.html).and_then(|h| h.href) {
                summary_url = u;
            }
        }

        Ok(SubmittedReview {
            id: summary_id,
            html_url: summary_url,
        })
    }

    async fn list_comments(
        &self,
        repo: &RepoRef,
        pr_number: u64,
    ) -> Result<Vec<ExistingComment>, ForgeError> {
        let wires = self.list_pr_comment_wires(repo, pr_number).await?;
        Ok(wires
            .into_iter()
            .map(|c| {
                let bot_or_collaborator = is_trusted_author(&c);
                ExistingComment {
                    id: c.id,
                    body: c
                        .content
                        .as_ref()
                        .and_then(|x| x.raw.clone())
                        .unwrap_or_default(),
                    bot_or_collaborator,
                    html_url: c
                        .links
                        .as_ref()
                        .and_then(|l| l.html.as_ref())
                        .and_then(|h| h.href.clone())
                        .unwrap_or_default(),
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
        let wires = self.list_pr_comment_wires(repo, pr_number).await?;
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
            "bitbucket review thread listing not supported by this adapter".to_owned(),
        ))
    }

    async fn resolve_thread(&self, _repo: &RepoRef, _thread_id: &str) -> Result<(), ForgeError> {
        Err(ForgeError::Unsupported(
            "bitbucket review thread resolve not supported by this adapter".to_owned(),
        ))
    }

    async fn get_default_branch(&self, repo: &RepoRef) -> Result<String, ForgeError> {
        validate_segment("workspace", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        let url = format!(
            "{}/2.0/repositories/{}/{}",
            self.base_url, repo.owner, repo.name
        );
        let wire: RepoWire = self.execute_json(self.get(&url)).await?;
        let name = wire.mainbranch.and_then(|m| m.name).unwrap_or_default();
        if name.trim().is_empty() {
            return Err(ForgeError::InvalidInput(
                "repository mainbranch missing".to_owned(),
            ));
        }
        Ok(name)
    }

    async fn get_file_content(
        &self,
        repo: &RepoRef,
        path: &str,
        git_ref: &str,
    ) -> Result<String, ForgeError> {
        validate_segment("workspace", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        if path.trim().is_empty() || path.starts_with('/') || path.contains("..") {
            return Err(ForgeError::InvalidInput("invalid file path".to_owned()));
        }
        let encoded_path = urlencoded_path(path.trim_start_matches('/'));
        let url = format!(
            "{}/2.0/repositories/{}/{}/src/{}/{}",
            self.base_url,
            repo.owner,
            repo.name,
            urlencoded(git_ref),
            encoded_path
        );
        let response = self.execute(self.get(&url)).await?;
        response
            .text()
            .await
            .map_err(|e| ForgeError::Transport(redact(&e.to_string(), &self.token.0)))
    }
}
impl BitbucketForge {
    async fn list_pr_comment_wires(
        &self,
        repo: &RepoRef,
        pr_number: u64,
    ) -> Result<Vec<CommentWire>, ForgeError> {
        validate_segment("workspace", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        let mut out = Vec::new();
        let mut page_url = Some(format!(
            "{}/2.0/repositories/{}/{}/pullrequests/{pr_number}/comments?pagelen={DEFAULT_PAGELEN}",
            self.base_url, repo.owner, repo.name
        ));
        let mut pages = 0u32;
        while let Some(url) = page_url {
            pages += 1;
            if pages > MAX_PAGES {
                return Err(ForgeError::InvalidInput(
                    "comment listing pagination incomplete (safety bound reached)".to_owned(),
                ));
            }
            let wire: Paginated<CommentWire> = self.execute_json(self.get(&url)).await?;
            out.extend(wire.values);
            page_url = wire.next;
        }
        Ok(out)
    }
}

/// Build a Bitbucket inline comment payload, or return a demotion reason.
///
/// SIDE-AWARE (Bitbucket Cloud semantics):
/// - RIGHT: `to` / `start_to` only (NEVER `from`)
/// - LEFT:  `from` / `start_from` only (NEVER `to`)
fn build_inline_payload<'a>(
    c: &'a ReviewComment,
    files: &[PrFile],
) -> Result<InlineCommentWire<'a>, String> {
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

    // Verify end line is commentable on its side.
    if !is_commentable_line(patch, c.line, c.side) {
        return Err("line_not_commentable".to_owned());
    }

    // Validate optional start line.
    if let (Some(start_line), Some(start_side)) = (c.start_line, c.start_side) {
        if start_line > c.line {
            return Err("start_line_after_end_line".to_owned());
        }
        if start_side != c.side {
            return Err("mixed_side_range_not_supported".to_owned());
        }
        if !is_commentable_line(patch, start_line, start_side) {
            return Err("start_line_not_commentable".to_owned());
        }
    }

    let mut inline = InlineWire {
        path: c.path.clone(),
        from: None,
        to: None,
        start_from: None,
        start_to: None,
    };

    match c.side {
        CommentSide::Right => {
            inline.to = Some(c.line);
            if let Some(start_line) = c.start_line {
                inline.start_to = Some(start_line);
            }
            // NEVER set `from` / `start_from` for RIGHT.
        }
        CommentSide::Left => {
            inline.from = Some(c.line);
            if let Some(start_line) = c.start_line {
                inline.start_from = Some(start_line);
            }
            // NEVER set `to` / `start_to` for LEFT.
        }
    }

    Ok(InlineCommentWire {
        content: ContentWire { raw: &c.body },
        inline,
    })
}

fn is_trusted_author(c: &CommentWire) -> bool {
    // Bitbucket doesn't expose GitHub-like collaborator roles here.
    // Trust bot-like accounts for marker ownership; conservative default.
    let Some(user) = c.user.as_ref() else {
        return false;
    };
    let name = user
        .nickname
        .as_deref()
        .or(user.display_name.as_deref())
        .unwrap_or("")
        .to_ascii_lowercase();
    let typ = user
        .account_type
        .as_deref()
        .unwrap_or("")
        .to_ascii_lowercase();
    typ == "app" || name == "openfox-bot" || name.ends_with("[bot]") || name.ends_with("-bot")
}

fn is_trusted_marker_comment(c: &CommentWire, marker: &str) -> bool {
    let body = c
        .content
        .as_ref()
        .and_then(|x| x.raw.as_deref())
        .unwrap_or("");
    body.contains(marker) && is_trusted_author(c)
}

fn parse_marker_hit(c: &CommentWire, _marker_name: &str) -> MarkerHit {
    let body = c
        .content
        .as_ref()
        .and_then(|x| x.raw.as_deref())
        .unwrap_or("");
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
    s.split('/').map(urlencoded).collect::<Vec<_>>().join("/")
}

fn api_message(body: &str, token: &str) -> String {
    #[derive(Deserialize)]
    struct ErrWire {
        error: Option<ErrInner>,
        #[serde(rename = "type")]
        kind: Option<String>,
    }
    #[derive(Deserialize)]
    struct ErrInner {
        message: Option<String>,
        detail: Option<String>,
    }
    if let Ok(m) = serde_json::from_str::<ErrWire>(body) {
        if let Some(e) = m.error
            && let Some(msg) = e.message.or(e.detail)
        {
            return trim_message(&redact(&msg, token));
        }
        if let Some(kind) = m.kind {
            return trim_message(&redact(&kind, token));
        }
    }
    trim_message(&redact(body, token))
}

fn parse_json<T: DeserializeOwned>(text: &str, token: &str) -> Result<T, ForgeError> {
    serde_json::from_str(text)
        .map_err(|e| ForgeError::Parse(redact(&format!("{e}: {}", trim_message(text)), token)))
}

/// Split a unified diff into per-file patches keyed by new-path (or old-path for deletions).
fn split_unified_diff_by_path(diff: &str) -> std::collections::BTreeMap<String, String> {
    let mut map = std::collections::BTreeMap::new();
    let mut current_path: Option<String> = None;
    let mut current = String::new();

    let flush = |map: &mut std::collections::BTreeMap<String, String>,
                 path: &mut Option<String>,
                 buf: &mut String| {
        if let Some(p) = path.take()
            && !p.is_empty()
        {
            map.insert(p, buf.clone());
        }
        buf.clear();
    };

    for line in diff.lines() {
        if line.starts_with("diff --git ") {
            flush(&mut map, &mut current_path, &mut current);
            // parse "diff --git a/<old> b/<new>"
            let new_path = line
                .rsplit_once(" b/")
                .map(|(_, p)| p.to_owned())
                .unwrap_or_default();
            current_path = Some(new_path);
            current.push_str(line);
            current.push('\n');
        } else if current_path.is_some() {
            current.push_str(line);
            current.push('\n');
        }
    }
    flush(&mut map, &mut current_path, &mut current);
    map
}

// ---- wire types (Bitbucket Cloud 2.0) ----

#[derive(Debug, Deserialize)]
#[serde(bound(deserialize = "T: serde::de::DeserializeOwned"))]
struct Paginated<T> {
    #[serde(default)]
    values: Vec<T>,
    #[serde(default)]
    next: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PrWire {
    id: Option<u64>,
    state: Option<String>,
    source: Option<RefWire>,
    destination: Option<RefWire>,
    links: Option<LinksWire>,
}

#[derive(Debug, Deserialize)]
struct RefWire {
    commit: Option<CommitWire>,
}

#[derive(Debug, Deserialize)]
struct CommitWire {
    hash: Option<String>,
}

#[derive(Debug, Deserialize, Clone)]
struct LinksWire {
    html: Option<HrefWire>,
}

#[derive(Debug, Deserialize, Clone)]
struct HrefWire {
    href: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DiffstatWire {
    new: Option<PathWire>,
    old: Option<PathWire>,
}

#[derive(Debug, Deserialize)]
struct PathWire {
    path: Option<String>,
}

#[derive(Debug, Deserialize)]
struct IssueWire {
    id: Option<u64>,
    title: Option<String>,
    state: Option<String>,
    content: Option<ContentRawWire>,
}

#[derive(Debug, Deserialize, Clone)]
struct ContentRawWire {
    raw: Option<String>,
}

#[derive(Debug, Deserialize, Clone)]
struct CommentWire {
    id: u64,
    content: Option<ContentRawWire>,
    links: Option<LinksWire>,
    user: Option<UserWire>,
}

#[derive(Debug, Deserialize, Clone)]
struct UserWire {
    display_name: Option<String>,
    nickname: Option<String>,
    #[serde(rename = "type")]
    account_type: Option<String>,
}

#[derive(Debug, Serialize)]
struct CommentBodyWire<'a> {
    content: ContentWire<'a>,
}

#[derive(Debug, Serialize)]
struct ContentWire<'a> {
    raw: &'a str,
}

/// Inline comment payload for Bitbucket Cloud.
/// `from`/`to` are side-aware and mutually exclusive by construction.
#[derive(Debug, Serialize)]
struct InlineCommentWire<'a> {
    content: ContentWire<'a>,
    inline: InlineWire,
}

#[derive(Debug, Serialize)]
struct InlineWire {
    path: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    from: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    to: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    start_from: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    start_to: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct RepoWire {
    mainbranch: Option<MainBranchWire>,
}

#[derive(Debug, Deserialize)]
struct MainBranchWire {
    name: Option<String>,
}
