//! A command drawn in the code's colours (toolcards.paint_command, codespans.code_spans): a process's title, its
//! command on its page. Light or dark as the theme is.

use std::sync::OnceLock;

use syntect::{
    easy::HighlightLines,
    highlighting::{Theme, ThemeSet},
    parsing::SyntaxSet,
};

fn sets() -> &'static (SyntaxSet, ThemeSet) {
    static SETS: OnceLock<(SyntaxSet, ThemeSet)> = OnceLock::new();
    SETS.get_or_init(|| {
        (
            SyntaxSet::load_defaults_newlines(),
            ThemeSet::load_defaults(),
        )
    })
}

fn theme(dark: bool) -> &'static Theme {
    let themes = &sets().1.themes;
    &themes[if dark {
        "base16-ocean.dark"
    } else {
        "InspiredGitHub"
    }]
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
}
