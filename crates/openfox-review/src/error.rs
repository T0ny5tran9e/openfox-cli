//! Typed errors for the review pipeline (spec §10, §14.2).
//!
//! Every variant carries its spec §14.2 exit-code class: provider
//! failures are code 3, invalid or incomplete model output is code 4
//! (the `SchemaClass` spine: no Review IR is ever emitted on this
//! path), and diff acquisition failures are code 5.

use thiserror::Error;

/// Errors produced by [`crate::run_review`].
#[derive(Debug, Error)]
pub enum ReviewError {
    /// The configured provider failed (exit code 3 class).
    #[error("provider failed: {0}")]
    Provider(#[from] openfox_agent::ProviderError),

    /// Model output was not a valid, complete Review IR for the
    /// acquired diff (exit code 4 class). Covers both
    /// `openfox_schema::Review::parse` failures and post-validation
    /// against the diff snapshot: SHA or identity mismatch, missing
    /// chapter coverage, empty summary fields, findings on unknown
    /// or binary files, and finding lines outside their hunks.
    /// No IR is emitted when this variant is returned.
    #[error("invalid model output: {reason}")]
    SchemaClass {
        /// Human-readable rejection reason. Never echoes model text
        /// beyond short identifiers (paths, IDs, SHAs).
        reason: String,
    },

    /// Diff acquisition failed (exit code 5 class).
    #[error("diff acquisition failed: {0}")]
    Diff(#[from] openfox_diff::DiffError),
}

impl ReviewError {
    /// Spec §14.2 exit code for this error's class.
    #[must_use]
    pub const fn exit_code(&self) -> u8 {
        match self {
            Self::Provider(_) => 3,
            Self::SchemaClass { .. } => 4,
            Self::Diff(_) => 5,
        }
    }

    /// Build a [`Self::SchemaClass`] rejection with a formatted reason.
    pub fn schema_class(reason: String) -> Self {
        Self::SchemaClass { reason }
    }
}
