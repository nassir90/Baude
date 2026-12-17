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

/// A Python file read once (its tree), for each line asked of it after (a code page's member clicked: no reading
/// a big file again).
pub struct PythonFile {
    tree: tree_sitter::Tree,
}

impl PythonFile {
    pub fn parse(text: &str) -> Option<Self> {
        let mut parser = Parser::new();
        parser.set_language(&tree_sitter_python::LANGUAGE.into()).ok()?;
        Some(Self { tree: parser.parse(text, None)? })
    }

    /// line's (1-based) context in text (the text it was read from).
    pub fn context(&self, text: &str, line: usize) -> (Vec<Crumb>, Option<Class>) {
        context_in(&self.tree, text, line)
    }
}

/// line's (1-based) context in text: its crumbs, and its class. Nothing for text that isn't Python.
pub fn python_context(text: &str, line: usize) -> (Vec<Crumb>, Option<Class>) {
    PythonFile::parse(text).map(|f| f.context(text, line)).unwrap_or_default()
}

fn context_in(tree: &tree_sitter::Tree, text: &str, line: usize) -> (Vec<Crumb>, Option<Class>) {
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
        // (a name defined twice: its last, as the module's dict keeps)
        cls = named.iter().find_map(|n| top.iter().rev().find(|(d, _)| name(*d, src) == *n).copied());
        related = cls.is_some();
    }
    let Some((class, outer)) = cls else { return (crumbs, None) };
    let decorators = decorators(outer, src);
    let start = outer.start_position().row + 1;
    let bases = class
        .child_by_field_name("superclasses")
        .map(|args| {
            let mut c = args.walk();
            // (its bases only, as ast's ClassDef.bases: not metaclass=…, nor *bases)
            args.named_children(&mut c)
                .filter(|n| !matches!(n.kind(), "comment" | "keyword_argument" | "list_splat" | "dictionary_splat"))
                .map(|n| text_of(n, src).to_owned())
                .collect()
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
        let all: Vec<Node> = params.named_children(&mut c).collect();
        // (ast's args.args and kwonlyargs: not those before a / (posonlyargs), nor *args: and **kw:)
        let from = all.iter().position(|p| p.kind() == "positional_separator").map_or(0, |at| at + 1);
        for p in &all[from..] {
            let splat = {
                let mut c = p.walk();
                p.named_children(&mut c).any(|n| matches!(n.kind(), "list_splat_pattern" | "dictionary_splat_pattern"))
            };
            if matches!(p.kind(), "typed_parameter" | "typed_default_parameter")
                && !splat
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

/// The names in an annotation, as ast.walk finds Names: an attribute's object, not its attribute (mod.Point: mod).
fn identifiers(node: Node, src: &[u8], out: &mut Vec<String>) {
    if node.kind() == "identifier" {
        out.push(text_of(node, src).to_owned());
        return;
    }
    if node.kind() == "attribute" {
        if let Some(object) = node.child_by_field_name("object") {
            identifiers(object, src, out);
        }
        return;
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

/// A class's docstring's first paragraph, its lines joined (ast.get_docstring, cleaned as inspect.cleandoc does, split
/// at a blank line). Not a bytes or f-string (not a docstring to ast).
fn docstring(class: Node, src: &[u8]) -> String {
    let Some(first) = body_children(class).into_iter().next() else { return String::new() };
    if first.kind() != "expression_statement" {
        return String::new();
    }
    let Some(expr) = first.named_child(0) else { return String::new() };
    let strings: Vec<Node> = match expr.kind() {
        "string" => vec![expr],
        // ("a" "b": one docstring, ab)
        "concatenated_string" => {
            let mut c = expr.walk();
            expr.named_children(&mut c).filter(|n| n.kind() == "string").collect()
        }
        _ => return String::new(),
    };
    let mut body = String::new();
    for s in strings {
        let mut c = s.walk();
        for part in s.named_children(&mut c) {
            match part.kind() {
                "string_start" if text_of(part, src).chars().any(|ch| matches!(ch, 'b' | 'B' | 'f' | 'F')) => return String::new(),
                "string_content" => body.push_str(text_of(part, src)),
                _ => {}
            }
        }
    }
    let cleaned = cleandoc(&body);
    cleaned.split("\n\n").next().unwrap_or_default().replace('\n', " ")
}

/// inspect.cleandoc: tabs expanded, the first line's leading space gone, the rest's common indent gone, blank lines at
/// either end gone.
fn cleandoc(doc: &str) -> String {
    let expanded = doc.replace('\t', "        ");
    let mut lines: Vec<&str> = expanded.split('\n').collect();
    let margin = lines
        .iter()
        .skip(1)
        .filter(|l| !l.trim().is_empty())
        .map(|l| l.len() - l.trim_start().len())
        .min()
        .unwrap_or(0);
    let mut out: Vec<String> = Vec::with_capacity(lines.len());
    if let Some(first) = lines.first_mut() {
        out.push(first.trim_start().to_owned());
    }
    for l in lines.iter().skip(1) {
        out.push(l.get(margin..).unwrap_or("").to_owned());
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    while out.first().is_some_and(|l| l.trim().is_empty()) {
        out.remove(0);
    }
    out.join("\n")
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

    #[test]
    fn bases_signatures_and_docstrings_as_ast_reads_them() {
        let src = "class A(B, metaclass=M):\n    \"Part \" \"one.\"\n    def f(self):\n        pass\n\n\nclass P:\n    b\"not a doc\"\n\n\ndef star(*ps: P, **kw: P):\n    pass\n\n\ndef only(p: P, /):\n    pass\n\n\ndef dotted(x: mod.P):\n    pass\n\n\ndef kw(*, q: P):\n    pass\n";
        let (_, a) = python_context(src, 4);
        let a = a.unwrap();
        assert_eq!(a.bases, vec!["B"]);
        assert_eq!(a.doc, "Part one.");
        let p = python_context(src, 8).1.unwrap();
        assert_eq!(p.doc, "");
        // (*ps: P, **kw: P, before /, mod.P: no related class; a keyword-only one: P)
        for line in [12, 16, 20] {
            assert!(python_context(src, line).1.is_none(), "line {line}");
        }
        assert_eq!(python_context(src, 24).1.map(|c| c.name), Some("P".to_owned()));
        // (cleandoc: the common indent gone, a deeper one kept)
        assert_eq!(cleandoc("Top.\n    a\n      b\n"), "Top.\na\n  b");
    }
}
