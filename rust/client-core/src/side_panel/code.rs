//! A command drawn in the code's colours (toolcards.paint_command, codespans.code_spans): a process's title, its
//! command on its page. Light or dark as the theme is.

use std::sync::OnceLock;

use syntect::{easy::HighlightLines, highlighting::Theme, parsing::SyntaxSet};

fn sets() -> &'static (SyntaxSet, [Theme; 2]) {
    static SETS: OnceLock<(SyntaxSet, [Theme; 2])> = OnceLock::new();
    SETS.get_or_init(|| (SyntaxSet::load_defaults_newlines(), [from_tokens("light"), from_tokens("dark")]))
}

fn theme(dark: bool) -> &'static Theme {
    &sets().1[usize::from(dark)]
}

/// Which TextMate scopes each syntax.* token colours (codespans.CODE_STYLES' Pygments token kinds, as the scopes
/// syntect's grammars name them): the most specific selector wins, so `keyword.operator` over `keyword`.
const SCOPES: [(&str, &str); 27] = [
    ("keyword", "keyword, storage.modifier, keyword.control, storage.type.function, storage.type.class, storage.type.struct, storage.type.enum, storage.type.impl, storage.type.trait"),
    ("keyword-constant", "constant.language"),
    ("keyword-type", "storage.type, support.type"),
    ("builtin", "support.function.builtin, variable.language, support.function.magic"),
    ("function", "entity.name.function, support.function, meta.function-call.generic"),
    ("class-name", "entity.name.class, entity.name.type, entity.other.inherited-class, support.class"),
    ("decorator", "meta.annotation, entity.name.function.decorator, punctuation.definition.annotation, meta.attribute"),
    ("namespace", "entity.name.namespace, entity.name.module, entity.name.type.module"),
    ("variable", "variable.other.normal, variable.other.bracket, punctuation.definition.variable, variable.other.readwrite.shell"),
    ("constant", "constant.other, variable.other.constant"),
    ("tag", "entity.name.tag"),
    ("attribute", "entity.other.attribute-name"),
    ("exception", "support.class.exception, support.type.exception"),
    ("entity", "constant.character.entity"),
    ("string", "string"),
    ("escape", "constant.character.escape"),
    ("interpol", "meta.interpolation, punctuation.section.interpolation, meta.embedded"),
    ("doc", "comment.block.documentation, string.quoted.docstring, comment.line.documentation"),
    ("regex", "string.regexp"),
    ("number", "constant.numeric"),
    ("comment", "comment"),
    ("preproc", "meta.preprocessor, keyword.other.preprocessor, comment.line.shebang, punctuation.definition.comment.shebang"),
    ("operator", "keyword.operator"),
    ("operator-word", "keyword.operator.word, keyword.operator.logical.python, keyword.operator.new"),
    ("inserted", "markup.inserted"),
    ("deleted", "markup.deleted"),
    ("heading", "markup.heading"),
];

/// A syntax.* colour token of the light or dark set (schema/tokens), as rgb.
fn token_rgb(mode: &str, name: &str) -> Option<[u8; 3]> {
    let file = format!("{mode}.tokens.json");
    let text = baude_tokens::DOCUMENTS.iter().find(|(name, _)| *name == file)?.1;
    let doc: serde_json::Value = serde_json::from_str(text).ok()?;
    let hex = doc["syntax"][name]["$value"]["hex"].as_str()?.strip_prefix('#')?;
    let byte = |i: usize| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

/// The code's colours for light or dark: the syntax.* tokens (Pygments' default and github-dark, Python's), plain text
/// syntax.name's.
fn from_tokens(mode: &str) -> Theme {
    use std::str::FromStr;
    use syntect::highlighting::{Color, ScopeSelectors, StyleModifier, ThemeItem, ThemeSettings};
    let color = |name: &str| token_rgb(mode, name).map(|[r, g, b]| Color { r, g, b, a: 0xff });
    let scopes = SCOPES
        .iter()
        .filter_map(|(name, scope)| {
            Some(ThemeItem {
                scope: ScopeSelectors::from_str(scope).ok()?,
                style: StyleModifier { foreground: color(name), background: None, font_style: None },
            })
        })
        .collect();
    Theme {
        name: Some(format!("baude-{mode}")),
        author: None,
        settings: ThemeSettings { foreground: color("name"), ..ThemeSettings::default() },
        scopes,
    }
}

/// Whether there's a grammar for lang (a file's extension or name, a code block's language).
pub fn knows(lang: &str) -> bool {
    sets().0.find_syntax_by_token(lang).is_some()
}

/// text's spans in lang's colours (bash by default): (byte start, byte end, rgb), the plain text's left out.
pub fn spans(text: &str, lang: &str, dark: bool) -> Vec<(usize, usize, [u8; 3])> {
    let (syntaxes, _) = sets();
    let syntax = syntaxes
        .find_syntax_by_token(lang)
        .unwrap_or_else(|| syntaxes.find_syntax_plain_text());
    let theme = theme(dark);
    let plain = theme.settings.foreground;
    let mut lines = HighlightLines::new(syntax, theme);
    let mut out = Vec::new();
    let mut at = 0;
    for line in syntect::util::LinesWithEndings::from(text) {
        if let Ok(pieces) = lines.highlight_line(line, syntaxes) {
            for (style, piece) in pieces {
                let c = style.foreground;
                if Some(c) != plain {
                    out.push((at, at + piece.len(), [c.r, c.g, c.b]));
                }
                at += piece.len();
            }
        } else {
            at += line.len();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_command_has_colours() {
        let spans = super::spans("sleep 2; make build > /tmp/x", "bash", false);
        assert!(!spans.is_empty());
        assert!(spans.iter().all(|(a, b, _)| a < b && *b <= 28));
    }

    #[test]
    fn every_scope_and_colour_is_read() {
        // (a selector that doesn't parse, or a token not found, would be dropped from the theme silently)
        for mode in ["light", "dark"] {
            assert_eq!(super::from_tokens(mode).scopes.len(), super::SCOPES.len(), "{mode}");
        }
    }

    #[test]
    fn colours_are_the_tokens_pythons() {
        // (Python's Pygments default: a keyword green, a string red, a comment teal; github-dark's in dark)
        let colour_of = |code: &str, lang: &str, dark: bool, word: &str| {
            let at = code.find(word).unwrap();
            super::spans(code, lang, dark).into_iter().find(|(a, b, _)| *a <= at && at < *b).map(|(_, _, c)| c)
        };
        let code = "def f(x):\n    return \"hi\"  # note\n";
        assert_eq!(colour_of(code, "py", false, "def"), Some([0x00, 0x80, 0x00]));
        assert_eq!(colour_of(code, "py", false, "hi"), Some([0xba, 0x21, 0x21]));
        assert_eq!(colour_of(code, "py", false, "note"), Some([0x3d, 0x7b, 0x7b]));
        assert_eq!(colour_of(code, "py", true, "def"), Some([0xff, 0x7b, 0x72]));
        assert_eq!(colour_of(code, "py", true, "hi"), Some([0xa5, 0xd6, 0xff]));
    }
}
