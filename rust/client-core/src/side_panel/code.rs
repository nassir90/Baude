//! Code in its language's colours: what each piece of it is (a syntax.* token), and that token's colour in light or
//! dark. A head that styles by token (the web) takes the first, one that draws colours the second.

use std::sync::OnceLock;

use syntect::{easy::HighlightLines, highlighting::{Color, Theme}, parsing::SyntaxSet};

/// Plain text's colour in `by_token`'s theme, where every other's red is its token's place in SCOPES.
const PLAIN: Color = Color { r: 0xff, g: 0, b: 0, a: 0xff };

fn sets() -> &'static (SyntaxSet, Theme) {
    static SETS: OnceLock<(SyntaxSet, Theme)> = OnceLock::new();
    SETS.get_or_init(|| (SyntaxSet::load_defaults_newlines(), by_token()))
}

/// Each token's colour, light then dark.
fn colours(dark: bool) -> &'static [Option<[u8; 3]>] {
    static COLOURS: OnceLock<[Vec<Option<[u8; 3]>>; 2]> = OnceLock::new();
    // (plain text's after them all)
    let read = |mode| SCOPES.iter().map(|(name, _)| *name).chain(["name"]).map(|name| token_rgb(mode, name)).collect();
    &COLOURS.get_or_init(|| [read("light"), read("dark")])[usize::from(dark)]
}

/// Which TextMate scopes each syntax.* token colours (Pygments' token kinds, as the scopes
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

/// A theme whose colours say which token a piece of code is.
fn by_token() -> Theme {
    use std::str::FromStr;
    use syntect::highlighting::{ScopeSelectors, StyleModifier, ThemeItem, ThemeSettings};
    let scopes = SCOPES
        .iter()
        .enumerate()
        .filter_map(|(place, (_, scope))| {
            Some(ThemeItem {
                scope: ScopeSelectors::from_str(scope).ok()?,
                style: StyleModifier { foreground: Some(Color { r: place as u8, ..PLAIN }), background: None, font_style: None },
            })
        })
        .collect();
    Theme {
        name: Some("baude".into()),
        author: None,
        settings: ThemeSettings { foreground: Some(PLAIN), ..ThemeSettings::default() },
        scopes,
    }
}

/// Whether there's a grammar for lang (a file's extension or name, a code block's language).
pub fn knows(lang: &str) -> bool {
    sets().0.find_syntax_by_token(lang).is_some()
}

/// text's pieces in lang (bash by default), each its token's place in SCOPES, the plain text's left out.
fn pieces(text: &str, lang: &str) -> Vec<(usize, usize, usize)> {
    let (syntaxes, theme) = sets();
    let syntax = syntaxes
        .find_syntax_by_token(lang)
        .unwrap_or_else(|| syntaxes.find_syntax_plain_text());
    let mut lines = HighlightLines::new(syntax, theme);
    let mut out = Vec::new();
    let mut at = 0;
    for line in syntect::util::LinesWithEndings::from(text) {
        if let Ok(found) = lines.highlight_line(line, syntaxes) {
            for (style, piece) in found {
                if style.foreground != PLAIN {
                    out.push((at, at + piece.len(), usize::from(style.foreground.r)));
                }
                at += piece.len();
            }
        } else {
            at += line.len();
        }
    }
    out
}

/// text's pieces in lang by what each is: (byte start, byte end, its syntax.* token), the plain text's left out.
pub fn tokens(text: &str, lang: &str) -> Vec<(usize, usize, &'static str)> {
    pieces(text, lang).into_iter().map(|(a, b, place)| (a, b, SCOPES[place].0)).collect()
}

/// text's spans in lang's colours: (byte start, byte end, rgb), the plain text's left out.
pub fn spans(text: &str, lang: &str, dark: bool) -> Vec<(usize, usize, [u8; 3])> {
    let colours = colours(dark);
    let plain = colours[SCOPES.len()];
    pieces(text, lang).into_iter().filter_map(|(a, b, place)| {
        colours[place].filter(|c| Some(*c) != plain).map(|c| (a, b, c))
    }).collect()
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
        // (a selector that doesn't parse, or a token not found, would be left plain silently)
        assert_eq!(super::by_token().scopes.len(), super::SCOPES.len());
        for dark in [false, true] {
            assert!(super::colours(dark).iter().all(Option::is_some), "dark: {dark}");
        }
    }

    #[test]
    fn a_piece_is_named_by_its_token_where_it_is_coloured() {
        let code = "def f(x):\n    return \"hi\"  # note\n";
        let tokens = super::tokens(code, "py");
        let named = |word: &str| {
            let at = code.find(word).unwrap();
            tokens.iter().find(|(a, b, _)| *a <= at && at < *b).map(|(.., name)| *name)
        };
        assert_eq!((named("def"), named("hi"), named("note"), named("x)")), (Some("keyword"), Some("string"), Some("comment"), None));
        let at = |spans: Vec<(usize, usize, [u8; 3])>| spans.into_iter().map(|(a, b, _)| (a, b)).collect::<Vec<_>>();
        assert_eq!(at(super::spans(code, "py", true)), tokens.iter().map(|(a, b, _)| (*a, *b)).collect::<Vec<_>>());
    }

    #[test]
    fn colours_are_the_tokens_pythons() {
        // (Pygments' default: a keyword green, a string red, a comment teal; github-dark's in dark)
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
