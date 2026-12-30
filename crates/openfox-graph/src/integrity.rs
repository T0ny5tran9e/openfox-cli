use std::collections::HashSet;

use crate::types::{EdgeType, KGEdge, KnowledgeGraph};

/// `::` is reserved as the edge-key separator — never legal inside a node id.
pub const EDGE_KEY_SEPARATOR: &str = "::";

#[derive(Debug, Clone, PartialEq)]
pub struct DanglingEndpoint {
    pub edge: KGEdge,
    /// Node ids referenced by the edge that are absent from the graph.
    pub missing: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct GraphIntegrityReport {
    /// Node ids that appear more than once (hard failure).
    pub duplicate_node_ids: Vec<String>,
    /// Node ids containing the reserved `::` separator (hard failure).
    pub illegal_node_ids: Vec<String>,
    /// CALLS/REFERENCES edges whose SOURCE is absent (subgraph() would drop them).
    pub dangling_calls_references: Vec<DanglingEndpoint>,
    /// Other-relation edges with a missing source or target.
    pub dangling_other: Vec<DanglingEndpoint>,
}

fn is_call_or_reference(relation: EdgeType) -> bool {
    matches!(relation, EdgeType::Calls | EdgeType::References)
}

/// Validate graph integrity.
///
/// Mirrors KnowGrapher `graph/graph-integrity.ts:validateGraphIntegrity`.
/// Hard invariants (fail via `assert_graph_integrity`): duplicate node ids and
/// illegal `::` in node ids. Soft diagnostics (never fatal): dangling endpoints,
/// with CALLS/REFERENCES tolerating a missing target (stub backfill case).
pub fn validate_graph_integrity(graph: &KnowledgeGraph) -> GraphIntegrityReport {
    let mut seen: HashSet<String> = HashSet::new();
    let mut duplicate_ids: Vec<String> = Vec::new();
    let mut duplicate_seen: HashSet<String> = HashSet::new();
    let mut illegal_ids: Vec<String> = Vec::new();
    let mut illegal_seen: HashSet<String> = HashSet::new();

    for node in &graph.nodes {
        if node.id.contains(EDGE_KEY_SEPARATOR) && illegal_seen.insert(node.id.clone()) {
            illegal_ids.push(node.id.clone());
        }
        if seen.contains(&node.id) {
            if duplicate_seen.insert(node.id.clone()) {
                duplicate_ids.push(node.id.clone());
            }
        } else {
            seen.insert(node.id.clone());
        }
    }

    let mut dangling_calls_references: Vec<DanglingEndpoint> = Vec::new();
    let mut dangling_other: Vec<DanglingEndpoint> = Vec::new();

    for edge in &graph.edges {
        if is_call_or_reference(edge.relation) {
            // subgraph() keeps CALLS/REFERENCES when only the source is present, so a
            // missing target is tolerated (stubs are expected) — only a missing source
            // is a genuine dangling endpoint for these relations.
            if !seen.contains(&edge.source) {
                dangling_calls_references.push(DanglingEndpoint {
                    edge: edge.clone(),
                    missing: vec![edge.source.clone()],
                });
            }
            continue;
        }

        let mut missing: Vec<String> = Vec::new();
        if !seen.contains(&edge.source) {
            missing.push(edge.source.clone());
        }
        if !seen.contains(&edge.target) {
            missing.push(edge.target.clone());
        }
        if !missing.is_empty() {
            dangling_other.push(DanglingEndpoint {
                edge: edge.clone(),
                missing,
            });
        }
    }

    GraphIntegrityReport {
        duplicate_node_ids: duplicate_ids,
        illegal_node_ids: illegal_ids,
        dangling_calls_references,
        dangling_other,
    }
}

#[derive(Debug, thiserror::Error)]
#[error("Graph integrity violation: {duplicate_count} duplicate node id(s){illegal_suffix}")]
pub struct GraphIntegrityError {
    pub report: Box<GraphIntegrityReport>,
    duplicate_count: usize,
    illegal_suffix: String,
}

impl GraphIntegrityError {
    pub fn new(report: GraphIntegrityReport) -> Self {
        let duplicate_count = report.duplicate_node_ids.len();
        let illegal_suffix = if report.illegal_node_ids.is_empty() {
            String::new()
        } else {
            format!(
                ", {} illegal '::' node id(s)",
                report.illegal_node_ids.len()
            )
        };
        Self {
            report: Box::new(report),
            duplicate_count,
            illegal_suffix,
        }
    }
}

/// Hard invariant gate: throws when a duplicate node id or an illegal `::` node
/// id is present. Returns the full report so callers can still surface soft
/// dangling-endpoint diagnostics.
///
/// Mirrors KnowGrapher `graph/graph-integrity.ts:assertGraphIntegrity`.
pub fn assert_graph_integrity(
    graph: &KnowledgeGraph,
) -> Result<GraphIntegrityReport, GraphIntegrityError> {
    let report = validate_graph_integrity(graph);
    if !report.duplicate_node_ids.is_empty() || !report.illegal_node_ids.is_empty() {
        return Err(GraphIntegrityError::new(report));
    }
    Ok(report)
}
