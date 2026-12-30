use std::collections::{HashMap, HashSet};

use crate::types::{EdgeType, KGEdge, KGNode, KnowledgeGraph, NodeType};

fn is_dedup_type(t: NodeType) -> bool {
    matches!(t, NodeType::Property | NodeType::Const | NodeType::Variable)
}

fn is_reexport_relation(r: EdgeType) -> bool {
    matches!(r, EdgeType::References | EdgeType::Imports)
}

fn remap_edges(edges: &[KGEdge], id_map: &HashMap<String, String>) -> Vec<KGEdge> {
    let mut out: Vec<KGEdge> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for e in edges {
        let source = id_map
            .get(&e.source)
            .cloned()
            .unwrap_or_else(|| e.source.clone());
        let target = id_map
            .get(&e.target)
            .cloned()
            .unwrap_or_else(|| e.target.clone());
        if source == target {
            continue;
        }
        let key = format!("{}::{}::{}", source, target, e.relation.as_str());
        if seen.contains(&key) {
            continue;
        }
        seen.insert(key);
        if source == e.source && target == e.target {
            out.push(e.clone());
        } else {
            let mut remapped = e.clone();
            remapped.source = source;
            remapped.target = target;
            out.push(remapped);
        }
    }
    out
}

/// Merge same-label Property/Const/Variable nodes within each type.
///
/// Mirrors KnowGrapher `graph/deduplicate.ts:deduplicateSymbolNodes`.
/// Group key is `type::label` (cross-file). Keeps lexicographically smallest id.
pub fn deduplicate_symbol_nodes(graph: &KnowledgeGraph) -> KnowledgeGraph {
    let mut id_map: HashMap<String, String> = HashMap::new();
    let mut by_key: HashMap<String, Vec<&KGNode>> = HashMap::new();
    let mut key_order: Vec<String> = Vec::new();

    for n in &graph.nodes {
        if !is_dedup_type(n.node_type) {
            continue;
        }
        let key = format!("{}::{}", n.node_type.as_str(), n.label);
        if !by_key.contains_key(&key) {
            key_order.push(key.clone());
        }
        by_key.entry(key).or_default().push(n);
    }

    for key in &key_order {
        let Some(group) = by_key.get_mut(key) else {
            continue;
        };
        if group.len() < 2 {
            continue;
        }
        group.sort_by(|a, b| a.id.cmp(&b.id));
        let keep = group[0].id.clone();
        for dup in group.iter().skip(1) {
            id_map.insert(dup.id.clone(), keep.clone());
        }
    }

    if id_map.is_empty() {
        return graph.clone();
    }

    let nodes: Vec<KGNode> = graph
        .nodes
        .iter()
        .filter(|n| !id_map.contains_key(&n.id))
        .cloned()
        .collect();
    let edges = remap_edges(&graph.edges, &id_map);
    let metadata = crate::types::KnowledgeGraphMetadata {
        node_count: nodes.len(),
        edge_count: edges.len(),
        ..graph.metadata.clone()
    };

    KnowledgeGraph {
        nodes,
        edges,
        metadata,
    }
}

/// Collapse A→B→C re-export chains when B is a pass-through Const/Variable/Property
/// with exactly 1 in and 1 out REFERENCES/IMPORTS edge and same label as target.
///
/// Mirrors KnowGrapher `graph/deduplicate.ts:collapseReexportChains`.
pub fn collapse_reexport_chains(graph: &KnowledgeGraph) -> KnowledgeGraph {
    let mut id_map: HashMap<String, String> = HashMap::new();
    let mut out_degree: HashMap<String, usize> = HashMap::new();

    for e in &graph.edges {
        if !is_reexport_relation(e.relation) {
            continue;
        }
        *out_degree.entry(e.source.clone()).or_insert(0) += 1;
    }

    for n in &graph.nodes {
        if !is_dedup_type(n.node_type) {
            continue;
        }
        if out_degree.get(&n.id).copied().unwrap_or(0) != 1 {
            continue;
        }

        let out_edge = graph
            .edges
            .iter()
            .find(|e| e.source == n.id && is_reexport_relation(e.relation));
        let Some(out_edge) = out_edge else { continue };

        let in_edges: Vec<&KGEdge> = graph
            .edges
            .iter()
            .filter(|e| e.target == n.id && is_reexport_relation(e.relation))
            .collect();
        if in_edges.len() != 1 {
            continue;
        }

        let target_node = graph.nodes.iter().find(|x| x.id == out_edge.target);
        let Some(target_node) = target_node else {
            continue;
        };
        if target_node.label != n.label {
            continue;
        }

        id_map.insert(n.id.clone(), out_edge.target.clone());
    }

    if id_map.is_empty() {
        return graph.clone();
    }

    let nodes: Vec<KGNode> = graph
        .nodes
        .iter()
        .filter(|n| !id_map.contains_key(&n.id))
        .cloned()
        .collect();
    let edges = remap_edges(&graph.edges, &id_map);
    let metadata = crate::types::KnowledgeGraphMetadata {
        node_count: nodes.len(),
        edge_count: edges.len(),
        ..graph.metadata.clone()
    };

    KnowledgeGraph {
        nodes,
        edges,
        metadata,
    }
}

/// Deduplicate graph: symbol-node merge then re-export chain collapse.
pub fn deduplicate_graph(graph: &KnowledgeGraph) -> KnowledgeGraph {
    let result = deduplicate_symbol_nodes(graph);
    collapse_reexport_chains(&result)
}
