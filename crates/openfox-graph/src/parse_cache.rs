use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::types::{KGEdge, KGNode};

/// Bump when the shape of FileExtraction changes so stale entries are ignored.
pub const PARSE_CACHE_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileExtraction {
    pub nodes: Vec<KGNode>,
    pub edges: Vec<KGEdge>,
    #[serde(default)]
    pub diagnostics: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CacheEntry {
    schema_version: u32,
    content_hash: String,
    extraction: FileExtraction,
}

/// Hex SHA-256 of content bytes. This is the ONLY cache key component.
pub fn content_hash(content: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"openfox-graph-parse-cache-v");
    hasher.update(PARSE_CACHE_SCHEMA_VERSION.to_string().as_bytes());
    hasher.update(b":");
    hasher.update(content);
    let out = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in out {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

/// `.openfox/graph-cache/<hash>.json` under `root`.
pub fn cache_path(root: &Path, hash: &str) -> PathBuf {
    root.join(".openfox")
        .join("graph-cache")
        .join(format!("{hash}.json"))
}

/// Read a cached extraction by content hash. Corrupted/missing/mismatched => None (never panic).
pub fn read_cached(root: &Path, hash: &str) -> Option<FileExtraction> {
    let path = cache_path(root, hash);
    let data = fs::read(&path).ok()?;
    let entry: CacheEntry = serde_json::from_slice(&data).ok()?;
    if entry.schema_version != PARSE_CACHE_SCHEMA_VERSION {
        return None;
    }
    if entry.content_hash != hash {
        return None;
    }
    Some(entry.extraction)
}

/// Write extraction to content-addressed cache. Creates directories as needed.
pub fn write_cached(root: &Path, hash: &str, extraction: &FileExtraction) -> io::Result<()> {
    let path = cache_path(root, hash);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let entry = CacheEntry {
        schema_version: PARSE_CACHE_SCHEMA_VERSION,
        content_hash: hash.to_owned(),
        extraction: extraction.clone(),
    };
    let data = serde_json::to_vec(&entry).map_err(io::Error::other)?;
    // Atomic-ish: write temp then rename.
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, data)?;
    fs::rename(tmp, path)?;
    Ok(())
}

/// Load from cache or compute. `compute` is called only on miss.
/// Broken cache entries are ignored and recomputed.
pub fn get_or_extract<F>(root: &Path, content: &[u8], compute: F) -> (FileExtraction, String, bool)
where
    F: FnOnce() -> FileExtraction,
{
    let hash = content_hash(content);
    if let Some(cached) = read_cached(root, &hash) {
        return (cached, hash, true);
    }
    let result = compute();
    // Best-effort cache write; failure must not lose the extraction result.
    let _ = write_cached(root, &hash, &result);
    (result, hash, false)
}
