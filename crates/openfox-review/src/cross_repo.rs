//! Cross-repository conflict review (plan Todo 16 / feature 13).
//!
//! Trust boundary (ADR-0032): foreign evidence (sibling repo names, paths,
//! references) lives only in [`CrossRepoReport`] and [`openfox_schema::BlastRadius::reasons`].
//! Foreign paths MUST NEVER enter the primary IR `files[]` and MUST NEVER be
//! validated by `validate_against_snapshot`. Findings emitted here are anchored
//! to PRIMARY PR files only and posted only in the primary PR.

use std::collections::{BTreeMap, BTreeSet};

use openfox_forge::{Forge, ForgeError, RepoRef};
use openfox_schema::{
    CrossRepoConflict, CrossRepoReport, DiffSide, Finding, FindingCategory, FindingSource,
    Severity, finding_fingerprint, stable_finding_id,
};

/// Hard caps (PR-Agent sibling-fetch pattern, plan Todo 16).
pub const MAX_SIBLING_REPOS: usize = 5;
pub const MAX_SYMBOL_LOOKUPS: usize = 20;
/// Only supported compare target in this plan.
pub const COMPARE_DEFAULT_BRANCH: &str = "default-branch";

/// A primary changed exported symbol (removed/renamed/signature-changed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChangedExport {
    /// Exported symbol name.
    pub name: String,
    /// Primary file path.
    pub primary_path: String,
    /// 1-based line in the primary diff context (best-effort anchor).
    pub line: u64,
    /// Human label (`removed`, `signature-changed`).
    pub change: String,
}

/// Outcome of a cross-repo check. Foreign evidence is isolated here.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CrossRepoOutcome {
    /// Report for the separate `cross_repo` summary section.
    pub report: CrossRepoReport,
    /// Findings anchored to PRIMARY files only (category=incompatibility).
    pub findings: Vec<Finding>,
    /// Reasons to append to `blast_radius.reasons` (foreign evidence, data only).
    pub blast_reasons: Vec<String>,
    /// Lookup counter (search_code + content fetches).
    pub lookups: usize,
    /// Sibling repos actually considered (after cap).
    pub repos_considered: usize,
}

/// Extract changed exported symbols from unified diff patches of primary PR files.
///
/// Deterministic, no I/O. Conservative: a symbol is "changed" when it appears
/// as an exportable declaration on a removed line but no matching name+kind
/// declaration appears on an added line in the same file patch.
pub fn changed_exports_from_patches(files: &[(String, String)]) -> Vec<ChangedExport> {
    let mut out = Vec::new();
    for (path, patch) in files {
        let mut removed: BTreeMap<String, (String, u64)> = BTreeMap::new(); // name -> (sig, line)
        let mut added_names: BTreeSet<String> = BTreeSet::new();
        let mut added_sigs: BTreeMap<String, String> = BTreeMap::new();
        let mut old_line: u64 = 0;
        let mut _new_line: u64 = 0;
        for line in patch.lines() {
            if let Some((o, n)) = parse_hunk_header(line) {
                old_line = o;
                _new_line = n;
                continue;
            }
            if line.starts_with("@@") || line.starts_with("---") || line.starts_with("+++") {
                continue;
            }
            if let Some(rest) = line.strip_prefix('-') {
                if let Some((name, sig)) = parse_export_decl(rest) {
                    removed.insert(name, (sig, old_line.max(1)));
                }
                old_line += 1;
            } else if let Some(rest) = line.strip_prefix('+') {
                if let Some((name, sig)) = parse_export_decl(rest) {
                    added_names.insert(name.clone());
                    added_sigs.insert(name, sig);
                }
                _new_line += 1;
            } else {
                // context / other
                if line.starts_with(' ') || line.is_empty() {
                    old_line += 1;
                    _new_line += 1;
                }
            }
        }
        for (name, (old_sig, line_no)) in &removed {
            match added_sigs.get(name) {
                None => out.push(ChangedExport {
                    name: name.clone(),
                    primary_path: path.clone(),
                    line: *line_no,
                    change: "removed".to_owned(),
                }),
                Some(new_sig) if normalize_sig(new_sig) != normalize_sig(old_sig) => {
                    // signature changed (still exported but incompatible surface)
                    out.push(ChangedExport {
                        name: name.clone(),
                        primary_path: path.clone(),
                        line: *line_no,
                        change: "signature-changed".to_owned(),
                    });
                }
                Some(_) => {} // same signature present
            }
        }
        // renamed: we can't prove rename without name mapping; removed covers the
        // case where old name is gone (which is the incompatibility signal).
        let _ = &added_names; // silence unused in case of future extension
    }
    out
}

fn parse_hunk_header(line: &str) -> Option<(u64, u64)> {
    // @@ -a,b +c,d @@
    if !line.starts_with("@@") {
        return None;
    }
    let parts: Vec<&str> = line.split_whitespace().collect();
    if parts.len() < 4 {
        return None;
    }
    let old = parts[1]
        .trim_start_matches('-')
        .split(',')
        .next()?
        .parse()
        .ok()?;
    let new = parts[2]
        .trim_start_matches('+')
        .split(',')
        .next()?
        .parse()
        .ok()?;
    Some((old, new))
}

fn normalize_sig(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Parse an exportable declaration from a source line. Returns (name, signature).
///
/// EXPORTABLE_TYPES filter (KnowGrapher import-resolve.ts): Function, Class,
/// Method, Variable, Const. We also accept Interface/Type/Struct/Enum/Trait as
/// exported type surface (public). "Public" heuristic: Rust `pub`, TS/JS `export`,
/// Python/Go top-level `def`/`func`/`class`/`type`.
fn parse_export_decl(line: &str) -> Option<(String, String)> {
    let t = line.trim();
    if t.is_empty() || t.starts_with("//") || t.starts_with('#') && !t.starts_with("#[") {
        // allow python comments to be ignored; keep #[...] out of the way
        if t.starts_with('#') {
            return None;
        }
    }
    // Rust: pub fn/struct/enum/trait/type/const/static/impl? (impl not a name export)
    if let Some(rest) = t.strip_prefix("pub ") {
        return parse_rust_pub_decl(
            rest.trim_start_matches("async ")
                .trim_start_matches("unsafe ")
                .trim(),
        );
    }
    // TS/JS: export function/class/const/let/var/interface/type/enum
    if let Some(rest) = t.strip_prefix("export ") {
        return parse_ts_export_decl(rest.trim());
    }
    // Go: top-level Func/Type/Const/Var with capitalized name (exported)
    if let Some((name, sig)) = parse_go_export_decl(t) {
        return Some((name, sig));
    }
    // Python: top-level def/class (conservative - public surface)
    if let Some(rest) = t.strip_prefix("def ") {
        let name = ident_token(rest)?;
        return Some((name.clone(), format!("def {name}")));
    }
    if let Some(rest) = t.strip_prefix("class ") {
        let name = ident_token(rest)?;
        return Some((name.clone(), format!("class {name}")));
    }
    None
}

fn parse_rust_pub_decl(rest: &str) -> Option<(String, String)> {
    let rest = rest
        .trim_start_matches("async ")
        .trim_start_matches("unsafe ")
        .trim_start_matches("extern \"C\" ")
        .trim();
    for kw in ["fn", "struct", "enum", "trait", "type", "const", "static"] {
        if let Some(after) = rest.strip_prefix(kw)
            && (after.starts_with(char::is_whitespace) || after.starts_with('('))
        {
            let name = ident_token(after.trim())?;
            // signature: up to '{' or where body starts, trimmed
            let sig = rest.split('{').next().unwrap_or(rest).trim().to_owned();
            return Some((name, sig));
        }
    }
    None
}

fn parse_ts_export_decl(rest: &str) -> Option<(String, String)> {
    let rest = rest
        .trim_start_matches("default ")
        .trim_start_matches("declare ")
        .trim_start_matches("async ")
        .trim();
    for kw in [
        "function",
        "class",
        "interface",
        "type",
        "enum",
        "const",
        "let",
        "var",
    ] {
        if let Some(after) = rest.strip_prefix(kw)
            && (after.starts_with(char::is_whitespace) || after.starts_with('{'))
        {
            // handle `export const {a,b}` poorly - skip destructure
            let name = ident_token(after.trim())?;
            let sig = rest.split('{').next().unwrap_or(rest).trim().to_owned();
            return Some((name, sig));
        }
    }
    // export { foo, bar } re-exports / named - treat names as exported surface? No, too noisy.
    None
}

fn parse_go_export_decl(t: &str) -> Option<(String, String)> {
    for kw in ["func", "type", "const", "var"] {
        if let Some(after) = t.strip_prefix(kw) {
            if !after.starts_with(char::is_whitespace) {
                continue;
            }
            let after = after.trim();
            // method: func (r *T) Name(
            let name = if kw == "func" && after.starts_with('(') {
                // skip receiver
                let close = after.find(')')?;
                ident_token(after[close + 1..].trim())?
            } else {
                ident_token(after)?
            };
            // Go exported if starts with uppercase
            if !name.chars().next().is_some_and(|c| c.is_uppercase()) {
                return None;
            }
            let sig = t.split('{').next().unwrap_or(t).trim().to_owned();
            return Some((name, sig));
        }
    }
    None
}

fn ident_token(s: &str) -> Option<String> {
    let mut out = String::new();
    for ch in s.chars() {
        if ch.is_alphanumeric() || ch == '_' || ch == '$' {
            out.push(ch);
        } else {
            break;
        }
    }
    if out.is_empty() { None } else { Some(out) }
}

/// Config/contract error (maps to exit 2 at CLI boundary).
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CrossRepoConfigError {
    #[error(
        "unsupported [related].compare_against={0:?}; only {COMPARE_DEFAULT_BRANCH:?} is supported in this plan"
    )]
    UnsupportedCompareAgainst(String),
}

/// Check sibling repos for incompatibilities against primary changed exports.
///
/// - `related_repos`: allowlist of `owner/name` repos (max 5 considered).
/// - `compare_against`: must be `"default-branch"`.
/// - `primary_patches`: `(path, unified_diff_patch)` for primary PR changed files.
/// - `review_id`: used for stable finding IDs.
///
/// Never posts to siblings, never writes. Foreign evidence stays in the
/// returned report/reasons (not IR files[]).
pub async fn check_cross_repo_conflicts<F: Forge>(
    forge: &F,
    related_repos: &[String],
    compare_against: &str,
    primary_patches: &[(String, String)],
    review_id: &str,
) -> Result<CrossRepoOutcome, CrossRepoConfigError> {
    if compare_against != COMPARE_DEFAULT_BRANCH {
        return Err(CrossRepoConfigError::UnsupportedCompareAgainst(
            compare_against.to_owned(),
        ));
    }
    let mut outcome = CrossRepoOutcome::default();
    if related_repos.is_empty() {
        return Ok(outcome); // allowlist empty => zero sibling requests
    }

    let changed = changed_exports_from_patches(primary_patches);
    if changed.is_empty() {
        return Ok(outcome);
    }

    let repos: Vec<RepoRef> = related_repos
        .iter()
        .filter_map(|s| parse_repo_ref(s))
        .take(MAX_SIBLING_REPOS)
        .collect();
    outcome.repos_considered = repos.len();
    for raw in related_repos.iter().take(MAX_SIBLING_REPOS) {
        if parse_repo_ref(raw).is_none() {
            outcome
                .report
                .warnings
                .push(format!("cross-repo: skipped invalid repo ref {raw:?}"));
        }
    }
    if related_repos.len() > MAX_SIBLING_REPOS {
        outcome.report.warnings.push(format!(
            "cross-repo: capped sibling repos to {MAX_SIBLING_REPOS} ({} configured)",
            related_repos.len()
        ));
    }

    let mut lookups: usize = 0;

    'repos: for repo in &repos {
        let repo_name = format!("{}/{}", repo.owner, repo.name);
        outcome.report.repos_checked.push(repo_name.clone());

        let default_branch = match forge.get_default_branch(repo).await {
            Ok(b) => b,
            Err(e) => {
                outcome.report.warnings.push(format!(
                    "cross-repo: {repo_name}: default branch lookup failed: {}",
                    render_forge_err(&e)
                ));
                continue;
            }
        };

        for ch in &changed {
            if lookups >= MAX_SYMBOL_LOOKUPS {
                outcome.report.warnings.push(format!(
                    "cross-repo: lookup cap reached ({MAX_SYMBOL_LOOKUPS}); remaining symbols skipped"
                ));
                break 'repos;
            }
            lookups += 1;
            let query = ch.name.clone();
            let paths = match forge.search_code(repo, &query).await {
                Ok(p) => p,
                Err(e) => {
                    outcome.report.warnings.push(format!(
                        "cross-repo: {repo_name}: search for {:?} failed: {}",
                        ch.name,
                        render_forge_err(&e)
                    ));
                    continue; // warn-and-continue
                }
            };

            for path in paths.into_iter().take(5) {
                // skip obvious self/primary path matches (foreign evidence only)
                if lookups >= MAX_SYMBOL_LOOKUPS {
                    outcome.report.warnings.push(format!(
                        "cross-repo: lookup cap reached ({MAX_SYMBOL_LOOKUPS}); remaining lookups skipped"
                    ));
                    break 'repos;
                }
                lookups += 1;
                let content = match forge.get_file_content(repo, &path, &default_branch).await {
                    Ok(c) => c,
                    Err(e) => {
                        outcome.report.warnings.push(format!(
                            "cross-repo: {repo_name}: fetch {path}@{default_branch} failed: {}",
                            render_forge_err(&e)
                        ));
                        continue;
                    }
                };
                if !content_references_symbol(&content, &ch.name) {
                    continue;
                }
                // Confirmed: sibling references a removed/changed exported symbol.
                let evidence = format!(
                    "sibling {repo_name} references `{}` in {} (default branch {})",
                    ch.name, path, default_branch
                );
                // avoid duplicate same (repo,symbol,primary_path)
                if outcome.report.conflicts.iter().any(|c| {
                    c.repo == repo_name && c.symbol == ch.name && c.primary_path == ch.primary_path
                }) {
                    break;
                }
                outcome.report.conflicts.push(CrossRepoConflict {
                    repo: repo_name.clone(),
                    symbol: ch.name.clone(),
                    primary_path: ch.primary_path.clone(),
                    evidence: evidence.clone(),
                });
                outcome
                    .blast_reasons
                    .push(format!("cross-repo: {evidence}"));
                outcome.findings.push(make_incompatibility_finding(
                    review_id,
                    ch,
                    &repo_name,
                    &path,
                    &default_branch,
                ));
                break; // one confirmed reference is enough per symbol/repo
            }
        }
    }

    outcome.lookups = lookups;
    Ok(outcome)
}

fn make_incompatibility_finding(
    review_id: &str,
    ch: &ChangedExport,
    sibling_repo: &str,
    sibling_path: &str,
    default_branch: &str,
) -> Finding {
    let line = ch.line.max(1);
    let body = format!(
        "Exported symbol `{}` was {} in this PR but is still referenced by sibling repo `{}` (evidence: {}@{}). Update the sibling or keep a compatible surface.",
        ch.name, ch.change, sibling_repo, sibling_path, default_branch
    );
    let fingerprint = Some(finding_fingerprint(&ch.primary_path, line, &body));
    Finding {
        id: stable_finding_id(review_id, &ch.primary_path, line, line),
        severity: Severity::Warning,
        title: format!("Cross-repo incompatibility: `{}`", ch.name),
        body,
        file_path: ch.primary_path.clone(),
        start_line: line,
        end_line: line,
        side: DiffSide::Right,
        confidence: 0.9,
        evidence: vec![format!(
            "foreign-ref: {sibling_repo}:{sibling_path}@{default_branch} symbol={}",
            ch.name
        )],
        category: FindingCategory::Incompatibility,
        suggestion: None,
        fingerprint,
        source: FindingSource::Graph,
    }
}

fn parse_repo_ref(s: &str) -> Option<RepoRef> {
    let (owner, name) = s.split_once('/')?;
    let owner = owner.trim();
    let name = name.trim();
    if owner.is_empty() || name.is_empty() || name.contains('/') {
        return None;
    }
    Some(RepoRef {
        owner: owner.to_owned(),
        name: name.to_owned(),
    })
}

fn render_forge_err(e: &ForgeError) -> String {
    // Redacted/Display-safe; ForgeError Display is safe.
    e.to_string()
}

fn content_references_symbol(content: &str, symbol: &str) -> bool {
    // conservative word-boundary match to avoid noisy substring hits
    let mut i = 0;
    let bytes = content.as_bytes();
    let sym = symbol.as_bytes();
    if sym.is_empty() {
        return false;
    }
    while i + sym.len() <= bytes.len() {
        if &bytes[i..i + sym.len()] == sym {
            let before_ok = i == 0 || !is_ident_byte(bytes[i - 1]);
            let after_ok = i + sym.len() == bytes.len() || !is_ident_byte(bytes[i + sym.len()]);
            if before_ok && after_ok {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'$'
}

/// Apply cross-repo outcome to a review (primary PR only).
///
/// - extends `review.findings` with incompatibility findings (primary-anchored)
/// - appends foreign evidence to `review.blast_radius.reasons` (or creates a small blast radius)
/// - sets `review.cross_repo` (separate cross_repo summary section)
///
/// Never touches `review.files[]` (foreign paths forbidden / ADR-0032).
pub fn apply_cross_repo_outcome(review: &mut openfox_schema::Review, outcome: CrossRepoOutcome) {
    if outcome.report.repos_checked.is_empty()
        && outcome.report.conflicts.is_empty()
        && outcome.report.warnings.is_empty()
        && outcome.findings.is_empty()
    {
        return;
    }
    // Foreign evidence is report-only; do not add foreign paths to files[].
    review.findings.extend(outcome.findings);
    // Foreign evidence -> blast_radius.reasons (data only, ADR-0032). Do not
    // create fake file paths; do not affect validate_against_snapshot.
    if !outcome.blast_reasons.is_empty() {
        match &mut review.blast_radius {
            Some(br) => br.reasons.extend(outcome.blast_reasons.clone()),
            None => {
                // Conflicts found => at least Medium signal; else keep Small.
                let level = if outcome.report.conflicts.is_empty() {
                    openfox_schema::BlastRadiusLevel::Small
                } else {
                    openfox_schema::BlastRadiusLevel::Medium
                };
                review.blast_radius = Some(openfox_schema::BlastRadius {
                    level,
                    reasons: outcome.blast_reasons,
                });
            }
        }
    }
    // merge into existing report if present
    match &mut review.cross_repo {
        Some(existing) => {
            existing.repos_checked.extend(outcome.report.repos_checked);
            existing.conflicts.extend(outcome.report.conflicts);
            existing.warnings.extend(outcome.report.warnings);
        }
        None => {
            review.cross_repo = Some(outcome.report);
        }
    }
}
