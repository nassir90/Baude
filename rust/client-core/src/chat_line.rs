//! What's in a chat's way from outside it, as the one quiet line over its message box says it: the first of its host
//! away (or stopping), the chat gone from its host, the host not opening it, another program writing it, the
//! connection just lost, its subscription out, the model's API being tried again, and this app and the daemon running
//! different code. A host's part is read from its one state
//! (hosts::Remote), as the cloud and the host list are.

use baude_wire::types::Session;

use crate::{
    chat::ChatOpenError,
    code_apart::Older,
    connection::Error,
    copy::say,
    state::{AppState, HostItem, LinkState},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    HostAway,
    Missing,
    HostError,
    Elsewhere,
    Dropped,
    Subscription,
    Retrying,
    Apart,
}

/// What its button does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    /// A new chat on the chat's host.
    NewChat,
    /// This machine's host process, not answering, ended and another started: its pid.
    RestartWedged(u32),
    Subscriptions,
    Restart(Older),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChatLine {
    pub kind: Kind,
    pub text: String,
    /// It's being waited out: three dots step after it.
    pub waiting: bool,
    pub button: Option<(String, Act)>,
}

impl ChatLine {
    fn new(kind: Kind, text: String) -> Self {
        Self { kind, text, waiting: false, button: None }
    }

    /// There's no one to send to: the send button's off, what's written stays in the box.
    pub fn no_send(&self) -> bool {
        matches!(self.kind, Kind::HostAway | Kind::Missing | Kind::HostError | Kind::Dropped)
    }
}

/// What the window knows of the chat besides its host.
#[derive(Default)]
pub struct Around<'a> {
    /// As its host lists it.
    pub chat: Option<&'a Session>,
    /// Why it couldn't be opened there.
    pub open_error: Option<&'a ChatOpenError>,
    /// Its host has no such chat, and wouldn't take it up again: why.
    pub not_taken: Option<&'a str>,
    /// ChatHistory's.
    pub retrying: Option<&'a str>,
    /// code_apart's: what's older, the words, the button's.
    pub apart: Option<(Older, String, String)>,
}

/// The host has no such chat (its "no session …").
pub fn no_such_chat(error: &ChatOpenError) -> bool {
    matches!(error, ChatOpenError::Attach(Error::Refused { error, .. }) if error.starts_with("no session"))
}

pub fn chat_line(app: &AppState, item: &HostItem, around: Around<'_>) -> Option<ChatLine> {
    let remote = app.hosts.known(&item.host);
    let mine = remote.is_some_and(|r| r.mine());
    // (this machine's host process is the daemon wherever it's named)
    let nameless = say("hosts.this_chats", &[]);
    let label = app.hosts.name_of(&item.host).unwrap_or(&nameless);
    let (name, start) = if mine { ("daemon", "Daemon") } else { (label, label) };
    let there = remote.is_some_and(|r| r.alive());
    let wedged = remote.filter(|r| !r.alive() && !r.deactivated).and_then(|r| r.wedged.as_ref());
    let stopping = remote.filter(|r| !r.deactivated).and_then(|r| r.said_stopping(start));
    let dropped = remote.is_some_and(|r| r.dropped && matches!(r.link, LinkState::Disconnected(_)));

    if let Some(said) = stopping {
        return Some(ChatLine::new(Kind::HostAway, said));
    }
    if !there && wedged.is_none() && !dropped {
        let said = match remote {
            None => say("hosts.looking", &[("host", name.into())]),
            Some(r) if mine && r.link == LinkState::Connecting => say("hosts.looking_here", &[]),
            // (why this machine's isn't there is only how its socket's missing: its log's to say)
            Some(r) if mine && !r.deactivated => say("hosts.down", &[("host", name.into())]),
            Some(r) => r.in_the_way(name).unwrap_or_default(),
        };
        return Some(ChatLine::new(Kind::HostAway, said));
    }
    // (known by another id than the chat's, its host has it no more: a chat it still has is moved to that id's)
    let left = there && !app.hosts.remotes.contains_key(&item.host)
        && remote.is_some_and(|r| r.chats_listed && !r.chats.iter().any(|c| c.id == item.id));
    if left || there && around.open_error.is_some_and(no_such_chat) {
        let mut line = ChatLine::new(Kind::Missing, match around.not_taken {
            Some(why) => say("chat_banner.missing_because", &[("name", start.into()), ("reason", why.into())]),
            None => say("chat_banner.missing", &[("name", start.into())]),
        });
        line.button = Some((say("chat_banner.new_chat", &[]), Act::NewChat));
        return Some(line);
    }
    if let Some(w) = wedged {
        let mut line = ChatLine::new(Kind::HostError, match &w.failed {
            Some(why) => say("hosts.restart_failed", &[("why", why.as_str().into())]),
            None if w.restarting => say("host_status.restarting", &[("host", start.into())]),
            None => say("hosts.wedged", &[("host", start.into()), ("pid", w.pid.to_string().into())]),
        });
        if !w.restarting {
            line.button = Some((say("hosts.restart_wedged", &[]), Act::RestartWedged(w.pid)));
        }
        return Some(line);
    }
    if there && let Some(error) = around.open_error {
        let words = |key: &str, name: &str, why: &Error| say(key, &[("name", name.into()), ("why", why.to_string().into())]);
        match error {
            ChatOpenError::Attach(why @ Error::Refused { .. }) => {
                return Some(ChatLine::new(Kind::HostError, words("chat_banner.refused", start, why)));
            }
            ChatOpenError::Attach(why) => {
                let said = say("chat_notes.couldnt_reach", &[("host", name.into()), ("why", why.to_string().into())]);
                return Some(ChatLine::new(Kind::HostError, said));
            }
            // (attached all the same: it can be written to)
            ChatOpenError::History(_) => {}
        }
    }
    if crate::main_menu::active_elsewhere(around.chat) {
        return Some(ChatLine::new(Kind::Elsewhere, say("chat_banner.active_elsewhere", &[])));
    }
    if dropped {
        let mut line = ChatLine::new(Kind::Dropped, say("chat_tile.host_away", &[("host", name.into())]));
        line.waiting = true;
        return Some(line);
    }
    if let Some(said) = around.chat.and_then(crate::chat::subscription_out) {
        let mut line = ChatLine::new(Kind::Subscription, said);
        line.button = Some((say("subscriptions.title", &[]), Act::Subscriptions));
        return Some(line);
    }
    if let Some(said) = around.retrying {
        let mut line = ChatLine::new(Kind::Retrying, said.to_owned());
        line.waiting = true;
        return Some(line);
    }
    let (older, text, button) = around.apart?;
    let mut line = ChatLine::new(Kind::Apart, text);
    line.button = Some((button, Act::Restart(older)));
    Some(line)
}

/// Why the chat's earlier messages couldn't be read, though it can be written to: said with the window's other failures.
pub fn unread(app: &AppState, item: &HostItem, error: Option<&ChatOpenError>) -> Option<String> {
    let Some(ChatOpenError::History(why)) = error else { return None };
    let remote = app.hosts.known(&item.host).filter(|r| r.alive())?;
    let nameless = say("hosts.this_chats", &[]);
    let name = if remote.mine() { "daemon" } else { app.hosts.name_of(&item.host).unwrap_or(&nameless) };
    Some(say("chat_banner.unread", &[("name", name.into()), ("why", why.to_string().into())]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hosts::{FoundBy, Remote, Wedged};
    use baude_wire::types::{Stopping, Where, WhereVia};

    fn app(via: WhereVia, link: LinkState) -> (AppState, HostItem) {
        let mut app = AppState::default();
        let mut remote = Remote::new(1, "h".into(), Where { via, ..Where::default() }, FoundBy::Hand);
        remote.alias = Some("studio".into());
        remote.state.link = link;
        remote.seen = crate::rt::now();
        app.hosts.remotes.insert("h".into(), remote);
        (app, HostItem { host: "h".into(), id: "c".into() })
    }

    fn said(app: &AppState, item: &HostItem) -> Option<String> {
        chat_line(app, item, Around::default()).map(|l| l.text)
    }

    fn change(app: &mut AppState, f: impl FnOnce(&mut Remote)) {
        f(app.hosts.remotes.get_mut("h").unwrap());
    }

    #[test]
    fn a_host_out_of_reach_is_said_as_its_state_has_it() {
        let (mut far, item) = app(WhereVia::Ssh, LinkState::Connecting);
        assert_eq!(said(&far, &item).as_deref(), Some("Looking for studio on the network…"));
        change(&mut far, |r| r.lost("timed out".into()));
        assert_eq!(said(&far, &item).as_deref(), Some("Can't connect to studio at the moment: timed out"));
        change(&mut far, |r| r.deactivated = true);
        assert_eq!(said(&far, &item).as_deref(), Some("studio is deactivated"));
        // (known by another id than the chat's: by its name still; by none, plain words, never the id)
        change(&mut far, |r| {
            r.deactivated = false;
            r.lost("timed out".into());
            r.was.insert("0d9a6f2e-1b7c-4d6e-9f10-2a3b4c5d6e7f".into());
        });
        let old = |id: &str| HostItem { host: id.into(), id: "c".into() };
        let was = said(&far, &old("0d9a6f2e-1b7c-4d6e-9f10-2a3b4c5d6e7f"));
        assert_eq!(was.as_deref(), Some("Can't connect to studio at the moment: timed out"));
        // (there, and it hasn't the chat; till it's said what it has, nothing's known to be in the way)
        change(&mut far, |r| r.state.link = LinkState::Connected);
        let was = |app: &AppState| chat_line(app, &old("0d9a6f2e-1b7c-4d6e-9f10-2a3b4c5d6e7f"), Around::default());
        assert_eq!(was(&far), None);
        change(&mut far, |r| r.chats_listed = true);
        let line = was(&far).unwrap();
        assert_eq!((line.kind, line.text.as_str(), line.button.is_some()), (Kind::Missing, "studio no longer has this chat", true));
        change(&mut far, |r| r.chats = vec![Session { id: "c".into(), ..Default::default() }]);
        assert_eq!(was(&far), None);
        let unknown = said(&far, &old("11111111-2222-4333-8444-555555555555"));
        assert_eq!(unknown.as_deref(), Some("Looking for this chat's host on the network…"));
        let (mut here, item) = app(WhereVia::Local, LinkState::Connecting);
        assert_eq!(said(&here, &item).as_deref(), Some("Looking for daemon…"));
        change(&mut here, |r| r.lost("No such file or directory".into()));
        assert_eq!(said(&here, &item).as_deref(), Some("Can't connect to daemon at the moment"));
        change(&mut here, |r| r.stopping = Some(serde_json::from_str::<Stopping>(r#"{"op":"stopping","restart":true}"#).unwrap()));
        assert_eq!(said(&here, &item).as_deref(), Some("Daemon restarting…"));
        change(&mut here, |r| { r.stopping = None; r.state.link = LinkState::Connected; });
        assert_eq!(said(&here, &item), None);
    }

    #[test]
    fn one_line_at_a_time_the_first_that_applies() {
        let (mut app, item) = app(WhereVia::Local, LinkState::Connected);
        let chat: Session = serde_json::from_str(
            r#"{"id":"c","desktop":true,"elsewhere":true,"account_exhausted":true,"account":{"id":"w","name":"Work","provider":"claude","kind":"folder"}}"#,
        ).unwrap();
        let refused = ChatOpenError::Attach(Error::Refused { error: "not yours to open".into(), code: None, detail: None });
        let none = ChatOpenError::Attach(Error::Refused { error: "no session c".into(), code: None, detail: None });
        let line = |app: &AppState, chat: Option<&Session>, open_error, retrying| {
            let apart = Some((Older::Daemon, "older".to_owned(), "Restart Daemon".to_owned()));
            chat_line(app, &item, Around { chat, open_error, not_taken: None, retrying, apart }).unwrap()
        };
        let retry = Some("The API didn't answer: retrying");
        assert_eq!(line(&app, None, None, None).kind, Kind::Apart);
        assert_eq!(line(&app, None, None, retry).kind, Kind::Retrying);
        let quiet = Session { elsewhere: None, ..chat.clone() };
        let out = line(&app, Some(&quiet), None, retry);
        assert_eq!((out.kind, out.text.as_str(), out.no_send()), (Kind::Subscription, "Subscription Work is exhausted", false));
        change(&mut app, |r| { r.state.link = LinkState::Disconnected("broken pipe".into()); r.dropped = true; });
        let lost = line(&app, Some(&quiet), None, retry);
        assert_eq!((lost.kind, lost.text.as_str(), lost.waiting, lost.no_send()), (Kind::Dropped, "Lost the connection to daemon", true, true));
        assert_eq!(line(&app, Some(&chat), None, retry).kind, Kind::Elsewhere);
        change(&mut app, |r| r.wedged = Some(Wedged { pid: 42, restarting: false, failed: None }));
        let stuck = line(&app, Some(&chat), None, retry);
        assert_eq!(stuck.text, "Daemon (pid 42) is running but not answering");
        assert_eq!(stuck.button, Some(("Restart It".into(), Act::RestartWedged(42))));
        change(&mut app, |r| r.wedged.as_mut().unwrap().restarting = true);
        assert_eq!(line(&app, None, None, None).button, None, "being restarted");
        change(&mut app, |r| r.state.link = LinkState::Connected);
        let shut = line(&app, Some(&chat), Some(&refused), retry);
        assert_eq!(shut.text, "Daemon wouldn't open this chat: not yours to open");
        let gone = line(&app, Some(&chat), Some(&none), retry);
        assert_eq!((gone.text.as_str(), gone.button), ("Daemon no longer has this chat", Some(("New chat".into(), Act::NewChat))));
        let around = Around { open_error: Some(&none), not_taken: Some("no room"), ..Default::default() };
        assert_eq!(chat_line(&app, &item, around).unwrap().text, "Daemon couldn't take this chat up again: no room");
    }

    #[test]
    fn a_connection_is_lost_first_and_out_of_reach_once_it_is_tried_again() {
        let (mut app, item) = app(WhereVia::Ssh, LinkState::Disconnected("broken pipe".into()));
        change(&mut app, |r| r.dropped = true);
        assert_eq!(said(&app, &item).as_deref(), Some("Lost the connection to studio"));
        change(&mut app, |r| r.lost("no route to host".into()));
        assert_eq!(said(&app, &item).as_deref(), Some("Can't connect to studio at the moment: no route to host"));
    }

    #[test]
    fn earlier_messages_that_cannot_be_read_do_not_stop_a_send() {
        let (app, item) = app(WhereVia::Ssh, LinkState::Connected);
        let error = ChatOpenError::History(Error::Timeout);
        assert_eq!(chat_line(&app, &item, Around { open_error: Some(&error), ..Default::default() }), None);
        assert!(unread(&app, &item, Some(&error)).unwrap().starts_with("Couldn't read this chat from studio: "));
    }
}
