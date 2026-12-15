//! Todo 15 acceptance tests: single-file shell, CSP hashes, inertness of
//! malicious IR text, and credential-shaped refusal (spec §11.4/§11.5).
// allow: SIZE_OK — shared Review/diff fixture builders; splitting would duplicate them across test files

use base64::{Engine as _, engine::general_purpose::STANDARD};
use openfox_diff::{ChangedFile, DiffLine, DiffSnapshot, FileStatus, Hunk, LineKind};
use openfox_render::{RenderError, render, render_with_diff};
use openfox_schema::{
    Chapter, Complexity, ComplexityLevel, DiffSide, FileEntry, Finding, FocusArea,
    FocusAreaSeverity, FocusAreaType, HunkRef, KeyChange, LineRef, LineRefSide, Prologue,
    PrologueKeyChange, PullRequest, QualityReport, QualityStatus, Repository, Review, RiskLevel,
    Severity, Summary,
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
    }
}

/// Fixture per plan QA happy path: 2 chapters, 3 files, 4 findings.
fn fixture() -> Review {
    Review {
        schema_version: "2".to_owned(),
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
                    description: "Adds **risk pills** to chapters".to_owned(),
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
                        r#type: FocusAreaType::TestingGap,
                        severity: FocusAreaSeverity::Info,
                        title: "Info-only area should be hidden".to_owned(),
                        description: "Not worth a focus entry".to_owned(),
                        locations: vec!["src/lib.rs".to_owned()],
                    },
                ],
                complexity: Some(Complexity {
                    level: ComplexityLevel::Medium,
                    reasoning: "Touches three modules".to_owned(),
                }),
            },
            risk_context: "Areas requiring attention".to_owned(),
        },
        chapters: vec![
            Chapter {
                id: "chapter_1".to_owned(),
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
                checked_clear: None,
            },
            Chapter {
                id: "chapter_2".to_owned(),
                title: "Call sites".to_owned(),
                summary: "Updates callers".to_owned(),
                file_paths: vec!["src/main.rs".to_owned(), "src/lib.rs".to_owned()],
                hunk_refs: vec![],
                key_changes: vec![],
                risk: Some(RiskLevel::Low),
                risk_reasons: vec![],
                finding_ids: vec!["finding_3".to_owned(), "finding_4".to_owned()],
                checked_clear: Some("Checked callers; no issues found".to_owned()),
            },
        ],
        quality: QualityReport {
            status: QualityStatus::Full,
            warnings: vec![],
        },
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

#[test]
fn happy_path_renders_one_offline_file_with_matching_csp_hashes() {
    let review = fixture();
    let html = render(&review).expect("fixture renders");

    assert!(html.starts_with("<!doctype html>\n<html lang=\"en\" data-quality=\"full\">"));
    for needle in [
        "example/project",
        "#42",
        "What changed and why",
        "Areas requiring attention",
        "Data model changes",
        "Call sites",
        "src/model.rs",
        "src/lib.rs",
        "Potential invalid state",
        "Missing error handling",
        "confidence 0.90",
        "id=\"chapter-chapter_1\"",
        "id=\"finding-finding_3\"",
        "data-file-path=\"src/main.rs\"",
        "data-side=\"RIGHT\"",
        "3 files \u{00b7} 2 chapters \u{00b7} 4 findings",
    ] {
        assert!(html.contains(needle), "missing {needle}");
    }
    let header = between(&html, "id=\"review-header\"", "</header>");
    assert!(header.contains("222222222222"), "short head SHA");
    assert!(header.contains("111111111111"), "short base SHA");
    assert!(
        !header.contains("2222222222222222222222222222222222222222"),
        "no full head SHA"
    );
    assert!(
        !header.contains("1111111111111111111111111111111111111111"),
        "no full base SHA"
    );
    assert!(header.contains("2026-01-01"), "date-only generated row");
    assert!(
        !header.contains("2026-01-01T00:00:00Z"),
        "no timestamp in header"
    );
    // PR URL is inert text, never an href attribute.
    assert!(!html.contains("href=\"http"), "no http href attributes");
    assert!(!html.contains("href=\"https"), "no https href attributes");

    // Exactly one style block, three script blocks (data + review.js
    // + feedback.js, Todo 18 wiring).
    assert_eq!(html.matches("<style>").count(), 1);
    assert_eq!(html.matches("<script").count(), 3);
    assert_eq!(html.matches("</script>").count(), 3);

    // The embedded IR JSON decodes back to the identical Review.
    let data = between(
        &html,
        "<script type=\"application/json\" id=\"review-data\">",
        "</script>",
    );
    let decoded: Review = serde_json::from_str(data).expect("data block is valid JSON");
    assert_eq!(decoded, review);

    // CSP hashes recompute from the exact emitted bytes (both scripts).
    let style = between(&html, "<style>", "</style>");
    let scripts = executable_scripts(&html);
    assert_eq!(scripts.len(), 2, "review.js then feedback.js");
    assert!(scripts[1].contains("feedback-unsubmitted-banner"));
    assert!(scripts[1].contains("feedback-export-output"));
    let script = scripts.join("\n");
    let csp = between(
        &html,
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
    assert!(
        csp.contains(&format!("style-src 'sha256-{}'", sha256_base64(style))),
        "style hash: {csp}"
    );
    assert!(!csp.contains("'unsafe-inline'"), "hash-only CSP: {csp}");

    // Zero external references (attribute/tag scoped).
    let lowered = html.to_ascii_lowercase();
    for forbidden in [
        "<link",
        "src=\"http",
        "href=\"http",
        "@import",
        "url(http",
        "url(//",
    ] {
        assert!(!lowered.contains(forbidden), "external ref {forbidden}");
    }
    // No inline event handlers; JS wires listeners only, never evaluates.
    for handler in [" onclick=", " onload=", " onerror=", " onmouseover="] {
        assert!(!lowered.contains(handler), "inline handler {handler}");
    }
    assert!(script.contains("addEventListener"));
    for forbidden in ["eval", "innerHTML", "document.write", "new Function"] {
        assert!(
            !script.contains(forbidden),
            "executable script: {forbidden}"
        );
    }
}

#[test]
fn malicious_finding_text_renders_inert_and_cannot_break_out() {
    let mut review = fixture();
    review.findings[0].title = "<script>alert(1)</script>".to_owned();
    review.findings[0].body =
        "body </script><script>alert(2)</script> javascript:alert(3)".to_owned();
    review.findings[0].evidence = vec!["<img src=x onerror=alert(4)>".to_owned()];

    let html = render(&review).expect("malicious text still renders, as inert text");
    assert!(!html.contains("<script>alert"), "raw script tag leaked");
    assert!(!html.contains("</script><script>alert"), "breakout leaked");
    assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    assert!(html.contains("javascript:alert(3)"), "URL text stays text");
    assert!(!html.contains("href=\"javascript:"), "no javascript: href");

    // Data block: no payload `</script>` sequence, exactly the two real
    // closing tags (data block + executable script) in the whole document.
    let data = between(
        &html,
        "<script type=\"application/json\" id=\"review-data\">",
        "</script>",
    );
    assert!(!data.contains("</script"), "data block breakout");
    assert!(!data.contains("<script>alert"), "data block raw script");
    assert_eq!(html.matches("</script>").count(), 3);
    let decoded: Review = serde_json::from_str(data).expect("data block is valid JSON");
    assert_eq!(decoded, review, "neutralization is lossless");
}

#[test]
fn attribute_breakout_in_finding_id_is_escaped() {
    let mut review = fixture();
    review.findings[0].id = "\"><script>alert(1)</script>".to_owned();
    review.chapters[0].finding_ids[0] = review.findings[0].id.clone();

    let html = render(&review).expect("renders");
    assert!(!html.contains("\"><script>alert"), "attribute breakout");
    assert!(html.contains("&quot;&gt;&lt;script&gt;alert(1)"));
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

#[test]
fn findings_not_in_any_chapter_render_as_orphans() {
    let mut review = fixture();
    review.chapters[1].finding_ids.clear();
    let html = render(&review).expect("renders");
    assert!(html.contains("id=\"orphan-findings\""));
    assert!(html.contains("Missing error handling"));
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
fn nav_filters_and_detail_panel_present_in_shell() {
    let html = render(&fixture()).expect("fixture renders");
    for needle in [
        "id=\"chapter-nav\"",
        "href=\"#chapter-chapter_1\"",
        "href=\"#chapter-chapter_2\"",
        "href=\"#summary\"",
        "href=\"#risk-overview\"",
        "href=\"#files\"",
        "href=\"#findings-summary\"",
        "id=\"review-progress\"",
        "0/2 chapters \u{00b7} 0/3 files",
        "id=\"next-unreviewed\"",
        "id=\"reset-viewed\"",
        "data-viewed-kind=\"chapter\"",
        "data-viewed-kind=\"file\"",
        "data-viewed-kind=\"keychange\"",
        "data-viewed-id=\"chapter:chapter_1\"",
        "data-viewed-id=\"file:src/model.rs\"",
        "data-viewed-id=\"keychange:chapter_1:0\"",
        "id=\"keyboard-help\"",
        "ArrowDown",
        "id=\"findings-summary\"",
        "data-severity-filter=\"critical\"",
        "data-severity-filter=\"warning\"",
        "data-severity-filter=\"info\"",
        "data-severity-count=\"warning\"",
        "id=\"filter-status\"",
        "id=\"filter-reset\"",
        "id=\"finding-detail\"",
        "id=\"finding-detail-close\"",
        "id=\"finding-detail-title\"",
        "class=\"finding-select\"",
        "class=\"finding-source-link\"",
        "data-start-line=\"10\"",
        "data-end-line=\"12\"",
        "class=\"skip-link\"",
    ] {
        assert!(html.contains(needle), "missing {needle}");
    }
    assert!(
        !html.contains("<a href=\"#diff-viewer\">Diff viewer</a>"),
        "diff nav hidden without snapshot"
    );
    let lowered = html.to_ascii_lowercase();
    for handler in [
        " onclick=",
        " onchange=",
        " onfocus=",
        " onkeydown=",
        " onload=",
        " onerror=",
    ] {
        assert!(!lowered.contains(handler), "inline handler {handler}");
    }
    assert_eq!(html.matches("<script").count(), 3);
    assert_eq!(html.matches("</script>").count(), 3);
    let script = executable_scripts(&html).join("\n");
    assert!(script.contains("addEventListener"));
    assert!(script.contains("data-severity-filter"));
    assert!(script.contains("finding-detail"));
    assert!(script.contains("slugifyPath"));
    assert!(script.contains("data-viewed-id"));
    assert!(script.contains("pagehide"));
    assert!(script.contains("openfox.v2."));
    assert!(script.contains("#s="));
    assert!(script.contains("localStorage"));
    for forbidden in ["eval", "innerHTML", "document.write", "new Function"] {
        assert!(
            !script.contains(forbidden),
            "executable script: {forbidden}"
        );
    }
}

#[test]
fn render_with_diff_embeds_diff_block_generation_and_file_sections() {
    let review = fixture();
    let diff = diff_fixture();
    let html = render_with_diff(&review, Some(&diff), Some(7)).expect("renders with diff");

    assert!(
        html.contains("<dt class=\"meta-label\">Generation</dt><dd class=\"meta-value\">7</dd>"),
        "generation row"
    );
    assert_eq!(html.matches("<script").count(), 4);
    assert_eq!(html.matches("</script>").count(), 4);

    let data = between(
        &html,
        "<script type=\"application/json\" id=\"diff-data\">",
        "</script>",
    );
    let value: serde_json::Value = serde_json::from_str(data).expect("diff block is valid JSON");
    assert_eq!(
        value["base_sha"],
        "1111111111111111111111111111111111111111"
    );
    let renamed = &value["files"][0];
    assert_eq!(renamed["previous_path"], "src/old_model.rs");
    assert_eq!(renamed["status"], "renamed");
    let lines = renamed["hunks"][0]["lines"].as_array().expect("lines");
    assert_eq!(lines[1]["kind"], "delete");
    assert_eq!(lines[1]["old_line"], 2);
    assert!(lines[1]["new_line"].is_null());
    assert_eq!(lines[2]["kind"], "add");
    assert_eq!(lines[2]["new_line"], 2);
    assert!(lines[2]["old_line"].is_null());
    assert_eq!(value["files"][1]["binary"], true);

    for needle in [
        "id=\"file-src-model-rs\"",
        "id=\"file-assets-logo-png\"",
        "src/old_model.rs \u{2192} src/model.rs",
        "Binary file",
        "id=\"diff-line-src-model-rs-new-2\"",
        "id=\"diff-line-src-model-rs-old-2\"",
        "href=\"#file-src-model-rs\"",
        "id=\"hunk-src-model-rs-1\"",
        "href=\"#hunk-src-model-rs-1\"",
        "href=\"#diff-viewer\"",
    ] {
        assert!(html.contains(needle), "missing {needle}");
    }

    let style = between(&html, "<style>", "</style>");
    let scripts = executable_scripts(&html);
    assert_eq!(scripts.len(), 2);
    let csp = between(
        &html,
        "http-equiv=\"Content-Security-Policy\" content=\"",
        "\">",
    );
    for executable in &scripts {
        assert!(csp.contains(&format!("'sha256-{}'", sha256_base64(executable))));
    }
    assert!(csp.contains(&format!("style-src 'sha256-{}'", sha256_base64(style))));
    assert!(!csp.contains("'unsafe-inline'"));
}

#[test]
fn generation_and_diff_absent_gracefully_without_fabrication() {
    for html in [
        render(&fixture()).expect("render"),
        render_with_diff(&fixture(), None, None).expect("render_with_diff none"),
    ] {
        assert!(
            !html.contains("<dt class=\"meta-label\">Generation</dt>"),
            "no fabricated generation row"
        );
        assert!(!html.contains("id=\"diff-data\""), "no diff block");
        assert!(
            html.contains("No diff data embedded"),
            "explicit empty state"
        );
        assert_eq!(html.matches("</script>").count(), 3);
    }
    let empty = DiffSnapshot {
        base_sha: "1111111111111111111111111111111111111111".to_owned(),
        head_sha: "1111111111111111111111111111111111111111".to_owned(),
        files: vec![],
    };
    let html = render_with_diff(&fixture(), Some(&empty), Some(1)).expect("empty diff renders");
    assert!(html.contains("No changed files in this diff."));
    assert!(html.contains("id=\"diff-data\""));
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
fn malicious_diff_text_cannot_break_out_of_data_block() {
    let mut diff = diff_fixture();
    diff.files[0].hunks[0].lines[2].content = "</script><script>alert(9)</script>".to_owned();
    let html = render_with_diff(&fixture(), Some(&diff), None).expect("renders inert");
    assert!(!html.contains("<script>alert(9)"));
    assert!(
        html.contains("&lt;/script&gt;"),
        "server markup escapes diff text"
    );
    let data = between(
        &html,
        "<script type=\"application/json\" id=\"diff-data\">",
        "</script>",
    );
    assert!(!data.contains("</script"), "diff data breakout");
    assert_eq!(html.matches("</script>").count(), 4);
    let value: serde_json::Value = serde_json::from_str(data).expect("valid JSON");
    assert_eq!(
        value["files"][0]["hunks"][0]["lines"][2]["content"], "</script><script>alert(9)</script>",
        "neutralization is lossless"
    );
}

#[test]
fn prologue_sections_render_guided_content() {
    let html = render(&fixture()).expect("renders");
    for needle in [
        "Why this change?",
        "Users lose data when the cache goes stale",
        "Root cause:",
        "The cache was not invalidated on write",
        "What it does",
        "What changed and why",
        "Key Changes",
        "Pill styling",
        "risk pills",
        "Review Focus",
        "Check auth paths",
        "Auth logic changed",
        "critical",
        "complexity-pill complexity-medium",
        "complexity-level",
        "Touches three modules",
        "title=\"Touches three modules\"",
    ] {
        assert!(html.contains(needle), "missing {needle}");
    }
    assert!(
        html.contains("<strong>risk pills</strong>"),
        "prologue key-change description goes through markdown"
    );
    let focus = between(&html, "Review Focus", "complexity-pill");
    assert!(
        !focus.contains("Info-only area should be hidden"),
        "info focus areas hidden"
    );
    assert!(
        focus.contains(">auth.rs<"),
        "focus location is basename only: {focus}"
    );
    assert!(
        !focus.contains("src/auth.rs"),
        "focus location omits directory"
    );
    assert!(
        html.contains("<pre class=\"mermaid-source\" lang=\"mermaid\"><code>graph TD\n    A--&gt;B</code></pre>"),
        "prologue diagram renders as mermaid source pre"
    );
}

#[test]
fn chapter_risk_checklist_grouped_files_and_checked_clear_render() {
    let mut review = fixture();
    review.chapters[1]
        .file_paths
        .push("docs/guide.md".to_owned());
    review.files.push(FileEntry {
        path: "docs/guide.md".to_owned(),
        status: "added".to_owned(),
        additions: 5,
        deletions: 0,
    });
    let html = render(&review).expect("renders");
    for needle in [
        "<span class=\"chapter-index\">1</span>",
        "<span class=\"chapter-index\">2</span>",
        "class=\"risk-pill risk-medium\"",
        "Risk: Medium",
        "class=\"risk-pill risk-low\"",
        "Data loss if migration fails",
        "class=\"risk-reasons\"",
        "What to Review",
        "Is ordering preserved?",
        "href=\"#hunk-src-model-rs-1\"",
        "data-viewed-kind=\"keychange\"",
        "Checked clear:",
        "Checked callers; no issues found",
        "checked-clear",
        "file-dir-label",
        ">src</span>",
        ">docs</span>",
        "file-basename",
        ">model.rs</span>",
        ">guide.md</span>",
        "+12 -4",
        "+5 -0",
    ] {
        assert!(html.contains(needle), "missing {needle}");
    }
    assert_eq!(
        html.matches("What to Review").count(),
        1,
        "checklist hidden when empty"
    );
    let chapter_two = between(&html, "id=\"chapter-chapter_2\"", "</main>");
    assert!(
        !chapter_two.contains("what-to-review"),
        "no checklist box in chapter 2"
    );
}

#[test]
fn header_omits_zero_and_empty_rows_and_marks_degraded_quality() {
    let mut review = fixture();
    review.repository.owner = String::new();
    review.repository.id = 0;
    review.pull_request.number = 0;
    review.pull_request.url = String::new();
    review.quality = QualityReport {
        status: QualityStatus::Degraded,
        warnings: vec!["substantive chapter has no finding".to_owned()],
    };
    let html = render(&review).expect("renders");
    assert!(html.contains("data-quality=\"degraded\""));
    assert!(html.contains("Quality degraded"));
    assert!(html.contains("substantive chapter has no finding"));
    let header = between(&html, "id=\"review-header\"", "</header>");
    assert!(
        header.contains(">project</dd>"),
        "owner omitted from repository row: {header}"
    );
    assert!(
        !header.contains("Repository ID"),
        "zero repository id omitted"
    );
    assert!(
        !header.contains("Pull request"),
        "zero/empty PR rows omitted"
    );
    assert!(header.contains("3 files"), "counts line present");
}

#[test]
fn empty_chrome_is_hidden_and_skip_link_still_resolves() {
    let mut review = fixture();
    review.findings.clear();
    for chapter in &mut review.chapters {
        chapter.finding_ids.clear();
    }
    let html = render(&review).expect("renders");
    let visible = html
        .split("<script type=\"application/json\" id=\"review-data\">")
        .next()
        .expect("visible markup");
    assert!(!visible.contains("id=\"findings-summary\""));
    assert!(!visible.contains("href=\"#findings-summary\""));
    assert!(!visible.contains("data-severity-filter="));
    assert!(!visible.contains("id=\"finding-detail\""));
    assert!(
        visible.contains("href=\"#summary\""),
        "skip link retargets to prologue"
    );
    assert!(
        !visible.contains("<a href=\"#diff-viewer\">Diff viewer</a>"),
        "diff nav hidden without snapshot"
    );
    let with_diff = render_with_diff(&review, Some(&diff_fixture()), None).expect("renders");
    assert!(
        with_diff.contains("<a href=\"#diff-viewer\">Diff viewer</a>"),
        "diff nav shown with snapshot"
    );
}

#[test]
fn markdown_writer_blocks_xss_corpus_and_renders_safe_constructs() {
    let mut review = fixture();
    review.chapters[0].summary = concat!(
        "Safe <script>alert(1)</script> text\n\n",
        "[bad](javascript:alert(1)) and [bad2](\u{1}javascript:alert(1)) ",
        "and [bad3](java\tscript:alert(1)) and [evil](//evil.example/x)\n\n",
        "[ok](https://example.com) [rel](/docs/page) [frag](#chapter-1) [mail](mailto:a@b.c)\n\n",
        "![alt text](x.png\" onerror=\"alert(1))\n\n",
        "# Heading {#x .y onclick=evil}\n\n",
        "```mermaid\n</pre><script>alert(9)</script>\n```\n\n",
        "```rust\nfn x() {}\n```\n\n",
        "- [ ] todo item\n- [x] done item\n\n",
        "~~gone~~ and `code`\n\n",
        "| A | B |\n|---|---|\n| 1 | 2 |\n",
    )
    .to_owned();
    let html = render(&review).expect("renders");
    let chapter = between(
        &html,
        "id=\"chapter-chapter_1\"",
        "id=\"chapter-chapter_2\"",
    );
    assert!(
        !chapter.contains("<script>alert"),
        "raw script leaked: {chapter}"
    );
    assert!(
        !chapter.contains("href=\"javascript:"),
        "javascript href leaked"
    );
    assert!(
        !chapter.contains("href=\"//evil"),
        "protocol-relative href leaked"
    );
    assert!(!chapter.contains("<img"), "image tag leaked");
    assert!(
        !chapter.contains("</pre><script>"),
        "mermaid breakout leaked"
    );
    assert!(
        chapter.contains("&lt;/pre&gt;&lt;script&gt;"),
        "mermaid content escaped"
    );
    assert!(
        chapter.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
        "raw html escaped as text"
    );
    assert!(
        !chapter.contains("<h1 id=\"x\""),
        "heading attributes not emitted"
    );
    assert!(
        !chapter.contains("class=\"y\""),
        "heading classes not emitted"
    );
    assert!(
        chapter.contains("href=\"https://example.com\""),
        "https link kept"
    );
    assert!(
        chapter.contains("href=\"/docs/page\""),
        "relative link kept"
    );
    assert!(
        chapter.contains("href=\"#chapter-1\""),
        "fragment link kept"
    );
    assert!(
        chapter.contains("href=\"mailto:a@b.c\""),
        "mailto link kept"
    );
    assert!(chapter.contains("alt text"), "image alt text kept");
    assert!(
        chapter.contains("<pre class=\"mermaid-source\" lang=\"mermaid\"><code>"),
        "mermaid fence rendered as source pre"
    );
    assert!(
        chapter.contains("language-rust"),
        "other fences keep language class"
    );
    assert!(
        chapter.contains("type=\"checkbox\" disabled"),
        "task list marker rendered"
    );
    assert!(
        chapter.contains("<del>gone</del>"),
        "strikethrough rendered"
    );
    assert!(
        chapter.contains("<code>code</code>"),
        "inline code rendered"
    );
    assert!(chapter.contains("<table>"), "table rendered");
    assert!(
        !chapter.contains("text-align"),
        "table alignment style must not be emitted: {chapter}"
    );
    assert!(chapter.contains("todo item"), "task text kept");
    let csp = between(
        &html,
        "http-equiv=\"Content-Security-Policy\" content=\"",
        "\">",
    );
    assert!(csp.contains("default-src 'none'"), "csp baseline: {csp}");
    assert!(!csp.contains("'unsafe-inline'"), "hash-only csp: {csp}");
}

#[test]
fn markdown_writer_blocks_additional_xss_vectors() {
    let mut review = fixture();
    review.chapters[0].summary = concat!(
        "[upper](JAVASCRIPT:alert(1)) [data](data:text/html;base64,PHNjcmlwdD5hbGVydCgxKTw=) ",
        "[vb](vbscript:msgbox(1)) [slashbs](</\\evil.example/x>) [bsbs](<\\\\evil.example/x>) ",
        "[quote](<https://example.com/\"onclick=\"alert(1)>) ",
        "<javascript:alert(2)> <someone@example.com> [bademail](foo:bar@example.com)\n\n",
        "| A | B |\n|:---|---:|\n| 1 | 2 |\n",
    )
    .to_owned();
    let html = render(&review).expect("renders");
    let chapter = between(
        &html,
        "id=\"chapter-chapter_1\"",
        "id=\"chapter-chapter_2\"",
    );
    let lowered = chapter.to_ascii_lowercase();
    for leaked in [
        "href=\"javascript:",
        "href=\"data:",
        "href=\"vbscript:",
        "href=\"/\\evil",
        "href=\"\\\\evil",
        "href=\"//evil",
        "mailto:javascript:",
        "mailto:foo:",
    ] {
        assert!(!lowered.contains(leaked), "leaked {leaked}: {chapter}");
    }
    assert!(
        !chapter.contains("\"onclick=\"alert"),
        "href quote-breakout leaked an attribute: {chapter}"
    );
    assert!(
        chapter.contains("href=\"mailto:someone@example.com\""),
        "safe email autolink renders as mailto: {chapter}"
    );
    assert!(chapter.contains("<table>"), "aligned table still renders");
    assert!(
        !chapter.contains("text-align"),
        "no text-align style emission: {chapter}"
    );
}

#[test]
fn key_change_anchor_falls_back_to_file_anchor_without_snapshot_match() {
    let mut review = fixture();
    review.chapters[0].key_changes[0].line_refs = vec![LineRef {
        file_path: "ghost.txt".to_owned(),
        side: LineRefSide::Additions,
        start_line: 1,
        end_line: 1,
    }];
    let html = render(&review).expect("renders");
    assert!(
        html.contains("href=\"#file-ghost-txt\""),
        "unmatched key change uses file anchor, not an arbitrary hunk_ref: {html}"
    );
}

#[test]
fn fenced_diagram_renders_without_literal_fence_lines() {
    let mut review = fixture();
    review.summary.prologue.diagram = Some("```mermaid\ngraph TD\n    A-->B\n```".to_owned());
    let html = render(&review).expect("renders");
    let visible = html
        .split("<script type=\"application/json\" id=\"review-data\">")
        .next()
        .expect("visible markup");
    let diagram = between(
        visible,
        "<pre class=\"mermaid-source\" lang=\"mermaid\"><code>",
        "</code></pre>",
    );
    assert_eq!(diagram, "graph TD\n    A--&gt;B");
    assert!(
        !visible.contains("```"),
        "literal fence lines leaked into visible markup"
    );
}
