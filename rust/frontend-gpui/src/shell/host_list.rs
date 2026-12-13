//! The one host list (hostfilter.HostsFilter's, as the sidebar's "All hosts" filter has it; GTK's host_list): a search
//! over the hosts, each row its icon and name, lit while it's picked, all at one text size. A click picks one and
//! closes it; where several may be picked (a filter) Shift, Ctrl or ⌘ adds it and it stays open. The Hosts and Groups
//! filters, New session's host and ☰'s Terminal, Browser… hosts all use it, so they never drift apart.

use std::rc::Rc;

use gpui::{
    ClickEvent, Context, Div, InteractiveElement, ParentElement, SharedString, StatefulInteractiveElement, Styled, Window,
    div, prelude::FluentBuilder, px, svg,
};
use gpui_kit::{ActiveTheme, Sizable, input::Input};

use super::Shell;

/// Its text, wherever it's opened (GTK's .host-list: 0.82rem).
const TEXT: f32 = 13.;

/// One host (or a filter's item): its key, its name, its icon's path.
pub(super) struct Item {
    pub key: String,
    pub name: String,
    pub icon: Option<SharedString>,
}

/// What a pick does: its key, and whether it was added to the others (a filter's Shift/Ctrl/⌘: the list stays open).
pub(super) type OnPick = Rc<dyn Fn(&mut Shell, String, bool, &mut Window, &mut Context<Shell>)>;

impl Shell {
    /// A host list opened: its search emptied and typed into.
    pub(super) fn host_list_opened(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.list_opened(&client_core::copy::say("subscriptions.search_hosts", &[]), window, cx);
    }

    /// The list opened for something else than hosts (a column's values, Docker's contexts): its search's words.
    pub(super) fn list_opened(&mut self, placeholder: &str, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = placeholder.to_owned();
        self.host_search.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.set_placeholder(placeholder, window, cx);
        });
        let focus = gpui::Focusable::focus_handle(self.host_search.read(cx), cx);
        window.focus(&focus, cx);
    }

    /// A host list closed: what's typed goes back to the box, not to the search no longer shown.
    pub(super) fn host_list_closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let search = gpui::Focusable::focus_handle(self.host_search.read(cx), cx);
        if search.is_focused(window) {
            let composer = gpui::Focusable::focus_handle(self.composer.read(cx), cx);
            window.focus(&composer, cx);
        }
    }

    /// The list, for a menu or drop-down to hold: its search, then the items its words match, those picked lit.
    pub(super) fn host_list(&self, id: &str, items: Vec<Item>, picked: &[String], several: bool, on_pick: OnPick, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let query = self.host_search.read(cx).value().to_lowercase();
        let mut list = div()
            .flex()
            .flex_col()
            .gap(px(2.))
            .text_size(px(TEXT))
            .child(div().pb(px(4.)).child(Input::new(&self.host_search).small()));
        for item in items.into_iter().filter(|i| query.is_empty() || i.name.to_lowercase().contains(&query)) {
            let on = picked.contains(&item.key);
            let (pick, key) = (on_pick.clone(), item.key.clone());
            list = list.child(
                div()
                    .id(SharedString::from(format!("{id}-{}", item.key)))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(theme.primary.opacity(0.18)))
                    .when(!on, |d| d.hover(|s| s.bg(theme.foreground.opacity(0.08))))
                    .children(item.icon.map(|icon| svg().path(icon).size(px(16.)).flex_shrink_0().text_color(theme.foreground)))
                    .child(div().flex_1().min_w_0().truncate().child(item.name))
                    .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                        let m = ev.modifiers();
                        let additive = several && (m.shift || m.control || m.platform);
                        pick(this, key.clone(), additive, window, cx);
                        if !additive {
                            this.host_list_closed(window, cx);
                        }
                    })),
            );
        }
        list
    }
}
