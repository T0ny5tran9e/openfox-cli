//! Dynamic patch context extension (PR-Agent-style, deterministic).
//!
//! Extends unified-diff hunks toward enclosing symbol boundaries so the model
//! sees the function/class header. Best-effort, data-only.

use std::collections::HashMap;

use crate::model::{DiffLine, DiffSnapshot, Hunk, LineKind};

/// Default max gap (lines) between hunk start and symbol start to trigger extension.
pub const MAX_EXTRA_LINES_BEFORE_DYNAMIC_CONTEXT: u32 = 10;
/// Default extra context lines before.
pub const PATCH_EXTRA_LINES_BEFORE: u32 = 5;
/// Default extra context lines after.
pub const PATCH_EXTRA_LINES_AFTER: u32 = 1;

/// A symbol span in a file (1-based inclusive lines).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SymbolSpan {
    pub start_line: u32,
    pub end_line: u32,
}

/// Extend snapshot hunks with extra context using file sources and symbol spans.
/// Skips `.md`/`.txt` files. Never panics on mismatched input.
#[must_use]
pub fn extend_snapshot_context(
    snapshot: &DiffSnapshot,
    file_sources: &HashMap<String, Vec<String>>,
    file_spans: &HashMap<String, Vec<SymbolSpan>>,
) -> DiffSnapshot {
    let mut out = snapshot.clone();
    for file in &mut out.files {
        if should_skip(&file.path) || file.binary || file.hunks.is_empty() {
            continue;
        }
        let Some(source) = file_sources.get(&file.path) else {
            continue;
        };
        let spans = file_spans.get(&file.path).map(Vec::as_slice).unwrap_or(&[]);
        let mut extended: Vec<Hunk> = Vec::with_capacity(file.hunks.len());
        for hunk in &file.hunks {
            extended.push(extend_one_hunk(hunk, source, spans));
        }
        file.hunks = extended;
    }
    out
}

fn should_skip(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".md") || lower.ends_with(".txt")
}

fn extend_one_hunk(hunk: &Hunk, source: &[String], spans: &[SymbolSpan]) -> Hunk {
    let mut h = hunk.clone();
    if h.lines.is_empty() || h.new_count == 0 && h.old_count == 0 {
        return h;
    }

    let new_start = h.new_start;
    let new_end = hunk_new_end(&h);

    // Enclosing symbol: smallest span containing the hunk range.
    let enclosing = spans
        .iter()
        .filter(|s| s.start_line <= new_start && s.end_line >= new_end)
        .min_by_key(|s| s.end_line.saturating_sub(s.start_line));

    // Extend before when close to enclosing symbol start (dynamic context) or by default small amount.
    let mut extra_before: u32 = 0;
    if new_start > 1 {
        if let Some(s) = enclosing {
            let gap = new_start.saturating_sub(s.start_line);
            if gap > 0 && gap <= MAX_EXTRA_LINES_BEFORE_DYNAMIC_CONTEXT {
                extra_before = gap
                    .min(new_start - 1)
                    .min(MAX_EXTRA_LINES_BEFORE_DYNAMIC_CONTEXT);
            } else if gap > 0 {
                extra_before = PATCH_EXTRA_LINES_BEFORE.min(gap).min(new_start - 1);
            }
        } else {
            // No symbol span: apply small fixed extension.
            extra_before = PATCH_EXTRA_LINES_BEFORE.min(new_start - 1);
        }
        // Never extend above line 1.
        extra_before = extra_before.min(new_start - 1);
    }

    // Extend after.
    let mut extra_after: u32 = 0;
    let source_len = source.len() as u32;
    if new_end < source_len {
        if let Some(s) = enclosing {
            let gap = s.end_line.saturating_sub(new_end);
            if gap > 0 && gap <= MAX_EXTRA_LINES_BEFORE_DYNAMIC_CONTEXT {
                // near end of symbol: include up to end, but cap after by PATCH_EXTRA_LINES_AFTER
                extra_after = gap
                    .min(PATCH_EXTRA_LINES_AFTER)
                    .min(source_len.saturating_sub(new_end));
            } else {
                extra_after = PATCH_EXTRA_LINES_AFTER
                    .min(gap)
                    .min(source_len.saturating_sub(new_end));
            }
        } else {
            extra_after = PATCH_EXTRA_LINES_AFTER.min(source_len.saturating_sub(new_end));
        }
    }

    if extra_before > 0 {
        let mut prefix: Vec<DiffLine> = Vec::with_capacity(extra_before as usize + h.lines.len());
        for i in 0..extra_before {
            let new_line = new_start - extra_before + i;
            // approximate old line by same offset from old_start
            let old_line = h.old_start.saturating_sub(extra_before) + i;
            let content = source
                .get((new_line - 1) as usize)
                .cloned()
                .unwrap_or_default();
            prefix.push(DiffLine {
                kind: LineKind::Context,
                content,
                old_line: Some(old_line),
                new_line: Some(new_line),
                no_newline_at_eof: false,
            });
        }
        h.old_start = h.old_start.saturating_sub(extra_before);
        h.new_start = h.new_start.saturating_sub(extra_before);
        h.old_count += extra_before;
        h.new_count += extra_before;
        prefix.append(&mut h.lines);
        h.lines = prefix;
    }

    if extra_after > 0 {
        let old_end = hunk_old_end(&h);
        let new_end_now = hunk_new_end(&h);
        for i in 0..extra_after {
            let new_line = new_end_now + 1 + i;
            let old_line = old_end + 1 + i;
            let Some(content) = source.get((new_line - 1) as usize).cloned() else {
                break;
            };
            h.lines.push(DiffLine {
                kind: LineKind::Context,
                content,
                old_line: Some(old_line),
                new_line: Some(new_line),
                no_newline_at_eof: false,
            });
            h.old_count += 1;
            h.new_count += 1;
        }
    }

    h
}

fn hunk_new_end(h: &Hunk) -> u32 {
    if h.new_count == 0 {
        h.new_start
    } else {
        h.new_start + h.new_count - 1
    }
}

fn hunk_old_end(h: &Hunk) -> u32 {
    if h.old_count == 0 {
        h.old_start
    } else {
        h.old_start + h.old_count - 1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ChangedFile, DiffLine, DiffSnapshot, FileStatus, Hunk, LineKind};

    fn sample_snapshot() -> DiffSnapshot {
        DiffSnapshot {
            base_sha: "a".into(),
            head_sha: "b".into(),
            files: vec![ChangedFile {
                path: "src/lib.rs".into(),
                previous_path: None,
                status: FileStatus::Modified,
                additions: 1,
                deletions: 0,
                binary: false,
                hunks: vec![Hunk {
                    old_start: 10,
                    old_count: 1,
                    new_start: 10,
                    new_count: 1,
                    lines: vec![DiffLine {
                        kind: LineKind::Add,
                        content: "let x = 1;".into(),
                        old_line: None,
                        new_line: Some(10),
                        no_newline_at_eof: false,
                    }],
                }],
                ignored: false,
            }],
        }
    }

    #[test]
    fn extends_before_toward_enclosing_symbol() {
        let snap = sample_snapshot();
        let source: Vec<String> = (1..=30).map(|i| format!("line {i}")).collect();
        let mut file_sources = HashMap::new();
        file_sources.insert("src/lib.rs".to_owned(), source);
        let mut spans = HashMap::new();
        spans.insert(
            "src/lib.rs".to_owned(),
            vec![SymbolSpan {
                start_line: 8,
                end_line: 20,
            }],
        );
        let out = extend_snapshot_context(&snap, &file_sources, &spans);
        let h = &out.files[0].hunks[0];
        assert_eq!(h.new_start, 8);
        assert!(h.lines.iter().any(|l| l.content == "line 8"));
    }

    #[test]
    fn skips_markdown() {
        let mut snap = sample_snapshot();
        snap.files[0].path = "README.md".into();
        let source: Vec<String> = (1..=30).map(|i| format!("line {i}")).collect();
        let mut file_sources = HashMap::new();
        file_sources.insert("README.md".to_owned(), source);
        let mut spans = HashMap::new();
        spans.insert(
            "README.md".to_owned(),
            vec![SymbolSpan {
                start_line: 1,
                end_line: 20,
            }],
        );
        let out = extend_snapshot_context(&snap, &file_sources, &spans);
        assert_eq!(out.files[0].hunks[0].new_start, 10);
    }
}
