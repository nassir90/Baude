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

use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{Error, args};

const PROTOCOL: &str = "2025-06-18";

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

/// A JSON-RPC id: a number or a text, given back as it came.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub(crate) enum RpcId {
    Number(serde_json::Number),
    Text(String),
}

/// A tool call's MCP result: what it says, and whether it failed.
#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct ToolResult {
    pub content: Vec<Content>,
    #[serde(rename = "isError", skip_serializing_if = "std::ops::Not::not")]
    pub is_error: bool,
}

/// A piece of a tool's result: text, or a picture (its base64).
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub(crate) enum Content {
    Text {
        text: String,
    },
    Image {
        data: String,
        #[serde(rename = "mimeType")]
        mime_type: String,
    },
}

impl Content {
    pub fn text(text: impl Into<String>) -> Self {
        Content::Text { text: text.into() }
    }

    /// A picture (data: its base64) as MCP content.
    pub fn image(data: impl Into<String>, mime: impl Into<String>) -> Self {
        Content::Image {
            data: data.into(),
            mime_type: mime.into(),
        }
    }

    /// Its text, for text.
    pub fn as_text(&self) -> Option<&str> {
        match self {
            Content::Text { text } => Some(text),
            Content::Image { .. } => None,
        }
    }
}

impl ToolResult {
    /// What a tool says, failed or not.
    pub fn of(content: Vec<Content>, is_error: bool) -> Self {
        ToolResult { content, is_error }
    }
}

/// A call that raised, as its result: said to the model, which may try again.
pub(crate) fn failed(e: &Error) -> ToolResult {
    ToolResult::of(vec![Content::text(e.said())], true)
}

/// A tool as tools/list gives it (tools/*.json): its input's JSON Schema, any JSON a schema can be.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct Tool {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub description: String,
    /// (a tool's input, its JSON Schema: any JSON)
    #[serde(rename = "inputSchema")]
    pub input_schema: Value,
}

impl Tool {
    /// The names of its input's properties.
    pub fn takes(&self, name: &str) -> bool {
        self.input_schema
            .get("properties")
            .and_then(Value::as_object)
            .is_some_and(|p| p.contains_key(name))
    }
}

/// A JSON-RPC message in: its id is the client's, given back as it came.
#[derive(Deserialize)]
struct Incoming {
    #[serde(default, deserialize_with = "args::text")]
    method: Option<String>,
    #[serde(default, deserialize_with = "args::lenient")]
    id: Option<RpcId>,
    #[serde(default, deserialize_with = "params")]
    params: Params,
}

#[derive(Default, Deserialize)]
struct Params {
    #[serde(default, rename = "protocolVersion", deserialize_with = "args::text")]
    protocol_version: Option<String>,
    #[serde(default, deserialize_with = "args::text")]
    name: Option<String>,
    /// The tool's arguments: MCP's tool input, any JSON object (Arguments holds it till its tool reads it).
    #[serde(default)]
    arguments: Value,
    /// The cancelled request's id.
    #[serde(default, rename = "requestId", deserialize_with = "args::lenient")]
    request_id: Option<RpcId>,
}

/// params as given if they're an object of them, else none.
fn params<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Params, D::Error> {
    Ok(Params::deserialize(Value::deserialize(d)?).unwrap_or_default())
}

/// A JSON-RPC answer out.
#[derive(Serialize)]
struct Outgoing<'a, R: Serialize> {
    jsonrpc: &'static str,
    id: &'a RpcId,
    #[serde(flatten)]
    body: Body<R>,
}

#[derive(Serialize)]
#[serde(rename_all = "lowercase")]
enum Body<R> {
    Result(R),
    Error { code: i64, message: &'static str },
}

#[derive(Serialize)]
struct Initialized<'a> {
    #[serde(rename = "protocolVersion")]
    protocol_version: &'a str,
    capabilities: Capabilities,
    #[serde(rename = "serverInfo")]
    server_info: ServerInfo<'a>,
}

#[derive(Serialize)]
struct Capabilities {
    tools: Empty,
}

#[derive(Serialize)]
struct Empty {}

#[derive(Serialize)]
struct ServerInfo<'a> {
    name: &'a str,
    title: &'a str,
    version: &'static str,
}

#[derive(Serialize)]
struct Listed<'a> {
    tools: &'a [Tool],
}

fn key(id: &RpcId) -> String {
    serde_json::to_string(id).unwrap_or_default()
}

fn line<R: Serialize>(id: &RpcId, body: Body<R>) -> String {
    serde_json::to_string(&Outgoing {
        jsonrpc: "2.0",
        id,
        body,
    })
    .unwrap_or_default()
        + "\n"
}

/// Serves name's tools till stdin ends: list (tools/list's), call (tools/call's).
pub(crate) fn serve(name: &str, title: &str, list: Vec<Tool>, call: Arc<Call>) {
    let out = Arc::new(Mutex::new(std::io::stdout()));
    let send = move |line: String| {
        let mut out = out.lock().unwrap();
        let _ = out.write_all(line.as_bytes()).and_then(|_| out.flush());
    };
    let send = Arc::new(send);
    let cancels: Arc<Mutex<HashMap<String, Cancel>>> = Arc::default();
    let stdin = std::io::stdin();
    for got in stdin.lock().split(b'\n') {
        let Ok(got) = got else { break };
        let Ok(msg) = serde_json::from_slice::<Incoming>(&got) else {
            continue;
        };
        let method = msg.method.unwrap_or_default();
        let params = msg.params;
        if method == "notifications/cancelled" {
            if let Some(c) = params.request_id.as_ref().and_then(|id| cancels.lock().unwrap().get(&key(id)).cloned()) {
                c.store(true, Ordering::SeqCst);
            }
            continue;
        }
        let Some(mid) = msg.id else {
            continue;
        };
        match method.as_str() {
            "initialize" => send(line(
                &mid,
                Body::Result(Initialized {
                    protocol_version: params.protocol_version.as_deref().unwrap_or(PROTOCOL),
                    capabilities: Capabilities { tools: Empty {} },
                    server_info: ServerInfo {
                        name,
                        title,
                        version: "1",
                    },
                }),
            )),
            "tools/list" => send(line(&mid, Body::Result(Listed { tools: &list }))),
            "tools/call" => {
                let args = match params.arguments {
                    a @ Value::Object(_) => a,
                    _ => Value::Object(Default::default()),
                };
                let call_of = Arguments::new(params.name.unwrap_or_default(), args);
                let cancel: Cancel = Arc::default();
                cancels.lock().unwrap().insert(key(&mid), cancel.clone());
                let (call, send, cancels) = (call.clone(), send.clone(), cancels.clone());
                std::thread::spawn(move || {
                    let result = match call(&call_of, cancel.clone()) {
                        Ok(result) => result,
                        Err(e) => Some(failed(&e)),
                    };
                    cancels.lock().unwrap().remove(&key(&mid));
                    if let Some(result) = result
                        && !cancel.load(Ordering::SeqCst)
                    {
                        send(line(&mid, Body::Result(result)));
                    }
                });
            }
            _ => send(line::<()>(
                &mid,
                Body::Error {
                    code: -32601,
                    message: "unknown method",
                },
            )),
        }
    }
}

/// The tools a list gives (tools/*.json, written by tools/generate.py), those of only if it names some.
pub(crate) fn listed(json: &str, only: Option<&[String]>) -> Vec<Tool> {
    let tools: Vec<Tool> = serde_json::from_str(json).expect("tools list");
    tools
        .into_iter()
        .filter(|t| only.is_none_or(|o| o.contains(&t.name)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_say_what_mcp_reads() {
        let ok = ToolResult::of(
            vec![Content::text("hi"), Content::image("AAAA", "image/png")],
            false,
        );
        assert_eq!(
            serde_json::to_string(&ok).unwrap(),
            r#"{"content":[{"type":"text","text":"hi"},{"type":"image","data":"AAAA","mimeType":"image/png"}]}"#
        );
        let failed = failed(&Error::value("no"));
        assert_eq!(
            serde_json::to_string(&failed).unwrap(),
            r#"{"content":[{"type":"text","text":"no"}],"isError":true}"#
        );
    }

    #[test]
    fn answers_carry_their_id_back() {
        let id = RpcId::Text("a-1".into());
        assert_eq!(
            line::<()>(
                &id,
                Body::Error {
                    code: -32601,
                    message: "unknown method"
                }
            ),
            "{\"jsonrpc\":\"2.0\",\"id\":\"a-1\",\"error\":{\"code\":-32601,\"message\":\"unknown method\"}}\n"
        );
        let msg: Incoming = serde_json::from_str(
            r#"{"id":3,"method":"tools/call","params":{"name":"hosts","arguments":{"x":1}}}"#,
        )
        .unwrap();
        assert_eq!(msg.params.name.as_deref(), Some("hosts"));
        assert!(msg.params.arguments.is_object());
        let odd: Incoming = serde_json::from_str(r#"{"id":4,"method":7,"params":[1]}"#).unwrap();
        assert_eq!(odd.method, None);
        assert_eq!(odd.params.name, None);
    }
}
