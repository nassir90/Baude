//! The one list to pick from: a search over it (typed into at once), its rows under their groups' names, one of them
//! lit. Typing narrows it and lights the first match, the arrows and Page keys move the light, Enter or a click picks,
//! Esc closes. The model pickers', Forward's and the context pickers' are all this.

use std::rc::Rc;

use gpui::{
    AnyElement, App, Div, Entity, FocusHandle, Focusable, FontWeight, InteractiveElement, IntoElement, ParentElement, RenderOnce,
    ScrollHandle, SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_kit::{
    input::{Enter, Escape, Input, InputState, MoveDown, MovePageDown, MovePageUp, MoveUp},
    v_flex as column,
};

use crate::{model_palette::{Ink, palette_row}, prefs_kit as kit};

/// A row's height, the search's too (the header's other lists' rows').
pub const ROW: f32 = 32.;
/// How far a Page key moves.
const PAGE: isize = 10;

/// One thing to pick.
pub struct PickRow {
    /// What it's picked by, no other row's.
    pub key: String,
    /// What a search looks in (every word typed must be there, in any case).
    pub words: String,
    /// The name over it and those after it of the same group; None after a group: a rule.
    pub group: Option<String>,
    /// Its icon or picture; None: no room left for one.
    pub mark: Option<AnyElement>,
    pub label: SharedString,
    /// Said quietly after it (a Bot's host).
    pub tail: Option<SharedString>,
    pub tip: Option<SharedString>,
    pub ticked: bool,
    /// It can't be picked here: greyed (its tip says why), and passed over by the keys.
    pub barred: bool,
    /// A rule over it (a menu's next part).
    pub ruled: bool,
}

impl PickRow {
    pub fn new(key: impl Into<String>, label: impl Into<SharedString>) -> Self {
        let label = label.into();
        Self {
            key: key.into(),
            words: label.to_string(),
            group: None,
            mark: None,
            label,
            tail: None,
            tip: None,
            ticked: false,
            barred: false,
            ruled: false,
        }
    }
}

type OnPick = Rc<dyn Fn(&str, &mut Window, &mut App)>;
type OnClose = Rc<dyn Fn(&mut Window, &mut App)>;
type Foot = Box<dyn FnOnce(Option<&str>, &mut Window, &mut App) -> AnyElement>;

/// Which row's lit, for as long as the list is open.
struct Lit {
    at: Option<String>,
    /// The words searched when it was lit.
    typed: Vec<String>,
    /// The search's hidden: what has the keys instead.
    keys: FocusHandle,
    scroll: ScrollHandle,
    /// It's had rows to light one of.
    had_rows: bool,
    /// Whether the search was shown.
    searched: bool,
    /// It's moved: scrolled into view as it's next drawn.
    reveal: bool,
}

#[derive(IntoElement)]
pub struct PickList {
    id: SharedString,
    search: Entity<InputState>,
    searched: bool,
    rows: Vec<PickRow>,
    ink: Ink,
    max: f32,
    none: SharedString,
    click_lights: bool,
    quiet: bool,
    on_pick: OnPick,
    on_close: Option<OnClose>,
    foot: Option<Foot>,
}

impl PickList {
    pub fn new(
        id: impl Into<SharedString>,
        search: &Entity<InputState>,
        rows: Vec<PickRow>,
        ink: Ink,
        none: impl Into<SharedString>,
        on_pick: impl Fn(&str, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            search: search.clone(),
            searched: true,
            rows,
            ink,
            max: 420.,
            none: none.into(),
            click_lights: false,
            quiet: false,
            on_pick: Rc::new(on_pick),
            on_close: None,
            foot: None,
        }
    }

    /// The rows' height at most, before they scroll.
    pub fn max(mut self, max: f32) -> Self {
        self.max = max;
        self
    }

    /// Whether the search is shown (few enough rows need none: the list itself has the keys).
    pub fn searched(mut self, searched: bool) -> Self {
        self.searched = searched;
        self
    }

    /// Nothing lit till a key or a search lights it (a menu).
    pub fn quiet(mut self) -> Self {
        self.quiet = true;
        self
    }

    /// What Esc does, where what holds the list doesn't see to it.
    pub fn on_close(mut self, close: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(Rc::new(close));
        self
    }

    /// Something under the rows, told which is lit. A click then lights a row and a double click picks it, so what's
    /// under them can be filled in first.
    pub fn foot(mut self, foot: impl FnOnce(Option<&str>, &mut Window, &mut App) -> AnyElement + 'static) -> Self {
        self.click_lights = true;
        self.foot = Some(Box::new(foot));
        self
    }
}

/// The words of a search, as they're looked for.
pub(crate) fn words(typed: &str) -> Vec<String> {
    typed.to_lowercase().split_whitespace().map(str::to_owned).collect()
}

/// Whether what a row's looked for in has every word typed.
pub(crate) fn found(said: &str, typed: &[String]) -> bool {
    let said = said.to_lowercase();
    typed.iter().all(|w| said.contains(w.as_str()))
}

/// Which of the rows shown (key, can be picked) is lit: at if it's still there and nothing was typed since, else the
/// one ticked (nothing searched), else the first that can be picked. gone: what `at` was went from a list with something
/// filled in for it: none is, till one's picked again.
fn lit_at<'a>(rows: &[(&'a str, bool)], at: Option<&str>, ticked: Option<&str>, typed: bool, searched: bool, gone: bool) -> Option<&'a str> {
    let there = |key: Option<&str>| rows.iter().find(|(k, can)| *can && Some(*k) == key).map(|(k, _)| *k);
    let first = || rows.iter().find(|(_, can)| *can).map(|(k, _)| *k);
    if typed && searched {
        return first();
    }
    if gone && there(at).is_none() {
        return None;
    }
    there(at).or_else(|| there(ticked)).or_else(first)
}

/// The row by rows on from the one lit (up: less than 0), past those that can't be picked, stopping at either end.
fn stepped<'a>(rows: &[(&'a str, bool)], at: Option<&str>, by: isize) -> Option<&'a str> {
    let can: Vec<&'a str> = rows.iter().filter(|(_, can)| *can).map(|(k, _)| *k).collect();
    let last = can.len().checked_sub(1)?;
    let Some(now) = can.iter().position(|k| Some(*k) == at) else { return can.first().copied() };
    can.get(now.saturating_add_signed(by).min(last)).copied()
}

/// Where a list's light starts.
#[derive(Default)]
pub(crate) struct Starts<'a> {
    pub ticked: Option<&'a str>,
    /// Nowhere, till a key or a search lights a row.
    pub quiet: bool,
    /// Something's filled in for the row that's lit: gone, no other's lit in its place.
    pub filled: bool,
}

/// The keys of a list to pick from, however its rows are drawn: which is lit, moved by the arrows and Page keys.
pub(crate) struct Keys {
    pub lit: Option<String>,
    /// It's moved: to be scrolled into view.
    pub moved: bool,
    pub scroll: ScrollHandle,
    /// What has the keys with no search shown.
    pub handle: FocusHandle,
    state: Entity<Lit>,
    rows: Rc<Vec<(String, bool)>>,
}

impl Keys {
    /// Asked as the list's drawn: search, if one's shown, with typed in it; rows, those it found (its key, whether it can
    /// be picked). Kept only while the list is drawn, so each opening starts anew.
    pub fn of(id: &str, search: Option<&Entity<InputState>>, typed: Vec<String>, rows: Vec<(String, bool)>, starts: Starts, window: &mut Window, cx: &mut App) -> Self {
        let searched = search.is_some();
        let borrowed: Vec<(&str, bool)> = rows.iter().map(|(k, can)| (k.as_str(), *can)).collect();
        let mut opened = false;
        let state = window.use_keyed_state(SharedString::from(format!("{id}-lit")), cx, |_, cx| {
            opened = true;
            Lit { at: None, typed: Vec::new(), keys: cx.focus_handle(), scroll: ScrollHandle::new(), searched, had_rows: false, reveal: true }
        });
        let (lit, moved, handle, scroll, turned) = state.update(cx, |s, _| {
            let retyped = s.typed != typed;
            let gone = starts.quiet || starts.filled && !opened && !retyped && s.had_rows;
            s.had_rows |= !borrowed.is_empty();
            let turned = std::mem::replace(&mut s.searched, searched) != searched;
            let at = lit_at(&borrowed, s.at.as_deref(), starts.ticked, retyped, !typed.is_empty(), gone).map(str::to_owned);
            let moved = std::mem::take(&mut s.reveal) || retyped || s.at != at;
            s.at.clone_from(&at);
            s.typed = typed;
            (at, moved, s.keys.clone(), s.scroll.clone(), turned)
        });
        // (no search to have the keys, or it's come or gone while the list was open: to what has them now)
        if turned || (opened && !searched) {
            let handle = search.map_or_else(|| handle.clone(), |s| s.read(cx).focus_handle(cx));
            window.defer(cx, move |window, cx| window.focus(&handle, cx));
        }
        Self { lit, moved, scroll, handle, state, rows: Rc::new(rows) }
    }

    /// The keys heard by list, all round the rows and their search: Enter picks the one lit (and whether Ctrl or ⌘ was
    /// held with it).
    pub fn bind(self, list: Stateful<Div>, on_pick: impl Fn(&str, bool, &mut Window, &mut App) + 'static) -> Stateful<Div> {
        let step = |by: isize| {
            let (state, keys) = (self.state.clone(), self.rows.clone());
            move |cx: &mut App| {
                state.update(cx, |s, cx| {
                    let rows: Vec<(&str, bool)> = keys.iter().map(|(k, can)| (k.as_str(), *can)).collect();
                    let to = stepped(&rows, s.at.as_deref(), by).map(str::to_owned);
                    if s.at != to {
                        s.at = to;
                        s.reveal = true;
                        cx.notify();
                    }
                });
                cx.stop_propagation();
            }
        };
        let (up, down, page_up, page_down) = (step(-1), step(1), step(-PAGE), step(PAGE));
        let (lit, state) = (self.lit, self.state);
        list.capture_action(move |_: &MoveUp, _, cx| up(cx))
            .capture_action(move |_: &MoveDown, _, cx| down(cx))
            .capture_action(move |_: &MovePageUp, _, cx| page_up(cx))
            .capture_action(move |_: &MovePageDown, _, cx| page_down(cx))
            .capture_action(move |enter: &Enter, window, cx| {
                cx.stop_propagation();
                if let Some(key) = &lit {
                    on_pick(key, enter.secondary, window, cx);
                    // (still open, what's picked put first: it's gone to where it is now)
                    state.update(cx, |s, _| s.reveal = true);
                }
            })
    }
}

impl RenderOnce for PickList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { id, search, searched, rows, ink, max, none, click_lights, quiet, on_pick, on_close, foot } = self;
        let ticks = rows.iter().any(|r| r.ticked);
        let typed = if searched { words(&search.read(cx).value()) } else { Vec::new() };
        let shown: Vec<PickRow> = rows.into_iter().filter(|r| found(&r.words, &typed)).collect();
        let keys = Keys::of(
            &id,
            searched.then_some(&search),
            typed,
            shown.iter().map(|r| (r.key.clone(), !r.barred)).collect(),
            Starts { ticked: shown.iter().find(|r| r.ticked).map(|r| r.key.as_str()), quiet, filled: click_lights },
            window,
            cx,
        );

        let mut list = div()
            .id(SharedString::from(format!("{id}-list")))
            .flex()
            .flex_col()
            .gap(px(2.))
            .max_h(px(max))
            .overflow_y_scroll()
            .track_scroll(&keys.scroll);
        let mut group: Option<String> = None;
        let mut at = 0;
        let empty = shown.is_empty();
        for r in shown {
            if r.group != group {
                match &r.group {
                    Some(name) => {
                        list = list.child(
                            div()
                                .flex_none()
                                .px(px(8.))
                                .pt(px(8.))
                                .pb(px(2.))
                                .text_xs()
                                .font_weight(FontWeight::BOLD)
                                .text_color(ink.dim)
                                .child(name.clone()),
                        );
                    }
                    None => list = list.child(div().flex_none().h(px(1.)).my(px(4.)).bg(ink.fg.opacity(0.12))),
                }
                at += 1;
                group.clone_from(&r.group);
            }
            if r.ruled {
                list = list.child(div().flex_none().h(px(1.)).my(px(4.)).bg(ink.fg.opacity(0.12)));
                at += 1;
            }
            let on = keys.lit.as_deref() == Some(r.key.as_str());
            let ticked_here = r.ticked;
            if on && keys.moved {
                keys.scroll.scroll_to_item(at);
            }
            at += 1;
            let row = palette_row(
                SharedString::from(format!("{id}-row-{}", r.key)),
                r.mark,
                div().flex().items_center().gap(px(8.))
                    .child(div().flex_1().min_w_0().truncate().child(r.label))
                    .children(r.tail.map(|t| div().flex_none().text_size(px(12.)).text_color(ink.dim).child(t))),
                ticks.then_some(r.ticked),
                ink.fg,
            )
            .flex_none()
            .when(on, |d| d.bg(ink.fg.opacity(0.1)))
            .when_some(r.tip, |d, tip| {
                d.tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
            });
            list = list.child(if r.barred {
                // (still there to hover: its tip says why)
                // (one in use as it is, with nothing to pick instead, isn't greyed)
                row.when(!ticked_here, |d| d.opacity(0.5)).into_any_element()
            } else {
                let (key, pick, state) = (r.key, on_pick.clone(), keys.state.clone());
                row.cursor_pointer()
                    .when(!on, |d| d.hover(|s| s.bg(ink.fg.opacity(0.06))))
                    .on_click(move |ev, window, cx| {
                        if click_lights && ev.click_count() < 2 {
                            state.update(cx, |s, cx| {
                                s.at = Some(key.clone());
                                cx.notify();
                            });
                        } else {
                            pick(&key, window, cx);
                        }
                    })
                    .into_any_element()
            });
        }

        let foot = foot.map(|f| f(keys.lit.as_deref(), window, cx));
        let handle = keys.handle.clone();
        keys.bind(column().id(id).gap(px(4.)), move |key, _, window, cx| on_pick(key, window, cx))
            .when_some(on_close, |d, close| {
                d.capture_action(move |_: &Escape, window, cx| {
                    cx.stop_propagation();
                    close(window, cx);
                })
            })
            .map(|d| {
                if searched {
                    d.child(crate::fields::search_field(Input::new(&search), cx).h(px(ROW)))
                } else {
                    // (the search's own keys, with no search to have them)
                    d.key_context("Input").track_focus(&handle)
                }
            })
            .child(list)
            .when(empty, |d| {
                d.child(div().px(px(8.)).py(px(8.)).text_center().text_color(ink.dim).child(none))
            })
            .children(foot)
    }
}

/// An icon for a row, in its words' colour.
pub fn mark(icon: &str, ink: Ink) -> AnyElement {
    kit::icon(kit::icon_path(icon), 16.).text_color(ink.fg).into_any_element()
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use gpui::{AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled, TestAppContext, VisualTestContext, Window, div, px};
    use gpui_kit::input::InputState;

    use super::{Ink, PickList, PickRow, lit_at, stepped, words};

    const ROWS: &[(&str, bool)] = &[("a", false), ("b", true), ("c", false), ("d", true), ("e", true)];

    #[test]
    fn it_opens_on_the_one_ticked_and_typing_lights_the_first_match() {
        assert_eq!(lit_at(ROWS, None, Some("d"), false, false, false), Some("d"));
        // (none ticked, or one that can't be picked: the first that can)
        assert_eq!(lit_at(ROWS, None, None, false, false, false), Some("b"));
        assert_eq!(lit_at(ROWS, None, Some("a"), false, false, false), Some("b"));
        assert_eq!(lit_at(ROWS, Some("e"), Some("d"), true, true, false), Some("b"));
        // (moved since: it stays, the search emptied too; gone: back to the one ticked)
        assert_eq!(lit_at(ROWS, Some("e"), Some("d"), false, true, false), Some("e"));
        assert_eq!(lit_at(ROWS, Some("e"), Some("d"), true, false, false), Some("e"));
        assert_eq!(lit_at(ROWS, Some("gone"), Some("d"), false, false, false), Some("d"));
        assert_eq!(lit_at(&[], Some("e"), None, false, false, false), None);
        // (what was lit went, with something filled in for it: none is, never another)
        assert_eq!(lit_at(ROWS, Some("gone"), None, false, false, true), None);
        assert_eq!(lit_at(ROWS, Some("e"), None, false, false, true), Some("e"));
        assert_eq!(lit_at(ROWS, None, None, false, false, true), None);
    }

    #[test]
    fn the_keys_pass_over_what_cant_be_picked_and_stop_at_the_ends() {
        assert_eq!(stepped(ROWS, Some("b"), 1), Some("d"));
        assert_eq!(stepped(ROWS, Some("d"), -1), Some("b"));
        assert_eq!(stepped(ROWS, Some("b"), -1), Some("b"));
        assert_eq!(stepped(ROWS, Some("b"), 10), Some("e"));
        assert_eq!(stepped(ROWS, Some("e"), 1), Some("e"));
        assert_eq!(stepped(&[("a", false)], None, 1), None);
    }

    #[test]
    fn a_search_is_its_words_in_any_case() {
        assert_eq!(words("  Opus  5 "), ["opus", "5"]);
    }

    /// A window holding a list over a search, what it picked and how often it was closed.
    struct Holder {
        search: Entity<InputState>,
        searched: bool,
        foot: bool,
        gone: Option<&'static str>,
        picked: Rc<RefCell<Vec<String>>>,
        closed: Rc<RefCell<usize>>,
    }

    impl Render for Holder {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let fg = gpui::black();
            let row = |key: &str, group: Option<&str>, ticked, barred| PickRow {
                group: group.map(str::to_owned),
                ticked,
                barred,
                ..PickRow::new(key, key.to_owned())
            };
            let rows = vec![
                row("opus", Some("Claude"), false, false),
                row("sonnet", Some("Claude"), true, false),
                row("gpt", Some("GPT"), false, true),
                row("qwen", Some("Qwen"), false, false),
                row("own", None, false, false),
            ];
            let rows = rows.into_iter().filter(|r| self.gone != Some(r.key.as_str())).collect();
            let (picked, closed) = (self.picked.clone(), self.closed.clone());
            let list = PickList::new("test", &self.search, rows, Ink { fg, dim: fg }, "none", move |key, _, _| {
                picked.borrow_mut().push(key.to_owned());
            })
            .searched(self.searched)
            .on_close(move |_, _| *closed.borrow_mut() += 1);
            let list = if self.foot { list.foot(|_, _, _| div().into_any_element()) } else { list };
            div().size_full().child(list)
        }
    }

    type Opened<'a> = (Entity<Holder>, Rc<RefCell<Vec<String>>>, Rc<RefCell<usize>>, &'a mut VisualTestContext);

    fn open(cx: &mut TestAppContext, searched: bool, foot: bool) -> Opened<'_> {
        cx.update(gpui_kit::init);
        let (picked, closed) = (Rc::<RefCell<Vec<String>>>::default(), Rc::<RefCell<usize>>::default());
        let mut held = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let search = cx.new(|cx| InputState::new(window, cx));
            search.update(cx, |s, cx| s.focus(window, cx));
            let holder = cx.new(|cx: &mut Context<Holder>| {
                cx.observe(&search, |_, _, cx| cx.notify()).detach();
                Holder { search, searched, foot, gone: None, picked: picked.clone(), closed: closed.clone() }
            });
            held = Some(holder.clone());
            gpui_kit::Root::new(holder, window, cx)
        });
        let holder = held.unwrap();
        cx.simulate_resize(gpui::size(px(400.), px(600.)));
        cx.run_until_parked();
        (holder, picked, closed, cx)
    }

    #[gpui::test]
    fn the_keys_move_the_light_pick_and_close(cx: &mut TestAppContext) {
        let (holder, picked, closed, cx) = open(cx, true, false);
        let mut pressed = |keys: &str| {
            cx.simulate_keystrokes(keys);
            cx.run_until_parked();
            std::mem::take(&mut *picked.borrow_mut())
        };
        assert_eq!(pressed("enter"), ["sonnet"], "it opens on the one ticked");
        assert_eq!(pressed("down enter"), ["qwen"], "past the one that can't be picked");
        assert_eq!(pressed("up up up enter"), ["opus"], "and stops at the top");
        assert_eq!(pressed("pagedown enter"), ["own"]);
        assert_eq!(pressed("q w enter"), ["qwen"], "typing lights the first match");
        assert_eq!(pressed("z enter"), Vec::<String>::new(), "none found, none picked");
        assert_eq!(pressed("escape"), Vec::<String>::new());
        assert_eq!(*closed.borrow(), 1);
        assert_eq!(holder.read_with(cx, |h, cx| h.search.read(cx).value().to_string()), "qwz");
    }

    #[gpui::test]
    fn with_no_search_the_list_has_the_keys(cx: &mut TestAppContext) {
        let (_, picked, closed, cx) = open(cx, false, false);
        cx.simulate_keystrokes("down enter escape");
        assert_eq!((picked.borrow().as_slice(), *closed.borrow()), (["qwen".to_owned()].as_slice(), 1));
    }

    #[gpui::test]
    fn a_click_picks_but_only_lights_over_a_foot(cx: &mut TestAppContext) {
        // (under the search: 32 and 4, Claude's name, then its first row)
        let first = gpui::point(px(60.), px(36. + 26. + 2. + 16.));
        let (_, picked, _, cx2) = open(cx, true, false);
        cx2.simulate_click(first, gpui::Modifiers::default());
        assert_eq!(picked.borrow().as_slice(), ["opus"]);
        let (_, picked, _, cx) = open(cx, true, true);
        cx.simulate_click(first, gpui::Modifiers::default());
        assert!(picked.borrow().is_empty());
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        assert_eq!(picked.borrow().as_slice(), ["opus"]);
    }

    #[gpui::test]
    fn the_one_lit_over_a_foot_going_lights_no_other(cx: &mut TestAppContext) {
        let (holder, picked, _, cx) = open(cx, true, true);
        cx.simulate_keystrokes("down");
        cx.run_until_parked();
        holder.update(cx, |h, cx| {
            h.gone = Some("qwen");
            cx.notify();
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        assert!(picked.borrow().is_empty());
        cx.simulate_keystrokes("down enter");
        assert_eq!(picked.borrow().as_slice(), ["opus"]);
    }

    #[gpui::test]
    fn a_search_coming_or_going_keeps_the_keys(cx: &mut TestAppContext) {
        let (holder, picked, _, cx) = open(cx, false, false);
        for searched in [true, false] {
            holder.update(cx, |h, cx| {
                h.searched = searched;
                cx.notify();
            });
            cx.run_until_parked();
            cx.simulate_keystrokes("enter");
        }
        assert_eq!(picked.borrow().as_slice(), ["sonnet", "sonnet"]);
    }
}
