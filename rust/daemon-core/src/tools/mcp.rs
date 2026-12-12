//! An MCP server on stdin and stdout, as Claude Code runs one: a JSON-RPC message a line in, its answers a line
//! out, till stdin ends. initialize, tools/list and tools/call are answered (each call on a thread of its own),
//! notifications/cancelled cancels a call (a cancelled call isn't answered), any other request is -32601.
//! Hand-written rather than rmcp's server: its replies (serverInfo, the protocol version echoed back, error codes and
//! messages) are the tools' own, which rmcp's are not.

use std::{
    collections::HashMap,
    io::{BufRead, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use serde_json::Value;

use super::{Error, args};

/// The protocol's types and its line handling are baude-mcp's (an app's own tools answer relayed lines with them too).
pub(crate) use baude_mcp::server::{Content, RpcId, Tool, ToolResult};

/// A call's cancellation, set by notifications/cancelled.
pub(crate) type Cancel = Arc<AtomicBool>;

/// A call's result: its MCP result (None: nothing said), or the error it raised.
pub(crate) type Call = dyn Fn(&Arguments, Cancel) -> Result<Option<ToolResult>, Error> + Send + Sync;

/// A tool call's tool and arguments, as its agent gave them: read once into that tool's own struct.
pub(crate) struct Arguments {
    pub tool: String,
    /// MCP's tool input: any JSON object the agent gave, till the tool it's for reads it as its own.
    input: Value,
}

impl Arguments {
    /// (a tool's input, its JSON Schema: any JSON)
    pub fn new(tool: impl Into<String>, input: Value) -> Self {
        Arguments { tool: tool.into(), input }
    }

    /// The arguments as the tool's own (Err: which wasn't as the tool takes it).
    pub fn read<T: serde::de::DeserializeOwned>(&self) -> Result<T, Error> {
        args::read(&self.input)
    }
}

/// A call that raised, as its result: said to the model, which may try again.
pub(crate) fn failed(e: &Error) -> ToolResult {
    ToolResult::of(vec![Content::text(e.said())], true)
}

fn key(id: &RpcId) -> String {
    serde_json::to_string(id).unwrap_or_default()
}

/// Serves name's tools till stdin ends: list (tools/list's), call (tools/call's).
pub(crate) fn serve(name: &str, title: &str, list: Vec<Tool>, call: Arc<Call>) {
    use baude_mcp::server::{Server, Step, result_line};
    let out = Arc::new(Mutex::new(std::io::stdout()));
    let send = move |line: String| {
        let mut out = out.lock().unwrap();
        let _ = out.write_all(line.as_bytes()).and_then(|_| out.flush());
    };
    let send = Arc::new(send);
    let cancels: Arc<Mutex<HashMap<String, Cancel>>> = Arc::default();
    let server = Server { name, title, tools: &list };
    let stdin = std::io::stdin();
    for got in stdin.lock().split(b'\n') {
        let Ok(got) = got else { break };
        match server.step(&got) {
            Step::Reply(line) => send(line),
            Step::Nothing => {}
            Step::Cancel(id) => {
                if let Some(c) = cancels.lock().unwrap().get(&key(&id)).cloned() {
                    c.store(true, Ordering::SeqCst);
                }
            }
            Step::Call { id, tool, args } => {
                let call_of = Arguments::new(tool, args);
                let cancel: Cancel = Arc::default();
                cancels.lock().unwrap().insert(key(&id), cancel.clone());
                let (call, send, cancels) = (call.clone(), send.clone(), cancels.clone());
                std::thread::spawn(move || {
                    let result = match call(&call_of, cancel.clone()) {
                        Ok(result) => result,
                        Err(e) => Some(failed(&e)),
                    };
                    cancels.lock().unwrap().remove(&key(&id));
                    if let Some(result) = result
                        && !cancel.load(Ordering::SeqCst)
                    {
                        send(result_line(&id, &result));
                    }
                });
            }
        }
    }
}

/// The tools a list gives (tools/*.json, written by tools/generate.py), those of only if it names some.
pub(crate) fn listed(json: &str, only: Option<&[String]>) -> Vec<Tool> {
    baude_mcp::server::listed(json, only)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_that_raised_says_so() {
        assert_eq!(
            serde_json::to_string(&failed(&Error::value("no"))).unwrap(),
            r#"{"content":[{"type":"text","text":"no"}],"isError":true}"#
        );
    }
}
