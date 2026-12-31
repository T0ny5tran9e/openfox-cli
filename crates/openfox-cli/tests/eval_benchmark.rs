//! Nightly-style ignored eval harness (plan Todo 25e / ADR-0029).
//! Replays recorded fixture PR findings through deterministic matching and
//! writes precision/recall/token totals to .omo/evidence/.../eval.json.
//! NEVER gates PR CI.

use std::fs;
use std::path::PathBuf;

use openfox_schema::{DiffSide, Finding, FindingCategory, FindingSource, Severity};
use serde::Serialize;

fn fixture_finding(id: &str, path: &str, cat: FindingCategory, title: &str) -> Finding {
    Finding {
        id: id.to_owned(),
        severity: Severity::Warning,
        title: title.to_owned(),
        body: "fixture".to_owned(),
        file_path: path.to_owned(),
        start_line: 10,
        end_line: 10,
        side: DiffSide::Right,
        confidence: 0.8,
        evidence: vec!["e".to_owned()],
        category: cat,
        suggestion: None,
        fingerprint: None,
        source: FindingSource::Llm,
    }
}

#[derive(Serialize)]
struct EvalReport {
    fixture: String,
    expected: usize,
    actual: usize,
    true_positives: usize,
    false_positives: usize,
    false_negatives: usize,
    precision: f64,
    recall: f64,
    f1: f64,
    token_totals: TokenTotals,
    gated: bool,
}

#[derive(Serialize)]
struct TokenTotals {
    prompt_tokens: u64,
    completion_tokens: u64,
    total_tokens: u64,
}

fn f1(expected: &[Finding], actual: &[Finding]) -> (usize, usize, usize, f64, f64, f64) {
    // Match by (path, category, normalized title) - deterministic fixture matcher.
    let key = |f: &Finding| {
        (
            f.file_path.clone(),
            format!("{:?}", f.category),
            f.title.to_lowercase(),
        )
    };
    let exp: std::collections::BTreeSet<_> = expected.iter().map(key).collect();
    let act: std::collections::BTreeSet<_> = actual.iter().map(key).collect();
    let tp = exp.intersection(&act).count();
    let fp = act.difference(&exp).count();
    let fn_ = exp.difference(&act).count();
    let precision = if tp + fp == 0 {
        1.0
    } else {
        tp as f64 / (tp + fp) as f64
    };
    let recall = if tp + fn_ == 0 {
        1.0
    } else {
        tp as f64 / (tp + fn_) as f64
    };
    let f1 = if precision + recall == 0.0 {
        0.0
    } else {
        2.0 * precision * recall / (precision + recall)
    };
    (tp, fp, fn_, precision, recall, f1)
}

#[test]
#[ignore = "nightly eval harness; never gates PR CI (ADR-0029)"]
fn eval_benchmark() {
    // Recorded fixture PR (deterministic, fake LLM/stub forge stand-in):
    // expected findings represent "gold" labels; actual represent model output.
    let expected = vec![
        fixture_finding("e1", "src/lib.rs", FindingCategory::Bug, "Null deref"),
        fixture_finding(
            "e2",
            "src/lib.rs",
            FindingCategory::Security,
            "Unsanitized input",
        ),
        fixture_finding(
            "e3",
            "src/main.rs",
            FindingCategory::Maintainability,
            "Dead code",
        ),
    ];
    let actual = vec![
        fixture_finding("a1", "src/lib.rs", FindingCategory::Bug, "Null deref"),
        fixture_finding(
            "a2",
            "src/lib.rs",
            FindingCategory::Security,
            "Unsanitized input",
        ),
        fixture_finding("a3", "src/main.rs", FindingCategory::Style, "Naming nit"), // FP
    ];
    let (tp, fp, fn_, precision, recall, f1v) = f1(&expected, &actual);
    // Simulated token totals (would come from fake LLM response metadata in a live replay).
    let tokens = TokenTotals {
        prompt_tokens: 1200,
        completion_tokens: 300,
        total_tokens: 1500,
    };
    let report = EvalReport {
        fixture: "fixture-pr-001".to_owned(),
        expected: expected.len(),
        actual: actual.len(),
        true_positives: tp,
        false_positives: fp,
        false_negatives: fn_,
        precision,
        recall,
        f1: f1v,
        token_totals: tokens,
        gated: false,
    };
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out_dir = root.join(".omo/evidence/openfox-ci-pr-review-expansion");
    fs::create_dir_all(&out_dir).expect("evidence dir");
    let out_path = out_dir.join("eval.json");
    fs::write(&out_path, serde_json::to_string_pretty(&report).unwrap()).expect("write eval.json");
    assert!(out_path.exists());
    assert!((0.0..=1.0).contains(&report.precision));
    assert!((0.0..=1.0).contains(&report.recall));
    assert!(!report.gated);
}
