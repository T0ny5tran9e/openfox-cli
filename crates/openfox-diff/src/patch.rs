//! Hand-rolled parser for `git diff --patch` output.
//!
//! `similar` 2.7 exports no unified-diff parser (generation only), so
//! patch parsing lives here over Git's own output. One `diff --git`
//! section per file, in the same order as the `-z` outputs for identical
//! revs/flags; `parse::build_inventory` merges and cross-checks.
//! Malformed input yields [`DiffError::Parse`], never a panic.
// allow: SIZE_OK — one hand-rolled patch parser: section scan, hunk builder and the public unified-diff conversion are a single state machine.

use crate::error::{DiffError, parse_error};
use crate::model::{DiffLine, Hunk, LineKind};

/// One file section of a unified diff, as returned by [`parse_unified_diff`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffFileSection {
    /// New-side path (`b/...`, including renames/copies), or the old-side
    /// path for deletions.
    pub path: String,
    /// Text hunks; empty for binary and mode-only sections.
    pub hunks: Vec<Hunk>,
    /// True when Git emitted a `Binary files ... differ` line.
    pub binary: bool,
}

/// One `diff --git` patch section.
pub(crate) struct PatchSection {
    pub(crate) hunks: Vec<Hunk>,
    pub(crate) binary: bool,
    /// Unquoted new-side path hint from `rename to`/`copy to`/`+++ b/`
    /// (or `--- a/` for deletions), used only as a cross-check.
    pub(crate) new_path_hint: Option<String>,
    /// Best-effort new-side path from the `diff --git a/... b/...` line,
    /// used only when no hint above was seen (binary/mode-only sections).
    pub(crate) git_header_path: Option<String>,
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

/// Decode a git C-quoted path (`"caf\303\251.txt"` → `café.txt`), or
/// return the input unchanged when it is not quoted. Octal escapes become
/// bytes; the result is decoded as lossy UTF-8.
fn decode_c_path(raw: &str) -> String {
    let Some(inner) = raw
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
    else {
        return raw.to_owned();
    };
    let bytes = inner.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'\\' || index + 1 >= bytes.len() {
            out.push(bytes[index]);
            index += 1;
            continue;
        }
        let next = bytes[index + 1];
        if (b'0'..=b'7').contains(&next) {
            let mut value = u32::from(next - b'0');
            let mut digits = 1;
            while digits < 3 && index + 1 + digits < bytes.len() {
                let digit = bytes[index + 1 + digits];
                if !(b'0'..=b'7').contains(&digit) {
                    break;
                }
                value = value * 8 + u32::from(digit - b'0');
                digits += 1;
            }
            out.push(u8::try_from(value).unwrap_or(b'?'));
            index += 1 + digits;
            continue;
        }
        let decoded = match next {
            b'n' => b'\n',
            b't' => b'\t',
            b'r' => b'\r',
            other => other,
        };
        out.push(decoded);
        index += 2;
    }
    String::from_utf8_lossy(&out).into_owned()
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

/// Best-effort new-side path from a `diff --git a/<old> b/<new>` line:
/// unquoted paths (spaces included, via the ` b/` separator), simply
/// quoted paths, and `--no-prefix` pairs. Anything else yields `None`.
fn path_from_diff_git_line(line: &str) -> Option<String> {
    let rest = line.strip_prefix("diff --git ")?.trim();
    if rest.starts_with('"') {
        let (_, after_first) = rest.split_once("\" \"")?;
        let quoted = after_first.strip_suffix('"')?;
        let decoded = decode_c_path(&format!("\"{quoted}\""));
        let path = decoded.strip_prefix("b/").unwrap_or(&decoded);
        return (!path.is_empty()).then(|| path.to_owned());
    }
    if let Some((_, new)) = rest.split_once(" b/") {
        let new = new.trim();
        return (!new.is_empty()).then(|| new.to_owned());
    }
    let mut parts = rest.split_whitespace();
    let _old = parts.next()?;
    let new = parts.next()?;
    if parts.next().is_some() {
        return None;
    }
    let path = new.strip_prefix("b/").unwrap_or(new);
    (!path.is_empty()).then(|| path.to_owned())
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
                git_header_path: path_from_diff_git_line(line),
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
        if let Some(path) = line
            .strip_prefix("rename to ")
            .or_else(|| line.strip_prefix("copy to "))
        {
            section.new_path_hint = Some(decode_c_path(path.trim()));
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

/// Parse unified-diff text (`git diff --patch` / GitHub PR diff) into one
/// [`DiffFileSection`] per `diff --git` header, in input order.
///
/// `path` prefers the new-side hints (`+++ b/...`, `rename to`, `copy to`),
/// falls back to the old-side path for deletions (`--- a/...`, carried by
/// the hint), and finally to the `b/...` name on the `diff --git` line,
/// which covers binary and mode-only sections that carry no `---`/`+++`
/// pair. Binary sections have `binary == true` and no hunks. Empty input
/// yields an empty vec.
///
/// # Errors
/// [`DiffError::Parse`] on malformed input — content before the first
/// section, a bad hunk header, or a section with no determinable path.
/// Never panics.
pub fn parse_unified_diff(text: &str) -> Result<Vec<DiffFileSection>, DiffError> {
    let mut sections = Vec::new();
    for section in parse_patch(text)? {
        let path = section
            .new_path_hint
            .or(section.git_header_path)
            .ok_or_else(|| parse_error("git diff section without a determinable file path"))?;
        sections.push(DiffFileSection {
            path,
            hunks: section.hunks,
            binary: section.binary,
        });
    }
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
    fn quoted_rename_and_header_paths_are_c_decoded() {
        let patch = "diff --git \"a/caf\\303\\251.txt\" \"b/caf\\303\\2512.txt\"\n\
            rename from \"caf\\303\\251.txt\"\n\
            rename to \"caf\\303\\2512.txt\"\n";
        let sections = parse_unified_diff(patch).expect("parse unified");
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].path, "café2.txt");
        let header_only = "diff --git \"a/caf\\303\\251.txt\" \"b/caf\\303\\251.txt\"\n\
            Binary files a/caf\\303\\251.txt and b/caf\\303\\251.txt differ\n";
        let sections = parse_unified_diff(header_only).expect("parse unified");
        assert_eq!(sections[0].path, "café.txt");
        assert!(sections[0].binary);
    }

    #[test]
    fn malformed_hunk_header_is_typed_parse_error() {
        let err = parse_hunk_header("@@ nonsense @@").expect_err("must fail");
        assert!(matches!(err, DiffError::Parse { .. }));
    }
}
