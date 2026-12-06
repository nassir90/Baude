//! Shared desktop actions and projections for the chat shell.

use std::{collections::{BTreeMap, BTreeSet}};

use baude_wire::types::{Accepted, Attach, Attached, Input, Session, Start, Started, TranscriptReply, Transcript as TranscriptRequest};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    connection::{Client, Error},
    state::{AppState, HostItem, Transcript, ViewState},
};

#[derive(Clone, Default)]
pub struct ChatOptions {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub mode: Option<String>,
    pub fast: bool,
}

impl Client {
    pub async fn start_chat(&self, cwd: Option<&str>, options: &ChatOptions) -> Result<Session, Error> {
        let mut request = json!({"op":"start","prompt":"","draft":true});
        let fields = request.as_object_mut().unwrap();
        for (key, value) in [
            ("cwd", cwd), ("model", options.model.as_deref()), ("mode", options.mode.as_deref()),
            ("effort", options.effort.as_deref()),
        ] {
            if let Some(value) = value {
                fields.insert(key.into(), json!(value));
            }
        }
        if options.fast {
            fields.insert("fast".into(), json!(true));
        }
        let reply: Started = self.call(&serde_json::from_value::<Start>(request)?).await?;
        reply.session.ok_or_else(|| Error::Protocol("host started no session".into()))
    }

    pub async fn attach_chat(&self, session: &str) -> Result<(), Error> {
        let _: Attached = self.call(&serde_json::from_value::<Attach>(
            json!({"op":"attach","session":session,"live":true,"answers":false}),
        )?).await?;
        self.read_chat(session).await
    }

    pub async fn detach_chat(&self, session: &str) -> Result<(), Error> {
        self.notify(json!({"op":"detach","session":session})).await
    }

    pub async fn read_chat(&self, session: &str) -> Result<(), Error> {
        let mut offset = 0;
        loop {
            let frame: TranscriptReply = self.call(&serde_json::from_value::<TranscriptRequest>(
                json!({"op":"transcript","session":session,"offset":offset,"limit":1048576}),
            )?).await?;
            match (frame.next, frame.size) {
                (Some(next), Some(size)) if next < size && next > offset => offset = next,
                _ => return Ok(()),
            }
        }
    }

    pub async fn send_chat(&self, session: &str, content: &str) -> Result<(), Error> {
        let _: Accepted = self.call(&serde_json::from_value::<Input>(json!({
            "op":"input", "session":session, "msg":{
                "type":"user", "uuid":Uuid::new_v4().to_string(),
                "message":{"role":"user","content":content}
            }
        }))?).await?;
        Ok(())
    }

    pub async fn control_chat(&self, session: &str, setting: ChatSetting) -> Result<(), Error> {
        let request = match setting {
            ChatSetting::Model(model) => json!({"subtype":"set_model", "model":model}),
            ChatSetting::Mode(mode) => json!({"subtype":"set_permission_mode", "mode":mode}),
            ChatSetting::Effort(level) => json!({"subtype":"apply_flag_settings", "settings":{"effortLevel":level}}),
            ChatSetting::Fast(fast) => json!({"subtype":"apply_flag_settings", "settings":{"fastMode":fast}}),
            ChatSetting::Interrupt => json!({"subtype":"interrupt"}),
        };
        let id = Uuid::new_v4().to_string();
        let _: Accepted = self.call(&serde_json::from_value::<Input>(json!({
            "op":"input", "session":session,
            "msg":{"type":"control_request", "request_id":id, "request":request}
        }))?).await?;
        Ok(())
    }
}

#[derive(Clone)]
pub enum ChatSetting {
    Model(String),
    Mode(String),
    Effort(String),
    Fast(bool),
    Interrupt,
}

impl ChatOptions {
    pub fn apply(&mut self, setting: ChatSetting) {
        match setting {
            ChatSetting::Model(value) => { self.model = Some(value); self.effort = None; self.fast = false; }
            ChatSetting::Mode(value) => self.mode = Some(value),
            ChatSetting::Effort(value) => self.effort = Some(value),
            ChatSetting::Fast(value) => self.fast = value,
            ChatSetting::Interrupt => {}
        }
    }
}

pub fn folder_leaf(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().filter(|part| !part.is_empty()).unwrap_or(path)
}

pub fn chat_title(chat: &Session) -> &str {
    chat.bot.as_ref().and_then(Option::as_ref).map(|bot| bot.name.as_str())
        .or(chat.title.as_ref().and_then(|value| value.as_deref())).filter(|title| !title.is_empty()).unwrap_or("New session")
}

pub struct SidebarGroup<'a> {
    pub key: String,
    pub name: &'a str,
    pub host: &'a str,
    pub bots: bool,
    pub chats: Vec<(HostItem, &'a Session)>,
}

pub fn sidebar_groups<'a>(app: &'a AppState, view: &ViewState) -> Vec<SidebarGroup<'a>> {
    let words: Vec<_> = view.sidebar_query.split_whitespace().map(str::to_lowercase).collect();
    let mut groups = Vec::<SidebarGroup>::new();
    let mut index = BTreeMap::new();
    for (host, state) in &app.hosts {
        if !view.sidebar_hosts.is_empty() && !view.sidebar_hosts.contains(host) {
            continue;
        }
        let label = state.info.as_ref().and_then(|info| info.name.as_deref()).unwrap_or(host);
        for chat in &state.chats {
            if chat.archived == Some(true) || chat.draft == Some(true) {
                continue;
            }
            let folder = chat.cwd.as_ref().and_then(|value| value.as_deref()).unwrap_or("~");
            let group = chat.group.as_ref().and_then(|value| value.as_deref())
                .or_else(|| state.info.as_ref().and_then(|info| info.group.as_deref()));
            if !view.sidebar_groups.is_empty() && !group.is_some_and(|group| view.sidebar_groups.contains(group)) {
                continue;
            }
            let haystack = format!("{} {folder} {label}", chat_title(chat)).to_lowercase();
            if !words.iter().all(|word| haystack.contains(word)) {
                continue;
            }
            let bots = chat.bot.as_ref().is_some_and(Option::is_some);
            let key = format!("{host}:{}:{folder}", if bots { "bots" } else { "folder" });
            let index = *index.entry(key.clone()).or_insert_with(|| {
                let index = groups.len();
                groups.push(SidebarGroup { key, name: if bots { "Bots" } else { folder_leaf(folder) }, host: label, bots, chats: Vec::new() });
                index
            });
            groups[index].chats.push((HostItem { host: host.clone(), id: chat.id.clone() }, chat));
        }
    }
    groups.sort_by_key(|group| !group.bots);
    groups
}

pub fn pick_filter(set: &mut BTreeSet<String>, key: String, additive: bool) {
    let remove = set.contains(&key) && (additive || set.len() == 1);
    if !additive {
        set.clear();
    }
    if remove {
        set.remove(&key);
    } else {
        set.insert(key);
    }
}

#[derive(Clone)]
pub struct ModelChoice {
    pub value: String,
    pub label: String,
    pub efforts: Vec<String>,
    pub default_effort: Option<String>,
    pub fast: bool,
}

pub fn model_choices(app: &AppState, preferred: Option<&str>) -> (Option<String>, Vec<ModelChoice>) {
    let mut default = None;
    let mut models = Vec::new();
    let mut seen = BTreeSet::new();
    let hosts = preferred.and_then(|id| app.hosts.get(id)).into_iter()
        .chain(app.hosts.iter().filter(|(id, _)| Some(id.as_str()) != preferred).map(|(_, host)| host));
    for host in hosts {
        let Some(info) = &host.info else { continue };
        let catalog = info.models.iter().flatten().cloned().map(|model| json!(model));
        let initialized = info.init.as_ref().and_then(Option::as_ref)
            .and_then(|init| init.get("models")).and_then(Value::as_array).into_iter().flatten().cloned();
        let providers = info.providers.iter().flatten().flat_map(|p| p.models.iter().flatten()).map(|model| json!(model));
        for model in initialized.chain(catalog).chain(providers) {
            let Some(value) = model["value"].as_str() else { continue };
            if value == "default" {
                default = default.or_else(|| model["resolvedModel"].as_str().map(str::to_owned));
                continue;
            }
            if !seen.insert(value.to_lowercase()) { continue; }
            models.push(ModelChoice {
                value: value.to_owned(),
                label: model["displayName"].as_str().unwrap_or(value).to_owned(),
                efforts: model["supportedEffortLevels"].as_array().into_iter()
                    .flatten().filter_map(Value::as_str).map(str::to_owned).collect(),
                default_effort: model["defaultEffort"].as_str().map(str::to_owned),
                fast: model["supportsFastMode"].as_bool().unwrap_or(false),
            });
        }
    }
    (default, models)
}

pub fn permission_modes(model: Option<&str>) -> &'static [(&'static str, &'static str)] {
    let model = model.unwrap_or_default();
    const MANUAL: (&str, &str) = ("default", "Manual");
    const EDITS: (&str, &str) = ("acceptEdits", "Accept edits");
    const PLAN: (&str, &str) = ("plan", "Plan");
    const AUTO: (&str, &str) = ("auto", "Auto");
    const BYPASS: (&str, &str) = ("bypassPermissions", "Bypass permissions");
    if model.starts_with("codex/") || model.contains("-codex") {
        &[MANUAL, AUTO, BYPASS]
    } else if model.starts_with("antigravity/") {
        &[MANUAL, EDITS, PLAN, AUTO, BYPASS]
    } else {
        &[MANUAL, EDITS, PLAN, AUTO, ("dontAsk", "Don’t ask"), BYPASS]
    }
}

pub fn effort_label(effort: &str) -> &str {
    match effort {
        "off" => "No thinking",
        "low" => "Low effort",
        "medium" => "Medium effort",
        "high" => "High effort",
        "xhigh" => "Extra-high effort",
        "max" => "Max effort",
        other => other,
    }
}

#[derive(Clone)]
pub enum ChatBlock {
    User(String),
    Reply(String),
    Thinking(String),
    Tool(ToolCall),
}

#[derive(Clone)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub description: String,
    pub input: String,
    pub output: Option<String>,
    pub failed: bool,
}

#[derive(Default)]
pub struct ChatHistory {
    pub blocks: Vec<ChatBlock>,
    pub cost: Option<f64>,
}

impl ChatHistory {
    pub fn read(transcript: &Transcript) -> Self {
        let mut history = Self::default();
        let mut seen = BTreeSet::new();
        let mut tools = BTreeMap::new();
        let mut stream = None;
        let rows = transcript.chunks.values().flat_map(|chunk| chunk.bytes.split(|byte| *byte == b'\n'))
            .filter_map(|line| serde_json::from_slice::<Value>(line).ok()).map(std::borrow::Cow::Owned)
            .chain(transcript.live.iter().map(std::borrow::Cow::Borrowed));
        for row in rows {
            if row["type"] == "stream_event" {
                let event = &row["event"];
                match event["type"].as_str() {
                    Some("message_start") => stream = Some(String::new()),
                    Some("content_block_delta") => {
                        if let (Some(text), Some(delta)) = (&mut stream, event["delta"]["text"].as_str()) {
                            text.push_str(delta);
                        }
                    }
                    Some("message_stop") => stream = None,
                    _ => {}
                }
                continue;
            }
            if row["isSidechain"] == true || row["parent_tool_use_id"].is_string() {
                continue;
            }
            if row["uuid"].as_str().is_some_and(|id| !seen.insert(id.to_owned())) {
                continue;
            }
            let role = row["type"].as_str().unwrap_or_default();
            if role == "result" {
                history.cost = row["total_cost_usd"].as_f64().or(history.cost);
            }
            if !matches!(role, "assistant" | "user") {
                continue;
            }
            if role == "assistant" {
                stream = None;
            }
            let content = &row["message"]["content"];
            if let Some(text) = content.as_str().filter(|text| !text.is_empty()) {
                history.blocks.push(if role == "user" { ChatBlock::User(text.into()) } else { ChatBlock::Reply(text.into()) });
            }
            for block in content.as_array().into_iter().flatten() {
                match (role, block["type"].as_str()) {
                    (role, Some("text")) => {
                        if let Some(text) = block["text"].as_str().filter(|text| !text.is_empty()) {
                            history.blocks.push(if role == "user" { ChatBlock::User(text.into()) } else { ChatBlock::Reply(text.into()) });
                        }
                    }
                    ("assistant", Some("thinking")) => {
                        if let Some(text) = block["thinking"].as_str().filter(|text| !text.is_empty()) {
                            history.blocks.push(ChatBlock::Thinking(text.into()));
                        }
                    }
                    ("assistant", Some("tool_use")) => {
                        let id = block["id"].as_str().unwrap_or_default();
                        let name = block["name"].as_str().unwrap_or("Tool");
                        let input = &block["input"];
                        let description = ["description", "file_path", "pattern", "query"]
                            .iter().find_map(|key| input[key].as_str()).unwrap_or_default();
                        let input = input["command"].as_str().map(str::to_owned)
                            .unwrap_or_else(|| serde_json::to_string_pretty(input).unwrap_or_default());
                        tools.insert(id.to_owned(), history.blocks.len());
                        history.blocks.push(ChatBlock::Tool(ToolCall {
                            id: id.into(), name: name.into(), description: description.into(), input,
                            output: None, failed: false,
                        }));
                    }
                    ("user", Some("tool_result")) => {
                        if let Some(index) = block["tool_use_id"].as_str().and_then(|id| tools.get(id))
                            && let ChatBlock::Tool(tool) = &mut history.blocks[*index]
                        {
                            let content = &block["content"];
                            tool.output = Some(content.as_str().map(str::to_owned).unwrap_or_else(|| {
                                content.as_array().into_iter().flatten().filter_map(|part| part["text"].as_str())
                                    .collect::<Vec<_>>().join("\n")
                            }));
                            tool.failed = block["is_error"] == true;
                        }
                    }
                    _ => {}
                }
            }
        }
        if let Some(text) = stream.filter(|text| !text.is_empty()) {
            history.blocks.push(ChatBlock::Reply(text));
        }
        history
    }
}
