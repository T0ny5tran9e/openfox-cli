//! Per-file patch text and Pierre-style split `renderedHtml` for the
//! template's `files[]` run-data entries.
//!
//! The canonical review template (`assets/review-template.html`, derived
//! from the stage-cli single-page app) renders each file body by inserting
//! `renderedHtml` inside a `<diffs-container>`. We generate that markup
//! here from the typed [`ChangedFile`] hunks: four grid columns (old
//! gutter, old content, new gutter, new content) in the
//! `data-diff-type="split"` Pierre shape, with deletions paired against
//! following additions so both sides stay row-aligned. Diff text is
//! HTML-escaped into text nodes; nothing from the diff becomes markup.

use openfox_diff::{ChangedFile, DiffLine, LineKind};

use crate::escaping::escape_html;

/// Reconstruct the unified-diff patch text for one file (raw-diff tab).
pub(crate) fn patch_text(file: &ChangedFile) -> String {
    let previous = file.previous_path.as_deref().unwrap_or(&file.path);
    let mut out = format!("diff --git a/{previous} b/{}\n", file.path);
    if file.binary {
        out.push_str("Binary files differ\n");
        return out;
    }
    if previous != file.path {
        out.push_str(&format!(
            "rename from {previous}\nrename to {}\n",
            file.path
        ));
    }
    for hunk in &file.hunks {
        out.push_str(&format!(
            "@@ -{},{} +{},{} @@\n",
            hunk.old_start, hunk.old_count, hunk.new_start, hunk.new_count
        ));
        for line in &hunk.lines {
            let prefix = match line.kind {
                LineKind::Context => " ",
                LineKind::Add => "+",
                LineKind::Delete => "-",
            };
            out.push_str(prefix);
            out.push_str(&line.content);
            out.push('\n');
            if line.no_newline_at_eof {
                out.push_str("\\ No newline at end of file\n");
            }
        }
    }
    out
}

const PRE_OPEN: &str = "<pre data-background=\"\" data-diff=\"\" data-diff-type=\"split\" \
    data-indicators=\"classic\" data-interactive-line-numbers=\"\" data-overflow=\"wrap\" \
    style=\"--diffs-min-number-column-width-default: 2ch;\" tabindex=\"0\">";

fn code_open(span: usize) -> String {
    format!(
        "<code data-code=\"\" data-container-size=\"\" data-deletions=\"\" \
         style=\"grid-row: span {span}; --diffs-column-content-width: auto; \
         --diffs-column-width: auto; --diffs-column-number-width: 38px;\">"
    )
}

fn gutter_buffer() -> &'static str {
    "<div data-buffer-size=\"1\" data-gutter-buffer=\"buffer\" \
     style=\"grid-row: span 1;min-height:calc(1 * 1lh);\"></div>"
}

fn content_buffer() -> &'static str {
    "<div data-buffer-size=\"1\" data-content=\"\" \
     style=\"grid-row: span 1;min-height:calc(1 * 1lh);\"></div>"
}

fn gutter_cell(number: u32, oi: usize, ni: usize, kind: &str) -> String {
    format!(
        "<div data-column-number=\"{number}\" data-line-index=\"{oi},{ni}\" \
         data-line-type=\"{kind}\"><span data-line-number-content=\"\">{number}</span></div>"
    )
}

fn content_cell(
    line_number: u32,
    alt_line: u32,
    oi: usize,
    ni: usize,
    kind: &str,
    text: &str,
) -> String {
    format!(
        "<div data-line=\"{line_number}\" data-alt-line=\"{alt_line}\" \
         data-line-index=\"{oi},{ni}\" data-line-type=\"{kind}\"><span>{}</span></div>",
        escape_html(text)
    )
}

/// Pair hunk lines into aligned rows: context pairs with itself, and each
/// run of deletions pairs positionally with the additions that follow it.
fn paired_rows(file: &ChangedFile) -> Vec<(Option<&DiffLine>, Option<&DiffLine>)> {
    let mut rows = Vec::new();
    let mut pending: Vec<&DiffLine> = Vec::new();
    for hunk in &file.hunks {
        for line in &hunk.lines {
            match line.kind {
                LineKind::Delete => pending.push(line),
                LineKind::Add => {
                    if pending.is_empty() {
                        rows.push((None, Some(line)));
                    } else {
                        let deleted = pending.remove(0);
                        rows.push((Some(deleted), Some(line)));
                    }
                }
                LineKind::Context => {
                    for deleted in pending.drain(..) {
                        rows.push((Some(deleted), None));
                    }
                    rows.push((Some(line), Some(line)));
                }
            }
        }
        for deleted in pending.drain(..) {
            rows.push((Some(deleted), None));
        }
    }
    rows
}

/// Generate the Pierre-style split diff HTML for one file. Binary and
/// mode-only files (no hunks) yield an empty string.
pub(crate) fn rendered_html(file: &ChangedFile) -> String {
    let rows = paired_rows(file);
    if rows.is_empty() {
        return String::new();
    }
    let span = rows.len();
    let (mut old_gutter, mut old_content, mut new_gutter, mut new_content) =
        (String::new(), String::new(), String::new(), String::new());
    let (mut last_old, mut last_new) = (0u32, 0u32);
    for (index, (old, new)) in rows.iter().enumerate() {
        let oi = index;
        let ni = index;
        let alt_for_old = new.and_then(|line| line.new_line).unwrap_or(last_new);
        let alt_for_new = old.and_then(|line| line.old_line).unwrap_or(last_old);
        match old {
            Some(line) => {
                let kind = match line.kind {
                    LineKind::Delete => "change-deletion",
                    _ => "context",
                };
                let number = line.old_line.unwrap_or(0);
                old_gutter.push_str(&gutter_cell(number, oi, ni, kind));
                old_content.push_str(&content_cell(
                    number,
                    alt_for_old,
                    oi,
                    ni,
                    kind,
                    &line.content,
                ));
                last_old = number;
            }
            None => {
                old_gutter.push_str(gutter_buffer());
                old_content.push_str(content_buffer());
            }
        }
        match new {
            Some(line) => {
                let kind = match line.kind {
                    LineKind::Add => "change-addition",
                    _ => "context",
                };
                let number = line.new_line.unwrap_or(0);
                new_gutter.push_str(&gutter_cell(number, oi, ni, kind));
                new_content.push_str(&content_cell(
                    number,
                    alt_for_new,
                    oi,
                    ni,
                    kind,
                    &line.content,
                ));
                last_new = number;
            }
            None => {
                new_gutter.push_str(gutter_buffer());
                new_content.push_str(content_buffer());
            }
        }
    }
    format!(
        "{PRE_OPEN}{code_open}<div data-gutter=\"\" style=\"grid-row: span {span}\">{old_gutter}</div>\
         <div data-content=\"\" style=\"grid-row: span {span}\">{old_content}</div>\
         <div data-gutter=\"\" style=\"grid-row: span {span}\">{new_gutter}</div>\
         <div data-content=\"\" style=\"grid-row: span {span}\">{new_content}</div></code></pre>",
        code_open = code_open(span),
    )
}
