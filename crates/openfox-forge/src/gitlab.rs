//! GitLab forge implementation (REST API). Uses Draft Notes batch publish.

use std::fmt;
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::error::{ForgeError, redact, trim_message};
use crate::{
    CommentSide, ExistingComment, Forge, ForgeReview, Issue, MarkerHit, PrFile, PrMeta, RepoRef,
    ReviewComment, ReviewEvent, ReviewThread, SubmittedReview, UpsertedComment,
};

const DEFAULT_BASE_URL: &str = "https://gitlab.com";
const PER_PAGE: u32 = 100;
const MAX_PAGES: u32 = 10_000;

struct GitlabToken(String);

impl fmt::Debug for GitlabToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("GitlabToken(***)")
    }
}

/// GitLab REST API client implementing [`Forge`].
pub struct GitlabForge {
    http: reqwest::Client,
    base_url: String,
    token: GitlabToken,
    summary_as_thread: bool,
}

impl fmt::Debug for GitlabForge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GitlabForge")
            .field("base_url", &self.base_url)
            .field("token", &self.token)
            .field("summary_as_thread", &self.summary_as_thread)
            .finish_non_exhaustive()
    }
}

impl GitlabForge {
    /// Create a client for `base_url` with `token`.
    pub fn new(
        token: impl Into<String>,
        base_url: impl Into<String>,
        summary_as_thread: bool,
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
        let http = reqwest::Client::builder()
            .user_agent("openfox")
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| ForgeError::Transport(redact(&e.to_string(), &token)))?;
        Ok(Self {
            http,
            base_url,
            token: GitlabToken(token),
            summary_as_thread,
        })
    }

    /// Create a client using `GITLAB_TOKEN` and default base URL.
    pub fn from_env() -> Result<Self, ForgeError> {
        let token = std::env::var("GITLAB_TOKEN")
            .ok()
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
            .ok_or(ForgeError::MissingToken)?;
        Self::new(token, DEFAULT_BASE_URL, false)
    }

    /// Base URL (no token).
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    fn get(&self, url: &str) -> reqwest::RequestBuilder {
        self.http
            .get(url)
            .header("PRIVATE-TOKEN", &self.token.0)
            .header(reqwest::header::ACCEPT, "application/json")
    }

    fn post(&self, url: &str) -> reqwest::RequestBuilder {
        self.http
            .post(url)
            .header("PRIVATE-TOKEN", &self.token.0)
            .header(reqwest::header::ACCEPT, "application/json")
    }

    fn put(&self, url: &str) -> reqwest::RequestBuilder {
        self.http
            .put(url)
            .header("PRIVATE-TOKEN", &self.token.0)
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

    fn project_id(repo: &RepoRef) -> Result<String, ForgeError> {
        validate_segment("owner", &repo.owner)?;
        validate_segment("repo", &repo.name)?;
        Ok(urlencoded(&format!("{}/{}", repo.owner, repo.name)))
    }

    async fn get_mr_wire(&self, repo: &RepoRef, number: u64) -> Result<MrWire, ForgeError> {
        let project = Self::project_id(repo)?;
        let url = format!(
            "{}/api/v4/projects/{project}/merge_requests/{number}",
            self.base_url
        );
        self.execute_json(self.get(&url)).await
    }

    async fn list_mr_note_wires(
        &self,
        repo: &RepoRef,
        pr_number: u64,
    ) -> Result<Vec<NoteWire>, ForgeError> {
        let project = Self::project_id(repo)?;
        let mut out = Vec::new();
        let mut page = 1u32;
        loop {
            let url = format!(
                "{}/api/v4/projects/{project}/merge_requests/{pr_number}/notes?per_page={PER_PAGE}&page={page}&sort=asc&order_by=created_at",
                self.base_url
            );
            let response = self.execute(self.get(&url)).await?;
            let next = next_page(&response);
            let text = response
                .text()
                .await
                .map_err(|e| ForgeError::Transport(redact(&e.to_string(), &self.token.0)))?;
            let rows: Vec<NoteWire> = parse_json(&text, &self.token.0)?;
            let count = rows.len();
            out.extend(rows);
            if next.is_none() && count < PER_PAGE as usize {
                return Ok(out);
            }
            if page >= MAX_PAGES {
                return Err(ForgeError::InvalidInput(
                    "note listing pagination incomplete (safety bound reached)".to_owned(),
                ));
            }
            page = next.unwrap_or(page + 1);
        }
    }

    async fn list_discussion_wires(
        &self,
        repo: &RepoRef,
        pr_number: u64,
    ) -> Result<Vec<DiscussionWire>, ForgeError> {
        let project = Self::project_id(repo)?;
        let mut out = Vec::new();
        let mut page = 1u32;
        loop {
            let url = format!(
                "{}/api/v4/projects/{project}/merge_requests/{pr_number}/discussions?per_page={PER_PAGE}&page={page}",
                self.base_url
            );
            let response = self.execute(self.get(&url)).await?;
            let next = next_page(&response);
            let text = response
                .text()
                .await
                .map_err(|e| ForgeError::Transport(redact(&e.to_string(), &self.token.0)))?;
            let rows: Vec<DiscussionWire> = parse_json(&text, &self.token.0)?;
            let count = rows.len();
            out.extend(rows);
            if next.is_none() && count < PER_PAGE as usize {
                return Ok(out);
            }
            if page >= MAX_PAGES {
                return Err(ForgeError::InvalidInput(
                    "discussion listing pagination incomplete (safety bound reached)".to_owned(),
                ));
            }
            page = next.unwrap_or(page + 1);
        }
    }
}
impl Forge for GitlabForge {
    async fn get_pr_meta(&self, repo: &RepoRef, number: u64) -> Result<PrMeta, ForgeError> {
        let mr = self.get_mr_wire(repo, number).await?;
        let diff_refs = mr.diff_refs.as_ref();
        let head_sha = diff_refs
            .and_then(|d| d.head_sha.clone())
            .or(mr.sha.clone())
            .unwrap_or_default();
        let base_sha = diff_refs
            .and_then(|d| d.base_sha.clone())
            .unwrap_or_default();
        Ok(PrMeta {
            number: mr.iid.unwrap_or(number),
            head_sha,
            base_sha,
            state: mr.state.unwrap_or_default(),
            html_url: mr.web_url.unwrap_or_default(),
        })
    }

    async fn get_pr_diff(&self, repo: &RepoRef, number: u64) -> Result<String, ForgeError> {
        let project = Self::project_id(repo)?;
        // Use changes endpoint and reconstruct unified diffs.
        let mut out = String::new();
        let mut page = 1u32;
        loop {
            let url = format!(
                "{}/api/v4/projects/{project}/merge_requests/{number}/diffs?per_page={PER_PAGE}&page={page}",
                self.base_url
            );
            let response = self.execute(self.get(&url)).await?;
            let next = next_page(&response);
            let text = response
                .text()
                .await
                .map_err(|e| ForgeError::Transport(redact(&e.to_string(), &self.token.0)))?;
            let rows: Vec<DiffWire> = parse_json(&text, &self.token.0)?;
            let count = rows.len();
            for d in rows {
                let path = d
                    .new_path
                    .as_deref()
                    .or(d.old_path.as_deref())
                    .unwrap_or("");
                let old = d.old_path.as_deref().unwrap_or(path);
                let new = d.new_path.as_deref().unwrap_or(path);
                out.push_str(&format!("diff --git a/{old} b/{new}\n"));
                if d.new_file.unwrap_or(false) {
                    out.push_str("--- /dev/null\n");
                    out.push_str(&format!("+++ b/{new}\n"));
                } else if d.deleted_file.unwrap_or(false) {
                    out.push_str(&format!("--- a/{old}\n"));
                    out.push_str("+++ /dev/null\n");
                } else {
                    out.push_str(&format!("--- a/{old}\n"));
                    out.push_str(&format!("+++ b/{new}\n"));
                }
                let diff = d.diff.unwrap_or_default();
                out.push_str(&diff);
                if !diff.ends_with('\n') {
                    out.push('\n');
                }
            }
            if next.is_none() && count < PER_PAGE as usize {
                return Ok(out);
            }
            if page >= MAX_PAGES {
                return Err(ForgeError::InvalidInput(
                    "diff listing pagination incomplete (safety bound reached)".to_owned(),
                ));
            }
            page = next.unwrap_or(page + 1);
        }
    }

    async fn list_pr_files(&self, repo: &RepoRef, number: u64) -> Result<Vec<PrFile>, ForgeError> {
        let project = Self::project_id(repo)?;
        let mut out = Vec::new();
        let mut page = 1u32;
        loop {
            let url = format!(
                "{}/api/v4/projects/{project}/merge_requests/{number}/diffs?per_page={PER_PAGE}&page={page}",
                self.base_url
            );
            let response = self.execute(self.get(&url)).await?;
            let next = next_page(&response);
            let text = response
                .text()
                .await
                .map_err(|e| ForgeError::Transport(redact(&e.to_string(), &self.token.0)))?;
            let rows: Vec<DiffWire> = parse_json(&text, &self.token.0)?;
            let count = rows.len();
            out.extend(rows.into_iter().map(|d| PrFile {
                path: d.new_path.or(d.old_path).unwrap_or_default(),
                patch: d.diff,
            }));
            if next.is_none() && count < PER_PAGE as usize {
                return Ok(out);
            }
            if page >= MAX_PAGES {
                return Err(ForgeError::InvalidInput(
                    "file listing pagination incomplete (safety bound reached)".to_owned(),
                ));
            }
            page = next.unwrap_or(page + 1);
        }
    }

    async fn fetch_issue(&self, repo: &RepoRef, number: u64) -> Result<Issue, ForgeError> {
        let project = Self::project_id(repo)?;
        let url = format!(
            "{}/api/v4/projects/{project}/issues/{number}",
            self.base_url
        );
        let wire: IssueWire = self.execute_json(self.get(&url)).await?;
        Ok(Issue {
            number: wire.iid.unwrap_or(number),
            title: wire.title.unwrap_or_default(),
            body: wire.description.unwrap_or_default(),
            state: wire.state.unwrap_or_default(),
        })
    }

    async fn search_code(&self, _repo: &RepoRef, _query: &str) -> Result<Vec<String>, ForgeError> {
        Err(ForgeError::Unsupported(
            "gitlab code search not supported by this adapter".to_owned(),
        ))
    }

    async fn upsert_summary_comment(
        &self,
        repo: &RepoRef,
        pr_number: u64,
        marker: &str,
        body: &str,
    ) -> Result<UpsertedComment, ForgeError> {
        let project = Self::project_id(repo)?;
        if self.summary_as_thread {
            // Upsert a resolvable discussion carrying the marker.
            let discussions = self.list_discussion_wires(repo, pr_number).await?;
            let existing = discussions.into_iter().find(|d| {
                d.notes
                    .iter()
                    .any(|n| is_trusted_note(n) && n.body.as_deref().unwrap_or("").contains(marker))
            });
            if let Some(d) = existing {
                let note = d.notes.iter().find(|n| {
                    is_trusted_note(n) && n.body.as_deref().unwrap_or("").contains(marker)
                });
                if let Some(note) = note {
                    let url = format!(
                        "{}/api/v4/projects/{project}/merge_requests/{pr_number}/notes/{}",
                        self.base_url, note.id
                    );
                    let payload = NoteBodyWire { body };
                    let wire: NoteWire = self.execute_json(self.put(&url).json(&payload)).await?;
                    return Ok(UpsertedComment {
                        id: wire.id,
                        html_url: String::new(),
                        created: false,
                    });
                }
            }
            // Create a new discussion (resolvable thread).
            let url = format!(
                "{}/api/v4/projects/{project}/merge_requests/{pr_number}/discussions",
                self.base_url
            );
            let payload = NoteBodyWire { body };
            let wire: DiscussionWire = self.execute_json(self.post(&url).json(&payload)).await?;
            let note_id = wire.notes.first().map(|n| n.id).unwrap_or(0);
            return Ok(UpsertedComment {
                id: note_id,
                html_url: String::new(),
                created: true,
            });
        }

        // Plain MR note.
        let notes = self.list_mr_note_wires(repo, pr_number).await?;
        let existing = notes
            .into_iter()
            .find(|n| is_trusted_note(n) && n.body.as_deref().unwrap_or("").contains(marker));
        if let Some(note) = existing {
            let url = format!(
                "{}/api/v4/projects/{project}/merge_requests/{pr_number}/notes/{}",
                self.base_url, note.id
            );
            let payload = NoteBodyWire { body };
            let wire: NoteWire = self.execute_json(self.put(&url).json(&payload)).await?;
            Ok(UpsertedComment {
                id: wire.id,
                html_url: String::new(),
                created: false,
            })
        } else {
            let url = format!(
                "{}/api/v4/projects/{project}/merge_requests/{pr_number}/notes",
                self.base_url
            );
            let payload = NoteBodyWire { body };
            let wire: NoteWire = self.execute_json(self.post(&url).json(&payload)).await?;
            Ok(UpsertedComment {
                id: wire.id,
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
        let project = Self::project_id(repo)?;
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

        // Fetch MR and derive diff_refs. Never guess start_sha.
        let mr = self.get_mr_wire(repo, pr_number).await?;
        let diff_refs = mr.diff_refs.as_ref().ok_or_else(|| {
            ForgeError::InvalidInput(
                "merge request diff_refs missing; cannot anchor draft notes".to_owned(),
            )
        })?;
        let base_sha = diff_refs.base_sha.as_deref().unwrap_or("").trim();
        let head_sha = diff_refs.head_sha.as_deref().unwrap_or("").trim();
        let start_sha = diff_refs.start_sha.as_deref().unwrap_or("").trim();
        if base_sha.is_empty() || head_sha.is_empty() || start_sha.is_empty() {
            return Err(ForgeError::InvalidInput(
                "merge request diff_refs incomplete; cannot anchor draft notes".to_owned(),
            ));
        }

        // Stale-head guard: never post to a moved MR.
        if head_sha != review.commit_id {
            return Err(ForgeError::StaleHead {
                expected: review.commit_id.clone(),
                actual: head_sha.to_owned(),
            });
        }

        // Create one draft note per inline finding. No live notes posted one-by-one.
        let mut draft_ids: Vec<u64> = Vec::new();
        for c in &review.comments {
            let draft = build_draft_note(c, base_sha, head_sha, start_sha)?;
            let url = format!(
                "{}/api/v4/projects/{project}/merge_requests/{pr_number}/draft_notes",
                self.base_url
            );
            let wire: DraftNoteWire = self.execute_json(self.post(&url).json(&draft)).await?;
            draft_ids.push(wire.id);
        }

        // Publish the batch. EXACT path, NO action param.
        let publish_url = format!(
            "{}/api/v4/projects/{project}/merge_requests/{pr_number}/draft_notes/bulk_publish",
            self.base_url
        );
        let publish_body = if self.summary_as_thread {
            // Summary will be posted as a resolvable discussion separately.
            BulkPublishWire {
                ids: if draft_ids.is_empty() {
                    None
                } else {
                    Some(draft_ids.clone())
                },
                note: None,
            }
        } else {
            let note = if review.body.trim().is_empty() {
                None
            } else {
                Some(review.body.clone())
            };
            BulkPublishWire {
                ids: if draft_ids.is_empty() {
                    None
                } else {
                    Some(draft_ids.clone())
                },
                note,
            }
        };
        // Only call bulk_publish when there is something to publish (drafts or note).
        let should_publish = publish_body.ids.is_some() || publish_body.note.is_some();
        if should_publish {
            let _resp: serde_json::Value = self
                .execute_json(self.post(&publish_url).json(&publish_body))
                .await?;
        }

        // Summary as resolvable discussion when configured.
        if self.summary_as_thread && !review.body.trim().is_empty() {
            let url = format!(
                "{}/api/v4/projects/{project}/merge_requests/{pr_number}/discussions",
                self.base_url
            );
            let payload = NoteBodyWire { body: &review.body };
            let _wire: DiscussionWire = self.execute_json(self.post(&url).json(&payload)).await?;
        }

        // No single review ID concept in GitLab; return 0 as opaque.
        Ok(SubmittedReview {
            id: 0,
            html_url: mr.web_url.unwrap_or_default(),
        })
    }
    async fn list_comments(
        &self,
        repo: &RepoRef,
        pr_number: u64,
    ) -> Result<Vec<ExistingComment>, ForgeError> {
        let notes = self.list_mr_note_wires(repo, pr_number).await?;
        Ok(notes
            .into_iter()
            .map(|n| {
                let bot_or_collaborator = is_trusted_note(&n);
                ExistingComment {
                    id: n.id,
                    body: n.body.unwrap_or_default(),
                    bot_or_collaborator,
                    html_url: String::new(),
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
        let notes = self.list_mr_note_wires(repo, pr_number).await?;
        let found = notes
            .into_iter()
            .find(|n| is_trusted_note(n) && n.body.as_deref().unwrap_or("").contains(marker_name));
        Ok(found.map(|n| parse_marker_hit(&n, marker_name)))
    }

    async fn list_threads(
        &self,
        repo: &RepoRef,
        pr_number: u64,
    ) -> Result<Vec<ReviewThread>, ForgeError> {
        let discussions = self.list_discussion_wires(repo, pr_number).await?;
        let mut out = Vec::new();
        for d in discussions {
            let resolved = d.notes.iter().all(|n| n.resolved.unwrap_or(true))
                && d.notes.iter().any(|n| n.resolvable.unwrap_or(false));
            let resolvable = d.notes.iter().any(|n| n.resolvable.unwrap_or(false));
            if resolvable {
                out.push(ReviewThread {
                    id: format!("{pr_number}:{}", d.id),
                    resolved,
                });
            }
        }
        Ok(out)
    }

    async fn resolve_thread(&self, repo: &RepoRef, thread_id: &str) -> Result<(), ForgeError> {
        let project = Self::project_id(repo)?;
        // thread_id is discussion id; we need mr iid? We don't have it.
        // Use the discussions resolve endpoint on the discussion directly via project MR is required.
        // Store/expect thread_id in format "mr_iid:discussion_id" or just discussion id with encoded project.
        // But trait gives (repo, thread_id). We'll encode as "iid:discussion_id".
        let (iid, disc_id) = parse_thread_id(thread_id)?;
        let url = format!(
            "{}/api/v4/projects/{project}/merge_requests/{iid}/discussions/{disc_id}",
            self.base_url
        );
        let payload = serde_json::json!({"resolved": true});
        let _wire: DiscussionWire = self.execute_json(self.put(&url).json(&payload)).await?;
        Ok(())
    }

    async fn get_default_branch(&self, repo: &RepoRef) -> Result<String, ForgeError> {
        let project = Self::project_id(repo)?;
        let url = format!("{}/api/v4/projects/{project}", self.base_url);
        let wire: ProjectWire = self.execute_json(self.get(&url)).await?;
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
        let project = Self::project_id(repo)?;
        if path.trim().is_empty() || path.starts_with('/') || path.contains("..") {
            return Err(ForgeError::InvalidInput("invalid file path".to_owned()));
        }
        let encoded_path = urlencoded(path.trim_start_matches('/'));
        let url = format!(
            "{}/api/v4/projects/{project}/repository/files/{encoded_path}/raw?ref={}",
            self.base_url,
            urlencoded(git_ref)
        );
        let response = self.execute(self.get(&url)).await?;
        response
            .text()
            .await
            .map_err(|e| ForgeError::Transport(redact(&e.to_string(), &self.token.0)))
    }
}

impl GitlabForge {
    /// Resolve bot-owned outdated inline discussion threads (content-based).
    ///
    /// "Outdated" = the anchored path+line no longer appears unchanged in the
    /// compare diff from `old_head` to `new_head` (content/line changed).
    pub async fn resolve_outdated_bot_threads(
        &self,
        repo: &RepoRef,
        pr_number: u64,
        old_head: &str,
        new_head: &str,
    ) -> Result<usize, ForgeError> {
        let project = Self::project_id(repo)?;
        let discussions = self.list_discussion_wires(repo, pr_number).await?;
        let changed = self.changed_lines(repo, old_head, new_head).await?;

        let mut resolved = 0usize;
        for d in discussions {
            let is_bot_owned = d.notes.first().is_some_and(is_bot_note);
            let resolvable = d.notes.iter().any(|n| n.resolvable.unwrap_or(false));
            let already_resolved = d.notes.iter().all(|n| n.resolved.unwrap_or(false));
            if !is_bot_owned || !resolvable || already_resolved {
                continue;
            }
            // Find a positioned note.
            let pos = d.notes.iter().find_map(|n| n.position.as_ref());
            let Some(pos) = pos else { continue };
            let path = pos
                .new_path
                .as_deref()
                .or(pos.old_path.as_deref())
                .unwrap_or("");
            let line = pos.new_line.or(pos.old_line).unwrap_or(0);
            if path.is_empty() || line == 0 {
                continue;
            }
            let key = (path.to_owned(), line);
            // Content-based: anchored line was touched in old..new diff => outdated.
            if changed.contains(&key) {
                let url = format!(
                    "{}/api/v4/projects/{project}/merge_requests/{pr_number}/discussions/{}",
                    self.base_url, d.id
                );
                let payload = serde_json::json!({"resolved": true});
                let _wire: DiscussionWire =
                    self.execute_json(self.put(&url).json(&payload)).await?;
                resolved += 1;
            }
        }
        Ok(resolved)
    }

    async fn changed_lines(
        &self,
        repo: &RepoRef,
        old_head: &str,
        new_head: &str,
    ) -> Result<std::collections::HashSet<(String, u64)>, ForgeError> {
        let project = Self::project_id(repo)?;
        let url = format!(
            "{}/api/v4/projects/{project}/repository/compare?from={}&to={}",
            self.base_url,
            urlencoded(old_head),
            urlencoded(new_head)
        );
        let wire: CompareWire = self.execute_json(self.get(&url)).await?;
        let mut out = std::collections::HashSet::new();
        for d in wire.diffs.unwrap_or_default() {
            let path = d
                .new_path
                .as_deref()
                .or(d.old_path.as_deref())
                .unwrap_or("")
                .to_owned();
            if path.is_empty() {
                continue;
            }
            // Parse unified diff to collect changed line numbers.
            let diff = d.diff.unwrap_or_default();
            let mut old_line: u64 = 0;
            let mut new_line: u64 = 0;
            for raw in diff.lines() {
                if raw.starts_with("@@") {
                    if let Some((o, n)) = parse_hunk_header(raw) {
                        old_line = o;
                        new_line = n;
                    }
                    continue;
                }
                match raw.as_bytes().first().copied() {
                    Some(b'-') => {
                        out.insert((path.clone(), old_line));
                        old_line += 1;
                    }
                    Some(b'+') => {
                        out.insert((path.clone(), new_line));
                        new_line += 1;
                    }
                    Some(b' ') => {
                        old_line += 1;
                        new_line += 1;
                    }
                    _ => {}
                }
            }
        }
        Ok(out)
    }
}

fn build_draft_note(
    c: &ReviewComment,
    base_sha: &str,
    head_sha: &str,
    start_sha: &str,
) -> Result<CreateDraftNoteWire, ForgeError> {
    if c.line == 0 {
        return Err(ForgeError::InvalidInput(
            "inline comment line must be > 0".to_owned(),
        ));
    }
    if c.start_line.is_some() != c.start_side.is_some() {
        return Err(ForgeError::InvalidInput(
            "start_line and start_side must be provided together".to_owned(),
        ));
    }
    let (new_line, old_line) = match c.side {
        CommentSide::Right => (Some(c.line), None),
        CommentSide::Left => (None, Some(c.line)),
    };

    // line_range for multi-line comments.
    let line_range = match (c.start_line, c.start_side) {
        (Some(start), Some(start_side)) => {
            if start > c.line {
                return Err(ForgeError::InvalidInput(
                    "start_line must be <= line".to_owned(),
                ));
            }
            let (start_new, start_old) = match start_side {
                CommentSide::Right => (Some(start), None),
                CommentSide::Left => (None, Some(start)),
            };
            Some(LineRangeWire {
                start: LineRangeEndWire {
                    line_code: String::new(),
                    r#type: start_side.gitlab_type().to_owned(),
                    old_line: start_old,
                    new_line: start_new,
                },
                end: LineRangeEndWire {
                    line_code: String::new(),
                    r#type: c.side.gitlab_type().to_owned(),
                    old_line,
                    new_line,
                },
            })
        }
        _ => None,
    };

    Ok(CreateDraftNoteWire {
        note: c.body.clone(),
        position: PositionWire {
            base_sha: base_sha.to_owned(),
            head_sha: head_sha.to_owned(),
            start_sha: start_sha.to_owned(),
            new_path: c.path.clone(),
            old_path: c.path.clone(),
            position_type: "text".to_owned(),
            new_line,
            old_line,
            line_range,
        },
    })
}

impl CommentSide {
    fn gitlab_type(self) -> &'static str {
        match self {
            Self::Right => "new",
            Self::Left => "old",
        }
    }
}

fn parse_thread_id(id: &str) -> Result<(&str, &str), ForgeError> {
    let (iid, disc) = id.split_once(':').ok_or_else(|| {
        ForgeError::InvalidInput("thread id must be '<mr_iid>:<discussion_id>'".to_owned())
    })?;
    if iid.is_empty() || disc.is_empty() {
        return Err(ForgeError::InvalidInput(
            "thread id must be '<mr_iid>:<discussion_id>'".to_owned(),
        ));
    }
    Ok((iid, disc))
}

fn is_trusted_note(n: &NoteWire) -> bool {
    if n.system.unwrap_or(false) {
        return false;
    }
    // Trust non-system notes from bots or any author (best effort; marker check is primary).
    true
}

fn is_bot_note(n: &NoteWire) -> bool {
    if n.system.unwrap_or(false) {
        return false;
    }
    n.author.as_ref().and_then(|a| a.bot).unwrap_or(false)
}

fn parse_marker_hit(note: &NoteWire, marker_name: &str) -> MarkerHit {
    let body = note.body.as_deref().unwrap_or("");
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
        comment_id: note.id,
        head_sha,
        fingerprints,
    }
}

fn next_page(response: &reqwest::Response) -> Option<u32> {
    response
        .headers()
        .get("x-next-page")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse::<u32>().ok())
        .filter(|p| *p > 0)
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
    // Minimal percent-encoding for path/query segments (safe for project paths like "group/proj").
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

fn api_message(body: &str, token: &str) -> String {
    // Try to extract "message" or "error" from JSON; fall back to trimmed body.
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

fn parse_hunk_header(line: &str) -> Option<(u64, u64)> {
    // @@ -old[,count] +new[,count] @@
    let rest = line.strip_prefix("@@ ")?;
    let mut parts = rest.split_whitespace();
    let old = parts.next()?; // -old[,count]
    let new = parts.next()?; // +new[,count]
    let old_n = old.strip_prefix('-')?.split(',').next()?.parse().ok()?;
    let new_n = new.strip_prefix('+')?.split(',').next()?.parse().ok()?;
    Some((old_n, new_n))
}

// ---- wire types ----

#[derive(Debug, Deserialize)]
struct MrWire {
    iid: Option<u64>,
    state: Option<String>,
    web_url: Option<String>,
    sha: Option<String>,
    diff_refs: Option<DiffRefsWire>,
}

#[derive(Debug, Deserialize, Clone)]
struct DiffRefsWire {
    base_sha: Option<String>,
    head_sha: Option<String>,
    start_sha: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DiffWire {
    old_path: Option<String>,
    new_path: Option<String>,
    diff: Option<String>,
    new_file: Option<bool>,
    deleted_file: Option<bool>,
}

#[derive(Debug, Deserialize)]
struct IssueWire {
    iid: Option<u64>,
    title: Option<String>,
    description: Option<String>,
    state: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ProjectWire {
    default_branch: String,
}

#[derive(Debug, Deserialize)]
struct NoteWire {
    id: u64,
    body: Option<String>,
    system: Option<bool>,
    resolvable: Option<bool>,
    resolved: Option<bool>,
    author: Option<AuthorWire>,
    position: Option<PositionRespWire>,
}

#[derive(Debug, Deserialize)]
struct AuthorWire {
    bot: Option<bool>,
    #[allow(dead_code)]
    username: Option<String>,
}

#[derive(Debug, Deserialize)]
struct PositionRespWire {
    new_path: Option<String>,
    old_path: Option<String>,
    new_line: Option<u64>,
    old_line: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct DiscussionWire {
    id: String,
    #[serde(default)]
    notes: Vec<NoteWire>,
}

#[derive(Debug, Deserialize)]
struct DraftNoteWire {
    id: u64,
}

#[derive(Debug, Serialize)]
struct CreateDraftNoteWire {
    note: String,
    position: PositionWire,
}

#[derive(Debug, Serialize)]
struct PositionWire {
    base_sha: String,
    head_sha: String,
    start_sha: String,
    new_path: String,
    old_path: String,
    position_type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    new_line: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    old_line: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    line_range: Option<LineRangeWire>,
}

#[derive(Debug, Serialize)]
struct LineRangeWire {
    start: LineRangeEndWire,
    end: LineRangeEndWire,
}

#[derive(Debug, Serialize)]
struct LineRangeEndWire {
    line_code: String,
    r#type: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    old_line: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    new_line: Option<u64>,
}

#[derive(Debug, Serialize)]
struct BulkPublishWire {
    #[serde(skip_serializing_if = "Option::is_none")]
    ids: Option<Vec<u64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
}

#[derive(Debug, Serialize)]
struct NoteBodyWire<'a> {
    body: &'a str,
}

#[derive(Debug, Deserialize)]
struct CompareWire {
    diffs: Option<Vec<DiffWire>>,
}
