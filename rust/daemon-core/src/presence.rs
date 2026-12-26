//! Who has what in front, and who's writing: each app says so of itself (presence_set), and the host tells every app
//! that may read the chat (presence). It lives with the connection and is never written down.

use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use baude_wire::types as wire;

use crate::{
    access::Level,
    server::{Server, send_on},
    state::{now, number},
};

/// Writing is over this long after it was last said.
const TYPING: Duration = Duration::from_secs(6);

/// What's in front in one app.
#[derive(Clone, Debug)]
pub(crate) struct Front {
    session: Option<String>,
    since: f64,
    typing: Option<Instant>,
}

/// Each connection's, and what each was last told.
#[derive(Default)]
pub(crate) struct Presences {
    fronts: BTreeMap<u64, Front>,
    told: BTreeMap<u64, Vec<wire::Presence>>,
}

/// presence_set: only of a chat its asker may read (one it can't isn't said to be there).
pub(crate) fn set(server: &mut Server, conn: u64, asked: &wire::PresenceSet) {
    let session = asked.session.clone().flatten();
    if let Some(sid) = &session
        && server.sessions.get(sid).is_none_or(|s| !server.allowed(conn, Level::BaudeRead, Some(s)))
    {
        return;
    }
    let had = server.presences.fronts.get(&conn);
    let since = had.filter(|f| f.session == session).map_or_else(now, |f| f.since);
    let typing = (asked.typing == Some(true)).then(Instant::now);
    server.presences.fronts.insert(conn, Front { session, since, typing });
    tell(server);
}

/// A connection's gone, and what it had in front with it.
pub(crate) fn gone(server: &mut Server, conn: u64) {
    server.presences.told.remove(&conn);
    if server.presences.fronts.remove(&conn).is_some() {
        tell(server);
    }
}

/// Writing that's gone quiet ended (the host's tick).
pub(crate) fn tick(server: &mut Server) {
    let mut ended = false;
    for front in server.presences.fronts.values_mut() {
        if front.typing.is_some_and(|at| at.elapsed() >= TYPING) {
            front.typing = None;
            ended = true;
        }
    }
    if ended {
        tell(server);
    }
}

/// Everybody at an app here, as conn may see them.
fn seen_by(server: &Server, conn: u64) -> Vec<wire::Presence> {
    server
        .presences
        .fronts
        .iter()
        .filter_map(|(at, front)| {
            let app = server.connections.get(at)?;
            let operator = crate::access::operator_of(server, *at);
            let member = app.origin.as_ref().map_or_else(|| server.id().to_owned(), |o| o.member.clone());
            let sees = front.session.as_ref().is_none_or(|sid| {
                server.sessions.get(sid).is_some_and(|s| server.allowed(conn, Level::BaudeRead, Some(s)))
            });
            // (in a chat conn can't read: at their app, and no more)
            let session = front.session.clone().filter(|_| sees);
            let name = match &operator {
                Some(id) => server.operators.name(id),
                None => server.mesh.state().name(server.id(), server.name(), &member),
            };
            Some(wire::Presence {
                operator: Some(operator),
                member,
                client: app.client.clone(),
                typing: Some(sees && front.typing.is_some()),
                session: Some(session),
                since: Some(number(front.since)),
                name: Some(name),
            })
        })
        .collect()
}

/// Each app told of who's where, if that's changed for it.
pub(crate) fn tell(server: &mut Server) {
    let apps: Vec<u64> = server.connections.iter().filter(|(_, c)| c.subscribed).map(|(conn, _)| *conn).collect();
    for conn in apps {
        // (somebody with nothing here is told nothing, not even who's about)
        let people = if server.sees_people(conn) { seen_by(server, conn) } else { Vec::new() };
        if server.presences.told.get(&conn).map_or(people.is_empty(), |had| *had == people) {
            continue;
        }
        if let Some(c) = server.connections.get(&conn) {
            send_on(&c.tx, wire::PresenceNow { people: people.clone(), ..Default::default() });
        }
        server.presences.told.insert(conn, people);
    }
}
