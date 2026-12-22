use std::path::PathBuf;

use openfox_schema::SchemaError;
use thiserror::Error;

/// Typed CLI errors mapped to the §14.2 exit-code table. The mapping is
/// exhaustive by construction: adding a variant forces `code()`/`kind()`
/// updates. Variants 5–9 exist now so later todos raise them without
/// changing the contract; stubs only raise General (1), Provider (3),
/// and Schema (4) today. `Success` (0) keeps the mapping total; stubs
/// never return it as an error.
#[derive(Debug, Error)]
// `allow`, not `expect`: dead_code fires only in the non-test target
// (unit tests construct every variant), so an expectation would be
// unfulfilled there. The variants are the §14.2 contract surface.
#[allow(dead_code)]
pub(crate) enum CliError {
    /// Exit 0 — success (§14.2). Present for a total mapping; unused by stubs.
    #[error("success")]
    Success,
    /// Exit 1 — general failure (§14.2). Stub "not yet implemented" errors.
    #[error("{0}")]
    General(String),
    /// Exit 2 — invalid arguments or configuration (§14.2). Clap handles
    /// usage errors itself with exit 2; this variant is for programmatic
    /// argument errors raised after parsing.
    #[error("{0}")]
    InvalidArgs(String),
    /// Exit 3 — provider unavailable or provider failure (§14.2).
    #[error("{0}")]
    Provider(String),
    /// Exit 4 — invalid review or feedback schema (§14.2).
    #[error("invalid review or feedback schema: {0}")]
    Schema(#[from] SchemaError),
    /// Exit 4 — the `render --input` file could not be read at all.
    ///
    /// Decision (Todo 6): a missing/unreadable input file is schema-class,
    /// same as garbage content. `render` requires a readable Review IR
    /// document; failing to obtain one is the same caller-visible outcome
    /// as failing to parse one, so both map to exit 4.
    #[error("failed to read review input '{path}': {reason}")]
    InputUnreadable { path: PathBuf, reason: String },
    /// Exit 4 — model output (or computed review) failed schema
    /// validation (Todo 8 `ReviewError::SchemaClass`); no IR emitted.
    #[error("invalid model output: {0}")]
    SchemaClass(String),
    /// Exit 5 — git/diff acquisition failure (§14.2). Reserved for Todo 7+.
    #[error("{0}")]
    GitDiff(String),
    /// Exit 6 — degraded review quality (§14.2). Outputs are written and
    /// the success outcome carries exit code 6 (see `CmdOutcome`); this
    /// variant keeps the §14.2 mapping total, like `Success`.
    #[error("{0}")]
    Degraded(String),
    /// Exit 7 — GitHub API or permission failure (openfox-github errors,
    /// including a missing `GITHUB_TOKEN`).
    #[error("{0}")]
    GitHub(String),
    /// Exit 8 — stale review or SHA mismatch (§14.2).
    #[error("{0}")]
    StaleSha(String),
    /// Exit 9 — security policy refusal (§14.2). Reserved for later todos.
    #[error("{0}")]
    SecurityRefusal(String),
}

impl CliError {
    /// Map to the §14.2 exit code. Exhaustive match: compiler-enforced.
    pub(crate) const fn code(&self) -> u8 {
        match self {
            CliError::Success => 0,
            CliError::General(_) => 1,
            CliError::InvalidArgs(_) => 2,
            CliError::Provider(_) => 3,
            CliError::Schema(_) | CliError::InputUnreadable { .. } | CliError::SchemaClass(_) => 4,
            CliError::GitDiff(_) => 5,
            CliError::Degraded(_) => 6,
            CliError::GitHub(_) => 7,
            CliError::StaleSha(_) => 8,
            CliError::SecurityRefusal(_) => 9,
        }
    }

    /// Stable machine-readable error class name for `--json` output.
    pub(crate) const fn kind(&self) -> &'static str {
        match self {
            CliError::Success => "success",
            CliError::General(_) => "general",
            CliError::InvalidArgs(_) => "invalid_args",
            CliError::Provider(_) => "provider",
            CliError::Schema(_) | CliError::InputUnreadable { .. } | CliError::SchemaClass(_) => {
                "schema"
            }
            CliError::GitDiff(_) => "git_diff",
            CliError::Degraded(_) => "degraded",
            CliError::GitHub(_) => "github",
            CliError::StaleSha(_) => "stale_sha",
            CliError::SecurityRefusal(_) => "security_refusal",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every §14.2 code 0–9 has exactly one mapping, checked per variant.
    #[test]
    fn every_variant_maps_to_its_spec_code() {
        let cases: Vec<(CliError, u8, &str)> = vec![
            (CliError::Success, 0, "success"),
            (CliError::General("x".to_owned()), 1, "general"),
            (CliError::InvalidArgs("x".to_owned()), 2, "invalid_args"),
            (CliError::Provider("x".to_owned()), 3, "provider"),
            (
                CliError::Schema(SchemaError::MalformedJson("x".to_owned())),
                4,
                "schema",
            ),
            (
                CliError::InputUnreadable {
                    path: PathBuf::from("missing.json"),
                    reason: "no such file".to_owned(),
                },
                4,
                "schema",
            ),
            (CliError::SchemaClass("bad output".to_owned()), 4, "schema"),
            (CliError::GitDiff("x".to_owned()), 5, "git_diff"),
            (CliError::Degraded("x".to_owned()), 6, "degraded"),
            (CliError::GitHub("x".to_owned()), 7, "github"),
            (CliError::StaleSha("x".to_owned()), 8, "stale_sha"),
            (
                CliError::SecurityRefusal("x".to_owned()),
                9,
                "security_refusal",
            ),
        ];
        assert_eq!(cases.len(), 12);
        for (err, code, kind) in &cases {
            assert_eq!(err.code(), *code, "{err:?}");
            assert_eq!(err.kind(), *kind, "{err:?}");
        }
    }
}
