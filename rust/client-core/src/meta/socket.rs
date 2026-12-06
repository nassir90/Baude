//! Where Meta's tools come in (metaagent.ToolSocket): a Unix socket of the app's, its owner's only, that the relay
//! Claude Code runs as Meta's MCP server talks to, a call a line ({"agent": its token, "tool", "args", "nested"?}),
//! answered by a line ({"text"} or {"error"}; {"tools"} for "_tools"). Each call goes to the window as an
//! [`Event::Tool`](super::Event), its answer back on the call's own channel.

use std::{io, path::PathBuf};

use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixListener,
    sync::{mpsc::UnboundedSender, oneshot},
};

use super::{NAME, core::Event};

/// A call that came in on the socket, for the window to answer.
pub struct Call {
    pub token: String,
    pub tool: String,
    pub args: Value,
    /// Made by run_python's code (its answer keeps its data).
    pub nested: bool,
    pub reply: oneshot::Sender<Value>,
}

/// The app's socket, listening. Dropped: gone, its file too.
pub struct ToolSocket {
    pub path: PathBuf,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for ToolSocket {
    fn drop(&mut self) {
        self.task.abort();
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Old sockets of apps gone (no atexit, a crash): their files removed.
fn clear_old(dir: &std::path::Path) {
    let me = std::process::id();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name();
        let Some(pid) = name
            .to_str()
            .and_then(|n| n.strip_prefix("meta-tools-"))
            .and_then(|n| n.strip_suffix(".sock"))
            .and_then(|n| n.parse::<i32>().ok())
        else {
            continue;
        };
        if pid as u32 == me {
            continue;
        }
        #[cfg(unix)]
        {
            use rustix::process::{Pid, test_kill_process};
            if Pid::from_raw(pid).is_some_and(|p| test_kill_process(p).is_ok()) {
                continue;
            }
        }
        let _ = std::fs::remove_file(entry.path());
    }
}

impl ToolSocket {
    /// Listening at $TMPDIR/meta-tools-<pid>.sock (made its owner's only), each call sent to events. Needs a Tokio
    /// runtime.
    pub fn start(events: UnboundedSender<Event>) -> io::Result<Self> {
        let dir = std::env::temp_dir();
        clear_old(&dir);
        let path = dir.join(format!("meta-tools-{}.sock", std::process::id()));
        let _ = std::fs::remove_file(&path);
        #[cfg(unix)]
        let old = rustix::process::umask(rustix::fs::Mode::from_raw_mode(0o177));
        let listener = UnixListener::bind(&path);
        #[cfg(unix)]
        rustix::process::umask(old);
        let listener = listener?;
        let task = tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let events = events.clone();
                tokio::spawn(async move {
                    let (read, mut write) = stream.into_split();
                    let mut reader = BufReader::new(read);
                    let mut line = String::new();
                    if reader.read_line(&mut line).await.is_err() {
                        return;
                    }
                    let req: Value = serde_json::from_str(&line).unwrap_or_else(|_| json!({}));
                    let (tx, rx) = oneshot::channel();
                    let call = Call {
                        token: req["agent"].as_str().unwrap_or("").to_owned(),
                        tool: req["tool"].as_str().unwrap_or("").to_owned(),
                        args: if req["args"].is_object() { req["args"].clone() } else { json!({}) },
                        nested: req["nested"] == true,
                        reply: tx,
                    };
                    let nested = call.nested;
                    let res = if events.send(Event::Tool(call)).is_ok() {
                        match tokio::time::timeout(std::time::Duration::from_secs(super::CONFIRM_WAIT + 60), rx).await {
                            Ok(Ok(res)) => res,
                            _ => json!({"error": format!("{NAME} didn't answer: try again")}),
                        }
                    } else {
                        json!({"error": format!("{NAME} isn't there any more")})
                    };
                    let res = if nested {
                        res
                    } else {
                        match res {
                            Value::Object(mut o) => {
                                o.remove("data");
                                Value::Object(o)
                            }
                            other => other,
                        }
                    };
                    let mut out = res.to_string();
                    out.push('\n');
                    let _ = write.write_all(out.as_bytes()).await;
                });
            }
        });
        Ok(Self { path, task })
    }
}
