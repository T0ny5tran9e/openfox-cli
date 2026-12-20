//! Claude Code headless adapter (spec §9.3, Todo 13).
//!
//! Invocation (argv shape, prompt sent on stdin):
//! `claude -p --output-format json --permission-mode dontAsk
//! --allowedTools "<ALLOWED_TOOLS>" [--model <model_id>]`
//!
//! Flag spellings verified against Context7 `/websites/code_claude`
//! (print mode, permission modes, allowed-tools syntax, `--model`,
//! stdin reading, JSON `result` payload) because the installed local
//! binary is broken (`--version` exits 1, MODULE_NOT_FOUND; recorded
//! as binary-unavailable in `docs/provider-contract.md`). The local
//! probe wins on conflicts; none were observable. `--model` is passed
//! iff the caller supplies a non-empty model ID and the probed build
//! supports the flag; an unsupported flag with a requested model is a
//! typed capability error, never a silent ignore.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

use crate::claude_payload::{looks_like_permission_denial, parse_payload, permission_denied};
use crate::provider::{
    ProviderCapabilities, ProviderError, ProviderResponse, ReviewProvider, ReviewRequest,
};

/// Read-only tool allowlist. `Bash(git diff *)` keeps the space before
/// `*` (Context7: without it, `Bash(git diff*)` also matches
/// `git diff-index`). No write/edit tools, no bare `Bash`.
pub const ALLOWED_TOOLS: &str = "Read,Glob,Grep,Bash(git diff *)";
/// Default per-invocation timeout, matching the §9.4 example bounds.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(600);

/// Capability facts probed from the installed binary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeProbe {
    pub version: String,
    pub supports_output_format_json: bool,
    pub supports_permission_mode: bool,
    pub supports_allowed_tools: bool,
    pub supports_model: bool,
}

/// Headless Claude Code provider over a `claude` subprocess.
#[derive(Debug, Clone)]
pub struct ClaudeCodeProvider {
    executable: PathBuf,
    timeout: Duration,
}

impl Default for ClaudeCodeProvider {
    fn default() -> Self {
        Self::new("claude")
    }
}

impl ClaudeCodeProvider {
    pub fn new(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: executable.into(),
            timeout: DEFAULT_TIMEOUT,
        }
    }

    /// Override the per-invocation timeout (probe and generation).
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    pub fn executable(&self) -> &Path {
        &self.executable
    }

    pub const fn timeout(&self) -> Duration {
        self.timeout
    }

    fn spawn_error(&self, error: &std::io::Error) -> ProviderError {
        if error.kind() == std::io::ErrorKind::NotFound {
            ProviderError::MissingExecutable {
                executable: self.executable.display().to_string(),
            }
        } else {
            ProviderError::Unavailable {
                reason: format!("cannot spawn {}: {error}", self.executable.display()),
            }
        }
    }

    async fn run_capture(
        &self,
        args: &[String],
        stdin_data: Option<&str>,
    ) -> Result<std::process::Output, ProviderError> {
        let mut child = Command::new(&self.executable)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| self.spawn_error(&e))?;
        if let Some(data) = stdin_data
            && let Some(mut stdin) = child.stdin.take()
        {
            // A broken pipe (child exited early) is reported via the
            // child's exit status below, not as a write failure.
            let _ = stdin.write_all(data.as_bytes()).await;
            let _ = stdin.flush().await;
        }
        match tokio::time::timeout(self.timeout, child.wait_with_output()).await {
            Ok(Ok(output)) => Ok(output),
            Ok(Err(e)) => Err(self.spawn_error(&e)),
            Err(_elapsed) => Err(ProviderError::Timeout {
                timeout: self.timeout,
            }),
        }
    }

    /// Detect version and flag support. A broken binary (non-zero
    /// `--version`) yields `Unavailable` naming the failure; an absent
    /// binary yields `MissingExecutable`.
    pub async fn probe(&self) -> Result<ClaudeProbe, ProviderError> {
        let version_out = self.run_capture(&["--version".to_owned()], None).await?;
        if !version_out.status.success() {
            let status = version_out.status.code().unwrap_or(-1);
            let detail = first_line(&String::from_utf8_lossy(&version_out.stderr))
                .or_else(|| first_line(&String::from_utf8_lossy(&version_out.stdout)));
            let reason = match detail {
                Some(line) => format!("claude --version failed (exit {status}): {line}"),
                None => format!("claude --version failed (exit {status})"),
            };
            return Err(ProviderError::Unavailable { reason });
        }
        let version = first_line(&String::from_utf8_lossy(&version_out.stdout)).unwrap_or_default();
        let help_out = self.run_capture(&["--help".to_owned()], None).await?;
        let help = format!(
            "{}{}",
            String::from_utf8_lossy(&help_out.stdout),
            String::from_utf8_lossy(&help_out.stderr)
        );
        Ok(ClaudeProbe {
            version,
            supports_output_format_json: help.contains("--output-format") && help.contains("json"),
            supports_permission_mode: help.contains("--permission-mode"),
            supports_allowed_tools: help.contains("--allowedTools"),
            supports_model: help.contains("--model"),
        })
    }
}

#[async_trait]
impl ReviewProvider for ClaudeCodeProvider {
    fn id(&self) -> &'static str {
        "claude-code"
    }

    async fn capabilities(&self) -> Result<ProviderCapabilities, ProviderError> {
        let probe = self.probe().await?;
        if !probe.supports_output_format_json {
            return Err(ProviderError::Unavailable {
                reason: "claude --output-format json is unavailable on this build".to_owned(),
            });
        }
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
        let probe = self.probe().await?;
        if !probe.supports_output_format_json {
            return Err(ProviderError::Unavailable {
                reason: "claude --output-format json is unavailable on this build".to_owned(),
            });
        }
        if !probe.supports_permission_mode || !probe.supports_allowed_tools {
            return Err(ProviderError::Unavailable {
                reason: "claude build lacks --permission-mode or --allowedTools; \
                         refusing to run without the read-only allowlist"
                    .to_owned(),
            });
        }
        if !request.model_id.is_empty() && !probe.supports_model {
            return Err(ProviderError::Unavailable {
                reason: format!(
                    "claude --model is not supported by this build; cannot honour model {}",
                    request.model_id
                ),
            });
        }
        let mut args: Vec<String> = [
            "-p",
            "--output-format",
            "json",
            "--permission-mode",
            "dontAsk",
            "--allowedTools",
            ALLOWED_TOOLS,
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        if !request.model_id.is_empty() {
            args.push("--model".to_owned());
            args.push(request.model_id.clone());
        }
        let started = Instant::now();
        let output = self.run_capture(&args, Some(&request.prompt)).await?;
        let status = output.status.code().unwrap_or(-1);
        let stderr = String::from_utf8_lossy(&output.stderr);
        if looks_like_permission_denial(&stderr) {
            return Err(permission_denied());
        }
        if !output.status.success() {
            return Err(ProviderError::NonZeroExit { status });
        }
        parse_payload(&output.stdout, &request, status, started)
    }
}

fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(|line| line.chars().take(200).collect())
}
