//! What an agent's Wire (codex.rs's, antigravity.rs's) tells the host, as Claude Code's stream-json says it: its
//! messages, their blocks, a tool call's input and result, and the host's own (_stderr, _limit_reset…). Typed here;
//! made JSON only as it's handed to agent.rs (Io's emit).

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A JSON-RPC (or control request) id: a number or a string, sent back as it came.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum RpcId {
    Num(i64),
    Text(String),
}

impl RpcId {
    /// As the asks it's kept for are keyed (sessions.ask_key's).
    pub(crate) fn key(&self) -> String {
        match self {
            RpcId::Num(n) => n.to_string(),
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
    Stderr { text: String },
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

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum StreamEvent {
    MessageStart {
        message: MessageId,
    },
    ContentBlockStart {
        index: u64,
        content_block: TextStart,
    },
    ContentBlockDelta {
        index: u64,
        delta: TextDelta,
    },
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct MessageId {
    pub id: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum TextStart {
    Text,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum TextDelta {
    TextDelta { text: String },
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct AssistantMessage {
    pub id: Option<String>,
    pub role: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub content: Vec<Block>,
}

impl AssistantMessage {
    pub(crate) fn of(id: impl Into<String>, model: Option<String>, content: Vec<Block>) -> Self {
        AssistantMessage {
            id: Some(id.into()),
            role: "assistant",
            model,
            content,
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
                tool_use_id: tool_use_id.into(),
                content,
                is_error,
            }],
        }
    }
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Block {
    Text {
        text: String,
    },
    Thinking {
        thinking: String,
    },
    ToolUse {
        id: String,
        name: String,
        input: ToolInput,
    },
    ToolResult {
        tool_use_id: String,
        content: ToolContent,
        is_error: bool,
    },
}

/// A tool call's input, as Claude Code's tools have it.
#[derive(Clone, Debug, Serialize)]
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
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum ToolContent {
    Text(String),
    Blocks(Vec<ResultBlock>),
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum ResultBlock {
    Text { text: String },
    Image { source: ImageData },
}

#[derive(Clone, Debug, Serialize)]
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
        session_id: Option<String>,
        model: String,
    },
    CodexTurnStarted {
        session_id: Option<String>,
    },
    CodexContext {
        usage: ContextUsage,
    },
    CodexDiscardEmptyThread {},
    Status {
        status: Option<&'static str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        compact_result: Option<&'static str>,
    },
    CompactBoundary {
        compact_metadata: CompactMetadata,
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

/// A chat's context use, as get_context_usage answers and codex_context says it.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ContextUsage {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_tokens: Option<Option<i64>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<Option<serde_json::Number>>,
    pub show_without_limit: bool,
}

#[derive(Clone, Debug, Serialize)]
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
        applied: Applied,
    },
    Settings {
        applied: Applied,
    },
    Usage(ContextUsage),
    Running {
        running: bool,
    },
    Empty {},
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Applied {
    pub model: String,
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

/// out told the host (agent.rs's Io takes it as JSON).
pub(crate) fn emit(io: &mut crate::agent::Io, out: Out) {
    io.emit
        .push(serde_json::to_value(out).expect("an agent's message encodes"));
}
