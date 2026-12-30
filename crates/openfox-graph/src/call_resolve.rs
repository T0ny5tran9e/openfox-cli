use std::collections::{BTreeMap, HashMap};

use crate::extract::ImportBinding;
use crate::node_id::generate_node_id;
use crate::types::{ConfidenceLevel, EdgeType, KGEdge, KGNode, NodeType};

/// Resolution tier (ported from KnowGrapher call-resolve.ts).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResolutionTier {
    SameFile,
    ImportScoped,
    CrossFile,
    Global,
    Member,
}

impl ResolutionTier {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SameFile => "same-file",
            Self::ImportScoped => "import-scoped",
            Self::CrossFile => "cross-file",
            Self::Global => "global",
            Self::Member => "member",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ResolvedCallTarget {
    pub target_id: String,
    pub relation: EdgeType, // CALLS or REFERENCES
    pub cross_file: bool,
    pub tier: ResolutionTier,
    pub confidence_score: f64,
}

#[derive(Debug, Clone)]
pub struct ExportEntry {
    pub name: String,
    pub source_file: String,
    pub symbol_type: NodeType,
}

pub type ExportIndex = HashMap<String, Vec<ExportEntry>>;

#[derive(Debug, Clone)]
pub struct ResolvedImport {
    pub local_name: String,
    pub exported_name: String,
    pub source_file: String,
    pub symbol_type: NodeType,
}

/// key = `importer_file::local_name`
pub type ImportMap = HashMap<String, ResolvedImport>;

const EXPORTABLE_TYPES: &[NodeType] = &[
    NodeType::Function,
    NodeType::Class,
    NodeType::Method,
    NodeType::Variable,
    NodeType::Const,
];

pub fn build_export_index(nodes: &[KGNode]) -> ExportIndex {
    let mut index: ExportIndex = HashMap::new();
    for node in nodes {
        if !EXPORTABLE_TYPES.contains(&node.node_type) {
            continue;
        }
        let entries = index.entry(node.label.clone()).or_default();
        let exists = entries
            .iter()
            .any(|e| e.source_file == node.source_file && e.symbol_type == node.node_type);
        if !exists {
            entries.push(ExportEntry {
                name: node.label.clone(),
                source_file: node.source_file.clone(),
                symbol_type: node.node_type,
            });
        }
    }
    // Deterministic order inside entries
    for entries in index.values_mut() {
        entries.sort_by(|a, b| {
            a.source_file
                .cmp(&b.source_file)
                .then(a.symbol_type.as_str().cmp(b.symbol_type.as_str()))
        });
    }
    index
}

/// Build import map from per-file import bindings.
/// A binding resolves when the module specifier can be mapped to a file in the export index by
/// suffix/name matching (best-effort, no FS). This is the "import-scoped" tier.
pub fn build_import_map(
    bindings_by_file: &BTreeMap<String, Vec<ImportBinding>>,
    export_index: &ExportIndex,
) -> ImportMap {
    let mut map: ImportMap = HashMap::new();
    // Build a lookup of source files by simple name / suffix for loose matching.
    let mut files: Vec<String> = export_index
        .values()
        .flat_map(|v| v.iter().map(|e| e.source_file.clone()))
        .collect();
    files.sort();
    files.dedup();

    for (importer_file, bindings) in bindings_by_file {
        for b in bindings {
            let Some(target_file) =
                resolve_module_to_file(importer_file, &b.module_specifier, &files)
            else {
                continue;
            };
            // resolve exported name in target file
            let sym = find_symbol_in_file(
                export_index,
                &b.exported_name,
                &target_file,
                &[
                    NodeType::Function,
                    NodeType::Class,
                    NodeType::Method,
                    NodeType::Const,
                    NodeType::Variable,
                ],
            );
            let (exported_name, symbol_type, source_file) = if let Some((name, st, sf)) = sym {
                (name, st, sf)
            } else {
                // keep binding but guess
                (b.exported_name.clone(), NodeType::Function, target_file)
            };
            map.insert(
                format!("{}::{}", importer_file, b.local_name),
                ResolvedImport {
                    local_name: b.local_name.clone(),
                    exported_name,
                    source_file,
                    symbol_type,
                },
            );
        }
    }
    map
}

fn resolve_module_to_file(
    importer_file: &str,
    specifier: &str,
    files: &[String],
) -> Option<String> {
    if specifier.is_empty() {
        return None;
    }
    // Relative (./ ../) - resolve against importer dir
    if specifier.starts_with('.') {
        let base_dir = importer_file.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
        let joined = normalize_path(&format!("{base_dir}/{specifier}"));
        return match_by_suffix(&joined, files);
    }
    // Non-relative: try matching by suffix (e.g. "pathlib" won't match local files; "foo/bar" might)
    // Also handle Rust-style crate/module paths like `crate::foo::bar` or `std::...` (std won't match)
    let normalized = specifier.replace("::", "/");
    match_by_suffix(&normalized, files)
}

fn match_by_suffix(base: &str, files: &[String]) -> Option<String> {
    // Try exact-ish matches with common extensions
    let candidates = [
        base.to_owned(),
        format!("{base}.ts"),
        format!("{base}.tsx"),
        format!("{base}.js"),
        format!("{base}.jsx"),
        format!("{base}.py"),
        format!("{base}.go"),
        format!("{base}.rs"),
        format!("{base}/index.ts"),
        format!("{base}/index.js"),
        format!("{base}/mod.rs"),
    ];
    for cand in &candidates {
        if let Some(f) = files.iter().find(|f| f == &cand) {
            return Some(f.clone());
        }
    }
    // suffix match: file ends with /base or /base.ext
    let suffix = format!("/{}", base.trim_start_matches("./"));
    let mut matches: Vec<&String> = files
        .iter()
        .filter(|f| {
            f.ends_with(&suffix)
                || f.contains(&format!("{suffix}."))
                || f.ends_with(&format!("{suffix}/index.ts"))
                || f.ends_with(&format!("{suffix}/index.js"))
                || f.ends_with(&format!("{suffix}/mod.rs"))
        })
        .collect();
    matches.sort();
    matches.first().map(|s| (*s).clone())
}

fn normalize_path(p: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in p.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    parts.join("/")
}

fn find_symbol_in_file(
    export_index: &ExportIndex,
    name: &str,
    file: &str,
    preferred_types: &[NodeType],
) -> Option<(String, NodeType, String)> {
    let entries = export_index.get(name)?;
    for pref in preferred_types {
        if let Some(m) = entries
            .iter()
            .find(|e| e.source_file == file && e.symbol_type == *pref)
        {
            return Some((m.name.clone(), m.symbol_type, m.source_file.clone()));
        }
    }
    let in_file = entries.iter().find(|e| e.source_file == file)?;
    Some((
        in_file.name.clone(),
        in_file.symbol_type,
        in_file.source_file.clone(),
    ))
}

fn find_any_export(
    export_index: &ExportIndex,
    name: &str,
    importer_file: &str,
) -> Option<(String, NodeType, String, bool)> {
    let entries = export_index.get(name)?;
    // prefer different file
    if let Some(ext) = entries.iter().find(|e| e.source_file != importer_file) {
        return Some((
            ext.name.clone(),
            ext.symbol_type,
            ext.source_file.clone(),
            true,
        ));
    }
    let e = entries.first()?;
    Some((e.name.clone(), e.symbol_type, e.source_file.clone(), false))
}

fn callee_from_target_id(target_id: &str) -> Option<String> {
    let parts: Vec<&str> = target_id.split("__").collect();
    if parts.len() >= 2 {
        Some(parts.last().unwrap().to_string())
    } else {
        None
    }
}

/// Resolve a simple identifier call (foo()).
/// Ported from KnowGrapher call-resolve.ts:resolveIdentifierCall (constants preserved).
pub fn resolve_identifier_call(
    callee_name: &str,
    importer_file: &str,
    import_map: &ImportMap,
    export_index: &ExportIndex,
) -> ResolvedCallTarget {
    let import_key = format!("{}::{}", importer_file, callee_name);
    if let Some(resolved) = import_map.get(&import_key)
        && resolved.source_file != importer_file
    {
        let target_id = generate_node_id(
            resolved.symbol_type,
            &resolved.exported_name,
            &resolved.source_file,
            None,
        );
        return ResolvedCallTarget {
            target_id,
            relation: EdgeType::References,
            cross_file: true,
            tier: ResolutionTier::ImportScoped,
            confidence_score: 0.85,
        };
    }

    // same-file
    if let Some((name, st, sf)) = find_symbol_in_file(
        export_index,
        callee_name,
        importer_file,
        &[
            NodeType::Function,
            NodeType::Method,
            NodeType::Class,
            NodeType::Const,
        ],
    ) {
        return ResolvedCallTarget {
            target_id: generate_node_id(st, &name, &sf, None),
            relation: EdgeType::Calls,
            cross_file: false,
            tier: ResolutionTier::SameFile,
            confidence_score: 0.9,
        };
    }

    // cross-file / global
    if let Some((name, st, sf, cross)) = find_any_export(export_index, callee_name, importer_file) {
        let tier = if cross {
            ResolutionTier::CrossFile
        } else {
            ResolutionTier::Global
        };
        let score = if cross { 0.75 } else { 0.65 };
        let relation = if cross {
            EdgeType::References
        } else {
            EdgeType::Calls
        };
        return ResolvedCallTarget {
            target_id: generate_node_id(st, &name, &sf, None),
            relation,
            cross_file: cross,
            tier,
            confidence_score: score,
        };
    }

    ResolvedCallTarget {
        target_id: generate_node_id(NodeType::Function, callee_name, importer_file, None),
        relation: EdgeType::Calls,
        cross_file: false,
        tier: ResolutionTier::Global,
        confidence_score: 0.65,
    }
}

/// Resolve member call (obj.method()).
/// Ported from KnowGrapher call-resolve.ts:resolveMemberCall (constants preserved).
/// Minimal type-env: optional receiver_type inferred from simple heuristics.
pub fn resolve_member_call(
    _receiver_name: &str,
    method_name: &str,
    importer_file: &str,
    receiver_type: Option<&str>,
    import_map: &ImportMap,
    export_index: &ExportIndex,
) -> ResolvedCallTarget {
    // (heritage/MRO path would give 0.9; without full MRO we still honor constant when
    // we can prove owner class has method in-file/cross-file via known receiver type.)
    if let Some(rtype) = receiver_type {
        // owner method lookup (like MRO hit) => 0.9
        if let Some(owner_file) = export_index
            .get(rtype)
            .and_then(|v| v.first())
            .map(|e| e.source_file.clone())
        {
            if let Some((name, st, sf)) = find_symbol_in_file(
                export_index,
                method_name,
                &owner_file,
                &[NodeType::Method, NodeType::Function],
            ) {
                let cross = sf != importer_file;
                return ResolvedCallTarget {
                    target_id: generate_node_id(st, &name, &sf, None),
                    relation: if cross {
                        EdgeType::References
                    } else {
                        EdgeType::Calls
                    },
                    cross_file: cross,
                    tier: ResolutionTier::Member,
                    confidence_score: 0.9,
                };
            }
            // qualified Receiver.method lookup => 0.88
            let qualified = format!("{}.{}", rtype, method_name);
            if let Some((name, st, sf)) = find_symbol_in_file(
                export_index,
                &qualified,
                &owner_file,
                &[NodeType::Method, NodeType::Function],
            ) {
                let cross = sf != importer_file;
                return ResolvedCallTarget {
                    target_id: generate_node_id(st, &name, &sf, None),
                    relation: if cross {
                        EdgeType::References
                    } else {
                        EdgeType::Calls
                    },
                    cross_file: cross,
                    tier: ResolutionTier::Member,
                    confidence_score: 0.88,
                };
            }
            // bare method in owner file => 0.8
            if let Some((name, st, sf)) = find_symbol_in_file(
                export_index,
                method_name,
                &owner_file,
                &[NodeType::Method, NodeType::Function],
            ) {
                let cross = sf != importer_file;
                return ResolvedCallTarget {
                    target_id: generate_node_id(st, &name, &sf, None),
                    relation: if cross {
                        EdgeType::References
                    } else {
                        EdgeType::Calls
                    },
                    cross_file: cross,
                    tier: ResolutionTier::Member,
                    confidence_score: 0.8,
                };
            }
        }
        // receiver type known but method not found in owner - try qualified global
        let qualified = format!("{}.{}", rtype, method_name);
        if let Some((name, st, sf, cross)) =
            find_any_export(export_index, &qualified, importer_file)
        {
            return ResolvedCallTarget {
                target_id: generate_node_id(st, &name, &sf, None),
                relation: if cross {
                    EdgeType::References
                } else {
                    EdgeType::Calls
                },
                cross_file: cross,
                tier: ResolutionTier::Member,
                confidence_score: 0.88,
            };
        }
    }

    // No receiver type / not found: try method name in same file then global, cap 0.7.
    let fallback = resolve_identifier_call(method_name, importer_file, import_map, export_index);
    let capped = fallback.confidence_score.min(0.7);
    ResolvedCallTarget {
        target_id: fallback.target_id,
        relation: fallback.relation,
        cross_file: fallback.cross_file,
        tier: ResolutionTier::Member,
        confidence_score: capped,
    }
}

fn edge_props(edge: &KGEdge) -> (Option<String>, Option<String>) {
    let Some(props) = &edge.properties else {
        return (None, None);
    };
    let callee = props
        .get("callee")
        .and_then(|v| v.as_str())
        .map(|s| s.to_owned());
    let receiver = props
        .get("receiver")
        .and_then(|v| v.as_str())
        .map(|s| s.to_owned());
    (callee, receiver)
}

fn remap_call_edge(
    mut edge: KGEdge,
    resolved: &ResolvedCallTarget,
    callee: Option<String>,
    receiver: Option<String>,
) -> KGEdge {
    edge.target = resolved.target_id.clone();
    edge.relation = resolved.relation;
    // weak = global or (score < 0.7 and not cross file)
    let weak = resolved.tier == ResolutionTier::Global
        || (resolved.confidence_score < 0.7 && !resolved.cross_file);
    if weak {
        edge.confidence = ConfidenceLevel::Ambiguous;
        edge.confidence_score = resolved.confidence_score.min(0.4);
    } else {
        edge.confidence = if resolved.cross_file {
            ConfidenceLevel::Inferred
        } else {
            ConfidenceLevel::Extracted
        };
        edge.confidence_score = resolved.confidence_score;
    }
    let mut props = edge.properties.unwrap_or_default();
    if let Some(c) = callee {
        props.insert("callee".to_owned(), serde_json::Value::String(c));
    }
    if let Some(r) = receiver {
        props.insert("receiver".to_owned(), serde_json::Value::String(r));
    }
    props.insert(
        "tier".to_owned(),
        serde_json::Value::String(resolved.tier.as_str().to_owned()),
    );
    if weak {
        props.insert("unresolved".to_owned(), serde_json::Value::Bool(true));
    } else {
        props.remove("unresolved");
    }
    edge.properties = Some(props);
    edge
}

/// Re-resolve identifier calls, then member calls (two-pass like KnowGrapher applyCallResolution).
pub fn apply_call_resolution(
    edges: Vec<KGEdge>,
    import_map: &ImportMap,
    export_index: &ExportIndex,
    receiver_types: &HashMap<String, String>, // key "file::receiver" -> type name (simple type-env)
) -> Vec<KGEdge> {
    // Pass 1: identifier calls (no receiver)
    let pass1: Vec<KGEdge> = edges
        .into_iter()
        .map(|edge| {
            if edge.relation != EdgeType::Calls && edge.relation != EdgeType::References {
                return edge;
            }
            let Some(source_file) = edge.source_file.clone() else {
                return edge;
            };
            let (callee, receiver) = edge_props(&edge);
            if receiver.is_some() {
                return edge;
            }
            let callee = callee.or_else(|| callee_from_target_id(&edge.target));
            let Some(callee) = callee else {
                return edge;
            };
            let resolved = resolve_identifier_call(&callee, &source_file, import_map, export_index);
            remap_call_edge(edge, &resolved, Some(callee), None)
        })
        .collect();

    // Pass 2: member calls
    pass1
        .into_iter()
        .map(|edge| {
            if edge.relation != EdgeType::Calls && edge.relation != EdgeType::References {
                return edge;
            }
            let Some(source_file) = edge.source_file.clone() else {
                return edge;
            };
            let (callee, receiver) = edge_props(&edge);
            let (Some(receiver), Some(callee)) = (receiver.clone(), callee.clone()) else {
                return edge;
            };
            let rtype = receiver_types
                .get(&format!("{}::{}", source_file, receiver))
                .map(|s| s.as_str());
            let resolved = resolve_member_call(
                &receiver,
                &callee,
                &source_file,
                rtype,
                import_map,
                export_index,
            );
            remap_call_edge(edge, &resolved, Some(callee), Some(receiver))
        })
        .collect()
}

/// Very small heuristic type-env: look for simple constructor assignments in edges/nodes is not enough.
/// Instead we scan source text patterns is out of scope here; we provide a hook to pass a prebuilt map.
/// This helper builds a map from "file::receiver" -> "Type" using naming conventions:
/// - receiver named same as a class/type in lowercase? No, too guessy.
/// - We keep it empty-safe; callers can enrich. (Full type-env/heritage is out of T13 scope.)
pub fn empty_receiver_types() -> HashMap<String, String> {
    HashMap::new()
}

/// Build a minimal receiver-type map from call edges that look like constructor bindings:
/// e.g. a call to `new Foo` / `Foo::new` produces callee "new" receiver "Foo" in Rust style,
/// which is not a binding. Real binding inference needs AST; skipped (no speculative features).
pub fn build_receiver_types_from_nodes(_nodes: &[KGNode]) -> HashMap<String, String> {
    // Intentionally minimal: full type-env/propagation belongs to a later enhancement.
    // Member resolution still works via method-name lookup (0.8/0.7) and known-type paths when provided.
    HashMap::new()
}
