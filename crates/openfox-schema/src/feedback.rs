//! Versioned Feedback IR (spec §8.3) and its validation.

use std::collections::HashSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::SchemaError;
use crate::review::DiffSide;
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
    /// Base SHA of the reviewed diff, when the producer recorded it. V1
    /// documents never recorded it, so migrated documents carry `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_sha: Option<String>,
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
    /// The exact text the user selected, when the producer captured it
    /// structurally instead of embedding it in `body`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_text: Option<String>,
    /// Repo-relative path anchoring a text selection, when captured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor_path: Option<String>,
    /// DOM selector anchoring an element annotation, when captured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element_selector: Option<String>,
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
    LineComment,
}

/// The location a feedback entry attaches to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub file_path: String,
    pub finding_id: Option<String>,
    /// Diff side the line range refers to. Absent in v1 documents (which
    /// captured new-side line numbers); migrated v1 documents are stamped
    /// `RIGHT`, and native v2 documents with `None` are rejected at submit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<DiffSide>,
    pub start_line: u64,
    pub end_line: u64,
}

impl Feedback {
    /// Parse and validate a Feedback IR document. Native v2 documents parse
    /// directly; v1 documents are migrated (v1-only fields absent,
    /// `target.side` stamped `RIGHT`). Any other version is rejected. Any
    /// failure is exit-code-4 class.
    pub fn parse(input: &str) -> Result<Self, SchemaError> {
        #[derive(Deserialize)]
        struct VersionPeek {
            schema_version: String,
        }
        let peek: VersionPeek = serde_json::from_str(input).map_err(SchemaError::from_serde)?;
        match peek.schema_version.as_str() {
            FEEDBACK_SCHEMA_VERSION => {
                let feedback: Self =
                    serde_json::from_str(input).map_err(SchemaError::from_serde)?;
                feedback.validate()?;
                Ok(feedback)
            }
            "1" => Self::migrate_v1(input),
            found => Err(SchemaError::UnsupportedVersion {
                found: found.to_owned(),
                expected: FEEDBACK_SCHEMA_VERSION.to_owned(),
            }),
        }
    }

    /// Migrate a v1 document to v2. Entries and kinds are preserved;
    /// `base_sha` and the structured entry fields stay `None` because v1
    /// never recorded them — `base_sha` is the one lossy field. V1
    /// recorded new-side line numbers, so `target.side` is stamped
    /// `Some(DiffSide::Right)` explicitly.
    fn migrate_v1(input: &str) -> Result<Self, SchemaError> {
        let v1: FeedbackV1 = serde_json::from_str(input).map_err(SchemaError::from_serde)?;
        debug_assert_eq!(v1.schema_version, "1");
        let feedback = Self {
            schema_version: FEEDBACK_SCHEMA_VERSION.to_owned(),
            review_id: v1.review_id,
            repository_id: v1.repository_id,
            pull_request_number: v1.pull_request_number,
            head_sha: v1.head_sha,
            base_sha: None,
            feedback: v1
                .feedback
                .into_iter()
                .map(|entry| FeedbackEntry {
                    id: entry.id,
                    kind: entry.kind,
                    target: Target {
                        file_path: entry.target.file_path,
                        finding_id: entry.target.finding_id,
                        side: Some(DiffSide::Right),
                        start_line: entry.target.start_line,
                        end_line: entry.target.end_line,
                    },
                    body: entry.body,
                    created_at: entry.created_at,
                    selected_text: None,
                    anchor_path: None,
                    element_selector: None,
                })
                .collect(),
        };
        feedback.validate()?;
        Ok(feedback)
    }

    /// Validate cross-field invariants that JSON Schema cannot express.
    pub fn validate(&self) -> Result<(), SchemaError> {
        validate_version_as(&self.schema_version, FEEDBACK_SCHEMA_VERSION)?;
        validate_non_empty("review_id", &self.review_id)?;
        validate_non_empty("head_sha", &self.head_sha)?;
        if let Some(base_sha) = &self.base_sha {
            validate_non_empty("base_sha", base_sha)?;
        }

        let mut seen_ids: HashSet<&str> = HashSet::new();
        for entry in &self.feedback {
            validate_non_empty("feedback.id", &entry.id)?;
            if !seen_ids.insert(entry.id.as_str()) {
                return Err(SchemaError::DuplicateId {
                    id: entry.id.clone(),
                });
            }
            validate_repo_relative_path(&entry.target.file_path)?;
            validate_line_range(
                &entry.target.file_path,
                entry.target.start_line,
                entry.target.end_line,
            )?;
            if let Some(finding_id) = &entry.target.finding_id {
                validate_non_empty("target.finding_id", finding_id)?;
            }
            if let Some(selected_text) = &entry.selected_text {
                validate_non_empty("feedback.selected_text", selected_text)?;
            }
            if let Some(anchor_path) = &entry.anchor_path {
                validate_non_empty("feedback.anchor_path", anchor_path)?;
            }
            if let Some(element_selector) = &entry.element_selector {
                validate_non_empty("feedback.element_selector", element_selector)?;
            }
        }
        Ok(())
    }
}

/// The v1 document shape, used only to migrate v1 input in [`Feedback::parse`].
/// Field-for-field the v1 structs, before the v2-only fields existed.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FeedbackV1 {
    schema_version: String,
    review_id: String,
    repository_id: u64,
    pull_request_number: u64,
    head_sha: String,
    feedback: Vec<FeedbackEntryV1>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FeedbackEntryV1 {
    id: String,
    kind: FeedbackKind,
    target: TargetV1,
    body: String,
    created_at: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TargetV1 {
    file_path: String,
    finding_id: Option<String>,
    start_line: u64,
    end_line: u64,
}
