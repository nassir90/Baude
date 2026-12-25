//! Find in a conversation (⌘F/Ctrl+F), one bar for every one there is: a chat's, Meta's, a side question's, a
//! subagent's, and Record's reading view and its Meta. A bar over the conversation with the words looked for, its count
//! ("3 of 12", "No matches"), previous, next and ×; every match shaded where it is, the current one stronger
//! (gpui-kit's found_in) and brought into view, in a code box's own scroller too. Enter and ⌘G step on, with Shift
//! back, wrapping; Esc or × closes it, the focus back where it was.
//!
//! Whoever shows the conversation keeps the bar while it's open: it tells it what's said as it's drawn (`read`), draws
//! each message through it (`mark`), and lets go of it when it says it's closed.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    rc::Rc,
};

use client_core::{copy::say, find};
use gpui::{
    AnyElement, App, AppContext, Bounds, Context, Entity, EventEmitter, FocusHandle, Focusable, InteractiveElement,
    IntoElement, KeyBinding, ListOffset, ListState, ParentElement, Pixels, Render, ScrollHandle, SharedString, Styled,
    Subscription, Window, actions, div, point, px,
};
use gpui_kit::{
    ActiveTheme,
    input::{Input, InputEvent, InputState},
    text::{FindMarks, FoundSpot, found_in},
};

use crate::ui::{flat, icon};

actions!(chat_find, [NextMatch, PreviousMatch]);

const CONTEXT: &str = "ChatFind";

/// ⌘G and ⇧⌘G (Ctrl+G, Ctrl+Shift+G) while the bar has the keys, Shift+Enter with them.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new(gpui_kit::secondary!("g"), NextMatch, Some(CONTEXT)),
        KeyBinding::new(gpui_kit::secondary!("shift-g"), PreviousMatch, Some(CONTEXT)),
        KeyBinding::new("shift-enter", PreviousMatch, Some("ChatFind > Input")),
    ]);
}

/// What scrolls the conversation.
#[derive(Clone)]
pub enum Scroller {
    List(ListState),
    Page(ScrollHandle),
}

impl Scroller {
    fn view(&self) -> Bounds<Pixels> {
        match self {
            Self::List(list) => list.viewport_bounds(),
            Self::Page(page) => page.bounds(),
        }
    }

    /// Scrolled down by this much (up, if it's less than nothing).
    fn by(&self, distance: Pixels) {
        match self {
            Self::List(list) => {
                list.pause_following_tail();
                list.scroll_by(distance);
            }
            Self::Page(page) => scroll_page(page, distance),
        }
    }
}

fn scroll_page(page: &ScrollHandle, distance: Pixels) {
    let at = page.offset();
    page.set_offset(point(at.x, (at.y - distance).clamp(-page.max_offset().y, px(0.))));
}

/// × or Esc: the bar's to be let go of.
pub struct Closed;

/// A message as it was last read: what it says, and how many matches it has.
struct Said {
    text: String,
    count: usize,
}

pub struct ChatFind {
    input: Entity<InputState>,
    /// The words the matches are of.
    words: String,
    scroller: Scroller,
    said: Vec<Said>,
    /// The current match: its message, and which of that message's it is.
    at: Option<(usize, usize)>,
    /// Pick the first match in view once this frame's drawn; and which of the matches in the message at its top it may
    /// be (from, to: past it, the next message's first), halved a frame at a time as they're painted.
    from_view: bool,
    passing: Option<(usize, usize)>,
    /// Frames left to bring the current match into view in (it's painted, or laid out, a frame or two on).
    settling: u8,
    /// The next frame's drawing is waited for, to look at where it put things (bring).
    ticking: bool,
    more_before: bool,
    /// Looking for the match before the first one held, in the earlier part that's been asked for.
    searching: bool,
    /// Where each message drawn this frame is, and the current match.
    places: Rc<RefCell<BTreeMap<usize, Bounds<Pixels>>>>,
    spot: FoundSpot,
    back: Option<FocusHandle>,
    _changes: Subscription,
}

impl EventEmitter<Closed> for ChatFind {}

impl ChatFind {
    /// ⌘F in a conversation: its bar (kept in slot) opened and given the keys, looking for selected if it's a line of
    /// text, else for what it last looked for. on_close: slot emptied.
    pub fn open<T: 'static>(
        slot: Option<&Entity<Self>>,
        scroller: Scroller,
        selected: Option<String>,
        window: &mut Window,
        cx: &mut Context<T>,
        on_close: impl Fn(&mut T, &Entity<Self>) + 'static,
    ) -> Entity<Self> {
        let find = slot.cloned().unwrap_or_else(|| {
            let back = window.focused(cx);
            let find = cx.new(|cx| Self::new(scroller, back, window, cx));
            cx.subscribe(&find, move |this, find, _: &Closed, cx| {
                on_close(this, &find);
                cx.notify();
            })
            .detach();
            find
        });
        find.update(cx, |find, cx| {
            // (pressed again from somewhere else: the keys go back there)
            if !find.focused(window, cx) {
                find.back = window.focused(cx);
            }
            if let Some(words) = selected.map(|s| s.trim().to_owned()).filter(|s| !s.is_empty() && !s.contains('\n')) {
                find.look_for(&words, window, cx);
            }
            find.input.update(cx, |input, cx| {
                input.focus(window, cx);
                input.select_all_text(cx);
            });
        });
        cx.notify();
        find
    }

    fn new(scroller: Scroller, back: Option<FocusHandle>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder(say("find.placeholder", &[])));
        let changes = cx.subscribe_in(&input, window, |this, input, event, window, cx| match event {
            InputEvent::Change => {
                let words = input.read(cx).value().to_string();
                this.set_words(&words, window, cx);
            }
            InputEvent::PressEnter { .. } => this.step(true, window, cx),
            _ => {}
        });
        Self {
            input,
            words: String::new(),
            scroller,
            said: Vec::new(),
            at: None,
            from_view: false,
            passing: None,
            settling: 0,
            ticking: false,
            more_before: false,
            searching: false,
            places: Rc::default(),
            spot: FoundSpot::default(),
            back,
            _changes: changes,
        }
    }

    /// words put in the bar and looked for.
    pub fn look_for(&mut self, words: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.input.update(cx, |input, cx| input.set_value(words.to_owned(), window, cx));
        self.set_words(words, window, cx);
    }

    fn set_words(&mut self, words: &str, window: &mut Window, cx: &mut Context<Self>) {
        // (a space more: the same match still)
        if words.trim() == self.words {
            return;
        }
        self.words = words.trim().to_owned();
        for said in &mut self.said {
            said.count = count(&said.text, &self.words);
        }
        self.at = None;
        self.searching = false;
        self.from_view = !self.words.is_empty();
        self.settle(window, cx);
    }

    /// The conversation as it's drawn now, every message of it in order (nothing for one that shows none of its text),
    /// and whether there's an earlier part that isn't held. Told before its messages are drawn.
    pub fn read<'a>(
        &mut self,
        scroller: Scroller,
        said: impl IntoIterator<Item = std::borrow::Cow<'a, str>>,
        more_before: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.scroller = scroller;
        self.places.borrow_mut().clear();
        let (was_more, was_len) = (std::mem::replace(&mut self.more_before, more_before), self.said.len());
        // (the current match's message, to know it by if they've moved: an earlier part's come in front of it)
        let mut len = 0;
        let mut changed = false;
        let mut kept = None;
        let current = self.at.map(|(at, _)| at);
        for (i, text) in said.into_iter().enumerate() {
            len = i + 1;
            match self.said.get_mut(i) {
                Some(said) if said.text == text => {}
                Some(said) => {
                    if current == Some(i) {
                        kept = Some(std::mem::take(&mut said.text));
                    }
                    *said = Said { count: count(&text, &self.words), text: text.into_owned() };
                    changed = true;
                }
                None => {
                    self.said.push(Said { count: count(&text, &self.words), text: text.into_owned() });
                    changed = true;
                }
            }
        }
        if len < self.said.len() {
            self.said.truncate(len);
            changed = true;
        }
        if changed {
            if let (Some((at, nth)), Some(text)) = (self.at, kept) {
                self.at = moved(&self.said, at, &text, len.checked_sub(was_len)).map(|at| (at, nth));
            }
            self.at = self.at.filter(|(at, nth)| self.said.get(*at).is_some_and(|s| *nth < s.count));
        }
        if self.from_view && was_len == 0 && len > 0 {
            self.settle(window, cx);
        }
        if self.searching && (changed || was_more != more_before) {
            self.searching = false;
            self.step(false, window, cx);
        }
        // (once this frame's drawn: deferred, not on_next_frame, which waits for ever in a window that's covered)
        if std::mem::take(&mut self.ticking) {
            cx.defer_in(window, |this, window, cx| this.bring(window, cx));
        }
    }

    /// Message i's element, its matches shaded.
    pub fn mark(&self, i: usize, child: AnyElement, cx: &App) -> AnyElement {
        if self.words.is_empty() {
            return child;
        }
        let marks = FindMarks {
            words: self.words.clone().into(),
            found: crate::theme::token_or("found.match", gpui::hsla(0.13, 1., 0.5, 0.3), cx),
            current: crate::theme::token_or("found.current", gpui::hsla(0.1, 1., 0.5, 0.7), cx),
        };
        let nth = self.at.filter(|(at, _)| *at == i).map(|(_, nth)| nth);
        let places = Rc::clone(&self.places);
        found_in(marks, nth, Rc::clone(&self.spot), child)
            .placed(move |bounds| drop(places.borrow_mut().insert(i, bounds)))
            .into_any_element()
    }

    pub fn step(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.searching || self.words.is_empty() {
            return;
        }
        let matches = self.matches();
        let at = self.at.and_then(|at| matches.iter().position(|m| *m == at));
        // (past the first one held: the earlier part's looked in before going round to the last)
        if self.more_before && (matches.is_empty() || !forward && at.is_none_or(|at| at == 0)) {
            self.searching = true;
            return cx.notify();
        }
        (self.from_view, self.passing) = (false, None);
        self.at = find::step(at, matches.len(), forward).map(|at| matches[at]);
        self.settle(window, cx);
    }

    /// The step is past what's held of the conversation: its earlier part's wanted, and it's read (`read`) once that's
    /// come.
    pub fn wants_earlier(&self) -> bool {
        self.searching
    }

    /// The earlier part couldn't be read: no longer looked in.
    pub fn not_read(&mut self, cx: &mut Context<Self>) {
        self.searching = false;
        cx.notify();
    }

    /// Whether it has the keys.
    pub fn focused(&self, window: &Window, cx: &App) -> bool {
        self.input.focus_handle(cx).contains_focused(window, cx)
    }

    pub fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // (only if it has the keys: a click elsewhere since took them there)
        if self.focused(window, cx)
            && let Some(back) = self.back.take()
        {
            back.focus(window, cx);
        }
        cx.emit(Closed);
    }

    fn matches(&self) -> Vec<(usize, usize)> {
        self.said.iter().enumerate().flat_map(|(i, s)| (0..s.count).map(move |n| (i, n))).collect()
    }

    /// The current match brought into view once it's drawn.
    fn settle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        *self.spot.borrow_mut() = None;
        self.settling = 12;
        self.ticking = true;
        cx.notify();
    }

    fn bring(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(left) = self.settling.checked_sub(1) else { return };
        self.settling = left;
        let view = self.scroller.view();
        if self.from_view {
            // (still being read: picked once there's something to pick from, see read)
            if self.said.is_empty() {
                return;
            }
            self.from_view = false;
            let top = self.places.borrow().iter().find(|(_, b)| b.bottom() > view.top()).map(|(i, _)| *i);
            let matches = self.matches();
            self.at = matches.iter().find(|(i, _)| top.is_some_and(|top| *i >= top)).or(matches.first()).copied();
            self.passing = self.at.map(|(i, _)| (0, self.said[i].count));
            *self.spot.borrow_mut() = None;
            self.ticking = true;
            return cx.notify();
        }
        let Some((block, nth)) = self.at else { return };
        let Some(spot) = self.spot.borrow().clone() else {
            // (not drawn: a list draws only what's near its view)
            if let Scroller::List(list) = &self.scroller
                && !self.places.borrow().contains_key(&block)
            {
                list.pause_following_tail();
                list.scroll_to(ListOffset { item_ix: block, offset_in_item: px(0.) });
            }
            self.ticking = true;
            return cx.notify();
        };
        if let Some((from, to)) = self.passing {
            let (from, to) = if spot.bounds.bottom() <= view.top() { (nth + 1, to) } else { (from, nth) };
            self.passing = (from < to).then_some((from, to));
            let next = if from < to {
                Some((block, from + (to - from) / 2))
            } else if from < self.said.get(block).map_or(0, |s| s.count) {
                Some((block, from))
            } else {
                // (all of its above the view: the next message's first, if there's one)
                self.said.iter().enumerate().skip(block + 1).find(|(_, s)| s.count > 0).map(|(i, _)| (i, 0))
            };
            if let Some(next) = next.filter(|next| *next != (block, nth)) {
                self.at = Some(next);
                self.settling = 12;
                *self.spot.borrow_mut() = None;
                self.ticking = true;
                return cx.notify();
            }
        }
        let mut moved = false;
        if let Some(inside) = &spot.inside
            && let Some(by) = away(spot.bounds, inside.bounds())
            && inside.max_offset().y > px(0.)
        {
            let was = inside.offset();
            scroll_page(inside, by);
            moved = inside.offset() != was;
        }
        // (and across it, where its lines don't wrap)
        if let Some(inside) = &spot.inside {
            moved |= gpui_kit::inner_scroll::reveal_across(inside, spot.bounds);
        }
        if !moved && let Some(by) = away(spot.bounds, view) {
            self.scroller.by(by);
            moved = true;
        }
        if moved {
            *self.spot.borrow_mut() = None;
            self.ticking = true;
            cx.notify();
        } else {
            self.settling = 0;
        }
    }

    fn count(&self) -> String {
        if self.words.is_empty() {
            return String::new();
        }
        if self.searching {
            return say("find.searching", &[]);
        }
        let matches = self.matches();
        let at = self.at.and_then(|at| matches.iter().position(|m| *m == at));
        find::count(at, matches.len(), &self.words, self.more_before)
    }
}

/// How far to scroll for a match out of view to be a third of the way down it (None: it's in view).
fn away(found: Bounds<Pixels>, view: Bounds<Pixels>) -> Option<Pixels> {
    let seen = found.top() >= view.top() && found.bottom() <= view.bottom();
    (!seen && view.size.height > px(0.)).then(|| found.top() - view.top() - view.size.height / 3.)
}

/// Where the message that said text at `at` is now, added more messages held than before: where it was (it's still
/// being written), as far down as came in front of it, or wherever it's said.
fn moved(said: &[Said], at: usize, text: &str, added: Option<usize>) -> Option<usize> {
    let says = |i: usize| said.get(i).is_some_and(|s| s.text == text);
    if said.get(at).is_some_and(|s| !text.is_empty() && s.text.starts_with(text)) {
        return Some(at);
    }
    added.map(|n| at + n).filter(|i| says(*i)).or_else(|| (0..said.len()).find(|i| says(*i)))
}

fn count(text: &str, words: &str) -> usize {
    if words.is_empty() { 0 } else { find::occurrences(&drawn_text(text), words).len() }
}

/// Markdown's text as it's drawn: its words and code, not its marks, links' targets or fences (each paragraph, item
/// and block a line of its own), so a match counted here is one a view marks. A picture's alt text isn't: it's drawn.
fn drawn_text(markdown: &str) -> String {
    use pulldown_cmark::{Event, Parser, Tag, TagEnd};
    let mut out = String::new();
    let mut in_picture = false;
    let mut html = String::new();
    for event in Parser::new(markdown) {
        match event {
            Event::Start(Tag::Image { .. }) => in_picture = true,
            Event::End(TagEnd::Image) => in_picture = false,
            Event::Text(_) | Event::Code(_) if in_picture => {}
            Event::Text(t) | Event::Code(t) => out.push_str(&t),
            Event::InlineHtml(t) => out.push_str(&html_words(&t)),
            // (told a line at a time)
            Event::Html(t) => html.push_str(&t),
            Event::End(TagEnd::HtmlBlock) => out.push_str(&html_words(&std::mem::take(&mut html))),
            Event::SoftBreak | Event::HardBreak => out.push('\n'),
            Event::End(TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item | TagEnd::CodeBlock) => out.push('\n'),
            _ => {}
        }
    }
    out
}

/// What's seen of something in <>s: all of it when it isn't HTML's own (a <path>), else only what's between its tags.
fn html_words(raw: &str) -> String {
    if !gpui_kit::text::is_html(raw) {
        return raw.to_owned();
    }
    let mut out = String::new();
    let mut rest = raw;
    while let Some(at) = rest.find('<') {
        out.push_str(&rest[..at]);
        let close = if rest[at..].starts_with("<!--") { "-->" } else { ">" };
        match rest[at..].find(close) {
            Some(end) => rest = &rest[at + end + close.len()..],
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

impl Render for ChatFind {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let button = |id: &'static str, path: &'static str, tip: String| {
            flat(id).tooltip(tip).child(icon(path).text_color(theme.foreground))
        };
        div()
            .key_context(CONTEXT)
            .on_action(cx.listener(|this, _: &NextMatch, window, cx| this.step(true, window, cx)))
            .on_action(cx.listener(|this, _: &PreviousMatch, window, cx| this.step(false, window, cx)))
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(6.))
            .px(px(12.))
            .py(px(6.))
            .w_full()
            .border_b_1()
            .border_color(theme.border)
            .child(div().flex_1().min_w_0().child(Input::new(&self.input)))
            .child(div().flex_shrink_0().text_color(theme.muted_foreground).text_size(px(12.)).child(SharedString::from(self.count())))
            .child(button("find-prev", "adwaita/go-up-symbolic.svg", say("find.previous", &[]))
                .on_click(cx.listener(|this, _, window, cx| this.step(false, window, cx))))
            .child(button("find-next", "adwaita/go-down-symbolic.svg", say("find.next", &[]))
                .on_click(cx.listener(|this, _, window, cx| this.step(true, window, cx))))
            .child(button("find-close", "adwaita/window-close-symbolic.svg", say("common.close", &[]))
                .on_click(cx.listener(|this, _, window, cx| {
                    // (its input lost the keys to the press)
                    this.input.update(cx, |input, cx| input.focus(window, cx));
                    this.close(window, cx);
                })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(texts: &[&str]) -> Vec<Said> {
        texts.iter().map(|t| Said { text: (*t).to_owned(), count: count(t, "login") }).collect()
    }

    #[test]
    fn a_links_target_and_marks_arent_counted() {
        assert_eq!(count("see [docs](https://x/login) then **login**", "login"), 1);
        assert_eq!(drawn_text("![the login page](login.png)\n\nIts login").trim(), "Its login");
        assert_eq!(count("put <login> in <b title=\"login\">login</b>", "login"), 2);
        assert_eq!(count("<div class=\"login\">\n<!-- the\nlogin --> the login\n</div>", "login"), 1);
    }

    #[test]
    fn the_current_match_keeps_its_message_as_others_come() {
        // an earlier part come in front; the message still being written; gone
        let now = said(&["login one", "old", "the login page"]);
        assert_eq!(moved(&now, 0, "the login page", Some(2)), Some(2));
        assert_eq!(moved(&said(&["a", "the login page, and"]), 1, "the login page", Some(0)), Some(1));
        assert_eq!(moved(&now, 1, "something else", None), None);
    }

    #[test]
    fn a_match_in_view_stays_and_one_out_of_it_comes_a_third_down() {
        let view = Bounds::new(point(px(0.), px(100.)), gpui::size(px(300.), px(300.)));
        let at = |y: f32| Bounds::new(point(px(0.), px(y)), gpui::size(px(40.), px(20.)));
        assert_eq!(away(at(150.), view), None);
        assert_eq!(away(at(900.), view), Some(px(700.)));
        assert_eq!(away(at(20.), view), Some(px(-180.)));
    }
}
