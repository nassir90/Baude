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
    /// A queued message kept by a host predating writer attribution.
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

    /// Check the current destination and rules. An old unlabelled queue
    /// entry cannot establish a right to use a shell or a Bot's browser.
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
