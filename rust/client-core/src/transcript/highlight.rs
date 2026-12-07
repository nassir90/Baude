//! Code coloured as its language (codespans.code_spans): spans of token kinds, read with syntect, in the colours the
//! Python app's Pygments styles give them (default in light, github-dark in dark). A regex's are drawn by its parts
//! (regex_spans), a Read's line numbers dimmed (numbered_spans), only the first 20,000 characters coloured.

use std::{ops::Range, sync::OnceLock};

use syntect::{
    parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet},
    util::LinesWithEndings,
};

/// Characters of a block coloured: its first, a longer one's rest plain (CODE_HIGHLIGHT_MAX).
pub const MAX: usize = 20_000;

/// A token's kind, as Pygments names them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tok {
    Comment,
    Keyword,
    KeywordType,
    KeywordConstant,
    Operator,
    String,
    /// A docstring (String.Doc).
    Doc,
    Escape,
    Number,
    Function,
    Class,
    Exception,
    Builtin,
    Decorator,
    Variable,
    Tag,
    Attribute,
    /// A regex's anchor or dot (Name.Entity).
    Entity,
    Preproc,
    /// A module's name where it's imported (Name.Namespace).
    Namespace,
    /// A Read's line number: dim, as the Code page's gutter.
    LineNumber,
}

/// How a token looks: its colour (0xRRGGBB, None: the text's own), bold, italic, and alpha for a dim one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub rgb: Option<u32>,
    pub bold: bool,
    pub italic: bool,
    pub alpha: f32,
}

impl Tok {
    /// Its look in Pygments' default (light) or github-dark (dark) style.
    pub fn look(self, dark: bool) -> Look {
        let l = |rgb: u32, bold: bool, italic: bool| Look {
            rgb: Some(rgb),
            bold,
            italic,
            alpha: 1.0,
        };
        use Tok::*;
        if dark {
            match self {
                Comment => l(0x8b949e, false, true),
                Keyword | Operator => l(0xff7b72, self == Operator, false),
                KeywordType => l(0xff7b72, false, false),
                KeywordConstant => l(0x79c0ff, false, false),
                String | Doc | Number => l(0xa5d6ff, false, false),
                Escape => l(0x79c0ff, false, false),
                Function | Decorator => l(0xd2a8ff, true, false),
                Class => l(0xf0883e, true, false),
                Exception => l(0xf0883e, true, false),
                Builtin => l(0xe6edf3, false, false),
                Variable | Attribute => l(0x79c0ff, false, false),
                Tag => l(0x7ee787, false, false),
                Entity => l(0xffa657, false, false),
                Preproc => l(0x8b949e, true, true),
                Namespace => l(0xff7b72, false, false),
                LineNumber => Look {
                    rgb: None,
                    bold: false,
                    italic: false,
                    alpha: 0.45,
                },
            }
        } else {
            match self {
                Comment => l(0x3d7b7b, false, true),
                Keyword => l(0x008000, true, false),
                KeywordType => l(0xb00040, false, false),
                KeywordConstant => l(0x008000, true, false),
                Operator | Number => l(0x666666, false, false),
                String => l(0xba2121, false, false),
                Doc => l(0xba2121, false, true),
                Escape => l(0xaa5d1f, true, false),
                Function => l(0x0000ff, false, false),
                Class => l(0x0000ff, true, false),
                Exception => l(0xcb3f38, true, false),
                Builtin => l(0x008000, false, false),
                Decorator => l(0xaa22ff, false, false),
                Variable => l(0x19177c, false, false),
                Tag => l(0x008000, true, false),
                Attribute => l(0x687822, false, false),
                Entity => l(0x717171, true, false),
                Preproc => l(0x9c6500, false, false),
                Namespace => l(0x0000ff, true, false),
                LineNumber => Look {
                    rgb: None,
                    bold: false,
                    italic: false,
                    alpha: 0.45,
                },
            }
        }
    }
}

fn syntaxes() -> &'static SyntaxSet {
    static SET: OnceLock<SyntaxSet> = OnceLock::new();
    SET.get_or_init(two_face::syntax::extra_newlines)
}

/// A module's name in an import (Pygments' Name.Namespace): `import a.b as c` all of it, `from a.b import` its
/// source; not what's taken from it.
fn namespace(stack: &[Scope]) -> Option<Tok> {
    let names: Vec<String> = stack.iter().map(|s| s.build_string()).collect();
    let has = |p: &str| names.iter().any(|n| n.starts_with(p));
    (has("meta.statement.import.python")
        && (has("meta.qualified-name.python") || has("meta.import-name.python"))
        && !has("keyword"))
    .then_some(Tok::Namespace)
}

/// A scope's token kind (the most specific that says one).
fn tok_of(scope: Scope) -> Option<Tok> {
    let name = scope.build_string();
    let starts = |p: &str| name.starts_with(p);
    Some(if starts("comment.block.documentation") || starts("string.quoted.docstring") {
        Tok::Doc
    } else if starts("comment") {
        Tok::Comment
    } else if starts("constant.character.escape") {
        Tok::Escape
    } else if starts("string") {
        Tok::String
    } else if starts("constant.numeric") {
        Tok::Number
    } else if starts("constant.language") {
        Tok::KeywordConstant
    } else if starts("keyword.operator.word") || starts("keyword.operator.logical.python") {
        Tok::Keyword
    } else if starts("keyword.operator") || starts("punctuation.separator.key-value") {
        Tok::Operator
    } else if starts("keyword.control.import") || starts("keyword") {
        Tok::Keyword
    } else if starts("storage.type") {
        Tok::KeywordType
    } else if starts("storage") {
        Tok::Keyword
    } else if starts("entity.name.function")
        || starts("support.function") && !starts("support.function.builtin")
    {
        Tok::Function
    } else if starts("support.type.exception") || starts("entity.name.exception") {
        Tok::Exception
    } else if starts("support.function.builtin")
        || starts("support.type")
        || starts("support.class.builtin")
    {
        Tok::Builtin
    } else if starts("entity.name.class")
        || starts("entity.name.type")
        || starts("entity.name.struct")
    {
        Tok::Class
    } else if starts("entity.name.tag") {
        Tok::Tag
    } else if starts("entity.other.attribute-name") {
        Tok::Attribute
    } else if starts("meta.annotation")
        || starts("entity.name.function.decorator")
        || starts("meta.decorator")
    {
        Tok::Decorator
    } else if starts("variable.other.readwrite.shell") || starts("variable.other.normal.shell") {
        Tok::Variable
    } else if starts("variable.language") {
        Tok::Builtin
    } else if starts("meta.preprocessor") {
        Tok::Preproc
    } else {
        return None;
    })
}

fn syntax_for(lang: &str, path: &str) -> Option<&'static SyntaxReference> {
    let set = syntaxes();
    let lang = lang.to_lowercase();
    let alias = match lang.as_str() {
        "py" | "python3" => "python",
        "sh" | "shell" | "zsh" | "ksh" | "console" => "bash",
        "js" | "node" => "javascript",
        "ts" => "typescript",
        "rs" => "rust",
        "yml" => "yaml",
        "md" => "markdown",
        "c++" => "cpp",
        "golang" => "go",
        "ps1" | "pwsh" => "powershell",
        other => other,
    };
    if !alias.is_empty() {
        return set
            .find_syntax_by_token(alias)
            .or_else(|| set.find_syntax_by_name(alias))
            .or_else(|| {
                set.syntaxes()
                    .iter()
                    .find(|s| s.name.eq_ignore_ascii_case(alias))
            });
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    let ext = name.rsplit_once('.').map(|(_, e)| e).unwrap_or(name);
    set.find_syntax_by_extension(ext)
        .or_else(|| set.find_syntax_by_extension(name))
}

/// Token spans of code (byte ranges), by its language (a fence's tag, a tool's shell, regex) or else its file's
/// name; none for a language with no syntax (codespans.code_spans).
pub fn spans(text: &str, lang: &str, path: &str) -> Vec<(Range<usize>, Tok)> {
    spans_upto(text, lang, path, MAX)
}

/// Token spans of code's first `limit` bytes (a code tab's: the whole file).
pub fn spans_upto(text: &str, lang: &str, path: &str, limit: usize) -> Vec<(Range<usize>, Tok)> {
    if lang.eq_ignore_ascii_case("regex") {
        return regex_spans(text);
    }
    if matches!(lang, "output" | "glob" | "diff" | "") && path.is_empty() {
        return Vec::new();
    }
    let Some(syntax) = syntax_for(lang, path) else {
        return Vec::new();
    };
    let mut cut = text.len().min(limit);
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    let mut state = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    let mut out: Vec<(Range<usize>, Tok)> = Vec::new();
    let mut at = 0;
    for line in LinesWithEndings::from(&text[..cut]) {
        let Ok(ops) = state.parse_line(line, syntaxes()) else {
            break;
        };
        let mut last = 0;
        let emit =
            |stack: &ScopeStack, from: usize, to: usize, out: &mut Vec<(Range<usize>, Tok)>| {
                if from >= to || line[from..to].trim().is_empty() {
                    return;
                }
                let to = from + line[from..to].trim_end().len();
                let Some(tok) = namespace(stack.as_slice())
                    .or_else(|| stack.as_slice().iter().rev().find_map(|s| tok_of(*s)))
                else {
                    return;
                };
                let range = at + from..at + to;
                match out.last_mut() {
                    Some((prev, t)) if *t == tok && prev.end == range.start => prev.end = range.end,
                    _ => out.push((range, tok)),
                }
            };
        for (offset, op) in ops {
            emit(&stack, last, offset, &mut out);
            let _ = stack.apply(&op);
            last = offset;
        }
        emit(&stack, last, line.len(), &mut out);
        at += line.len();
    }
    out
}

/// A regex's parts (codespans.regex_spans): escapes, classes, groups and alternation, quantifiers, anchors and dots.
pub fn regex_spans(text: &str) -> Vec<(Range<usize>, Tok)> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        let start = i;
        let tok = match c {
            b'\\' => {
                i += 1;
                if i < bytes.len() {
                    i += text[i..].chars().next().map_or(1, char::len_utf8);
                }
                Some(Tok::Escape)
            }
            b'[' => {
                i += 1;
                if bytes.get(i) == Some(&b'^') {
                    i += 1;
                }
                if bytes.get(i) == Some(&b']') {
                    i += 1;
                }
                while i < bytes.len() && bytes[i] != b']' {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                i = (i + 1).min(bytes.len());
                Some(Tok::String)
            }
            b'(' => {
                i += 1;
                if bytes.get(i) == Some(&b'?') {
                    while i < bytes.len() && !matches!(bytes[i], b':' | b'=' | b'!' | b'>' | b')') {
                        i += 1;
                    }
                    i = (i + 1).min(bytes.len());
                }
                Some(Tok::Keyword)
            }
            b')' | b'|' => {
                i += 1;
                Some(Tok::Keyword)
            }
            b'*' | b'+' | b'?' => {
                i += 1;
                if matches!(bytes.get(i), Some(b'?' | b'+')) {
                    i += 1;
                }
                Some(Tok::Function)
            }
            b'{' => {
                let close = text[i..].find('}').map(|n| i + n);
                match close {
                    Some(end)
                        if text[i + 1..end]
                            .chars()
                            .all(|c| c.is_ascii_digit() || c == ',')
                            && end > i + 1 =>
                    {
                        i = end + 1;
                        Some(Tok::Function)
                    }
                    _ => {
                        i += 1;
                        None
                    }
                }
            }
            b'^' | b'$' | b'.' => {
                i += 1;
                Some(Tok::Entity)
            }
            _ => {
                i += text[i..].chars().next().map_or(1, char::len_utf8);
                None
            }
        };
        if let Some(tok) = tok {
            out.push((start..i.min(text.len()), tok));
        }
    }
    out
}

/// A Read's output (cat -n's "     1\t…" lines): each line's number dimmed and the line coloured as the file's code
/// (codespans.numbered_spans).
pub fn numbered_spans(text: &str, path: &str) -> Vec<(Range<usize>, Tok)> {
    let mut code = String::new();
    let mut map = Vec::new(); // (offset in code, offset in text) at each line start
    let mut out = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let digits = line.trim_start();
        let lead = line.len() - digits.len();
        let n = digits.bytes().take_while(u8::is_ascii_digit).count();
        let rest = &digits[n..];
        let sep = if rest.starts_with('\t') {
            1
        } else if rest.starts_with('→') {
            '→'.len_utf8()
        } else {
            0
        };
        if n > 0 && (sep > 0 || rest.is_empty() || rest == "\n") {
            out.push((at..at + lead + n, Tok::LineNumber));
            map.push((code.len(), at + lead + n + sep));
            code.push_str(&rest[sep..]);
        } else {
            map.push((code.len(), at));
            code.push_str(line);
        }
        at += line.len();
    }
    for (range, tok) in spans(&code, "", path) {
        let i = map
            .partition_point(|(c, _)| *c <= range.start)
            .saturating_sub(1);
        let (c, t) = map[i];
        let start = t + (range.start - c);
        let end = start + range.len();
        if end <= text.len() {
            out.push((start..end, tok));
        }
    }
    out.sort_by_key(|(range, _)| range.start);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_is_coloured_by_its_tag_or_file() {
        let got = spans("def f():\n    return \"x\"  # c\n", "python", "");
        assert!(got.iter().any(|(_, t)| *t == Tok::Keyword));
        assert!(got.iter().any(|(_, t)| *t == Tok::String));
        assert!(got.iter().any(|(_, t)| *t == Tok::Comment));
        assert!(!spans("fn main() {}", "", "src/main.rs").is_empty());
        assert!(spans("plain", "output", "").is_empty());
    }

    #[test]
    fn imported_modules_are_namespaces_as_pygments_has_them() {
        let src = "import os.path as p\nfrom a.b import c\nx = os.path\n";
        let got = spans(src, "python", "");
        let ns: Vec<&str> = got
            .iter()
            .filter(|(_, t)| *t == Tok::Namespace)
            .map(|(r, _)| &src[r.clone()])
            .collect();
        assert!(
            ns.contains(&"os.path") && ns.contains(&"p") && ns.contains(&"a") && ns.contains(&"b"),
            "{ns:?}"
        );
        assert!(!ns.contains(&"c") && ns.len() <= 6, "{ns:?}");
    }

    #[test]
    fn a_regex_is_drawn_by_its_parts_and_line_numbers_dim() {
        let got = regex_spans(r"^a\d+(b|c)[x-z]{2}$");
        let kinds: Vec<_> = got.iter().map(|(_, t)| *t).collect();
        assert_eq!(kinds[0], Tok::Entity);
        assert!(
            kinds.contains(&Tok::Escape)
                && kinds.contains(&Tok::String)
                && kinds.contains(&Tok::Keyword)
        );
        let got = numbered_spans("     1\tx = 1\n     2\t# hi\n", "a.py");
        assert_eq!(got[0], (0..6, Tok::LineNumber));
        assert!(
            got.iter().any(|(r, t)| *t == Tok::Comment
                && &"     1\tx = 1\n     2\t# hi\n"[r.clone()] == "# hi")
        );
    }
    #[test]
    fn a_docstring_is_a_doc_string() {
        let code = "def f():\n    \"\"\"Says what it does.\"\"\"\n    # a comment\n    return 1\n";
        let spans = spans(code, "", "x.py");
        let at = |text: &str| {
            let i = code.find(text).unwrap();
            spans.iter().find(|(r, _)| r.contains(&i)).map(|(_, t)| *t)
        };
        assert_eq!(at("Says"), Some(Tok::Doc));
        assert_eq!(at("a comment"), Some(Tok::Comment));
    }

}
