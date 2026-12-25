//! What Baude sends a chat's agent on its stdin (claude -p --input-format stream-json): control requests, the
//! answers to its permission asks, a user's messages. pi-claude reads it as claude would.

use serde::{Deserialize, Serialize};
use serde_json::Value;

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
    /// The call's input, as Baude allows it (the tool's own: any JSON).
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

// ---- as the host writes it

/// What the host itself says to a chat's agent (its answers to it: out.rs's Out::answer).
#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum ToAgent {
    ControlRequest { request_id: String, request: Wanted },
    User {
        uuid: String,
        message: UserSays,
    },
}

#[derive(Debug, Serialize)]
#[serde(tag = "subtype", rename_all = "snake_case")]
pub(crate) enum Wanted {
    RenameSession { title: String },
    GetContextUsage,
    Interrupt,
}

/// A user's message.
#[derive(Debug, Serialize)]
pub(crate) struct UserSays {
    role: &'static str,
    // (a text, or Claude Code's own content blocks, any JSON, as they were given)
    content: Value,
}

impl ToAgent {
    pub(crate) fn user(uuid: String, content: impl Into<Value>) -> Self {
        Self::User { uuid, message: UserSays { role: "user", content: content.into() } }
    }

    /// (as JSON: what the connection to an agent takes)
    pub(crate) fn line(&self) -> Value {
        serde_json::to_value(self).expect("a request of the host's encodes")
    }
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
}
