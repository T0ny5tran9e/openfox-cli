//! OpenFox knowledge-graph model layer.
//!
//! Native Rust port of KnowGrapher `src/core` graph model semantics (ADR-0035):
//! types, node IDs, merge, dedupe, integrity, and export tiers. Extraction
//! (tree-sitter visitors / call resolution) lands in Todo 13; this crate ships
//! the deterministic model those extractors produce and consume.
//!
//! Golden fixtures under `tests/golden/` pin behavior; `created_at` is
//! caller-supplied so outputs are testable without wall-clock coupling.

pub mod dedupe;
pub mod export_tiers;
pub mod integrity;
pub mod merge;
pub mod node_id;
pub mod types;

pub use dedupe::{collapse_reexport_chains, deduplicate_graph, deduplicate_symbol_nodes};
pub use export_tiers::{EXPORT_EDGE_TIERS, ExportMode, apply_export_tier, count_edges_by_relation};
pub use integrity::{
    GraphIntegrityError, GraphIntegrityReport, assert_graph_integrity, validate_graph_integrity,
};
pub use merge::{dedupe_edges, edge_dedup_key, merge_knowledge_graphs, with_graph_metadata};
pub use node_id::{generate_node_id, sanitize_route_key};
pub use types::*;
