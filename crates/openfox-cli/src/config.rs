use std::path::{Path, PathBuf};

use openfox_agent::{
    ClaudeCodeProvider, ConfigError, CostCap, FlagValues, LlmConfig, OpenAiCompatibleConfig,
    OpenAiCompatibleProvider, OpenCodeProvider, PiProvider, ReviewProvider, load_project_config,
    resolve_api_key_from_env, resolve_config_from_env, resolve_max_cost_usd,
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

/// [`project_config_path`] with an injected env lookup so the
/// `OPENFOX_CONFIG` override is unit-testable (edition 2024: no
/// `env::set_var` in tests).
pub(crate) fn project_config_path_with(
    repo: &Path,
    env: &dyn Fn(&str) -> Option<String>,
) -> PathBuf {
    if let Some(path) = env("OPENFOX_CONFIG").filter(|value| !value.trim().is_empty()) {
        return PathBuf::from(path);
    }
    project_config_path(repo)
}

/// [`project_config_path_with`] over the real environment: a non-empty
/// `OPENFOX_CONFIG` selects the project config file, else
/// `<repo>/.openfox/config.toml`.
pub(crate) fn effective_project_config_path(repo: &Path) -> PathBuf {
    project_config_path_with(repo, &|name: &str| std::env::var(name).ok())
}

/// Whether the project config file is git-tracked in `repo` (ADR-0033:
/// only a tracked file can arrive via a same-repo PR, so only a
/// tracked file earns the committed-config warnings). Not a repo,
/// untracked, unreadable, or a path outside `repo` -> false.
pub(crate) fn config_tracked(repo: &Path, config: &Path) -> bool {
    let rel = config.strip_prefix(repo).unwrap_or(config);
    let Some(rel) = rel.to_str() else {
        return false;
    };
    if rel.is_empty() {
        return false;
    }
    std::process::Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["ls-files", "--", rel])
        .output()
        .is_ok_and(|out| out.status.success() && !out.stdout.is_empty())
}

/// Local probe: does the project config set a non-empty `[llm]
/// base_url`? Feeds doctor's `config_warnings` hint only — a read or
/// parse problem yields `false` (config resolution already reported
/// any real error before this runs).
pub(crate) fn project_sets_base_url(config: &Path) -> bool {
    #[derive(serde::Deserialize)]
    struct Probe {
        llm: Option<LlmSection>,
    }
    #[derive(serde::Deserialize)]
    struct LlmSection {
        base_url: Option<String>,
    }
    std::fs::read_to_string(config)
        .ok()
        .and_then(|text| toml::from_str::<Probe>(&text).ok())
        .and_then(|probe| probe.llm)
        .and_then(|llm| llm.base_url)
        .is_some_and(|url| !url.trim().is_empty())
}

/// HTML theme version from `<repo>/.openfox/config.toml` `[theme]`
/// `version`. A missing file, section, or key defaults to v3;
/// malformed TOML or an unknown version is an exit-2 error.
pub(crate) fn theme_version(repo: &Path) -> Result<openfox_render::ThemeVersion, CliError> {
    let path = effective_project_config_path(repo);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(openfox_render::ThemeVersion::default());
        }
        Err(err) => {
            return Err(CliError::InvalidArgs(format!(
                "theme config: cannot read {}: {err}",
                path.display()
            )));
        }
    };
    theme_version_from_toml(&text)
}

fn theme_version_from_toml(text: &str) -> Result<openfox_render::ThemeVersion, CliError> {
    #[derive(serde::Deserialize, Default)]
    struct ThemeFile {
        theme: Option<ThemeSection>,
    }
    #[derive(serde::Deserialize)]
    struct ThemeSection {
        version: Option<String>,
    }
    let parsed: ThemeFile = toml::from_str(text)
        .map_err(|err| CliError::InvalidArgs(format!("theme config: {err}")))?;
    match parsed.theme.and_then(|section| section.version) {
        None => Ok(openfox_render::ThemeVersion::default()),
        Some(version) => openfox_render::ThemeVersion::parse(&version).ok_or_else(|| {
            CliError::InvalidArgs(format!(
                "theme config: unknown theme version '{version}': expected v1, v2, or v3"
            ))
        }),
    }
}

/// Config resolution for commands that require a valid config
/// (`review`): any error is exit 2 naming its field (§14.2).
pub(crate) fn resolve_required_config(
    flags: FlagValues,
    repo: &Path,
) -> Result<LlmConfig, CliError> {
    let project = effective_project_config_path(repo);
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
    let project = effective_project_config_path(repo);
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
            let project = effective_project_config_path(repo);
            let project_cfg = load_project_config(Some(&project), user_config_path().as_deref())
                .unwrap_or_default();
            let max_cost_usd = resolve_max_cost_usd(
                &|name: &str| std::env::var(name).ok(),
                project_cfg.ci.max_cost_usd,
            );
            let direct_config = OpenAiCompatibleConfig::new(key, config.model.clone())
                .with_base_url(
                    config
                        .base_url
                        .clone()
                        .unwrap_or_else(|| openfox_agent::DEFAULT_BASE_URL.to_owned()),
                )
                .with_timeout(config.timeout)
                .with_cost_cap(CostCap {
                    max_cost_usd,
                    max_calls: 32,
                    max_total_tokens: None,
                    max_output_bytes: config.max_output_bytes,
                });
            Box::new(
                OpenAiCompatibleProvider::new(direct_config)
                    .map_err(|err| CliError::Provider(err.to_string()))?,
            )
        }
        KnownProvider::OpenCode => Box::new(
            OpenCodeProvider::new("opencode", config.timeout)
                .with_dir(repo.to_path_buf())
                .with_standalone(config.opencode_standalone.unwrap_or(false)),
        ),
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

#[cfg(test)]
mod tests {
    use super::theme_version_from_toml;
    use openfox_render::ThemeVersion as TV;
    use std::path::{Path, PathBuf};

    /// `OPENFOX_CONFIG` (non-empty) selects the project config file;
    /// blank or absent falls back to `<repo>/.openfox/config.toml`.
    #[test]
    fn project_config_path_env_override() {
        let repo = Path::new("/repo");

        let with_override =
            |name: &str| (name == "OPENFOX_CONFIG").then(|| "/elsewhere/config.toml".to_owned());
        assert_eq!(
            super::project_config_path_with(repo, &with_override),
            PathBuf::from("/elsewhere/config.toml"),
            "OPENFOX_CONFIG overrides the project config path"
        );

        let blank = |name: &str| (name == "OPENFOX_CONFIG").then(|| "  ".to_owned());
        assert_eq!(
            super::project_config_path_with(repo, &blank),
            super::project_config_path(repo),
            "blank override is ignored"
        );

        let none = |_name: &str| None::<String>;
        assert_eq!(
            super::project_config_path_with(repo, &none),
            super::project_config_path(repo),
            "no override -> <repo>/.openfox/config.toml"
        );
    }

    #[test]
    fn theme_version_from_toml_defaults_and_parses() {
        assert_eq!(theme_version_from_toml("").unwrap(), TV::V2);
        assert_eq!(
            theme_version_from_toml("[llm]\nprovider = \"opencode\"\n").unwrap(),
            TV::V2
        );
        assert_eq!(
            theme_version_from_toml("[theme]\nversion = \"v1\"\n").unwrap(),
            TV::V1
        );
        assert_eq!(
            theme_version_from_toml("[theme]\nversion = \"themev2\"\n").unwrap(),
            TV::V2
        );
        assert!(theme_version_from_toml("[theme]\nversion = \"v9\"\n").is_err());
        assert!(theme_version_from_toml("[theme\n").is_err());
        assert_eq!(theme_version_from_toml("[theme]\n").unwrap(), TV::V2);
        assert!(theme_version_from_toml("[theme]\nversion = \"\"\n").is_err());
        assert!(theme_version_from_toml("[theme]\nversion = 2\n").is_err());
    }

    #[test]
    fn theme_version_file_wrapper_defaults_and_errors() {
        let missing = Path::new("/definitely/not/a/real/repo-openfox-theme-test");
        assert_eq!(super::theme_version(missing).unwrap(), TV::V2);

        let base = std::env::temp_dir().join(format!("openfox-theme-cfg-{}", std::process::id()));
        let cfg = base.join(".openfox").join("config.toml");
        std::fs::create_dir_all(&cfg).expect("config path as directory");
        let err = super::theme_version(&base).expect_err("directory config must fail");
        assert!(
            matches!(err, crate::error::CliError::InvalidArgs(_)),
            "{err:?}"
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
