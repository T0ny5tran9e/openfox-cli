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

fn additions_code_open(span: usize) -> String {
    format!(
        "<code data-additions=\"\" data-code=\"\" data-container-size=\"\" \
         style=\"grid-row: span {span}; --diffs-column-content-width: auto; \
         --diffs-column-width: auto; --diffs-column-number-width: 38px;\" \
         data-row-span=\"{span}\">"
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lang {
    Py,
    Js,
    Rs,
    Md,
    Json,
    Toml,
    Generic,
}

impl Lang {
    fn for_path(path: &str) -> Self {
        let ext = std::path::Path::new(path)
            .extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_ascii_lowercase);
        match ext.as_deref() {
            Some("py" | "pyi") => Self::Py,
            Some("ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs") => Self::Js,
            Some("rs") => Self::Rs,
            Some("md" | "markdown") => Self::Md,
            Some("json") => Self::Json,
            Some("toml") => Self::Toml,
            _ => Self::Generic,
        }
    }

    fn keywords(self) -> &'static [&'static str] {
        match self {
            Self::Py => &[
                "def", "class", "return", "if", "else", "elif", "for", "while", "import", "from",
                "as", "with", "try", "except", "finally", "raise", "pass", "None", "True", "False",
                "and", "or", "not", "in", "is", "async", "await", "lambda", "yield",
            ],
            Self::Js => &[
                "const", "let", "var", "function", "return", "if", "else", "for", "while",
                "import", "export", "from", "default", "class", "extends", "new", "typeof",
                "await", "async", "throw", "try", "catch", "finally",
            ],
            Self::Rs => &[
                "fn", "let", "mut", "pub", "struct", "enum", "impl", "use", "mod", "return", "if",
                "else", "for", "while", "loop", "match", "const", "static", "ref", "move", "type",
                "trait", "where", "as", "in", "crate", "self", "Self", "super", "unsafe", "async",
                "await",
            ],
            Self::Json | Self::Toml => &["true", "false", "null"],
            Self::Md | Self::Generic => &[],
        }
    }

    fn hash_comment(self) -> bool {
        matches!(self, Self::Py | Self::Toml | Self::Generic)
    }

    fn slash_comment(self) -> bool {
        matches!(self, Self::Js | Self::Rs | Self::Generic)
    }

    fn block_comment(self) -> bool {
        matches!(self, Self::Js | Self::Rs)
    }

    fn capitalized_type(self) -> bool {
        matches!(self, Self::Py | Self::Js | Self::Rs)
    }
}

fn find_subslice(haystack: &[char], needle: &[char]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn string_end(chars: &[char], i: usize, lang: Lang) -> Option<usize> {
    let quote = chars[i];
    if !matches!(quote, '\'' | '"' | '`') {
        return None;
    }
    if lang == Lang::Md && quote != '`' {
        return None;
    }
    if lang == Lang::Json && quote != '"' {
        return None;
    }
    if lang == Lang::Rs && quote == '\'' {
        // Char literal only (`'x'`, `'\n'`); a bare `'` starts a lifetime.
        if chars.get(i + 1) == Some(&'\\') && chars.get(i + 3) == Some(&'\'') {
            return Some(i + 4);
        }
        if chars.get(i + 2) == Some(&'\'') {
            return Some(i + 3);
        }
        return None;
    }
    if lang == Lang::Py
        && matches!(quote, '"' | '\'')
        && chars.get(i + 1) == Some(&quote)
        && chars.get(i + 2) == Some(&quote)
    {
        let mut j = i + 3;
        while j + 2 < chars.len() {
            if chars[j] == '\\' {
                j += 2;
                continue;
            }
            if chars[j] == quote && chars[j + 1] == quote && chars[j + 2] == quote {
                return Some(j + 3);
            }
            j += 1;
        }
        return None;
    }
    let mut j = i + 1;
    while j < chars.len() {
        match chars[j] {
            '\\' => j += 2,
            c if c == quote => return Some(j + 1),
            _ => j += 1,
        }
    }
    None
}

fn number_end(chars: &[char], i: usize) -> usize {
    let mut j = i;
    if chars[j] == '.' {
        j += 1;
    }
    if chars.get(j) == Some(&'0')
        && matches!(chars.get(j + 1), Some('x' | 'X' | 'o' | 'O' | 'b' | 'B'))
    {
        j += 2;
        while j < chars.len() && (chars[j].is_ascii_alphanumeric() || chars[j] == '_') {
            j += 1;
        }
        return j;
    }
    while j < chars.len() && (chars[j].is_ascii_digit() || chars[j] == '_') {
        j += 1;
    }
    if chars.get(j) == Some(&'.') && chars.get(j + 1).is_some_and(|n| n.is_ascii_digit()) {
        j += 1;
        while j < chars.len() && (chars[j].is_ascii_digit() || chars[j] == '_') {
            j += 1;
        }
    }
    if matches!(chars.get(j), Some('e' | 'E')) {
        let mut k = j + 1;
        if matches!(chars.get(k), Some('+' | '-')) {
            k += 1;
        }
        if chars.get(k).is_some_and(|n| n.is_ascii_digit()) {
            j = k;
            while j < chars.len() && (chars[j].is_ascii_digit() || chars[j] == '_') {
                j += 1;
            }
        }
    }
    j
}

/// Highlight one raw line: tokens are escaped first, then wrapped, so no
/// raw diff text can become markup. Rule order: comments, strings,
/// numbers, keywords/types. Line-local only (no multi-line state).
fn highlight_line(text: &str, lang: Lang) -> String {
    if text.trim().is_empty() {
        return escape_html(text);
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len() + 32);
    let push_span = |out: &mut String, class: &str, start: usize, end: usize| {
        let token: String = chars[start..end].iter().collect();
        out.push_str("<span class=\"");
        out.push_str(class);
        out.push_str("\">");
        out.push_str(&escape_html(&token));
        out.push_str("</span>");
    };
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        let next = chars.get(i + 1).copied();
        if (lang.hash_comment() && c == '#')
            || (lang.slash_comment() && c == '/' && next == Some('/'))
        {
            push_span(&mut out, "tok-c", i, chars.len());
            break;
        }
        if lang.block_comment()
            && c == '/'
            && next == Some('*')
            && let Some(end) = find_subslice(&chars[i + 2..], &['*', '/']).map(|p| i + 2 + p + 2)
        {
            push_span(&mut out, "tok-c", i, end);
            i = end;
            continue;
        }
        if let Some(end) = string_end(&chars, i, lang) {
            push_span(&mut out, "tok-s", i, end);
            i = end;
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && next.is_some_and(|n| n.is_ascii_digit())) {
            let end = number_end(&chars, i);
            push_span(&mut out, "tok-n", i, end);
            i = end;
            continue;
        }
        if c.is_alphabetic() || c == '_' || c == '$' {
            let start = i;
            while i < chars.len()
                && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '$')
            {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let class = if lang.keywords().contains(&word.as_str()) {
                Some("tok-k")
            } else if lang.capitalized_type()
                && word.chars().next().is_some_and(char::is_uppercase)
                // PascalCase only: all-caps words (OLD/NEW constants) stay plain.
                && !(word.chars().count() > 1 && word.chars().all(char::is_uppercase))
            {
                Some("tok-t")
            } else {
                None
            };
            match class {
                Some(class) => {
                    out.push_str(&format!("<span class=\"{class}\">"));
                    out.push_str(&escape_html(&word));
                    out.push_str("</span>");
                }
                None => out.push_str(&escape_html(&word)),
            }
            continue;
        }
        let mut buf = [0u8; 4];
        out.push_str(&escape_html(c.encode_utf8(&mut buf)));
        i += 1;
    }
    out
}

fn hidden_attr(hidden: Option<(usize, usize)>) -> String {
    match hidden {
        // `data-collapsed-line` is the per-logical-line identity
        // (`{group}:{index}` within the group): the same logical line
        // carries the same value in every pane, so the template JS can
        // reveal <=20 logical lines per expand click across all panes.
        Some((group, index)) => {
            format!(
                " hidden data-collapsed-group=\"{group}\" data-collapsed-line=\"{group}:{index}\""
            )
        }
        None => String::new(),
    }
}

fn gutter_cell(
    number: u32,
    oi: usize,
    ni: usize,
    kind: &str,
    hidden: Option<(usize, usize)>,
) -> String {
    format!(
        "<div data-column-number=\"{number}\" data-line-index=\"{oi},{ni}\" \
         data-line-type=\"{kind}\"{hidden}><span data-line-number-content=\"\">{number}</span></div>",
        hidden = hidden_attr(hidden),
    )
}

#[allow(clippy::too_many_arguments)]
fn content_cell(
    line_number: u32,
    alt_line: u32,
    oi: usize,
    ni: usize,
    kind: &str,
    text: &str,
    hidden: Option<(usize, usize)>,
    lang: Lang,
) -> String {
    format!(
        "<div data-line=\"{line_number}\" data-alt-line=\"{alt_line}\" \
         data-line-index=\"{oi},{ni}\" data-line-type=\"{kind}\"{hidden}><span>{}</span></div>",
        highlight_line(text, lang),
        hidden = hidden_attr(hidden),
    )
}

/// One paired split row; each side names its source `(hunk, line)` pair.
#[derive(Clone, Copy)]
struct PairedRow {
    old: Option<(usize, usize)>,
    new: Option<(usize, usize)>,
}

fn line_at(file: &ChangedFile, at: (usize, usize)) -> &DiffLine {
    &file.hunks[at.0].lines[at.1]
}

/// Pair hunk lines into aligned rows: context pairs with itself, and each
/// run of deletions pairs positionally with the additions that follow it.
fn paired_rows(file: &ChangedFile) -> Vec<PairedRow> {
    let mut rows = Vec::new();
    let mut pending: Vec<(usize, usize)> = Vec::new();
    for (hunk_index, hunk) in file.hunks.iter().enumerate() {
        for (line_index, line) in hunk.lines.iter().enumerate() {
            let at = (hunk_index, line_index);
            match line.kind {
                LineKind::Delete => pending.push(at),
                LineKind::Add => {
                    if pending.is_empty() {
                        rows.push(PairedRow {
                            old: None,
                            new: Some(at),
                        });
                    } else {
                        let deleted = pending.remove(0);
                        rows.push(PairedRow {
                            old: Some(deleted),
                            new: Some(at),
                        });
                    }
                }
                LineKind::Context => {
                    for deleted in pending.drain(..) {
                        rows.push(PairedRow {
                            old: Some(deleted),
                            new: None,
                        });
                    }
                    rows.push(PairedRow {
                        old: Some(at),
                        new: Some(at),
                    });
                }
            }
        }
        for deleted in pending.drain(..) {
            rows.push(PairedRow {
                old: Some(deleted),
                new: None,
            });
        }
    }
    rows
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ExpandDir {
    Down,
    Up,
    Both,
}

struct Separator {
    group: usize,
    count: usize,
    dir: ExpandDir,
    first: bool,
    last: bool,
}

struct CollapsePlan {
    /// `(hunk, line)` of a hidden context line -> `(group, index within
    /// group)`. The index is per logical line, shared by every pane.
    hidden_group: std::collections::HashMap<(usize, usize), (usize, usize)>,
    /// Paired-row index -> separator emitted immediately before that row.
    separator_before_row: std::collections::HashMap<usize, Separator>,
}

/// Per hunk, collapse long context runs: a leading run keeps its last 4
/// lines (adjacent to the first change), a trailing run its first 4, and
/// a middle run 4 on each side (Pierre's expand-both shape; Pierre's
/// `context` default is 4 unchanged lines around each change). Deviation
/// from Pierre: hidden rows stay in the DOM (searchable) instead of
/// Pierre's buffer-only placeholder, and the template JS reveals them.
fn collapse_plan(file: &ChangedFile, rows: &[PairedRow]) -> CollapsePlan {
    let mut row_of: std::collections::HashMap<(usize, usize), usize> =
        std::collections::HashMap::new();
    for (index, row) in rows.iter().enumerate() {
        if let Some(at) = row.old {
            row_of.insert(at, index);
        }
    }
    let mut plan = CollapsePlan {
        hidden_group: std::collections::HashMap::new(),
        separator_before_row: std::collections::HashMap::new(),
    };
    let mut next_group = 0usize;
    let last_hunk = file.hunks.len().saturating_sub(1);
    for (hunk_index, hunk) in file.hunks.iter().enumerate() {
        let has_change = hunk.lines.iter().any(|line| line.kind != LineKind::Context);
        if !has_change {
            continue;
        }
        let mut start = 0usize;
        while start < hunk.lines.len() {
            if hunk.lines[start].kind != LineKind::Context {
                start += 1;
                continue;
            }
            let mut end = start + 1;
            while end < hunk.lines.len() && hunk.lines[end].kind == LineKind::Context {
                end += 1;
            }
            let len = end - start;
            let (hidden_range, sep_line, dir, last) = if start == 0 {
                (start..end.saturating_sub(4), start, ExpandDir::Down, false)
            } else if end == hunk.lines.len() {
                (
                    (start + 4).min(end)..end,
                    (start + 4).min(end.saturating_sub(1)),
                    ExpandDir::Up,
                    hunk_index == last_hunk,
                )
            } else {
                (
                    start + 4..end.saturating_sub(4),
                    start + 4,
                    ExpandDir::Both,
                    false,
                )
            };
            let count = hidden_range.len();
            if count > 0 {
                let group = next_group;
                next_group += 1;
                for (index_in_group, line_index) in hidden_range.enumerate() {
                    plan.hidden_group
                        .insert((hunk_index, line_index), (group, index_in_group));
                }
                if let Some(&row_index) = row_of.get(&(hunk_index, sep_line)) {
                    plan.separator_before_row.insert(
                        row_index,
                        Separator {
                            group,
                            count,
                            dir,
                            first: false,
                            last,
                        },
                    );
                }
            }
            let _ = len;
            start = end;
        }
    }
    if let Some(first_row) = plan.separator_before_row.keys().min().copied()
        && let Some(sep) = plan.separator_before_row.get_mut(&first_row)
    {
        sep.first = true;
    }
    plan
}

/// Pierre separator markup (v2 `files[].renderedHtml`), mirrored per pane:
/// leading runs expand down, trailing up, middle both. The text lives in
/// `data-separator-content`; Pierre's CSS shows the button only on the
/// deletions gutter in split mode, the other panes render the bar.
fn separator_cell(sep: &Separator) -> String {
    let dir_attr = match sep.dir {
        ExpandDir::Down => "data-expand-down=\"\"",
        ExpandDir::Up => "data-expand-up=\"\"",
        ExpandDir::Both => "data-expand-both=\"\"",
    };
    let first = if sep.first {
        " data-separator-first=\"\""
    } else {
        ""
    };
    let last = if sep.last {
        " data-separator-last=\"\""
    } else {
        ""
    };
    format!(
        "<div data-expand-index=\"{}\" data-separator=\"line-info\"{first}{last}> \
         <div data-separator-wrapper=\"\"><div {dir_attr} data-expand-button=\"\" role=\"button\"></div> \
         <div data-separator-content=\"\"><span data-unmodified-lines=\"\">{} unmodified lines</span></div></div></div>",
        sep.group, sep.count,
    )
}

/// Generate the Pierre-style split diff HTML for one file. Binary and
/// mode-only files (no hunks) yield an empty string.
pub(crate) fn rendered_html(file: &ChangedFile) -> String {
    let rows = paired_rows(file);
    if rows.is_empty() {
        return String::new();
    }
    let plan = collapse_plan(file, &rows);
    let lang = Lang::for_path(&file.path);
    // Displayed grid rows per pane: visible rows + one row per separator;
    // hidden rows are display:none via the template CSS `[hidden]` rule.
    let span = rows.len() - plan.hidden_group.len() + plan.separator_before_row.len();
    let mut code_open = code_open(span);
    // Template expand JS reads/bumps the current span via this attribute.
    code_open.insert_str(code_open.len() - 1, &format!(" data-row-span=\"{span}\""));
    let additions_open = additions_code_open(span);
    let (mut old_gutter, mut old_content, mut new_gutter, mut new_content) =
        (String::new(), String::new(), String::new(), String::new());
    let (mut last_old, mut last_new) = (0u32, 0u32);
    for (index, row) in rows.iter().enumerate() {
        let oi = index;
        let ni = index;
        if let Some(sep) = plan.separator_before_row.get(&index) {
            let cell = separator_cell(sep);
            old_gutter.push_str(&cell);
            old_content.push_str(&cell);
            new_gutter.push_str(&cell);
            new_content.push_str(&cell);
        }
        let old_line = row.old.map(|at| line_at(file, at));
        let new_line = row.new.map(|at| line_at(file, at));
        let alt_for_old = new_line.and_then(|line| line.new_line).unwrap_or(last_new);
        let alt_for_new = old_line.and_then(|line| line.old_line).unwrap_or(last_old);
        let hidden_for =
            |at: Option<(usize, usize)>| at.and_then(|key| plan.hidden_group.get(&key).copied());
        match old_line {
            Some(line) => {
                let kind = match line.kind {
                    LineKind::Delete => "change-deletion",
                    _ => "context",
                };
                let number = line.old_line.unwrap_or(0);
                let hidden = hidden_for(row.old);
                old_gutter.push_str(&gutter_cell(number, oi, ni, kind, hidden));
                old_content.push_str(&content_cell(
                    number,
                    alt_for_old,
                    oi,
                    ni,
                    kind,
                    &line.content,
                    hidden,
                    lang,
                ));
                last_old = number;
            }
            None => {
                old_gutter.push_str(gutter_buffer());
                old_content.push_str(content_buffer());
            }
        }
        match new_line {
            Some(line) => {
                let kind = match line.kind {
                    LineKind::Add => "change-addition",
                    _ => "context",
                };
                let number = line.new_line.unwrap_or(0);
                let hidden = hidden_for(row.new);
                new_gutter.push_str(&gutter_cell(number, oi, ni, kind, hidden));
                new_content.push_str(&content_cell(
                    number,
                    alt_for_new,
                    oi,
                    ni,
                    kind,
                    &line.content,
                    hidden,
                    lang,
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
         <div data-content=\"\" style=\"grid-row: span {span}\">{old_content}</div></code>\
         {additions_open}<div data-gutter=\"\" style=\"grid-row: span {span}\">{new_gutter}</div>\
         <div data-content=\"\" style=\"grid-row: span {span}\">{new_content}</div></code></pre>",
        code_open = code_open,
        additions_open = additions_open,
    )
}
