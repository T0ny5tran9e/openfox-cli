//! Deployment provider (Surge) and the trusted deployment registry.
//!
//! Spec §13 contract (provider-independent):
//!
//! ```text
//! publish(artifact)  -> DeploymentRecord   (registry-trusted identity)
//! teardown(identity) -> ()                 (registry-resolved only)
//! reconcile(closed)  -> ReconcileReport    (idempotent sweeps)
//! dry_run(request)   -> PublishPlan        (no spawn, no writes, no token)
//! ```
//!
//! Trust rules (spec §13, §12.2, §18.7):
//! - The domain grammar is
//!   `pr-<pr_number>-<deployment_id>-<repository_slug>.<base_domain>`
//!   where `deployment_id` is the secret random component: 128 bits from
//!   `/dev/urandom`, hex encoded, NEVER derived from PR number,
//!   repository name, SHA, or artifact content. `pr_number`, the
//!   repository slug, and the configured base domain are public naming
//!   components. A domain is NEVER inferred from comment text: teardown
//!   resolves only through a registry record whose repository, PR,
//!   deployment_id, and domain all match the caller's identity exactly.
//! - Publishing records the deployment AFTER the Surge publish succeeds;
//!   if that registry write fails the deployment is orphaned and the
//!   typed error says so (manual teardown by exact domain).
//! - Registry writes in production go ONLY through [`ContentsStore`]
//!   (default-branch contents API, sha precondition, machine commit
//!   `openfox: registry update`) from trusted jobs. [`FileStore`] is for
//!   tests/local dev only and must never be committed to a PR branch;
//!   `--dry-run` writes nothing anywhere. The default-branch registry
//!   commit is the sole exception to D11's no-commit rule (reviewed PR
//!   code only).
//! - `SURGE_TOKEN` is passed to the Surge child process via its
//!   environment only, at spawn time. It is never printed, logged, or
//!   embedded in errors/artifacts; child output is token-redacted before
//!   it can enter a diagnostic. Trusted production construction MUST set
//!   `with_require_token(true)` so a missing token refuses before spawn
//!   instead of letting the Surge CLI prompt interactively.
//! - Publish/teardown/reconcile are idempotent: tearing down an
//!   already-cleaned deployment is a no-op success.

mod contents;
mod contents_get;
mod error;
mod host;
mod label;
mod registry;
mod spawn;
mod surge;

pub use contents::{ContentsStore, GITHUB_TOKEN_ENV_VAR};
pub use error::DeployError;
pub use host::{publish_html_file, validate_base_domain, validate_host_domain};
pub use label::{domain_for, mint_label_hex, repository_slug};
pub use registry::{
    DeploymentRecord, DeploymentStatus, FileStore, REGISTRY_COMMIT_MESSAGE, REGISTRY_PATH,
    RegistryStore,
};
pub use surge::{SURGE_BASE_DOMAIN_ENV_VAR, SURGE_TOKEN_ENV_VAR, SurgeProvider};

use std::fmt;
use std::path::PathBuf;

/// Everything trusted input for one publish. `now` is a caller-supplied
/// RFC 3339 timestamp (the library keeps no clock of its own).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishRequest {
    /// Artifact file to publish (e.g. the rendered review HTML).
    pub artifact_path: PathBuf,
    /// Immutable GitHub repository id.
    pub repository_id: u64,
    /// Repository name (public naming component; slugified for the domain).
    pub repository_name: String,
    /// Pull request number.
    pub pr_number: u64,
    /// Review generation id.
    pub review_id: String,
    /// Head SHA the review was generated for.
    pub head_sha: String,
    /// Caller-supplied RFC 3339 timestamp for the new record.
    pub now: String,
}

/// Exact registry identity for teardown. Every field must match the
/// registry record; a domain supplied from comment text can never match
/// unless it is byte-identical to the recorded domain AND the repo/PR/
/// deployment_id also match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeploymentIdentity {
    /// Immutable GitHub repository id.
    pub repository_id: u64,
    /// Pull request number.
    pub pr_number: u64,
    /// Deployment id (the random hex label recorded at publish).
    pub deployment_id: String,
    /// Exact recorded domain.
    pub domain: String,
}

/// What a publish WOULD do. Carries no secret by construction: there is
/// no token field, and `Display` prints only the plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishPlan {
    /// Domain that would be minted and published.
    pub domain: String,
    /// Deployment id that would be recorded.
    pub deployment_id: String,
    /// Artifact path that would be published.
    pub artifact_path: PathBuf,
    /// Repository id that would be recorded.
    pub repository_id: u64,
    /// PR number that would be recorded.
    pub pr_number: u64,
    /// Review id that would be recorded.
    pub review_id: String,
    /// Head SHA that would be recorded.
    pub head_sha: String,
}

impl fmt::Display for PublishPlan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "deploy publish plan (dry-run):\n\
             domain: {}\n\
             deployment_id: {}\n\
             repository_id: {}\n\
             pr_number: {}\n\
             review_id: {}\n\
             head_sha: {}\n\
             artifact: {}\n\
             surge: would run `surge <artifact> <domain>`\n\
             registry: would record status=active in {REGISTRY_PATH} (default branch)\n\
             no changes made; no token printed",
            self.domain,
            self.deployment_id,
            self.repository_id,
            self.pr_number,
            self.review_id,
            self.head_sha,
            self.artifact_path.display(),
        )
    }
}

/// Outcome of one reconcile sweep over closed PRs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReconcileReport {
    /// Domains torn down and marked cleaned during this sweep.
    pub torn_down: Vec<String>,
    /// Domains already cleaned before this sweep (left untouched).
    pub already_cleaned: Vec<String>,
    /// Domains whose teardown failed (left `failed` for the next sweep).
    pub failed: Vec<String>,
}

/// Deployment provider contract (spec §13), independent of Surge.
pub trait DeployProvider {
    /// Publish one artifact to a freshly minted random domain, then
    /// record the deployment in the registry. Re-running with a new
    /// request mints a new deployment; the request carries no derived
    /// identity.
    fn publish(
        &self,
        request: &PublishRequest,
    ) -> impl std::future::Future<Output = Result<DeploymentRecord, DeployError>> + Send;

    /// Tear down exactly the registry deployment named by `identity`.
    /// Foreign, mismatched, or unknown identities are refused before any
    /// subprocess runs; already-cleaned deployments are an Ok no-op.
    fn teardown(
        &self,
        identity: &DeploymentIdentity,
        now: &str,
    ) -> impl std::future::Future<Output = Result<(), DeployError>> + Send;

    /// Tear down every non-cleaned deployment belonging to a closed PR
    /// in `closed_prs` (repository_id, pr_number pairs supplied by the
    /// trusted caller from GitHub state). Idempotent; deployments of
    /// open PRs and unrelated deployments are untouched.
    fn reconcile(
        &self,
        closed_prs: &[(u64, u64)],
        now: &str,
    ) -> impl std::future::Future<Output = Result<ReconcileReport, DeployError>> + Send;

    /// Compute the publish plan without spawning Surge, writing the
    /// registry, or printing any token (Example E).
    fn dry_run(&self, request: &PublishRequest) -> Result<PublishPlan, DeployError>;
}

impl DeploymentRecord {
    /// The exact teardown identity for this record.
    pub fn identity(&self) -> DeploymentIdentity {
        DeploymentIdentity {
            repository_id: self.repository_id,
            pr_number: self.pr_number,
            deployment_id: self.deployment_id.clone(),
            domain: self.domain.clone(),
        }
    }
}

pub(crate) fn validate_field<'a>(label: &str, value: &'a str) -> Result<&'a str, DeployError> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed.chars().any(|c| c.is_control()) {
        return Err(DeployError::InvalidInput(format!(
            "{label} must be a non-empty single-line value"
        )));
    }
    Ok(trimmed)
}

pub(crate) fn validate_publish_request(request: &PublishRequest) -> Result<(), DeployError> {
    if request.repository_id == 0 {
        return Err(DeployError::InvalidInput(
            "repository_id must be non-zero".to_owned(),
        ));
    }
    if request.pr_number == 0 {
        return Err(DeployError::InvalidInput(
            "pr_number must be non-zero".to_owned(),
        ));
    }
    // Normalized slug is used later by domain_for; validation only here.
    repository_slug(&request.repository_name)?;
    validate_field("review_id", &request.review_id)?;
    validate_field("head_sha", &request.head_sha)?;
    validate_field("now", &request.now)?;
    if request.artifact_path.as_os_str().is_empty() {
        return Err(DeployError::InvalidInput(
            "artifact_path must be non-empty".to_owned(),
        ));
    }
    if !request.artifact_path.is_file() {
        return Err(DeployError::InvalidInput(format!(
            "artifact path is not a file: {}",
            request.artifact_path.display()
        )));
    }
    Ok(())
}

pub(crate) fn validate_timestamp(now: &str) -> Result<&str, DeployError> {
    validate_field("now", now)
}
