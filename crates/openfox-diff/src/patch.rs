//! Hand-rolled parser for `git diff --patch` output.
//!
//! `similar` 2.7 exports no unified-diff parser (generation only), so
//! patch parsing lives here over Git's own output. One `diff --git`
//! section per file, in the same order as the `-z` outputs for identical
//! revs/flags; `parse::build_inventory` merges and cross-checks.
//! Malformed input yields [`DiffError::Parse`], never a panic.

use crate::error::{DiffError, parse_error};
use crate::model::{DiffLine, Hunk, LineKind};

/// One `diff --git` patch section.
pub(crate) struct PatchSection {
    pub(crate) hunks: Vec<Hunk>,
    pub(crate) binary: bool,
    /// Unquoted new-side path hint from `rename to`/`copy to`/`+++ b/`
    /// (or `--- a/` for deletions), used only as a cross-check.
    pub(crate) new_path_hint: Option<String>,
}

/// Parse one `start[,count]` range from a hunk header. Omitted count means 1.
fn parse_range(text: &str) -> Result<(u32, u32), DiffError> {
    let err = || parse_error(format!("invalid hunk range {text:?}"));
    let (start_text, count_text) = match text.split_once(',') {
        Some((start, count)) => (start, Some(count)),
        None => (text, None),
    };
    let start: u32 = start_text.parse().map_err(|_| err())?;
    let count: u32 = match count_text {
        Some(count_text) => count_text.parse().map_err(|_| err())?,
        None => 1,
    };
    Ok((start, count))
}

/// Parse `@@ -a[,b] +c[,d] @@ ...` into (old_start, old_count, new_start, new_count).
fn parse_hunk_header(line: &str) -> Result<(u32, u32, u32, u32), DiffError> {
    let err = || parse_error("invalid hunk header in git diff output");
    let rest = line.strip_prefix("@@ ").ok_or_else(err)?;
    let (ranges, _) = rest.split_once(" @@").ok_or_else(err)?;
    let mut parts = ranges.split_whitespace();
    let old_part = parts.next().ok_or_else(err)?;
    let new_part = parts.next().ok_or_else(err)?;
    if parts.next().is_some() {
        return Err(err());
    }
    let old_text = old_part.strip_prefix('-').ok_or_else(err)?;
    let new_text = new_part.strip_prefix('+').ok_or_else(err)?;
    let (old_start, old_count) = parse_range(old_text)?;
    let (new_start, new_count) = parse_range(new_text)?;
    Ok((old_start, old_count, new_start, new_count))
}

/// Extract an unquoted path hint from a patch header line, if present.
/// Quoted paths (`+++ "b/..."`) yield `None` and skip the cross-check.
fn path_hint(line: &str, prefix: &str) -> Option<String> {
    let rest = line.strip_prefix(prefix)?;
    if rest.starts_with('"') {
        return None;
    }
    let path = rest.split('\t').next()?;
    if path.is_empty() || path == "/dev/null" {
        return None;
    }
    Some(path.to_owned())
}

struct HunkBuilder {
    hunk: Hunk,
    next_old: u32,
    next_new: u32,
    old_used: u32,
    new_used: u32,
}

impl HunkBuilder {
    fn new(old_start: u32, old_count: u32, new_start: u32, new_count: u32) -> Self {
        Self {
            hunk: Hunk {
                old_start,
                old_count,
                new_start,
                new_count,
                lines: Vec::new(),
            },
            next_old: old_start,
            next_new: new_start,
            old_used: 0,
            new_used: 0,
        }
    }

    fn is_complete(&self) -> bool {
        self.old_used >= self.hunk.old_count && self.new_used >= self.hunk.new_count
    }

    fn push(&mut self, line: &str) -> Result<(), DiffError> {
        let (kind, content) = if line.is_empty() {
            // Tolerate empty context lines whose single-space prefix was
            // stripped by an intermediate tool.
            (LineKind::Context, "")
        } else {
            let marker = line.as_bytes()[0];
            let rest = &line[1..];
            match marker {
                b' ' => (LineKind::Context, rest),
                b'+' => (LineKind::Add, rest),
                b'-' => (LineKind::Delete, rest),
                _ => {
                    return Err(parse_error("unexpected line inside git diff hunk"));
                }
            }
        };
        let mut diff_line = DiffLine {
            kind,
            content: content.to_owned(),
            old_line: None,
            new_line: None,
            no_newline_at_eof: false,
        };
        if kind != LineKind::Add {
            diff_line.old_line = Some(self.next_old);
            self.next_old += 1;
            self.old_used += 1;
        }
        if kind != LineKind::Delete {
            diff_line.new_line = Some(self.next_new);
            self.next_new += 1;
            self.new_used += 1;
        }
        self.hunk.lines.push(diff_line);
        Ok(())
    }

    fn mark_no_newline(&mut self) -> Result<(), DiffError> {
        match self.hunk.lines.last_mut() {
            Some(last) => {
                last.no_newline_at_eof = true;
                Ok(())
            }
            None => Err(parse_error(
                "no-newline marker without preceding line in git diff output",
            )),
        }
    }
}

fn close_builder(builder: &mut Option<HunkBuilder>, sections: &mut [PatchSection]) {
    if let Some(done) = builder.take()
        && let Some(section) = sections.last_mut()
    {
        section.hunks.push(done.hunk);
    }
}

pub(crate) fn parse_patch(text: &str) -> Result<Vec<PatchSection>, DiffError> {
    let mut sections: Vec<PatchSection> = Vec::new();
    let mut builder: Option<HunkBuilder> = None;

    for line in text.lines() {
        if line.starts_with("diff --git ") {
            close_builder(&mut builder, &mut sections);
            sections.push(PatchSection {
                hunks: Vec::new(),
                binary: false,
                new_path_hint: None,
            });
            continue;
        }
        // `\ No newline at end of file` follows the line it annotates, which
        // may be the line that completed the hunk — the builder therefore
        // stays pending until the next header/section boundary.
        if line.starts_with('\\') {
            if let Some(active) = builder.as_mut() {
                active.mark_no_newline()?;
            }
            continue;
        }
        // While a hunk expects lines, every line is hunk content — even
        // lines starting with `--- ` or `+++ ` (deleted/added content).
        if builder.as_ref().is_some_and(|b| !b.is_complete()) {
            builder
                .as_mut()
                .expect("builder present while expecting lines")
                .push(line)?;
            continue;
        }
        if line.starts_with("@@ ") {
            close_builder(&mut builder, &mut sections);
            let (old_start, old_count, new_start, new_count) = parse_hunk_header(line)?;
            builder = Some(HunkBuilder::new(old_start, old_count, new_start, new_count));
            continue;
        }
        close_builder(&mut builder, &mut sections);
        let Some(section) = sections.last_mut() else {
            if line.trim().is_empty() {
                continue;
            }
            return Err(parse_error("git diff output before first file section"));
        };
        if line.starts_with("Binary files ") {
            section.binary = true;
            continue;
        }
        if line.starts_with("rename to ") || line.starts_with("copy to ") {
            if let Some(path) = line.split_once(' ').map(|(_, rest)| rest) {
                section.new_path_hint = Some(path.to_owned());
            }
            continue;
        }
        if line.starts_with("+++ ") {
            if let Some(hint) = path_hint(line, "+++ b/") {
                section.new_path_hint = Some(hint);
            }
            continue;
        }
        if line.starts_with("--- ") {
            if section.new_path_hint.is_none()
                && let Some(hint) = path_hint(line, "--- a/")
            {
                section.new_path_hint = Some(hint);
            }
            continue;
        }
    }
    close_builder(&mut builder, &mut sections);
    Ok(sections)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patch_parses_hunks_line_numbers_and_no_newline_marker() {
        let patch = "diff --git a/f.txt b/f.txt\n\
            index 111..222 100644\n\
            --- a/f.txt\n\
            +++ b/f.txt\n\
            @@ -1,2 +1,2 @@\n\
            \x20one\n\
            -two\n\
            \\ No newline at end of file\n\
            +TWO\n\
            \\ No newline at end of file\n";
        let sections = parse_patch(patch).expect("parse patch");
        assert_eq!(sections.len(), 1);
        let hunks = &sections[0].hunks;
        assert_eq!(hunks.len(), 1);
        assert_eq!((hunks[0].old_start, hunks[0].old_count), (1, 2));
        assert_eq!((hunks[0].new_start, hunks[0].new_count), (1, 2));
        let lines = &hunks[0].lines;
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0].kind, LineKind::Context);
        assert_eq!(lines[0].old_line, Some(1));
        assert_eq!(lines[0].new_line, Some(1));
        assert_eq!(lines[1].kind, LineKind::Delete);
        assert_eq!(lines[1].content, "two");
        assert!(lines[1].no_newline_at_eof);
        assert_eq!(lines[1].new_line, None);
        assert_eq!(lines[2].kind, LineKind::Add);
        assert_eq!(lines[2].old_line, None);
        assert_eq!(lines[2].new_line, Some(2));
        assert!(lines[2].no_newline_at_eof);
    }

    #[test]
    fn patch_header_omitted_counts_mean_one() {
        assert_eq!(
            parse_hunk_header("@@ -3 +4 @@").expect("header"),
            (3, 1, 4, 1)
        );
        assert_eq!(
            parse_hunk_header("@@ -0,0 +1,2 @@ func").expect("header"),
            (0, 0, 1, 2)
        );
    }

    #[test]
    fn malformed_hunk_header_is_typed_parse_error() {
        let err = parse_hunk_header("@@ nonsense @@").expect_err("must fail");
        assert!(matches!(err, DiffError::Parse { .. }));
    }
}
