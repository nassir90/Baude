//! The one host list (hostfilter.HostsFilter's, as the sidebar's "All hosts" filter has it; GTK's host_list): a search
//! over the hosts, each row its icon and name, lit while it's picked, all at one text size. A click picks one and
//! closes it; where several may be picked (a filter) Shift, Ctrl or ⌘ adds it and it stays open. The Hosts and Groups
//! filters, New session's host and ☰'s Terminal, Browser… hosts all use it, so they never drift apart.

use std::rc::Rc;
use gpui::{Context, Div, Window};
use super::Shell;
pub(super) use frontend_gpui::host_list::Item;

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

    /// host_list, an item right-clicked handed to on_menu.
    pub(super) fn host_list_menu(&self, id: &str, items: Vec<Item>, picked: &[String], several: bool, on_pick: OnPick, on_menu: frontend_gpui::host_list::Menu<Shell>, cx: &mut Context<Self>) -> Div {
        frontend_gpui::host_list::list_with_menu(&self.host_search, id, items, picked, several,
            Rc::new(move |this: &mut Shell, key, additive, window, cx| {
                on_pick(this, key, additive, window, cx);
                if !additive { this.host_list_closed(window, cx); }
            }), Some(on_menu), cx)
    }

    /// The list, for a menu or drop-down to hold: its search, then the items its words match, those picked lit.
    pub(super) fn host_list(&self, id: &str, items: Vec<Item>, picked: &[String], several: bool, on_pick: OnPick, cx: &mut Context<Self>) -> Div {
        frontend_gpui::host_list::list(&self.host_search, id, items, picked, several,
            Rc::new(move |this: &mut Shell, key, additive, window, cx| {
                on_pick(this, key, additive, window, cx);
                if !additive { this.host_list_closed(window, cx); }
            }), cx)
    }
}
