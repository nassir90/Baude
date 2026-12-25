//! What the app gives Markdown to draw with (Baude: client-core's choices, the same as its other heads'): how a code
//! block's coloured, which words of plain text are links, how a link the app knows is opened. Unset: gpui-kit's own.

use std::{cell::RefCell, ops::Range};

use gpui::{App, Hsla, Pixels, Point, Window, WindowId, px};

type Colours = fn(&str, &str, bool) -> Vec<(Range<usize>, Hsla)>;
type Finder = Box<dyn Fn(&str) -> Vec<(Range<usize>, String)>>;
/// (a link's address, what it says, whether it was found in plain text)
type Piller = Box<dyn Fn(&str, &str, bool, &App) -> Option<super::Pill>>;
type Opener = Box<dyn Fn(&str, &mut Window, &mut App) -> bool>;
/// A link right-clicked, where (window point): true if the app showed its own menu for it.
type Menu = Box<dyn Fn(&str, Point<Pixels>, &mut Window, &mut App) -> bool>;

/// Which stretches of a paragraph's text to draw in red (TextView::red_words), as its text is drawn.
pub type WordFinder = std::sync::Arc<dyn Fn(&str) -> Vec<Range<usize>> + Send + Sync>;

/// Which of a view's words are links besides those written as one (TextView::links_from): each one's place, its address.
pub type LinkFinder = std::sync::Arc<dyn Fn(&str) -> Vec<(Range<usize>, String)> + Send + Sync>;

/// (every thread's: text that changes, or a theme that does, is parsed again on another)
static COLOURS: std::sync::RwLock<Option<Colours>> = std::sync::RwLock::new(None);

thread_local! {
    static PLAIN_FONTS: std::cell::Cell<Option<fn(&str) -> bool>> = const { std::cell::Cell::new(None) };
    static FINDER: RefCell<Option<Finder>> = const { RefCell::new(None) };
    static PILLS: RefCell<Option<Piller>> = const { RefCell::new(None) };
    static OPENER: RefCell<Option<Opener>> = const { RefCell::new(None) };
    static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
    /// A table's wrap button's tooltips: (wrap it, unwrap it).
    /// Tables start unwrapped (a scene's, for a shot of that and its button).
    static TABLES_UNWRAPPED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static TABLE_WORDS: RefCell<(String, String)> = RefCell::new(("Wrap".into(), "Don't wrap".into()));
    /// A picture clicked (not a link's): whether the app opens it (its address), and opening it.
    static PICTURES: RefCell<Option<(Wants, Opener)>> = const { RefCell::new(None) };
}

type Wants = Box<dyn Fn(&str) -> bool>;

thread_local! {
    /// What's drawn over a view's pictures, and their right-click menu (TextView::picture_lines).
    static PICTURE_LINE: std::cell::Cell<Option<PictureLine>> = const { std::cell::Cell::new(None) };
    static PICTURE_MENU: RefCell<Option<Menu>> = const { RefCell::new(None) };
}

type PictureLine = fn(&str, &mut App) -> Option<gpui::AnyElement>;

/// The line over a picture (its source), in a view that has them (TextView::picture_lines).
pub fn set_picture_line(line: PictureLine) {
    PICTURE_LINE.set(Some(line));
}

pub(super) fn picture_line(url: &str, cx: &mut App) -> Option<gpui::AnyElement> {
    PICTURE_LINE.get().and_then(|line| line(url, cx))
}

/// A picture right-clicked, in a view that has lines over them: true if the app showed its menu for it.
pub fn set_picture_menu(menu: impl Fn(&str, Point<Pixels>, &mut Window, &mut App) -> bool + 'static) {
    PICTURE_MENU.with_borrow_mut(|m| *m = Some(Box::new(menu)));
}

pub(super) fn picture_menu(url: &str, at: Point<Pixels>, window: &mut Window, cx: &mut App) -> bool {
    // (taken out while it runs, as open_picture's)
    let menu = PICTURE_MENU.with_borrow_mut(Option::take);
    let Some(menu) = menu else { return false };
    let done = menu(url, at, window, cx);
    PICTURE_MENU.with_borrow_mut(|m| {
        if m.is_none() {
            *m = Some(menu);
        }
    });
    done
}

/// A picture in Markdown clicked (one that isn't a link): wants says which the app opens itself (a large view), as it
/// draws (they're shown clickable); open opens one.
pub fn set_picture_opener(wants: impl Fn(&str) -> bool + 'static, open: impl Fn(&str, &mut Window, &mut App) -> bool + 'static) {
    PICTURES.with_borrow_mut(|p| *p = Some((Box::new(wants), Box::new(open))));
}

pub(super) fn picture_wanted(url: &str) -> bool {
    PICTURES.with_borrow(|p| p.as_ref().is_some_and(|(wants, _)| wants(url)))
}

pub(super) fn open_picture(url: &str, window: &mut Window, cx: &mut App) -> bool {
    // (taken out while it runs: what it opens may draw Markdown, which looks here again)
    let taken = PICTURES.with_borrow_mut(Option::take);
    let Some((wants, open)) = taken else { return false };
    let done = open(url, window, cx);
    PICTURES.with_borrow_mut(|p| {
        if p.is_none() {
            *p = Some((wants, open));
        }
    });
    done
}

/// A code block's colours: (code, its language, dark) → each coloured span's byte range and colour.
pub fn set_code_colours(colours: Colours) {
    *COLOURS.write().unwrap() = Some(colours);
}

/// Code fonts whose contextual forms are only ligatures of signs, www and 0x, so that text without_ligatures looks the same
/// drawn without them: true for a family that's one.
pub fn set_plain_code_fonts(plain: fn(&str) -> bool) {
    PLAIN_FONTS.set(Some(plain));
}

pub(super) fn plain_code_font(family: &str) -> bool {
    PLAIN_FONTS.get().is_some_and(|plain| plain(family))
}

/// Whether a code font has no ligature for anything in text: no two signs side by side, no www, no x beside a digit (0x,
/// 10x20), and nothing but ASCII.
pub fn without_ligatures(text: &str) -> bool {
    let sign = |b: u8| b.is_ascii_punctuation();
    let bytes = text.as_bytes();
    text.is_ascii()
        && !bytes.windows(2).any(|w| {
            sign(w[0]) && sign(w[1])
                || w[0].eq_ignore_ascii_case(&b'x') && w[1].is_ascii_digit()
                || w[1].eq_ignore_ascii_case(&b'x') && w[0].is_ascii_digit()
                || w[0].eq_ignore_ascii_case(&b'w') && w[1].eq_ignore_ascii_case(&b'w')
        })
}

/// Links in plain text (not code, not a link already): text → each link's byte range and its address.
pub fn set_link_finder(finder: impl Fn(&str) -> Vec<(Range<usize>, String)> + 'static) {
    FINDER.with_borrow_mut(|f| *f = Some(Box::new(finder)));
}

/// The links drawn as pills: (a link's address, what it says, whether it was found in plain text) → its pill, if it's one.
pub fn set_link_pills(pills: impl Fn(&str, &str, bool, &App) -> Option<super::Pill> + 'static) {
    PILLS.with_borrow_mut(|p| *p = Some(Box::new(pills)));
}

pub(super) fn link_pill(url: &str, said: &str, found: bool, cx: &App) -> Option<super::Pill> {
    PILLS.with_borrow(|p| p.as_ref().and_then(|p| p(url, said, found, cx)))
}

/// A link clicked: true if the app opened it itself (a file's, at its line); false, opened as an address.
pub fn set_link_opener(opener: impl Fn(&str, &mut Window, &mut App) -> bool + 'static) {
    OPENER.with_borrow_mut(|o| *o = Some(Box::new(opener)));
}

/// A link right-clicked: true if the app showed a menu of its own for it (a file's: Copy Path, Open in…).
pub fn set_link_menu(menu: impl Fn(&str, Point<Pixels>, &mut Window, &mut App) -> bool + 'static) {
    MENU.with_borrow_mut(|m| *m = Some(Box::new(menu)));
}

pub(super) fn link_menu(url: &str, at: Point<Pixels>, window: &mut Window, cx: &mut App) -> bool {
    // (taken out while it runs, as open_link's)
    let menu = MENU.with_borrow_mut(Option::take);
    let Some(menu) = menu else { return false };
    let done = menu(url, at, window, cx);
    MENU.with_borrow_mut(|m| {
        if m.is_none() {
            *m = Some(menu);
        }
    });
    done
}

/// A table's wrap button's tooltips, in the app's words: (to wrap its text, to keep each cell on one line).
pub fn set_table_words(wrap: String, unwrap: String) {
    TABLE_WORDS.with_borrow_mut(|w| *w = (wrap, unwrap));
}

/// Tables start unwrapped (the tables-unwrapped scene).
pub fn set_tables_unwrapped(on: bool) {
    TABLES_UNWRAPPED.set(on);
}

pub(super) fn tables_unwrapped() -> bool {
    TABLES_UNWRAPPED.get()
}

pub(super) fn table_words() -> (String, String) {
    TABLE_WORDS.with_borrow(Clone::clone)
}

pub(super) fn code_colours(code: &str, lang: &str, dark: bool) -> Option<Vec<(Range<usize>, Hsla)>> {
    let colours = *COLOURS.read().unwrap();
    colours.map(|f| f(code, lang, dark))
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

/// What a view selected of its text as it was painted: its top, the text, whether it's a line of the lines around it (a
/// code box's, a diff's rows): joined to the one before it by a newline, not a blank line; and the block it's in.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Piece {
    top: u32,
    text: String,
    line: bool,
    block: Option<usize>,
}

#[derive(Clone, Copy)]
pub(super) struct SharedSelection {
    pub anchor: Point<Pixels>,
    pub head: Point<Pixels>,
    pub include_margin_line: bool,
}

thread_local! {
    /// A selection over many text views (Baude's chat): where it starts and ends, in window
    /// coordinates, for those drawn with shared_selection; and what each of them selected as it was painted, (its
    /// top, its text) in the order painted.
    static SHARED: RefCell<std::collections::HashMap<WindowId, SharedSelection>> = RefCell::default();
    static PIECES: RefCell<std::collections::HashMap<WindowId, Vec<Piece>>> = RefCell::default();
    /// The block of a conversation being painted now (piece_block).
    static BLOCK: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// Pieces now painted are lines (SharedText's).
    static LINES: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The columns a window's shared selection keeps to (from x, to x): text beside them (another pane's
    /// conversation, side by side) not shaded by it.
    static LANE: RefCell<std::collections::HashMap<WindowId, (Pixels, Pixels)>> = RefCell::default();
    /// The top and bottom of the scrolled view a window's shared selection is in (set_shared_view).
    static VIEW: RefCell<std::collections::HashMap<WindowId, (Pixels, Pixels)>> = RefCell::default();
    /// A word asked for under a window point (a double-click), and the word found there as the views were painted: its
    /// ends as window points, a shared selection's (ask_word_at, take_word).
    /// (the point, whether its whole paragraph's asked for, how many frames it's waited)
    static WORD_ASKED: RefCell<std::collections::HashMap<WindowId, (Point<Pixels>, bool, u8)>> = RefCell::default();
    static WORD_FOUND: RefCell<std::collections::HashMap<WindowId, (Point<Pixels>, Point<Pixels>)>> = RefCell::default();
}

/// Find's marks over a window's text views: the words looked for, a match's tint and the current one's, the current
/// match's block (window bounds) and which of the matches painted in it it is.
#[derive(Clone)]
pub struct FindMarks {
    pub words: String,
    pub found: gpui::Hsla,
    pub current: gpui::Hsla,
    pub current_in: Option<gpui::Bounds<Pixels>>,
    pub current_n: usize,
}

thread_local! {
    static FIND: RefCell<std::collections::HashMap<WindowId, (FindMarks, usize)>> = RefCell::default();
    /// Windows whose current match is to be brought into sight in the box of code it's in, as it's next painted.
    static REVEAL: RefCell<std::collections::HashSet<WindowId>> = RefCell::default();
}

/// A window's find marks for the frame drawn next (None: none); the count of matches painted in the current block
/// starts again.
pub fn set_find(window: WindowId, marks: Option<FindMarks>) {
    FIND.with_borrow_mut(|f| match marks {
        Some(m) => {
            f.insert(window, (m, 0));
        }
        None => {
            f.remove(&window);
        }
    });
}

/// Find stepped to another match: the box of code it's in, if it is in one, scrolls sideways to it.
pub fn reveal_found(window: WindowId) {
    REVEAL.with_borrow_mut(|r| r.insert(window));
}

pub(super) fn take_reveal(window: WindowId) -> bool {
    REVEAL.with_borrow_mut(|r| r.remove(&window))
}

pub(super) fn find_marks(window: WindowId) -> Option<FindMarks> {
    FIND.with_borrow(|f| f.get(&window).map(|(m, _)| m.clone()))
}

/// A match painted in the current block: which it is (0 the first), counted on.
pub(super) fn next_in_current(window: WindowId) -> usize {
    FIND.with_borrow_mut(|f| {
        f.get_mut(&window).map_or(usize::MAX, |(_, n)| {
            *n += 1;
            *n - 1
        })
    })
}

/// The word under a window point asked for (whole: its whole paragraph, a triple-click's): the shared view painted
/// under it answers as it's next painted (take_word).
pub fn ask_word_at(window: WindowId, at: Point<Pixels>, whole: bool) {
    WORD_ASKED.with_borrow_mut(|w| w.insert(window, (at, whole, 0)));
    WORD_FOUND.with_borrow_mut(|w| w.remove(&window));
}

/// The word asked for, found: its ends as window points, to set as the shared selection (a view drawn again with it
/// once it's found). Called as each frame's drawn: an ask no view's answered by the frame after (a click off any
/// text) is let go of, not answered later by whatever's drawn under that point then.
pub fn take_word(window: WindowId) -> Option<(Point<Pixels>, Point<Pixels>)> {
    let found = WORD_FOUND.with_borrow_mut(|w| w.remove(&window));
    if found.is_none() {
        WORD_ASKED.with_borrow_mut(|w| {
            if let Some(ask) = w.get_mut(&window) {
                ask.2 += 1;
                if ask.2 > 1 {
                    w.remove(&window);
                }
            }
        });
    }
    found
}

/// The point a word's asked for under, if it's in bounds, and whether its whole paragraph's asked for (taken: one
/// view answers).
pub(super) fn word_asked_in(window: WindowId, bounds: &gpui::Bounds<Pixels>) -> Option<(Point<Pixels>, bool)> {
    WORD_ASKED.with_borrow_mut(|w| {
        let (at, whole, _) = *w.get(&window)?;
        bounds.contains(&at).then(|| w.remove(&window)).flatten().map(|_| (at, whole))
    })
}

pub(super) fn word_found(window: WindowId, ends: (Point<Pixels>, Point<Pixels>)) {
    WORD_FOUND.with_borrow_mut(|w| w.insert(window, ends));
}

/// A window's shared selection now (None: none), set before the views under it are drawn; what they selected last is
/// let go. Each window its own.
pub fn set_shared_selection(window: WindowId, selection: Option<(Point<Pixels>, Point<Pixels>)>) {
    set_selection(window, selection, false);
}

/// A chat press beside the text includes its line when dragged upward.
pub fn set_chat_selection(window: WindowId, selection: Option<(Point<Pixels>, Point<Pixels>)>) {
    set_selection(window, selection, true);
}

fn set_selection(window: WindowId, selection: Option<(Point<Pixels>, Point<Pixels>)>, include_margin_line: bool) {
    SHARED.with_borrow_mut(|s| match selection {
        Some((anchor, head)) => {
            s.insert(window, SharedSelection { anchor, head, include_margin_line });
        }
        None => {
            s.remove(&window);
        }
    });
    PIECES.with_borrow_mut(|p| {
        p.remove(&window);
    });
}

/// What the views under a window's shared selection selected as they were last drawn: (each one's top, its text), in
/// order, each once (drawn twice, not twice over).
pub fn shared_pieces(window: WindowId) -> Vec<(Pixels, String, bool)> {
    pieces(window, |p| (px(f32::from_bits(p.top)), p.text.clone(), p.line))
}

/// Those in a block of a conversation: which (piece_block), the text, whether it's a line of the lines around it.
pub fn shared_block_pieces(window: WindowId) -> Vec<(usize, String, bool)> {
    pieces(window, |p| Some((p.block?, p.text.clone(), p.line))).into_iter().flatten().collect()
}

fn pieces<T>(window: WindowId, read: impl Fn(&Piece) -> T) -> Vec<T> {
    PIECES.with_borrow(|p| {
        let mut seen = std::collections::HashSet::new();
        p.get(&window).into_iter().flatten().filter(|p| seen.insert(*p)).map(read).collect()
    })
}

/// Painted before a conversation's block (its place in it) and after (None): what's selected between is that block's.
pub fn piece_block(block: Option<usize>) -> impl gpui::IntoElement {
    gpui::Styled::absolute(gpui::canvas(|_, _, _| (), move |_, (), _, _| BLOCK.set(block)))
}

/// The columns a window's shared selection keeps to (None: the whole window), set with it.
pub fn set_shared_lane(window: WindowId, lane: Option<(Pixels, Pixels)>) {
    LANE.with_borrow_mut(|l| match lane {
        Some(lane) => {
            l.insert(window, lane);
        }
        None => {
            l.remove(&window);
        }
    });
}

/// The top and bottom of the view a window's shared selection is in, one that scrolls (None: none said), set with it.
/// The selection then takes text out of sight too, past the view's edges or past a capped box's, where it goes on over
/// it; its ends are where they are though the view's scrolled away from them. Without one, only what's in sight.
pub fn set_shared_view(window: WindowId, view: Option<(Pixels, Pixels)>) {
    VIEW.with_borrow_mut(|v| match view {
        Some(view) => {
            v.insert(window, view);
        }
        None => {
            v.remove(&window);
        }
    });
}

pub(super) fn shared_view(window: WindowId) -> Option<(Pixels, Pixels)> {
    VIEW.with_borrow(|v| v.get(&window).copied())
}

pub(super) fn shared_lane(window: WindowId) -> Option<(Pixels, Pixels)> {
    LANE.with_borrow(|l| l.get(&window).copied())
}

pub(super) fn shared_selection(window: WindowId) -> Option<SharedSelection> {
    SHARED.with_borrow(|s| s.get(&window).copied())
}

pub(super) fn add_piece(window: WindowId, top: Pixels, text: String) {
    let lines = LINES.get();
    let piece = Piece { top: f32::from(top).to_bits(), text, line: lines, block: BLOCK.get() };
    PIECES.with_borrow_mut(|p| p.entry(window).or_default().push(piece));
}

/// What's painted now (lines: SharedText's) is lines of the lines around it, joined by newlines when copied.
pub(super) fn painting_lines(lines: bool) {
    LINES.set(lines);
}

/// The pointer over a picture that opens large: the magnifying glass on macOS (GPUI's vertical-text I-beam, which the
/// app makes the glass: client_core::macos_cursor::glass_for_vertical_ibeam); elsewhere the hand.
pub const PICTURE_CURSOR: gpui::CursorStyle = if cfg!(target_os = "macos") {
    gpui::CursorStyle::IBeamCursorForVerticalLayout
} else {
    gpui::CursorStyle::PointingHand
};
