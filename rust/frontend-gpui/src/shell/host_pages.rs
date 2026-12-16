//! Baude's window as the host of Settings' host pages (frontend_gpui::host_pages, Record's too): its state, the host
//! picked beside New session, and the dialogs the pages open over it (Add Subscription's, an account's form, Remove's
//! ask, a host group's editor, a chat's Access).

use client_core::{access_rules as ar, copy::say, host_filter::HostChoice};
use frontend_gpui::host_pages::{FormKind, HostPages, HostPagesHost};
use gpui::{Context, Window};

use super::{
    Shell,
    area::{AlertAction, Choice, Overlay},
    prefs_kit as kit,
};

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

    fn hp_add_subscription(&mut self, at: usize, cx: &mut Context<Self>) {
        self.area.overlays.push(Overlay::AddKind { host: at });
        cx.notify();
    }

    fn hp_account_form(
        &mut self,
        host: &HostChoice,
        kind: FormKind,
        provider: &str,
        account: Option<client_core::wire::types::Account>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.account_form(host, kind, provider, account, window, cx);
    }

    fn hp_remove_account(&mut self, heading: String, host: HostChoice, id: String, cx: &mut Context<Self>) {
        self.area.overlays.push(Overlay::Alert {
            id: "remove-account",
            heading,
            body: None,
            choices: vec![
                Choice { id: "cancel", label: say("common.cancel", &[]), kind: kit::Response::Plain },
                Choice { id: "remove", label: say("common.remove", &[]), kind: kit::Response::Destructive },
            ],
            action: AlertAction::RemoveAccount { host: host.key, remote: host.remote, id },
        });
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
