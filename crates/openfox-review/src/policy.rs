//! Deterministic post-validation review policy (plan Todo 6 / ADR-0035).
//!
//! Pure functions only: no LLM calls, no I/O, no mutation of IR
//! quality/coverage/floor gates. Policy is applied AFTER
//! `validate_against_snapshot` has accepted the review.

use std::path::{Path, PathBuf};

use openfox_agent::config_file::{IgnoreSection, ReviewProfile, ReviewSection};
use openfox_schema::{Finding, Review, Severity};

use crate::error::ReviewError;
use crate::orchestration::{OrchestrationInput, ReviewOutcome};
use openfox_diff::DiffSnapshot;

/// Max extra-instructions size (bytes/chars as UTF-8 boundary safe by char count).
pub const MAX_EXTRA_INSTRUCTIONS_CHARS: usize = 4000;
/// Max per-directory config files discovered.
pub const MAX_PER_DIRECTORY_CONFIGS: usize = 20;
/// Default max inline findings.
pub const DEFAULT_MAX_FINDINGS: usize = 6;

/// Normalized confidence on the config scale (0..=10).
/// Contract (single): IR confidence is 0.0..=1.0; config min_confidence is 0..=10.
/// Comparison uses `confidence * 10.0` (rounded half-up via standard f64 round, then clamped).
#[must_use]
pub fn confidence_to_config_scale(confidence_0_1: f64) -> u8 {
    if !confidence_0_1.is_finite() {
        return 0;
    }
    let scaled = (confidence_0_1 * 10.0).round();
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let n = scaled.clamp(0.0, 10.0) as u8;
    n
}

fn severity_rank(severity: Severity) -> u8 {
    match severity {
        Severity::Critical => 3,
        Severity::Warning => 2,
        Severity::Info => 1,
    }
}

fn min_severity_rank(min: Severity) -> u8 {
    severity_rank(min)
}

/// Display band after profile mapping. Internal IR severity is never changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayBand {
    Critical,
    Warning,
    Info,
}

impl DisplayBand {
    #[must_use]
    pub fn from_severity(severity: Severity) -> Self {
        match severity {
            Severity::Critical => Self::Critical,
            Severity::Warning => Self::Warning,
            Severity::Info => Self::Info,
        }
    }
    #[must_use]
    pub fn rank(self) -> u8 {
        match self {
            Self::Critical => 3,
            Self::Warning => 2,
            Self::Info => 1,
        }
    }
}

/// Why a finding was dropped (deterministic).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropReason {
    BelowMinSeverity,
    BelowMinConfidence,
    ProfileQuiet,
    OverMaxFindings,
}

/// Routing decision for one finding.
#[derive(Debug, Clone, PartialEq)]
pub struct RoutedFinding {
    pub finding: Finding,
    pub display_band: DisplayBand,
    pub confidence_0_10: u8,
    pub inline: bool,
    pub drop_reason: Option<DropReason>,
}

/// Result of deterministic routing.
#[derive(Debug, Clone, PartialEq)]
pub struct RouteReport {
    /// All findings in routed order (kept then dropped), each annotated.
    pub findings: Vec<RoutedFinding>,
    /// Findings to show inline (ordered, capped).
    pub inline: Vec<Finding>,
    /// Findings kept but moved to summary-only (over max_findings).
    pub summary_only: Vec<Finding>,
    /// Findings dropped by policy.
    pub dropped: Vec<Finding>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewPolicy {
    pub min_severity: Severity,
    pub min_confidence: u8, // 0..=10
    pub max_findings: usize,
    pub profile: ReviewProfile,
}

impl Default for ReviewPolicy {
    fn default() -> Self {
        Self {
            min_severity: Severity::Warning,
            min_confidence: 0,
            max_findings: DEFAULT_MAX_FINDINGS,
            profile: ReviewProfile::Chill,
        }
    }
}

impl From<&ReviewSection> for ReviewPolicy {
    fn from(section: &ReviewSection) -> Self {
        Self {
            min_severity: section.min_severity,
            min_confidence: section.min_confidence.min(10),
            max_findings: section.max_findings as usize,
            profile: section.profile,
        }
    }
}

/// Apply deterministic routing. Internal finding severity/evidence is unchanged.
#[must_use]
pub fn route_findings(findings: &[Finding], policy: &ReviewPolicy) -> RouteReport {
    let mut annotated: Vec<RoutedFinding> = Vec::new();
    for finding in findings {
        let confidence_0_10 = confidence_to_config_scale(finding.confidence);
        let band = DisplayBand::from_severity(finding.severity);
        let mut drop = None;
        if severity_rank(finding.severity) < min_severity_rank(policy.min_severity) {
            drop = Some(DropReason::BelowMinSeverity);
        } else if confidence_0_10 < policy.min_confidence {
            drop = Some(DropReason::BelowMinConfidence);
        } else if policy.profile == ReviewProfile::Quiet {
            // Quiet profile mapping (display-band policy): hide info; hide warning below 8.
            match finding.severity {
                Severity::Info => drop = Some(DropReason::ProfileQuiet),
                Severity::Warning if confidence_0_10 < 8 => drop = Some(DropReason::ProfileQuiet),
                _ => {}
            }
        }
        annotated.push(RoutedFinding {
            finding: finding.clone(),
            display_band: band,
            confidence_0_10,
            inline: false,
            drop_reason: drop,
        });
    }

    // Order kept findings by severity band then confidence desc, stable by original index via sort.
    let mut kept_indices: Vec<usize> = annotated
        .iter()
        .enumerate()
        .filter(|(_, r)| r.drop_reason.is_none())
        .map(|(i, _)| i)
        .collect();
    kept_indices.sort_by(|&a, &b| {
        let ra = &annotated[a];
        let rb = &annotated[b];
        rb.display_band
            .rank()
            .cmp(&ra.display_band.rank())
            .then(rb.confidence_0_10.cmp(&ra.confidence_0_10))
            .then(a.cmp(&b))
    });

    let mut inline = Vec::new();
    let mut summary_only = Vec::new();
    for (pos, idx) in kept_indices.iter().copied().enumerate() {
        if pos < policy.max_findings {
            annotated[idx].inline = true;
            inline.push(annotated[idx].finding.clone());
        } else {
            annotated[idx].drop_reason = Some(DropReason::OverMaxFindings);
            summary_only.push(annotated[idx].finding.clone());
        }
    }

    let dropped = annotated
        .iter()
        .filter(|r| {
            matches!(
                r.drop_reason,
                Some(
                    DropReason::BelowMinSeverity
                        | DropReason::BelowMinConfidence
                        | DropReason::ProfileQuiet
                )
            )
        })
        .map(|r| r.finding.clone())
        .collect();

    RouteReport {
        findings: annotated,
        inline,
        summary_only,
        dropped,
    }
}

/// PR metadata evaluated against `[ignore]` rules (data, never instructions).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PrMetadata {
    pub title: String,
    pub source_branch: String,
    pub target_branch: String,
    pub labels: Vec<String>,
    pub author: String,
    pub repository: String, // e.g. "owner/name"
}

/// Which ignore rule matched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IgnoreMatch {
    pub rule: String,
    pub pattern: String,
    pub value: String,
}

impl std::fmt::Display for IgnoreMatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "ignored by [ignore].{} regex {:?} matching {:?}",
            self.rule, self.pattern, self.value
        )
    }
}

fn compile_regex(pattern: &str) -> Result<regex::Regex, ReviewError> {
    regex::Regex::new(pattern)
        .map_err(|e| ReviewError::schema_class(format!("invalid [ignore] regex {pattern:?}: {e}")))
}

fn matches_any(patterns: &[String], value: &str) -> Result<Option<String>, ReviewError> {
    for pattern in patterns {
        let re = compile_regex(pattern)?;
        if re.is_match(value) {
            return Ok(Some(pattern.clone()));
        }
    }
    Ok(None)
}

fn matches_any_in_list(
    patterns: &[String],
    values: &[String],
) -> Result<Option<(String, String)>, ReviewError> {
    for pattern in patterns {
        let re = compile_regex(pattern)?;
        for value in values {
            if re.is_match(value) {
                return Ok(Some((pattern.clone(), value.clone())));
            }
        }
    }
    Ok(None)
}

/// Evaluate PR-level ignore rules. Returns the first matching rule, or None.
/// Evaluated before any LLM call.
pub fn should_ignore_pr(
    meta: &PrMetadata,
    ignore: &IgnoreSection,
) -> Result<Option<IgnoreMatch>, ReviewError> {
    if let Some(pattern) = matches_any(&ignore.pr_title, &meta.title)? {
        return Ok(Some(IgnoreMatch {
            rule: "pr_title".into(),
            pattern,
            value: meta.title.clone(),
        }));
    }
    if let Some(pattern) = matches_any(&ignore.pr_source_branches, &meta.source_branch)? {
        return Ok(Some(IgnoreMatch {
            rule: "pr_source_branches".into(),
            pattern,
            value: meta.source_branch.clone(),
        }));
    }
    if let Some(pattern) = matches_any(&ignore.pr_target_branches, &meta.target_branch)? {
        return Ok(Some(IgnoreMatch {
            rule: "pr_target_branches".into(),
            pattern,
            value: meta.target_branch.clone(),
        }));
    }
    if let Some((pattern, value)) = matches_any_in_list(&ignore.pr_labels, &meta.labels)? {
        return Ok(Some(IgnoreMatch {
            rule: "pr_labels".into(),
            pattern,
            value,
        }));
    }
    if let Some(pattern) = matches_any(&ignore.authors, &meta.author)? {
        return Ok(Some(IgnoreMatch {
            rule: "authors".into(),
            pattern,
            value: meta.author.clone(),
        }));
    }
    if let Some(pattern) = matches_any(&ignore.repositories, &meta.repository)? {
        return Ok(Some(IgnoreMatch {
            rule: "repositories".into(),
            pattern,
            value: meta.repository.clone(),
        }));
    }
    // include_labels: when non-empty, ignore unless at least one label matches any include pattern.
    if !ignore.include_labels.is_empty() {
        let mut included = false;
        for pattern in &ignore.include_labels {
            let re = compile_regex(pattern)?;
            if meta.labels.iter().any(|l| re.is_match(l)) {
                included = true;
                break;
            }
        }
        if !included {
            return Ok(Some(IgnoreMatch {
                rule: "include_labels".into(),
                pattern: ignore.include_labels.join("|"),
                value: if meta.labels.is_empty() {
                    "<no labels>".into()
                } else {
                    meta.labels.join(",")
                },
            }));
        }
    }
    Ok(None)
}

/// Build a deterministic empty review outcome for an ignored PR.
/// Matches the existing empty-diff path shape (no provider call, Complete).
pub fn ignored_review_outcome(
    input: &OrchestrationInput,
    snapshot: &DiffSnapshot,
    matched: &IgnoreMatch,
) -> Result<ReviewOutcome, ReviewError> {
    // Reuse existing validation expectations by mirroring orchestration's identity rules.
    if input.generated_at.trim().is_empty()
        || input.repository_owner.trim().is_empty()
        || input.repository_name.trim().is_empty()
        || input.pull_request_url.trim().is_empty()
    {
        return Err(ReviewError::schema_class(
            "input field must not be empty".to_owned(),
        ));
    }
    let generation = match input.generation {
        Some(g) if g > 0 => g,
        _ => 1,
    };
    let review_id = crate::compute_review_id(
        input.repository_id,
        input.pull_request_number,
        &snapshot.base_sha,
        &snapshot.head_sha,
        generation,
        "none",
        &input.model_id,
    );
    let reason = matched.to_string();
    let review = Review {
        schema_version: openfox_schema::SCHEMA_VERSION.to_owned(),
        review_id: review_id.clone(),
        repository: openfox_schema::Repository {
            owner: input.repository_owner.clone(),
            name: input.repository_name.clone(),
            id: input.repository_id,
        },
        pull_request: openfox_schema::PullRequest {
            number: input.pull_request_number,
            url: input.pull_request_url.clone(),
        },
        base_sha: snapshot.base_sha.clone(),
        head_sha: snapshot.head_sha.clone(),
        generated_at: input.generated_at.clone(),
        summary: openfox_schema::Summary {
            title: "Review skipped by ignore rule".to_owned(),
            prologue: openfox_schema::Prologue {
                outcome: Some(reason.clone()),
                ..openfox_schema::Prologue::default()
            },
            risk_context: reason,
            requirement_coverage: Vec::new(),
        },
        segments: Vec::new(),
        files: Vec::new(),
        findings: Vec::new(),
        quality: openfox_schema::QualityReport::default(),
        blast_radius: None,
        effort: None,
        cross_repo: None,
    };
    let state = crate::ReviewerState {
        review_id,
        repository_id: input.repository_id,
        pull_request_number: input.pull_request_number,
        base_sha: snapshot.base_sha.clone(),
        head_sha: snapshot.head_sha.clone(),
        generation,
        status: crate::ReviewStatus::Complete,
        created_at: input.generated_at.clone(),
        updated_at: input.generated_at.clone(),
    };
    Ok(ReviewOutcome {
        review,
        state,
        snapshot: snapshot.clone(),
        provider_response: None,
    })
}

/// Cap extra instructions to MAX_EXTRA_INSTRUCTIONS_CHARS (UTF-8 char boundary safe).
#[must_use]
pub fn cap_extra_instructions(text: &str) -> &str {
    if text.chars().count() <= MAX_EXTRA_INSTRUCTIONS_CHARS {
        return text;
    }
    // find byte index of the char boundary
    for (count, (idx, _)) in text.char_indices().enumerate() {
        if count == MAX_EXTRA_INSTRUCTIONS_CHARS {
            return &text[..idx];
        }
    }
    text
}

/// Read repo-root `.openfoxinstructions` if present. Returns capped content.
pub fn read_repo_extra_instructions(repo_root: &Path) -> Option<String> {
    let path = repo_root.join(".openfoxinstructions");
    let text = std::fs::read_to_string(path).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(cap_extra_instructions(trimmed).to_owned())
}

/// Resolve effective extra instructions: config value wins, else repo-root file.
/// Result is capped to 4000 chars.
#[must_use]
pub fn resolve_extra_instructions(
    config_extra: Option<&str>,
    repo_root_file: Option<&str>,
) -> Option<String> {
    let raw = config_extra
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| repo_root_file.map(str::trim).filter(|s| !s.is_empty()))?;
    Some(cap_extra_instructions(raw).to_owned())
}

/// Result of per-directory config discovery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerDirectoryConfigDiscovery {
    /// Config paths in deepest-first order (closest to changed file first).
    pub paths: Vec<PathBuf>,
    /// True when discovery stopped because MAX_PER_DIRECTORY_CONFIGS was reached.
    pub capped: bool,
}

/// Discover per-directory `.openfox/config.toml` files by walking up from each changed file.
/// - Walk up from the changed file's directory toward repo_root (inclusive).
/// - Collect unique config paths.
/// - Deepest-first (more path components = deeper).
/// - Capped at MAX_PER_DIRECTORY_CONFIGS (21st+ ignored) with `capped=true`.
pub fn discover_per_directory_configs(
    repo_root: &Path,
    changed_file_paths: &[String],
) -> PerDirectoryConfigDiscovery {
    let mut found: Vec<PathBuf> = Vec::new();
    let mut seen: std::collections::BTreeSet<PathBuf> = std::collections::BTreeSet::new();
    let mut capped = false;
    let repo_root_canon = repo_root
        .canonicalize()
        .unwrap_or_else(|_| repo_root.to_path_buf());
    'outer: for changed in changed_file_paths {
        let mut dir = {
            let p = repo_root_canon.join(changed);
            p.parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| repo_root_canon.clone())
        };
        loop {
            let candidate = dir.join(".openfox").join("config.toml");
            if candidate.is_file() && !seen.contains(&candidate) {
                if found.len() >= MAX_PER_DIRECTORY_CONFIGS {
                    capped = true;
                    break 'outer;
                }
                seen.insert(candidate.clone());
                found.push(candidate);
            }
            if dir == repo_root_canon {
                break;
            }
            if !dir.pop() {
                break;
            }
            if !dir.starts_with(&repo_root_canon) {
                break;
            }
        }
    }
    found.sort_by(|a, b| {
        let da = a.components().count();
        let db = b.components().count();
        db.cmp(&da).then(a.cmp(b))
    });
    PerDirectoryConfigDiscovery {
        paths: found,
        capped,
    }
}
