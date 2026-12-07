//! Claude's stream-json, as Baude speaks it to `claude -p --input-format stream-json --output-format stream-json`:
//! what comes in on stdin and what goes out on stdout. Tool inputs are any JSON (Value); the rest is typed.

use serde::{Deserialize, Serialize};
use serde_json::Value;

// ---- in

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Incoming {
    ControlRequest {
        request_id: String,
        #[serde(default)]
        request: ControlRequest,
    },
    ControlResponse {
        #[serde(default)]
        response: ControlResponseIn,
    },
    User {
        #[serde(default)]
        message: UserMessage,
        #[serde(default)]
        uuid: Option<String>,
    },
    #[serde(other)]
    Other,
}

#[derive(Debug, Default, Deserialize)]
#[serde(tag = "subtype", rename_all = "snake_case")]
pub(crate) enum ControlRequest {
    Initialize,
    GetContextUsage,
    GetSettings,
    ApplyFlagSettings {
        #[serde(default)]
        settings: FlagSettings,
    },
    SetPermissionMode {
        #[serde(default)]
        mode: Option<String>,
    },
    RewindConversation {
        #[serde(default)]
        target_message_uuid: Option<String>,
        #[serde(default)]
        baude_prompt_index: Option<i64>,
        #[serde(default)]
        baude_prompt_count: Option<i64>,
    },
    Interrupt,
    #[default]
    #[serde(other)]
    Other,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct FlagSettings {
    /// Some(None): said, as null (none); None: not said.
    #[serde(rename = "effortLevel", default, deserialize_with = "said")]
    pub effort_level: Option<Option<String>>,
}

fn said<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(d).map(Some)
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ControlResponseIn {
    #[serde(default)]
    pub subtype: String,
    #[serde(default)]
    pub request_id: String,
    #[serde(default)]
    pub response: Option<PermissionAnswer>,
}

/// Baude's answer to can_use_tool.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct PermissionAnswer {
    #[serde(default)]
    pub behavior: String,
    #[serde(rename = "updatedInput", default)]
    pub updated_input: Option<Value>,
    #[serde(default)]
    pub message: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct UserMessage {
    #[serde(default)]
    pub content: UserContent,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub(crate) enum UserContent {
    Text(String),
    Blocks(Vec<UserBlock>),
}

impl Default for UserContent {
    fn default() -> Self {
        Self::Blocks(Vec::new())
    }
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum UserBlock {
    Text {
        #[serde(default)]
        text: String,
    },
    Image {
        source: ImageSource,
    },
    #[serde(other)]
    Other,
}

#[derive(Debug, Deserialize)]
pub(crate) struct ImageSource {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub data: String,
    #[serde(default)]
    pub media_type: String,
}

// ---- out

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Out {
    StreamEvent(StreamEventOut),
    Assistant(AssistantOut),
    User(UserOut),
    System(SystemOut),
    ControlRequest(ControlRequestOut),
    ControlResponse(ControlResponseOut),
    Result(TurnResult),
}

#[derive(Debug, Serialize)]
pub(crate) struct StreamEventOut {
    pub event: StreamEvent,
    pub parent_tool_use_id: Option<String>,
    pub session_id: String,
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum StreamEvent {
    MessageStart { message: MessageHead },
    ContentBlockStart { index: usize, content_block: Block },
    ContentBlockDelta { index: usize, delta: Delta },
    ContentBlockStop { index: usize },
}

#[derive(Debug, Serialize, PartialEq)]
pub(crate) struct MessageHead {
    pub id: String,
    pub model: String,
    pub role: &'static str,
    pub content: [Block; 0],
}

#[derive(Debug, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Delta {
    TextDelta { text: String },
    ThinkingDelta { thinking: String },
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Block {
    Text {
        text: String,
    },
    Thinking {
        thinking: String,
        signature: String,
    },
    ToolUse {
        id: Option<String>,
        name: String,
        input: Value,
    },
    ToolResult {
        tool_use_id: Option<String>,
        content: String,
        is_error: bool,
    },
}

#[derive(Debug, Serialize)]
pub(crate) struct AssistantOut {
    pub parent_tool_use_id: Option<String>,
    pub session_id: String,
    pub message: AssistantMessage,
}

#[derive(Debug, Serialize)]
pub(crate) struct AssistantMessage {
    pub id: String,
    pub model: String,
    pub role: &'static str,
    pub content: Vec<Block>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stop_reason: Option<Option<&'static str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
}

#[derive(Clone, Copy, Debug, Default, Serialize, PartialEq, Eq)]
pub(crate) struct Usage {
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_input_tokens: i64,
    pub cache_creation_input_tokens: i64,
}

#[derive(Debug, Serialize)]
pub(crate) struct UserOut {
    pub parent_tool_use_id: Option<String>,
    pub session_id: String,
    pub message: ToolResultMessage,
}

#[derive(Debug, Serialize)]
pub(crate) struct ToolResultMessage {
    pub role: &'static str,
    pub content: Vec<Block>,
}

#[derive(Debug, Serialize)]
pub(crate) struct SystemOut {
    pub session_id: String,
    #[serde(flatten)]
    pub kind: System,
}

#[derive(Debug, Serialize)]
#[serde(tag = "subtype", rename_all = "snake_case")]
pub(crate) enum System {
    Init {
        cwd: String,
        model: String,
        tools: Vec<&'static str>,
        #[serde(rename = "permissionMode")]
        permission_mode: String,
    },
    BaudeContext {
        usage: ContextUsage,
    },
    CompactBoundary,
    Status {
        status: Option<String>,
        #[serde(rename = "permissionMode")]
        permission_mode: String,
    },
    BaudePiSession {
        header: Value,
        from: Value,
        entries: Value,
    },
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub(crate) struct ContextUsage {
    pub categories: [(); 0],
    #[serde(rename = "totalTokens")]
    pub total_tokens: i64,
    #[serde(rename = "maxTokens")]
    pub max_tokens: i64,
    pub percentage: f64,
}

impl ContextUsage {
    pub(crate) fn of(used: i64, size: i64) -> Self {
        Self {
            categories: [],
            total_tokens: used,
            max_tokens: size,
            percentage: if size > 0 {
                used as f64 * 100.0 / size as f64
            } else {
                0.0
            },
        }
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct ControlRequestOut {
    pub request_id: String,
    pub request: CanUseTool,
}

#[derive(Debug, Serialize)]
pub(crate) struct CanUseTool {
    pub subtype: &'static str,
    pub tool_name: String,
    pub input: Value,
    pub tool_use_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct ControlResponseOut {
    pub response: ControlResponseBody,
}

#[derive(Debug, Serialize)]
pub(crate) struct ControlResponseBody {
    pub subtype: &'static str,
    pub request_id: String,
    pub response: Answer,
}

/// What a control request is answered with.
#[derive(Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum Answer {
    Initialize {
        commands: [(); 0],
        current_permission_mode: String,
        models: Vec<ModelInfo>,
    },
    Usage(ContextUsage),
    Settings {
        applied: Applied,
    },
    Rewound {
        rewound: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
    Empty {},
}

#[derive(Debug, Serialize)]
pub(crate) struct ModelInfo {
    pub value: String,
    #[serde(rename = "resolvedModel")]
    pub resolved_model: String,
    #[serde(rename = "displayName")]
    pub display_name: String,
}

#[derive(Debug, Serialize)]
pub(crate) struct Applied {
    pub model: String,
    pub effort: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct TurnResult {
    pub subtype: &'static str,
    pub is_error: bool,
    pub session_id: String,
    pub result: String,
    pub num_turns: u64,
    pub duration_ms: u64,
    pub total_cost_usd: u8,
    pub usage: Usage,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_what_baude_sends() {
        let m: Incoming =
            serde_json::from_value(json!({"type": "control_request", "request_id": "r1",
            "request": {"subtype": "apply_flag_settings", "settings": {"effortLevel": null}}}))
            .unwrap();
        assert!(matches!(
            m,
            Incoming::ControlRequest {
                request: ControlRequest::ApplyFlagSettings {
                    settings: FlagSettings {
                        effort_level: Some(None)
                    }
                },
                ..
            }
        ));
        let m: Incoming =
            serde_json::from_value(json!({"type": "control_request", "request_id": "r2",
            "request": {"subtype": "apply_flag_settings", "settings": {}}}))
            .unwrap();
        assert!(matches!(
            m,
            Incoming::ControlRequest {
                request: ControlRequest::ApplyFlagSettings {
                    settings: FlagSettings { effort_level: None }
                },
                ..
            }
        ));
        let m: Incoming =
            serde_json::from_value(json!({"type": "control_request", "request_id": "r3",
            "request": {"subtype": "mcp_status"}}))
            .unwrap();
        assert!(matches!(
            m,
            Incoming::ControlRequest {
                request: ControlRequest::Other,
                ..
            }
        ));
        let m: Incoming = serde_json::from_value(json!({"type": "user", "uuid": "u1", "message": {"role": "user",
            "content": [{"type": "text", "text": "hi"}, {"type": "image", "source": {"type": "base64",
            "media_type": "image/png", "data": "AAA"}}, {"type": "document"}]}}))
        .unwrap();
        let Incoming::User { message, uuid } = m else {
            panic!()
        };
        assert_eq!(uuid.as_deref(), Some("u1"));
        let UserContent::Blocks(b) = message.content else {
            panic!()
        };
        assert_eq!(b.len(), 3);
        let m: Incoming = serde_json::from_value(json!({"type": "keep_alive"})).unwrap();
        assert!(matches!(m, Incoming::Other));
    }

    #[test]
    fn says_what_baude_reads() {
        let o = Out::System(SystemOut {
            session_id: "s".into(),
            kind: System::BaudeContext {
                usage: ContextUsage::of(8192, 32768),
            },
        });
        assert_eq!(
            serde_json::to_value(&o).unwrap(),
            json!({"type": "system", "session_id": "s", "subtype": "baude_context",
                   "usage": {"categories": [], "totalTokens": 8192, "maxTokens": 32768, "percentage": 25.0}})
        );
        let o = Out::ControlResponse(ControlResponseOut {
            response: ControlResponseBody {
                subtype: "success",
                request_id: "r".into(),
                response: Answer::Empty {},
            },
        });
        assert_eq!(
            serde_json::to_value(&o).unwrap(),
            json!({"type": "control_response", "response": {"subtype": "success", "request_id": "r", "response": {}}})
        );
        let o = Out::StreamEvent(StreamEventOut {
            event: StreamEvent::ContentBlockDelta {
                index: 1,
                delta: Delta::ThinkingDelta {
                    thinking: "h".into(),
                },
            },
            parent_tool_use_id: None,
            session_id: "s".into(),
        });
        assert_eq!(
            serde_json::to_value(&o).unwrap(),
            json!({"type": "stream_event", "parent_tool_use_id": null, "session_id": "s", "event": {
                "type": "content_block_delta", "index": 1, "delta": {"type": "thinking_delta", "thinking": "h"}}})
        );
        let o = Out::Assistant(AssistantOut {
            parent_tool_use_id: None,
            session_id: "s".into(),
            message: AssistantMessage {
                id: "msg_1".into(),
                model: "m".into(),
                role: "assistant",
                content: vec![Block::ToolUse {
                    id: Some("t".into()),
                    name: "Bash".into(),
                    input: json!({"command": "ls"}),
                }],
                stop_reason: Some(Some("tool_use")),
                usage: Some(Usage {
                    input_tokens: 3,
                    ..Default::default()
                }),
            },
        });
        let v = serde_json::to_value(&o).unwrap();
        assert_eq!(
            v["message"]["content"][0],
            json!({"type": "tool_use", "id": "t", "name": "Bash", "input": {"command": "ls"}})
        );
        assert_eq!(v["message"]["stop_reason"], "tool_use");
        assert_eq!(v["message"]["usage"]["cache_creation_input_tokens"], 0);
    }
}
