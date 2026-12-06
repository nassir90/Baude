//! What Meta's conversation draws, as data both frontends lay out (metachat._bubble, metacards.call_widget,
//! tool_card, change_box, setting_box, shown_widget, _ask_card): a message becomes blocks, in the order things
//! happened; each block says what it shows and what its buttons do, in [`MetaCore`] calls.

use std::collections::BTreeSet;

use serde_json::Value;

use super::{
    core::MetaCore,
    forms::{self, FormView},
    journal, settings,
    text::{self, said_value, say},
    tools::{self, ButtonView, RowView},
};
use crate::state::HostItem;

/// A batch of actions' buttons: Keep while any's marked, Undo all of them; Redo once they're undone.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Batch {
    pub ids: Vec<String>,
    pub keep: bool,
    pub undo: bool,
    pub redo: bool,
    /// All undone: what it says is greyed, "Undone: …".
    pub undone: bool,
    pub labels: Vec<String>,
}

impl Batch {
    pub fn of(core: &MetaCore, ids: &[String]) -> Self {
        let acts: Vec<&Value> = ids.iter().filter_map(|i| core.store.action(i)).collect();
        if acts.is_empty() {
            return Self::default();
        }
        let done: Vec<&&Value> = acts.iter().filter(|a| journal::done(a)).collect();
        Self {
            ids: acts.iter().filter_map(|a| a["id"].as_str().map(str::to_owned)).collect(),
            keep: done.iter().any(|a| !journal::kept(a)),
            undo: !done.is_empty(),
            redo: done.is_empty(),
            undone: done.is_empty(),
            labels: acts.iter().filter_map(|a| a["label"].as_str().map(str::to_owned)).collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }
}

/// A chat a change's box lists: its name, what was done to it (added, removed, moved, archived), a note.
#[derive(Clone, Debug)]
pub struct MarkRow {
    pub name: String,
    pub how: String,
    pub note: String,
    /// Still marked in the left bar (done, not kept): painted as it's marked there.
    pub live: bool,
    pub open: Option<HostItem>,
}

/// An edit's hunk: what it replaces, what it puts in.
#[derive(Clone, Debug)]
pub struct Hunk {
    pub old: String,
    pub new: String,
    pub path: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ToolView {
    pub title: String,
    pub summary: String,
    /// running, done, error, interrupted.
    pub state: String,
    /// What it was given (Input, or Code for run_python), and its language.
    pub input: Option<(String, String, &'static str)>,
    /// What it gave back (Output, or Error).
    pub output: Option<(String, String)>,
    pub hunks: Vec<Hunk>,
    pub batch: Batch,
}

/// A setting's row under a reply: to go on adjusting it.
#[derive(Clone, Debug)]
pub struct SettingView {
    pub name: String,
    pub title: String,
    pub note: String,
    pub takes: settings::Takes,
    pub labels: Vec<(String, String)>,
    pub value: Value,
    /// What it was before (Meta changed it), or what it was set to (undone).
    pub subtitle: Option<String>,
    pub tooltip: Option<String>,
    pub batch: Batch,
    /// An access rule's: a row a host (only the hosts it changed, once it's changed).
    pub hosts: Vec<(String, String, String)>,
}

#[derive(Clone, Debug)]
pub enum Block {
    /// Yours: at (its place in the conversation, for revert), its text with its @references.
    User { at: usize, text: String, refs: Vec<(String, usize, usize)>, quote: Option<String> },
    /// What it was told it can't do: small and dim, over what it said.
    Warned(String),
    /// Meta's words (Markdown).
    Prose(String),
    Tool(ToolView),
    /// Chats a call changed: what it did, each chat, the batch's buttons.
    Changes { caption: String, rows: Vec<MarkRow>, batch: Batch, hunks: Vec<Hunk> },
    Setting(SettingView),
    Rows(Vec<RowView>),
    Changelog(Vec<(String, String, String)>),
    Button(ButtonView),
    Form(FormView),
    /// The conversation compacted: its state (running, done, failed), what it said.
    Compaction { state: String, said: String },
    /// A reply that ended in an error.
    Error(String),
    /// A question the user answers: Deny, or its yes.
    Ask { id: u64, text: String, code: Option<String>, yes: String },
}

/// A message, as it's drawn.
#[derive(Clone, Debug)]
pub struct MessageView {
    pub at: usize,
    pub user: bool,
    pub blocks: Vec<Block>,
    /// Hidden by a revert that's tentative.
    pub reverted: bool,
}

fn base(name: &str) -> &str {
    name.strip_prefix("mcp__meta__").unwrap_or(name)
}

/// An Edit's or Write's hunks (Claude Code's own, in Run commands): what's replaced, what's put in.
pub fn call_hunks(it: &Value) -> Vec<Hunk> {
    if it["state"] == "error" {
        return Vec::new();
    }
    let input = &it["input"];
    let path = input["file_path"].as_str().map(str::to_owned);
    match base(it["name"].as_str().unwrap_or("")) {
        "Edit" => vec![Hunk { old: input["old_string"].as_str().unwrap_or("").into(), new: input["new_string"].as_str().unwrap_or("").into(), path }],
        "MultiEdit" => input["edits"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|e| Hunk { old: e["old_string"].as_str().unwrap_or("").into(), new: e["new_string"].as_str().unwrap_or("").into(), path: path.clone() })
            .collect(),
        "Write" => vec![Hunk { old: String::new(), new: input["content"].as_str().unwrap_or("").into(), path }],
        _ => Vec::new(),
    }
}

fn tool_view(core: &MetaCore, it: &Value, batch: Batch) -> ToolView {
    let name = it["name"].as_str().unwrap_or("");
    let b = base(name);
    let mut summary = text::tool_summary(name, &it["input"]);
    let state = it["state"].as_str().unwrap_or("done").to_owned();
    if state == "interrupted" {
        summary = if summary.is_empty() { say("meta.interrupted", &[]) } else { say("meta.call_interrupted", &[("call", &summary)]) };
    }
    if batch.undone && !batch.is_empty() {
        summary = say("meta_actions.undone", &[("action", &summary)]);
    }
    let hunks = call_hunks(it);
    let input = if !hunks.is_empty() || it["input"].as_object().is_none_or(|o| o.is_empty()) {
        None
    } else if b == "run_python" {
        Some((say("meta.code", &[]), it["input"]["code"].as_str().unwrap_or("").to_owned(), "python"))
    } else {
        Some((say("meta.input", &[]), serde_json::to_string_pretty(&it["input"]).unwrap_or_default(), "json"))
    };
    let output = it["result"].as_str().filter(|r| !r.is_empty()).map(|r| {
        (if state == "error" { say("meta.error", &[]) } else { say("meta.output", &[]) }, r.to_owned())
    });
    let _ = core;
    ToolView { title: text::tool_title(name), summary, state, input, output, hunks, batch }
}

fn mark_rows(core: &MetaCore, ids: &[String]) -> Vec<MarkRow> {
    let mut out = Vec::new();
    for id in ids {
        let Some(a) = core.store.action(id) else { continue };
        let live = journal::done(a) && !journal::kept(a);
        for m in a["marks"].as_array().into_iter().flatten() {
            let (kind, key, how) = (m[0].as_str().unwrap_or(""), m[1].as_str().unwrap_or(""), m[2].as_str().unwrap_or(""));
            if kind != "chat" {
                continue;
            }
            let found = tools::find_chat(core, key);
            let ghost = journal::parts(a)
                .iter()
                .flat_map(|p| p["redo"]["infos"].as_array().cloned().unwrap_or_default())
                .find(|i| i["id"] == key)
                .and_then(|i| i["title"].as_str().map(str::to_owned));
            let name = found.as_ref().map(|c| c.title.clone()).or(ghost).unwrap_or_else(|| key.chars().take(8).collect());
            out.push(MarkRow {
                name,
                how: how.to_owned(),
                note: m[3].as_str().unwrap_or("").to_owned(),
                live,
                open: found.map(|c| c.item()),
            });
        }
    }
    out
}

fn setting_view(core: &MetaCore, spec: &Value, batch: Batch) -> Option<SettingView> {
    let st = core.settings.current();
    let name = spec["name"].as_str()?;
    let s = settings::find(&st, &core.window, name)?;
    let value = settings::value(&st, name, &core.window).unwrap_or(Value::Null);
    let (mut subtitle, mut tooltip) = (None, None);
    if let Some(a) = batch.ids.first().and_then(|i| core.store.action(i)) {
        tooltip = Some(say("meta_actions.by_meta", &[("action", a["label"].as_str().unwrap_or(""))]));
        subtitle = Some(if journal::done(a) {
            say("meta_actions.was", &[("value", &said_value(&a["undo"]["value"]))])
        } else {
            say("meta_actions.set_undone", &[("value", &said_value(&a["redo"]["value"]))])
        });
    }
    let hosts = match name.strip_prefix("access_") {
        Some(rule) => tools::access_rows(core, rule, spec["where"].as_str()),
        None => Vec::new(),
    };
    Some(SettingView {
        name: name.to_owned(),
        title: s.title.clone(),
        note: s.note.clone(),
        takes: s.takes.clone(),
        labels: s.labels.clone(),
        value,
        subtitle,
        tooltip,
        batch,
        hosts,
    })
}

fn shown(core: &MetaCore, spec: &Value, out: &mut Vec<Block>) {
    match spec["kind"].as_str().unwrap_or("") {
        "form" => out.push(Block::Form(forms::view(core, spec))),
        "setting" => {
            if let Some(v) = setting_view(core, spec, Batch::default()) {
                out.push(Block::Setting(v));
            }
        }
        "chats" => {
            let items: Vec<String> = spec["items"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect();
            let rows: Vec<RowView> = items.iter().filter_map(|i| tools::chats_rows(core, std::slice::from_ref(i)).ok()).flatten().take(12).collect();
            if !rows.is_empty() {
                out.push(Block::Rows(rows));
            }
        }
        "changelog" => out.push(Block::Changelog(tools::changelog(5))),
        "button" => {
            let items: Vec<String> = spec["items"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect();
            if let Ok(b) = tools::button(core, spec["action"].as_str().unwrap_or(""), &items) {
                out.push(Block::Button(b));
            }
        }
        _ => {}
    }
}

/// What a call shows in a reply: a setting changed, its row (setting_box); chats changed, a box listing them
/// (change_box); show's UI alone; else a tool card. Whether it holds what the call showed.
fn call_blocks(core: &MetaCore, it: &Value, fresh: &[String], out: &mut Vec<Block>) -> bool {
    let b = base(it["name"].as_str().unwrap_or(""));
    let batch = Batch::of(core, fresh);
    if it["state"] != "error" {
        let first = it["shown"].as_array().and_then(|s| s.first());
        if b == "set_setting"
            && let Some(spec) = first
            && let Some(v) = setting_view(core, spec, batch.clone())
        {
            out.push(Block::Setting(v));
            return true;
        }
        if matches!(b, "show" | "open_form" | "fill_form") {
            return false;
        }
        let marked = fresh.iter().filter_map(|i| core.store.action(i)).any(|a| a["marks"].as_array().is_some_and(|m| !m.is_empty()));
        if marked {
            let caption = batch.labels.join("; ");
            let caption = if batch.undone { say("meta_actions.undone", &[("action", &caption)]) } else { caption };
            out.push(Block::Changes { caption, rows: mark_rows(core, fresh), batch, hunks: call_hunks(it) });
            return false;
        }
    }
    out.push(Block::Tool(tool_view(core, it, batch)));
    false
}

/// A message's blocks (metachat._bubble).
pub fn message(core: &MetaCore, at: usize, m: &Value) -> MessageView {
    let mut blocks = Vec::new();
    if m["role"] == "user" {
        let text = m["text"].as_str().unwrap_or("").to_owned();
        let known: BTreeSet<String> = m["refs"].as_array().into_iter().flatten().filter_map(|r| r["surface"].as_str().map(str::to_owned)).collect();
        let refs = text::refs_in(&text).into_iter().filter(|r| known.contains(&r.0)).collect();
        let quote = m["quote"].as_str().map(|q| {
            let line = q.split_whitespace().collect::<Vec<_>>().join(" ");
            if line.chars().count() > 400 { format!("{}…", line.chars().take(400).collect::<String>()) } else { line }
        });
        blocks.push(Block::User { at, text, refs, quote });
        return MessageView { at, user: true, blocks, reverted: false };
    }
    for w in m["warned"].as_array().into_iter().flatten().filter_map(Value::as_str) {
        blocks.push(Block::Warned(w.to_owned()));
    }
    let items: Vec<Value> = match m["items"].as_array() {
        Some(i) => i.clone(),
        None => m["text"].as_str().filter(|t| !t.is_empty()).map(|t| vec![serde_json::json!({"kind": "text", "text": t})]).unwrap_or_default(),
    };
    let mut drawn: BTreeSet<String> = BTreeSet::new();
    let error = m["error"] == true;
    for it in &items {
        match it["kind"].as_str().unwrap_or("") {
            "text" if !error => {
                let t = it["text"].as_str().unwrap_or("").trim();
                if !t.is_empty() {
                    blocks.push(Block::Prose(t.to_owned()));
                }
            }
            "compact" => blocks.push(compaction(it)),
            "tool" => {
                let ids: Vec<String> = it["actions"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect();
                let fresh: Vec<String> = ids.iter().filter(|i| !drawn.contains(*i)).cloned().collect();
                if !ids.is_empty() && fresh.is_empty() {
                    if !call_hunks(it).is_empty() {
                        blocks.push(Block::Tool(tool_view(core, it, Batch::default())));
                    }
                } else {
                    drawn.extend(ids);
                    if call_blocks(core, it, &fresh, &mut blocks) {
                        continue;
                    }
                }
                for s in it["shown"].as_array().into_iter().flatten() {
                    shown(core, s, &mut blocks);
                }
            }
            _ => {}
        }
    }
    if error {
        blocks.push(Block::Error(m["text"].as_str().unwrap_or("").to_owned()));
    } else if items.is_empty() && m["actions"].is_null() && m["shown"].is_null() {
        blocks.push(Block::Prose(m["text"].as_str().filter(|t| !t.is_empty()).unwrap_or("…").to_owned()));
    }
    MessageView { at, user: false, blocks, reverted: false }
}

fn compaction(it: &Value) -> Block {
    let state = it["state"].as_str().unwrap_or("running").to_owned();
    let said = match state.as_str() {
        "running" => say("compaction.running", &[]),
        "done" => say("compaction.compacted", &[]),
        _ => it["error"].as_str().map_or_else(|| say("compaction.failed", &[]), |e| say("compaction.failed_because", &[("error", e)])),
    };
    Block::Compaction { state, said }
}

/// The turn going, as it's drawn so far, with its questions at its end.
pub fn live(core: &MetaCore) -> Option<MessageView> {
    let turn = core.turn.as_ref()?;
    let mut m = serde_json::json!({"role": "meta", "text": turn.text(), "items": turn.items, "actions": turn.actions});
    if !turn.warned.is_empty() {
        m["warned"] = serde_json::json!(turn.warned);
    }
    let mut v = message(core, core.store.messages.len(), &m);
    if turn.items.is_empty() {
        v.blocks.retain(|b| !matches!(b, Block::Prose(t) if t == "…"));
    }
    for a in &core.asks {
        v.blocks.push(Block::Ask { id: a.id, text: a.text.clone(), code: a.code.clone(), yes: a.yes.clone() });
    }
    Some(v)
}

/// The whole conversation: each message, the turn going last; those a tentative revert hides marked so.
pub fn conversation(core: &MetaCore) -> Vec<MessageView> {
    let hide_from = core.reverting.as_ref().map(|r| r.at);
    let mut out: Vec<MessageView> = core
        .store
        .messages
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let mut v = message(core, i, m);
            v.reverted = hide_from.is_some_and(|h| i >= h);
            v
        })
        .collect();
    if let Some(l) = live(core) {
        out.push(l);
    }
    out
}

/// The changes bar over the box: the turn's (and earlier) changes still marked, Keep all and Undo all.
pub fn changes_bar(core: &MetaCore) -> Option<(String, usize)> {
    let unkept = core.unkept();
    if unkept.is_empty() {
        return None;
    }
    let n: usize = unkept.iter().filter_map(|i| core.store.action(i)).map(|a| a["marks"].as_array().map_or(0, Vec::len)).sum();
    Some((text::say_n("meta.changes", n.max(1), &[]), n))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn edit_hunks() {
        let it = json!({"kind": "tool", "name": "Edit", "state": "done", "input": {"file_path": "/a", "old_string": "x", "new_string": "y"}});
        let h = call_hunks(&it);
        assert_eq!(h.len(), 1);
        assert_eq!((h[0].old.as_str(), h[0].new.as_str()), ("x", "y"));
        assert!(call_hunks(&json!({"name": "Edit", "state": "error", "input": {}})).is_empty());
    }
}
