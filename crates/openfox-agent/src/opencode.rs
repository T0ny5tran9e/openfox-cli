//! OpenCode headless adapter (spec §9.3, Todo 11).
//!
//! Probed against the installed binary (`opencode --version` = 1.19.6):
//! `opencode run --help` offers `--format json` ("raw JSON events") and
//! `-m, --model provider/model`. The prompt is delivered on stdin (no
//! positional message): a real run with the prompt piped and no
//! positional argument returned the expected text event. Invocation:
//!
//! ```text
//! opencode run --format json --model <provider/model>   (prompt on stdin)
//! ```
//!
//! Extraction (exactly one mode): parse stdout as JSON-event lines,
//! skipping non-JSON noise lines, and take the final text from the last
//! event with top-level `"type":"text"` and `part.text` (the probed
//! event shape). Token usage, when present, comes from the last
//! `"step_finish"` event's `part.tokens`.
//!
//! Timeout layers: this raw adapter applies its own
//! [`std::time::Duration`] (constructor-configured, default
//! [`DEFAULT_TIMEOUT_SECS`](crate::DEFAULT_TIMEOUT_SECS)) wrapping
//! the whole interaction from immediately after spawn — stdin
//! writing, stdout/stderr draining, and the exit wait all run inside
//! it — and kills the child on expiry, so direct callers cannot hang
//! forever. Output collection is bounded while reading: stdout
//! beyond [`MAX_STDOUT_BYTES`] fails with
//! [`ProviderError::OutputTooLarge`] (the first error from any
//! direction cancels the siblings via `try_join!` and drops the
//! child) instead of accumulating in memory, and stderr is retained
//! only up to
//! `MAX_STDERR_RETAINED_BYTES` (excess is drained and discarded, so a
//! chatty child still cannot block on a full pipe). Production
//! callers additionally go through
//! [`ReviewProvider::generate_review_bounded`](crate::ReviewProvider::generate_review_bounded),
//! which enforces the config timeout, output cap, and secret
//! sanitization centrally (Todo 9); the adapter itself never reads or
//! prints environment variables, and stderr diagnostics are truncated
//! to the first [`MAX_DIAGNOSTIC_LINES`] lines of at most
//! [`MAX_DIAGNOSTIC_LINE_CHARS`] chars each before the wrapper
//! sanitizes them.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;

use crate::config::DEFAULT_TIMEOUT_SECS;
use crate::provider::{
    ProviderCapabilities, ProviderError, ProviderResponse, ReviewProvider, ReviewRequest,
    TokenUsage,
};

/// Maximum stderr diagnostic lines retained by this adapter.
pub const MAX_DIAGNOSTIC_LINES: usize = 20;
/// Maximum chars per retained diagnostic line.
pub const MAX_DIAGNOSTIC_LINE_CHARS: usize = 500;
/// Hard cap on collected stdout bytes. The NDJSON stream carries the
/// final text plus event overhead, so this sits well above the
/// default accepted-response cap (2 MB, enforced by the bounded
/// wrapper) while still bounding memory for a misbehaving child.
pub const MAX_STDOUT_BYTES: usize = 16 * 1024 * 1024;
/// Retained stderr cap; bytes beyond it are drained and discarded.
const MAX_STDERR_RETAINED_BYTES: usize = 1024 * 1024;

/// Result of [`OpenCodeProvider::probe`]: executable identity, the
/// version string reported by `--version`, whether `run --help`
/// advertises the `--format json` mode this adapter relies on, the
/// parsed version major, and whether help advertises `--standalone`
/// (the documented OpenCode v2 CI private-server mode).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenCodeProbe {
    pub executable: String,
    pub version: String,
    pub supports_json_format: bool,
    pub supports_standalone: bool,
    pub major_version: Option<u64>,
}

/// Parse the leading major version from a `--version` first line
/// (`"1.19.6"`, `"opencode v2.6.7"`, `"1.99.0-fake"` -> `Some(1)` /
/// `Some(2)`; no recognisable version token -> `None`).
fn parse_major_version(version_line: &str) -> Option<u64> {
    version_line.split_whitespace().find_map(|token| {
        token
            .trim_start_matches('v')
            .split('.')
            .next()?
            .parse::<u64>()
            .ok()
    })
}

/// `ReviewProvider` backed by the `opencode` CLI subprocess.
///
/// An explicit model is passed as one `--model <value>` argv pair;
/// an empty model omits the flag so OpenCode uses its configured
/// model. `dir`, when set, is the child working directory. When the
/// standalone opt-in is set, `--standalone` follows `run` (private
/// server; the documented OpenCode v2 CI mode so run-scoped env
/// secrets reach the server). Default off: v1.19.6 has no such flag,
/// and auto-detection is deferred pending the spike reliability
/// gate. `--auto` is never passed.
#[derive(Debug, Clone)]
pub struct OpenCodeProvider {
    executable: PathBuf,
    timeout: Duration,
    dir: Option<PathBuf>,
    standalone: bool,
}

impl Default for OpenCodeProvider {
    fn default() -> Self {
        Self {
            executable: PathBuf::from("opencode"),
            timeout: Duration::from_secs(DEFAULT_TIMEOUT_SECS),
            dir: None,
            standalone: false,
        }
    }
}

impl OpenCodeProvider {
    /// Provider using `executable` (tests inject fake scripts) with a
    /// raw-adapter timeout of `timeout`.
    pub fn new(executable: impl Into<PathBuf>, timeout: Duration) -> Self {
        Self {
            executable: executable.into(),
            timeout,
            dir: None,
            standalone: false,
        }
    }

    /// Opt in (or out) of `--standalone` (see struct docs).
    #[must_use]
    pub fn with_standalone(mut self, enabled: bool) -> Self {
        self.standalone = enabled;
        self
    }

    #[must_use]
    pub fn with_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.dir = Some(dir.into());
        self
    }

    /// Detect the executable: run `--version` for the version string
    /// and `run --help` to check for `--format json` support.
    ///
    /// # Errors
    /// [`ProviderError::MissingExecutable`] when the binary cannot be
    /// spawned, [`ProviderError::Timeout`] when either probe command
    /// exceeds the adapter timeout, and
    /// [`ProviderError::Unavailable`] otherwise.
    pub async fn probe(&self) -> Result<OpenCodeProbe, ProviderError> {
        let version_out = self.run_capture(&["--version"], None).await?;
        if !version_out.status.success() {
            return Err(ProviderError::Unavailable {
                reason: format!(
                    "opencode --version exited with status {}",
                    version_out.status.code().unwrap_or(-1)
                ),
            });
        }
        let version_text = String::from_utf8_lossy(&version_out.stdout);
        let version = version_text
            .trim()
            .lines()
            .next()
            .unwrap_or_default()
            .to_owned();
        if version.is_empty() {
            return Err(ProviderError::Unavailable {
                reason: "opencode --version produced no version output".to_owned(),
            });
        }
        let help_out = self.run_capture(&["run", "--help"], None).await?;
        // opencode writes --help to stderr when stdout is piped
        // (probed Todo 14 via doctor: 0 bytes stdout, full help on
        // stderr), so scan both streams like the claude probe does.
        let help_text = format!(
            "{}{}",
            String::from_utf8_lossy(&help_out.stdout),
            String::from_utf8_lossy(&help_out.stderr)
        );
        // Same-line check: the option and its `json` choice must be
        // advertised together (the probed v1.19.6 help puts both on
        // the `--format` line). A whole-text substring match would
        // false-positive when the two tokens appear anywhere.
        let supports_json_format = help_out.status.success()
            && help_text
                .lines()
                .any(|line| line.contains("--format") && line.contains("json"));
        let supports_standalone = help_out.status.success()
            && help_text.lines().any(|line| line.contains("--standalone"));
        let major_version = parse_major_version(&version);
        Ok(OpenCodeProbe {
            executable: self.executable.display().to_string(),
            version,
            supports_json_format,
            supports_standalone,
            major_version,
        })
    }

    /// Spawn the executable with `args` (argv array, no shell),
    /// optionally feed `stdin_data` then close stdin, and collect
    /// stdout/stderr separately. The timeout wraps the whole
    /// interaction (stdin write, both pipe drains, exit wait);
    /// drains run concurrently via `try_join!`, so a child filling
    /// one pipe while ignoring stdin cannot deadlock us, and the
    /// first error cancels the siblings and drops the child. On
    /// expiry the future is dropped and `kill_on_drop` ends it.
    async fn run_capture(
        &self,
        args: &[&str],
        stdin_data: Option<&[u8]>,
    ) -> Result<std::process::Output, ProviderError> {
        let mut command = Command::new(&self.executable);
        if let Some(dir) = &self.dir {
            command.current_dir(dir);
        }
        command.args(args).stdin(Stdio::piped());
        command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let mut child = command
            .spawn()
            .map_err(|error| spawn_error(&self.executable, &error))?;
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| ProviderError::Unavailable {
                reason: "provider stdin unavailable".to_owned(),
            })?;
        let mut stdout = child
            .stdout
            .take()
            .ok_or_else(|| ProviderError::Unavailable {
                reason: "provider stdout unavailable".to_owned(),
            })?;
        let mut stderr = child
            .stderr
            .take()
            .ok_or_else(|| ProviderError::Unavailable {
                reason: "provider stderr unavailable".to_owned(),
            })?;
        let data = stdin_data.map(<[u8]>::to_vec);
        let interact = async move {
            let writer = async move {
                if let Some(data) = &data {
                    stdin
                        .write_all(data)
                        .await
                        .map_err(|error| ProviderError::Unavailable {
                            reason: format!("failed to write prompt to provider stdin: {error}"),
                        })?;
                    stdin
                        .shutdown()
                        .await
                        .map_err(|error| ProviderError::Unavailable {
                            reason: format!("failed to close provider stdin: {error}"),
                        })?;
                }
                Ok::<(), ProviderError>(())
            };
            let read_stdout = async move { read_capped(&mut stdout, MAX_STDOUT_BYTES, true).await };
            let read_stderr =
                async move { read_capped(&mut stderr, MAX_STDERR_RETAINED_BYTES, false).await };
            let ((), stdout_bytes, stderr_bytes) =
                tokio::try_join!(writer, read_stdout, read_stderr)?;
            let status = child
                .wait()
                .await
                .map_err(|error| ProviderError::Unavailable {
                    reason: format!("failed to collect provider output: {error}"),
                })?;
            Ok::<std::process::Output, ProviderError>(std::process::Output {
                status,
                stdout: stdout_bytes,
                stderr: stderr_bytes,
            })
        };
        match tokio::time::timeout(self.timeout, interact).await {
            Ok(result) => result,
            Err(_elapsed) => Err(ProviderError::Timeout {
                timeout: self.timeout,
            }),
        }
    }
}

/// Drain `reader` to EOF, retaining at most `cap` bytes. With
/// `hard` set, exceeding the cap is [`ProviderError::OutputTooLarge`];
/// otherwise excess bytes are discarded (the pipe keeps draining so
/// the child never blocks) and the retained prefix is returned.
async fn read_capped<R: AsyncRead + Unpin>(
    reader: &mut R,
    cap: usize,
    hard: bool,
) -> Result<Vec<u8>, ProviderError> {
    let mut retained: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let n = reader
            .read(&mut chunk)
            .await
            .map_err(|error| ProviderError::Unavailable {
                reason: format!("failed to read provider output: {error}"),
            })?;
        if n == 0 {
            return Ok(retained);
        }
        if retained.len() + n > cap {
            if hard {
                return Err(ProviderError::OutputTooLarge {
                    limit_bytes: cap,
                    observed_bytes: retained.len() + n,
                });
            }
            continue;
        }
        retained.extend_from_slice(&chunk[..n]);
    }
}

fn spawn_error(executable: &Path, error: &std::io::Error) -> ProviderError {
    if error.kind() == std::io::ErrorKind::NotFound {
        ProviderError::MissingExecutable {
            executable: executable.display().to_string(),
        }
    } else {
        ProviderError::Unavailable {
            reason: format!("failed to start provider executable: {error}"),
        }
    }
}

/// Truncate stderr to the first [`MAX_DIAGNOSTIC_LINES`] lines, each
/// capped at [`MAX_DIAGNOSTIC_LINE_CHARS`] chars.
fn diagnostics_from(stderr: &str) -> Vec<String> {
    stderr
        .lines()
        .take(MAX_DIAGNOSTIC_LINES)
        .map(|line| line.chars().take(MAX_DIAGNOSTIC_LINE_CHARS).collect())
        .collect()
}

/// Extract (final text, token usage) from OpenCode JSON-event stdout:
/// the `part.text` of the last `"text"` event and the tokens of the
/// last `"step_finish"` event. Non-JSON lines are skipped.
fn extract_json_events(stdout: &str) -> (Option<String>, Option<TokenUsage>) {
    let mut last_text: Option<String> = None;
    let mut usage: Option<TokenUsage> = None;
    for line in stdout.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let Ok(value) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let Some(part) = value.get("part") else {
            continue;
        };
        match value.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(text) = part.get("text").and_then(Value::as_str) {
                    last_text = Some(text.to_owned());
                }
            }
            Some("step_finish") => {
                // Usage is reported only when the stream reports
                // `total` itself. Providers disagree on whether
                // `output` includes reasoning and whether `input`
                // includes cache tokens, so deriving a total by
                // summing fields would fabricate a number; absent
                // `total` (OpenCode v2) honestly yields no usage.
                if let Some(tokens) = part.get("tokens") {
                    let field = |name: &str| tokens.get(name).and_then(Value::as_u64);
                    if let (Some(input), Some(output), Some(total)) =
                        (field("input"), field("output"), field("total"))
                    {
                        usage = Some(TokenUsage {
                            prompt_tokens: input,
                            completion_tokens: output,
                            total_tokens: total,
                        });
                    }
                }
            }
            _ => {}
        }
    }
    (last_text, usage)
}

#[async_trait::async_trait]
impl ReviewProvider for OpenCodeProvider {
    fn id(&self) -> &'static str {
        "opencode"
    }

    async fn capabilities(&self) -> Result<ProviderCapabilities, ProviderError> {
        // JSON events are a machine-readable transport, but the final
        // content is model text in the requested IR shape, not output
        // schema-enforced by the provider: report honestly as false.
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
        let started = Instant::now();
        let mut argv: Vec<&str> = vec!["run"];
        if self.standalone {
            argv.push("--standalone");
        }
        argv.push("--format");
        argv.push("json");
        if !request.model_id.trim().is_empty() {
            argv.push("--model");
            argv.push(request.model_id.as_str());
        }
        let output = self
            .run_capture(&argv, Some(request.prompt.as_bytes()))
            .await?;
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        let diagnostics = diagnostics_from(&stderr);
        if !output.status.success() {
            let status = output.status.code().unwrap_or(-1);
            if stdout.contains("Model unavailable") || stderr.contains("Model unavailable") {
                return Err(ProviderError::UnsupportedModel {
                    model: request.model_id.clone(),
                });
            }
            return Err(ProviderError::NonZeroExit { status });
        }
        if stdout.trim().is_empty() {
            return Err(ProviderError::EmptyResponse);
        }
        let (text, token_usage) = extract_json_events(&stdout);
        let text = match text {
            Some(text) if !text.trim().is_empty() => text,
            Some(_) => return Err(ProviderError::EmptyResponse),
            None => {
                return Err(ProviderError::InvalidResponse {
                    reason: "no text event in opencode JSON output".to_owned(),
                });
            }
        };
        Ok(ProviderResponse {
            text,
            provider_id: self.id().to_owned(),
            // An empty requested model means OpenCode picked its own
            // configured default; report None rather than Some("") so
            // downstream never mistakes it for known metadata.
            model_id: (!request.model_id.trim().is_empty()).then(|| request.model_id.clone()),
            duration: started.elapsed(),
            token_usage,
            subprocess_exit: output.status.code(),
            diagnostics,
        })
    }
}
