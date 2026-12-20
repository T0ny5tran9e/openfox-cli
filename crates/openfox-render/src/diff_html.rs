//! Diff-data serialization and server-rendered diff viewer markup.
//!
//! The typed [`DiffSnapshot`] carries no `Serialize` derive (openfox-diff is a
//! read-only consumer here), so this module maps it onto a plain
//! `serde_json::Value` shape consumed by `assets/review.js`:
//! `{base_sha, head_sha, files:[{path, previous_path, status, additions,
//! deletions, binary, hunks:[{old_start, old_count, new_start, new_count,
//! lines:[{kind, content, old_line, new_line, no_newline_at_eof}]}]}]}`.
//! Line kinds serialize as `context` / `add` / `delete`.
//!
//! Server markup mirrors the JS-built viewer (same ids/classes) so anchors
//! resolve without script: file sections `section.diff-file[id="file-<slug>"]`
//! and line rows `tr.diff-line[id="diff-line-<slug>-<old|new>-<n>"]`.

use openfox_diff::{ChangedFile, DiffSnapshot, LineKind};

use crate::escaping::escape_html;

/// Stable slug for a repository path, shared verbatim with `slugifyPath`
/// in `assets/review.js`: ASCII-lowercase alphanumerics kept, every other
/// run becomes one `-`, leading/trailing `-` trimmed, empty becomes `file`.
pub(crate) fn slugify_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for ch in path.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "file".to_owned()
    } else {
        out
    }
}

fn kind_label(kind: LineKind) -> &'static str {
    match kind {
        LineKind::Context => "context",
        LineKind::Add => "add",
        LineKind::Delete => "delete",
    }
}

fn kind_sign(kind: LineKind) -> &'static str {
    match kind {
        LineKind::Context => " ",
        LineKind::Add => "+",
        LineKind::Delete => "-",
    }
}

fn kind_class(kind: LineKind) -> &'static str {
    match kind {
        LineKind::Context => "diff-context",
        LineKind::Add => "diff-add",
        LineKind::Delete => "diff-delete",
    }
}

/// Serialize a snapshot to the JSON embedded in the `diff-data` block.
pub(crate) fn diff_json(snapshot: &DiffSnapshot) -> Result<String, serde_json::Error> {
    let files: Vec<serde_json::Value> = snapshot.files.iter().map(file_json).collect();
    let value = serde_json::json!({
        "base_sha": snapshot.base_sha,
        "head_sha": snapshot.head_sha,
        "files": files,
    });
    serde_json::to_string(&value)
}

fn file_json(file: &ChangedFile) -> serde_json::Value {
    let hunks: Vec<serde_json::Value> = file
        .hunks
        .iter()
        .map(|hunk| {
            let lines: Vec<serde_json::Value> = hunk
                .lines
                .iter()
                .map(|line| {
                    serde_json::json!({
                        "kind": kind_label(line.kind),
                        "content": line.content,
                        "old_line": line.old_line,
                        "new_line": line.new_line,
                        "no_newline_at_eof": line.no_newline_at_eof,
                    })
                })
                .collect();
            serde_json::json!({
                "old_start": hunk.old_start,
                "old_count": hunk.old_count,
                "new_start": hunk.new_start,
                "new_count": hunk.new_count,
                "lines": lines,
            })
        })
        .collect();
    serde_json::json!({
        "path": file.path,
        "previous_path": file.previous_path,
        "status": file.status.as_str(),
        "additions": file.additions,
        "deletions": file.deletions,
        "binary": file.binary,
        "hunks": hunks,
    })
}

/// Server-rendered diff viewer (progressive fallback; the executable
/// script rebuilds the same structure from the `diff-data` block).
pub(crate) fn push_diff_viewer(out: &mut String, snapshot: Option<&DiffSnapshot>) {
    out.push_str(
        "<section class=\"diff-viewer\" id=\"diff-viewer\" aria-label=\"File-by-file diff\">\n",
    );
    out.push_str("<h2>Diff viewer</h2>\n");
    match snapshot {
        None => {
            out.push_str("<p class=\"diff-empty\">No diff data embedded in this artifact.</p>\n");
        }
        Some(snapshot) if snapshot.files.is_empty() => {
            out.push_str("<p class=\"diff-empty\">No changed files in this diff.</p>\n");
        }
        Some(snapshot) => {
            for file in &snapshot.files {
                push_diff_file(out, file);
            }
        }
    }
    out.push_str("</section>\n");
}

fn push_diff_file(out: &mut String, file: &ChangedFile) {
    let slug = slugify_path(&file.path);
    out.push_str(&format!(
        "<section class=\"diff-file\" id=\"file-{slug}\" tabindex=\"-1\" data-file-path=\"{}\">\n",
        escape_html(&file.path)
    ));
    let title = match &file.previous_path {
        Some(previous) => format!(
            "{} \u{2192} {}",
            escape_html(previous),
            escape_html(&file.path)
        ),
        None => escape_html(&file.path),
    };
    out.push_str(&format!("<h3 class=\"diff-file-title\">{title}</h3>\n"));
    out.push_str(&format!(
        "<p class=\"diff-file-meta\"><span class=\"diff-status\">{}</span> \
         <span class=\"diff-stats\">+{} -{}</span></p>\n",
        escape_html(file.status.as_str()),
        file.additions,
        file.deletions,
    ));
    if file.binary {
        out.push_str(
            "<p class=\"diff-binary-note\">Binary file \u{2014} no text diff available.</p>\n",
        );
    } else if file.hunks.is_empty() {
        out.push_str("<p class=\"diff-empty-note\">No text hunks for this file.</p>\n");
    } else {
        for hunk in &file.hunks {
            out.push_str(&format!(
                "<div class=\"diff-hunk\" id=\"hunk-{slug}-{}\" data-old-start=\"{}\" data-new-start=\"{}\">\
                 <p class=\"diff-hunk-header\">@@ -{},{} +{},{} @@</p>\n",
                hunk.old_start,
                hunk.old_start,
                hunk.new_start,
                hunk.old_start,
                hunk.old_count,
                hunk.new_start,
                hunk.new_count,
            ));
            out.push_str("<table class=\"diff-table\"><tbody>\n");
            for line in &hunk.lines {
                let (id_side, id_num) = match line.new_line {
                    Some(new) => ("new", new),
                    None => ("old", line.old_line.unwrap_or(0)),
                };
                out.push_str(&format!(
                    "<tr class=\"diff-line {}\" id=\"diff-line-{slug}-{id_side}-{id_num}\" \
                     data-kind=\"{}\" data-old-line=\"{}\" data-new-line=\"{}\">\
                     <td class=\"diff-lineno diff-old\">{}</td>\
                     <td class=\"diff-lineno diff-new\">{}</td>\
                     <td class=\"diff-sign\">{}</td>\
                     <td class=\"diff-content\">{}{}</td></tr>\n",
                    kind_class(line.kind),
                    kind_label(line.kind),
                    line.old_line.map_or_else(String::new, |n| n.to_string()),
                    line.new_line.map_or_else(String::new, |n| n.to_string()),
                    line.old_line.map_or_else(String::new, |n| n.to_string()),
                    line.new_line.map_or_else(String::new, |n| n.to_string()),
                    kind_sign(line.kind),
                    escape_html(&line.content),
                    if line.no_newline_at_eof {
                        " <span class=\"diff-no-newline\">\\ No newline at end of file</span>"
                    } else {
                        ""
                    },
                ));
            }
            out.push_str("</tbody></table>\n</div>\n");
        }
    }
    out.push_str("</section>\n");
}
