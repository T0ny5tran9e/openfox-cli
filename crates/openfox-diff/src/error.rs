//! Typed errors for diff acquisition (spec §10 pipeline, §14.2 exit code 5).
//!
//! `Display`/`Error` are hand-written instead of derived via `thiserror`:
//! `similar` is dependency-free, keeping openfox-diff dependency-light
//! under the workspace dependency license policy (`deny.toml`: MIT /
//! Apache-2.0 allowlist with narrow per-crate exceptions) without proc-macros.

use std::fmt;

/// Exit-code class for every [`DiffError`]: spec §14.2 code 5 (git/diff).
/// `openfox-cli` maps this crate's errors onto `CliError::GitDiff` (exit 5).
pub const EXIT_CODE_GIT_DIFF: i32 = 5;

/// Errors produced while resolving refs or acquiring a diff.
///
/// Error text is sanitized by construction: the only free-form parts are the
/// caller-supplied ref name and, at most, the first line of Git's stderr
/// (trimmed and truncated, see `git::sanitized_first_line`). Environment
/// values and credentials are never included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiffError {
    /// Empty ref, ref starting with `-`, or ref containing whitespace/control
    /// characters. Rejected before Git is invoked.
    InvalidRef {
        /// The rejected reference, exactly as supplied.
        reference: String,
    },
    /// `git rev-parse --verify <ref>^{commit}` failed.
    RefNotFound {
        /// The reference that could not be resolved.
        reference: String,
        /// Sanitized first line of Git's stderr.
        detail: String,
    },
    /// The repository path does not exist or is not a directory.
    InvalidRepo {
        /// The supplied repository path.
        path: String,
    },
    /// A `git diff` invocation exited non-zero.
    GitFailed {
        /// Human-readable operation name, e.g. `diff --numstat`.
        operation: String,
        /// Sanitized first line of Git's stderr.
        detail: String,
    },
    /// The `git` executable could not be started.
    Spawn {
        /// OS error text from the failed spawn.
        detail: String,
    },
    /// Machine-readable Git output did not match the expected format.
    Parse {
        /// Static description of the malformed output.
        detail: String,
    },
}

impl fmt::Display for DiffError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRef { reference } => {
                write!(f, "invalid git reference: {reference:?}")
            }
            Self::RefNotFound { reference, detail } => {
                write!(f, "cannot resolve git reference {reference:?}: {detail}")
            }
            Self::InvalidRepo { path } => {
                write!(f, "git repository not found or not a directory: {path}")
            }
            Self::GitFailed { operation, detail } => {
                write!(f, "git {operation} failed: {detail}")
            }
            Self::Spawn { detail } => write!(f, "failed to run git: {detail}"),
            Self::Parse { detail } => {
                write!(f, "failed to parse git diff output: {detail}")
            }
        }
    }
}

impl std::error::Error for DiffError {}

impl DiffError {
    /// Spec §14.2 exit code for this error class (always 5 for now).
    #[must_use]
    pub const fn exit_code(&self) -> i32 {
        EXIT_CODE_GIT_DIFF
    }

    fn parse(detail: impl Into<String>) -> Self {
        Self::Parse {
            detail: detail.into(),
        }
    }
}

/// Build a [`DiffError::Parse`] without exposing the constructor as API.
pub(crate) fn parse_error(detail: impl Into<String>) -> DiffError {
    DiffError::parse(detail)
}
