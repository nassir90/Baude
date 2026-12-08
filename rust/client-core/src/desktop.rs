//! Shared shell projections and operations for desktop renderers.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use serde_json::{Value, json};

use crate::{
    connection::{Client, Error},
    state::{AppState, HostItem, Transcript, ViewState},
    wire::types::{Session, Started},
};

/// One group of the sessions sidebar, as `SessionSidebar.groups` lists them: Bots first with no heading, Claude
/// Desktop's chats, then each folder (the window's own first, then by when each was last used), a folder on another
/// host with that host's name, and Archived last.
pub struct SidebarGroup<'a> {
    pub key: String,
    pub title: String,
    /// What the heading's tooltip says: a folder's whole path.
    pub tooltip: String,
    pub rows: Vec<SidebarRow<'a>>,
    pub bots: bool,
    /// The window's own folder: its heading in the accent.
    pub current: bool,
    /// Where its heading's + starts a chat: (host key, folder); None: no folder (Bots, Claude Desktop's, Archived), or
    /// a host out of reach (sessionsidebar.header_row).
    pub start_in: Option<(String, String)>,
}

pub struct SidebarRow<'a> {
    pub host: String,
    pub chat: &'a Session,
    /// How far it's nested: a chat another started, under it.
    pub depth: usize,
    pub dot: Dot,
    /// Its host isn't connected: its row says so.
    pub dead: bool,
}

/// A chat's dot in the sidebar (sessionsidebar.StatusDot).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dot {
    Working,
    Waiting,
    /// Its last turn ended and no head has shown it yet.
    Done,
    Inactive,
}

impl Dot {
    pub fn of(chat: &Session, dead: bool) -> Self {
        use crate::wire::types::SessionState;
        if dead {
            return Self::Inactive;
        }
        match chat.state {
            Some(SessionState::Working) => Self::Working,
            Some(SessionState::Waiting) => Self::Waiting,
            _ if chat.cut.as_ref().is_some_and(Option::is_some) => Self::Waiting,
            _ if unseen(chat) => Self::Done,
            _ => Self::Inactive,
        }
    }

    pub fn css(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Done => "done",
            Self::Inactive => "inactive",
        }
    }
}

fn unseen(chat: &Session) -> bool {
    let value = |field: &Option<Option<crate::wire::types::TurnEnd>>| {
        field
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(|end| serde_json::to_value(end).ok())
    };
    let ended = value(&chat.ended);
    ended.is_some() && ended != value(&chat.seen)
}

/// When a chat was last used: the last thing said in it, else its transcript's time.
pub fn last_used(chat: &Session) -> f64 {
    [&chat.said, &chat.updated, &chat.created]
        .into_iter()
        .find_map(|time| time.as_ref()?.as_ref()?.as_f64())
        .unwrap_or(0.0)
}

/// A folder as people say it: under home, with ~.
pub fn pretty_path(path: &str, home: Option<&str>) -> String {
    match home.filter(|home| !home.is_empty()) {
        Some(home) if path == home => "~".into(),
        Some(home) => path
            .strip_prefix(home)
            .filter(|rest| rest.starts_with('/'))
            .map_or_else(|| path.to_owned(), |rest| format!("~{rest}")),
        None => path.to_owned(),
    }
}

/// The sidebar's groups for every host listed, the window's folder (cwd) first among folders.
pub fn sidebar_groups<'a>(app: &'a AppState, view: &ViewState, cwd: &str) -> Vec<SidebarGroup<'a>> {
    use crate::copy::say;
    let query = view.sidebar_query.trim().to_lowercase();
    let mut groups: Vec<SidebarGroup<'a>> = Vec::new();
    let mut archived: Vec<SidebarRow<'a>> = Vec::new();
    let mut bots: Vec<Vec<SidebarRow<'a>>> = Vec::new();
    let mut latest: BTreeMap<String, f64> = BTreeMap::new();
    for (key, remote) in &app.hosts.remotes {
        if !view.sidebar_hosts.is_empty() && !view.sidebar_hosts.contains(key) {
            continue;
        }
        let dead = !remote.alive();
        let home = remote.info.as_ref().and_then(|info| info.home.as_deref());
        let name = remote.label().unwrap_or(key).to_owned();
        let mut chats: Vec<&Session> = remote
            .chats
            .iter()
            .filter(|chat| chat.draft != Some(true))
            .collect();
        chats.sort_by(|a, b| last_used(b).total_cmp(&last_used(a)));
        let listed: BTreeSet<&str> = chats.iter().map(|chat| chat.id.as_str()).collect();
        let parent = |chat: &'a Session| -> Option<&'a str> {
            chat.spawned_by
                .as_ref()
                .and_then(Option::as_deref)
                .filter(|id| listed.contains(id))
        };
        for chat in chats.iter().copied().filter(|chat| parent(chat).is_none()) {
            let group = chat.group.as_ref().and_then(Option::as_deref).unwrap_or("");
            if !view.sidebar_groups.is_empty() && !view.sidebar_groups.contains(group) {
                continue;
            }
            let folder = chat.cwd.as_ref().and_then(Option::as_deref).unwrap_or("");
            let bot_name = chat
                .bot
                .as_ref()
                .and_then(Option::as_ref)
                .and_then(|bot| serde_json::to_value(bot).ok())
                .and_then(|bot| bot["name"].as_str().map(str::to_owned));
            let haystack = format!(
                "{} {} {}",
                session_title(chat),
                folder,
                bot_name.as_deref().unwrap_or("")
            )
            .to_lowercase();
            if !query.is_empty() && !haystack.contains(&query) {
                continue;
            }
            let mut tree = vec![SidebarRow {
                host: key.clone(),
                chat,
                depth: 0,
                dot: Dot::of(chat, dead),
                dead,
            }];
            let mut stack = vec![(chat.id.as_str(), 1)];
            while let Some((id, depth)) = stack.pop() {
                for child in chats
                    .iter()
                    .copied()
                    .filter(|child| parent(child) == Some(id))
                    .rev()
                {
                    let at = tree
                        .iter()
                        .position(|row| row.chat.id == id)
                        .map_or(tree.len(), |index| index + 1);
                    tree.insert(
                        at,
                        SidebarRow {
                            host: key.clone(),
                            chat: child,
                            depth,
                            dot: Dot::of(child, dead),
                            dead,
                        },
                    );
                    stack.push((child.id.as_str(), depth + 1));
                }
            }
            if chat.archived == Some(true) {
                archived.extend(tree);
                continue;
            }
            if bot_name.is_some() || chat.bot.as_ref().is_some_and(Option::is_some) {
                bots.push(tree);
                continue;
            }
            let start_in = (chat.desktop != Some(true)
                && (remote.mine() || remote.is_local() || remote.alive()))
            .then(|| (key.clone(), folder.to_owned()));
            let (group_key, title, tooltip) = if chat.desktop == Some(true) {
                let name = say("sidebar.desktop_group", &[]);
                ("desktop".to_owned(), name.clone(), name)
            } else if remote.mine() || remote.is_local() {
                let path = pretty_path(folder, home);
                (folder.to_owned(), folder_name(&path).to_owned(), path)
            } else {
                let path = pretty_path(folder, home);
                let title = say(
                    "sidebar.folder_on_host",
                    &[
                        ("folder", folder_name(&path).into()),
                        ("host", name.as_str().into()),
                    ],
                );
                (format!("remote:{key}:{folder}"), title, path)
            };
            let used = last_used(chat);
            let seen = latest.entry(group_key.clone()).or_insert(used);
            *seen = seen.max(used);
            match groups.iter_mut().find(|group| group.key == group_key) {
                Some(group) => group.rows.extend(tree),
                None => groups.push(SidebarGroup {
                    current: !cwd.is_empty() && group_key == cwd,
                    key: group_key,
                    title,
                    tooltip,
                    rows: tree,
                    bots: false,
                    start_in,
                }),
            }
        }
    }
    for group in &mut groups {
        // (each group's top-level chats newest first, whichever host they're on)
        let mut trees: Vec<Vec<SidebarRow<'a>>> = Vec::new();
        for row in group.rows.drain(..) {
            if row.depth == 0 || trees.is_empty() {
                trees.push(Vec::new());
            }
            trees.last_mut().unwrap().push(row);
        }
        trees.sort_by(|a, b| last_used(b[0].chat).total_cmp(&last_used(a[0].chat)));
        group.rows = trees.into_iter().flatten().collect();
    }
    groups.sort_by(|a, b| {
        (a.key != "desktop")
            .cmp(&(b.key != "desktop"))
            .then((!a.current).cmp(&!b.current))
            .then(latest[&b.key].total_cmp(&latest[&a.key]))
    });
    if !bots.is_empty() {
        bots.sort_by(|a, b| last_used(b[0].chat).total_cmp(&last_used(a[0].chat)));
        groups.insert(
            0,
            SidebarGroup {
                key: "bots".into(),
                title: say("common.bots", &[]),
                tooltip: String::new(),
                rows: bots.into_iter().flatten().collect(),
                bots: true,
                current: false,
                start_in: None,
            },
        );
    }
    if !archived.is_empty() {
        groups.push(SidebarGroup {
            key: "archived".into(),
            title: say("sidebar.archived", &[]),
            tooltip: String::new(),
            rows: archived,
            bots: false,
            current: false,
            start_in: None,
        });
    }
    groups
}

/// A folder's last part, as a group's heading shows it.
pub fn folder_name(folder: &str) -> &str {
    Path::new(folder.trim_end_matches('/'))
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(folder)
}

pub fn session_title(session: &Session) -> &str {
    session
        .title
        .as_ref()
        .and_then(Option::as_deref)
        .filter(|title| !title.trim().is_empty())
        .unwrap_or("New session")
}

impl AppState {
    pub fn session(&self, item: &HostItem) -> Option<&Session> {
        let host = self.hosts.remotes.get(&item.host)?;
        host.chats
            .iter()
            .find(|chat| chat.id == item.id)
            .or_else(|| host.attached.get(&item.id)?.session.as_ref())
    }
}

/// A plain click selects one row, clicking the sole selection clears it, and
/// an additive click toggles just that row.
pub fn pick_filter(picks: &mut BTreeSet<String>, key: &str, additive: bool) {
    if additive {
        if !picks.remove(key) {
            picks.insert(key.into());
        }
    } else {
        let was_only_pick = picks.len() == 1 && picks.contains(key);
        picks.clear();
        if !was_only_pick {
            picks.insert(key.into());
        }
    }
}

#[derive(Clone, Default)]
pub struct ChatOptions {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub mode: Option<String>,
    pub fast: bool,
}

impl ChatOptions {
    /// A new chat's: claude's own model and effort, Auto mode till another's picked (chatview's self.mode).
    pub fn new_chat() -> Self {
        Self {
            mode: Some("auto".into()),
            ..Self::default()
        }
    }

    pub fn from_session(chat: &Session) -> Self {
        Self {
            model: chat.model.clone().flatten(),
            effort: chat.effort.clone().flatten(),
            mode: chat.mode.clone().flatten(),
            fast: chat.fast.unwrap_or(false),
        }
    }
}

pub async fn start_chat(
    client: &Client,
    cwd: &str,
    options: &ChatOptions,
    prompt: &str,
) -> Result<Started, Error> {
    let reply = client.exchange(json!({
        "op": "start", "cwd": cwd, "model": options.model, "effort": options.effort,
        "mode": options.mode, "fast": options.fast, "prompt": prompt, "group": "", "attach": true,
    }), "started").await?;
    Ok(serde_json::from_value(reply)?)
}

pub async fn attach_chat(client: &Client, id: &str) -> Result<(), Error> {
    client
        .exchange(
            json!({"op":"attach", "session":id,"live":true,"answers":true}),
            "attached",
        )
        .await?;
    Ok(())
}

pub async fn read_transcript(client: &Client, id: &str) -> Result<(), Error> {
    let mut offset = 0;
    loop {
        let reply = client
            .exchange(
                json!({
                    "op":"transcript", "session":id,"offset":offset,"limit":256 * 1024
                }),
                "transcript",
            )
            .await?;
        let next = reply["next"].as_u64().unwrap_or(offset);
        if next <= offset || next >= reply["size"].as_u64().unwrap_or(next) {
            return Ok(());
        }
        offset = next;
    }
}

pub async fn chat_input(client: &Client, id: &str, message: Value) -> Result<(), Error> {
    client
        .exchange(json!({"op":"input","session":id,"msg":message}), "accepted")
        .await?;
    Ok(())
}

pub async fn say(client: &Client, id: &str, text: &str) -> Result<(), Error> {
    chat_input(
        client,
        id,
        json!({"type":"user","message":{"role":"user","content":text}}),
    )
    .await
}

/// A control request sent to a chat's agent; gives its request id, for control_reply to find its answer by.
pub async fn control(client: &Client, id: &str, request: Value) -> Result<String, Error> {
    let request_id = uuid::Uuid::new_v4().to_string();
    chat_input(
        client,
        id,
        json!({
            "type":"control_request", "request_id": request_id, "request":request
        }),
    )
    .await?;
    Ok(request_id)
}

/// The answer to a control request (its response's response), once the agent's given it: read from what the chat's
/// sent since it was attached. None: not yet, or refused.
pub fn control_reply<'a>(
    app: &'a AppState,
    chat: &HostItem,
    request_id: &str,
) -> Option<&'a Value> {
    app.hosts
        .remotes
        .get(&chat.host)?
        .transcripts
        .get(&chat.id)?
        .live
        .iter()
        .rev()
        .find_map(|frame| {
            let response = &frame["response"];
            (frame["type"] == "control_response"
                && response["request_id"] == request_id
                && response["subtype"] == "success")
                .then(|| &response["response"])
        })
}

/// What a window asks a chat's agent as it opens it (windowremote.h_control_response): initialize (its models and
/// mode), get_settings (its effort) and get_context_usage (the context bar).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatAsked {
    pub initialize: String,
    pub settings: String,
    pub usage: String,
}

/// What the chat's agent said to ChatAsked's requests, so far.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatSettings {
    pub models: Vec<Value>,
    pub mode: Option<String>,
    pub effort: Option<String>,
    pub model: Option<String>,
    pub usage: Option<Value>,
}

impl ChatAsked {
    pub async fn ask(client: &Client, id: &str) -> Result<Self, Error> {
        Ok(Self {
            initialize: control(client, id, json!({"subtype": "initialize"})).await?,
            settings: control(client, id, json!({"subtype": "get_settings"})).await?,
            usage: control(client, id, json!({"subtype": "get_context_usage"})).await?,
        })
    }

    pub fn read(&self, app: &AppState, chat: &HostItem) -> ChatSettings {
        let init = control_reply(app, chat, &self.initialize);
        let applied = control_reply(app, chat, &self.settings).map(|r| &r["applied"]);
        let text = |v: Option<&Value>| {
            v.and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        ChatSettings {
            models: init
                .and_then(|r| r["models"].as_array())
                .cloned()
                .unwrap_or_default(),
            mode: text(init.map(|r| &r["current_permission_mode"])),
            effort: text(applied.map(|a| &a["effort"])),
            model: text(applied.map(|a| &a["model"])),
            usage: control_reply(app, chat, &self.usage).cloned(),
        }
    }
}

/// A token count as the context bar says it (chatparts.fmt_tokens): 950, 24.5k, 1.2M.
pub fn fmt_tokens(n: u64) -> String {
    let short = |v: f64| format!("{v:.1}").trim_end_matches(".0").to_owned();
    if n >= 1_000_000 {
        crate::copy::say("tokens.millions", &[("n", short(n as f64 / 1e6).into())])
    } else if n >= 1000 {
        crate::copy::say("tokens.thousands", &[("n", short(n as f64 / 1e3).into())])
    } else {
        n.to_string()
    }
}

/// The context bar's count and fill from get_context_usage's answer ("24k / 200k", 0.12); None: no window known.
pub fn context_count(usage: &Value) -> Option<(String, f64)> {
    let used = usage["totalTokens"].as_u64().unwrap_or(0);
    let total = usage["maxTokens"].as_u64().filter(|t| *t > 0)?;
    let count = crate::copy::say(
        "context_usage.count",
        &[
            ("used", fmt_tokens(used).into()),
            ("total", fmt_tokens(total).into()),
        ],
    );
    Some((count, (used as f64 / total as f64).min(1.0)))
}

#[derive(Clone, Debug, PartialEq)]
pub enum ChatPart {
    User(String),
    Markdown(String),
    Thinking(String),
    Tool {
        id: String,
        name: String,
        input: Value,
        output: Option<String>,
        failed: bool,
    },
}

#[derive(Default)]
pub struct ChatTranscript {
    pub parts: Vec<ChatPart>,
    pub cost: Option<f64>,
}

impl ChatTranscript {
    pub fn read(transcript: &Transcript) -> Self {
        let mut result = Self::default();
        let mut seen = BTreeSet::new();
        let mut streamed = Vec::<Value>::new();
        let mut history = Vec::new();
        let mut pending = Vec::new();
        let mut next = None;
        for chunk in transcript.chunks.values() {
            if next != Some(chunk.offset) {
                pending.clear();
            }
            pending.extend_from_slice(&chunk.bytes);
            let mut last = 0;
            for (end, _) in pending
                .iter()
                .enumerate()
                .filter(|(_, byte)| **byte == b'\n')
            {
                if let Ok(frame) = serde_json::from_slice::<Value>(&pending[last..end]) {
                    history.push(frame);
                }
                last = end + 1;
            }
            pending.drain(..last);
            next = Some(chunk.next);
        }
        if next == Some(transcript.size)
            && let Ok(frame) = serde_json::from_slice::<Value>(&pending)
        {
            history.push(frame);
        }
        let overlap = transcript
            .live
            .iter()
            .enumerate()
            .rev()
            .find(|(_, frame)| {
                frame_id(frame)
                    .is_some_and(|id| history.iter().any(|old| frame_id(old) == Some(id)))
            })
            .map(|(index, _)| index + 1)
            .unwrap_or(0);
        result.cost = transcript
            .live
            .iter()
            .rev()
            .find_map(|frame| frame["total_cost_usd"].as_f64());
        for frame in history.iter().chain(transcript.live.iter().skip(overlap)) {
            if frame["isSidechain"] == true {
                continue;
            }
            if frame_id(frame).is_some_and(|id| !seen.insert(id.to_owned())) {
                continue;
            }
            match frame["type"].as_str() {
                Some("stream_event") => stream(&mut streamed, &frame["event"]),
                Some("assistant" | "user") => {
                    if frame["type"] == "assistant" {
                        streamed.clear();
                    }
                    let message = &frame["message"]["content"];
                    if let Some(content) = message.as_array() {
                        for block in content {
                            result.block(block, frame["type"] == "user");
                        }
                    } else if let Some(text) = message.as_str().filter(|text| !text.is_empty()) {
                        result.parts.push(if frame["type"] == "user" {
                            ChatPart::User(text.into())
                        } else {
                            ChatPart::Markdown(text.into())
                        });
                    }
                }
                _ => {}
            }
        }
        for block in &streamed {
            result.block(block, false);
        }
        result
    }

    fn block(&mut self, block: &Value, user: bool) {
        let text = |key| {
            block[key]
                .as_str()
                .filter(|text| !text.is_empty())
                .map(str::to_owned)
        };
        match block["type"].as_str() {
            Some("text") => {
                if let Some(text) = text("text") {
                    self.parts.push(if user { ChatPart::User(text) } else { ChatPart::Markdown(text) });
                }
            }
            Some("thinking") => {
                if let Some(text) = text("thinking") {
                    self.parts.push(ChatPart::Thinking(text));
                }
            }
            Some("tool_use") => self.parts.push(ChatPart::Tool {
                id: text("id").unwrap_or_default(),
                name: text("name").unwrap_or_default(),
                input: block["input"].clone(),
                output: None,
                failed: false,
            }),
            Some("tool_result") => {
                if let Some(ChatPart::Tool {output, failed, ..}) = self.parts.iter_mut().rev().find(
                    |part| matches!(part, ChatPart::Tool {id, ..} if block["tool_use_id"].as_str() == Some(id))
                ) {
                    *output = Some(content_text(&block["content"]));
                    *failed = block["is_error"] == true;
                }
            }
            _ => {}
        }
    }
}

fn frame_id(frame: &Value) -> Option<&str> {
    frame["uuid"]
        .as_str()
        .or_else(|| frame["message"]["id"].as_str())
}

fn content_text(content: &Value) -> String {
    if let Some(text) = content.as_str() {
        text.into()
    } else if let Some(blocks) = content.as_array() {
        blocks
            .iter()
            .filter_map(|block| block["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n")
    } else {
        String::new()
    }
}

fn stream(blocks: &mut Vec<Value>, event: &Value) {
    let index = || {
        event["index"]
            .as_u64()
            .and_then(|index| usize::try_from(index).ok())
    };
    match event["type"].as_str() {
        Some("message_start") => blocks.clear(),
        Some("content_block_start") if index() == Some(blocks.len()) => {
            blocks.push(event["content_block"].clone());
        }
        Some("content_block_delta") => {
            if let Some(block) = index().and_then(|index| blocks.get_mut(index)) {
                let delta = &event["delta"];
                for field in ["text", "thinking"] {
                    if let Some(text) = delta[field].as_str() {
                        let mut combined = block[field].as_str().unwrap_or("").to_owned();
                        combined.push_str(text);
                        block[field] = json!(combined);
                    }
                }
            }
        }
        _ => {}
    }
}
