//! `prep` and `show`: the prep/show pipeline surface (deterministic prep
//! artifact -> agent-authored narrative -> recompute + hard coverage
//! validation -> SQLite store -> single-HTML export).
//!
//! `prep` resolves a diff scope (committed / work / staged / unstaged),
//! formats the dual-number prep artifact, writes it under
//! `<repo>/.openfox/prep/`, and prints only its path on stdout.
//! `show` parses the agent's Review IR, recomputes the same scope
//! independently, hard-fails (exit 4) unless every non-ignored hunk is
//! covered by exactly one segment `hunk_refs` entry, sanitizes key-change
//! line refs by dropping out-of-hunk refs, unescapes literal `\n`, appends
//! the synthetic Other-changes segment for ignored/zero-hunk files, stores
//! the run in `<repo>/.openfox/openfox.sqlite` (never the diff), and
//! exports the single-file HTML unless `--no-export` was given.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command as ProcCommand;

use openfox_core::ids::sha256_hex;
use openfox_diff::{
    ChangedFile, ContentRef, DiffSnapshot, ResolvedScope, ScopeKindArg, content_refs, format_prep,
    resolve_scope, segment_floor_exempt,
};
use openfox_schema::{
    HunkRef, KeyChange, LineRef, LineRefSide, QualityReport, QualityStatus, Review, RiskLevel,
    Segment,
};
use openfox_store::{
    KeyChangeRecord, RunRecord, ScopeKind as StoreScopeKind, ScopeTriple, SegmentRecord, Store,
    ViewerState as StoreViewerState, key_change_external_id, scope_key, segment_external_id,
};

use crate::error::CliError;
use crate::{CmdOutcome, PrepArgs, ShowArgs, is_degraded};

const MAX_CONTENT_BYTES: usize = 5 * 1024 * 1024;
const RESERVED_OTHER_ID: &str = "segment-supporting";
const OTHER_SUMMARY: &str = "Lockfiles, generated files, binary assets, and other ignored \
files, plus pure renames or moves not covered by other segments.";

fn git_err(err: openfox_diff::DiffError) -> CliError {
    CliError::GitDiff(err.to_string())
}

pub(crate) fn store_err(err: openfox_store::StoreError) -> CliError {
    CliError::General(format!("store: {err}"))
}

fn kind_arg(value: Option<&str>) -> ScopeKindArg {
    match value {
        Some("committed") => ScopeKindArg::Committed,
        Some("work") => ScopeKindArg::Work,
        Some("staged") => ScopeKindArg::Staged,
        Some("unstaged") => ScopeKindArg::Unstaged,
        _ => ScopeKindArg::Auto,
    }
}

/// Map a resolved diff scope onto the store's scope triple.
pub(crate) fn store_triple(scope: &ResolvedScope) -> ScopeTriple {
    let kind = match scope.kind.as_str() {
        "work" => StoreScopeKind::Work,
        "staged" => StoreScopeKind::Staged,
        "unstaged" => StoreScopeKind::Unstaged,
        _ => StoreScopeKind::Committed,
    };
    ScopeTriple {
        kind,
        working_tree_ref: scope.working_tree_ref.clone(),
        base_sha: scope.base_sha.clone(),
        head_sha: scope.head_sha.clone(),
        merge_base_sha: scope.merge_base_sha.clone(),
    }
}

/// Re-resolve a stored scope triple (committed by SHA pair, working kinds
/// by merge-base ref; working-tree content is recomputed live).
pub(crate) fn resolve_from_triple(
    repo: &Path,
    triple: &ScopeTriple,
) -> Result<ResolvedScope, openfox_diff::DiffError> {
    match triple.kind {
        StoreScopeKind::Committed => resolve_scope(
            repo,
            ScopeKindArg::Committed,
            Some(&triple.base_sha),
            Some(&triple.head_sha),
        ),
        StoreScopeKind::Work => {
            resolve_scope(repo, ScopeKindArg::Work, Some(&triple.merge_base_sha), None)
        }
        StoreScopeKind::Staged => resolve_scope(
            repo,
            ScopeKindArg::Staged,
            Some(&triple.merge_base_sha),
            None,
        ),
        StoreScopeKind::Unstaged => resolve_scope(
            repo,
            ScopeKindArg::Unstaged,
            Some(&triple.merge_base_sha),
            None,
        ),
    }
}

fn repo_root_string(repo: &Path) -> String {
    std::fs::canonicalize(repo)
        .unwrap_or_else(|_| repo.to_path_buf())
        .display()
        .to_string()
}

/// Read one side of a file's content per a [`ContentRef`]; `None` when the
/// blob is missing, oversized (>5 MiB), or looks binary (NUL in the first
/// 8000 bytes). These are the serve-time caps.
fn read_side(repo: &Path, cref: &ContentRef, path: &str) -> Option<String> {
    let bytes: Vec<u8> = match cref {
        ContentRef::GitSha(sha) => {
            let out = ProcCommand::new("git")
                .arg("-C")
                .arg(repo)
                .arg("show")
                .arg(format!("{sha}:{path}"))
                .output()
                .ok()?;
            if !out.status.success() {
                return None;
            }
            out.stdout
        }
        ContentRef::Index => {
            let out = ProcCommand::new("git")
                .arg("-C")
                .arg(repo)
                .arg("show")
                .arg(format!(":{path}"))
                .output()
                .ok()?;
            if !out.status.success() {
                return None;
            }
            out.stdout
        }
        ContentRef::Disk => {
            let canon_repo = std::fs::canonicalize(repo).ok()?;
            let candidate = std::fs::canonicalize(repo.join(path)).ok()?;
            if !candidate.starts_with(&canon_repo) {
                return None;
            }
            if std::fs::metadata(&candidate).ok()?.len() > MAX_CONTENT_BYTES as u64 {
                return None;
            }
            std::fs::read(candidate).ok()?
        }
    };
    if bytes.len() > MAX_CONTENT_BYTES {
        return None;
    }
    let sniff_len = bytes.len().min(8000);
    if bytes[..sniff_len].contains(&0) {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// Per-file old/new contents for a resolved scope, keyed by snapshot path.
pub(crate) fn read_contents(
    repo: &Path,
    scope: &ResolvedScope,
) -> BTreeMap<String, openfox_render::FileContents> {
    let (old_ref, new_ref) = content_refs(scope.kind.as_str(), &scope.base_sha, &scope.head_sha);
    let mut map = BTreeMap::new();
    for file in &scope.snapshot.files {
        if file.binary {
            map.insert(file.path.clone(), openfox_render::FileContents::default());
            continue;
        }
        let old_path = file.previous_path.as_deref().unwrap_or(&file.path);
        let old = read_side(repo, &old_ref, old_path);
        let new = read_side(repo, &new_ref, &file.path);
        map.insert(file.path.clone(), openfox_render::FileContents { old, new });
    }
    map
}

/// Replace literal `\n` with newlines except inside inline backtick code
/// spans; fenced blocks do get unescaped.
fn unescape_literal_newlines(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0_usize;
    while i < bytes.len() {
        if text[i..].starts_with("```") {
            match text[i + 3..].find("```") {
                Some(end_rel) => {
                    let end = i + 3 + end_rel + 3;
                    out.push_str(&text[i..end].replace("\\n", "\n"));
                    i = end;
                    continue;
                }
                None => {
                    out.push_str(&text[i..].replace("\\n", "\n"));
                    break;
                }
            }
        }
        if text[i..].starts_with("``")
            && let Some(end_rel) = text[i + 2..].find("``")
        {
            let end = i + 2 + end_rel + 2;
            out.push_str(&text[i..end]);
            i = end;
            continue;
        }
        if bytes[i] == b'`'
            && let Some(end_rel) = text[i + 1..].find('`')
        {
            let end = i + 1 + end_rel + 1;
            out.push_str(&text[i..end]);
            i = end;
            continue;
        }
        if text[i..].starts_with("\\n") {
            out.push('\n');
            i += 2;
            continue;
        }
        // Push one full char (byte i may be a UTF-8 lead byte).
        let ch_len = text[i..].chars().next().map_or(1, |c| c.len_utf8());
        out.push_str(&text[i..i + ch_len]);
        i += ch_len;
    }
    out
}

fn unescape_review(review: &mut Review) {
    let prologue = &mut review.summary.prologue;
    if let Some(v) = &mut prologue.motivation {
        *v = unescape_literal_newlines(v);
    }
    if let Some(v) = &mut prologue.root_cause {
        *v = unescape_literal_newlines(v);
    }
    if let Some(v) = &mut prologue.outcome {
        *v = unescape_literal_newlines(v);
    }
    if let Some(v) = &mut prologue.diagram {
        *v = unescape_literal_newlines(v);
    }
    for kc in &mut prologue.key_changes {
        kc.summary = unescape_literal_newlines(&kc.summary);
        kc.description = unescape_literal_newlines(&kc.description);
    }
    for area in &mut prologue.focus_areas {
        area.title = unescape_literal_newlines(&area.title);
        area.description = unescape_literal_newlines(&area.description);
    }
    if let Some(c) = &mut prologue.complexity {
        c.reasoning = unescape_literal_newlines(&c.reasoning);
    }
    for segment in &mut review.segments {
        segment.summary = unescape_literal_newlines(&segment.summary);
        for kc in &mut segment.key_changes {
            kc.content = unescape_literal_newlines(&kc.content);
        }
    }
}

/// Hunk coverage over the filtered (non-ignored) snapshot files. Returns
/// the error message on missing/extra/duplicate buckets.
fn coverage_error(snapshot: &DiffSnapshot, segments: &[Segment]) -> Option<String> {
    let mut expected: BTreeSet<(String, u64)> = BTreeSet::new();
    for file in &snapshot.files {
        if file.ignored {
            continue;
        }
        for hunk in &file.hunks {
            expected.insert((file.path.clone(), u64::from(hunk.old_start)));
        }
    }
    let mut counts: BTreeMap<(String, u64), usize> = BTreeMap::new();
    for segment in segments {
        for hunk_ref in &segment.hunk_refs {
            *counts
                .entry((hunk_ref.file_path.clone(), hunk_ref.old_start))
                .or_default() += 1;
        }
    }
    let missing: Vec<&(String, u64)> = expected
        .iter()
        .filter(|key| !counts.contains_key(*key))
        .collect();
    let mut extra: Vec<&(String, u64)> = Vec::new();
    let mut duplicates: Vec<&(String, u64)> = Vec::new();
    for (key, count) in &counts {
        if !expected.contains(key) {
            extra.push(key);
        }
        if *count > 1 {
            duplicates.push(key);
        }
    }
    if missing.is_empty() && extra.is_empty() && duplicates.is_empty() {
        return None;
    }
    let mut msg = String::from("Hunk coverage validation failed.");
    let fmt_bucket = |head: &str, tail: &str, bucket: &[&(String, u64)], msg: &mut String| {
        if !bucket.is_empty() {
            msg.push_str(&format!("\n{head} ({}){tail}:", bucket.len()));
            for (path, old_start) in bucket {
                msg.push_str(&format!("\n  filePath: \"{path}\", oldStart: {old_start}"));
            }
        }
    };
    fmt_bucket(
        "Missing hunks",
        " — not assigned to any segment",
        &missing,
        &mut msg,
    );
    fmt_bucket("Extra hunks", " — not found in the diff", &extra, &mut msg);
    fmt_bucket(
        "Duplicate hunks",
        " — assigned to multiple segments",
        &duplicates,
        &mut msg,
    );
    Some(msg)
}

/// One dropped line ref, named for the `show` outcome payloads only
/// (never stored, never part of `review_json`/`line_refs_json`).
struct DroppedRefDetail {
    segment_id: String,
    key_change: String,
    file_path: String,
    side: &'static str,
    start_line: u64,
    end_line: u64,
    reason: &'static str,
    valid_ranges: Vec<String>,
}

impl DroppedRefDetail {
    fn to_json(&self) -> serde_json::Value {
        serde_json::json!({
            "segment_id": self.segment_id,
            "key_change": self.key_change,
            "file_path": self.file_path,
            "side": self.side,
            "start_line": self.start_line,
            "end_line": self.end_line,
            "reason": self.reason,
            "valid_ranges": self.valid_ranges,
        })
    }
}

/// Drop key changes whose line refs do not fully lie inside a hunk span of
/// their own segment (sanitize-by-drop). Returns (dropped_refs,
/// dropped_key_changes, dropped_ref_details).
fn sanitize_key_changes(
    snapshot: &DiffSnapshot,
    segments: &mut [Segment],
) -> (usize, usize, Vec<DroppedRefDetail>) {
    let by_path: BTreeMap<&str, &ChangedFile> = snapshot
        .files
        .iter()
        .map(|f| (f.path.as_str(), f))
        .collect();
    let mut dropped_refs = 0_usize;
    let mut dropped_kcs = 0_usize;
    let mut dropped_details: Vec<DroppedRefDetail> = Vec::new();
    for segment in segments.iter_mut() {
        // Spans: (file, old_lo, old_hi, new_lo, new_hi) with inclusive ends.
        let mut spans: Vec<(&str, i64, i64, i64, i64)> = Vec::new();
        for href in &segment.hunk_refs {
            let Some(file) = by_path.get(href.file_path.as_str()) else {
                continue;
            };
            for hunk in &file.hunks {
                if u64::from(hunk.old_start) != href.old_start {
                    continue;
                }
                spans.push((
                    file.path.as_str(),
                    i64::from(hunk.old_start),
                    i64::from(hunk.old_start) + i64::from(hunk.old_count) - 1,
                    i64::from(hunk.new_start),
                    i64::from(hunk.new_start) + i64::from(hunk.new_count) - 1,
                ));
            }
        }
        let mut kept: Vec<KeyChange> = Vec::new();
        for kc in segment.key_changes.drain(..) {
            let mut refs: Vec<openfox_schema::LineRef> = Vec::new();
            for line_ref in &kc.line_refs {
                let (start, end) = (line_ref.start_line as i64, line_ref.end_line as i64);
                let inside = start >= 1
                    && end >= start
                    && spans.iter().any(|(path, o_lo, o_hi, n_lo, n_hi)| {
                        *path == line_ref.file_path
                            && match line_ref.side {
                                LineRefSide::Additions => start >= *n_lo && end <= *n_hi,
                                LineRefSide::Deletions => start >= *o_lo && end <= *o_hi,
                            }
                    });
                if inside && !refs.contains(line_ref) {
                    refs.push(line_ref.clone());
                } else {
                    dropped_refs += 1;
                    let reason = if start < 1 || end < start {
                        "invalid_range"
                    } else if !inside {
                        "out_of_hunk"
                    } else {
                        "duplicate"
                    };
                    let mut valid: BTreeSet<(i64, i64)> = BTreeSet::new();
                    for (path, o_lo, o_hi, n_lo, n_hi) in &spans {
                        if *path != line_ref.file_path {
                            continue;
                        }
                        let (lo, hi) = match line_ref.side {
                            LineRefSide::Additions => (*n_lo, *n_hi),
                            LineRefSide::Deletions => (*o_lo, *o_hi),
                        };
                        if hi >= lo {
                            valid.insert((lo, hi));
                        }
                    }
                    dropped_details.push(DroppedRefDetail {
                        segment_id: segment.id.clone(),
                        // Sanitize runs before unescape_review; unescape the
                        // copy so JSON text matches the stored content form.
                        key_change: unescape_literal_newlines(&kc.content),
                        file_path: line_ref.file_path.clone(),
                        side: match line_ref.side {
                            LineRefSide::Additions => "additions",
                            LineRefSide::Deletions => "deletions",
                        },
                        start_line: line_ref.start_line,
                        end_line: line_ref.end_line,
                        reason,
                        valid_ranges: valid
                            .into_iter()
                            .map(|(lo, hi)| format!("{lo}-{hi}"))
                            .collect(),
                    });
                }
            }
            if refs.is_empty() {
                dropped_kcs += 1;
            } else {
                kept.push(KeyChange {
                    content: kc.content,
                    line_refs: refs,
                });
            }
        }
        segment.key_changes = kept;
    }
    (dropped_refs, dropped_kcs, dropped_details)
}

/// Canonical camelCase JSON for line refs (external-id hash input).
fn line_refs_json(refs: &[LineRef]) -> String {
    let parts: Vec<String> = refs
        .iter()
        .map(|r| {
            let side = match r.side {
                LineRefSide::Additions => "additions",
                LineRefSide::Deletions => "deletions",
            };
            format!(
                "{{\"filePath\":{},\"side\":\"{side}\",\"startLine\":{},\"endLine\":{}}}",
                json_string(&r.file_path),
                r.start_line,
                r.end_line
            )
        })
        .collect();
    format!("[{}]", parts.join(","))
}

fn json_string(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "\"\"".to_owned())
}

fn risk_str(risk: Option<RiskLevel>) -> Option<String> {
    match risk {
        Some(RiskLevel::Low) => Some("low".to_owned()),
        Some(RiskLevel::Medium) => Some("medium".to_owned()),
        Some(RiskLevel::High) => Some("high".to_owned()),
        None => None,
    }
}

/// Synthetic Other-changes segment refs/files for ignored files (real
/// hunks) and zero-hunk files (sentinel oldStart 0), in snapshot order.
fn synthetic_other(snapshot: &DiffSnapshot) -> Option<Segment> {
    let mut file_paths: Vec<String> = Vec::new();
    let mut hunk_refs: Vec<HunkRef> = Vec::new();
    for file in &snapshot.files {
        let synthetic = file.ignored || file.hunks.is_empty();
        if !synthetic {
            continue;
        }
        if !file_paths.contains(&file.path) {
            file_paths.push(file.path.clone());
        }
        if file.hunks.is_empty() {
            hunk_refs.push(HunkRef {
                file_path: file.path.clone(),
                old_start: 0,
            });
        } else {
            for hunk in &file.hunks {
                hunk_refs.push(HunkRef {
                    file_path: file.path.clone(),
                    old_start: u64::from(hunk.old_start),
                });
            }
        }
    }
    if file_paths.is_empty() {
        return None;
    }
    Some(Segment {
        id: RESERVED_OTHER_ID.to_owned(),
        title: "Supporting segment".to_owned(),
        summary: OTHER_SUMMARY.to_owned(),
        file_paths,
        hunk_refs,
        key_changes: Vec::new(),
        risk: None,
        risk_reasons: Vec::new(),
        finding_ids: Vec::new(),
        clearance_note: None,
    })
}

/// Post-sanitize quality-floor warnings, mirroring `compute_quality` in
/// `crates/openfox-review/src/normalize.rs` (keep the substantive
/// definition and satisfied condition in sync): a segment is substantive
/// when its distinct non-ignored files total >= 20 changed lines or >= 3
/// files, and it is satisfied by a linked finding or a surviving
/// (post-sanitize) key change with non-blank content. `clearance_note`
/// earns no floor credit. Docs-only segments are exempt via the shared
/// `segment_floor_exempt` predicate in `openfox-diff` (keep in sync with
/// `compute_quality`). The synthetic supporting segment
/// (`RESERVED_OTHER_ID`) is exempt by id. When no per-segment warning
/// fires but the review has no findings and no key changes anywhere,
/// the normalize global warning is reused — only when at least one
/// non-exempt segment exists, so a solo-exempt review stays full.
fn floor_warnings(review: &Review, snapshot: &DiffSnapshot) -> Vec<String> {
    let by_path: BTreeMap<&str, &ChangedFile> = snapshot
        .files
        .iter()
        .map(|f| (f.path.as_str(), f))
        .collect();
    let mut warnings: Vec<String> = Vec::new();
    for segment in &review.segments {
        if segment.id == RESERVED_OTHER_ID {
            continue;
        }
        let mut churn: u64 = 0;
        let mut file_count: u64 = 0;
        let mut seen_paths: BTreeSet<&str> = BTreeSet::new();
        for path in &segment.file_paths {
            if !seen_paths.insert(path.as_str()) {
                continue;
            }
            if let Some(file) = by_path.get(path.as_str())
                && !file.ignored
            {
                churn += u64::from(file.additions) + u64::from(file.deletions);
                file_count += 1;
            }
        }
        let substantive = churn >= 20 || file_count >= 3;
        let satisfied = !segment.finding_ids.is_empty()
            || segment
                .key_changes
                .iter()
                .any(|key_change| !key_change.content.trim().is_empty());
        if substantive
            && !satisfied
            && !segment_floor_exempt(segment.file_paths.iter().map(String::as_str), &by_path)
        {
            warnings.push(format!(
                "segment {:?} is substantive ({} lines changed across {} files) but has no \
                 linked findings or key changes",
                segment.id, churn, file_count
            ));
        }
    }
    if warnings.is_empty()
        && review.findings.is_empty()
        && review
            .segments
            .iter()
            .filter(|segment| segment.id != RESERVED_OTHER_ID)
            .any(|segment| {
                !segment_floor_exempt(segment.file_paths.iter().map(String::as_str), &by_path)
            })
        && review
            .segments
            .iter()
            .filter(|segment| segment.id != RESERVED_OTHER_ID)
            .all(|segment| segment.key_changes.is_empty())
    {
        warnings.push("review has no findings and no segment key changes".to_owned());
    }
    warnings
}

pub(crate) fn run_prep(args: &PrepArgs) -> Result<CmdOutcome, CliError> {
    if let Some(instr) = &args.instructions
        && instr.chars().count() > 1000
    {
        return Err(CliError::InvalidArgs(
            "--instructions must be at most 1000 characters".to_owned(),
        ));
    }
    let scope = resolve_scope(
        &args.repo,
        kind_arg(args.scope.as_deref()),
        args.base.as_deref(),
        args.head.as_deref(),
    )
    .map_err(git_err)?;

    // `.openfoxinstructions` at the repo root (contained), then --instructions.
    let mut extra: Option<String> = None;
    let instr_path = args.repo.join(".openfoxinstructions");
    if let Ok(canon_file) = std::fs::canonicalize(&instr_path)
        && let Ok(canon_repo) = std::fs::canonicalize(&args.repo)
        && canon_file.starts_with(&canon_repo)
        && let Ok(text) = std::fs::read_to_string(&canon_file)
    {
        extra = Some(text);
    }
    if let Some(instr) = &args.instructions {
        extra = Some(match extra {
            Some(prev) => format!("{prev}\n{instr}"),
            None => instr.clone(),
        });
    }
    let extra: Option<String> = extra.map(|mut s| {
        s.truncate(1000);
        s
    });

    let artifact = format_prep(&scope, &args.repo, extra.as_deref()).map_err(git_err)?;
    let triple = store_triple(&scope);
    let default_name = format!("{}.txt", &sha256_hex(scope_key(&triple).as_bytes())[..24]);
    let out_path = args
        .out
        .clone()
        .unwrap_or_else(|| args.repo.join(".openfox").join("prep").join(default_name));
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| CliError::General(e.to_string()))?;
    }
    std::fs::write(&out_path, &artifact).map_err(|e| CliError::General(e.to_string()))?;

    let key = scope_key(&triple);
    Ok(CmdOutcome {
        human: out_path.display().to_string(),
        json: serde_json::json!({
            "status": "ok", "code": 0, "error": "success",
            "path": out_path.display().to_string(),
            "scope_key": key,
            "kind": scope.kind.as_str(),
            "files": scope.snapshot.files.len(),
        })
        .to_string(),
        exit_code: 0,
    })
}

/// Clone-normalize a review for the R-B collision compare: clear
/// `generated_at` and `quality.warnings` only (`quality.status` counts),
/// sort findings by id, then serialize to a `Value` for whole-document
/// equality (segments stay order-sensitive as array elements).
fn normalized_review_value(review: &Review) -> Result<serde_json::Value, CliError> {
    let mut normalized = review.clone();
    normalized.generated_at.clear();
    normalized.quality.warnings.clear();
    normalized.findings.sort_by(|a, b| a.id.cmp(&b.id));
    serde_json::to_value(&normalized)
        .map_err(|e| CliError::General(format!("serialize review for comparison: {e}")))
}

pub(crate) fn run_show(args: &ShowArgs) -> Result<CmdOutcome, CliError> {
    // Fail fast on a malformed --host-html domain, before storing.
    if let Some(domain) = &args.host_html {
        crate::host_cmd::validate_host_domain(domain)?;
    }
    // Resolve the HTML theme before storing anything: a malformed
    // [theme] config must fail before the run is persisted, not after.
    // Skipped when no export will be rendered (--no-export).
    let theme = if args.no_export {
        openfox_render::ThemeVersion::default()
    } else {
        crate::config::theme_version(&args.repo)?
    };
    let text = std::fs::read_to_string(&args.segments).map_err(|e| CliError::InputUnreadable {
        path: args.segments.clone(),
        reason: e.to_string(),
    })?;
    // Inventory is machine-owned: inject the recomputed
    // snapshot inventory into the raw document BEFORE parse, so parse-time
    // validation (finding file membership) runs against the real snapshot
    // files, not the authored list. Authored counts/status are advisory.
    let peeked_shas = serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|v| {
            let base = v.get("base_sha")?.as_str()?.to_owned();
            let head = v.get("head_sha")?.as_str()?.to_owned();
            Some((base, head))
        });
    let scope = match args.scope.as_deref() {
        Some(_) => resolve_scope(
            &args.repo,
            kind_arg(args.scope.as_deref()),
            args.base.as_deref(),
            args.head.as_deref(),
        )
        .map_err(git_err)?,
        None => match peeked_shas {
            Some((base, head)) => resolve_scope(
                &args.repo,
                ScopeKindArg::Committed,
                Some(&base),
                Some(&head),
            )
            .map_err(git_err)?,
            None => {
                let _ = Review::parse(&text)?;
                return Err(CliError::SchemaClass(
                    "could not read base_sha/head_sha from segments file".to_owned(),
                ));
            }
        },
    };
    let snapshot = &scope.snapshot;
    let text = match serde_json::from_str::<serde_json::Value>(&text) {
        Ok(mut value) => {
            value["files"] = serde_json::json!(
                snapshot
                    .files
                    .iter()
                    .map(|f| serde_json::json!({
                        "path": f.path,
                        "status": f.status.as_str(),
                        "additions": u64::from(f.additions),
                        "deletions": u64::from(f.deletions),
                    }))
                    .collect::<Vec<_>>()
            );
            serde_json::to_string(&value)
                .map_err(|e| CliError::General(format!("serialize segments: {e}")))?
        }
        Err(_) => text,
    };
    let mut review = Review::parse(&text)?;
    if review.segments.iter().any(|c| c.id == RESERVED_OTHER_ID) {
        return Err(CliError::SchemaClass(format!(
            "segment id {RESERVED_OTHER_ID:?} is reserved for the synthetic Other-changes segment"
        )));
    }

    if let Some(message) = coverage_error(snapshot, &review.segments) {
        return Err(CliError::SchemaClass(message));
    }

    let (dropped_refs, dropped_kcs, dropped_details) =
        sanitize_key_changes(snapshot, &mut review.segments);
    unescape_review(&mut review);
    let synthetic = synthetic_other(snapshot);
    let has_synthetic = synthetic.is_some();
    if let Some(other) = synthetic {
        review.segments.push(other);
    }

    // Post-sanitize quality floor: override the authored quality to
    // degraded (exit 6 via the existing path below) when a substantive
    // segment carries no surviving finding or key change. Must run
    // before records/`review_json` are built so the store records the
    // mutated quality. Never hard-fails.
    let new_warnings = floor_warnings(&review, snapshot);
    if !new_warnings.is_empty() {
        let mut warnings = review.quality.warnings.clone();
        warnings.extend(new_warnings);
        review.quality = QualityReport {
            status: QualityStatus::Degraded,
            warnings,
        };
    }

    let triple = store_triple(&scope);
    let key = scope_key(&triple);
    let snapshot_json = serde_json::to_string(snapshot)
        .map_err(|e| CliError::General(format!("serialize snapshot: {e}")))?;
    let patch_sha256 = sha256_hex(snapshot_json.as_bytes());

    let by_path: BTreeMap<&str, &ChangedFile> = snapshot
        .files
        .iter()
        .map(|f| (f.path.as_str(), f))
        .collect();
    let mut segment_records: Vec<SegmentRecord> = Vec::new();
    let mut kc_external_ids: BTreeSet<String> = BTreeSet::new();
    let mut segment_external_ids: BTreeSet<String> = BTreeSet::new();
    for (index, segment) in review.segments.iter().enumerate() {
        let external_id = segment_external_id(&key, &segment.id);
        segment_external_ids.insert(external_id.clone());
        let mut kc_records = Vec::new();
        for kc in &segment.key_changes {
            let refs_json = line_refs_json(&kc.line_refs);
            let kc_external = key_change_external_id(&key, &segment.id, &kc.content, &refs_json);
            kc_external_ids.insert(kc_external.clone());
            kc_records.push(KeyChangeRecord {
                external_id: kc_external,
                content: kc.content.clone(),
                line_refs_json: refs_json,
            });
        }
        let mut seen_paths: BTreeSet<&str> = BTreeSet::new();
        let (mut additions, mut deletions) = (0_u64, 0_u64);
        for path in &segment.file_paths {
            if !seen_paths.insert(path.as_str()) {
                continue;
            }
            if let Some(file) = by_path.get(path.as_str()) {
                additions += u64::from(file.additions);
                deletions += u64::from(file.deletions);
            }
        }
        segment_records.push(SegmentRecord {
            external_id,
            segment_index: index as u32,
            title: segment.title.clone(),
            summary: segment.summary.clone(),
            file_paths: segment.file_paths.clone(),
            hunk_refs_json: serde_json::to_string(&segment.hunk_refs)
                .unwrap_or_else(|_| "[]".to_owned()),
            key_changes: kc_records,
            risk_level: risk_str(segment.risk),
            risk_reasons: segment.risk_reasons.clone(),
            clearance_note: segment.clearance_note.clone(),
            additions,
            deletions,
        });
    }

    let db_path = args.repo.join(".openfox").join("openfox.sqlite");
    let store = Store::open(&db_path).map_err(store_err)?;
    // Preserve reviewer view state across a re-show of the same scope.
    let preserved: StoreViewerState = store.get_viewer_state(&key).unwrap_or_default();
    let preserved = StoreViewerState {
        checked_key_change_ids: preserved
            .checked_key_change_ids
            .into_iter()
            .filter(|id| kc_external_ids.contains(id))
            .collect(),
        viewed_segment_ids: preserved
            .viewed_segment_ids
            .into_iter()
            .filter(|id| segment_external_ids.contains(id))
            .collect(),
        viewed_file_paths: preserved
            .viewed_file_paths
            .into_iter()
            .filter(|p| by_path.contains_key(p.as_str()))
            .collect(),
    };

    // R-B collision guard + R-A prior snapshot, before insert_run replaces
    // the stored run: a prior run under this scope key must parse
    // (fail-closed), and the same review_id with any normalized
    // difference is a hard collision with nothing stored.
    let prior_run = store.get_run(&key).map_err(store_err)?;
    let mut prior_finding_ids: Option<serde_json::Value> = None;
    if let Some(prior) = &prior_run {
        let prior_review = Review::parse(&prior.run.review_json).map_err(|e| {
            CliError::SchemaClass(format!("prior stored review_json is unparseable: {e}"))
        })?;
        let mut prior_findings = prior_review.findings.clone();
        prior_findings.sort_by(|a, b| a.id.cmp(&b.id));
        prior_finding_ids = Some(serde_json::Value::Array(
            prior_findings
                .iter()
                .map(|finding| {
                    serde_json::json!({
                        "id": finding.id,
                        "title": finding.title,
                        "file_path": finding.file_path,
                    })
                })
                .collect(),
        ));
        if prior_review.review_id == review.review_id {
            let prior_normalized = normalized_review_value(&prior_review)?;
            let current_normalized = normalized_review_value(&review)?;
            if prior_normalized != current_normalized {
                return Err(CliError::SchemaClass(format!(
                    "review_id collision: {} was already stored for this scope with \
                     different content; regenerate review_id from scope+stamp and \
                     re-show; prior run untouched",
                    review.review_id
                )));
            }
        }
    }

    let review_json = serde_json::to_string(&review)
        .map_err(|e| CliError::General(format!("serialize review: {e}")))?;
    let run_record = RunRecord {
        scope: triple,
        repo_root: repo_root_string(&args.repo),
        generated_at: review.generated_at.clone(),
        prologue_json: Some(
            serde_json::to_string(&review.summary.prologue).unwrap_or_else(|_| "null".to_owned()),
        ),
        findings_json: serde_json::to_string(&review.findings).unwrap_or_else(|_| "[]".to_owned()),
        files_json: serde_json::to_string(&review.files).unwrap_or_else(|_| "[]".to_owned()),
        patch_sha256,
        review_json,
    };
    store
        .insert_run(&run_record, &segment_records)
        .map_err(store_err)?;
    if !preserved.checked_key_change_ids.is_empty()
        || !preserved.viewed_segment_ids.is_empty()
        || !preserved.viewed_file_paths.is_empty()
    {
        store
            .set_viewer_state(&key, &preserved)
            .map_err(store_err)?;
    }

    let export_path: Option<PathBuf> = if args.no_export {
        None
    } else {
        Some(
            args.export
                .clone()
                .unwrap_or_else(|| args.repo.join(".openfox").join("review.html")),
        )
    };
    let mut host_url: Option<String> = None;
    if let Some(path) = &export_path {
        let contents = read_contents(&args.repo, &scope);
        let render_state = openfox_render::RenderViewerState {
            segment_ids: preserved.viewed_segment_ids.clone(),
            key_change_ids: preserved.checked_key_change_ids.clone(),
            file_paths: preserved.viewed_file_paths.clone(),
        };
        let html = openfox_render::render_with_diff_and_contents(
            &review,
            Some(snapshot),
            Some(&contents),
            Some(&render_state),
            theme,
        )
        .map_err(|e| CliError::General(format!("render: {e}")))?;
        let problems = openfox_render::validate_html_document(&html);
        if !problems.is_empty() {
            return Err(CliError::General(format!(
                "rendered HTML failed structural validation: {}",
                problems.join("; ")
            )));
        }
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| CliError::General(e.to_string()))?;
        }
        let tmp_path = {
            let mut os = path.clone().into_os_string();
            os.push(format!(".tmp{}", std::process::id()));
            PathBuf::from(os)
        };
        std::fs::write(&tmp_path, &html).map_err(|e| CliError::General(e.to_string()))?;
        std::fs::rename(&tmp_path, path).map_err(|e| CliError::General(e.to_string()))?;
        // Hosting runs only after the export is written; a publish
        // failure is exit 1 with the stored run and export kept.
        if let Some(domain) = &args.host_html {
            host_url = Some(crate::host_cmd::host_html(path, domain)?);
        }
    }

    let export_display = export_path
        .as_ref()
        .map_or_else(|| "none".to_owned(), |p| p.display().to_string());
    debug_assert_eq!(dropped_details.len(), dropped_refs);
    let dropped_ref_details: Vec<serde_json::Value> = dropped_details
        .iter()
        .map(DroppedRefDetail::to_json)
        .collect();
    let mut dropped_suffix = String::new();
    for detail in &dropped_details {
        dropped_suffix.push_str(&format!(
            "\ndropped_ref segment={} file={} side={} {}-{} reason={} valid={}",
            detail.segment_id,
            detail.file_path,
            detail.side,
            detail.start_line,
            detail.end_line,
            detail.reason,
            detail.valid_ranges.join(",")
        ));
    }
    let host_suffix = host_url
        .as_ref()
        .map_or_else(String::new, |url| format!("\nhosted {url}"));
    if is_degraded(&review.quality) {
        let mut human = format!(
            "show {key} segments={} dropped_refs={} dropped_key_changes={} export={export_display}",
            review.segments.len(),
            dropped_refs,
            dropped_kcs
        );
        human.push_str(&dropped_suffix);
        human.push_str(&host_suffix);
        let mut value = serde_json::json!({
            "status": "degraded", "code": 6, "error": "degraded_quality",
            "message": "review quality degraded",
            "quality": review.quality,
            "scope_key": key,
            "segments": review.segments.len(),
            "dropped_refs": dropped_refs,
            "dropped_key_changes": dropped_kcs,
            "dropped_ref_details": dropped_ref_details,
            "synthetic_other": has_synthetic,
            "export": export_path.as_ref().map(|p| p.display().to_string()),
            "store": db_path.display().to_string(),
        });
        if let Some(ids) = &prior_finding_ids {
            value["prior_finding_ids"] = ids.clone();
        }
        if let Some(url) = &host_url {
            value["host_url"] = serde_json::Value::String(url.clone());
        }
        return Ok(CmdOutcome {
            human,
            json: value.to_string(),
            exit_code: 6,
        });
    }
    let mut human = format!(
        "show {key} segments={} dropped_refs={} dropped_key_changes={} synthetic_other={} export={export_display}",
        review.segments.len(),
        dropped_refs,
        dropped_kcs,
        has_synthetic
    );
    human.push_str(&dropped_suffix);
    human.push_str(&host_suffix);
    let mut value = serde_json::json!({
        "status": "ok", "code": 0, "error": "success",
        "scope_key": key,
        "segments": review.segments.len(),
        "dropped_refs": dropped_refs,
        "dropped_key_changes": dropped_kcs,
        "dropped_ref_details": dropped_ref_details,
        "synthetic_other": has_synthetic,
        "export": export_path.as_ref().map(|p| p.display().to_string()),
        "store": db_path.display().to_string(),
    });
    if let Some(ids) = &prior_finding_ids {
        value["prior_finding_ids"] = ids.clone();
    }
    if let Some(url) = &host_url {
        value["host_url"] = serde_json::Value::String(url.clone());
    }
    Ok(CmdOutcome {
        human,
        json: value.to_string(),
        exit_code: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::unescape_literal_newlines;

    #[test]
    fn unescape_replaces_prose_and_fences_but_keeps_inline_code() {
        assert_eq!(unescape_literal_newlines(r"a\nb"), "a\nb");
        assert_eq!(unescape_literal_newlines(r"`a\nb`"), r"`a\nb`");
        assert_eq!(unescape_literal_newlines(r"``a\nb``"), r"``a\nb``");
        assert_eq!(
            unescape_literal_newlines("```\na\\nb\n```"),
            "```\na\nb\n```"
        );
        assert_eq!(unescape_literal_newlines("plain"), "plain");
    }
}
