use openfox_graph::impact::{
    BlastInput, BlastLevel, BlastThresholds, DEFAULT_MAX_DEPTH, EffortInput, EffortMode,
    ImpactRisk, SENSITIVE_PATH_GLOBS, assess_blast, calculate_graph_blast_radius,
    count_sensitive_hits, estimate_effort, is_sensitive_path,
};
use openfox_graph::types::{
    ConfidenceLevel, EdgeType, KGEdge, KGNode, KnowledgeGraph, KnowledgeGraphMetadata, NodeType,
};

fn node(id: &str) -> KGNode {
    KGNode {
        id: id.to_owned(),
        label: id.to_owned(),
        node_type: NodeType::Function,
        source_file: "src/lib.rs".to_owned(),
        source_location: Some("L1".to_owned()),
        source_end_line: Some(2),
        confidence_score: 1.0,
        properties: None,
    }
}
fn call(source: &str, target: &str) -> KGEdge {
    KGEdge {
        source: source.to_owned(),
        target: target.to_owned(),
        relation: EdgeType::Calls,
        confidence: ConfidenceLevel::Extracted,
        confidence_score: 1.0,
        weight: None,
        source_file: Some("src/lib.rs".to_owned()),
        source_location: Some("L1".to_owned()),
        properties: None,
    }
}
fn graph(nodes: Vec<KGNode>, edges: Vec<KGEdge>) -> KnowledgeGraph {
    KnowledgeGraph {
        metadata: KnowledgeGraphMetadata {
            created_at: String::new(),
            source_path: ".".to_owned(),
            node_count: nodes.len(),
            edge_count: edges.len(),
            analyzer_mode: None,
            export_mode: None,
            status: None,
        },
        nodes,
        edges,
    }
}

#[test]
fn golden_blast_diamond_call_graph() {
    let g = graph(
        vec![node("A"), node("B"), node("C"), node("D")],
        vec![
            call("A", "B"),
            call("A", "C"),
            call("B", "D"),
            call("C", "D"),
        ],
    );
    let br = calculate_graph_blast_radius(&g, "A", DEFAULT_MAX_DEPTH);
    assert_eq!(br.max_depth, 2);
    assert_eq!(br.risk, ImpactRisk::Medium);
    assert_eq!(br.direct, 2);
    assert_eq!(br.indirect, 1);
}

#[test]
fn golden_blast_isolated_symbol() {
    let g = graph(vec![node("X")], vec![]);
    let br = calculate_graph_blast_radius(&g, "X", DEFAULT_MAX_DEPTH);
    assert_eq!(br.max_depth, 0);
    assert_eq!(br.risk, ImpactRisk::Low);
    assert_eq!(br.nodes.len(), 1);
}

#[test]
fn golden_blast_sensitive_path_only_change() {
    // graph unavailable, but sensitive path hit bumps.
    let input = BlastInput {
        max_depth: 0,
        direct: 0,
        indirect: 0,
        transitive: 0,
        changed_files: 1,
        churn_lines: 2,
        sensitive_hits: count_sensitive_hits([".github/workflows/ci.yml"]),
        extra_risky_hits: 0,
        graph_available: false,
    };
    let a = assess_blast(&input, &BlastThresholds::default());
    assert_eq!(a.level, BlastLevel::Medium);
    assert!(a.reasons.iter().any(|r| r.contains("graph: unavailable")));
    assert!(
        a.reasons
            .iter()
            .any(|r| r.contains("sensitive_paths: 1 hit(s)"))
    );
}

#[test]
fn estimator_table_churn_blast_to_mode() {
    let base = EffortInput {
        requested: EffortMode::Auto,
        blast: BlastLevel::Small,
        churn_lines: 10,
        changed_files: 1,
        auto_churn_lines: 200,
        research_preview: false,
    };
    assert_eq!(estimate_effort(&base).unwrap().mode, EffortMode::Fast);

    let mut large = base.clone();
    large.blast = BlastLevel::Large;
    assert_eq!(estimate_effort(&large).unwrap().mode, EffortMode::Balanced);

    let mut churn = base.clone();
    churn.churn_lines = 500;
    assert_eq!(estimate_effort(&churn).unwrap().mode, EffortMode::Balanced);

    let mut deep = base.clone();
    deep.requested = EffortMode::Deep;
    assert!(estimate_effort(&deep).is_err());
    deep.research_preview = true;
    let d = estimate_effort(&deep).unwrap();
    assert_eq!(d.mode, EffortMode::Deep);
    assert_eq!(d.estimated_calls, 3);
}

#[test]
fn sensitive_paths_ported_is_41() {
    assert_eq!(SENSITIVE_PATH_GLOBS.len(), 41);
    assert!(is_sensitive_path("Cargo.lock"));
    assert!(!is_sensitive_path("src/main.rs"));
}
