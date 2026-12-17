//! Diff-scope resolution porting stage-cli `git.ts`/`scope.ts` semantics
//! (Wave-1 Track B): a scope names *which* diff to take — committed range,
//! whole working tree vs merge-base, index vs HEAD, or worktree vs index —
//! and resolves the SHAs plus a [`DiffSnapshot`] for it.
//!
//! Stage triple semantics: a committed scope carries no working-tree ref and
//! its `base_sha` *is* the merge-base (the diff is `merge_base..head`);
//! working-tree scopes carry `Some("work" | "staged" | "unstaged")` as their
//! ref, keep `base_sha == merge_base_sha`, and record the current `HEAD` as
//! `head_sha` even though the diff itself is taken against the index or the
//! working tree. [`content_refs`] states which source each side of such a
//! scope is read from for coverage validation downstream.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::DiffError;
use crate::git;
use crate::model::{DiffSnapshot, LineKind};

/// Aggregate cap on untracked patch bytes retained for a `work` scope
/// (Stage `MAX_UNTRACKED_DIFF_BYTES`). Files whose patch would push the
/// running total past the cap are skipped and counted.
const MAX_UNTRACKED_BYTES: usize = 50 * 1024 * 1024;

/// Caller-requested scope kind. [`ScopeKindArg::Auto`] mirrors Stage
/// single-ref auto-detection: a dirty worktree resolves to `work`, a clean
/// one to `committed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScopeKindArg {
    /// Detect from worktree status (or the explicit ref pair, when given).
    #[default]
    Auto,
    /// Diff between two commits.
    Committed,
    /// Whole working tree vs merge-base, untracked files included.
    Work,
    /// Index vs HEAD (`git diff --cached`).
    Staged,
    /// Working tree vs index (`git diff`).
    Unstaged,
}

impl ScopeKindArg {
    /// Stage scope-kind string (`"auto"`, `"committed"`, ...).
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Committed => "committed",
            Self::Work => "work",
            Self::Staged => "staged",
            Self::Unstaged => "unstaged",
        }
    }
}

/// A resolved (non-auto) scope kind, as recorded on [`ResolvedScope`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScopeKind {
    /// Diff between two commits (`merge_base..head`).
    Committed,
    /// Whole working tree vs merge-base, untracked files included.
    Work,
    /// Index vs HEAD (`git diff --cached`).
    Staged,
    /// Working tree vs index (`git diff`).
    Unstaged,
}

impl ScopeKind {
    /// Stage scope-kind string (`"committed"`, `"work"`, `"staged"`,
    /// `"unstaged"`).
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Committed => "committed",
            Self::Work => "work",
            Self::Staged => "staged",
            Self::Unstaged => "unstaged",
        }
    }
}

/// One side of a resolved scope: where its content is read from.
/// `GitSha("HEAD")` is the literal `HEAD` ref for a staged scope's old side,
/// matching Stage's recorded triple.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ContentRef {
    /// Content of a committed blob (`git show <sha>:<path>`).
    GitSha(String),
    /// Content currently in the index (`git show :<path>`).
    Index,
    /// Content currently on disk in the working tree.
    Disk,
}

/// Map a resolved scope kind to its `(old, new)` content sources.
///
/// - `committed` → `(GitSha(base), GitSha(head))`
/// - `unstaged` → `(Index, Disk)`
/// - `staged` → `(GitSha("HEAD"), Index)`
/// - `work` → `(GitSha(base), Disk)`
///
/// Unknown kind strings fall back to the committed mapping; callers should
/// pass [`ScopeKind::as_str`] output.
#[must_use]
pub fn content_refs(kind: &str, base_sha: &str, head_sha: &str) -> (ContentRef, ContentRef) {
    match kind {
        "unstaged" => (ContentRef::Index, ContentRef::Disk),
        "staged" => (ContentRef::GitSha("HEAD".to_owned()), ContentRef::Index),
        "work" => (ContentRef::GitSha(base_sha.to_owned()), ContentRef::Disk),
        _ => (
            ContentRef::GitSha(base_sha.to_owned()),
            ContentRef::GitSha(head_sha.to_owned()),
        ),
    }
}

/// A fully resolved scope: the Stage triple (`kind` + `working_tree_ref`
/// + SHAs) plus the snapshot taken for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedScope {
    /// Resolved scope kind (never `auto`).
    pub kind: ScopeKind,
    /// `None` for committed; `Some("work" | "staged" | "unstaged")` otherwise.
    pub working_tree_ref: Option<String>,
    /// Diff base SHA: the merge-base for every kind.
    pub base_sha: String,
    /// Head SHA: the compared commit, or current `HEAD` for working scopes.
    pub head_sha: String,
    /// Merge-base of the base ref and the head side.
    pub merge_base_sha: String,
    /// Changed-file inventory for this scope, ignore-marked.
    pub snapshot: DiffSnapshot,
    /// Untracked files omitted because their patches would have exceeded
    /// the 50 MiB aggregate untracked cap (0 for non-`work` scopes).
    pub skipped_untracked: usize,
}

fn working_tree_ref(kind: ScopeKind) -> Option<String> {
    match kind {
        ScopeKind::Committed => None,
        ScopeKind::Work => Some("work".to_owned()),
        ScopeKind::Staged => Some("staged".to_owned()),
        ScopeKind::Unstaged => Some("unstaged".to_owned()),
    }
}

/// Build a snapshot from one diff-argument tail, appending untracked
/// patches (for `work`) to the patch text before parsing. The synthetic
/// `--name-status`/`--numstat` `-z` entries for untracked files are fed to
/// the same [`crate::parse::build_inventory`] merge as the tracked outputs,
/// so untracked files are indistinguishable downstream from tracked adds.
fn snapshot_for(
    repo: &Path,
    diff_args: &[&str],
    base_sha: &str,
    head_sha: &str,
    include_untracked: bool,
) -> Result<(DiffSnapshot, usize), DiffError> {
    let mut name_status = git::name_status_for(repo, diff_args)?;
    let mut numstat = git::numstat_for(repo, diff_args)?;
    let mut patch = git::patch_for(repo, diff_args)?;
    let mut skipped_untracked = 0_usize;

    if include_untracked {
        let mut untracked_patch_bytes: Vec<u8> = Vec::new();
        let mut total = 0_usize;
        for file in git::untracked_files(repo)? {
            let file_patch = git::untracked_patch(repo, &file)?;
            if file_patch.is_empty() {
                continue;
            }
            if total + file_patch.len() > MAX_UNTRACKED_BYTES {
                skipped_untracked += 1;
                continue;
            }
            let text = String::from_utf8_lossy(&file_patch);
            let sections = crate::patch::parse_patch(&text)?;
            for section in &sections {
                name_status.extend_from_slice(b"A\0");
                name_status.extend_from_slice(file.as_bytes());
                name_status.push(0);
                if section.binary {
                    numstat.extend_from_slice(format!("-\t-\t{file}\0").as_bytes());
                } else {
                    let mut additions = 0_u32;
                    let mut deletions = 0_u32;
                    for hunk in &section.hunks {
                        for line in &hunk.lines {
                            match line.kind {
                                LineKind::Add => additions += 1,
                                LineKind::Delete => deletions += 1,
                                LineKind::Context => {}
                            }
                        }
                    }
                    numstat.extend_from_slice(
                        format!("{additions}\t{deletions}\t{file}\0").as_bytes(),
                    );
                }
            }
            if !untracked_patch_bytes.is_empty() && !untracked_patch_bytes.ends_with(b"\n") {
                untracked_patch_bytes.push(b'\n');
            }
            untracked_patch_bytes.extend_from_slice(&file_patch);
            total += file_patch.len();
        }
        if !untracked_patch_bytes.is_empty() {
            if !patch.is_empty() && !patch.ends_with(b"\n") {
                patch.push(b'\n');
            }
            patch.extend_from_slice(&untracked_patch_bytes);
        }
    }

    let mut files = crate::parse::build_inventory(&name_status, &numstat, &patch)?;
    crate::ignore_filter::mark_ignored(repo, &mut files)?;
    Ok((
        DiffSnapshot {
            base_sha: base_sha.to_owned(),
            head_sha: head_sha.to_owned(),
            files,
        },
        skipped_untracked,
    ))
}

/// Resolve `kind` in `repo` to a [`ResolvedScope`] with its snapshot.
///
/// Base detection (when `base_ref` is `None` and needed) tries
/// `origin/HEAD`, `main`, `master`, `origin/main`, `origin/master` via
/// rev-parse. `merge_base` is `git merge-base <base> HEAD` for single-ref
/// and working-tree scopes.
///
/// - `Committed` with both refs: merge-base and diff are recomputed for
///   the pair (`merge_base..head`). With only `base_ref`, the pair is
///   `base_ref..HEAD`; with only `head_ref`, `<detected>..head_ref`.
/// - `Work`/`Staged`/`Unstaged`: `head_ref` is ignored (the head side is
///   always current `HEAD`); `base_ref` selects the merge-base base.
/// - `Auto`: an explicit pair (or explicit head) resolves committed;
///   otherwise a non-empty `git status --porcelain` resolves `work` and a
///   clean tree resolves `committed`.
///
/// # Errors
/// [`DiffError::InvalidRepo`] when `repo` is not a directory;
/// [`DiffError::InvalidRef`]/[`DiffError::RefNotFound`] for unresolvable
/// refs; [`DiffError::GitFailed`]/[`DiffError::Spawn`] when Git cannot run
/// or a diff exceeds the 50 MiB output cap; [`DiffError::Parse`] when Git's
/// machine output is malformed. Every variant is exit-code-5 class.
pub fn resolve_scope(
    repo: &Path,
    kind: ScopeKindArg,
    base_ref: Option<&str>,
    head_ref: Option<&str>,
) -> Result<ResolvedScope, DiffError> {
    if let Some(reference) = base_ref {
        git::validate_ref(reference)?;
    }
    if let Some(reference) = head_ref {
        git::validate_ref(reference)?;
    }

    let effective = match kind {
        ScopeKindArg::Auto => {
            if head_ref.is_some() {
                ScopeKind::Committed
            } else if git::has_uncommitted_changes(repo)? {
                ScopeKind::Work
            } else {
                ScopeKind::Committed
            }
        }
        ScopeKindArg::Committed => ScopeKind::Committed,
        ScopeKindArg::Work => ScopeKind::Work,
        ScopeKindArg::Staged => ScopeKind::Staged,
        ScopeKindArg::Unstaged => ScopeKind::Unstaged,
    };

    if effective == ScopeKind::Committed {
        let (left_ref, right_ref) = match (base_ref, head_ref) {
            (Some(base), Some(head)) => (base.to_owned(), head.to_owned()),
            (Some(base), None) => (base.to_owned(), "HEAD".to_owned()),
            (None, Some(head)) => (git::detect_base_ref(repo)?, head.to_owned()),
            (None, None) => (git::detect_base_ref(repo)?, "HEAD".to_owned()),
        };
        let left_sha = git::resolve_ref(repo, &left_ref)?;
        let head_sha = git::resolve_ref(repo, &right_ref)?;
        let merge_base_sha = git::merge_base(repo, &left_sha, &head_sha)?;
        let (snapshot, skipped_untracked) = snapshot_for(
            repo,
            &[&merge_base_sha, &head_sha],
            &merge_base_sha,
            &head_sha,
            false,
        )?;
        return Ok(ResolvedScope {
            kind: ScopeKind::Committed,
            working_tree_ref: None,
            base_sha: merge_base_sha.clone(),
            head_sha,
            merge_base_sha,
            snapshot,
            skipped_untracked,
        });
    }

    let base_ref_owned = match base_ref {
        Some(base) => base.to_owned(),
        None => git::detect_base_ref(repo)?,
    };
    let base_sha = git::resolve_ref(repo, &base_ref_owned)?;
    let head_sha = git::resolve_ref(repo, "HEAD")?;
    let merge_base_sha = git::merge_base(repo, &base_sha, &head_sha)?;
    let (diff_args, include_untracked): (Vec<&str>, bool) = match effective {
        ScopeKind::Work => (vec![merge_base_sha.as_str()], true),
        ScopeKind::Staged => (vec!["--cached"], false),
        ScopeKind::Unstaged => (Vec::new(), false),
        ScopeKind::Committed => unreachable!("committed handled above"),
    };
    let (snapshot, skipped_untracked) = snapshot_for(
        repo,
        &diff_args,
        &merge_base_sha,
        &head_sha,
        include_untracked,
    )?;
    Ok(ResolvedScope {
        kind: effective,
        working_tree_ref: working_tree_ref(effective),
        base_sha: merge_base_sha.clone(),
        head_sha,
        merge_base_sha,
        snapshot,
        skipped_untracked,
    })
}
