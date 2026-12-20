//! GitHub contents-API registry store: the ONLY production write path.
//!
//! Reads `.openfox/registry.json` from the default branch and writes it
//! back with the current blob SHA as an optimistic precondition, commit
//! message exactly `openfox: registry update`. A 409 conflict re-GETs,
//! re-applies the caller's changes onto the fresh record set, and retries
//! — at most 3 retries after the first attempt (`MAX_PUT_ATTEMPTS`).

use std::fmt;
use std::time::Duration;

use base64::Engine as _;
use serde::{Deserialize, Serialize};

use crate::error::{DeployError, redact, trim_message};
use crate::registry::{
    DeploymentRecord, REGISTRY_COMMIT_MESSAGE, REGISTRY_PATH, RegistryStore, merge_records,
    serialize_records,
};

/// Environment variable holding the least-privilege per-job token.
pub const GITHUB_TOKEN_ENV_VAR: &str = "GITHUB_TOKEN";

struct ContentsToken(String);

impl fmt::Debug for ContentsToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ContentsToken(***)")
    }
}

/// Registry store backed by the GitHub contents API on the default branch.
pub struct ContentsStore {
    http: reqwest::Client,
    base_url: String,
    token: ContentsToken,
    owner: String,
    repo: String,
    path: String,
    branch: String,
}

impl fmt::Debug for ContentsStore {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ContentsStore")
            .field("base_url", &self.base_url)
            .field("owner", &self.owner)
            .field("repo", &self.repo)
            .field("path", &self.path)
            .field("branch", &self.branch)
            .field("token", &self.token)
            .finish_non_exhaustive()
    }
}

impl ContentsStore {
    /// Store for `<owner>/<repo>` at the default registry path on `main`.
    /// `base_url` may be a loopback stub in tests.
    pub fn new(
        token: impl Into<String>,
        base_url: impl Into<String>,
        owner: impl Into<String>,
        repo: impl Into<String>,
    ) -> Result<Self, DeployError> {
        Self::new_with_ref(
            token,
            base_url,
            owner,
            repo,
            REGISTRY_PATH.to_owned(),
            "main".to_owned(),
        )
    }

    /// Store with an explicit registry path and branch.
    pub fn new_with_ref(
        token: impl Into<String>,
        base_url: impl Into<String>,
        owner: impl Into<String>,
        repo: impl Into<String>,
        path: String,
        branch: String,
    ) -> Result<Self, DeployError> {
        let token = token.into();
        if token.trim().is_empty() {
            return Err(DeployError::Registry(
                "contents registry store: token is empty".to_owned(),
            ));
        }
        let owner = owner.into();
        let repo = repo.into();
        validate_segment("owner", &owner)?;
        validate_segment("repo", &repo)?;
        let base_url = base_url.into().trim().trim_end_matches('/').to_owned();
        if !(base_url.starts_with("https://") || base_url.starts_with("http://")) {
            return Err(DeployError::Registry(redact(
                &format!("contents registry store: base_url must be http(s): {base_url}"),
                &[token],
            )));
        }
        let http = reqwest::Client::builder()
            .user_agent("openfox")
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|e| {
                DeployError::Registry(format!(
                    "contents registry store transport: {}",
                    trim_message(&redact(&e.to_string(), std::slice::from_ref(&token)))
                ))
            })?;
        Ok(Self {
            http,
            base_url,
            token: ContentsToken(token),
            owner,
            repo,
            path,
            branch,
        })
    }

    /// Store authenticated with the `GITHUB_TOKEN` environment variable.
    pub fn from_env(
        base_url: impl Into<String>,
        owner: impl Into<String>,
        repo: impl Into<String>,
    ) -> Result<Self, DeployError> {
        let token = std::env::var(GITHUB_TOKEN_ENV_VAR)
            .ok()
            .map(|v| v.trim().to_owned())
            .filter(|v| !v.is_empty())
            .ok_or_else(|| {
                DeployError::Registry(format!(
                    "contents registry store: {GITHUB_TOKEN_ENV_VAR} is not set"
                ))
            })?;
        Self::new(token, base_url, owner, repo)
    }

    pub(crate) fn token_value(&self) -> &String {
        &self.token.0
    }

    pub(crate) fn contents_url(&self, with_ref: bool) -> String {
        let url = format!(
            "{}/repos/{}/{}/contents/{}",
            self.base_url, self.owner, self.repo, self.path
        );
        if with_ref {
            format!("{url}?ref={}", self.branch)
        } else {
            url
        }
    }

    pub(crate) fn request(&self, method: reqwest::Method, url: &str) -> reqwest::RequestBuilder {
        self.http
            .request(method, url)
            .bearer_auth(&self.token.0)
            .header(reqwest::header::ACCEPT, "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28")
    }

    pub(crate) fn api_error(&self, status: u16, body: &str) -> DeployError {
        let message = serde_json::from_str::<serde_json::Value>(body)
            .ok()
            .and_then(|v| v.get("message").and_then(|m| m.as_str()).map(str::to_owned))
            .unwrap_or_else(|| body.to_owned());
        DeployError::Registry(format!(
            "github contents api status {status}: {}",
            trim_message(&redact(&message, std::slice::from_ref(&self.token.0)))
        ))
    }

    pub(crate) fn transport_error(&self, e: &reqwest::Error) -> DeployError {
        DeployError::Registry(format!(
            "contents registry transport: {}",
            trim_message(&redact(&e.to_string(), std::slice::from_ref(&self.token.0)))
        ))
    }
}

enum PutError {
    Conflict,
    Failed(DeployError),
}

#[derive(Debug, Deserialize)]
struct PutContentsWire {
    content: Option<PutContentWire>,
}

#[derive(Debug, Deserialize)]
struct PutContentWire {
    sha: Option<String>,
}

#[derive(Debug, Serialize)]
struct PutBody<'a> {
    message: &'a str,
    content: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    sha: Option<&'a str>,
    branch: &'a str,
}

impl ContentsStore {
    async fn put_once(
        &self,
        records: &[DeploymentRecord],
        precondition_sha: Option<&str>,
    ) -> Result<Option<String>, PutError> {
        let text = serialize_records(records).map_err(PutError::Failed)?;
        let body = PutBody {
            message: REGISTRY_COMMIT_MESSAGE,
            content: base64::engine::general_purpose::STANDARD.encode(text.as_bytes()),
            sha: precondition_sha,
            branch: &self.branch,
        };
        let url = self.contents_url(false);
        let response = self
            .request(reqwest::Method::PUT, &url)
            .json(&body)
            .send()
            .await
            .map_err(|e| PutError::Failed(self.transport_error(&e)))?;
        let status = response.status().as_u16();
        let text = response
            .text()
            .await
            .map_err(|e| PutError::Failed(self.transport_error(&e)))?;
        if status == 409 {
            return Err(PutError::Conflict);
        }
        if !(200..300).contains(&status) {
            return Err(PutError::Failed(self.api_error(status, &text)));
        }
        let wire: PutContentsWire = serde_json::from_str(&text).map_err(|e| {
            PutError::Failed(DeployError::Registry(format!(
                "contents put response parse error: {}",
                trim_message(&redact(&e.to_string(), std::slice::from_ref(&self.token.0)))
            )))
        })?;
        Ok(wire.content.and_then(|c| c.sha))
    }
}

impl RegistryStore for ContentsStore {
    async fn load(&self) -> Result<(Vec<DeploymentRecord>, Option<String>), DeployError> {
        self.get_current().await
    }

    async fn put(
        &self,
        records: &[DeploymentRecord],
        precondition_sha: Option<&str>,
    ) -> Result<Option<String>, DeployError> {
        let mut desired = records.to_vec();
        let mut sha = precondition_sha.map(str::to_owned);
        for attempt in 1..=crate::registry::MAX_PUT_ATTEMPTS {
            match self.put_once(&desired, sha.as_deref()).await {
                Ok(new_sha) => return Ok(new_sha),
                Err(PutError::Failed(e)) => return Err(e),
                Err(PutError::Conflict) => {
                    if attempt == crate::registry::MAX_PUT_ATTEMPTS {
                        break;
                    }
                    let (fresh, fresh_sha) = self.get_current().await?;
                    desired = merge_records(&fresh, &desired);
                    sha = fresh_sha;
                }
            }
        }
        Err(DeployError::RegistryConflict {
            attempts: crate::registry::MAX_PUT_ATTEMPTS,
        })
    }
}

fn validate_segment(label: &str, value: &str) -> Result<(), DeployError> {
    let bad = value.is_empty()
        || value
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '/' | '?' | '#'));
    if bad {
        return Err(DeployError::Registry(format!(
            "contents registry store: {label} must be a single non-empty path segment"
        )));
    }
    Ok(())
}
