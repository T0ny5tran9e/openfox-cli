use std::collections::{HashMap, HashSet};

use crate::types::{EdgeType, KGEdge, KnowledgeGraph, KnowledgeGraphMetadata, NodeType};

/// Export tier mode (KnowGrapher export-tiers.ts).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExportMode {
    Compact,
    Balanced,
    Full,
}

impl ExportMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Compact => "compact",
            Self::Balanced => "balanced",
            Self::Full => "full",
        }
    }
}

/// Relations kept per export tier (KnowGrapher EXPORT_EDGE_TIERS).
pub fn allowed_relations(mode: ExportMode) -> HashSet<EdgeType> {
    match mode {
        ExportMode::Compact => HashSet::from([
            EdgeType::Contains,
            EdgeType::Imports,
            EdgeType::Defines,
            EdgeType::References,
        ]),
        ExportMode::Balanced => HashSet::from([
            EdgeType::Contains,
            EdgeType::Imports,
            EdgeType::Defines,
            EdgeType::References,
            EdgeType::Calls,
        ]),
        ExportMode::Full => HashSet::from([
            EdgeType::Contains,
            EdgeType::Calls,
            EdgeType::References,
            EdgeType::Imports,
            EdgeType::Defines,
            EdgeType::Extends,
            EdgeType::RelatedTo,
        ]),
    }
}

/// Export tier -> allowed relation names (for introspection / parity with TS constant).
pub const EXPORT_EDGE_TIERS: &[(&str, &[&str])] = &[
    ("compact", &["CONTAINS", "IMPORTS", "DEFINES", "REFERENCES"]),
    (
        "balanced",
        &["CONTAINS", "IMPORTS", "DEFINES", "REFERENCES", "CALLS"],
    ),
    (
        "full",
        &[
            "CONTAINS",
            "CALLS",
            "REFERENCES",
            "IMPORTS",
            "DEFINES",
            "EXTENDS",
            "RELATED_TO",
        ],
    ),
];

pub const DEFAULT_EXPORT_MODE: ExportMode = ExportMode::Balanced;

/// Filter edges by export tier; keep nodes referenced by remaining edges.
/// File/Folder nodes are always kept.
///
/// Mirrors KnowGrapher `graph/export-tiers.ts:applyExportTier`.
pub fn apply_export_tier(graph: &KnowledgeGraph, mode: ExportMode) -> KnowledgeGraph {
    let allowed = allowed_relations(mode);
    let edges: Vec<KGEdge> = graph
        .edges
        .iter()
        .filter(|e| allowed.contains(&e.relation))
        .cloned()
        .collect();

    let mut node_ids: HashSet<String> = HashSet::new();
    for e in &edges {
        node_ids.insert(e.source.clone());
        node_ids.insert(e.target.clone());
    }
    for n in &graph.nodes {
        if matches!(n.node_type, NodeType::File | NodeType::Folder) {
            node_ids.insert(n.id.clone());
        }
    }

    let nodes = graph
        .nodes
        .iter()
        .filter(|n| node_ids.contains(&n.id))
        .cloned()
        .collect::<Vec<_>>();

    KnowledgeGraph {
        nodes: nodes.clone(),
        edges: edges.clone(),
        metadata: KnowledgeGraphMetadata {
            node_count: nodes.len(),
            edge_count: edges.len(),
            export_mode: Some(mode.as_str().to_owned()),
            ..graph.metadata.clone()
        },
    }
}

/// Count edges by relation name.
pub fn count_edges_by_relation(edges: &[KGEdge]) -> HashMap<String, usize> {
    let mut out: HashMap<String, usize> = HashMap::new();
    for e in edges {
        *out.entry(e.relation.as_str().to_owned()).or_insert(0) += 1;
    }
    out
}
