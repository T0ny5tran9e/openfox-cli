use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// All possible node types in the knowledge graph (KnowGrapher types.ts).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum NodeType {
    File,
    Folder,
    Function,
    Class,
    Interface,
    Method,
    Route,
    Tool,
    Variable,
    Const,
    Property,
    Import,
    Process,
    Section,
    Document,
    Community,
    VueComponent,
}

impl NodeType {
    /// Canonical type name as used in node IDs (`Type:file__Name`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::File => "File",
            Self::Folder => "Folder",
            Self::Function => "Function",
            Self::Class => "Class",
            Self::Interface => "Interface",
            Self::Method => "Method",
            Self::Route => "Route",
            Self::Tool => "Tool",
            Self::Variable => "Variable",
            Self::Const => "Const",
            Self::Property => "Property",
            Self::Import => "Import",
            Self::Process => "Process",
            Self::Section => "Section",
            Self::Document => "Document",
            Self::Community => "Community",
            Self::VueComponent => "VueComponent",
        }
    }
}

/// A node in the knowledge graph representing a code element or concept.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KGNode {
    /// Unique identifier - format: "Type:file__Name" or similar.
    pub id: String,
    /// Human-readable name.
    pub label: String,
    /// Type of node.
    #[serde(rename = "type")]
    pub node_type: NodeType,
    /// Source file where this node was found.
    pub source_file: String,
    /// Source location in format "L42" or similar.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_location: Option<String>,
    /// End line of the node's extent (1-based line number). Absent when no AST node exists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_end_line: Option<u32>,
    /// Confidence score from 0.0 to 1.0.
    pub confidence_score: f64,
    /// Additional metadata.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub properties: Option<Map<String, Value>>,
}

/// All possible edge relation types.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EdgeType {
    Calls,
    Imports,
    Extends,
    Defines,
    Contains,
    References,
    RelatedTo,
}

impl EdgeType {
    /// Wire/string name as used in TS (`CALLS`, `RELATED_TO`, ...).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Calls => "CALLS",
            Self::Imports => "IMPORTS",
            Self::Extends => "EXTENDS",
            Self::Defines => "DEFINES",
            Self::Contains => "CONTAINS",
            Self::References => "REFERENCES",
            Self::RelatedTo => "RELATED_TO",
        }
    }
}

/// Confidence level of edge extraction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ConfidenceLevel {
    Extracted,
    Inferred,
    Ambiguous,
}

/// An edge connecting two nodes in the knowledge graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KGEdge {
    /// Source node ID.
    pub source: String,
    /// Target node ID.
    pub target: String,
    /// Relationship type.
    pub relation: EdgeType,
    /// Confidence level.
    pub confidence: ConfidenceLevel,
    /// Confidence score from 0.0 to 1.0.
    pub confidence_score: f64,
    /// Weight for pathfinding algorithms.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight: Option<f64>,
    /// Source file where this edge was found.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_file: Option<String>,
    /// Source location in format "L42".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source_location: Option<String>,
    /// Optional metadata (callee, tier, framework, etc.).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub properties: Option<Map<String, Value>>,
}

/// Which analyzer(s) produced this graph snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnalyzerMode {
    Full,
    Code,
    Docs,
}

/// Extraction completeness status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GraphStatus {
    Complete,
    Degraded,
}

/// Metadata about the knowledge graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KnowledgeGraphMetadata {
    /// ISO timestamp of creation.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub created_at: String,
    /// Source path that was analyzed.
    pub source_path: String,
    /// Total number of nodes.
    pub node_count: usize,
    /// Total number of edges.
    pub edge_count: usize,
    /// Which analyzer(s) produced this graph snapshot.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub analyzer_mode: Option<AnalyzerMode>,
    /// Edge filter used for graph.json export.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub export_mode: Option<String>,
    /// Extraction completeness.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<GraphStatus>,
}

/// Complete knowledge graph structure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KnowledgeGraph {
    /// All nodes in the graph.
    pub nodes: Vec<KGNode>,
    /// All edges in the graph.
    pub edges: Vec<KGEdge>,
    /// Graph metadata.
    pub metadata: KnowledgeGraphMetadata,
}
