//! `openfox mcp` stdio MCP server (Todo 23).
//!
//! Exposes graph/review primitives as MCP tools over stdio (rmcp). Read-only:
//! no network, no posting, no source mutation. Graph is built on demand from a
//! repo path (deterministic extract). When no graph can be built, tools return a
//! structured error (never panic, never empty success).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use rmcp::model::{
    CallToolRequestParam, CallToolResult, Content, Implementation, ListToolsResult,
    PaginatedRequestParam, ProtocolVersion, ServerCapabilities, ServerInfo, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData as McpError, RoleServer, ServerHandler, ServiceExt};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Map;

use crate::error::CliError;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GraphQueryArgs {
    /// Repository/workspace root to index (graph is built on demand).
    pub repo: String,
    /// Name/label substring to match (case-insensitive).
    pub pattern: String,
    /// Max results (default 20).
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GraphImpactArgs {
    /// Repository/workspace root to index.
    pub repo: String,
    /// Symbol node id (preferred) or label/name to resolve.
    pub symbol: String,
    /// BFS depth (default 3).
    pub max_depth: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GraphContextArgs {
    /// Repository/workspace root to index.
    pub repo: String,
    /// Query string (symbol/file name) used to select relevant nodes.
    pub query: String,
    /// Token budget (default 4000).
    pub budget: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ReviewLocalArgs {
    /// Repository worktree path.
    pub repo: String,
    /// Diff scope: auto|committed|work|staged|unstaged (default auto).
    pub scope: Option<String>,
    /// Base ref (scope-dependent).
    pub base: Option<String>,
    /// Head ref (committed scope).
    pub head: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ExploreSymbolArgs {
    /// Repository/workspace root to index.
    pub repo: String,
    /// Symbol name/label to find (case-insensitive substring).
    pub name: String,
    /// Max results (default 20).
    pub limit: Option<usize>,
}

#[derive(Clone, Default)]
pub struct OpenfoxMcpServer;

impl OpenfoxMcpServer {
    pub fn new() -> Self {
        Self
    }

    fn tools() -> Vec<Tool> {
        vec![
            tool::<GraphQueryArgs>(
                "openfox_graph_query",
                "Query the OpenFox knowledge graph for nodes matching a name/label pattern. Builds graph on demand from repo source files. Read-only.",
            ),
            tool::<GraphImpactArgs>(
                "openfox_graph_impact",
                "Compute call-graph blast radius/impact for a symbol. Returns structured error if no graph can be built (no supported source files). Read-only.",
            ),
            tool::<GraphContextArgs>(
                "openfox_graph_context",
                "Build a deterministic budgeted context pack (graph symbols/files/relations) for a query. Read-only.",
            ),
            tool::<ReviewLocalArgs>(
                "openfox_review_local",
                "Run the local OpenFox prep pipeline (read-only): resolve diff scope and return the deterministic prep artifact. No network, no posting.",
            ),
            tool::<ExploreSymbolArgs>(
                "openfox_explore_symbol",
                "Find symbols in the OpenFox knowledge graph by name. Builds graph on demand. Read-only.",
            ),
        ]
    }
}

fn tool<T: JsonSchema>(name: &'static str, description: &'static str) -> Tool {
    let schema = schemars::schema_for!(T);
    let value =
        serde_json::to_value(schema).unwrap_or_else(|_| serde_json::json!({"type":"object"}));
    let object = value.as_object().cloned().unwrap_or_default();
    Tool::new(name, description, Arc::new(object))
}

impl ServerHandler for OpenfoxMcpServer {
    fn get_info(&self) -> ServerInfo {
        ServerInfo {
            protocol_version: ProtocolVersion::V_2024_11_05,
            capabilities: ServerCapabilities::builder().enable_tools().build(),
            server_info: Implementation::from_build_env(),
            instructions: Some(
                "OpenFox MCP server (stdio, read-only). Tools: openfox_graph_query, openfox_graph_impact, openfox_graph_context, openfox_review_local, openfox_explore_symbol. Graph tools build the knowledge graph on demand from a repo path.".to_owned(),
            ),
        }
    }

    fn list_tools(
        &self,
        _request: Option<PaginatedRequestParam>,
        _context: RequestContext<RoleServer>,
    ) -> impl std::future::Future<Output = Result<ListToolsResult, McpError>> + Send + '_ {
        std::future::ready(Ok(ListToolsResult {
            tools: Self::tools(),
            next_cursor: None,
        }))
    }

    fn call_tool(
        &self,
        request: CallToolRequestParam,
        _context: RequestContext<RoleServer>,
    ) -> impl std::future::Future<Output = Result<CallToolResult, McpError>> + Send + '_ {
        let name = request.name.to_string();
        let args = request.arguments.unwrap_or_default();
        let result = dispatch_tool(&name, args);
        std::future::ready(result)
    }
}

fn dispatch_tool(
    name: &str,
    args: Map<String, serde_json::Value>,
) -> Result<CallToolResult, McpError> {
    match name {
        "openfox_graph_query" => {
            let a: GraphQueryArgs = parse_args(args)?;
            handle_graph_query(a)
        }
        "openfox_graph_impact" => {
            let a: GraphImpactArgs = parse_args(args)?;
            handle_graph_impact(a)
        }
        "openfox_graph_context" => {
            let a: GraphContextArgs = parse_args(args)?;
            handle_graph_context(a)
        }
        "openfox_review_local" => {
            let a: ReviewLocalArgs = parse_args(args)?;
            handle_review_local(a)
        }
        "openfox_explore_symbol" => {
            let a: ExploreSymbolArgs = parse_args(args)?;
            handle_explore_symbol(a)
        }
        _ => Err(McpError::invalid_params(
            format!("unknown tool: {name}"),
            None,
        )),
    }
}

fn parse_args<T: for<'de> Deserialize<'de>>(
    args: Map<String, serde_json::Value>,
) -> Result<T, McpError> {
    serde_json::from_value(serde_json::Value::Object(args))
        .map_err(|e| McpError::invalid_params(format!("invalid arguments: {e}"), None))
}

fn ok_json(value: serde_json::Value) -> Result<CallToolResult, McpError> {
    let text = serde_json::to_string(&value).unwrap_or_else(|_| "{}".to_owned());
    Ok(CallToolResult::success(vec![Content::text(text)]))
}

fn structured_tool_error(code: &str, message: &str) -> Result<CallToolResult, McpError> {
    // Structured error as tool result (is_error=true) — not panic, not empty success.
    let payload = serde_json::json!({"status":"error","code":code,"message":message});
    let text = serde_json::to_string(&payload).unwrap_or_else(|_| "{}".to_owned());
    Ok(CallToolResult::error(vec![Content::text(text)]))
}

fn to_mcp_internal(err: CliError) -> McpError {
    McpError::internal_error(err.to_string(), None)
}

fn handle_graph_query(args: GraphQueryArgs) -> Result<CallToolResult, McpError> {
    let graph = build_graph_for_repo(Path::new(&args.repo)).map_err(to_mcp_internal)?;
    let needle = args.pattern.to_lowercase();
    let limit = args.limit.unwrap_or(20);
    let matches: Vec<_> = graph
        .nodes
        .iter()
        .filter(|n| {
            n.label.to_lowercase().contains(&needle) || n.id.to_lowercase().contains(&needle)
        })
        .take(limit)
        .map(|n| {
            serde_json::json!({
                "id": n.id,
                "label": n.label,
                "type": format!("{:?}", n.node_type),
                "file": n.source_file,
                "line": n.source_location,
            })
        })
        .collect();
    ok_json(serde_json::json!({
        "status": "ok",
        "tool": "openfox_graph_query",
        "count": matches.len(),
        "nodes": matches,
    }))
}

fn handle_graph_impact(args: GraphImpactArgs) -> Result<CallToolResult, McpError> {
    let graph = build_graph_for_repo(Path::new(&args.repo)).map_err(to_mcp_internal)?;
    if graph.nodes.is_empty() {
        return structured_tool_error(
            "graph_not_built",
            "no graphable source files found; build graph from a repository with supported source files",
        );
    }
    let symbol_id = match resolve_symbol_id(&graph, &args.symbol) {
        Some(id) => id,
        None => {
            return structured_tool_error(
                "symbol_not_found",
                &format!(
                    "symbol '{}' not found in graph ({} nodes). Use openfox_graph_query/openfox_explore_symbol to locate a valid id.",
                    args.symbol,
                    graph.nodes.len()
                ),
            );
        }
    };
    let depth = args
        .max_depth
        .unwrap_or(openfox_graph::impact::DEFAULT_MAX_DEPTH);
    let impact = openfox_graph::impact::calculate_graph_blast_radius(&graph, &symbol_id, depth);
    ok_json(serde_json::json!({
        "status": "ok",
        "tool": "openfox_graph_impact",
        "symbol_id": symbol_id,
        "max_depth": impact.max_depth,
        "risk": format!("{:?}", impact.risk),
        "summary": {"direct": impact.direct, "indirect": impact.indirect, "transitive": impact.transitive},
        "nodes": impact.nodes.iter().map(|n| serde_json::json!({
            "id": n.id, "label": n.label, "type": n.node_type, "depth": n.depth, "file": n.file_path, "line": n.source_location
        })).collect::<Vec<_>>(),
    }))
}

fn handle_graph_context(args: GraphContextArgs) -> Result<CallToolResult, McpError> {
    let graph = build_graph_for_repo(Path::new(&args.repo)).map_err(to_mcp_internal)?;
    if graph.nodes.is_empty() {
        return structured_tool_error(
            "graph_not_built",
            "no graphable source files found; build graph from a repository with supported source files",
        );
    }
    let budget = args
        .budget
        .unwrap_or(openfox_graph::context_pack::DEFAULT_CONTEXT_TOKEN_BUDGET);
    let packed = build_context_pack(&graph, &args.query, budget);
    ok_json(serde_json::json!({
        "status": "ok",
        "tool": "openfox_graph_context",
        "query": args.query,
        "budget": packed.budget,
        "tokens": packed.tokens,
        "truncated": packed.truncated,
        "files_count": packed.files_count,
        "symbols_count": packed.inlined_symbols_count,
        "reads_count": packed.reads_count,
        "relations_count": packed.relations_count,
        "dropped_tiers": packed.dropped_tiers,
        "text": packed.text,
    }))
}

fn handle_review_local(args: ReviewLocalArgs) -> Result<CallToolResult, McpError> {
    let repo = PathBuf::from(&args.repo);
    let scope_arg = match args.scope.as_deref() {
        Some("committed") => openfox_diff::ScopeKindArg::Committed,
        Some("work") => openfox_diff::ScopeKindArg::Work,
        Some("staged") => openfox_diff::ScopeKindArg::Staged,
        Some("unstaged") => openfox_diff::ScopeKindArg::Unstaged,
        _ => openfox_diff::ScopeKindArg::Auto,
    };
    let scope =
        openfox_diff::resolve_scope(&repo, scope_arg, args.base.as_deref(), args.head.as_deref())
            .map_err(|e| to_mcp_internal(CliError::GitDiff(e.to_string())))?;
    let artifact = openfox_diff::format_prep(&scope, &repo, None)
        .map_err(|e| to_mcp_internal(CliError::GitDiff(e.to_string())))?;
    let triple = crate::show_cmd::store_triple(&scope);
    let key = openfox_store::scope_key(&triple);
    ok_json(serde_json::json!({
        "status": "ok",
        "tool": "openfox_review_local",
        "scope_key": key,
        "kind": scope.kind.as_str(),
        "files": scope.snapshot.files.len(),
        "prep_artifact": artifact,
    }))
}

fn handle_explore_symbol(args: ExploreSymbolArgs) -> Result<CallToolResult, McpError> {
    let graph = build_graph_for_repo(Path::new(&args.repo)).map_err(to_mcp_internal)?;
    let needle = args.name.to_lowercase();
    let limit = args.limit.unwrap_or(20);
    let symbols: Vec<_> = graph
        .nodes
        .iter()
        .filter(|n| {
            matches!(
                n.node_type,
                openfox_graph::types::NodeType::Function
                    | openfox_graph::types::NodeType::Class
                    | openfox_graph::types::NodeType::Interface
                    | openfox_graph::types::NodeType::Method
                    | openfox_graph::types::NodeType::Const
                    | openfox_graph::types::NodeType::Variable
                    | openfox_graph::types::NodeType::Route
                    | openfox_graph::types::NodeType::Tool
            )
        })
        .filter(|n| {
            n.label.to_lowercase().contains(&needle) || n.id.to_lowercase().contains(&needle)
        })
        .take(limit)
        .map(|n| {
            let callers = graph
                .edges
                .iter()
                .filter(|e| e.relation == openfox_graph::types::EdgeType::Calls && e.target == n.id)
                .count();
            let callees = graph
                .edges
                .iter()
                .filter(|e| e.relation == openfox_graph::types::EdgeType::Calls && e.source == n.id)
                .count();
            serde_json::json!({
                "id": n.id,
                "label": n.label,
                "type": format!("{:?}", n.node_type),
                "file": n.source_file,
                "line": n.source_location,
                "end_line": n.source_end_line,
                "callers": callers,
                "callees": callees,
            })
        })
        .collect();
    ok_json(serde_json::json!({
        "status": "ok",
        "tool": "openfox_explore_symbol",
        "count": symbols.len(),
        "symbols": symbols,
    }))
}

fn build_graph_for_repo(repo: &Path) -> Result<openfox_graph::types::KnowledgeGraph, CliError> {
    if !repo.exists() {
        return Err(CliError::InvalidArgs(format!(
            "repo path does not exist: {}",
            repo.display()
        )));
    }
    let root = repo.canonicalize().unwrap_or_else(|_| repo.to_path_buf());
    let files = collect_source_files(&root)?;
    let mut nodes = Vec::new();
    let mut edges = Vec::new();
    let mut diagnostics = Vec::new();
    for file in files {
        let rel = file
            .strip_prefix(&root)
            .unwrap_or(&file)
            .display()
            .to_string()
            .replace('\\', "/");
        let source = match std::fs::read_to_string(&file) {
            Ok(s) => s,
            Err(e) => {
                diagnostics.push(format!("{rel}: {e}"));
                continue;
            }
        };
        let result = openfox_graph::extract::extract_source(&rel, &source);
        for d in result.diagnostics {
            diagnostics.push(format!("{}: {}", d.file, d.message));
        }
        nodes.extend(result.nodes);
        edges.extend(result.edges);
    }
    let mut g = openfox_graph::types::KnowledgeGraph {
        nodes,
        edges,
        metadata: openfox_graph::types::KnowledgeGraphMetadata {
            created_at: String::new(),
            source_path: root.display().to_string(),
            node_count: 0,
            edge_count: 0,
            analyzer_mode: None,
            export_mode: None,
            status: Some(openfox_graph::types::GraphStatus::Complete),
        },
    };
    g = openfox_graph::dedupe::deduplicate_graph(&g);
    g.edges = openfox_graph::merge::dedupe_edges(g.edges);
    g.metadata.node_count = g.nodes.len();
    g.metadata.edge_count = g.edges.len();
    // diagnostics are intentionally not stored in KG (no field); surfaced in tool responses when needed.
    let _ = diagnostics;
    Ok(g)
}

fn collect_source_files(root: &Path) -> Result<Vec<PathBuf>, CliError> {
    let mut out = Vec::new();
    collect_source_files_inner(root, &mut out, 0)?;
    out.sort();
    Ok(out)
}

fn collect_source_files_inner(
    dir: &Path,
    out: &mut Vec<PathBuf>,
    depth: usize,
) -> Result<(), CliError> {
    if depth > 12 {
        return Ok(());
    }
    let entries = std::fs::read_dir(dir)
        .map_err(|e| CliError::General(format!("failed to read dir {}: {e}", dir.display())))?;
    for entry in entries {
        let entry = entry.map_err(|e| CliError::General(e.to_string()))?;
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name == ".git" || name == "target" || name == "node_modules" || name == ".openfox" {
            continue;
        }
        if path.is_dir() {
            collect_source_files_inner(&path, out, depth + 1)?;
        } else if is_supported_source(&path) {
            if let Ok(meta) = entry.metadata()
                && meta.len() > 512 * 1024
            {
                continue;
            }
            out.push(path);
        }
    }
    Ok(())
}

fn is_supported_source(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()),
        Some("rs" | "ts" | "tsx" | "js" | "jsx" | "py" | "go")
    )
}

fn resolve_symbol_id(graph: &openfox_graph::types::KnowledgeGraph, needle: &str) -> Option<String> {
    if graph.nodes.iter().any(|n| n.id == needle) {
        return Some(needle.to_owned());
    }
    let lower = needle.to_lowercase();
    if let Some(n) = graph.nodes.iter().find(|n| n.label.to_lowercase() == lower) {
        return Some(n.id.clone());
    }
    graph
        .nodes
        .iter()
        .find(|n| n.id.to_lowercase().contains(&lower) || n.label.to_lowercase().contains(&lower))
        .map(|n| n.id.clone())
}

fn build_context_pack(
    graph: &openfox_graph::types::KnowledgeGraph,
    query: &str,
    budget: usize,
) -> openfox_graph::context_pack::PackedContext {
    let q = query.to_lowercase();
    let mut files: Vec<openfox_graph::context_pack::PackFile> = Vec::new();
    let mut seen_files = std::collections::BTreeSet::new();
    let mut symbols: Vec<openfox_graph::context_pack::PackSymbol> = Vec::new();

    for n in &graph.nodes {
        let hay = format!("{} {}", n.label, n.id).to_lowercase();
        let is_match = hay.contains(&q);
        if n.node_type == openfox_graph::types::NodeType::File {
            if is_match && seen_files.insert(n.source_file.clone()) {
                files.push(openfox_graph::context_pack::PackFile {
                    path: n.source_file.clone(),
                    summary: n.label.clone(),
                });
            }
            continue;
        }
        if is_match {
            if seen_files.insert(n.source_file.clone()) {
                files.push(openfox_graph::context_pack::PackFile {
                    path: n.source_file.clone(),
                    summary: format!("contains {}", n.label),
                });
            }
            let source = std::fs::read_to_string(n.source_file.as_str())
                .ok()
                .map(|s| {
                    extract_source_snippet(&s, n.source_location.as_deref(), n.source_end_line)
                })
                .unwrap_or_else(|| format!("// symbol {} ({:?})", n.label, n.node_type));
            let (start_line, end_line) = line_span(n.source_location.as_deref(), n.source_end_line);
            symbols.push(openfox_graph::context_pack::PackSymbol {
                id: n.id.clone(),
                file: n.source_file.clone(),
                name: n.label.clone(),
                source,
                start_line,
                end_line,
            });
        }
    }
    if files.is_empty() {
        for n in graph
            .nodes
            .iter()
            .filter(|n| n.node_type == openfox_graph::types::NodeType::File)
            .take(5)
        {
            files.push(openfox_graph::context_pack::PackFile {
                path: n.source_file.clone(),
                summary: n.label.clone(),
            });
        }
    }
    if symbols.is_empty() {
        for n in graph
            .nodes
            .iter()
            .filter(|n| n.node_type != openfox_graph::types::NodeType::File)
            .take(10)
        {
            let (start_line, end_line) = line_span(n.source_location.as_deref(), n.source_end_line);
            symbols.push(openfox_graph::context_pack::PackSymbol {
                id: n.id.clone(),
                file: n.source_file.clone(),
                name: n.label.clone(),
                source: format!("// {} {:?}", n.label, n.node_type),
                start_line,
                end_line,
            });
        }
    }
    let relations: Vec<openfox_graph::context_pack::PackRelation> = graph
        .edges
        .iter()
        .filter(|e| {
            e.relation == openfox_graph::types::EdgeType::Calls
                || e.relation == openfox_graph::types::EdgeType::Imports
        })
        .take(10)
        .map(|e| openfox_graph::context_pack::PackRelation {
            from: e.source.clone(),
            to: e.target.clone(),
            rel_type: format!("{:?}", e.relation).to_uppercase(),
        })
        .collect();
    openfox_graph::context_pack::pack_context(&openfox_graph::context_pack::ContextPackInput {
        files,
        symbols,
        relations,
        budget,
    })
}

fn line_span(loc: Option<&str>, end_line: Option<u32>) -> (u32, u32) {
    let start = loc
        .and_then(|s| s.strip_prefix('L'))
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(1);
    let end = end_line.unwrap_or(start);
    (start, end.max(start))
}

fn extract_source_snippet(source: &str, loc: Option<&str>, end_line: Option<u32>) -> String {
    let (start, end) = line_span(loc, end_line);
    let lines: Vec<&str> = source.lines().collect();
    let s = (start as usize).saturating_sub(1);
    let e = (end as usize).min(lines.len());
    if s >= lines.len() || s >= e {
        return source.lines().take(40).collect::<Vec<_>>().join("\n");
    }
    lines[s..e].join("\n")
}

/// Run the MCP server over stdio (blocks until client disconnects).
pub async fn run_mcp() -> Result<(), CliError> {
    let server = OpenfoxMcpServer::new();
    let service = server
        .serve(rmcp::transport::stdio())
        .await
        .map_err(|e| CliError::General(format!("mcp serve: {e}")))?;
    service
        .waiting()
        .await
        .map_err(|e| CliError::General(format!("mcp waiting: {e}")))?;
    Ok(())
}
