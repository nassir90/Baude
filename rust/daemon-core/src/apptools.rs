//! A chat's MCP servers that are a head's own (start's app_tools: Meta's tools, which act on the app that started
//! it): each run by the chat's claude here as a relay (`baude-daemon mcp-relay`), its lines carried
//! to and from the head over its connection, as an agent's MCP servers go to and from its caller (agentproxy.rs):
//! mcp_open {session, conn, name}, then mcp {conn, line} either way, mcp_close {conn} from either side. The head's
//! connection gone, its calls are answered as failed till it attaches again (attach's app_tools: bind); they're let go
//! of with the chat (end).

use std::{
    collections::{BTreeMap, HashSet},
    sync::atomic::{AtomicU64, Ordering},
};

use baude_wire::{Integer, Message, Request, types as wire};
use serde::{Deserialize, Serialize, de::IgnoredAny};
use serde_json::Value;

use crate::{agentmsg::out::RpcId, server::Server, state::encode};

/// Every relay's number, none the same as another's (agentproxy.rs's are its own: these start far from them).
static NUMBERS: AtomicU64 = AtomicU64::new(1 << 40);

/// The host's own tool servers' names (agenttools.rs): not an app tool's.
pub(crate) const RESERVED: &[&str] = &["chat", "emission", "mesh", "multiplex", "host", "notebooks"];

/// What a call carried to the head answers when the head isn't there to answer it.
const AWAY: &str = "the app these tools act on isn't connected to this host now";

/// One chat's app tools.
struct AppTools {
    session: String,
    names: Vec<String>,
    token: String,
    /// The head's connection they're carried to, None while it's away.
    conn: Option<u64>,
    /// Its relays: number -> the relay's connection.
    relays: BTreeMap<u64, u64>,
    /// Calls carried to the head and not answered yet: (relay number, the call's id).
    asked: HashSet<(u64, RpcId)>,
}

/// Every chat's app tools here, and what's whose.
#[derive(Default)]
pub(crate) struct Apps {
    /// By their id (what a relay names, as an agent run's id).
    tools: BTreeMap<String, AppTools>,
    /// A chat -> its app tools' id.
    by_session: BTreeMap<String, String>,
    /// A relay's connection -> (its tools' id, its number).
    relays: BTreeMap<u64, (String, u64)>,
    /// A relay's number -> the tool server's name it's for (said again as its head attaches again).
    relay_names: BTreeMap<u64, String>,
}

/// A JSON-RPC line, as far as it's read here: whether it's a call, and which.
#[derive(Default, Deserialize)]
struct Rpc {
    #[serde(default, deserialize_with = "crate::given::lenient")]
    id: Option<RpcId>,
    method: Option<IgnoredAny>,
}

impl Rpc {
    fn of(line: &str) -> Self {
        crate::given::parse(line.as_bytes()).unwrap_or_default()
    }
}

/// A call answered as failed.
#[derive(Serialize)]
struct Failed<'a> {
    jsonrpc: &'static str,
    id: &'a RpcId,
    error: Failure,
}

#[derive(Serialize)]
struct Failure {
    code: i64,
    message: &'static str,
}

fn number(n: u64) -> Option<Integer> {
    Some((n as i64).into())
}

fn token() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

/// A chat started with app_tools (names, checked already) by conn: its tools made, carried to conn.
pub(crate) fn begin(server: &mut Server, conn: u64, session: &str, names: &[String]) {
    if names.is_empty() {
        return;
    }
    // (one already there, the same chat started again: let go of first)
    end(server, session);
    let id = token()[..16].to_owned();
    server.setup.apps.by_session.insert(session.to_owned(), id.clone());
    server.setup.apps.tools.insert(
        id,
        AppTools {
            session: session.to_owned(),
            names: names.to_vec(),
            token: token(),
            conn: Some(conn),
            relays: BTreeMap::new(),
            asked: HashSet::new(),
        },
    );
}

/// Keep the same desktop connection across promotion or demotion. Revoke
/// the old relay immediately so a demoted bot cannot keep controlling frames.
pub(crate) fn change_voice_scope(server: &mut Server, session: &str, bot: bool) {
    let apps = &server.setup.apps;
    let Some(tools) = apps.by_session.get(session).and_then(|id| apps.tools.get(id)) else { return };
    if let Some(conn) = tools.conn {
        let name = if bot { "frames" } else { "voice" };
        begin(server, conn, session, &[name.into()]);
    } else {
        end(server, session);
    }
}

/// Whether the chat has app tools here now.
pub(crate) fn has(server: &Server, session: &str) -> bool {
    server.setup.apps.by_session.contains_key(session)
}

/// The chat's claude's MCP servers for its app tools: name -> its relay's arguments to this program.
pub(crate) fn servers(server: &Server, session: &str, socket: &str) -> Vec<(String, Vec<String>)> {
    let Some(id) = server.setup.apps.by_session.get(session) else { return Vec::new() };
    let Some(tools) = server.setup.apps.tools.get(id) else { return Vec::new() };
    tools
        .names
        .iter()
        .map(|name| {
            (name.clone(), vec!["mcp-relay".into(), "--socket".into(), socket.to_owned(), id.clone(), name.clone(), tools.token.clone()])
        })
        .collect()
}

fn send(server: &Server, conn: u64, msg: impl Message) {
    if let Some(c) = server.connections.get(&conn) {
        let _ = c.tx.send(encode(msg));
    }
}

/// attach with app_tools: the chat's tools carried to conn from now (its head back), each relay open said to it again.
pub(crate) fn bind(server: &mut Server, conn: u64, session: &str) {
    let Some(id) = server.setup.apps.by_session.get(session).cloned() else { return };
    let Some(tools) = server.setup.apps.tools.get_mut(&id) else { return };
    tools.conn = Some(conn);
    let session = tools.session.clone();
    let numbers: Vec<u64> = tools.relays.keys().copied().collect();
    for n in numbers {
        if let Some(name) = server.setup.apps.relay_names.get(&n).cloned() {
            send(server, conn, wire::McpOpen { session: Some(session.clone()), conn: number(n), name: Some(name), ..Default::default() });
        }
    }
}

/// mcp_relay for a chat's app tools: Some(its number) if it's theirs (token and name), the head told it's open.
pub(crate) fn relay(server: &mut Server, conn: u64, asked: &wire::McpRelay) -> Option<u64> {
    let id = asked.run.clone()?;
    let tools = server.setup.apps.tools.get_mut(&id)?;
    let name = asked.name.clone().filter(|n| tools.names.contains(n))?;
    if asked.token.as_deref() != Some(tools.token.as_str()) {
        return None;
    }
    let n = NUMBERS.fetch_add(1, Ordering::Relaxed);
    tools.relays.insert(n, conn);
    let (to, session) = (tools.conn, tools.session.clone());
    server.setup.apps.relays.insert(conn, (id, n));
    server.setup.apps.relay_names.insert(n, name.clone());
    if let Some(to) = to {
        send(server, to, wire::McpOpen { session: Some(session.clone()), conn: number(n), name: Some(name), ..Default::default() });
    }
    Some(n)
}

/// A call's answer of failed, to its relay (its id as asked).
fn fail(server: &Server, relay: u64, id: &RpcId) {
    let failed = Failed { jsonrpc: "2.0", id, error: Failure { code: -32000, message: AWAY } };
    send(server, relay, line_of(serde_json::to_string(&failed).unwrap_or_default()));
}

fn line_of(line: String) -> wire::McpLine {
    wire::McpLine { line: Some(line), ..Default::default() }
}

/// mcp_line from a relay's connection (claude's side): to the head, or, the head away, a call answered as failed at
/// once. None if conn isn't one of these relays.
pub(crate) fn relay_line(server: &mut Server, conn: u64, asked: &wire::McpLine) -> Option<()> {
    let (id, n) = server.setup.apps.relays.get(&conn).cloned()?;
    let line = asked.line.clone()?;
    let said = Rpc::of(&line);
    let call = said.id.filter(|_| said.method.is_some());
    let tools = server.setup.apps.tools.get_mut(&id)?;
    match (tools.conn, call) {
        (Some(to), call) => {
            if let Some(cid) = call {
                tools.asked.insert((n, cid));
            }
            send(server, to, wire::Mcp { conn: number(n), line: Some(line), ..Default::default() });
        }
        (None, Some(cid)) => fail(server, conn, &cid),
        (None, None) => {}
    }
    Some(())
}

/// Whether a line from conn for relay n is for one of the app tools carried to it (relay numbers are none the same as
/// an agent run's, so a connection that's both is told apart by the number).
pub(crate) fn owns(server: &Server, conn: u64, n: Option<u64>) -> bool {
    n.is_some_and(|n| server.setup.apps.tools.values().any(|t| t.conn == Some(conn) && t.relays.contains_key(&n)))
}

/// From the head: mcp {conn, line} (an answer, or a call of its own) or mcp_close {conn}. A late answer, to a call
/// answered as failed while it was away, is told back to it (mcp_late) rather than given to claude.
/// (msg: one of the wire's, as its connection has it, read by its op)
pub(crate) fn take(server: &mut Server, head: u64, msg: &Value) {
    let (conn, line) = match Request::decode(msg) {
        Ok(Request::Mcp(said)) => (said.conn, Some(said.line)),
        Ok(Request::McpClose(gone)) => (gone.conn, None),
        _ => return,
    };
    let Some(n) = conn.and_then(|c| u64::try_from(c.as_i64()?).ok()) else { return };
    let Some((id, relay)) = server
        .setup
        .apps
        .tools
        .iter()
        .find_map(|(id, t)| (t.conn == Some(head)).then(|| t.relays.get(&n).map(|r| (id.clone(), *r))).flatten())
    else {
        return;
    };
    match line {
        Some(line) => {
            let Some(line) = line else { return };
            let parsed = Rpc::of(&line);
            // (an answer: to a call carried to it, or late, to one answered as failed while it was away; a call or a
            // notification of its own goes on to claude as it is)
            let rid = parsed.id.filter(|_| parsed.method.is_none());
            let tools = server.setup.apps.tools.get_mut(&id).unwrap();
            let late = rid.is_some_and(|rid| !tools.asked.remove(&(n, rid)));
            if late {
                send(server, head, wire::McpLate { conn: number(n), line: Some(line), ..Default::default() });
                return;
            }
            send(server, relay, line_of(line));
        }
        None => {
            if let Some(tools) = server.setup.apps.tools.get_mut(&id) {
                tools.relays.remove(&n);
                tools.asked.retain(|(r, _)| *r != n);
            }
            server.setup.apps.relays.remove(&relay);
            server.setup.apps.relay_names.remove(&n);
            server.connections.remove(&relay);
        }
    }
}

/// A connection gone: a relay's (its head told it's closed), or a head's (what it was asked answered as failed, till
/// it attaches again).
pub(crate) fn connection_gone(server: &mut Server, conn: u64) {
    if let Some((id, n)) = server.setup.apps.relays.remove(&conn) {
        server.setup.apps.relay_names.remove(&n);
        if let Some(tools) = server.setup.apps.tools.get_mut(&id) {
            tools.relays.remove(&n);
            tools.asked.retain(|(r, _)| *r != n);
            if let Some(to) = tools.conn {
                send(server, to, wire::McpClose { conn: number(n), ..Default::default() });
            }
        }
    }
    let mut failed = Vec::new();
    for tools in server.setup.apps.tools.values_mut().filter(|t| t.conn == Some(conn)) {
        tools.conn = None;
        for (n, cid) in std::mem::take(&mut tools.asked) {
            if let Some(relay) = tools.relays.get(&n) {
                failed.push((*relay, cid));
            }
        }
    }
    for (relay, cid) in failed {
        fail(server, relay, &cid);
    }
}

/// A chat gone (deleted): its tools' relays let go of, its claude's tools with them.
pub(crate) fn end(server: &mut Server, session: &str) {
    let Some(id) = server.setup.apps.by_session.remove(session) else { return };
    let Some(tools) = server.setup.apps.tools.remove(&id) else { return };
    for (n, relay) in tools.relays {
        if let Some(to) = tools.conn {
            send(server, to, wire::McpClose { conn: number(n), ..Default::default() });
        }
        server.setup.apps.relays.remove(&relay);
        server.setup.apps.relay_names.remove(&n);
        server.connections.remove(&relay);
    }
}
