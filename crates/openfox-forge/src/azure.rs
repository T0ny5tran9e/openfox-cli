//! Azure DevOps forge implementation (REST API 7.1).
//!
//! PR threads: POST thread with `threadContext` (rightFileStart/rightFileEnd
//! or leftFileStart/leftFileEnd) for inline anchors, or no context for summary.
//! Status is `active` by default; `fixed` only via explicit resolve (caller must
//! enforce bot-owned + re-verified policy per todo 10). Auth: PAT via Basic
//! header from env `AZURE_DEVOPS_TOKEN` (never logged).

use std::fmt;
use std::time::Duration;

use serde::Deserialize;
use serde::de::DeserializeOwned;

use crate::anchor::{DemotedComment, is_commentable_line, render_demoted_section};
use crate::error::{ForgeError, redact, trim_message};
use crate::{
    CommentSide, ExistingComment, Forge, ForgeReview, Issue, MarkerHit, PrFile, PrMeta, RepoRef,
    ReviewComment, ReviewEvent, ReviewThread, SubmittedReview, UpsertedComment,
};

const DEFAULT_BASE_URL: &str = "https://dev.azure.com";
const API_VERSION: &str = "7.1";

struct AzureToken(String);

impl fmt::Debug for AzureToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AzureToken(***)")
    }
}

/// Azure DevOps REST API client implementing [`Forge`].
///
/// `RepoRef.owner` is the Azure organization; `RepoRef.name` is the repository
/// id or name. `project` is stored on the forge.
pub struct AzureForge {
    http: reqwest::Client,
    base_url: String,
    organization: String,
    project: String,
    token: AzureToken,
}

impl fmt::Debug for AzureForge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AzureForge")
            .field("base_url", &self.base_url)
            .field("organization", &self.organization)
            .field("project", &self.project)
            .field("token", &self.token)
            .finish_non_exhaustive()
    }
}

impl AzureForge {
    /// Create a client. `token` is a PAT (used as Basic auth password).
    pub fn new(
        token: impl Into<String>,
        base_url: impl Into<String>,
        organization: impl Into<String>,
        project: impl Into<String>,
    ) -> Result<Self, ForgeError> {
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
        let organization = organization.into();
        let project = project.into();
        validate_segment("organization", &organization)?;
        validate_segment("project", &project)?;
        let http = reqwest::Client::builder()
            .user_agent("openfox")
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| ForgeError::Transport(redact(&e.to_string(), &token)))?;
        Ok(Self {
            http,
            base_url,
            organization,
            project,
            token: AzureToken(token),
        })
    }

    /// Create a client using `AZURE_DEVOPS_TOKEN` from the environment.
    ///
    /// Returns a construction error that names the env var when missing/empty.
    pub fn from_env(
        organization: impl Into<String>,
        project: impl Into<String>,
    ) -> Result<Self, ForgeError> {
        let token = std::env::var("AZURE_DEVOPS_TOKEN")
            .ok()
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                ForgeError::InvalidInput(
                    "missing env var: AZURE_DEVOPS_TOKEN (non-empty PAT required)".to_owned(),
                )
            })?;
        Self::new(token, DEFAULT_BASE_URL, organization, project)
    }

    /// Base URL (no token).
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    fn auth(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        req.basic_auth("", Some(&self.token.0))
            .header(reqwest::header::ACCEPT, "application/json")
    }

    fn get(&self, url: &str) -> reqwest::RequestBuilder {
        self.auth(self.http.get(url))
    }

    fn post(&self, url: &str) -> reqwest::RequestBuilder {
        self.auth(self.http.post(url))
    }

    fn patch(&self, url: &str) -> reqwest::RequestBuilder {
        self.auth(self.http.patch(url))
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

    fn pr_url(&self, repo: &RepoRef, pr: u64, suffix: &str) -> Result<String, ForgeError> {
        validate_segment("owner", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        let org = urlencoded(&self.organization);
        let project = urlencoded(&self.project);
        let repo_name = urlencoded(&repo.name);
        Ok(format!(
            "{}/{org}/{project}/_apis/git/repositories/{repo_name}/pullRequests/{pr}{suffix}",
            self.base_url
        ))
    }

    fn threads_url(&self, repo: &RepoRef, pr: u64) -> Result<String, ForgeError> {
        let base = self.pr_url(repo, pr, "/threads")?;
        Ok(format!("{base}?api-version={API_VERSION}"))
    }

    fn thread_url(&self, repo: &RepoRef, pr: u64, thread_id: u64) -> Result<String, ForgeError> {
        let base = self.pr_url(repo, pr, &format!("/threads/{thread_id}"))?;
        Ok(format!("{base}?api-version={API_VERSION}"))
    }

    async fn list_threads_wire(
        &self,
        repo: &RepoRef,
        pr_number: u64,
    ) -> Result<Vec<ThreadWire>, ForgeError> {
        let url = self.threads_url(repo, pr_number)?;
        let wire: ThreadListWire = self.execute_json(self.get(&url)).await?;
        Ok(wire.value.unwrap_or_default())
    }
}
impl Forge for AzureForge {
    async fn get_pr_meta(&self, repo: &RepoRef, number: u64) -> Result<PrMeta, ForgeError> {
        let url = format!(
            "{}?api-version={API_VERSION}",
            self.pr_url(repo, number, "")?
        );
        let wire: PrWire = self.execute_json(self.get(&url)).await?;
        let head_sha = wire
            .last_merge_source_commit
            .as_ref()
            .and_then(|c| c.commit_id.clone())
            .or(wire
                .last_merge_commit
                .as_ref()
                .and_then(|c| c.commit_id.clone()))
            .unwrap_or_default();
        let base_sha = wire
            .last_merge_target_commit
            .as_ref()
            .and_then(|c| c.commit_id.clone())
            .unwrap_or_default();
        Ok(PrMeta {
            number: wire.pull_request_id.unwrap_or(number),
            head_sha,
            base_sha,
            state: wire.status.unwrap_or_default(),
            html_url: wire
                .url
                .or(wire.repository.as_ref().and_then(|r| r.web_url.clone()))
                .unwrap_or_default(),
        })
    }

    async fn get_pr_diff(&self, repo: &RepoRef, number: u64) -> Result<String, ForgeError> {
        let pr = self.get_pr_meta(repo, number).await?;
        self.get_pr_diff_for_pr(repo, &pr).await
    }

    async fn list_pr_files(&self, repo: &RepoRef, number: u64) -> Result<Vec<PrFile>, ForgeError> {
        // Use PR iterations latest changes for file list + patch best-effort.
        let diff = self.get_pr_diff(repo, number).await.ok();
        let org = urlencoded(&self.organization);
        let project = urlencoded(&self.project);
        let repo_name = urlencoded(&repo.name);
        validate_segment("owner", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        let url = format!(
            "{}/{org}/{project}/_apis/git/repositories/{repo_name}/pullRequests/{number}/iterations/1/changes?api-version={API_VERSION}",
            self.base_url
        );
        // Best-effort: if iterations endpoint fails, fall back to diff parsing.
        let changes: Option<IterationChangesWire> = self.execute_json(self.get(&url)).await.ok();
        let mut files: Vec<PrFile> = Vec::new();
        if let Some(ch) = changes {
            for c in ch.change_entries.unwrap_or_default() {
                let path = c
                    .item
                    .as_ref()
                    .and_then(|i| i.path.clone())
                    .unwrap_or_default();
                if path.is_empty() {
                    continue;
                }
                let p = path.strip_prefix('/').unwrap_or(&path).to_owned();
                let patch = diff.as_ref().and_then(|d| extract_patch_for_path(d, &p));
                files.push(PrFile { path: p, patch });
            }
        }
        if files.is_empty() {
            // fallback: parse diff
            if let Some(d) = diff {
                files = split_unified_diff_by_path(&d)
                    .into_iter()
                    .map(|(path, patch)| PrFile {
                        path,
                        patch: Some(patch),
                    })
                    .collect();
            }
        }
        Ok(files)
    }

    async fn fetch_issue(&self, repo: &RepoRef, number: u64) -> Result<Issue, ForgeError> {
        let org = urlencoded(&self.organization);
        let project = urlencoded(&self.project);
        validate_segment("owner", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        let url = format!(
            "{}/{org}/{project}/_apis/wit/workitems/{number}?api-version={API_VERSION}",
            self.base_url
        );
        let wire: WorkItemWire = self.execute_json(self.get(&url)).await?;
        let fields = wire.fields.unwrap_or_default();
        Ok(Issue {
            number: wire.id.unwrap_or(number),
            title: fields
                .get("System.Title")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_owned(),
            body: fields
                .get("System.Description")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_owned(),
            state: fields
                .get("System.State")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_owned(),
        })
    }

    async fn search_code(&self, _repo: &RepoRef, _query: &str) -> Result<Vec<String>, ForgeError> {
        Err(ForgeError::Unsupported(
            "azure code search not supported by this adapter".to_owned(),
        ))
    }

    async fn upsert_summary_comment(
        &self,
        repo: &RepoRef,
        pr_number: u64,
        marker: &str,
        body: &str,
    ) -> Result<UpsertedComment, ForgeError> {
        let threads = self.list_threads_wire(repo, pr_number).await?;
        let existing = threads.into_iter().find(|t| {
            let has_context = t.thread_context.is_some();
            if has_context {
                return false;
            }
            t.comments
                .as_ref()
                .and_then(|c| c.first())
                .and_then(|c| c.content.as_deref())
                .is_some_and(|b| b.contains(marker))
        });

        if let Some(thread) = existing {
            let thread_id = thread.id.unwrap_or(0);
            let comment_id = thread
                .comments
                .as_ref()
                .and_then(|c| c.first())
                .and_then(|c| c.id)
                .unwrap_or(1);
            // Update the first comment
            let url = format!(
                "{}?api-version={API_VERSION}",
                self.pr_url(
                    repo,
                    pr_number,
                    &format!("/threads/{thread_id}/comments/{comment_id}")
                )?
            );
            let payload = serde_json::json!({"content": body});
            let _wire: serde_json::Value =
                self.execute_json(self.patch(&url).json(&payload)).await?;
            Ok(UpsertedComment {
                id: thread_id,
                html_url: String::new(),
                created: false,
            })
        } else {
            // Create a new thread with no context (summary/general comment)
            let url = self.threads_url(repo, pr_number)?;
            let payload = serde_json::json!({
                "comments": [{"parentCommentId": 0, "content": body, "commentType": 1}],
                "status": "active"
            });
            let wire: ThreadWire = self.execute_json(self.post(&url).json(&payload)).await?;
            Ok(UpsertedComment {
                id: wire.id.unwrap_or(0),
                html_url: String::new(),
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

        let diff = self.get_pr_diff_for_pr(repo, &pr).await?;
        let patch_map = split_unified_diff_by_path(&diff);

        let mut demoted: Vec<DemotedComment> = Vec::new();
        let mut last_thread_id: u64 = 0;
        let last_url = pr.html_url.clone();

        for c in &review.comments {
            match build_thread_payload(c, &patch_map) {
                Ok(payload) => {
                    let url = self.threads_url(repo, pr_number)?;
                    let wire: ThreadWire =
                        self.execute_json(self.post(&url).json(&payload)).await?;
                    if let Some(id) = wire.id {
                        last_thread_id = id;
                    }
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

        if !body.trim().is_empty() {
            let url = self.threads_url(repo, pr_number)?;
            let payload = serde_json::json!({
                "comments": [{"parentCommentId": 0, "content": body, "commentType": 1}],
                "status": "active"
            });
            let wire: ThreadWire = self.execute_json(self.post(&url).json(&payload)).await?;
            if let Some(id) = wire.id {
                last_thread_id = id;
            }
            // no stable per-thread web URL in basic REST response; keep PR url
        }

        Ok(SubmittedReview {
            id: last_thread_id,
            html_url: last_url,
        })
    }

    async fn list_comments(
        &self,
        repo: &RepoRef,
        pr_number: u64,
    ) -> Result<Vec<ExistingComment>, ForgeError> {
        let threads = self.list_threads_wire(repo, pr_number).await?;
        let mut out = Vec::new();
        for t in threads {
            for c in t.comments.unwrap_or_default() {
                let author = c.author.as_ref();
                let name = author
                    .and_then(|a| a.display_name.as_deref())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let unique = author
                    .and_then(|a| a.unique_name.as_deref())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let is_bot =
                    name.ends_with("[bot]") || name.contains("bot") || unique.contains("bot");
                out.push(ExistingComment {
                    id: c.id.unwrap_or(0),
                    body: c.content.unwrap_or_default(),
                    bot_or_collaborator: is_bot,
                    html_url: String::new(),
                });
            }
        }
        Ok(out)
    }

    async fn read_marker(
        &self,
        repo: &RepoRef,
        pr_number: u64,
        marker_name: &str,
    ) -> Result<Option<MarkerHit>, ForgeError> {
        let threads = self.list_threads_wire(repo, pr_number).await?;
        for t in threads {
            let Some(first) = t.comments.as_ref().and_then(|c| c.first()) else {
                continue;
            };
            let body = first.content.as_deref().unwrap_or("");
            if !body.contains(marker_name) {
                continue;
            }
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
            return Ok(Some(MarkerHit {
                comment_id: t.id.unwrap_or(0),
                head_sha,
                fingerprints,
            }));
        }
        Ok(None)
    }

    async fn list_threads(
        &self,
        repo: &RepoRef,
        pr_number: u64,
    ) -> Result<Vec<ReviewThread>, ForgeError> {
        let threads = self.list_threads_wire(repo, pr_number).await?;
        Ok(threads
            .into_iter()
            .map(|t| {
                let status = t.status.as_deref().unwrap_or("").to_ascii_lowercase();
                // Azure statuses: active,pending,fixed,closed,byDesign,wontFix,unknown
                let resolved =
                    matches!(status.as_str(), "fixed" | "closed" | "bydesign" | "wontfix");
                ReviewThread {
                    id: t.id.unwrap_or(0).to_string(),
                    resolved,
                }
            })
            .collect())
    }

    async fn resolve_thread(&self, repo: &RepoRef, thread_id: &str) -> Result<(), ForgeError> {
        // thread_id is "{pr_number}:{thread_id}" or just "{thread_id}" when PR not known.
        // We support "pr:thread" encoding. Callers in this codebase pass opaque ids.
        let (pr_number, tid) = parse_thread_id(thread_id)?;
        let url = self.thread_url(repo, pr_number, tid)?;
        // fixed = bot-owned and re-verified only; caller enforces that policy (todo 10).
        let payload = serde_json::json!({"status": "fixed"});
        let _wire: serde_json::Value = self.execute_json(self.patch(&url).json(&payload)).await?;
        Ok(())
    }

    async fn get_default_branch(&self, repo: &RepoRef) -> Result<String, ForgeError> {
        validate_segment("owner", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        let org = urlencoded(&self.organization);
        let project = urlencoded(&self.project);
        let repo_name = urlencoded(&repo.name);
        let url = format!(
            "{}/{org}/{project}/_apis/git/repositories/{repo_name}?api-version={API_VERSION}",
            self.base_url
        );
        let wire: RepoWire = self.execute_json(self.get(&url)).await?;
        let name = wire
            .default_branch
            .unwrap_or_default()
            .trim()
            .trim_start_matches("refs/heads/")
            .to_owned();
        if name.is_empty() {
            return Err(ForgeError::InvalidInput(
                "repository default branch missing".to_owned(),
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
        validate_segment("owner", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        if path.trim().is_empty() || path.starts_with('/') || path.contains("..") {
            return Err(ForgeError::InvalidInput("invalid file path".to_owned()));
        }
        let org = urlencoded(&self.organization);
        let project = urlencoded(&self.project);
        let repo_name = urlencoded(&repo.name);
        let url = format!(
            "{}/{org}/{project}/_apis/git/repositories/{repo_name}/items?path={}&versionDescriptor.version={}&versionDescriptor.versionType=commit&api-version={API_VERSION}",
            self.base_url,
            urlencoded(path.trim_start_matches('/')),
            urlencoded(git_ref)
        );
        let request = self
            .http
            .get(&url)
            .basic_auth("", Some(&self.token.0))
            .header(reqwest::header::ACCEPT, "text/plain");
        let response = self.execute(request).await?;
        response
            .text()
            .await
            .map_err(|e| ForgeError::Transport(redact(&e.to_string(), &self.token.0)))
    }
}

impl AzureForge {
    async fn get_pr_diff_for_pr(&self, repo: &RepoRef, pr: &PrMeta) -> Result<String, ForgeError> {
        validate_segment("owner", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        let org = urlencoded(&self.organization);
        let project = urlencoded(&self.project);
        let repo_name = urlencoded(&repo.name);
        let url = format!(
            "{}/{org}/{project}/_apis/git/repositories/{repo_name}/diffs/commits?baseVersion={}&baseVersionType=commit&targetVersion={}&targetVersionType=commit&api-version={API_VERSION}",
            self.base_url,
            urlencoded(&pr.base_sha),
            urlencoded(&pr.head_sha)
        );
        let response = self.execute(self.get(&url)).await?;
        let text = response
            .text()
            .await
            .map_err(|e| ForgeError::Transport(redact(&e.to_string(), &self.token.0)))?;
        if text.starts_with("diff --git ") || text.starts_with("--- ") || text.starts_with("@@") {
            return Ok(text);
        }
        if let Ok(wire) = serde_json::from_str::<DiffsWire>(&text) {
            return Ok(render_diffs_wire(&wire));
        }
        // Unknown shape: return as-is so anchoring can attempt.
        Ok(text)
    }
}

fn build_thread_payload(
    c: &ReviewComment,
    patch_map: &std::collections::BTreeMap<String, String>,
) -> Result<serde_json::Value, String> {
    if c.line == 0 {
        return Err("invalid_line".to_owned());
    }
    if c.start_line.is_some() != c.start_side.is_some() {
        return Err("start_line_start_side_mismatch".to_owned());
    }
    let patch = patch_map
        .get(&c.path)
        .ok_or_else(|| "patch_not_found".to_owned())?;
    if !is_commentable_line(patch, c.line, c.side) {
        return Err("line_not_commentable".to_owned());
    }
    let start_line = if let (Some(sl), Some(ss)) = (c.start_line, c.start_side) {
        if sl > c.line {
            return Err("start_line_after_end_line".to_owned());
        }
        if ss != c.side {
            return Err("mixed_side_range_not_supported".to_owned());
        }
        if !is_commentable_line(patch, sl, ss) {
            return Err("start_line_not_commentable".to_owned());
        }
        sl
    } else {
        c.line
    };

    let file_path = if c.path.starts_with('/') {
        c.path.clone()
    } else {
        format!("/{}", c.path)
    };

    let (start_key, end_key) = match c.side {
        CommentSide::Right => ("rightFileStart", "rightFileEnd"),
        CommentSide::Left => ("leftFileStart", "leftFileEnd"),
    };

    let mut ctx = serde_json::Map::new();
    ctx.insert("filePath".to_owned(), serde_json::Value::String(file_path));
    ctx.insert(
        start_key.to_owned(),
        serde_json::json!({"line": start_line, "offset": 1}),
    );
    ctx.insert(
        end_key.to_owned(),
        serde_json::json!({"line": c.line, "offset": 1}),
    );

    Ok(serde_json::json!({
        "comments": [{"parentCommentId": 0, "content": c.body, "commentType": 1}],
        "status": "active",
        "threadContext": serde_json::Value::Object(ctx)
    }))
}

fn render_diffs_wire(wire: &DiffsWire) -> String {
    let mut out = String::new();
    for change in wire.changes.clone().unwrap_or_default() {
        let path = change
            .item
            .as_ref()
            .and_then(|i| i.path.clone())
            .unwrap_or_default();
        if path.is_empty() {
            continue;
        }
        let p = path.strip_prefix('/').unwrap_or(&path);
        let change_type = change.change_type.unwrap_or_default().to_ascii_lowercase();
        out.push_str(&format!("diff --git a/{p} b/{p}\n"));
        if change_type.contains("add") {
            out.push_str("--- /dev/null\n");
            out.push_str(&format!("+++ b/{p}\n"));
        } else if change_type.contains("delete") {
            out.push_str(&format!("--- a/{p}\n"));
            out.push_str("+++ /dev/null\n");
        } else {
            out.push_str(&format!("--- a/{p}\n"));
            out.push_str(&format!("+++ b/{p}\n"));
        }
    }
    out
}

fn split_unified_diff_by_path(diff: &str) -> std::collections::BTreeMap<String, String> {
    let mut map: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    let mut current_path: Option<String> = None;
    let mut current = String::new();
    for line in diff.lines() {
        if let Some(rest) = line.strip_prefix("diff --git ") {
            if let Some(path) = current_path.take() {
                map.insert(path, current.clone());
            }
            current.clear();
            // "a/foo b/foo"
            let mut parts = rest.split_whitespace();
            let a = parts.next().unwrap_or("");
            let b = parts.next().unwrap_or(a);
            let path = b
                .strip_prefix("b/")
                .or_else(|| a.strip_prefix("a/"))
                .unwrap_or(b)
                .to_owned();
            current_path = Some(path);
            current.push_str(line);
            current.push('\n');
        } else if current_path.is_some() {
            current.push_str(line);
            current.push('\n');
        }
    }
    if let Some(path) = current_path {
        map.insert(path, current);
    }
    map
}

fn extract_patch_for_path(diff: &str, path: &str) -> Option<String> {
    split_unified_diff_by_path(diff).get(path).cloned()
}

fn parse_thread_id(id: &str) -> Result<(u64, u64), ForgeError> {
    // accept "pr:thread" or "thread" (pr unknown -> error, caller must encode)
    if let Some((pr, tid)) = id.split_once(':') {
        let pr = pr
            .parse::<u64>()
            .map_err(|_| ForgeError::InvalidInput(format!("invalid thread id: {id}")))?;
        let tid = tid
            .parse::<u64>()
            .map_err(|_| ForgeError::InvalidInput(format!("invalid thread id: {id}")))?;
        return Ok((pr, tid));
    }
    Err(ForgeError::InvalidInput(format!(
        "azure thread id must be encoded as prNumber:threadId (got {id})"
    )))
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
        .and_then(|e| e.message.or(e.type_key))
        .unwrap_or_else(|| body.to_owned());
    trim_message(&redact(&message, token))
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

fn urlencoded(s: &str) -> String {
    // minimal percent-encoding for URL path/query segments
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(char::from(b));
            }
            b' ' => out.push_str("%20"),
            _ => {
                out.push('%');
                out.push(hex_upper(b >> 4));
                out.push(hex_upper(b & 0x0f));
            }
        }
    }
    out
}

fn hex_upper(n: u8) -> char {
    match n {
        0..=9 => (b'0' + n) as char,
        10..=15 => (b'A' + (n - 10)) as char,
        _ => '0',
    }
}

#[derive(Debug, Deserialize)]
struct PrWire {
    #[serde(rename = "pullRequestId")]
    pull_request_id: Option<u64>,
    status: Option<String>,
    url: Option<String>,
    #[serde(rename = "lastMergeSourceCommit")]
    last_merge_source_commit: Option<CommitWire>,
    #[serde(rename = "lastMergeTargetCommit")]
    last_merge_target_commit: Option<CommitWire>,
    #[serde(rename = "lastMergeCommit")]
    last_merge_commit: Option<CommitWire>,
    repository: Option<RepoWire>,
}

#[derive(Debug, Deserialize)]
struct CommitWire {
    #[serde(rename = "commitId")]
    commit_id: Option<String>,
}

#[derive(Debug, Deserialize)]
struct RepoWire {
    #[serde(rename = "defaultBranch")]
    default_branch: Option<String>,
    #[serde(rename = "webUrl")]
    web_url: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DiffsWire {
    changes: Option<Vec<DiffChangeWire>>,
}

#[derive(Debug, Clone, Deserialize)]
struct DiffChangeWire {
    item: Option<DiffItemWire>,
    #[serde(rename = "changeType")]
    change_type: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
struct DiffItemWire {
    path: Option<String>,
}

#[derive(Debug, Deserialize)]
struct IterationChangesWire {
    #[serde(rename = "changeEntries")]
    change_entries: Option<Vec<DiffChangeWire>>,
}

#[derive(Debug, Deserialize)]
struct ThreadListWire {
    value: Option<Vec<ThreadWire>>,
}

#[derive(Debug, Deserialize)]
struct ThreadWire {
    id: Option<u64>,
    status: Option<String>,
    #[serde(rename = "threadContext")]
    thread_context: Option<serde_json::Value>,
    comments: Option<Vec<ThreadCommentWire>>,
}

#[derive(Debug, Deserialize)]
struct ThreadCommentWire {
    id: Option<u64>,
    content: Option<String>,
    author: Option<AuthorWire>,
}

#[derive(Debug, Deserialize)]
struct AuthorWire {
    #[serde(rename = "displayName")]
    display_name: Option<String>,
    #[serde(rename = "uniqueName")]
    unique_name: Option<String>,
}

#[derive(Debug, Deserialize)]
struct WorkItemWire {
    id: Option<u64>,
    fields: Option<std::collections::BTreeMap<String, serde_json::Value>>,
}

#[derive(Debug, Deserialize)]
struct ApiErrorWire {
    message: Option<String>,
    #[serde(rename = "typeKey")]
    type_key: Option<String>,
}
