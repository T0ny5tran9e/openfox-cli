//! Versioned Feedback IR (spec §8.3) and its validation.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::SchemaError;
use crate::validate::{
    FEEDBACK_SCHEMA_VERSION, validate_line_range, validate_non_empty, validate_repo_relative_path,
    validate_version_as,
};

/// A structured feedback document submitted against a specific review generation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Feedback {
    pub schema_version: String,
    pub review_id: String,
    pub repository_id: u64,
    pub pull_request_number: u64,
    pub head_sha: String,
    pub feedback: Vec<FeedbackEntry>,
}

/// One structured annotation. Feedback is untrusted input and is never
/// interpreted as HTML or JavaScript.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FeedbackEntry {
    pub id: String,
    pub kind: FeedbackKind,
    pub target: Target,
    pub body: String,
    pub created_at: String,
}

/// Closed set of feedback kinds supported in Cycle 1 (spec §8.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FeedbackKind {
    GeneralComment,
    FindingComment,
    TextAnnotation,
    ElementAnnotation,
    RequestClarification,
    DismissFinding,
}

/// The location a feedback entry attaches to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub file_path: String,
    pub finding_id: Option<String>,
    pub start_line: u64,
    pub end_line: u64,
}

impl Feedback {
    /// Parse and validate a Feedback IR document. Any failure is exit-code-4 class.
    pub fn parse(input: &str) -> Result<Self, SchemaError> {
        let feedback: Self = serde_json::from_str(input).map_err(SchemaError::from_serde)?;
        feedback.validate()?;
        Ok(feedback)
    }

    /// Validate cross-field invariants that JSON Schema cannot express.
    pub fn validate(&self) -> Result<(), SchemaError> {
        validate_version_as(&self.schema_version, FEEDBACK_SCHEMA_VERSION)?;
        validate_non_empty("review_id", &self.review_id)?;
        validate_non_empty("head_sha", &self.head_sha)?;

        for entry in &self.feedback {
            validate_non_empty("feedback.id", &entry.id)?;
            validate_repo_relative_path(&entry.target.file_path)?;
            validate_line_range(
                &entry.target.file_path,
                entry.target.start_line,
                entry.target.end_line,
            )?;
            if let Some(finding_id) = &entry.target.finding_id {
                validate_non_empty("target.finding_id", finding_id)?;
            }
        }
        Ok(())
    }
}
