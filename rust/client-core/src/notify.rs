//! What a window's desktop notifications say (windowsignal.WindowSignal.tell_desktop, windowproc.watch_left_remote,
//! withdraw_seen): followed chats (the open one, and those left mid-turn till their turn's over) watched as their hosts
//! list them; a turn's end or a question asked, out of sight, posted; taken back once seen. Each frontend posts and
//! withdraws them its own way. schema/ui ChatNotification.element.

use std::collections::{BTreeMap, BTreeSet};

use baude_wire::types::{Session, SessionState};
use serde_json::Value;

use crate::{
    copy::say,
    history::tool_label,
    hosts::Remote,
    inbox::{chat_name, flat},
    pictures::{self, PictureKey},
    state::{AppState, HostItem},
    toolnames,
};

/// A notification to post: in place of any for the same chat.
#[derive(Clone, Debug, PartialEq)]
pub struct Notice {
    pub chat: HostItem,
    /// The chat's name: a Bot's, else its title ("(untitled)").
    pub title: String,
    /// What happened: the reply's first words, or that it waits.
    pub body: String,
    /// A Bot's picture, drawn beside it (with the app's logo in its corner).
    pub picture: Option<PictureKey>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Post(Notice),
    /// Its notification taken back (seen, or looked at).
    Withdraw(HostItem),
}

/// Where the window is: the chat it has open, and whether that's in front of you (its window active, on its chat tab).
pub struct Sight<'a> {
    pub open: Option<&'a HostItem>,
    pub looking: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct Was {
    state: Option<SessionState>,
    asks: usize,
    ended: Option<i64>,
}

#[derive(Default)]
pub struct Notifier {
    /// Followed chats, as each was last seen (None: not listed yet).
    followed: BTreeMap<HostItem, Option<Was>>,
    /// Posted, with the size its turn's end was at (None: a question, taken back once answered or looked at).
    posted: BTreeMap<HostItem, Option<i64>>,
}

fn find<'a>(app: &'a AppState, chat: &HostItem) -> Option<(&'a Remote, &'a Session)> {
    let remote = app.hosts.remotes.get(&chat.host)?;
    Some((remote, remote.chats.iter().find(|c| c.id == chat.id)?))
}

fn ended_size(chat: &Session) -> Option<i64> {
    flat(&chat.ended).map(|end| end.size)
}

fn seen_past(chat: &Session, size: i64) -> bool {
    flat(&chat.seen).map(|seen| seen.size).is_some_and(|seen| seen >= size)
}

/// Is the chat in front of you on any machine of the mesh, as each live host lists its machine's (Info's front)?
pub fn in_front_anywhere(app: &AppState, chat: &HostItem) -> bool {
    let Some(host_id) = app
        .hosts
        .remotes
        .get(&chat.host)
        .map(|r| r.id().unwrap_or(&r.key).to_owned())
    else {
        return false;
    };
    app.hosts.remotes.values().filter(|r| r.alive()).any(|r| {
        r.info
            .as_ref()
            .and_then(|i| i.front.as_ref())
            .is_some_and(|front| front.iter().any(|f| f.host == host_id && f.session == chat.id))
    })
}

/// What a turn's end says (sessionlist.turn_said): its reply, its error, or that it's finished.
fn turn_said(remote: &Remote, chat: &Session) -> String {
    let told = remote.turn_ended.get(&chat.id).filter(|t| {
        let listed = flat(&chat.ended).map(|e| e.uuid.as_str());
        listed.is_none() || flat(&t.uuid).map(String::as_str) == listed
    });
    let said = told.and_then(|t| flat(&t.result)).map_or("", |s| s.trim());
    if told.and_then(|t| t.is_error) == Some(true) {
        let error = if said.is_empty() { say("meta.error_unknown", &[]) } else { said.to_owned() };
        return say("meta.ended_error", &[("error", error.into())]);
    }
    if said.is_empty() { say("meta.finished", &[]) } else { said.to_owned() }
}

/// What a waiting chat asks: a tool's permission, or a question.
fn asked(chat: &Session) -> String {
    let Some(first) = chat.asks.as_deref().and_then(<[_]>::first) else {
        return say("asks.waiting", &[]);
    };
    let tool = flat(&first.tool).map_or("", String::as_str);
    if tool == "AskUserQuestion" {
        return say("asks.has_question_for_you", &[("name", "Claude".into())]);
    }
    let input = flat(&first.input).cloned().map(|m| Value::Object(m.into_iter().collect()));
    let label = Some(toolnames::permission_title(tool, input.as_ref()))
        .filter(|t| !t.is_empty())
        .or_else(|| (!tool.is_empty()).then(|| tool_label(tool)))
        .unwrap_or_else(|| say("asks.a_tool", &[]));
    say("asks.waiting_for_tool", &[("tool", label.into())])
}

impl Notifier {
    /// A chat left mid-turn (another opened in its place): followed till its turn's over.
    pub fn follow(&mut self, chat: HostItem) {
        self.followed.entry(chat).or_insert(None);
    }

    /// The hosts' state looked at again: what to post and what to take back.
    pub fn update(&mut self, app: &AppState, sight: Sight) -> Vec<Change> {
        let mut changes = vec![];
        if let Some(open) = sight.open {
            self.follow(open.clone());
        }
        let looked_at = |chat: &HostItem| sight.looking && sight.open == Some(chat);
        let followed: Vec<HostItem> = self.followed.keys().cloned().collect();
        for key in followed {
            let Some((remote, chat)) = find(app, &key) else {
                if sight.open != Some(&key) {
                    self.followed.remove(&key);
                }
                continue;
            };
            let now = Was {
                state: chat.state,
                asks: chat.asks.as_ref().map_or(0, Vec::len),
                ended: ended_size(chat),
            };
            let before = self.followed.insert(key.clone(), Some(now)).flatten();
            let working = matches!(now.state, Some(SessionState::Working | SessionState::Waiting));
            if sight.open != Some(&key) && !working {
                self.followed.remove(&key); // (its turn over: no longer followed)
            }
            let Some(before) = before else { continue }; // (first seen: nothing's happened yet)
            if !remote.alive() || looked_at(&key) || in_front_anywhere(app, &key) {
                continue;
            }
            let (body, turn) = if now.asks > before.asks
                || (now.state == Some(SessionState::Waiting) && before.state != Some(SessionState::Waiting))
            {
                (asked(chat), None)
            } else if now.ended != before.ended && now.ended.is_some() && now.state != Some(SessionState::Working) {
                let size = now.ended.unwrap_or_default();
                if seen_past(chat, size) {
                    continue; // (seen already, on another head)
                }
                (turn_said(remote, chat), Some(size))
            } else {
                continue;
            };
            self.posted.insert(key.clone(), turn);
            changes.push(Change::Post(Notice {
                chat: key.clone(),
                title: chat_name(chat).map_or_else(|| say("common.untitled", &[]), str::to_owned),
                body,
                picture: pictures::bot_key(&key, chat),
            }));
        }
        let mut gone = BTreeSet::new();
        for (key, turn) in &self.posted {
            let withdraw = looked_at(key)
                || match (find(app, key), turn) {
                    (None, _) => false,
                    (Some((_, chat)), Some(size)) => seen_past(chat, *size),
                    (Some((_, chat)), None) => {
                        chat.asks.as_ref().is_none_or(Vec::is_empty) && chat.state != Some(SessionState::Waiting)
                    }
                };
            if withdraw && !changes.iter().any(|c| matches!(c, Change::Post(n) if &n.chat == key)) {
                gone.insert(key.clone());
            }
        }
        for key in gone {
            self.posted.remove(&key);
            changes.push(Change::Withdraw(key));
        }
        changes
    }
}

/// The key a notification's known by on the desktop (one per chat): chat:<host>/<chat>, as the phone tags them.
pub fn key(chat: &HostItem) -> String {
    format!("chat:{}/{}", chat.host, chat.id)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::{
        hosts::{FoundBy, Remote},
        state::LinkState,
    };
    use baude_wire::types::{Where, WhereVia};

    fn app(chats: Value, ended: Option<Value>) -> AppState {
        let mut app = AppState::default();
        let address = Where { via: WhereVia::Local, dest: None, host: None, path: None, strict: None };
        let mut remote = Remote::new(1, "h".into(), address, FoundBy::Local);
        remote.link = LinkState::Connected;
        remote.chats = serde_json::from_value(chats).unwrap();
        if let Some(e) = ended {
            remote.turn_ended.insert("c".into(), serde_json::from_value(e).unwrap());
        }
        app.hosts.remotes.insert("h".into(), remote);
        app
    }

    fn chat() -> HostItem {
        HostItem { host: "h".into(), id: "c".into() }
    }

    #[test]
    fn turn_end_out_of_sight() {
        let mut n = Notifier::default();
        let open = chat();
        let away = Sight { open: Some(&open), looking: false };
        let working = app(json!([{"id": "c", "title": "Fix it", "state": "working"}]), None);
        assert!(n.update(&working, Sight { open: Some(&open), looking: false }).is_empty());
        let done = app(
            json!([{"id": "c", "title": "Fix it", "state": "idle", "ended": {"uuid": "u", "size": 10}}]),
            Some(json!({"op": "turn_ended", "session": "c", "result": " Done. ", "uuid": "u", "size": 10})),
        );
        let changes = n.update(&done, away);
        let [Change::Post(notice)] = changes.as_slice() else { panic!("{changes:?}") };
        assert_eq!((notice.title.as_str(), notice.body.as_str()), ("Fix it", "Done."));
        // seen on another head: taken back
        let seen = app(
            json!([{"id": "c", "title": "Fix it", "state": "idle", "ended": {"uuid": "u", "size": 10},
                    "seen": {"uuid": "u", "size": 10}}]),
            None,
        );
        assert_eq!(n.update(&seen, Sight { open: Some(&open), looking: false }), vec![Change::Withdraw(chat())]);
    }

    #[test]
    fn looked_at_or_in_front() {
        let mut n = Notifier::default();
        let open = chat();
        n.update(&app(json!([{"id": "c", "state": "working"}]), None), Sight { open: Some(&open), looking: true });
        let done = app(json!([{"id": "c", "state": "idle", "ended": {"uuid": "u", "size": 3}}]), None);
        assert!(n.update(&done, Sight { open: Some(&open), looking: true }).is_empty());
    }

    #[test]
    fn left_mid_turn_asks() {
        let mut n = Notifier::default();
        let other = HostItem { host: "h".into(), id: "d".into() };
        n.follow(chat());
        let sight = || Sight { open: Some(&other), looking: true };
        n.update(&app(json!([{"id": "c", "state": "working"}]), None), sight());
        let asks = app(
            json!([{"id": "c", "state": "waiting", "asks": [{"request_id": "r", "tool": "Bash", "input": {"command": "ls"}}]}]),
            None,
        );
        let changes = n.update(&asks, sight());
        let [Change::Post(notice)] = changes.as_slice() else { panic!("{changes:?}") };
        assert_eq!(notice.title, say("common.untitled", &[]));
        assert!(notice.body.starts_with(&say("asks.waiting_for_tool", &[("tool", "".into())])[..8]));
        // answered and finished: the question taken back, the turn's end posted, no longer followed after
        let done = app(json!([{"id": "c", "state": "idle", "ended": {"uuid": "u", "size": 5}}]), None);
        let changes = n.update(&done, sight());
        assert!(matches!(changes.as_slice(), [Change::Post(n)] if n.body == say("meta.finished", &[])), "{changes:?}");
        assert!(!n.followed.contains_key(&chat()));
    }
}
