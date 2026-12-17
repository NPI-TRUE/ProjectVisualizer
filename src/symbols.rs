//! Symbol index with tree-sitter: the definitions of a source file (functions, classes,
//! structs, methods...) and the resolution of `{path, symbol}` links to a line.
//!
//! Supported languages: Rust, Python, JavaScript/JSX, TypeScript/TSX, Go.

use std::path::Path;

use serde::Serialize;
use tree_sitter::{Language, Node, Parser};

/// Files larger than this are not parsed.
const MAX_BYTES: u64 = 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct Symbol {
    pub name: String,
    /// function, method, class, struct, enum, trait, interface, type, const, module, macro.
    pub kind: &'static str,
    /// Enclosing type / class / module, if any (e.g. the `impl` type of a Rust method).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// 1-based, inclusive.
    pub line: usize,
    pub end_line: usize,
}

#[cfg(test)]
impl Symbol {
    /// `Parent::name` or `name`.
    pub fn qualified(&self) -> String {
        match &self.parent {
            Some(p) => format!("{p}::{}", self.name),
            None => self.name.clone(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Lang {
    Rust,
    Python,
    JavaScript,
    TypeScript,
    Tsx,
    Go,
}

fn lang_for(path: &Path) -> Option<Lang> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "rs" => Lang::Rust,
        "py" | "pyi" => Lang::Python,
        "js" | "jsx" | "mjs" | "cjs" => Lang::JavaScript,
        "ts" | "mts" | "cts" => Lang::TypeScript,
        "tsx" => Lang::Tsx,
        "go" => Lang::Go,
        _ => return None,
    })
}

fn language(lang: Lang) -> Language {
    match lang {
        Lang::Rust => tree_sitter_rust::LANGUAGE.into(),
        Lang::Python => tree_sitter_python::LANGUAGE.into(),
        Lang::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
        Lang::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        Lang::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
        Lang::Go => tree_sitter_go::LANGUAGE.into(),
    }
}

/// True if pviz can extract symbols from this file.
pub fn supported(path: &Path) -> bool {
    lang_for(path).is_some()
}

/// Definitions of a file, in source order. `None` if the language is not supported or the
/// file cannot be read.
pub fn outline(path: &Path) -> Option<Vec<Symbol>> {
    let lang = lang_for(path)?;
    if std::fs::metadata(path).ok()?.len() > MAX_BYTES {
        return None;
    }
    let source = std::fs::read_to_string(path).ok()?;
    Some(outline_source(lang, &source))
}

fn outline_source(lang: Lang, source: &str) -> Vec<Symbol> {
    let mut parser = Parser::new();
    if parser.set_language(&language(lang)).is_err() {
        return Vec::new();
    }
    let Some(tree) = parser.parse(source, None) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    collect(lang, tree.root_node(), source.as_bytes(), None, &mut out);
    out
}

/// Finds a symbol by name: `name`, `Parent::name` or `Parent.name`.
pub fn find<'a>(symbols: &'a [Symbol], query: &str) -> Option<&'a Symbol> {
    let query = query.trim().trim_end_matches("()");
    let (parent, name) = match query.rfind("::").map(|i| (i, 2)).or_else(|| query.rfind('.').map(|i| (i, 1))) {
        Some((i, sep)) => (Some(&query[..i]), &query[i + sep..]),
        None => (None, query),
    };
    let candidates = symbols.iter().filter(|s| s.name == name);
    match parent {
        Some(p) => {
            let p = p.rsplit(['.', ':']).next().unwrap_or(p);
            candidates.into_iter().find(|s| s.parent.as_deref() == Some(p))
        }
        // Prefer top-level definitions for bare names.
        None => {
            let all: Vec<&Symbol> = candidates.collect();
            all.iter().find(|s| s.parent.is_none()).or(all.first()).copied()
        }
    }
}

fn text<'a>(node: Node, src: &'a [u8]) -> &'a str {
    node.utf8_text(src).unwrap_or("")
}

fn name_of(node: Node, src: &[u8]) -> Option<String> {
    let n = node.child_by_field_name("name")?;
    let t = text(n, src).trim();
    (!t.is_empty()).then(|| t.to_string())
}

/// Name of a type node without generics / references (`Foo<T>` → `Foo`, `*Foo` → `Foo`).
fn type_name(node: Node, src: &[u8]) -> Option<String> {
    if matches!(node.kind(), "type_identifier" | "identifier" | "primitive_type") {
        return Some(text(node, src).to_string());
    }
    if let Some(inner) = node.child_by_field_name("type").or_else(|| node.child_by_field_name("name")) {
        return type_name(inner, src);
    }
    let mut cursor = node.walk();
    node.named_children(&mut cursor).find_map(|c| type_name(c, src))
}

/// What a node defines: (kind, name, is a container whose children have it as parent,
/// descend into its children).
struct Def {
    kind: &'static str,
    name: Option<String>,
    container: bool,
    descend: bool,
}

fn def(lang: Lang, node: Node, src: &[u8], in_container: bool) -> Option<Def> {
    let func = if in_container { "method" } else { "function" };
    let leaf = |kind: &'static str| Def { kind, name: name_of(node, src), container: false, descend: false };
    let container = |kind: &'static str| Def { kind, name: name_of(node, src), container: true, descend: true };
    Some(match (lang, node.kind()) {
        (Lang::Rust, "function_item" | "function_signature_item") => leaf(func),
        (Lang::Rust, "struct_item") => leaf("struct"),
        (Lang::Rust, "union_item") => leaf("struct"),
        (Lang::Rust, "enum_item") => leaf("enum"),
        (Lang::Rust, "type_item") => leaf("type"),
        (Lang::Rust, "const_item" | "static_item") => leaf("const"),
        (Lang::Rust, "macro_definition") => leaf("macro"),
        (Lang::Rust, "trait_item") => container("trait"),
        // Only inline modules: `mod foo;` just declares a file.
        (Lang::Rust, "mod_item") if node.child_by_field_name("body").is_some() => container("module"),
        // `impl Foo` / `impl Trait for Foo`: methods belong to `Foo`; no symbol of its own.
        (Lang::Rust, "impl_item") => Def {
            kind: "impl",
            name: node.child_by_field_name("type").and_then(|t| type_name(t, src)),
            container: true,
            descend: true,
        },

        (Lang::Python, "function_definition") => leaf(func),
        (Lang::Python, "class_definition") => container("class"),

        (Lang::JavaScript | Lang::TypeScript | Lang::Tsx, kind) => match kind {
            "function_declaration" | "generator_function_declaration" | "function_signature" => leaf("function"),
            "method_definition" | "method_signature" | "abstract_method_signature" => leaf("method"),
            "class_declaration" | "abstract_class_declaration" | "class" => container("class"),
            "interface_declaration" => leaf("interface"),
            "type_alias_declaration" => leaf("type"),
            "enum_declaration" => leaf("enum"),
            "internal_module" | "module" => container("module"),
            // `const foo = () => {}` / `const Foo = class {}`
            "variable_declarator" => {
                let value = node.child_by_field_name("value")?;
                let kind = match value.kind() {
                    "arrow_function" | "function_expression" | "function" | "generator_function" => "function",
                    "class" => "class",
                    _ => return None,
                };
                let name = node.child_by_field_name("name").filter(|n| n.kind() == "identifier")?;
                Def { kind, name: Some(text(name, src).to_string()), container: false, descend: false }
            }
            _ => return None,
        },

        (Lang::Go, "function_declaration") => leaf("function"),
        (Lang::Go, "method_declaration") => leaf("method"),
        (Lang::Go, "type_spec") => leaf("type"),

        _ => return None,
    })
}

fn collect(lang: Lang, node: Node, src: &[u8], parent: Option<&str>, out: &mut Vec<Symbol>) {
    let mut cursor = node.walk();
    for child in node.named_children(&mut cursor) {
        let Some(d) = def(lang, child, src, parent.is_some()) else {
            // Not a definition (export statement, decorated definition, declaration list,
            // class body...): look inside. Function bodies are never reached this way.
            if !is_body_of_code(child.kind()) {
                collect(lang, child, src, parent, out);
            }
            continue;
        };
        let item_parent = if lang == Lang::Go && child.kind() == "method_declaration" {
            child.child_by_field_name("receiver").and_then(|r| type_name(r, src))
        } else {
            parent.map(str::to_string)
        };
        if d.kind != "impl"
            && let Some(name) = &d.name
        {
            out.push(Symbol {
                name: name.clone(),
                kind: d.kind,
                parent: item_parent,
                line: child.start_position().row + 1,
                end_line: child.end_position().row + 1,
            });
        }
        if d.descend {
            let own = if d.container { d.name.as_deref().or(parent) } else { parent };
            collect(lang, child, src, own, out);
        }
    }
}

/// Anonymous functions (e.g. callbacks at module level): definitions inside them are local,
/// not part of the outline. Named functions are leaves and are never descended into.
fn is_body_of_code(kind: &str) -> bool {
    matches!(kind, "arrow_function" | "function_expression" | "function" | "generator_function" | "func_literal")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(lang: Lang, src: &str) -> Vec<String> {
        outline_source(lang, src).iter().map(|s| format!("{}:{}@{}", s.kind, s.qualified(), s.line)).collect()
    }

    #[test]
    fn rust() {
        let src = "mod decl;\nstruct Foo;\nimpl<T> Bar for Foo {\n    fn run(&self) {\n        fn inner() {}\n    }\n}\nfn main() {}\nmod m { pub fn f() {} }\n";
        assert_eq!(
            names(Lang::Rust, src),
            ["struct:Foo@2", "method:Foo::run@4", "function:main@8", "module:m@9", "method:m::f@9"]
        );
    }

    #[test]
    fn python() {
        let src = "class A:\n    @property\n    def x(self):\n        def local(): pass\n\ndef build():\n    pass\n";
        assert_eq!(names(Lang::Python, src), ["class:A@1", "method:A::x@3", "function:build@6"]);
    }

    #[test]
    fn typescript() {
        let src = "export function App() { const f = () => 1; }\nexport const g = async () => 2;\nclass C { m() {} }\ninterface I {}\n";
        assert_eq!(
            names(Lang::Tsx, src),
            ["function:App@1", "function:g@2", "class:C@3", "method:C::m@3", "interface:I@4"]
        );
    }

    #[test]
    fn go() {
        let src = "package p\ntype S struct{}\nfunc (s *S) Run() {}\nfunc main() {}\n";
        assert_eq!(names(Lang::Go, src), ["type:S@2", "method:S::Run@3", "function:main@4"]);
    }

    #[test]
    fn find_qualified() {
        let syms = outline_source(Lang::Rust, "impl A { fn run() {} }\nimpl B { fn run() {} }\nfn run() {}\n");
        assert_eq!(find(&syms, "B::run").unwrap().line, 2);
        assert_eq!(find(&syms, "B.run").unwrap().line, 2);
        assert_eq!(find(&syms, "run").unwrap().line, 3);
        assert!(find(&syms, "C::run").is_none());
    }
}
