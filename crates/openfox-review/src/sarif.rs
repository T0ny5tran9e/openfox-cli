//! SARIF 2.1.0 reader and clippy JSON ingestion (deterministic, no new deps).
//!
//! Produces `Finding{source: lint|sast}` evidence. The partial SARIF fingerprint
//! (`sha256(path|rule|trimmed_snippet)`) is stored ONLY in `evidence` (never as
//! `Finding.fingerprint`). Canonical `Finding.fingerprint` uses the shared v4 recipe.

use serde::Deserialize;

use openfox_schema::{
    DiffSide, Finding, FindingCategory, FindingSource, Severity, finding_fingerprint,
};

/// Result of ingesting external evidence.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct IngestReport {
    pub findings: Vec<Finding>,
    pub warnings: Vec<String>,
    pub ingested: usize,
    pub dropped: usize,
}

// ---- SARIF 2.1.0 minimal structs ----

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SarifLog {
    #[serde(default)]
    runs: Vec<SarifRun>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SarifRun {
    #[serde(default)]
    results: Vec<SarifResult>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SarifResult {
    #[serde(default)]
    rule_id: Option<String>,
    #[serde(default)]
    level: Option<String>,
    #[serde(default)]
    message: Option<SarifMessage>,
    #[serde(default)]
    locations: Vec<SarifLocation>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SarifMessage {
    #[serde(default)]
    text: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SarifLocation {
    #[serde(default)]
    physical_location: Option<PhysicalLocation>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PhysicalLocation {
    #[serde(default)]
    artifact_location: Option<ArtifactLocation>,
    #[serde(default)]
    region: Option<Region>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ArtifactLocation {
    #[serde(default)]
    uri: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Region {
    #[serde(default)]
    start_line: Option<u64>,
    #[serde(default)]
    _end_line: Option<u64>,
    #[serde(default)]
    snippet: Option<SarifMessage>,
}

fn sarif_level_to_severity(level: Option<&str>) -> Severity {
    match level.unwrap_or("warning").to_ascii_lowercase().as_str() {
        "error" => Severity::Warning,
        "warning" => Severity::Warning,
        "note" | "none" => Severity::Info,
        _ => Severity::Warning,
    }
}

/// Parse a SARIF 2.1.0 document. Malformed SARIF returns warnings, not a hard error.
#[must_use]
pub fn ingest_sarif(json: &str, review_id: &str) -> IngestReport {
    let mut report = IngestReport::default();
    let log: SarifLog = match serde_json::from_str(json) {
        Ok(v) => v,
        Err(e) => {
            report.warnings.push(format!("sarif parse skipped: {e}"));
            return report;
        }
    };

    let mut seen_keys: std::collections::HashSet<String> = std::collections::HashSet::new();
    for run in &log.runs {
        for (idx, result) in run.results.iter().enumerate() {
            let rule = result.rule_id.clone().unwrap_or_else(|| "sarif".into());
            let msg = result
                .message
                .as_ref()
                .and_then(|m| m.text.clone())
                .unwrap_or_else(|| rule.clone());
            let (path, line, snippet) = primary_location(result);
            let Some(path) = path else {
                report.dropped += 1;
                report
                    .warnings
                    .push(format!("sarif result {idx} missing location path; skipped"));
                continue;
            };
            let line = line.unwrap_or(1);
            let snippet = snippet.unwrap_or_else(|| msg.clone());
            let partial = partial_fingerprint(&path, &rule, &snippet);
            let dedupe_key = format!("{path}|{rule}|{line}|{}", trimmed_snippet(&snippet));
            if !seen_keys.insert(dedupe_key) {
                report.dropped += 1;
                continue;
            }

            // Body synthesized as `rule_id + snippet` under canonical recipe.
            let body = synth_body(&rule, &snippet);
            let canonical = finding_fingerprint(&path, line, &body);
            let finding = Finding {
                id: stable_sarif_id(review_id, &path, line, &rule, idx as u64),
                severity: sarif_level_to_severity(result.level.as_deref()),
                title: rule.clone(),
                body,
                file_path: path,
                start_line: line,
                end_line: line,
                side: DiffSide::Right,
                confidence: 1.0,
                evidence: vec![
                    format!("sarif_partial_fingerprint:{partial}"),
                    format!("sarif_rule:{rule}"),
                ],
                category: FindingCategory::Other,
                suggestion: None,
                fingerprint: Some(canonical),
                source: FindingSource::Sast,
            };
            report.ingested += 1;
            report.findings.push(finding);
        }
    }
    report
}

fn primary_location(r: &SarifResult) -> (Option<String>, Option<u64>, Option<String>) {
    let loc = r.locations.first();
    let pl = loc.and_then(|l| l.physical_location.as_ref());
    let path = pl
        .and_then(|p| p.artifact_location.as_ref())
        .and_then(|a| a.uri.clone())
        .map(|u| u.replace('\\', "/"));
    let line = pl
        .and_then(|p| p.region.as_ref())
        .and_then(|r| r.start_line);
    let snippet = pl
        .and_then(|p| p.region.as_ref())
        .and_then(|r| r.snippet.as_ref())
        .and_then(|m| m.text.clone());
    (path, line, snippet)
}

fn trimmed_snippet(s: &str) -> String {
    s.trim().chars().take(200).collect()
}

/// Partial fingerprint (evidence-only): sha256(path|rule|trimmed_snippet).
#[must_use]
pub fn partial_fingerprint(path: &str, rule: &str, snippet: &str) -> String {
    let key = format!("{path}|{rule}|{}", trimmed_snippet(snippet));
    openfox_core::ids::sha256_hex(key.as_bytes())[..12].to_owned()
}

fn synth_body(rule: &str, snippet: &str) -> String {
    let snip = trimmed_snippet(snippet);
    if snip.is_empty() {
        rule.to_owned()
    } else {
        format!("{rule}: {snip}")
    }
}

fn stable_sarif_id(review_id: &str, path: &str, line: u64, rule: &str, idx: u64) -> String {
    openfox_core::ids::stable_id(
        "finding",
        &[
            review_id,
            "sarif",
            path,
            &line.to_string(),
            rule,
            &idx.to_string(),
        ],
    )
}

// ---- cargo clippy --message-format=json ingestion ----

#[derive(Debug, Deserialize)]
struct ClippyMessage {
    #[serde(default)]
    reason: Option<String>,
    #[serde(default)]
    message: Option<ClippyDiag>,
}

#[derive(Debug, Deserialize)]
struct ClippyDiag {
    #[serde(default)]
    code: Option<ClippyCode>,
    #[serde(default)]
    level: Option<String>,
    #[serde(default)]
    message: Option<String>,
    #[serde(default)]
    spans: Vec<ClippySpan>,
}

#[derive(Debug, Deserialize)]
struct ClippyCode {
    #[serde(default)]
    code: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ClippySpan {
    #[serde(default)]
    file_name: Option<String>,
    #[serde(default)]
    line_start: Option<u64>,
    #[serde(default)]
    line_end: Option<u64>,
    #[serde(default)]
    is_primary: bool,
    #[serde(default)]
    text: Vec<ClippySpanText>,
}

#[derive(Debug, Deserialize)]
struct ClippySpanText {
    #[serde(default)]
    text: Option<String>,
}

/// Max lint/SAST findings ingested before truncation marker/count.
pub const MAX_INGESTED_FINDINGS: usize = 200;

/// Parse cargo clippy `--message-format=json` JSON-lines.
#[must_use]
pub fn ingest_clippy_json(json_lines: &str, review_id: &str) -> IngestReport {
    let mut report = IngestReport::default();
    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    for (li, line) in json_lines.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let msg: ClippyMessage = match serde_json::from_str(line) {
            Ok(v) => v,
            Err(_) => continue, // non-json/noise lines skipped
        };
        if msg.reason.as_deref() != Some("compiler-message") {
            continue;
        }
        let Some(diag) = msg.message else { continue };
        let Some(code) = diag.code.as_ref().and_then(|c| c.code.clone()) else {
            continue;
        };
        // Only clippy lints (or allow all codes? plan says "cargo clippy..." ingestion)
        // Keep any lint code; source is lint.
        let primary = diag
            .spans
            .iter()
            .find(|s| s.is_primary)
            .or_else(|| diag.spans.first());
        let Some(span) = primary else { continue };
        let Some(path) = span.file_name.clone() else {
            continue;
        };
        let path = path.replace('\\', "/");
        let line_no = span.line_start.unwrap_or(1);
        let end_line = span.line_end.unwrap_or(line_no);
        let snippet = span
            .text
            .first()
            .and_then(|t| t.text.clone())
            .or_else(|| diag.message.clone())
            .unwrap_or_else(|| code.clone());
        let partial = partial_fingerprint(&path, &code, &snippet);
        let dedupe_key = format!("{path}|{code}|{line_no}|{}", trimmed_snippet(&snippet));
        if !seen.insert(dedupe_key) {
            report.dropped += 1;
            continue;
        }
        if report.findings.len() >= MAX_INGESTED_FINDINGS {
            report.dropped += 1;
            continue;
        }
        let body = synth_body(&code, diag.message.as_deref().unwrap_or(&snippet));
        let canonical = finding_fingerprint(&path, line_no, &body);
        let severity = match diag.level.as_deref().unwrap_or("warning") {
            "error" => Severity::Warning,
            "warning" => Severity::Warning,
            "note" | "help" => Severity::Info,
            _ => Severity::Info,
        };
        report.findings.push(Finding {
            id: stable_sarif_id(review_id, &path, line_no, &code, li as u64),
            severity,
            title: code.clone(),
            body,
            file_path: path,
            start_line: line_no,
            end_line,
            side: DiffSide::Right,
            confidence: 1.0,
            evidence: vec![
                format!("sarif_partial_fingerprint:{partial}"),
                format!("lint_rule:{code}"),
            ],
            category: FindingCategory::Other,
            suggestion: None,
            fingerprint: Some(canonical),
            source: FindingSource::Lint,
        });
        report.ingested += 1;
    }
    if report.dropped > 0 && report.findings.len() >= MAX_INGESTED_FINDINGS {
        report.warnings.push(format!(
            "lint ingest truncated: dropped {} findings (cap {})",
            report.dropped, MAX_INGESTED_FINDINGS
        ));
    }
    report
}

/// Deduplicate findings by canonical fingerprint. Lint/SAST wins over LLM ties;
/// the losing LLM twin is demoted to an evidence note on the winner.
#[must_use]
pub fn dedupe_findings_by_canonical(mut findings: Vec<Finding>) -> (Vec<Finding>, usize) {
    use std::collections::HashMap;
    // stable order: keep first occurrence index, but prefer lint/sast over llm.
    let mut winner_by_fp: HashMap<String, usize> = HashMap::new();
    let mut demoted: usize = 0;

    // First pass: decide winners.
    for (i, f) in findings.iter().enumerate() {
        let Some(fp) = f.fingerprint.clone() else {
            continue;
        };
        match winner_by_fp.get(&fp).copied() {
            None => {
                winner_by_fp.insert(fp, i);
            }
            Some(wi) => {
                let w_is_llm = findings[wi].source == FindingSource::Llm;
                let c_is_llm = f.source == FindingSource::Llm;
                // lint/sast wins ties
                if w_is_llm && !c_is_llm {
                    winner_by_fp.insert(fp, i);
                }
                // if both llm or both non-llm, keep first
            }
        }
    }

    // Second pass: demote losers.
    let mut keep: Vec<bool> = vec![true; findings.len()];
    let mut notes: HashMap<usize, Vec<String>> = HashMap::new();
    for (i, f) in findings.iter().enumerate() {
        let Some(fp) = f.fingerprint.clone() else {
            continue;
        };
        let Some(&wi) = winner_by_fp.get(&fp) else {
            continue;
        };
        if wi == i {
            continue;
        }
        // i is loser
        keep[i] = false;
        demoted += 1;
        let note = format!(
            "demoted_duplicate:{:?}:{}:{}",
            f.source, f.file_path, f.start_line
        );
        notes.entry(wi).or_default().push(note);
        // preserve LLM evidence on the winner if loser was LLM? plan says "LLM twin demoted to evidence note"
        if f.source == FindingSource::Llm {
            let ev = format!("llm_twin_demoted:{}", f.id);
            notes.entry(wi).or_default().push(ev);
        }
    }

    for (wi, extra) in notes {
        for n in extra {
            if !findings[wi].evidence.contains(&n) {
                findings[wi].evidence.push(n);
            }
        }
    }

    let mut out = Vec::with_capacity(findings.len());
    for (i, f) in findings.into_iter().enumerate() {
        if keep[i] {
            out.push(f);
        }
    }
    (out, demoted)
}

/// Merge SARIF/lint evidence findings into an existing finding list.
/// Dedupes by canonical fingerprint (lint/SAST wins over LLM). Returns demoted count.
#[must_use]
pub fn merge_evidence_into_findings(existing: &mut Vec<Finding>, evidence: Vec<Finding>) -> usize {
    if evidence.is_empty() {
        return 0;
    }
    existing.extend(evidence);
    let (deduped, demoted) = dedupe_findings_by_canonical(std::mem::take(existing));
    *existing = deduped;
    demoted
}

#[cfg(test)]
mod tests {
    use super::*;
    use openfox_schema::{
        DiffSide, Finding, FindingCategory, FindingSource, Severity, finding_fingerprint,
    };

    fn llm_finding(path: &str, line: u64, body: &str) -> Finding {
        Finding {
            id: "llm1".into(),
            severity: Severity::Warning,
            title: "t".into(),
            body: body.into(),
            file_path: path.into(),
            start_line: line,
            end_line: line,
            side: DiffSide::Right,
            confidence: 0.8,
            evidence: vec!["llm".into()],
            category: FindingCategory::Other,
            suggestion: None,
            fingerprint: Some(finding_fingerprint(path, line, body)),
            source: FindingSource::Llm,
        }
    }

    #[test]
    fn sarif_ingests_three_results() {
        let sarif = r#"{
  "version": "2.1.0",
  "runs": [{
    "tool": {"driver": {"name": "demo"}},
    "results": [
      {"ruleId": "R1", "level": "warning", "message": {"text": "bad thing"}, "locations":[{"physicalLocation":{"artifactLocation":{"uri":"src/a.rs"},"region":{"startLine":10}}}]},
      {"ruleId": "R2", "level": "error", "message": {"text": "worse"}, "locations":[{"physicalLocation":{"artifactLocation":{"uri":"src/b.rs"},"region":{"startLine":20}}}]},
      {"ruleId": "R3", "level": "note", "message": {"text": "note"}, "locations":[{"physicalLocation":{"artifactLocation":{"uri":"src/c.rs"},"region":{"startLine":30}}}]}
    ]
  }]
}"#;
        let report = ingest_sarif(sarif, "rev1");
        assert_eq!(report.ingested, 3);
        assert_eq!(report.findings.len(), 3);
        assert!(report.warnings.is_empty());
        for f in &report.findings {
            assert_eq!(f.source, FindingSource::Sast);
            assert!(f.fingerprint.is_some());
            assert!(
                f.evidence
                    .iter()
                    .any(|e| e.starts_with("sarif_partial_fingerprint:"))
            );
            // must NOT use partial as canonical fingerprint field
            let partial = f
                .evidence
                .iter()
                .find(|e| e.starts_with("sarif_partial_fingerprint:"))
                .unwrap();
            let partial = partial.strip_prefix("sarif_partial_fingerprint:").unwrap();
            assert_ne!(f.fingerprint.as_deref().unwrap(), partial);
        }
    }

    #[test]
    fn malformed_sarif_warns_and_skips() {
        let report = ingest_sarif("{not json", "rev1");
        assert_eq!(report.findings.len(), 0);
        assert!(!report.warnings.is_empty());
    }

    #[test]
    fn dedupe_demotes_llm_twin_when_lint_exists() {
        // lint finding
        let sarif = r#"{"version":"2.1.0","runs":[{"tool":{"driver":{"name":"clippy"}},"results":[{"ruleId":"clippy::needless_bool","level":"warning","message":{"text":" needless bool "},"locations":[{"physicalLocation":{"artifactLocation":{"uri":"src/a.rs"},"region":{"startLine":10}}}]}]}]}"#;
        let mut report = ingest_sarif(sarif, "rev1");
        assert_eq!(report.findings.len(), 1);
        let lint = report.findings.pop().unwrap();
        // make an LLM finding with same canonical fingerprint key components
        let llm = llm_finding("src/a.rs", 10, &lint.body);
        let (deduped, demoted) = dedupe_findings_by_canonical(vec![lint, llm]);
        assert_eq!(demoted, 1);
        assert_eq!(deduped.len(), 1);
        assert_eq!(deduped[0].source, FindingSource::Sast);
        assert!(
            deduped[0]
                .evidence
                .iter()
                .any(|e| e.contains("llm_twin_demoted"))
        );
    }

    #[test]
    fn clippy_json_ingests() {
        let lines = r#"{"reason":"compiler-message","message":{"code":{"code":"clippy::let_and_return"},"level":"warning","message":"unneeded let binding","spans":[{"file_name":"src/lib.rs","line_start":5,"line_end":5,"is_primary":true,"text":[{"text":"let x = 1;"}]}]}}"#;
        let report = ingest_clippy_json(lines, "rev1");
        assert_eq!(report.ingested, 1);
        assert_eq!(report.findings[0].source, FindingSource::Lint);
    }
}
