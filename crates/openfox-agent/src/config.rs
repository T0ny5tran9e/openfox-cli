//! LLM configuration resolution (spec §9.4, §15.1; decisions D5/D6).
//!
//! Precedence, per field: explicit flag > environment variable >
//! project `.openfox/config.toml` > user config > built-in safe
//! defaults. The defaults cover only timeout, output cap, and the
//! fallback switch — provider and model have NO default (D5) and a
//! missing one is a [`ConfigError::MissingField`] naming the field.
//!
//! OpenFox reads config files; it never writes them (§15.1). Config
//! stores the environment-variable *name* for the API key
//! (`api_key_env`), never key material (§9.1A, §15.3).

use std::path::{Path, PathBuf};
use std::time::Duration;

use thiserror::Error;

use crate::config_file::{
    FileLlmConfig, load_file, parse_bool, parse_provider_list, parse_u64, parse_usize,
};
use crate::fallback::FallbackPolicy;
use crate::provider::BoundedExecution;
use crate::secret::SecretString;

pub use crate::fallback::resolve_candidates;

/// Environment variable carrying the provider name.
pub const ENV_PROVIDER: &str = "OPENFOX_LLM_PROVIDER";
/// Environment variable carrying the model ID.
pub const ENV_MODEL: &str = "OPENFOX_LLM_MODEL";
/// Environment variable carrying the API base URL.
pub const ENV_BASE_URL: &str = "OPENFOX_LLM_BASE_URL";
/// Environment variable naming the variable that holds the API key.
pub const ENV_API_KEY_ENV: &str = "OPENFOX_LLM_API_KEY_ENV";
/// Environment variable carrying the timeout in seconds.
pub const ENV_TIMEOUT_SECONDS: &str = "OPENFOX_LLM_TIMEOUT_SECONDS";
/// Environment variable carrying the maximum output bytes.
pub const ENV_MAX_OUTPUT_BYTES: &str = "OPENFOX_LLM_MAX_OUTPUT_BYTES";
/// Environment variable enabling fallback (`true`/`false` only).
pub const ENV_FALLBACK_ENABLED: &str = "OPENFOX_LLM_FALLBACK_ENABLED";
/// Environment variable listing fallback providers, comma-separated.
pub const ENV_FALLBACK_PROVIDERS: &str = "OPENFOX_LLM_FALLBACK_PROVIDERS";
/// Environment variable opting the OpenCode adapter into `--standalone` (`true`/`false` only).
pub const ENV_OPENCODE_STANDALONE: &str = "OPENFOX_LLM_OPENCODE_STANDALONE";

/// Safe default timeout, from the spec §9.4 example shape.
pub const DEFAULT_TIMEOUT_SECS: u64 = 600;
/// Safe default output cap, from the spec §9.4 example shape.
pub const DEFAULT_MAX_OUTPUT_BYTES: usize = 2_000_000;

/// Effective, validated LLM configuration after precedence resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LlmConfig {
    pub provider: String,
    pub model: String,
    pub base_url: Option<String>,
    /// Name of the env var holding the API key; never the key itself.
    pub api_key_env: Option<String>,
    pub timeout: Duration,
    pub max_output_bytes: usize,
    /// Tri-state OpenCode `--standalone` opt-in: `None` = unset (legacy
    /// invocation), `Some(true)` = pass `--standalone`, `Some(false)` =
    /// explicitly legacy. Experimental escape hatch for OpenCode v2 CI;
    /// not v2 support.
    pub opencode_standalone: Option<bool>,
    pub fallback: FallbackPolicy,
}

/// Explicit CLI-flag values (highest precedence). `None` means the
/// flag was not supplied and lower sources decide the field.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FlagValues {
    pub provider: Option<String>,
    pub model: Option<String>,
    pub base_url: Option<String>,
    pub api_key_env: Option<String>,
    pub timeout: Option<Duration>,
    pub max_output_bytes: Option<usize>,
    pub opencode_standalone: Option<bool>,
    pub fallback_enabled: Option<bool>,
    pub fallback_providers: Option<Vec<String>>,
}

/// Explicit inputs to [`resolve_config`] so precedence is unit-testable
/// without touching the real environment or fixed paths.
pub struct ResolutionInputs<'a> {
    pub flags: FlagValues,
    /// Environment lookup: variable name -> value, if set.
    pub env: &'a dyn Fn(&str) -> Option<String>,
    /// Project-local `.openfox/config.toml`, if the caller knows it.
    pub project_config_path: Option<&'a Path>,
    /// User-level config path, if the caller knows it.
    pub user_config_path: Option<&'a Path>,
}

/// Configuration errors. Every variant is exit-code-2 class (§14.2:
/// invalid arguments or configuration).
#[derive(Debug, Error)]
pub enum ConfigError {
    /// A required field is absent from the effective configuration.
    /// `field` is the canonical TOML field name (`provider`/`model`).
    #[error("missing required llm configuration field: {field}")]
    MissingField { field: &'static str },
    /// A field's value cannot be parsed or is out of range. The
    /// offending value is deliberately not echoed.
    #[error("invalid value for llm configuration field: {field}")]
    InvalidValue { field: &'static str },
    #[error("failed to parse llm configuration at {path}: {reason}")]
    Parse { path: PathBuf, reason: String },
    #[error("failed to read llm configuration at {path}: {reason}")]
    Read { path: PathBuf, reason: String },
    /// The configured primary provider is not among the available
    /// providers and fallback is disabled (or no fallback is
    /// available): error, never silent substitution (D6).
    #[error("configured primary provider is not available: {provider}")]
    PrimaryUnavailable { provider: String },
}

impl ConfigError {
    /// §14.2 maps every configuration error to exit code 2.
    pub const fn exit_code(&self) -> u8 {
        match self {
            ConfigError::MissingField { .. }
            | ConfigError::InvalidValue { .. }
            | ConfigError::Parse { .. }
            | ConfigError::Read { .. }
            | ConfigError::PrimaryUnavailable { .. } => 2,
        }
    }
}

/// Treat empty/whitespace-only strings as absent.
fn non_empty(value: Option<String>) -> Option<String> {
    value.filter(|value| !value.trim().is_empty())
}

/// Resolve the effective config from explicit inputs (§15.1).
///
/// # Errors
/// [`ConfigError::MissingField`] (provider checked before model) when
/// the effective config lacks a required field, [`ConfigError::InvalidValue`]
/// for unparseable numeric/boolean env values, and
/// [`ConfigError::Read`]/[`ConfigError::Parse`] for file problems.
pub fn resolve_config(inputs: &ResolutionInputs<'_>) -> Result<LlmConfig, ConfigError> {
    let project = load_file(inputs.project_config_path)?;
    let user = load_file(inputs.user_config_path)?;
    resolve_parsed(&inputs.flags, inputs.env, project, user)
}

/// [`resolve_config`] with [`std::env::var`] as the environment source.
pub fn resolve_config_from_env(
    flags: FlagValues,
    project_config_path: Option<&Path>,
    user_config_path: Option<&Path>,
) -> Result<LlmConfig, ConfigError> {
    let env = |name: &str| std::env::var(name).ok();
    resolve_config(&ResolutionInputs {
        flags,
        env: &env,
        project_config_path,
        user_config_path,
    })
}

/// Core per-field precedence merge over already-parsed file configs.
fn resolve_parsed(
    flags: &FlagValues,
    env: &dyn Fn(&str) -> Option<String>,
    project: Option<FileLlmConfig>,
    user: Option<FileLlmConfig>,
) -> Result<LlmConfig, ConfigError> {
    // base_url (ADR-0033): the ONE field whose file order inverts —
    // flag > env > user config > committed project config. Computed
    // (and the committed value validated) before provider resolution
    // so a committed misconfiguration fails closed even when provider
    // or model is absent. Only the committed project value is
    // validated: it is the only one that can arrive via a same-repo
    // PR, so it must be https (http only to loopback, for test
    // servers) — anything else is exit 2 naming `base_url`.
    let flag_base_url = non_empty(flags.base_url.clone());
    let env_base_url = non_empty(env(ENV_BASE_URL));
    let user_base_url = non_empty(user.as_ref().and_then(|f| non_empty(f.base_url.clone())));
    let committed_base_url =
        non_empty(project.as_ref().and_then(|f| non_empty(f.base_url.clone())));
    let committed_wins =
        flag_base_url.is_none() && env_base_url.is_none() && user_base_url.is_none();
    let base_url = flag_base_url
        .or(env_base_url)
        .or(user_base_url)
        .or(committed_base_url);
    if committed_wins && let Some(url) = &base_url {
        committed_base_url_allowed(url)?;
    }

    let provider = non_empty(flags.provider.clone())
        .or_else(|| non_empty(env(ENV_PROVIDER)))
        .or_else(|| project.as_ref().and_then(|f| non_empty(f.provider.clone())))
        .or_else(|| user.as_ref().and_then(|f| non_empty(f.provider.clone())));
    let provider = provider.ok_or(ConfigError::MissingField { field: "provider" })?;

    let model = non_empty(flags.model.clone())
        .or_else(|| non_empty(env(ENV_MODEL)))
        .or_else(|| project.as_ref().and_then(|f| non_empty(f.model.clone())))
        .or_else(|| user.as_ref().and_then(|f| non_empty(f.model.clone())));
    let model = match model {
        Some(model) => model,
        // Subprocess agents (opencode/pi/claude) own model selection;
        // only the direct HTTP provider needs an explicit model.
        None if !matches!(provider.as_str(), "direct" | "openai-compatible") => String::new(),
        None => return Err(ConfigError::MissingField { field: "model" }),
    };

    let api_key_env = non_empty(flags.api_key_env.clone())
        .or_else(|| non_empty(env(ENV_API_KEY_ENV)))
        .or_else(|| {
            project
                .as_ref()
                .and_then(|f| non_empty(f.api_key_env.clone()))
        })
        .or_else(|| user.as_ref().and_then(|f| non_empty(f.api_key_env.clone())));

    let timeout_secs = match flags.timeout {
        Some(timeout) => Some(timeout.as_secs()),
        None => match env(ENV_TIMEOUT_SECONDS) {
            Some(raw) => Some(parse_u64(&raw, "timeout_seconds")?),
            None => project
                .as_ref()
                .and_then(|f| f.timeout_seconds)
                .or_else(|| user.as_ref().and_then(|f| f.timeout_seconds)),
        },
    };
    let timeout_secs = timeout_secs.unwrap_or(DEFAULT_TIMEOUT_SECS);
    if timeout_secs == 0 {
        return Err(ConfigError::InvalidValue {
            field: "timeout_seconds",
        });
    }

    let max_output_bytes = match flags.max_output_bytes {
        Some(value) => Some(value),
        None => match env(ENV_MAX_OUTPUT_BYTES) {
            Some(raw) => Some(parse_usize(&raw, "max_output_bytes")?),
            None => project
                .as_ref()
                .and_then(|f| f.max_output_bytes)
                .or_else(|| user.as_ref().and_then(|f| f.max_output_bytes)),
        },
    };
    let max_output_bytes = max_output_bytes.unwrap_or(DEFAULT_MAX_OUTPUT_BYTES);
    if max_output_bytes == 0 {
        return Err(ConfigError::InvalidValue {
            field: "max_output_bytes",
        });
    }

    let fallback_enabled = match flags.fallback_enabled {
        Some(enabled) => enabled,
        None => match env(ENV_FALLBACK_ENABLED) {
            Some(raw) => parse_bool(&raw, "fallback.enabled")?,
            None => project
                .as_ref()
                .and_then(|f| f.fallback.as_ref())
                .and_then(|f| f.enabled)
                .or_else(|| {
                    user.as_ref()
                        .and_then(|f| f.fallback.as_ref())
                        .and_then(|f| f.enabled)
                })
                .unwrap_or(false),
        },
    };
    let fallback_providers = match &flags.fallback_providers {
        Some(providers) => providers.clone(),
        None => match env(ENV_FALLBACK_PROVIDERS) {
            Some(raw) => parse_provider_list(&raw),
            None => project
                .as_ref()
                .and_then(|f| f.fallback.as_ref())
                .and_then(|f| f.providers.clone())
                .or_else(|| {
                    user.as_ref()
                        .and_then(|f| f.fallback.as_ref())
                        .and_then(|f| f.providers.clone())
                })
                .unwrap_or_default(),
        },
    };

    let opencode_standalone = match flags.opencode_standalone {
        Some(value) => Some(value),
        None => match env(ENV_OPENCODE_STANDALONE) {
            Some(raw) => Some(parse_bool(&raw, "opencode_standalone")?),
            None => project
                .as_ref()
                .and_then(|f| f.opencode_standalone)
                .or_else(|| user.as_ref().and_then(|f| f.opencode_standalone)),
        },
    };

    Ok(LlmConfig {
        provider,
        model,
        base_url,
        api_key_env,
        timeout: Duration::from_secs(timeout_secs),
        max_output_bytes,
        opencode_standalone,
        fallback: FallbackPolicy {
            enabled: fallback_enabled,
            providers: fallback_providers,
        },
    })
}

/// A committed project `base_url` must be https; plain http is
/// accepted only for loopback hosts (`127.0.0.1`, `localhost`) so
/// local test servers keep working. Called only when the committed
/// value actually wins the precedence chain — a value overridden by
/// flag/env/user config is never honored, so never validated.
/// Err is exit-2 class naming `base_url`; the offending URL is not
/// echoed (ADR-0033).
fn committed_base_url_allowed(url: &str) -> Result<(), ConfigError> {
    let invalid = || ConfigError::InvalidValue { field: "base_url" };
    let rest = url
        .strip_prefix("https://")
        .map(|rest| (true, rest))
        .or_else(|| url.strip_prefix("http://").map(|rest| (false, rest)))
        .ok_or_else(invalid)?;
    let (https, rest) = rest;
    // Strip userinfo and port before the path/query/fragment.
    let host = rest
        .split(['/', '?', '#'])
        .next()
        .unwrap_or_default()
        .rsplit('@')
        .next()
        .unwrap_or_default()
        .split(':')
        .next()
        .unwrap_or_default();
    if https || host == "127.0.0.1" || host == "localhost" {
        Ok(())
    } else {
        Err(invalid())
    }
}

/// Read the API key named by `config.api_key_env` from the injected
/// environment at call time. Returns `None` when no env name is
/// configured or the variable is unset/empty. The key value exists
/// only inside the returned [`SecretString`] (§15.3).
pub fn resolve_api_key(
    config: &LlmConfig,
    env: &dyn Fn(&str) -> Option<String>,
) -> Option<SecretString> {
    let name = config.api_key_env.as_deref()?;
    non_empty(env(name)).map(SecretString::new)
}

/// [`resolve_api_key`] with [`std::env::var`] as the source.
pub fn resolve_api_key_from_env(config: &LlmConfig) -> Option<SecretString> {
    resolve_api_key(config, &|name: &str| std::env::var(name).ok())
}

impl BoundedExecution {
    /// Wrapper bounds taken from the effective config, plus the
    /// caller's known secrets for sanitization.
    pub fn from_config(config: &LlmConfig, secrets: Vec<SecretString>) -> Self {
        Self {
            timeout: config.timeout,
            max_output_bytes: config.max_output_bytes,
            secrets,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config_file::parse_file_str;

    #[test]
    fn file_str_unknown_llm_key_is_parse_error() {
        let err = parse_file_str(
            Path::new("config.toml"),
            "[llm]\nprovider = \"p\"\nmodel = \"m\"\nbogus = 1\n",
        );
        assert!(matches!(err, Err(ConfigError::Parse { .. })));
    }

    #[test]
    fn resolved_parsed_uses_safe_defaults_without_provider_or_model_defaults() {
        let env = |_name: &str| None;
        let flags = FlagValues {
            provider: Some("p".to_owned()),
            model: Some("m".to_owned()),
            ..FlagValues::default()
        };
        let config = resolve_parsed(&flags, &env, None, None).expect("valid flags");
        assert_eq!(config.timeout, Duration::from_secs(DEFAULT_TIMEOUT_SECS));
        assert_eq!(config.max_output_bytes, DEFAULT_MAX_OUTPUT_BYTES);
        assert!(!config.fallback.enabled);
        assert!(config.fallback.providers.is_empty());
    }
}
