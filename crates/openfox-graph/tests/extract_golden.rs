use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use openfox_graph::parse_cache::{content_hash, get_or_extract};
use openfox_graph::{extract_source, resolve_calls};
use serde::{Deserialize, Serialize};

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
struct LangCounts {
    file: String,
    nodes_total: usize,
    edges_total: usize,
    symbols_by_type: BTreeMap<String, usize>,
    calls: usize,
    imports_edges: usize,
    contains_edges: usize,
    diagnostics: usize,
}

fn fixture(name: &str) -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    fs::read_to_string(&p).unwrap_or_else(|e| panic!("read {}: {e}", p.display()))
}

fn counts_for(file: &str, source: &str) -> LangCounts {
    let mut r = extract_source(file, source);
    let mut v = vec![r.clone()];
    resolve_calls(&mut v);
    r = v.remove(0);
    let mut symbols_by_type: BTreeMap<String, usize> = BTreeMap::new();
    for n in &r.nodes {
        let k = n.node_type.as_str().to_string();
        *symbols_by_type.entry(k).or_insert(0) += 1;
    }
    let calls = r
        .edges
        .iter()
        .filter(|e| e.relation.as_str() == "CALLS" || e.relation.as_str() == "REFERENCES")
        .count();
    let imports_edges = r
        .edges
        .iter()
        .filter(|e| e.relation.as_str() == "IMPORTS")
        .count();
    let contains_edges = r
        .edges
        .iter()
        .filter(|e| e.relation.as_str() == "CONTAINS")
        .count();
    LangCounts {
        file: file.to_string(),
        nodes_total: r.nodes.len(),
        edges_total: r.edges.len(),
        symbols_by_type,
        calls,
        imports_edges,
        contains_edges,
        diagnostics: r.parse_error_count(),
    }
}

fn golden_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(name)
}

fn assert_golden(name: &str, actual: &LangCounts) {
    let path = golden_path(name);
    let actual_json = serde_json::to_string_pretty(actual).unwrap() + "\n";
    if std::env::var("UPDATE_GOLDENS").ok().as_deref() == Some("1") {
        fs::write(&path, &actual_json).unwrap();
    }
    let expected: LangCounts = serde_json::from_str(&fs::read_to_string(&path).unwrap())
        .unwrap_or_else(|e| {
            panic!(
                "read golden {}: {e} (set UPDATE_GOLDENS=1 to create)",
                path.display()
            )
        });
    assert_eq!(&expected, actual, "golden mismatch for {}", path.display());
}

#[test]
fn golden_rust_counts() {
    let c = counts_for("tests/fixtures/sample.rs", &fixture("sample.rs"));
    assert_golden("extract_rust_counts.json", &c);
    assert!(c.symbols_by_type.get("Function").copied().unwrap_or(0) >= 1);
    assert!(c.imports_edges >= 2);
}

#[test]
fn golden_go_counts() {
    let c = counts_for("tests/fixtures/sample.go", &fixture("sample.go"));
    assert_golden("extract_go_counts.json", &c);
    assert!(c.symbols_by_type.get("Function").copied().unwrap_or(0) >= 1);
    assert!(c.imports_edges >= 2);
}

#[test]
fn golden_python_counts() {
    let c = counts_for("tests/fixtures/sample.py", &fixture("sample.py"));
    assert_golden("extract_python_counts.json", &c);
    assert!(c.symbols_by_type.get("Class").copied().unwrap_or(0) >= 2);
    assert!(c.symbols_by_type.get("Function").copied().unwrap_or(0) >= 1);
    assert!(c.symbols_by_type.get("Method").copied().unwrap_or(0) >= 3);
}

#[test]
fn golden_ts_counts() {
    let c = counts_for("tests/fixtures/sample.ts", &fixture("sample.ts"));
    assert_golden("extract_ts_counts.json", &c);
    assert!(c.symbols_by_type.get("Function").copied().unwrap_or(0) >= 1);
    assert!(c.symbols_by_type.get("Class").copied().unwrap_or(0) >= 1);
    assert!(c.symbols_by_type.get("Interface").copied().unwrap_or(0) >= 1);
}

#[test]
fn golden_js_counts() {
    let c = counts_for("tests/fixtures/sample.js", &fixture("sample.js"));
    assert_golden("extract_js_counts.json", &c);
    assert!(c.symbols_by_type.get("Function").copied().unwrap_or(0) >= 1);
    assert!(c.symbols_by_type.get("Class").copied().unwrap_or(0) >= 1);
}

#[test]
fn determinism_same_input_same_output() {
    let src = fixture("sample.ts");
    let a = counts_for("tests/fixtures/sample.ts", &src);
    let b = counts_for("tests/fixtures/sample.ts", &src);
    assert_eq!(a, b);
}

#[test]
fn broken_source_records_diagnostic_no_panic() {
    let broken = "fn main( { let x = ; struct {";
    let r = extract_source("broken.rs", broken);
    // must not panic; must record diagnostic
    assert!(
        r.parse_error_count() >= 1,
        "expected diagnostic, got none: nodes={} edges={}",
        r.nodes.len(),
        r.edges.len()
    );
    // partial graph may still exist; no panic is the key contract
}

#[test]
fn cache_hit_on_identical_content_different_mtime() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let content = b"fn hello() { world(); }\n";
    let mut computes = 0usize;
    let (r1, h1, hit1) = get_or_extract(root, content, || {
        computes += 1;
        openfox_graph::extract_to_file_extraction("a.rs", std::str::from_utf8(content).unwrap())
    });
    assert!(!hit1);
    assert_eq!(computes, 1);
    // simulate different mtime by touching nothing; content is same => cache hit
    let (r2, h2, hit2) = get_or_extract(root, content, || {
        computes += 1;
        openfox_graph::extract_to_file_extraction("a.rs", std::str::from_utf8(content).unwrap())
    });
    assert!(hit2, "same content must be cache hit regardless of mtime");
    assert_eq!(computes, 1);
    assert_eq!(h1, h2);
    assert_eq!(r1, r2);
}

#[test]
fn corrupted_cache_entry_recomputes_no_panic() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let content = b"fn hello() { world(); }\n";
    let hash = content_hash(content);
    let path = root
        .join(".openfox/graph-cache")
        .join(format!("{hash}.json"));
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, "{not json").unwrap();
    let mut computes = 0usize;
    let (_r, _h, hit) = get_or_extract(root, content, || {
        computes += 1;
        openfox_graph::extract_to_file_extraction("a.rs", std::str::from_utf8(content).unwrap())
    });
    assert!(!hit);
    assert_eq!(computes, 1, "corrupted cache must recompute");
}

fn counts_for_dir(dir: &Path, prefix: &str) -> LangCounts {
    let mut files: Vec<PathBuf> = Vec::new();
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        if let Ok(entries) = fs::read_dir(dir) {
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().and_then(|s| s.to_str()) == Some("rs") {
                    out.push(p);
                }
            }
        }
    }
    walk(dir, &mut files);
    files.sort();
    let mut results = Vec::new();
    for p in &files {
        let rel = p
            .strip_prefix(prefix)
            .unwrap_or(p)
            .to_string_lossy()
            .replace('\\', "/");
        let src = fs::read_to_string(p).unwrap();
        results.push(extract_source(&rel, &src));
    }
    resolve_calls(&mut results);
    let mut symbols_by_type: BTreeMap<String, usize> = BTreeMap::new();
    let mut calls = 0usize;
    let mut imports_edges = 0usize;
    let mut contains_edges = 0usize;
    let mut nodes_total = 0usize;
    let mut edges_total = 0usize;
    let mut diagnostics = 0usize;
    for r in &results {
        nodes_total += r.nodes.len();
        edges_total += r.edges.len();
        diagnostics += r.parse_error_count();
        for n in &r.nodes {
            *symbols_by_type
                .entry(n.node_type.as_str().to_string())
                .or_insert(0) += 1;
        }
        calls += r
            .edges
            .iter()
            .filter(|e| e.relation.as_str() == "CALLS" || e.relation.as_str() == "REFERENCES")
            .count();
        imports_edges += r
            .edges
            .iter()
            .filter(|e| e.relation.as_str() == "IMPORTS")
            .count();
        contains_edges += r
            .edges
            .iter()
            .filter(|e| e.relation.as_str() == "CONTAINS")
            .count();
    }
    LangCounts {
        file: dir
            .strip_prefix(prefix)
            .unwrap_or(dir)
            .to_string_lossy()
            .replace('\\', "/"),
        nodes_total,
        edges_total,
        symbols_by_type,
        calls,
        imports_edges,
        contains_edges,
        diagnostics,
    }
}

#[test]
fn golden_self_crate_counts() {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let src_dir = manifest.join("src");
    let c = counts_for_dir(&src_dir, manifest.to_str().unwrap());
    assert_golden("extract_self_crate_src_counts.json", &c);
    // sanity: we know this crate has multiple functions/modules
    assert!(c.symbols_by_type.get("Function").copied().unwrap_or(0) >= 10);
    assert!(
        c.diagnostics == 0,
        "self crate should parse cleanly: {:?}",
        c
    );
}
