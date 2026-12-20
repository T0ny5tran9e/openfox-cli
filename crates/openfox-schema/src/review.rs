//! Versioned Review IR (spec §8.1) and its validation.

use std::collections::BTreeSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::SchemaError;
use crate::validate::{
    validate_line_range, validate_non_empty, validate_repo_relative_path, validate_version,
};

/// The only schema version this build accepts.
pub const SCHEMA_VERSION: &str = "1";

/// A versioned review intermediate representation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Review {
    pub schema_version: String,
    pub review_id: String,
    pub repository: Repository,
    pub pull_request: PullRequest,
    pub base_sha: String,
    pub head_sha: String,
    pub generated_at: String,
    pub summary: Summary,
    pub chapters: Vec<Chapter>,
    pub files: Vec<FileEntry>,
    pub findings: Vec<Finding>,
}

/// Repository identity. `id` is immutable for the lifetime of a repository and
/// is the authoritative identity; the PR number alone is not sufficient.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Repository {
    pub owner: String,
    pub name: String,
    pub id: u64,
}

/// Pull-request identity. This is contextual data, not the repository identity.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PullRequest {
    pub number: u64,
    pub url: String,
}

/// Human-facing review summary text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Summary {
    pub title: String,
    pub prologue: String,
    pub risk_context: String,
}

/// A logical grouping of findings and files.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Chapter {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub file_paths: Vec<String>,
    pub risk: String,
    pub finding_ids: Vec<String>,
}

/// One changed file in the reviewed diff.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FileEntry {
    pub path: String,
    pub status: String,
    pub additions: u64,
    pub deletions: u64,
}

/// Closed severity set. The spec illustrates `warning`; the remaining variants
/// are the minimal closed set needed to classify review findings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Critical,
    Warning,
    Info,
}

/// The diff side a finding attaches to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DiffSide {
    Left,
    Right,
}

/// A single review finding with a source location.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Finding {
    pub id: String,
    pub severity: Severity,
    pub title: String,
    pub body: String,
    pub file_path: String,
    pub start_line: u64,
    pub end_line: u64,
    pub side: DiffSide,
    pub confidence: f64,
    pub evidence: Vec<String>,
}

/// Derive a finding ID that is stable within a review.
pub fn stable_finding_id(
    review_id: &str,
    file_path: &str,
    start_line: u64,
    end_line: u64,
) -> String {
    openfox_core::ids::stable_id(
        "finding",
        &[
            review_id,
            file_path,
            &start_line.to_string(),
            &end_line.to_string(),
        ],
    )
}

impl Review {
    /// Parse and validate a Review IR document. Any failure is exit-code-4 class.
    pub fn parse(input: &str) -> Result<Self, SchemaError> {
        let review: Self = serde_json::from_str(input).map_err(SchemaError::from_serde)?;
        review.validate()?;
        Ok(review)
    }

    /// Validate cross-field invariants that JSON Schema cannot express.
    pub fn validate(&self) -> Result<(), SchemaError> {
        validate_version(&self.schema_version)?;
        validate_non_empty("review_id", &self.review_id)?;
        validate_non_empty("base_sha", &self.base_sha)?;
        validate_non_empty("head_sha", &self.head_sha)?;

        let inventory: BTreeSet<&str> = self.files.iter().map(|file| file.path.as_str()).collect();
        for file in &self.files {
            validate_repo_relative_path(&file.path)?;
        }
        for chapter in &self.chapters {
            for path in &chapter.file_paths {
                validate_repo_relative_path(path)?;
            }
        }
        for finding in &self.findings {
            validate_repo_relative_path(&finding.file_path)?;
            validate_line_range(&finding.file_path, finding.start_line, finding.end_line)?;
            if !inventory.contains(finding.file_path.as_str()) {
                return Err(SchemaError::UnknownFile {
                    id: finding.id.clone(),
                    path: finding.file_path.clone(),
                });
            }
        }
        Ok(())
    }
}
