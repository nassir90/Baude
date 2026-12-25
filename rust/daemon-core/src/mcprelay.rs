//! An agent run here's MCP servers, relayed to its caller (mcp_relay, mcp, mcp_close and
//! mcp_line): the runs themselves are agentproxy.rs's.

use baude_wire::{Outgoing, types as wire};

use crate::server::Server;

/// mcp_relay: one of an agent run's MCP servers, relayed on this connection.
pub(crate) fn relay(server: &mut Server, conn: u64, asked: &wire::McpRelay) -> Outgoing {
    if crate::agentproxy::relay(server, conn, asked).is_none() && crate::apptools::relay(server, conn, asked).is_none() {
        return crate::server::failed(asked.req.clone(), "no such agent here").into();
    }
    wire::Relaying { req: asked.req.clone(), ..Default::default() }.into()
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
        encode_line,
        types::{McpRelay, McpRelayOp},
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
    carry(tokio::io::stdin(), tokio::io::stdout(), from_host, to_host).await
}

/// The server's lines carried both ways until either side ends. Each way goes on while the other waits: the host stops
/// reading while it writes, so a long request and a long answer crossing would otherwise wait for each other for good.
async fn carry<I, O, R, W>(
    stdin: I,
    mut stdout: O,
    mut from_host: tokio::io::Lines<R>,
    mut to_host: W,
) -> std::io::Result<()>
where
    I: tokio::io::AsyncRead + Unpin,
    O: tokio::io::AsyncWrite + Unpin,
    R: tokio::io::AsyncBufRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    use baude_wire::{
        constants::PING_S,
        encode_line,
        types::{McpLine, McpLineOp, Ping, PingOp},
    };
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let to_io = |e: serde_json::Error| std::io::Error::new(std::io::ErrorKind::InvalidData, e);
    let up = async {
        let mut stdin = BufReader::new(stdin).lines();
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
                _ = ping.tick() => {
                    to_host.write_all(&encode_line(&Ping { op: PingOp::Value }).map_err(to_io)?).await?;
                }
            }
        }
        Ok(())
    };
    let down = async {
        while let Some(line) = from_host.next_line().await? {
            if let Ok(ToRelay::Line { line }) = serde_json::from_str::<ToRelay>(&line) {
                stdout.write_all(line.as_bytes()).await?;
                stdout.write_all(b"\n").await?;
                stdout.flush().await?;
            }
        }
        Ok(())
    };
    tokio::select! {
        ended = up => ended,
        ended = down => ended,
    }
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

    /// A host that writes a long answer before it reads any of the long request it's being sent.
    #[tokio::test]
    async fn a_long_request_and_a_long_answer_cross() {
        let long = "x".repeat(200_000);
        let (host, relay) = tokio::io::duplex(1024);
        let (mut asks, stdin) = tokio::io::duplex(1 << 20);
        let (stdout, mut answers) = tokio::io::duplex(1 << 20);
        let (from_host, to_host) = tokio::io::split(relay);
        let relayed = tokio::spawn(super::carry(stdin, stdout, BufReader::new(from_host).lines(), to_host));
        asks.write_all(format!("{long}\n").as_bytes()).await.unwrap();
        let crossing = async {
            let (read, mut write) = tokio::io::split(host);
            let mut read = BufReader::new(read);
            // (its request is on its way)
            read.fill_buf().await.unwrap();
            write.write_all(format!("{{\"op\":\"mcp_line\",\"line\":\"{long}\"}}\n").as_bytes()).await.unwrap();
            let mut lines = read.lines();
            loop {
                let line = lines.next_line().await.unwrap().unwrap();
                if line.contains("mcp_line") {
                    break line;
                }
            }
        };
        let asked = tokio::time::timeout(std::time::Duration::from_secs(10), crossing).await.expect("neither waits");
        assert!(asked.contains(&long));
        let mut answered = vec![0; long.len() + 1];
        answers.read_exact(&mut answered).await.unwrap();
        assert_eq!(answered, format!("{long}\n").as_bytes());
        drop(asks);
        relayed.await.unwrap().unwrap();
    }
}
