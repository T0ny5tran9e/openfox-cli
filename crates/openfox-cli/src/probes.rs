use std::process::Stdio;
use std::time::Duration;

use openfox_agent::{
    ClaudeCodeProvider, LlmConfig, OpenCodeProvider, ProviderError, resolve_api_key_from_env,
};

use crate::config::KnownProvider;

/// Probed presence of one local tool: version string, honest absent,
/// or unavailable with the typed reason (never a fabricated state).
pub(crate) enum Probe {
    Present(String),
    Absent,
    Unavailable(String),
}

impl Probe {
    pub(crate) fn status(&self) -> &'static str {
        match self {
            Self::Present(_) => "present",
            Self::Absent => "absent",
            Self::Unavailable(_) => "unavailable",
        }
    }

    pub(crate) fn detail(&self) -> String {
        match self {
            Self::Present(version) => version.clone(),
            Self::Absent => "absent".to_owned(),
            Self::Unavailable(reason) => format!("unavailable: {reason}"),
        }
    }

    pub(crate) fn from_provider_error(err: &ProviderError) -> Self {
        match err {
            ProviderError::MissingExecutable { .. } => Self::Absent,
            other => Self::Unavailable(other.to_string()),
        }
    }
}

const PROBE_TIMEOUT: Duration = Duration::from_secs(5);

pub(crate) async fn probe_opencode(standalone_opt_in: bool) -> Probe {
    match tokio::time::timeout(PROBE_TIMEOUT, OpenCodeProvider::default().probe()).await {
        Err(_elapsed) => Probe::Unavailable("probe timed out: opencode".to_owned()),
        Ok(Ok(probe)) => {
            let state = |ok: bool| if ok { "supported" } else { "unsupported" };
            let mut detail = format!(
                "{} (--format json: {}; --standalone: {}",
                probe.version,
                state(probe.supports_json_format),
                state(probe.supports_standalone),
            );
            if probe.major_version.is_some_and(|major| major >= 2) {
                detail.push_str("; profile: unclaimed-v2");
            }
            if standalone_opt_in && !probe.supports_standalone {
                detail.push_str(
                    "; warning: opencode_standalone configured but --standalone unsupported",
                );
            }
            detail.push(')');
            Probe::Present(detail)
        }
        Ok(Err(err)) => Probe::from_provider_error(&err),
    }
}

pub(crate) async fn probe_claude() -> Probe {
    match tokio::time::timeout(PROBE_TIMEOUT, ClaudeCodeProvider::default().probe()).await {
        Err(_elapsed) => Probe::Unavailable("probe timed out: claude".to_owned()),
        Ok(Ok(probe)) => Probe::Present(format!(
            "{} (--output-format json: {})",
            probe.version,
            if probe.supports_output_format_json {
                "supported"
            } else {
                "unsupported"
            }
        )),
        Ok(Err(err)) => Probe::from_provider_error(&err),
    }
}

/// `--version` probe for tools without a typed adapter probe (pi,
/// git): spawn failure NotFound = absent; non-zero exit or
/// timeout = unavailable (honest, never guessed).
pub(crate) async fn probe_version_cmd(exe: &str) -> Probe {
    let mut command = tokio::process::Command::new(exe);
    command
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let child = match command.spawn() {
        Ok(child) => child,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Probe::Absent,
        Err(err) => return Probe::Unavailable(format!("cannot spawn {exe}: {err}")),
    };
    match tokio::time::timeout(PROBE_TIMEOUT, child.wait_with_output()).await {
        Err(_elapsed) => Probe::Unavailable(format!("{exe} --version timed out")),
        Ok(Err(err)) => Probe::Unavailable(format!("{exe} --version failed: {err}")),
        Ok(Ok(output)) => {
            if !output.status.success() {
                let code = output.status.code().unwrap_or(-1);
                return Probe::Unavailable(format!("{exe} --version exited {code}"));
            }
            let text = String::from_utf8_lossy(&output.stdout);
            let version = text
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .unwrap_or_default()
                .chars()
                .take(120)
                .collect::<String>();
            if version.is_empty() {
                Probe::Unavailable(format!("{exe} --version produced no output"))
            } else {
                Probe::Present(version)
            }
        }
    }
}

pub(crate) async fn probe_known(kind: KnownProvider) -> Probe {
    match kind {
        KnownProvider::Direct => {
            Probe::Unavailable("direct provider has no local executable to probe".to_owned())
        }
        KnownProvider::OpenCode => probe_opencode(false).await,
        KnownProvider::Pi => probe_version_cmd("pi").await,
        KnownProvider::Claude => probe_claude().await,
    }
}

/// Direct-provider state for list/check: base URL from config (or the
/// documented default) plus API-key-env presence as a boolean only.
/// The key value is never read into output; no network probe runs.
pub(crate) fn direct_detail(config: Option<&LlmConfig>) -> String {
    match config {
        None => "not configured (no provider/model in config)".to_owned(),
        Some(config) => {
            let base = config
                .base_url
                .as_deref()
                .unwrap_or(openfox_agent::DEFAULT_BASE_URL);
            let key_state = match &config.api_key_env {
                None => "no api_key_env configured".to_owned(),
                Some(name) => {
                    if resolve_api_key_from_env(config).is_some() {
                        format!("api key env '{name}' present")
                    } else {
                        format!("api key env '{name}' absent")
                    }
                }
            };
            format!("base_url={base}; {key_state}; no network probe (no credentials used)")
        }
    }
}
