//! Typed GitHub API errors (spec §14.2: exit code 7 class).

use thiserror::Error;

/// A failure talking to the GitHub API.
///
/// Every variant belongs to the exit-code-7 class defined by spec §14.2
/// ("GitHub API or permission failure"); `openfox-cli` wiring (Todos 21/22)
/// maps this error to that code. `InvalidFeedback` is the rejectable
/// classification for a feedback comment that carries the marker but a
/// malformed payload: workflows must reject it before any dispatch.
///
/// Display text is sanitized at construction: it carries at most the HTTP
/// status and a trimmed slice of the API `message` field. The token, other
/// headers, and environment values never appear here.
#[derive(Debug, Error)]
pub enum GithubError {
    /// The request never completed (DNS, connect, TLS, timeout, body read).
    #[error("github transport error: {0}")]
    Transport(String),
    /// HTTP 401.
    #[error("github authentication failed (401): {0}")]
    Authentication(String),
    /// HTTP 403 (permission; rate limiting has its own variant).
    #[error("github forbidden (403): {0}")]
    Forbidden(String),
    /// HTTP 404.
    #[error("github not found (404): {0}")]
    NotFound(String),
    /// HTTP 429, or a 403 carrying rate-limit signals.
    #[error("github rate limited: {message}")]
    RateLimited {
        /// Trimmed API message.
        message: String,
        /// Seconds to wait before retrying: the `Retry-After` header when
        /// sent, otherwise derived from `x-ratelimit-reset`.
        retry_after_secs: Option<u64>,
    },
    /// HTTP 5xx.
    #[error("github server error ({status}): {message}")]
    Server {
        /// HTTP status code.
        status: u16,
        /// Trimmed API message.
        message: String,
    },
    /// Any other unexpected HTTP status.
    #[error("github unexpected status ({status}): {message}")]
    UnexpectedStatus {
        /// HTTP status code.
        status: u16,
        /// Trimmed API message.
        message: String,
    },
    /// A success response whose body did not match the expected shape.
    #[error("github response parse error: {0}")]
    Parse(String),
    /// Invalid caller input (empty owner/repo, empty token, bad base URL).
    #[error("github invalid input: {0}")]
    InvalidInput(String),
    /// No usable token: `GITHUB_TOKEN` was unset or empty.
    #[error("github token missing: set GITHUB_TOKEN")]
    MissingToken,
    /// The feedback marker was present but the payload was not valid
    /// Feedback IR. Rejectable before any regeneration or job dispatch.
    #[error("invalid feedback payload: {0}")]
    InvalidFeedback(String),
}

impl GithubError {
    /// Spec §14.2 exit code for this error class.
    pub const fn exit_code(&self) -> u8 {
        7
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

/// Remove the token from any string about to enter an error.
pub(crate) fn redact(message: &str, token: &str) -> String {
    if token.is_empty() {
        message.to_owned()
    } else {
        message.replace(token, "***")
    }
}
