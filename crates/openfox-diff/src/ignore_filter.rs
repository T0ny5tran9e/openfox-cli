//! Default-ignore + `.openfoxignore` marking for acquired snapshots.
//!
//! Adapted from the gated rust-anything port of stage-cli's
//! `packages/cli/src/filter-files.ts` (`rust/stage-filter-files-rs`),
//! which used the `ignore` crate's gitignore engine with
//! `case_insensitive(true)`, node-ignore's parent-directory rule, and
//! its `[!...]`/`[^...]` character-class rewriting. Matching semantics
//! are preserved; only the JS-value plumbing and error strings are
//! dropped in favor of typed [`DiffError`]s.
//!
//! Layering: the 38 stage default patterns are added first, then every
//! line of the repo-root `.openfoxignore` (gitignore syntax) in order,
//! so a negation (`!package-lock.json`) re-includes a default and any
//! later pattern wins. A missing `.openfoxignore` means defaults only.

use std::path::Path;

use ignore::gitignore::{Gitignore, GitignoreBuilder};

use crate::DiffError;
use crate::error::parse_error;

/// Stage default-ignore patterns (38), identical to the gated port's
/// `DEFAULTS` list.
const DEFAULT_IGNORE_PATTERNS: &str = "package-lock.json\nyarn.lock\npnpm-lock.yaml\nbun.lockb\nbun.lock\ncomposer.lock\nGemfile.lock\nCargo.lock\npoetry.lock\nPipfile.lock\ngo.sum\nuv.lock\ndeno.lock\npubspec.lock\nPodfile.lock\nmix.lock\nnpm-shrinkwrap.json\ngradle.lockfile\nflake.lock\n.DS_Store\nThumbs.db\n*.min.js\n*.min.css\n*.map\n*.snap\n*.svg\n*.png\n*.jpg\n*.jpeg\n*.gif\n*.ico\n*.woff\n*.woff2\n*.ttf\n*.eot\n*.mp4\n*.webm\n*.pdf\n";

/// node-ignore never negates a class: `[!a]`/`[^a]` are positive sets
/// containing the marker char. Rewrite a leading `!`/`^` to the end of
/// the class for globset (gated-port parity).
fn fix_classes(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    loop {
        // Skip escaped `\[!`/`\[^`: the backslash makes `[` literal, so
        // only an unescaped marker starts a class to rewrite.
        let bytes = rest.as_bytes();
        let open = (0..rest.len()).find(|&index| {
            (rest[index..].starts_with("[!") || rest[index..].starts_with("[^"))
                && (index == 0 || bytes[index - 1] != b'\\')
        });
        let Some(open) = open else {
            out.push_str(rest);
            break;
        };
        let marker = rest.as_bytes()[open + 1] as char;
        let after = &rest[open + 2..];
        let Some(end) = after.find(']') else {
            out.push_str(rest);
            break;
        };
        let content = &after[..end];
        out.push_str(&rest[..open]);
        if content.is_empty() || content.chars().all(|c| c == marker) {
            out.push_str(&format!("[\\{marker}]"));
        } else {
            out.push('[');
            out.push_str(content);
            out.push(marker);
            out.push(']');
        }
        rest = &after[end + 1..];
    }
    out
}

/// Build the layered matcher rooted at `repo`: stage defaults first,
/// then the repo-root `.openfoxignore` lines when the file exists.
///
/// # Errors
/// [`DiffError::Parse`] when the matcher cannot be built or when
/// `.openfoxignore` exists but cannot be read.
pub(crate) fn build_matcher(repo: &Path) -> Result<Gitignore, DiffError> {
    let mut builder = GitignoreBuilder::new("");
    builder
        .case_insensitive(true)
        .map_err(|e| parse_error(format!("failed to build ignore matcher: {e}")))?;
    let mut add = |line: &str| {
        let body = line.strip_prefix('!').unwrap_or(line);
        // Anchored at the string start in node-ignore; no valid relative
        // path starts with `./` or `../`, so such patterns never match.
        if (body.starts_with("./") && body.len() > 2) || body.starts_with("../") {
            return;
        }
        // Invalid globs are skipped here, mirroring node-ignore's
        // tolerance in the gated port.
        let _ = builder.add_line(None, &fix_classes(line));
    };
    for pat in DEFAULT_IGNORE_PATTERNS.lines() {
        add(pat);
    }
    let ignore_path = repo.join(".openfoxignore");
    match std::fs::read(&ignore_path) {
        Ok(bytes) => {
            for line in String::from_utf8_lossy(&bytes).lines() {
                add(line);
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err(parse_error(format!(
                "failed to read .openfoxignore '{}': {e}",
                ignore_path.display()
            )));
        }
    }
    builder
        .build()
        .map_err(|e| parse_error(format!("failed to build ignore matcher: {e}")))
}

fn level(matcher: &Gitignore, path: &str, is_dir: bool) -> bool {
    let cand = path.strip_suffix('/').unwrap_or(path);
    matcher.matched(cand, is_dir).is_ignore()
}

/// An ignored parent directory ignores everything under it
/// (node-ignore's `_t` rule).
fn test_parent(matcher: &Gitignore, path: &str, is_dir: bool) -> bool {
    let parts: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        return level(matcher, path, is_dir);
    }
    if level(matcher, &parts.join("/"), is_dir) {
        return true;
    }
    for end in (1..parts.len()).rev() {
        if level(matcher, &parts[..end].join("/"), true) {
            return true;
        }
    }
    false
}

/// Whether the repo-relative `path` is ignored by `matcher`.
/// Changed-file paths are files, never directories.
pub(crate) fn is_ignored(matcher: &Gitignore, path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    test_parent(matcher, path, false)
}

/// Mark every file in `files` ignored when the layered matcher for `repo`
/// matches its path. Shared by [`crate::acquire`] and scope resolution.
pub(crate) fn mark_ignored(repo: &Path, files: &mut [crate::ChangedFile]) -> Result<(), DiffError> {
    let matcher = build_matcher(repo)?;
    for file in files {
        file.ignored = is_ignored(&matcher, &file.path);
    }
    Ok(())
}
