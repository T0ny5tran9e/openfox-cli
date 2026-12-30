use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Map;
use tree_sitter::{Node, Parser};

use crate::language::{self, Lang, LangSpec};
use crate::node_id::generate_node_id;
use crate::parse_cache::FileExtraction;
use crate::types::{ConfidenceLevel, EdgeType, KGEdge, KGNode, NodeType};

/// Diagnostic from extraction (parse failure, etc.). Never a panic.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtractDiagnostic {
    pub file: String,
    pub message: String,
}

/// Result of extracting one source file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExtractResult {
    pub nodes: Vec<KGNode>,
    pub edges: Vec<KGEdge>,
    pub diagnostics: Vec<ExtractDiagnostic>,
    #[serde(default)]
    pub import_bindings: Vec<ImportBinding>,
}

impl ExtractResult {
    pub fn parse_error_count(&self) -> usize {
        self.diagnostics.len()
    }
}

/// Extract a single file. Parse failures are recorded as diagnostics (file skipped loudly), never panic.
pub fn extract_source(path: &str, source: &str) -> ExtractResult {
    let Some(lang) = language::lang_for_path(path) else {
        return ExtractResult {
            nodes: Vec::new(),
            edges: Vec::new(),
            diagnostics: vec![ExtractDiagnostic {
                file: path.to_owned(),
                message: "unsupported language/extension".to_owned(),
            }],
            import_bindings: Vec::new(),
        };
    };
    let spec = language::spec(lang);
    let mut parser = Parser::new();
    let grammar = language::grammar(lang);
    if let Err(e) = parser.set_language(&grammar) {
        return ExtractResult {
            nodes: Vec::new(),
            edges: Vec::new(),
            diagnostics: vec![ExtractDiagnostic {
                file: path.to_owned(),
                message: format!("set_language failed: {e}"),
            }],
            import_bindings: Vec::new(),
        };
    }
    let Some(tree) = parser.parse(source, None) else {
        return ExtractResult {
            nodes: Vec::new(),
            edges: Vec::new(),
            diagnostics: vec![ExtractDiagnostic {
                file: path.to_owned(),
                message: "tree-sitter parse returned None".to_owned(),
            }],
            import_bindings: Vec::new(),
        };
    };

    let mut ctx = WalkCtx::new(path, source, spec);
    ctx.add_file_node();
    let root = tree.root_node();
    if root.has_error() {
        // Still extract what we can, but record diagnostic (file not silently dropped).
        ctx.diagnostics.push(ExtractDiagnostic {
            file: path.to_owned(),
            message: "syntax errors in source (partial extraction)".to_owned(),
        });
    }
    walk_node(root, &mut ctx, None);
    ctx.finish()
}

/// Convenience: extract and convert to FileExtraction for cache.
pub fn extract_to_file_extraction(path: &str, source: &str) -> FileExtraction {
    let r = extract_source(path, source);
    FileExtraction {
        nodes: r.nodes,
        edges: r.edges,
        diagnostics: r.diagnostics.into_iter().map(|d| d.message).collect(),
    }
}

struct WalkCtx<'a> {
    path: &'a str,
    source: &'a str,
    spec: LangSpec,
    nodes: Vec<KGNode>,
    edges: Vec<KGEdge>,
    diagnostics: Vec<ExtractDiagnostic>,
    /// stack of enclosing symbol node ids (function/method)
    stack: Vec<String>,
    /// dedupe nodes by id (keep first)
    seen_nodes: BTreeSet<String>,
    /// dedupe edges
    seen_edges: BTreeSet<String>,
    /// collected import bindings for this file: local_name -> (exported_name, source_module, symbol_type guess)
    import_bindings: Vec<ImportBinding>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportBinding {
    pub local_name: String,
    pub exported_name: String,
    pub module_specifier: String,
}

impl<'a> WalkCtx<'a> {
    fn new(path: &'a str, source: &'a str, spec: LangSpec) -> Self {
        Self {
            path,
            source,
            spec,
            nodes: Vec::new(),
            edges: Vec::new(),
            diagnostics: Vec::new(),
            stack: Vec::new(),
            seen_nodes: BTreeSet::new(),
            seen_edges: BTreeSet::new(),
            import_bindings: Vec::new(),
        }
    }

    fn file_id(&self) -> String {
        format!("File:{}", self.path)
    }

    fn add_file_node(&mut self) {
        let id = self.file_id();
        if self.seen_nodes.insert(id.clone()) {
            self.nodes.push(KGNode {
                id,
                label: self.path.rsplit('/').next().unwrap_or(self.path).to_owned(),
                node_type: NodeType::File,
                source_file: self.path.to_owned(),
                source_location: None,
                source_end_line: None,
                confidence_score: 1.0,
                properties: None,
            });
        }
    }

    fn node_text(&self, node: Node<'_>) -> &str {
        node.utf8_text(self.source.as_bytes()).unwrap_or("")
    }

    fn location(node: Node<'_>) -> String {
        format!("L{}", node.start_position().row + 1)
    }

    fn end_line(node: Node<'_>) -> u32 {
        (node.end_position().row + 1) as u32
    }

    fn push_node(
        &mut self,
        node_type: NodeType,
        name: &str,
        node: Node<'_>,
        confidence: f64,
    ) -> String {
        let id = generate_node_id(node_type, name, self.path, None);
        if self.seen_nodes.insert(id.clone()) {
            self.nodes.push(KGNode {
                id: id.clone(),
                label: name.to_owned(),
                node_type,
                source_file: self.path.to_owned(),
                source_location: Some(Self::location(node)),
                source_end_line: Some(Self::end_line(node)),
                confidence_score: confidence,
                properties: None,
            });
        }
        // CONTAINS from file (and from enclosing symbol? Keep simple: file contains top-level; also add contains from class to method)
        let parent = self.stack.last().cloned().unwrap_or_else(|| self.file_id());
        self.push_edge(
            &parent,
            &id,
            EdgeType::Contains,
            ConfidenceLevel::Extracted,
            0.95,
            node,
        );
        // also file contains it if nested (so graph is navigable)
        if parent != self.file_id() {
            self.push_edge(
                &self.file_id(),
                &id,
                EdgeType::Contains,
                ConfidenceLevel::Extracted,
                0.9,
                node,
            );
        }
        id
    }

    fn push_edge(
        &mut self,
        source: &str,
        target: &str,
        relation: EdgeType,
        confidence: ConfidenceLevel,
        confidence_score: f64,
        node: Node<'_>,
    ) {
        let key = format!(
            "{}::{}::{}::{}",
            source,
            target,
            relation.as_str(),
            Self::location(node)
        );
        if !self.seen_edges.insert(key) {
            return;
        }
        self.edges.push(KGEdge {
            source: source.to_owned(),
            target: target.to_owned(),
            relation,
            confidence,
            confidence_score,
            weight: None,
            source_file: Some(self.path.to_owned()),
            source_location: Some(Self::location(node)),
            properties: None,
        });
    }

    fn push_import_edge(&mut self, target: &str, module: &str, node: Node<'_>) {
        let source = self.file_id();
        let loc = Self::location(node);
        let key = format!("{}::{}::IMPORTS::{}", source, target, loc);
        if !self.seen_edges.insert(key) {
            return;
        }
        let mut props = Map::new();
        props.insert(
            "module".to_owned(),
            serde_json::Value::String(module.to_owned()),
        );
        self.edges.push(KGEdge {
            source,
            target: target.to_owned(),
            relation: EdgeType::Imports,
            confidence: ConfidenceLevel::Extracted,
            confidence_score: 0.95,
            weight: None,
            source_file: Some(self.path.to_owned()),
            source_location: Some(loc),
            properties: Some(props),
        });
    }

    fn finish(mut self) -> ExtractResult {
        // Deterministic ordering: sort nodes/edges canonically.
        self.nodes.sort_by(|a, b| {
            a.id.cmp(&b.id)
                .then(a.source_location.cmp(&b.source_location))
        });
        self.edges.sort_by(|a, b| {
            a.source
                .cmp(&b.source)
                .then(a.target.cmp(&b.target))
                .then(a.relation.as_str().cmp(b.relation.as_str()))
                .then(a.source_location.cmp(&b.source_location))
        });
        self.diagnostics
            .sort_by(|a, b| a.file.cmp(&b.file).then(a.message.cmp(&b.message)));
        self.import_bindings.sort_by(|a, b| {
            a.local_name
                .cmp(&b.local_name)
                .then(a.module_specifier.cmp(&b.module_specifier))
        });
        ExtractResult {
            nodes: self.nodes,
            edges: self.edges,
            diagnostics: self.diagnostics,
            import_bindings: self.import_bindings,
        }
    }
}

fn child_by_field<'a>(node: Node<'a>, field: &str) -> Option<Node<'a>> {
    node.child_by_field_name(field)
}

fn name_of<'a>(node: Node<'a>, ctx: &WalkCtx<'a>) -> Option<String> {
    // try "name" field
    if let Some(n) = child_by_field(node, "name") {
        let t = ctx.node_text(n).trim();
        if !t.is_empty() {
            return Some(t.to_owned());
        }
    }
    // fallback: first identifier-like child
    for i in 0..node.child_count() {
        if let Some(c) = node.child(i) {
            let k = c.kind();
            if k == "identifier"
                || k == "type_identifier"
                || k == "field_identifier"
                || k == "property_identifier"
                || k == "name"
            {
                let t = ctx.node_text(c).trim();
                if !t.is_empty() {
                    return Some(t.to_owned());
                }
            }
        }
    }
    None
}

fn has_ancestor_of_kind(node: Node<'_>, kinds: &[&str]) -> bool {
    let mut cur = node.parent();
    while let Some(p) = cur {
        if kinds.contains(&p.kind()) {
            return true;
        }
        cur = p.parent();
    }
    false
}

fn is_inside_function_body(node: Node<'_>) -> bool {
    // Heuristic: inside a function/method body (not at module/class decl level for var detection)
    let mut cur = node.parent();
    while let Some(p) = cur {
        match p.kind() {
            "function_declaration"
            | "function_definition"
            | "function_item"
            | "method_definition"
            | "method_declaration"
            | "arrow_function"
            | "function_expression"
            | "generator_function"
            | "generator_function_declaration" => return true,
            _ => {}
        }
        cur = p.parent();
    }
    false
}

fn walk_node(node: Node<'_>, ctx: &mut WalkCtx<'_>, _parent: Option<Node<'_>>) {
    let kind = node.kind();
    let spec = ctx.spec;

    // --- Interface declarations (TS/Java/Go type_spec interface handled below) ---
    if spec.interface_types.contains(&kind)
        && spec.lang != Lang::Go
        && let Some(name) = name_of(node, ctx)
    {
        ctx.push_node(NodeType::Interface, &name, node, 0.95);
        // don't return; still walk children for methods? interface methods not required
    }

    // --- Go type_spec: struct or interface ---
    if spec.lang == Lang::Go && kind == "type_spec" {
        // look at the type child
        let mut handled = false;
        for i in 0..node.child_count() {
            if let Some(c) = node.child(i) {
                match c.kind() {
                    "struct_type" => {
                        if let Some(name) = name_of(node, ctx) {
                            ctx.push_node(NodeType::Class, &name, node, 0.95);
                        }
                        handled = true;
                        break;
                    }
                    "interface_type" => {
                        if let Some(name) = name_of(node, ctx) {
                            ctx.push_node(NodeType::Interface, &name, node, 0.95);
                        }
                        handled = true;
                        break;
                    }
                    _ => {}
                }
            }
        }
        if handled {
            // walk children (methods won't be inside type_spec)
            for i in 0..node.child_count() {
                if let Some(c) = node.child(i) {
                    walk_node(c, ctx, Some(node));
                }
            }
            return;
        }
    }

    // --- Class/struct/enum declarations ---
    if spec.class_types.contains(&kind) {
        // Rust impl_item: name is the type being impl'd; can be `impl Foo {}` or `impl Trait for Foo {}`.
        let name = if spec.lang == Lang::Rust && kind == "impl_item" {
            rust_impl_name(node, ctx)
        } else {
            name_of(node, ctx)
        };
        if let Some(name) = name {
            let id = ctx.push_node(NodeType::Class, &name, node, 0.95);
            // walk children with class context
            ctx.stack.push(id);
            for i in 0..node.child_count() {
                if let Some(c) = node.child(i) {
                    walk_node(c, ctx, Some(node));
                }
            }
            ctx.stack.pop();
            return;
        }
    }
    if spec.struct_types.contains(&kind)
        && spec.lang == Lang::Rust
        && let Some(name) = name_of(node, ctx)
    {
        ctx.push_node(NodeType::Class, &name, node, 0.95);
    }
    if spec.enum_types.contains(&kind)
        && let Some(name) = name_of(node, ctx)
    {
        // Map enum to Class (closest node type we have; plan lists Class/Interface/...)
        ctx.push_node(NodeType::Class, &name, node, 0.95);
    }

    // --- Method definitions (distinct node, e.g. JS/TS method_definition, Go method_declaration) ---
    if spec.method_defs.contains(&kind)
        && let Some(name) = name_of(node, ctx)
    {
        let id = ctx.push_node(NodeType::Method, &name, node, 0.9);
        ctx.stack.push(id);
        for i in 0..node.child_count() {
            if let Some(c) = node.child(i) {
                walk_node(c, ctx, Some(node));
            }
        }
        ctx.stack.pop();
        return;
    }

    // --- Function definitions (maybe method via parent context) ---
    if spec.function_defs.contains(&kind) {
        let is_method =
            spec.method_via_parent && has_ancestor_of_kind(node, spec.method_parent_types);
        // For Rust function_item inside impl_item, method_via_parent is true.
        // For Python function_definition inside class_definition, also true.
        // Avoid double-counting: if it's a method_def kind handled above, skip (TS method_definition is in method_defs not function_defs? check: TS function_defs includes method_definition too - oops)
        let dominated_by_method = spec.method_defs.contains(&kind);
        if !dominated_by_method && let Some(name) = name_of(node, ctx) {
            let node_type = if is_method {
                NodeType::Method
            } else {
                NodeType::Function
            };
            let id = ctx.push_node(node_type, &name, node, 0.9);
            ctx.stack.push(id);
            for i in 0..node.child_count() {
                if let Some(c) = node.child(i) {
                    walk_node(c, ctx, Some(node));
                }
            }
            ctx.stack.pop();
            return;
        }
    }

    // --- Imports ---
    if spec.import_types.contains(&kind) {
        extract_import(node, ctx);
        // don't return; imports usually have no meaningful symbol children
    }

    // --- Variables / Const / Property ---
    if spec.variable_types.contains(&kind) {
        extract_variable(node, ctx);
    }

    // --- Calls ---
    if spec.call_types.contains(&kind) {
        extract_call(node, ctx);
        // fallthrough to walk children (nested calls)
    }

    // Recurse
    for i in 0..node.child_count() {
        if let Some(c) = node.child(i) {
            walk_node(c, ctx, Some(node));
        }
    }
}

fn rust_impl_name(node: Node<'_>, ctx: &WalkCtx<'_>) -> Option<String> {
    // impl Type { ... } or impl Trait for Type { ... }
    // Look for type_identifier / scoped_type_identifier / generic_type; prefer the one after 'for' if present.
    let mut saw_for = false;
    let mut last_type: Option<String> = None;
    let mut type_after_for: Option<String> = None;
    for i in 0..node.child_count() {
        if let Some(c) = node.child(i) {
            let k = c.kind();
            if k == "for" {
                saw_for = true;
            } else if k == "type_identifier"
                || k == "scoped_type_identifier"
                || k == "generic_type"
                || k == "primitive_type"
            {
                let t = ctx.node_text(c).trim().to_owned();
                if saw_for && type_after_for.is_none() {
                    type_after_for = Some(t.clone());
                }
                last_type = Some(t);
            }
        }
    }
    type_after_for.or(last_type)
}

fn extract_variable(node: Node<'_>, ctx: &mut WalkCtx<'_>) {
    let kind = node.kind();
    match ctx.spec.lang {
        Lang::Rust => extract_rust_variable(node, ctx, kind),
        Lang::TypeScript | Lang::JavaScript => extract_js_variable(node, ctx, kind),
        Lang::Python => extract_python_variable(node, ctx),
        Lang::Go => extract_go_variable(node, ctx, kind),
    }
}

fn extract_rust_variable(node: Node<'_>, ctx: &mut WalkCtx<'_>, kind: &str) {
    if kind == "const_item" || kind == "static_item" {
        if let Some(name) = name_of(node, ctx) {
            ctx.push_node(NodeType::Const, &name, node, 0.9);
        }
        return;
    }
    if kind == "let_declaration" {
        // only top-level/module-level lets? Usually lets are inside functions; skip local vars to avoid noise.
        if is_inside_function_body(node) {
            return;
        }
        if let Some(name) = name_of(node, ctx) {
            ctx.push_node(NodeType::Variable, &name, node, 0.8);
        }
    }
}

fn extract_js_variable(node: Node<'_>, ctx: &mut WalkCtx<'_>, kind: &str) {
    // lexical_declaration / variable_declaration contains variable_declarator children
    let is_const = ctx.node_text(node).trim_start().starts_with("const ");
    let is_top_level = !is_inside_function_body(node);
    // Walk declarators
    for i in 0..node.child_count() {
        if let Some(c) = node.child(i)
            && c.kind() == "variable_declarator"
        {
            let name = child_by_field(c, "name")
                .map(|n| ctx.node_text(n).trim().to_owned())
                .or_else(|| name_of(c, ctx));
            if let Some(name) = name {
                // Skip destructuring patterns that are not simple identifiers
                if !name
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '$')
                {
                    continue;
                }
                let node_type = if is_const {
                    NodeType::Const
                } else {
                    NodeType::Variable
                };
                // Only emit top-level vars/consts to keep signal high (matches "no speculative features")
                if is_top_level {
                    // if value is arrow_function/function_expression, emit as Function
                    if let Some(value) = child_by_field(c, "value") {
                        let vk = value.kind();
                        if vk == "arrow_function"
                            || vk == "function_expression"
                            || vk == "generator_function"
                        {
                            let id = ctx.push_node(NodeType::Function, &name, node, 0.9);
                            ctx.stack.push(id);
                            // walk the function body for calls
                            for j in 0..value.child_count() {
                                if let Some(vc) = value.child(j) {
                                    walk_node(vc, ctx, Some(value));
                                }
                            }
                            ctx.stack.pop();
                            continue;
                        }
                    }
                    ctx.push_node(node_type, &name, node, 0.85);
                } else if is_const {
                    // local consts not emitted (noise control) - but could be Property; skip
                    let _ = node_type;
                }
            }
        }
    }
    let _ = kind;
}

fn extract_python_variable(node: Node<'_>, ctx: &mut WalkCtx<'_>) {
    // assignment at module level => Variable/Const (heuristic: ALL_CAPS = Const)
    if is_inside_function_body(node) {
        return;
    }
    // left side
    let left = child_by_field(node, "left").or_else(|| node.child(0));
    if let Some(l) = left
        && l.kind() == "identifier"
    {
        let name = ctx.node_text(l).trim().to_owned();
        if name.is_empty() {
            return;
        }
        let is_const = name
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
            && name.chars().any(|c| c.is_ascii_alphabetic());
        let nt = if is_const {
            NodeType::Const
        } else {
            NodeType::Variable
        };
        ctx.push_node(nt, &name, node, 0.8);
    }
}

fn extract_go_variable(node: Node<'_>, ctx: &mut WalkCtx<'_>, kind: &str) {
    if is_inside_function_body(node) {
        return;
    }
    if kind == "const_declaration" {
        // collect const_spec names
        collect_go_specs(node, ctx, NodeType::Const);
        return;
    }
    if kind == "var_declaration" {
        collect_go_specs(node, ctx, NodeType::Variable);
        return;
    }
    if kind == "short_var_declaration" {
        // top-level short var is invalid Go but be tolerant
        if let Some(left) = child_by_field(node, "left") {
            collect_go_names(left, ctx, NodeType::Variable, node);
        }
    }
}

fn collect_go_specs(node: Node<'_>, ctx: &mut WalkCtx<'_>, nt: NodeType) {
    for i in 0..node.child_count() {
        if let Some(c) = node.child(i)
            && (c.kind() == "const_spec" || c.kind() == "var_spec")
        {
            // name field or first identifier
            if let Some(name_node) = child_by_field(c, "name") {
                collect_go_names(name_node, ctx, nt, c);
            } else {
                // fallback: identifiers before =
                for j in 0..c.child_count() {
                    if let Some(n) = c.child(j)
                        && n.kind() == "identifier"
                    {
                        let name = ctx.node_text(n).trim().to_owned();
                        if !name.is_empty() {
                            ctx.push_node(nt, &name, c, 0.85);
                        }
                    }
                }
            }
        }
    }
}

fn collect_go_names(node: Node<'_>, ctx: &mut WalkCtx<'_>, nt: NodeType, decl_node: Node<'_>) {
    if node.kind() == "identifier" {
        let name = ctx.node_text(node).trim().to_owned();
        if !name.is_empty() {
            ctx.push_node(nt, &name, decl_node, 0.85);
        }
        return;
    }
    // expression_list / identifier_list
    for i in 0..node.child_count() {
        if let Some(c) = node.child(i)
            && c.kind() == "identifier"
        {
            let name = ctx.node_text(c).trim().to_owned();
            if !name.is_empty() {
                ctx.push_node(nt, &name, decl_node, 0.85);
            }
        }
    }
}

fn extract_import(node: Node<'_>, ctx: &mut WalkCtx<'_>) {
    match ctx.spec.lang {
        Lang::Rust => extract_rust_import(node, ctx),
        Lang::TypeScript | Lang::JavaScript => extract_js_import(node, ctx),
        Lang::Python => extract_python_import(node, ctx),
        Lang::Go => extract_go_import(node, ctx),
    }
}

fn extract_rust_import(node: Node<'_>, ctx: &mut WalkCtx<'_>) {
    // use_declaration: capture the full path text as module; local name is last segment.
    // Examples: use std::collections::HashMap;  use crate::foo::{Bar, Baz};  use std::fmt::Display;
    let text = ctx.node_text(node).to_owned();
    // crude but effective: strip `use ` and trailing `;`
    let inner_owned = text
        .trim()
        .strip_prefix("use ")
        .unwrap_or(text.trim())
        .trim_end_matches(';')
        .trim()
        .to_owned();
    if inner_owned.is_empty() {
        return;
    }
    let inner = inner_owned.as_str();
    // handle grouped imports {A, B as C}
    if let Some(brace_start) = inner.find('{') {
        let base = inner[..brace_start]
            .trim()
            .trim_end_matches("::")
            .trim()
            .to_owned();
        let brace_end = inner.rfind('}').unwrap_or(inner.len());
        let inner_brace = inner[brace_start + 1..brace_end].to_owned();
        for part in inner_brace.split(',') {
            let part = part.trim();
            if part.is_empty() {
                continue;
            }
            let (exported, local) = if let Some((l, r)) = part.split_once(" as ") {
                (l.trim().to_owned(), r.trim().to_owned())
            } else {
                (part.to_owned(), part.to_owned())
            };
            if local.is_empty() {
                continue;
            }
            let module = if base.is_empty() {
                exported.clone()
            } else {
                format!("{base}::{exported}")
            };
            let target = generate_node_id(NodeType::Import, &module, ctx.path, None);
            ctx.push_node(NodeType::Import, &module, node, 0.95);
            ctx.push_import_edge(&target, &module, node);
            ctx.import_bindings.push(ImportBinding {
                local_name: local,
                exported_name: exported,
                module_specifier: base.clone(),
            });
        }
    } else {
        // simple path: use foo::bar::Baz; or use foo::bar::Baz as Qux;
        let (path_part, local_alias) = if let Some((l, r)) = inner.split_once(" as ") {
            (l.trim().to_owned(), Some(r.trim().to_owned()))
        } else {
            (inner.to_owned(), None)
        };
        let exported = path_part
            .rsplit("::")
            .next()
            .unwrap_or(&path_part)
            .trim()
            .to_owned();
        let local = local_alias.unwrap_or_else(|| exported.clone());
        if local.is_empty() {
            return;
        }
        let module = path_part.clone();
        let target = generate_node_id(NodeType::Import, &module, ctx.path, None);
        ctx.push_node(NodeType::Import, &module, node, 0.95);
        ctx.push_import_edge(&target, &module, node);
        let source_module = if let Some(idx) = path_part.rfind("::") {
            path_part[..idx].to_owned()
        } else {
            path_part.clone()
        };
        ctx.import_bindings.push(ImportBinding {
            local_name: local,
            exported_name: exported,
            module_specifier: source_module,
        });
    }
}

fn extract_js_import(node: Node<'_>, ctx: &mut WalkCtx<'_>) {
    // import_statement: get source
    let source_node = child_by_field(node, "source");
    let module = source_node
        .map(|n| {
            ctx.node_text(n)
                .trim()
                .trim_matches(|c| c == '\'' || c == '"')
                .to_owned()
        })
        .unwrap_or_default();
    if module.is_empty() {
        return;
    }
    let target = generate_node_id(NodeType::Import, &module, ctx.path, None);
    ctx.push_node(NodeType::Import, &module, node, 0.95);
    ctx.push_import_edge(&target, &module, node);

    // Walk import_clause for bindings
    for i in 0..node.child_count() {
        if let Some(c) = node.child(i)
            && c.kind() == "import_clause"
        {
            extract_js_import_clause(c, ctx, &module);
        }
    }
}

fn extract_js_import_clause(clause: Node<'_>, ctx: &mut WalkCtx<'_>, module: &str) {
    for i in 0..clause.child_count() {
        if let Some(c) = clause.child(i) {
            match c.kind() {
                "identifier" => {
                    // default import
                    let local = ctx.node_text(c).trim().to_owned();
                    if !local.is_empty() {
                        ctx.import_bindings.push(ImportBinding {
                            local_name: local,
                            exported_name: "default".to_owned(),
                            module_specifier: module.to_owned(),
                        });
                    }
                }
                "named_imports" => {
                    for j in 0..c.child_count() {
                        if let Some(spec) = c.child(j)
                            && spec.kind() == "import_specifier"
                        {
                            let name = child_by_field(spec, "name")
                                .map(|n| ctx.node_text(n).trim().to_owned());
                            let alias = child_by_field(spec, "alias")
                                .map(|n| ctx.node_text(n).trim().to_owned());
                            if let Some(imported) = name {
                                let local = alias.unwrap_or_else(|| imported.clone());
                                ctx.import_bindings.push(ImportBinding {
                                    local_name: local,
                                    exported_name: imported,
                                    module_specifier: module.to_owned(),
                                });
                            }
                        }
                    }
                }
                "namespace_import" => {
                    // * as name
                    for j in 0..c.child_count() {
                        if let Some(n) = c.child(j)
                            && n.kind() == "identifier"
                        {
                            let local = ctx.node_text(n).trim().to_owned();
                            if !local.is_empty() {
                                ctx.import_bindings.push(ImportBinding {
                                    local_name: local,
                                    exported_name: "*".to_owned(),
                                    module_specifier: module.to_owned(),
                                });
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

fn extract_python_import(node: Node<'_>, ctx: &mut WalkCtx<'_>) {
    let kind = node.kind();
    if kind == "import_statement" {
        // import os, sys
        for i in 0..node.child_count() {
            if let Some(c) = node.child(i) {
                if c.kind() == "dotted_name" {
                    let module = ctx.node_text(c).trim().to_owned();
                    let local = module.rsplit('.').next().unwrap_or(&module).to_owned();
                    let target = generate_node_id(NodeType::Import, &module, ctx.path, None);
                    ctx.push_node(NodeType::Import, &module, node, 0.95);
                    ctx.push_import_edge(&target, &module, node);
                    ctx.import_bindings.push(ImportBinding {
                        local_name: local,
                        exported_name: module.clone(),
                        module_specifier: module,
                    });
                } else if c.kind() == "aliased_import" {
                    // import foo as bar
                    let name =
                        child_by_field(c, "name").map(|n| ctx.node_text(n).trim().to_owned());
                    let alias =
                        child_by_field(c, "alias").map(|n| ctx.node_text(n).trim().to_owned());
                    if let Some(module) = name {
                        let local = alias.unwrap_or_else(|| {
                            module.rsplit('.').next().unwrap_or(&module).to_owned()
                        });
                        let target = generate_node_id(NodeType::Import, &module, ctx.path, None);
                        ctx.push_node(NodeType::Import, &module, node, 0.95);
                        ctx.push_import_edge(&target, &module, node);
                        ctx.import_bindings.push(ImportBinding {
                            local_name: local,
                            exported_name: module.clone(),
                            module_specifier: module,
                        });
                    }
                }
            }
        }
    } else if kind == "import_from_statement" {
        // from pathlib import Path
        let module_name = child_by_field(node, "module_name")
            .map(|n| ctx.node_text(n).trim().to_owned())
            .unwrap_or_default();
        let module = module_name.clone();
        let target_id = generate_node_id(NodeType::Import, &module, ctx.path, None);
        if !module.is_empty() {
            ctx.push_node(NodeType::Import, &module, node, 0.95);
            ctx.push_import_edge(&target_id, &module, node);
        }
        for i in 0..node.child_count() {
            if let Some(c) = node.child(i) {
                match c.kind() {
                    "dotted_name" => {
                        // could be module_name (already handled) or imported name
                        if child_by_field(node, "module_name").map(|n| n.id()) == Some(c.id()) {
                            continue;
                        }
                        let imported = ctx.node_text(c).trim().to_owned();
                        if imported.is_empty() {
                            continue;
                        }
                        ctx.import_bindings.push(ImportBinding {
                            local_name: imported.clone(),
                            exported_name: imported,
                            module_specifier: module.clone(),
                        });
                    }
                    "aliased_import" => {
                        let name =
                            child_by_field(c, "name").map(|n| ctx.node_text(n).trim().to_owned());
                        let alias =
                            child_by_field(c, "alias").map(|n| ctx.node_text(n).trim().to_owned());
                        if let Some(imported) = name {
                            let local = alias.unwrap_or_else(|| imported.clone());
                            ctx.import_bindings.push(ImportBinding {
                                local_name: local,
                                exported_name: imported,
                                module_specifier: module.clone(),
                            });
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

fn extract_go_import(node: Node<'_>, ctx: &mut WalkCtx<'_>) {
    // import_declaration may contain import_spec or import_spec_list
    fn one_spec(spec: Node<'_>, ctx: &mut WalkCtx<'_>, decl: Node<'_>) {
        // import_spec: name? path
        let path_node = child_by_field(spec, "path").or_else(|| {
            // fallback: string_literal child
            (0..spec.child_count()).find_map(|i| {
                spec.child(i).filter(|c| {
                    c.kind() == "interpreted_string_literal" || c.kind() == "raw_string_literal"
                })
            })
        });
        let Some(pn) = path_node else {
            return;
        };
        let module = ctx
            .node_text(pn)
            .trim()
            .trim_matches(|c| c == '"' || c == '`')
            .to_owned();
        if module.is_empty() {
            return;
        }
        let target = generate_node_id(NodeType::Import, &module, ctx.path, None);
        ctx.push_node(NodeType::Import, &module, decl, 0.95);
        ctx.push_import_edge(&target, &module, decl);
        // local name: alias or last path segment
        let alias = child_by_field(spec, "name").map(|n| ctx.node_text(n).trim().to_owned());
        let local =
            alias.unwrap_or_else(|| module.rsplit('/').next().unwrap_or(&module).to_owned());
        if local != "." && local != "_" {
            ctx.import_bindings.push(ImportBinding {
                local_name: local.clone(),
                exported_name: local,
                module_specifier: module,
            });
        }
    }

    for i in 0..node.child_count() {
        if let Some(c) = node.child(i) {
            match c.kind() {
                "import_spec" => one_spec(c, ctx, node),
                "import_spec_list" => {
                    for j in 0..c.child_count() {
                        if let Some(s) = c.child(j)
                            && s.kind() == "import_spec"
                        {
                            one_spec(s, ctx, node);
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

#[derive(Debug, Clone)]
struct CallSite {
    callee: String,
    receiver: Option<String>,
}

fn extract_call(node: Node<'_>, ctx: &mut WalkCtx<'_>) {
    let Some(site) = call_site(node, ctx) else {
        return;
    };
    let source = ctx.stack.last().cloned().unwrap_or_else(|| ctx.file_id());
    // Emit a raw/unresolved call edge; resolution happens in post-pass.
    // Use a placeholder target id based on callee name in-file.
    let target = generate_node_id(NodeType::Function, &site.callee, ctx.path, None);
    let mut props = Map::new();
    props.insert(
        "callee".to_owned(),
        serde_json::Value::String(site.callee.clone()),
    );
    if let Some(ref r) = site.receiver {
        props.insert("receiver".to_owned(), serde_json::Value::String(r.clone()));
    }
    // mark unresolved/raw; resolver will update
    props.insert(
        "tier".to_owned(),
        serde_json::Value::String("same-file".to_owned()),
    );
    let loc = WalkCtx::location(node);
    let key = format!("{}::{}::CALLS::{}", source, target, loc);
    if !ctx.seen_edges.insert(key) {
        return;
    }
    ctx.edges.push(KGEdge {
        source,
        target,
        relation: EdgeType::Calls,
        confidence: ConfidenceLevel::Extracted,
        confidence_score: 0.6, // raw; resolver upgrades
        weight: None,
        source_file: Some(ctx.path.to_owned()),
        source_location: Some(loc),
        properties: Some(props),
    });
}

fn call_site(node: Node<'_>, ctx: &WalkCtx<'_>) -> Option<CallSite> {
    let kind = node.kind();
    match ctx.spec.lang {
        Lang::Rust => rust_call_site(node, ctx, kind),
        Lang::TypeScript | Lang::JavaScript => js_call_site(node, ctx, kind),
        Lang::Python => python_call_site(node, ctx),
        Lang::Go => go_call_site(node, ctx),
    }
}

fn rust_call_site(node: Node<'_>, ctx: &WalkCtx<'_>, kind: &str) -> Option<CallSite> {
    if kind == "method_call_expression" {
        // receiver.name(args) — name field is method name; receiver is first child expression
        let method = child_by_field(node, "name").map(|n| ctx.node_text(n).trim().to_owned())?;
        let receiver = child_by_field(node, "receiver").map(|n| ctx.node_text(n).trim().to_owned());
        let recv_name = receiver.as_deref().and_then(simple_receiver_name);
        return Some(CallSite {
            callee: method,
            receiver: recv_name.map(|s| s.to_owned()),
        });
    }
    if kind != "call_expression" {
        return None;
    }
    let func = child_by_field(node, "function")?;
    match func.kind() {
        "identifier" => Some(CallSite {
            callee: ctx.node_text(func).trim().to_owned(),
            receiver: None,
        }),
        "scoped_identifier" | "generic_function" => {
            // e.g. Foo::new(), fmt::sprintf, HashMap::new
            // take last segment as callee, first as receiver-ish
            let text = ctx.node_text(func).trim();
            let base = text.split('<').next().unwrap_or(text);
            let parts: Vec<&str> = base.rsplit("::").collect();
            let callee = parts.first()?.trim().to_owned();
            let receiver = if parts.len() > 1 {
                Some(parts[1].trim().to_owned())
            } else {
                None
            };
            Some(CallSite { callee, receiver })
        }
        "field_expression" => {
            let field =
                child_by_field(func, "field").map(|n| ctx.node_text(n).trim().to_owned())?;
            let recv = child_by_field(func, "value").map(|n| ctx.node_text(n).trim().to_owned());
            let recv_name = recv.as_deref().and_then(simple_receiver_name);
            Some(CallSite {
                callee: field,
                receiver: recv_name.map(|s| s.to_owned()),
            })
        }
        _ => {
            // fallback: try text
            let text = ctx.node_text(func).trim();
            if text.is_empty() || text.len() > 120 {
                return None;
            }
            Some(CallSite {
                callee: text.rsplit("::").next().unwrap_or(text).to_owned(),
                receiver: None,
            })
        }
    }
}

fn js_call_site(node: Node<'_>, ctx: &WalkCtx<'_>, kind: &str) -> Option<CallSite> {
    if kind != "call_expression" && kind != "new_expression" {
        return None;
    }
    let func = child_by_field(node, "function").or_else(|| child_by_field(node, "constructor"))?;
    match func.kind() {
        "identifier" => Some(CallSite {
            callee: ctx.node_text(func).trim().to_owned(),
            receiver: None,
        }),
        "member_expression" => {
            let prop =
                child_by_field(func, "property").map(|n| ctx.node_text(n).trim().to_owned())?;
            let obj = child_by_field(func, "object").map(|n| ctx.node_text(n).trim().to_owned());
            let recv = obj.as_deref().and_then(simple_receiver_name);
            Some(CallSite {
                callee: prop,
                receiver: recv.map(|s| s.to_owned()),
            })
        }
        _ => None,
    }
}

fn python_call_site(node: Node<'_>, ctx: &WalkCtx<'_>) -> Option<CallSite> {
    if node.kind() != "call" {
        return None;
    }
    let func = child_by_field(node, "function")?;
    match func.kind() {
        "identifier" => Some(CallSite {
            callee: ctx.node_text(func).trim().to_owned(),
            receiver: None,
        }),
        "attribute" => {
            let attr =
                child_by_field(func, "attribute").map(|n| ctx.node_text(n).trim().to_owned())?;
            let obj = child_by_field(func, "object").map(|n| ctx.node_text(n).trim().to_owned());
            let recv = obj.as_deref().and_then(simple_receiver_name);
            Some(CallSite {
                callee: attr,
                receiver: recv.map(|s| s.to_owned()),
            })
        }
        _ => None,
    }
}

fn go_call_site(node: Node<'_>, ctx: &WalkCtx<'_>) -> Option<CallSite> {
    if node.kind() != "call_expression" {
        return None;
    }
    let func = child_by_field(node, "function")?;
    match func.kind() {
        "identifier" => Some(CallSite {
            callee: ctx.node_text(func).trim().to_owned(),
            receiver: None,
        }),
        "selector_expression" => {
            let field =
                child_by_field(func, "field").map(|n| ctx.node_text(n).trim().to_owned())?;
            let operand =
                child_by_field(func, "operand").map(|n| ctx.node_text(n).trim().to_owned());
            let recv = operand.as_deref().and_then(simple_receiver_name);
            Some(CallSite {
                callee: field,
                receiver: recv.map(|s| s.to_owned()),
            })
        }
        _ => None,
    }
}

fn simple_receiver_name(s: &str) -> Option<&str> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    // only simple identifiers (no parens/calls/chains) to avoid garbage
    if t.chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
    {
        Some(t)
    } else {
        None
    }
}

/// Resolve CALLS edges across a set of extracted files (in-place).
/// Builds export index + import map from all results, then applies two-pass resolution.
pub fn resolve_calls(results: &mut [ExtractResult]) {
    use crate::call_resolve::{
        apply_call_resolution, build_export_index, build_import_map, empty_receiver_types,
    };
    let all_nodes: Vec<KGNode> = results
        .iter()
        .flat_map(|r| r.nodes.iter().cloned())
        .collect();
    let export_index = build_export_index(&all_nodes);

    let mut bindings_by_file: std::collections::BTreeMap<String, Vec<ImportBinding>> =
        std::collections::BTreeMap::new();
    for r in results.iter() {
        if !r.import_bindings.is_empty() {
            // infer file from nodes
            let file = r
                .nodes
                .iter()
                .find(|n| n.node_type == NodeType::File)
                .map(|n| n.source_file.clone())
                .or_else(|| r.nodes.first().map(|n| n.source_file.clone()));
            if let Some(f) = file {
                bindings_by_file.insert(f, r.import_bindings.clone());
            }
        }
    }
    let import_map = build_import_map(&bindings_by_file, &export_index);
    let receiver_types = empty_receiver_types();

    for r in results.iter_mut() {
        let edges = std::mem::take(&mut r.edges);
        r.edges = apply_call_resolution(edges, &import_map, &export_index, &receiver_types);
        // re-sort deterministically after resolution
        r.edges.sort_by(|a, b| {
            a.source
                .cmp(&b.source)
                .then(a.target.cmp(&b.target))
                .then(a.relation.as_str().cmp(b.relation.as_str()))
                .then(a.source_location.cmp(&b.source_location))
        });
    }
}
