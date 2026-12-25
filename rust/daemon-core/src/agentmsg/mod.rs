//! What a chat's agent says (Claude Code's stream-json, which the other programs' adapters speak too: out.rs; what
//! the host sends one: input.rs),
//! as far as the host reads it: read once as it comes (agent_event), each field leniently (an agent's message is
//! another program's: one of an unexpected type reads as none). The message itself goes on to heads as it was said.

pub(crate) mod input;
pub(crate) mod out;

use serde::{Deserialize, Deserializer};
use serde_json::Value;

use crate::given::{self, Scalar};

/// A message of the agent's, as the host reads it.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Said {
    /// What it is: system, assistant, user, result, stream_event, rate_limit_event, control_request,
    /// control_response, or an adapter's own (_stopping, _limit_reset…).
    #[serde(rename = "type", deserialize_with = "given::string")]
    pub kind: Option<String>,
    #[serde(deserialize_with = "given::string")]
    pub subtype: Option<String>,
    /// The subagent call it's of (none: the turn's own agent's).
    #[serde(deserialize_with = "given::string")]
    pub parent_tool_use_id: Option<String>,
    #[serde(deserialize_with = "given::string")]
    pub session_id: Option<String>,
    #[serde(deserialize_with = "given::string")]
    pub uuid: Option<String>,
    /// A result's: what the turn said (any value: its text).
    pub result: Scalar,
    pub is_error: Scalar,
    #[serde(deserialize_with = "given::string")]
    pub error: Option<String>,
    #[serde(rename = "isApiErrorMessage", deserialize_with = "given::truthy")]
    pub is_api_error: bool,
    #[serde(deserialize_with = "given::truthy")]
    pub is_api_error_message: bool,
    #[serde(rename = "apiErrorParams", deserialize_with = "given::lenient")]
    pub api_error_params: ApiErrorParams,
    /// A rate_limit_event's (or a refused turn's) limit and its windows.
    #[serde(deserialize_with = "given::lenient")]
    pub rate_limit_info: Option<crate::accounts::RateLimits>,
    #[serde(deserialize_with = "given::lenient")]
    pub message: Option<Message>,
    #[serde(deserialize_with = "given::lenient")]
    pub event: Option<StreamEvent>,
    #[serde(deserialize_with = "given::string")]
    pub task_id: Option<String>,
    #[serde(deserialize_with = "given::string")]
    pub task_type: Option<String>,
    #[serde(deserialize_with = "given::string")]
    pub tool_use_id: Option<String>,
    #[serde(deserialize_with = "given::string")]
    pub description: Option<String>,
    #[serde(deserialize_with = "given::truthy")]
    pub is_backgrounded: bool,
    /// An init's MCP servers: their names.
    #[serde(deserialize_with = "given::each")]
    pub mcp_servers: Vec<Named>,
    /// A result's cost, turns and time, as it says them.
    #[serde(deserialize_with = "given::lenient")]
    pub total_cost_usd: Option<serde_json::Number>,
    #[serde(deserialize_with = "given::lenient")]
    pub num_turns: Option<baude_wire::Integer>,
    #[serde(deserialize_with = "given::lenient")]
    pub duration_ms: Option<serde_json::Number>,
    /// A control_response's: the request it answers, how it went, and what it gave.
    #[serde(deserialize_with = "given::object")]
    pub response: Option<ControlResponse>,
    /// A control_request's: what it asks (its request_id is said back as it came, so it's read from the line).
    #[serde(deserialize_with = "given::object")]
    pub request: Option<ControlRequest>,
    // (an adapter's notes for the host)
    #[serde(deserialize_with = "given::number")]
    pub reset: Option<f64>,
    #[serde(deserialize_with = "given::string")]
    pub profile: Option<String>,
    #[serde(deserialize_with = "given::string")]
    pub model: Option<String>,
    /// _agy_models': the account's models as agy lists them (its own, any JSON: antigravity.rs reads them).
    #[serde(deserialize_with = "given::each")]
    pub choices: Vec<Value>,
    /// codex_context's: its context's usage (keep_context reads it).
    #[serde(deserialize_with = "given::object")]
    pub usage: Option<crate::state::ContextSaid>,
}

/// What a head sends on to a chat's agent (input's msg: Claude Code's stream-json, as the head wrote it), as the
/// host reads it: decoded once, the line itself passed on (edited where the host edits it).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct HeadSaid {
    /// user, control_request, control_response, realtime_message.
    #[serde(rename = "type", deserialize_with = "given::string")]
    pub kind: Option<String>,
    #[serde(deserialize_with = "given::string")]
    pub uuid: Option<String>,
    /// A realtime message's (voice): who said it, and what.
    #[serde(deserialize_with = "given::string")]
    pub role: Option<String>,
    #[serde(deserialize_with = "given::string")]
    pub text: Option<String>,
    /// A control request's number (a string or a number, said back as it came).
    pub request_id: Value,
    #[serde(deserialize_with = "given::object")]
    pub request: HeadRequest,
    #[serde(deserialize_with = "given::object")]
    pub response: HeadResponse,
    // (its message's content isn't decoded: Claude Code's own, pictures and all, read where it lies and passed on)
}

impl HeadSaid {
    pub(crate) fn of(msg: &Value) -> Self {
        if !msg.is_object() {
            return Self::default();
        }
        given::read_as(msg).unwrap_or_default()
    }

    pub fn is(&self, kind: &str) -> bool {
        self.kind.as_deref() == Some(kind)
    }
}

/// A head's control request: what it asks of the agent (or of the host for it).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct HeadRequest {
    #[serde(deserialize_with = "given::string")]
    pub subtype: Option<String>,
    #[serde(deserialize_with = "given::string")]
    pub mode: Option<String>,
    /// Only heads which display the saved choice may request it.
    #[serde(deserialize_with = "given::lenient")]
    pub save_for_next_launch: Option<bool>,
    #[serde(deserialize_with = "given::string")]
    pub model: Option<String>,
    #[serde(deserialize_with = "given::string")]
    pub effort: Option<String>,
    #[serde(deserialize_with = "given::object")]
    pub settings: FlagSettings,
}

impl HeadRequest {
    /// One of its fields, given as a non-empty string.
    pub fn given(&self, field: &str) -> Option<String> {
        let value = match field {
            "mode" => &self.mode,
            "model" => &self.model,
            "effort" => &self.effort,
            _ => &None,
        };
        value.clone().filter(|v| !v.is_empty())
    }
}

/// apply_flag_settings' settings: each Some(given, null too) or None (not given).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct FlagSettings {
    #[serde(rename = "effortLevel", deserialize_with = "given::present")]
    pub effort_level: Option<Option<Value>>,
    #[serde(rename = "fastMode", deserialize_with = "given::present")]
    pub fast_mode: Option<Option<bool>>,
}

/// A head's control response: its answer to a permission the agent asked.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct HeadResponse {
    /// The ask it answers (a string or a number, as the agent gave it).
    pub request_id: Value,
    #[serde(deserialize_with = "given::object")]
    pub response: Behavior,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Behavior {
    #[serde(deserialize_with = "given::string")]
    pub behavior: Option<String>,
    /// Whether it says the tool's input (Some(None): as null).
    #[serde(rename = "updatedInput", deserialize_with = "given::present")]
    pub updated_input: Option<Option<Value>>,
}

/// A control_response's response: the request it answers and how it went.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct ControlResponse {
    #[serde(deserialize_with = "given::string")]
    pub request_id: Option<String>,
    #[serde(deserialize_with = "given::string")]
    pub subtype: Option<String>,
    #[serde(deserialize_with = "given::string")]
    pub error: Option<String>,
    /// What it gave (Claude Code's own: its init, its context's usage, an interrupt's state), any JSON.
    pub response: Option<Value>,
}

impl ControlResponse {
    pub fn succeeded(&self) -> bool {
        self.subtype.as_deref() == Some("success")
    }
}

/// A control_request's request: what the agent asks of the host (a tool's use, mostly).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct ControlRequest {
    #[serde(deserialize_with = "given::string")]
    pub subtype: Option<String>,
    #[serde(deserialize_with = "given::string")]
    pub tool_name: Option<String>,
    /// The tool's input (the tool's own, any JSON: passed on as it is; Some(None): given as null).
    #[serde(deserialize_with = "given::present")]
    pub input: Option<Option<Value>>,
}

impl Said {
    /// A message of the agent's read as the host reads it (any JSON it said).
    pub(crate) fn of(msg: &Value) -> Self {
        // (a line that isn't an object says nothing the host reads: serde would fill fields from an array's items)
        if !msg.is_object() {
            return Self::default();
        }
        given::read_as(msg).unwrap_or_default()
    }

    pub fn is(&self, kind: &str) -> bool {
        self.kind.as_deref() == Some(kind)
    }

    pub fn subtype_is(&self, subtype: &str) -> bool {
        self.subtype.as_deref() == Some(subtype)
    }

    /// Whether it's its turn's own agent's (not a subagent's).
    pub fn top(&self) -> bool {
        self.parent_tool_use_id.is_none()
    }

    /// Its subagent call, if it's a subagent's (none for an empty one).
    pub fn parent(&self) -> Option<&str> {
        self.parent_tool_use_id.as_deref().filter(|p| !p.is_empty())
    }

    /// Its message's blocks (none if it has no message, or its content's a text).
    pub fn blocks(&self) -> &[Block] {
        self.message.as_ref().map_or(&[], |m| &m.content)
    }

    /// Whether it says it's an error: is_error true (not only truthy).
    pub fn is_error_true(&self) -> bool {
        self.is_error == Scalar::Flag(true)
    }

    /// A result's text, if it's a string.
    pub fn result_str(&self) -> Option<&str> {
        match &self.result {
            Scalar::Text(t) => Some(t),
            _ => None,
        }
    }

    /// A result as text ("" if it's falsy).
    pub fn result_text(&self) -> String {
        if self.result.truthy() { self.result.py_str() } else { String::new() }
    }
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct ApiErrorParams {
    #[serde(deserialize_with = "given::lenient")]
    pub rate_limit_info: Option<crate::accounts::RateLimits>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Named {
    #[serde(deserialize_with = "given::text")]
    pub name: Option<String>,
}

/// An assistant's or a user's message: its id, its model, its blocks.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Message {
    #[serde(deserialize_with = "given::string")]
    pub id: Option<String>,
    #[serde(deserialize_with = "given::string")]
    pub model: Option<String>,
    /// Its blocks: each that's an object (a content that's a text: none).
    #[serde(deserialize_with = "given::each")]
    pub content: Vec<Block>,
}

/// A block of a message: text, a tool's call (tool_use: its id, name and input) or its result (tool_result).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Block {
    #[serde(rename = "type", deserialize_with = "given::string")]
    pub kind: Option<String>,
    #[serde(deserialize_with = "given::string")]
    pub id: Option<String>,
    #[serde(deserialize_with = "given::string")]
    pub name: Option<String>,
    /// A call's input: the tool's own (any JSON, each tool's own shape; read by toolnames).
    #[serde(deserialize_with = "given::lenient")]
    pub input: serde_json::Map<String, Value>,
    #[serde(deserialize_with = "given::string")]
    pub text: Option<String>,
    #[serde(deserialize_with = "given::string")]
    pub tool_use_id: Option<String>,
    /// A result's: its call failed.
    #[serde(deserialize_with = "given::flag")]
    pub is_error: Option<bool>,
    /// A result's content, as its text: its parts' texts, a line each.
    #[serde(deserialize_with = "result_text")]
    pub content: String,
}

impl Block {
    pub fn is(&self, kind: &str) -> bool {
        self.kind.as_deref() == Some(kind)
    }

    /// A field of a call's input, if it's a string.
    pub fn input_str(&self, key: &str) -> Option<&str> {
        self.input.get(key).and_then(Value::as_str)
    }
}

/// A tool result's content as text: a string as it is, each part's (its text, a string, else JSON's) a line each.
fn result_text<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    let parts = match Value::deserialize(d)? {
        Value::Array(parts) => parts,
        other => vec![other],
    };
    Ok(parts
        .iter()
        .map(|p| match p {
            Value::Object(_) => p["text"].as_str().unwrap_or_default().to_owned(),
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n"))
}

/// A stream_event's event: its kind, a block started, a message started.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct StreamEvent {
    #[serde(rename = "type", deserialize_with = "given::string")]
    pub kind: Option<String>,
    #[serde(deserialize_with = "given::lenient")]
    pub content_block: Option<Block>,
    #[serde(deserialize_with = "given::lenient")]
    pub message: Option<Message>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn control_messages_are_read_only_from_objects() {
        // (a response or request given as an array, or a whole line that is one, says nothing)
        let said = Said::of(&json!({"type": "control_response", "response": ["baude_1", "success", {}]}));
        assert!(said.response.is_none());
        let said = Said::of(&json!({"type": "control_request", "request": ["can_use_tool", "Bash", {}]}));
        assert!(said.request.is_none());
        assert!(Said::of(&json!(["control_response", "x"])).kind.is_none());
        // (an input given as null is kept as null, one not given as none)
        let said = Said::of(&json!({"type": "control_request", "request": {"subtype": "can_use_tool", "input": null}}));
        assert_eq!(said.request.unwrap().input, Some(None));
        let said = Said::of(&json!({"type": "control_request", "request": {"subtype": "can_use_tool"}}));
        assert_eq!(said.request.unwrap().input, None);
        let said = Said::of(&json!({"type": "control_response", "response": {"request_id": 5, "subtype": "success"}}));
        let response = said.response.unwrap();
        assert!(response.succeeded() && response.request_id.is_none());
    }

    #[test]
    fn what_heads_send_on_reads_as_they_wrote_it() {
        let said = HeadSaid::of(&json!({"type": "control_request", "request_id": 7,
            "request": {"subtype": "apply_flag_settings", "settings": {"effortLevel": null, "fastMode": true}}}));
        assert_eq!(said.request_id, json!(7));
        assert_eq!(said.request.settings.effort_level, Some(None));
        assert_eq!(said.request.settings.fast_mode, Some(Some(true)));
        let said = HeadSaid::of(&json!({"type": "control_request", "request": {"subtype": "set_model", "model": ""}}));
        assert_eq!((said.request.given("model"), said.request.settings.effort_level), (None, None));
        // (an answer that says its input, null too, and one that doesn't)
        let said = HeadSaid::of(&json!({"type": "control_response",
            "response": {"request_id": "r1", "response": {"behavior": "allow", "updatedInput": null}}}));
        assert_eq!(said.response.response.updated_input, Some(None));
        assert_eq!(said.response.request_id, json!("r1"));
        let said = HeadSaid::of(&json!({"type": "control_response", "response": {"response": {"behavior": "allow"}}}));
        assert_eq!(said.response.response.updated_input, None);
        let said = HeadSaid::of(&json!({"type": "user", "uuid": "u1", "message": {"content": [{"type": "text", "text": "hi"}]}}));
        assert_eq!(said.uuid.as_deref(), Some("u1"));
        assert!(HeadSaid::of(&json!(["user"])).kind.is_none());
        assert!(HeadSaid::of(&json!({"type": "user", "request": ["set_model", "x"]})).request.subtype.is_none());
    }
}
