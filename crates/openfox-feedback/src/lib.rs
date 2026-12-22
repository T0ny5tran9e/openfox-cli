//! Feedback annotation capture model, export, validation, and re-import
//! (spec §8.3, §11.3, §11.5, §18.5).
//!
//! The browser asset (`crates/openfox-render/assets/feedback.js`, wired into the
//! page by Todo 18) captures annotations as structured records — never as
//! HTML or JavaScript — and exports them as Feedback IR JSON. This crate is
//! the Rust side of that contract:
//!
//! - [`export_feedback`] builds a [`Feedback`] document from captured entries
//!   against the currently expected generation and proves it round-trips
//!   through `openfox_schema::Feedback::parse` (path validity, line ranges, and
//!   the closed [`FeedbackKind`] set are serde-enforced, so an unknown kind
//!   in raw JSON fails at parse time).
//! - [`validate_feedback`] layers the stale checks above schema validity:
//!   a `review_id` or `head_sha` (or repository/PR identity) that differs
//!   from the expected current generation is [`FeedbackError::StaleFeedback`],
//!   the exit-code-8 class of spec §14.2. Schema failures stay exit-4 class.
//! - [`reimport`] parses stored Feedback JSON back into a grouped display
//!   model for rendering. It takes the JSON by value-semantics (`&str`) and
//!   never mutates any source `Review`/`Feedback` value (spec §11.3: an
//!   annotation must not mutate the source review document). Bodies are
//!   preserved verbatim; escaping happens at render time (`textContent` in
//!   the browser asset), never here.
//!
//! Draft state: entries captured in the browser but not yet exported are
//! *unsubmitted* drafts; the page must show that state explicitly (§11.3).
//! The browser tracks the dirty flag; on the Rust side, [`reimport`] of
//! stored (exported) JSON marks every entry `submitted = true`, while
//! [`reimport_with_state`] lets a caller that reconstructed draft entries
//! from browser-shaped JSON pass `submitted = false`.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::Path;

use openfox_schema::{SchemaError, validate::FEEDBACK_SCHEMA_VERSION};
use thiserror::Error;

pub use openfox_schema::{DiffSide, Feedback, FeedbackEntry, FeedbackKind, Target};

/// The review generation feedback must reference to be accepted.
///
/// The generation identity feedback must reference (review ID +
/// head SHA plus repository/PR identity carried in the IR).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExpectedGeneration {
    /// Expected `review_id` of the current review generation.
    pub review_id: String,
    /// Expected PR head SHA the feedback was written against.
    pub head_sha: String,
    /// Expected numeric GitHub repository ID.
    pub repository_id: u64,
    /// Expected pull request number.
    pub pull_request_number: u64,
}

/// Errors raised while exporting, validating, or re-importing feedback.
#[derive(Debug, Error)]
pub enum FeedbackError {
    /// Schema-class failure (exit code 4, spec §14.2): malformed JSON,
    /// unknown kind, invalid path, invalid line range, empty field.
    #[error("invalid feedback schema: {0}")]
    Schema(#[from] SchemaError),
    /// Stale feedback (exit code 8, spec §14.2): the document references a
    /// different generation than the one currently expected.
    #[error("stale feedback: {field} is {found:?}, expected {expected:?}")]
    StaleFeedback {
        /// Which identity field mismatched: `review_id`, `head_sha`,
        /// `repository_id`, or `pull_request_number`.
        field: &'static str,
        /// The expected current value.
        expected: String,
        /// The value found in the feedback document.
        found: String,
    },
    /// Serialization of a constructed document failed. Unreachable for
    /// in-memory values in practice; kept typed rather than panicking.
    #[error("failed to serialize feedback: {0}")]
    Serialize(#[from] serde_json::Error),
    /// Reading or writing the submission ledger failed (exit code 1).
    #[error("feedback io error: {0}")]
    Io(#[from] std::io::Error),
}

impl FeedbackError {
    /// Exit-code class per spec §14.2: schema = 4, stale = 8, other = 1.
    #[must_use]
    pub const fn exit_code(&self) -> u8 {
        match self {
            Self::Schema(_) => 4,
            Self::StaleFeedback { .. } => 8,
            Self::Serialize(_) | Self::Io(_) => 1,
        }
    }
}

/// One entry in the grouped display model produced by [`reimport`].
#[derive(Debug, Clone, PartialEq)]
pub struct ImportedEntry {
    /// Unique annotation ID, preserved verbatim from the source entry.
    pub id: String,
    /// Closed-set feedback kind, preserved verbatim.
    pub kind: FeedbackKind,
    /// Stable target, preserved verbatim.
    pub target: Target,
    /// Annotation body, preserved verbatim (HTML stays inert text;
    /// escaping is a render-time concern).
    pub body: String,
    /// Creation timestamp, preserved verbatim.
    pub created_at: String,
    /// `true` when the entry comes from stored/exported JSON;
    /// `false` for drafts not yet submitted (§11.3 unsubmitted state).
    pub submitted: bool,
}

/// All re-imported entries for one file, in original document order.
#[derive(Debug, Clone, PartialEq)]
pub struct FeedbackGroup {
    /// `target.file_path` shared by every entry in the group.
    pub file_path: String,
    /// Entries for this file, in the order they appeared in the source
    /// document (stable: no reordering within a group).
    pub entries: Vec<ImportedEntry>,
}

/// Display model for re-imported feedback: identity plus per-file groups.
#[derive(Debug, Clone, PartialEq)]
pub struct ImportedFeedback {
    /// `review_id` of the source document, preserved verbatim.
    pub review_id: String,
    /// `head_sha` of the source document, preserved verbatim.
    pub head_sha: String,
    /// `repository_id` of the source document, preserved verbatim.
    pub repository_id: u64,
    /// `pull_request_number` of the source document, preserved verbatim.
    pub pull_request_number: u64,
    /// Entries grouped by `target.file_path`, groups sorted by file path.
    pub groups: Vec<FeedbackGroup>,
}

impl ImportedFeedback {
    /// Iterate every entry across groups (group order, then document order).
    pub fn entries(&self) -> impl Iterator<Item = &ImportedEntry> {
        self.groups.iter().flat_map(|group| &group.entries)
    }

    /// Total number of re-imported entries.
    #[must_use]
    pub fn len(&self) -> usize {
        self.groups.iter().map(|group| group.entries.len()).sum()
    }

    /// Whether the display model carries no entries.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.groups.iter().all(|group| group.entries.is_empty())
    }
}

/// Outcome of one submission attempt for a feedback entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmissionStatus {
    /// The entry was posted to GitHub.
    Submitted,
    /// The submission failed and was not posted.
    Failed,
    /// The submission outcome is unknown (e.g. the response was lost);
    /// reconcile by marker scan before posting again.
    Uncertain,
}

impl SubmissionStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Submitted => "submitted",
            Self::Failed => "failed",
            Self::Uncertain => "uncertain",
        }
    }

    fn from_str(raw: &str) -> Option<Self> {
        match raw {
            "submitted" => Some(Self::Submitted),
            "failed" => Some(Self::Failed),
            "uncertain" => Some(Self::Uncertain),
            _ => None,
        }
    }
}

/// Repository/PR/head identity a ledger record was bound to when posted.
///
/// Used by [`SubmissionRecord::binding_matches`] to detect a record that
/// was written for a different repository, pull request, or head SHA.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LedgerBinding {
    /// Numeric GitHub repository ID the entry was submitted to.
    pub repository_id: u64,
    /// Pull request number the entry was submitted to.
    pub pull_request_number: u64,
    /// PR head SHA the entry was submitted against.
    pub head_sha: String,
}

/// Recorded submission outcome for one feedback entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubmissionRecord {
    /// Feedback entry ID (same key as in [`SubmissionLedger::entries`]).
    pub id: String,
    /// Outcome of the submission attempt.
    pub status: SubmissionStatus,
    /// GitHub comment ID when the entry was posted.
    pub github_id: Option<u64>,
    /// GitHub comment URL when the entry was posted.
    pub html_url: Option<String>,
    /// Failure detail when the submission did not succeed.
    pub error: Option<String>,
    /// Timestamp of the last status update.
    pub updated_at: String,
    /// Repository ID bound when this record was written; `None` on
    /// legacy records that predate ledger binding.
    pub repository_id: Option<u64>,
    /// Pull request number bound when this record was written; `None`
    /// on legacy records.
    pub pull_request_number: Option<u64>,
    /// Head SHA bound when this record was written; `None` on legacy
    /// records.
    pub head_sha: Option<String>,
    /// [`entry_fingerprint`] of the entry as submitted; `None` on
    /// legacy records.
    pub fingerprint: Option<String>,
}

impl SubmissionRecord {
    /// Whether this record's binding agrees with `binding`.
    ///
    /// A `None` field is a legacy record that predates binding and
    /// matches any binding; a `Some` field must equal the binding's
    /// value. All present fields must match.
    #[must_use]
    pub fn binding_matches(&self, binding: &LedgerBinding) -> bool {
        self.repository_id
            .is_none_or(|value| value == binding.repository_id)
            && self
                .pull_request_number
                .is_none_or(|value| value == binding.pull_request_number)
            && self
                .head_sha
                .as_deref()
                .is_none_or(|value| value == binding.head_sha)
    }

    /// Whether this record's fingerprint agrees with `fingerprint`.
    ///
    /// A `None` fingerprint, or one not starting with `v1:` (the pre-v1
    /// legacy format), matches any value. A `v1:` fingerprint must equal
    /// `fingerprint` exactly.
    #[must_use]
    pub fn fingerprint_matches(&self, fingerprint: &str) -> bool {
        match self.fingerprint.as_deref() {
            None => true,
            Some(stored) if !stored.starts_with("v1:") => true,
            Some(stored) => stored == fingerprint,
        }
    }
}

/// Per-entry submission outcomes, keyed by feedback entry ID.
///
/// Persisted as JSON (`{"entries": {...}}`) next to the feedback document;
/// the ledger is what makes re-running a submission idempotent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SubmissionLedger {
    /// Submission records by feedback entry ID.
    pub entries: BTreeMap<String, SubmissionRecord>,
}

impl SubmissionLedger {
    /// Load the ledger at `path`. A missing file is an empty ledger;
    /// any other read or parse failure is [`FeedbackError::Io`] (or the
    /// serde equivalent) at exit code 1.
    pub fn load(path: &Path) -> Result<Self, FeedbackError> {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(err) if err.kind() == ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(err) => return Err(FeedbackError::Io(err)),
        };
        let value: serde_json::Value = serde_json::from_str(&text)?;
        Self::from_value(&value)
    }

    /// Write the ledger to `path` as JSON, replacing any existing file.
    ///
    /// The write is atomic: the JSON goes to a `.tmp` sibling file first and
    /// is then renamed over `path`, so a crash mid-save can never leave a
    /// truncated ledger behind. On any failure the temp file is removed
    /// (best effort) and the error surfaces as [`FeedbackError::Io`].
    pub fn save(&self, path: &Path) -> Result<(), FeedbackError> {
        let text = serde_json::to_string_pretty(&self.to_value())?;
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".tmp");
        let tmp = Path::new(&tmp);
        if let Err(err) = std::fs::write(tmp, text).and_then(|()| std::fs::rename(tmp, path)) {
            let _ = std::fs::remove_file(tmp);
            return Err(FeedbackError::Io(err));
        }
        Ok(())
    }

    fn to_value(&self) -> serde_json::Value {
        let entries: serde_json::Map<String, serde_json::Value> = self
            .entries
            .iter()
            .map(|(id, record)| {
                (
                    id.clone(),
                    serde_json::json!({
                        "id": record.id,
                        "status": record.status.as_str(),
                        "github_id": record.github_id,
                        "html_url": record.html_url,
                        "error": record.error,
                        "updated_at": record.updated_at,
                        "repository_id": record.repository_id,
                        "pull_request_number": record.pull_request_number,
                        "head_sha": record.head_sha,
                        "fingerprint": record.fingerprint,
                    }),
                )
            })
            .collect();
        serde_json::json!({ "entries": entries })
    }

    fn from_value(value: &serde_json::Value) -> Result<Self, FeedbackError> {
        fn malformed(reason: &'static str) -> FeedbackError {
            FeedbackError::Io(std::io::Error::new(ErrorKind::InvalidData, reason))
        }
        let object = value
            .as_object()
            .ok_or_else(|| malformed("submission ledger is not a JSON object"))?;
        let Some(raw_entries) = object.get("entries") else {
            return Ok(Self::default());
        };
        let raw_entries = raw_entries
            .as_object()
            .ok_or_else(|| malformed("submission ledger `entries` is not an object"))?;
        let mut entries = BTreeMap::new();
        for (key, raw) in raw_entries {
            let record = raw
                .as_object()
                .ok_or_else(|| malformed("submission record is not an object"))?;
            let text = |field: &str| -> Result<Option<String>, FeedbackError> {
                match record.get(field) {
                    None | Some(serde_json::Value::Null) => Ok(None),
                    Some(serde_json::Value::String(text)) => Ok(Some(text.clone())),
                    Some(_) => Err(malformed("submission record field has the wrong type")),
                }
            };
            let status_raw = text("status")?
                .ok_or_else(|| malformed("submission record is missing `status`"))?;
            let status = SubmissionStatus::from_str(&status_raw)
                .ok_or_else(|| malformed("submission record has an unknown `status`"))?;
            let unsigned = |field: &str| -> Result<Option<u64>, FeedbackError> {
                match record.get(field) {
                    None | Some(serde_json::Value::Null) => Ok(None),
                    Some(serde_json::Value::Number(number)) => {
                        Ok(Some(number.as_u64().ok_or_else(|| {
                            malformed("submission record field is not an unsigned integer")
                        })?))
                    }
                    Some(_) => Err(malformed("submission record field has the wrong type")),
                }
            };
            entries.insert(
                key.clone(),
                SubmissionRecord {
                    id: text("id")?.unwrap_or_else(|| key.clone()),
                    status,
                    github_id: unsigned("github_id")?,
                    html_url: text("html_url")?,
                    error: text("error")?,
                    updated_at: text("updated_at")?.unwrap_or_default(),
                    repository_id: unsigned("repository_id")?,
                    pull_request_number: unsigned("pull_request_number")?,
                    head_sha: text("head_sha")?,
                    fingerprint: text("fingerprint")?,
                },
            );
        }
        Ok(Self { entries })
    }
}

/// HTML-comment marker stamped into a posted comment body so a later run
/// can reconcile an uncertain submission by searching for the entry ID.
#[must_use]
pub fn marker_for(id: &str) -> String {
    format!("<!-- openfox-feedback:{id} -->")
}

/// `v1:` FNV-1a 64-bit fingerprint of `entry`, as `v1:` followed by 16
/// lowercase hex characters.
///
/// The hash input is an explicit canonical string: the values below,
/// in this fixed order, joined by `\u{1f}` separators — `id`,
/// kind-as-serde-string, `target.file_path`,
/// `target.finding_id.unwrap_or("")`, side as `"LEFT"`/`"RIGHT"`/`""`,
/// `start_line`, `end_line`, `body`, `created_at`,
/// `selected_text.unwrap_or("")`, `anchor_path.unwrap_or("")`, and
/// `element_selector.unwrap_or("")`. Building the string manually keeps
/// the fingerprint independent of JSON key order and of serialization
/// failure paths; this function is infallible.
#[must_use]
pub fn entry_fingerprint(entry: &FeedbackEntry) -> String {
    let side = match entry.target.side {
        Some(DiffSide::Left) => "LEFT",
        Some(DiffSide::Right) => "RIGHT",
        None => "",
    };
    let start_line = entry.target.start_line.to_string();
    let end_line = entry.target.end_line.to_string();
    let canonical = [
        entry.id.as_str(),
        kind_str(entry.kind),
        entry.target.file_path.as_str(),
        entry.target.finding_id.as_deref().unwrap_or(""),
        side,
        start_line.as_str(),
        end_line.as_str(),
        entry.body.as_str(),
        entry.created_at.as_str(),
        entry.selected_text.as_deref().unwrap_or(""),
        entry.anchor_path.as_deref().unwrap_or(""),
        entry.element_selector.as_deref().unwrap_or(""),
    ]
    .join("\u{1f}");
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in canonical.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("v1:{hash:016x}")
}

fn kind_str(kind: FeedbackKind) -> &'static str {
    match kind {
        FeedbackKind::GeneralComment => "general_comment",
        FeedbackKind::FindingComment => "finding_comment",
        FeedbackKind::TextAnnotation => "text_annotation",
        FeedbackKind::ElementAnnotation => "element_annotation",
        FeedbackKind::RequestClarification => "request_clarification",
        FeedbackKind::DismissFinding => "dismiss_finding",
        FeedbackKind::LineComment => "line_comment",
    }
}

/// Build a validated Feedback IR document from captured entries.
///
/// The document identity is copied from `expected` (the current generation),
/// the assembled JSON is proven through `openfox_schema::Feedback::parse`
/// (closed kinds, path/line validation), and the stale cross-checks run
/// before returning. Entries are consumed; callers keep IDs/bodies as-is.
pub fn export_feedback(
    entries: Vec<FeedbackEntry>,
    expected: &ExpectedGeneration,
) -> Result<Feedback, FeedbackError> {
    let document = Feedback {
        schema_version: FEEDBACK_SCHEMA_VERSION.to_owned(),
        review_id: expected.review_id.clone(),
        repository_id: expected.repository_id,
        pull_request_number: expected.pull_request_number,
        head_sha: expected.head_sha.clone(),
        base_sha: None,
        feedback: entries,
    };
    let json = serde_json::to_string(&document)?;
    let parsed = Feedback::parse(&json)?;
    validate_feedback(&parsed, expected)?;
    Ok(parsed)
}

/// Validate a parsed document against the expected current generation.
///
/// Schema invariants run first (exit-4 class via [`FeedbackError::Schema`]);
/// a `review_id`/`head_sha`/repository/PR mismatch against `expected` is
/// [`FeedbackError::StaleFeedback`] (exit-8 class). Unknown kinds cannot
/// occur here: they are rejected by serde during `Feedback::parse`.
pub fn validate_feedback(
    feedback: &Feedback,
    expected: &ExpectedGeneration,
) -> Result<(), FeedbackError> {
    feedback.validate()?;
    stale_check("review_id", &expected.review_id, &feedback.review_id)?;
    stale_check("head_sha", &expected.head_sha, &feedback.head_sha)?;
    stale_check(
        "repository_id",
        &expected.repository_id.to_string(),
        &feedback.repository_id.to_string(),
    )?;
    stale_check(
        "pull_request_number",
        &expected.pull_request_number.to_string(),
        &feedback.pull_request_number.to_string(),
    )?;
    Ok(())
}

fn stale_check(field: &'static str, expected: &str, found: &str) -> Result<(), FeedbackError> {
    if expected == found {
        Ok(())
    } else {
        Err(FeedbackError::StaleFeedback {
            field,
            expected: expected.to_owned(),
            found: found.to_owned(),
        })
    }
}

/// Re-import stored Feedback JSON into the grouped display model.
///
/// Stored (exported) JSON is by definition submitted, so every entry is
/// marked `submitted = true`. The source text and any caller-held
/// `Review`/`Feedback` values are never mutated.
pub fn reimport(
    json: &str,
    expected: &ExpectedGeneration,
) -> Result<ImportedFeedback, FeedbackError> {
    reimport_with_state(json, expected, true)
}

/// Like [`reimport`], but stamps every entry with the caller's submitted
/// flag — pass `false` for drafts reconstructed from browser state that
/// has not been exported yet (the §11.3 unsubmitted state).
pub fn reimport_with_state(
    json: &str,
    expected: &ExpectedGeneration,
    submitted: bool,
) -> Result<ImportedFeedback, FeedbackError> {
    let feedback = Feedback::parse(json)?;
    validate_feedback(&feedback, expected)?;

    let mut by_file: BTreeMap<String, Vec<ImportedEntry>> = BTreeMap::new();
    for entry in &feedback.feedback {
        by_file
            .entry(entry.target.file_path.clone())
            .or_default()
            .push(ImportedEntry {
                id: entry.id.clone(),
                kind: entry.kind,
                target: entry.target.clone(),
                body: entry.body.clone(),
                created_at: entry.created_at.clone(),
                submitted,
            });
    }
    let groups = by_file
        .into_iter()
        .map(|(file_path, entries)| FeedbackGroup { file_path, entries })
        .collect();

    Ok(ImportedFeedback {
        review_id: feedback.review_id,
        head_sha: feedback.head_sha,
        repository_id: feedback.repository_id,
        pull_request_number: feedback.pull_request_number,
        groups,
    })
}
