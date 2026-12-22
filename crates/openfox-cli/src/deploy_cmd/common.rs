//! Shared helpers for `deploy publish`/`teardown`: repository parsing,
//! GitHub client/store construction, and §14.2 error mapping.

use openfox_deploy::{ContentsStore, DeployError};
use openfox_github::{GithubClient, GithubError};

use crate::error::CliError;

pub(crate) fn map_deploy(err: DeployError) -> CliError {
    let message = err.to_string();
    match err.exit_code() {
        2 => CliError::InvalidArgs(message),
        _ => CliError::General(message),
    }
}

pub(crate) fn map_github(err: GithubError) -> CliError {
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
    let token = std::env::var(openfox_github::TOKEN_ENV_VAR)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .ok_or_else(|| CliError::GitHub(GithubError::MissingToken.to_string()))?;
    GithubClient::new(token, base_url).map_err(map_github)
}

/// Surge base domain for `deploy publish`, read from the
/// `OPENFOX_SURGE_BASE_DOMAIN` env var (mirrors the `github_client`
/// env pattern). Fail closed: a missing/empty/whitespace value is an
/// argument error with NO default domain, and a malformed value is
/// rejected by openfox-deploy's validator (invalid input, exit 2).
/// Only publish resolves this; teardown/reconcile/host-html keep using
/// persisted/explicit domains and never consult the env var.
pub(crate) fn surge_base_domain() -> Result<String, CliError> {
    let raw = std::env::var(openfox_deploy::SURGE_BASE_DOMAIN_ENV_VAR)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .ok_or_else(|| {
            CliError::InvalidArgs(format!(
                "{} is not set: deploy publish requires a Surge base domain \
                 (e.g. previews.example.com)",
                openfox_deploy::SURGE_BASE_DOMAIN_ENV_VAR
            ))
        })?;
    openfox_deploy::validate_base_domain(&raw).map_err(map_deploy)
}

/// Production registry store: contents API on the default branch,
/// token from `GITHUB_TOKEN`. openfox-deploy's `from_env` pins branch
/// `main`; reading the same env var here keeps `--registry-branch`
/// explicit. Error text mirrors openfox-deploy's.
pub(crate) fn contents_store(
    owner: &str,
    name: &str,
    branch: &str,
    base_url: &str,
) -> Result<ContentsStore, CliError> {
    let token = std::env::var(openfox_deploy::GITHUB_TOKEN_ENV_VAR)
        .ok()
        .map(|v| v.trim().to_owned())
        .filter(|v| !v.is_empty())
        .ok_or_else(|| {
            CliError::General(format!(
                "contents registry store: {} is not set",
                openfox_deploy::GITHUB_TOKEN_ENV_VAR
            ))
        })?;
    ContentsStore::new_with_ref(
        token,
        base_url.to_owned(),
        owner.to_owned(),
        name.to_owned(),
        openfox_deploy::REGISTRY_PATH.to_owned(),
        branch.to_owned(),
    )
    .map_err(map_deploy)
}
