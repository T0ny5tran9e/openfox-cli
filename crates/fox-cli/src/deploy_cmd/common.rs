//! Shared helpers for `deploy publish`/`teardown`: repository parsing,
//! GitHub client/store construction, and §14.2 error mapping.

use fox_deploy::{ContentsStore, DeployError};
use fox_github::{GithubClient, GithubError};

use crate::error::CliError;

pub(crate) fn map_deploy(err: DeployError) -> CliError {
    // Every DeployError variant is exit-code-6 class (§14.2).
    CliError::Deploy(err.to_string())
}

pub(crate) fn map_github(err: GithubError) -> CliError {
    // Every GithubError variant is exit-code-7 class (§14.2).
    CliError::GitHub(err.to_string())
}

/// Split and validate `owner/name` (single segments, exactly one `/`).
pub(crate) fn parse_repo(repo: &str) -> Result<(String, String), CliError> {
    let invalid = || CliError::InvalidArgs(format!("--repo must be owner/name, got '{repo}'"));
    let (owner, name) = repo.split_once('/').ok_or_else(invalid)?;
    let bad = |s: &str| {
        s.is_empty()
            || s.chars()
                .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '/' | '?' | '#'))
    };
    if bad(owner) || bad(name) {
        return Err(invalid());
    }
    Ok((owner.to_owned(), name.to_owned()))
}

/// GitHub client authenticated from the `GITHUB_TOKEN` env var with an
/// overridable base URL (production default). The token value never
/// enters an error: `GithubClient` wraps it redacted.
pub(crate) fn github_client(base_url: &str) -> Result<GithubClient, CliError> {
    let token = std::env::var(fox_github::TOKEN_ENV_VAR)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .ok_or_else(|| CliError::GitHub(GithubError::MissingToken.to_string()))?;
    GithubClient::new(token, base_url).map_err(map_github)
}

/// Production registry store: contents API on the default branch,
/// token from `GITHUB_TOKEN`. fox-deploy's `from_env` pins branch
/// `main`; reading the same env var here keeps `--registry-branch`
/// explicit. Error text mirrors fox-deploy's.
pub(crate) fn contents_store(
    owner: &str,
    name: &str,
    branch: &str,
    base_url: &str,
) -> Result<ContentsStore, CliError> {
    let token = std::env::var(fox_deploy::GITHUB_TOKEN_ENV_VAR)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .ok_or_else(|| {
            CliError::Deploy(format!(
                "contents registry store: {} is not set",
                fox_deploy::GITHUB_TOKEN_ENV_VAR
            ))
        })?;
    ContentsStore::new_with_ref(
        token,
        base_url.to_owned(),
        owner.to_owned(),
        name.to_owned(),
        fox_deploy::REGISTRY_PATH.to_owned(),
        branch.to_owned(),
    )
    .map_err(map_deploy)
}
