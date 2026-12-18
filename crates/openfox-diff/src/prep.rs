//! Deterministic prep artifact (Wave-1 Track B): the canonical single
//! text format consumed by the Mode A agent and the Mode B provider.
//! Section order and hunk rendering port stage-cli `prep.ts` and
//! `format-diff.ts`; paths keep snapshot (Git) order and are never
//! re-sorted, so determinism comes from Git itself.
//!
//! Three deliberate deviations from Stage, all documented at their sites:
//! ignored files get their own inventory section (Stage omits them),
//! binary files get a `[binary]` marker (Stage emits nothing for them
//! because its parser yields no hunks), and per-file headers carry
//! `+A/-D` counts (Stage headers carry no counts).

use std::collections::BTreeSet;
use std::path::Path;

use crate::error::DiffError;
use crate::git;
use crate::model::{ChangedFile, Hunk, LineKind};
use crate::scope::ResolvedScope;

fn decimal_digits(value: u32) -> usize {
    let mut digits = 1_usize;
    let mut rest = value;
    while rest >= 10 {
        rest /= 10;
        digits += 1;
    }
    digits
}

/// Column width for one hunk, per Stage `formatHunkDiffWithLineNumbers`:
/// the wider of the two side ends (`start + count - 1`, with a zero count
/// ending at its start), at least one digit.
fn column_width(hunk: &Hunk) -> usize {
    let old_end = hunk.old_start + hunk.old_count.saturating_sub(1);
    let new_end = hunk.new_start + hunk.new_count.saturating_sub(1);
    decimal_digits(old_end).max(decimal_digits(new_end)).max(1)
}

/// Canonical `@@ -a,b +c,d @@` header reconstructed from the typed hunk.
/// The existing [`crate::model::Hunk`] does not retain Git's trailing
/// function-context suffix, so it cannot be reproduced here.
fn hunk_header(hunk: &Hunk) -> String {
    format!(
        "@@ -{},{} +{},{} @@",
        hunk.old_start, hunk.old_count, hunk.new_start, hunk.new_count
    )
}

fn file_header(file: &ChangedFile, old_start: u32) -> String {
    format!(
        "=== File: {} ({}) +{}/-{} | filePath: \"{}\", oldStart: {} ===",
        file.path,
        file.status.as_str(),
        file.additions,
        file.deletions,
        file.path,
        old_start
    )
}

fn format_hunk_block(file: &ChangedFile, hunk: &Hunk) -> String {
    let width = column_width(hunk);
    let mut out = format!(
        "{}\n=== Hunk @{}: {} ===\n",
        file_header(file, hunk.old_start),
        hunk.old_start,
        hunk_header(hunk)
    );
    for (index, line) in hunk.lines.iter().enumerate() {
        // `\ No newline at end of file` markers are dropped, as Stage
        // drops them: the typed line already carries the flag, and the
        // marker is not content.
        if index > 0 {
            out.push('\n');
        }
        let prefix = match line.kind {
            LineKind::Add => '+',
            LineKind::Delete => '-',
            LineKind::Context => ' ',
        };
        let old_text = line.old_line.map_or_else(String::new, |n| n.to_string());
        let new_text = line.new_line.map_or_else(String::new, |n| n.to_string());
        out.push_str(&format!(
            "{old_text:>width$} {new_text:>width$} |{prefix}{}",
            line.content,
            width = width
        ));
    }
    out
}

/// Render `scope` as the deterministic prep text artifact.
///
/// Sections, in order:
///
/// 1. `=== STATS ===` over *all* snapshot files (ignored included):
///    counts, +/- totals, and sorted-unique extensions
///    (`Stats: N files, +A/-D lines (ext1, ext2)`; the parenthesised list
///    is omitted when no file has an extension).
/// 2. `=== COMMIT MESSAGES ===` plus `git log --oneline
///    <merge_base>..<head>` (empty body when merge-base equals head).
/// 3. `=== IGNORED FILES ===`, one path per line — omitted when empty.
///    OpenFox deviation: the IR inventory must cover ignored files, where
///    Stage's prep omits them entirely.
/// 4. `=== HUNKS ===`: per non-ignored file with hunks, per hunk a file
///    header, a hunk header, and dual-number lines
///    (`{old:>w} {new:>w} |{prefix}{content}`, missing side blank-padded).
///    Non-ignored binary files emit the file header (with `oldStart: 0`,
///    there being no hunk to take it from) plus a `[binary]` line.
/// 5. `=== ADDITIONAL INSTRUCTIONS ===` plus `extra_instructions`
///    verbatim, when it is `Some` and non-empty.
///
/// # Errors
/// [`DiffError::GitFailed`]/[`DiffError::InvalidRepo`] when the commit-log
/// lookup cannot run.
pub fn format_prep(
    scope: &ResolvedScope,
    repo: &Path,
    extra_instructions: Option<&str>,
) -> Result<String, DiffError> {
    let files = &scope.snapshot.files;
    let total_added: u64 = files.iter().map(|file| u64::from(file.additions)).sum();
    let total_deleted: u64 = files.iter().map(|file| u64::from(file.deletions)).sum();
    let extensions: BTreeSet<String> = files
        .iter()
        .filter_map(|file| {
            Path::new(&file.path)
                .extension()
                .and_then(|ext| ext.to_str())
                .map(ToOwned::to_owned)
        })
        .collect();
    let stats_line = if extensions.is_empty() {
        format!(
            "Stats: {} files, +{}/-{} lines",
            files.len(),
            total_added,
            total_deleted
        )
    } else {
        let list: Vec<&str> = extensions.iter().map(String::as_str).collect();
        format!(
            "Stats: {} files, +{}/-{} lines ({})",
            files.len(),
            total_added,
            total_deleted,
            list.join(", ")
        )
    };

    let commit_messages = if scope.merge_base_sha == scope.head_sha {
        String::new()
    } else {
        git::log_oneline(repo, &scope.merge_base_sha, &scope.head_sha)?
    };

    // Deviation: Stage's prep filters ignored files out with no trace, but
    // OpenFox's IR inventory must cover them, so they are listed here.
    let ignored_paths: Vec<&str> = files
        .iter()
        .filter(|file| file.ignored)
        .map(|file| file.path.as_str())
        .collect();

    let mut hunk_blocks: Vec<String> = Vec::new();
    for file in files {
        if file.ignored {
            continue;
        }
        if file.binary {
            // Deviation: Stage emits nothing for binary files (no hunks);
            // the marker keeps them visible in the canonical artifact.
            hunk_blocks.push(format!("{}\n[binary]", file_header(file, 0)));
            continue;
        }
        for hunk in &file.hunks {
            hunk_blocks.push(format_hunk_block(file, hunk));
        }
    }
    let formatted_hunks = hunk_blocks.join("\n\n");

    let mut sections: Vec<String> = vec![
        "=== STATS ===".to_owned(),
        stats_line,
        String::new(),
        "=== COMMIT MESSAGES ===".to_owned(),
        commit_messages,
        String::new(),
    ];
    if !ignored_paths.is_empty() {
        sections.push("=== IGNORED FILES ===".to_owned());
        sections.extend(ignored_paths.iter().map(|path| (*path).to_owned()));
        sections.push(String::new());
    }
    sections.push("=== HUNKS ===".to_owned());
    sections.push(formatted_hunks);

    let mut content = sections.join("\n");
    if let Some(extra) = extra_instructions
        && !extra.is_empty()
    {
        content.push_str("\n\n=== ADDITIONAL INSTRUCTIONS ===\n");
        content.push_str(extra);
    }
    Ok(content)
}

/// Format a snapshot-only prep artifact (no repository access, hence an
/// empty COMMIT MESSAGES section) for in-process consumers such as the
/// Mode B provider prompt, which already holds a snapshot.
#[must_use]
pub fn format_prep_snapshot(snapshot: &crate::DiffSnapshot) -> String {
    let scope = ResolvedScope {
        kind: crate::scope::ScopeKind::Committed,
        working_tree_ref: None,
        base_sha: snapshot.base_sha.clone(),
        head_sha: snapshot.head_sha.clone(),
        merge_base_sha: snapshot.head_sha.clone(),
        snapshot: snapshot.clone(),
        skipped_untracked: 0,
    };
    format_prep(&scope, Path::new("."), None).unwrap_or_default()
}
