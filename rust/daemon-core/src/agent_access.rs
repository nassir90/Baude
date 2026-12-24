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

/// Use the host’s member directory, never the sender label supplied by the
/// comment. Keep the original generic wording for unattributed work.
fn inbox_hold(writer: &Writer, cap: &str, mesh: &crate::mesh::Mesh, own: &str, name: &str) -> String {
    if let Writer::Member(member) = writer {
        let member = crate::state::tidy(&mesh.name(own, name, &member.id), 80);
        if !member.is_empty() {
            return say_with(
                "agent_access.inbox_member",
                &[("member", member.into()), ("why", reason(cap).into())],
            );
        }
    }
    held_reason("agent_access.inbox", cap)
}

/// Recompute from retained work, including on reconnect and access changes.
/// The member identities remain private to the host.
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
    if let Some((writer, cap)) = server.inbox.held_for(server, session) {
        held.push(inbox_hold(writer, cap, &server.mesh, server.id(), server.name()));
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
            serde_json::json!({"found":[{"id":id,"name":"Studio Laptop"}]}).to_string(),
        ).unwrap();
        let mesh = crate::mesh::Mesh::load(dir.path(), false).unwrap();
        let writer = Writer::Member(StartedBy { id: id.into(), verified: true });
        assert_eq!(
            inbox_hold(&writer, "shell", &mesh, "local", "Here"),
            "Inbox reply from Studio Laptop on hold. Shell access is required"
        );
        assert_eq!(
            inbox_hold(&Writer::Unknown, "shell", &mesh, "local", "Here"),
            "Inbox reply on hold. Shell access is required"
        );
    }
}
