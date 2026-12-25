//! pi's RPC (pi --mode rpc: a JSON record a line each way), and the files pi-claude gives pi (its models.json,
//! settings.json, mcp.json). pi's own records (messages, tool arguments, session entries) are only read as far as
//! pi-claude needs; the rest passes through as JSON.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

// ---- to pi

/// A command, with the id its response comes back with (None: one whose response isn't waited for).
#[derive(Debug, Serialize)]
pub(crate) struct Sent<'a> {
    #[serde(flatten)]
    pub command: &'a Command,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Command {
    Prompt {
        message: String,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        images: Vec<Image>,
        #[serde(rename = "streamingBehavior", skip_serializing_if = "Option::is_none")]
        streaming_behavior: Option<&'static str>,
    },
    ClearQueue,
    GetMessages,
    GetSessionStats,
    SetThinkingLevel {
        level: &'static str,
    },
    Abort,
    /// An answer to an extension's dialog (ask.ts's input): its own id, the dialog's.
    ExtensionUiResponse {
        id: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        value: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        cancelled: Option<bool>,
    },
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub(crate) struct Image {
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub data: String,
    #[serde(rename = "mimeType")]
    pub mime_type: String,
}

/// What ask.ts is answered with (the input dialog's value, as JSON).
#[derive(Debug, Serialize)]
#[serde(tag = "behavior", rename_all = "snake_case")]
pub(crate) enum Verdict {
    Allow {
        #[serde(skip_serializing_if = "Option::is_none")]
        input: Option<Value>,
    },
    Deny {
        message: String,
    },
}

/// revert.ts's /baude-uuid and /baude-rewind arguments.
#[derive(Debug, Serialize)]
pub(crate) struct UuidOf<'a> {
    pub uuid: &'a str,
    pub text: &'a str,
}

#[derive(Debug, Serialize)]
pub(crate) struct RewindTo<'a> {
    pub uuid: Option<&'a str>,
    pub index: Option<i64>,
    pub count: Option<i64>,
}

// ---- from pi

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum Record {
    Response {
        #[serde(default)]
        id: Option<String>,
        #[serde(default)]
        success: bool,
        #[serde(default)]
        error: Option<String>,
        #[serde(default)]
        data: Option<Value>,
    },
    MessageStart {
        #[serde(default)]
        message: Message,
    },
    MessageUpdate {
        #[serde(rename = "assistantMessageEvent", default)]
        event: Option<StreamPart>,
    },
    MessageEnd {
        #[serde(default)]
        message: Message,
    },
    ToolExecutionEnd {
        #[serde(rename = "toolCallId", default)]
        tool_call_id: Option<String>,
        #[serde(default)]
        result: Option<ToolResult>,
        #[serde(rename = "isError", default)]
        is_error: bool,
    },
    ExtensionUiRequest(Dialog),
    CompactionStart,
    CompactionEnd {
        #[serde(default)]
        result: Option<Compacted>,
    },
    AgentSettled,
    #[serde(other)]
    Other,
}

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum StreamPart {
    TextStart {
        #[serde(rename = "contentIndex", default)]
        index: usize,
    },
    TextDelta {
        #[serde(rename = "contentIndex", default)]
        index: usize,
        #[serde(default)]
        delta: String,
    },
    TextEnd {
        #[serde(rename = "contentIndex", default)]
        index: usize,
    },
    ThinkingStart {
        #[serde(rename = "contentIndex", default)]
        index: usize,
    },
    ThinkingDelta {
        #[serde(rename = "contentIndex", default)]
        index: usize,
        #[serde(default)]
        delta: String,
    },
    ThinkingEnd {
        #[serde(rename = "contentIndex", default)]
        index: usize,
    },
    #[serde(other)]
    Other,
}

#[derive(Debug, Default, Deserialize)]
pub(crate) struct ToolResult {
    #[serde(default)]
    pub content: Vec<Part>,
}

#[derive(Debug, Deserialize)]
pub(crate) struct Compacted {
    #[serde(rename = "estimatedTokensAfter", default)]
    pub estimated_tokens_after: Option<i64>,
}

/// An extension's dialog: ask.ts's input (a can_use_tool question in its title), revert.ts's and session.ts's
/// notices (JSON in their message), or another's (cancelled).
#[derive(Debug, Deserialize)]
pub(crate) struct Dialog {
    #[serde(default)]
    pub method: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
}

/// ask.ts's question.
#[derive(Debug, Deserialize)]
pub(crate) struct Ask {
    pub baude: String,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub tool: String,
    /// (any JSON: pi's own, a tool's arguments as it gave them)
    #[serde(default)]
    pub input: Value,
}

/// revert.ts's and session.ts's notices.
#[derive(Debug, Deserialize)]
#[serde(tag = "baude", rename_all = "snake_case")]
pub(crate) enum Notice {
    Rewound {
        #[serde(default)]
        uuid: Option<String>,
        #[serde(default)]
        ok: bool,
        #[serde(default)]
        why: Option<String>,
    },
    /// (its fields are read by themselves, as PiNotice: a tagged enum would write pi's numbers another way)
    PiSession,
}

/// A message of pi's session, as far as pi-claude reads it (counting, and an assistant's reply).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Message {
    pub role: String,
    pub content: Content,
    pub usage: Option<PiUsage>,
    #[serde(rename = "stopReason")]
    pub stop_reason: Option<String>,
    #[serde(rename = "errorMessage")]
    pub error_message: Option<String>,
    /// (any JSON: pi's own, a tool's arguments as it gave them)
    #[serde(rename = "toolsAdded")]
    pub tools_added: Option<Value>,
    pub sections: Option<BTreeMap<String, Option<String>>>,
    pub command: Option<String>,
    pub output: Option<String>,
    pub summary: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub(crate) enum Content {
    Text(String),
    Parts(Vec<Part>),
    None(()),
}

impl Default for Content {
    fn default() -> Self {
        Self::None(())
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Part {
    #[serde(rename = "type")]
    pub kind: String,
    pub text: Option<String>,
    pub thinking: Option<String>,
    pub id: Option<String>,
    pub name: Option<String>,
    /// (any JSON: pi's own, a tool's arguments as it gave them)
    pub arguments: Option<Value>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub(crate) struct PiUsage {
    pub input: i64,
    pub output: i64,
    #[serde(rename = "cacheRead")]
    pub cache_read: i64,
    #[serde(rename = "cacheWrite")]
    pub cache_write: i64,
    #[serde(rename = "totalTokens")]
    pub total_tokens: Option<i64>,
}

/// get_messages' data.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct Messages {
    pub messages: Vec<Message>,
}

/// get_session_stats' data.
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct SessionStats {
    #[serde(rename = "contextUsage")]
    pub context_usage: Option<PiContextUsage>,
}

#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct PiContextUsage {
    pub tokens: Option<i64>,
    #[serde(rename = "contextWindow")]
    pub context_window: Option<i64>,
}

// ---- pi's files

/// pi's models.json: the one provider the model's served by.
#[derive(Debug, Serialize)]
pub(crate) struct ModelsFile {
    pub providers: BTreeMap<String, Provider>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Provider {
    pub base_url: String,
    pub api: &'static str,
    pub api_key: String,
    pub compat: ProviderCompat,
    pub models: Vec<PiModel>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProviderCompat {
    pub supports_developer_role: bool,
    pub supports_reasoning_effort: bool,
    pub supports_store: bool,
    pub max_tokens_field: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_format: Option<&'static str>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PiModel {
    pub id: String,
    pub name: String,
    pub input: Vec<String>,
    pub context_window: i64,
    pub max_tokens: i64,
    pub cost: Cost,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub compat: Option<ModelCompat>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thinking_level_map: Option<BTreeMap<&'static str, &'static str>>,
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Cost {
    pub input: u8,
    pub output: u8,
    pub cache_read: u8,
    pub cache_write: u8,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ModelCompat {
    pub thinking_format: &'static str,
    pub thinking_token_budget_field: &'static str,
}

/// pi's settings.json, for a small window.
#[derive(Debug, Serialize)]
pub(crate) struct SettingsFile {
    pub compaction: Compaction,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Compaction {
    pub reserve_tokens: i64,
    pub keep_recent_tokens: i64,
}

/// --mcp-config's servers, and pi's mcp.json of them.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct McpConfig {
    #[serde(rename = "mcpServers", default)]
    pub servers: BTreeMap<String, McpServer>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub(crate) struct McpServer {
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<BTreeMap<String, String>>,
}

#[derive(Debug, Serialize)]
pub(crate) struct McpFile {
    #[serde(rename = "mcpServers")]
    pub servers: BTreeMap<String, PiMcpServer>,
}

#[derive(Debug, Serialize)]
pub(crate) struct PiMcpServer {
    #[serde(flatten)]
    pub server: McpServer,
    pub exposure: &'static str,
    pub timeout: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agentmsg::out::{Out, System};
    use serde_json::json;

    #[test]
    fn reads_pis_records() {
        let r: Record =
            serde_json::from_value(json!({"type": "message_update", "assistantMessageEvent": {
            "type": "text_delta", "contentIndex": 2, "delta": "hi"}}))
            .unwrap();
        assert!(matches!(
            r,
            Record::MessageUpdate {
                event: Some(StreamPart::TextDelta { index: 2, .. })
            }
        ));
        let r: Record = serde_json::from_value(json!({"type": "message_end", "message": {"role": "assistant",
            "content": [{"type": "toolCall", "id": "c", "name": "bash", "arguments": {"command": "ls"}}],
            "usage": {"input": 5, "output": 2, "totalTokens": 7}, "stopReason": "toolUse"}})).unwrap();
        let Record::MessageEnd { message } = r else {
            panic!()
        };
        assert_eq!(message.usage.unwrap().total_tokens, Some(7));
        let r: Record = serde_json::from_value(
            json!({"type": "extension_ui_request", "id": "d1", "method": "input",
            "title": "{}"}),
        )
        .unwrap();
        assert!(matches!(r, Record::ExtensionUiRequest(Dialog { ref id, .. }) if id == "d1"));
        let r: Record =
            serde_json::from_value(json!({"type": "turn_start", "whatever": 1})).unwrap();
        assert!(matches!(r, Record::Other));
        let m: Message =
            serde_json::from_value(json!({"role": "user", "content": "plain"})).unwrap();
        assert!(matches!(m.content, Content::Text(_)));
        let m: Message =
            serde_json::from_value(json!({"role": "toolResult", "content": null})).unwrap();
        assert!(matches!(m.content, Content::None(())));
    }

    #[test]
    fn says_pis_commands() {
        let c = Command::Prompt {
            message: "hi".into(),
            images: vec![],
            streaming_behavior: Some("steer"),
        };
        assert_eq!(
            serde_json::to_value(Sent {
                command: &c,
                id: Some("b1".into())
            })
            .unwrap(),
            json!({"type": "prompt", "message": "hi", "streamingBehavior": "steer", "id": "b1"})
        );
        let c = Command::ExtensionUiResponse {
            id: "d1".into(),
            value: None,
            cancelled: Some(true),
        };
        assert_eq!(
            serde_json::to_value(Sent {
                command: &c,
                id: None
            })
            .unwrap(),
            json!({"type": "extension_ui_response", "id": "d1", "cancelled": true})
        );
        assert_eq!(
            serde_json::to_value(Verdict::Deny {
                message: "no".into()
            })
            .unwrap(),
            json!({"behavior": "deny", "message": "no"})
        );
        let n: Notice =
            serde_json::from_str(r#"{"baude": "rewound", "uuid": "u", "ok": true}"#).unwrap();
        assert!(matches!(n, Notice::Rewound { ok: true, .. }));
    }

    /// What pi's added to its session goes on as pi wrote it, its numbers too.
    #[test]
    fn a_session_notice_goes_on_as_pi_wrote_it() {
        let grown = r#""header":{"type":"session","id":"s1","timestamp":"t","version":3},"from":2,"entries":[{"type":"message","n":1.50}]"#;
        let notice = format!(r#"{{"baude":"pi_session",{grown}}}"#);
        assert!(matches!(serde_json::from_str(&notice), Ok(Notice::PiSession)));
        let said = Out::System(System::BaudePiSession(crate::given::parse(notice.as_bytes()).unwrap()));
        assert_eq!(
            serde_json::to_string(&said).unwrap(),
            format!(r#"{{"type":"system","subtype":"baude_pi_session",{grown}}}"#)
        );
        assert_eq!(
            serde_json::to_string(&Out::System(System::UnreadPiSession {})).unwrap(),
            r#"{"type":"system","subtype":"baude_pi_session"}"#
        );
    }
}
