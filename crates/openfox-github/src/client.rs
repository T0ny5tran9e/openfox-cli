//! HTTP client for the GitHub REST API endpoints OpenFox needs.
//!
//! Endpoints (verified against the GitHub REST docs):
//! - `GET /repos/{owner}/{repo}` — immutable repository ID.
//! - `GET /repos/{owner}/{repo}/pulls/{n}` — PR number/URL/SHAs/state.
//! - `GET` same path with `Accept: application/vnd.github.diff` — diff.
//! - `GET /repos/{owner}/{repo}/issues/{n}/comments` — list comments.
//! - `POST` same path — create a comment.
//! - `PATCH /repos/{owner}/{repo}/issues/comments/{id}` — update a comment.

use std::fmt;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::error::{GithubError, redact, trim_message};
use crate::{PullRequest, PullRequestSummary, Repository};

/// The API token, wrapped so `Debug` can never print it.
pub(crate) struct GithubToken(pub(crate) String);

impl fmt::Debug for GithubToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("GithubToken(***)")
    }
}

/// GitHub REST API client. Identity and SHAs come only from API responses.
pub struct GithubClient {
    pub(crate) http: reqwest::Client,
    pub(crate) base_url: String,
    pub(crate) token: GithubToken,
}

impl fmt::Debug for GithubClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GithubClient")
            .field("base_url", &self.base_url)
            .field("token", &self.token)
            .finish_non_exhaustive()
    }
}

impl GithubClient {
    /// Client for `base_url` (e.g. `https://api.github.com` or a loopback
    /// stub in tests) authenticated with `token`.
    pub fn new(token: impl Into<String>, base_url: impl Into<String>) -> Result<Self, GithubError> {
        let token = token.into();
        if token.trim().is_empty() {
            return Err(GithubError::MissingToken);
        }
        let base_url = base_url.into();
        let base_url = base_url.trim().trim_end_matches('/').to_owned();
        if !(base_url.starts_with("https://") || base_url.starts_with("http://")) {
            return Err(GithubError::InvalidInput(redact(
                &format!("base_url must be http(s): {base_url}"),
                &token,
            )));
        }
        let http = reqwest::Client::builder()
            .user_agent("openfox")
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| GithubError::Transport(redact(&e.to_string(), &token)))?;
        Ok(Self {
            http,
            base_url,
            token: GithubToken(token),
        })
    }

    /// Client with the default base URL and `token`.
    pub fn with_token(token: impl Into<String>) -> Result<Self, GithubError> {
        Self::new(token, crate::DEFAULT_BASE_URL)
    }

    /// Client using the token from the `GITHUB_TOKEN` environment variable
    /// (spec §12.2: callers read the least-privilege per-job token here;
    /// it is never handed to the LLM process as a general credential).
    pub fn from_env() -> Result<Self, GithubError> {
        let token = std::env::var(crate::TOKEN_ENV_VAR)
            .ok()
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
            .ok_or(GithubError::MissingToken)?;
        Self::with_token(token)
    }

    /// Configured base URL (never contains the token).
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    /// Resolve a repository's immutable numeric ID via the API.
    pub async fn resolve_repository(
        &self,
        owner: &str,
        name: &str,
    ) -> Result<Repository, GithubError> {
        validate_segment("owner", owner)?;
        validate_segment("repo", name)?;
        let url = format!("{}/repos/{owner}/{name}", self.base_url);
        let wire: RepositoryWire = self.get_json(&url).await?;
        Ok(Repository {
            id: wire.id,
            owner: wire.owner.login,
            name: wire.name,
            full_name: wire.full_name,
            html_url: wire.html_url,
        })
    }

    /// Fetch PR identity: number, URL, base/head SHAs, state, association.
    pub async fn get_pull_request(
        &self,
        owner: &str,
        name: &str,
        number: u64,
    ) -> Result<PullRequest, GithubError> {
        validate_segment("owner", owner)?;
        validate_segment("repo", name)?;
        let url = format!("{}/repos/{owner}/{name}/pulls/{number}", self.base_url);
        let wire: PullRequestWire = self.get_json(&url).await?;
        Ok(PullRequest {
            number: wire.number,
            html_url: wire.html_url,
            state: wire.state,
            base_sha: wire.base.sha,
            head_sha: wire.head.sha,
            base_ref: wire.base.ref_name,
            head_ref: wire.head.ref_name,
            author_association: wire.author_association,
        })
    }

    /// List pull requests in one state (`open`, `closed`, or `all`),
    /// following `Link` pagination. Used by deploy reconcile to find
    /// closed PRs whose deployments must be torn down.
    pub async fn list_pull_requests(
        &self,
        owner: &str,
        name: &str,
        state: &str,
    ) -> Result<Vec<PullRequestSummary>, GithubError> {
        validate_segment("owner", owner)?;
        validate_segment("repo", name)?;
        if !matches!(state, "open" | "closed" | "all") {
            return Err(GithubError::InvalidInput(
                "state must be one of open, closed, all".to_owned(),
            ));
        }
        let mut out = Vec::new();
        let mut page = 1u32;
        loop {
            let url = format!(
                "{}/repos/{owner}/{name}/pulls?state={state}&per_page=100&page={page}",
                self.base_url
            );
            let response = self.execute(self.request(&url)).await?;
            let has_next_link = response
                .headers()
                .get(reqwest::header::LINK)
                .and_then(|v| v.to_str().ok())
                .is_some_and(|v| v.contains("rel=\"next\""));
            let text = response
                .text()
                .await
                .map_err(|e| GithubError::Transport(redact(&e.to_string(), &self.token.0)))?;
            let rows: Vec<PullRequestListWire> = parse_json(&text, &self.token.0)?;
            let count = rows.len();
            out.extend(rows.into_iter().map(|r| PullRequestSummary {
                number: r.number,
                html_url: r.html_url,
                state: r.state,
                head_sha: r.head.sha,
            }));
            if (!has_next_link && count < 100) || page >= crate::comments::MAX_COMMENT_PAGES {
                return Ok(out);
            }
            page += 1;
        }
    }

    /// Acquire the PR diff as data via the API (never by checking out and
    /// executing PR-controlled code; spec §12.2).
    pub async fn get_pull_request_diff(
        &self,
        owner: &str,
        name: &str,
        number: u64,
    ) -> Result<String, GithubError> {
        validate_segment("owner", owner)?;
        validate_segment("repo", name)?;
        let url = format!("{}/repos/{owner}/{name}/pulls/{number}", self.base_url);
        let request = self
            .http
            .get(&url)
            .bearer_auth(&self.token.0)
            .header(reqwest::header::ACCEPT, "application/vnd.github.diff")
            .header("X-GitHub-Api-Version", "2022-11-28");
        let response = self.execute(request).await?;
        let text = response
            .text()
            .await
            .map_err(|e| GithubError::Transport(redact(&e.to_string(), &self.token.0)))?;
        Ok(text)
    }

    fn request(&self, url: &str) -> reqwest::RequestBuilder {
        self.http
            .get(url)
            .bearer_auth(&self.token.0)
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
    }

    async fn get_json<T: DeserializeOwned>(&self, url: &str) -> Result<T, GithubError> {
        self.execute_json(self.request(url)).await
    }

    pub(crate) async fn execute_json<T: DeserializeOwned>(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<T, GithubError> {
        let response = self.execute(request).await?;
        let text = response
            .text()
            .await
            .map_err(|e| GithubError::Transport(redact(&e.to_string(), &self.token.0)))?;
        parse_json(&text, &self.token.0)
    }

    /// Send and map non-success statuses to typed errors. On success the
    /// response is returned unread so callers can inspect headers/body.
    pub(crate) async fn execute(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, GithubError> {
        let response = request
            .send()
            .await
            .map_err(|e| GithubError::Transport(redact(&e.to_string(), &self.token.0)))?;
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
        let retry_after_secs = retry_after_header.or_else(|| {
            if !rate_limited {
                return None;
            }
            let reset = response
                .headers()
                .get("x-ratelimit-reset")
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<u64>().ok())?;
            let now = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
            Some(reset.saturating_sub(now.as_secs()))
        });
        let body = response.text().await.unwrap_or_default();
        let message = redact(&trim_message(&api_message(&body)), &self.token.0);
        Err(match status {
            401 => GithubError::Authentication(message),
            403 if rate_limited => GithubError::RateLimited {
                message,
                retry_after_secs,
            },
            403 => GithubError::Forbidden(message),
            404 => GithubError::NotFound(message),
            429 => GithubError::RateLimited {
                message,
                retry_after_secs,
            },
            500..=599 => GithubError::Server { status, message },
            _ => GithubError::UnexpectedStatus { status, message },
        })
    }
}

pub(crate) fn validate_segment(label: &str, value: &str) -> Result<(), GithubError> {
    let bad = value.is_empty()
        || value
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '/' | '?' | '#'));
    if bad {
        return Err(GithubError::InvalidInput(format!(
            "{label} must be a single non-empty path segment"
        )));
    }
    Ok(())
}

pub(crate) fn parse_json<T: DeserializeOwned>(text: &str, token: &str) -> Result<T, GithubError> {
    serde_json::from_str(text)
        .map_err(|e| GithubError::Parse(redact(&trim_message(&e.to_string()), token)))
}

fn api_message(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("message").and_then(|m| m.as_str()).map(str::to_owned))
        .unwrap_or_else(|| body.to_owned())
}

#[derive(Debug, Deserialize)]
struct RepositoryWire {
    id: u64,
    owner: OwnerWire,
    name: String,
    full_name: String,
    html_url: String,
}

#[derive(Debug, Deserialize)]
struct OwnerWire {
    login: String,
}

#[derive(Debug, Deserialize)]
struct PullRequestWire {
    number: u64,
    html_url: String,
    state: String,
    base: RefWire,
    head: RefWire,
    author_association: String,
}

#[derive(Debug, Deserialize)]
struct PullRequestListWire {
    number: u64,
    html_url: String,
    state: String,
    head: RefWire,
}

#[derive(Debug, Deserialize)]
struct RefWire {
    #[serde(rename = "ref")]
    ref_name: String,
    sha: String,
}

#[derive(Debug, Deserialize)]
pub(crate) struct CommentWire {
    pub(crate) id: u64,
    #[serde(default)]
    pub(crate) body: Option<String>,
    #[serde(default)]
    pub(crate) html_url: Option<String>,
    #[serde(default)]
    pub(crate) author_association: Option<String>,
    #[serde(default)]
    pub(crate) user: Option<UserWire>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct UserWire {
    #[serde(rename = "type", default)]
    pub(crate) user_type: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct CommentBody<'a> {
    pub(crate) body: &'a str,
}
