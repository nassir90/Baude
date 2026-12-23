//! A chat's transcript as the blocks a window shows (what the user said, Claude's replies and thinking, its tool
//! calls with what they gave back), and how a tool call is described (toolcards.py).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::{copy::say, state::Transcript};

#[derive(Clone, Debug, PartialEq)]
pub enum ChatBlock {
    User(String),
    Reply(String),
    Thinking(String),
    Tool(ToolCall),
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    /// What it was called with, as Claude sent it.
    pub input: Value,
    /// One line on what it's for (summarize_tool).
    pub description: String,
    /// What its input toggle opens: a command as it is, else the input as JSON.
    pub body: String,
    pub output: Option<String>,
    pub failed: bool,
}

impl ToolCall {
    fn new(id: &str, name: &str, input: &Value) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            description: summarize_tool(input),
            body: input["command"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| serde_json::to_string_pretty(input).unwrap_or_default()),
            input: input.clone(),
            output: None,
            failed: false,
        }
    }

    pub fn is_shell(&self) -> bool {
        is_shell(&self.name)
    }
}

/// A chat's transcript as blocks to show. Taken in as more of it comes (update): only what came since is read, so a
/// long chat streaming in isn't read again whole on every frame.
#[derive(Default, Clone, Debug)]
pub struct ChatHistory {
    pub blocks: Vec<ChatBlock>,
    pub cost: Option<f64>,
    seen: BTreeSet<String>,
    tools: BTreeMap<String, usize>,
    /// The message streaming in (its content blocks as they come), shown as the last blocks until it's whole.
    stream: Vec<Value>,
    /// How many of the last blocks are the stream's.
    streamed: usize,
    /// The persisted pages read (by offset, with where each ended), and how many live frames.
    pages: BTreeMap<u64, u64>,
    live: usize,
    /// The transcript's live frames' clear and attach counts when they were read (Transcript::cleared, attaches).
    cleared: u64,
    attaches: u64,
    /// A persisted page's last line, cut where the page ended: read with the next page.
    partial: Vec<u8>,
    /// How many times it's been read again from the start (the transcript replaced): a list drawn from blocks
    /// is drawn again whole when this changes.
    pub rebuilds: u64,
}

impl ChatHistory {
    pub fn read(transcript: &Transcript) -> Self {
        let mut history = Self::default();
        history.update(transcript);
        history
    }

    /// How many blocks lead the stream's (those streaming in, last, may change on the next update).
    pub fn settled(&self) -> usize {
        self.blocks.len() - self.streamed
    }

    /// Takes in what came since it was last updated: false if nothing did. Read again from the start when the
    /// transcript was replaced or an earlier page came.
    pub fn update(&mut self, transcript: &Transcript) -> bool {
        let replaced = self.pages.iter().any(|(offset, next)| {
            transcript
                .chunks
                .get(offset)
                .is_none_or(|chunk| chunk.next != *next)
        }) || transcript.live.len() < self.live
            || transcript.cleared != self.cleared
            || transcript.attaches != self.attaches;
        let last = self.pages.keys().next_back().copied();
        let earlier = transcript.chunks.keys().any(|offset| {
            !self.pages.contains_key(offset) && last.is_some_and(|last| *offset < last)
        });
        if replaced || earlier {
            *self = Self {
                rebuilds: self.rebuilds + 1,
                ..Self::default()
            };
        }
        self.cleared = transcript.cleared;
        self.attaches = transcript.attaches;
        let pages: Vec<_> = transcript
            .chunks
            .values()
            .filter(|chunk| !self.pages.contains_key(&chunk.offset))
            .collect();
        if pages.is_empty() && transcript.live.len() == self.live {
            return replaced || earlier;
        }
        let streamed = std::mem::take(&mut self.streamed);
        self.blocks.truncate(self.blocks.len() - streamed);
        for chunk in pages {
            // (a page that doesn't follow the last one read: what was cut at its end is dropped)
            if self.pages.values().next_back() != Some(&chunk.offset) {
                self.partial.clear();
            }
            let mut bytes = std::mem::take(&mut self.partial);
            bytes.extend_from_slice(&chunk.bytes);
            // (the last line, with no newline after it yet: kept to read with the next page, unless the page ends the
            // transcript and it's whole)
            let mut lines: Vec<&[u8]> = bytes.split(|byte| *byte == b'\n').collect();
            let mut rest = lines.pop().filter(|line| !line.is_empty());
            if chunk.next >= transcript.size
                && rest.is_some_and(|line| serde_json::from_slice::<Value>(line).is_ok())
            {
                lines.extend(rest.take());
            }
            for line in lines {
                if let Ok(row) = serde_json::from_slice::<Value>(line) {
                    self.take(&row, false);
                }
            }
            self.partial = rest.map(<[u8]>::to_vec).unwrap_or_default();
            self.pages.insert(chunk.offset, chunk.next);
        }
        for row in &transcript.live[self.live.max(transcript.live_from)..] {
            self.take(row, true);
        }
        self.live = transcript.live.len();
        let before = self.blocks.len();
        for block in self.stream.clone() {
            self.block(&block, false);
        }
        self.streamed = self.blocks.len() - before;
        true
    }

    /// One transcript row taken in; live: one the chat sent since it was attached (a persisted page's rows are
    /// older than what's streaming in, so they don't end it).
    fn take(&mut self, row: &Value, live: bool) {
        if row["type"] == "stream_event" {
            stream(&mut self.stream, &row["event"]);
            return;
        }
        if row["isSidechain"] == true || row["parent_tool_use_id"].is_string() {
            return;
        }
        if frame_id(row).is_some_and(|id| !self.seen.insert(id.to_owned())) {
            return;
        }
        let role = row["type"].as_str().unwrap_or_default();
        if let Some(cost) = row["total_cost_usd"].as_f64() {
            self.cost = Some(cost);
        }
        if !matches!(role, "assistant" | "user") {
            return;
        }
        if role == "assistant" && live {
            self.stream.clear();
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
            self.block(block, role == "user");
        }
    }

    fn block(&mut self, block: &Value, user: bool) {
        let text = |key: &str| block[key].as_str().filter(|text| !text.is_empty());
        match block["type"].as_str() {
            Some("text") => {
                if let Some(text) = text("text") {
                    self.blocks.push(if user {
                        ChatBlock::User(text.into())
                    } else {
                        ChatBlock::Reply(text.into())
                    });
                }
            }
            Some("thinking") if !user => {
                if let Some(text) = text("thinking") {
                    self.blocks.push(ChatBlock::Thinking(text.into()));
                }
            }
            Some("tool_use") if !user => {
                let id = text("id").unwrap_or_default();
                self.tools.insert(id.to_owned(), self.blocks.len());
                self.blocks.push(ChatBlock::Tool(ToolCall::new(
                    id,
                    text("name").unwrap_or("Tool"),
                    &block["input"],
                )));
            }
            Some("tool_result") if user => {
                if let Some(index) = block["tool_use_id"]
                    .as_str()
                    .and_then(|id| self.tools.get(id))
                    && let Some(ChatBlock::Tool(tool)) = self.blocks.get_mut(*index)
                {
                    tool.output = Some(content_text(&block["content"]));
                    tool.failed = block["is_error"] == true;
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
    } else {
        content
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|block| block["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// A stream event taken into the message streaming in: its text and thinking as they come.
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
            let delta = &event["delta"];
            // (a delta with no block started: the text block it'd be)
            if blocks.is_empty() && index().unwrap_or(0) == 0 && delta["text"].is_string() {
                blocks.push(json!({"type": "text", "text": ""}));
            }
            if let Some(block) = blocks.get_mut(index().unwrap_or(0)) {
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

fn base(name: &str) -> &str {
    name.rsplit("__").next().unwrap_or(name)
}

pub fn is_shell(name: &str) -> bool {
    matches!(base(name), "Bash" | "BashOutput" | "PowerShell")
}

/// The schema/copy key of what a card's input toggle says (toolcards._input_word): Command, Prompt, Diff or Input.
pub fn input_key(name: &str) -> &'static str {
    match base(name) {
        "Bash" | "BashOutput" | "PowerShell" => "common.command",
        "Task" | "Agent" => "common.prompt",
        "Edit" | "MultiEdit" => "tool_calls.diff",
        _ => "meta.input",
    }
}

/// What a card's input toggle says (input_key).
pub fn input_word(name: &str) -> String {
    say(input_key(name), &[])
}

/// A tool's name as it's shown (toolnames.label): an MCP server's tool as "Server / Tool".
pub fn tool_label(name: &str) -> String {
    let Some(rest) = name.strip_prefix("mcp__") else {
        return name.to_owned();
    };
    let Some((server, tool)) = rest.split_once("__") else {
        return name.to_owned();
    };
    let words = |text: &str| text.replace('_', " ");
    let mut title = words(tool);
    if let Some(first) = title.get(..1) {
        title = first.to_uppercase() + &title[1..];
    }
    let server = words(server)
        .split(' ')
        .map(|word| {
            let mut chars = word.chars();
            chars
                .next()
                .map(|c| c.to_uppercase().chain(chars).collect::<String>())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ");
    format!("{server} / {title}")
}

/// One line on what a call is for (toolcards.summarize_tool): Claude's description, or what it touches; a command
/// without a description gets nothing.
pub fn summarize_tool(input: &Value) -> String {
    let described = input["description"]
        .as_str()
        .is_some_and(|text| !text.trim().is_empty());
    if input["command"].is_string() && !described {
        return String::new();
    }
    [
        "description",
        "command",
        "file_path",
        "notebook_path",
        "pattern",
        "url",
        "query",
        "prompt",
        "path",
        "skill",
    ]
    .into_iter()
    .filter_map(|key| input[key].as_str())
    .find(|text| !text.trim().is_empty())
    .map(|text| {
        text.trim()
            .lines()
            .next()
            .unwrap_or("")
            .chars()
            .take(120)
            .collect()
    })
    .unwrap_or_default()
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
        transcript.size = next;
        transcript.chunks.insert(0, first);
        let mut history = ChatHistory::read(&transcript);
        assert_eq!(history.blocks.len(), 2);
        let second = page(next, &[result]);
        transcript.size = second.next;
        transcript.chunks.insert(next, second);
        transcript
            .live
            .push(json!({"type": "stream_event", "event": {"type": "message_start"}}));
        transcript.live.push(json!({"type": "stream_event", "event": {"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": ""}}}));
        transcript.live.push(json!({"type": "stream_event", "event": {"type": "content_block_delta", "index": 0, "delta": {"thinking": "hm"}}}));
        transcript.live.push(json!({"type": "stream_event", "event": {"type": "content_block_start", "index": 1, "content_block": {"type": "text", "text": ""}}}));
        transcript.live.push(json!({"type": "stream_event", "event": {"type": "content_block_delta", "index": 1, "delta": {"text": "so"}}}));
        assert!(history.update(&transcript));
        assert!(!history.update(&transcript));
        let whole = ChatHistory::read(&transcript);
        assert_eq!(history.blocks, whole.blocks);
        assert!(
            matches!(&history.blocks[1], ChatBlock::Tool(tool) if tool.output.as_deref() == Some("a.txt") && tool.body == "ls")
        );
        assert!(matches!(&history.blocks[2], ChatBlock::Thinking(text) if text == "hm"));
        assert!(matches!(history.blocks.last(), Some(ChatBlock::Reply(text)) if text == "so"));
        transcript
            .live
            .push(json!({"type": "assistant", "uuid": "a", "message": {"content": "so done"}}));
        history.update(&transcript);
        assert!(matches!(history.blocks.last(), Some(ChatBlock::Reply(text)) if text == "so done"));
        assert_eq!(history.blocks.len(), 3);
    }

    /// Live frames emptied (attached again) and grown back past where they'd been read are read again whole, and
    /// emptied with nothing else to read, it's rebuilt once, not on every update after.
    #[test]
    fn live_frames_emptied_are_read_again() {
        let said = |id: &str, text: &str| json!({"type": "assistant", "uuid": id, "message": {"content": text}});
        let mut transcript = Transcript::default();
        let mut history = ChatHistory::read(&transcript);
        transcript.clear_live();
        assert!(history.update(&transcript));
        assert!(!history.update(&transcript));
        transcript.live.extend([said("a", "one"), said("b", "two")]);
        history.update(&transcript);
        transcript.clear_live();
        transcript
            .live
            .extend([said("c", "three"), said("d", "four"), said("e", "five")]);
        history.update(&transcript);
        assert_eq!(history.blocks, ChatHistory::read(&transcript).blocks);
        assert!(matches!(history.blocks.first(), Some(ChatBlock::Reply(text)) if text == "three"));
    }

    /// Attached again: the transcript read again, then only what came since the attach (what came before is in its
    /// pages now), and what came before the attach still there for a reader of every frame.
    #[test]
    fn attached_again_reads_what_came_since() {
        let said = |id: &str, text: &str| json!({"type": "assistant", "uuid": id, "message": {"content": text}});
        let mut transcript = Transcript::default();
        transcript.live.push(said("a", "before"));
        let mut history = ChatHistory::read(&transcript);
        transcript.attached();
        transcript.live.push(said("b", "after"));
        assert!(history.update(&transcript));
        assert_eq!(history.blocks, vec![ChatBlock::Reply("after".into())]);
        assert_eq!(history.blocks, ChatHistory::read(&transcript).blocks);
        assert_eq!(transcript.live.len(), 2);
    }

    #[test]
    fn a_line_cut_between_pages_is_read_whole() {
        let row =
            serde_json::to_vec(&json!({"type": "user", "uuid": "1", "message": {"content": "hi"}}))
                .unwrap();
        let mut bytes = row.clone();
        bytes.push(b'\n');
        let mut transcript = Transcript {
            size: bytes.len() as u64,
            ..Transcript::default()
        };
        let cut = 10;
        for (offset, part) in [(0, &bytes[..cut]), (cut, &bytes[cut..])] {
            transcript.chunks.insert(
                offset as u64,
                crate::state::TranscriptChunk {
                    offset: offset as u64,
                    next: (offset + part.len()) as u64,
                    size: bytes.len() as u64,
                    bytes: part.to_vec(),
                },
            );
        }
        assert_eq!(
            ChatHistory::read(&transcript).blocks,
            [ChatBlock::User("hi".into())]
        );
    }

    #[test]
    fn a_page_doesnt_end_the_reply_streaming_in() {
        let mut transcript = Transcript::default();
        transcript
            .live
            .push(json!({"type": "stream_event", "event": {"type": "message_start"}}));
        transcript.live.push(json!({"type": "stream_event", "event": {"type": "content_block_start", "index": 0, "content_block": {"type": "thinking", "thinking": "hm"}}}));
        let mut history = ChatHistory::read(&transcript);
        let old = page(
            0,
            &[json!({"type": "assistant", "uuid": "o", "message": {"content": "before"}})],
        );
        transcript.size = old.next;
        transcript.chunks.insert(0, old);
        history.update(&transcript);
        assert!(matches!(history.blocks.last(), Some(ChatBlock::Thinking(text)) if text == "hm"));
        assert_eq!(history.settled(), history.blocks.len() - 1);
    }

    #[test]
    fn the_last_line_is_kept_till_its_whole() {
        let row =
            serde_json::to_vec(&json!({"type": "user", "uuid": "1", "message": {"content": "hi"}}))
                .unwrap();
        let cut = 10;
        let mut transcript = Transcript {
            size: cut as u64,
            ..Transcript::default()
        };
        transcript.chunks.insert(
            0,
            crate::state::TranscriptChunk {
                offset: 0,
                next: cut as u64,
                size: cut as u64,
                bytes: row[..cut].to_vec(),
            },
        );
        let mut history = ChatHistory::read(&transcript);
        assert!(history.blocks.is_empty());
        transcript.size = row.len() as u64;
        transcript.chunks.insert(
            cut as u64,
            crate::state::TranscriptChunk {
                offset: cut as u64,
                next: row.len() as u64,
                size: row.len() as u64,
                bytes: row[cut..].to_vec(),
            },
        );
        history.update(&transcript);
        assert_eq!(history.blocks, [ChatBlock::User("hi".into())]);
    }

    #[test]
    fn tools_are_described_as_toolcards_describes_them() {
        assert_eq!(summarize_tool(&json!({"command": "ls"})), "");
        assert_eq!(
            summarize_tool(&json!({"command": "ls", "description": "List"})),
            "List"
        );
        assert_eq!(summarize_tool(&json!({"file_path": "/a/b"})), "/a/b");
        assert_eq!(
            tool_label("mcp__chat_tools__ask_user"),
            "Chat Tools / Ask user"
        );
    }
}
