//! Single-file HTML rendering of a Review IR document through the
//! canonical review template (`assets/review-template.html`).
//!
//! The template is a single-page app: static chrome
//! (brand bar, tabs nav, status bar, help dialog), a loading
//! `<main id="app">`, a `<noscript>` stub, two inline `<style>` blocks,
//! one never-executed `<script type="application/json" id="run-data">`
//! data block, and one inline renderer script that builds the whole
//! review (overview, segments, files, raw diff, run data) from that
//! single JSON document. Rendering is token injection into the asset:
//! `@@OPENFOX_CSP@@` (hash-only CSP meta), `@@OPENFOX_TITLE@@` (escaped
//! summary title), `@@OPENFOX_NOSCRIPT@@` (escaped plain-text fallback),
//! and `@@OPENFOX_RUN_DATA@@` (the transformed run-data JSON from
//! [`run_data`], breakout-neutralized). Swapping the `#run-data` block
//! contents and calling `window.__openfoxRender()` re-renders the same
//! shell with new data, so data and content stay interchangeable
//! through one fixed template. Two further scripts are appended before
//! `</body>`: a shim copying `window.__ofxData.ir` to
//! `window.__openfoxReview`, then `assets/feedback.js`, which reads the
//! IR lazily for feedback capture/export.
//!
//! Export safety: the noscript/title strings are HTML-escaped as plain
//! text; IR strings are never emitted as `href`/`src` values by Rust.
//! The embedded JSON has `<`, `>`, and `&` unicode-escaped so no payload
//! can break out of the data block. The CSP meta keeps scripts
//! hash-only (`default-src 'none'` plus `sha256-` hashes over the exact
//! emitted script bytes — the template renderer, the shim, and
//! feedback.js, plus the vendored mermaid bundle when the review
//! carries a mermaid diagram to render client-side (see
//! [`render_with_diff_and_contents`]); `img-src data:` covers the template's data-URI
//! favicon). `style-src` allows inline styles: the template
//! carries inline `style` attributes throughout (hashes do
//! not apply to attributes without `'unsafe-hashes'`, and their values
//! are data-dependent), so enumerating hashes is impossible. Style
//! injection cannot execute script, and every attribute value the
//! template builds from data passes through its `esc()` quoting.
//!
//! Credential rule: rendering is refused fail-closed. If the serialized
//! run-data (IR plus generated patch/rendered diff text) contains a
//! credential-shaped string (GitHub token prefixes, AWS access-key
//! shape, `Bearer` tokens, JWT-like tokens), [`render`] returns
//! [`RenderError::CredentialLike`] without emitting a document and
//! without echoing the matched value.

//! The markdown renderer (`md` module, `assets/review-template.md`)
//! consumes the same run-data document and applies the same
//! credential refusal, so HTML and MD exports cannot disagree on
//! content.

use std::collections::BTreeMap;

use openfox_diff::DiffSnapshot;
use openfox_schema::Review;
use thiserror::Error;

mod credentials;
mod diff_html;
mod escaping;
mod html_check;
mod md;
mod run_data;

pub use html_check::validate_html_document;

use credentials::credential_pattern;
use escaping::{escape_html, neutralize_json, sha256_base64};

const TEMPLATE: &str = include_str!("../assets/review-template.html");
const MD_TEMPLATE: &str = include_str!("../assets/review-template.md");
const FEEDBACK_SCRIPT: &str = include_str!("../assets/feedback.js");
/// Vendored mermaid bundle (mermaid 11.15.0, MIT — see
/// `assets/mermaid-LICENSE.txt`). It assigns `globalThis.mermaid`, so
/// it injects as a classic inline script before the template renderer;
/// the renderer calls `mermaid.render` client-side for diagram slots
/// that carry source but no server-rendered `diagramSource`.
const MERMAID_SCRIPT: &str = include_str!("../assets/mermaid.min.js");
/// Copies the template renderer's raw IR onto the legacy global
/// `feedback.js` reads. Registered after the renderer's own
/// DOMContentLoaded handler, so `__ofxData` is already set.
const SHIM_SCRIPT: &str = "document.addEventListener(\"DOMContentLoaded\",function(){window.__openfoxReview=(window.__ofxData&&window.__ofxData.ir)||null;});";

const CSP_TOKEN: &str = "@@OPENFOX_CSP@@";
const TITLE_TOKEN: &str = "@@OPENFOX_TITLE@@";
const NOSCRIPT_TOKEN: &str = "@@OPENFOX_NOSCRIPT@@";
const RUN_DATA_TOKEN: &str = "@@OPENFOX_RUN_DATA@@";
const MERMAID_TOKEN: &str = "@@OPENFOX_MERMAID@@";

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
    /// The template asset is missing a required injection token.
    #[error("review template is missing required token {0}")]
    TemplateMissing(&'static str),
}

/// Old/new textual contents of one changed file, used to reconstruct
/// per-segment intermediate file views (see
/// [`render_with_diff_and_contents`]). `None` on a side means the file
/// has no content on that side (added/deleted) and is treated as empty.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileContents {
    /// File content at the base revision.
    pub old: Option<String>,
    /// File content at the head revision.
    pub new: Option<String>,
}

/// Reviewer view state echoed into the run-data `viewerState` block
/// (segments / key changes / files already marked as viewed).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RenderViewerState {
    /// IDs of segments marked as viewed.
    pub segment_ids: Vec<String>,
    /// IDs of key changes marked as reviewed.
    pub key_change_ids: Vec<String>,
    /// Paths of files marked as viewed.
    pub file_paths: Vec<String>,
}

/// Render `review` as one self-contained HTML document (IR only).
pub fn render(review: &Review) -> Result<String, RenderError> {
    render_with_diff(review, None, None)
}

/// Render `review` as a GitHub-flavored markdown document (IR only).
/// Consumes the same run-data document as the HTML renderer; see
/// [`render_md_with_diff_and_contents`].
pub fn render_md(review: &Review) -> Result<String, RenderError> {
    render_md_with_diff(review, None)
}

/// Render `review` as markdown with an optional diff snapshot (patch
/// text feeds the Raw diff section; without one, files fall back to
/// the IR inventory with no patch text).
pub fn render_md_with_diff(
    review: &Review,
    diff: Option<&DiffSnapshot>,
) -> Result<String, RenderError> {
    render_md_with_diff_and_contents(review, diff, None, None)
}

/// Render `review` as markdown with optional diff snapshot, per-file
/// contents, and reviewer view state. The contents/viewer-state inputs
/// are accepted for signature parity with the HTML renderer (they
/// shape run-data totals identically); the markdown document itself
/// does not render segment file views or view state.
pub fn render_md_with_diff_and_contents(
    review: &Review,
    diff: Option<&DiffSnapshot>,
    contents: Option<&BTreeMap<String, FileContents>>,
    viewer_state: Option<&RenderViewerState>,
) -> Result<String, RenderError> {
    let run_data = run_data::build(review, diff, contents, viewer_state)?;
    check_credentials(&run_data)?;
    md::render_markdown(&run_data, MD_TEMPLATE)
}

fn check_credentials(run_data: &serde_json::Value) -> Result<(), RenderError> {
    let json = serde_json::to_string(run_data)?;
    if let Some(pattern) = credential_pattern(&json) {
        return Err(RenderError::CredentialLike { pattern });
    }
    Ok(())
}

/// Render `review` with an optional diff snapshot and generation.
///
/// The snapshot feeds the run-data `files[]` entries (patch text and
/// rendered diff HTML); without one, `files[]` falls back to the IR
/// file inventory. `generation` is accepted for API compatibility but
/// no longer shown: the template chrome is static and carries no
/// per-render metadata.
pub fn render_with_diff(
    review: &Review,
    diff: Option<&DiffSnapshot>,
    _generation: Option<u64>,
) -> Result<String, RenderError> {
    render_with_diff_and_contents(review, diff, None, None)
}

/// Render `review` with an optional diff snapshot, per-file old/new
/// contents, and reviewer view state.
///
/// `contents` (keyed by file path) drives the run-data v2
/// `segments[].segmentHtml` intermediate reconstruction: non-segment
/// hunks are applied to the old content and the result is diffed
/// against the new content, so each segment view shows only that
/// segment's delta. Without contents, segment views fall back to the
/// snapshot hunks the segment references. `viewer_state` is echoed into
/// the top-level run-data `viewerState` block (empty lists when absent).
///
/// When any segment summary carries a ```mermaid fence or the
/// prologue carries a diagram, the vendored mermaid bundle is injected
/// as an inline classic script before the template renderer and its
/// `sha256` hash joins the CSP `script-src` list; otherwise the CSP is
/// byte-identical to the no-mermaid baseline.
pub fn render_with_diff_and_contents(
    review: &Review,
    diff: Option<&DiffSnapshot>,
    contents: Option<&BTreeMap<String, FileContents>>,
    viewer_state: Option<&RenderViewerState>,
) -> Result<String, RenderError> {
    let run_data = run_data::build(review, diff, contents, viewer_state)?;
    check_credentials(&run_data)?;
    let json = serde_json::to_string(&run_data)?;
    let include_mermaid = review.summary.prologue.diagram.is_some()
        || review
            .segments
            .iter()
            .any(|segment| run_data::extract_mermaid(&segment.summary).is_some());
    let csp = content_security_policy(include_mermaid)?;
    let mermaid_block = if include_mermaid {
        format!("<script>{MERMAID_SCRIPT}</script>")
    } else {
        String::new()
    };

    let mut noscript = format!("<h1>{}</h1>\n<ol>\n", escape_html(&review.summary.title));
    for segment in &review.segments {
        noscript.push_str(&format!("<li>{}</li>\n", escape_html(&segment.title)));
    }
    noscript.push_str("</ol>\n");
    if let Some(outcome) = &review.summary.prologue.outcome
        && !outcome.trim().is_empty()
    {
        noscript.push_str(&format!("<p>{}</p>\n", escape_html(outcome)));
    }

    let mut out = String::with_capacity(
        TEMPLATE.len()
            + json.len()
            + FEEDBACK_SCRIPT.len()
            + SHIM_SCRIPT.len()
            + mermaid_block.len()
            + noscript.len(),
    );
    out.push_str(&inject(TEMPLATE, CSP_TOKEN, &csp)?);
    let out = inject(&out, TITLE_TOKEN, &escape_html(&review.summary.title))?;
    let out = inject(&out, NOSCRIPT_TOKEN, &noscript)?;
    // Mermaid token is replaced before run-data so JSON payload text
    // can never be rescanned for the token; the vendored bundle itself
    // contains no OPENFOX tokens.
    let out = inject(&out, MERMAID_TOKEN, &mermaid_block)?;
    let out = inject(&out, RUN_DATA_TOKEN, &neutralize_json(&json))?;
    // Splice the tail at the last `</body>`: the injected mermaid
    // bundle contains `</body>` string literals, so a first-match
    // replacement would corrupt the bundle mid-script.
    let Some(body_end) = out.rfind("</body>") else {
        return Err(RenderError::TemplateMissing("</body>"));
    };
    let tail =
        format!("<script>{SHIM_SCRIPT}</script>\n<script>{FEEDBACK_SCRIPT}</script>\n</body>");
    let mut out = out;
    out.replace_range(body_end..body_end + "</body>".len(), &tail);
    Ok(out)
}

/// Build the run-data JSON document (the `#run-data` payload) for
/// `serve` APIs, with the same credential scan as full rendering.
pub fn run_data_value(
    review: &Review,
    diff: Option<&DiffSnapshot>,
    contents: Option<&BTreeMap<String, FileContents>>,
    viewer_state: Option<&RenderViewerState>,
) -> Result<serde_json::Value, RenderError> {
    let run_data = run_data::build(review, diff, contents, viewer_state)?;
    check_credentials(&run_data)?;
    Ok(run_data)
}

/// Unified-diff patch text for one snapshot file (raw-diff route).
#[must_use]
pub fn patch_text_for_file(file: &openfox_diff::ChangedFile) -> String {
    diff_html::patch_text(file)
}

/// Replace the first occurrence of `token` in `template`, failing closed
/// when the asset does not carry it.
fn inject(template: &str, token: &'static str, value: &str) -> Result<String, RenderError> {
    if !template.contains(token) {
        return Err(RenderError::TemplateMissing(token));
    }
    Ok(template.replacen(token, value, 1))
}

/// Inner text of the template's executable renderer script (the first
/// bare `<script>` block; the JSON data block carries attributes).
fn renderer_script(template: &str) -> Option<&str> {
    let start = template.find("<script>")? + "<script>".len();
    let end = template[start..].find("</script>")? + start;
    Some(&template[start..end])
}

/// CSP over the exact bytes this module emits: scripts hash-locked,
/// inline styles allowed for the template's style attributes (see the
/// module docs). The mermaid bundle hash joins the list only when the
/// bundle is actually injected, keeping no-mermaid output identical.
fn content_security_policy(include_mermaid: bool) -> Result<String, RenderError> {
    let renderer = renderer_script(TEMPLATE).ok_or(RenderError::TemplateMissing("<script>"))?;
    let mut hashes = vec![
        sha256_base64(renderer),
        sha256_base64(SHIM_SCRIPT),
        sha256_base64(FEEDBACK_SCRIPT),
    ];
    if include_mermaid {
        hashes.push(sha256_base64(MERMAID_SCRIPT));
    }
    let script_src = hashes
        .iter()
        .map(|hash| format!("'sha256-{hash}'"))
        .collect::<Vec<_>>()
        .join(" ");
    Ok(format!(
        "default-src 'none'; script-src {script_src}; \
         style-src 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'none'",
    ))
}
