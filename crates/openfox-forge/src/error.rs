//! Typed forge errors. Tokens never appear in messages.

use thiserror::Error;

/// A forge operation failure.
#[derive(Debug, Error)]
pub enum ForgeError {
    /// The request never completed (DNS, connect, TLS, timeout, body read).
    #[error("forge transport error: {0}")]
    Transport(String),
    /// HTTP 401.
    #[error("forge authentication failed (401): {0}")]
    Authentication(String),
    /// HTTP 403.
    #[error("forge forbidden (403): {0}")]
    Forbidden(String),
    /// HTTP 404.
    #[error("forge not found (404): {0}")]
    NotFound(String),
    /// HTTP 429, or a 403 carrying rate-limit signals.
    #[error("forge rate limited: {message}")]
    RateLimited {
        /// Trimmed API message.
        message: String,
        /// Seconds to wait before retrying, when known.
        retry_after_secs: Option<u64>,
    },
    /// HTTP 5xx.
    #[error("forge server error ({status}): {message}")]
    Server {
        /// HTTP status code.
        status: u16,
        /// Trimmed API message.
        message: String,
    },
    /// Any other unexpected HTTP status.
    #[error("forge unexpected status ({status}): {message}")]
    UnexpectedStatus {
        /// HTTP status code.
        status: u16,
        /// Trimmed API message.
        message: String,
    },
    /// A success response whose body did not match the expected shape.
    #[error("forge response parse error: {0}")]
    Parse(String),
    /// Invalid caller input.
    #[error("forge invalid input: {0}")]
    InvalidInput(String),
    /// No usable token was provided.
    #[error("forge token missing: set the required environment variable")]
    MissingToken,
    /// The operation is not supported by this forge.
    #[error("forge operation unsupported: {0}")]
    Unsupported(String),
    /// The review target's head SHA does not match the expected commit.
    #[error("forge stale head: expected {expected}, got {actual}")]
    StaleHead {
        /// The commit the review was prepared against.
        expected: String,
        /// The commit the forge currently reports.
        actual: String,
    },
}

impl ForgeError {
    /// Spec §14.2 GitHub/API failure exit class.
    pub const fn exit_code(&self) -> u8 {
        match self {
            Self::StaleHead { .. } => 8,
            _ => 7,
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

/// Remove a token from any string about to enter an error.
pub(crate) fn redact(message: &str, token: &str) -> String {
    if token.is_empty() {
        message.to_owned()
    } else {
        message.replace(token, "***")
    }
}
