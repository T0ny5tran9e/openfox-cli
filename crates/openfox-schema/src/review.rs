//! Versioned Review IR (spec §8.1) and its validation.

use std::collections::BTreeSet;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::SchemaError;
use crate::validate::{
    validate_line_range, validate_non_empty, validate_repo_relative_path, validate_version,
};

/// The schema version this build writes and accepts natively.
pub const SCHEMA_VERSION: &str = "4";

/// Previous schema versions, accepted only through migration in
/// [`Review::parse`].
const V3_SCHEMA_VERSION: &str = "3";
const V2_SCHEMA_VERSION: &str = "2";
const V1_SCHEMA_VERSION: &str = "1";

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
    pub segments: Vec<Segment>,
    pub files: Vec<FileEntry>,
    pub findings: Vec<Finding>,
    /// Quality-tier outcome. Absent in v1/v2 documents (migrations re-emit
    /// as v4); defaults to a full report with no warnings.
    #[serde(default)]
    pub quality: QualityReport,
    /// Deterministic blast radius of the change, stamped by the pipeline —
    /// never the model (v4; absent in v1–v3 documents, which default to
    /// `None` through migration).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blast_radius: Option<BlastRadius>,
    /// Deterministic effort estimate, stamped by the pre-LLM estimator
    /// (v4; absent in v1–v3 documents).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<ReviewEffort>,
    /// Cross-repository conflict report (foreign evidence). Lives outside
    /// `validate_against_snapshot` — foreign paths must never enter IR
    /// `files[]` (ADR-0032 trust boundary). v4 additive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cross_repo: Option<CrossRepoReport>,
}

/// Quality-tier outcome of a review: `full` when every quality floor was
/// satisfied, `degraded` when the review is usable but warnings were emitted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QualityReport {
    pub status: QualityStatus,
    #[serde(default)]
    pub warnings: Vec<String>,
}

impl Default for QualityReport {
    fn default() -> Self {
        Self {
            status: QualityStatus::Full,
            warnings: Vec::new(),
        }
    }
}

/// Whether a review satisfied every quality floor (`full`) or only the hard
/// tier, with warnings (`degraded`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum QualityStatus {
    #[default]
    Full,
    Degraded,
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
    pub prologue: Prologue,
    pub risk_context: String,
    /// Linked-spec coverage rows the review asserted (v4; empty in v1–v3
    /// documents, which default through migration). One row per extracted
    /// criterion — never named "coverage" alone downstream.
    #[serde(default)]
    pub requirement_coverage: Vec<RequirementCoverage>,
}

/// One linked-spec criterion and whether the review found it covered.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RequirementCoverage {
    pub criterion: String,
    pub status: RequirementStatus,
    #[serde(default)]
    pub evidence: Vec<String>,
}

/// How well a review covered one linked-spec criterion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum RequirementStatus {
    Satisfied,
    Missing,
    Unclear,
}

/// Structured prologue: why the change was made, what it does, the key
/// changes, where reviewers should focus, and how complex the change is.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Prologue {
    #[serde(default)]
    pub motivation: Option<String>,
    #[serde(default)]
    pub root_cause: Option<String>,
    #[serde(default)]
    pub outcome: Option<String>,
    #[serde(default)]
    pub diagram: Option<String>,
    #[serde(default)]
    pub key_changes: Vec<PrologueKeyChange>,
    #[serde(default)]
    pub focus_areas: Vec<FocusArea>,
    #[serde(default)]
    pub complexity: Option<Complexity>,
}

/// One headline change called out in the prologue.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PrologueKeyChange {
    pub summary: String,
    pub description: String,
}

/// A place where reviewers should concentrate attention.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FocusArea {
    #[serde(rename = "type")]
    pub r#type: FocusAreaType,
    pub severity: FocusAreaSeverity,
    pub title: String,
    pub description: String,
    #[serde(default)]
    pub locations: Vec<String>,
}

/// The kind of attention a focus area calls for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum FocusAreaType {
    Security,
    BreakingChange,
    ComplexityRisk,
    DataIntegrity,
    UnfamiliarApproach,
    Architecture,
    Performance,
    MissingTestCoverage,
}

/// How much attention a focus area demands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FocusAreaSeverity {
    Critical,
    High,
    Medium,
    Info,
}

/// Model-authored complexity assessment of the whole change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Complexity {
    pub level: ComplexityLevel,
    pub reasoning: String,
}

/// How complex the reviewed change is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ComplexityLevel {
    Low,
    Medium,
    High,
    VeryHigh,
}

/// A named, ordered, risk-rated part of a review: groups the hunks that
/// realize one coherent intent and carries its summary, risk reasons,
/// reviewer questions, and findings. Every non-ignored hunk belongs to
/// exactly one segment; mechanical remainder hunks belong to the
/// supporting segment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Segment {
    pub id: String,
    pub title: String,
    pub summary: String,
    pub file_paths: Vec<String>,
    #[serde(default)]
    pub hunk_refs: Vec<HunkRef>,
    #[serde(default)]
    pub key_changes: Vec<KeyChange>,
    #[serde(default)]
    pub risk: Option<RiskLevel>,
    #[serde(default)]
    pub risk_reasons: Vec<String>,
    pub finding_ids: Vec<String>,
    #[serde(default)]
    pub clearance_note: Option<String>,
}

/// A reference to one diff hunk, machine-validated against the diff snapshot
/// by the review pipeline: `old_start` is the hunk's starting line in the
/// prior revision (0 for an added file; renamed-with-hunks files keep
/// their real old_start).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HunkRef {
    pub file_path: String,
    pub old_start: u64,
}

/// One key change in a segment, phrased as something for the reviewer to
/// judge, with the lines that carry it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyChange {
    pub content: String,
    #[serde(default)]
    pub line_refs: Vec<LineRef>,
}

/// A line range within one file that a key change attaches to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LineRef {
    pub file_path: String,
    pub side: LineRefSide,
    pub start_line: u64,
    pub end_line: u64,
}

/// The side of the diff a [`LineRef`] range refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum LineRefSide {
    Additions,
    Deletions,
}

/// Consequence-if-missed risk of a segment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum RiskLevel {
    Low,
    Medium,
    High,
}

impl RiskLevel {
    /// Map a v1 free-form segment `risk` string onto the closed v2 enum.
    /// Unknown values are a schema error: guessing a level would silently
    /// misrepresent the v1 document.
    pub(crate) fn from_v1(raw: &str) -> Result<Self, SchemaError> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "low" => Ok(Self::Low),
            "medium" => Ok(Self::Medium),
            "high" => Ok(Self::High),
            other => Err(SchemaError::MalformedJson(format!(
                "unknown v1 segment risk {other:?}; expected \"low\", \"medium\", or \"high\""
            ))),
        }
    }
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
    /// What the finding is about (v4; defaults to `other` when a v1–v3
    /// document never asserted it). `incompatibility` is the cross-repo
    /// conflict category.
    #[serde(default)]
    pub category: FindingCategory,
    /// Proposed remediation text (v4; absent unless authored). Validated
    /// against the finding's hunk by the pipeline, never applied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub suggestion: Option<String>,
    /// Canonical cross-run identity of this finding (v4; pipeline-stamped,
    /// never model-authored): 12 hex chars of
    /// `sha256(file|line|normalised_body)` via [`finding_fingerprint`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fingerprint: Option<String>,
    /// Which surface produced the finding (v4; defaults to `llm`).
    #[serde(default)]
    pub source: FindingSource,
}

/// What a finding is about. The closed v4 category set; unknown spellings
/// fail closed rather than being coerced.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FindingCategory {
    Bug,
    Security,
    Performance,
    Maintainability,
    Test,
    Style,
    Documentation,
    RequirementGap,
    ScopeDrift,
    Incompatibility,
    #[default]
    Other,
}

/// Which surface produced a finding: the model (`llm`), a linter (`lint`),
/// a SAST tool (`sast`), or the deterministic code graph (`graph`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum FindingSource {
    #[default]
    Llm,
    Lint,
    Sast,
    Graph,
}

/// Deterministic blast radius of the whole change: how far a defect here
/// can travel. Stamped by the pipeline, never by the model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BlastRadius {
    pub level: BlastRadiusLevel,
    /// Contributing factors, in the estimator's own words.
    #[serde(default)]
    pub reasons: Vec<String>,
}

/// Blast-radius band: `small` (contained), `medium` (reachable), `large`
/// (wide fan-out or sensitive paths).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum BlastRadiusLevel {
    Small,
    Medium,
    Large,
}

/// Pre-LLM effort estimate for the run: which generation path will be
/// used and what it is expected to cost. Stamped by the estimator.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ReviewEffort {
    pub mode: EffortMode,
    /// Expected provider calls for this run.
    pub estimated_calls: u64,
    /// Expected total tokens for this run.
    pub estimated_tokens: u64,
}

/// Review effort mode: `auto` picks by blast/churn, `fast` is single-shot,
/// `balanced` is the segmented path, `deep` is research-preview rounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum EffortMode {
    Auto,
    Fast,
    Balanced,
    Deep,
}

/// Cross-repository conflict evidence for the primary PR. Foreign evidence
/// only: never validated against the primary snapshot and never posted to
/// sibling repos (ADR-0032).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CrossRepoReport {
    /// Repositories checked (owner/name).
    #[serde(default)]
    pub repos_checked: Vec<String>,
    /// Confirmed conflicts (primary-anchored findings/evidence).
    #[serde(default)]
    pub conflicts: Vec<CrossRepoConflict>,
    /// Non-fatal warnings (403/timeout/parse). Failures warn-and-continue.
    #[serde(default)]
    pub warnings: Vec<String>,
}

/// One cross-repo incompatibility evidenced against a sibling default branch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CrossRepoConflict {
    /// Sibling repository (owner/name).
    pub repo: String,
    /// Exported symbol name that changed incompatibly.
    pub symbol: String,
    /// Primary PR file path where the symbol is defined/changed.
    pub primary_path: String,
    /// Human-readable foreign evidence (sibling path/reference). Data only.
    pub evidence: String,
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

/// The ONE canonical finding-fingerprint recipe shared by every source
/// (`llm`, `lint`, `sast`, `graph`): 12 hex characters of
/// `sha256(file|line|normalised_body)`, where the body is
/// whitespace-collapsed, lowercased, and truncated to 80 characters
/// (PR-Agent `inline_comment_dedup.py`).
///
/// Lint/SARIF findings synthesise `body` as `rule_id + snippet` and apply
/// this same recipe, so a twin posted by two sources deduplicates.
#[must_use]
pub fn finding_fingerprint(file_path: &str, line: u64, body: &str) -> String {
    let normalised = body.split_whitespace().collect::<Vec<_>>().join(" ");
    let normalised: String = normalised.to_lowercase().chars().take(80).collect();
    let key = format!("{file_path}|{line}|{normalised}");
    let digest = openfox_core::ids::sha256_hex(key.as_bytes());
    digest[..12].to_owned()
}

impl Review {
    /// Parse and validate a Review IR document. Native v4 documents parse
    /// directly; v3 documents are migrated by re-stamping the version (v4
    /// is additive, so every new field defaults); v2 documents are
    /// migrated by renaming the segment and clearance fields and the
    /// focus-area enum values, then chained through the v3 migration; v1
    /// documents are migrated (prologue string becomes `prologue.outcome`,
    /// segment `risk` strings become [`RiskLevel`], new fields default).
    /// All migrations re-emit as v4. Any other major version is rejected.
    /// Any failure is exit-code-4 class.
    pub fn parse(input: &str) -> Result<Self, SchemaError> {
        #[derive(Deserialize)]
        struct VersionPeek {
            schema_version: String,
        }
        let peek: VersionPeek = serde_json::from_str(input).map_err(SchemaError::from_serde)?;
        match peek.schema_version.as_str() {
            SCHEMA_VERSION => {
                if let Some(err) = Self::nested_summary_hint(input) {
                    return Err(err);
                }
                let review: Self = serde_json::from_str(input).map_err(SchemaError::from_serde)?;
                review.validate()?;
                Ok(review)
            }
            V3_SCHEMA_VERSION => Self::migrate_v3(input),
            V2_SCHEMA_VERSION => Self::migrate_v2(input),
            V1_SCHEMA_VERSION => Self::migrate_v1(input),
            found => Err(SchemaError::UnsupportedVersion {
                found: found.to_owned(),
                expected: SCHEMA_VERSION.to_owned(),
            }),
        }
    }

    /// Shape hint for the common authoring mistake of nesting
    /// `segments`/`files`/`findings`/`quality` inside `summary`.
    /// Returns `None` for non-object or already-top-level documents so
    /// downstream errors stay accurate. Checked in both version arms
    /// after dispatch, so unsupported versions still report as such.
    fn nested_summary_hint(input: &str) -> Option<SchemaError> {
        let value: serde_json::Value = serde_json::from_str(input).ok()?;
        if value.get("segments").is_some() {
            return None;
        }
        let summary = value.get("summary")?.as_object()?;
        ["segments", "files", "findings", "quality"]
            .iter()
            .any(|key| summary.contains_key(*key))
            .then(|| {
                SchemaError::MalformedJson(
                    "segments/files/findings/quality nested inside `summary`; move them to the top level"
                        .to_owned(),
                )
            })
    }

    /// Migrate a v3 document to v4. v4 is strictly additive over v3 —
    /// `blast_radius`, `effort`, `requirement_coverage`, and the four
    /// finding fields all carry serde defaults — so migration re-stamps
    /// the version and re-parses through the native arm, giving the
    /// migrated document exactly the validation a natively authored v4
    /// document receives.
    fn migrate_v3(input: &str) -> Result<Self, SchemaError> {
        let mut value: serde_json::Value =
            serde_json::from_str(input).map_err(SchemaError::from_serde)?;
        if let Some(object) = value.as_object_mut() {
            object.insert(
                "schema_version".to_owned(),
                serde_json::Value::String(SCHEMA_VERSION.to_owned()),
            );
        }
        let text = serde_json::to_string(&value).map_err(SchemaError::from_serde)?;
        Self::parse(&text)
    }

    /// Migrate a v2 document to v4 by renaming the v2 field/enum spellings
    /// (`chapters`→`segments`, `checked_clear`→`clearance_note`, and the
    /// three renamed focus-area types), re-stamping as v3, then chaining
    /// through [`Self::migrate_v3`].
    fn migrate_v2(input: &str) -> Result<Self, SchemaError> {
        fn rename(value: &mut serde_json::Value) {
            match value {
                serde_json::Value::Object(map) => {
                    if let Some(segments) = map.remove("chapters") {
                        map.insert("segments".to_owned(), segments);
                    }
                    if let Some(clearance) = map.remove("checked_clear") {
                        map.insert("clearance_note".to_owned(), clearance);
                    }
                    for slot in map.values_mut() {
                        rename(slot);
                    }
                }
                serde_json::Value::Array(items) => {
                    for item in items {
                        rename(item);
                    }
                }
                serde_json::Value::String(text) => {
                    let renamed = match text.as_str() {
                        "new-pattern" => "unfamiliar-approach",
                        "testing-gap" => "missing-test-coverage",
                        "high-complexity" => "complexity-risk",
                        _ => return,
                    };
                    *text = renamed.to_owned();
                }
                _ => {}
            }
        }
        let mut value: serde_json::Value =
            serde_json::from_str(input).map_err(SchemaError::from_serde)?;
        rename(&mut value);
        if let Some(object) = value.as_object_mut() {
            object.insert(
                "schema_version".to_owned(),
                serde_json::Value::String(V3_SCHEMA_VERSION.to_owned()),
            );
        }
        let text = serde_json::to_string(&value).map_err(SchemaError::from_serde)?;
        Self::parse(&text)
    }

    /// Migrate a v1 document to the current version. The v1 prologue prose
    /// is preserved as `prologue.outcome`; motivation, root cause, and
    /// diagram stay absent because a v1 document never asserted them. The
    /// migrated struct is built directly at [`SCHEMA_VERSION`] (v3→v4 is a
    /// pure re-stamp, so there is nothing extra for the chain to transform).
    fn migrate_v1(input: &str) -> Result<Self, SchemaError> {
        if let Some(err) = Self::nested_summary_hint(input) {
            return Err(err);
        }
        let v1: ReviewV1 = serde_json::from_str(input).map_err(SchemaError::from_serde)?;
        debug_assert_eq!(v1.schema_version, V1_SCHEMA_VERSION);
        let mut segments = Vec::with_capacity(v1.segments.len());
        for segment in v1.segments {
            let risk = match &segment.risk {
                Some(raw) => Some(RiskLevel::from_v1(raw)?),
                None => None,
            };
            segments.push(Segment {
                id: segment.id,
                title: segment.title,
                summary: segment.summary,
                file_paths: segment.file_paths,
                hunk_refs: Vec::new(),
                key_changes: Vec::new(),
                risk,
                risk_reasons: Vec::new(),
                finding_ids: segment.finding_ids,
                clearance_note: None,
            });
        }
        let review = Self {
            schema_version: SCHEMA_VERSION.to_owned(),
            review_id: v1.review_id,
            repository: v1.repository,
            pull_request: v1.pull_request,
            base_sha: v1.base_sha,
            head_sha: v1.head_sha,
            generated_at: v1.generated_at,
            summary: Summary {
                title: v1.summary.title,
                prologue: Prologue {
                    outcome: Some(v1.summary.prologue),
                    ..Prologue::default()
                },
                risk_context: v1.summary.risk_context,
                requirement_coverage: Vec::new(),
            },
            segments,
            files: v1.files,
            findings: v1.findings,
            quality: QualityReport {
                status: QualityStatus::Degraded,
                warnings: vec!["migrated from schema v1; quality not assessed".to_owned()],
            },
            blast_radius: None,
            effort: None,
            cross_repo: None,
        };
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
        for segment in &self.segments {
            for path in &segment.file_paths {
                validate_repo_relative_path(path)?;
            }
            for hunk_ref in &segment.hunk_refs {
                validate_repo_relative_path(&hunk_ref.file_path)?;
            }
            for key_change in &segment.key_changes {
                for line_ref in &key_change.line_refs {
                    validate_repo_relative_path(&line_ref.file_path)?;
                    validate_line_range(
                        &line_ref.file_path,
                        line_ref.start_line,
                        line_ref.end_line,
                    )?;
                }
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

/// The v1 document shape, used only to migrate v1 input in [`Review::parse`].
/// Field-for-field the v1 structs: prologue was a plain string and segment
/// `risk` was a free-form string.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ReviewV1 {
    schema_version: String,
    review_id: String,
    repository: Repository,
    pull_request: PullRequest,
    base_sha: String,
    head_sha: String,
    generated_at: String,
    summary: SummaryV1,
    segments: Vec<SegmentV1>,
    files: Vec<FileEntry>,
    findings: Vec<Finding>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SummaryV1 {
    title: String,
    prologue: String,
    risk_context: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SegmentV1 {
    id: String,
    title: String,
    summary: String,
    file_paths: Vec<String>,
    #[serde(default)]
    risk: Option<String>,
    finding_ids: Vec<String>,
}
