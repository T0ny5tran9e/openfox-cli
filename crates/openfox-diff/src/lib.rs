//! Git worktree access and diff parsing/display (spec §10 pipeline:
//! base/head SHA validation, diff acquisition, changed-file inventory).
//!
//! All Git access is subprocess-only (spec §6): `git rev-parse`,
//! `git diff --name-status/-numstat/--patch` with `-z` machine output and
//! `--find-renames`. [`acquire`] resolves both refs to full SHAs and
//! returns a [`DiffSnapshot`] whose [`ChangedFile`] entries feed
//! `openfox_schema::FileEntry` losslessly and whose [`Hunk`]s carry the typed
//! lines Todo 8 needs to validate finding line ranges against each diff
//! side. Binary files are marked and never parsed as text; an empty diff
//! (identical SHAs) is an explicit empty inventory, not an error.
//!
//! `similar` 2.7 provides diff *generation* only (no unified-diff parser),
//! so patch parsing over Git's own output is hand-rolled in `parse`;
//! `similar` backs [`diff_texts`] for callers holding old/new text.

pub mod error;
pub mod git;
pub mod model;
pub mod parse;
pub mod patch;
pub mod text_diff;

pub use error::{DiffError, EXIT_CODE_GIT_DIFF};
pub use git::resolve_ref;
pub use model::{ChangedFile, DiffLine, DiffSnapshot, FileStatus, Hunk, LineKind};
pub use text_diff::diff_texts;

use std::path::Path;

/// Resolve `base_ref` and `head_ref` in `repo` to full commit SHAs, then
/// acquire the changed-file inventory between them.
///
/// # Errors
/// - [`DiffError::InvalidRef`] for empty/`-`-leading/whitespace refs.
/// - [`DiffError::RefNotFound`] when either ref does not resolve.
/// - [`DiffError::InvalidRepo`] when `repo` is not a directory.
/// - [`DiffError::GitFailed`]/[`DiffError::Spawn`] when Git cannot run.
/// - [`DiffError::Parse`] when Git's machine output is malformed.
///
/// Every variant is exit-code-5 class (see [`DiffError::exit_code`]).
pub fn acquire(repo: &Path, base_ref: &str, head_ref: &str) -> Result<DiffSnapshot, DiffError> {
    let base_sha = resolve_ref(repo, base_ref)?;
    let head_sha = resolve_ref(repo, head_ref)?;
    let files = parse::build_inventory(
        &git::name_status(repo, &base_sha, &head_sha)?,
        &git::numstat(repo, &base_sha, &head_sha)?,
        &git::patch(repo, &base_sha, &head_sha)?,
    )?;
    Ok(DiffSnapshot {
        base_sha,
        head_sha,
        files,
    })
}
