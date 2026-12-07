//! Meta, the helper that operates the app (meta.py, metachat.py, metacards.py, metatools.py, metaagent.py,
//! metalook.py, baudemeta.py): one conversation for the app, kept in meta.json beside the Python app's (the same
//! format, so both read it), each window's Claude Code session behind it, its tools coming in on a Unix socket of the
//! app's through the relay Claude Code runs as Meta's MCP server (baude_mcp::relay). Every change it makes is an
//! action in a journal, undone and done again from its card.
//!
//! Frontend-free: a window holds a [`MetaCore`](core::MetaCore), feeds it the [`Event`](core::Event)s its channel
//! brings, draws what [`view`] says, and does what it leaves in its effects (open a chat, a toast, a notification).

pub mod agent;
pub mod core;
pub mod forms;
pub mod journal;
pub mod settings;
pub mod setup;
pub mod socket;
pub mod store;
pub mod text;
pub mod tools;
pub mod view;

pub use self::core::{Effect, Event, MetaCore, WindowInfo};

/// Its name, as the app says it.
pub const NAME: &str = "Meta";
/// Its model, unless settings.json's meta_model says another.
pub const MODEL: &str = "haiku";
/// The most lines of Python run_python runs.
pub const CODE_LINES: usize = 10;
/// Claude Code's own tools that only read.
pub const READ_TOOLS: [&str; 3] = ["Read", "Grep", "Glob"];
/// Claude Code's own that act, on Claude's models with Run commands on, in its Auto mode.
pub const COMMAND_TOOLS: [&str; 5] = ["Bash", "Edit", "Write", "WebFetch", "WebSearch"];
/// Those of them that write files.
pub const EDIT_TOOLS: [&str; 2] = ["Edit", "Write"];
/// Characters of a referenced file's or chat's text put in with a message.
pub const REF_LIMIT: usize = 20_000;
/// Of what was said before a session started, with its first message.
pub const EARLIER_LIMIT: usize = 16_000;
/// A token's characters, at the fewest.
pub const CHARS_PER_TOKEN: usize = 3;
/// An @name's colour (the notes' colour for one).
pub const REF_COLOR: &str = "#2f8f72";
/// Messages and actions kept in meta.json, each.
pub const KEEP: usize = 400;
/// Conversations rotated away, kept.
pub const PAST_KEEP: usize = 20;
/// Seconds a question to the user waits for an answer before it's a no.
pub const CONFIRM_WAIT: u64 = 600;
/// Seconds since a chat's transcript was written before delete_chats takes it.
pub const DELETE_QUIET: f64 = 600.0;

/// A scene's --do that's Meta's (each frontend's Meta scene step): meta-shell, shell-type:TEXT, type:TEXT, busy[:TEXT],
/// reply:TEXT, form:NAME, act:GROUP, send:TEXT, select-all. (The Inbox's have a plain reply: Meta's always says what.)
pub fn scene_step(what: &str) -> bool {
    match what.split_once(':') {
        Some((name, _)) => matches!(name, "shell-type" | "type" | "busy" | "reply" | "form" | "act" | "send"),
        None => matches!(what, "meta-shell" | "busy" | "select-all"),
    }
}
