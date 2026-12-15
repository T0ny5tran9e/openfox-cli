//! Post-validation of untrusted model output against the snapshot
//! (spec §10 security spine: the LLM never chooses repo/PR/SHA/URL).
//!
//! `openfox_schema::Review::parse` proves the document is a well-formed
//! Review IR; [`validate_against_snapshot`] proves it is the review
//! for *this* diff: exact SHAs and caller-supplied identity,
//! chapters covering every changed file, and every finding pinned
//! to a real file and real hunk lines for its side. Any failure is
//! a `SchemaClass` rejection and no IR is emitted.

use std::collections::{BTreeMap, BTreeSet};

use openfox_diff::DiffSnapshot;
use openfox_schema::{DiffSide, Review};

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
pub fn validate_against_snapshot(
    review: &Review,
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
    require_non_empty("summary.prologue", &review.summary.prologue)?;
    require_non_empty("summary.risk_context", &review.summary.risk_context)?;

    validate_files_inventory(review, snapshot)?;
    let by_path = snapshot_files_by_path(snapshot);
    validate_chapters(review, snapshot, &by_path)?;
    validate_findings(review, &by_path)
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

fn validate_chapters(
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
    for chapter in &review.chapters {
        require_non_empty("chapter.id", &chapter.id)?;
        require_non_empty("chapter.title", &chapter.title)?;
        for path in &chapter.file_paths {
            if !by_path.contains_key(path.as_str()) {
                return Err(reject(format!(
                    "chapter {:?} references file {:?} absent from the diff",
                    chapter.id, path
                )));
            }
            covered.insert(path.as_str());
        }
        for finding_id in &chapter.finding_ids {
            if !finding_ids.contains(finding_id.as_str()) {
                return Err(reject(format!(
                    "chapter {:?} references unknown finding {:?}",
                    chapter.id, finding_id
                )));
            }
        }
    }
    for file in &snapshot.files {
        if !covered.contains(file.path.as_str()) {
            return Err(reject(format!(
                "changed file {:?} is not covered by any chapter",
                file.path
            )));
        }
    }
    Ok(())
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
