//! The shared searchable host list and its single-selection popover.
use std::rc::Rc;

use gpui::{
    App, ClickEvent, Context, Div, Entity, Focusable, InteractiveElement, ParentElement,
    SharedString, Stateful, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px, svg,
};
use gpui_kit::{
    ActiveTheme,
    button::Button,
    input::{Input, InputState},
    popover::{Popover, PopoverState},
    press::OpensOnRightClick as _,
};

/// Its text, wherever it's opened (GTK's .host-list: 0.82rem).
pub const TEXT: f32 = 13.;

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
) -> Div {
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
) -> Div {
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
) -> Div {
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

/// The line between what's picked and the rest.
pub fn rule(theme: &gpui_kit::Theme) -> Div {
    div().h(px(1.)).my(px(3.)).w_full().flex_none().bg(theme.border)
}

#[allow(clippy::too_many_arguments)]
fn render_list<T: 'static>(
    search: &Entity<InputState>,
    id: &str,
    mut items: Vec<Item>,
    picked: &[String],
    several: bool,
    on_pick: Pick<T>,
    on_menu: Option<Menu<T>>,
    picked_first: bool,
    face: impl Fn(&str) -> Option<gpui::AnyElement>,
    cx: &mut Context<T>,
) -> Div {
    if picked_first {
        items.sort_by_key(|item| !picked.contains(&item.key));
    }
    let mut previous_on = false;
    let theme = cx.theme().clone();
    let query = search.read(cx).value().to_lowercase();
    let mut list = div()
        .flex()
        .flex_col()
        .flex_shrink_0()
        .gap(px(2.))
        .text_size(px(TEXT))
        .child(div().pb(px(4.)).child(crate::fields::search_field(Input::new(search), cx)));
    for item in items
        .into_iter()
        .filter(|i| query.is_empty() || i.name.to_lowercase().contains(&query))
    {
        let on = picked.contains(&item.key);
        if picked_first && previous_on && !on {
            list = list.child(rule(&theme));
        }
        previous_on = on;
        let (pick, key) = (on_pick.clone(), item.key.clone());
        let menu = on_menu.clone().map(|m| (m, item.key.clone()));
        let row = option(SharedString::from(format!("{id}-{}", item.key)), on, &theme);
        list = list.child(
            row.children(face(&item.key))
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
                .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                    let m = ev.modifiers();
                    let additive = several && (m.shift || m.control || m.platform);
                    pick(this, key.clone(), additive, window, cx);
                }))
                .when_some(menu, |el, (menu, key)| {
                    let list = cx.entity();
                    el.opens_on_right_click(move |at, on, window, cx| {
                        cx.stop_propagation();
                        list.update(cx, |this, cx| menu(this, key.clone(), at, on, window, cx));
                    })
                }),
        );
    }
    list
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
pub fn dropdown(id: &str, list: Div, look: crate::prefs_kit::Look, width: f32) -> gpui::Stateful<Div> {
    use gpui::IntoElement;
    crate::prefs_kit::drop_list(vec![list.into_any_element()], look, width)
        .id(SharedString::from(format!("host-options-{id}")))
        .max_h(px(420.)).overflow_y_scroll()
}

pub fn picker(
    id: &'static str,
    trigger: Button,
    search: &Entity<InputState>,
    choices: impl Fn() -> (Vec<Item>, String) + 'static,
    pick: impl Fn(String, &mut Window, &mut App) + 'static,
    toggle: impl Fn(bool, &mut App) + 'static,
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
            toggle(*open, cx);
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
