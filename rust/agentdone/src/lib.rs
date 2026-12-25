//! What a subagent's transcript says it's done: its tool calls, its tokens, how long it took. Counted by a page that
//! shows it, of the part it's read, and by its host, of the part before that (BaudeInternal#781).

use serde::{Deserialize, de::IgnoredAny};

/// What some of a transcript's lines come to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Done {
    pub tool_uses: u64,
    /// What its last reply had in play: input, cache and output, as the CLI's total_tokens counts them.
    pub total_tokens: u64,
    /// When its first and last messages were (ms).
    pub first: Option<i64>,
    pub last: Option<i64>,
}

#[derive(Deserialize)]
struct Row {
    #[serde(rename = "type")]
    kind: Option<String>,
    timestamp: Option<String>,
    message: Option<Message>,
}

#[derive(Deserialize)]
struct Message {
    content: Option<Content>,
    usage: Option<Tokens>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Content {
    Blocks(Vec<Block>),
    Other(IgnoredAny),
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Block {
    Of {
        #[serde(rename = "type")]
        kind: String,
    },
    Other(IgnoredAny),
}

#[derive(Deserialize)]
struct Tokens {
    input_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
    output_tokens: Option<u64>,
}

impl Done {
    /// One line more. (One that isn't a message, or is cut: nothing.)
    pub fn line(&mut self, line: &[u8]) {
        let Ok(row) = serde_json::from_slice::<Row>(line) else { return };
        if let Some(at) = row.timestamp.and_then(|t| t.parse::<jiff::Timestamp>().ok()) {
            let ms = at.as_millisecond();
            self.first = Some(self.first.map_or(ms, |f| f.min(ms)));
            self.last = Some(self.last.map_or(ms, |l| l.max(ms)));
        }
        if row.kind.as_deref() != Some("assistant") {
            return;
        }
        let Some(message) = row.message else { return };
        if let Some(Content::Blocks(blocks)) = message.content {
            self.tool_uses += blocks.iter().filter(|b| matches!(b, Block::Of { kind } if kind == "tool_use")).count() as u64;
        }
        if let Some(u) = message.usage {
            let of = [u.input_tokens, u.cache_creation_input_tokens, u.cache_read_input_tokens, u.output_tokens];
            let total: u64 = of.into_iter().flatten().sum();
            if total > 0 {
                self.total_tokens = total;
            }
        }
    }

    /// What the lines after these come to, added.
    pub fn add(&mut self, later: Self) {
        self.tool_uses += later.tool_uses;
        if later.total_tokens > 0 {
            self.total_tokens = later.total_tokens;
        }
        self.first = self.first.into_iter().chain(later.first).min();
        self.last = self.last.into_iter().chain(later.last).max();
    }

    pub fn duration_ms(&self) -> u64 {
        self.first.zip(self.last).map_or(0, |(first, last)| (last - first).max(0) as u64)
    }
}

#[test]
fn two_parts_counted_apart_come_to_the_whole() {
    let lines = [
        r#"{"type":"user","timestamp":"2026-12-07T10:00:00.000Z","message":{"content":"go"}}"#,
        r#"{"type":"assistant","timestamp":"2026-12-07T10:00:01.000Z","message":{"usage":{"input_tokens":10,"output_tokens":5},"content":["said",{"type":"text","text":"a"},{"type":"tool_use","id":"t","input":{"type":"tool_use"}}]}}"#,
        r#"{"type":"assistant","message":{"usage":{"input_tokens":0},"content":[{"type":"tool_use"}]}}"#,
        r#"{"type":"user","timestamp":"2026-12-07T10:00:03.500Z","message":{"content":[{"type":"tool_result"}]}}"#,
        "",
        r#"{"type":"assistant","message":{"con"#,
    ];
    let count = |lines: &[&str]| {
        let mut done = Done::default();
        lines.iter().for_each(|l| done.line(l.as_bytes()));
        done
    };
    let whole = count(&lines);
    assert_eq!((whole.tool_uses, whole.total_tokens, whole.duration_ms()), (2, 15, 3500));
    for at in 0..=lines.len() {
        let mut parts = count(&lines[..at]);
        parts.add(count(&lines[at..]));
        assert_eq!(parts, whole, "cut at {at}");
    }
}
