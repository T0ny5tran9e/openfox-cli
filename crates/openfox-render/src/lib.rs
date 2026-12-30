//! Single-file HTML rendering of a Review IR document through one of
//! the review templates (`assets/themev1.html`/`themev2.html`, plus v3
//! generated from v2 by a palette override block — see [`ThemeVersion`]),
//! selected by [`ThemeVersion`]; `v2` is the default).
//!
//! The template is a single-page app: static chrome
//! (brand header with theme toggle, help dialog), a loading
//! `<main id="app">`, a `<noscript>` stub, three inline `<style>` blocks,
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
//! favicon and `font-src data:` the embedded Geist Mono subsets). `style-src` allows inline styles: the template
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

/// Post-validation render policy. Does not mutate the IR.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderPolicy {
    /// 0 = minimal (no evidence lines), 1 = normal, 2 = full detail.
    pub verbosity: u8,
}

impl Default for RenderPolicy {
    fn default() -> Self {
        Self { verbosity: 2 }
    }
}

impl RenderPolicy {
    #[must_use]
    pub fn shows_evidence(self) -> bool {
        self.verbosity >= 2
    }
    #[must_use]
    pub fn shows_finding_body(self) -> bool {
        self.verbosity >= 1
    }
}

use credentials::credential_pattern;
use escaping::{escape_html, neutralize_json, sha256_base64};

/// HTML template theme chosen at render time (`V2` by default; see
/// [`ThemeVersion`]). The three assets share the injection-token
/// contract and differ only in chrome, styling, and renderer markup.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ThemeVersion {
    /// Original terminal-style template.
    V1,
    /// Stage-app UI template.
    #[default]
    V2,
    /// `V2` markup with the palette retuned to the OpenFox icon colours.
    V3,
}

impl ThemeVersion {
    /// Parse a config version string: `v1`/`v2`/`v3` (also the
    /// `themev1`/`themev2`/`themev3` spellings), case-insensitive.
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "v1" | "themev1" => Some(Self::V1),
            "v2" | "themev2" => Some(Self::V2),
            "v3" | "themev3" => Some(Self::V3),
            _ => None,
        }
    }

    fn template(self) -> Result<std::borrow::Cow<'static, str>, RenderError> {
        match self {
            Self::V1 => Ok(std::borrow::Cow::Borrowed(include_str!(
                "../assets/themev1.html"
            ))),
            Self::V2 => Ok(std::borrow::Cow::Borrowed(include_str!(
                "../assets/themev2.html"
            ))),
            Self::V3 => Ok(std::borrow::Cow::Owned(themev3_template()?)),
        }
    }
}
/// Token overrides turning the v2 template into v3: same stage CSS
/// variables with hues shifted to the OpenFox icon (green hue 142,
/// navy hue 262) at the stage tokens' lightness levels. Appended at
/// the end of the patch `<style>` block, so it wins the cascade.
const PALETTE_V3: &str = "\n:root{--background:oklch(97.8% .006 262);--foreground:oklch(34.2% .04 262);--card:oklch(99.8% .002 262);--card-foreground:oklch(34.2% .04 262);--popover:oklch(99.8% .002 262);--popover-foreground:oklch(34.2% .04 262);--primary:oklch(50% .18 142);--primary-foreground:oklch(100% 0 0);--secondary:oklch(96% .006 262);--secondary-foreground:oklch(34.2% .04 262);--muted:oklch(95.5% .008 262);--muted-foreground:oklch(45.6% .02 262);--accent:oklch(90.7% .015 262);--accent-foreground:oklch(34.7% .03 262);--border:oklch(34.2% .04 262/.075);--border-subtle:oklch(34.2% .04 262/.05);--border-accent:oklch(50% .18 142/.25);--input:oklch(34.2% .04 262/.2);--ring:oklch(50% .18 142);--surface-0:oklch(98.5% .004 262);--surface-1:oklch(99.2% .003 262);--surface-2:oklch(99.8% .002 262);--surface-3:oklch(96.2% .005 262);--sidebar:oklch(96.8% .006 262);--sidebar-foreground:oklch(34.2% .04 262);--sidebar-primary:oklch(50% .18 142);--sidebar-primary-foreground:oklch(100% 0 0);--sidebar-accent:oklch(90.7% .015 262);--sidebar-accent-foreground:oklch(34.7% .03 262);--sidebar-border:oklch(34.2% .04 262/.075);--sidebar-ring:oklch(50% .18 142);--success:oklch(50% .18 142);--chart-1:oklch(50% .18 142);--text-primary:oklch(34.2% .04 262);--text-secondary:oklch(45.6% .025 262);--text-tertiary:oklch(55% .015 262);--accent-glow:oklch(50% .18 142/.12)}\n.dark{--surface-0:oklch(14.5% .02 262);--surface-1:oklch(19.2% .022 262);--surface-2:oklch(22% .024 262);--surface-3:oklch(26% .026 262);--background:var(--surface-0);--foreground:oklch(90.3% .012 262);--card:var(--surface-1);--card-foreground:oklch(90.3% .014 262);--popover:var(--surface-1);--popover-foreground:oklch(90.3% .014 262);--primary:oklch(58% .2 142);--primary-foreground:oklch(98% 0 0);--secondary:var(--surface-2);--secondary-foreground:oklch(90.3% .014 262);--muted:var(--surface-2);--muted-foreground:oklch(72.6% .018 262);--accent:var(--surface-2);--accent-foreground:oklch(90.3% .014 262);--border-accent:oklch(58% .2 142/.25);--ring:oklch(58% .2 142);--sidebar:var(--surface-1);--sidebar-foreground:oklch(90.3% .014 262);--sidebar-primary:oklch(58% .2 142);--sidebar-primary-foreground:oklch(98% 0 0);--sidebar-accent:var(--surface-2);--sidebar-accent-foreground:oklch(90.3% .014 262);--sidebar-ring:oklch(58% .2 142);--success:oklch(58% .2 142);--chart-1:oklch(58% .2 142);--text-primary:oklch(98% .005 262);--text-secondary:oklch(70% .015 262);--text-tertiary:oklch(50% .02 262);--accent-glow:oklch(58% .2 142/.15)}\n";

/// Anchor for the v3 palette insertion: the close of the v2 asset's
/// last `<style>` block (the patch block before `</head>`).
const PALETTE_ANCHOR: &str = "\n</style>\n</head>";

/// The v3 template: the v2 asset with [`PALETTE_V3`] appended inside
/// its last (`<style>`-before-`</head>`) block. Built once per process;
/// a missing anchor is a template error, never a silent v2 fallback.
fn themev3_template() -> Result<String, RenderError> {
    static CACHE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    if let Some(cached) = CACHE.get() {
        return Ok(cached.clone());
    }
    let v2 = include_str!("../assets/themev2.html");
    let at = v2
        .find(PALETTE_ANCHOR)
        .ok_or(RenderError::TemplateMissing(PALETTE_ANCHOR))?;
    let built = format!("{}{}{}", &v2[..at], PALETTE_V3, &v2[at..]);
    let _ = CACHE.set(built.clone());
    Ok(built)
}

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
    render_md_with_diff_and_contents_policy(
        review,
        diff,
        contents,
        viewer_state,
        RenderPolicy::default(),
    )
}

/// Render as markdown with a post-validation [`RenderPolicy`].
pub fn render_md_with_policy(review: &Review, policy: RenderPolicy) -> Result<String, RenderError> {
    render_md_with_diff_and_contents_policy(review, None, None, None, policy)
}

/// Render as markdown with diff/contents/viewer state and a post-validation [`RenderPolicy`].
pub fn render_md_with_diff_and_contents_policy(
    review: &Review,
    diff: Option<&DiffSnapshot>,
    contents: Option<&BTreeMap<String, FileContents>>,
    viewer_state: Option<&RenderViewerState>,
    policy: RenderPolicy,
) -> Result<String, RenderError> {
    let run_data = run_data::build(review, diff, contents, viewer_state)?;
    check_credentials(&run_data)?;
    md::render_markdown(&run_data, MD_TEMPLATE, policy)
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
    render_with_diff_and_contents(review, diff, None, None, ThemeVersion::default())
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
    theme: ThemeVersion,
) -> Result<String, RenderError> {
    render_with_diff_and_contents_policy(
        review,
        diff,
        contents,
        viewer_state,
        theme,
        RenderPolicy::default(),
    )
}

/// Like [`render_with_diff_and_contents`] with an explicit post-validation [`RenderPolicy`].
pub fn render_with_diff_and_contents_policy(
    review: &Review,
    diff: Option<&DiffSnapshot>,
    contents: Option<&BTreeMap<String, FileContents>>,
    viewer_state: Option<&RenderViewerState>,
    theme: ThemeVersion,
    policy: RenderPolicy,
) -> Result<String, RenderError> {
    let template = theme.template()?;
    let mut run_data = run_data::build(review, diff, contents, viewer_state)?;
    if !policy.shows_evidence()
        && let Some(findings) = run_data
            .get_mut("ir")
            .and_then(|ir| ir.get_mut("findings"))
            .and_then(|v| v.as_array_mut())
    {
        for f in findings {
            if let Some(obj) = f.as_object_mut() {
                obj.insert("evidence".to_owned(), serde_json::Value::Array(Vec::new()));
            }
        }
    }
    if !policy.shows_finding_body()
        && let Some(findings) = run_data
            .get_mut("ir")
            .and_then(|ir| ir.get_mut("findings"))
            .and_then(|v| v.as_array_mut())
    {
        for f in findings {
            if let Some(obj) = f.as_object_mut() {
                obj.insert("body".to_owned(), serde_json::Value::String(String::new()));
            }
        }
    }
    check_credentials(&run_data)?;
    let json = serde_json::to_string(&run_data)?;
    let include_mermaid = review.summary.prologue.diagram.is_some()
        || review
            .segments
            .iter()
            .any(|segment| run_data::extract_mermaid(&segment.summary).is_some());
    let csp = content_security_policy(&template, include_mermaid)?;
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
        template.len()
            + json.len()
            + FEEDBACK_SCRIPT.len()
            + SHIM_SCRIPT.len()
            + mermaid_block.len()
            + noscript.len(),
    );
    out.push_str(&inject(&template, CSP_TOKEN, &csp)?);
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
fn content_security_policy(template: &str, include_mermaid: bool) -> Result<String, RenderError> {
    let renderer = renderer_script(template).ok_or(RenderError::TemplateMissing("<script>"))?;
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
    let font_src = if template.contains("@font-face") {
        "font-src data:; "
    } else {
        ""
    };
    Ok(format!(
        "default-src 'none'; script-src {script_src}; \
         style-src 'unsafe-inline'; img-src data:; {font_src}base-uri 'none'; form-action 'none'",
    ))
}
