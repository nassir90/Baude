//! What a chat's agent tells the host, as Claude Code's stream-json says it, written by every agent the host runs
//! that isn't claude itself: Codex's and Antigravity's Wires (codex.rs, antigravity.rs, through agent.rs's Io) and
//! pi-claude (piclaude/chat.rs, on its stdout, each line with its session's id: Line). Its messages, their blocks, a
//! tool call's input and result, and the host's own (_stderr, _limit_reset…).

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A JSON-RPC (or control request) id: a number or a string, sent back as it came.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(untagged)]
pub(crate) enum RpcId {
    Num(i64),
    /// Any other number, such as 1.5 or one past 64 bits.
    Odd(serde_json::Number),
    Text(String),
}

impl<'de> Deserialize<'de> for RpcId {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        // (any JSON first: an untagged enum can't read every number)
        match Value::deserialize(d)? {
            Value::Number(n) => Ok(n.as_i64().map_or(RpcId::Odd(n), RpcId::Num)),
            Value::String(s) => Ok(RpcId::Text(s)),
            _ => Err(serde::de::Error::custom("an id is a number or text")),
        }
    }
}

impl RpcId {
    /// As the asks it's kept for are keyed (sessions.ask_key's).
    pub(crate) fn key(&self) -> String {
        match self {
            RpcId::Num(n) => n.to_string(),
            RpcId::Odd(n) => n.to_string(),
            RpcId::Text(s) => s.clone(),
        }
    }
}

/// One message to the host.
#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type")]
pub(crate) enum Out {
    #[serde(rename = "stream_event")]
    StreamEvent { event: StreamEvent },
    #[serde(rename = "assistant")]
    Assistant {
        #[serde(skip_serializing_if = "Option::is_none")]
        parent_tool_use_id: Option<String>,
        message: AssistantMessage,
    },
    #[serde(rename = "user")]
    User {
        #[serde(skip_serializing_if = "Option::is_none")]
        parent_tool_use_id: Option<String>,
        message: ToolResults,
    },
    #[serde(rename = "system")]
    System(System),
    #[serde(rename = "control_request")]
    ControlRequest {
        request_id: Option<RpcId>,
        request: CanUseTool,
    },
    #[serde(rename = "control_response")]
    ControlResponse { response: ControlResponse },
    #[serde(rename = "result")]
    Result(TurnResult),
    /// What the agent said on stderr (or couldn't say on stdout), for the user.
    #[serde(rename = "_stderr")]
    Stderr {
        /// What it's about, where the apps say it their own way (mode_cancelled).
        #[serde(skip_serializing_if = "Option::is_none")]
        subtype: Option<&'static str>,
        text: String,
    },
    /// A message the host has taken in, told those attached.
    #[serde(rename = "_said")]
    Said {
        uuid: String,
        // (the user's message in Claude Code's own stream-json, any JSON, as a head sent it)
        message: Value,
    },
    /// Something the host did for the chat, said in it.
    #[serde(rename = "_note")]
    Note { text: String },
    /// Background tasks gone with the agent that ran them.
    #[serde(rename = "_tasks_ended")]
    TasksEnded { task_ids: Vec<String> },
    /// A turn the host ended.
    #[serde(rename = "result")]
    Interrupted { subtype: &'static str, is_error: bool },
    /// It's stopping: the host's not to restart it.
    #[serde(rename = "_stopping")]
    Stopping {},
    /// When the usage limit that stopped its turn resets.
    #[serde(rename = "_limit_reset")]
    LimitReset { reset: f64 },
    /// A Codex subscription used up: when it resets, and whose.
    #[serde(rename = "_codex_exhausted")]
    CodexExhausted { reset: Option<f64>, profile: String },
    /// An Antigravity subscription's quota used up.
    #[serde(rename = "_agy_exhausted")]
    AgyExhausted {
        reset: f64,
        profile: String,
        model: String,
    },
    /// The models an Antigravity account offers, as its chat's agy said them.
    #[serde(rename = "_agy_models")]
    AgyModels {
        choices: Vec<crate::antigravity::Choice>,
        profile: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum StreamEvent {
    MessageStart { message: MessageHead },
    ContentBlockStart { index: u64, content_block: Block },
    ContentBlockDelta { index: u64, delta: Delta },
    ContentBlockStop { index: u64 },
}

/// A message's start, as it's streamed: its id (and its model, its role, its content so far: none).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub(crate) struct MessageHead {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub content: Option<[Block; 0]>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Delta {
    TextDelta { text: String },
    ThinkingDelta { thinking: String },
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct AssistantMessage {
    pub id: Option<String>,
    pub role: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub content: Vec<Block>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_reason: Option<Option<&'static str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
}

impl AssistantMessage {
    pub(crate) fn of(id: impl Into<String>, model: Option<String>, content: Vec<Block>) -> Self {
        AssistantMessage {
            id: Some(id.into()),
            role: "assistant",
            model,
            content,
            stop_reason: None,
            usage: None,
        }
    }
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct ToolResults {
    pub role: &'static str,
    pub content: Vec<Block>,
}

impl ToolResults {
    pub(crate) fn one(
        tool_use_id: impl Into<String>,
        content: ToolContent,
        is_error: bool,
    ) -> Self {
        ToolResults {
            role: "user",
            content: vec![Block::ToolResult {
                tool_use_id: Some(tool_use_id.into()),
                content,
                is_error,
            }],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Block {
    Text {
        /// (a text block's start, as it's streamed: none yet, not written)
        #[serde(skip_serializing_if = "String::is_empty")]
        text: String,
    },
    Thinking {
        thinking: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        signature: Option<String>,
    },
    ToolUse {
        id: Option<String>,
        name: String,
        input: ToolInput,
    },
    ToolResult {
        tool_use_id: Option<String>,
        content: ToolContent,
        is_error: bool,
    },
}

/// A tool call's input, as Claude Code's tools have it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub(crate) enum ToolInput {
    Bash {
        command: Option<String>,
        cwd: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        description: Option<String>,
    },
    FileChanges {
        changes: Vec<crate::codex::FileChange>,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    WebSearch {
        query: String,
    },
    Read {
        file_path: String,
    },
    SendMessage {
        message: Option<String>,
        to: Option<String>,
    },
    // (a tool's own arguments, as the agent gave them: free form, each tool's own)
    Free(Value),
}

/// A tool result's content: its text, or blocks of text and pictures.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub(crate) enum ToolContent {
    Text(String),
    Blocks(Vec<ResultBlock>),
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum ResultBlock {
    Text { text: String },
    Image { source: ImageData },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct ImageData {
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub media_type: String,
    pub data: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "subtype", rename_all = "snake_case")]
pub(crate) enum System {
    Init {
        #[serde(skip_serializing_if = "Option::is_none")]
        session_id: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        cwd: Option<String>,
        model: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        tools: Option<Vec<&'static str>>,
        #[serde(rename = "permissionMode", skip_serializing_if = "Option::is_none")]
        permission_mode: Option<String>,
    },
    /// pi-claude's context, as it counts it.
    BaudeContext {
        usage: ContextUsage,
    },
    /// A note the apps show in the chat.
    Informational { content: String },
    /// What pi added to its session, for the host to keep.
    BaudePiSession(crate::proxied::PiNotice),
    /// The same, not as it's known: the host says it couldn't be kept.
    #[serde(rename = "baude_pi_session")]
    UnreadPiSession {},
    CodexTurnStarted {
        session_id: Option<String>,
    },
    CodexContext {
        usage: ContextUsage,
    },
    CodexDiscardEmptyThread {},
    Status {
        status: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        compact_result: Option<&'static str>,
        #[serde(rename = "permissionMode", skip_serializing_if = "Option::is_none")]
        permission_mode: Option<String>,
    },
    CompactBoundary {
        #[serde(skip_serializing_if = "Option::is_none")]
        compact_metadata: Option<CompactMetadata>,
    },
    TaskStarted {
        task_id: String,
        tool_use_id: String,
        task_type: &'static str,
        description: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        subagent_type: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        prompt: Option<String>,
    },
    TaskNotification {
        task_id: String,
        tool_use_id: String,
        status: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        summary: Option<String>,
    },
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct CompactMetadata {
    pub trigger: &'static str,
}

/// A chat's context use, as get_context_usage answers and codex_context and baude_context say it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ContextUsage {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub categories: Option<[(); 0]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<Option<i64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<Option<serde_json::Number>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show_without_limit: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub percentage: Option<f64>,
}

impl ContextUsage {
    /// used of a window of size tokens, and the share of it that is (pi-claude's).
    pub(crate) fn of(used: i64, size: i64) -> Self {
        Self {
            categories: Some([]),
            total_tokens: Some(Some(used)),
            max_tokens: Some(Some(size.into())),
            show_without_limit: None,
            percentage: Some(if size > 0 { used as f64 * 100.0 / size as f64 } else { 0.0 }),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct CanUseTool {
    pub subtype: &'static str,
    pub tool_name: String,
    pub input: ToolInput,
    pub tool_use_id: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "subtype", rename_all = "snake_case")]
pub(crate) enum ControlResponse {
    Success {
        request_id: Option<RpcId>,
        response: Answer,
    },
    Error {
        request_id: Option<RpcId>,
        error: String,
    },
}

/// What a control request's answered with.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum Answer {
    Initialize {
        current_permission_mode: String,
        commands: [(); 0],
        #[serde(skip_serializing_if = "Option::is_none")]
        applied: Option<Applied>,
        #[serde(skip_serializing_if = "Option::is_none")]
        models: Option<Vec<ModelInfo>>,
    },
    Settings {
        applied: Applied,
    },
    Usage(ContextUsage),
    Running {
        running: bool,
    },
    /// How a permission the agent asked for is answered.
    Decided(Decision),
    /// The context it keeps of a chat.
    Context(Box<baude_wire::types::ContextUsage>),
    /// No context is known yet, of a chat whose window isn't known either.
    #[serde(rename_all = "camelCase")]
    NoContext {
        show_without_limit: bool,
    },
    /// The agent's own answer (any JSON), kept or edited by the host.
    Given(Value),
    Rewound {
        rewound: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    Empty {},
}

/// A tool's use allowed, with the input it's to run with, or refused, saying why.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "behavior", rename_all = "snake_case")]
pub(crate) enum Decision {
    Allow {
        // (the tool's own input, any JSON)
        #[serde(rename = "updatedInput")]
        updated_input: Value,
    },
    Deny { message: String },
}

/// A model as pi-claude's initialize lists it.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct ModelInfo {
    pub value: String,
    #[serde(rename = "resolvedModel")]
    pub resolved_model: String,
    #[serde(rename = "displayName")]
    pub display_name: String,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Applied {
    #[serde(rename = "fastMode", skip_serializing_if = "Option::is_none")]
    pub fast_mode: Option<bool>,
    pub model: Option<String>,
    pub effort: Option<String>,
}

/// A turn's end.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct TurnResult {
    pub subtype: &'static str,
    pub result: String,
    pub is_error: bool,
    pub duration_ms: serde_json::Number,
    pub num_turns: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_cost_usd: Option<u8>,
    pub usage: Usage,
}

/// A turn's tokens, in a Claude Code result's usage's shape (none said: an empty one).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub(crate) struct Usage {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub input_tokens: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_read_input_tokens: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cache_creation_input_tokens: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_tokens: Option<i64>,
}

impl Out {
    /// A request answered: done, with what.
    pub(crate) fn answer(request_id: Option<RpcId>, response: Answer) -> Self {
        Self::ControlResponse { response: ControlResponse::Success { request_id, response } }
    }

    /// A permission the agent asked for, answered.
    pub(crate) fn decided(request_id: Option<RpcId>, decision: Decision) -> Self {
        Self::answer(request_id, Answer::Decided(decision))
    }

    /// A request refused, or that failed: why.
    pub(crate) fn refused(request_id: Option<RpcId>, error: String) -> Self {
        Self::ControlResponse { response: ControlResponse::Error { request_id, error } }
    }

    /// (as JSON: what the connection to an agent, and the apps' message, take)
    pub(crate) fn line(&self) -> Value {
        serde_json::to_value(self).expect("a message of the host's encodes")
    }
}

/// A message as pi-claude writes it on its stdout: its session's id with it (a control message's: none).
#[derive(Debug, Serialize)]
pub(crate) struct Line {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub session_id: Option<String>,
    #[serde(flatten)]
    pub out: Out,
}

/// out told the host (agent.rs's Io takes it as JSON).
pub(crate) fn emit(io: &mut crate::agent::Io, out: Out) {
    io.emit
        .push(serde_json::to_value(out).expect("an agent's message encodes"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn says_what_baude_reads() {
        let line = |out: Out| serde_json::to_value(Line { session_id: Some("s".into()), out }).unwrap();
        assert_eq!(
            line(Out::System(System::BaudeContext { usage: ContextUsage::of(8192, 32768) })),
            json!({"type": "system", "session_id": "s", "subtype": "baude_context",
                   "usage": {"categories": [], "totalTokens": 8192, "maxTokens": 32768, "percentage": 25.0}})
        );
        assert_eq!(
            serde_json::to_value(Out::ControlResponse {
                response: ControlResponse::Success { request_id: Some(RpcId::Text("r".into())), response: Answer::Empty {} },
            })
            .unwrap(),
            json!({"type": "control_response", "response": {"subtype": "success", "request_id": "r", "response": {}}})
        );
        assert_eq!(
            line(Out::StreamEvent {
                event: StreamEvent::ContentBlockDelta { index: 1, delta: Delta::ThinkingDelta { thinking: "h".into() } },
            }),
            json!({"type": "stream_event", "session_id": "s", "event": {
                "type": "content_block_delta", "index": 1, "delta": {"type": "thinking_delta", "thinking": "h"}}})
        );
        let v = line(Out::Assistant {
            parent_tool_use_id: None,
            message: AssistantMessage {
                stop_reason: Some(Some("tool_use")),
                usage: Some(Usage { input_tokens: Some(3), output_tokens: Some(0), cache_read_input_tokens: Some(0), cache_creation_input_tokens: Some(0) }),
                ..AssistantMessage::of(
                    "msg_1",
                    Some("m".into()),
                    vec![Block::ToolUse {
                        id: Some("t".into()),
                        name: "Bash".into(),
                        input: ToolInput::Free(json!({"command": "ls"})),
                    }],
                )
            },
        });
        assert_eq!(v["message"]["content"][0], json!({"type": "tool_use", "id": "t", "name": "Bash", "input": {"command": "ls"}}));
        assert_eq!(v["message"]["stop_reason"], "tool_use");
        assert_eq!(v["message"]["usage"]["cache_creation_input_tokens"], 0);
        assert_eq!(v["session_id"], "s");
    }
}
