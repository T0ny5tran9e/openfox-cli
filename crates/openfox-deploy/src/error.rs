//! Typed deployment errors (CLI exit codes: invalid input 2, all other
//! deployment failures 1; exit 6 is reserved for degraded review quality).

/// A failure publishing, tearing down, or recording a deployment.
///
/// Display text is sanitized at construction: subprocess output
/// is trimmed to one bounded line and the Surge/GitHub tokens are replaced
/// with `***` before it can reach an error, so secrets never appear in
/// logs, artifacts, or diagnostics (spec §13, §18.7).
#[derive(Debug, thiserror::Error)]
pub enum DeployError {
    /// Caller input failed validation (empty identity fields, missing
    /// artifact file, empty timestamps).
    #[error("invalid deployment input: {0}")]
    InvalidInput(String),
    /// The CSPRNG label could not be minted (`/dev/urandom` unavailable).
    #[error("failed to mint random deployment label: {0}")]
    LabelGeneration(String),
    /// The Surge executable was not found or could not be spawned.
    #[error("surge executable not found or not runnable: {executable}")]
    MissingExecutable {
        /// Path/name of the executable that could not be spawned (never a secret).
        executable: String,
    },
    /// A token-requiring provider was spawned without `SURGE_TOKEN`; the
    /// Surge CLI was not run (it would otherwise prompt interactively).
    #[error("SURGE_TOKEN is not set: trusted deploy jobs must provision it")]
    MissingSurgeToken,
    /// The Surge CLI exited non-zero (or could not be spawned for another
    /// reason). `stderr` is one bounded, token-redacted line.
    #[error("surge {operation} failed with exit status {status}: {stderr}")]
    SurgeCommand {
        /// `publish` or `teardown`.
        operation: String,
        /// Numeric exit status, `terminated-by-signal`, or `spawn-failed`.
        status: String,
        /// Bounded one-line diagnostic with secrets redacted.
        stderr: String,
    },
    /// No Surge/`npx` executable was found for an explicit-domain
    /// publish (see `host::publish_html_file`).
    #[error(
        "surge CLI not found (looked for {looked_for}): install surge (npm install --global surge) \
         or Node/npx, set SURGE_TOKEN, and retry"
    )]
    SurgeCliNotFound {
        /// Program names tried, comma-joined (never a secret).
        looked_for: String,
    },
    /// Staging the artifact directory for an explicit-domain publish
    /// failed (temp dir creation or the `index.html` copy).
    #[error("host-html staging: {0}")]
    Staging(String),
    /// The deployment registry could not be read, parsed, or written.
    #[error("deployment registry error: {0}")]
    Registry(String),
    /// Optimistic-concurrency conflicts outlived every retry in the
    /// contents store (initial attempt + 3 conflict retries).
    #[error("deployment registry conflict persisted after {attempts} attempts")]
    RegistryConflict {
        /// Total PUT attempts made (never more than the retry bound).
        attempts: u64,
    },
    /// Teardown named a deployment that is not in the registry at all.
    #[error("unknown deployment {deployment_id}: not present in registry")]
    UnknownDeployment {
        /// The deployment_id that was looked up.
        deployment_id: String,
    },
    /// Teardown named a deployment whose registry identity does not match
    /// the caller's repository/PR/domain. Foreign deployments are never
    /// touched (spec §13, §18.7).
    #[error("foreign deployment refused: {reason}")]
    ForeignDeployment {
        /// Which identity fields disagreed (ids and domain only, no secrets).
        reason: String,
    },
    /// The deployment went live but recording it in the registry failed.
    /// The deployment is live but unregistered (orphaned): reconcile cannot
    /// find it, so it must be torn down manually by its exact domain.
    #[error(
        "published {domain} ({deployment_id}) but the registry write failed ({source_message}); \
         the deployment is live but unregistered and must be torn down manually"
    )]
    RegistryWriteAfterPublish {
        /// The live domain that could not be recorded.
        domain: String,
        /// The deployment_id that could not be recorded.
        deployment_id: String,
        /// Sanitized registry error text.
        source_message: String,
    },
}

impl DeployError {
    /// CLI exit code for this error: invalid caller input is 2, every
    /// other deployment failure is the general failure code 1 (exit 6
    /// belongs to degraded review quality in the current CLI contract).
    pub const fn exit_code(&self) -> u8 {
        match self {
            DeployError::InvalidInput(_) => 2,
            _ => 1,
        }
    }
}

pub(crate) fn trim_message(message: &str) -> String {
    let one_line: String = message
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let trimmed = one_line.trim();
    let prefix: String = trimmed.chars().take(200).collect();
    if trimmed.chars().count() > 200 {
        format!("{prefix}...")
    } else {
        prefix
    }
}

/// Remove every non-empty secret from a string about to enter an error.
pub(crate) fn redact(message: &str, secrets: &[String]) -> String {
    let mut out = message.to_owned();
    for secret in secrets {
        if !secret.is_empty() {
            out = out.replace(secret.as_str(), "***");
        }
    }
    out
}
