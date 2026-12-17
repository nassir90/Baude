//! Where a line of Python is (codeview.python_context, P224-2): the classes and functions around it, outermost first
//! (a code page's breadcrumbs: module › class A › def f), and the class it belongs to (or, for a plain function, a
//! class of this module its signature names: "Related class") with its bases, decorators, the first paragraph of its
//! docstring, its lines and its members (each a chip to jump to). Read with Python's own grammar (tree-sitter's).

use tree_sitter::{Node, Parser};

/// A class or function around the line: its kind ("class", "def"), its name, the line it's on (1-based).
#[derive(Clone, Debug, PartialEq)]
pub struct Crumb {
    pub kind: &'static str,
    pub name: String,
    pub line: usize,
}

/// The class a line belongs to (Python's dict of it).
#[derive(Clone, Debug, PartialEq)]
pub struct Class {
    pub name: String,
    pub bases: Vec<String>,
    pub decorators: Vec<String>,
    /// Its docstring's first paragraph, its lines joined.
    pub doc: String,
    /// Its first line (its first decorator's) and its last (1-based).
    pub start: usize,
    pub end: usize,
    /// Its members in order: ("def", "f()", line), ("field", "x", line), ("attr", "Y", line), ("class", "Inner", line).
    pub members: Vec<Crumb>,
    /// Not the line's own class: one a plain function's signature names.
    pub related: bool,
}

/// Whether path is Python's (python_context reads it).
pub fn is_python(path: &str) -> bool {
    path.ends_with(".py") || path.ends_with(".pyi")
}

/// line's (1-based) context in text: its crumbs, and its class. Nothing for text that isn't Python.
pub fn python_context(text: &str, line: usize) -> (Vec<Crumb>, Option<Class>) {
    let mut parser = Parser::new();
    if parser.set_language(&tree_sitter_python::LANGUAGE.into()).is_err() {
        return (Vec::new(), None);
    }
    let Some(tree) = parser.parse(text, None) else { return (Vec::new(), None) };
    let root = tree.root_node();
    // (a file that doesn't parse: none, as ast.parse's SyntaxError)
    if root.has_error() && !root.children(&mut root.walk()).any(|n| definition(n).is_some()) {
        return (Vec::new(), None);
    }
    let src = text.as_bytes();
    // (down through the definitions around the line, outermost first)
    let mut chain: Vec<(Node, Node)> = Vec::new(); // (the definition, its decorated wrapper or itself)
    let mut node = root;
    loop {
        let next = body_children(node).into_iter().find_map(|child| {
            let (def, outer) = definition(child)?;
            let (start, end) = (outer.start_position().row + 1, def.end_position().row + 1);
            (start <= line && line <= end).then_some((def, outer))
        });
        let Some((def, outer)) = next else { break };
        chain.push((def, outer));
        node = def;
    }
    let crumbs: Vec<Crumb> = chain
        .iter()
        .map(|(def, _)| Crumb { kind: kind(*def), name: name(*def, src), line: def.start_position().row + 1 })
        .collect();
    let mut cls = chain.iter().rev().find(|(d, _)| d.kind() == "class_definition").copied();
    let mut related = false;
    // (a plain function: a class of this module named in its signature, its parameters' types or its return's)
    if cls.is_none()
        && let Some((func, _)) = chain.last().copied()
    {
        let top: Vec<(Node, Node)> = body_children(root)
            .into_iter()
            .filter_map(definition)
            .filter(|(d, _)| d.kind() == "class_definition")
            .collect();
        let named = signature_names(func, src);
        cls = named.iter().find_map(|n| top.iter().find(|(d, _)| name(*d, src) == *n).copied());
        related = cls.is_some();
    }
    let Some((class, outer)) = cls else { return (crumbs, None) };
    let decorators = decorators(outer, src);
    let start = outer.start_position().row + 1;
    let bases = class
        .child_by_field_name("superclasses")
        .map(|args| {
            let mut c = args.walk();
            args.named_children(&mut c).filter(|n| n.kind() != "comment").map(|n| text_of(n, src).to_owned()).collect()
        })
        .unwrap_or_default();
    let class_out = Class {
        name: name(class, src),
        bases,
        decorators,
        doc: docstring(class, src),
        start,
        end: class.end_position().row + 1,
        members: members(class, src),
        related,
    };
    (crumbs, Some(class_out))
}

fn text_of<'a>(node: Node, src: &'a [u8]) -> &'a str {
    node.utf8_text(src).unwrap_or_default()
}

/// A statement's definition (a class or function, decorated or not): (the definition, what it's wrapped in or
/// itself).
fn definition(node: Node) -> Option<(Node, Node)> {
    match node.kind() {
        "class_definition" | "function_definition" => Some((node, node)),
        "decorated_definition" => node.child_by_field_name("definition").map(|d| (d, node)),
        _ => None,
    }
}

/// The statements of a module or of a definition's body.
fn body_children(node: Node) -> Vec<Node> {
    let block = if node.kind() == "module" { Some(node) } else { node.child_by_field_name("body") };
    let Some(block) = block else { return Vec::new() };
    let mut c = block.walk();
    block.named_children(&mut c).collect()
}

fn kind(def: Node) -> &'static str {
    if def.kind() == "class_definition" { "class" } else { "def" }
}

fn name(def: Node, src: &[u8]) -> String {
    def.child_by_field_name("name").map(|n| text_of(n, src).to_owned()).unwrap_or_default()
}

/// A decorated definition's decorators, each as written after its @.
fn decorators(outer: Node, src: &[u8]) -> Vec<String> {
    if outer.kind() != "decorated_definition" {
        return Vec::new();
    }
    let mut c = outer.walk();
    outer
        .named_children(&mut c)
        .filter(|n| n.kind() == "decorator")
        .map(|d| text_of(d, src).trim_start_matches('@').trim().to_owned())
        .collect()
}

/// The names in a function's parameters' types and its return's (ast.walk's Names over the annotations).
fn signature_names(func: Node, src: &[u8]) -> Vec<String> {
    let mut types = Vec::new();
    if let Some(params) = func.child_by_field_name("parameters") {
        let mut c = params.walk();
        for p in params.named_children(&mut c) {
            if matches!(p.kind(), "typed_parameter" | "typed_default_parameter")
                && let Some(t) = p.child_by_field_name("type")
            {
                types.push(t);
            }
        }
    }
    if let Some(r) = func.child_by_field_name("return_type") {
        types.push(r);
    }
    let mut names = Vec::new();
    for t in types {
        identifiers(t, src, &mut names);
    }
    names
}

fn identifiers(node: Node, src: &[u8], out: &mut Vec<String>) {
    if node.kind() == "identifier" {
        out.push(text_of(node, src).to_owned());
    }
    let mut c = node.walk();
    for child in node.children(&mut c) {
        identifiers(child, src, out);
    }
}

/// A class's members (Python's: its methods, its annotated fields, its other names assigned, its inner classes).
fn members(class: Node, src: &[u8]) -> Vec<Crumb> {
    let mut out = Vec::new();
    for item in body_children(class) {
        let line = item.start_position().row + 1;
        if let Some((def, _)) = definition(item) {
            let n = name(def, src);
            out.push(if def.kind() == "class_definition" {
                Crumb { kind: "class", name: n, line: def.start_position().row + 1 }
            } else {
                Crumb { kind: "def", name: format!("{n}()"), line: def.start_position().row + 1 }
            });
            continue;
        }
        if item.kind() != "expression_statement" {
            continue;
        }
        let Some(assign) = item.named_child(0).filter(|n| n.kind() == "assignment") else { continue };
        let Some(left) = assign.child_by_field_name("left") else { continue };
        if assign.child_by_field_name("type").is_some() {
            if left.kind() == "identifier" {
                out.push(Crumb { kind: "field", name: text_of(left, src).to_owned(), line });
            }
            continue;
        }
        // (a = b = 1: each target a name (Python's targets); a, b = …: not names (a tuple))
        let mut target = Some(assign);
        while let Some(a) = target {
            if let Some(l) = a.child_by_field_name("left")
                && l.kind() == "identifier"
            {
                out.push(Crumb { kind: "attr", name: text_of(l, src).to_owned(), line });
            }
            target = a.child_by_field_name("right").filter(|r| r.kind() == "assignment");
        }
    }
    out
}

/// A class's docstring's first paragraph, its lines joined (ast.get_docstring, cleaned, split at a blank line).
fn docstring(class: Node, src: &[u8]) -> String {
    let Some(first) = body_children(class).into_iter().next() else { return String::new() };
    if first.kind() != "expression_statement" {
        return String::new();
    }
    let Some(s) = first.named_child(0).filter(|n| n.kind() == "string") else { return String::new() };
    // (its words: the string's content, its quotes and prefix left out)
    let mut c = s.walk();
    let body: String = s
        .named_children(&mut c)
        .filter(|n| n.kind() == "string_content")
        .map(|n| text_of(n, src))
        .collect();
    let lines: Vec<&str> = body.lines().map(str::trim).collect();
    let cleaned = lines.join("\n");
    let cleaned = cleaned.trim();
    cleaned.split("\n\n").next().unwrap_or_default().replace('\n', " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRC: &str = r#"import os


@dataclass
class Point(Base, Mixin):
    """A point on the plane.

    More about it."""

    x: int = 0
    LIMIT = OTHER = 5

    def norm(self) -> float:
        return 0.0

    class Inner:
        pass


def move(p: Point, by: int) -> None:
    pass


def plain():
    pass
"#;

    #[test]
    fn a_method_line_has_its_class_and_crumbs() {
        let (crumbs, cls) = python_context(SRC, 14);
        assert_eq!(crumbs.iter().map(|c| (c.kind, c.name.as_str(), c.line)).collect::<Vec<_>>(), vec![("class", "Point", 5), ("def", "norm", 13)]);
        let cls = cls.unwrap();
        assert_eq!(cls.name, "Point");
        assert_eq!(cls.bases, vec!["Base", "Mixin"]);
        assert_eq!(cls.decorators, vec!["dataclass"]);
        assert_eq!(cls.doc, "A point on the plane.");
        assert_eq!((cls.start, cls.end), (4, 17));
        assert!(!cls.related);
        let members: Vec<_> = cls.members.iter().map(|m| (m.kind, m.name.as_str(), m.line)).collect();
        assert_eq!(
            members,
            vec![("field", "x", 10), ("attr", "LIMIT", 11), ("attr", "OTHER", 11), ("def", "norm()", 13), ("class", "Inner", 16)]
        );
    }

    #[test]
    fn a_plain_function_is_related_to_a_class_its_signature_names() {
        let (crumbs, cls) = python_context(SRC, 21);
        assert_eq!(crumbs.len(), 1);
        assert_eq!(crumbs[0].name, "move");
        let cls = cls.unwrap();
        assert!(cls.related && cls.name == "Point");
        let (crumbs, cls) = python_context(SRC, 25);
        assert_eq!(crumbs[0].name, "plain");
        assert!(cls.is_none());
        // (outside any definition)
        assert_eq!(python_context(SRC, 1), (Vec::new(), None));
        assert!(is_python("a/b.py") && is_python("x.pyi") && !is_python("a.rs"));
    }
}
