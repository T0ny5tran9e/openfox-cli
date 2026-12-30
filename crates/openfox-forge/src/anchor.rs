//! Diff anchoring: verify a requested line lands on a commentable diff line.
//!
//! Ported from aryanbrite/openrabbit `mapLineToPositionWithContent` +
//! `normalizeForCompare` (src/reviewer.ts:19,60,64) as line/side anchoring.
//! We never emit the deprecated GitHub `position` field.

use crate::{CommentSide, ReviewComment};

/// A finding/comment that could not be anchored to a diff line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DemotedComment {
    /// File path.
    pub path: String,
    /// Requested line.
    pub line: u64,
    /// Requested side.
    pub side: Option<CommentSide>,
    /// Comment body.
    pub body: String,
    /// Why the anchor failed.
    pub reason: String,
}

/// Result of attempting to anchor one inline comment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AnchorResult {
    /// The comment maps to a concrete diff line/side.
    Mapped(ReviewComment),
    /// The comment could not be anchored and must be demoted to summary.
    Demoted(DemotedComment),
}

/// Input for anchoring one inline comment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AnchorRequest {
    /// File path.
    pub path: String,
    /// End line (or only line).
    pub line: u64,
    /// Side for `line`. Required for inline anchors.
    pub side: Option<CommentSide>,
    /// Optional start line for multi-line comments.
    pub start_line: Option<u64>,
    /// Optional start side for multi-line comments.
    pub start_side: Option<CommentSide>,
    /// Comment body.
    pub body: String,
    /// Full file content at head (for content verification), when available.
    pub file_content: Option<String>,
}

/// Normalize text for content comparison (whitespace-collapsed, trimmed, lowercased).
pub fn normalize_for_compare(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_lowercase()
}

/// Returns true when `target_line` on `side` is commentable in `patch`.
///
/// "Commentable" means the line appears in a diff hunk as `+`/` ` (RIGHT)
/// or `-`/` ` (LEFT). Lines outside hunks or on the wrong side are not
/// commentable.
pub fn is_commentable_line(patch: &str, target_line: u64, side: CommentSide) -> bool {
    commentable_position(patch, target_line, side).is_some()
}

/// Locate a target line in a unified diff patch.
///
/// Returns the 1-based diff position (count of commentable diff lines seen,
/// matching GitHub's old position semantics) when found. This is used only as
/// an internal verification oracle mirroring the TS reference; callers must not
/// emit it.
pub fn map_line_to_position(patch: &str, target_line: u64, side: CommentSide) -> Option<u64> {
    commentable_position(patch, target_line, side)
}

fn commentable_position(patch: &str, target_line: u64, side: CommentSide) -> Option<u64> {
    let mut position: u64 = 0;
    let mut old_line: u64 = 0;
    let mut new_line: u64 = 0;

    for raw_line in patch.lines() {
        if raw_line.starts_with("@@") {
            if let Some((o, n)) = parse_hunk_header(raw_line) {
                old_line = o;
                new_line = n;
            } else {
                old_line = 0;
                new_line = 0;
            }
            continue;
        }
        if raw_line.starts_with("\\ No newline") {
            continue;
        }
        let Some(prefix) = raw_line.as_bytes().first().copied() else {
            continue;
        };
        if prefix != b' ' && prefix != b'+' && prefix != b'-' {
            continue;
        }
        position += 1;

        match (prefix, side) {
            (b' ', CommentSide::Right) | (b'+', CommentSide::Right) => {
                if new_line == target_line {
                    return Some(position);
                }
                if prefix == b' ' {
                    old_line += 1;
                }
                new_line += 1;
            }
            (b'-', CommentSide::Right) => {
                old_line += 1;
            }
            (b' ', CommentSide::Left) | (b'-', CommentSide::Left) => {
                if old_line == target_line {
                    return Some(position);
                }
                if prefix == b' ' {
                    new_line += 1;
                }
                old_line += 1;
            }
            (b'+', CommentSide::Left) => {
                new_line += 1;
            }
            _ => {}
        }
    }
    None
}

/// Content-verified anchor resolution, mirroring aryanbrite's
/// `mapLineToPositionWithContent`.
///
/// For RIGHT side this follows the TS behavior: exact/partial content match
/// wins (preferring same line number, else closest delta), a same-line number
/// mismatch is accepted as best-effort, and no-content falls back to plain
/// line mapping. For LEFT side we apply the symmetric line/side check.
pub fn map_line_to_position_with_content(
    patch: &str,
    target_line: u64,
    side: CommentSide,
    file_content: Option<&str>,
) -> Option<u64> {
    if matches!(side, CommentSide::Left) {
        // TS reference only mapped new-file lines; for LEFT we do exact line mapping.
        return commentable_position(patch, target_line, side);
    }

    let file_lines: Option<Vec<&str>> = file_content.map(|c| c.lines().collect());
    let target_text = file_lines
        .as_ref()
        .and_then(|lines| {
            if target_line == 0 {
                return None;
            }
            lines.get((target_line - 1) as usize).copied()
        })
        .map(normalize_for_compare)
        .unwrap_or_default();

    let mut position: u64 = 0;
    let mut new_line: u64 = 0;
    let mut closest: Option<(u64, u64)> = None; // (position, delta)

    for raw_line in patch.lines() {
        if raw_line.starts_with("@@") {
            if let Some((_o, n)) = parse_hunk_header(raw_line) {
                new_line = n;
            } else {
                new_line = 0;
            }
            continue;
        }
        if raw_line.starts_with("\\ No newline") {
            continue;
        }
        let Some(prefix) = raw_line.as_bytes().first().copied() else {
            continue;
        };
        if prefix != b' ' && prefix != b'+' && prefix != b'-' {
            continue;
        }
        position += 1;

        if prefix == b' ' || prefix == b'+' {
            let new_line_num = new_line;
            let patch_text = normalize_for_compare(raw_line.get(1..).unwrap_or(""));

            if !target_text.is_empty() {
                let content_match = !patch_text.is_empty()
                    && (patch_text == target_text
                        || patch_text.contains(&target_text)
                        || target_text.contains(&patch_text));
                if content_match {
                    if new_line_num == target_line {
                        return Some(position);
                    }
                    let delta = new_line_num.abs_diff(target_line);
                    match closest {
                        Some((_, best_delta)) if delta >= best_delta => {}
                        _ => closest = Some((position, delta)),
                    }
                } else if new_line_num == target_line {
                    // content mismatch but same newLine number -> best-effort
                    return Some(position);
                }
            } else if new_line_num == target_line {
                return Some(position);
            }

            new_line += 1;
        } else {
            // deletion: advances old side only
        }
    }

    if let Some((pos, _)) = closest {
        return Some(pos);
    }
    map_line_to_position(patch, target_line, side)
}

fn parse_hunk_header(line: &str) -> Option<(u64, u64)> {
    // @@ -old[,count] +new[,count] @@
    let rest = line.strip_prefix("@@ ")?;
    let mut parts = rest.split_whitespace();
    let old = parts.next()?; // -old[,count]
    let new = parts.next()?; // +new[,count]
    let old_n = old.strip_prefix('-')?.split(',').next()?.parse().ok()?;
    let new_n = new.strip_prefix('+')?.split(',').next()?.parse().ok()?;
    Some((old_n, new_n))
}

/// Verify and map an anchor request against a unified diff patch.
///
/// Returns [`AnchorResult::Mapped`] when the requested line (and optional
/// start line) are commentable on the requested side. Otherwise returns
/// [`AnchorResult::Demoted`] with a reason; callers must demote, never guess.
pub fn map_anchor(patch: &str, req: &AnchorRequest) -> AnchorResult {
    let Some(side) = req.side else {
        return AnchorResult::Demoted(DemotedComment {
            path: req.path.clone(),
            line: req.line,
            side: None,
            body: req.body.clone(),
            reason: "missing_side".to_owned(),
        });
    };

    let file_content = req.file_content.as_deref();
    let end_ok = map_line_to_position_with_content(patch, req.line, side, file_content).is_some();
    if !end_ok {
        return AnchorResult::Demoted(DemotedComment {
            path: req.path.clone(),
            line: req.line,
            side: Some(side),
            body: req.body.clone(),
            reason: "line_not_commentable".to_owned(),
        });
    }

    // Validate start_line/start_side pairing if present.
    match (req.start_line, req.start_side) {
        (None, None) => {}
        (Some(_), None) | (None, Some(_)) => {
            return AnchorResult::Demoted(DemotedComment {
                path: req.path.clone(),
                line: req.line,
                side: Some(side),
                body: req.body.clone(),
                reason: "start_line_start_side_mismatch".to_owned(),
            });
        }
        (Some(start_line), Some(start_side)) => {
            if start_line > req.line {
                return AnchorResult::Demoted(DemotedComment {
                    path: req.path.clone(),
                    line: req.line,
                    side: Some(side),
                    body: req.body.clone(),
                    reason: "start_line_after_end_line".to_owned(),
                });
            }
            let start_ok =
                map_line_to_position_with_content(patch, start_line, start_side, file_content)
                    .is_some();
            if !start_ok {
                return AnchorResult::Demoted(DemotedComment {
                    path: req.path.clone(),
                    line: req.line,
                    side: Some(side),
                    body: req.body.clone(),
                    reason: "start_line_not_commentable".to_owned(),
                });
            }
        }
    }

    AnchorResult::Mapped(ReviewComment {
        path: req.path.clone(),
        body: req.body.clone(),
        line: req.line,
        side,
        start_line: req.start_line,
        start_side: req.start_side,
    })
}

/// Render the demoted-comments markdown section.
///
/// Returns an empty string when there are no demoted comments.
pub fn render_demoted_section(demoted: &[DemotedComment]) -> String {
    if demoted.is_empty() {
        return String::new();
    }
    let mut out = String::from("\n\n### Inline comments (could not be placed directly)\n");
    for (i, c) in demoted.iter().enumerate() {
        if i > 0 {
            out.push_str("\n\n");
        }
        let side = c
            .side
            .map(|s| s.as_str().to_owned())
            .unwrap_or_else(|| "unknown".to_owned());
        out.push_str(&format!(
            "- **{}#L{} ({}, {})**: {}",
            c.path, c.line, side, c.reason, c.body
        ));
    }
    out
}
