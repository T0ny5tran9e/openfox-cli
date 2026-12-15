//! Generates the Playwright browser-test artifact (Todo 18).
//!
//! Writes one self-contained review HTML file built through the real
//! renderer (`render_with_diff`): 2 chapters, 3 review files, 4 findings
//! (one per severity mix + one malicious payload finding), and a diff
//! snapshot covering a rename, a binary file, and text hunks.
//! Invoked from Playwright global-setup; output path is argv[1] or the
//! default `tests/browser/fixtures/review.html` relative to the cwd.
// allow: SIZE_OK — single-purpose fixture builder, data only

use std::path::Path;

use openfox_diff::{ChangedFile, DiffLine, DiffSnapshot, FileStatus, Hunk, LineKind};
use openfox_schema::{
    Chapter, DiffSide, FileEntry, Finding, PullRequest, Repository, Review, Severity, Summary,
};

struct Spec<'a> {
    severity: Severity,
    file_path: &'a str,
    start_line: u64,
    end_line: u64,
    confidence: f64,
    evidence: &'a [&'a str],
}

fn finding(id: &str, title: &str, body: &str, spec: Spec<'_>) -> Finding {
    Finding {
        id: id.to_owned(),
        severity: spec.severity,
        title: title.to_owned(),
        body: body.to_owned(),
        file_path: spec.file_path.to_owned(),
        start_line: spec.start_line,
        end_line: spec.end_line,
        side: DiffSide::Right,
        confidence: spec.confidence,
        evidence: spec.evidence.iter().map(|s| (*s).to_owned()).collect(),
    }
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

fn review() -> Review {
    Review {
        schema_version: "1".to_owned(),
        review_id: "review_browser1".to_owned(),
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
            title: "Browser fixture review".to_owned(),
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
                "Critical issue",
                "Invalid state transition corrupts the model.",
                Spec {
                    severity: Severity::Critical,
                    file_path: "src/model.rs",
                    start_line: 2,
                    end_line: 2,
                    confidence: 0.95,
                    evidence: &["src/model.rs:2"],
                },
            ),
            finding(
                "finding_2",
                "Unchecked boundary",
                "Skips validation at the boundary.",
                Spec {
                    severity: Severity::Warning,
                    file_path: "src/model.rs",
                    start_line: 10,
                    end_line: 12,
                    confidence: 0.9,
                    evidence: &["evidence line"],
                },
            ),
            finding(
                "finding_3",
                "Stale import",
                "Import removed upstream.",
                Spec {
                    severity: Severity::Info,
                    file_path: "src/main.rs",
                    start_line: 5,
                    end_line: 5,
                    confidence: 0.8,
                    evidence: &["evidence line"],
                },
            ),
            finding(
                "finding_4",
                "Suspicious payload",
                "</script><script>window.__pwned=1</script> \
                 javascript:alert(3) <img src=x onerror=window.__pwned=1>",
                Spec {
                    severity: Severity::Warning,
                    file_path: "src/lib.rs",
                    start_line: 1,
                    end_line: 1,
                    confidence: 0.5,
                    evidence: &["<img src=x onerror=window.__pwned=1>"],
                },
            ),
        ],
    }
}

fn diff() -> DiffSnapshot {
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
                path: "src/main.rs".to_owned(),
                previous_path: None,
                status: FileStatus::Modified,
                additions: 1,
                deletions: 0,
                binary: false,
                hunks: vec![Hunk {
                    old_start: 4,
                    old_count: 2,
                    new_start: 4,
                    new_count: 3,
                    lines: vec![
                        line(LineKind::Context, "fn run() {", Some(4), Some(4)),
                        line(LineKind::Add, "    start();", None, Some(5)),
                        line(LineKind::Context, "}", Some(5), Some(6)),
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

fn main() {
    let out = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "tests/browser/fixtures/review.html".to_owned());
    let html = openfox_render::render_with_diff(&review(), Some(&diff()), Some(1))
        .expect("browser fixture renders");
    if let Some(parent) = Path::new(&out).parent() {
        std::fs::create_dir_all(parent).expect("fixture dir");
    }
    std::fs::write(&out, html).expect("write fixture");
    println!("wrote {out}");
}
