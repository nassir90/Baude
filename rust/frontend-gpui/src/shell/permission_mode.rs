//! Permission selections live with their chat, including while it is off screen.
use std::{collections::BTreeMap, time::Duration};

use client_core::{
    chat::{ChatSetting, ModeReply, SettingReplies, permission_mode_label},
    copy::say,
    state::{HostItem, Transcript},
};
use gpui::Context;

use super::Shell;

struct Pending {
    selection: u64,
    mode: String,
    replies: SettingReplies,
    request: Option<String>,
    slow: bool,
}

#[derive(Default)]
pub(super) struct Changes {
    serial: u64,
    pending: BTreeMap<HostItem, Pending>,
    notices: BTreeMap<HostItem, (String, ModeReply)>,
}

impl Changes {
    fn begin(&mut self, chat: HostItem, mode: String, replies: SettingReplies) -> u64 {
        self.serial += 1;
        self.notices.remove(&chat);
        self.pending.insert(chat, Pending {
            selection: self.serial, mode, replies, request: None, slow: false,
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

    fn delivered(&mut self, chat: &HostItem, selection: u64, result: Result<String, String>) {
        let Some(change) = self.pending.get_mut(chat).filter(|p| p.selection == selection) else {
            return;
        };
        match result {
            Ok(request) => change.request = Some(request),
            Err(error) => {
                self.notices.insert(chat.clone(), (change.mode.clone(), ModeReply::Refused(Some(error))));
                self.pending.remove(chat);
            }
        }
    }

    fn follow<'a>(&mut self, transcript: impl Fn(&HostItem) -> Option<&'a Transcript>) -> Vec<(HostItem, ChatSetting)> {
        let mut accepted = Vec::new();
        self.pending.retain(|chat, change| {
            let Some(request) = change.request.as_deref() else { return true };
            let Some(reply) = transcript(chat).and_then(|t| change.replies.read(t, request)) else { return true };
            if reply == ModeReply::Applied {
                accepted.push((chat.clone(), ChatSetting::Mode(change.mode.clone())));
            } else {
                self.notices.insert(chat.clone(), (change.mode.clone(), reply));
            }
            false
        });
        accepted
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
        let Some(client) = self.network.client(&chat.host) else { return };
        // Capture the cursor before sending. The agent can reply before the
        // delivery acknowledgement supplies the corresponding request ID.
        let replies = self.network.read(|app| {
            app.hosts.remotes.get(&chat.host)?.transcripts.get(&chat.id).map(SettingReplies::from_end)
        }).unwrap_or_default();
        self.failure = None;
        let selection = self.mode_changes.begin(chat.clone(), mode.clone(), replies);
        let id = chat.id.clone();
        let task = self.runtime.spawn(async move { client.control_chat(&id, &ChatSetting::Mode(mode)).await });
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
                this.mode_changes.delivered(&chat, selection, result);
                this.follow_modes();
                cx.notify();
            });
        }).detach();
    }

    pub(super) fn follow_modes(&mut self) {
        if self.mode_changes.pending.is_empty() { return; }
        let accepted = self.network.read(|app| {
            self.mode_changes.follow(|chat| app.hosts.remotes.get(&chat.host)?.transcripts.get(&chat.id))
        });
        for (chat, setting) in accepted {
            self.child_drafts.setting(&chat, setting);
        }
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
        let first = changes.begin(a.clone(), "plan".into(), SettingReplies::default());
        let next = changes.begin(a.clone(), "auto".into(), SettingReplies::default());
        changes.delivered(&a, first, Err("stale".into()));
        assert!(!changes.waiting(&a, first));
        changes.delivered(&a, next, Ok("next".into()));
        assert!(changes.waiting(&a, next));
        assert!(changes.notice(&a, None, "default").unwrap().0.contains("No answer yet"));
        assert!(changes.notice(&b, None, "default").is_none());
        let mut history = Transcript::default();
        history.push_live(serde_json::json!({"type":"control_response","response":{"request_id":"next","subtype":"success"}}));
        assert_eq!(changes.follow(|_| Some(&history)), vec![(a.clone(), ChatSetting::Mode("auto".into()))]);
        assert!(changes.notice(&a, None, "auto").is_none());
        assert!(!changes.waiting(&a, next));
        let last = changes.begin(a.clone(), "plan".into(), SettingReplies::from_end(&history));
        history.push_live(serde_json::json!({"type":"control_response","response":{"request_id":"last","subtype":"error","error":"unavailable"}}));
        changes.delivered(&a, last, Ok("last".into()));
        assert!(changes.follow(|_| Some(&history)).is_empty());
        assert!(changes.notice(&b, None, "default").is_none());
        let (message, failed) = changes.notice(&a, None, "auto").unwrap();
        assert!(failed && message.contains("unavailable") && message.contains("Auto"));
        let saved = changes.begin(a.clone(), "bypassPermissions".into(), SettingReplies::from_end(&history));
        changes.delivered(&a, saved, Ok("saved".into()));
        history.push_live(serde_json::json!({"type":"control_response","response":{"request_id":"saved","subtype":"error","next_permission_mode":"bypassPermissions"}}));
        assert!(changes.follow(|_| Some(&history)).is_empty());
        let (message, failed) = changes.notice(&a, Some("sonnet"), "default").unwrap();
        assert!(!failed && message.contains("Manual") && message.contains("next time"));
        assert!(changes.notice(&a, Some("sonnet"), "bypassPermissions").is_none());
    }
}
