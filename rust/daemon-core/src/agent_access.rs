//! Authorization follows the member who supplied a message. The sender
//! displayed in the chat and the connection doing a later delivery can differ.
use crate::{
    meta::StartedBy,
    server::{Origin, Req, Server, denied},
    state::Session,
    wording::{say, say_with},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) enum Writer {
    Host,
    Member(StartedBy),
    /// A missing connection or inconsistent attribution after migration.
    Unknown,
}

impl Writer {
    pub fn from_connection(server: &Server, conn: u64) -> Self {
        match server.connections.get(&conn) {
            Some(connection) => match &connection.origin {
                Some(origin) => Self::Member(StartedBy {
                    id: origin.member.clone(),
                    verified: origin.verified,
                }),
                None => Self::Host,
            },
            None => Self::Unknown,
        }
    }

    /// Check the current destination and rules on every delivery.
    pub fn check(
        &self,
        server: &Server,
        session: &Session,
        needs_shell: bool,
    ) -> Result<(), &'static str> {
        let origin = match self {
            Self::Host => return Ok(()),
            Self::Member(member) => Origin {
                member: member.id.clone(),
                verified: member.verified,
                sender: None,
            },
            Self::Unknown => Origin {
                member: String::new(),
                verified: false,
                sender: None,
            },
        };
        let allowed = |cap| server.access.allows(Some(&origin), cap, Some(session));
        if !allowed("manage_write") {
            return Err("manage_write");
        }
        if (needs_shell || crate::sessions::unsafe_session(session))
            && (matches!(self, Self::Unknown) || !allowed("shell"))
        {
            return Err("shell");
        }
        if session.meta.bot.is_some() && !allowed("browser_write") {
            return Err("browser_write");
        }
        Ok(())
    }
}

pub(crate) fn reason(cap: &str) -> String {
    match cap {
        "browser_write" => say("agent_access.browser", &[]),
        _ => say_with(
            "agent_access.required",
            &[("name", crate::access::label(cap).into())],
        ),
    }
}

fn held_reason(key: &str, cap: &str) -> String {
    say_with(key, &[("why", reason(cap).into())])
}

pub(crate) fn queue_access(
    server: &Server,
    session: &Session,
    id: &str,
) -> Result<(), &'static str> {
    session
        .meta
        .queue_writers
        .get(id)
        .unwrap_or(&Writer::Unknown)
        .check(server, session, false)
}

pub(crate) fn refusal(req: Req, cap: &str) -> baude_wire::types::Error {
    let mut reply = denied(req, cap);
    reply.error = reason(cap);
    reply.detail = None;
    reply
}

/// Quote peer-supplied names and distinguish colliding or departed members.
fn inbox_hold(
    writers: &[(&Writer, &'static str)], mesh: &crate::mesh::Mesh, own: &str, name: &str,
) -> Option<String> {
    let &(first, cap) = writers.first()?;
    let label = |writer: &Writer| {
        let Writer::Member(member) = writer else { return say("agent_access.unknown_member", &[]) };
        let id = crate::state::shorten(&member.id, 8);
        match mesh.member_label(own, name, &member.id) {
            None => say_with("agent_access.departed", &[("id", id.into())]),
            Some((label, true)) => format!("“{label}” ({id})"),
            Some((label, false)) => format!("“{label}”"),
        }
    };
    let why = reason(cap);
    Some(match writers {
        [(Writer::Unknown, _)] => held_reason("agent_access.inbox", cap),
        [(_, _)] => say_with("agent_access.inbox_member", &[
            ("member", label(first).into()), ("why", why.into()),
        ]),
        [_, (second, _)] => say_with("agent_access.inbox_pair", &[
            ("first", label(first).into()), ("second", label(second).into()), ("why", why.into()),
        ]),
        _ => say_with("agent_access.inbox_group", &[
            ("member", label(first).into()), ("count", ((writers.len() - 1) as i64).into()), ("why", why.into()),
        ]),
    })
}

/// Recompute from retained work on reconnect and access changes.
pub(crate) fn delivery_hold(server: &Server, session: &Session) -> Option<String> {
    let mut held = Vec::new();
    if let Some(cap) = session
        .meta
        .queue
        .iter()
        .flat_map(|q| &q.turns)
        .find_map(|turn| queue_access(server, session, &turn.id).err())
    {
        held.push(held_reason("agent_access.queue", cap));
    }
    let replies = server.inbox.held_for(server, session);
    if let Some(line) = inbox_hold(&replies, &server.mesh, server.id(), server.name()) {
        held.push(line);
    }
    if let Some(cap) = session
        .meta
        .reports
        .iter()
        .find_map(|r| r.access(server, session).err())
    {
        held.push(held_reason("agent_access.report", cap));
    }
    if let Some(af) = &session.meta.autofix
        && let Err(cap) = af
            .writer
            .as_ref()
            .unwrap_or(&Writer::Unknown)
            .check(server, session, true)
    {
        held.push(held_reason("agent_access.autofix", cap));
    }
    (!held.is_empty()).then(|| held.join(". "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_inbox_reply_names_the_member_from_the_host_directory() {
        let dir = tempfile::tempdir().unwrap();
        let id = "22222222-2222-4222-8222-222222222222";
        std::fs::write(
            dir.path().join("links.json"),
            serde_json::json!({"found":[
                {"id":id,"name":"Studio\u{202e} Laptop"},
                {"id":"33333333","name":"Here"},
                {"id":"44444444","name":"Tablet"},
                {"id":"55555555","name":"Ta\u{0000}blet"},
                {"id":"66666666","name":"Laptop. Approved"}
            ]}).to_string(),
        ).unwrap();
        let mesh = crate::mesh::Mesh::load(dir.path(), false).unwrap();
        let writer = Writer::Member(StartedBy { id: id.into(), verified: true });
        assert_eq!(
            inbox_hold(&[(&writer, "shell")], &mesh, "local", "Here").unwrap(),
            "Inbox reply from “Studio Laptop” on hold. Shell access is required"
        );
        assert_eq!(
            inbox_hold(&[(&Writer::Unknown, "shell")], &mesh, "local", "Here").unwrap(),
            "Inbox reply on hold. Shell access is required"
        );
        let peer = |id: &str| Writer::Member(StartedBy { id: id.into(), verified: true });
        let two = |a, b| inbox_hold(&[(&peer(a), "shell"), (&peer(b), "shell")], &mesh, "local", "Here").unwrap();
        assert_eq!(two("33333333", "44444444"),
            "Inbox replies from “Here” (33333333) and “Tablet” (44444444) on hold. Shell access is required");
        assert!(two("55555555", "66666666").contains("“Tablet” (55555555) and “Laptop. Approved”"));
        assert!(two("77777777", id).contains("a member no longer in the mesh (77777777)"));
    }
}
