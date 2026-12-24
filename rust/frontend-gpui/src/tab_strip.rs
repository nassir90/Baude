//! The main area's tab bar (panels.MainTabs' Adw.TabBar), Baude's and Record's alike: each tab its icon and its name,
//! the one in front a shade darker with its ×; the middle button closes one; dragged, it moves to where it's dropped
//! (libadwaita's tab bar's, as Emission's tabs: B-101). A tab that can't be closed (Baude's chat, pinned first) has no
//! × and isn't dragged, nor is one dropped before it.

use gpui::{
    AnyElement, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement, Render,
    StatefulInteractiveElement as _, Styled, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_kit::{ActiveTheme as _, menu::{ContextMenuExt as _, PopupMenu}};

/// A tab as the bar draws it.
pub struct TabLook {
    pub label: String,
    /// Its icon's asset path (adwaita/…, baude/…).
    pub icon: &'static str,
    /// Its tip (a file's path, a page's whole name).
    pub tip: String,
    /// Whether it can be closed (and dragged): a pinned one can't.
    pub closable: bool,
}

/// A tab being dragged: where it was, and its name for what's drawn under the pointer.
#[derive(Clone)]
pub struct TabDrag {
    pub from: usize,
    pub label: String,
}

impl Render for TabDrag {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        dragged(self.label.clone(), cx)
    }
}

/// The × at a tab's end (libadwaita's tab bar's), in ink: closing it, not picking it.
pub fn close_button(id: impl Into<gpui::ElementId>, ink: gpui::Hsla, close: impl Fn(&mut gpui::App) + 'static) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .absolute()
        .right(px(6.))
        .size(px(20.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .hover(move |el| el.bg(ink.opacity(0.1)))
        .child(gpui_kit::Icon::empty().path("adwaita/window-close-symbolic.svg").size(px(14.)).text_color(ink))
        .cursor_pointer()
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            close(cx);
        })
}

/// What's drawn under the pointer as a tab's dragged: its name.
pub fn dragged(label: String, cx: &gpui::App) -> gpui::Div {
    div().px(px(12.)).py(px(6.)).rounded(px(6.)).bg(cx.theme().popover).text_color(cx.theme().foreground).child(label)
}

/// What the bar asks of its window: a tab picked, closed, or moved (from, to); a tab's right-click menu, if its
/// window has one (Record's: Copy Link, Rename…), made for the tab at.
pub struct TabActions<H: 'static> {
    pub pick: fn(&mut H, usize, &mut Context<H>),
    pub close: fn(&mut H, usize, &mut Context<H>),
    pub moved: fn(&mut H, usize, usize, &mut Context<H>),
    pub menu: Option<std::rc::Rc<dyn Fn(PopupMenu, usize, &gpui::App) -> PopupMenu>>,
}

/// The bar: tabs in order, selected the one in front; me the window's entity its actions go to.
pub fn strip<H: 'static>(tabs: Vec<TabLook>, selected: usize, me: Entity<H>, actions: TabActions<H>, cx: &gpui::App) -> AnyElement {
    let ink = cx.theme().foreground;
    let TabActions { pick, close, moved, menu } = actions;
    let mut strip = div().flex().flex_row().w_full().h(px(34.)).gap(px(2.)).pb(px(3.));
    for (i, tab) in tabs.into_iter().enumerate() {
        let TabLook { label, icon, tip, closable } = tab;
        let picked = i == selected;
        let (on_pick, on_close, on_middle, on_drop) = (me.clone(), me.clone(), me.clone(), me.clone());
        let drag = TabDrag { from: i, label: label.clone() };
        let tab = div()
                .id(("main-tab", i))
                .flex_1()
                .min_w_0()
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .gap_2()
                .relative()
                .rounded(px(6.))
                .px(px(28.))
                .text_color(ink)
                .when(picked, |el| el.bg(ink.opacity(0.1)))
                .hover(|el| el.bg(ink.opacity(0.07)))
                .child(gpui_kit::Icon::empty().path(icon).size(px(14.)))
                .child(div().truncate().child(label))
                .when(picked && closable, |el| {
                    el.child(close_button(("main-tab-close", i), ink, move |cx| on_close.update(cx, |this, cx| close(this, i, cx))))
                })
                .on_click(move |_, _, cx| on_pick.update(cx, |this, cx| pick(this, i, cx)))
                .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                .when(closable, |el| {
                    el.on_mouse_down(gpui::MouseButton::Middle, move |_, _, cx| {
                        cx.stop_propagation();
                        on_middle.update(cx, |this, cx| close(this, i, cx));
                    })
                    .on_drag(drag, |d: &TabDrag, _, _, cx| cx.new(|_| d.clone()))
                    .drag_over::<TabDrag>(move |el, _, _, _| el.bg(ink.opacity(0.12)))
                    .on_drop(move |d: &TabDrag, _, cx| on_drop.update(cx, |this, cx| moved(this, d.from, i, cx)))
                });
        // (its right-click menu, where its window has one)
        strip = match menu.clone() {
            Some(menu) => strip.child(tab.context_menu(move |m, _, cx| menu(m, i, cx))),
            None => strip.child(tab),
        };
    }
    strip.into_any_element()
}
