use std::path::Path;

/// Supported extraction languages (compile-time grammar registry, no dlopen).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Lang {
    Rust,
    TypeScript,
    JavaScript,
    Python,
    Go,
}

impl Lang {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::TypeScript => "typescript",
            Self::JavaScript => "javascript",
            Self::Python => "python",
            Self::Go => "go",
        }
    }
}

/// Detect language from file extension. Compile-time registry only.
pub fn lang_for_path(path: &str) -> Option<Lang> {
    let ext = Path::new(path).extension()?.to_str()?;
    match ext {
        "rs" => Some(Lang::Rust),
        "ts" | "tsx" => Some(Lang::TypeScript),
        "js" | "jsx" | "mjs" => Some(Lang::JavaScript),
        "py" | "pyi" => Some(Lang::Python),
        "go" => Some(Lang::Go),
        _ => None,
    }
}

/// Compile-time grammar for a language. No dlopen / no runtime loading.
pub fn grammar(lang: Lang) -> tree_sitter::Language {
    match lang {
        Lang::Rust => tree_sitter_rust::LANGUAGE.into(),
        Lang::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        Lang::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
        Lang::Python => tree_sitter_python::LANGUAGE.into(),
        Lang::Go => tree_sitter_go::LANGUAGE.into(),
    }
}

/// Node kinds that define symbols, per language.
#[derive(Debug, Clone, Copy)]
pub struct LangSpec {
    pub lang: Lang,
    pub function_defs: &'static [&'static str],
    pub method_defs: &'static [&'static str],
    /// If true, a function_def inside a class-like parent is a Method (Python-style).
    pub method_via_parent: bool,
    pub method_parent_types: &'static [&'static str],
    pub class_types: &'static [&'static str],
    pub interface_types: &'static [&'static str],
    /// Rust: struct/enum/trait treated as Class/Interface (best-effort mapping).
    pub struct_types: &'static [&'static str],
    pub enum_types: &'static [&'static str],
    pub import_types: &'static [&'static str],
    pub call_types: &'static [&'static str],
    pub member_call_types: &'static [&'static str],
    pub variable_types: &'static [&'static str],
    /// Name field name (common case "name").
    pub name_field: &'static str,
}

pub fn spec(lang: Lang) -> LangSpec {
    match lang {
        Lang::Rust => LangSpec {
            lang,
            function_defs: &["function_item"],
            method_defs: &[],
            method_via_parent: true,
            method_parent_types: &["impl_item"],
            class_types: &["impl_item"],
            interface_types: &["trait_item"],
            struct_types: &["struct_item", "union_item"],
            enum_types: &["enum_item"],
            import_types: &["use_declaration"],
            call_types: &["call_expression"],
            member_call_types: &["call_expression"],
            variable_types: &["let_declaration", "const_item", "static_item"],
            name_field: "name",
        },
        Lang::TypeScript => LangSpec {
            lang,
            function_defs: &[
                "function_declaration",
                "arrow_function",
                "function_expression",
                "generator_function_declaration",
                "generator_function",
            ],
            method_defs: &["method_definition", "method_signature"],
            method_via_parent: false,
            method_parent_types: &[],
            class_types: &["class_declaration", "class_expression"],
            interface_types: &["interface_declaration"],
            struct_types: &[],
            enum_types: &["enum_declaration"],
            import_types: &["import_statement"],
            call_types: &["call_expression", "new_expression"],
            member_call_types: &["call_expression", "new_expression"],
            variable_types: &["lexical_declaration", "variable_declaration"],
            name_field: "name",
        },
        Lang::JavaScript => LangSpec {
            lang,
            function_defs: &[
                "function_declaration",
                "arrow_function",
                "function_expression",
                "generator_function_declaration",
                "generator_function",
            ],
            method_defs: &["method_definition"],
            method_via_parent: false,
            method_parent_types: &[],
            class_types: &["class_declaration", "class_expression"],
            interface_types: &[],
            struct_types: &[],
            enum_types: &[],
            import_types: &["import_statement"],
            call_types: &["call_expression", "new_expression"],
            member_call_types: &["call_expression", "new_expression"],
            variable_types: &["lexical_declaration", "variable_declaration"],
            name_field: "name",
        },
        Lang::Python => LangSpec {
            lang,
            function_defs: &["function_definition"],
            method_defs: &[],
            method_via_parent: true,
            method_parent_types: &["class_definition"],
            class_types: &["class_definition"],
            interface_types: &[],
            struct_types: &[],
            enum_types: &[],
            import_types: &["import_statement", "import_from_statement"],
            call_types: &["call"],
            member_call_types: &["call"],
            variable_types: &["assignment"],
            name_field: "name",
        },
        Lang::Go => LangSpec {
            lang,
            function_defs: &["function_declaration"],
            method_defs: &["method_declaration"],
            method_via_parent: false,
            method_parent_types: &[],
            class_types: &[],
            interface_types: &["type_spec"], // interface_type handled specially
            struct_types: &["type_spec"],    // struct_type handled specially
            enum_types: &[],
            import_types: &["import_declaration"],
            call_types: &["call_expression"],
            member_call_types: &["call_expression"],
            variable_types: &[
                "var_declaration",
                "short_var_declaration",
                "const_declaration",
            ],
            name_field: "name",
        },
    }
}
