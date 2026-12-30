use openfox_graph::{
    AnalyzerMode, ConfidenceLevel, EdgeType, ExportMode, KGEdge, KGNode, KnowledgeGraph,
    KnowledgeGraphMetadata, NodeType, apply_export_tier, assert_graph_integrity,
    collapse_reexport_chains, deduplicate_symbol_nodes, edge_dedup_key, generate_node_id,
    merge_knowledge_graphs, sanitize_route_key, validate_graph_integrity,
};
use serde_json::Value;
use std::fs;
use std::path::PathBuf;

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden")
}

fn read_golden(name: &str) -> Value {
    let path = golden_dir().join(name);
    let raw = fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&raw).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

fn normalize_graph_json(mut v: Value) -> Value {
    // "byte-equal modulo created_at": strip created_at from metadata.
    if let Some(meta) = v.get_mut("metadata")
        && let Some(obj) = meta.as_object_mut()
    {
        obj.remove("created_at");
    }
    v
}

fn graph_to_normalized_value(g: &KnowledgeGraph) -> Value {
    let v = serde_json::to_value(g).expect("serialize graph");
    normalize_graph_json(v)
}

fn node(id: &str, label: &str, nt: NodeType, file: &str, score: f64) -> KGNode {
    KGNode {
        id: id.to_owned(),
        label: label.to_owned(),
        node_type: nt,
        source_file: file.to_owned(),
        source_location: None,
        source_end_line: None,
        confidence_score: score,
        properties: None,
    }
}

fn edge(source: &str, target: &str, rel: EdgeType) -> KGEdge {
    KGEdge {
        source: source.to_owned(),
        target: target.to_owned(),
        relation: rel,
        confidence: ConfidenceLevel::Extracted,
        confidence_score: 1.0,
        weight: None,
        source_file: None,
        source_location: None,
        properties: None,
    }
}

fn meta(
    source_path: &str,
    nodes: usize,
    edges: usize,
    mode: Option<AnalyzerMode>,
) -> KnowledgeGraphMetadata {
    KnowledgeGraphMetadata {
        created_at: String::new(),
        source_path: source_path.to_owned(),
        node_count: nodes,
        edge_count: edges,
        analyzer_mode: mode,
        export_mode: None,
        status: None,
    }
}

#[test]
fn merge_last_wins_and_dedupes_edges_golden() {
    let a = KnowledgeGraph {
        nodes: vec![node("File:a.ts", "a.ts", NodeType::File, "a.ts", 1.0)],
        edges: vec![edge("File:a.ts", "Function:a.ts__f", EdgeType::Contains)],
        metadata: KnowledgeGraphMetadata {
            created_at: "2026-01-01T00:00:00.000Z".to_owned(),
            source_path: ".".to_owned(),
            node_count: 1,
            edge_count: 1,
            analyzer_mode: Some(AnalyzerMode::Full),
            export_mode: None,
            status: None,
        },
    };
    let b = KnowledgeGraph {
        nodes: vec![
            // last-wins value for same id
            node("File:a.ts", "a.ts v2", NodeType::File, "a.ts", 0.8),
            KGNode {
                source_location: Some("L10".to_owned()),
                source_end_line: Some(20),
                ..node("Function:a.ts__f", "f", NodeType::Function, "a.ts", 1.0)
            },
        ],
        edges: vec![
            // duplicate edge (same source/target/relation) -> deduped
            edge("File:a.ts", "Function:a.ts__f", EdgeType::Contains),
            edge("File:a.ts", "File:b.ts", EdgeType::Imports),
        ],
        metadata: meta(".", 2, 2, Some(AnalyzerMode::Full)),
    };

    let merged = merge_knowledge_graphs(&[a, b], "").expect("merge");
    let actual = graph_to_normalized_value(&merged);
    let expected = read_golden("merge_last_wins_dedupe_edges.json");
    assert_eq!(actual, expected, "merge golden mismatch");
    // explicit semantic checks
    assert_eq!(merged.nodes[0].label, "a.ts v2");
    assert_eq!(merged.nodes[0].confidence_score, 0.8);
    assert_eq!(merged.edges.len(), 2);
}

#[test]
fn merge_requires_at_least_one_graph() {
    let err = merge_knowledge_graphs(&[], "").unwrap_err();
    assert!(err.to_string().contains("at least one graph"));
}

#[test]
fn edge_dedup_key_is_source_target_relation() {
    let e = edge("A", "B", EdgeType::Calls);
    assert_eq!(edge_dedup_key(&e), "A::B::CALLS");
}

#[test]
fn dedupe_symbol_nodes_golden() {
    // Two same-label Property nodes across files -> keep lexicographically smallest id.
    let graph = KnowledgeGraph {
        nodes: vec![
            node("Property:a.js__id", "id", NodeType::Property, "a.js", 1.0),
            node("Property:b.js__id", "id", NodeType::Property, "b.js", 1.0),
            node("File:a.js", "a.js", NodeType::File, "a.js", 1.0),
        ],
        edges: vec![edge("File:a.js", "Property:b.js__id", EdgeType::Defines)],
        metadata: meta(".", 3, 1, None),
    };
    let out = deduplicate_symbol_nodes(&graph);
    let actual = graph_to_normalized_value(&out);
    let expected = read_golden("dedupe_symbol_nodes.json");
    assert_eq!(actual, expected, "dedupe symbol golden mismatch");
    assert_eq!(out.nodes.len(), 2);
    assert_eq!(out.edges[0].target, "Property:a.js__id");
}

#[test]
fn dedupe_reexport_chain_golden() {
    // A(entry) -> B(mid reexport) -> C(real), B is pass-through Const same label as C.
    let graph = KnowledgeGraph {
        nodes: vec![
            node(
                "Const:entry.ts__foo",
                "foo",
                NodeType::Const,
                "entry.ts",
                1.0,
            ),
            node("Const:mid.ts__foo", "foo", NodeType::Const, "mid.ts", 1.0),
            node("Const:real.ts__foo", "foo", NodeType::Const, "real.ts", 1.0),
        ],
        edges: vec![
            edge(
                "Const:entry.ts__foo",
                "Const:mid.ts__foo",
                EdgeType::References,
            ),
            edge(
                "Const:mid.ts__foo",
                "Const:real.ts__foo",
                EdgeType::References,
            ),
        ],
        metadata: meta(".", 3, 2, None),
    };
    let collapsed = collapse_reexport_chains(&graph);
    let actual = graph_to_normalized_value(&collapsed);
    let expected = read_golden("dedupe_reexport_chain.json");
    assert_eq!(actual, expected, "reexport chain golden mismatch");
    assert_eq!(collapsed.nodes.len(), 2);
    assert_eq!(collapsed.edges.len(), 1);
    assert_eq!(collapsed.edges[0].source, "Const:entry.ts__foo");
    assert_eq!(collapsed.edges[0].target, "Const:real.ts__foo");
}

#[test]
fn integrity_hard_duplicate_and_illegal_id() {
    let g = KnowledgeGraph {
        nodes: vec![
            node("Function:a.ts__f", "f", NodeType::Function, "a.ts", 1.0),
            node("Function:a.ts__f", "f", NodeType::Function, "a.ts", 1.0),
            node("File:a.ts", "a.ts", NodeType::File, "a.ts", 1.0),
        ],
        edges: vec![edge("File:a.ts", "Function:a.ts__f", EdgeType::Contains)],
        metadata: meta(".", 3, 1, None),
    };
    let report = validate_graph_integrity(&g);
    assert_eq!(report.duplicate_node_ids, vec!["Function:a.ts__f"]);
    let err = assert_graph_integrity(&g).unwrap_err();
    assert!(err.to_string().contains("duplicate node id"));

    let bad = KnowledgeGraph {
        nodes: vec![node(
            "Function:a.ts::f",
            "f",
            NodeType::Function,
            "a.ts",
            1.0,
        )],
        edges: vec![],
        metadata: meta(".", 1, 0, None),
    };
    let err2 = assert_graph_integrity(&bad).unwrap_err();
    assert!(err2.to_string().contains("illegal '::'"));
}

#[test]
fn integrity_soft_dangling_golden() {
    // CALLS target missing => tolerated (no entry in dangling_calls_references).
    // REFERENCES source missing => reported as dangling_calls_references.
    // CONTAINS missing target => dangling_other.
    let g = KnowledgeGraph {
        nodes: vec![
            node("File:a.ts", "a.ts", NodeType::File, "a.ts", 1.0),
            node(
                "Function:a.ts__walker",
                "walker",
                NodeType::Function,
                "a.ts",
                1.0,
            ),
        ],
        edges: vec![
            edge(
                "Function:a.ts__walker",
                "Function:gone.ts__callee",
                EdgeType::Calls,
            ),
            edge(
                "Function:gone.ts__caller",
                "Function:a.ts__walker",
                EdgeType::References,
            ),
            edge("File:a.ts", "Function:gone.ts__x", EdgeType::Contains),
        ],
        metadata: meta(".", 2, 3, None),
    };
    let report = validate_graph_integrity(&g);
    let actual = report_to_json(&report);
    let expected = read_golden("integrity_dangling_report.json");
    assert_eq!(actual, expected, "integrity golden mismatch");
    // soft dangling must NOT fail hard gate
    assert!(assert_graph_integrity(&g).is_ok());
}

fn report_to_json(r: &openfox_graph::GraphIntegrityReport) -> Value {
    serde_json::json!({
        "duplicate_node_ids": r.duplicate_node_ids,
        "illegal_node_ids": r.illegal_node_ids,
        "dangling_calls_references": r.dangling_calls_references.iter().map(|d| serde_json::json!({
            "edge": d.edge,
            "missing": d.missing,
        })).collect::<Vec<_>>(),
        "dangling_other": r.dangling_other.iter().map(|d| serde_json::json!({
            "edge": d.edge,
            "missing": d.missing,
        })).collect::<Vec<_>>(),
    })
}

#[test]
fn export_tiers_golden() {
    let g = KnowledgeGraph {
        nodes: vec![
            node("File:a.ts", "a", NodeType::File, "a.ts", 1.0),
            node("Function:a.ts__f", "f", NodeType::Function, "a.ts", 1.0),
        ],
        edges: vec![
            KGEdge {
                source_file: Some("a.ts".to_owned()),
                ..edge("Function:a.ts__f", "File:a.ts", EdgeType::Calls)
            },
            KGEdge {
                source_file: Some("a.ts".to_owned()),
                ..edge("Function:a.ts__f", "File:a.ts", EdgeType::RelatedTo)
            },
            KGEdge {
                source_file: Some("a.ts".to_owned()),
                ..edge("Function:a.ts__f", "File:a.ts", EdgeType::Imports)
            },
        ],
        metadata: meta(".", 2, 3, None),
    };

    let compact = apply_export_tier(&g, ExportMode::Compact);
    let balanced = apply_export_tier(&g, ExportMode::Balanced);
    let full = apply_export_tier(&g, ExportMode::Full);

    assert_eq!(
        graph_to_normalized_value(&compact),
        read_golden("export_tier_compact.json")
    );
    assert_eq!(
        graph_to_normalized_value(&balanced),
        read_golden("export_tier_balanced.json")
    );
    assert_eq!(
        graph_to_normalized_value(&full),
        read_golden("export_tier_full.json")
    );

    // semantic checks
    assert!(!compact.edges.iter().any(|e| e.relation == EdgeType::Calls));
    assert!(balanced.edges.iter().any(|e| e.relation == EdgeType::Calls));
    assert!(
        !balanced
            .edges
            .iter()
            .any(|e| e.relation == EdgeType::RelatedTo)
    );
    assert_eq!(full.edges.len(), g.edges.len());
}

#[test]
fn node_id_generation_matches_knowgrapher() {
    assert_eq!(
        generate_node_id(NodeType::Function, "myFunc", "src/a.ts", None),
        "Function:src/a.ts__myFunc"
    );
    assert_eq!(
        generate_node_id(NodeType::Class, "My-Class.v2", "lib/mod.ts", None),
        "Class:lib/mod.ts__My_Class_v2"
    );
    assert_eq!(
        generate_node_id(NodeType::Method, "veryLongMethodName", "f.ts", Some(8)),
        "Method:f.ts__veryLong"
    );
    // TS: "/api/users/:id" -> "_api_users__id" -> collapse -> "_api_users_id" -> "GET_" + path
    assert_eq!(
        sanitize_route_key("get", "/api/users/:id"),
        "GET__api_users_id"
    );
}
