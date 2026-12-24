//! Permission selections live with their chat, including while it is off screen.
use std::{collections::BTreeMap, time::Duration};

use client_core::{
    chat::{ChatSetting, ModeReply, permission_mode_label},
    copy::say,
    state::HostItem,
};
use gpui::Context;

use super::Shell;

struct Pending {
    selection: u64,
    mode: String,
    slow: bool,
}

#[derive(Default)]
pub(super) struct Changes {
    serial: u64,
    pending: BTreeMap<HostItem, Pending>,
    notices: BTreeMap<HostItem, (String, ModeReply)>,
}

impl Changes {
    fn begin(&mut self, chat: HostItem, mode: String) -> u64 {
        self.serial += 1;
        self.notices.remove(&chat);
        self.pending.insert(chat, Pending {
            selection: self.serial, mode, slow: false,
        });
        self.serial
    }

    fn waiting(&mut self, chat: &HostItem, selection: u64) -> bool {
        let Some(change) = self.pending.get_mut(chat).filter(|p| p.selection == selection) else {
            return false;
        };
        change.slow = true;
        true
    }

    fn finish(&mut self, chat: &HostItem, selection: u64, reply: ModeReply) -> Option<ChatSetting> {
        if self.pending.get(chat)?.selection != selection {
            return None;
        }
        let change = self.pending.remove(chat)?;
        if reply == ModeReply::Applied {
            return Some(ChatSetting::Mode(change.mode));
        }
        self.notices.insert(chat.clone(), (change.mode, reply));
        None
    }

    fn notice(&self, chat: &HostItem, model: Option<&str>, active: &str) -> Option<(String, bool)> {
        let label = |value: &str| permission_mode_label(model, value).unwrap_or_else(|| value.to_owned());
        if let Some(change) = self.pending.get(chat).filter(|p| p.slow) {
            let mode = label(&change.mode);
            return Some((say("chat_header.mode_waiting", &[("mode", mode.as_str().into())]), false));
        }
        let (mode, reply) = self.notices.get(chat)?;
        let (was, requested) = (label(active), label(mode));
        let names = [("mode", requested.as_str().into()), ("was", was.as_str().into())];
        match reply {
            ModeReply::NextLaunch if active != mode => Some((say("chat_header.mode_next_launch", &names), false)),
            ModeReply::Refused(why) => {
                let why = why.clone().unwrap_or_else(|| say("chat_header.mode_declined", &[]));
                Some((say("chat_header.mode_refused_still", &[
                    ("mode", requested.as_str().into()), ("was", was.as_str().into()), ("why", why.as_str().into()),
                ]), true))
            }
            _ => None,
        }
    }
}

impl Shell {
    pub(super) fn change_mode(&mut self, chat: HostItem, mode: String, cx: &mut Context<Self>) {
        self.failure = None;
        let selection = self.mode_changes.begin(chat.clone(), mode.clone());
        let network = self.network.clone();
        let target = chat.clone();
        let task = self.runtime.spawn(async move { network.change_mode(&target, mode).await });
        let waiting = chat.clone();
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(Duration::from_secs(30)).await;
            let _ = weak.update(cx, |this, cx| {
                if this.mode_changes.waiting(&waiting, selection) {
                    cx.notify();
                }
            });
        }).detach();
        cx.spawn(async move |weak, cx| {
            let result = match task.await {
                Ok(reply) => reply.map_err(|error| error.to_string()),
                Err(error) => Err(error.to_string()),
            };
            let _ = weak.update(cx, |this, cx| {
                let reply = result.unwrap_or_else(|error| ModeReply::Refused(Some(error)));
                if let Some(setting) = this.mode_changes.finish(&chat, selection, reply) {
                    this.child_drafts.setting(&chat, setting);
                }
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn mode_notice(&self) -> Option<(String, bool)> {
        let chat = self.view.selected_chat.as_ref()?;
        if !self.mode_changes.notices.contains_key(chat) && !self.mode_changes.pending.contains_key(chat) {
            return None;
        }
        self.mode_changes.notice(chat, self.model_value().as_deref(), &self.chat_mode())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permission_mode_late_answers_and_latest_selection_stay_with_their_chat() {
        let a = HostItem { host: "a".into(), id: "same".into() };
        let b = HostItem { host: "b".into(), id: "same".into() };
        let mut changes = Changes::default();
        let first = changes.begin(a.clone(), "plan".into());
        let next = changes.begin(a.clone(), "auto".into());
        assert!(changes.finish(&a, first, ModeReply::Applied).is_none());
        assert!(!changes.waiting(&a, first));
        assert!(changes.waiting(&a, next));
        assert!(changes.notice(&a, None, "default").unwrap().0.contains("No answer yet"));
        assert!(changes.notice(&b, None, "default").is_none());
        assert_eq!(changes.finish(&a, next, ModeReply::Applied), Some(ChatSetting::Mode("auto".into())));
        assert!(changes.notice(&a, None, "auto").is_none());
        assert!(!changes.waiting(&a, next));
        let last = changes.begin(a.clone(), "plan".into());
        assert!(changes.finish(&a, last, ModeReply::Refused(Some("unavailable".into()))).is_none());
        assert!(changes.notice(&b, None, "default").is_none());
        let (message, failed) = changes.notice(&a, None, "auto").unwrap();
        assert!(failed && message.contains("unavailable") && message.contains("Auto"));
        let saved = changes.begin(a.clone(), "bypassPermissions".into());
        assert!(changes.finish(&a, saved, ModeReply::NextLaunch).is_none());
        let (message, failed) = changes.notice(&a, Some("sonnet"), "default").unwrap();
        assert!(!failed && message.contains("Manual") && message.contains("next time"));
        assert!(changes.notice(&a, Some("sonnet"), "bypassPermissions").is_none());
    }
}
