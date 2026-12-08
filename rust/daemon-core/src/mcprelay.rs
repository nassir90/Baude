//! An agent run here's MCP servers, relayed to its caller (serverrun's mcp_relay, mcp, mcp_close and mcp_line, with
//! baudelib/agentproxy.py's Run): the runs themselves are agentproxy.rs's.

use baude_wire::types as wire;
use serde_json::Value;

use crate::{
    server::{Server, error, req_of},
    state::encode,
};

/// mcp_relay: one of an agent run's MCP servers, relayed on this connection.
pub(crate) fn relay(server: &mut Server, conn: u64, msg: &Value) -> Value {
    if crate::agentproxy::relay(server, conn, msg).is_none() {
        return error(msg, "no such agent here");
    }
    encode(wire::Relaying {
        req: req_of(msg),
        ..Default::default()
    })
}

/// mcp, mcp_close (an app's tools' relay on this connection) and mcp_line (a relay's line): None if this
/// connection carries none.
pub(crate) fn line(server: &mut Server, conn: u64, msg: &Value) -> Option<Value> {
    // (an agent run's are hostsetup.rs's, taken before they come here: agentproxy.rs)
    let _ = (server, conn, msg);
    None
}

/// What the host sends a relay: its answer to mcp_relay, the MCP server's lines, or a refusal.
#[derive(serde::Deserialize)]
#[serde(tag = "op")]
enum ToRelay {
    #[serde(rename = "relaying")]
    Relaying,
    #[serde(rename = "mcp_line")]
    Line { line: String },
    #[serde(rename = "error")]
    Refused {
        #[serde(default)]
        error: Option<String>,
    },
    #[serde(other)]
    Other,
}

/// `baude-daemon mcp-relay --socket PATH RUN NAME TOKEN`: the MCP server an agent run here was given (its
/// `--mcp-config`), relaying its stdin and stdout through the host at socket to the one its caller runs.
pub async fn relay_client(
    socket: &std::path::Path,
    run: &str,
    name: &str,
    token: &str,
) -> std::io::Result<()> {
    use baude_wire::{
        constants::PING_S,
        encode_line,
        types::{McpLine, McpLineOp, McpRelay, McpRelayOp, Ping, PingOp},
    };
    use std::io::{Error, ErrorKind};
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let to_io = |e: serde_json::Error| Error::new(ErrorKind::InvalidData, e);
    let stream = crate::platform::connect_local(socket).await?;
    let (from_host, mut to_host) = tokio::io::split(stream);
    let mut from_host = BufReader::new(from_host).lines();
    let ask = McpRelay {
        op: McpRelayOp::Value,
        req: Some(Some(baude_wire::Integer::from(1i64))),
        trace: None,
        run: Some(run.to_owned()),
        name: Some(name.to_owned()),
        token: Some(token.to_owned()),
    };
    to_host
        .write_all(&encode_line(&ask).map_err(to_io)?)
        .await?;
    // (its answer: relaying, or why not; what comes before it, its hello, passed over)
    loop {
        let Some(line) = from_host.next_line().await? else {
            return Err(Error::new(
                ErrorKind::UnexpectedEof,
                "mcp-relay: the host closed the connection",
            ));
        };
        match serde_json::from_str::<ToRelay>(&line) {
            Ok(ToRelay::Relaying) => break,
            Ok(ToRelay::Refused { error }) => {
                return Err(Error::other(format!(
                    "mcp-relay: {}",
                    error.as_deref().unwrap_or("refused")
                )));
            }
            _ => {}
        }
    }
    let mut stdin = BufReader::new(tokio::io::stdin()).lines();
    let mut stdout = tokio::io::stdout();
    let mut ping = tokio::time::interval(std::time::Duration::from_secs(PING_S as u64));
    loop {
        tokio::select! {
            got = stdin.next_line() => {
                let Some(line) = got? else { break };
                if line.trim().is_empty() {
                    continue;
                }
                let out = McpLine { op: McpLineOp::Value, line: Some(line) };
                to_host.write_all(&encode_line(&out).map_err(to_io)?).await?;
            }
            got = from_host.next_line() => {
                let Some(line) = got? else { break };
                if let Ok(ToRelay::Line { line }) = serde_json::from_str::<ToRelay>(&line) {
                    stdout.write_all(line.as_bytes()).await?;
                    stdout.write_all(b"\n").await?;
                    stdout.flush().await?;
                }
            }
            _ = ping.tick() => {
                to_host.write_all(&encode_line(&Ping { op: PingOp::Value }).map_err(to_io)?).await?;
            }
        }
    }
    Ok(())
}
