//! A file read as code in a tab beside the chat (CodeView.page; codeview.CodePage, CodeView, FindInText,
//! python_context; windowsignal.show_code, codeview.open_remote_file): what it shows (the folder it's in, for Python
//! where the line is, module › class › def, and the class around it or that its function names, with its members), the
//! file read from this machine or from its chat's host, its find (every match, "3 of 12", 5000 at most), the code's
//! own zoom (code_zoom) and wrap (code_wrap), and the editor that opens it (markdownview.editor_command).

use std::ops::Range;

use base64::Engine;
use serde_json::json;
use tree_sitter::{Node, Parser};

use crate::{
    copy::say,
    desktop::pretty_path,
    find::{Match, find_upto},
    tabs::{Tab, Tabs},
    transcript::highlight::{self, Tok},
};

/// Bigger files aren't read as code (CODE_LIMIT).
pub const CODE_LIMIT: usize = 4 * 1024 * 1024;
/// A host's file's first part read, to see what it is (REMOTE_PROBE_LIMIT).
pub const REMOTE_PROBE_LIMIT: usize = 64 * 1024;
/// A host's file's later parts, each (read_file_all's chunk).
pub const CHUNK: usize = 512 * 1024;
/// Matches shaded at most (FindInText.MATCH_LIMIT).
pub const MATCH_LIMIT: usize = 5000;
/// Lines either side of the marked one coloured first (CodeView._spans_ready).
pub const NEAR: usize = 150;

/// A class or def around the line: its kind ("class", "def"), name and first line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Crumb {
    pub kind: &'static str,
    pub name: String,
    pub line: usize,
}

/// A member of a class: "def" (name()), "field" (annotated), "attr", "class"; and its line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub kind: &'static str,
    pub name: String,
    pub line: usize,
}

/// The class a line's in, or (a plain function) the one of this module its signature names.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Class {
    pub name: String,
    pub bases: Vec<String>,
    pub decorators: Vec<String>,
    /// Its docstring's first paragraph, on one line.
    pub doc: String,
    /// Its lines, its decorators' included.
    pub start: usize,
    pub end: usize,
    pub members: Vec<Member>,
    /// Named by the function's signature, not around it (not shaded).
    pub related: bool,
}

/// For a line of Python: the classes and functions around it (outermost first) and its class (python_context). Nothing
/// for code that doesn't parse.
pub fn python_context(text: &str, line: usize) -> (Vec<Crumb>, Option<Class>) {
    let mut parser = Parser::new();
    if parser.set_language(&tree_sitter_python::LANGUAGE.into()).is_err() {
        return (Vec::new(), None);
    }
    let Some(tree) = parser.parse(text, None) else { return (Vec::new(), None) };
    let root = tree.root_node();
    if root.has_error() {
        return (Vec::new(), None);
    }
    let src = text.as_bytes();
    // (each def around the line: (its whole node, decorators and all; its definition))
    let mut chain: Vec<(Node, Node)> = Vec::new();
    let mut node = root;
    'down: loop {
        let body = if node.kind() == "module" { Some(node) } else { definition(node).child_by_field_name("body") };
        let Some(body) = body else { break };
        let mut walk = body.walk();
        for child in body.named_children(&mut walk) {
            let def = definition(child);
            if !matches!(def.kind(), "class_definition" | "function_definition") {
                continue;
            }
            let (start, end) = (child.start_position().row + 1, child.end_position().row + 1);
            if (start..=end).contains(&line) {
                chain.push((child, def));
                node = child;
                continue 'down;
            }
        }
        break;
    }
    let crumbs = chain
        .iter()
        .map(|(_, def)| Crumb {
            kind: if def.kind() == "class_definition" { "class" } else { "def" },
            name: name_of(*def, src),
            line: def.start_position().row + 1,
        })
        .collect();
    let mut cls = chain.iter().rev().find(|(_, d)| d.kind() == "class_definition").copied();
    let mut related = false;
    if cls.is_none()
        && let Some((_, function)) = chain.last()
    {
        // (a plain function: a class of this module named in its signature)
        let mut walk = root.walk();
        let top: Vec<(Node, Node)> = root
            .named_children(&mut walk)
            .map(|c| (c, definition(c)))
            .filter(|(_, d)| d.kind() == "class_definition")
            .collect();
        cls = signature_names(*function, src)
            .iter()
            .find_map(|n| top.iter().find(|(_, d)| name_of(*d, src) == *n).copied());
        related = cls.is_some();
    }
    let Some((whole, def)) = cls else { return (crumbs, None) };
    let mut members = Vec::new();
    let mut doc = String::new();
    if let Some(body) = def.child_by_field_name("body") {
        let mut walk = body.walk();
        for (i, item) in body.named_children(&mut walk).enumerate() {
            let inner = definition(item);
            let at = inner.start_position().row + 1;
            match inner.kind() {
                "function_definition" => members.push(Member { kind: "def", name: format!("{}()", name_of(inner, src)), line: at }),
                "class_definition" => members.push(Member { kind: "class", name: name_of(inner, src), line: at }),
                "expression_statement" => {
                    let Some(first) = inner.named_child(0) else { continue };
                    if i == 0 && first.kind() == "string" {
                        doc = docstring(text_of(first, src));
                    }
                    if first.kind() == "assignment" {
                        members.extend(assigned(first, src, at));
                    }
                }
                _ => {}
            }
        }
    }
    let decorators: Vec<String> = decorators_of(whole, src);
    let bases = def
        .child_by_field_name("superclasses")
        .map(|args| {
            let mut walk = args.walk();
            args.named_children(&mut walk)
                .filter(|a| !matches!(a.kind(), "keyword_argument" | "comment" | "list_splat" | "dictionary_splat"))
                .map(|a| text_of(a, src).to_owned())
                .collect()
        })
        .unwrap_or_default();
    let class = Class {
        name: name_of(def, src),
        bases,
        decorators,
        doc,
        start: whole.start_position().row + 1,
        end: whole.end_position().row + 1,
        members,
        related,
    };
    (crumbs, Some(class))
}

/// A decorated definition's definition; anything else itself.
fn definition(node: Node) -> Node {
    if node.kind() == "decorated_definition" {
        node.child_by_field_name("definition").unwrap_or(node)
    } else {
        node
    }
}

fn text_of<'a>(node: Node, src: &'a [u8]) -> &'a str {
    node.utf8_text(src).unwrap_or_default()
}

fn name_of(def: Node, src: &[u8]) -> String {
    def.child_by_field_name("name").map(|n| text_of(n, src).to_owned()).unwrap_or_default()
}

fn decorators_of(whole: Node, src: &[u8]) -> Vec<String> {
    if whole.kind() != "decorated_definition" {
        return Vec::new();
    }
    let mut walk = whole.walk();
    whole
        .named_children(&mut walk)
        .filter(|c| c.kind() == "decorator")
        .map(|d| text_of(d, src).trim_start_matches('@').trim().to_owned())
        .collect()
}

/// An assignment's names (ast's Assign targets that are names, each; AnnAssign's one as a field).
fn assigned(assignment: Node, src: &[u8], line: usize) -> Vec<Member> {
    let mut out = Vec::new();
    let mut at = Some(assignment);
    while let Some(a) = at.filter(|a| a.kind() == "assignment") {
        let Some(left) = a.child_by_field_name("left") else { break };
        let typed = a.child_by_field_name("type").is_some();
        if left.kind() == "identifier" {
            out.push(Member { kind: if typed { "field" } else { "attr" }, name: text_of(left, src).to_owned(), line });
        }
        if typed {
            break;
        }
        at = a.child_by_field_name("right");
    }
    out
}

/// The names a function's signature's annotations use (its parameters', then its return's), in order.
fn signature_names(function: Node, src: &[u8]) -> Vec<String> {
    let mut types = Vec::new();
    if let Some(params) = function.child_by_field_name("parameters") {
        let mut walk = params.walk();
        let all: Vec<Node> = params.named_children(&mut walk).collect();
        // (positional-only ones, before a /, aren't ast's args)
        let from = all.iter().position(|p| p.kind() == "positional_separator").map_or(0, |i| i + 1);
        for p in &all[from..] {
            if !matches!(p.kind(), "typed_parameter" | "typed_default_parameter") {
                continue;
            }
            let splat = (0..p.named_child_count())
                .filter_map(|i| p.named_child(i))
                .any(|c| matches!(c.kind(), "list_splat_pattern" | "dictionary_splat_pattern"));
            if !splat && let Some(t) = p.child_by_field_name("type") {
                types.push(t);
            }
        }
    }
    if let Some(r) = function.child_by_field_name("return_type") {
        types.push(r);
    }
    let mut out = Vec::new();
    for t in types {
        names_in(t, src, &mut out);
    }
    out
}

/// ast.walk's Names: identifiers, not an attribute's after its dot, not in strings.
fn names_in(node: Node, src: &[u8], out: &mut Vec<String>) {
    match node.kind() {
        "identifier" => out.push(text_of(node, src).to_owned()),
        "string" => {}
        "attribute" => {
            if let Some(object) = node.child_by_field_name("object") {
                names_in(object, src, out);
            }
        }
        _ => {
            let mut walk = node.walk();
            for c in node.named_children(&mut walk) {
                names_in(c, src, out);
            }
        }
    }
}

/// A docstring's first paragraph on one line (ast.get_docstring: its quotes off, its indentation cleaned).
fn docstring(literal: &str) -> String {
    let body = literal.trim_start_matches(|c: char| c.is_ascii_alphabetic());
    let quote = ["\"\"\"", "'''", "\"", "'"].into_iter().find(|q| body.starts_with(q)).unwrap_or("");
    let inner = body.strip_prefix(quote).and_then(|b| b.strip_suffix(quote)).unwrap_or(body);
    // (inspect.cleandoc: the first line stripped, the rest dedented by their common indent)
    let mut lines = inner.lines();
    let first = lines.next().unwrap_or_default().trim().to_owned();
    let rest: Vec<&str> = lines.collect();
    let indent = rest.iter().filter(|l| !l.trim().is_empty()).map(|l| l.len() - l.trim_start().len()).min().unwrap_or(0);
    let mut all = vec![first];
    all.extend(rest.iter().map(|l| l.get(indent..).unwrap_or("").trim_end().to_owned()));
    let cleaned = all.join("\n");
    let cleaned = cleaned.trim();
    cleaned.split("\n\n").next().unwrap_or_default().replace('\n', " ")
}

// ------------------------------------------------------------------------------------------------ the page

/// A host's file shown: which host, its chat, its name for the note.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remote {
    pub host: String,
    pub session: Option<String>,
    pub host_name: String,
}

/// A file shown in a tab: its text, the line wanted, a note (a version's, a host's), where it came from.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    pub path: String,
    pub text: String,
    pub line: Option<usize>,
    pub note: Option<String>,
    pub remote: Option<Remote>,
    /// The folder it's in, as the bar says it.
    pub folder: String,
    pub crumbs: Vec<Crumb>,
    pub class: Option<Class>,
}

/// A member button: its label, tooltip, line, and whether it's the one the line's in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Button {
    pub name: String,
    pub tip: String,
    pub line: usize,
    pub current: bool,
}

impl Page {
    /// A file's text shown at line (CodePage.show). root: the chat's folder (a path in it said from there, else with ~).
    pub fn new(
        path: &str,
        text: String,
        line: Option<usize>,
        note: Option<String>,
        remote: Option<Remote>,
        root: Option<&str>,
        home: Option<&str>,
    ) -> Self {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        let rel = match root.filter(|r| !r.is_empty()) {
            Some(root) if path.starts_with(&format!("{}/", root.trim_end_matches('/'))) => {
                path[root.trim_end_matches('/').len() + 1..].to_owned()
            }
            _ => pretty_path(path, home),
        };
        let folder = rel.rsplit_once('/').map(|(d, _)| d.to_owned()).unwrap_or_default();
        let mut page = Self { path: path.to_owned(), text, line, note, remote, folder, crumbs: Vec::new(), class: None };
        page.context();
        page
    }

    fn python(&self) -> bool {
        self.path.ends_with(".py") || self.path.ends_with(".pyi")
    }

    fn context(&mut self) {
        (self.crumbs, self.class) = match self.line {
            Some(line) if self.python() => python_context(&self.text, line),
            _ => (Vec::new(), None),
        };
    }

    /// A member's or crumb's line gone to (CodePage.go): marked, the class shading following. The crumbs and card stay
    /// as they were.
    pub fn go(&mut self, line: usize) {
        self.line = Some(line);
    }

    /// Its tab: the file's name (and note), keyed by its path and note.
    pub fn tab(&self) -> Tab {
        Tabs::code_tab(&self.path, self.note.as_deref())
    }

    /// Its lines' count.
    pub fn line_count(&self) -> usize {
        self.text.split('\n').count()
    }

    /// The lines shaded: the class the line is in (not a related one), as it is at the line now (CodePage.code_shade).
    pub fn shade(&self) -> Option<(usize, usize)> {
        let line = self.line?;
        if !self.python() {
            return None;
        }
        let (_, class) = python_context(&self.text, line);
        class.filter(|c| !c.related).map(|c| (c.start, c.end))
    }

    /// The crumbs' line: the file's name without its extension, then each class or def; empty when there are none.
    pub fn crumb_head(&self) -> String {
        let name = self.path.rsplit('/').next().unwrap_or(&self.path);
        name.rsplit_once('.').map_or(name, |(stem, _)| stem).to_owned()
    }

    /// The class card's heading parts: "Class" or "Related class", its decorators ("@d  " each), its name, its bases
    /// ("(A, B)"), "lines 3–40".
    pub fn class_heading(&self) -> Option<(String, String, String, String, String)> {
        let c = self.class.as_ref()?;
        let what = say(if c.related { "code_view.related_class" } else { "code_view.class_label" }, &[]);
        let deco: String = c.decorators.iter().map(|d| format!("@{d}  ")).collect();
        let bases = if c.bases.is_empty() { String::new() } else { format!("({})", c.bases.join(", ")) };
        let lines = say("code_view.lines", &[("start", c.start.into()), ("end", c.end.into())]);
        Some((what, deco, c.name.clone(), bases, lines))
    }

    /// The class card's buttons: the class, then its members; the line's one (or a def in the crumbs) current.
    pub fn buttons(&self) -> Vec<Button> {
        let Some(c) = &self.class else { return Vec::new() };
        std::iter::once(Member { kind: "class", name: c.name.clone(), line: c.start })
            .chain(c.members.iter().cloned())
            .map(|m| Button {
                tip: say("code_view.member_tip", &[("kind", m.kind.into()), ("name", m.name.as_str().into()), ("line", m.line.into())]),
                current: self.line == Some(m.line) || (m.kind == "def" && self.crumbs.iter().any(|c| c.line == m.line)),
                name: m.name,
                line: m.line,
            })
            .collect()
    }

    /// Its tokens' spans (byte ranges), the part around the marked line first (CodeView._spans_ready). Slow for a big
    /// file: off the main thread.
    pub fn spans(&self) -> Vec<(Range<usize>, Tok)> {
        let mut spans = highlight::spans_upto(&self.text, "", &self.path, usize::MAX);
        if let Some(line) = self.line {
            let (a, z) = (self.offset_of_line(line.saturating_sub(NEAR)), self.offset_of_line(line + NEAR));
            let (near, far): (Vec<_>, Vec<_>) = spans.drain(..).partition(|(r, _)| (a..z).contains(&r.start));
            spans = near.into_iter().chain(far).collect();
        }
        spans
    }

    /// Where a line (1-based; 0 the start) begins, in bytes.
    pub fn offset_of_line(&self, line: usize) -> usize {
        if line <= 1 {
            return 0;
        }
        self.text.match_indices('\n').nth(line - 2).map_or(self.text.len(), |(i, _)| i + 1)
    }

    /// The line (1-based) a byte offset is on.
    pub fn line_of(&self, offset: usize) -> usize {
        self.text[..offset.min(self.text.len())].matches('\n').count() + 1
    }

    /// Byte offsets as (line from 0, byte in that line), in their order, in one pass over the text (GTK's
    /// iter_at_line_index; GPUI's rows).
    pub fn places(&self, offsets: &[usize]) -> Vec<(usize, usize)> {
        let mut order: Vec<usize> = (0..offsets.len()).collect();
        order.sort_by_key(|&i| offsets[i]);
        let mut out = vec![(0, 0); offsets.len()];
        let (mut line, mut start, mut at) = (0, 0, 0);
        let bytes = self.text.as_bytes();
        for i in order {
            let want = offsets[i].min(bytes.len());
            while at < want {
                if bytes[at] == b'\n' {
                    line += 1;
                    start = at + 1;
                }
                at += 1;
            }
            out[i] = (line, want - start);
        }
        out
    }

    /// Its file as it is now, at its line, for an agent to read (tab_link): none for a version, a diff or a host's.
    pub fn link(&self) -> Option<String> {
        if self.note.is_some() || self.remote.is_some() {
            return None;
        }
        Some(match self.line {
            Some(line) => format!("{}:{line}", self.path),
            None => self.path.clone(),
        })
    }
}

/// What reading a file to show came to.
#[derive(Clone, Debug, PartialEq)]
pub enum Read {
    /// Text, to show.
    Text(String),
    /// Not to read here (a folder, binary, too big): its app or the editor opens it (open_code's fallback).
    Elsewhere,
}

/// A file on this machine read to show (show_code).
pub fn read_local(path: &str) -> Read {
    use std::io::Read as _;
    let p = std::path::Path::new(path);
    if p.is_dir() {
        return Read::Elsewhere;
    }
    let Ok(file) = std::fs::File::open(p) else { return Read::Elsewhere };
    let mut data = Vec::new();
    if file.take(CODE_LIMIT as u64 + 1).read_to_end(&mut data).is_err() {
        return Read::Elsewhere;
    }
    if data.len() > CODE_LIMIT || data[..data.len().min(8192)].contains(&0) {
        return Read::Elsewhere;
    }
    Read::Text(String::from_utf8_lossy(&data).into_owned())
}

/// What reading a host's file came to.
#[derive(Clone, Debug, PartialEq)]
pub enum Fetched {
    Text(String),
    /// Binary or too big: saved instead (download_remote_file), its size if known.
    Download { first: Vec<u8>, size: Option<u64> },
    /// It couldn't be read: "<path> on <host>: <why>" (file_view.unreadable).
    Unreadable(String),
}

/// An error reply as a person reads it: its error, and its detail (wire.said).
fn said(reply: &serde_json::Value) -> String {
    [&reply["error"], &reply["detail"]]
        .into_iter()
        .filter_map(|v| v.as_str().filter(|s| !s.is_empty()))
        .collect::<Vec<_>>()
        .join(": ")
}

/// One read_file call's bytes, its file's size, and whether there's more.
async fn read_part(
    client: &crate::connection::Client,
    path: &str,
    session: Option<&str>,
    offset: usize,
    limit: usize,
) -> Result<(Vec<u8>, Option<u64>, bool), String> {
    let mut ask = json!({"op": "read_file", "path": path, "offset": offset, "limit": limit});
    if let Some(s) = session {
        ask["session"] = json!(s);
    }
    let mut replies = client.request(ask).await.map_err(|e| e.to_string())?;
    let r = replies.recv().await.map_err(|e| e.to_string())?;
    if r["op"] != "file" || !r["error"].is_null() {
        let why = said(&r);
        return Err(if why.is_empty() { say("file_view.not_text", &[]) } else { why });
    }
    let data = base64::engine::general_purpose::STANDARD.decode(r["data"].as_str().unwrap_or_default()).unwrap_or_default();
    Ok((data, r["size"].as_u64(), r["truncated"] == true))
}

/// A host's file read to show (open_remote_file, read_file_all): its first part, then the rest up to CODE_LIMIT; a
/// binary or bigger one to save instead.
pub async fn fetch(client: &crate::connection::Client, path: &str, remote: &Remote) -> Fetched {
    let session = remote.session.as_deref();
    let unreadable = |why: String| {
        Fetched::Unreadable(say("file_view.unreadable", &[("path", path.into()), ("host", remote.host_name.as_str().into()), ("why", why.into())]))
    };
    let (mut buf, size, mut more) = match read_part(client, path, session, 0, REMOTE_PROBE_LIMIT).await {
        Ok(r) => r,
        Err(why) => return unreadable(why),
    };
    let binary = |b: &[u8]| b[..b.len().min(8192)].contains(&0);
    if binary(&buf) || size.is_some_and(|s| s as usize > CODE_LIMIT) {
        return Fetched::Download { first: buf, size };
    }
    while more && buf.len() < CODE_LIMIT && size.is_none_or(|s| (buf.len() as u64) < s) {
        match read_part(client, path, session, buf.len(), CHUNK.min(CODE_LIMIT - buf.len())).await {
            Ok((part, _, again)) => {
                more = again && !part.is_empty();
                buf.extend(part);
            }
            Err(why) => return unreadable(why),
        }
    }
    if binary(&buf) {
        return Fetched::Download { first: buf, size };
    }
    Fetched::Text(String::from_utf8_lossy(&buf).into_owned())
}

/// A host's file of any size saved to dest (client.download_file): read in chunks to dest.part, then moved there.
/// first: what's been read of it already.
pub async fn download(
    client: &crate::connection::Client,
    path: &str,
    remote: &Remote,
    dest: &std::path::Path,
    first: Vec<u8>,
    size: Option<u64>,
) -> Result<(), String> {
    use std::io::Write as _;
    let part = dest.with_extension(match dest.extension() {
        Some(e) => format!("{}.part", e.to_string_lossy()),
        None => "part".into(),
    });
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut file = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let result = async {
        file.write_all(&first).map_err(|e| e.to_string())?;
        let mut at = first.len();
        loop {
            if size.is_some_and(|s| at as u64 >= s) {
                break;
            }
            let (data, _, more) = read_part(client, path, remote.session.as_deref(), at, CHUNK).await?;
            file.write_all(&data).map_err(|e| e.to_string())?;
            at += data.len();
            if !more || data.is_empty() {
                break;
            }
        }
        file.flush().map_err(|e| e.to_string())?;
        std::fs::rename(&part, dest).map_err(|e| e.to_string())
    }
    .await;
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

/// The note under a host's file's bar: "on <host>".
pub fn on_host(host_name: &str) -> String {
    say("file_view.on_host", &[("host", host_name.into())])
}

// ------------------------------------------------------------------------------------------------ find

/// The code's find (FindInText): every match of what's typed, case ignored, 5000 at most, one current.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Find {
    pub open: bool,
    pub query: String,
    pub matches: Vec<Match>,
    pub current: Option<usize>,
}

impl Find {
    /// Opened, with the one line selected in it if there is one.
    pub fn open(&mut self, selected: Option<&str>) {
        self.open = true;
        if let Some(s) = selected.filter(|s| !s.is_empty() && !s.contains('\n')) {
            self.query = s.to_owned();
        }
    }

    /// Closed: the shading cleared.
    pub fn close(&mut self) {
        self.open = false;
        self.matches.clear();
        self.current = None;
    }

    /// What's typed searched for; the current match the first at or after top (a byte offset: the top of what's shown).
    pub fn search(&mut self, text: &str, query: &str, top: usize) {
        self.query = query.to_owned();
        self.matches = find_upto([text], query, MATCH_LIMIT);
        self.current = (!self.matches.is_empty())
            .then(|| self.matches.iter().position(|m| m.start >= top).unwrap_or(0));
    }

    /// The next match (by 1) or the one before (-1), round the ends; searched first if nothing has been.
    pub fn step(&mut self, text: &str, by: isize) {
        if self.matches.is_empty() {
            if !self.query.is_empty() {
                let q = self.query.clone();
                self.search(text, &q, 0);
            }
            return;
        }
        let n = self.matches.len() as isize;
        self.current = Some(((self.current.unwrap_or(0) as isize + by).rem_euclid(n)) as usize);
    }

    /// The count beside the box: "3 of 12", "3 of 5000+", "No matches", or nothing typed nothing.
    pub fn count(&self) -> String {
        if self.query.is_empty() {
            return String::new();
        }
        match self.current {
            None => say("find.no_matches", &[]),
            Some(i) => {
                let key = if self.matches.len() >= MATCH_LIMIT { "code_view.match_of_more" } else { "code_view.match_of" };
                say(key, &[("at", (i + 1).into()), ("n", self.matches.len().into())])
            }
        }
    }

    pub fn current_match(&self) -> Option<Match> {
        self.current.and_then(|i| self.matches.get(i).copied())
    }
}

// ------------------------------------------------------------------------------------------------ the editor

/// Editors with a window, that $VISUAL / $EDITOR may name (GUI_EDITORS).
const GUI_EDITORS: [&str; 10] = ["code", "codium", "cursor", "zed", "subl", "gedit", "gnome-text-editor", "kate", "kwrite", "geany"];

fn editor_args(mut cmd: Vec<String>, path: &str, line: Option<usize>) -> Vec<String> {
    let name = cmd[0].rsplit('/').next().unwrap_or_default().to_owned();
    match line {
        None => cmd.push(path.to_owned()),
        Some(l) if matches!(name.as_str(), "code" | "codium" | "cursor") => cmd.extend(["-g".into(), format!("{path}:{l}")]),
        Some(l) if matches!(name.as_str(), "zed" | "subl") => cmd.push(format!("{path}:{l}")),
        Some(l) => cmd.extend([format!("+{l}"), path.to_owned()]),
    }
    cmd
}

/// How to open path at line in the user's editor (editor_command): settings.json's "editor" (a template with {path}
/// and {line}), else $VISUAL / $EDITOR if it has a window, else VS Code if it's installed; none: the desktop's app.
pub fn editor_command(settings: &crate::state::Settings, path: &str, line: Option<usize>, on_path: impl Fn(&str) -> bool) -> Option<Vec<String>> {
    if let Some(template) = settings.0.get("editor").and_then(|v| v.as_str()).filter(|t| !t.is_empty()) {
        let l = line.unwrap_or(1).to_string();
        return Some(template.split_whitespace().map(|a| a.replace("{path}", path).replace("{line}", &l)).collect());
    }
    for var in ["VISUAL", "EDITOR"] {
        let cmd: Vec<String> = std::env::var(var).unwrap_or_default().split_whitespace().map(str::to_owned).collect();
        if let Some(first) = cmd.first()
            && GUI_EDITORS.contains(&first.rsplit('/').next().unwrap_or_default())
        {
            return Some(editor_args(cmd, path, line));
        }
    }
    on_path("code").then(|| editor_args(vec!["code".into()], path, line))
}

/// Whether a code viewer's to show a file link (settings.json "code_viewer", on unless false).
pub fn viewer_on(settings: &crate::state::Settings) -> bool {
    settings.0.get("code_viewer").and_then(|v| v.as_bool()).unwrap_or(true)
}

/// Long lines wrapped (settings.json "code_wrap").
pub fn wrap_on(settings: &crate::state::Settings) -> bool {
    settings.0.get("code_wrap").and_then(|v| v.as_bool()).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: &str = r#"import os


@dataclass(frozen=True)
class Shelf(Base, metaclass=Meta):
    """A shelf of books.

    More about it."""

    size: int = 3
    a = b = 1

    def put(self, book: "Book") -> None:
        if book:
            return None

    class Inner:
        pass


def lend(shelf: Shelf, who: str) -> bool:
    return True
"#;

    #[test]
    fn a_line_in_a_method_has_its_class_and_crumbs() {
        let (crumbs, class) = python_context(CODE, 15);
        assert_eq!(
            crumbs,
            vec![Crumb { kind: "class", name: "Shelf".into(), line: 5 }, Crumb { kind: "def", name: "put".into(), line: 13 }]
        );
        let c = class.unwrap();
        assert_eq!((c.start, c.end, c.related), (4, 18, false));
        assert_eq!(c.bases, ["Base"]);
        assert_eq!(c.decorators, ["dataclass(frozen=True)"]);
        assert_eq!(c.doc, "A shelf of books.");
        assert_eq!(
            c.members.iter().map(|m| (m.kind, m.name.as_str(), m.line)).collect::<Vec<_>>(),
            [("field", "size", 10), ("attr", "a", 11), ("attr", "b", 11), ("def", "put()", 13), ("class", "Inner", 17)]
        );
    }

    #[test]
    fn a_plain_function_has_the_class_its_signature_names() {
        let (crumbs, class) = python_context(CODE, 22);
        assert_eq!(crumbs, vec![Crumb { kind: "def", name: "lend".into(), line: 21 }]);
        let c = class.unwrap();
        assert!(c.related);
        assert_eq!(c.name, "Shelf");
        assert_eq!(python_context("def f(:\n", 1), (Vec::new(), None));
    }

    #[test]
    fn the_page_says_its_folder_and_buttons() {
        let page = Page::new("/p/src/shelf.py", CODE.into(), Some(13), None, None, Some("/p"), Some("/home/u"));
        assert_eq!(page.folder, "src");
        assert_eq!(page.crumb_head(), "shelf");
        assert_eq!(page.shade(), Some((4, 18)));
        let b = page.buttons();
        assert_eq!(b[0].name, "Shelf");
        assert!(b.iter().find(|b| b.name == "put()").unwrap().current);
        let other = Page::new("/home/u/x/y.rs", "fn main() {}\n".into(), None, None, None, Some("/p"), Some("/home/u"));
        assert_eq!(other.folder, "~/x");
        assert!(other.crumbs.is_empty() && other.class.is_none());
        assert_eq!(page.line_of(page.offset_of_line(13)), 13);
        let at = page.offset_of_line(13) + 4;
        assert_eq!(page.places(&[at, 0, page.offset_of_line(2)]), [(12, 4), (0, 0), (1, 0)]);
    }

    #[test]
    fn find_counts_and_steps_round() {
        let mut f = Find::default();
        f.search("ab AB aB", "ab", 3);
        assert_eq!(f.current, Some(1));
        assert_eq!(f.count(), say("code_view.match_of", &[("at", 2.into()), ("n", 3.into())]));
        f.step("ab AB aB", 2);
        assert_eq!(f.current, Some(0));
        f.search("x", "ab", 0);
        assert_eq!(f.count(), say("find.no_matches", &[]));
    }
}
