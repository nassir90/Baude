//! Authorization follows the member who supplied a message. The sender
//! displayed in the chat and the connection doing a later delivery can differ.
use crate::{
    meta::StartedBy,
    server::{Origin, Req, Server, denied},
    state::Session,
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
        "shell" => "Shell access is required".into(),
        "browser_write" => "Browser write access is required for this Bot".into(),
        _ => format!("{} access is required", crate::access::label(cap)),
    }
}

pub(crate) fn refusal(req: Req, cap: &str) -> baude_wire::types::Error {
    let mut reply = denied(req, cap);
    reply.error = reason(cap);
    reply.detail = None;
    reply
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
        .find_map(|turn| {
            session
                .meta
                .queue_writers
                .get(&turn.id)
                .unwrap_or(&Writer::Unknown)
                .check(server, session, false)
                .err()
        })
    {
        held.push(format!("Queued message on hold. {}", reason(cap)));
    }
    if let Some(cap) = server.inbox.held_for(server, session) {
        held.push(format!("Inbox reply on hold. {}", reason(cap)));
    }
    if let Some(af) = &session.meta.autofix
        && let Err(cap) = af
            .writer
            .as_ref()
            .unwrap_or(&Writer::Unknown)
            .check(server, session, true)
    {
        held.push(format!("Auto-fix on hold. {}", reason(cap)));
    }
    (!held.is_empty()).then(|| held.join(". "))
}
