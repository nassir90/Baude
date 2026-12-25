//! Plain text that can be selected and copied: what a status page, an alert, an empty list, a note over a list or the
//! line over a chat's box says (P762-1). Nothing's selected by the focus coming to it.

use gpui::{App, ElementId, IntoElement, RenderOnce, SharedString, Window};
use gpui_kit::text::TextView;

/// Text said as it's given, no Markdown read in it; its size, colour and alignment those of what it's in. id: its own
/// among what's beside it.
#[derive(IntoElement)]
pub struct Words {
    id: ElementId,
    text: SharedString,
}

pub fn words(id: impl Into<ElementId>, text: impl Into<SharedString>) -> Words {
    Words { id: id.into(), text: text.into() }
}

/// text as Markdown that says just that, each line its own.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len() * 2);
    let mut chars = text.trim_end_matches('\n').chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\n' && chars.peek() != Some(&'\n') && !out.ends_with('\n') && !out.is_empty() {
            out.push('\\');
        } else if c.is_ascii_punctuation() {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

impl RenderOnce for Words {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        TextView::markdown(self.id, plain(&self.text), window, cx).selectable(true)
    }
}

#[test]
fn nothing_in_it_is_read_as_markdown() {
    assert_eq!(plain("# a_b"), "\\# a\\_b");
    assert_eq!(plain("one\ntwo"), "one\\\ntwo");
    assert_eq!(plain("one\n\ntwo\n"), "one\n\ntwo");
}
