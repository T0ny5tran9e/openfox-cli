//! TOML file loading for LLM config (spec §9.4, §15.1).
//!
//! Reads `.openfox/config.toml` / user config; never writes them.
//! Unknown keys inside `[llm]`/`[llm.fallback]` are denied (a typo
//! must fail closed); unrelated top-level tables are ignored so this
//! crate stays decoupled from other OpenFox config sections.

use std::fs;
use std::path::Path;

use serde::Deserialize;

use crate::config::ConfigError;

/// TOML file shape.
#[derive(Debug, Deserialize, Default)]
pub(crate) struct FileConfig {
    pub(crate) llm: Option<FileLlmConfig>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileLlmConfig {
    pub(crate) provider: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) base_url: Option<String>,
    pub(crate) api_key_env: Option<String>,
    /// Spec §9.4 spells this `timeout_seconds`; `timeout_secs` is
    /// accepted as an alias for convenience.
    #[serde(alias = "timeout_secs")]
    pub(crate) timeout_seconds: Option<u64>,
    pub(crate) max_output_bytes: Option<usize>,
    pub(crate) opencode_standalone: Option<bool>,
    pub(crate) fallback: Option<FileFallbackConfig>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileFallbackConfig {
    pub(crate) enabled: Option<bool>,
    pub(crate) providers: Option<Vec<String>>,
}

/// Read and parse one config file. A missing file is not an error
/// (that source simply contributes nothing); an unreadable or
/// malformed file is. This never writes to the file.
pub(crate) fn load_file(path: Option<&Path>) -> Result<Option<FileLlmConfig>, ConfigError> {
    let Some(path) = path else {
        return Ok(None);
    };
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(ConfigError::Read {
                path: path.to_path_buf(),
                reason: error.to_string(),
            });
        }
    };
    parse_str(path, &text)
}

/// Parse TOML text into the `[llm]` section, if present.
fn parse_str(path: &Path, text: &str) -> Result<Option<FileLlmConfig>, ConfigError> {
    let parsed: FileConfig = toml::from_str(text).map_err(|error| ConfigError::Parse {
        path: path.to_path_buf(),
        reason: error.to_string(),
    })?;
    Ok(parsed.llm)
}

/// Parse a TOML-string config for tests.
#[cfg(test)]
pub(crate) fn parse_file_str(
    path: &Path,
    text: &str,
) -> Result<Option<FileLlmConfig>, ConfigError> {
    parse_str(path, text)
}

/// Parse an env-sourced `u64`. The offending value is never echoed.
pub(crate) fn parse_u64(raw: &str, field: &'static str) -> Result<u64, ConfigError> {
    raw.trim()
        .parse::<u64>()
        .map_err(|_| ConfigError::InvalidValue { field })
}

/// Parse an env-sourced `usize`. The offending value is never echoed.
pub(crate) fn parse_usize(raw: &str, field: &'static str) -> Result<usize, ConfigError> {
    raw.trim()
        .parse::<usize>()
        .map_err(|_| ConfigError::InvalidValue { field })
}

/// Parse an env-sourced boolean; only `true`/`false` are accepted.
pub(crate) fn parse_bool(raw: &str, field: &'static str) -> Result<bool, ConfigError> {
    match raw.trim() {
        "true" => Ok(true),
        "false" => Ok(false),
        _ => Err(ConfigError::InvalidValue { field }),
    }
}

/// Parse a comma-separated env provider list.
pub(crate) fn parse_provider_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_provider_list_trims_and_skips_empty() {
        assert_eq!(
            parse_provider_list(" a, b ,,c "),
            vec!["a".to_owned(), "b".to_owned(), "c".to_owned()]
        );
    }
}
