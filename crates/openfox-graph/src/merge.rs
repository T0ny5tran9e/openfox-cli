use std::collections::HashSet;

use crate::types::{AnalyzerMode, KGEdge, KGNode, KnowledgeGraph, KnowledgeGraphMetadata};

/// Edge dedup key: `source::target::relation` (KnowGrapher merge.ts).
pub fn edge_dedup_key(edge: &KGEdge) -> String {
    format!(
        "{}::{}::{}",
        edge.source,
        edge.target,
        edge.relation.as_str()
    )
}

/// Deduplicate edges by source+target+relation (keeps first occurrence).
pub fn dedupe_edges(edges: Vec<KGEdge>) -> Vec<KGEdge> {
    let mut seen: HashSet<String> = HashSet::new();
    let mut out: Vec<KGEdge> = Vec::with_capacity(edges.len());
    for edge in edges {
        let key = edge_dedup_key(&edge);
        if seen.contains(&key) {
            continue;
        }
        seen.insert(key);
        out.push(edge);
    }
    out
}

#[derive(Debug, thiserror::Error)]
pub enum MergeError {
    #[error("mergeKnowledgeGraphs requires at least one graph")]
    EmptyInput,
}

/// Merge nodes (by id, last-wins) and dedupe edges from multiple graph layers.
///
/// Mirrors KnowGrapher `graph/merge.ts:mergeKnowledgeGraphs`. `created_at` is
/// caller-supplied for deterministic tests (TS uses `new Date().toISOString()`).
pub fn merge_knowledge_graphs(
    graphs: &[KnowledgeGraph],
    created_at: impl Into<String>,
) -> Result<KnowledgeGraph, MergeError> {
    if graphs.is_empty() {
        return Err(MergeError::EmptyInput);
    }

    let mut node_order: Vec<String> = Vec::new();
    let mut node_map: std::collections::HashMap<String, KGNode> = std::collections::HashMap::new();
    let mut edges: Vec<KGEdge> = Vec::new();

    for graph in graphs {
        for node in &graph.nodes {
            if !node_map.contains_key(&node.id) {
                node_order.push(node.id.clone());
            }
            // last-wins: overwrite (including position only tracked by first insert; TS Map.set keeps key order but overwrites value)
            // TS: nodeMap.set(node.id, node) — Map preserves insertion order of keys, value replaced.
            // So order stays as first insertion, value is last.
            // But we need to preserve "first insertion order" while replacing value.
            node_map.insert(node.id.clone(), node.clone());
        }
        for edge in &graph.edges {
            edges.push(edge.clone());
        }
    }

    let deduped_edges = dedupe_edges(edges);
    let nodes: Vec<KGNode> = node_order
        .into_iter()
        .filter_map(|id| node_map.remove(&id))
        .collect();

    let base_meta = &graphs[0].metadata;
    let metadata = KnowledgeGraphMetadata {
        created_at: created_at.into(),
        source_path: base_meta.source_path.clone(),
        node_count: nodes.len(),
        edge_count: deduped_edges.len(),
        analyzer_mode: base_meta.analyzer_mode,
        export_mode: None,
        status: None,
    };

    Ok(KnowledgeGraph {
        nodes,
        edges: deduped_edges,
        metadata,
    })
}

/// Re-stamp graph metadata (node/edge counts + created_at + source/mode).
///
/// Mirrors KnowGrapher `graph/merge.ts:withGraphMetadata`.
pub fn with_graph_metadata(
    graph: &KnowledgeGraph,
    source_path: impl Into<String>,
    analyzer_mode: Option<AnalyzerMode>,
    created_at: impl Into<String>,
) -> KnowledgeGraph {
    let edges = dedupe_edges(graph.edges.clone());
    let node_count = graph.nodes.len();
    let edge_count = edges.len();
    KnowledgeGraph {
        nodes: graph.nodes.clone(),
        edges,
        metadata: KnowledgeGraphMetadata {
            created_at: created_at.into(),
            source_path: source_path.into(),
            node_count,
            edge_count,
            analyzer_mode: analyzer_mode.or(graph.metadata.analyzer_mode),
            export_mode: graph.metadata.export_mode.clone(),
            status: graph.metadata.status,
        },
    }
}
