//! Preview + coverage manifest (plan Todo 25 / GAP-11).
//!
//! Zero LLM calls. Reports per-file selection/exclude reasons and a
//! coverage manifest combining exclude reasons with requirement_coverage rows.

use openfox_diff::{ChangedFile, DiffSnapshot};
use openfox_schema::RequirementCoverage;
use serde::{Deserialize, Serialize};

/// 12 selection/exclude reasons. `UnsupportedExt` and `ProviderDirectory` are
/// RESERVED/no-op in this implementation (documented; no file is classified as
/// these today) but kept in the enum for plan/contract parity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExcludeReason {
    UserExclude,
    /// RESERVED / no-op: extension-based exclusion not wired in v1.
    UnsupportedExt,
    DefaultPath,
    SecretExclude,
    /// RESERVED / no-op: provider-directory exclusion not wired in v1.
    ProviderDirectory,
    Gitignore,
    Deleted,
    Binary,
    TooLarge,
    SnapshotSizeLimit,
    Empty,
    Unchanged,
}

impl ExcludeReason {
    pub const ALL_12: [ExcludeReason; 12] = [
        ExcludeReason::UserExclude,
        ExcludeReason::UnsupportedExt,
        ExcludeReason::DefaultPath,
        ExcludeReason::SecretExclude,
        ExcludeReason::ProviderDirectory,
        ExcludeReason::Gitignore,
        ExcludeReason::Deleted,
        ExcludeReason::Binary,
        ExcludeReason::TooLarge,
        ExcludeReason::SnapshotSizeLimit,
        ExcludeReason::Empty,
        ExcludeReason::Unchanged,
    ];
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PreviewFile {
    pub path: String,
    pub status: String,
    pub ignored: bool,
    pub reasons: Vec<ExcludeReason>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CoverageManifest {
    /// Per-file exclude/selection reasons (preview surface).
    pub files: Vec<PreviewFile>,
    /// Requirement coverage rows (from review summary; empty in preview/no-spec runs).
    pub requirement_coverage: Vec<RequirementCoverage>,
}

/// Build a preview manifest from a diff snapshot. No LLM calls.
#[must_use]
pub fn build_preview_manifest(snapshot: &DiffSnapshot) -> CoverageManifest {
    let mut files = Vec::new();
    for f in &snapshot.files {
        files.push(preview_file(f));
    }
    CoverageManifest {
        files,
        requirement_coverage: Vec::new(),
    }
}

fn preview_file(file: &ChangedFile) -> PreviewFile {
    let mut reasons = Vec::new();
    // Map existing ignore semantics (todo 6 ignore / diff ignore_filter).
    if file.ignored {
        // We cannot distinguish user vs default vs gitignore from the boolean alone
        // without re-running matcher; classify as user_exclude when ignored.
        reasons.push(ExcludeReason::UserExclude);
    }
    if file.binary {
        reasons.push(ExcludeReason::Binary);
    }
    if matches!(file.status, openfox_diff::FileStatus::Deleted) {
        reasons.push(ExcludeReason::Deleted);
    }
    if file.additions == 0 && file.deletions == 0 && file.hunks.is_empty() && !file.binary {
        // unchanged/empty diff section
        reasons.push(ExcludeReason::Empty);
    }
    if file.hunks.is_empty()
        && !file.binary
        && !matches!(file.status, openfox_diff::FileStatus::Deleted)
    {
        // no hunk payload
        if !reasons.contains(&ExcludeReason::Empty) {
            reasons.push(ExcludeReason::Unchanged);
        }
    }
    PreviewFile {
        path: file.path.clone(),
        status: format!("{:?}", file.status).to_lowercase(),
        ignored: file.ignored,
        reasons,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openfox_diff::{ChangedFile, DiffSnapshot, FileStatus};

    #[test]
    fn coverage_manifest_golden_fixture_equality() {
        let snapshot = DiffSnapshot {
            base_sha: "b".into(),
            head_sha: "h".into(),
            files: vec![
                ChangedFile {
                    path: "src/lib.rs".into(),
                    status: FileStatus::Modified,
                    previous_path: None,
                    binary: false,
                    ignored: false,
                    additions: 1,
                    deletions: 0,
                    hunks: Vec::new(),
                },
                ChangedFile {
                    path: "Cargo.lock".into(),
                    status: FileStatus::Modified,
                    previous_path: None,
                    binary: false,
                    ignored: true,
                    additions: 1,
                    deletions: 0,
                    hunks: Vec::new(),
                },
            ],
        };
        let manifest = build_preview_manifest(&snapshot);
        let actual = serde_json::to_value(&manifest).unwrap();
        let expected: serde_json::Value = serde_json::from_str(
            r#"{
  "files": [
    {
      "path": "src/lib.rs",
      "status": "modified",
      "ignored": false,
      "reasons": ["unchanged"]
    },
    {
      "path": "Cargo.lock",
      "status": "modified",
      "ignored": true,
      "reasons": ["user_exclude", "unchanged"]
    }
  ],
  "requirement_coverage": []
}"#,
        )
        .unwrap();
        assert_eq!(
            actual, expected,
            "coverage manifest golden fixture equality"
        );
        assert_eq!(ExcludeReason::ALL_12.len(), 12);
    }
}
