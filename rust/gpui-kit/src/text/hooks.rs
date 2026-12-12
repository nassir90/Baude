//! What the app gives Markdown to draw with (Baude: client-core's choices, the same as its other heads'): how a code
//! block's coloured, which words of plain text are links, how a link the app knows is opened. Unset: gpui-kit's own.

use std::{cell::RefCell, ops::Range};

use gpui::{App, Hsla, Window};

type Colours = fn(&str, &str, bool) -> Vec<(Range<usize>, Hsla)>;
type Finder = Box<dyn Fn(&str) -> Vec<(Range<usize>, String)>>;
type Opener = Box<dyn Fn(&str, &mut Window, &mut App) -> bool>;

thread_local! {
    static COLOURS: RefCell<Option<Colours>> = const { RefCell::new(None) };
    static FINDER: RefCell<Option<Finder>> = const { RefCell::new(None) };
    static OPENER: RefCell<Option<Opener>> = const { RefCell::new(None) };
}

/// A code block's colours: (code, its language, dark) → each coloured span's byte range and colour.
pub fn set_code_colours(colours: Colours) {
    COLOURS.with_borrow_mut(|c| *c = Some(colours));
}

/// Links in plain text (not code, not a link already): text → each link's byte range and its address.
pub fn set_link_finder(finder: impl Fn(&str) -> Vec<(Range<usize>, String)> + 'static) {
    FINDER.with_borrow_mut(|f| *f = Some(Box::new(finder)));
}

/// A link clicked: true if the app opened it itself (a file's, at its line); false, opened as an address.
pub fn set_link_opener(opener: impl Fn(&str, &mut Window, &mut App) -> bool + 'static) {
    OPENER.with_borrow_mut(|o| *o = Some(Box::new(opener)));
}

pub(super) fn code_colours(code: &str, lang: &str, dark: bool) -> Option<Vec<(Range<usize>, Hsla)>> {
    COLOURS.with_borrow(|c| c.map(|c| c(code, lang, dark)))
}

pub(super) fn find_links(text: &str) -> Vec<(Range<usize>, String)> {
    FINDER.with_borrow(|f| f.as_ref().map(|f| f(text)).unwrap_or_default())
}

pub(super) fn open_link(url: &str, window: &mut Window, cx: &mut App) -> bool {
    // (taken out while it runs: what it opens may draw Markdown, which looks here again)
    let opener = OPENER.with_borrow_mut(Option::take);
    let Some(opener) = opener else { return false };
    let done = opener(url, window, cx);
    OPENER.with_borrow_mut(|o| {
        if o.is_none() {
            *o = Some(opener);
        }
    });
    done
}
