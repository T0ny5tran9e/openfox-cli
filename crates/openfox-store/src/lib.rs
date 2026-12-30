//! SQLite persistence for OpenFox runs, segments, key changes, and view state.
//!
//! The database lives at `<project>/.openfox/openfox.sqlite` (created by
//! [`Store::open`]). [`Store`] holds only the path; every operation opens a
//! fresh connection, because `serve` is thread-per-connection.

use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Errors returned by [`Store`] operations.
#[derive(Debug, Error)]
pub enum StoreError {
    /// Filesystem failure while creating the database directory/file parent.
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    /// SQLite failure.
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// JSON encoding/decoding of a stored JSON column.
    #[error("json error: {0}")]
    Json(#[from] serde_json::Error),
    /// No run exists for the requested scope key. Returned by
    /// [`Store::get_viewer_state`] and [`Store::set_viewer_state`]; `serve`
    /// validates the run exists anyway, so a missing view state is an error
    /// rather than an empty default.
    #[error("run not found for scope_key {scope_key:?}")]
    NotFound {
        /// The scope key that was looked up.
        scope_key: String,
    },
    /// A stored `scope_kind` string this build does not understand.
    #[error("invalid scope_kind {0:?}")]
    InvalidScopeKind(String),
    /// A stored integer cannot be represented in the Rust record field type.
    #[error("integer conversion failed: {0}")]
    Conversion(String),
}

/// The scope a run was generated for. Serialized (and stored) lowercase.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScopeKind {
    /// A committed range (`base..head` with a merge base).
    Committed,
    /// The whole working tree.
    Work,
    /// Staged changes only.
    Staged,
    /// Unstaged working-tree changes only.
    Unstaged,
}

impl ScopeKind {
    fn as_str(self) -> &'static str {
        match self {
            ScopeKind::Committed => "committed",
            ScopeKind::Work => "work",
            ScopeKind::Staged => "staged",
            ScopeKind::Unstaged => "unstaged",
        }
    }

    fn from_db_str(value: &str) -> Result<Self, StoreError> {
        match value {
            "committed" => Ok(ScopeKind::Committed),
            "work" => Ok(ScopeKind::Work),
            "staged" => Ok(ScopeKind::Staged),
            "unstaged" => Ok(ScopeKind::Unstaged),
            other => Err(StoreError::InvalidScopeKind(other.to_owned())),
        }
    }
}

/// Identifies the diff scope a run belongs to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScopeTriple {
    /// Which kind of scope this is.
    pub kind: ScopeKind,
    /// Working-tree reference; `None` for committed runs.
    pub working_tree_ref: Option<String>,
    /// Base SHA of the range.
    pub base_sha: String,
    /// Head SHA of the range.
    pub head_sha: String,
    /// Merge-base SHA of the range.
    pub merge_base_sha: String,
}

impl ScopeTriple {
    /// Canonical scope key for this triple.
    pub fn scope_key(&self) -> String {
        match self.kind {
            ScopeKind::Committed => format!(
                "ofx1:committed:{}:{}:{}",
                self.base_sha, self.head_sha, self.merge_base_sha
            ),
            _ => format!(
                "ofx1:worktree:{}:{}:{}:{}",
                self.working_tree_ref.as_deref().unwrap_or(""),
                self.base_sha,
                self.head_sha,
                self.merge_base_sha
            ),
        }
    }
}

/// Canonical scope key: `Committed` yields
/// `ofx1:committed:{base}:{head}:{merge_base}`; every other kind yields
/// `ofx1:worktree:{ref}:{base}:{head}:{merge_base}` (empty ref if absent).
pub fn scope_key(scope: &ScopeTriple) -> String {
    scope.scope_key()
}

/// External segment id: first 24 hex chars of
/// `sha256("{scope_key} {agent_segment_id}")`.
///
/// The agent segment id is hashed (not an external id).
pub fn segment_external_id(scope_key: &str, agent_segment_id: &str) -> String {
    let full = openfox_core::ids::sha256_hex(format!("{scope_key} {agent_segment_id}").as_bytes());
    full[..24].to_owned()
}

/// External key-change id: first 24 hex chars of
/// `sha256("{scope_key} {agent_segment_id} {content} {line_refs_json}")`.
pub fn key_change_external_id(
    scope_key: &str,
    agent_segment_id: &str,
    content: &str,
    line_refs_json: &str,
) -> String {
    let full = openfox_core::ids::sha256_hex(
        format!("{scope_key} {agent_segment_id} {content} {line_refs_json}").as_bytes(),
    );
    full[..24].to_owned()
}

/// One stored run (excluding its segments).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunRecord {
    /// Scope the run was generated for.
    pub scope: ScopeTriple,
    /// Repository root the diff was taken from, as supplied by the caller.
    pub repo_root: String,
    /// Generation timestamp (RFC 3339 string, as supplied by the caller).
    pub generated_at: String,
    /// Serialized prologue JSON, if any.
    pub prologue_json: Option<String>,
    /// Serialized findings JSON.
    pub findings_json: String,
    /// Serialized files-inventory JSON.
    pub files_json: String,
    /// SHA-256 of the patch the run was generated from.
    pub patch_sha256: String,
    /// Serialized full Review IR the run was generated from (post-sanitize),
    /// so serve/export can rebuild the document without the other columns.
    #[serde(default)]
    pub review_json: String,
}

/// One stored key change within a segment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyChangeRecord {
    /// External id (see [`key_change_external_id`]).
    pub external_id: String,
    /// Key-change text.
    pub content: String,
    /// Serialized line refs JSON (camelCase keys).
    pub line_refs_json: String,
}

/// One stored segment within a run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SegmentRecord {
    /// External id (see [`segment_external_id`]).
    pub external_id: String,
    /// Zero-based position of the segment in the run.
    pub segment_index: u32,
    /// Segment title.
    pub title: String,
    /// Segment summary.
    pub summary: String,
    /// Repository-relative paths the segment touches.
    pub file_paths: Vec<String>,
    /// Serialized hunk refs JSON.
    pub hunk_refs_json: String,
    /// Key changes, in stored order.
    pub key_changes: Vec<KeyChangeRecord>,
    /// Risk level, if the review assigned one.
    pub risk_level: Option<String>,
    /// Risk reasons.
    pub risk_reasons: Vec<String>,
    /// "Clearance note", if any.
    pub clearance_note: Option<String>,
    /// Added lines.
    pub additions: u64,
    /// Deleted lines.
    pub deletions: u64,
}

/// User view state for one run. Empty by default; setting an empty
/// `ViewerState` clears any previously stored state for the run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ViewerState {
    /// External ids of key changes the user has checked.
    pub checked_key_change_ids: Vec<String>,
    /// External ids of segments the user has viewed.
    pub viewed_segment_ids: Vec<String>,
    /// File paths the user has viewed.
    pub viewed_file_paths: Vec<String>,
}

/// A run together with its segments (in `segment_index` order, each
/// segment's key changes in stored order).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredRun {
    /// The run record.
    pub run: RunRecord,
    /// Its segments.
    pub segments: Vec<SegmentRecord>,
}

const SCHEMA: &str = "\
CREATE TABLE IF NOT EXISTS runs(\
scope_key TEXT PRIMARY KEY, \
scope_kind TEXT NOT NULL, \
working_tree_ref TEXT, \
base_sha TEXT NOT NULL, \
head_sha TEXT NOT NULL, \
merge_base_sha TEXT NOT NULL, \
repo_root TEXT NOT NULL, \
generated_at TEXT NOT NULL, \
prologue_json TEXT, \
findings_json TEXT NOT NULL DEFAULT '[]', \
files_json TEXT NOT NULL DEFAULT '[]', \
patch_sha256 TEXT NOT NULL DEFAULT '', \
review_json TEXT NOT NULL DEFAULT '', \
ir_v4_json TEXT);\
CREATE TABLE IF NOT EXISTS segments(\
run_scope_key TEXT NOT NULL REFERENCES runs(scope_key) ON DELETE CASCADE, \
segment_index INTEGER NOT NULL, \
external_id TEXT NOT NULL, \
title TEXT NOT NULL, \
summary TEXT NOT NULL, \
file_paths_json TEXT NOT NULL, \
hunk_refs_json TEXT NOT NULL, \
risk_level TEXT, \
risk_reasons_json TEXT NOT NULL, \
clearance_note TEXT, \
additions INTEGER NOT NULL, \
deletions INTEGER NOT NULL, \
PRIMARY KEY(run_scope_key, segment_index), \
UNIQUE(run_scope_key, external_id));\
CREATE TABLE IF NOT EXISTS key_changes(\
run_scope_key TEXT NOT NULL, \
segment_external_id TEXT NOT NULL, \
kc_index INTEGER NOT NULL, \
external_id TEXT NOT NULL, \
content TEXT NOT NULL, \
line_refs_json TEXT NOT NULL, \
PRIMARY KEY(run_scope_key, segment_external_id, kc_index), \
FOREIGN KEY(run_scope_key, segment_external_id) \
REFERENCES segments(run_scope_key, external_id) ON DELETE CASCADE);\
CREATE TABLE IF NOT EXISTS viewer_state(\
run_scope_key TEXT PRIMARY KEY REFERENCES runs(scope_key) ON DELETE CASCADE, \
checked_key_change_ids_json TEXT NOT NULL DEFAULT '[]', \
viewed_segment_ids_json TEXT NOT NULL DEFAULT '[]', \
viewed_file_paths_json TEXT NOT NULL DEFAULT '[]');\
";

/// Whether `table` already has `column` (`PRAGMA table_info` as a
/// table-valued function). Additive migrations run only when absent.
fn column_exists(conn: &Connection, table: &str, column: &str) -> Result<bool, StoreError> {
    let found = conn
        .query_row(
            "SELECT 1 FROM pragma_table_info(?1) WHERE name = ?2",
            params![table, column],
            |_| Ok(()),
        )
        .optional()?;
    Ok(found.is_some())
}

/// SQLite-backed store. Holds only the database path.
#[derive(Debug, Clone)]
pub struct Store {
    path: PathBuf,
}

impl Store {
    /// Open (creating parent directories and schema if needed) the store
    /// at `path`. Sets `PRAGMA user_version=1` and `PRAGMA foreign_keys=ON`.
    pub fn open(path: &Path) -> Result<Store, StoreError> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent)?;
        }
        let store = Store {
            path: path.to_path_buf(),
        };
        let conn = store.conn()?;
        conn.execute_batch(SCHEMA)?;
        // `CREATE TABLE IF NOT EXISTS` never alters an existing table:
        // databases created before v4 get the additive nullable column
        // here. No writer targets it yet — it is reserved for the v4
        // Review IR payload and stays NULL until then.
        if !column_exists(&conn, "runs", "ir_v4_json")? {
            conn.execute_batch("ALTER TABLE runs ADD COLUMN ir_v4_json TEXT;")?;
        }
        conn.execute_batch("PRAGMA user_version = 1; PRAGMA foreign_keys = ON;")?;
        Ok(store)
    }

    fn conn(&self) -> Result<Connection, StoreError> {
        let conn = Connection::open(&self.path)?;
        conn.execute_batch("PRAGMA foreign_keys = ON;")?;
        Ok(conn)
    }

    /// Insert (or replace) a run and its segments in a single transaction.
    ///
    /// Any existing run with the same scope key is deleted first (children
    /// cascade), so re-showing the same scope is idempotent. Returns the
    /// scope key.
    pub fn insert_run(
        &self,
        run: &RunRecord,
        segments: &[SegmentRecord],
    ) -> Result<String, StoreError> {
        let key = run.scope.scope_key();
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM runs WHERE scope_key = ?1", params![key])?;
        tx.execute(
            "INSERT INTO runs (scope_key, scope_kind, working_tree_ref, base_sha, \
             head_sha, merge_base_sha, repo_root, generated_at, prologue_json, \
             findings_json, files_json, patch_sha256, review_json) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                key,
                run.scope.kind.as_str(),
                run.scope.working_tree_ref,
                run.scope.base_sha,
                run.scope.head_sha,
                run.scope.merge_base_sha,
                run.repo_root,
                run.generated_at,
                run.prologue_json,
                run.findings_json,
                run.files_json,
                run.patch_sha256,
                run.review_json,
            ],
        )?;
        for segment in segments {
            tx.execute(
                "INSERT INTO segments (run_scope_key, segment_index, external_id, title, \
                 summary, file_paths_json, hunk_refs_json, risk_level, risk_reasons_json, \
                 clearance_note, additions, deletions) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    key,
                    i64::from(segment.segment_index),
                    segment.external_id,
                    segment.title,
                    segment.summary,
                    serde_json::to_string(&segment.file_paths)?,
                    segment.hunk_refs_json,
                    segment.risk_level,
                    serde_json::to_string(&segment.risk_reasons)?,
                    segment.clearance_note,
                    i64::try_from(segment.additions).map_err(|_| StoreError::Conversion(
                        format!("additions {} exceeds i64", segment.additions)
                    ))?,
                    i64::try_from(segment.deletions).map_err(|_| StoreError::Conversion(
                        format!("deletions {} exceeds i64", segment.deletions)
                    ))?,
                ],
            )?;
            for (kc_index, kc) in segment.key_changes.iter().enumerate() {
                tx.execute(
                    "INSERT INTO key_changes (run_scope_key, segment_external_id, kc_index, \
                     external_id, content, line_refs_json) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        key,
                        segment.external_id,
                        i64::try_from(kc_index).map_err(|_| StoreError::Conversion(format!(
                            "key-change index {kc_index} exceeds i64"
                        )))?,
                        kc.external_id,
                        kc.content,
                        kc.line_refs_json,
                    ],
                )?;
            }
        }
        tx.commit()?;
        Ok(key)
    }

    /// Fetch a run by scope key, or `Ok(None)` if absent. Segments are
    /// ordered by `segment_index` ascending and key changes by their
    /// stored index ascending.
    pub fn get_run(&self, scope_key: &str) -> Result<Option<StoredRun>, StoreError> {
        let conn = self.conn()?;
        let row = conn
            .query_row(
                "SELECT scope_kind, working_tree_ref, base_sha, head_sha, merge_base_sha, \
                 repo_root, generated_at, prologue_json, findings_json, files_json, \
                 patch_sha256, review_json FROM runs WHERE scope_key = ?1",
                params![scope_key],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, Option<String>>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, String>(3)?,
                        row.get::<_, String>(4)?,
                        row.get::<_, String>(5)?,
                        row.get::<_, String>(6)?,
                        row.get::<_, Option<String>>(7)?,
                        row.get::<_, String>(8)?,
                        row.get::<_, String>(9)?,
                        row.get::<_, String>(10)?,
                        row.get::<_, String>(11)?,
                    ))
                },
            )
            .optional()?;
        let Some((
            kind_str,
            working_tree_ref,
            base_sha,
            head_sha,
            merge_base_sha,
            repo_root,
            generated_at,
            prologue_json,
            findings_json,
            files_json,
            patch_sha256,
            review_json,
        )) = row
        else {
            return Ok(None);
        };
        let run = RunRecord {
            scope: ScopeTriple {
                kind: ScopeKind::from_db_str(&kind_str)?,
                working_tree_ref,
                base_sha,
                head_sha,
                merge_base_sha,
            },
            repo_root,
            generated_at,
            prologue_json,
            findings_json,
            files_json,
            patch_sha256,
            review_json,
        };

        let raw_segments = {
            let mut stmt = conn.prepare(
                "SELECT segment_index, external_id, title, summary, file_paths_json, \
                 hunk_refs_json, risk_level, risk_reasons_json, clearance_note, additions, \
                 deletions FROM segments WHERE run_scope_key = ?1 \
                 ORDER BY segment_index ASC",
            )?;
            let mapped = stmt.query_map(params![scope_key], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, Option<String>>(8)?,
                    row.get::<_, i64>(9)?,
                    row.get::<_, i64>(10)?,
                ))
            })?;
            let mut collected = Vec::new();
            for item in mapped {
                collected.push(item?);
            }
            collected
        };

        let mut segments = Vec::with_capacity(raw_segments.len());
        for (
            segment_index,
            external_id,
            title,
            summary,
            file_paths_json,
            hunk_refs_json,
            risk_level,
            risk_reasons_json,
            clearance_note,
            additions,
            deletions,
        ) in raw_segments
        {
            segments.push(SegmentRecord {
                external_id: external_id.clone(),
                segment_index: u32::try_from(segment_index).map_err(|_| {
                    StoreError::Conversion(format!("segment_index {segment_index} negative"))
                })?,
                title,
                summary,
                file_paths: serde_json::from_str(&file_paths_json)?,
                hunk_refs_json,
                key_changes: fetch_key_changes(&conn, scope_key, &external_id)?,
                risk_level,
                risk_reasons: serde_json::from_str(&risk_reasons_json)?,
                clearance_note,
                additions: u64::try_from(additions).map_err(|_| {
                    StoreError::Conversion(format!("additions {additions} negative"))
                })?,
                deletions: u64::try_from(deletions).map_err(|_| {
                    StoreError::Conversion(format!("deletions {deletions} negative"))
                })?,
            });
        }
        Ok(Some(StoredRun { run, segments }))
    }

    /// All stored scope keys, in ascending order.
    pub fn list_scope_keys(&self) -> Result<Vec<String>, StoreError> {
        let conn = self.conn()?;
        let mut stmt = conn.prepare("SELECT scope_key FROM runs ORDER BY scope_key ASC")?;
        let mapped = stmt.query_map([], |row| row.get::<_, String>(0))?;
        let mut keys = Vec::new();
        for item in mapped {
            keys.push(item?);
        }
        Ok(keys)
    }

    /// View state for a run. Returns [`StoreError::NotFound`] if the run is
    /// absent; a present run with no stored view state yields the empty
    /// default.
    pub fn get_viewer_state(&self, scope_key: &str) -> Result<ViewerState, StoreError> {
        let conn = self.conn()?;
        ensure_run_exists(&conn, scope_key)?;
        let row = conn
            .query_row(
                "SELECT checked_key_change_ids_json, viewed_segment_ids_json, \
                 viewed_file_paths_json FROM viewer_state WHERE run_scope_key = ?1",
                params![scope_key],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                },
            )
            .optional()?;
        let Some((checked, viewed_segments, viewed_files)) = row else {
            return Ok(ViewerState::default());
        };
        Ok(ViewerState {
            checked_key_change_ids: serde_json::from_str(&checked)?,
            viewed_segment_ids: serde_json::from_str(&viewed_segments)?,
            viewed_file_paths: serde_json::from_str(&viewed_files)?,
        })
    }

    /// Upsert the view state for a run. Setting the empty default clears
    /// stored state. Returns [`StoreError::NotFound`] if the run is absent.
    pub fn set_viewer_state(
        &self,
        scope_key: &str,
        viewer_state: &ViewerState,
    ) -> Result<(), StoreError> {
        let conn = self.conn()?;
        ensure_run_exists(&conn, scope_key)?;
        conn.execute(
            "INSERT INTO viewer_state (run_scope_key, checked_key_change_ids_json, \
             viewed_segment_ids_json, viewed_file_paths_json) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT(run_scope_key) DO UPDATE SET \
             checked_key_change_ids_json = excluded.checked_key_change_ids_json, \
             viewed_segment_ids_json = excluded.viewed_segment_ids_json, \
             viewed_file_paths_json = excluded.viewed_file_paths_json",
            params![
                scope_key,
                serde_json::to_string(&viewer_state.checked_key_change_ids)?,
                serde_json::to_string(&viewer_state.viewed_segment_ids)?,
                serde_json::to_string(&viewer_state.viewed_file_paths)?,
            ],
        )?;
        Ok(())
    }
}

fn ensure_run_exists(conn: &Connection, scope_key: &str) -> Result<(), StoreError> {
    let exists = conn
        .query_row(
            "SELECT 1 FROM runs WHERE scope_key = ?1",
            params![scope_key],
            |row| row.get::<_, i64>(0),
        )
        .optional()?;
    if exists.is_none() {
        return Err(StoreError::NotFound {
            scope_key: scope_key.to_owned(),
        });
    }
    Ok(())
}

fn fetch_key_changes(
    conn: &Connection,
    scope_key: &str,
    segment_external_id: &str,
) -> Result<Vec<KeyChangeRecord>, StoreError> {
    let mut stmt = conn.prepare(
        "SELECT external_id, content, line_refs_json FROM key_changes \
         WHERE run_scope_key = ?1 AND segment_external_id = ?2 ORDER BY kc_index ASC",
    )?;
    let mapped = stmt.query_map(params![scope_key, segment_external_id], |row| {
        Ok(KeyChangeRecord {
            external_id: row.get(0)?,
            content: row.get(1)?,
            line_refs_json: row.get(2)?,
        })
    })?;
    let mut changes = Vec::new();
    for item in mapped {
        changes.push(item?);
    }
    Ok(changes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_db_path() -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        std::env::temp_dir().join(format!(
            "openfox-store-test-{}-{}.sqlite",
            std::process::id(),
            n
        ))
    }

    fn cleanup(path: &Path) {
        let _ = std::fs::remove_file(path);
        let _ = std::fs::remove_file(format!("{}-wal", path.display()));
        let _ = std::fs::remove_file(format!("{}-shm", path.display()));
        let _ = std::fs::remove_file(format!("{}-journal", path.display()));
    }

    fn committed_scope() -> ScopeTriple {
        ScopeTriple {
            kind: ScopeKind::Committed,
            working_tree_ref: None,
            base_sha: "aaa".to_owned(),
            head_sha: "bbb".to_owned(),
            merge_base_sha: "mmm".to_owned(),
        }
    }

    fn sample_run(scope: ScopeTriple) -> RunRecord {
        RunRecord {
            scope,
            repo_root: "/tmp/repo".to_owned(),
            generated_at: "2026-01-01T00:00:00Z".to_owned(),
            prologue_json: None,
            findings_json: "[]".to_owned(),
            files_json: "[]".to_owned(),
            patch_sha256: "patchsha".to_owned(),
            review_json: "{}".to_owned(),
        }
    }

    fn sample_segment(index: u32, external_id: &str) -> SegmentRecord {
        SegmentRecord {
            external_id: external_id.to_owned(),
            segment_index: index,
            title: format!("Segment {index}"),
            summary: "summary".to_owned(),
            file_paths: vec!["a.rs".to_owned()],
            hunk_refs_json: "[]".to_owned(),
            key_changes: vec![
                KeyChangeRecord {
                    external_id: format!("kc-{index}-0"),
                    content: "first".to_owned(),
                    line_refs_json: "[]".to_owned(),
                },
                KeyChangeRecord {
                    external_id: format!("kc-{index}-1"),
                    content: "second".to_owned(),
                    line_refs_json: "[]".to_owned(),
                },
            ],
            risk_level: Some("low".to_owned()),
            risk_reasons: vec!["none".to_owned()],
            clearance_note: None,
            additions: 10,
            deletions: 3,
        }
    }

    #[test]
    fn scope_key_canonical_strings() {
        assert_eq!(scope_key(&committed_scope()), "ofx1:committed:aaa:bbb:mmm");
        assert_eq!(committed_scope().scope_key(), "ofx1:committed:aaa:bbb:mmm");

        let work = ScopeTriple {
            kind: ScopeKind::Work,
            working_tree_ref: Some("wt1".to_owned()),
            ..committed_scope()
        };
        assert_eq!(scope_key(&work), "ofx1:worktree:wt1:aaa:bbb:mmm");

        let staged = ScopeTriple {
            kind: ScopeKind::Staged,
            ..work.clone()
        };
        assert_eq!(scope_key(&staged), "ofx1:worktree:wt1:aaa:bbb:mmm");
    }

    #[test]
    fn external_id_known_vectors() {
        let scope = "ofx1:committed:aaa:bbb:mmm";
        assert_eq!(
            segment_external_id(scope, "segment-1"),
            "89911f35959d0e5754e9a9fb"
        );
        assert_eq!(
            key_change_external_id(
                scope,
                "segment-1",
                "Is x ok?",
                r#"[{"filePath":"a.rs","side":"additions","startLine":1,"endLine":2}]"#
            ),
            "ef2d30ad14a71fba89bc70de"
        );
        assert_eq!(segment_external_id(scope, "segment-1").len(), 24);
        assert_eq!(segment_external_id("", "").len(), 24);
    }

    #[test]
    fn insert_get_roundtrip_orders_segments_and_key_changes() {
        let path = temp_db_path();
        cleanup(&path);
        let store = Store::open(&path).expect("open");
        let run = sample_run(committed_scope());
        let segments = vec![sample_segment(1, "ext-1"), sample_segment(0, "ext-0")];
        let key = store.insert_run(&run, &segments).expect("insert");
        assert_eq!(key, "ofx1:committed:aaa:bbb:mmm");

        let stored = store.get_run(&key).expect("get").expect("present");
        assert_eq!(stored.run, run);
        assert_eq!(stored.segments.len(), 2);
        assert_eq!(stored.segments[0].external_id, "ext-0");
        assert_eq!(stored.segments[1].external_id, "ext-1");
        assert_eq!(stored.segments[0].segment_index, 0);
        assert_eq!(stored.segments[0].key_changes[0].content, "first");
        assert_eq!(stored.segments[0].key_changes[1].content, "second");
        assert_eq!(stored.segments[0].file_paths, vec!["a.rs".to_owned()]);
        assert_eq!(stored.segments[0].risk_level.as_deref(), Some("low"));
        assert_eq!(store.list_scope_keys().expect("list"), vec![key]);
        cleanup(&path);
    }

    #[test]
    fn idempotent_reshow_replaces_segments() {
        let path = temp_db_path();
        cleanup(&path);
        let store = Store::open(&path).expect("open");
        let run = sample_run(committed_scope());
        store
            .insert_run(
                &run,
                &[sample_segment(0, "ext-0"), sample_segment(1, "ext-1")],
            )
            .expect("insert first");
        store
            .insert_run(&run, &[sample_segment(0, "ext-0b")])
            .expect("insert second");

        let stored = store
            .get_run("ofx1:committed:aaa:bbb:mmm")
            .expect("get")
            .expect("present");
        assert_eq!(stored.segments.len(), 1);
        assert_eq!(stored.segments[0].external_id, "ext-0b");
        assert_eq!(
            store.list_scope_keys().expect("list"),
            vec!["ofx1:committed:aaa:bbb:mmm".to_owned()]
        );
        cleanup(&path);
    }

    /// v4 IR storage stays additive: `user_version` must not bump, and
    /// the new payload column exists but is nullable (NULL until a
    /// writer targets it).
    #[test]
    fn open_keeps_user_version_at_one_and_ir_v4_json_nullable() {
        let path = temp_db_path();
        cleanup(&path);
        let store = Store::open(&path).expect("open");
        let conn = store.conn().expect("conn");
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("pragma read");
        assert_eq!(version, 1, "v4 storage is additive, not a schema bump");
        assert!(
            column_exists(&conn, "runs", "ir_v4_json").expect("column probe"),
            "fresh databases carry ir_v4_json"
        );
        let not_null: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('runs') \
                 WHERE name = 'ir_v4_json' AND \"notnull\" = 1",
                [],
                |row| row.get(0),
            )
            .expect("nullability probe");
        assert_eq!(not_null, 0, "ir_v4_json must be nullable");
        drop(conn);

        // An insert that never mentions the column still succeeds: the
        // payload stays NULL by default.
        let key = store
            .insert_run(&sample_run(committed_scope()), &[])
            .expect("insert without ir_v4_json");
        assert_eq!(key, "ofx1:committed:aaa:bbb:mmm");
        cleanup(&path);
    }

    /// A database created before v4 (runs table without `ir_v4_json`,
    /// `user_version = 1`) must reopen read-write and gain the column
    /// through the additive migration in [`Store::open`].
    #[test]
    fn pre_v4_database_reopens_read_write_and_gains_ir_v4_json() {
        let path = temp_db_path();
        cleanup(&path);
        {
            let conn = Connection::open(&path).expect("legacy create");
            conn.execute_batch(
                "PRAGMA user_version = 1;\
                 CREATE TABLE runs(\
                 scope_key TEXT PRIMARY KEY, \
                 scope_kind TEXT NOT NULL, \
                 working_tree_ref TEXT, \
                 base_sha TEXT NOT NULL, \
                 head_sha TEXT NOT NULL, \
                 merge_base_sha TEXT NOT NULL, \
                 repo_root TEXT NOT NULL, \
                 generated_at TEXT NOT NULL, \
                 prologue_json TEXT, \
                 findings_json TEXT NOT NULL DEFAULT '[]', \
                 files_json TEXT NOT NULL DEFAULT '[]', \
                 patch_sha256 TEXT NOT NULL DEFAULT '', \
                 review_json TEXT NOT NULL DEFAULT '');",
            )
            .expect("legacy schema");
        }

        let store = Store::open(&path).expect("reopen pre-v4 database");
        let conn = store.conn().expect("conn");
        let version: i64 = conn
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .expect("pragma read");
        assert_eq!(version, 1, "reopening must not bump user_version");
        assert!(
            column_exists(&conn, "runs", "ir_v4_json").expect("column probe"),
            "additive migration added ir_v4_json"
        );
        drop(conn);

        // Read-write after migration: a full insert/get round trip.
        let key = store
            .insert_run(
                &sample_run(committed_scope()),
                &[sample_segment(0, "ext-0")],
            )
            .expect("insert after migration");
        let stored = store.get_run(&key).expect("get").expect("present");
        assert_eq!(stored.segments.len(), 1);
        cleanup(&path);
    }

    #[test]
    fn get_run_missing_is_none_and_viewer_state_not_found() {
        let path = temp_db_path();
        cleanup(&path);
        let store = Store::open(&path).expect("open");
        assert!(store.get_run("committed:no:no:no").expect("get").is_none());
        let err = store
            .get_viewer_state("committed:no:no:no")
            .expect_err("missing run must error");
        assert!(matches!(err, StoreError::NotFound { .. }));
        cleanup(&path);
    }

    #[test]
    fn viewer_state_upsert_and_clear() {
        let path = temp_db_path();
        cleanup(&path);
        let store = Store::open(&path).expect("open");
        let run = sample_run(committed_scope());
        let key = store
            .insert_run(&run, &[sample_segment(0, "ext-0")])
            .expect("insert");

        assert_eq!(
            store.get_viewer_state(&key).expect("default"),
            ViewerState::default()
        );

        let state = ViewerState {
            checked_key_change_ids: vec!["kc-0".to_owned()],
            viewed_segment_ids: vec!["ext-0".to_owned()],
            viewed_file_paths: vec!["a.rs".to_owned()],
        };
        store.set_viewer_state(&key, &state).expect("set");
        assert_eq!(store.get_viewer_state(&key).expect("get"), state);

        let updated = ViewerState {
            checked_key_change_ids: vec!["kc-1".to_owned()],
            ..ViewerState::default()
        };
        store.set_viewer_state(&key, &updated).expect("upsert");
        assert_eq!(store.get_viewer_state(&key).expect("get"), updated);

        store
            .set_viewer_state(&key, &ViewerState::default())
            .expect("clear");
        assert_eq!(
            store.get_viewer_state(&key).expect("get"),
            ViewerState::default()
        );
        cleanup(&path);
    }
}
