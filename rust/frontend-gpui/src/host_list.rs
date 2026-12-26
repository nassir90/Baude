//! The shared searchable host list and its single-selection popover.
use std::rc::Rc;

use gpui::{
    App, ClickEvent, Context, Div, Entity, Focusable, InteractiveElement, IntoElement, ParentElement,
    RenderOnce, SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px, svg,
};
use gpui_kit::{
    ActiveTheme,
    button::Button,
    input::{Input, InputState},
    popover::{Popover, PopoverState},
    press::OpensOnRightClick as _,
};

use crate::pick_list::{Keys, Starts, found, words};

/// Its text, wherever it's opened (GTK's .host-list: 0.82rem).
pub const TEXT: f32 = 13.;
/// Its rows' height at most, before they scroll under its search: within a drop-down's 420, the last one cut so it's seen
/// there are more.
const ROWS: f32 = 346.;

/// A list opened: its search emptied, saying placeholder, and typed into.
pub fn opened(search: &Entity<InputState>, placeholder: &str, window: &mut Window, cx: &mut App) {
    let placeholder = placeholder.to_owned();
    search.update(cx, |s, cx| {
        s.set_value("", window, cx);
        s.set_placeholder(placeholder, window, cx);
    });
    let focus = search.read(cx).focus_handle(cx);
    window.focus(&focus, cx);
}

/// Why the host picked can't be reached, over its chats (Baude) or its notebooks (Record): a small outlined island, its
/// words selectable (P256-1).
pub fn away_note(said: String, size: f32, theme: &gpui_kit::Theme) -> Div {
    let dim = theme.muted_foreground;
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(10.))
        .py(px(6.))
        .rounded(px(8.))
        .border_1()
        .border_color(theme.border)
        .text_size(px(size))
        .text_color(dim)
        .child(crate::ui::tinted("baude/baude-no-connection-symbolic.svg", dim))
        .child(div().min_w_0().flex_1().child(crate::words::words("host-away", said)))
}

/// One host (or a filter's item): its key, its name, its icon's path.
#[derive(Clone)]
pub struct Item {
    pub key: String,
    pub name: String,
    pub icon: Option<SharedString>,
    /// Out of reach: greyed, and why under the pointer (a host gone: P314-1).
    pub faint: Option<String>,
}

pub type Pick<T> = Rc<dyn Fn(&mut T, String, bool, &mut Window, &mut Context<T>)>;
/// An item right-clicked: its key, where the pointer is (its menu shown there).
pub type Menu<T> = Rc<dyn Fn(&mut T, String, gpui::Point<gpui::Pixels>, Option<gpui::Bounds<gpui::Pixels>>, &mut Window, &mut Context<T>)>;

pub fn list<T: 'static>(
    search: &Entity<InputState>,
    id: &str,
    items: Vec<Item>,
    picked: &[String],
    several: bool,
    on_pick: Pick<T>,
    cx: &mut Context<T>,
) -> HostList {
    list_with_menu(search, id, items, picked, several, on_pick, None, cx)
}

/// list, an item right-clicked handed to on_menu (the Groups filter's Rename Group…, Delete Group).
#[allow(clippy::too_many_arguments)]
pub fn list_with_menu<T: 'static>(
    search: &Entity<InputState>,
    id: &str,
    items: Vec<Item>,
    picked: &[String],
    several: bool,
    on_pick: Pick<T>,
    on_menu: Option<Menu<T>>,
    cx: &mut Context<T>,
) -> HostList {
    render_list(search, id, items, picked, several, on_pick, on_menu, false, |_| None, cx)
}

/// A multi-select filter with the picked rows grouped before the rest.
pub fn filter_list<T: 'static>(
    search: &Entity<InputState>,
    id: &str,
    items: Vec<Item>,
    picked: &[String],
    on_pick: Pick<T>,
    face: impl Fn(&str) -> Option<gpui::AnyElement>,
    cx: &mut Context<T>,
) -> HostList {
    render_list(search, id, items, picked, true, on_pick, None, true, face, cx)
}

/// An option's row, wherever one of these lists is drawn.
pub fn option(id: impl Into<gpui::ElementId>, on: bool, theme: &gpui_kit::Theme) -> Stateful<Div> {
    let hovered = theme.foreground.opacity(0.08);
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(8.))
        .min_h(px(34.))
        .flex_shrink_0()
        .py(px(6.))
        .rounded(px(6.))
        .cursor_pointer()
        .when(on, |d| d.bg(theme.primary.opacity(0.18)))
        .when(!on, |d| d.hover(move |s| s.bg(hovered)))
}

/// An option's ground with the keys' light on it.
pub fn lit_bg(on: bool, theme: &gpui_kit::Theme) -> gpui::Hsla {
    if on { theme.primary.opacity(0.32) } else { theme.foreground.opacity(0.1) }
}

/// The line between what's picked and the rest.
pub fn rule(theme: &gpui_kit::Theme) -> Div {
    div().h(px(1.)).my(px(3.)).w_full().flex_none().bg(theme.border)
}

type Picked = Rc<dyn Fn(String, bool, &mut Window, &mut App)>;
type Menued = Rc<dyn Fn(String, gpui::Point<gpui::Pixels>, Option<gpui::Bounds<gpui::Pixels>>, &mut Window, &mut App)>;

/// The list drawn: its search, then the items its words match. The arrows light one, Enter picks it (with Ctrl or ⌘,
/// added), as every list to pick from (pick_list::Keys).
#[derive(IntoElement)]
pub struct HostList {
    id: SharedString,
    search: Entity<InputState>,
    items: Vec<(Item, bool, Option<gpui::AnyElement>)>,
    several: bool,
    /// A rule after those picked, which are first.
    ruled: bool,
    on_pick: Picked,
    on_menu: Option<Menued>,
}

#[allow(clippy::too_many_arguments)]
fn render_list<T: 'static>(
    search: &Entity<InputState>,
    id: &str,
    items: Vec<Item>,
    picked: &[String],
    several: bool,
    on_pick: Pick<T>,
    on_menu: Option<Menu<T>>,
    picked_first: bool,
    face: impl Fn(&str) -> Option<gpui::AnyElement>,
    cx: &mut Context<T>,
) -> HostList {
    let mut items: Vec<_> = items.into_iter().map(|item| (picked.contains(&item.key), face(&item.key), item)).map(|(on, face, item)| (item, on, face)).collect();
    if picked_first {
        items.sort_by_key(|(_, on, _)| !on);
    }
    let me = cx.entity();
    HostList {
        id: id.to_owned().into(),
        search: search.clone(),
        items,
        several,
        ruled: picked_first,
        on_pick: Rc::new({
            let me = me.clone();
            move |key, additive, window, cx| me.update(cx, |this, cx| on_pick(this, key, additive, window, cx))
        }),
        on_menu: on_menu.map(|menu| -> Menued { Rc::new(move |key, at, on, window, cx| me.update(cx, |this, cx| menu(this, key, at, on, window, cx))) }),
    }
}

impl RenderOnce for HostList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self { id, search, items, several, ruled, on_pick, on_menu } = self;
        let theme = cx.theme().clone();
        let typed = words(&search.read(cx).value());
        let items: Vec<_> = items.into_iter().filter(|(i, ..)| found(&i.name, &typed)).collect();
        // (nothing lit as it opens: those picked are shaded already)
        let keys = Keys::of(&id, Some(&search), typed, items.iter().map(|(i, ..)| (i.key.clone(), true)).collect(), Starts { quiet: true, ..Default::default() }, window, cx);
        let (inside, round) = gpui_kit::inner_scroll::wheel(&keys.scroll);
        let mut rows = div().id(SharedString::from(format!("{id}-rows"))).flex().flex_col().gap(px(2.)).max_h(px(ROWS)).overflow_y_scroll().track_scroll(&keys.scroll);
        let (mut previous_on, mut at) = (false, 0);
        for (item, on, face) in items {
            if ruled && previous_on && !on {
                rows = rows.child(rule(&theme));
                at += 1;
            }
            previous_on = on;
            let lit = keys.lit.as_ref() == Some(&item.key);
            if lit && keys.moved {
                keys.scroll.scroll_to_item(at);
            }
            at += 1;
            let (pick, key) = (on_pick.clone(), item.key.clone());
            let menu = on_menu.clone().map(|m| (m, item.key.clone()));
            rows = rows.child(
                option(SharedString::from(format!("{id}-{}", item.key)), on, &theme)
                    .when(lit, |d| d.bg(lit_bg(on, &theme)))
                    .children(face)
                    .children(crate::steps::mark(format!("{id}-{}", item.key), item.name.clone()))
                    .children(item.icon.map(|icon| {
                        svg()
                            .path(icon)
                            .size(px(16.))
                            .flex_shrink_0()
                            .text_color(theme.foreground)
                    }))
                    .child(div().flex_1().min_w_0().truncate().child(item.name))
                    // (out of reach: greyed, still picked as any, why under the pointer: P314-1)
                    .when_some(item.faint, |el, why| {
                        el.opacity(0.5).tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(why.clone()).build(window, cx))
                    })
                    .on_click(move |ev: &ClickEvent, window, cx| {
                        let m = ev.modifiers();
                        pick(key.clone(), several && (m.shift || m.control || m.platform), window, cx);
                    })
                    .when_some(menu, |el, (menu, key)| {
                        el.opens_on_right_click(move |at, on, window, cx| {
                            cx.stop_propagation();
                            menu(key.clone(), at, on, window, cx);
                        })
                    }),
            );
        }
        let list = div().id(id).flex().flex_col().flex_shrink_0().gap(px(6.)).text_size(px(TEXT));
        keys.bind(list, move |key, more, window, cx| on_pick(key.to_owned(), several && more, window, cx))
            .child(crate::fields::search_field(Input::new(&search), cx))
            // (in the Groups filter's menu, which scrolls too: one or the other)
            .child(div().relative().on_scroll(round).child(rows).child(div().absolute().inset_0().on_scroll(inside)))
    }
}

pub fn search<T: 'static>(window: &mut Window, cx: &mut Context<T>) -> Entity<InputState> {
    use gpui::AppContext;
    let input = cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(client_core::copy::say("subscriptions.search_hosts", &[]))
    });
    cx.observe(&input, |_, _, cx| cx.notify()).detach();
    input
}

/// Keep long menus scrollable wherever a searchable host list is used.
pub fn dropdown(id: &str, list: impl IntoElement, look: crate::prefs_kit::Look, width: f32) -> gpui::Stateful<Div> {
    crate::prefs_kit::drop_panel(vec![list.into_any_element()], look, width)
        .id(SharedString::from(format!("host-options-{id}")))
        .max_h(px(420.)).overflow_y_scroll()
}

pub fn picker(
    id: &'static str,
    trigger: Button,
    search: &Entity<InputState>,
    choices: impl Fn() -> (Vec<Item>, String) + 'static,
    pick: impl Fn(String, &mut Window, &mut App) + 'static,
    cx: &App,
) -> Popover {
    let field = search.clone();
    let reset = search.clone();
    let pick = Rc::new(pick);
    Popover::new(id)
        .anchor(gpui::Anchor::TopRight)
        .trigger(trigger)
        .track_focus(&field.read(cx).focus_handle(cx))
        .on_open_change(move |open, window, cx| {
            if *open {
                reset.update(cx, |s, cx| s.set_value("", window, cx));
            }
        })
        .content(move |_, _, cx| {
            let (items, selected) = choices();
            let pick = pick.clone();
            let action: Pick<PopoverState> = Rc::new(move |popup, key, _, window, cx| {
                popup.dismiss(window, cx);
                pick(key, window, cx);
            });
            div().id(id).w(px(236.)).max_h(px(420.)).overflow_y_scroll()
                .child(list(&field, id, items, &[selected], false, action, cx))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext as _, Render, TestAppContext, VisualTestContext};

    /// A window whose hosts filter is open: what was picked, and whether it was added.
    struct Holder {
        search: Entity<InputState>,
        picks: Vec<(String, bool)>,
    }

    impl Render for Holder {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let items = ["garden", "greenhouse", "shed"].map(|n| Item { key: n.to_owned(), name: n.to_owned(), icon: None, faint: None });
            let on_pick: Pick<Self> = Rc::new(|this, key, added, _, cx| {
                this.picks.push((key, added));
                cx.notify();
            });
            div().size_full().child(list(&self.search, "hosts", items.into(), &["shed".to_owned()], true, on_pick, cx))
        }
    }

    /// Given a hosts list open, when Enter is pressed at once, then nothing's picked; the arrows light one and Enter picks
    /// it, with Ctrl or ⌘ added to the others; a search lights its first match.
    #[gpui::test]
    fn a_host_is_picked_by_keyboard(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let mut holder = None;
        let (_, cx) = cx.add_window_view(|window, cx| {
            let search = search(window, cx);
            let view = cx.new(|_| Holder { search, picks: vec![] });
            holder = Some(view.clone());
            gpui_kit::Root::new(view, window, cx)
        });
        let holder = holder.unwrap();
        let input = holder.read_with(cx, |h, _| h.search.clone());
        cx.update(|window, cx| opened(&input, "Search hosts", window, cx));
        let press = |cx: &mut VisualTestContext, keys: &'static str| {
            cx.run_until_parked();
            for key in keys.split(' ') {
                cx.simulate_keystrokes(key);
                cx.run_until_parked();
            }
            holder.update(cx, |h, _| std::mem::take(&mut h.picks))
        };
        assert_eq!(press(cx, "enter"), []);
        assert_eq!(press(cx, "down down enter"), [("greenhouse".to_owned(), false)]);
        assert_eq!(press(cx, if cfg!(target_os = "macos") { "down cmd-enter" } else { "down ctrl-enter" }), [("shed".to_owned(), true)]);
        assert_eq!(press(cx, "g r enter"), [("greenhouse".to_owned(), false)]);
    }
}
