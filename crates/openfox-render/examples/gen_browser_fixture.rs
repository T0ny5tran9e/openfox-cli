//! Generates the Playwright browser-test artifact (Todo 18).
//!
//! Writes one self-contained review HTML file built through the real
//! renderer (`render_with_diff`): 2 segments, 3 review files, 4 findings
//! (one per severity mix + one malicious payload finding), and a diff
//! snapshot covering a rename, a binary file, and text hunks.
//! Invoked from Playwright global-setup; output path is argv[1] or the
//! default `tests/browser/fixtures/review.html` relative to the cwd.
// allow: SIZE_OK — single-purpose fixture builder, data only

use std::path::Path;

use openfox_diff::{ChangedFile, DiffLine, DiffSnapshot, FileStatus, Hunk, LineKind};
use openfox_schema::{
    Complexity, ComplexityLevel, DiffSide, FileEntry, Finding, FindingCategory, FindingSource,
    FocusArea, FocusAreaSeverity, FocusAreaType, KeyChange, LineRef, LineRefSide, Prologue,
    PrologueKeyChange, PullRequest, QualityReport, Repository, Review, RiskLevel, Segment,
    Severity, Summary,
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
        category: FindingCategory::Other,
        suggestion: None,
        fingerprint: None,
        source: FindingSource::Llm,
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
        schema_version: "4".to_owned(),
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
            prologue: Prologue {
                motivation: Some(
                    "The model needed a single entry point for state transitions.".to_owned(),
                ),
                root_cause: Some(
                    "Callers mutated state directly, bypassing validation.".to_owned(),
                ),
                outcome: Some("What changed and why".to_owned()),
                diagram: Some("flowchart LR\n    A[Caller] --> B[Model]".to_owned()),
                key_changes: vec![
                    PrologueKeyChange {
                        summary: "Guarded transitions".to_owned(),
                        description: "All mutations now go through the new API.".to_owned(),
                    },
                    PrologueKeyChange {
                        summary: "Legacy path removed".to_owned(),
                        description: "The old_code() call site was deleted.".to_owned(),
                    },
                ],
                focus_areas: vec![
                    FocusArea {
                        r#type: FocusAreaType::DataIntegrity,
                        severity: FocusAreaSeverity::Critical,
                        title: "State transition guard".to_owned(),
                        description: "Verify invalid transitions are rejected.".to_owned(),
                        locations: vec!["src/model.rs".to_owned()],
                    },
                    FocusArea {
                        r#type: FocusAreaType::MissingTestCoverage,
                        severity: FocusAreaSeverity::Info,
                        title: "Coverage note".to_owned(),
                        description: "Info-level areas stay in Review Focus.".to_owned(),
                        locations: vec!["src/main.rs".to_owned()],
                    },
                ],
                complexity: Some(Complexity {
                    level: ComplexityLevel::Medium,
                    reasoning: "Two call sites updated".to_owned(),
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
                hunk_refs: vec![],
                key_changes: vec![KeyChange {
                    content: "Did the guard reject invalid transitions?".to_owned(),
                    line_refs: vec![LineRef {
                        file_path: "src/model.rs".to_owned(),
                        side: LineRefSide::Additions,
                        start_line: 2,
                        end_line: 2,
                    }],
                }],
                risk: Some(RiskLevel::Medium),
                risk_reasons: vec![
                    "Touches the core state model.".to_owned(),
                    "No automated tests cover the guard.".to_owned(),
                ],
                finding_ids: vec!["finding_1".to_owned(), "finding_2".to_owned()],
                clearance_note: Some(
                    "Rename of old_model.rs carries no behavior change.".to_owned(),
                ),
            },
            Segment {
                id: "segment_2".to_owned(),
                title: "Call sites".to_owned(),
                summary: "Updates callers".to_owned(),
                file_paths: vec!["src/main.rs".to_owned(), "src/lib.rs".to_owned()],
                hunk_refs: vec![],
                key_changes: vec![KeyChange {
                    content: "Is start() called exactly once?".to_owned(),
                    line_refs: vec![LineRef {
                        file_path: "src/main.rs".to_owned(),
                        side: LineRefSide::Additions,
                        start_line: 5,
                        end_line: 5,
                    }],
                }],
                risk: Some(RiskLevel::Low),
                risk_reasons: vec!["Call-site updates only.".to_owned()],
                finding_ids: vec!["finding_3".to_owned(), "finding_4".to_owned()],
                clearance_note: None,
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
        quality: QualityReport::default(),
        blast_radius: None,
        effort: None,
        cross_repo: None,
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
                path: "src/main.rs".to_owned(),
                previous_path: None,
                status: FileStatus::Modified,
                additions: 1,
                deletions: 0,
                binary: false,
                ignored: false,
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
                ignored: false,
                hunks: vec![],
            },
        ],
    }
}

fn main() {
    let out = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "tests/browser/fixtures/review.html".to_owned());
    let theme_arg = std::env::args().nth(2).unwrap_or_default();
    let theme = match theme_arg.as_str() {
        "" | "v2" => openfox_render::ThemeVersion::V2,
        "v3" => openfox_render::ThemeVersion::V3,
        "v1" => openfox_render::ThemeVersion::V1,
        other => panic!("unknown theme '{other}': expected v1, v2, or v3"),
    };
    let html =
        openfox_render::render_with_diff_and_contents(&review(), Some(&diff()), None, None, theme)
            .expect("browser fixture renders");
    if let Some(parent) = Path::new(&out).parent() {
        std::fs::create_dir_all(parent).expect("fixture dir");
    }
    std::fs::write(&out, html).expect("write fixture");
    println!("wrote {out}");
}
