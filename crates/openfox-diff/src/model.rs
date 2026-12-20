//! Typed diff model: the inventory and hunk/line shapes consumed by
//! finding validation (spec §8.1) and rendering (Todo 15).
//!
//! Every type derives `Serialize`/`Deserialize`: the snapshot is persisted
//! as the `diff.json` sidecar next to the review output (a regenerable
//! cache, never required — see `openfox-cli`) and re-read by `render`.

use serde::{Deserialize, Serialize};

/// Change status of one file between base and head, from
/// `git diff --name-status` status letters. Serialized values match
/// [`FileStatus::as_str`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum FileStatus {
    /// `A`: added in head.
    #[serde(rename = "added")]
    Added,
    /// `M`: modified.
    #[serde(rename = "modified")]
    Modified,
    /// `D`: deleted in head.
    #[serde(rename = "deleted")]
    Deleted,
    /// `R`: renamed (with `--find-renames`).
    #[serde(rename = "renamed")]
    Renamed,
    /// `C`: copied (with `--find-copies`).
    #[serde(rename = "copied")]
    Copied,
    /// `T`: type changed (e.g. file to symlink).
    #[serde(rename = "typechange")]
    TypeChanged,
}

impl FileStatus {
    /// Lowercase status string, lossless into `openfox_schema::FileEntry.status`
    /// (spec §8.1 illustrates `"modified"`).
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Added => "added",
            Self::Modified => "modified",
            Self::Deleted => "deleted",
            Self::Renamed => "renamed",
            Self::Copied => "copied",
            Self::TypeChanged => "typechange",
        }
    }

    /// Map a `git diff --name-status` letter to a status.
    #[must_use]
    pub const fn from_git_letter(letter: u8) -> Option<Self> {
        match letter {
            b'A' => Some(Self::Added),
            b'M' => Some(Self::Modified),
            b'D' => Some(Self::Deleted),
            b'R' => Some(Self::Renamed),
            b'C' => Some(Self::Copied),
            b'T' => Some(Self::TypeChanged),
            _ => None,
        }
    }
}

/// Kind of one line inside a hunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LineKind {
    /// ` ` prefix: present on both sides.
    Context,
    /// `+` prefix: present only in head.
    Add,
    /// `-` prefix: present only in base.
    Delete,
}

/// One line of a hunk, with its line number on each side it belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffLine {
    /// Context, addition, or deletion.
    pub kind: LineKind,
    /// Line content without the leading `+`/`-`/` ` marker and without the
    /// trailing newline.
    pub content: String,
    /// 1-based line number in base (`None` for additions).
    pub old_line: Option<u32>,
    /// 1-based line number in head (`None` for deletions).
    pub new_line: Option<u32>,
    /// True when Git emitted `\ No newline at end of file` after this line.
    pub no_newline_at_eof: bool,
}

/// One unified-diff hunk (`@@ -old_start,old_count +new_start,new_count @@`).
///
/// Starts follow Git's convention: when a count is 0, the start is the line
/// number *before* the affected range (`0` for the start of the file).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hunk {
    /// First base line of the hunk (or the line before, when `old_count == 0`).
    pub old_start: u32,
    /// Number of base lines in the hunk.
    pub old_count: u32,
    /// First head line of the hunk (or the line before, when `new_count == 0`).
    pub new_start: u32,
    /// Number of head lines in the hunk.
    pub new_count: u32,
    /// Hunk lines in order.
    pub lines: Vec<DiffLine>,
}

impl Hunk {
    /// Whether `line` (1-based) lies in this hunk's base range. Empty ranges
    /// (`old_count == 0`) contain no lines.
    #[must_use]
    pub fn contains_old(&self, line: u32) -> bool {
        line_in_range(line, self.old_start, self.old_count)
    }

    /// Whether `line` (1-based) lies in this hunk's head range. Empty ranges
    /// (`new_count == 0`) contain no lines.
    #[must_use]
    pub fn contains_new(&self, line: u32) -> bool {
        line_in_range(line, self.new_start, self.new_count)
    }
}

fn line_in_range(line: u32, start: u32, count: u32) -> bool {
    if count == 0 {
        return false;
    }
    let offset = line.checked_sub(start);
    matches!(offset, Some(offset) if offset < count)
}

/// One changed file: inventory entry plus its hunks.
///
/// `path`, `status`, `additions`, and `deletions` map losslessly onto
/// `openfox_schema::FileEntry`; `binary` files always carry `0/0` counts and no
/// hunks (Git reports `-`/`-` in numstat for them).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChangedFile {
    /// Repository-relative path in head (for deletions: the base path).
    pub path: String,
    /// Previous path for renames/copies when Git provides one.
    pub previous_path: Option<String>,
    /// Change status.
    pub status: FileStatus,
    /// Inserted lines (0 for binary files).
    pub additions: u32,
    /// Deleted lines (0 for binary files).
    pub deletions: u32,
    /// True when Git treats either side as binary. Binary files never have
    /// hunks and never fail parsing.
    pub binary: bool,
    /// Text hunks; empty for binary files and mode-only changes.
    pub hunks: Vec<Hunk>,
    /// True when [`crate::acquire`] marked this file ignored by the
    /// default-ignore patterns layered with the repo-root `.openfoxignore`
    /// (see `ignore_filter`). Ignored files stay in the snapshot —
    /// validation coverage includes them; the marker only lets the
    /// prompt/render treat them as inventory-only. Absent in older
    /// sidecars, where it defaults to `false`.
    #[serde(default)]
    pub ignored: bool,
}

/// Result of a successful acquisition: both refs resolved to full SHAs plus
/// the changed-file inventory. An empty diff yields `files == []` with
/// `base_sha == head_sha` — an explicit, definitive empty state (spec §10).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffSnapshot {
    /// Full commit SHA the base ref resolved to.
    pub base_sha: String,
    /// Full commit SHA the head ref resolved to.
    pub head_sha: String,
    /// Changed files in Git's deterministic diff order.
    pub files: Vec<ChangedFile>,
}

impl DiffSnapshot {
    /// True when base and head are identical (no changed files).
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}
