//! Shared shell projections and operations for desktop renderers.

use std::{collections::BTreeSet, path::Path};

use serde_json::{Value, json};

use crate::{
    connection::{Client, Error},
    state::{AppState, HostItem, HostState, Transcript, ViewState},
    wire::types::{Session, Started},
};

pub struct SidebarGroup<'a> {
    pub key: String,
    pub title: String,
    pub chats: Vec<&'a Session>,
    pub bots: bool,
}

pub fn sidebar_groups<'a>(
    host: &str,
    state: &'a HostState,
    view: &ViewState,
) -> Vec<SidebarGroup<'a>> {
    if !view.sidebar_hosts.is_empty() && !view.sidebar_hosts.contains(host) {
        return Vec::new();
    }
    let query = view.sidebar_query.trim().to_lowercase();
    let mut groups: Vec<SidebarGroup<'a>> = Vec::new();
    for chat in &state.chats {
        if chat.archived == Some(true) {
            continue;
        }
        let group = chat.group.as_ref().and_then(Option::as_deref).unwrap_or("");
        let folder = chat.cwd.as_ref().and_then(Option::as_deref).unwrap_or("");
        let title = session_title(chat);
        if (!view.sidebar_groups.is_empty() && !view.sidebar_groups.contains(group))
            || (!query.is_empty()
                && !title.to_lowercase().contains(&query)
                && !folder.to_lowercase().contains(&query))
        {
            continue;
        }
        let bots = chat.bot.as_ref().is_some_and(Option::is_some);
        let key = if bots { format!("{host}:bots") } else { format!("{host}:folder:{folder}") };
        if let Some(section) = groups.iter_mut().find(|section| section.key == key) {
            section.chats.push(chat);
        } else {
            groups.push(SidebarGroup {
                key,
                title: if bots { "Bots" } else { folder_name(folder) }.into(),
                chats: vec![chat],
                bots,
            });
        }
    }
    groups.sort_by_key(|group| !group.bots);
    groups
}

pub fn folder_name(folder: &str) -> &str {
    Path::new(folder).file_name().and_then(|name| name.to_str()).unwrap_or(folder)
}

pub fn session_title(session: &Session) -> &str {
    session.title.as_ref().and_then(Option::as_deref).filter(|title| !title.trim().is_empty())
        .unwrap_or("New session")
}

impl AppState {
    pub fn session(&self, item: &HostItem) -> Option<&Session> {
        let host = self.hosts.get(&item.host)?;
        host.chats.iter().find(|chat| chat.id == item.id)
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
    pub fn from_session(chat: &Session) -> Self {
        Self {
            model: chat.model.clone().flatten(),
            effort: chat.effort.clone().flatten(),
            mode: chat.mode.clone().flatten(),
            fast: chat.fast.unwrap_or(false),
        }
    }
}

pub async fn start_chat(client: &Client, cwd: &str, options: &ChatOptions, prompt: &str) -> Result<Started, Error> {
    let reply = client.exchange(json!({
        "op": "start", "cwd": cwd, "model": options.model, "effort": options.effort,
        "mode": options.mode, "fast": options.fast, "prompt": prompt, "group": "", "attach": true,
    }), "started").await?;
    Ok(serde_json::from_value(reply)?)
}

pub async fn attach_chat(client: &Client, id: &str) -> Result<(), Error> {
    client.exchange(json!({"op":"attach", "session":id,"live":true,"answers":true}), "attached").await?;
    Ok(())
}

pub async fn read_transcript(client: &Client, id: &str) -> Result<(), Error> {
    let mut offset = 0;
    loop {
        let reply = client.exchange(json!({
            "op":"transcript", "session":id,"offset":offset,"limit":256 * 1024
        }), "transcript").await?;
        let next = reply["next"].as_u64().unwrap_or(offset);
        if next <= offset || next >= reply["size"].as_u64().unwrap_or(next) {
            return Ok(());
        }
        offset = next;
    }
}

pub async fn chat_input(client: &Client, id: &str, message: Value) -> Result<(), Error> {
    client.exchange(json!({"op":"input","session":id,"msg":message}), "accepted").await?;
    Ok(())
}

pub async fn say(client: &Client, id: &str, text: &str) -> Result<(), Error> {
    chat_input(client, id, json!({"type":"user","message":{"role":"user","content":text}})).await
}

pub async fn control(client: &Client, id: &str, request: Value) -> Result<(), Error> {
    chat_input(client, id, json!({
        "type":"control_request", "request_id": uuid::Uuid::new_v4().to_string(), "request":request
    })).await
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
            for (end, _) in pending.iter().enumerate().filter(|(_, byte)| **byte == b'\n') {
                if let Ok(frame) = serde_json::from_slice::<Value>(&pending[last..end]) {
                    history.push(frame);
                }
                last = end + 1;
            }
            pending.drain(..last);
            next = Some(chunk.next);
        }
        if next == Some(transcript.size) && let Ok(frame) = serde_json::from_slice::<Value>(&pending) {
            history.push(frame);
        }
        let overlap = transcript.live.iter().enumerate().rev()
            .find(|(_, frame)| frame_id(frame).is_some_and(|id| history.iter().any(|old| frame_id(old) == Some(id))))
            .map(|(index, _)| index + 1).unwrap_or(0);
        result.cost = transcript.live.iter().rev().find_map(|frame| frame["total_cost_usd"].as_f64());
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
        let text = |key| block[key].as_str().filter(|text| !text.is_empty()).map(str::to_owned);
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
    frame["uuid"].as_str().or_else(|| frame["message"]["id"].as_str())
}

fn content_text(content: &Value) -> String {
    if let Some(text) = content.as_str() {
        text.into()
    } else if let Some(blocks) = content.as_array() {
        blocks.iter().filter_map(|block| block["text"].as_str()).collect::<Vec<_>>().join("\n")
    } else {
        String::new()
    }
}

fn stream(blocks: &mut Vec<Value>, event: &Value) {
    let index = || event["index"].as_u64().and_then(|index| usize::try_from(index).ok());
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
