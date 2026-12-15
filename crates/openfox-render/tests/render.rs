//! Todo 15 acceptance tests: single-file shell, CSP hashes, inertness of
//! malicious IR text, and credential-shaped refusal (spec §11.4/§11.5).
// allow: SIZE_OK — shared Review/diff fixture builders; splitting would duplicate them across test files

use base64::{Engine as _, engine::general_purpose::STANDARD};
use openfox_diff::{ChangedFile, DiffLine, DiffSnapshot, FileStatus, Hunk, LineKind};
use openfox_render::{RenderError, render, render_with_diff};
use openfox_schema::{
    Chapter, DiffSide, FileEntry, Finding, PullRequest, Repository, Review, Severity, Summary,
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
        schema_version: "1".to_owned(),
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
            prologue: "What changed and why".to_owned(),
            risk_context: "Areas requiring attention".to_owned(),
        },
        chapters: vec![
            Chapter {
                id: "chapter_1".to_owned(),
                title: "Data model changes".to_owned(),
                summary: "Introduces the new model".to_owned(),
                file_paths: vec!["src/model.rs".to_owned()],
                risk: "medium".to_owned(),
                finding_ids: vec!["finding_1".to_owned(), "finding_2".to_owned()],
            },
            Chapter {
                id: "chapter_2".to_owned(),
                title: "Call sites".to_owned(),
                summary: "Updates callers".to_owned(),
                file_paths: vec!["src/main.rs".to_owned(), "src/lib.rs".to_owned()],
                risk: "low".to_owned(),
                finding_ids: vec!["finding_3".to_owned(), "finding_4".to_owned()],
            },
        ],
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

    assert!(html.starts_with("<!doctype html>"));
    for needle in [
        "example/project",
        "#42",
        "2222222222222222222222222222222222222222",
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
    ] {
        assert!(html.contains(needle), "missing {needle}");
    }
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
        "href=\"#diff-viewer\"",
        "href=\"#findings-summary\"",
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
