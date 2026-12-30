//! TOML file loading for committed/user config (spec §9.4, §15.1;
//! ADR-0033).
//!
//! Reads `.openfox/config.toml` / user config; never writes them.
//! This module is the SINGLE OWNER of the complete committed-config
//! key set and its defaults: `[llm]`/`[llm.fallback]` (byte-compatible
//! with the pre-ADR-0033 shape) plus the committed sections
//! `[review]`, `[ci]`, `[forge]`, `[graph]`, `[related]`, `[ignore]`.
//! The root table denies unknown keys and sections — an unknown key
//! anywhere fails closed (exit 2 naming it, ADR-0033). `[theme]` is
//! accepted here for validation only; the CLI theme loader reads it
//! from the same file.

use std::fs;
use std::path::Path;

use serde::Deserialize;

use crate::config::ConfigError;
use openfox_schema::{EffortMode, Severity};

/// Effective default for `[ci] max_cost_usd` when the (optional) key
/// is absent (plan Todo 2/3: `OPENFOX_LLM_MAX_COST_USD` env overrides
/// this value at the cap layer).
pub const DEFAULT_MAX_COST_USD: f64 = 2.00;

/// TOML file shape. Root-level `deny_unknown_fields` is the
/// ADR-0033 fail-closed rule for the committed file.
#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileConfig {
    pub(crate) llm: Option<FileLlmConfig>,
    pub(crate) review: Option<FileReviewConfig>,
    pub(crate) ci: Option<FileCiConfig>,
    pub(crate) forge: Option<FileForgeConfig>,
    pub(crate) graph: Option<FileGraphConfig>,
    pub(crate) related: Option<FileRelatedConfig>,
    pub(crate) ignore: Option<FileIgnoreConfig>,
    /// Accepted, never read here: `[theme]` belongs to the renderer's
    /// theme loader (`openfox-cli` `theme_version`), which parses the
    /// same file independently.
    #[allow(dead_code)]
    pub(crate) theme: Option<toml::Value>,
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

// ---------------------------------------------------------------------
// Committed sections — parse shapes (all keys optional at parse time;
// defaults and precedence are applied by the `resolve` fns below).
// ---------------------------------------------------------------------

/// `[review]` keys (plan Todo 2; consumed by todos 6/7/22).
#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileReviewConfig {
    pub(crate) profile: Option<ReviewProfile>,
    pub(crate) effort: Option<EffortMode>,
    pub(crate) verbosity: Option<u8>,
    pub(crate) lens: Option<ReviewLens>,
    pub(crate) tone: Option<ReviewTone>,
    pub(crate) min_severity: Option<Severity>,
    pub(crate) min_confidence: Option<u8>,
    pub(crate) max_findings: Option<u32>,
    pub(crate) remediate: Option<bool>,
    pub(crate) show_run_cost: Option<bool>,
    pub(crate) extra_instructions: Option<String>,
    pub(crate) summary_location: Option<String>,
    pub(crate) findings_location: Option<String>,
    pub(crate) resolved_visible_max: Option<u32>,
}

/// `[ci]` keys (plan Todo 2/3: `gate_min_severity` is the key
/// todo 7's `--gate` reads; `max_cost_usd` caps todo 3's direct
/// provider; `research_preview` gates `deep` per ADR-0035).
#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileCiConfig {
    pub(crate) gate_min_severity: Option<Severity>,
    pub(crate) research_preview: Option<bool>,
    pub(crate) max_cost_usd: Option<f64>,
}

/// `[forge]` keys (plan Todo 2; consumed by todos 5/18–21).
#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileForgeConfig {
    pub(crate) gitlab_url: Option<String>,
    pub(crate) gitlab_summary_as_thread: Option<bool>,
    pub(crate) gitea_base_url: Option<String>,
    pub(crate) azure_org: Option<String>,
    pub(crate) azure_project: Option<String>,
}

/// `[graph]` keys (plan Todo 2; consumed by todos 12–14).
#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileGraphConfig {
    pub(crate) enabled: Option<bool>,
    pub(crate) max_nodes: Option<u64>,
    pub(crate) context_token_budget: Option<u64>,
    pub(crate) parse_timeout_secs: Option<u64>,
    pub(crate) effort_auto_churn_lines: Option<u64>,
    pub(crate) blast_sensitive_boost: Option<u32>,
    pub(crate) cache_dir: Option<String>,
}

/// `[related]` keys (plan Todo 2; consumed by todo 16).
#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileRelatedConfig {
    pub(crate) compare_against: Option<RelatedCompareAgainst>,
    pub(crate) repos: Option<Vec<String>>,
}

/// `[ignore]` keys — PR-level regex lists (plan Todo 2; consumed by
/// todo 6). File-level ignore stays `.openfoxignore` (unchanged).
#[derive(Debug, Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(crate) struct FileIgnoreConfig {
    pub(crate) pr_title: Option<Vec<String>>,
    pub(crate) pr_source_branches: Option<Vec<String>>,
    pub(crate) pr_target_branches: Option<Vec<String>>,
    pub(crate) pr_labels: Option<Vec<String>>,
    pub(crate) include_labels: Option<Vec<String>>,
    pub(crate) authors: Option<Vec<String>>,
    pub(crate) repositories: Option<Vec<String>>,
}

// ---------------------------------------------------------------------
// Enum-valued keys (serde names the offending value on a bad input).
// ---------------------------------------------------------------------

/// `[review] profile`: display band `quiet|chill|assertive`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReviewProfile {
    Quiet,
    #[default]
    Chill,
    Assertive,
}

/// `[review] lens`: prompt lens `senior|socratic|security|performance|
/// scope-guard`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReviewLens {
    #[default]
    Senior,
    Socratic,
    Security,
    Performance,
    ScopeGuard,
}

/// `[review] tone`: `balanced|direct|supportive`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ReviewTone {
    #[default]
    Balanced,
    Direct,
    Supportive,
}

/// `[related] compare_against`: only `default-branch` is accepted in
/// this plan; any other value fails closed (exit 2) naming it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
pub enum RelatedCompareAgainst {
    #[default]
    #[serde(rename = "default-branch")]
    DefaultBranch,
}

// ---------------------------------------------------------------------
// Resolved sections: committed project beats user per field, then the
// plan defaults below.
// ---------------------------------------------------------------------

/// Resolved `[review]` section.
#[derive(Debug, Clone, PartialEq)]
pub struct ReviewSection {
    pub profile: ReviewProfile,
    pub effort: EffortMode,
    pub verbosity: u8,
    pub lens: ReviewLens,
    pub tone: ReviewTone,
    pub min_severity: Severity,
    pub min_confidence: u8,
    pub max_findings: u32,
    pub remediate: bool,
    pub show_run_cost: bool,
    pub extra_instructions: Option<String>,
    pub summary_location: Option<String>,
    pub findings_location: Option<String>,
    pub resolved_visible_max: Option<u32>,
}

impl Default for ReviewSection {
    fn default() -> Self {
        Self {
            profile: ReviewProfile::Chill,
            effort: EffortMode::Auto,
            verbosity: 0,
            lens: ReviewLens::Senior,
            tone: ReviewTone::Balanced,
            min_severity: Severity::Warning,
            min_confidence: 0,
            max_findings: 6,
            remediate: true,
            show_run_cost: false,
            extra_instructions: None,
            summary_location: None,
            findings_location: None,
            resolved_visible_max: None,
        }
    }
}

/// Resolved `[ci]` section.
#[derive(Debug, Clone, PartialEq)]
pub struct CiSection {
    pub gate_min_severity: Severity,
    pub research_preview: bool,
    /// Effective USD cap: `[ci] max_cost_usd` when set, else
    /// [`DEFAULT_MAX_COST_USD`] (2.00).
    pub max_cost_usd: f64,
}

impl Default for CiSection {
    fn default() -> Self {
        Self {
            gate_min_severity: Severity::Warning,
            research_preview: false,
            max_cost_usd: DEFAULT_MAX_COST_USD,
        }
    }
}

/// Resolved `[forge]` section.
#[derive(Debug, Clone, PartialEq)]
pub struct ForgeSection {
    pub gitlab_url: String,
    pub gitlab_summary_as_thread: bool,
    pub gitea_base_url: Option<String>,
    pub azure_org: Option<String>,
    pub azure_project: Option<String>,
}

impl Default for ForgeSection {
    fn default() -> Self {
        Self {
            gitlab_url: "https://gitlab.com".to_owned(),
            gitlab_summary_as_thread: false,
            gitea_base_url: None,
            azure_org: None,
            azure_project: None,
        }
    }
}

/// Resolved `[graph]` section.
#[derive(Debug, Clone, PartialEq)]
pub struct GraphSection {
    pub enabled: bool,
    pub max_nodes: u64,
    pub context_token_budget: u64,
    pub parse_timeout_secs: u64,
    pub effort_auto_churn_lines: u64,
    pub blast_sensitive_boost: u32,
    pub cache_dir: Option<String>,
}

impl Default for GraphSection {
    fn default() -> Self {
        Self {
            enabled: false,
            max_nodes: 100_000,
            context_token_budget: 4_000,
            parse_timeout_secs: 900,
            effort_auto_churn_lines: 200,
            blast_sensitive_boost: 1,
            cache_dir: None,
        }
    }
}

/// Resolved `[related]` section.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RelatedSection {
    pub compare_against: RelatedCompareAgainst,
    pub repos: Vec<String>,
}

/// Resolved `[ignore]` section (PR-level regex lists; empty = off).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct IgnoreSection {
    pub pr_title: Vec<String>,
    pub pr_source_branches: Vec<String>,
    pub pr_target_branches: Vec<String>,
    pub pr_labels: Vec<String>,
    pub include_labels: Vec<String>,
    pub authors: Vec<String>,
    pub repositories: Vec<String>,
}

/// The complete committed-config key set after precedence resolution
/// (committed project > user > plan defaults) — the single contract
/// downstream todos consume.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ProjectConfig {
    pub review: ReviewSection,
    pub ci: CiSection,
    pub forge: ForgeSection,
    pub graph: GraphSection,
    pub related: RelatedSection,
    pub ignore: IgnoreSection,
}

// ---------------------------------------------------------------------
// Load + merge.
// ---------------------------------------------------------------------

/// Per-field precedence helper: committed project beats user config;
/// `None` in both means the caller's plan default applies.
fn pick<S, T>(project: Option<&S>, user: Option<&S>, get: impl Fn(&S) -> Option<T>) -> Option<T> {
    project.and_then(&get).or_else(|| user.and_then(&get))
}

impl FileReviewConfig {
    fn resolve(project: Option<&Self>, user: Option<&Self>) -> ReviewSection {
        ReviewSection {
            profile: pick(project, user, |s| s.profile).unwrap_or_default(),
            effort: pick(project, user, |s| s.effort).unwrap_or(EffortMode::Auto),
            verbosity: pick(project, user, |s| s.verbosity).unwrap_or(0),
            lens: pick(project, user, |s| s.lens).unwrap_or_default(),
            tone: pick(project, user, |s| s.tone).unwrap_or_default(),
            min_severity: pick(project, user, |s| s.min_severity).unwrap_or(Severity::Warning),
            min_confidence: pick(project, user, |s| s.min_confidence).unwrap_or(0),
            max_findings: pick(project, user, |s| s.max_findings).unwrap_or(6),
            remediate: pick(project, user, |s| s.remediate).unwrap_or(true),
            show_run_cost: pick(project, user, |s| s.show_run_cost).unwrap_or(false),
            extra_instructions: pick(project, user, |s| s.extra_instructions.clone()),
            summary_location: pick(project, user, |s| s.summary_location.clone()),
            findings_location: pick(project, user, |s| s.findings_location.clone()),
            resolved_visible_max: pick(project, user, |s| s.resolved_visible_max),
        }
    }
}

impl FileCiConfig {
    fn resolve(project: Option<&Self>, user: Option<&Self>) -> CiSection {
        CiSection {
            gate_min_severity: pick(project, user, |s| s.gate_min_severity)
                .unwrap_or(Severity::Warning),
            research_preview: pick(project, user, |s| s.research_preview).unwrap_or(false),
            max_cost_usd: pick(project, user, |s| s.max_cost_usd).unwrap_or(DEFAULT_MAX_COST_USD),
        }
    }
}

impl FileForgeConfig {
    fn resolve(project: Option<&Self>, user: Option<&Self>) -> ForgeSection {
        ForgeSection {
            gitlab_url: pick(project, user, |s| s.gitlab_url.clone())
                .unwrap_or_else(|| "https://gitlab.com".to_owned()),
            gitlab_summary_as_thread: pick(project, user, |s| s.gitlab_summary_as_thread)
                .unwrap_or(false),
            gitea_base_url: pick(project, user, |s| s.gitea_base_url.clone()),
            azure_org: pick(project, user, |s| s.azure_org.clone()),
            azure_project: pick(project, user, |s| s.azure_project.clone()),
        }
    }
}

impl FileGraphConfig {
    fn resolve(project: Option<&Self>, user: Option<&Self>) -> GraphSection {
        GraphSection {
            enabled: pick(project, user, |s| s.enabled).unwrap_or(false),
            max_nodes: pick(project, user, |s| s.max_nodes).unwrap_or(100_000),
            context_token_budget: pick(project, user, |s| s.context_token_budget).unwrap_or(4_000),
            parse_timeout_secs: pick(project, user, |s| s.parse_timeout_secs).unwrap_or(900),
            effort_auto_churn_lines: pick(project, user, |s| s.effort_auto_churn_lines)
                .unwrap_or(200),
            blast_sensitive_boost: pick(project, user, |s| s.blast_sensitive_boost).unwrap_or(1),
            cache_dir: pick(project, user, |s| s.cache_dir.clone()),
        }
    }
}

impl FileRelatedConfig {
    fn resolve(project: Option<&Self>, user: Option<&Self>) -> RelatedSection {
        RelatedSection {
            compare_against: pick(project, user, |s| s.compare_against).unwrap_or_default(),
            repos: pick(project, user, |s| s.repos.clone()).unwrap_or_default(),
        }
    }
}

impl FileIgnoreConfig {
    fn resolve(project: Option<&Self>, user: Option<&Self>) -> IgnoreSection {
        IgnoreSection {
            pr_title: pick(project, user, |s| s.pr_title.clone()).unwrap_or_default(),
            pr_source_branches: pick(project, user, |s| s.pr_source_branches.clone())
                .unwrap_or_default(),
            pr_target_branches: pick(project, user, |s| s.pr_target_branches.clone())
                .unwrap_or_default(),
            pr_labels: pick(project, user, |s| s.pr_labels.clone()).unwrap_or_default(),
            include_labels: pick(project, user, |s| s.include_labels.clone()).unwrap_or_default(),
            authors: pick(project, user, |s| s.authors.clone()).unwrap_or_default(),
            repositories: pick(project, user, |s| s.repositories.clone()).unwrap_or_default(),
        }
    }
}

/// Read and merge the committed project config over the user config.
/// A missing file contributes nothing (plan defaults); an unreadable,
/// malformed, or unknown-key file is an exit-2 error naming the key.
/// This never writes to either file.
pub fn load_project_config(
    project_config_path: Option<&Path>,
    user_config_path: Option<&Path>,
) -> Result<ProjectConfig, ConfigError> {
    let project = load_file_config(project_config_path)?;
    let user = load_file_config(user_config_path)?;
    Ok(ProjectConfig {
        review: FileReviewConfig::resolve(
            project.as_ref().and_then(|c| c.review.as_ref()),
            user.as_ref().and_then(|c| c.review.as_ref()),
        ),
        ci: FileCiConfig::resolve(
            project.as_ref().and_then(|c| c.ci.as_ref()),
            user.as_ref().and_then(|c| c.ci.as_ref()),
        ),
        forge: FileForgeConfig::resolve(
            project.as_ref().and_then(|c| c.forge.as_ref()),
            user.as_ref().and_then(|c| c.forge.as_ref()),
        ),
        graph: FileGraphConfig::resolve(
            project.as_ref().and_then(|c| c.graph.as_ref()),
            user.as_ref().and_then(|c| c.graph.as_ref()),
        ),
        related: FileRelatedConfig::resolve(
            project.as_ref().and_then(|c| c.related.as_ref()),
            user.as_ref().and_then(|c| c.related.as_ref()),
        ),
        ignore: FileIgnoreConfig::resolve(
            project.as_ref().and_then(|c| c.ignore.as_ref()),
            user.as_ref().and_then(|c| c.ignore.as_ref()),
        ),
    })
}

/// Read and parse one whole config file. A missing file is not an
/// error (that source simply contributes nothing); an unreadable or
/// malformed file is. This never writes to the file.
pub(crate) fn load_file_config(path: Option<&Path>) -> Result<Option<FileConfig>, ConfigError> {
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
    parse_str(path, &text).map(Some)
}

/// Read and parse one config file, yielding only the `[llm]` section
/// (unknown keys anywhere in the file still fail closed).
pub(crate) fn load_file(path: Option<&Path>) -> Result<Option<FileLlmConfig>, ConfigError> {
    Ok(load_file_config(path)?.and_then(|config| config.llm))
}

/// Parse TOML text into the whole file shape, then range-check the
/// keys serde cannot express. Unknown keys/sections fail closed with
/// the key named in the reason (ADR-0033, exit 2).
fn parse_str(path: &Path, text: &str) -> Result<FileConfig, ConfigError> {
    let parsed: FileConfig = toml::from_str(text).map_err(|error| ConfigError::Parse {
        path: path.to_path_buf(),
        reason: error.to_string(),
    })?;
    validate(&parsed, path)?;
    Ok(parsed)
}

/// Range checks for numeric keys (exit-2 class, names the key).
fn validate(config: &FileConfig, path: &Path) -> Result<(), ConfigError> {
    let invalid = |reason: String| ConfigError::Parse {
        path: path.to_path_buf(),
        reason,
    };
    if let Some(review) = &config.review {
        if let Some(verbosity) = review.verbosity
            && verbosity > 2
        {
            return Err(invalid(
                "invalid value for `verbosity`: expected 0, 1, or 2".to_owned(),
            ));
        }
        if let Some(min_confidence) = review.min_confidence
            && min_confidence > 10
        {
            return Err(invalid(
                "invalid value for `min_confidence`: expected 0..=10".to_owned(),
            ));
        }
    }
    Ok(())
}

/// Parse a TOML-string config for tests.
#[cfg(test)]
pub(crate) fn parse_file_str(path: &Path, text: &str) -> Result<FileConfig, ConfigError> {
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

    #[test]
    fn project_config_defaults_equal_plan_defaults() {
        let config = load_project_config(None, None).expect("no files");
        assert_eq!(config, ProjectConfig::default());
        assert_eq!(config.ci.max_cost_usd, DEFAULT_MAX_COST_USD);
        assert_eq!(DEFAULT_MAX_COST_USD, 2.00);
    }

    #[test]
    fn unknown_key_in_declared_section_is_parse_error_naming_key() {
        let err = parse_file_str(Path::new("config.toml"), "[ci]\nbogus = 1\n")
            .expect_err("unknown [ci] key must fail closed");
        let text = err.to_string();
        assert!(text.contains("bogus"), "names the key: {text}");
        assert_eq!(err.exit_code(), 2);
    }

    #[test]
    fn theme_table_is_accepted_but_unknown_sections_are_not() {
        parse_file_str(Path::new("config.toml"), "[theme]\nversion = \"v1\"\n")
            .expect("[theme] is a declared, accepted table");
        let err = parse_file_str(Path::new("config.toml"), "[revew]\nverbosity = 1\n")
            .expect_err("typo'd section fails closed");
        assert!(err.to_string().contains("revew"), "{err}");
    }
}
