//! Baude's window as the host of Settings' host pages (frontend_gpui::host_pages, Record's too): its state, the host
//! picked beside New session, and the dialogs the pages open, kept in the stack of dialogs over the window (their state
//! host_pages'), a chat's Access the window's own.

use client_core::access_rules as ar;
use frontend_gpui::host_pages::{HostPages, HostPagesHost};
use gpui::Context;

use super::{Shell, area::Overlay};

pub(super) use frontend_gpui::host_pages::limit_grid;

impl HostPagesHost for Shell {
    fn hp(&self) -> &HostPages {
        &self.area.pages
    }

    fn hp_mut(&mut self) -> &mut HostPages {
        &mut self.area.pages
    }

    fn hp_new_host(&self) -> Option<String> {
        self.new_host.clone()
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
        if let Some(Overlay::ChatAccess { host: h, session, .. }) = self.area.overlays.last() {
            let (h, session) = (h.clone(), session.clone());
            let msg = ar::chat_set_msg(&session, rule, value);
            self.call_host::<_, client_core::wire::types::AccessSetReply>(&h, msg, cx, |this, reply, cx| {
                this.chat_access_took(reply.map(|r| ar::state_from_set(&r)), cx)
            });
        }
    }
}

impl Shell {
    pub(super) fn chat_access_took(
        &mut self,
        reply: Result<ar::State, String>,
        cx: &mut Context<Self>,
    ) {
        match reply {
            Ok(state) => {
                if let Some(Overlay::ChatAccess { state: s, .. }) = self.area.overlays.last_mut() {
                    *s = Some(state);
                }
            }
            Err(why) => self.toast(ar::failed(&why), cx),
        }
    }
}
