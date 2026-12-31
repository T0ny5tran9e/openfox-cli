//! Template-contract tests: the canonical template-v2 asset renders from
//! a single `#run-data` JSON block, CSP hashes match the emitted bytes,
//! malicious IR/diff text stays inert, and credential-shaped content is
//! refused fail-closed.
// allow: SIZE_OK — shared Review/diff fixture builders; splitting would duplicate them across test files

use std::collections::BTreeMap;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use openfox_diff::{ChangedFile, DiffLine, DiffSnapshot, FileStatus, Hunk, LineKind};
use openfox_render::{
    FileContents, RenderError, RenderViewerState, ThemeVersion, render, render_md,
    render_md_with_diff, render_with_diff, render_with_diff_and_contents, validate_html_document,
};
use openfox_schema::{
    Complexity, ComplexityLevel, DiffSide, FileEntry, Finding, FocusArea, FocusAreaSeverity,
    FocusAreaType, HunkRef, KeyChange, LineRef, LineRefSide, Prologue, PrologueKeyChange,
    PullRequest, QualityReport, QualityStatus, Repository, Review, RiskLevel, Segment, Severity,
    Summary,
};
use sha2::{Digest, Sha256};

fn finding(id: &str, title: &str, body: &str, file_path: &str) -> Finding {
    Finding {
        id: id.to_owned(),
        severity: Severity::Warning,
        title: title.to_owned(),
        body: body.to_owned(),
        file_path: file_path.to_owned(),
        start_line: 10,
        end_line: 12,
        side: DiffSide::Right,
        confidence: 0.9,
        evidence: vec!["evidence line".to_owned()],
        category: openfox_schema::FindingCategory::Other,
        suggestion: None,
        fingerprint: None,
        source: openfox_schema::FindingSource::Llm,
    }
}

/// Fixture per plan QA happy path: 2 segments, 3 files, 4 findings.
fn fixture() -> Review {
    Review {
        schema_version: "4".to_owned(),
        review_id: "review_test123".to_owned(),
        repository: Repository {
            owner: "example".to_owned(),
            name: "project".to_owned(),
            id: 123,
        },
        pull_request: PullRequest {
            number: 42,
            url: "https://github.com/example/project/pull/42".to_owned(),
        },
        base_sha: "1111111111111111111111111111111111111111".to_owned(),
        head_sha: "2222222222222222222222222222222222222222".to_owned(),
        generated_at: "2026-01-01T00:00:00Z".to_owned(),
        summary: Summary {
            title: "Review summary".to_owned(),
            prologue: Prologue {
                motivation: Some("Users lose data when the cache goes stale".to_owned()),
                root_cause: Some("The cache was not invalidated on write".to_owned()),
                outcome: Some("What changed and why".to_owned()),
                diagram: Some("graph TD\n    A-->B".to_owned()),
                key_changes: vec![PrologueKeyChange {
                    summary: "Pill styling".to_owned(),
                    description: "Adds **risk pills** to segments".to_owned(),
                }],
                focus_areas: vec![
                    FocusArea {
                        r#type: FocusAreaType::Security,
                        severity: FocusAreaSeverity::Critical,
                        title: "Check auth paths".to_owned(),
                        description: "Auth logic changed".to_owned(),
                        locations: vec!["src/auth.rs".to_owned()],
                    },
                    FocusArea {
                        r#type: FocusAreaType::MissingTestCoverage,
                        severity: FocusAreaSeverity::Info,
                        title: "Info area shown as point of interest".to_owned(),
                        description: "Info-level areas stay in review focus".to_owned(),
                        locations: vec!["src/lib.rs".to_owned()],
                    },
                ],
                complexity: Some(Complexity {
                    level: ComplexityLevel::Medium,
                    reasoning: "Touches three modules".to_owned(),
                }),
            },
            risk_context: "Areas requiring attention".to_owned(),
            requirement_coverage: Vec::new(),
        },
        segments: vec![
            Segment {
                id: "segment_1".to_owned(),
                title: "Data model changes".to_owned(),
                summary: "Introduces the new model".to_owned(),
                file_paths: vec!["src/model.rs".to_owned()],
                hunk_refs: vec![HunkRef {
                    file_path: "src/model.rs".to_owned(),
                    old_start: 1,
                }],
                key_changes: vec![KeyChange {
                    content: "Is ordering preserved?".to_owned(),
                    line_refs: vec![LineRef {
                        file_path: "src/model.rs".to_owned(),
                        side: LineRefSide::Additions,
                        start_line: 2,
                        end_line: 2,
                    }],
                }],
                risk: Some(RiskLevel::Medium),
                risk_reasons: vec!["Data loss if migration fails".to_owned()],
                finding_ids: vec!["finding_1".to_owned(), "finding_2".to_owned()],
                clearance_note: None,
            },
            Segment {
                id: "segment_2".to_owned(),
                title: "Call sites".to_owned(),
                summary: "Updates callers".to_owned(),
                file_paths: vec!["src/main.rs".to_owned(), "src/lib.rs".to_owned()],
                hunk_refs: vec![],
                key_changes: vec![],
                risk: Some(RiskLevel::Low),
                risk_reasons: vec![],
                finding_ids: vec!["finding_3".to_owned(), "finding_4".to_owned()],
                clearance_note: Some("Checked callers; no issues found".to_owned()),
            },
        ],
        quality: QualityReport {
            status: QualityStatus::Full,
            warnings: vec![],
        },
        blast_radius: None,
        effort: None,
        cross_repo: None,
        files: vec![
            FileEntry {
                path: "src/model.rs".to_owned(),
                status: "modified".to_owned(),
                additions: 12,
                deletions: 4,
            },
            FileEntry {
                path: "src/main.rs".to_owned(),
                status: "modified".to_owned(),
                additions: 3,
                deletions: 1,
            },
            FileEntry {
                path: "src/lib.rs".to_owned(),
                status: "added".to_owned(),
                additions: 20,
                deletions: 0,
            },
        ],
        findings: vec![
            finding(
                "finding_1",
                "Potential invalid state",
                "Explains.",
                "src/model.rs",
            ),
            finding(
                "finding_2",
                "Unchecked boundary",
                "Skips validation.",
                "src/model.rs",
            ),
            finding(
                "finding_3",
                "Stale import",
                "Import removed.",
                "src/main.rs",
            ),
            finding(
                "finding_4",
                "Missing error handling",
                "Call may fail silently.",
                "src/lib.rs",
            ),
        ],
    }
}

fn between<'a>(html: &'a str, start: &str, end: &str) -> &'a str {
    let from = html.find(start).expect("start marker present") + start.len();
    let to = html[from..].find(end).expect("end marker present") + from;
    &html[from..to]
}

/// Static body markup before the data block: template chrome plus the
/// noscript fallback, excluding style/script bytes and run-data JSON.
fn body_markup(html: &str) -> &str {
    let from = html.find("<body>").expect("body present") + "<body>".len();
    let to = html
        .find("<script type=\"application/json\" id=\"run-data\">")
        .expect("run-data block present");
    &html[from..to]
}

fn sha256_base64(bytes: &str) -> String {
    STANDARD.encode(Sha256::digest(bytes.as_bytes()))
}

fn executable_scripts(html: &str) -> Vec<&str> {
    let mut scripts = Vec::new();
    let mut rest = html;
    while let Some(start) = rest.find("<script>") {
        let from = start + "<script>".len();
        let to = rest[from..]
            .find("</script>")
            .expect("executable script closes");
        scripts.push(&rest[from..from + to]);
        rest = &rest[from + to + "</script>".len()..];
    }
    scripts
}

fn style_blocks(html: &str) -> Vec<&str> {
    let mut blocks = Vec::new();
    let mut rest = html;
    while let Some(start) = rest.find("<style>") {
        let from = start + "<style>".len();
        let to = rest[from..].find("</style>").expect("style block closes");
        blocks.push(&rest[from..from + to]);
        rest = &rest[from + to + "</style>".len()..];
    }
    blocks
}

fn run_data(html: &str) -> serde_json::Value {
    let data = between(
        html,
        "<script type=\"application/json\" id=\"run-data\">",
        "</script>",
    );
    serde_json::from_str(data).expect("run-data block is valid JSON")
}

fn ir_of(html: &str) -> Review {
    serde_json::from_value(run_data(html)["ir"].clone()).expect("ir decodes to Review")
}

fn assert_csp_hashes_match_emitted_bytes(
    html: &str,
    expected_styles: usize,
    expect_font_src: bool,
) {
    let styles = style_blocks(html);
    assert_eq!(styles.len(), expected_styles, "template style blocks");
    let scripts = executable_scripts(html);
    assert_eq!(scripts.len(), 4, "mermaid, renderer, shim, feedback");
    let csp = between(
        html,
        "http-equiv=\"Content-Security-Policy\" content=\"",
        "\">",
    );
    assert!(csp.contains("default-src 'none'"), "baseline: {csp}");
    for executable in &scripts {
        assert!(
            csp.contains(&format!("'sha256-{}'", sha256_base64(executable))),
            "script hash: {csp}"
        );
    }
    let script_directive = csp
        .split(';')
        .find(|directive| directive.trim_start().starts_with("script-src"))
        .expect("script-src directive present");
    assert!(
        !script_directive.contains("'unsafe-inline'"),
        "scripts stay hash-only: {csp}"
    );
    assert!(
        csp.contains("style-src 'unsafe-inline'"),
        "template inline style attributes allowed: {csp}"
    );
    assert!(csp.contains("img-src data:"), "favicon data URI: {csp}");
    if expect_font_src {
        assert!(
            csp.contains("font-src data:"),
            "embedded font subsets: {csp}"
        );
    } else {
        assert!(!csp.contains("font-src"), "no embedded fonts: {csp}");
    }
}

#[test]
fn theme_version_parsing_and_default() {
    assert_eq!(ThemeVersion::default(), ThemeVersion::V2);
    for (input, expected) in [
        ("v1", ThemeVersion::V1),
        ("V2", ThemeVersion::V2),
        (" themev3 ", ThemeVersion::V3),
        ("THEMEV1", ThemeVersion::V1),
        ("v3", ThemeVersion::V3),
        ("V3", ThemeVersion::V3),
        ("themev2", ThemeVersion::V2),
        (" v1 ", ThemeVersion::V1),
    ] {
        assert_eq!(ThemeVersion::parse(input), Some(expected), "{input}");
    }
    for input in ["", " ", "v0", "v4", "stage", "v10", "1", "v1.0", "theme1"] {
        assert_eq!(ThemeVersion::parse(input), None, "{input}");
    }
}

#[test]
fn themed_render_selects_template_asset() {
    let review = fixture();
    let v1 = render_with_diff_and_contents(&review, None, None, None, ThemeVersion::V1)
        .expect("v1 renders");
    assert!(v1.contains("id=\"tabs\""), "v1 keeps the TUI tabs nav");
    assert!(v1.contains("id=\"sb-left\""), "v1 keeps the TUI status bar");
    assert!(v1.contains("--bg0:#08090b"), "v1 keeps the old palette");
    assert!(!v1.contains("oklch(58% .2 142)"), "v1 has no v3 palette");

    let v2 = render_with_diff_and_contents(&review, None, None, None, ThemeVersion::V2)
        .expect("v2 renders");
    assert!(v2.contains("data-nav=\"overview\""), "v2 is the stage UI");
    assert!(
        !v2.contains("oklch(58% .2 142)"),
        "v2 palette is the unmodified stage palette"
    );

    let v3 = render_with_diff_and_contents(&review, None, None, None, ThemeVersion::V3)
        .expect("v3 renders");
    assert!(v3.contains("data-nav=\"overview\""), "v3 keeps v2 markup");
    assert!(
        v3.contains("--primary:oklch(58% .2 142)"),
        "v3 primary is retuned to the icon green"
    );
    assert!(
        v3.contains("--surface-0:oklch(14.5% .02 262)"),
        "v3 surfaces are retuned to the icon navy"
    );
    assert_ne!(v1, v2);
    assert_ne!(v2, v3);
    assert_ne!(v1, v3);
    for html in [&v1, &v2, &v3] {
        assert!(
            validate_html_document(html).is_empty(),
            "themed output must validate structurally"
        );
    }
    assert_csp_hashes_match_emitted_bytes(&v1, 2, false);
    assert_csp_hashes_match_emitted_bytes(&v2, 3, true);
    assert_csp_hashes_match_emitted_bytes(&v3, 3, true);
    let at = v2.find("\n</style>\n</head>").expect("v2 patch anchor");
    assert!(
        v3.starts_with(&v2[..at]) && v3.ends_with(&v2[at..]),
        "v3 output is v2 with only the palette block inserted"
    );

    assert_eq!(render(&review).expect("default renders"), v2);
}

#[test]
fn shell_renders_template_chrome_noscript_and_matching_csp_hashes() {
    let review = fixture();
    let html = render(&review).expect("fixture renders");

    assert!(html.starts_with("<!DOCTYPE html>\n<html lang=\"en\" class=\"dark\">"));
    assert!(html.contains("<meta charset=\"utf-8\">"));
    assert!(
        html.contains("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">")
    );
    assert!(html.contains("<title>Review summary</title>"));

    // Static template chrome: brand header with the openfox logo and theme
    // toggle, help dialog, app shell. The run nav (Chapters / Files
    // changed) is rendered per route by the template script.
    let body = body_markup(&html);
    assert!(
        body.contains("id=\"ofx-logo\""),
        "openfox logo kept: {body}"
    );
    assert!(body.contains(">OpenFox<"), "brand text: {body}");
    assert!(body.contains("id=\"theme-toggle\""), "theme toggle: {body}");
    assert!(body.contains("id=\"help-dialog\""), "help dialog: {body}");
    assert!(
        body.contains("<main id=\"app\"><div class=\"loading\">"),
        "app shell with loading state until JS renders: {body}"
    );

    // Noscript fallback: escaped plain-text title, segment list, outcome.
    let noscript = between(body, "<noscript>", "</noscript>");
    assert!(noscript.contains("<h1>Review summary</h1>"), "{noscript}");
    assert!(noscript.contains("<ol>"), "segment list: {noscript}");
    assert!(
        noscript.contains("<li>Data model changes</li>"),
        "{noscript}"
    );
    assert!(noscript.contains("<li>Call sites</li>"), "{noscript}");
    assert!(
        noscript.contains("<p>What changed and why</p>"),
        "{noscript}"
    );

    // No server-rendered review sections: prose lives only in run-data.
    for forbidden in [
        "segment-summary",
        "review-header",
        "id=\"diff-viewer\"",
        "id=\"finding-detail\"",
        "Introduces the new model",
        "Potential invalid state",
        "Areas requiring attention",
        "Users lose data when the cache goes stale",
    ] {
        assert!(
            !body.contains(forbidden),
            "server markup leaked: {forbidden}"
        );
    }

    // Three style blocks; five script blocks (run-data JSON, mermaid —
    // injected because the fixture prologue carries a diagram —
    // renderer, shim, feedback.js).
    assert_eq!(html.matches("<style>").count(), 3);
    assert_eq!(html.matches("<script").count(), 5);
    assert_eq!(html.matches("</script>").count(), 5);

    // The run-data document carries the template-facing transform.
    let value = run_data(&html);
    assert_eq!(value["run"]["id"], "review_test123");
    assert_eq!(value["run"]["repoName"], "project");
    assert_eq!(value["run"]["repoFull"], "example/project");
    assert_eq!(value["run"]["totals"]["additions"], 35);
    assert_eq!(value["run"]["totals"]["deletions"], 5);
    assert_eq!(value["run"]["totals"]["files"], 3);
    assert_eq!(value["run"]["totals"]["segments"], 2);
    assert_eq!(
        value["prologue"]["what"], "What changed and why",
        "outcome maps to prologue.what"
    );
    assert_eq!(value["prologue"]["complexity"]["level"], "medium");
    assert_eq!(
        value["prologue"]["keyChanges"][0]["summary"],
        "Pill styling"
    );
    assert_eq!(value["prologue"]["focusAreas"][0]["severity"], "critical");
    let segment = &value["segments"][0];
    assert_eq!(segment["number"], 1);
    assert_eq!(segment["riskLevel"], "medium");
    assert_eq!(segment["additions"], 12);
    assert_eq!(segment["deletions"], 4);
    assert_eq!(segment["files"][0], "src/model.rs");
    let line_ref = &segment["keyChanges"][0]["lineRefs"][0];
    assert_eq!(line_ref["filePath"], "src/model.rs");
    assert_eq!(line_ref["side"], "additions");
    assert_eq!(line_ref["startLine"], 2);
    assert_eq!(
        value["segments"][1]["clearanceNote"],
        "Checked callers; no issues found"
    );
    assert_eq!(value["findings"][0]["filePath"], "src/model.rs");
    assert_eq!(value["findings"][0]["severity"], "warning");
    let file = &value["files"][0];
    assert_eq!(file["status"], "modified");
    assert_eq!(file["patch"], "", "no diff: IR inventory with empty patch");
    assert_eq!(file["renderedHtml"], "");
    assert!(file["previousPath"].is_null());
    assert_eq!(ir_of(&html), review, "ir round-trips losslessly");

    assert_csp_hashes_match_emitted_bytes(&html, 3, true);

    // Zero external references (attribute/tag scoped); the template
    // favicon is a data URI and stays.
    let without_mermaid = html.replace(include_str!("../assets/mermaid.min.js"), "");
    let lowered = without_mermaid.to_ascii_lowercase();
    for forbidden in ["src=\"http", "href=\"http", "@import", "url(http", "url(//"] {
        assert!(!lowered.contains(forbidden), "external ref {forbidden}");
    }
    assert!(
        html.contains("href=\"data:image/png"),
        "template favicon is a data URI"
    );
    // No inline event handlers in the static shell markup.
    let body_lowered = body.to_ascii_lowercase();
    for handler in [" onclick=", " onload=", " onerror=", " onmouseover="] {
        assert!(!body_lowered.contains(handler), "inline handler {handler}");
    }
}

#[test]
fn noscript_and_title_escape_ir_text_as_plain_text() {
    let mut review = fixture();
    review.summary.title = "<script>alert(1)</script>".to_owned();
    review.segments[0].title = "<img src=x onerror=alert(2)>".to_owned();
    review.summary.prologue.outcome = Some("**bold** <script>alert(3)</script>".to_owned());

    let html = render(&review).expect("malicious text still renders, as inert text");
    assert!(!html.contains("<script>alert"), "raw script tag leaked");
    assert!(
        html.contains("<title>&lt;script&gt;alert(1)&lt;/script&gt;</title>"),
        "title escaped"
    );
    let body = body_markup(&html);
    let noscript = between(body, "<noscript>", "</noscript>");
    assert!(
        noscript.contains("<h1>&lt;script&gt;alert(1)&lt;/script&gt;</h1>"),
        "noscript h1 escaped: {noscript}"
    );
    assert!(
        noscript.contains("&lt;img src=x onerror=alert(2)&gt;"),
        "noscript segment title escaped: {noscript}"
    );
    assert!(
        noscript.contains("<p>**bold** &lt;script&gt;alert(3)&lt;/script&gt;</p>"),
        "outcome is plain text, markdown not rendered: {noscript}"
    );
    assert!(
        !noscript.contains("<strong>"),
        "no markdown markup in noscript"
    );
    assert!(!noscript.contains("<img"), "no img markup in noscript");
    assert_eq!(ir_of(&html), review, "neutralization is lossless");
}

#[test]
fn malicious_finding_text_cannot_break_out_of_run_data() {
    let mut review = fixture();
    review.findings[0].id = "\"><script>alert(1)</script>".to_owned();
    review.segments[0].finding_ids[0] = review.findings[0].id.clone();
    review.findings[0].title = "<script>alert(1)</script>".to_owned();
    review.findings[0].body =
        "body </script><script>alert(2)</script> javascript:alert(3)".to_owned();
    review.findings[0].evidence = vec!["<img src=x onerror=alert(4)>".to_owned()];

    let html = render(&review).expect("malicious text still renders, inert in JSON");
    assert!(!html.contains("<script>alert"), "raw script tag leaked");
    assert!(!html.contains("</script><script>alert"), "breakout leaked");
    assert!(
        !html.contains("\"><script>alert"),
        "attribute breakout leaked"
    );
    assert!(!html.contains("href=\"javascript:"), "no javascript: href");

    let data = between(
        &html,
        "<script type=\"application/json\" id=\"run-data\">",
        "</script>",
    );
    assert!(!data.contains("</script"), "data block breakout");
    assert!(!data.contains("<script>alert"), "data block raw script");
    assert_eq!(html.matches("</script>").count(), 5);
    assert_eq!(ir_of(&html), review, "neutralization is lossless");
}

#[test]
fn credential_shaped_strings_are_refused_without_echoing_them() {
    let secrets = [
        "token ghp_1234567890abcdefghij here",
        "key AKIA1234567890ABCDEF here",
        "header Bearer abcdefgh12345678 here",
        "jwt eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.signaturepart here",
    ];
    for secret in secrets {
        let mut review = fixture();
        review.findings[0].body = secret.to_owned();
        let err = render(&review).expect_err("credential-shaped IR must be refused");
        assert!(
            matches!(err, RenderError::CredentialLike { .. }),
            "typed refusal for {secret}"
        );
        assert!(
            !err.to_string().contains(secret),
            "error must not echo the secret"
        );
    }
}

#[test]
fn ordinary_bearer_and_akia_words_do_not_trigger_refusal() {
    let mut review = fixture();
    review.findings[0].body =
        "Bearer tokens must be rotated; the AKIA docs were updated".to_owned();
    let html = render(&review).expect("ordinary words render");
    assert!(html.contains("Bearer tokens must be rotated"));
}

fn line(kind: LineKind, content: &str, old: Option<u32>, new: Option<u32>) -> DiffLine {
    DiffLine {
        kind,
        content: content.to_owned(),
        old_line: old,
        new_line: new,
        no_newline_at_eof: false,
    }
}

fn diff_fixture() -> DiffSnapshot {
    DiffSnapshot {
        base_sha: "1111111111111111111111111111111111111111".to_owned(),
        head_sha: "2222222222222222222222222222222222222222".to_owned(),
        files: vec![
            ChangedFile {
                path: "src/model.rs".to_owned(),
                previous_path: Some("src/old_model.rs".to_owned()),
                status: FileStatus::Renamed,
                additions: 1,
                deletions: 1,
                binary: false,
                ignored: false,
                hunks: vec![Hunk {
                    old_start: 1,
                    old_count: 3,
                    new_start: 1,
                    new_count: 3,
                    lines: vec![
                        line(LineKind::Context, "fn main() {", Some(1), Some(1)),
                        line(LineKind::Delete, "    old_code();", Some(2), None),
                        line(LineKind::Add, "    new_code();", None, Some(2)),
                        line(LineKind::Context, "}", Some(3), Some(3)),
                    ],
                }],
            },
            ChangedFile {
                path: "assets/logo.png".to_owned(),
                previous_path: None,
                status: FileStatus::Modified,
                additions: 0,
                deletions: 0,
                binary: true,
                ignored: false,
                hunks: vec![],
            },
        ],
    }
}

#[test]
fn render_with_diff_embeds_patch_and_rendered_html_in_run_data() {
    let review = fixture();
    let diff = diff_fixture();
    let html = render_with_diff(&review, Some(&diff), Some(7)).expect("renders with diff");

    assert_eq!(html.matches("<script").count(), 5);
    assert_eq!(html.matches("</script>").count(), 5);
    assert!(
        html.contains("<main id=\"app\"><div class=\"loading\">"),
        "app shell keeps its loading state; JS builds the rest"
    );

    let value = run_data(&html);
    assert_eq!(value["run"]["totals"]["additions"], 1);
    assert_eq!(value["run"]["totals"]["deletions"], 1);
    assert_eq!(
        value["segments"][0]["additions"], 1,
        "segment totals from diff"
    );
    let renamed = &value["files"][0];
    assert_eq!(renamed["previousPath"], "src/old_model.rs");
    assert_eq!(renamed["status"], "renamed");
    let patch = renamed["patch"].as_str().expect("patch text");
    assert!(
        patch.contains("diff --git a/src/old_model.rs b/src/model.rs"),
        "{patch}"
    );
    assert!(patch.contains("@@ -1,3 +1,3 @@"), "{patch}");
    assert!(patch.contains("-    old_code();"), "{patch}");
    assert!(patch.contains("+    new_code();"), "{patch}");
    let rendered = renamed["renderedHtml"].as_str().expect("rendered html");
    assert!(rendered.contains("data-diff-type=\"split\""), "{rendered}");
    assert!(rendered.contains("data-line=\"2\""), "{rendered}");
    assert!(rendered.contains("change-addition"), "{rendered}");
    assert!(rendered.contains("change-deletion"), "{rendered}");
    assert!(rendered.contains("data-column-number=\"2\""), "{rendered}");
    assert!(rendered.contains("new_code();"), "{rendered}");
    assert!(rendered.contains("old_code();"), "{rendered}");
    let binary = &value["files"][1];
    assert_eq!(binary["binary"], true);
    assert_eq!(
        binary["patch"],
        "diff --git a/assets/logo.png b/assets/logo.png\nBinary files differ\n"
    );
    assert_eq!(binary["renderedHtml"], "");

    // No server-rendered diff sections and no generation row: the
    // viewer and any metadata are JS-built from run-data.
    let body = body_markup(&html);
    for forbidden in [
        "id=\"file-src-model-rs\"",
        "id=\"diff-viewer\"",
        "diff-line-src-model-rs-new-2",
        "meta-label",
        "Generation",
    ] {
        assert!(
            !body.contains(forbidden),
            "server markup leaked: {forbidden}"
        );
    }

    assert_csp_hashes_match_emitted_bytes(&html, 3, true);
}

#[test]
fn diff_absent_falls_back_to_ir_files_and_empty_snapshot_stays_empty() {
    for html in [
        render(&fixture()).expect("render"),
        render_with_diff(&fixture(), None, None).expect("render_with_diff none"),
    ] {
        let value = run_data(&html);
        let files = value["files"].as_array().expect("files");
        assert_eq!(files.len(), 3, "IR inventory fallback");
        assert!(
            files.iter().all(|file| file["patch"] == ""),
            "no fabricated patches"
        );
        assert!(
            !body_markup(&html).contains("Generation"),
            "no generation row"
        );
        assert_eq!(html.matches("</script>").count(), 5);
    }
    let empty = DiffSnapshot {
        base_sha: "1111111111111111111111111111111111111111".to_owned(),
        head_sha: "1111111111111111111111111111111111111111".to_owned(),
        files: vec![],
    };
    let html = render_with_diff(&fixture(), Some(&empty), Some(1)).expect("empty diff renders");
    let value = run_data(&html);
    assert_eq!(
        value["files"].as_array().expect("files").len(),
        0,
        "explicit empty snapshot stays empty"
    );
    assert_eq!(value["segments"][0]["additions"], 0);
    assert_eq!(html.matches("</script>").count(), 5);
}

#[test]
fn credential_shaped_diff_content_is_refused_without_echoing() {
    let mut diff = diff_fixture();
    let secret = "token ghp_1234567890abcdefghij here";
    diff.files[0].hunks[0].lines[2].content = secret.to_owned();
    let err = render_with_diff(&fixture(), Some(&diff), None)
        .expect_err("credential-shaped diff must be refused");
    assert!(matches!(err, RenderError::CredentialLike { .. }));
    assert!(!err.to_string().contains(secret));
}

#[test]
fn malicious_diff_text_cannot_break_out_of_run_data() {
    let mut diff = diff_fixture();
    diff.files[0].hunks[0].lines[2].content = "</script><script>alert(9)</script>".to_owned();
    let html = render_with_diff(&fixture(), Some(&diff), None).expect("renders inert");
    assert!(!html.contains("<script>alert(9)"));
    assert!(
        !body_markup(&html).contains("alert(9)"),
        "diff text is not server-rendered"
    );
    let data = between(
        &html,
        "<script type=\"application/json\" id=\"run-data\">",
        "</script>",
    );
    assert!(!data.contains("</script"), "run-data breakout");
    assert_eq!(html.matches("</script>").count(), 5);
    let value = run_data(&html);
    let patch = value["files"][0]["patch"].as_str().expect("patch text");
    assert!(
        patch.contains("</script><script>alert(9)</script>"),
        "patch neutralization is lossless: {patch}"
    );
    let rendered = value["files"][0]["renderedHtml"]
        .as_str()
        .expect("rendered html");
    assert!(
        rendered.contains("&lt;/script&gt;"),
        "rendered diff text is HTML-escaped: {rendered}"
    );
}

#[test]
fn degraded_quality_lives_in_run_data_ir_only() {
    let mut review = fixture();
    review.quality = QualityReport {
        status: QualityStatus::Degraded,
        warnings: vec!["substantive segment has no finding".to_owned()],
    };
    let html = render(&review).expect("renders");
    assert!(
        html.starts_with("<!DOCTYPE html>\n<html lang=\"en\" class=\"dark\">"),
        "template html tag carries the fixed dark theme class, no quality attributes"
    );
    let value = run_data(&html);
    assert_eq!(value["ir"]["quality"]["status"], "degraded");
    assert_eq!(
        value["ir"]["quality"]["warnings"][0],
        "substantive segment has no finding"
    );
    let body = body_markup(&html);
    assert!(
        !body.contains("Quality degraded"),
        "quality badge is not server-rendered: {body}"
    );
    assert!(
        !body.contains("substantive segment has no finding"),
        "warnings live only in run-data: {body}"
    );
    assert!(body.contains("<main id=\"app\"><div class=\"loading\">"));
}

#[test]
fn empty_ir_still_renders_template_with_empty_run_data() {
    let mut review = fixture();
    review.segments.clear();
    review.findings.clear();
    review.files.clear();
    review.summary.prologue.outcome = None;
    let html = render(&review).expect("renders");
    let body = body_markup(&html);
    assert!(body.contains("<main id=\"app\"><div class=\"loading\">"));
    let noscript = between(body, "<noscript>", "</noscript>");
    assert!(noscript.contains("<h1>Review summary</h1>"), "{noscript}");
    assert!(!noscript.contains("<li>"), "no segment items: {noscript}");
    assert!(
        !noscript.contains("<p>"),
        "no outcome paragraph: {noscript}"
    );
    let value = run_data(&html);
    assert_eq!(value["segments"].as_array().expect("segments").len(), 0);
    assert_eq!(value["findings"].as_array().expect("findings").len(), 0);
    assert_eq!(value["files"].as_array().expect("files").len(), 0);
    assert!(value["prologue"]["what"].is_null());
    assert_eq!(ir_of(&html), review);
}

const MERMAID_JS: &str = include_str!("../assets/mermaid.min.js");

#[test]
fn run_data_v2_keys_mermaid_extraction_and_empty_viewer_state() {
    let mut review = fixture();
    let summary = "Before\n\n```mermaid\ngraph TD\n    A-->B\n```\n\n\
        ```mermaid\ngraph TD\n    C-->D\n```\n\nAfter";
    review.segments[0].summary = summary.to_owned();

    let html = render(&review).expect("renders");

    let value = run_data(&html);
    let segment = &value["segments"][0];
    assert_eq!(
        segment["summary"], summary,
        "summary stays unchanged; mermaid is extracted alongside"
    );
    assert_eq!(
        segment["mermaid"], "graph TD\n    A-->B",
        "first mermaid fence extracted exactly"
    );
    assert!(
        segment["diagramSource"].is_null(),
        "diagramSource null this wave"
    );
    assert_eq!(
        segment["segmentHtml"],
        serde_json::json!([]),
        "no snapshot means no file views"
    );
    assert!(
        value["segments"][1]["mermaid"].is_null(),
        "no fence means null"
    );
    assert!(value["segments"][1]["diagramSource"].is_null());
    assert!(value["prologue"]["diagramSource"].is_null());
    assert_eq!(
        value["viewerState"],
        serde_json::json!({"segmentIds": [], "keyChangeIds": [], "filePaths": []}),
        "view state defaults to empty lists"
    );
}

#[test]
fn file_views_fallback_filters_snapshot_hunks_to_segment() {
    let mut review = fixture();
    review.segments[0].hunk_refs = vec![HunkRef {
        file_path: "src/model.rs".to_owned(),
        old_start: 1,
    }];
    review.segments[1].file_paths = vec!["src/model.rs".to_owned()];
    review.segments[1].hunk_refs = vec![HunkRef {
        file_path: "src/model.rs".to_owned(),
        old_start: 10,
    }];
    let diff = DiffSnapshot {
        base_sha: "1111111111111111111111111111111111111111".to_owned(),
        head_sha: "2222222222222222222222222222222222222222".to_owned(),
        files: vec![ChangedFile {
            path: "src/model.rs".to_owned(),
            previous_path: None,
            status: FileStatus::Modified,
            additions: 2,
            deletions: 0,
            binary: false,
            ignored: false,
            hunks: vec![
                Hunk {
                    old_start: 1,
                    old_count: 1,
                    new_start: 1,
                    new_count: 2,
                    lines: vec![
                        line(LineKind::Context, "ctx one", Some(1), Some(1)),
                        line(LineKind::Add, "ch1 added line", None, Some(2)),
                    ],
                },
                Hunk {
                    old_start: 10,
                    old_count: 1,
                    new_start: 11,
                    new_count: 2,
                    lines: vec![
                        line(LineKind::Context, "ctx two", Some(10), Some(11)),
                        line(LineKind::Add, "ch2 added line", None, Some(12)),
                    ],
                },
            ],
        }],
    };

    let html = render_with_diff(&review, Some(&diff), None).expect("renders with diff");
    let value = run_data(&html);

    let ch1_views = value["segments"][0]["segmentHtml"]
        .as_array()
        .expect("ch1 segmentHtml");
    assert_eq!(ch1_views.len(), 1);
    assert_eq!(ch1_views[0]["path"], "src/model.rs");
    let ch1_html = ch1_views[0]["renderedHtml"].as_str().expect("ch1 html");
    assert!(ch1_html.contains("ch1 added line"), "{ch1_html}");
    assert!(!ch1_html.contains("ch2 added line"), "{ch1_html}");

    let ch2_views = value["segments"][1]["segmentHtml"]
        .as_array()
        .expect("ch2 segmentHtml");
    assert_eq!(ch2_views.len(), 1);
    let ch2_html = ch2_views[0]["renderedHtml"].as_str().expect("ch2 html");
    assert!(ch2_html.contains("ch2 added line"), "{ch2_html}");
    assert!(!ch2_html.contains("ch1 added line"), "{ch2_html}");
}

#[test]
fn file_views_with_contents_reconstructs_intermediate() {
    let mut review = fixture();
    for segment in &mut review.segments {
        segment.file_paths = vec!["src/model.rs".to_owned()];
    }
    review.segments[0].hunk_refs = vec![HunkRef {
        file_path: "src/model.rs".to_owned(),
        old_start: 1,
    }];
    review.segments[1].hunk_refs = vec![HunkRef {
        file_path: "src/model.rs".to_owned(),
        old_start: 3,
    }];
    let diff = DiffSnapshot {
        base_sha: "1111111111111111111111111111111111111111".to_owned(),
        head_sha: "2222222222222222222222222222222222222222".to_owned(),
        files: vec![ChangedFile {
            path: "src/model.rs".to_owned(),
            previous_path: None,
            status: FileStatus::Modified,
            additions: 2,
            deletions: 2,
            binary: false,
            ignored: false,
            hunks: vec![
                Hunk {
                    old_start: 1,
                    old_count: 2,
                    new_start: 1,
                    new_count: 2,
                    lines: vec![
                        line(LineKind::Delete, "line1 OLD", Some(1), None),
                        line(LineKind::Add, "line1 NEW", None, Some(1)),
                        line(LineKind::Context, "mid", Some(2), Some(2)),
                    ],
                },
                Hunk {
                    old_start: 3,
                    old_count: 1,
                    new_start: 3,
                    new_count: 1,
                    lines: vec![
                        line(LineKind::Delete, "line3 OLD", Some(3), None),
                        line(LineKind::Add, "line3 NEW", None, Some(3)),
                    ],
                },
            ],
        }],
    };
    let mut contents: BTreeMap<String, FileContents> = BTreeMap::new();
    contents.insert(
        "src/model.rs".to_owned(),
        FileContents {
            old: Some("line1 OLD\nmid\nline3 OLD\n".to_owned()),
            new: Some("line1 NEW\nmid\nline3 NEW\n".to_owned()),
        },
    );

    let html = render_with_diff_and_contents(
        &review,
        Some(&diff),
        Some(&contents),
        None,
        ThemeVersion::V3,
    )
    .expect("renders with contents");
    let value = run_data(&html);

    // Per-segment filtering semantics: non-segment hunks
    // are applied to the old content, then the intermediate is diffed
    // against the new content. So segment 1's base already carries
    // segment 2's line3 change: its OLD form is gone and the NEW form
    // shows as context, while line1 is this segment's own delta.
    let ch1_html = value["segments"][0]["segmentHtml"][0]["renderedHtml"]
        .as_str()
        .expect("ch1 view html");
    assert!(ch1_html.contains("line1 NEW"), "{ch1_html}");
    assert!(ch1_html.contains("line1 OLD"), "{ch1_html}");
    assert!(!ch1_html.contains("line3 OLD"), "{ch1_html}");
    assert!(ch1_html.contains("line3 NEW"), "{ch1_html}");

    let ch2_html = value["segments"][1]["segmentHtml"][0]["renderedHtml"]
        .as_str()
        .expect("ch2 view html");
    assert!(ch2_html.contains("line3 NEW"), "{ch2_html}");
    assert!(ch2_html.contains("line3 OLD"), "{ch2_html}");
    assert!(!ch2_html.contains("line1 OLD"), "{ch2_html}");
}

#[test]
fn viewer_state_passes_through_to_run_data() {
    let viewer_state = RenderViewerState {
        segment_ids: vec!["segment_1".to_owned()],
        key_change_ids: vec!["kc-1".to_owned()],
        file_paths: vec!["src/model.rs".to_owned()],
    };
    let html = render_with_diff_and_contents(
        &fixture(),
        None,
        None,
        Some(&viewer_state),
        ThemeVersion::V3,
    )
    .expect("renders with view state");
    let value = run_data(&html);
    assert_eq!(
        value["viewerState"],
        serde_json::json!({
            "segmentIds": ["segment_1"],
            "keyChangeIds": ["kc-1"],
            "filePaths": ["src/model.rs"],
        })
    );
}

fn script_src_hash_count(html: &str) -> usize {
    let csp = between(
        html,
        "http-equiv=\"Content-Security-Policy\" content=\"",
        "\">",
    );
    let directive = csp
        .split(';')
        .find(|directive| directive.trim_start().starts_with("script-src"))
        .expect("script-src directive present");
    directive.matches("'sha256-").count()
}

#[test]
fn mermaid_bundle_injected_with_csp_hash_only_when_diagram_present() {
    let mut with_fence = fixture();
    with_fence.summary.prologue.diagram = None;
    with_fence.segments[0].summary = "Intro\n\n```mermaid\ngraph TD\n    A-->B\n```".to_owned();
    let html = render(&with_fence).expect("renders with fence");
    assert!(
        html.contains(MERMAID_JS),
        "vendored mermaid bundle injected"
    );
    assert_eq!(executable_scripts(&html).len(), 4);
    assert_eq!(script_src_hash_count(&html), 4, "4th hash covers mermaid");
    assert_csp_hashes_match_emitted_bytes(&html, 3, true);

    let mut without = fixture();
    without.summary.prologue.diagram = None;
    let html = render(&without).expect("renders without diagram");
    assert!(
        !html.contains(MERMAID_JS),
        "no mermaid without diagram source"
    );
    let scripts = executable_scripts(&html);
    assert_eq!(scripts.len(), 3);
    assert_eq!(script_src_hash_count(&html), 3);
    assert_eq!(html.matches("</script>").count(), 4);
    let hashes: Vec<String> = scripts
        .iter()
        .map(|script| format!("'sha256-{}'", sha256_base64(script)))
        .collect();
    let expected_csp = format!(
        "default-src 'none'; script-src {} {} {}; style-src 'unsafe-inline'; \
         img-src data:; font-src data:; base-uri 'none'; form-action 'none'",
        hashes[0], hashes[1], hashes[2]
    );
    let csp = between(
        &html,
        "http-equiv=\"Content-Security-Policy\" content=\"",
        "\">",
    );
    assert_eq!(
        csp, expected_csp,
        "no-mermaid CSP byte-identical to baseline"
    );
}

#[test]
fn collapsing_long_context_runs_emit_separators_and_keep_hidden_rows() {
    let mut lines = Vec::new();
    for i in 0..10u32 {
        lines.push(line(
            LineKind::Context,
            &format!("ctxlead{i}"),
            Some(i + 1),
            Some(i + 1),
        ));
    }
    lines.push(line(LineKind::Add, "added_one = 1", None, Some(11)));
    for i in 0..10u32 {
        lines.push(line(
            LineKind::Context,
            &format!("ctxmid{i}"),
            Some(11 + i),
            Some(12 + i),
        ));
    }
    lines.push(line(LineKind::Add, "added_two = 2", None, Some(22)));
    for i in 0..8u32 {
        lines.push(line(
            LineKind::Context,
            &format!("ctxtrail{i}"),
            Some(21 + i),
            Some(23 + i),
        ));
    }
    let diff = DiffSnapshot {
        base_sha: "1111111111111111111111111111111111111111".to_owned(),
        head_sha: "2222222222222222222222222222222222222222".to_owned(),
        files: vec![ChangedFile {
            path: "src/collapse.py".to_owned(),
            previous_path: None,
            status: FileStatus::Modified,
            additions: 2,
            deletions: 0,
            binary: false,
            ignored: false,
            hunks: vec![Hunk {
                old_start: 1,
                old_count: 28,
                new_start: 1,
                new_count: 30,
                lines,
            }],
        }],
    };
    let html = render_with_diff(&fixture(), Some(&diff), None).expect("renders");
    let value = run_data(&html);
    let rendered = value["files"][0]["renderedHtml"]
        .as_str()
        .expect("rendered html");
    // Leading: 10 context, keep last 4 -> 6 hidden. Middle: 10, keep 4+4
    // -> 2 hidden. Trailing: 8, keep first 4 -> 4 hidden. One separator
    // per pane (4 panes) per collapsed run.
    for (label, dir) in [
        ("6 unmodified lines", "data-expand-down"),
        ("2 unmodified lines", "data-expand-both"),
        ("4 unmodified lines", "data-expand-up"),
    ] {
        assert_eq!(rendered.matches(label).count(), 4, "{label}: {rendered}");
        assert!(rendered.contains(dir), "{dir}: {rendered}");
    }
    assert_eq!(rendered.matches("data-separator=\"line-info\"").count(), 12);
    assert!(rendered.contains("data-separator-first"), "{rendered}");
    // Split emits two <code> columns (deletions + additions) in one <pre>
    // so the panes render side by side.
    assert_eq!(rendered.matches("<code").count(), 2, "{rendered}");
    assert!(rendered.contains("data-additions"), "{rendered}");
    let first_close = rendered.find("</code>").expect("deletions close");
    let deletions_segment = &rendered[..first_close];
    assert!(!deletions_segment.contains("added_one"), "{rendered}");
    assert!(!deletions_segment.contains("added_two"), "{rendered}");
    let code_tags: Vec<&str> = rendered
        .match_indices("<code")
        .map(|(start, _)| {
            let end = rendered[start..].find('>').expect("code open end") + start;
            &rendered[start..=end]
        })
        .collect();
    assert_eq!(code_tags.len(), 2, "{rendered}");
    fn row_span(tag: &str) -> &str {
        let start = tag.find("data-row-span=\"").expect("row span") + "data-row-span=\"".len();
        let end = tag[start..].find('"').expect("row span end") + start;
        &tag[start..end]
    }
    fn grid_span(tag: &str) -> &str {
        let start = tag.find("grid-row: span ").expect("grid span") + "grid-row: span ".len();
        let end = tag[start..].find(';').expect("grid span end") + start;
        &tag[start..end]
    }
    assert_eq!(row_span(code_tags[0]), row_span(code_tags[1]), "{rendered}");
    assert_eq!(
        grid_span(code_tags[0]),
        grid_span(code_tags[1]),
        "{rendered}"
    );
    assert_eq!(
        row_span(code_tags[0]),
        grid_span(code_tags[0]),
        "{rendered}"
    );
    assert!(code_tags[0].contains("data-deletions"), "{rendered}");
    assert!(code_tags[1].contains("data-additions"), "{rendered}");
    // Hidden rows stay in the DOM (searchable), marked per collapse group.
    for hidden_text in ["ctxlead0", "ctxlead5", "ctxmid4", "ctxtrail7"] {
        assert!(rendered.contains(hidden_text), "{hidden_text}: {rendered}");
    }
    assert!(
        rendered.contains("hidden data-collapsed-group="),
        "{rendered}"
    );
    assert!(rendered.contains("added_one"), "{rendered}");
    assert!(rendered.contains("added_two"), "{rendered}");

    // Short context (the shared fixture: 1 context line each side) never
    // collapses.
    let short = render_with_diff(&fixture(), Some(&diff_fixture()), None).expect("renders");
    let short_value = run_data(&short);
    let short_rendered = short_value["files"][0]["renderedHtml"]
        .as_str()
        .expect("short rendered html");
    assert!(
        !short_rendered.contains("unmodified lines"),
        "{short_rendered}"
    );
    assert!(
        !short_rendered.contains("data-separator"),
        "{short_rendered}"
    );
}

#[test]
fn collapsing_over_twenty_lines_tags_each_hidden_logical_line() {
    let mut lines = Vec::new();
    for i in 0..30u32 {
        lines.push(line(
            LineKind::Context,
            &format!("ctxbulk{i}"),
            Some(i + 1),
            Some(i + 1),
        ));
    }
    lines.push(line(LineKind::Add, "added_bulk = 1", None, Some(31)));
    let diff = DiffSnapshot {
        base_sha: "1111111111111111111111111111111111111111".to_owned(),
        head_sha: "2222222222222222222222222222222222222222".to_owned(),
        files: vec![ChangedFile {
            path: "src/collapse_bulk.py".to_owned(),
            previous_path: None,
            status: FileStatus::Modified,
            additions: 1,
            deletions: 0,
            binary: false,
            ignored: false,
            hunks: vec![Hunk {
                old_start: 1,
                old_count: 30,
                new_start: 1,
                new_count: 31,
                lines,
            }],
        }],
    };
    let html = render_with_diff(&fixture(), Some(&diff), None).expect("renders");
    let value = run_data(&html);
    let rendered = value["files"][0]["renderedHtml"]
        .as_str()
        .expect("rendered html");
    // Leading run of 30 keeps the last 4, hiding 26 logical lines in one
    // group; every hidden logical line is tagged in all four panes
    // (old/new gutter + content), so 26 * 4 cells carry the attribute.
    assert_eq!(
        rendered.matches("26 unmodified lines").count(),
        4,
        "{rendered}"
    );
    for index in 0..26 {
        let key = format!("data-collapsed-line=\"0:{index}\"");
        assert_eq!(rendered.matches(&key).count(), 4, "{key}: {rendered}");
    }
    assert_eq!(
        rendered.matches("data-collapsed-line=").count(),
        104,
        "{rendered}"
    );
    assert!(
        !rendered.contains("data-collapsed-line=\"0:26\""),
        "kept line must not be tagged: {rendered}"
    );
    assert!(rendered.contains("ctxbulk0"), "{rendered}");
    assert!(rendered.contains("ctxbulk26"), "{rendered}");
    assert!(rendered.contains("added_bulk"), "{rendered}");
}

#[test]
fn highlighting_wraps_escaped_tokens_by_language() {
    let diff = DiffSnapshot {
        base_sha: "1111111111111111111111111111111111111111".to_owned(),
        head_sha: "2222222222222222222222222222222222222222".to_owned(),
        files: vec![
            ChangedFile {
                path: "src/high.py".to_owned(),
                previous_path: None,
                status: FileStatus::Modified,
                additions: 3,
                deletions: 0,
                binary: false,
                ignored: false,
                hunks: vec![Hunk {
                    old_start: 1,
                    old_count: 0,
                    new_start: 1,
                    new_count: 3,
                    lines: vec![
                        line(LineKind::Add, "x = \"hi\"  # c", None, Some(1)),
                        line(LineKind::Add, "thing = Thing()", None, Some(2)),
                        line(LineKind::Add, "<div>", None, Some(3)),
                    ],
                }],
            },
            ChangedFile {
                path: "src/high.ts".to_owned(),
                previous_path: None,
                status: FileStatus::Modified,
                additions: 1,
                deletions: 0,
                binary: false,
                ignored: false,
                hunks: vec![Hunk {
                    old_start: 1,
                    old_count: 0,
                    new_start: 1,
                    new_count: 1,
                    lines: vec![line(LineKind::Add, "const x: number = 1", None, Some(1))],
                }],
            },
        ],
    };
    let html = render_with_diff(&fixture(), Some(&diff), None).expect("renders");
    let value = run_data(&html);
    let py = value["files"][0]["renderedHtml"].as_str().expect("py html");
    assert!(
        py.contains("<span class=\"tok-s\">&quot;hi&quot;</span>"),
        "{py}"
    );
    assert!(py.contains("<span class=\"tok-c\"># c</span>"), "{py}");
    assert!(py.contains("<span class=\"tok-t\">Thing</span>"), "{py}");
    assert!(py.contains("&lt;div&gt;"), "{py}");
    assert!(!py.contains("<div>"), "raw code markup leaked: {py}");
    assert_eq!(
        py.matches("<span").count(),
        py.matches("</span>").count(),
        "{py}"
    );

    let ts = value["files"][1]["renderedHtml"].as_str().expect("ts html");
    assert!(ts.contains("<span class=\"tok-k\">const</span>"), "{ts}");
    assert!(ts.contains("<span class=\"tok-n\">1</span>"), "{ts}");
    assert_eq!(
        ts.matches("<span").count(),
        ts.matches("</span>").count(),
        "{ts}"
    );
}

#[test]
fn feedback_panel_dark_css_is_in_rendered_template() {
    let html = render(&fixture()).expect("renders");
    assert!(
        html.contains(".feedback-panel textarea{background:var(--background)"),
        "feedback textarea dark rule"
    );
    assert!(
        html.contains(".feedback-panel{margin:16px 24px 24px;background:var(--card)"),
        "feedback panel uses card surface token"
    );
    assert!(
        html.contains(".feedback-panel button{"),
        "feedback buttons restyled"
    );
    assert!(
        html.contains(".feedback-draft-banner{"),
        "feedback banner restyled"
    );
    assert!(
        html.contains(".feedback-panel select{background:var(--background)"),
        "feedback select dark rule"
    );
    // Token highlight palette is emitted with the template CSS.
    assert!(html.contains(".tok-k{color:#FF678D}"), "tok-k palette");
    assert!(html.contains(".tok-s{color:#5ECC71}"), "tok-s palette");
}

#[test]
fn rendered_document_passes_structural_validation() {
    let html = render(&fixture()).expect("fixture renders");
    assert_eq!(
        validate_html_document(&html),
        Vec::<String>::new(),
        "good rendered fixture must validate clean"
    );
}

#[test]
fn structural_validation_flags_tampered_rendered_documents() {
    let html = render(&fixture()).expect("fixture renders");

    let cases: Vec<(String, &str)> = vec![
        (
            html.replacen("</title>", "@@OPENFOX_TITLE@@</title>", 1),
            "@@OPENFOX_TITLE@@",
        ),
        (
            html.replacen("\"review_test123\"", "\"review_test123", 1),
            "not valid JSON",
        ),
        (
            html.replacen("\"review_test123\"", "\"x</script>y\"", 1),
            "breakout",
        ),
        (
            html.replacen("<main id=\"app\">", "<main id=\"other\">", 1),
            "<main id=\"app\"",
        ),
        (
            html.trim_end()
                .strip_suffix("</html>")
                .expect("rendered document ends with </html>")
                .to_owned(),
            "</html>",
        ),
    ];

    for (tampered, needle) in cases {
        let problems = validate_html_document(&tampered);
        assert!(
            problems.iter().any(|problem| problem.contains(needle)),
            "expected a problem containing {needle:?}, got {problems:?}"
        );
    }
}

/// html-conform conformance for a representative rendered review.
///
/// The rendered fixture is not finding-free: html-conform reports
/// three pre-existing classes, none introduced by this test's track.
/// The allowlist below is message-specific so a genuinely new finding
/// (new rule, or a new message under a known rule) still fails:
///
/// - `parser.html5` "a control character in the input stream": a
///   single `0x01` byte inside the vendored `mermaid.min.js` bundle.
/// - `schema.html5` "missing required content at ...": the static
///   template's `<img id="ofx-logo" alt="OpenFox">` carries no `src`;
///   the template script fills it from a data URI at runtime.
/// - `csp.meta-enforcement` (Untested, not an error): the checker
///   does not evaluate hash-based CSP sources against inline scripts.
#[test]
fn rendered_document_has_no_new_html_conform_findings() {
    let allowlisted = |rule_id: &str, message: &str| match rule_id {
        "parser.html5" => message == "a control character in the input stream",
        "schema.html5" => message == "missing required content at 429:186",
        "csp.meta-enforcement" => {
            message.starts_with("Inline content is governed by a Content Security Policy")
        }
        _ => false,
    };

    let html = render(&fixture()).expect("fixture renders");
    let report = html_conform::check(&html).expect("html-conform check runs");
    let converted = report.to_report();
    let all: Vec<String> = converted
        .findings
        .iter()
        .map(|finding| format!("{}: {}", finding.rule_id, finding.message))
        .collect();
    let unexpected: Vec<String> = converted
        .findings
        .iter()
        .filter(|finding| !allowlisted(&finding.rule_id, &finding.message))
        .map(|finding| format!("{}: {}", finding.rule_id, finding.message))
        .collect();
    assert!(
        unexpected.is_empty(),
        "new html-conform findings beyond the documented allowlist: {unexpected:?}; \
         all findings: {all:?}"
    );
    for (rule, expected) in [
        ("parser.html5", 1),
        ("schema.html5", 1),
        ("csp.meta-enforcement", 5),
    ] {
        let count = converted
            .findings
            .iter()
            .filter(|finding| finding.rule_id == rule)
            .count();
        assert_eq!(
            count, expected,
            "allowlisted class {rule} changed count ({count} vs {expected}); \
             update the documented allowlist deliberately"
        );
    }
}

#[test]
fn markdown_renders_frontmatter_overview_segments_findings_and_files() {
    let md = render_md(&fixture()).expect("fixture renders markdown");

    assert!(md.starts_with("---\ntitle: \"Review summary\"\nreview_id: review_test123\n"));
    assert!(md.contains("repository: example/project\n"));
    assert!(md.contains("totals:\n  files: 3\n  segments: 2\n"));
    assert_eq!(
        md.matches("\n# ").count() + usize::from(md.starts_with("# ")),
        1
    );
    assert!(md.contains("# Review summary\n"));
    for token in [
        "@@TITLE@@",
        "@@TOC@@",
        "@@OVERVIEW@@",
        "@@SEGMENTS@@",
        "@@FINDINGS@@",
        "@@FILES@@",
        "@@RAW_DIFF@@",
    ] {
        assert!(!md.contains(token), "unfilled token {token}");
    }

    assert!(md.contains("What changed and why"));
    assert!(md.contains("Users lose data when the cache goes stale"));
    assert!(md.contains("The cache was not invalidated on write"));
    assert!(md.contains("- **Pill styling** — Adds **risk pills** to segments"));
    assert!(md.contains("- **Check auth paths** (critical, security)"));
    assert!(md.contains("```mermaid\ngraph TD\n    accTitle: Overview diagram\n"));
    assert!(md.contains("**medium** — Touches three modules"));

    assert!(md.contains("### 1. Data model changes"));
    assert!(md.contains("- [ ] Is ordering preserved? — `src/model.rs`:2 (additions)"));
    assert!(md.contains("- Data loss if migration fails"));
    assert!(md.contains("> [!TIP]\n> Clearance note: Checked callers; no issues found"));

    assert!(md.contains("### Potential invalid state"));
    assert!(md.contains("> [!WARNING]\n> severity: warning · `src/model.rs`:10–12 · confidence 90% · id: `finding_1`"));
    assert!(md.contains(
        "<details>\n<summary>Evidence</summary>\n\n```rust\nevidence line\n```\n\n</details>"
    ));

    assert!(md.contains("| File | Status | + | − |\n| :--- | :--- | ---: | ---: |"));
    assert!(md.contains("[`src/model.rs`](#srcmodelrs)"));
    assert!(md.contains("_No patch available (IR-only render)._"));
    assert!(!md.contains("renderedHtml"));
    assert!(md.ends_with('\n') && !md.ends_with("\n\n"));
}

#[test]
fn markdown_with_diff_embeds_each_patch_once_with_rename_and_binary_notes() {
    let md = render_md_with_diff(&fixture(), Some(&diff_fixture()))
        .expect("fixture renders markdown with diff");

    assert_eq!(
        md.matches("diff --git a/src/old_model.rs b/src/model.rs")
            .count(),
        1
    );
    assert!(md.contains("```diff\ndiff --git a/src/old_model.rs b/src/model.rs"));
    assert!(md.contains("renamed · +1 −1 · renamed from `src/old_model.rs`"));
    assert!(md.contains("-    old_code();"));
    assert!(md.contains("+    new_code();"));
    assert!(md.contains("_Binary file — no patch._"));
}

#[test]
fn markdown_summary_mermaid_gains_accessibility_and_loses_init_directive() {
    let mut review = fixture();
    review.segments[0].summary =
        "Intro.\n\n```mermaid\n%%{init: {'theme':'dark'}}%%\ngraph TD\n    A-->B\n```".to_owned();
    let md = render_md(&review).expect("renders markdown");
    assert!(md.contains("Intro."));
    assert!(md.contains("accTitle: Segment 1 diagram"));
    assert!(md.contains("accDescr: Diagram for segment 1: Data model changes"));
    assert!(!md.contains("%%{init}"));
    assert_eq!(md.matches("```mermaid").count(), 2);
}

#[test]
fn markdown_credential_shaped_strings_are_refused_without_echoing_them() {
    let mut review = fixture();
    review.findings[0].body = "token ghp_1234567890abcdefghij here".to_owned();
    let err = render_md(&review).expect_err("credential-shaped IR must be refused");
    assert!(matches!(err, RenderError::CredentialLike { .. }));
    assert!(!err.to_string().contains("ghp_1234567890abcdefghij"));
}

#[test]
fn markdown_title_is_yaml_quoted_and_token_like_text_is_not_rescanned() {
    let mut review = fixture();
    review.summary.title = "T: @@OVERVIEW@@".to_owned();
    let md = render_md(&review).expect("renders markdown");
    assert!(md.contains("title: \"T: @@OVERVIEW@@\"\n"));
    assert!(md.contains("# T: @@OVERVIEW@@\n"));
    assert!(md.contains("### Why"));
}
