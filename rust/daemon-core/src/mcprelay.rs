//! An agent run here's MCP servers, relayed to its caller (serverrun's mcp_relay, mcp, mcp_close and mcp_line, with
//! baudelib/agentproxy.py's Run). Agent runs (the agent op) come with the providers' port; till then no run is here,
//! so mcp_relay is "no such agent here" and the lines of a connection that relays nothing fall through, as Python's
//! do, to "no session None".

use serde_json::{Value, json};

use crate::server::{Server, error, reply};

/// mcp_relay: one of an agent run's MCP servers, relayed on this connection.
pub(crate) fn relay(server: &mut Server, conn: u64, msg: &Value) -> Value {
    let _ = (server, conn);
    let run: Option<&str> = None; // (agent runs: none here yet)
    if run.is_none() {
        return error(msg, "no such agent here");
    }
    reply(msg, "relaying", json!({}))
}

/// mcp, mcp_close (an app's tools' relay on this connection) and mcp_line (a relay's line): None if this
/// connection carries none.
pub(crate) fn line(server: &mut Server, conn: u64, msg: &Value) -> Option<Value> {
    let _ = (server, conn, msg);
    None
}
