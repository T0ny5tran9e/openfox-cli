//! Git subprocess access (spec §6: subprocess only, no Git library).
//!
//! Every invocation is argv-only via [`std::process::Command`] — never a
//! shell string — with `--` before any pathspec position.

use std::path::Path;
use std::process::{Command, Output};

use crate::error::DiffError;

/// Maximum characters kept from Git's stderr in error details.
const MAX_DETAIL_CHARS: usize = 200;

/// Reject refs that are empty, start with `-` (option injection), or contain
/// whitespace/control characters. Runs before Git is ever invoked.
pub(crate) fn validate_ref(reference: &str) -> Result<(), DiffError> {
    let invalid = reference.is_empty()
        || reference.starts_with('-')
        || reference
            .chars()
            .any(|c| c.is_whitespace() || c.is_control());
    if invalid {
        return Err(DiffError::InvalidRef {
            reference: reference.to_owned(),
        });
    }
    Ok(())
}

fn invalid_repo(repo: &Path) -> DiffError {
    DiffError::InvalidRepo {
        path: repo.display().to_string(),
    }
}

/// Base argv for every Git call: `git -C <repo>`.
fn git_command(repo: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(repo);
    cmd
}

fn run(repo: &Path, args: &[&str]) -> Result<Output, DiffError> {
    git_command(repo)
        .args(args)
        .output()
        .map_err(|e| DiffError::Spawn {
            detail: e.to_string(),
        })
}

/// First line of `bytes` as text, trimmed and truncated. This is the only
/// part of Git's stderr ever surfaced in an error, so credentials or
/// environment values cannot leak through [`DiffError`] messages.
pub(crate) fn sanitized_first_line(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    match text.lines().next() {
        Some(line) => line.trim().chars().take(MAX_DETAIL_CHARS).collect(),
        None => String::new(),
    }
}

/// Resolve a ref (branch, tag, `HEAD~2`, full or short SHA) to its full
/// commit SHA via `git rev-parse --verify <ref>^{commit}`.
pub fn resolve_ref(repo: &Path, reference: &str) -> Result<String, DiffError> {
    validate_ref(reference)?;
    if !repo.is_dir() {
        return Err(invalid_repo(repo));
    }
    let target = format!("{reference}^{{commit}}");
    let output = run(repo, &["rev-parse", "--verify", &target])?;
    if !output.status.success() {
        return Err(DiffError::RefNotFound {
            reference: reference.to_owned(),
            detail: sanitized_first_line(&output.stderr),
        });
    }
    let sha = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let valid = (sha.len() == 40 || sha.len() == 64) && sha.bytes().all(|b| b.is_ascii_hexdigit());
    if !valid {
        return Err(DiffError::RefNotFound {
            reference: reference.to_owned(),
            detail: format!("unexpected rev-parse output for {reference:?}"),
        });
    }
    Ok(sha)
}

/// Maximum bytes captured from one `git diff` invocation: the Stage
/// `maxBuffer: 50 * 1024 * 1024` equivalent. Output beyond the cap is a
/// [`DiffError::GitFailed`], never a silently truncated snapshot.
const MAX_DIFF_OUTPUT_BYTES: usize = 50 * 1024 * 1024;

fn capped(bytes: Vec<u8>, operation: &str) -> Result<Vec<u8>, DiffError> {
    if bytes.len() > MAX_DIFF_OUTPUT_BYTES {
        return Err(DiffError::GitFailed {
            operation: operation.to_owned(),
            detail: format!("git output exceeds {MAX_DIFF_OUTPUT_BYTES} byte cap"),
        });
    }
    Ok(bytes)
}

/// Run one `git -c core.quotepath=off diff --no-color --src-prefix=a/
/// --dst-prefix=b/ <extra> <diff_args> --` invocation and return its stdout.
///
/// `core.quotepath=off` keeps non-ASCII paths raw in patch headers so the
/// parser's cross-checks against the `-z` outputs are not defeated by
/// C-style quoting; the explicit `a/`/`b/` prefixes pin patch headers
/// against a user `diff.noprefix=true` config.
fn diff_for(
    repo: &Path,
    operation: &'static str,
    extra: &[&str],
    diff_args: &[&str],
) -> Result<Vec<u8>, DiffError> {
    if !repo.is_dir() {
        return Err(invalid_repo(repo));
    }
    let mut args: Vec<&str> = vec!["-c", "core.quotepath=off", "diff"];
    args.extend_from_slice(extra);
    args.extend_from_slice(&["--no-color", "--src-prefix=a/", "--dst-prefix=b/"]);
    args.extend_from_slice(diff_args);
    args.push("--");
    let output = run(repo, &args)?;
    if !output.status.success() {
        return Err(DiffError::GitFailed {
            operation: operation.to_owned(),
            detail: sanitized_first_line(&output.stderr),
        });
    }
    capped(output.stdout, operation)
}

/// `--name-status -z` output for an arbitrary diff-argument tail
/// (revs, `--cached`, a single commit, or empty for worktree-vs-index).
pub(crate) fn name_status_for(repo: &Path, diff_args: &[&str]) -> Result<Vec<u8>, DiffError> {
    diff_for(
        repo,
        "diff --name-status",
        &["--name-status", "-z", "--find-renames"],
        diff_args,
    )
}

/// `--numstat -z` output for an arbitrary diff-argument tail.
pub(crate) fn numstat_for(repo: &Path, diff_args: &[&str]) -> Result<Vec<u8>, DiffError> {
    diff_for(
        repo,
        "diff --numstat",
        &["--numstat", "-z", "--find-renames"],
        diff_args,
    )
}

/// `--patch` output for an arbitrary diff-argument tail.
pub(crate) fn patch_for(repo: &Path, diff_args: &[&str]) -> Result<Vec<u8>, DiffError> {
    diff_for(
        repo,
        "diff --patch",
        &["--patch", "--find-renames"],
        diff_args,
    )
}

/// `git diff --name-status -z --find-renames <base> <head> --`
pub(crate) fn name_status(
    repo: &Path,
    base_sha: &str,
    head_sha: &str,
) -> Result<Vec<u8>, DiffError> {
    name_status_for(repo, &[base_sha, head_sha])
}

/// `git diff --numstat -z --find-renames <base> <head> --`
pub(crate) fn numstat(repo: &Path, base_sha: &str, head_sha: &str) -> Result<Vec<u8>, DiffError> {
    numstat_for(repo, &[base_sha, head_sha])
}

/// `git -c core.quotePath=false diff --patch --find-renames <base> <head> --`
pub(crate) fn patch(repo: &Path, base_sha: &str, head_sha: &str) -> Result<Vec<u8>, DiffError> {
    patch_for(repo, &[base_sha, head_sha])
}

/// `git merge-base <left> <right>` resolved to a full commit SHA.
pub(crate) fn merge_base(repo: &Path, left: &str, right: &str) -> Result<String, DiffError> {
    validate_ref(left)?;
    validate_ref(right)?;
    if !repo.is_dir() {
        return Err(invalid_repo(repo));
    }
    let output = run(repo, &["merge-base", left, right])?;
    if !output.status.success() {
        return Err(DiffError::GitFailed {
            operation: "merge-base".to_owned(),
            detail: sanitized_first_line(&output.stderr),
        });
    }
    let sha = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    let valid = (sha.len() == 40 || sha.len() == 64) && sha.bytes().all(|b| b.is_ascii_hexdigit());
    if !valid {
        return Err(DiffError::GitFailed {
            operation: "merge-base".to_owned(),
            detail: "unexpected merge-base output".to_owned(),
        });
    }
    Ok(sha)
}

/// Default-base detection (Stage `detectBaseRef`): the first of
/// `origin/HEAD`, `main`, `master`, `origin/main`, `origin/master` that
/// verifies via `git rev-parse --verify <ref>^{commit}`.
pub(crate) fn detect_base_ref(repo: &Path) -> Result<String, DiffError> {
    if !repo.is_dir() {
        return Err(invalid_repo(repo));
    }
    for candidate in [
        "origin/HEAD",
        "main",
        "master",
        "origin/main",
        "origin/master",
    ] {
        if resolve_ref(repo, candidate).is_ok() {
            return Ok(candidate.to_owned());
        }
    }
    Err(DiffError::GitFailed {
        operation: "detect base ref".to_owned(),
        detail: "no default branch detected (tried origin/HEAD, main, master, \
            origin/main, origin/master)"
            .to_owned(),
    })
}

/// Whether `git status --porcelain` reports any change (Stage
/// `hasUncommittedChanges`).
pub(crate) fn has_uncommitted_changes(repo: &Path) -> Result<bool, DiffError> {
    if !repo.is_dir() {
        return Err(invalid_repo(repo));
    }
    let output = run(repo, &["status", "--porcelain"])?;
    if !output.status.success() {
        return Err(DiffError::GitFailed {
            operation: "status --porcelain".to_owned(),
            detail: sanitized_first_line(&output.stderr),
        });
    }
    Ok(output.stdout.iter().any(|b| !b.is_ascii_whitespace()))
}

/// Untracked files via `git ls-files --others --exclude-standard -z`.
/// `-z` output is never C-quoted, so non-ASCII names stay literal paths.
pub(crate) fn untracked_files(repo: &Path) -> Result<Vec<String>, DiffError> {
    if !repo.is_dir() {
        return Err(invalid_repo(repo));
    }
    let output = run(repo, &["ls-files", "--others", "--exclude-standard", "-z"])?;
    if !output.status.success() {
        return Err(DiffError::GitFailed {
            operation: "ls-files --others".to_owned(),
            detail: sanitized_first_line(&output.stderr),
        });
    }
    let bytes = capped(output.stdout, "ls-files --others")?;
    Ok(bytes
        .split(|b| *b == 0)
        .filter(|token| !token.is_empty())
        .map(|token| String::from_utf8_lossy(token).into_owned())
        .collect())
}

/// Patch for one untracked file via `git diff --no-index -- /dev/null <file>`.
/// Exit 1 ("differences found") carries the patch in stdout; exit 0 (no
/// differences, e.g. an empty-file race) yields empty output.
pub(crate) fn untracked_patch(repo: &Path, file: &str) -> Result<Vec<u8>, DiffError> {
    if !repo.is_dir() {
        return Err(invalid_repo(repo));
    }
    let output = run(
        repo,
        &[
            "-c",
            "core.quotepath=off",
            "diff",
            "--no-index",
            "--no-color",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            "--",
            "/dev/null",
            file,
        ],
    )?;
    match output.status.code() {
        Some(0) | Some(1) => capped(output.stdout, "diff --no-index"),
        _ => Err(DiffError::GitFailed {
            operation: "diff --no-index".to_owned(),
            detail: sanitized_first_line(&output.stderr),
        }),
    }
}

/// `git log --oneline <merge_base>..<head>`, trimmed (Stage
/// `getCommitMessages`).
pub(crate) fn log_oneline(
    repo: &Path,
    merge_base_sha: &str,
    head_sha: &str,
) -> Result<String, DiffError> {
    validate_ref(merge_base_sha)?;
    validate_ref(head_sha)?;
    if !repo.is_dir() {
        return Err(invalid_repo(repo));
    }
    let range = format!("{merge_base_sha}..{head_sha}");
    let output = run(repo, &["log", "--oneline", &range])?;
    if !output.status.success() {
        return Err(DiffError::GitFailed {
            operation: "log --oneline".to_owned(),
            detail: sanitized_first_line(&output.stderr),
        });
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
}
