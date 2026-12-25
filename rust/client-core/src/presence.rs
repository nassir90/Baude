//! Who else is in a chat and writing in it, as its host says (the presence event: everyone at it, all of it each time),
//! and what this app says of itself (presence_set, to the host of the chat in front). It lives with the connection.

use std::collections::BTreeMap;

use baude_wire::types::{Presence, PresenceSet};

use crate::{
    copy::say,
    operators::{self, Person, Roster},
    state::{AppState, HostItem},
};

/// How often typing's said again while it goes on: the host lets go of it 6 seconds after it was last said.
pub const TYPING_AGAIN_S: f64 = 3.;

/// Somebody else in a chat.
#[derive(Clone, Debug, PartialEq)]
pub struct Here {
    pub person: Person,
    pub typing: bool,
    pub since: f64,
}

/// Someone at an app: by their operator, else by their machine's name.
fn person_of(app: &AppState, roster: &Roster, p: &Presence) -> Person {
    if let Some(id) = p.operator.as_ref().and_then(Option::as_deref) {
        return roster.person_named(id, p.name.as_deref());
    }
    let machine = app.hosts.remotes.values().find(|r| r.id() == Some(p.member.as_str())).and_then(|r| r.label());
    let name = p.name.as_deref().or(machine).map_or_else(|| p.member.chars().take(8).collect(), str::to_owned);
    Person { id: None, name, color: operators::color_of(&p.member, None), picture: None, me: false }
}

/// Everyone else with each chat of a host in front, once each however many apps they have it open in, whoever came
/// first first.
pub fn on_host(app: &AppState, host: &str) -> BTreeMap<String, Vec<Here>> {
    let mut out: BTreeMap<String, Vec<Here>> = BTreeMap::new();
    let Some(remote) = app.hosts.remotes.get(host).filter(|r| r.alive()) else { return out };
    if remote.people.is_empty() {
        return out;
    }
    let roster = Roster::read(app);
    let this_machine = app.hosts.remotes.values().find(|r| r.mine()).and_then(|r| r.id());
    for p in &remote.people {
        let Some(session) = p.session.as_ref().and_then(Option::as_ref) else { continue };
        let operator = p.operator.as_ref().and_then(Option::as_deref);
        // (me: any app of mine; with no operator, this machine's)
        if operator.map_or(this_machine == Some(p.member.as_str()), |o| roster.me() == Some(o)) {
            continue;
        }
        let one = Here { person: person_of(app, &roster, p), typing: p.typing == Some(true), since: p.since.as_ref().and_then(serde_json::Number::as_f64).unwrap_or(0.) };
        let here = out.entry(session.clone()).or_default();
        match here.iter_mut().find(|h| h.person.id == one.person.id && h.person.name == one.person.name) {
            Some(had) => {
                had.typing |= one.typing;
                had.since = had.since.min(one.since);
            }
            None => here.push(one),
        }
    }
    for here in out.values_mut() {
        here.sort_by(|a, b| a.since.total_cmp(&b.since).then_with(|| a.person.name.cmp(&b.person.name)));
    }
    out
}

/// on_host's of every host, by their chats.
pub fn everywhere(app: &AppState) -> BTreeMap<HostItem, Vec<Here>> {
    app.hosts
        .remotes
        .keys()
        .flat_map(|host| on_host(app, host).into_iter().map(|(id, here)| (HostItem { host: host.clone(), id }, here)))
        .collect()
}

pub fn in_chat(app: &AppState, item: &HostItem) -> Vec<Here> {
    on_host(app, &item.host).remove(&item.id).unwrap_or_default()
}

/// "Sam is here", for the pictures' tooltip.
pub fn here_line(here: &[Here]) -> Option<String> {
    let name = |i: usize| here[i].person.name.as_str().into();
    Some(match here.len() {
        0 => return None,
        1 => say("operators.here", &[("name", name(0))]),
        2 => say("operators.here_two", &[("first", name(0)), ("second", name(1))]),
        n => say("operators.here_more", &[("first", name(0)), ("second", name(1)), ("n", (n as i64 - 2).into())]),
    })
}

/// "Sam is typing", over the box.
pub fn typing_line(here: &[Here]) -> Option<String> {
    let typing: Vec<&str> = here.iter().filter(|h| h.typing).map(|h| h.person.name.as_str()).collect();
    Some(match typing[..] {
        [] => return None,
        [name] => say("operators.typing", &[("name", name.into())]),
        [first, second] => say("operators.typing_two", &[("first", first.into()), ("second", second.into())]),
        _ => say("operators.typing_more", &[("n", (typing.len() as i64).into())]),
    })
}

/// Whether a host is told who's where (one from before operators isn't): the connection it'd be told on.
pub fn takes(app: &AppState, host: &str) -> Option<u64> {
    let remote = app.hosts.remotes.get(host).filter(|r| r.alive())?;
    remote.info.as_ref()?.operator.as_ref().map(|_| remote.connection)
}

/// What's in front: a chat, on one of its host's connections (Remote::connection: what was said on another is gone).
#[derive(Clone, Debug, PartialEq)]
struct Front {
    chat: HostItem,
    connection: u64,
}

/// What this window has said of itself, and to which host.
#[derive(Debug, Default)]
pub struct Teller {
    front: Option<Front>,
    /// When typing was last said, while it goes on.
    typing: Option<f64>,
}

fn message(session: Option<&str>, typing: bool) -> PresenceSet {
    PresenceSet { op: Default::default(), req: None, session: Some(session.map(str::to_owned)), typing: typing.then_some(true) }
}

impl Teller {
    /// The chat in front now (None: none, or the window isn't): what to tell which hosts, if it's changed.
    pub fn look(&mut self, front: Option<(&HostItem, u64)>) -> Vec<(String, PresenceSet)> {
        let front = front.map(|(chat, connection)| Front { chat: chat.clone(), connection });
        if front == self.front {
            return vec![];
        }
        let was = std::mem::replace(&mut self.front, front);
        self.typing = None;
        let mut out = vec![];
        if let Some(was) = was.filter(|w| self.front.as_ref().is_none_or(|f| f.chat.host != w.chat.host)) {
            out.push((was.chat.host, message(None, false)));
        }
        out.extend(self.said(false));
        out
    }

    fn said(&self, typing: bool) -> Option<(String, PresenceSet)> {
        self.front.as_ref().map(|f| (f.chat.host.clone(), message(Some(&f.chat.id), typing)))
    }

    /// Something was typed in the box: said as it starts, and every 3 seconds of it.
    pub fn typed(&mut self, now: f64) -> Option<(String, PresenceSet)> {
        if self.front.is_none() || self.typing.is_some_and(|at| now - at < TYPING_AGAIN_S) {
            return None;
        }
        self.typing = Some(now);
        self.said(true)
    }

    /// The box was emptied, or what's in it sent: not typing any more, said at once.
    pub fn stopped(&mut self) -> Option<(String, PresenceSet)> {
        self.typing.take()?;
        self.said(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{operators::tests::app, state::LinkState};
    use serde_json::json;

    fn seen(people: serde_json::Value) -> AppState {
        let mut app = app();
        let there = app.hosts.remotes.get_mut("there").unwrap();
        there.link = LinkState::Connected;
        there.people = serde_json::from_value(people).unwrap();
        app
    }

    fn chat() -> HostItem {
        HostItem { host: "there".into(), id: "c1".into() }
    }

    #[test]
    fn given_two_apps_of_mine_and_two_of_sams_when_listed_then_only_sam_is_there_once() {
        let app = seen(json!([
            {"operator": "ada", "member": "host-a", "session": "c1"},
            {"operator": "ada", "member": "phone", "session": "c1", "typing": true},
            {"operator": "sam", "member": "host-b", "session": "c1", "since": 5},
            {"operator": "sam", "member": "phone-b", "session": "c1", "since": 9, "typing": true},
            {"operator": "mina", "member": "x", "session": "c2"},
        ]));
        let here = in_chat(&app, &chat());
        assert_eq!(here.len(), 1);
        assert_eq!((here[0].person.name.as_str(), here[0].typing, here[0].since), ("Sam", true, 5.));
        assert_eq!(typing_line(&here).as_deref(), Some("Sam is typing"));
    }

    #[test]
    fn given_several_people_when_said_then_the_first_two_are_named_and_the_rest_counted() {
        let app = seen(json!([
            {"operator": "sam", "member": "a", "session": "c1", "since": 1},
            {"operator": "mina", "member": "b", "session": "c1", "since": 2},
            {"operator": "zed", "name": "Zed", "member": "c", "session": "c1", "since": 3},
        ]));
        let here = in_chat(&app, &chat());
        assert_eq!(here_line(&here).as_deref(), Some("Sam, Mina and 1 more are here"));
        assert_eq!(here_line(&here[..2]).as_deref(), Some("Sam and Mina are here"));
        assert_eq!((here_line(&[]), typing_line(&here)), (None, None));
    }

    #[test]
    fn given_a_host_out_of_reach_when_asked_then_nobody_is_said_to_be_there() {
        let mut app = seen(json!([{"operator": "sam", "member": "a", "session": "c1"}]));
        app.hosts.remotes.get_mut("there").unwrap().link = LinkState::Disconnected(String::new());
        assert!(in_chat(&app, &chat()).is_empty());
    }

    #[test]
    fn given_a_chat_in_front_when_another_hosts_comes_to_the_front_then_both_hosts_are_told() {
        let mut teller = Teller::default();
        let first = teller.look(Some((&chat(), 1)));
        assert_eq!((first.len(), first[0].1.session.clone()), (1, Some(Some("c1".into()))));
        assert!(teller.look(Some((&chat(), 1))).is_empty(), "said once");
        assert_eq!(teller.look(Some((&chat(), 2))).len(), 1, "said again on a new connection");
        let moved = teller.look(Some((&HostItem { host: "here".into(), id: "c9".into() }, 1)));
        assert_eq!(moved.iter().map(|(h, m)| (h.as_str(), m.session.clone().flatten())).collect::<Vec<_>>(), [("there", None), ("here", Some("c9".into()))]);
        let left = teller.look(None);
        assert_eq!((left[0].0.as_str(), left[0].1.session.clone()), ("here", Some(None)));
        assert!(teller.typed(0.).is_none(), "nothing in front: nothing said");
    }

    #[test]
    fn given_typing_when_it_goes_on_then_its_said_every_three_seconds_and_ended_once() {
        let mut teller = Teller::default();
        teller.look(Some((&chat(), 1)));
        assert_eq!(teller.typed(10.).unwrap().1.typing, Some(true));
        assert!(teller.typed(12.).is_none());
        assert!(teller.typed(13.).is_some());
        assert_eq!(teller.stopped().unwrap().1.typing, None);
        assert!(teller.stopped().is_none());
    }
}
