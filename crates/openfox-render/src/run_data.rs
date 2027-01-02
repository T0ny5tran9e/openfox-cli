//! Run-data transform: Review IR (+ optional diff snapshot) -> the single
//! JSON document the canonical template renders from (`#run-data`).
//!
//! Shape (consumed by the `assets/themev*.html` templates):
//! `{run:{id,repoName,repoFull,totals}, repoName, prologue:{why,rootCause,
//! what,diagram,diagramSource,keyChanges,focusAreas,complexity},
//! segments:[{number,id,title,summary,mermaid,diagramSource,riskLevel,
//! riskReasons,additions,deletions,files,segmentHtml,clearanceNote,
//! keyChanges:[{content,lineRefs}]}], files:[{path,status,previousPath,
//! binary,additions,deletions,patchIndex,patch,renderedHtml}],
//! findings:[{id,severity,title,body,filePath,startLine,endLine,confidence,
//! evidence}], review:{threads:[]}, viewerState:{segmentIds,keyChangeIds,
//! filePaths}, ir:<raw Review IR>}`.
//!
//! `viewerState` is echoed for the serve API; in the static template
//! segment/file marks are ephemeral and key-change checks restore from
//! localStorage (`ofx:checks:`).
//!
//! With a diff snapshot, `files` comes from the snapshot (patch text and
//! Pierre-style rendered HTML generated per file); segment addition /
//! deletion totals sum the snapshot files they contain. Without one,
//! `files` falls back to the IR file inventory with empty patches.
//!
//! `segments[].mermaid` is the first ```mermaid fenced block extracted
//! from the segment summary (the summary itself is emitted unchanged);
//! `diagramSource` is always `null` from this producer — the template renders
//! mermaid source client-side; its pre-rendered-SVG branches only engage for
//! externally supplied run-data. `segments[].segmentHtml` carries one
//! `{path,renderedHtml}` per segment file in hunk-ref first-appearance
//! order: with per-file contents, non-segment hunks are applied to the
//! old content, the intermediate is diffed against the new content; without contents, the snapshot file is filtered to the
//! segment's hunks (whole-file when the segment has no hunk ref for it).

use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};

use openfox_diff::{ChangedFile, DiffLine, DiffSnapshot, Hunk, LineKind};
use openfox_schema::{Review, Segment};
use serde::Serialize;
use serde_json::{Value, json};
use similar::{DiffTag, TextDiff};

use crate::diff_html;
use crate::{FileContents, RenderViewerState};

fn ser<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap_or(Value::Null)
}

/// Extract the first ```mermaid fenced block from `summary`.
///
/// The opening line's trimmed form starts with ```` ```mermaid ````
/// followed by end-of-line or whitespace (an info string); the block
/// runs to the next line whose trimmed form is only backticks, or to
/// the end of the summary when unclosed. Returns the inner lines
/// joined with `\n` (no trailing newline), or `None` when there is no
/// fence or the fenced content is blank.
pub(crate) fn extract_mermaid(summary: &str) -> Option<String> {
    let mut lines = summary.lines();
    while let Some(line) = lines.next() {
        let trimmed = line.trim_start();
        let Some(rest) = trimmed.strip_prefix("```mermaid") else {
            continue;
        };
        if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
            continue;
        }
        let mut body: Vec<&str> = Vec::new();
        for inner in lines.by_ref() {
            let inner_trimmed = inner.trim_start();
            if inner_trimmed.starts_with("```") && inner_trimmed.trim_matches('`').trim().is_empty()
            {
                break;
            }
            body.push(inner);
        }
        let text = body.join("\n");
        return if text.trim().is_empty() {
            None
        } else {
            Some(text)
        };
    }
    None
}

/// Segment hunk-ref old-starts for one path.
fn segment_old_starts(segment: &Segment, path: &str) -> HashSet<u64> {
    segment
        .hunk_refs
        .iter()
        .filter(|reference| reference.file_path == path)
        .map(|reference| reference.old_start)
        .collect()
}

/// Apply `file`'s non-segment hunks to `old` content bottom-up
/// (descending `old_start`), splicing at `old_start - 1` (or
/// `old_start` when `old_count == 0`); `+` and context lines are kept,
/// `-` lines dropped. Segment hunks are excluded so the result is the
/// base against which only this segment's changes remain.
fn reconstruct_intermediate(
    old: &str,
    file: &ChangedFile,
    segment_starts: &HashSet<u64>,
) -> Vec<String> {
    let mut lines: Vec<String> = old.lines().map(ToOwned::to_owned).collect();
    let mut hunks: Vec<&Hunk> = file
        .hunks
        .iter()
        .filter(|hunk| !segment_starts.contains(&u64::from(hunk.old_start)))
        .collect();
    hunks.sort_by_key(|hunk| Reverse(hunk.old_start));
    for hunk in hunks {
        let replacement: Vec<String> = hunk
            .lines
            .iter()
            .filter(|line| line.kind != LineKind::Delete)
            .map(|line| line.content.clone())
            .collect();
        let start = if hunk.old_count == 0 {
            usize::try_from(hunk.old_start).unwrap_or(usize::MAX)
        } else {
            usize::try_from(hunk.old_start)
                .unwrap_or(usize::MAX)
                .saturating_sub(1)
        };
        let start = start.min(lines.len());
        let end = start
            .saturating_add(usize::try_from(hunk.old_count).unwrap_or(usize::MAX))
            .min(lines.len());
        lines.splice(start..end, replacement);
    }
    lines
}

fn strip_line_end(line: &str) -> &str {
    let without_lf = line.strip_suffix('\n').unwrap_or(line);
    without_lf.strip_suffix('\r').unwrap_or(without_lf)
}

/// Diff two texts into hunks (whole file as one group via a huge
/// context window) ready for [`diff_html::rendered_html`].
fn hunks_from_texts(old: &str, new: &str) -> Vec<Hunk> {
    let diff = TextDiff::from_lines(old, new);
    let old_lines = diff.old_slices();
    let new_lines = diff.new_slices();
    let mut hunks = Vec::new();
    for group in diff.grouped_ops(usize::MAX / 2) {
        let Some(first) = group.first() else {
            continue;
        };
        let old_start0 = first.old_range().start;
        let new_start0 = first.new_range().start;
        let mut lines: Vec<DiffLine> = Vec::new();
        let (mut old_count, mut new_count) = (0usize, 0usize);
        for op in &group {
            let old_range = op.old_range();
            let new_range = op.new_range();
            old_count += old_range.len();
            new_count += new_range.len();
            match op.tag() {
                DiffTag::Equal => {
                    for (old_index, new_index) in old_range.zip(new_range) {
                        lines.push(DiffLine {
                            kind: LineKind::Context,
                            content: strip_line_end(old_lines[old_index]).to_owned(),
                            old_line: numbered(old_index),
                            new_line: numbered(new_index),
                            no_newline_at_eof: false,
                        });
                    }
                }
                DiffTag::Delete | DiffTag::Replace => {
                    for old_index in old_range {
                        lines.push(DiffLine {
                            kind: LineKind::Delete,
                            content: strip_line_end(old_lines[old_index]).to_owned(),
                            old_line: numbered(old_index),
                            new_line: None,
                            no_newline_at_eof: false,
                        });
                    }
                    if op.tag() == DiffTag::Replace {
                        for new_index in new_range {
                            lines.push(DiffLine {
                                kind: LineKind::Add,
                                content: strip_line_end(new_lines[new_index]).to_owned(),
                                old_line: None,
                                new_line: numbered(new_index),
                                no_newline_at_eof: false,
                            });
                        }
                    }
                }
                DiffTag::Insert => {
                    for new_index in new_range {
                        lines.push(DiffLine {
                            kind: LineKind::Add,
                            content: strip_line_end(new_lines[new_index]).to_owned(),
                            old_line: None,
                            new_line: numbered(new_index),
                            no_newline_at_eof: false,
                        });
                    }
                }
            }
        }
        if lines.is_empty() {
            continue;
        }
        hunks.push(Hunk {
            old_start: header_start(old_start0, old_count),
            old_count: as_u32(old_count),
            new_start: header_start(new_start0, new_count),
            new_count: as_u32(new_count),
            lines,
        });
    }
    hunks
}

fn numbered(index0: usize) -> Option<u32> {
    Some(as_u32(index0 + 1))
}

fn header_start(start0: usize, count: usize) -> u32 {
    as_u32(if count > 0 { start0 + 1 } else { start0 })
}

fn as_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// Rendered HTML for one segment file view: intermediate reconstruction
/// when contents are available for a hunk-referenced path, otherwise
/// the snapshot file filtered to the segment's hunks (whole file when
/// the segment carries no hunk ref for the path).
fn file_view_html(
    path: &str,
    segment: &Segment,
    snapshot: Option<&DiffSnapshot>,
    contents: Option<&BTreeMap<String, FileContents>>,
) -> String {
    let Some(snapshot) = snapshot else {
        return String::new();
    };
    let Some(file) = snapshot.files.iter().find(|file| file.path == path) else {
        return String::new();
    };
    if file.binary || file.hunks.is_empty() {
        return String::new();
    }
    let starts = segment_old_starts(segment, path);
    if !starts.is_empty()
        && let Some(entry) = contents.and_then(|contents| contents.get(path))
    {
        let old_text = entry.old.as_deref().unwrap_or("");
        let new_text = entry.new.as_deref().unwrap_or("");
        let intermediate = reconstruct_intermediate(old_text, file, &starts);
        let mut intermediate_text = String::new();
        for line in &intermediate {
            intermediate_text.push_str(line);
            intermediate_text.push('\n');
        }
        let mut temp = file.clone();
        temp.hunks = hunks_from_texts(&intermediate_text, new_text);
        return diff_html::rendered_html(&temp);
    }
    if starts.is_empty() {
        return diff_html::rendered_html(file);
    }
    let mut temp = file.clone();
    temp.hunks
        .retain(|hunk| starts.contains(&u64::from(hunk.old_start)));
    diff_html::rendered_html(&temp)
}

/// `segments[].segmentHtml`: hunk-ref files in first-appearance order,
/// then any remaining segment files; empty without a snapshot.
fn file_views(
    segment: &Segment,
    diff: Option<&DiffSnapshot>,
    contents: Option<&BTreeMap<String, FileContents>>,
) -> Vec<Value> {
    if diff.is_none() {
        return Vec::new();
    }
    let mut seen: HashSet<&str> = HashSet::new();
    let mut paths: Vec<&str> = Vec::new();
    for reference in &segment.hunk_refs {
        if seen.insert(reference.file_path.as_str()) {
            paths.push(reference.file_path.as_str());
        }
    }
    for path in &segment.file_paths {
        if seen.insert(path.as_str()) {
            paths.push(path.as_str());
        }
    }
    paths
        .iter()
        .map(|path| {
            json!({
                "path": path,
                "renderedHtml": file_view_html(path, segment, diff, contents),
            })
        })
        .collect()
}

fn files_json(review: &Review, diff: Option<&DiffSnapshot>) -> Vec<Value> {
    match diff {
        Some(snapshot) => snapshot
            .files
            .iter()
            .enumerate()
            .map(|(index, file)| {
                json!({
                    "path": file.path,
                    "status": file.status.as_str(),
                    "previousPath": file.previous_path,
                    "binary": file.binary,
                    "additions": file.additions,
                    "deletions": file.deletions,
                    "patchIndex": index,
                    "patch": diff_html::patch_text(file),
                    "renderedHtml": diff_html::rendered_html(file),
                })
            })
            .collect(),
        None => review
            .files
            .iter()
            .enumerate()
            .map(|(index, file)| {
                json!({
                    "path": file.path,
                    "status": file.status,
                    "previousPath": Value::Null,
                    "binary": false,
                    "additions": file.additions,
                    "deletions": file.deletions,
                    "patchIndex": index,
                    "patch": "",
                    "renderedHtml": "",
                })
            })
            .collect(),
    }
}

/// Build the run-data document for `review`, the optional diff
/// snapshot, optional per-file contents, and optional view state.
pub(crate) fn build(
    review: &Review,
    diff: Option<&DiffSnapshot>,
    contents: Option<&BTreeMap<String, FileContents>>,
    viewer_state: Option<&RenderViewerState>,
) -> Result<Value, serde_json::Error> {
    let files = files_json(review, diff);
    let mut totals_by_path: HashMap<&str, (u64, u64)> = HashMap::new();
    let (mut total_additions, mut total_deletions) = (0u64, 0u64);
    for file in &files {
        let additions = file["additions"].as_u64().unwrap_or(0);
        let deletions = file["deletions"].as_u64().unwrap_or(0);
        total_additions += additions;
        total_deletions += deletions;
        if let Some(path) = file["path"].as_str() {
            totals_by_path.insert(path, (additions, deletions));
        }
    }

    let prologue = &review.summary.prologue;
    let segments: Vec<Value> = review
        .segments
        .iter()
        .enumerate()
        .map(|(index, segment)| {
            let (additions, deletions) =
                segment.file_paths.iter().fold((0u64, 0u64), |acc, path| {
                    let (a, d) = totals_by_path.get(path.as_str()).copied().unwrap_or((0, 0));
                    (acc.0 + a, acc.1 + d)
                });
            json!({
                "number": index + 1,
                "id": segment.id,
                "title": segment.title,
                "summary": segment.summary,
                "mermaid": extract_mermaid(&segment.summary),
                "diagramSource": Value::Null,
                "riskLevel": segment.risk.as_ref().map(ser).unwrap_or(Value::Null),
                "riskReasons": segment.risk_reasons,
                "additions": additions,
                "deletions": deletions,
                "files": segment.file_paths,
                "segmentHtml": file_views(segment, diff, contents),
                "clearanceNote": segment.clearance_note,
                "keyChanges": segment.key_changes.iter().map(|change| json!({
                    "content": change.content,
                    "lineRefs": change.line_refs.iter().map(|line| json!({
                        "filePath": line.file_path,
                        "side": ser(&line.side),
                        "startLine": line.start_line,
                        "endLine": line.end_line,
                    })).collect::<Vec<_>>(),
                })).collect::<Vec<_>>(),
            })
        })
        .collect();

    let findings: Vec<Value> = review
        .findings
        .iter()
        .map(|finding| {
            json!({
                "id": finding.id,
                "severity": ser(&finding.severity),
                "title": finding.title,
                "body": finding.body,
                "filePath": finding.file_path,
                "startLine": finding.start_line,
                "endLine": finding.end_line,
                "side": ser(&finding.side),
                "confidence": finding.confidence,
                "evidence": finding.evidence,
                "category": ser(&finding.category),
                "source": ser(&finding.source),
                "suggestion": finding.suggestion,
                "fingerprint": finding.fingerprint,
            })
        })
        .collect();

    let viewer_state_json = match viewer_state {
        Some(state) => json!({
            "segmentIds": state.segment_ids,
            "keyChangeIds": state.key_change_ids,
            "filePaths": state.file_paths,
        }),
        None => json!({
            "segmentIds": [],
            "keyChangeIds": [],
            "filePaths": [],
        }),
    };

    Ok(json!({
        "run": {
            "id": review.review_id,
            "repoName": review.repository.name,
            "repoFull": format!("{}/{}", review.repository.owner, review.repository.name),
            "totals": {
                "additions": total_additions,
                "deletions": total_deletions,
                "files": files.len(),
                "segments": review.segments.len(),
            },
        },
        "repoName": review.repository.name,
        "prologue": {
            "why": prologue.motivation,
            "rootCause": prologue.root_cause,
            "what": prologue.outcome,
            "diagram": prologue.diagram,
            "diagramSource": Value::Null,
            "keyChanges": prologue.key_changes.iter().map(|change| json!({
                "summary": change.summary,
                "description": change.description,
            })).collect::<Vec<_>>(),
            "focusAreas": prologue.focus_areas.iter().map(|area| json!({
                "type": ser(&area.r#type),
                "severity": ser(&area.severity),
                "title": area.title,
                "description": area.description,
                "locations": area.locations,
            })).collect::<Vec<_>>(),
            "complexity": prologue.complexity.as_ref().map(|complexity| json!({
                "level": ser(&complexity.level),
                "reasoning": complexity.reasoning,
            })),
        },
        "segments": segments,
        "files": files,
        "findings": findings,
        "blastRadius": review.blast_radius.as_ref().map(|b| json!({
            "level": ser(&b.level),
            "reasons": b.reasons,
        })),
        "effort": review.effort.as_ref().map(|e| json!({
            "mode": ser(&e.mode),
            "estimatedCalls": e.estimated_calls,
            "estimatedTokens": e.estimated_tokens,
        })),
        "requirementCoverage": review.summary.requirement_coverage.iter().map(|r| json!({
            "criterion": r.criterion,
            "status": ser(&r.status),
            "evidence": r.evidence,
        })).collect::<Vec<_>>(),
        "crossRepo": review.cross_repo.as_ref().map(|c| json!({
            "reposChecked": c.repos_checked,
            "conflicts": c.conflicts.iter().map(|x| json!({
                "repo": x.repo,
                "symbol": x.symbol,
                "primaryPath": x.primary_path,
                "evidence": x.evidence,
            })).collect::<Vec<_>>(),
            "warnings": c.warnings,
        })),
        "review": { "threads": [] },
        "viewerState": viewer_state_json,
        "ir": serde_json::to_value(review)?,
    }))
}
