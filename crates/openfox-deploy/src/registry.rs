//! Deployment registry: record schema, store trait, and the local
//! file-backed store (spec §13, §6, §12.2).
//!
//! The registry lives at `.openfox/registry.json` on the DEFAULT branch.
//! Its schema is a JSON array of [`DeploymentRecord`] objects, in the
//! order first published; updates never delete records, they transition
//! `status` (`active` -> `cleaned`, or `failed`). Production writes happen
//! ONLY through [`crate::ContentsStore`] (GitHub contents API with a
//! current-sha precondition, machine commit `openfox: registry update`)
//! from trusted deploy/cleanup/reconcile jobs. This default-branch
//! registry commit is the sole exception to D11's no-commit rule, which
//! governs reviewed PR code only. The registry is NEVER written to a
//! reviewed PR branch, by local runs, or by `--dry-run` paths.
//!
//! [`FileStore`] exists for tests and local development ONLY: it reads and
//! merges the same JSON shape from a local path. Anything a local run
//! writes there must not be committed to a PR branch; trusted jobs always
//! go through the contents API.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{DeployError, trim_message};

/// Registry location on the default branch (spec §13 trust rule).
pub const REGISTRY_PATH: &str = ".openfox/registry.json";

/// Machine-commit message for every registry update via the contents API.
pub const REGISTRY_COMMIT_MESSAGE: &str = "openfox: registry update";

/// Total PUT attempts in the contents store: first attempt + 3 retries.
pub const MAX_PUT_ATTEMPTS: u64 = 4;

/// Lifecycle status of one registry record.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeploymentStatus {
    /// Published via Surge and live.
    Active,
    /// Torn down (or found already gone) and marked cleaned.
    Cleaned,
    /// Publish or teardown failed; reconcile retries cleanup for these.
    Failed,
}

/// One registry-trusted deployment identity. `created_at`/`updated_at`
/// are caller-supplied RFC 3339 timestamps from the trusted job (the
/// library keeps no clock of its own, mirroring openfox-review).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeploymentRecord {
    /// Immutable GitHub repository id (spec §12.1; never owner/name text).
    pub repository_id: u64,
    /// Pull request number the deployment belongs to.
    pub pr_number: u64,
    /// Review generation id that produced the artifact.
    pub review_id: String,
    /// Head SHA the review was generated for.
    pub head_sha: String,
    /// Exact Surge domain (`pr-<n>-<32-hex-label>-<repo-slug>.<base>`).
    /// Opaque at rest: legacy records keep their stored domain and
    /// teardown/reconcile use it verbatim, never a reconstruction.
    pub domain: String,
    /// Deployment identity: the random hex label minted at publish.
    pub deployment_id: String,
    /// Lifecycle status.
    pub status: DeploymentStatus,
    /// When the record was created (RFC 3339, caller supplied).
    pub created_at: String,
    /// When the record last changed status (RFC 3339, caller supplied).
    pub updated_at: String,
}

/// Read/write access to the registry, with optimistic concurrency.
///
/// `load` returns the records plus the store's current precondition token
/// (the file's GitHub blob SHA for the contents store, `None` for the
/// local file store). `put` writes the full desired record set guarded by
/// that token and returns the new token when the store has one.
pub trait RegistryStore {
    /// Load all records and the current precondition token.
    fn load(
        &self,
    ) -> impl std::future::Future<
        Output = Result<(Vec<DeploymentRecord>, Option<String>), DeployError>,
    > + Send;

    /// Replace the registry with `records` if the precondition still
    /// holds. The contents store retries conflicts internally (re-GET,
    /// re-apply the caller's changes onto the fresh set, PUT again), at
    /// most 3 retries after the first attempt.
    fn put(
        &self,
        records: &[DeploymentRecord],
        precondition_sha: Option<&str>,
    ) -> impl std::future::Future<Output = Result<Option<String>, DeployError>> + Send;
}

/// Local JSON file store (tests/dev only; see module docs).
#[derive(Debug, Clone)]
pub struct FileStore {
    path: PathBuf,
}

impl FileStore {
    /// Store backed by the registry file at `path`.
    pub const fn new(path: PathBuf) -> Self {
        Self { path }
    }

    /// Store at `<dir>/.openfox/registry.json`.
    pub fn in_dir(dir: &Path) -> Self {
        Self {
            path: dir.join(REGISTRY_PATH),
        }
    }

    /// The backing file path.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl RegistryStore for FileStore {
    async fn load(&self) -> Result<(Vec<DeploymentRecord>, Option<String>), DeployError> {
        match std::fs::read_to_string(&self.path) {
            Ok(text) => Ok((parse_records(&text)?, None)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((Vec::new(), None)),
            Err(e) => Err(DeployError::Registry(format!(
                "read {}: {}",
                self.path.display(),
                trim_message(&e.to_string())
            ))),
        }
    }

    async fn put(
        &self,
        records: &[DeploymentRecord],
        _precondition_sha: Option<&str>,
    ) -> Result<Option<String>, DeployError> {
        // Local single-writer store: the sha precondition is a
        // contents-API guarantee only (module docs). Written via a
        // sibling temp file + rename so a crash never leaves a torn file.
        let text = serialize_records(records)?;
        if let Some(parent) = self.path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                DeployError::Registry(format!(
                    "create {}: {}",
                    parent.display(),
                    trim_message(&e.to_string())
                ))
            })?;
        }
        let tmp = self
            .path
            .with_extension(format!("tmp{}", std::process::id()));
        std::fs::write(&tmp, &text).map_err(|e| {
            DeployError::Registry(format!(
                "write {}: {}",
                tmp.display(),
                trim_message(&e.to_string())
            ))
        })?;
        std::fs::rename(&tmp, &self.path).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            DeployError::Registry(format!(
                "rename {} -> {}: {}",
                tmp.display(),
                self.path.display(),
                trim_message(&e.to_string())
            ))
        })?;
        Ok(None)
    }
}

pub(crate) fn parse_records(text: &str) -> Result<Vec<DeploymentRecord>, DeployError> {
    serde_json::from_str(text).map_err(|e| {
        DeployError::Registry(format!("parse registry: {}", trim_message(&e.to_string())))
    })
}

pub(crate) fn serialize_records(records: &[DeploymentRecord]) -> Result<String, DeployError> {
    let mut text = serde_json::to_string_pretty(records)
        .map_err(|e| DeployError::Registry(format!("serialize registry: {e}")))?;
    text.push('\n');
    Ok(text)
}

/// Overlay `desired` onto `fresh` by deployment_id: caller-changed and
/// caller-new records win, records only present in `fresh` (a concurrent
/// trusted writer) are preserved. Used to re-apply a put after a conflict.
pub(crate) fn merge_records(
    fresh: &[DeploymentRecord],
    desired: &[DeploymentRecord],
) -> Vec<DeploymentRecord> {
    let mut merged = fresh.to_vec();
    for record in desired {
        if let Some(slot) = merged
            .iter_mut()
            .find(|r| r.deployment_id == record.deployment_id)
        {
            *slot = record.clone();
        } else {
            merged.push(record.clone());
        }
    }
    merged
}
