//! Single-file HTML rendering of a Review IR document (spec §11.1/§11.4/§11.5).
//!
//! The emitted document is one self-contained file: server-rendered semantic
//! sections, the Review IR embedded in a never-executed
//! `<script type="application/json" id="review-data">` block, one inline
//! `<style>` block, two inline executable `<script>` blocks (review.js,
//! then feedback.js — Todo 18 wiring; feedback reads
//! `window.__openfoxReview` lazily, so order is safe), and one inline
//! SVG icon. There are no external references.
//!
//! Shell hooks for Todo 16 (navigation/filters/diff viewer):
//! - header `#review-header` (class `review-header`), meta rows `.review-meta`
//! - `#summary`, `#risk-overview`, `#files` sections
//! - chapter sections `section.chapter[id="chapter-<chapter id>"]`
//! - finding cards `article.finding.severity-<level>[id="finding-<finding id>"]`
//!   with `data-finding-id`, `data-severity`, `data-file-path`, `data-side`
//! - orphan findings (not referenced by any chapter) under `#orphan-findings`
//! - `#review-data` holds the IR JSON; the executable script parses it into
//!   `window.__openfoxReview` and sets `data-review-ready` on `<html>`
//!
//! Todo 16 hooks: skip link, `nav#chapter-nav` (server-rendered anchors +
//! `#keyboard-help` legend), `#findings-summary` severity filters
//! (`data-severity-filter`, `#filter-status`), `aside#finding-detail`
//! detail panel, `section#diff-viewer` with per-file
//! `section.diff-file[id="file-<slug>"]`, finding action buttons
//! `.finding-select` and source links `.finding-source-link`.
//! [`render_with_diff`] additionally embeds the diff snapshot in a second
//! never-executed block `script#diff-data[type="application/json"]`
//! (parsed into `window.__openfoxDiff`) and shows the caller-supplied
//! generation in the header; [`render`] keeps the Todo 15 output shape
//! (no diff block, no generation row — never fabricated).
//!
//! Export safety (spec §11.4/§11.5): every IR-derived string is HTML-escaped
//! as text or attribute content; IR strings are never used as `href`/`src`
//! values. The embedded JSON has `<`, `>`, and `&` unicode-escaped so no
//! payload can break out of the data block. The CSP meta is hash-only
//! (`default-src 'none'` plus `sha256-` hashes over the exact emitted style
//! and script bytes); it contains no `'unsafe-inline'`. The executable
//! script registers listeners with `addEventListener` only.
//!
//! Credential rule (spec §11.4 "Do not place GitHub credentials… in the
//! page", §11.5 "The page must not contain a GitHub token"): rendering is
//! refused fail-closed. If the serialized IR contains a credential-shaped
//! string (GitHub token prefixes, AWS access-key shape, `Bearer` tokens,
//! JWT-like tokens), [`render`] returns [`RenderError::CredentialLike`]
//! without emitting a document and without echoing the matched value.

use std::collections::{BTreeMap, BTreeSet};

use openfox_diff::DiffSnapshot;
use openfox_schema::{Finding, Review};
use thiserror::Error;

mod chrome;
mod credentials;
mod diff_html;
mod escaping;
mod sections;

use credentials::credential_pattern;
use escaping::{escape_html, neutralize_json, sha256_base64};
use sections::{finding_html, push_files, push_header, push_summary};

const CSS: &str = include_str!("../assets/review.css");
const SCRIPT: &str = include_str!("../assets/review.js");
const FEEDBACK_SCRIPT: &str = include_str!("../assets/feedback.js");

/// Errors raised while rendering a Review document.
#[derive(Debug, Error)]
pub enum RenderError {
    /// The IR contains a credential-shaped string; rendering refused.
    /// The matched secret is never included in this error.
    #[error("credential-like string detected in review IR ({pattern}); refusing to render")]
    CredentialLike {
        /// Short label of the matched pattern family, e.g. "GitHub token prefix".
        pattern: &'static str,
    },
    /// The IR could not be serialized to JSON.
    #[error("failed to serialize review IR: {0}")]
    Serialize(#[from] serde_json::Error),
}

/// Render `review` as one self-contained HTML document (IR only).
pub fn render(review: &Review) -> Result<String, RenderError> {
    render_with_diff(review, None, None)
}

/// Render `review` with an optional diff snapshot and generation.
///
/// The snapshot is embedded in a second `application/json` data block
/// (`id="diff-data"`, same breakout neutralization and credential scan
/// as the IR block) for the JS diff viewer; nothing here executes it.
/// `generation` is shown in the header only when supplied by the
/// caller — it is never derived or fabricated.
pub fn render_with_diff(
    review: &Review,
    diff: Option<&DiffSnapshot>,
    generation: Option<u64>,
) -> Result<String, RenderError> {
    let json = serde_json::to_string(review)?;
    if let Some(pattern) = credential_pattern(&json) {
        return Err(RenderError::CredentialLike { pattern });
    }
    let diff_block = match diff {
        Some(snapshot) => {
            let diff_json = diff_html::diff_json(snapshot)?;
            if let Some(pattern) = credential_pattern(&diff_json) {
                return Err(RenderError::CredentialLike { pattern });
            }
            Some(neutralize_json(&diff_json))
        }
        None => None,
    };
    let has_diff = diff.is_some();
    let data_block = neutralize_json(&json);
    let csp = format!(
        "default-src 'none'; script-src 'sha256-{}' 'sha256-{}'; style-src 'sha256-{}'; \
         base-uri 'none'; form-action 'none'",
        sha256_base64(SCRIPT),
        sha256_base64(FEEDBACK_SCRIPT),
        sha256_base64(CSS),
    );

    let mut out =
        String::with_capacity(json.len() + CSS.len() + SCRIPT.len() + FEEDBACK_SCRIPT.len() + 4096);
    out.push_str(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n\
         <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n",
    );
    out.push_str(&format!(
        "<meta http-equiv=\"Content-Security-Policy\" content=\"{csp}\">\n"
    ));
    out.push_str(&format!(
        "<title>{}</title>\n",
        escape_html(&review.summary.title)
    ));
    out.push_str(&format!("<style>{CSS}</style>\n</head>\n<body>\n"));

    chrome::push_skip_link(&mut out);
    push_header(&mut out, review, generation);
    out.push_str("<div class=\"review-layout\">\n");
    chrome::push_nav(&mut out, review);
    out.push_str("<main class=\"review-main\" id=\"review-main\">\n");
    push_summary(&mut out, review);
    push_files(&mut out, review);
    chrome::push_filters_and_detail(&mut out, review);
    diff_html::push_diff_viewer(&mut out, diff);

    let by_id: BTreeMap<&str, &Finding> = review
        .findings
        .iter()
        .map(|finding| (finding.id.as_str(), finding))
        .collect();
    let mut referenced: BTreeSet<&str> = BTreeSet::new();
    for chapter in &review.chapters {
        out.push_str(&format!(
            "<section class=\"chapter\" id=\"chapter-{}\">\n",
            escape_html(&chapter.id)
        ));
        out.push_str(&format!(
            "<h2 class=\"chapter-title\">{}</h2>\n",
            escape_html(&chapter.title)
        ));
        out.push_str(&format!(
            "<p class=\"chapter-summary\">{}</p>\n",
            escape_html(&chapter.summary)
        ));
        out.push_str(&format!(
            "<p class=\"chapter-risk\">Risk: {}</p>\n",
            escape_html(&chapter.risk)
        ));
        if !chapter.file_paths.is_empty() {
            let paths: Vec<String> = chapter
                .file_paths
                .iter()
                .map(|path| escape_html(path))
                .collect();
            out.push_str(&format!(
                "<p class=\"chapter-files\">{}</p>\n",
                paths.join(", ")
            ));
        }
        for finding_id in &chapter.finding_ids {
            referenced.insert(finding_id.as_str());
            if let Some(finding) = by_id.get(finding_id.as_str()) {
                out.push_str(&finding_html(finding, has_diff));
            }
        }
        out.push_str("</section>\n");
    }

    let orphans: Vec<&Finding> = review
        .findings
        .iter()
        .filter(|finding| !referenced.contains(finding.id.as_str()))
        .collect();
    if !orphans.is_empty() {
        out.push_str("<section class=\"orphan-findings\" id=\"orphan-findings\">\n");
        out.push_str("<h2>Findings</h2>\n");
        for finding in orphans {
            out.push_str(&finding_html(finding, has_diff));
        }
        out.push_str("</section>\n");
    }

    out.push_str("</main>\n</div>\n");
    out.push_str(&format!(
        "<script type=\"application/json\" id=\"review-data\">{data_block}</script>\n"
    ));
    if let Some(diff_block) = &diff_block {
        out.push_str(&format!(
            "<script type=\"application/json\" id=\"diff-data\">{diff_block}</script>\n"
        ));
    }
    out.push_str(&format!(
        "<script>{SCRIPT}</script>\n<script>{FEEDBACK_SCRIPT}</script>\n</body>\n</html>\n"
    ));
    Ok(out)
}
