//! Surge adapter: argv-only CLI spawns, CSPRNG labels, registry-backed
//! publish/teardown/reconcile (spec §13, §18.7).
//!
//! Probed against Surge 0.59.0 (pinned via pnpm in Todo 20; see
//! `docs/provider-contract.md`): publish is `surge <path> <domain>`,
//! teardown is the canonical `surge <domain> teardown`, and auth is the
//! `SURGE_TOKEN` environment variable. No shell is ever involved: every
//! invocation is an argv array, so domains/paths cannot inject commands.

use std::path::{Path, PathBuf};

use crate::error::DeployError;
use crate::label::{domain_for, mint_label_hex};
use crate::registry::{DeploymentRecord, DeploymentStatus, RegistryStore};
use crate::{
    DeployProvider, DeploymentIdentity, PublishPlan, PublishRequest, ReconcileReport,
    validate_field, validate_publish_request, validate_timestamp,
};

/// Environment variable carrying the Surge token to the child process.
pub const SURGE_TOKEN_ENV_VAR: &str = "SURGE_TOKEN";

/// Environment variable naming the configured Surge base domain for
/// registry-tracked deployments (no default domain exists).
pub const SURGE_BASE_DOMAIN_ENV_VAR: &str = "OPENFOX_SURGE_BASE_DOMAIN";

/// [`DeployProvider`] backed by the Surge CLI and a [`RegistryStore`].
pub struct SurgeProvider<S> {
    store: S,
    executable: PathBuf,
    working_dir: Option<PathBuf>,
    require_token: bool,
    token_override: Option<String>,
    base_domain: Option<String>,
}

impl<S: RegistryStore + Sync> SurgeProvider<S> {
    /// Provider spawning `executable` (normally `surge` from PATH). The
    /// token is read from `SURGE_TOKEN` at each spawn, never stored.
    pub fn new(store: S, executable: impl Into<PathBuf>) -> Self {
        Self {
            store,
            executable: executable.into(),
            working_dir: None,
            require_token: false,
            token_override: None,
            base_domain: None,
        }
    }

    /// Run Surge publishes from this directory (a trusted temp publish
    /// dir prepared by the caller).
    pub fn with_working_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.working_dir = Some(dir.into());
        self
    }

    /// Refuse to spawn when no token resolves. Trusted production jobs
    /// MUST enable this (see crate docs); it prevents the Surge CLI from
    /// falling back to an interactive login prompt in CI.
    pub const fn with_require_token(mut self, require: bool) -> Self {
        self.require_token = require;
        self
    }

    /// Inject this token into the child environment instead of reading
    /// `SURGE_TOKEN`. For tests and trusted callers that already hold the
    /// secret; the value is still only ever passed as a child env var
    /// and is redacted from every diagnostic.
    pub fn with_token_override(mut self, token: impl Into<String>) -> Self {
        self.token_override = Some(token.into());
        self
    }

    /// Configure the Surge base domain for registry-tracked deployments
    /// (the value of `OPENFOX_SURGE_BASE_DOMAIN`). It is validated when
    /// a publish/dry-run computes its domain, before any spawn or
    /// registry write; there is no default base domain.
    pub fn with_base_domain(mut self, base_domain: impl Into<String>) -> Self {
        self.base_domain = Some(base_domain.into());
        self
    }

    fn configured_base_domain(&self) -> Result<String, DeployError> {
        match &self.base_domain {
            Some(raw) => crate::host::validate_base_domain(raw),
            None => Err(DeployError::InvalidInput(format!(
                "{SURGE_BASE_DOMAIN_ENV_VAR} is not configured: set a bare base domain such as previews.example.com"
            ))),
        }
    }

    /// The registry store backing this provider.
    pub const fn store(&self) -> &S {
        &self.store
    }

    pub(crate) const fn require_token(&self) -> bool {
        self.require_token
    }

    pub(crate) fn executable(&self) -> &Path {
        &self.executable
    }

    pub(crate) fn working_dir(&self) -> Option<&Path> {
        self.working_dir.as_deref()
    }

    pub(crate) fn resolve_token(&self) -> Option<String> {
        match &self.token_override {
            Some(token) => {
                if token.trim().is_empty() {
                    None
                } else {
                    Some(token.clone())
                }
            }
            None => std::env::var(SURGE_TOKEN_ENV_VAR)
                .ok()
                .filter(|v| !v.trim().is_empty()),
        }
    }

    /// Best-effort record of a failed publish/teardown attempt. Errors
    /// are intentionally dropped: the primary failure is already being
    /// returned to the caller.
    async fn record_failed(&self, mut record: DeploymentRecord) {
        let Ok((mut records, sha)) = self.store.load().await else {
            return;
        };
        record.status = DeploymentStatus::Failed;
        if let Some(slot) = records
            .iter_mut()
            .find(|r| r.deployment_id == record.deployment_id)
        {
            *slot = record;
        } else {
            records.push(record);
        }
        let _ = self.store.put(&records, sha.as_deref()).await;
    }

    async fn put_or_orphan(
        &self,
        records: &[DeploymentRecord],
        sha: Option<&str>,
        record: &DeploymentRecord,
    ) -> Result<(), DeployError> {
        self.store.put(records, sha).await.map(|_| ()).map_err(|e| {
            DeployError::RegistryWriteAfterPublish {
                domain: record.domain.clone(),
                deployment_id: record.deployment_id.clone(),
                source_message: e.to_string(),
            }
        })
    }
}

impl<S: RegistryStore + Sync> DeployProvider for SurgeProvider<S> {
    async fn publish(&self, request: &PublishRequest) -> Result<DeploymentRecord, DeployError> {
        validate_publish_request(request)?;
        let base = self.configured_base_domain()?;
        let label = mint_label_hex()?;
        let domain = domain_for(
            request.pr_number,
            &request.repository_name,
            request.repository_id,
            &label,
            &base,
        )?;
        let record = DeploymentRecord {
            repository_id: request.repository_id,
            pr_number: request.pr_number,
            review_id: request.review_id.trim().to_owned(),
            head_sha: request.head_sha.trim().to_owned(),
            domain: domain.clone(),
            deployment_id: label,
            status: DeploymentStatus::Active,
            created_at: request.now.trim().to_owned(),
            updated_at: request.now.trim().to_owned(),
        };
        let args = vec![request.artifact_path.display().to_string(), domain.clone()];
        if let Err(e) = self.run_surge(&args, "publish") {
            self.record_failed(record).await;
            return Err(e);
        }
        // Record only after the deployment is live; the load just before
        // the put keeps the precondition window minimal.
        let (mut records, sha) =
            self.store
                .load()
                .await
                .map_err(|e| DeployError::RegistryWriteAfterPublish {
                    domain: record.domain.clone(),
                    deployment_id: record.deployment_id.clone(),
                    source_message: e.to_string(),
                })?;
        records.push(record.clone());
        self.put_or_orphan(&records, sha.as_deref(), &record)
            .await?;
        Ok(record)
    }

    async fn teardown(&self, identity: &DeploymentIdentity, now: &str) -> Result<(), DeployError> {
        validate_timestamp(now)?;
        if identity.repository_id == 0 || identity.pr_number == 0 {
            return Err(DeployError::InvalidInput(
                "teardown identity repository_id/pr_number must be non-zero".to_owned(),
            ));
        }
        validate_field("deployment_id", &identity.deployment_id)?;
        validate_field("domain", &identity.domain)?;
        let (records, sha) = self.store.load().await?;
        let Some(record) = records
            .iter()
            .find(|r| r.deployment_id == identity.deployment_id.trim())
        else {
            return Err(DeployError::UnknownDeployment {
                deployment_id: identity.deployment_id.trim().to_owned(),
            });
        };
        // Exact identity match against the REGISTRY record. The argv
        // below uses the recorded domain, never the caller's string.
        if record.repository_id != identity.repository_id
            || record.pr_number != identity.pr_number
            || record.domain != identity.domain.trim()
        {
            return Err(DeployError::ForeignDeployment {
                reason: format!(
                    "deployment {} belongs to repo {} PR {} domain {}, not repo {} PR {} domain {}",
                    record.deployment_id,
                    record.repository_id,
                    record.pr_number,
                    record.domain,
                    identity.repository_id,
                    identity.pr_number,
                    identity.domain.trim(),
                ),
            });
        }
        if record.status == DeploymentStatus::Cleaned {
            return Ok(());
        }
        let record = record.clone();
        match self.run_surge(&[record.domain.clone(), "teardown".to_owned()], "teardown") {
            Ok(()) => {
                let mut updated = records;
                if let Some(slot) = updated
                    .iter_mut()
                    .find(|r| r.deployment_id == record.deployment_id)
                {
                    slot.status = DeploymentStatus::Cleaned;
                    slot.updated_at = now.trim().to_owned();
                }
                self.store.put(&updated, sha.as_deref()).await?;
                Ok(())
            }
            Err(e) => {
                let mut failed = record.clone();
                failed.updated_at = now.trim().to_owned();
                self.record_failed(failed).await;
                Err(e)
            }
        }
    }

    async fn reconcile(
        &self,
        closed_prs: &[(u64, u64)],
        now: &str,
    ) -> Result<ReconcileReport, DeployError> {
        validate_timestamp(now)?;
        let (records, _) = self.store.load().await?;
        let mut report = ReconcileReport::default();
        for record in &records {
            if !closed_prs.contains(&(record.repository_id, record.pr_number)) {
                continue;
            }
            if record.status == DeploymentStatus::Cleaned {
                report.already_cleaned.push(record.domain.clone());
                continue;
            }
            match self.teardown(&record.identity(), now).await {
                Ok(()) => report.torn_down.push(record.domain.clone()),
                Err(_) => report.failed.push(record.domain.clone()),
            }
        }
        Ok(report)
    }

    fn dry_run(&self, request: &PublishRequest) -> Result<PublishPlan, DeployError> {
        validate_publish_request(request)?;
        let base = self.configured_base_domain()?;
        let label = mint_label_hex()?;
        Ok(PublishPlan {
            domain: domain_for(
                request.pr_number,
                &request.repository_name,
                request.repository_id,
                &label,
                &base,
            )?,
            deployment_id: label,
            artifact_path: request.artifact_path.clone(),
            repository_id: request.repository_id,
            pr_number: request.pr_number,
            review_id: request.review_id.trim().to_owned(),
            head_sha: request.head_sha.trim().to_owned(),
        })
    }
}
