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

fn diff_output<'a>(
    repo: &Path,
    operation: &'static str,
    mut args: Vec<&'a str>,
    base_sha: &'a str,
    head_sha: &'a str,
) -> Result<Vec<u8>, DiffError> {
    if !repo.is_dir() {
        return Err(invalid_repo(repo));
    }
    args.push(base_sha);
    args.push(head_sha);
    args.push("--");
    let output = run(repo, &args)?;
    if !output.status.success() {
        return Err(DiffError::GitFailed {
            operation: operation.to_owned(),
            detail: sanitized_first_line(&output.stderr),
        });
    }
    Ok(output.stdout)
}

/// `git diff --name-status -z --find-renames <base> <head> --`
pub(crate) fn name_status(
    repo: &Path,
    base_sha: &str,
    head_sha: &str,
) -> Result<Vec<u8>, DiffError> {
    diff_output(
        repo,
        "diff --name-status",
        vec![
            "diff",
            "--name-status",
            "-z",
            "--find-renames",
            "--no-color",
        ],
        base_sha,
        head_sha,
    )
}

/// `git diff --numstat -z --find-renames <base> <head> --`
pub(crate) fn numstat(repo: &Path, base_sha: &str, head_sha: &str) -> Result<Vec<u8>, DiffError> {
    diff_output(
        repo,
        "diff --numstat",
        vec!["diff", "--numstat", "-z", "--find-renames", "--no-color"],
        base_sha,
        head_sha,
    )
}

/// `git -c core.quotePath=false diff --patch --find-renames <base> <head> --`
///
/// `core.quotePath=false` keeps non-ASCII paths raw in patch headers so the
/// parser's cross-checks against the `-z` outputs are not defeated by
/// C-style quoting.
pub(crate) fn patch(repo: &Path, base_sha: &str, head_sha: &str) -> Result<Vec<u8>, DiffError> {
    if !repo.is_dir() {
        return Err(invalid_repo(repo));
    }
    let output = run(
        repo,
        &[
            "-c",
            "core.quotePath=false",
            "diff",
            "--patch",
            "--find-renames",
            "--no-color",
            base_sha,
            head_sha,
            "--",
        ],
    )?;
    if !output.status.success() {
        return Err(DiffError::GitFailed {
            operation: "diff --patch".to_owned(),
            detail: sanitized_first_line(&output.stderr),
        });
    }
    Ok(output.stdout)
}
