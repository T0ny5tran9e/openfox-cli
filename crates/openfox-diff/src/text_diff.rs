//! Display-model helper built on `similar` (spec §6: "`similar` plus Git
//! CLI"). `similar` 2.7 can *generate* unified diffs from two texts but
//! exports no unified-diff parser, so [`crate::acquire`] parses
//! `git diff --patch` output directly (hand-rolled, in `parse.rs`) to stay
//! byte-accurate with Git. This helper builds the same typed [`Hunk`]
//! model from old/new text via `similar` for callers that already hold
//! both sides (e.g. rendering experiments in Todo 15).

use std::ops::Range;

use similar::{ChangeTag, TextDiff};

use crate::model::{DiffLine, Hunk, LineKind};

/// Context radius matching Git's default (`diff.context = 3`).
const CONTEXT_RADIUS: usize = 3;

fn to_u32(value: usize) -> u32 {
    u32::try_from(value).unwrap_or(u32::MAX)
}

/// Convert a 0-based half-open range to Git's header convention: non-empty
/// ranges start at `start + 1`; empty ranges report `start` (the line
/// before the insertion point, `0` at the start of the file).
fn git_start(range: &Range<usize>) -> u32 {
    let start = to_u32(range.start);
    if range.is_empty() {
        start
    } else {
        start.saturating_add(1)
    }
}

/// Build typed hunks for `old` -> `new` using `similar`'s Myers diff.
/// Identical inputs yield no hunks.
#[must_use]
pub fn diff_texts(old: &str, new: &str) -> Vec<Hunk> {
    let diff = TextDiff::from_lines(old, new);
    let mut hunks = Vec::new();
    for group in diff.grouped_ops(CONTEXT_RADIUS) {
        let Some(first) = group.first() else {
            continue;
        };
        let Some(last) = group.last() else {
            continue;
        };
        let old_range = first.old_range().start..last.old_range().end;
        let new_range = first.new_range().start..last.new_range().end;
        let mut lines = Vec::new();
        for op in &group {
            for change in diff.iter_changes(op) {
                let value: &str = change.value();
                let (kind, old_line, new_line) = match change.tag() {
                    ChangeTag::Equal => (
                        LineKind::Context,
                        change.old_index().map(|i| to_u32(i + 1)),
                        change.new_index().map(|i| to_u32(i + 1)),
                    ),
                    ChangeTag::Delete => (
                        LineKind::Delete,
                        change.old_index().map(|i| to_u32(i + 1)),
                        None,
                    ),
                    ChangeTag::Insert => (
                        LineKind::Add,
                        None,
                        change.new_index().map(|i| to_u32(i + 1)),
                    ),
                };
                lines.push(DiffLine {
                    kind,
                    content: value.strip_suffix('\n').unwrap_or(value).to_owned(),
                    old_line,
                    new_line,
                    no_newline_at_eof: !value.ends_with('\n'),
                });
            }
        }
        hunks.push(Hunk {
            old_start: git_start(&old_range),
            old_count: to_u32(old_range.len()),
            new_start: git_start(&new_range),
            new_count: to_u32(new_range.len()),
            lines,
        });
    }
    hunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_texts_yield_no_hunks() {
        assert!(diff_texts("a\nb\n", "a\nb\n").is_empty());
    }

    #[test]
    fn matches_git_header_convention_for_insertions() {
        let hunks = diff_texts("one\ntwo\nthree\n", "one\nTWO\ntwo\nthree\n");
        assert_eq!(hunks.len(), 1);
        let hunk = &hunks[0];
        assert_eq!((hunk.old_start, hunk.old_count), (1, 3));
        assert_eq!((hunk.new_start, hunk.new_count), (1, 4));
        let added: Vec<&DiffLine> = hunk
            .lines
            .iter()
            .filter(|l| l.kind == LineKind::Add)
            .collect();
        assert_eq!(added.len(), 1);
        assert_eq!(added[0].content, "TWO");
        assert_eq!(added[0].new_line, Some(2));
        assert_eq!(added[0].old_line, None);
        assert!(hunk.contains_old(2));
        assert!(hunk.contains_new(4));
        assert!(!hunk.contains_new(5));
    }

    #[test]
    fn pure_insertion_at_start_reports_zero_old_start() {
        let hunks = diff_texts("", "x\ny\n");
        assert_eq!(hunks.len(), 1);
        assert_eq!((hunks[0].old_start, hunks[0].old_count), (0, 0));
        assert_eq!((hunks[0].new_start, hunks[0].new_count), (1, 2));
        assert!(!hunks[0].contains_old(1));
    }
}
