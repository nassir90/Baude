//! An MCP server on stdin and stdout, as Claude Code runs one (baudelib/mcpserver.py): a JSON-RPC message a line in,
//! its answers a line out, till stdin ends. initialize, tools/list and tools/call are answered (each call on a thread
//! of its own), notifications/cancelled cancels a call (a cancelled call isn't answered), any other request is -32601.
//! Hand-written rather than rmcp's server: its replies (serverInfo, the protocol version echoed back, error codes and
//! messages) are Python's word for word, which rmcp's are not.

use std::{
    collections::HashMap,
    io::{BufRead, Write},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use baude_wire::py;
use serde_json::{Value, json};

use super::Error;

const PROTOCOL: &str = "2025-06-18";

/// A call's cancellation, set by notifications/cancelled.
pub(crate) type Cancel = Arc<AtomicBool>;

/// A call's result: its MCP result (None: nothing said), or the error it raised.
pub(crate) type Call = dyn Fn(&str, Value, Cancel) -> Result<Option<Value>, Error> + Send + Sync;

/// A call that raised, as its result: said to the model, which may try again.
pub(crate) fn failed(e: &Error) -> Value {
    json!({"content": [{"type": "text", "text": e.said()}], "isError": true})
}

/// A picture (data: its base64) as MCP content.
pub(crate) fn image(data: &Value, mime: &str) -> Value {
    json!({"type": "image", "data": data, "mimeType": mime})
}

fn key(id: &Value) -> String {
    py::write(
        id,
        py::Style {
            ascii: true,
            sort_keys: true,
            ..Default::default()
        },
    )
}

/// Serves name's tools till stdin ends: list (tools/list's), call (tools/call's).
pub(crate) fn serve(name: &str, title: &str, list: Value, call: Arc<Call>) {
    let out = Arc::new(Mutex::new(std::io::stdout()));
    let send = {
        let out = out.clone();
        move |msg: Value| {
            let mut full = serde_json::Map::new();
            full.insert("jsonrpc".into(), json!("2.0"));
            if let Value::Object(m) = msg {
                full.extend(m);
            }
            let line = py::dumps(&Value::Object(full)) + "\n";
            let mut out = out.lock().unwrap();
            let _ = out.write_all(line.as_bytes()).and_then(|_| out.flush());
        }
    };
    let send = Arc::new(send);
    let cancels: Arc<Mutex<HashMap<String, Cancel>>> = Arc::default();
    let stdin = std::io::stdin();
    for line in stdin.lock().split(b'\n') {
        let Ok(line) = line else { break };
        let Ok(msg) = serde_json::from_slice::<Value>(&line) else {
            continue;
        };
        if !msg.is_object() {
            continue;
        }
        let method = msg["method"].as_str().unwrap_or_default().to_owned();
        let mid = msg.get("id").cloned().unwrap_or(Value::Null);
        let params = if msg["params"].is_object() {
            msg["params"].clone()
        } else {
            json!({})
        };
        if method == "notifications/cancelled" {
            if let Some(c) = cancels.lock().unwrap().get(&key(&params["requestId"])) {
                c.store(true, Ordering::SeqCst);
            }
            continue;
        }
        if mid.is_null() {
            continue;
        }
        match method.as_str() {
            "initialize" => {
                let version = if crate::state::truthy(&params["protocolVersion"]) {
                    params["protocolVersion"].clone()
                } else {
                    json!(PROTOCOL)
                };
                send(
                    json!({"id": mid, "result": {"protocolVersion": version, "capabilities": {"tools": {}},
                    "serverInfo": {"name": name, "title": title, "version": "1"}}}),
                );
            }
            "tools/list" => send(json!({"id": mid, "result": {"tools": list}})),
            "tools/call" => {
                let args = if params["arguments"].is_object() {
                    params["arguments"].clone()
                } else {
                    json!({})
                };
                let tool = params["name"].as_str().unwrap_or_default().to_owned();
                let cancel: Cancel = Arc::default();
                cancels.lock().unwrap().insert(key(&mid), cancel.clone());
                let (call, send, cancels) = (call.clone(), send.clone(), cancels.clone());
                std::thread::spawn(move || {
                    let result = match call(&tool, args, cancel.clone()) {
                        Ok(result) => result,
                        Err(e) => Some(failed(&e)),
                    };
                    cancels.lock().unwrap().remove(&key(&mid));
                    if let Some(result) = result
                        && !cancel.load(Ordering::SeqCst)
                    {
                        send(json!({"id": mid, "result": result}));
                    }
                });
            }
            _ => send(json!({"id": mid, "error": {"code": -32601, "message": "unknown method"}})),
        }
    }
}

/// Each tool its server lists, from the list Python's servers give (tools/*.json, written by tools/generate.py).
pub(crate) fn listed(json: &str, only: Option<&[String]>) -> Value {
    let tools: Vec<Value> = serde_json::from_str(json).expect("tools list");
    Value::Array(
        tools
            .into_iter()
            .filter(|t| only.is_none_or(|o| o.iter().any(|n| t["name"] == n.as_str())))
            .collect(),
    )
}
