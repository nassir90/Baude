//! What's copied of a block of the chat that isn't drawn (scrolled out of sight): the text its views would give the
//! selection if it were on screen, in the order they'd be painted (chat_select.rs). Only what's open: a folded card has
//! none. Markdown's as it was written, but a pull request's link as its tag's copied (link_pills).

use std::collections::BTreeSet;

use client_core::history::{ChatBlock, Compaction, ToolCall};
use client_core::tool_view::{self, InputView, KvRow, OutputView};
use frontend_gpui::ui::hash;

use super::tool_cards::{self, Asks};

/// A folded summary's, event's or ask's key in the window's opened ones.
pub(super) fn compaction_key(compaction: &Compaction) -> String {
    format!("compaction:{:x}", hash(compaction.summary.as_deref().unwrap_or("")))
}

pub(super) fn fold_key(title: &str, text: &str) -> String {
    format!("fold:{:x}", hash(&format!("{title}\n{text}")))
}

pub(super) fn the_ask_key(ask: &str) -> String {
    format!("the-ask:{:x}", hash(ask))
}

/// A block's text, each view's by itself: its text, and whether it's a line of the lines around it (a code box's, a
/// diff's rows), as gpui-kit's shared_pieces has them.
/// place: the chat's host and folder; cx: what's a tag, and how it's copied.
pub(super) fn of(block: &ChatBlock, disclosed: &BTreeSet<(String, bool)>, asks: &Asks, place: &Option<(String, String)>, cx: &gpui::App) -> Vec<(String, bool)> {
    let mut out = Said { pieces: Vec::new(), disclosed, asks, place, cx };
    match block {
        // (a message another chat sent: its words, not the tag its host put at their head)
        ChatBlock::User(text) => out.words(client_core::sender::said_by(text).map_or(text.as_str(), |(_, said)| said)),
        ChatBlock::Reply(text) => out.named(text, frontend_gpui::signal_ui::named_pulls(text.trim())),
        ChatBlock::StartPrompt { text, .. } | ChatBlock::Thinking(text) => out.words(text),
        ChatBlock::Compaction(compaction) if out.open(&compaction_key(compaction), false) => {
            out.words(compaction.summary.as_deref().unwrap_or(""));
        }
        ChatBlock::Fold { title, text } if out.open(&fold_key(title, text), false) => out.words(text),
        ChatBlock::InboxReply(reply) => {
            out.words(reply.wrote.as_deref().unwrap_or(""));
            if let Some(ask) = reply.the_ask.as_deref().filter(|ask| out.open(&the_ask_key(ask), false)) {
                out.words(ask);
            }
        }
        ChatBlock::Tool(tool) => out.card(tool),
        ChatBlock::Tools(run) if out.open(&tool_view::run_key(run), false) => run.calls().for_each(|tool| out.card(tool)),
        // (a line of the app's own, pictures: nothing the selection takes)
        ChatBlock::Compaction(_)
        | ChatBlock::Fold { .. }
        | ChatBlock::Tools(_)
        | ChatBlock::TaskNote(_)
        | ChatBlock::Note(_)
        | ChatBlock::ApiError(_)
        | ChatBlock::Interrupted
        | ChatBlock::Pictures(_) => {}
    }
    out.pieces
}

struct Said<'a> {
    pieces: Vec<(String, bool)>,
    disclosed: &'a BTreeSet<(String, bool)>,
    asks: &'a Asks,
    place: &'a Option<(String, String)>,
    cx: &'a gpui::App,
}

impl Said<'_> {
    fn open(&self, key: &str, out: bool) -> bool {
        self.disclosed.contains(&(key.to_owned(), out))
    }

    /// Markdown.
    fn words(&mut self, text: &str) {
        self.named(text, Vec::new());
    }

    /// Markdown Signal found pull requests named in.
    fn named(&mut self, text: &str, pulls: Vec<(std::ops::Range<usize>, String)>) {
        self.push(frontend_gpui::link_pills::copied(text.trim(), self.place.clone(), pulls, self.cx), false);
    }

    /// A code box's text.
    fn code(&mut self, text: &str) {
        self.push(text.trim_end().to_owned(), true);
    }

    fn push(&mut self, text: String, line: bool) {
        if !text.is_empty() {
            self.pieces.push((text, line));
        }
    }

    /// tool_cards::tool_card's.
    fn card(&mut self, tool: &ToolCall) {
        if tool_cards::publication(tool, self.asks).is_some() {
            return;
        }
        if let Some(line) = tool_cards::mesh_line(tool, self.asks) {
            if line.kind == client_core::mesh_card::Kind::Message {
                self.words(&line.said);
            } else {
                if self.open(&tool.id, false) {
                    self.input(tool);
                }
                if let Some(text) = tool_cards::mesh_unread(tool).filter(|_| self.open(&tool.id, true)) {
                    self.output(tool, text);
                }
            }
            if let Some((said, _)) = &line.answer {
                self.words(said);
            }
            return;
        }
        if !tool_view::input_redundant(tool) && self.open(&tool.id, false) {
            self.input(tool);
        }
        let (_, output) = tool_view::card_actions(tool, self.asks.agents.contains(&tool.id));
        if let Some(text) = output.filter(|_| self.open(&tool.id, true)) {
            self.output(tool, text);
        }
    }

    /// tool_cards::input_view's.
    fn input(&mut self, tool: &ToolCall) {
        match tool_view::input_view(tool) {
            InputView::Diff { hunks, .. } => {
                for hunk in &hunks {
                    for (prefix, line, _) in tool_cards::diff_rows(hunk) {
                        self.push(format!("{prefix}{line}"), true);
                    }
                }
            }
            InputView::Write { text, .. } => self.code(&text),
            InputView::Pattern { pattern, rest } => {
                self.code(&pattern);
                self.table(&rest);
            }
            InputView::Fetch { prompt, .. } => self.words(&prompt),
            InputView::Prompt { prompt, rest } => {
                self.words(&prompt);
                self.table(&rest);
            }
            InputView::Selection { rest, .. } | InputView::Table(rest) => self.table(&rest),
            InputView::Shell { command, .. } => self.code(&command),
            InputView::Json(json) => self.code(&json),
            InputView::Todos(_) | InputView::Questions(_) => {}
        }
    }

    /// The long values of tool_cards::kv_table's, each in a box of its own.
    fn table(&mut self, rows: &[KvRow]) {
        rows.iter().filter(|r| r.block).for_each(|r| self.code(&r.value));
    }

    /// tool_cards::output_view's.
    fn output(&mut self, tool: &ToolCall, text: &str) {
        match tool_view::output_view(tool) {
            OutputView::Markdown => self.words(text),
            OutputView::Read { .. } => {
                let lines = tool_view::read_lines(text.trim_end());
                self.code(&lines.iter().map(|(gutter, line)| format!("{gutter}{line}")).collect::<Vec<_>>().join("\n"));
            }
            OutputView::Plain => self.code(text),
        }
    }
}

#[cfg(feature = "snapshot")]
pub(super) use scene::{TAGS_COPIED, blocks as scene_blocks, tags as scene_tags};

#[cfg(feature = "snapshot")]
mod scene {
    /// What's copied of `tags`' tags: a link's address, a bare number its number; what isn't one as it's written.
    pub const TAGS_COPIED: &[&str] = &[
        "Is 12 in yet?",
        "The hose is in 12 now, and #40 is about it.",
        "Then https://github.com/acme/garden/pull/14 is a draft.",
        "Then https://github.com/acme/garden/pull/9 is in.",
        "And https://github.com/acme/garden/pull/15 needs a change.",
        "Then https://github.com/acme/maps/pull/3 too.",
        "9 first, 12 next.",
        "Water https://github.com/acme/garden/pull/14/files first.",
    ];

    /// `copy-tags`'s chat (#2084's tags): each way a pull request's written, with words around it, a window or so apart.
    pub fn tags() -> (Vec<Arc<ChatBlock>>, Vec<(String, bool)>) {
        let user = |text: &str| Arc::new(ChatBlock::User(text.into()));
        let said = |text: &str| Arc::new(ChatBlock::Reply(text.into()));
        let page = "https://github.com/acme/garden/pull";
        let kinds = [
            "The hose is in #12 now, and #40 is about it.".to_owned(),
            "Then PR #14 is a draft.".to_owned(),
            format!("Then {page}/9 is in."),
            format!("And [the hose]({page}/15) needs a change."),
            "Then https://github.com/acme/maps/pull/3 too.".to_owned(),
            "#9 first, #12 next.".to_owned(),
            format!("Water {page}/14/files first."),
            // (a tag with Signal on, as written without)
            "After acme/garden#9 and acme/garden#15, water it.".to_owned(),
        ];
        let long = (1..=12).map(|n| format!("Row {n} has leeks.")).collect::<Vec<_>>().join("\n\n");
        let mut blocks = Vec::new();
        for kind in kinds.iter().cycle().take(16) {
            blocks.extend([user("Is #12 in yet?"), said(kind), Arc::new(ChatBlock::Thinking(kind.clone())), said(&long)]);
        }
        (blocks, Vec::new())
    }

    use client_core::history::{ChatBlock, CompactMeta, Compaction, InboxReply, ToolCall, ToolRun};
    use std::sync::Arc;

    /// `copy-tools`'s chat (#756): one of each block with text to copy, some open and some folded, each a window or so
    /// from the next; and what's opened. What's folded says "kept shut", what isn't there to copy "never copied".
    pub fn blocks() -> (Vec<Arc<ChatBlock>>, Vec<(String, bool)>) {
        let call = |id: &str, name: &str, input: serde_json::Value, output: &str| {
            ChatBlock::Tool(ToolCall {
                id: id.into(),
                name: name.into(),
                description: String::new(),
                // (what its box draws of a command)
                body: input.get("command").and_then(|c| c.as_str()).unwrap_or_default().to_owned(),
                input,
                output: Some(output.into()),
                images: Vec::new(),
                failed: false,
                ended: true,
                interrupted: false,
                background: None,
            })
        };
        let run = |id: &str, said: &str| {
            ChatBlock::Tools(ToolRun(vec![
                Arc::new(call(&format!("{id}-0"), "Bash", serde_json::json!({"command": format!("ls {said}")}), &format!("{said}.txt"))),
                Arc::new(call(&format!("{id}-1"), "Bash", serde_json::json!({"command": "ls kept shut"}), "kept shut")),
            ]))
        };
        let summary = "The beds were weeded.\n\nThe path is next.";
        let ask = "Which bed first?";
        let compaction = |summary: &str| {
            ChatBlock::Compaction(Compaction { meta: CompactMeta::default(), summary: Some(summary.into()), tools: vec!["Bash".into()], ..Default::default() })
        };
        let mut failed = call("failed", "Bash", serde_json::json!({"command": "false"}), "exit status 1");
        if let ChatBlock::Tool(t) = &mut failed {
            t.failed = true;
        }
        let long = (1..=12).map(|n| format!("Row {n} has leeks.")).collect::<Vec<_>>().join("\n\n");
        let rows = (1..=90).map(|n| format!("carrot {n}")).collect::<Vec<_>>().join("\n");
        let kinds = vec![
            call("bash", "Bash", serde_json::json!({"command": "cat plan.txt\nls beds"}), "north\nsouth\n\neast\n"),
            call("shut", "Bash", serde_json::json!({"command": "echo kept shut"}), "kept shut"),
            call("half", "Bash", serde_json::json!({"command": "echo kept shut"}), "only its output"),
            call("read", "Read", serde_json::json!({"file_path": "/tmp/beds.py"}), "     1→def beds():\n     2→    return 3\n"),
            call("edit", "Edit", serde_json::json!({"file_path": "/tmp/beds.py", "old_string": "a = 1\nb = 2", "new_string": "a = 3\nsame\nsame\nc = 4"}), "The file /tmp/beds.py has been updated successfully."),
            call("edits", "MultiEdit", serde_json::json!({"file_path": "/tmp/beds.py", "edits": [{"old_string": "x", "new_string": "y"}, {"old_string": "p", "new_string": "q"}]}), "Done."),
            call("write", "Write", serde_json::json!({"file_path": "/tmp/new.py", "content": "one = 1\ntwo = 2\n"}), "File created successfully at: /tmp/new.py"),
            call("grep", "Grep", serde_json::json!({"pattern": "fn bed", "path": "src", "glob": "first line\nsecond line"}), "src/main.rs"),
            call("fetch", "WebFetch", serde_json::json!({"url": "https://example.com/beds", "prompt": "Say how deep the beds are."}), "Thirty centimetres."),
            call("agent", "Agent", serde_json::json!({"description": "Count the beds", "prompt": "Count them.\n\nThen say how many.", "notes": "a line\nanother"}), "Six beds.\n\nTwo are empty."),
            call("todo", "TodoWrite", serde_json::json!({"todos": [{"content": "never copied", "status": "pending"}]}), "Todos updated."),
            call("table", "mcp__garden__plant", serde_json::json!({"bed": "north", "notes": "carrots\nthen leeks"}), "Planted."),
            call("shell", "Bash", serde_json::json!({"command": "mcp__garden__beds --all"}), "six"),
            call("search", "ToolSearch", serde_json::json!({"query": "select:Read,Edit", "max_results": 3}), "3"),
            failed,
            call("long", "Bash", serde_json::json!({"command": "ls carrots"}), &rows),
            run("open", "opened"),
            run("closed", "kept shut"),
            call("mesh", "mcp__mesh__start_session", serde_json::json!({"title": "Weed the path", "host": "shed", "prompt": "Weed it all.\nThen rake it."}), r#"{"session":"scene-s1","host_name":"shed","answer":"It's weeded."}"#),
            call("message", "mcp__mesh__message_chat", serde_json::json!({"session": "scene-c1", "host": "shed", "text": long}), r#"{"session":"scene-c1","host_name":"shed","answer":"Thanks, noted."}"#),
            ChatBlock::Thinking("The north bed gets the sun.".into()),
            compaction(summary),
            compaction("This one's kept shut."),
            ChatBlock::Fold { title: "CI: checks passed".into(), text: "All 14 checks passed.".into() },
            ChatBlock::Fold { title: "CI: checks started".into(), text: "kept shut".into() },
            ChatBlock::InboxReply(InboxReply {
                title: "Pick a bed".into(),
                task: None,
                by: None,
                pressed: Some("North".into()),
                fields: vec![("Depth".into(), "never copied".into())],
                wrote: Some("Leave the south one.".into()),
                dismissed: false,
                the_ask: Some(ask.into()),
            }),
            ChatBlock::StartPrompt { text: "Look after the garden.".into(), images: vec![] },
            ChatBlock::User("<baude-sender name=\"Shed\" host=\"6a78\" host_name=\"shed\" session=\"78a4\" kind=\"bot\">never copied</baude-sender>\n\nThe hose is fixed.".into()),
            ChatBlock::ApiError("API Error: never copied".into()),
            ChatBlock::Interrupted,
        ];
        let mut open: Vec<(String, bool)> = ["bash", "read", "edit", "edits", "write", "grep", "fetch", "agent", "todo", "table", "shell", "search", "failed", "open-0", "mesh"]
            .into_iter()
            .map(|id| (id.to_owned(), false))
            .collect();
        open.extend(["bash", "half", "read", "edit", "write", "grep", "fetch", "agent", "table", "shell", "failed", "long", "open-0"].map(|id| (id.to_owned(), true)));
        open.extend([
            ("run:open-0".to_owned(), false),
            (format!("compaction:{:x}", frontend_gpui::ui::hash(summary)), false),
            (format!("fold:{:x}", frontend_gpui::ui::hash("CI: checks passed\nAll 14 checks passed.")), false),
            (format!("the-ask:{:x}", frontend_gpui::ui::hash(ask)), false),
        ]);
        let mut blocks = Vec::new();
        for (n, block) in kinds.into_iter().enumerate() {
            blocks.push(Arc::new(ChatBlock::User(format!("What's in bed {n}?"))));
            blocks.push(Arc::new(block));
            blocks.push(Arc::new(ChatBlock::Reply(format!("Bed {n} has carrots at the front.\n\nMarigolds run along the path."))));
        }
        (blocks, open)
    }
}
