//! Post-validation of untrusted model output against the snapshot
//! (spec §10 security spine: the LLM never chooses repo/PR/SHA/URL).
//!
//! `openfox_schema::Review::parse` proves the document is a well-formed
//! Review IR; [`validate_against_snapshot`] proves it is the review
//! for *this* diff: exact SHAs and caller-supplied identity,
//! segments covering every changed file, and every finding pinned
//! to a real file and real hunk lines for its side. Hard-tier
//! failures are `SchemaClass` rejections with no IR emitted; the
//! quality tier only downgrades `review.quality` to `degraded`.

use std::collections::{BTreeMap, BTreeSet};

use openfox_diff::{DiffSnapshot, FileStatus, segment_floor_exempt};
use openfox_schema::{
    DiffSide, LineRefSide, QualityReport, QualityStatus, Review, finding_fingerprint,
};

use crate::error::ReviewError;

/// Caller-supplied values the model output must match exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExpectedIdentity<'a> {
    /// Deterministic review ID computed by the pipeline.
    pub review_id: &'a str,
    /// Caller-supplied generation timestamp string.
    pub generated_at: &'a str,
    /// Repository owner (caller-supplied).
    pub repository_owner: &'a str,
    /// Repository name (caller-supplied).
    pub repository_name: &'a str,
    /// Immutable repository ID (caller-supplied).
    pub repository_id: u64,
    /// Pull-request number (caller-supplied).
    pub pull_request_number: u64,
    /// Pull-request URL (caller-supplied).
    pub pull_request_url: &'a str,
}

fn reject(reason: String) -> ReviewError {
    ReviewError::schema_class(reason)
}

fn require_non_empty(field: &str, value: &str) -> Result<(), ReviewError> {
    if value.trim().is_empty() {
        return Err(reject(format!("{field} must not be empty")));
    }
    Ok(())
}

/// Validate `review` against the acquired `snapshot` and the
/// caller-supplied `expected` identity. The caller must already
/// have run `Review::parse` (schema class); this layer adds the
/// diff-side and identity checks the schema cannot express.
///
/// Two tiers (plan D2): the hard tier (identity, inventory, segment
/// file coverage, dangling `hunk_refs`, finding locations) fails
/// closed with `SchemaClass` and no IR is emitted. The quality tier
/// never fails: it overwrites the model-supplied `review.quality`
/// with the computed outcome (`full`, or `degraded` + warnings).
///
/// Trust boundary (ADR-0032, plan Todo 16): this validator binds the IR to the
/// primary PR snapshot only. Cross-repo / foreign-sibling evidence MUST live in
/// `Review.cross_repo` + `Review.blast_radius.reasons` and MUST NOT add foreign
/// paths to IR `files[]` or findings anchored outside the primary snapshot.
pub fn validate_against_snapshot(
    review: &mut Review,
    snapshot: &DiffSnapshot,
    expected: &ExpectedIdentity<'_>,
) -> Result<(), ReviewError> {
    if review.base_sha != snapshot.base_sha {
        return Err(reject(format!(
            "base_sha mismatch: model output {:?} != snapshot {:?}",
            review.base_sha, snapshot.base_sha
        )));
    }
    if review.head_sha != snapshot.head_sha {
        return Err(reject(format!(
            "head_sha mismatch: model output {:?} != snapshot {:?}",
            review.head_sha, snapshot.head_sha
        )));
    }
    if review.review_id != expected.review_id {
        return Err(reject(format!(
            "review_id mismatch: model output {:?} != pipeline {:?}",
            review.review_id, expected.review_id
        )));
    }
    if review.generated_at != expected.generated_at {
        return Err(reject(format!(
            "generated_at mismatch: model output {:?} != caller {:?}",
            review.generated_at, expected.generated_at
        )));
    }
    if review.repository.owner != expected.repository_owner
        || review.repository.name != expected.repository_name
        || review.repository.id != expected.repository_id
    {
        return Err(reject(
            "repository identity mismatch: model output does not match caller-supplied repository"
                .to_owned(),
        ));
    }
    if review.pull_request.number != expected.pull_request_number
        || review.pull_request.url != expected.pull_request_url
    {
        return Err(reject(
            "pull_request identity mismatch: model output does not match caller-supplied pull request"
                .to_owned(),
        ));
    }

    require_non_empty("summary.title", &review.summary.title)?;
    require_non_empty(
        "summary.prologue.outcome",
        review.summary.prologue.outcome.as_deref().unwrap_or(""),
    )?;
    require_non_empty("summary.risk_context", &review.summary.risk_context)?;

    validate_files_inventory(review, snapshot)?;
    let by_path = snapshot_files_by_path(snapshot);
    validate_segments(review, snapshot, &by_path)?;
    validate_findings(review, &by_path)?;
    let dropped_suggestions = sanitize_suggestions(review, snapshot);
    validate_coverage(review, snapshot)?;
    // Pipeline-owned identity: stamp the ONE canonical fingerprint recipe
    // over every finding (overwrites any model-authored value). This is the
    // single choke point every production path funnels through, so LLM,
    // segmented, deep-merged, deterministic, and SARIF-merged findings all
    // carry the identical dedup identity (see `compare::stamp_fingerprints`).
    for finding in &mut review.findings {
        finding.fingerprint = Some(finding_fingerprint(
            &finding.file_path,
            finding.start_line,
            &finding.body,
        ));
    }
    review.quality = compute_quality(review, snapshot, &by_path);
    if dropped_suggestions > 0 {
        review.quality.warnings.push(format!(
            "dropped {dropped_suggestions} invalid suggestion(s) (outside hunk or irrelevant)"
        ));
        review.quality.status = openfox_schema::QualityStatus::Degraded;
    }
    Ok(())
}

/// Whether a key change counts toward the D1 floor: non-blank content
/// and at least one `line_ref` resolving into a real snapshot hunk for
/// its side (the same containment rule findings are validated with).
fn key_change_counts(
    key_change: &openfox_schema::KeyChange,
    by_path: &BTreeMap<&str, &openfox_diff::ChangedFile>,
) -> bool {
    if key_change.content.trim().is_empty() {
        return false;
    }
    key_change.line_refs.iter().any(|line_ref| {
        let Some(file) = by_path.get(line_ref.file_path.as_str()) else {
            return false;
        };
        let in_side = |line: u64| -> bool {
            let Ok(line) = u32::try_from(line) else {
                return false;
            };
            match line_ref.side {
                LineRefSide::Additions => file.hunks.iter().any(|hunk| hunk.contains_new(line)),
                LineRefSide::Deletions => file.hunks.iter().any(|hunk| hunk.contains_old(line)),
            }
        };
        in_side(line_ref.start_line) && in_side(line_ref.end_line)
    })
}

/// Quality tier (plan D1/D12): compute `full`/`degraded` + warnings.
/// Never fails; the pipeline overwrites any model-supplied quality.
fn compute_quality(
    review: &Review,
    _snapshot: &DiffSnapshot,
    by_path: &BTreeMap<&str, &openfox_diff::ChangedFile>,
) -> QualityReport {
    let mut warnings: Vec<String> = Vec::new();
    for segment in &review.segments {
        let mut churn: u64 = 0;
        let mut file_count: u64 = 0;
        let mut seen_paths: BTreeSet<&str> = BTreeSet::new();
        for path in &segment.file_paths {
            if !seen_paths.insert(path.as_str()) {
                continue;
            }
            if let Some(file) = by_path.get(path.as_str())
                && !file.ignored
            {
                churn += u64::from(file.additions) + u64::from(file.deletions);
                file_count += 1;
            }
        }
        // Substantive definition mirrors the Mode A floor in
        // `openfox-cli/src/show_cmd.rs` (`run_show`): keep both in sync.
        // `clearance_note` is an optional note only and earns no floor credit.
        // Docs-only segments are exempt via the shared
        // `segment_floor_exempt` predicate in `openfox-diff` (keep in
        // sync with `floor_warnings` in `show_cmd.rs`).
        let substantive = churn >= 20 || file_count >= 3;
        let has_finding = !segment.finding_ids.is_empty();
        let has_key_change = segment
            .key_changes
            .iter()
            .any(|key_change| key_change_counts(key_change, by_path));
        if substantive
            && !has_finding
            && !has_key_change
            && !segment_floor_exempt(segment.file_paths.iter().map(String::as_str), by_path)
        {
            warnings.push(format!(
                "segment {:?} is substantive ({} lines changed across {} files) but has no \
                 linked findings or key changes",
                segment.id, churn, file_count
            ));
        }
    }
    if review.findings.is_empty()
        && review.segments.iter().any(|segment| {
            !segment_floor_exempt(segment.file_paths.iter().map(String::as_str), by_path)
        })
        && review.segments.iter().all(|segment| {
            !segment
                .key_changes
                .iter()
                .any(|key_change| key_change_counts(key_change, by_path))
        })
    {
        warnings.push("review has no findings and no segment key changes".to_owned());
    }
    if warnings.is_empty() {
        QualityReport::default()
    } else {
        QualityReport {
            status: QualityStatus::Degraded,
            warnings,
        }
    }
}

fn snapshot_files_by_path(snapshot: &DiffSnapshot) -> BTreeMap<&str, &openfox_diff::ChangedFile> {
    snapshot
        .files
        .iter()
        .map(|file| (file.path.as_str(), file))
        .collect()
}

fn validate_files_inventory(review: &Review, snapshot: &DiffSnapshot) -> Result<(), ReviewError> {
    let mut inventoried: BTreeSet<&str> = BTreeSet::new();
    for entry in &review.files {
        if !inventoried.insert(entry.path.as_str()) {
            return Err(reject(format!(
                "duplicate files inventory entry for {:?}",
                entry.path
            )));
        }
    }
    if inventoried.len() != snapshot.files.len() {
        return Err(reject(format!(
            "files inventory has {} entries but the diff changed {} files",
            inventoried.len(),
            snapshot.files.len()
        )));
    }
    for file in &snapshot.files {
        let entry = review
            .files
            .iter()
            .find(|entry| entry.path == file.path)
            .ok_or_else(|| {
                reject(format!(
                    "files inventory missing changed file {:?}",
                    file.path
                ))
            })?;
        if entry.status != file.status.as_str()
            || entry.additions != u64::from(file.additions)
            || entry.deletions != u64::from(file.deletions)
        {
            return Err(reject(format!(
                "files inventory entry for {:?} does not match the diff (status/additions/deletions)",
                file.path
            )));
        }
    }
    Ok(())
}

fn validate_segments(
    review: &Review,
    snapshot: &DiffSnapshot,
    by_path: &BTreeMap<&str, &openfox_diff::ChangedFile>,
) -> Result<(), ReviewError> {
    let finding_ids: BTreeSet<&str> = review
        .findings
        .iter()
        .map(|finding| finding.id.as_str())
        .collect();
    let mut covered: BTreeSet<&str> = BTreeSet::new();
    for segment in &review.segments {
        require_non_empty("segment.id", &segment.id)?;
        require_non_empty("segment.title", &segment.title)?;
        for path in &segment.file_paths {
            if !by_path.contains_key(path.as_str()) {
                return Err(reject(format!(
                    "segment {:?} references file {:?} absent from the diff",
                    segment.id, path
                )));
            }
            covered.insert(path.as_str());
        }
        for hunk_ref in &segment.hunk_refs {
            if !segment
                .file_paths
                .iter()
                .any(|path| path == &hunk_ref.file_path)
            {
                return Err(reject(format!(
                    "segment {:?} has dangling hunk_ref for file {:?} not in the segment's file_paths",
                    segment.id, hunk_ref.file_path
                )));
            }
            let file = by_path.get(hunk_ref.file_path.as_str()).ok_or_else(|| {
                reject(format!(
                    "segment {:?} has dangling hunk_ref for file {:?} absent from the diff",
                    segment.id, hunk_ref.file_path
                ))
            })?;
            let has_hunk = file
                .hunks
                .iter()
                .any(|hunk| u64::from(hunk.old_start) == hunk_ref.old_start);
            let zero_allowed =
                has_hunk || matches!(file.status, FileStatus::Added | FileStatus::Renamed);
            let matches_hunk = if hunk_ref.old_start == 0 {
                zero_allowed
            } else {
                has_hunk
            };
            if !matches_hunk {
                return Err(reject(format!(
                    "segment {:?} has dangling hunk_ref for {:?} old_start {} matching no hunk \
                     in the diff",
                    segment.id, hunk_ref.file_path, hunk_ref.old_start
                )));
            }
        }
        for finding_id in &segment.finding_ids {
            if !finding_ids.contains(finding_id.as_str()) {
                return Err(reject(format!(
                    "segment {:?} references unknown finding {:?}",
                    segment.id, finding_id
                )));
            }
        }
    }
    for file in &snapshot.files {
        if !covered.contains(file.path.as_str()) {
            return Err(reject(format!(
                "changed file {:?} is not covered by any segment",
                file.path
            )));
        }
    }
    Ok(())
}

/// Hard hunk-coverage gate (`show` semantics): every non-ignored
/// snapshot hunk must be referenced by exactly one segment `hunk_refs`
/// entry. Missing, extra, or duplicate references reject the whole
/// review with no IR emitted.
fn validate_coverage(review: &Review, snapshot: &DiffSnapshot) -> Result<(), ReviewError> {
    let mut expected: BTreeSet<(String, u64)> = BTreeSet::new();
    for file in &snapshot.files {
        if file.ignored {
            continue;
        }
        for hunk in &file.hunks {
            expected.insert((file.path.clone(), u64::from(hunk.old_start)));
        }
    }
    let mut counts: BTreeMap<(String, u64), usize> = BTreeMap::new();
    for segment in &review.segments {
        for hunk_ref in &segment.hunk_refs {
            *counts
                .entry((hunk_ref.file_path.clone(), hunk_ref.old_start))
                .or_default() += 1;
        }
    }
    let missing: Vec<&(String, u64)> = expected
        .iter()
        .filter(|key| !counts.contains_key(*key))
        .collect();
    let mut extra: Vec<&(String, u64)> = Vec::new();
    let mut duplicates: Vec<&(String, u64)> = Vec::new();
    for (key, count) in &counts {
        if !expected.contains(key) {
            extra.push(key);
        }
        if *count > 1 {
            duplicates.push(key);
        }
    }
    if missing.is_empty() && extra.is_empty() && duplicates.is_empty() {
        return Ok(());
    }
    let mut msg = String::from("Hunk coverage validation failed.");
    let fmt_bucket = |head: &str, tail: &str, bucket: &[&(String, u64)], msg: &mut String| {
        if !bucket.is_empty() {
            msg.push_str(&format!("\n{head} ({}){tail}:", bucket.len()));
            for (path, old_start) in bucket {
                msg.push_str(&format!("\n  filePath: \"{path}\", oldStart: {old_start}"));
            }
        }
    };
    fmt_bucket(
        "Missing hunks",
        " \u{2014} not assigned to any segment",
        &missing,
        &mut msg,
    );
    fmt_bucket(
        "Extra hunks",
        " \u{2014} not found in the diff",
        &extra,
        &mut msg,
    );
    fmt_bucket(
        "Duplicate hunks",
        " \u{2014} assigned to multiple segments",
        &duplicates,
        &mut msg,
    );
    Err(reject(msg))
}

/// Drop invalid/irrelevant suggestions from findings (sanitize-by-drop).
///
/// A suggestion is dropped when:
/// - it is blank
/// - it is a unified-diff but its `@@` ranges fall outside the finding's file hunks
/// - it is irrelevant to the changed file content (token relevance gate)
///
/// Returns the number of suggestions dropped. The finding itself is kept.
pub fn sanitize_suggestions(review: &mut Review, snapshot: &DiffSnapshot) -> usize {
    let by_path = snapshot_files_by_path(snapshot);
    let mut dropped = 0usize;
    for finding in &mut review.findings {
        let Some(suggestion) = finding.suggestion.as_deref() else {
            continue;
        };
        let Some(file) = by_path.get(finding.file_path.as_str()) else {
            // file validity is enforced elsewhere; drop suggestion defensively.
            finding.suggestion = None;
            dropped += 1;
            continue;
        };
        let inside =
            crate::suggestion::suggestion_inside_hunk(suggestion, &file.hunks, finding.side);
        let haystack = file_hunk_haystack(file);
        let relevant = crate::suggestion::suggestion_looks_relevant(suggestion, &haystack);
        if !inside || !relevant {
            finding.suggestion = None;
            dropped += 1;
        }
    }
    dropped
}

fn file_hunk_haystack(file: &openfox_diff::ChangedFile) -> String {
    let mut out = String::new();
    for hunk in &file.hunks {
        for line in &hunk.lines {
            out.push_str(&line.content);
            out.push('\n');
        }
    }
    out
}

fn validate_findings(
    review: &Review,
    by_path: &BTreeMap<&str, &openfox_diff::ChangedFile>,
) -> Result<(), ReviewError> {
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for finding in &review.findings {
        if !seen.insert(finding.id.as_str()) {
            return Err(reject(format!("duplicate finding id {:?}", finding.id)));
        }
        require_non_empty("finding.title", &finding.title)?;
        require_non_empty("finding.body", &finding.body)?;
        if !finding.confidence.is_finite() || !(0.0..=1.0).contains(&finding.confidence) {
            return Err(reject(format!(
                "finding {:?} confidence {:?} is outside 0.0..=1.0",
                finding.id, finding.confidence
            )));
        }
        let file = by_path.get(finding.file_path.as_str()).ok_or_else(|| {
            reject(format!(
                "finding {:?} references file {:?} absent from the diff",
                finding.id, finding.file_path
            ))
        })?;
        if file.binary {
            return Err(reject(format!(
                "finding {:?} targets binary file {:?}",
                finding.id, finding.file_path
            )));
        }
        let (start, end) = (finding.start_line, finding.end_line);
        let in_side = |line: u64| -> Result<bool, ReviewError> {
            let line = u32::try_from(line).map_err(|_| {
                reject(format!(
                    "finding {:?} line {line} exceeds u32 range",
                    finding.id
                ))
            })?;
            Ok(match finding.side {
                DiffSide::Right => file.hunks.iter().any(|hunk| hunk.contains_new(line)),
                DiffSide::Left => file.hunks.iter().any(|hunk| hunk.contains_old(line)),
            })
        };
        if !in_side(start)? || !in_side(end)? {
            return Err(reject(format!(
                "finding {:?} line range {}..={} is outside the {:?} hunks of {:?}",
                finding.id, start, end, finding.side, finding.file_path
            )));
        }
    }
    Ok(())
}
