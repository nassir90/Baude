//! An MCP server's side of the protocol, a JSON-RPC message a line in and its answers a line out, whatever carries the
//! lines: the daemon's tool servers on stdin and stdout (daemon-core tools::mcp::serve), an app's own tools relayed to it
//! by its host (app_tools: Meta's). initialize, tools/list and tools/call are answered; notifications/cancelled cancels a
//! call; any other request is -32601. Hand-written rather than rmcp's server: its replies (serverInfo, the protocol
//! version echoed back, error codes and messages) are the tools' own, which rmcp's are not.

use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use serde_json::Value;

const PROTOCOL: &str = "2025-06-18";

/// A JSON-RPC id: a number or a text, given back as it came.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(untagged)]
pub enum RpcId {
    Number(serde_json::Number),
    Text(String),
}

/// A tool call's MCP result: what it says, and whether it failed.
#[derive(Clone, Debug, Default, Serialize)]
pub struct ToolResult {
    pub content: Vec<Content>,
    #[serde(rename = "isError", skip_serializing_if = "std::ops::Not::not")]
    pub is_error: bool,
}

/// A piece of a tool's result: text, or a picture (its base64).
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Content {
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
        Content::Image { data: data.into(), mime_type: mime.into() }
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

    /// A tool's text, failed or not.
    pub fn said(text: impl Into<String>, is_error: bool) -> Self {
        ToolResult::of(vec![Content::text(text)], is_error)
    }
}

/// A tool as tools/list gives it: its input's JSON Schema, any JSON a schema can be.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Tool {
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
        self.input_schema.get("properties").and_then(Value::as_object).is_some_and(|p| p.contains_key(name))
    }
}

/// The tools a list gives (a tools/*.json), those of only if it names some.
pub fn listed(json: &str, only: Option<&[String]>) -> Vec<Tool> {
    let tools: Vec<Tool> = serde_json::from_str(json).expect("tools list");
    tools.into_iter().filter(|t| only.is_none_or(|o| o.contains(&t.name))).collect()
}

/// What a server is: its name, title and tools, as initialize and tools/list say.
pub struct Server<'a> {
    pub name: &'a str,
    pub title: &'a str,
    pub tools: &'a [Tool],
}

/// What a line in comes to.
#[derive(Debug, PartialEq)]
pub enum Step {
    /// Answered at once: this line (newline-ended) out.
    Reply(String),
    /// A tool to call: its answer, once it has one, is result_line(id, …); none if it's cancelled first.
    Call {
        id: RpcId,
        tool: String,
        /// MCP's tool input: any JSON object the agent gave (an object always: anything else given is {}).
        args: Value,
    },
    /// notifications/cancelled: that call's answer not wanted.
    Cancel(RpcId),
    /// Nothing to do (a notification, a line that isn't JSON-RPC).
    Nothing,
}

/// What was given, as JSON.
fn any<'de, D: Deserializer<'de>>(d: D) -> Result<Value, D::Error> {
    Value::deserialize(d)
}

/// A non-empty text, else none (whatever else was given).
fn text<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match any(d)? {
        Value::String(s) if !s.is_empty() => Some(s),
        _ => None,
    })
}

/// What was given as T, or T's default if it isn't one.
fn lenient<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(d: D) -> Result<T, D::Error> {
    Ok(T::deserialize(any(d)?).unwrap_or_default())
}

/// A JSON-RPC message in: its id is the client's, given back as it came.
#[derive(Deserialize)]
struct Incoming {
    #[serde(default, deserialize_with = "text")]
    method: Option<String>,
    #[serde(default, deserialize_with = "lenient")]
    id: Option<RpcId>,
    #[serde(default, deserialize_with = "params")]
    params: Params,
}

#[derive(Default, Deserialize)]
struct Params {
    #[serde(default, rename = "protocolVersion", deserialize_with = "text")]
    protocol_version: Option<String>,
    #[serde(default, deserialize_with = "text")]
    name: Option<String>,
    /// The tool's arguments: MCP's tool input, any JSON object.
    #[serde(default)]
    arguments: Value,
    /// The cancelled request's id.
    #[serde(default, rename = "requestId", deserialize_with = "lenient")]
    request_id: Option<RpcId>,
}

/// params as given if they're an object of them, else none.
fn params<'de, D: Deserializer<'de>>(d: D) -> Result<Params, D::Error> {
    Ok(Params::deserialize(Value::deserialize(d)?).unwrap_or_default())
}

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

fn line<R: Serialize>(id: &RpcId, body: Body<R>) -> String {
    serde_json::to_string(&Outgoing { jsonrpc: "2.0", id, body }).unwrap_or_default() + "\n"
}

/// A call's answer: its result as the line to send (newline-ended).
pub fn result_line(id: &RpcId, result: &ToolResult) -> String {
    line(id, Body::Result(result))
}

impl Server<'_> {
    /// One line in: what it comes to.
    pub fn step(&self, got: &[u8]) -> Step {
        let Ok(msg) = serde_json::from_slice::<Incoming>(got) else { return Step::Nothing };
        let method = msg.method.unwrap_or_default();
        let params = msg.params;
        if method == "notifications/cancelled" {
            return params.request_id.map_or(Step::Nothing, Step::Cancel);
        }
        let Some(id) = msg.id else { return Step::Nothing };
        match method.as_str() {
            "initialize" => Step::Reply(line(
                &id,
                Body::Result(Initialized {
                    protocol_version: params.protocol_version.as_deref().unwrap_or(PROTOCOL),
                    capabilities: Capabilities { tools: Empty {} },
                    server_info: ServerInfo { name: self.name, title: self.title, version: "1" },
                }),
            )),
            "tools/list" => Step::Reply(line(&id, Body::Result(Listed { tools: self.tools }))),
            "tools/call" => Step::Call {
                id,
                tool: params.name.unwrap_or_default(),
                args: match params.arguments {
                    a @ Value::Object(_) => a,
                    _ => Value::Object(Default::default()),
                },
            },
            _ => Step::Reply(line::<()>(&id, Body::Error { code: -32601, message: "unknown method" })),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_say_what_mcp_reads() {
        let ok = ToolResult::of(vec![Content::text("hi"), Content::image("AAAA", "image/png")], false);
        assert_eq!(
            serde_json::to_string(&ok).unwrap(),
            r#"{"content":[{"type":"text","text":"hi"},{"type":"image","data":"AAAA","mimeType":"image/png"}]}"#
        );
        assert_eq!(
            serde_json::to_string(&ToolResult::said("no", true)).unwrap(),
            r#"{"content":[{"type":"text","text":"no"}],"isError":true}"#
        );
    }

    #[test]
    fn lines_come_to_steps() {
        let tools = vec![Tool { name: "t".into(), title: None, description: "d".into(), input_schema: serde_json::json!({}) }];
        let s = Server { name: "n", title: "N", tools: &tools };
        assert_eq!(
            s.step(br#"{"id":"a-1","method":"nope"}"#),
            Step::Reply("{\"jsonrpc\":\"2.0\",\"id\":\"a-1\",\"error\":{\"code\":-32601,\"message\":\"unknown method\"}}\n".into())
        );
        match s.step(br#"{"id":3,"method":"tools/call","params":{"name":"hosts","arguments":{"x":1}}}"#) {
            Step::Call { tool, args, .. } => {
                assert_eq!(tool, "hosts");
                assert!(args.is_object());
            }
            other => panic!("{other:?}"),
        }
        match s.step(br#"{"id":4,"method":"tools/call","params":[1]}"#) {
            Step::Call { tool, args, .. } => {
                assert_eq!(tool, "");
                assert_eq!(args, serde_json::json!({}));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(s.step(br#"{"method":"notifications/initialized"}"#), Step::Nothing);
        assert!(matches!(s.step(br#"{"method":"notifications/cancelled","params":{"requestId":3}}"#), Step::Cancel(_)));
        assert!(matches!(s.step(br#"{"id":1,"method":"tools/list"}"#), Step::Reply(r) if r.contains("\"name\":\"t\"")));
        assert!(matches!(s.step(br#"{"id":1,"method":"initialize","params":{"protocolVersion":"x"}}"#), Step::Reply(r) if r.contains("\"protocolVersion\":\"x\"")));
    }
}
