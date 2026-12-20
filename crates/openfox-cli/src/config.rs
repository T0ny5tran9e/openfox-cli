use std::path::{Path, PathBuf};

use openfox_agent::{
    ClaudeCodeProvider, ConfigError, FlagValues, LlmConfig, OpenAiCompatibleConfig,
    OpenAiCompatibleProvider, OpenCodeProvider, PiProvider, ReviewProvider,
    resolve_api_key_from_env, resolve_config_from_env,
};

use crate::error::CliError;

/// User config path: `$OPENFOX_USER_CONFIG`, else
/// `$XDG_CONFIG_HOME/openfox/config.toml`, else
/// `$HOME/.config/openfox/config.toml`. Tests point HOME (and the
/// override) at temp dirs; real `~/.config` is never touched by tests.
pub(crate) fn user_config_path() -> Option<PathBuf> {
    let non_empty = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
    if let Some(path) = non_empty("OPENFOX_USER_CONFIG") {
        return Some(PathBuf::from(path));
    }
    if let Some(xdg) = non_empty("XDG_CONFIG_HOME") {
        return Some(PathBuf::from(xdg).join("openfox").join("config.toml"));
    }
    non_empty("HOME").map(|home| {
        PathBuf::from(home)
            .join(".config")
            .join("openfox")
            .join("config.toml")
    })
}

pub(crate) fn project_config_path(repo: &Path) -> PathBuf {
    repo.join(".openfox").join("config.toml")
}

/// Config resolution for commands that require a valid config
/// (`review`): any error is exit 2 naming its field (§14.2).
pub(crate) fn resolve_required_config(
    flags: FlagValues,
    repo: &Path,
) -> Result<LlmConfig, CliError> {
    let project = project_config_path(repo);
    let user = user_config_path();
    resolve_config_from_env(flags, Some(&project), user.as_deref())
        .map_err(|err| CliError::InvalidArgs(err.to_string()))
}

/// Soft resolution for reporting commands (`provider list`, `doctor`,
/// `provider check`): a missing required field is reported state,
/// not a failure — doctor exists to diagnose exactly that. Parse /
/// read / invalid-value errors stay exit 2.
pub(crate) enum SoftResolve {
    Ready(LlmConfig),
    MissingField(&'static str),
    Fatal(CliError),
}

pub(crate) fn resolve_soft_config(flags: FlagValues, repo: &Path) -> SoftResolve {
    let project = project_config_path(repo);
    let user = user_config_path();
    match resolve_config_from_env(flags, Some(&project), user.as_deref()) {
        Ok(config) => SoftResolve::Ready(config),
        Err(ConfigError::MissingField { field }) => SoftResolve::MissingField(field),
        Err(err) => SoftResolve::Fatal(CliError::InvalidArgs(err.to_string())),
    }
}

/// Provider names accepted by `provider check` and config (spec
/// §9.1: the direct OpenAI-compatible provider plus the three
/// headless CLI adapters). Aliases mirror each adapter's `id()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KnownProvider {
    Direct,
    OpenCode,
    Pi,
    Claude,
}

impl KnownProvider {
    pub(crate) const ALL: [Self; 4] = [Self::Direct, Self::OpenCode, Self::Pi, Self::Claude];

    pub(crate) fn parse(name: &str) -> Option<Self> {
        match name {
            "direct" | "openai-compatible" => Some(Self::Direct),
            "opencode" => Some(Self::OpenCode),
            "pi" => Some(Self::Pi),
            "claude" | "claude-code" => Some(Self::Claude),
            _ => None,
        }
    }

    /// Canonical config-facing name (adapter `id()` strings).
    pub(crate) fn canonical(self) -> &'static str {
        match self {
            Self::Direct => "openai-compatible",
            Self::OpenCode => "opencode",
            Self::Pi => "pi",
            Self::Claude => "claude-code",
        }
    }

    /// Display name used in CLI output.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::OpenCode => "opencode",
            Self::Pi => "pi",
            Self::Claude => "claude",
        }
    }

    /// Executable probed on PATH for subprocess providers.
    pub(crate) fn executable(self) -> Option<&'static str> {
        match self {
            Self::Direct => None,
            Self::OpenCode => Some("opencode"),
            Self::Pi => Some("pi"),
            Self::Claude => Some("claude"),
        }
    }
}

pub(crate) fn unknown_provider_error(name: &str) -> CliError {
    CliError::InvalidArgs(format!(
        "unknown provider '{name}': expected direct, opencode, pi, or claude"
    ))
}

/// Build the concrete adapter for a candidate name. Subprocess
/// executables resolve through PATH (tests prepend fake binaries);
/// the direct provider reads its key from the config-named env var
/// at build time into a redacted `SecretString` (never printed).
pub(crate) fn build_provider(
    name: &str,
    config: &LlmConfig,
    repo: &Path,
) -> Result<Box<dyn ReviewProvider>, CliError> {
    let known = KnownProvider::parse(name).ok_or_else(|| unknown_provider_error(name))?;
    let provider: Box<dyn ReviewProvider> = match known {
        KnownProvider::Direct => {
            let key = resolve_api_key_from_env(config).ok_or_else(|| {
                CliError::Provider(
                    "direct provider: no API key available (set the env var named by \
                     OPENFOX_LLM_API_KEY_ENV / api_key_env in config)"
                        .to_owned(),
                )
            })?;
            let direct_config = OpenAiCompatibleConfig::new(key, config.model.clone())
                .with_base_url(
                    config
                        .base_url
                        .clone()
                        .unwrap_or_else(|| openfox_agent::DEFAULT_BASE_URL.to_owned()),
                )
                .with_timeout(config.timeout);
            Box::new(
                OpenAiCompatibleProvider::new(direct_config)
                    .map_err(|err| CliError::Provider(err.to_string()))?,
            )
        }
        KnownProvider::OpenCode => {
            Box::new(OpenCodeProvider::new("opencode", config.timeout).with_dir(repo.to_path_buf()))
        }
        KnownProvider::Pi => {
            if config.model.trim().is_empty() {
                return Err(CliError::InvalidArgs(
                    "pi provider requires a model (--model or OPENFOX_LLM_MODEL)".to_owned(),
                ));
            }
            Box::new(PiProvider::new("pi", config.timeout))
        }
        KnownProvider::Claude => {
            Box::new(ClaudeCodeProvider::new("claude").with_timeout(config.timeout))
        }
    };
    Ok(provider)
}
