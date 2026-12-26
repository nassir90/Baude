//! Baude's window as the host of Settings' host pages (frontend_gpui::host_pages, Record's too): its state, the host
//! picked beside New session, and the dialogs the pages open, kept in the stack of dialogs over the window (their state
//! host_pages' and operators_ui's).

use frontend_gpui::host_pages::{HostPages, HostPagesHost};
use gpui::Context;

use super::{Shell, area::Overlay};

impl HostPagesHost for Shell {
    fn hp(&self) -> &HostPages {
        &self.area.pages
    }

    fn hp_open(&self) -> bool {
        // (or a dialog of its Subscriptions open over a chat, from the chat's sign-in card)
        matches!(self.area.overlays.first(), Some(Overlay::Settings)) || self.area.overlays.iter().any(|o| matches!(o, Overlay::SubDialog))
    }

    fn hp_mut(&mut self) -> &mut HostPages {
        &mut self.area.pages
    }

    fn hp_new_host(&self) -> Option<String> {
        self.picked_new_host()
    }

    fn hp_sub_dialog(&mut self, open: bool, cx: &mut Context<Self>) {
        if open {
            self.area.overlays.push(Overlay::SubDialog);
        } else if matches!(self.area.overlays.last(), Some(Overlay::SubDialog)) {
            self.close_overlay(cx);
        }
        cx.notify();
    }

    fn hp_operators_dialog(&mut self, open: bool, cx: &mut Context<Self>) {
        if open {
            self.area.overlays.push(Overlay::Operators);
        } else if matches!(self.area.overlays.last(), Some(Overlay::Operators)) {
            self.close_overlay(cx);
        }
        cx.notify();
    }
}
