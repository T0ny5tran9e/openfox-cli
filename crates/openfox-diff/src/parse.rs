//! Parsers for Git's machine-readable diff output.
//!
//! Format notes (verified against Git 2.53, `git diff ... -z`):
//! - `--name-status -z`: NUL-separated tokens `STATUS`, `path`; for
//!   renames/copies `R100`, `old`, `new`.
//! - `--numstat -z`: NUL-separated records `adds<TAB>dels<TAB>path`; binary
//!   files use `-`/`-`; renames use an empty path field followed by `old`
//!   and `new` tokens.
//! - `--patch` (parsed in `patch.rs`): sections are merged by position
//!   against the `-z` outputs and cross-checked against the `-z` paths.
//!
//! Malformed input yields [`DiffError::Parse`], never a panic.

use crate::error::{DiffError, parse_error};
use crate::model::{ChangedFile, FileStatus};

/// One `--name-status -z` entry.
pub(crate) struct StatusEntry {
    status: FileStatus,
    path: String,
    previous_path: Option<String>,
}

/// One `--numstat -z` entry. `None` counts mean binary (`-`/`-`).
pub(crate) struct NumstatEntry {
    additions: Option<u32>,
    deletions: Option<u32>,
    path: String,
    previous_path: Option<String>,
}
/// Split `-z` output into NUL-separated tokens, dropping the empty token
/// produced by the trailing NUL.
fn z_tokens(bytes: &[u8]) -> Vec<&[u8]> {
    let mut tokens: Vec<&[u8]> = bytes.split(|b| *b == 0).collect();
    if matches!(tokens.last(), Some(last) if last.is_empty()) {
        tokens.pop();
    }
    tokens
}

fn token_text<'a>(tokens: &[&'a [u8]], index: usize, what: &str) -> Result<&'a [u8], DiffError> {
    tokens
        .get(index)
        .copied()
        .ok_or_else(|| parse_error(format!("unexpected end of git output while reading {what}")))
}

pub(crate) fn parse_name_status(bytes: &[u8]) -> Result<Vec<StatusEntry>, DiffError> {
    let tokens = z_tokens(bytes);
    let mut entries = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let status_token = token_text(&tokens, i, "status")?;
        i += 1;
        let letter = status_token
            .first()
            .copied()
            .ok_or_else(|| parse_error("empty status token in --name-status output"))?;
        let score_digits_ok = status_token[1..].iter().all(|b| b.is_ascii_digit());
        if !score_digits_ok {
            return Err(parse_error(
                "malformed status token in --name-status output",
            ));
        }
        let status = FileStatus::from_git_letter(letter).ok_or_else(|| {
            parse_error(format!(
                "unknown status letter {:?} in --name-status output",
                letter as char
            ))
        })?;
        let path_bytes = token_text(&tokens, i, "path")?;
        i += 1;
        let (path, previous_path) = match status {
            FileStatus::Renamed | FileStatus::Copied => {
                let new_bytes = token_text(&tokens, i, "rename destination path")?;
                i += 1;
                (
                    String::from_utf8_lossy(new_bytes).into_owned(),
                    Some(String::from_utf8_lossy(path_bytes).into_owned()),
                )
            }
            _ => (String::from_utf8_lossy(path_bytes).into_owned(), None),
        };
        entries.push(StatusEntry {
            status,
            path,
            previous_path,
        });
    }
    Ok(entries)
}

fn parse_count(field: &str) -> Result<Option<u32>, DiffError> {
    if field == "-" {
        return Ok(None);
    }
    field
        .parse::<u32>()
        .map(Some)
        .map_err(|_| parse_error(format!("invalid numstat count {field:?}")))
}

pub(crate) fn parse_numstat(bytes: &[u8]) -> Result<Vec<NumstatEntry>, DiffError> {
    let tokens = z_tokens(bytes);
    let mut entries = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let record = token_text(&tokens, i, "numstat record")?;
        i += 1;
        let record_text = String::from_utf8_lossy(record);
        let mut fields = record_text.splitn(3, '\t');
        let adds_field = fields.next().unwrap_or_default();
        let dels_field = fields.next().unwrap_or_default();
        let path_field = fields
            .next()
            .ok_or_else(|| parse_error("numstat record without path field"))?;
        let additions = parse_count(adds_field)?;
        let deletions = parse_count(dels_field)?;
        if additions.is_none() != deletions.is_none() {
            return Err(parse_error(
                "numstat record mixes binary and numeric counts",
            ));
        }
        let (path, previous_path) = if path_field.is_empty() {
            let old_bytes = token_text(&tokens, i, "rename source path")?;
            let new_bytes = token_text(&tokens, i + 1, "rename destination path")?;
            i += 2;
            (
                String::from_utf8_lossy(new_bytes).into_owned(),
                Some(String::from_utf8_lossy(old_bytes).into_owned()),
            )
        } else {
            (path_field.to_owned(), None)
        };
        entries.push(NumstatEntry {
            additions,
            deletions,
            path,
            previous_path,
        });
    }
    Ok(entries)
}

/// Merge the three Git outputs into the typed inventory. The `-z` outputs
/// are authoritative for status and paths; patch sections are matched by
/// position (identical revs/flags give identical section order) and
/// cross-checked against the `-z` paths.
pub(crate) fn build_inventory(
    name_status_bytes: &[u8],
    numstat_bytes: &[u8],
    patch_bytes: &[u8],
) -> Result<Vec<ChangedFile>, DiffError> {
    let statuses = parse_name_status(name_status_bytes)?;
    let counts = parse_numstat(numstat_bytes)?;
    let patch_text = String::from_utf8_lossy(patch_bytes);
    let sections = crate::patch::parse_patch(&patch_text)?;
    if statuses.len() != counts.len() || statuses.len() != sections.len() {
        return Err(parse_error(
            "git diff outputs disagree on the number of changed files",
        ));
    }
    let mut files = Vec::with_capacity(statuses.len());
    for (status_entry, numstat_entry) in statuses.into_iter().zip(counts) {
        if status_entry.path != numstat_entry.path
            || status_entry.previous_path != numstat_entry.previous_path
        {
            return Err(parse_error(
                "git diff --name-status and --numstat disagree on file paths",
            ));
        }
        let section = &sections[files.len()];
        if let Some(hint) = &section.new_path_hint
            && *hint != status_entry.path
        {
            return Err(parse_error(
                "git diff --patch output disagrees with --name-status on file paths",
            ));
        }
        let binary = numstat_entry.additions.is_none() || section.binary;
        let (additions, deletions) = match (numstat_entry.additions, numstat_entry.deletions) {
            (Some(adds), Some(dels)) if !binary => (adds, dels),
            _ => (0, 0),
        };
        files.push(ChangedFile {
            path: status_entry.path,
            previous_path: status_entry.previous_path,
            status: status_entry.status,
            additions,
            deletions,
            binary,
            ignored: false,
            hunks: if binary {
                Vec::new()
            } else {
                section.hunks.clone()
            },
        });
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn z(text: &str) -> Vec<u8> {
        text.as_bytes().to_vec()
    }

    #[test]
    fn name_status_parses_rename_with_spaces() {
        let bytes = z("R100\0old name.txt\0renamed file.txt\0M\0text.txt\0");
        let entries = parse_name_status(&bytes).expect("parse");
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].status, FileStatus::Renamed);
        assert_eq!(entries[0].path, "renamed file.txt");
        assert_eq!(entries[0].previous_path.as_deref(), Some("old name.txt"));
        assert_eq!(entries[1].status, FileStatus::Modified);
        assert_eq!(entries[1].path, "text.txt");
    }

    #[test]
    fn numstat_parses_binary_and_rename_records() {
        let bytes = z(concat!(
            "-\t-\tbin.dat\0",
            "0\t0\t\0old.txt\0new.txt\0",
            "2\t1\ttext.txt\0"
        ));
        let entries = parse_numstat(&bytes).expect("parse");
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].additions, None);
        assert_eq!(entries[1].previous_path.as_deref(), Some("old.txt"));
        assert_eq!(entries[1].path, "new.txt");
        assert_eq!(entries[2].additions, Some(2));
        assert_eq!(entries[2].deletions, Some(1));
    }

    #[test]
    fn empty_outputs_parse_to_empty_inventory() {
        let files = build_inventory(&[], &[], b"").expect("empty diff");
        assert!(files.is_empty());
    }

    #[test]
    fn build_inventory_marks_binary_and_drops_hunks() {
        let ns = z("M\0bin.dat\0M\0text.txt\0");
        let num = z(concat!("-\t-\tbin.dat\0", "1\t1\ttext.txt\0"));
        let patch = "diff --git a/bin.dat b/bin.dat\n\
            index 111..222 100644\n\
            Binary files a/bin.dat and b/bin.dat differ\n\
            diff --git a/text.txt b/text.txt\n\
            index 111..222 100644\n\
            --- a/text.txt\n\
            +++ b/text.txt\n\
            @@ -1,1 +1,1 @@\n\
            -old\n\
            +new\n";
        let files = build_inventory(&ns, &num, patch.as_bytes()).expect("inventory");
        assert_eq!(files.len(), 2);
        assert!(files[0].binary);
        assert_eq!((files[0].additions, files[0].deletions), (0, 0));
        assert!(files[0].hunks.is_empty());
        assert!(!files[1].binary);
        assert_eq!(files[1].hunks.len(), 1);
    }

    #[test]
    fn disagreeing_outputs_are_parse_errors_not_silent_merges() {
        let ns = z("M\0text.txt\0");
        let num = z("1\t1\tother.txt\0");
        let patch = "diff --git a/text.txt b/text.txt\n";
        let err = build_inventory(&ns, &num, patch.as_bytes()).expect_err("must fail");
        assert!(matches!(err, DiffError::Parse { .. }));
    }
}
