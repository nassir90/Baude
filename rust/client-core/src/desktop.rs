//! Shared desktop actions and projections for the chat shell.

use std::collections::{BTreeMap, BTreeSet};

use baude_wire::types::{
    Accepted, Attach, Attached, Input, Session, Start, Started, Transcript as TranscriptRequest,
    TranscriptReply,
};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    connection::{Client, Error},
    copy,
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
    pub async fn start_chat(
        &self,
        cwd: Option<&str>,
        options: &ChatOptions,
    ) -> Result<Session, Error> {
        let mut request = json!({"op":"start","prompt":"","draft":true});
        let fields = request.as_object_mut().unwrap();
        for (key, value) in [
            ("cwd", cwd),
            ("model", options.model.as_deref()),
            (
                "mode",
                Some(
                    options
                        .mode
                        .as_deref()
                        .unwrap_or(default_mode(options.model.as_deref())),
                ),
            ),
            ("effort", options.effort.as_deref()),
        ] {
            if let Some(value) = value {
                fields.insert(key.into(), json!(value));
            }
        }
        if options.fast {
            fields.insert("fast".into(), json!(true));
        }
        let reply: Started = self
            .call(&serde_json::from_value::<Start>(request)?)
            .await?;
        reply
            .session
            .ok_or_else(|| Error::Protocol("host started no session".into()))
    }

    pub async fn attach_chat(&self, session: &str) -> Result<(), Error> {
        let _: Attached = self
            .call(&serde_json::from_value::<Attach>(
                json!({"op":"attach","session":session,"live":true,"answers":false}),
            )?)
            .await?;
        self.read_chat(session).await
    }

    pub async fn detach_chat(&self, session: &str) -> Result<(), Error> {
        self.notify(json!({"op":"detach","session":session})).await
    }

    pub async fn read_chat(&self, session: &str) -> Result<(), Error> {
        let mut offset = 0;
        loop {
            let frame: TranscriptReply = self
                .call(&serde_json::from_value::<TranscriptRequest>(
                    json!({"op":"transcript","session":session,"offset":offset,"limit":1048576}),
                )?)
                .await?;
            match (frame.next, frame.size) {
                (Some(next), Some(size)) if next < size && next > offset => offset = next,
                _ => return Ok(()),
            }
        }
    }

    pub async fn send_chat(&self, session: &str, content: &str) -> Result<(), Error> {
        let _: Accepted = self
            .call(&serde_json::from_value::<Input>(json!({
                "op":"input", "session":session, "msg":{
                    "type":"user", "uuid":Uuid::new_v4().to_string(),
                    "message":{"role":"user","content":content}
                }
            }))?)
            .await?;
        Ok(())
    }

    pub async fn control_chat(&self, session: &str, setting: ChatSetting) -> Result<(), Error> {
        let request = match setting {
            ChatSetting::Model(model) => json!({"subtype":"set_model", "model":model}),
            ChatSetting::Mode(mode) => json!({"subtype":"set_permission_mode", "mode":mode}),
            ChatSetting::Effort(level) => {
                json!({"subtype":"apply_flag_settings", "settings":{"effortLevel":level}})
            }
            ChatSetting::Fast(fast) => {
                json!({"subtype":"apply_flag_settings", "settings":{"fastMode":fast}})
            }
            ChatSetting::Interrupt => json!({"subtype":"interrupt"}),
        };
        let id = Uuid::new_v4().to_string();
        let _: Accepted = self
            .call(&serde_json::from_value::<Input>(json!({
                "op":"input", "session":session,
                "msg":{"type":"control_request", "request_id":id, "request":request}
            }))?)
            .await?;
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
            ChatSetting::Model(value) => {
                self.model = Some(value);
                self.effort = None;
                self.fast = false;
            }
            ChatSetting::Mode(value) => self.mode = Some(value),
            ChatSetting::Effort(value) => self.effort = Some(value),
            ChatSetting::Fast(value) => self.fast = value,
            ChatSetting::Interrupt => {}
        }
    }
}

pub fn folder_leaf(path: &str) -> &str {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .filter(|part| !part.is_empty())
        .unwrap_or(path)
}

pub fn chat_title(chat: &Session) -> &str {
    chat.bot
        .as_ref()
        .and_then(Option::as_ref)
        .map(|bot| bot.name.as_str())
        .or(chat.title.as_ref().and_then(|value| value.as_deref()))
        .filter(|title| !title.is_empty())
        .unwrap_or("New session")
}

/// Claude Desktop's per-chat scratch folders, a Mac's and Linux's: one "No folder" group (sessionlist.SCRATCH_MARKS).
const SCRATCH_MARKS: [&str; 2] = [
    "/.config/Claude/scratch-workspaces/",
    "/Library/Application Support/Claude/scratch-workspaces/",
];

pub fn is_scratch(path: &str) -> bool {
    SCRATCH_MARKS.iter().any(|mark| path.contains(mark))
}

/// A folder as the sidebar says it: under the home folder with `~` (sessionlist.pretty_path).
pub fn pretty_path(path: &str, home: Option<&str>) -> String {
    match home.filter(|home| !home.is_empty()) {
        Some(home) if path == home => "~".into(),
        Some(home) => match path.strip_prefix(home).filter(|rest| rest.starts_with('/')) {
            Some(rest) => format!("~{rest}"),
            None => path.into(),
        },
        None => path.into(),
    }
}

/// A folder group's key and the name its header shows (sessionlist.session_group, short_group_label).
pub fn folder_group(cwd: Option<&str>, home: Option<&str>) -> (String, String) {
    match cwd.filter(|cwd| !cwd.is_empty()) {
        None => ("?".into(), copy::say("sidebar.unknown_folder", &[])),
        Some(cwd) if is_scratch(cwd) => {
            ("scratch".into(), copy::say("chats.no_folder_desktop", &[]))
        }
        Some(cwd) => {
            let pretty = pretty_path(cwd, home);
            let short = folder_leaf(&pretty).to_owned();
            (cwd.to_owned(), short)
        }
    }
}

/// When a chat was last written in, for ordering: newest first.
pub fn last_used(chat: &Session) -> f64 {
    let number = |value: &Option<Option<serde_json::Number>>| {
        value.clone().flatten().and_then(|n| n.as_f64())
    };
    number(&chat.said)
        .or_else(|| number(&chat.updated))
        .or_else(|| number(&chat.created))
        .unwrap_or(0.0)
}

#[derive(Clone, Debug)]
pub struct SidebarGroup {
    pub key: String,
    pub name: String,
    /// The folder a + in its header starts a chat in (none for Bots, scratch and unknown).
    pub folder: Option<String>,
    pub host: String,
    pub bots: bool,
    /// The folder the window works in.
    pub current: bool,
    pub chats: Vec<(HostItem, Session)>,
}

/// The sidebar's groups (sessionsidebar.groups, by folder): Bots first, then the window's folder, then each folder by
/// its latest chat; another host's folders as "folder on host". Only the hosts and groups picked; drafts, archived
/// chats and those a search leaves out aren't listed. here: the window's folder on its host.
pub fn sidebar_groups(
    app: &AppState,
    view: &ViewState,
    here: Option<&HostItem>,
    home: Option<&str>,
    disk: &[Session],
) -> Vec<SidebarGroup> {
    let words: Vec<_> = view
        .sidebar_query
        .split_whitespace()
        .map(str::to_lowercase)
        .collect();
    let mut chats = Vec::new();
    for (host, remote) in &app.hosts.remotes {
        if !view.sidebar_hosts.is_empty() && !view.sidebar_hosts.contains(host) {
            continue;
        }
        let label = remote.label().unwrap_or(host).to_owned();
        let own_home = if remote.is_local() { home } else { None };
        // this machine's: its host's chats, then those on disk it doesn't list (disk::list)
        let on_disk = remote
            .is_local()
            .then_some(disk)
            .unwrap_or_default()
            .iter()
            .filter(|chat| !remote.chats.iter().any(|listed| listed.id == chat.id));
        for chat in remote.chats.iter().chain(on_disk) {
            if chat.archived == Some(true) || chat.draft == Some(true) {
                continue;
            }
            let group = chat
                .group
                .as_ref()
                .and_then(|value| value.as_deref())
                .or_else(|| remote.info.as_ref().and_then(|info| info.group.as_deref()));
            if !view.sidebar_groups.is_empty()
                && !group.is_some_and(|group| view.sidebar_groups.contains(group))
            {
                continue;
            }
            let bots = chat.bot.as_ref().is_some_and(Option::is_some);
            let cwd = chat.cwd.as_ref().and_then(|value| value.as_deref());
            let (key, mut name) = folder_group(cwd, own_home);
            let local = remote.is_local();
            if !local && !bots && key != "scratch" {
                name = copy::say(
                    "sidebar.folder_on_host",
                    &[
                        ("folder", &pretty_path(cwd.unwrap_or("?"), None)),
                        ("host", &label),
                    ],
                );
            }
            let haystack = format!("{} {name} {label}", chat_title(chat)).to_lowercase();
            if !words.iter().all(|word| haystack.contains(word)) {
                continue;
            }
            let current = !bots
                && here.is_some_and(|here| here.host == *host && Some(here.id.as_str()) == cwd);
            let key = if bots {
                "bots".to_owned()
            } else if local {
                key
            } else {
                format!("remote:{host}:{key}")
            };
            let folder = (!bots && key != "scratch" && key != "?")
                .then(|| cwd.unwrap_or_default().to_owned());
            chats.push((
                key,
                name,
                folder,
                label.clone(),
                bots,
                current,
                HostItem {
                    host: host.clone(),
                    id: chat.id.clone(),
                },
                chat.clone(),
            ));
        }
    }
    chats.sort_by(|a, b| last_used(&b.7).total_cmp(&last_used(&a.7)));
    let mut groups: Vec<SidebarGroup> = Vec::new();
    for (key, name, folder, host, bots, current, item, chat) in chats {
        match groups.iter_mut().find(|group| group.key == key) {
            Some(group) => {
                group.current |= current;
                group.chats.push((item, chat));
            }
            None => groups.push(SidebarGroup {
                name: if bots { "Bots".into() } else { name },
                key,
                folder,
                host,
                bots,
                current,
                chats: vec![(item, chat)],
            }),
        }
    }
    groups.sort_by_key(|group| (!group.bots, !group.current));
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
    /// The model claude runs for it (resolvedModel): what a chat's model may be named by.
    pub resolved: Option<String>,
    pub label: String,
    pub efforts: Vec<String>,
    pub default_effort: Option<String>,
    pub fast: bool,
}

impl ModelChoice {
    /// Whether a chat's model (its value, or the model it resolves to) is this one, as windowdrafts.py matches them.
    pub fn is(&self, model: &str) -> bool {
        self.value.eq_ignore_ascii_case(model)
            || self
                .resolved
                .as_deref()
                .is_some_and(|resolved| resolved.eq_ignore_ascii_case(model))
    }
}

/// The choice a chat's model is: by value first, then by what it resolves to.
pub fn model_choice<'a>(models: &'a [ModelChoice], model: Option<&str>) -> Option<&'a ModelChoice> {
    let model = model?;
    models
        .iter()
        .find(|choice| choice.value.eq_ignore_ascii_case(model))
        .or_else(|| models.iter().find(|choice| choice.is(model)))
}

pub fn model_choices(
    app: &AppState,
    preferred: Option<&str>,
) -> (Option<String>, Vec<ModelChoice>) {
    let mut default = None;
    let mut models = Vec::new();
    let mut seen = BTreeSet::new();
    let remotes = &app.hosts.remotes;
    let hosts = preferred.and_then(|id| remotes.get(id)).into_iter().chain(
        remotes
            .iter()
            .filter(|(id, _)| Some(id.as_str()) != preferred)
            .map(|(_, host)| host),
    );
    for host in hosts {
        let Some(info) = &host.info else { continue };
        let catalog = info
            .models
            .iter()
            .flatten()
            .cloned()
            .map(|model| json!(model));
        let initialized = info
            .init
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|init| init.get("models"))
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .cloned();
        let providers = info
            .providers
            .iter()
            .flatten()
            .flat_map(|p| p.models.iter().flatten())
            .map(|model| json!(model));
        for model in initialized.chain(catalog).chain(providers) {
            let Some(value) = model["value"].as_str() else {
                continue;
            };
            if value == "default" {
                default = default.or_else(|| model["resolvedModel"].as_str().map(str::to_owned));
                continue;
            }
            if !seen.insert(value.to_lowercase()) {
                continue;
            }
            models.push(ModelChoice {
                value: value.to_owned(),
                resolved: model["resolvedModel"].as_str().map(str::to_owned),
                label: model["displayName"].as_str().unwrap_or(value).to_owned(),
                efforts: model["supportedEffortLevels"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect(),
                default_effort: model["defaultEffort"].as_str().map(str::to_owned),
                fast: model["supportsFastMode"].as_bool().unwrap_or(false),
            });
        }
    }
    (default, models)
}

/// The mode a new chat starts in, not the last one's (windowdrafts.default_mode): Codex's manual, else auto.
pub fn default_mode(model: Option<&str>) -> &'static str {
    if permission_modes(model).len() == 3 {
        "default"
    } else {
        "auto"
    }
}

/// The permission modes a chat on this model can be in: (value, its words in schema/copy mode_effort).
pub fn permission_modes(model: Option<&str>) -> Vec<(&'static str, String)> {
    let model = model.unwrap_or_default();
    let modes: &[(&str, &str)] = if model.starts_with("codex/") || model.contains("-codex") {
        &[
            ("default", "manual"),
            ("auto", "auto"),
            ("bypassPermissions", "codex_bypass"),
        ]
    } else if model.starts_with("antigravity/") {
        &[
            ("default", "manual"),
            ("acceptEdits", "accept_edits"),
            ("plan", "plan"),
            ("auto", "auto"),
            ("bypassPermissions", "bypass"),
        ]
    } else {
        &[
            ("default", "manual"),
            ("acceptEdits", "accept_edits"),
            ("plan", "plan"),
            ("auto", "auto"),
            ("dontAsk", "dont_ask"),
            ("bypassPermissions", "bypass"),
        ]
    };
    modes
        .iter()
        .map(|(value, key)| (*value, copy::say(&format!("mode_effort.{key}"), &[])))
        .collect()
}

/// An effort level's words (schema/copy mode_effort.effort_*); one it doesn't know, as it is.
pub fn effort_label(effort: &str) -> String {
    match effort {
        "off" | "low" | "medium" | "high" | "xhigh" | "max" => {
            copy::say(&format!("mode_effort.effort_{effort}"), &[])
        }
        other => other.to_owned(),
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

/// A chat's transcript as blocks to show. Taken in as more of it comes (update): only what came since is read, so a
/// long chat streaming in isn't read again whole on every frame.
#[derive(Default, Clone)]
pub struct ChatHistory {
    pub blocks: Vec<ChatBlock>,
    pub cost: Option<f64>,
    seen: BTreeSet<String>,
    tools: BTreeMap<String, usize>,
    /// The reply streaming in, shown as the last block (streamed) until its message comes.
    stream: Option<String>,
    streamed: bool,
    /// The persisted pages read (by offset, with where each ended), and how many live frames.
    pages: BTreeMap<u64, u64>,
    live: usize,
}

impl ChatHistory {
    pub fn read(transcript: &Transcript) -> Self {
        let mut history = Self::default();
        history.update(transcript);
        history
    }

    /// Takes in what came since it was last updated: false if nothing did. Read again from the start when the
    /// transcript was replaced or an earlier page came.
    pub fn update(&mut self, transcript: &Transcript) -> bool {
        let replaced = self.pages.iter().any(|(offset, next)| {
            transcript
                .chunks
                .get(offset)
                .is_none_or(|chunk| chunk.next != *next)
        }) || transcript.live.len() < self.live;
        let last = self.pages.keys().next_back().copied();
        let earlier = transcript.chunks.keys().any(|offset| {
            !self.pages.contains_key(offset) && last.is_some_and(|last| *offset < last)
        });
        if replaced || earlier {
            *self = Self::default();
        }
        let pages: Vec<_> = transcript
            .chunks
            .values()
            .filter(|chunk| !self.pages.contains_key(&chunk.offset))
            .collect();
        if pages.is_empty() && transcript.live.len() == self.live {
            return replaced || earlier;
        }
        if self.streamed {
            self.blocks.pop();
            self.streamed = false;
        }
        for chunk in pages {
            for line in chunk.bytes.split(|byte| *byte == b'\n') {
                if let Ok(row) = serde_json::from_slice::<Value>(line) {
                    self.take(&row);
                }
            }
            self.pages.insert(chunk.offset, chunk.next);
        }
        for row in &transcript.live[self.live..] {
            self.take(row);
        }
        self.live = transcript.live.len();
        if let Some(text) = self.stream.clone().filter(|text| !text.is_empty()) {
            self.blocks.push(ChatBlock::Reply(text));
            self.streamed = true;
        }
        true
    }

    fn take(&mut self, row: &Value) {
        if row["type"] == "stream_event" {
            let event = &row["event"];
            match event["type"].as_str() {
                Some("message_start") => self.stream = Some(String::new()),
                Some("content_block_delta") => {
                    if let (Some(text), Some(delta)) =
                        (&mut self.stream, event["delta"]["text"].as_str())
                    {
                        text.push_str(delta);
                    }
                }
                Some("message_stop") => self.stream = None,
                _ => {}
            }
            return;
        }
        if row["isSidechain"] == true || row["parent_tool_use_id"].is_string() {
            return;
        }
        if row["uuid"]
            .as_str()
            .is_some_and(|id| !self.seen.insert(id.to_owned()))
        {
            return;
        }
        let role = row["type"].as_str().unwrap_or_default();
        if role == "result" {
            self.cost = row["total_cost_usd"].as_f64().or(self.cost);
        }
        if !matches!(role, "assistant" | "user") {
            return;
        }
        if role == "assistant" {
            self.stream = None;
        }
        let content = &row["message"]["content"];
        if let Some(text) = content.as_str().filter(|text| !text.is_empty()) {
            self.blocks.push(if role == "user" {
                ChatBlock::User(text.into())
            } else {
                ChatBlock::Reply(text.into())
            });
        }
        for block in content.as_array().into_iter().flatten() {
            match (role, block["type"].as_str()) {
                (role, Some("text")) => {
                    if let Some(text) = block["text"].as_str().filter(|text| !text.is_empty()) {
                        self.blocks.push(if role == "user" {
                            ChatBlock::User(text.into())
                        } else {
                            ChatBlock::Reply(text.into())
                        });
                    }
                }
                ("assistant", Some("thinking")) => {
                    if let Some(text) = block["thinking"].as_str().filter(|text| !text.is_empty()) {
                        self.blocks.push(ChatBlock::Thinking(text.into()));
                    }
                }
                ("assistant", Some("tool_use")) => {
                    let id = block["id"].as_str().unwrap_or_default();
                    let name = block["name"].as_str().unwrap_or("Tool");
                    let input = &block["input"];
                    let description = ["description", "file_path", "pattern", "query"]
                        .iter()
                        .find_map(|key| input[key].as_str())
                        .unwrap_or_default();
                    let input = input["command"]
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| serde_json::to_string_pretty(input).unwrap_or_default());
                    self.tools.insert(id.to_owned(), self.blocks.len());
                    self.blocks.push(ChatBlock::Tool(ToolCall {
                        id: id.into(),
                        name: name.into(),
                        description: description.into(),
                        input,
                        output: None,
                        failed: false,
                    }));
                }
                ("user", Some("tool_result")) => {
                    if let Some(index) = block["tool_use_id"]
                        .as_str()
                        .and_then(|id| self.tools.get(id))
                        && let ChatBlock::Tool(tool) = &mut self.blocks[*index]
                    {
                        let content = &block["content"];
                        tool.output =
                            Some(content.as_str().map(str::to_owned).unwrap_or_else(|| {
                                content
                                    .as_array()
                                    .into_iter()
                                    .flatten()
                                    .filter_map(|part| part["text"].as_str())
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            }));
                        tool.failed = block["is_error"] == true;
                    }
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(offset: u64, rows: &[Value]) -> crate::state::TranscriptChunk {
        let mut bytes = Vec::new();
        for row in rows {
            bytes.extend(serde_json::to_vec(row).unwrap());
            bytes.push(b'\n');
        }
        let next = offset + bytes.len() as u64;
        crate::state::TranscriptChunk {
            offset,
            next,
            size: next,
            bytes,
        }
    }

    #[test]
    fn history_takes_in_only_what_came_and_matches_reading_it_whole() {
        let user = |id: &str, text: &str| json!({"type": "user", "uuid": id, "message": {"content": text}});
        let tool = json!({"type": "assistant", "uuid": "t", "message": {"content": [
            {"type": "tool_use", "id": "x", "name": "Bash", "input": {"command": "ls"}}]}});
        let result = json!({"type": "user", "uuid": "r", "message": {"content": [
            {"type": "tool_result", "tool_use_id": "x", "content": "a.txt"}]}});
        let mut transcript = Transcript::default();
        let first = page(0, &[user("1", "hi"), tool]);
        let next = first.next;
        transcript.chunks.insert(0, first);
        let mut history = ChatHistory::read(&transcript);
        assert_eq!(history.blocks.len(), 2);
        transcript.chunks.insert(next, page(next, &[result]));
        transcript
            .live
            .push(json!({"type": "stream_event", "event": {"type": "message_start"}}));
        transcript.live.push(json!({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"text": "so"}}}));
        assert!(history.update(&transcript));
        assert!(!history.update(&transcript));
        let whole = ChatHistory::read(&transcript);
        assert_eq!(history.blocks.len(), whole.blocks.len());
        assert!(
            matches!(&history.blocks[1], ChatBlock::Tool(tool) if tool.output.as_deref() == Some("a.txt"))
        );
        assert!(matches!(history.blocks.last(), Some(ChatBlock::Reply(text)) if text == "so"));
        transcript
            .live
            .push(json!({"type": "assistant", "uuid": "a", "message": {"content": "so done"}}));
        history.update(&transcript);
        assert!(matches!(history.blocks.last(), Some(ChatBlock::Reply(text)) if text == "so done"));
        assert_eq!(history.blocks.len(), 3);
    }

    #[test]
    fn folders_are_named_as_the_python_sidebar_names_them() {
        let home = Some("/home/me");
        assert_eq!(
            folder_group(Some("/home/me/code/app"), home),
            ("/home/me/code/app".into(), "app".into())
        );
        assert_eq!(folder_group(Some("/home/me"), home).1, "~");
        assert_eq!(
            folder_group(Some("/home/me/.config/Claude/scratch-workspaces/a/b"), home),
            ("scratch".into(), "No folder (Claude Desktop)".into())
        );
        assert_eq!(folder_group(None, home).1, "Unknown folder");
        assert_eq!(pretty_path("/home/meow/x", home), "/home/meow/x");
    }
}
