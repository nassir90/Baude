use gpui::{
    AnyElement, AnyWindowHandle, App, Bounds, Context, DismissEvent, Entity, Focusable as _, InteractiveElement as _, IntoElement as _,
    ParentElement as _, Pixels, Point, Styled as _, Subscription, Window, WindowId, deferred, div, px,
};
use crate::anchored;

mod app_menu_bar;
mod context_menu;
mod dropdown_menu;
mod menu_item;
mod popup_menu;
#[cfg(test)]
mod press_tests;

pub use app_menu_bar::AppMenuBar;
pub use context_menu::{ContextMenu, ContextMenuExt, ContextMenuState};
pub(crate) use context_menu::claim_right_click;
pub use dropdown_menu::DropdownMenu;
pub use popup_menu::{PopupMenu, PopupMenuItem};

/// A right-click's menu, open where the pointer was, over the whole window: kept by the view that draws it.
pub struct MenuAt {
    menu: Entity<PopupMenu>,
    at: Point<Pixels>,
    window: AnyWindowHandle,
    _closed: Subscription,
}

impl MenuAt {
    /// The menu fill makes, the keys its own while it's open and back where they were after; closed lets go of it. on:
    /// what was right-clicked (let go of there, the press leaves the menu open).
    pub fn open<T: 'static>(
        at: Point<Pixels>,
        on: Option<Bounds<Pixels>>,
        window: &mut Window,
        cx: &mut Context<T>,
        fill: impl FnOnce(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu,
        closed: impl Fn(&mut T) + 'static,
    ) -> Self {
        crate::press::begin(at, on, window);
        let before = window.focused(cx);
        let menu = PopupMenu::build(window, cx, |menu, window, cx| {
            // (as wide as GTK's popover menu at its narrowest)
            let menu = menu.min_w(px(160.));
            fill(
                match before {
                    Some(before) => menu.action_context(before),
                    None => menu,
                },
                window,
                cx,
            )
        });
        menu.focus_handle(cx).focus(window, cx);
        let _closed = cx.subscribe(&menu, move |this, _, _: &DismissEvent, cx| {
            closed(this);
            cx.notify();
        });
        cx.notify();
        Self { menu, at, window: window.window_handle(), _closed }
    }

    /// Whether window is the one it opened in: the one to draw it.
    pub fn over(&self, window: AnyWindowHandle) -> bool {
        self.window == window
    }

    pub fn over_id(&self) -> WindowId {
        self.window.window_id()
    }

    pub fn view(&self) -> AnyElement {
        deferred(
            // (gpui's own: only what takes the clicks beside the menu, not over a page)
            gpui::anchored().position(gpui::point(px(0.), px(0.))).child(
                div()
                    .w(px(100_000.))
                    .h(px(100_000.))
                    // (a click off the menu: the menu dismisses itself; one on its submenus, greyed items or padding
                    // leaves it open)
                    .occlude()
                    .child(anchored().position(self.at).snap_to_window_with_margin(px(8.)).child(self.menu.clone())),
            ),
        )
        .with_priority(4)
        .into_any_element()
    }
}

pub(crate) fn init(cx: &mut App) {
    app_menu_bar::init(cx);
    popup_menu::init(cx);
}
