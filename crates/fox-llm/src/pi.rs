//! Pi adapter for `@earendil-works/pi-coding-agent` (spec §9.3, Todo 12).
//!
//! Exactly one mode is implemented: print (`--print`), chosen from the
//! live probe recorded in `docs/provider-contract.md` (installed
//! `pi 1.10.0`; `--print`, `--no-session`, `--no-tools`,
//! `--no-extensions`, and `--no-context-files` all present in
//! `pi --help`). JSON and RPC modes are deliberately not implemented.
//!
//! The prompt is sent on stdin with no positional message: Pi treats
//! piped stdin as the prompt (it prepends piped stdin to the first
//! prompt; with no positional prompt, stdin alone is the prompt), which
//! also keeps prompt text out of argv. The model ID is passed verbatim
//! to `--model`; probed help shows `--model provider/id` needs no
//! `--provider` flag, so no provider split is performed. Credentials
//! are never passed as argv (`--api-key` would be process-visible);
//! Pi reads its own env/auth configuration as the CLI user configured.
//!
//! Production callers go through
//! [`ReviewProvider::generate_review_bounded`], which enforces the
//! output-size cap and sanitizes these diagnostics; this adapter still
//! applies its own configured timeout (kill-on-drop child) and bounds
//! the stderr diagnostics it captures.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::config::DEFAULT_TIMEOUT_SECS;
use crate::provider::{
    ProviderCapabilities, ProviderError, ProviderResponse, ReviewProvider, ReviewRequest,
};

/// Provider ID reported in responses (spec §9.2).
pub const PI_PROVIDER_ID: &str = "pi";

/// Maximum total bytes of stderr diagnostics retained (bounded capture;
/// the bounded wrapper re-sanitizes these lines against caller secrets).
const MAX_DIAGNOSTIC_BYTES: usize = 4_096;
const MAX_DIAGNOSTIC_LINE_CHARS: usize = 512;

/// Case-insensitive stderr substrings that mean the configured model
/// cannot be served. Documented in `docs/provider-contract.md`.
const UNSUPPORTED_MODEL_MARKERS: &[&str] = &[
    "model not found",
    "no such model",
    "unsupported model",
    "unknown model",
    "model unavailable",
    "invalid model",
    "not a valid model",
];

/// Case-insensitive stderr substrings that mean credentials failed;
/// mapped to the text-free [`ProviderError::Authentication`].
const AUTHENTICATION_MARKERS: &[&str] = &[
    "authentication failed",
    "unauthorized",
    "invalid api key",
    "invalid x-api-key",
];

/// Pi subprocess adapter. Holds only the executable path and the
/// adapter-level timeout; per-request bounds stay with the wrapper.
#[derive(Debug, Clone)]
pub struct PiProvider {
    executable: PathBuf,
    timeout: Duration,
}

impl Default for PiProvider {
    fn default() -> Self {
        Self {
            executable: PathBuf::from("pi"),
            timeout: Duration::from_secs(DEFAULT_TIMEOUT_SECS),
        }
    }
}

impl PiProvider {
    /// Adapter for `executable` with an explicit adapter-level timeout.
    pub fn new(executable: impl Into<PathBuf>, timeout: Duration) -> Self {
        Self {
            executable: executable.into(),
            timeout,
        }
    }

    /// Adapter for an explicit executable with the spec-default timeout.
    pub fn with_executable(executable: impl Into<PathBuf>) -> Self {
        Self::new(executable, Duration::from_secs(DEFAULT_TIMEOUT_SECS))
    }

    /// The configured executable path.
    pub fn executable(&self) -> &Path {
        &self.executable
    }

    /// The configured adapter-level timeout.
    pub fn timeout(&self) -> Duration {
        self.timeout
    }
}

/// Exact argv (excluding the executable) for one print-mode run.
/// The prompt is never an argument; it travels on stdin.
fn build_args(model_id: &str) -> Vec<String> {
    [
        "--print",
        "--no-session",
        "--no-context-files",
        "--no-extensions",
        "--no-tools",
        "--model",
        model_id,
    ]
    .iter()
    .map(|arg| (*arg).to_owned())
    .collect()
}

/// Whether `stderr` (lowercased) contains any documented marker.
fn contains_marker(stderr_lower: &str, markers: &[&str]) -> bool {
    markers.iter().any(|marker| stderr_lower.contains(marker))
}

/// Bound stderr into diagnostics: non-empty lines, each capped in
/// characters, cumulative bytes capped at [`MAX_DIAGNOSTIC_BYTES`].
fn bounded_diagnostics(stderr: &[u8]) -> Vec<String> {
    let text = String::from_utf8_lossy(stderr);
    let mut diagnostics = Vec::new();
    let mut total_bytes = 0_usize;
    for line in text.lines() {
        let line = line.trim_end();
        if line.is_empty() || total_bytes >= MAX_DIAGNOSTIC_BYTES {
            continue;
        }
        let capped: String = line.chars().take(MAX_DIAGNOSTIC_LINE_CHARS).collect();
        total_bytes = total_bytes.saturating_add(capped.len());
        diagnostics.push(capped);
    }
    diagnostics
}

#[async_trait::async_trait]
impl ReviewProvider for PiProvider {
    fn id(&self) -> &'static str {
        PI_PROVIDER_ID
    }

    async fn capabilities(&self) -> Result<ProviderCapabilities, ProviderError> {
        Ok(ProviderCapabilities {
            structured_output: false,
            streaming: false,
            max_context_tokens: None,
            max_output_tokens: None,
        })
    }

    async fn generate_review(
        &self,
        request: ReviewRequest,
    ) -> Result<ProviderResponse, ProviderError> {
        // Reject before spawn: no executable runs for an empty request.
        if request.model_id.trim().is_empty() {
            return Err(ProviderError::UnsupportedModel {
                model: request.model_id.clone(),
            });
        }
        if request.prompt.trim().is_empty() {
            return Err(ProviderError::InvalidResponse {
                reason: "prompt is empty".to_owned(),
            });
        }

        let started = Instant::now();
        let mut command = Command::new(&self.executable);
        command
            .args(build_args(&request.model_id))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(ProviderError::MissingExecutable {
                    executable: self.executable.display().to_string(),
                });
            }
            Err(error) => {
                return Err(ProviderError::Unavailable {
                    reason: format!("failed to spawn pi ({})", error.kind()),
                });
            }
        };

        let mut stdin = match child.stdin.take() {
            Some(stdin) => stdin,
            None => {
                return Err(ProviderError::Unavailable {
                    reason: "pi stdin unavailable".to_owned(),
                });
            }
        };
        let prompt = request.prompt.clone();
        let write_and_wait = async {
            // A child that exits before reading stdin breaks the write;
            // that must not mask the child's own exit classification, so
            // the write result is only fatal when the child succeeded.
            let write_result = async {
                stdin.write_all(prompt.as_bytes()).await?;
                stdin.flush().await
            }
            .await;
            drop(stdin);
            let output = child
                .wait_with_output()
                .await
                .map_err(|error| format!("failed to wait for pi ({})", error.kind()))?;
            if let Err(error) = write_result
                && output.status.success()
            {
                return Err(format!(
                    "failed to write prompt to pi stdin ({})",
                    error.kind()
                ));
            }
            Ok(output)
        };
        let output = match tokio::time::timeout(self.timeout, write_and_wait).await {
            Err(_elapsed) => {
                return Err(ProviderError::Timeout {
                    timeout: self.timeout,
                });
            }
            Ok(Err(reason)) => {
                return Err(ProviderError::Unavailable { reason });
            }
            Ok(Ok(output)) => output,
        };

        let stderr_lower = String::from_utf8_lossy(&output.stderr).to_lowercase();
        let status_code = output.status.code().unwrap_or(-1);
        if !output.status.success() {
            if contains_marker(&stderr_lower, UNSUPPORTED_MODEL_MARKERS) {
                return Err(ProviderError::UnsupportedModel {
                    model: request.model_id.clone(),
                });
            }
            if contains_marker(&stderr_lower, AUTHENTICATION_MARKERS) {
                return Err(ProviderError::Authentication);
            }
            return Err(ProviderError::NonZeroExit {
                status: status_code,
            });
        }

        let text = match String::from_utf8(output.stdout) {
            Ok(text) => text,
            Err(_) => {
                return Err(ProviderError::InvalidResponse {
                    reason: "pi stdout is not valid UTF-8".to_owned(),
                });
            }
        };
        let text = text.trim_end_matches(['\r', '\n']).to_owned();
        if text.is_empty() {
            return Err(ProviderError::EmptyResponse);
        }

        Ok(ProviderResponse {
            text,
            provider_id: PI_PROVIDER_ID.to_owned(),
            model_id: Some(request.model_id.clone()),
            duration: started.elapsed(),
            token_usage: None,
            subprocess_exit: Some(status_code),
            diagnostics: bounded_diagnostics(&output.stderr),
        })
    }
}
