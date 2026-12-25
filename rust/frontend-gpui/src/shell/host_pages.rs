//! Baude's window as the host of Settings' host pages (frontend_gpui::host_pages, Record's too): its state, the host
//! picked beside New session, and the dialogs the pages open, kept in the stack of dialogs over the window (their state
//! host_pages'), a chat's Access the window's own.

use client_core::access_rules as ar;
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

    fn hp_group_editor(&mut self, open: bool, cx: &mut Context<Self>) {
        if open {
            self.area.overlays.push(Overlay::GroupEditor);
        } else if matches!(self.area.overlays.last(), Some(Overlay::GroupEditor)) {
            self.close_overlay(cx);
        }
        cx.notify();
    }

    fn hp_chat_access(&mut self, rule: &str, value: Option<client_core::wire::types::AccessRule>, cx: &mut Context<Self>) {
        if let Some(Overlay::ChatAccess { host: h, session, request, .. }) = self.area.overlays.last_mut() {
            *request = std::sync::Arc::new(());
            let request = request.clone();
            let (h, session) = (h.clone(), session.clone());
            let msg = ar::chat_set_msg(&session, rule, value);
            self.call_host::<_, client_core::wire::types::AccessSetReply>(&h, msg, cx, move |this, reply, cx| {
                this.chat_access_took(&request, reply.map(|r| ar::state_from_set(&r)), cx)
            });
        }
    }
}

impl Shell {
    pub(super) fn chat_access_took(
        &mut self,
        request: &std::sync::Arc<()>,
        reply: Result<ar::State, String>,
        cx: &mut Context<Self>,
    ) {
        // A read or edit may finish after another chat opens, or after a newer edit.
        let Some(Overlay::ChatAccess { request: current, state, .. }) = self.area.overlays.last_mut() else {
            return;
        };
        if !std::sync::Arc::ptr_eq(current, request) {
            return;
        }
        match reply {
            Ok(next) => *state = Some(next),
            Err(why) => self.toast(ar::failed(&why), cx),
        }
    }
}
