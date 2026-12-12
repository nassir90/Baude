//! A terminal run on a host by its host process (wire's terminal op, multiplexterm.HostedTerminal): a connection of
//! its own to the host, a `terminal` request on it (a new program, or one running there attached to again), its
//! bytes back as [`PtyEvent`]s, what's typed, its size and its closing sent on the same connection.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use baude_wire::{
    Integer,
    types::{
        Terminal, TerminalClose, TerminalCloseOp, TerminalEnd, TerminalIn, TerminalInOp, TerminalOp, TerminalOpened,
        TerminalOut, TerminalResize, TerminalResizeOp,
    },
};
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

use super::pty::{Pty, PtyEvent};
use crate::{
    connection::{Connection, Endpoint, Identity},
    copy::say,
};

/// How long reaching its host may take.
const REACH_S: u64 = 30;

/// What to run there: argv (its host's login shell if none) in cwd, or `attach`: the one running there by that id.
#[derive(Clone, Debug, Default)]
pub struct HostedOpen {
    pub argv: Option<Vec<String>>,
    pub cwd: Option<String>,
    pub title: Option<String>,
    pub attach: Option<String>,
    pub columns: u16,
    pub rows: u16,
}

enum Input {
    Data(Vec<u8>),
    Resize(u16, u16),
    Close,
}

/// The frontend's side of a hosted terminal. Dropped, it's closed on its host.
pub struct HostedPty {
    input: UnboundedSender<Input>,
}

impl HostedPty {
    /// Reaches the host at endpoint on `runtime` and opens `open` there; what it hears goes to `events`.
    pub fn start(
        runtime: &tokio::runtime::Handle,
        endpoint: Endpoint,
        identity: Identity,
        open: HostedOpen,
        events: UnboundedSender<PtyEvent>,
    ) -> Self {
        let (input, rx) = unbounded_channel();
        runtime.spawn(async move {
            if let Err(why) = run(endpoint, identity, open, rx, &events).await {
                let _ = events.send(PtyEvent::Failed(why));
            }
        });
        Self { input }
    }
}

impl Pty for HostedPty {
    fn write(&self, data: &[u8]) {
        let _ = self.input.send(Input::Data(data.to_vec()));
    }

    fn resize(&self, columns: u16, rows: u16) {
        let _ = self.input.send(Input::Resize(columns, rows));
    }

    fn hang_up(&self) {
        let _ = self.input.send(Input::Close);
    }
}

impl Drop for HostedPty {
    fn drop(&mut self) {
        let _ = self.input.send(Input::Close);
    }
}

/// Its connection's life: Err once it couldn't be opened, or its host was lost before its program ended.
async fn run(
    endpoint: Endpoint,
    identity: Identity,
    open: HostedOpen,
    mut input: UnboundedReceiver<Input>,
    events: &UnboundedSender<PtyEvent>,
) -> Result<(), String> {
    let reach = tokio::time::timeout(std::time::Duration::from_secs(REACH_S), Connection::connect(&endpoint, &identity));
    let mut connection = match reach.await {
        Ok(Ok(connection)) => connection,
        Ok(Err(error)) => return Err(error.to_string()),
        Err(_) => return Err(say("multiplex.host_gone", &[])),
    };
    let client = connection.client.clone();
    let attaching = open.attach.is_some();
    let request = Terminal {
        op: TerminalOp::Value,
        req: None,
        trace: None,
        argv: open.argv.filter(|a| !a.is_empty() && !attaching),
        cwd: open.cwd.filter(|_| !attaching),
        title: open.title.filter(|_| !attaching),
        columns: Some(Integer::from(i64::from(open.columns.max(2)))),
        rows: Some(Integer::from(i64::from(open.rows.max(2)))),
        attach: open.attach,
    };
    let mut replies = client.stream(&request).await.map_err(|e| e.to_string())?;
    // (what's typed written by a task of its own: a write waiting on the socket never stops its output being read,
    // which the connection drops once 256 replies are waiting)
    let (closed_tx, mut closed) = tokio::sync::oneshot::channel::<()>();
    let writer = client.clone();
    tokio::spawn(async move {
        while let Some(typed) = input.recv().await {
            match typed {
                Input::Data(data) => {
                    let message = TerminalIn { op: TerminalInOp::Value, req: None, trace: None, data: Some(STANDARD.encode(data)) };
                    let _ = writer.send(&message).await;
                }
                Input::Resize(columns, rows) => {
                    let message = TerminalResize {
                        op: TerminalResizeOp::Value,
                        req: None,
                        trace: None,
                        columns: Integer::from(i64::from(columns)),
                        rows: Integer::from(i64::from(rows)),
                    };
                    let _ = writer.send(&message).await;
                }
                Input::Close => break,
            }
        }
        // (closed here, or its frontend gone: its host ends it without a word back; the connection let go of)
        let _ = writer.send(&TerminalClose { op: TerminalCloseOp::Value, req: None, trace: None }).await;
        // (a moment for it to be written before the connection's dropped: else the host keeps it a while)
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        let _ = closed_tx.send(());
    });
    loop {
        tokio::select! {
            frame = replies.recv() => {
                let Ok(frame) = frame else { return Err(say("multiplex.host_gone", &[])) };
                match frame.op.as_str() {
                    "terminal_out" => {
                        let out: TerminalOut = frame.decode().map_err(|e| e.to_string())?;
                        let data = STANDARD.decode(out.data.unwrap_or_default()).unwrap_or_default();
                        if !data.is_empty() {
                            let _ = events.send(PtyEvent::Output(data));
                        }
                    }
                    "terminal_opened" => {
                        let opened: TerminalOpened = frame.decode().map_err(|e| e.to_string())?;
                        let _ = events.send(PtyEvent::Opened(opened.id));
                    }
                    "terminal_end" => {
                        let end: TerminalEnd = frame.decode().map_err(|e| e.to_string())?;
                        let status = end.status.flatten().and_then(|s| s.as_i64()).unwrap_or(-1) as i32;
                        let _ = events.send(PtyEvent::Exited(status, end.said.filter(|s| !s.is_empty())));
                        return Ok(());
                    }
                    _ => return Err(frame.into_error().to_string()),
                }
            }
            // (closed here: ended, as far as its frontend's told)
            _ = &mut closed => {
                let _ = events.send(PtyEvent::Exited(-1, None));
                return Ok(());
            }
            // (events on its connection aren't a terminal's: read so they never back up)
            Some(_) = connection.updates.recv() => {}
        }
    }
}
