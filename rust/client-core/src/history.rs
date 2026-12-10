//! A chat's transcript as the blocks a window shows (what the user said, Claude's replies and thinking, its tool
//! calls with what they gave back), and how a tool call is described (toolcards.py).

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
// Raw Claude stream-json `tool_use.input` objects have per-tool schemas.
use serde_json::Value;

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
    /// What it was called with, as Claude sent it (arbitrary JSON per tool schema).
    pub input: Value,
    /// One line on what it's for (summarize_tool).
    pub description: String,
    /// What its input toggle opens: a command as it is, else the input as JSON.
    pub body: String,
    pub output: Option<String>,
    pub failed: bool,
}

impl ToolCall {
    // (input: the tool's own arguments, free form; only its command is read)
    fn new(id: &str, name: &str, input: &Value) -> Self {
        let command = input
            .as_object()
            .and_then(|o| o.get("command"))
            .and_then(Value::as_str);
        Self {
            id: id.into(),
            name: name.into(),
            description: summarize_tool(input),
            body: command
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

#[derive(Clone, Debug, Default, Deserialize)]
struct TranscriptRow {
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    uuid: Option<String>,
    #[serde(default, rename = "isSidechain")]
    is_sidechain: Option<bool>,
    #[serde(default)]
    parent_tool_use_id: Option<String>,
    #[serde(default)]
    total_cost_usd: Option<f64>,
    #[serde(default)]
    message: Option<RowMessage>,
    #[serde(default)]
    event: Option<StreamEvent>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct RowMessage {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    content: Option<RowContent>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum RowContent {
    Text(String),
    Blocks(Vec<ContentBlock>),
}

#[derive(Clone, Debug, Default, Deserialize)]
struct ContentBlock {
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    thinking: Option<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    /// Arbitrary JSON tool input per tool schema.
    #[serde(default)]
    input: Value,
    #[serde(default)]
    tool_use_id: Option<String>,
    #[serde(default)]
    content: Option<ToolResultContent>,
    #[serde(default)]
    is_error: Option<bool>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum ToolResultContent {
    Text(String),
    Parts(Vec<TextPart>),
}

#[derive(Clone, Debug, Default, Deserialize)]
struct TextPart {
    #[serde(default)]
    text: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct StreamEvent {
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    index: Option<usize>,
    #[serde(default)]
    content_block: Option<ContentBlock>,
    #[serde(default)]
    delta: Option<StreamDelta>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct StreamDelta {
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    thinking: Option<String>,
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
    stream: Vec<ContentBlock>,
    /// How many of the last blocks are the stream's.
    streamed: usize,
    /// The persisted pages read (by offset, with where each ended), and how many live frames.
    pages: BTreeMap<u64, u64>,
    live: usize,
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
        }) || transcript.live.len() < self.live;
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
                && rest.is_some_and(|line| serde_json::from_slice::<TranscriptRow>(line).is_ok())
            {
                lines.extend(rest.take());
            }
            for line in lines {
                if let Ok(row) = serde_json::from_slice::<TranscriptRow>(line) {
                    self.take(row, false);
                }
            }
            self.partial = rest.map(<[u8]>::to_vec).unwrap_or_default();
            self.pages.insert(chunk.offset, chunk.next);
        }
        for raw in &transcript.live[self.live..] {
            if let Ok(row) = serde_json::from_value::<TranscriptRow>(raw.clone()) {
                self.take(row, true);
            }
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
    fn take(&mut self, row: TranscriptRow, live: bool) {
        if row.kind == "stream_event" {
            if let Some(event) = row.event {
                stream(&mut self.stream, event);
            }
            return;
        }
        if row.is_sidechain == Some(true) || row.parent_tool_use_id.is_some() {
            return;
        }
        let id = row
            .uuid
            .as_deref()
            .or_else(|| row.message.as_ref().and_then(|m| m.id.as_deref()));
        if id.is_some_and(|id| !self.seen.insert(id.to_owned())) {
            return;
        }
        if let Some(cost) = row.total_cost_usd {
            self.cost = Some(cost);
        }
        let role = row.kind.as_str();
        if !matches!(role, "assistant" | "user") {
            return;
        }
        if role == "assistant" && live {
            self.stream.clear();
        }
        let user = role == "user";
        if let Some(content) = row.message.and_then(|m| m.content) {
            match content {
                RowContent::Text(text) if !text.is_empty() => {
                    self.blocks.push(if user {
                        ChatBlock::User(text)
                    } else {
                        ChatBlock::Reply(text)
                    });
                }
                RowContent::Blocks(blocks) => {
                    for block in &blocks {
                        self.block(block, user);
                    }
                }
                _ => {}
            }
        }
    }

    fn block(&mut self, block: &ContentBlock, user: bool) {
        match block.kind.as_str() {
            "text" => {
                if let Some(text) = block.text.as_deref().filter(|t| !t.is_empty()) {
                    self.blocks.push(if user {
                        ChatBlock::User(text.into())
                    } else {
                        ChatBlock::Reply(text.into())
                    });
                }
            }
            "thinking" if !user => {
                if let Some(text) = block.thinking.as_deref().filter(|t| !t.is_empty()) {
                    self.blocks.push(ChatBlock::Thinking(text.into()));
                }
            }
            "tool_use" if !user => {
                let id = block.id.as_deref().unwrap_or_default();
                let name = block
                    .name
                    .as_deref()
                    .filter(|n| !n.is_empty())
                    .unwrap_or("Tool");
                self.tools.insert(id.to_owned(), self.blocks.len());
                self.blocks
                    .push(ChatBlock::Tool(ToolCall::new(id, name, &block.input)));
            }
            "tool_result" if user => {
                if let Some(index) = block
                    .tool_use_id
                    .as_deref()
                    .and_then(|id| self.tools.get(id))
                    && let Some(ChatBlock::Tool(tool)) = self.blocks.get_mut(*index)
                {
                    tool.output = Some(content_text(block.content.as_ref()));
                    tool.failed = block.is_error == Some(true);
                }
            }
            _ => {}
        }
    }
}

fn content_text(content: Option<&ToolResultContent>) -> String {
    match content {
        Some(ToolResultContent::Text(text)) => text.clone(),
        Some(ToolResultContent::Parts(parts)) => parts
            .iter()
            .filter_map(|p| p.text.as_deref())
            .collect::<Vec<_>>()
            .join("\n"),
        None => String::new(),
    }
}

/// A stream event taken into the message streaming in: its text and thinking as they come.
fn stream(blocks: &mut Vec<ContentBlock>, event: StreamEvent) {
    match event.kind.as_str() {
        "message_start" => blocks.clear(),
        "content_block_start" if event.index == Some(blocks.len()) => {
            if let Some(block) = event.content_block {
                blocks.push(block);
            }
        }
        "content_block_delta" => {
            let Some(delta) = event.delta else { return };
            let index = event.index.unwrap_or(0);
            // (a delta with no block started: the text block it'd be)
            if blocks.is_empty() && index == 0 && delta.text.is_some() {
                blocks.push(ContentBlock {
                    kind: "text".into(),
                    text: Some(String::new()),
                    ..ContentBlock::default()
                });
            }
            if let Some(block) = blocks.get_mut(index) {
                if let Some(text) = delta.text {
                    block.text.get_or_insert_with(String::new).push_str(&text);
                }
                if let Some(thinking) = delta.thinking {
                    block
                        .thinking
                        .get_or_insert_with(String::new)
                        .push_str(&thinking);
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
/// without a description gets nothing. (input: the tool's own arguments, free form; only those named are read)
pub fn summarize_tool(input: &Value) -> String {
    let Some(obj) = input.as_object() else {
        return String::new();
    };
    let str_field = |key: &str| obj.get(key).and_then(Value::as_str);
    let described = str_field("description").is_some_and(|text| !text.trim().is_empty());
    if str_field("command").is_some() && !described {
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
    .filter_map(str_field)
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

    fn page(offset: u64, rows: &[&str]) -> crate::state::TranscriptChunk {
        let mut bytes = Vec::new();
        for row in rows {
            bytes.extend_from_slice(row.as_bytes());
            bytes.push(b'\n');
        }
        let next = offset + bytes.len() as u64;
        crate::state::TranscriptChunk {
            offset,
            next,
            size: next,
            bytes: std::sync::Arc::from(bytes),
        }
    }

    fn val(raw: &str) -> Value {
        serde_json::from_str(raw).unwrap()
    }

    #[test]
    fn history_takes_in_only_what_came_and_matches_reading_it_whole() {
        let user = r#"{"type":"user","uuid":"1","message":{"content":"hi"}}"#;
        let tool = r#"{"type":"assistant","uuid":"t","message":{"content":[{"type":"tool_use","id":"x","name":"Bash","input":{"command":"ls"}}]}}"#;
        let result = r#"{"type":"user","uuid":"r","message":{"content":[{"type":"tool_result","tool_use_id":"x","content":"a.txt"}]}}"#;
        let mut transcript = Transcript::default();
        let first = page(0, &[user, tool]);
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
            .push(val(r#"{"type":"stream_event","event":{"type":"message_start"}}"#));
        transcript.live.push(val(
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}}"#,
        ));
        transcript.live.push(val(
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"thinking":"hm"}}}"#,
        ));
        transcript.live.push(val(
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}}"#,
        ));
        transcript.live.push(val(
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"text":"so"}}}"#,
        ));
        assert!(history.update(&transcript));
        assert!(!history.update(&transcript));
        let whole = ChatHistory::read(&transcript);
        assert_eq!(history.blocks, whole.blocks);
        assert!(
            matches!(&history.blocks[1], ChatBlock::Tool(tool) if tool.output.as_deref() == Some("a.txt") && tool.body == "ls")
        );
        assert!(matches!(&history.blocks[2], ChatBlock::Thinking(text) if text == "hm"));
        assert!(matches!(history.blocks.last(), Some(ChatBlock::Reply(text)) if text == "so"));
        transcript.live.push(val(
            r#"{"type":"assistant","uuid":"a","message":{"content":"so done"}}"#,
        ));
        history.update(&transcript);
        assert!(matches!(history.blocks.last(), Some(ChatBlock::Reply(text)) if text == "so done"));
        assert_eq!(history.blocks.len(), 3);
    }

    #[test]
    fn a_line_cut_between_pages_is_read_whole() {
        let bytes = br#"{"type":"user","uuid":"1","message":{"content":"hi"}}
"#;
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
                    bytes: std::sync::Arc::from(part.to_vec()),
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
            .push(val(r#"{"type":"stream_event","event":{"type":"message_start"}}"#));
        transcript.live.push(val(
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"hm"}}}"#,
        ));
        let mut history = ChatHistory::read(&transcript);
        let old = page(
            0,
            &[r#"{"type":"assistant","uuid":"o","message":{"content":"before"}}"#],
        );
        transcript.size = old.next;
        transcript.chunks.insert(0, old);
        history.update(&transcript);
        assert!(matches!(history.blocks.last(), Some(ChatBlock::Thinking(text)) if text == "hm"));
        assert_eq!(history.settled(), history.blocks.len() - 1);
    }

    #[test]
    fn the_last_line_is_kept_till_its_whole() {
        let row = br#"{"type":"user","uuid":"1","message":{"content":"hi"}}"#;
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
                bytes: std::sync::Arc::from(row[..cut].to_vec()),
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
                bytes: std::sync::Arc::from(row[cut..].to_vec()),
            },
        );
        history.update(&transcript);
        assert_eq!(history.blocks, [ChatBlock::User("hi".into())]);
    }

    #[test]
    fn tools_are_described_as_toolcards_describes_them() {
        assert_eq!(summarize_tool(&val(r#"{"command":"ls"}"#)), "");
        assert_eq!(
            summarize_tool(&val(r#"{"command":"ls","description":"List"}"#)),
            "List"
        );
        assert_eq!(
            summarize_tool(&val(r#"{"file_path":"/a/b"}"#)),
            "/a/b"
        );
        assert_eq!(
            tool_label("mcp__chat_tools__ask_user"),
            "Chat Tools / Ask user"
        );
    }
}
