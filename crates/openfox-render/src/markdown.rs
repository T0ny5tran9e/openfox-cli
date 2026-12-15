//! Escape-first Markdown writer for prose fields (plan D5).
//!
//! Only prose fields (chapter summaries, prologue prose, risk context,
//! finding bodies) go through this writer; titles, ids, paths, and URLs
//! stay on plain [`escape_html`]. Raw HTML in a prose field becomes
//! visible escaped text, never markup. Links must pass the
//! [`safe_href`] allowlist or the `href` is dropped. Images render as
//! their alt text only. Fenced `mermaid` blocks render as styled
//! `<pre class="mermaid-source">` source (D6: no JS, no SVG).

use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, LinkType, Options, Parser, Tag, TagEnd};

use crate::escaping::escape_html;

/// Render Markdown `text` to a safe HTML fragment.
pub(crate) fn render_markdown(text: &str) -> String {
    let options =
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS;
    let mut out = String::with_capacity(text.len() + 64);
    let mut code_block: Option<CodeBlockState> = None;
    let mut image_depth: usize = 0;
    let mut in_table_head = false;

    for event in Parser::new_ext(text, options) {
        match event {
            Event::Start(tag) => {
                if let Some(state) = code_block.as_mut() {
                    // Only Text events carry code content; ignore anything else.
                    let _ = state;
                    continue;
                }
                match tag {
                    Tag::Paragraph => {
                        if image_depth == 0 {
                            out.push_str("<p>");
                        }
                    }
                    Tag::Heading { level, .. } => {
                        if image_depth == 0 {
                            out.push_str(&format!("<{}>", heading_tag(level)));
                        }
                    }
                    Tag::BlockQuote(_) => {
                        if image_depth == 0 {
                            out.push_str("<blockquote>");
                        }
                    }
                    Tag::CodeBlock(kind) => {
                        code_block = Some(CodeBlockState::from_kind(&kind));
                    }
                    Tag::HtmlBlock => {}
                    Tag::List(start) => {
                        if image_depth == 0 {
                            match start {
                                Some(first) if first != 1 => {
                                    out.push_str(&format!("<ol start=\"{first}\">"));
                                }
                                Some(_) => out.push_str("<ol>"),
                                None => out.push_str("<ul>"),
                            }
                        }
                    }
                    Tag::Item => {
                        if image_depth == 0 {
                            out.push_str("<li>");
                        }
                    }
                    Tag::FootnoteDefinition(_) => {
                        if image_depth == 0 {
                            out.push_str("<div>");
                        }
                    }
                    Tag::DefinitionList => {
                        if image_depth == 0 {
                            out.push_str("<dl>");
                        }
                    }
                    Tag::DefinitionListTitle => {
                        if image_depth == 0 {
                            out.push_str("<dt>");
                        }
                    }
                    Tag::DefinitionListDefinition => {
                        if image_depth == 0 {
                            out.push_str("<dd>");
                        }
                    }
                    Tag::Table(_) => {
                        if image_depth == 0 {
                            out.push_str("<table>");
                        }
                    }
                    Tag::TableHead => {
                        if image_depth == 0 {
                            out.push_str("<thead><tr>");
                        }
                        in_table_head = true;
                    }
                    Tag::TableRow => {
                        if image_depth == 0 {
                            out.push_str("<tr>");
                        }
                    }
                    Tag::TableCell => {
                        if image_depth == 0 {
                            let cell = if in_table_head { "th" } else { "td" };
                            out.push_str(&format!("<{cell}>"));
                        }
                    }
                    Tag::Emphasis => {
                        if image_depth == 0 {
                            out.push_str("<em>");
                        }
                    }
                    Tag::Strong => {
                        if image_depth == 0 {
                            out.push_str("<strong>");
                        }
                    }
                    Tag::Strikethrough => {
                        if image_depth == 0 {
                            out.push_str("<del>");
                        }
                    }
                    Tag::Superscript => {
                        if image_depth == 0 {
                            out.push_str("<sup>");
                        }
                    }
                    Tag::Subscript => {
                        if image_depth == 0 {
                            out.push_str("<sub>");
                        }
                    }
                    Tag::Link {
                        link_type,
                        dest_url,
                        ..
                    } => {
                        if image_depth == 0 {
                            match safe_href(&dest_url, link_type) {
                                Some(href) => {
                                    out.push_str(&format!("<a href=\"{}\">", escape_html(&href)));
                                }
                                None => out.push_str("<a>"),
                            }
                        }
                    }
                    Tag::Image { .. } => {
                        // Alt text only: children render as plain text.
                        image_depth += 1;
                    }
                    Tag::MetadataBlock(_) => {}
                }
            }
            Event::End(end) => {
                if let Some(state) = code_block.take_if(|_| end == TagEnd::CodeBlock) {
                    out.push_str(&state.render());
                    continue;
                }
                if code_block.is_some() {
                    continue;
                }
                match end {
                    TagEnd::Paragraph => {
                        if image_depth == 0 {
                            out.push_str("</p>\n");
                        }
                    }
                    TagEnd::Heading(level) => {
                        if image_depth == 0 {
                            out.push_str(&format!("</{}>\n", heading_tag(level)));
                        }
                    }
                    TagEnd::BlockQuote(_) => {
                        if image_depth == 0 {
                            out.push_str("</blockquote>\n");
                        }
                    }
                    TagEnd::CodeBlock => {}
                    TagEnd::HtmlBlock => {}
                    TagEnd::List(ordered) => {
                        if image_depth == 0 {
                            out.push_str(if ordered { "</ol>\n" } else { "</ul>\n" });
                        }
                    }
                    TagEnd::Item => {
                        if image_depth == 0 {
                            out.push_str("</li>\n");
                        }
                    }
                    TagEnd::FootnoteDefinition => {
                        if image_depth == 0 {
                            out.push_str("</div>\n");
                        }
                    }
                    TagEnd::DefinitionList => {
                        if image_depth == 0 {
                            out.push_str("</dl>\n");
                        }
                    }
                    TagEnd::DefinitionListTitle => {
                        if image_depth == 0 {
                            out.push_str("</dt>\n");
                        }
                    }
                    TagEnd::DefinitionListDefinition => {
                        if image_depth == 0 {
                            out.push_str("</dd>\n");
                        }
                    }
                    TagEnd::Table => {
                        if image_depth == 0 {
                            out.push_str("</table>\n");
                        }
                    }
                    TagEnd::TableHead => {
                        if image_depth == 0 {
                            out.push_str("</tr></thead>");
                        }
                        in_table_head = false;
                    }
                    TagEnd::TableRow => {
                        if image_depth == 0 {
                            out.push_str("</tr>\n");
                        }
                    }
                    TagEnd::TableCell => {
                        if image_depth == 0 {
                            out.push_str(if in_table_head { "</th>" } else { "</td>" });
                        }
                    }
                    TagEnd::Emphasis => {
                        if image_depth == 0 {
                            out.push_str("</em>");
                        }
                    }
                    TagEnd::Strong => {
                        if image_depth == 0 {
                            out.push_str("</strong>");
                        }
                    }
                    TagEnd::Strikethrough => {
                        if image_depth == 0 {
                            out.push_str("</del>");
                        }
                    }
                    TagEnd::Superscript => {
                        if image_depth == 0 {
                            out.push_str("</sup>");
                        }
                    }
                    TagEnd::Subscript => {
                        if image_depth == 0 {
                            out.push_str("</sub>");
                        }
                    }
                    TagEnd::Link => {
                        if image_depth == 0 {
                            out.push_str("</a>");
                        }
                    }
                    TagEnd::Image => {
                        image_depth = image_depth.saturating_sub(1);
                    }
                    TagEnd::MetadataBlock(_) => {}
                }
            }
            Event::Text(text) => {
                if let Some(state) = code_block.as_mut() {
                    state.buffer.push_str(&text);
                } else {
                    out.push_str(&escape_html(&text));
                }
            }
            Event::Code(text) => {
                if let Some(state) = code_block.as_mut() {
                    state.buffer.push_str(&text);
                } else if image_depth > 0 {
                    out.push_str(&escape_html(&text));
                } else {
                    out.push_str(&format!("<code>{}</code>", escape_html(&text)));
                }
            }
            Event::InlineMath(text) | Event::DisplayMath(text) => {
                if code_block.is_some() {
                    if let Some(state) = code_block.as_mut() {
                        state.buffer.push_str(&text);
                    }
                } else if image_depth > 0 {
                    out.push_str(&escape_html(&text));
                } else {
                    out.push_str(&format!("<code>{}</code>", escape_html(&text)));
                }
            }
            Event::Html(text) | Event::InlineHtml(text) => {
                if let Some(state) = code_block.as_mut() {
                    state.buffer.push_str(&text);
                } else {
                    out.push_str(&escape_html(&text));
                }
            }
            Event::FootnoteReference(label) => {
                if code_block.is_none() {
                    out.push_str(&escape_html(&label));
                }
            }
            Event::SoftBreak => {
                if code_block.is_none() && image_depth == 0 {
                    out.push('\n');
                }
            }
            Event::HardBreak => {
                if code_block.is_none() && image_depth == 0 {
                    out.push_str("<br>\n");
                }
            }
            Event::Rule => {
                if code_block.is_none() && image_depth == 0 {
                    out.push_str("<hr>\n");
                }
            }
            Event::TaskListMarker(checked) => {
                if code_block.is_none() && image_depth == 0 {
                    out.push_str("<input type=\"checkbox\" disabled");
                    if checked {
                        out.push_str(" checked");
                    }
                    out.push_str("> ");
                }
            }
        }
    }
    out
}

const fn heading_tag(level: HeadingLevel) -> &'static str {
    match level {
        HeadingLevel::H1 => "h1",
        HeadingLevel::H2 => "h2",
        HeadingLevel::H3 => "h3",
        HeadingLevel::H4 => "h4",
        HeadingLevel::H5 => "h5",
        HeadingLevel::H6 => "h6",
    }
}

struct CodeBlockState {
    language: Option<String>,
    buffer: String,
}

impl CodeBlockState {
    fn from_kind(kind: &CodeBlockKind<'_>) -> Self {
        let language = match kind {
            CodeBlockKind::Fenced(info) => {
                let first = info.split_whitespace().next().unwrap_or("");
                if first.is_empty() {
                    None
                } else {
                    Some(first.to_owned())
                }
            }
            CodeBlockKind::Indented => None,
        };
        Self {
            language,
            buffer: String::new(),
        }
    }

    fn render(&self) -> String {
        let escaped = escape_html(&self.buffer);
        match self.language.as_deref() {
            Some(lang) if lang.eq_ignore_ascii_case("mermaid") => {
                format!(
                    "<pre class=\"mermaid-source\" lang=\"mermaid\"><code>{escaped}</code></pre>\n"
                )
            }
            Some(lang) => {
                let safe_lang: String = lang
                    .chars()
                    .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '+' | '.'))
                    .collect();
                if safe_lang.is_empty() {
                    format!("<pre><code>{escaped}</code></pre>\n")
                } else {
                    format!(
                        "<pre><code class=\"language-{}\">{escaped}</code></pre>\n",
                        escape_html(&safe_lang)
                    )
                }
            }
            None => format!("<pre><code>{escaped}</code></pre>\n"),
        }
    }
}

/// Allowlist for link destinations (D5): `#fragment`, relative
/// references with no scheme, and absolute `http`/`https`/`mailto`
/// URLs. The scheme check runs on a copy with every C0 control and
/// whitespace character removed, so `java\tscript:` or
/// `\u{1}javascript:` cannot smuggle a scheme past it; the cleaned
/// value is what gets emitted. Protocol-relative (`//host`) and
/// backslash variants are rejected. Anything else drops the `href`.
fn safe_href(dest: &str, link_type: LinkType) -> Option<String> {
    if link_type == LinkType::Email {
        let cleaned: String = dest
            .chars()
            .filter(|ch| !ch.is_control() && !ch.is_whitespace())
            .collect();
        if cleaned.contains('@') && !cleaned.contains(':') {
            return Some(format!("mailto:{cleaned}"));
        }
        return safe_href_cleaned(&cleaned);
    }
    let cleaned: String = dest
        .chars()
        .filter(|ch| !ch.is_control() && !ch.is_whitespace())
        .collect();
    safe_href_cleaned(&cleaned)
}

fn safe_href_cleaned(cleaned: &str) -> Option<String> {
    if cleaned.is_empty() {
        return None;
    }
    if let Some(rest) = cleaned.strip_prefix('#') {
        // Fragment-only reference; a second leading '#' is harmless text.
        let _ = rest;
        return Some(cleaned.to_owned());
    }
    let bytes = cleaned.as_bytes();
    if bytes.len() >= 2
        && matches!(
            (bytes[0], bytes[1]),
            (b'/', b'/') | (b'\\', b'\\') | (b'/', b'\\') | (b'\\', b'/')
        )
    {
        return None;
    }
    // A scheme is present when ':' appears before any '/', '?', or '#'.
    for (index, ch) in cleaned.char_indices() {
        match ch {
            ':' => {
                let scheme = &cleaned[..index];
                let valid_scheme = !scheme.is_empty()
                    && scheme
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_alphabetic())
                    && scheme
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
                if !valid_scheme {
                    return None;
                }
                let lower = scheme.to_ascii_lowercase();
                if matches!(lower.as_str(), "http" | "https" | "mailto") {
                    return Some(cleaned.to_owned());
                }
                return None;
            }
            '/' | '?' => break,
            _ => {}
        }
    }
    Some(cleaned.to_owned())
}
