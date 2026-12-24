//! Permission selections live with their chat, including while it is off screen.
use std::{collections::BTreeMap, time::Duration};

use client_core::{
    chat::{ChatSetting, ModeReply, permission_mode_label},
    connection::Error,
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
    notices: BTreeMap<HostItem, (String, Option<String>)>,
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
        // Saved choices are listed by the host for every client. Never
        // keep a second copy that could outlive a cancellation elsewhere.
        if let ModeReply::Refused(why) = reply {
            self.notices.insert(chat.clone(), (change.mode, why));
        }
        None
    }

    pub(super) fn listed(&mut self, chat: &HostItem, active: &str, next: Option<&str>) {
        let resolved = |mode: &str| active == mode || next == Some(mode);
        if self.notices.get(chat).is_some_and(|(mode, _)| resolved(mode)) {
            self.notices.remove(chat);
        }
        if self.pending.get(chat).is_some_and(|change| change.slow && resolved(&change.mode)) {
            self.pending.remove(chat);
        }
    }

    fn notice(&self, chat: &HostItem, model: Option<&str>, active: &str, next: Option<&str>) -> Option<(String, bool)> {
        let label = |value: &str| permission_mode_label(model, value).unwrap_or_else(|| value.to_owned());
        if let Some(next) = next.filter(|&mode| mode != active) {
            let (mode, was) = (label(next), label(active));
            return Some((say("chat_header.mode_next_launch", &[
                ("mode", mode.as_str().into()), ("was", was.as_str().into()),
            ]), false));
        }
        if let Some(change) = self.pending.get(chat).filter(|p| p.slow && p.mode != active) {
            let mode = label(&change.mode);
            return Some((say("chat_header.mode_waiting", &[("mode", mode.as_str().into())]), false));
        }
        let (mode, why) = self.notices.get(chat).filter(|(mode, _)| mode != active)?;
        let (was, requested) = (label(active), label(mode));
        let why = why.as_deref().map(|why| why.trim().trim_end_matches('.'))
            .filter(|why| !why.is_empty())
            .map(|why| why.replace("bypassPermissions", &label("bypassPermissions")))
            .unwrap_or_else(|| say("chat_header.agent_declined", &[]));
        Some((say("chat_header.mode_refused_still", &[
            ("mode", requested.as_str().into()), ("was", was.as_str().into()), ("why", why.as_str().into()),
        ]), true))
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
            let reply = match task.await {
                Ok(Ok(reply)) => Some(reply),
                Ok(Err(Error::Closed | Error::Timeout | Error::Io(_))) => None,
                Ok(Err(error)) => Some(ModeReply::Refused(Some(error.to_string()))),
                Err(_) => None,
            };
            let _ = weak.update(cx, |this, cx| {
                if let Some(reply) = reply {
                    if let Some(setting) = this.mode_changes.finish(&chat, selection, reply) {
                        this.child_drafts.setting(&chat, setting);
                    }
                } else {
                    this.mode_changes.waiting(&chat, selection);
                }
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn mode_notice(&self) -> Option<(String, bool)> {
        let chat = self.view.selected_chat.as_ref()?;
        let next = self.current().and_then(|chat| chat.next_permission_mode.as_deref());
        if next.is_none() && !self.mode_changes.notices.contains_key(chat) && !self.mode_changes.pending.contains_key(chat) {
            return None;
        }
        self.mode_changes.notice(chat, self.model_value().as_deref(), &self.chat_mode(), next)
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
        assert!(changes.notice(&a, None, "default", None).unwrap().0.contains("No answer yet"));
        assert!(changes.notice(&b, None, "default", None).is_none());
        assert_eq!(changes.finish(&a, next, ModeReply::Applied), Some(ChatSetting::Mode("auto".into())));
        assert!(changes.notice(&a, None, "auto", None).is_none());
        assert!(!changes.waiting(&a, next));
        let last = changes.begin(a.clone(), "plan".into());
        assert!(changes.finish(&a, last, ModeReply::Refused(Some("unavailable".into()))).is_none());
        assert!(changes.notice(&b, None, "default", None).is_none());
        let (message, failed) = changes.notice(&a, None, "auto", None).unwrap();
        assert!(failed && message.contains("unavailable") && message.contains("Auto"));
        let saved = changes.begin(a.clone(), "bypassPermissions".into());
        assert!(changes.finish(&a, saved, ModeReply::NextLaunch).is_none());
        assert!(changes.notice(&a, None, "default", None).is_none());
        let mut other = Changes::default();
        let (message, failed) = other.notice(&a, Some("sonnet"), "default", Some("bypassPermissions")).unwrap();
        assert!(!failed && message.contains("Manual") && message.contains("next time"));
        assert!(other.notice(&a, None, "plan", None).is_none());
        let lost = other.begin(a.clone(), "bypassPermissions".into());
        assert!(other.waiting(&a, lost));
        other.listed(&a, "bypassPermissions", None);
        assert!(other.notice(&a, None, "plan", None).is_none());
        let denied = other.begin(a.clone(), "bypassPermissions".into());
        other.finish(&a, denied, ModeReply::Refused(Some("No bypassPermissions.".into())));
        let (text, _) = other.notice(&a, None, "default", None).unwrap();
        assert!(!text.contains("bypassPermissions") && !text.contains(". (still"));
        other.listed(&a, "bypassPermissions", None);
        assert!(other.notice(&a, None, "default", None).is_none());
    }
}
