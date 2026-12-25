//! Meta, the helper in the app's right bar: a Claude chat its host
//! runs (start's system and as_meta), whose tools are the app's own (start's app_tools: one MCP server, "app", relayed
//! to the app by its host, answered here). Here: what it's started with, the index it reads the
//! app through (its parts, opened in full with app_index), the settings it may change, its tools' calls, and the
//! actions they make, each undone and done again by its id. What a head draws (the conversation, the actions under a
//! reply, a setting's row, a highlighted chat) is the head's: it's told through Env.

use std::{
    cell::RefCell,
    sync::atomic::{AtomicBool, Ordering},
};

use baude_mcp::server::{Tool, ToolResult};
use baude_wire::types as wire;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    copy::say,
    history::{ChatBlock, ChatHistory},
    network::Network,
    panes::LayoutSpec,
    resend::Sent,
    state::{AppState, HostItem, Settings},
};

pub use baude_mcp::server::{RpcId, result_line};

/// The app's tool server's name, as the chat's claude knows it (mcp__app__*).
pub const SERVER: &str = "app";
/// Its tools (tools/meta.json: Meta's own).
const TOOLS: &str = include_str!("../tools/meta.json");
/// The most of a chat read_chat gives, from its end.
const READ_MOST: usize = 12_000;
/// The most app_index gives.
const INDEX_MOST: usize = 12_000;

/// An id for something said to Meta (say_to), its message's uuid.
pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// What's said to Meta sent, by the id it has (outbox): its chat started with it (the new chat's id then), or sent to
/// the chat it has (shown at once, as the host tells its other windows: it doesn't tell the one that sent it).
pub async fn say_to(
    network: Network,
    host: String,
    id: Option<String>,
    start: Option<wire::Start>,
    chat: Option<HostItem>,
    text: String,
) -> Result<Option<String>, String> {
    let id = id.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let sent = Sent { host: &host, id: &id, again: false, needs_once: start.is_some() };
    if let Some(mut start) = start {
        start.start_key = Some(id.clone());
        let asked = AtomicBool::new(false);
        let started = network.answered(sent, |client, _| {
            let (start, again) = (start.clone(), asked.swap(true, Ordering::Relaxed));
            async move {
                let started: wire::Started = client.call(&start).await?;
                // (started the first time, on a connection that's gone: its tools are this one's now)
                if again && let Some(chat) = &started.session { client.attach_app_tools(&chat.id).await?; }
                Ok(started)
            }
        });
        return Ok(started.await.map_err(|e| e.to_string())?.session.map(|s| s.id));
    }
    let Some(chat) = chat else { return Ok(None) };
    let after = network.length(&chat.host, &chat.id);
    network.answered(sent, |client, _| {
        let (chat, id, text) = (chat.id.clone(), id.clone(), text.clone());
        async move { client.send_chat_as(&chat, &id, &text, &[]).await }
    }).await.map_err(|e| e.to_string())?;
    network.said_with(&chat.host, &chat.id, &id, &text, &[], after);
    Ok(None)
}

/// The main area's panes as the layout tool says them.
#[derive(Serialize)]
pub struct Layout {
    pub layout: LayoutSpec,
    /// The pane with the keys.
    pub focused: String,
    pub hosts: Vec<String>,
}

/// Meta's tools, as tools/list says them.
pub fn tools() -> Vec<Tool> {
    baude_mcp::server::listed(TOOLS, None)
}

/// What a head does for Meta that only it can: draw.
pub trait Env {
    fn frame(&self, _args:&Value)->Result<String,String>{Err("This frontend does not support frames".into())}
    /// The main area's panes as they're laid out now, the one with the keys, and the hosts a new one can be on.
    fn layout(&self) -> Result<Layout, String> {
        Err("This frontend has no panes".into())
    }
    /// The panes laid out so (chats by their whole ids): the layout before, and as it is now; all of it or none.
    fn set_layout(&self, _spec: &LayoutSpec) -> Result<(LayoutSpec, LayoutSpec), String> {
        Err("This frontend has no panes".into())
    }
    /// Settings changed by Meta: written (the file's watched: every window takes it).
    fn update_settings(&self, change: &mut dyn FnMut(&mut Settings)) -> Result<(), String>;
    /// The chats pointed out in the left bar, changing nothing (none: the highlight let go of).
    fn highlight(&self, chats: &[HostItem]);
    /// UI under Meta's reply: a setting's row ("setting:<name>"), or chats as rows to click ("chats", items).
    fn show(&self, what: &str, items: &[HostItem]);
    /// A capability's access rules' rows, one for each of these hosts, for the user to change.
    fn show_access(&self, _capability: &str, _hosts: &[crate::host_filter::HostChoice], _now: Option<crate::access_rules::State>) {}
    /// One of the app's forms brought up under Meta's reply (open_form): its id, name and values as it opens, drawn
    /// for the user to finish and submit (crate::meta_forms).
    fn open_form(&self, _id: &str, _name: &str, _values: &crate::meta_forms::Values) -> Result<(), String> {
        Err("This frontend has no forms yet".into())
    }
    /// Values put in a form that's up (fill_form): its name and values now, or why not (none such, submitted).
    fn fill_form(&self, _id: &str, _values: &crate::meta_forms::Values) -> Result<(String, crate::meta_forms::Values), String> {
        Err("This frontend has no forms yet".into())
    }
    /// A question put to the user under Meta's reply, before what can't be undone: whether they pressed button. None
    /// where the head can't ask, or Meta's stopped before they've answered.
    fn confirm<'a>(&'a self, _question: &str, _button: &str) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<bool>> + 'a>> {
        Box::pin(std::future::ready(None))
    }
    /// A question's no longer waited for: any such are taken away.
    fn unasked(&self) {}
    /// Whether the user stopped Meta since it was last asked something.
    fn stopped(&self) -> bool {
        false
    }
    /// The theme shown for a look in place of Settings' (preview_theme); None: Settings' is.
    fn previewed(&self) -> Option<String> {
        None
    }
    /// An installed theme drawn in this app's windows, Settings left as it is (None: Settings' again), or why it can't be.
    fn preview_theme(&self, _name: Option<&str>) -> Result<(), String> {
        Err("This frontend can't show a theme".into())
    }
    /// A theme's files written, or taken away: drawn again where it's the one shown.
    fn theme_written(&self, _name: &str) {}
    /// Something going on in the background: Meta's told how it went (meta_models::over) with a later message.
    fn watch(&self, _job: crate::meta_models::Job) {}
}

/// Meta's system prompt (start's system): who it is, how it works, and (commands on) the part about commands.
pub fn system_prompt(app: &str, commands: bool) -> String {
    let mut out = say(
        "meta_prompt.system",
        &[("name", say("meta_settings.title", &[]).into()), ("app", app.into()), ("what", say("meta_prompt.what_baude", &[]).into())],
    );
    if commands {
        out.push_str("\n\n");
        out.push_str(&say("meta_prompt.commands", &[]));
    }
    out
}

/// Meta's model (Settings → Meta), or why Meta doesn't run on it.
pub(crate) fn runnable(settings: &Settings) -> Result<String, String> {
    let model = crate::meta_settings::model(settings);
    if crate::models::runs_on(&model) == "antigravity" {
        return Err(say("meta_prompt.not_antigravity", &[("model", crate::models::unlisted_name(&model).into())]));
    }
    Ok(model)
}

/// Claude Code's own tools Meta acts with (Run commands).
const COMMAND_TOOLS: [&str; 6] = ["Bash", "PowerShell", "Edit", "Write", "WebFetch", "WebSearch"];
/// Those Meta never has: a question's asked in its reply, its plan is its answer, and it starts agents with the app's
/// own tools, where the user sees them.
const NOT_METAS: [&str; 16] = [
    "AskUserQuestion", "EnterPlanMode", "ExitPlanMode", "NotebookEdit", "Agent", "Task", "Skill", "EnterWorktree", "ExitWorktree",
    "CronCreate", "CronDelete", "CronList", "ScheduleWakeup", "SendMessage", "Workflow", "Monitor",
];

/// The tools a Meta on model isn't given (start's disallowed_tools): Claude Code's, but those that read and, with
/// commands, COMMAND_TOOLS. None on other programs: theirs only read (the host's to see to).
pub fn withheld(model: &str, commands: bool) -> Option<Vec<String>> {
    let acts: &[&str] = if commands { &[] } else { &COMMAND_TOOLS };
    (crate::models::runs_on(model) == "claude").then(|| NOT_METAS.iter().chain(acts).map(|t| (*t).to_owned()).collect())
}

/// What Meta's chat is started with: its model and effort (Settings → Meta), the app's tools relayed back to this
/// head, its prompt and the app's index with the user's first message. (Not as_meta: that marks a message Meta sends
/// another chat, said to it as from Meta, not from its user.)
pub fn start(settings: &Settings, app_state: &AppState, cwd: &str, said: &str) -> Result<wire::Start, String> {
    let model = runnable(settings)?;
    // (a local model only reads: it runs no commands)
    let commands = crate::meta_settings::runs_commands(settings);
    Ok(wire::Start {
        op: wire::StartOp::Value,
        cwd: Some(cwd.to_owned()),
        disallowed_tools: withheld(&model, commands),
        model: Some(Some(model)),
        effort: settings.meta_effort.clone().filter(|e| !e.is_empty() && e != "default").map(Some),
        // A Realtime call needs a destination before the first utterance.
        // Sending an index alone would launch an unrelated agent turn.
        prompt: (!said.is_empty()).then(|| first_message(settings, app_state, said)),
        app_tools: Some(vec![SERVER.to_owned()]),
        system: Some(system_prompt("Baude", commands)),
        mode: Some(Some(if commands { "auto" } else { "default" }.to_owned())),
        title: Some(Some(say("meta_settings.title", &[]))),
        attach: Some(true),
        ..Default::default()
    })
}

/// Older hosts reject the app relay before the agent sees the message.
pub fn start_error(error: String) -> String {
    if error.contains("app_tools require a provider adapter")
        || error.contains("app_tools are a head's, for a claude here")
        || error.contains("app_tools require Claude or the Codex Meta relay")
        || error.starts_with("system: claude's, not ")
    {
        "Update and restart the Baude daemon on this host to use Meta with this model.".into()
    } else {
        error
    }
}

/// The user's first message to a new conversation: what they said, then the index (after it: a message that starts
/// with a tag is read as the host's, not theirs, and not shown as said).
pub fn first_message(settings: &Settings, app: &AppState, said: &str) -> String {
    let index = format!("<app_index>\n{}\n</app_index>", index_text(settings, app));
    fresh_prompt(settings, app, said, &index)
}

/// Record has no context meter. Save the actual model limit before
/// releasing the session, without carrying its used tokens forward.
pub fn remember_limit(app: &AppState, chat: &HostItem) {
    let Some(session) = app.session(chat) else { return };
    let Some(usage) = session.context.as_ref().and_then(Option::as_ref) else { return };
    let model = session.model.as_ref().and_then(Option::as_deref)
        .map(str::to_owned).unwrap_or_else(|| crate::meta_settings::model(&app.settings));
    remember_usage(&model, usage);
}

fn remember_usage(model: &str, usage: &wire::ContextUsage) {
    if let Some(limit) = usage.max_tokens.as_ref().and_then(Option::as_ref).and_then(baude_wire::Integer::as_i64) {
        crate::chat::windows::remember(model, limit);
    }
}

/// A fresh conversation has no carried history. The daemon owns the actual
/// usage count. Use the last known window only to decide whether to append
/// optional app context, never to reject or truncate the user's first turn.
pub(crate) fn fresh_prompt(settings: &Settings, app: &AppState, said: &str, extra: &str) -> String {
    let model = crate::meta_settings::model(settings);
    let info = app.hosts.here_alive().and_then(|r| r.info.as_ref());
    let listed = info.and_then(|info| crate::provider_picker::window(info, &model));
    with_room(said, extra, crate::chat::windows::likely(&model, listed))
}

fn with_room(said: &str, extra: &str, window: Option<u64>) -> String {
    if let Some(limit) = window.filter(|n| *n > 0) {
        // Meta's weight estimate counts three ASCII characters or one
        // non-ASCII character per token. Include the separating newlines.
        let weight = |s: &str| s.chars().map(|c| if c.is_ascii() { 1 } else { 3 }).sum::<u64>();
        if (weight(said) + 2 + weight(extra)).div_ceil(3) > limit {
            return said.to_owned();
        }
    }
    format!("{said}\n\n{extra}")
}

/// What the user said, of a message Meta was sent (its index taken off the first's end).
pub fn said_of(text: &str) -> String {
    crate::history::strip_app_index(text)
}

// ---- the link: the app's tool server, answering what the host relays of Meta's chat

/// What the app does with a line the host relayed: send a line back (an answer said at once), or run a tool and send
/// its result (result_line) once it has one.
#[derive(Debug, PartialEq)]
pub enum LinkOut {
    Send { host: String, conn: u64, line: String },
    Call { host: String, conn: u64, id: baude_mcp::server::RpcId, tool: String, args: Value },
}

/// Meta's chat's relays (its claude's app server, opened by its host), answered here: which chat they're for, and
/// which are open on which host.
#[derive(Default)]
pub struct Link {
    /// Meta's chat (its host and id), once it's started.
    pub chat: RefCell<Option<HostItem>>,
    /// Every relay its host has said is open, (host, number) -> (its chat, its server's name): whose it is decided as
    /// a line comes (an open can come before the chat's start is answered); a number opened again is the new one's.
    open: RefCell<std::collections::BTreeMap<(String, u64), (Option<String>, Option<String>)>>,
    tools: std::sync::OnceLock<Vec<Tool>>,
    bot_tools: std::sync::OnceLock<Vec<Tool>>,
    /// Another app's own tools and its title, in place of Baude's (Record's Meta: record::meta's), with no voice or
    /// frames of Baude's.
    own: Option<(Vec<Tool>, &'static str)>,
}

impl Link {
    /// A link answering another app's tools as Meta's app server (Record's: record::meta::tools()), its title said.
    pub fn of_tools(tools: Vec<Tool>, title: &'static str) -> Self {
        Self { own: Some((tools, title)), ..Default::default() }
    }

    /// A host's relayed event: what to do with it (none: it isn't Meta's).
    pub fn take(&self, app: &AppState, host: &str, event: &crate::state::AppToolEvent) -> Vec<LinkOut> {
        use crate::state::AppToolKind;
        match event.kind {
            AppToolKind::Open => {
                self.open.borrow_mut().insert((host.to_owned(), event.conn), (event.session.clone(), event.name.clone()));
                Vec::new()
            }
            AppToolKind::Close => {
                self.open.borrow_mut().remove(&(host.to_owned(), event.conn));
                Vec::new()
            }
            // (an answer that came after its call was failed: nothing of Meta's waits on one)
            AppToolKind::Late => Vec::new(),
            AppToolKind::Line => {
                let ours = self.open.borrow().get(&(host.to_owned(), event.conn)).is_some_and(|(session, name)| {
                    name.as_deref() == Some(SERVER)
                        && self.chat.borrow().as_ref().is_some_and(|c| c.host == host && Some(&c.id) == session.as_ref())
                });
                let frames=self.open.borrow().get(&(host.to_owned(), event.conn)).and_then(|(session,name)|{
                    if matches!(name.as_deref(), Some("frames" | "voice")) {session.clone()}else{None}
                });
                // (another app's own tools: its calls and its answers, nothing of Baude's voice or frames)
                if let Some((tools, title)) = &self.own {
                    if !ours {
                        return Vec::new();
                    }
                    let server = baude_mcp::server::Server { name: SERVER, title, tools };
                    return match server.step(event.line.as_deref().unwrap_or_default().as_bytes()) {
                        baude_mcp::server::Step::Reply(line) => vec![LinkOut::Send { host: host.to_owned(), conn: event.conn, line }],
                        baude_mcp::server::Step::Call { id, tool, args } => {
                            vec![LinkOut::Call { host: host.to_owned(), conn: event.conn, id, tool, args }]
                        }
                        baude_mcp::server::Step::Cancel(_) | baude_mcp::server::Step::Nothing => Vec::new(),
                    };
                }
                if !ours && frames.is_none(){return Vec::new()}
                let all=self.tools.get_or_init(tools);
                let voice_only = self.open.borrow().get(&(host.to_owned(), event.conn))
                    .is_some_and(|(_, name)| name.as_deref() == Some("voice"));
                let tools=if voice_only {
                    let Some(tool) = all.iter().find(|t| t.name == "voice") else { return Vec::new() };
                    std::slice::from_ref(tool)
                } else if frames.is_some(){
                    self.bot_tools.get_or_init(|| all.iter()
                        .filter(|t| matches!(t.name.as_str(), "frame" | "voice"))
                        .cloned().collect()).as_slice()
                }else{all.as_slice()};
                let server = baude_mcp::server::Server { name: if ours{SERVER}else if voice_only{"voice"}else{"frames"}, title: "Baude", tools };
                match server.step(event.line.as_deref().unwrap_or_default().as_bytes()) {
                    baude_mcp::server::Step::Reply(line) => vec![LinkOut::Send { host: host.to_owned(), conn: event.conn, line }],
                    baude_mcp::server::Step::Call { id, tool, args } => {
                        if tool == "voice" {
                            let caller = if let Some(session) = &frames {
                                HostItem { host: host.into(), id: session.clone() }
                            } else if let Some(item) = self.chat.borrow().clone() {
                                item
                            } else {
                                return Vec::new();
                            };
                            let result = match crate::voice_route::voice_tool(app, &caller, ours, &args) {
                                Ok(message) => text(message),
                                Err(message) => error(message),
                            };
                            return vec![LinkOut::Send { host: host.into(), conn: event.conn, line: result_line(&id, &result) }];
                        }
                        if let Some(session) = frames && (voice_only || tool != "frame" || !crate::voice_route::controls_frames(host, &session)) {
                            return vec![LinkOut::Send{host:host.to_owned(),conn:event.conn,line:result_line(&id,&error("Only the active voice bot can control frames"))}]
                        }
                        vec![LinkOut::Call { host: host.to_owned(), conn: event.conn, id, tool, args }]
                    }
                    baude_mcp::server::Step::Cancel(_) | baude_mcp::server::Step::Nothing => Vec::new(),
                }
            }
        }
    }
}

/// A line sent to a relay of the app's tools on host (an answer, or a call's result: result_line's).
pub async fn send_line(network: &Network, host: &str, conn: u64, line: &str) -> Result<(), String> {
    let client = network.client(host).ok_or_else(|| say("meta_prompt.host_away", &[("host", host.into())]))?;
    let msg = wire::Mcp { op: wire::McpOp::Value, conn: Some(baude_wire::Integer::from(conn as i64)), line: Some(line.trim_end().to_owned()) };
    client.send(&msg).await.map_err(|e| e.to_string())
}

// ---- the index

/// A chat as Meta names it: its id's first 8 (as the index lists it).
fn short(id: &str) -> &str {
    id.char_indices().nth(8).map_or(id, |(at, _)| &id[..at])
}

/// Every chat the app knows, with its host's name: newest first.
fn all_chats(app: &AppState) -> Vec<(String, String, &wire::Session)> {
    let mut out: Vec<(String, String, &wire::Session)> = app
        .hosts
        .remotes
        .iter()
        .flat_map(|(key, remote)| {
            let name = remote.label().unwrap_or(key).to_owned();
            remote.chats.iter().map(move |c| (key.clone(), name.clone(), c))
        })
        .collect();
    out.sort_by(|a, b| crate::desktop::last_used(b.2).total_cmp(&crate::desktop::last_used(a.2)));
    out
}

/// The chat Meta named: by its short id (or its whole id), else by its title (one that says it exactly, any case).
fn find_chat(app: &AppState, named: &str) -> Result<HostItem, String> {
    let named = named.trim();
    let chats = all_chats(app);
    let mut found: Vec<&(String, String, &wire::Session)> =
        chats.iter().filter(|(_, _, c)| !named.is_empty() && (c.id == named || short(&c.id) == named)).collect();
    if found.is_empty() {
        found = chats.iter().filter(|(_, _, c)| crate::desktop::chat_title(c).eq_ignore_ascii_case(named)).collect();
    }
    match &found[..] {
        [(host, _, c)] => Ok(HostItem { host: host.clone(), id: c.id.clone() }),
        [] => Err(say("meta_prompt.no_chat", &[("chat", named.into())])),
        many => Err(say(
            "meta_prompt.which_chat",
            &[("chat", named.into()), ("ids", many.iter().map(|(_, h, c)| format!("{} ({h})", c.id)).collect::<Vec<_>>().join(", ").as_str().into())],
        )),
    }
}

/// Every subagent running in a chat the app knows, oldest first: its chat, its host's name, that chat's listing, and it.
fn running_subagents(app: &AppState) -> Vec<(HostItem, String, &wire::Session, &wire::Subagent)> {
    let mut out: Vec<_> = all_chats(app)
        .into_iter()
        .flat_map(|(key, host, c)| {
            let item = HostItem { host: key, id: c.id.clone() };
            c.running_subagents.iter().flatten().map(move |a| (item.clone(), host.clone(), c, a))
        })
        .collect();
    let since = |a: &wire::Subagent| a.since.as_ref().and_then(serde_json::Number::as_f64).unwrap_or(0.);
    out.sort_by(|a, b| since(a.3).total_cmp(&since(b.3)));
    out
}

/// A part of the index: its rows, a line each.
fn section(settings: &Settings, app: &AppState, part: &str) -> Option<Vec<String>> {
    Some(match part {
        "settings" => SETTINGS
            .iter()
            .map(|s| {
                let title = say(s.title, &[]);
                format!("{} = {} ({}) · {title}{}", s.name, (s.get)(settings), s.takes.said(), s.note.map(|n| format!(" · {n}")).unwrap_or_default())
            })
            .collect(),
        "chats" => {
            let assigned = settings.chat_groups.clone().unwrap_or_default();
            all_chats(app)
                .into_iter()
                .map(|(_, host, c)| {
                    let group = assigned.get(&c.id).cloned().or_else(|| c.group.clone().flatten()).filter(|g| !g.is_empty());
                    let folder = c.cwd.clone().flatten().unwrap_or_default();
                    let mut line = format!("{} {} · {folder}", short(&c.id), Value::from(crate::desktop::chat_title(c)));
                    if let Some(g) = group {
                        line += &format!(" · group {g}");
                    }
                    line += &format!(" · {host}");
                    if c.archived == Some(true) {
                        line += " · archived";
                    }
                    line
                })
                .collect()
        }
        "subagents" => running_subagents(app)
            .into_iter()
            .map(|(item, host, chat, agent)| {
                let what = agent.what.clone().filter(|w| !w.is_empty()).unwrap_or_else(|| say("side_panel.subagent", &[]));
                let mut line = format!("{} {}", agent.id, Value::from(what));
                if let Some(kind) = &agent.kind {
                    line += &format!(" · {kind}");
                }
                line += &format!(" · chat {} {}", short(&item.id), Value::from(crate::desktop::chat_title(chat)));
                if let Some(parent) = &agent.parent {
                    line += &format!(" · started by {parent}");
                }
                line + &format!(" · {host}")
            })
            .collect(),
        "groups" => crate::desktop::filter_groups(app, settings).into_iter().collect(),
        "hosts" => app.hosts.remotes.iter().map(|(key, r)| r.label().unwrap_or(key).to_owned()).collect(),
        "forms" => crate::meta_forms::FORMS.iter().map(|(name, what)| format!("{name}: {what}")).collect(),
        "buttons" => BUTTONS.iter().map(|(action, does)| format!("button:{action} · {does}")).collect(),
        _ => return None,
    })
}

const PARTS: [&str; 7] = ["settings", "chats", "subagents", "groups", "hosts", "forms", "buttons"];

/// The buttons show offers (button:<action>): what each does.
const BUTTONS: [(&str, &str); 2] = [
    ("trash", "Move to Trash… a chat (items: its id), to the system's trash or its host's; asks first, and can't be undone here"),
    ("host", "Open a host (items: its name): the left bar lists its chats, and New session's on it"),
];

/// The light index, with the first message: the settings, how many chats, and the parts to open.
pub fn index_text(settings: &Settings, app: &AppState) -> String {
    let parts = PARTS.join(", ");
    let mut lines = vec![say("meta_prompt.index_head", &[("parts", parts.as_str().into())])];
    lines.push(format!("settings: {}", SETTINGS.iter().map(|s| format!("{}={}", s.name, (s.get)(settings))).collect::<Vec<_>>().join(" ")));
    let chats = all_chats(app);
    lines.push(format!("chats: {} (newest: {})", chats.len(), chats.iter().take(5).map(|(_, _, c)| format!("{} {}", short(&c.id), Value::from(crate::desktop::chat_title(c)))).collect::<Vec<_>>().join(", ")));
    lines.join("\n")
}

fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_owned();
    }
    let tail: String = text.chars().rev().take(most).collect::<Vec<_>>().into_iter().rev().collect();
    format!("…{tail}")
}

// ---- the settings Meta may change

/// What a setting takes.
#[derive(Clone, Copy)]
enum Takes {
    Bool,
    Range(f64, f64),
    OneOf(&'static [&'static str]),
    Text,
}

impl Takes {
    fn said(self) -> String {
        match self {
            Takes::Bool => "true or false".into(),
            Takes::Range(lo, hi) => format!("{lo} to {hi}"),
            Takes::OneOf(all) => all.join(", "),
            Takes::Text => "text".into(),
        }
    }
}

struct SettingDef {
    name: &'static str,
    title: &'static str,
    takes: Takes,
    note: Option<&'static str>,
    get: fn(&Settings) -> String,
    set: fn(&mut Settings, &Value),
}

fn as_f64(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str()?.trim().parse().ok())
}

fn as_bool(v: &Value) -> Option<bool> {
    v.as_bool().or_else(|| match v.as_str()?.trim() {
        "true" | "on" | "yes" => Some(true),
        "false" | "off" | "no" => Some(false),
        _ => None,
    })
}

const SETTINGS: &[SettingDef] = &[
    SettingDef {
        name: "accent",
        title: "shared_settings.accent_colour",
        takes: Takes::OneOf(&["system", "blue", "teal", "green", "yellow", "orange", "red", "pink", "purple", "slate"]),
        note: Some("system: the system's"),
        get: |s| s.accent.clone().unwrap_or_else(|| "system".into()),
        set: |s, v| s.accent = v.as_str().map(str::to_owned).filter(|a| a != "system"),
    },
    SettingDef {
        name: "theme",
        title: "shared_settings.theme",
        takes: Takes::Text,
        note: None,
        get: |s| s.theme.clone().unwrap_or_default(),
        set: |s, v| s.theme = v.as_str().map(str::to_owned).filter(|t| !t.is_empty()),
    },
    SettingDef {
        name: "text_scale",
        title: "meta_settings.text_scale",
        takes: Takes::Range(0.5, 2.0),
        note: None,
        get: |s| s.text_scale.unwrap_or(1.0).to_string(),
        set: |s, v| s.text_scale = as_f64(v),
    },
    SettingDef {
        name: "icon_scale",
        title: "meta_settings.icon_scale",
        takes: Takes::Range(0.5, 2.0),
        note: None,
        get: |s| s.icon_scale.unwrap_or(1.0).to_string(),
        set: |s, v| s.icon_scale = as_f64(v),
    },
    SettingDef {
        name: "global_scale",
        title: "meta_settings.global_scale",
        takes: Takes::Range(0.6, 2.5),
        note: Some("what ⌘0 / Ctrl+0 goes back to"),
        get: |s| s.zoom_default.unwrap_or(1.0).to_string(),
        set: |s, v| s.zoom_default = as_f64(v),
    },
    SettingDef {
        name: "full_width",
        title: "meta_settings.full_width",
        takes: Takes::Bool,
        note: None,
        get: |s| s.full_width.unwrap_or(false).to_string(),
        set: |s, v| s.full_width = as_bool(v),
    },
    SettingDef {
        name: "group_by",
        title: "sidebar.group_by",
        takes: Takes::OneOf(&["folder", "created", "updated"]),
        note: Some("the left bar's chats, under their folders, the days they were made, or the days they were last used"),
        get: |s| serde_json::to_value(s.sidebar_group.clone().unwrap_or_default()).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_else(|| "folder".into()),
        set: |s, v| s.sidebar_group = serde_json::from_value(v.clone()).ok(),
    },
    SettingDef {
        name: "meta_model",
        title: "common.model",
        takes: Takes::Text,
        note: Some("Meta's own model, from its next message"),
        get: crate::meta_settings::model,
        set: |s, v| s.meta_model = v.as_str().map(str::to_owned).filter(|m| !m.is_empty()),
    },
    SettingDef {
        name: "meta_effort",
        title: "meta_settings.effort",
        takes: Takes::Text,
        note: Some("how hard Meta thinks, of the levels its model takes, from its next message"),
        get: |s| s.meta_effort.clone().unwrap_or_else(|| "default".into()),
        set: |s, v| s.meta_effort = v.as_str().map(str::to_owned).filter(|e| !e.is_empty() && e != "default"),
    },
];

/// A setting's title as Settings shows it (show setting:<name>'s), if Meta may change it.
pub fn setting_title(name: &str) -> Option<String> {
    SETTINGS.iter().find(|s| s.name == name).map(|s| say(s.title, &[]))
}

/// value as setting takes it, checked: Err says what it takes.
fn checked(def: &SettingDef, value: &Value) -> Result<Value, String> {
    let bad = || {
        say(
            "meta_prompt.bad_value",
            &[("setting", def.name.into()), ("takes", def.takes.said().as_str().into()), ("value", value.to_string().as_str().into())],
        )
    };
    match def.takes {
        Takes::Bool => as_bool(value).map(Value::from).ok_or_else(bad),
        Takes::Range(lo, hi) => as_f64(value).filter(|n| (lo..=hi).contains(n)).map(Value::from).ok_or_else(bad),
        Takes::OneOf(all) => value.as_str().filter(|v| all.contains(v)).map(Value::from).ok_or_else(bad),
        Takes::Text => value.as_str().map(|t| Value::from(t.trim())).or_else(|| (!value.is_null()).then(|| Value::from(value.to_string()))).ok_or_else(bad),
    }
}

// ---- actions

/// What an action changed, to put back (undo) or again (redo).
#[derive(Clone, Debug)]
enum Change {
    Setting { name: &'static str, before: String, after: Value },
    /// Only what it touched: each chat's group (before, after) and the groups made or let go of, so undoing one
    /// leaves what's been done since.
    Groups { chats: Vec<(String, Option<String>, Option<String>)>, made: Vec<String>, gone: Vec<String> },
    Rename { chat: HostItem, before: String, after: String },
    Archive { chats: Vec<HostItem>, archived: bool },
    /// The main area's panes, each by its id and what it shows: opened again by that if it's been closed since.
    Layout { before: LayoutSpec, after: LayoutSpec },
    /// A model named among MLX's, or a model server added.
    Model(crate::meta_models::Added),
    /// A theme made, or its files replaced.
    Theme(crate::meta_themes::Saved),
    /// The theme shown for a look (None: Settings').
    Preview { before: Option<String>, after: Option<String> },
}

impl Change {
    /// Kept and undone on its call's own card; the rest are the changes bar's.
    fn on_card(&self) -> bool {
        matches!(self, Change::Setting { .. } | Change::Model(_) | Change::Theme(_) | Change::Preview { .. })
    }
}

/// One of Meta's actions: its id (a1, a2…), what it says, the turn it was in, whether it's undone now.
#[derive(Clone, Debug)]
pub struct Action {
    pub id: String,
    pub label: String,
    pub turn: u64,
    pub undone: bool,
    /// The call that made it (call_key): its card's Keep and Undo take its actions together.
    pub call: Option<String>,
    /// Kept: its change accepted, no longer waiting in the changes bar.
    pub kept: bool,
    change: Change,
}

/// Meta's actions this conversation, and the turn it's at.
#[derive(Default)]
pub struct Journal {
    actions: RefCell<Vec<Action>>,
    turn: RefCell<u64>,
    /// What the user did that Meta's told of with their next message: a form submitted, an action undone.
    told: RefCell<Vec<String>>,
}

/// What's said to Meta, with what it's told of the user having done since (in a block that isn't shown as said).
pub fn with_told(said: &str, told: &[String]) -> String {
    if told.is_empty() { said.to_owned() } else { format!("{said}\n\n<app_index>\n{}\n</app_index>", told.join("\n")) }
}

/// What a tool call is known by, from the app's side and its card's alike: its tool (without the server's prefix)
/// and its arguments, as JSON with its keys in order.
pub fn call_key(tool: &str, args: &Value) -> String {
    fn sorted(v: &Value) -> Value {
        match v {
            Value::Object(map) => {
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                Value::Object(keys.into_iter().map(|k| (k.clone(), sorted(&map[k]))).collect())
            }
            Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
            other => other.clone(),
        }
    }
    // (keys in order however they came: the app's copy and the transcript's may list them otherwise)
    format!("{}:{}", tool.rsplit("__").next().unwrap_or(tool), sorted(args))
}

impl Journal {
    #[cfg(feature = "meta-scenes")]
    pub fn sample_turns(&self) {
        for labels in [&["Made Planning"][..], &["Moved two chats", "Renamed Release"][..]] {
            self.next_turn();
            for label in labels {
                self.record(None, label.to_string(), Change::Groups { chats: vec![], made: vec![], gone: vec![] });
            }
        }
    }

    /// The user's next message: a new turn.
    pub fn next_turn(&self) {
        *self.turn.borrow_mut() += 1;
    }

    /// Something Meta's to be told with the next message.
    pub fn tell(&self, what: String) {
        self.told.borrow_mut().push(what);
    }

    /// What it's to be told now, for the message being sent.
    pub fn take_told(&self) -> Vec<String> {
        std::mem::take(&mut *self.told.borrow_mut())
    }

    /// Told with a message that wasn't sent: for the next one, before what's happened since.
    pub fn untold(&self, mut told: Vec<String>) {
        let mut now = self.told.borrow_mut();
        told.append(&mut now);
        *now = told;
    }

    /// The user undid an action (or did it again) themselves.
    pub fn tell_undone(&self, id: &str, undone: bool) {
        let label = self.actions.borrow().iter().find(|a| a.id == id).map(|a| a.label.clone());
        if let Some(label) = label {
            self.tell(format!("(The user {} your action {id}: {label}.)", if undone { "undid" } else { "redid" }));
        }
    }

    /// Every action, oldest first (what a head lists under the replies).
    pub fn actions(&self) -> Vec<Action> {
        self.actions.borrow().clone()
    }

    /// Settings and added models stay on their tool cards. Sidebar actions have a single
    /// control for the turn, independent of how many calls produced them.
    pub fn batch(&self, key: &str) -> Vec<Action> {
        self.actions.borrow().iter()
            .filter(|a| a.change.on_card() && a.call.as_deref() == Some(key))
            .cloned().collect()
    }

    /// The most recent pending sidebar turn, in application order. Resolving
    /// it reveals the previous turn without accepting or undoing it.
    pub fn pending_sidebar_turn(&self) -> Vec<Action> {
        let actions = self.actions.borrow();
        let pending = |a: &&Action| !a.undone && !a.kept && !a.change.on_card();
        let Some(last) = actions.iter().rev().find(pending) else { return Vec::new() };
        actions.iter().filter(pending).filter(|a| a.turn == last.turn).cloned().collect()
    }

    /// Reversing an earlier turn may only restore rows that have not
    /// subsequently been changed and kept. Preserve unrelated rows of a
    /// multi-chat move or archive.
    fn reversible(&self, action: &Action) -> Option<Change> {
        let mut change = action.change.clone();
        let actions = self.actions.borrow();
        for later in actions.iter().filter(|a| a.turn > action.turn && a.kept && !a.undone) {
            match (&mut change, &later.change) {
                (Change::Rename { chat, .. }, Change::Rename { chat: newer, .. }) if chat == newer => return None,
                (Change::Archive { chats, .. }, Change::Archive { chats: newer, .. }) => {
                    chats.retain(|c| !newer.contains(c));
                    if chats.is_empty() { return None; }
                }
                (Change::Groups { chats, made, gone }, Change::Groups { chats: newer, made: added, gone: removed }) => {
                    chats.retain(|(id, _, _)| !newer.iter().any(|(key, _, _)| key == id));
                    let untouched = |name: &String| !added.contains(name) && !removed.contains(name)
                        && !newer.iter().any(|(_, _, dest)| dest.as_ref() == Some(name));
                    made.retain(untouched);
                    gone.retain(untouched);
                    if chats.is_empty() && made.is_empty() && gone.is_empty() { return None; }
                }
                (Change::Layout { .. }, Change::Layout { .. }) => return None,
                _ => {}
            }
        }
        Some(change)
    }

    /// change, as undoing (or redoing) action leaves things with the others done and undone as they are: a theme's files
    /// as the last save of it standing left them, else as they were before the first; a look back to the one before
    /// it only while that one's standing.
    fn settled(&self, action: &Action, mut change: Change, undo: bool) -> Change {
        let actions = self.actions.borrow();
        let stands = |a: &Action| if a.id == action.id { !undo } else { !a.undone };
        match &mut change {
            Change::Theme(saved) => {
                let saves: Vec<_> = actions.iter().filter_map(|a| match &a.change {
                    Change::Theme(s) if s.same(saved) => Some((stands(a), s)),
                    _ => None,
                }).collect();
                saved.settle(&saves);
            }
            Change::Preview { before, .. } => {
                let shown = |a: &&Action| matches!(&a.change, Change::Preview { after, .. } if after == before);
                if !actions.iter().take_while(|a| a.id != action.id).any(|a| shown(&a) && stands(a)) {
                    *before = None;
                }
            }
            _ => {}
        }
        change
    }

    /// Those actions kept: out of the changes bar.
    pub fn keep(&self, ids: &[String]) {
        for a in self.actions.borrow_mut().iter_mut().filter(|a| ids.contains(&a.id)) {
            a.kept = true;
        }
    }

    /// A model or a server Meta added: its action's id.
    pub(crate) fn added_model(&self, call: Option<String>, label: String, added: crate::meta_models::Added) -> String {
        self.record(call, label, Change::Model(added))
    }

    /// A theme Meta saved: its action's id.
    pub(crate) fn saved_theme(&self, call: Option<String>, label: String, saved: crate::meta_themes::Saved) -> String {
        self.record(call, label, Change::Theme(saved))
    }

    /// A theme Meta showed: its action's id.
    pub(crate) fn showed_theme(&self, call: Option<String>, label: String, before: Option<String>, after: Option<String>) -> String {
        self.record(call, label, Change::Preview { before, after })
    }

    fn record(&self, call: Option<String>, label: String, change: Change) -> String {
        let mut actions = self.actions.borrow_mut();
        let id = format!("a{}", actions.len() + 1);
        actions.push(Action { id: id.clone(), label, turn: *self.turn.borrow(), undone: false, call, kept: false, change });
        id
    }
}

#[test]
fn one_sidebar_decision_per_turn_independent_of_settings_and_repeated_calls() {
    let journal = Journal::default();
    let rename = || journal.record(Some("same".into()), "Renamed".into(), Change::Rename {
        chat: HostItem { host: "test".into(), id: "s".into() }, before: "a".into(), after: "b".into(),
    });
    let first = rename();
    journal.next_turn();
    let second = rename();
    let setting = journal.record(Some("setting".into()), "Setting".into(), Change::Setting {
        name: "test", before: "a".into(), after: Value::String("b".into()),
    });
    let third = journal.record(Some("archive".into()), "Archived".into(), Change::Archive { chats: vec![], archived: true });
    let ids = || journal.pending_sidebar_turn().into_iter().map(|a| a.id).collect::<Vec<_>>();
    assert_eq!(ids(), [second, third]);
    assert!(journal.batch("same").is_empty());
    assert_eq!(journal.batch("setting")[0].id, setting);
    journal.actions.borrow_mut().last_mut().unwrap().undone = true;
    assert_eq!(ids().len(), 1);
    journal.keep(&ids());
    assert_eq!(ids(), [first]);
    let earlier = journal.pending_sidebar_turn();
    assert!(journal.reversible(&earlier[0]).is_none(), "a kept rename supersedes the older title");
    journal.keep(&ids());
    assert!(ids().is_empty());
    assert!(!journal.batch("setting")[0].kept);
}

#[test]
fn an_undone_look_isnt_gone_back_to() {
    let journal = Journal::default();
    let look = |before: Option<&str>, after: &str| journal.showed_theme(None, String::new(), before.map(Into::into), Some(after.into()));
    (look(None, "X"), look(Some("X"), "Y"));
    let back = || {
        let second = journal.actions()[1].clone();
        match journal.settled(&second, second.change.clone(), true) { Change::Preview { before, .. } => before, _ => unreachable!() }
    };
    assert_eq!(back().as_deref(), Some("X"));
    journal.actions.borrow_mut()[0].undone = true;
    assert_eq!(back(), None);
}

/// A tool's arguments, as Meta gave them (the tool's own fields; anything missing its default).
#[derive(Default, Deserialize)]
#[serde(default)]
struct Args {
    section: String,
    filter: String,
    name: String,
    value: Value,
    what: String,
    items: Vec<String>,
    chat: String,
    title: String,
    action: String,
    turn: bool,
    chats: Vec<String>,
    group: String,
    groups: Vec<String>,
    form: String,
    id: String,
    values: std::collections::BTreeMap<String, Value>,
    /// set_layout's, read by laid_out, which says what's wrong with it. (JSON: what a model wrote, not checked yet)
    layout: Value,
}

/// set_layout's answer: the panes as they are now, and its action's id (none: they were that way already).
#[derive(Serialize)]
struct LaidOut {
    layout: LayoutSpec,
    #[serde(skip_serializing_if = "Option::is_none")]
    action: Option<String>,
}

/// set_layout's layout read (an object, or the same as text), its new panes' chats by their whole ids.
fn laid_out(network: &Network, layout: Value) -> Result<LayoutSpec, String> {
    let layout = match layout {
        Value::String(text) => serde_json::from_str(&text).map_err(|e| e.to_string())?,
        Value::Null => return Err("layout: a row, a column or a pane.".into()),
        other => other,
    };
    let mut spec: LayoutSpec = serde_json::from_value(layout).map_err(|e| e.to_string())?;
    spec.each(&mut |pane| {
        // (a subagent running is found by its own id: which chat it's in needn't be said)
        if let (None, None, Some(agent)) = (pane.pane, &pane.chat, &pane.subagent) {
            let found = network.read(|app| running_subagents(app).into_iter().find(|(.., a)| a.id == *agent).map(|(item, ..)| item));
            let found = found.ok_or_else(|| format!("No subagent {agent} is running (app_index subagents lists them): say its chat too for one that's over."))?;
            (pane.chat, pane.host) = (Some(found.id), Some(found.host));
        } else if let (None, Some(chat)) = (pane.pane, &mut pane.chat) {
            let found = network.read(|app| find_chat(app, chat));
            match pane.host {
                // (its host's said, which has that chat if the window finds it there)
                Some(_) if pane.subagent.is_some() && found.is_err() => {}
                _ => {
                    let found = found?;
                    *chat = found.id;
                    if pane.subagent.is_some() && pane.host.is_none() {
                        pane.host = Some(found.host);
                    }
                }
            }
        }
        Ok::<_, String>(())
    })?;
    Ok(spec)
}

fn said_json(answer: &impl Serialize) -> ToolResult {
    match serde_json::to_string(answer) {
        Ok(json) => text(json),
        Err(e) => error(e.to_string()),
    }
}

pub fn text(t: impl Into<String>) -> ToolResult {
    ToolResult::said(t, false)
}

pub fn error(t: impl Into<String>) -> ToolResult {
    ToolResult::said(t, true)
}

/// A tool call of Meta's, run: its result (said to Meta), its actions recorded in journal.
pub async fn call(journal: &Journal, env: &dyn Env, network: &Network, settings: &Settings, tool: &str, args: Value) -> ToolResult {
    if tool=="frame" {return match env.frame(&args){Ok(s)=>text(s),Err(e)=>error(e)}}
    // (what it changes recorded as this call's, known by its tool and arguments: its card's Keep and Undo)
    let key = Some(call_key(tool, &args));
    if crate::meta_models::TOOLS.contains(&tool) {
        return match serde_json::from_value(args) {
            Ok(a) => crate::meta_models::call(journal, env, network, key, tool, a).await,
            Err(e) => error(e.to_string()),
        };
    }
    if crate::meta_themes::TOOLS.contains(&tool) {
        return match serde_json::from_value(args) {
            Ok(a) => crate::meta_themes::call(journal, env, network, settings, key, tool, a).await,
            Err(e) => error(e.to_string()),
        };
    }
    let a: Args = serde_json::from_value(args).unwrap_or_default();
    let chats_of = |names: &[String]| -> Result<Vec<HostItem>, String> {
        network.read(|app| names.iter().map(|n| find_chat(app, n)).collect())
    };
    match tool {
        "app_index" => {
            let part = a.section.trim();
            let Some(rows) = network.read(|app| section(settings, app, part)) else {
                return error(say("meta_prompt.no_part", &[("part", part.into()), ("parts", PARTS.join(", ").as_str().into())]));
            };
            let access = if part == "settings" { crate::meta_access::rows(network).await } else { vec![] };
            let f = a.filter.trim().to_lowercase();
            let rows: Vec<String> = rows.into_iter().chain(access).filter(|r| f.is_empty() || r.to_lowercase().contains(&f)).collect();
            text(if rows.is_empty() { say("kube.no_value", &[]) } else { cut(&rows.join("\n"), INDEX_MOST) })
        }
        "layout" => match env.layout() {
            Ok(now) => said_json(&now),
            Err(e) => error(e),
        },
        "set_layout" => {
            let spec = match laid_out(network, a.layout) {
                Ok(spec) => spec,
                Err(e) => return error(e),
            };
            let (before, after) = match env.set_layout(&spec) {
                Ok(done) => done,
                Err(e) => return error(e),
            };
            if before == after {
                return said_json(&LaidOut { layout: after, action: None });
            }
            let label = say("meta_chats.laid_out", &[("n", (after.panes().len() as i64).into())]);
            let id = journal.record(key.clone(), label, Change::Layout { before: before.untitled(), after: after.clone().untitled() });
            said_json(&LaidOut { layout: after, action: Some(id) })
        }
        "open_form" | "fill_form" => {
            let given = crate::meta_forms::given(&a.values);
            let (id, name, values) = if tool == "open_form" {
                let name = a.form.trim().to_owned();
                if crate::meta_forms::FORMS.iter().all(|(n, _)| *n != name) {
                    let names: Vec<&str> = crate::meta_forms::FORMS.iter().map(|(n, _)| *n).collect();
                    return error(format!("No form {name:?}: they're {} (app_index forms).", names.join(", ")));
                }
                let values = network.read(|app| crate::meta_forms::start_values(&name, app, &given));
                let id = crate::meta_forms::new_id();
                if let Err(why) = env.open_form(&id, &name, &values) {
                    return error(why);
                }
                (id, name, values)
            } else {
                match env.fill_form(a.id.trim(), &given) {
                    Ok((name, values)) => (a.id.trim().to_owned(), name, values),
                    Err(why) => return error(why),
                }
            };
            let (problem, form) = network.read(|app| {
                (crate::meta_forms::check(&name, app, settings, &values), crate::meta_forms::form(&name, app, &values))
            });
            match form {
                Some(form) if tool == "open_form" => text(crate::meta_forms::opened_said(&id, &form, &values, problem.as_deref())),
                _ => text(crate::meta_forms::filled_said(problem.as_deref())),
            }
        }
        "set_setting" if let Some(rule) = crate::meta_access::rule_named(&a.name) => {
            let value = a.value.as_str().map_or_else(|| a.value.to_string(), str::to_owned);
            match crate::meta_access::narrow(network, rule, &value).await {
                Ok((host, state, now)) => {
                    env.show_access(crate::access_rules::capability(rule), &[host], Some(state));
                    text(now)
                }
                Err(e) => error(e),
            }
        }
        "set_setting" => {
            let Some(def) = SETTINGS.iter().find(|s| s.name == a.name.trim()) else {
                return error(say("meta_prompt.no_setting", &[("setting", a.name.as_str().into())]));
            };
            let value = match checked(def, &a.value) {
                Ok(v) => v,
                Err(e) => return error(e),
            };
            let before = (def.get)(settings);
            if let Err(e) = env.update_settings(&mut |s| (def.set)(s, &value)) {
                return error(e);
            }
            // (a theme picked: no longer another shown for a look)
            if def.name == "theme" && env.previewed().is_some() {
                let _ = env.preview_theme(None);
            }
            let label = say(
                "meta_actions.setting_changed",
                &[("setting", say(def.title, &[]).as_str().into()), ("before", before.as_str().into()), ("after", value.to_string().trim_matches('"').into())],
            );
            let id = journal.record(key.clone(), label.clone(), Change::Setting { name: def.name, before, after: value });
            env.show(&format!("setting:{}", def.name), &[]);
            text(format!("{id}: {label}"))
        }
        "show" => {
            let what = a.what.trim();
            // (a button for the user to press: its action's, checked here; a host by its key to the head)
            if let Some(action) = what.strip_prefix("button:") {
                let first = a.items.first().map(|i| i.trim()).unwrap_or("");
                match action {
                    "host" => {
                        let key = network.read(|app| {
                            app.hosts
                                .remotes
                                .iter()
                                .find(|(k, r)| r.label().unwrap_or(k).eq_ignore_ascii_case(first))
                                .map(|(k, _)| k.clone())
                        });
                        let Some(key) = key else {
                            let names: Vec<String> = network.read(|app| app.hosts.remotes.iter().map(|(k, r)| r.label().unwrap_or(k).to_owned()).collect());
                            return error(format!("No host {first:?}: they're {}.", names.join(", ")));
                        };
                        env.show(&format!("button:host:{key}"), &[]);
                    }
                    "trash" => match chats_of(&a.items[..a.items.len().min(1)]) {
                        Ok(items) if !items.is_empty() => env.show("button:trash", &items),
                        Ok(_) => return error("button:trash needs the chat (items: its id)."),
                        Err(e) => return error(e),
                    },
                    _ => {
                        let names: Vec<&str> = BUTTONS.iter().map(|(n, _)| *n).collect();
                        return error(format!("There's no button {action}: they're {} (app_index buttons).", names.join(", ")));
                    }
                }
                return text(say("meta_prompt.shown", &[]));
            }
            if let Some(name) = what.strip_prefix("setting:").filter(|n| n.starts_with("access_")) {
                let Some(rule) = crate::meta_access::rule_named(name) else {
                    return error(say("meta_prompt.no_setting", &[("setting", name.into())]));
                };
                env.show_access(crate::access_rules::capability(rule), &network.read(crate::host_filter::hosts_here), None);
                return text(say("meta_prompt.shown", &[]));
            }
            if what == "changelog" {
                env.show("changelog", &[]);
                return text(say("meta_prompt.shown", &[]));
            }
            let items = match chats_of(&a.items) {
                Ok(i) => i,
                Err(e) => return error(e),
            };
            env.show(what, &items);
            text(say("meta_prompt.shown", &[]))
        }
        "highlight_chats" => {
            let items = match chats_of(&a.chats) {
                Ok(i) => i,
                Err(e) => return error(e),
            };
            env.highlight(&items);
            text(say("meta_prompt.highlighted", &[("n", (items.len() as i64).into())]))
        }
        "read_chat" => {
            let item = match network.read(|app| find_chat(app, &a.chat)) {
                Ok(item) => item,
                Err(e) => return error(e),
            };
            let loaded = |net: &Network| net.read(|app| app.hosts.remotes.get(&item.host)?.transcripts.get(&item.id).map(ChatHistory::read));
            let history = match loaded(network) {
                Some(h) if !h.blocks.is_empty() => h,
                _ => {
                    let Some(client) = network.client(&item.host) else {
                        return error(say("meta_prompt.host_away", &[("host", item.host.as_str().into())]));
                    };
                    if let Err(e) = client.read_chat(&item.id).await {
                        return error(say("meta_prompt.chat_unread", &[("why", e.to_string().as_str().into())]));
                    }
                    loaded(network).unwrap_or_default()
                }
            };
            text(cut(&conversation_text(&history), READ_MOST))
        }
        "rename_chat" => {
            let item = match network.read(|app| find_chat(app, &a.chat)) {
                Ok(item) => item,
                Err(e) => return error(e),
            };
            let before = network.read(|app| app.session(&item).map(crate::desktop::chat_title)).unwrap_or_default();
            let after = a.title.split_whitespace().collect::<Vec<_>>().join(" ");
            match rename(network, &item, &after).await {
                Ok(()) => {
                    let label = say("meta_actions.renamed", &[("before", before.as_str().into()), ("after", after.as_str().into())]);
                    let id = journal.record(key.clone(), label.clone(), Change::Rename { chat: item, before, after });
                    text(format!("{id}: {label}"))
                }
                Err(e) => error(e),
            }
        }
        "archive_chats" | "unarchive_chats" => {
            let archived = tool == "archive_chats";
            let items = match chats_of(&a.chats) {
                Ok(i) => i,
                Err(e) => return error(e),
            };
            // (only those it changes: undone, the rest are left as they were)
            let items: Vec<HostItem> =
                network.read(|app| items.into_iter().filter(|i| app.session(i).is_none_or(|c| c.archived.unwrap_or(false) != archived)).collect());
            if let Err(e) = archive(network, &items, archived).await {
                return error(e);
            }
            let said = said_chats(network, &items);
            let label = say(if archived { "meta_chats.archived" } else { "meta_chats.unarchived" }, &[("chats", said.as_str().into())]);
            let id = journal.record(key.clone(), label.clone(), Change::Archive { chats: items, archived });
            text(format!("{id}: {label}"))
        }
        "move_chats" | "make_group" | "rename_group" | "delete_group" | "show_groups" => groups(journal, key.clone(), env, network, tool, &a, chats_of),
        "undo" | "redo" => {
            let undo = tool == "undo";
            let picked: Vec<Action> = {
                let actions = journal.actions.borrow();
                let last = actions.iter().rev().find(|x| x.undone != undo).cloned();
                let named = if a.action.trim() == "last" || a.action.trim().is_empty() { last } else { actions.iter().find(|x| x.id == a.action.trim()).cloned() };
                match named {
                    Some(x) if undo && a.turn => actions.iter().filter(|y| y.turn == x.turn && !y.undone).cloned().collect(),
                    // (one that's that way already (undone, or done again): nothing to do to it again)
                    Some(x) if x.undone == undo => return text(say(if undo { "meta_prompt.undid" } else { "meta_prompt.done_again" }, &[("action", x.label.as_str().into())])),
                    Some(x) => vec![x],
                    None => Vec::new(),
                }
            };
            if picked.is_empty() {
                return error(say("meta_prompt.no_action", &[("action", a.action.as_str().into())]));
            }
            let mut said = Vec::new();
            for x in picked.iter().rev() {
                let change = journal.reversible(x).map(|change| journal.settled(x, change, undo));
                if let Some(change) = change
                    && let Err(e) = apply(env, network, &change, undo).await
                {
                    return error(if undo {
                        say("meta_actions.couldnt_undo", &[("failed", format!("{}: {e}", x.label).as_str().into())])
                    } else {
                        say("meta_actions.couldnt_redo", &[("action", x.label.as_str().into()), ("why", e.as_str().into())])
                    });
                }
                if let Some(y) = journal.actions.borrow_mut().iter_mut().find(|y| y.id == x.id) {
                    y.undone = undo;
                }
                said.push(say(if undo { "meta_prompt.undid" } else { "meta_prompt.done_again" }, &[("action", x.label.as_str().into())]));
            }
            text(said.join("\n"))
        }
        other => error(say("meta_prompt.no_tool", &[("tool", other.into())])),
    }
}

/// A chat's conversation as Meta reads it: what was said and replied, a line for each call.
fn conversation_text(history: &ChatHistory) -> String {
    let mut out = Vec::new();
    for block in &history.blocks {
        match block {
            ChatBlock::User(t) => out.push(format!("User: {t}")),
            ChatBlock::Reply(t) => out.push(format!("Assistant: {t}")),
            ChatBlock::Tool(tool) => out.push(format!("[{}]", tool.name)),
            ChatBlock::Tools(run) => out.push(format!("[{}]", run.calls().map(|t| t.name.as_str()).collect::<Vec<_>>().join(", "))),
            _ => {}
        }
    }
    out.join("\n\n")
}

fn said_chats(network: &Network, items: &[HostItem]) -> String {
    network.read(|app| {
        let names: Vec<String> = items.iter().filter_map(|i| app.session(i).map(|c| format!("“{}”", crate::desktop::chat_title(c)))).collect();
        if names.len() > 3 { say("meta_chats.chats", &[("n", (names.len() as i64).into())]) } else { names.join(", ") }
    })
}

async fn rename(network: &Network, item: &HostItem, title: &str) -> Result<(), String> {
    let client = network.client(&item.host).ok_or_else(|| say("meta_prompt.host_away", &[("host", item.host.as_str().into())]))?;
    client.rename_chat(&item.id, title).await.map_err(|e| e.to_string())
}

async fn archive(network: &Network, items: &[HostItem], archived: bool) -> Result<(), String> {
    for item in items {
        let client = network.client(&item.host).ok_or_else(|| say("meta_prompt.host_away", &[("host", item.host.as_str().into())]))?;
        client.archive_chat(&item.id, archived).await.map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The groups' tools: groups and which chat's in which are this app's settings (chat_groups, group_names).
fn groups(
    journal: &Journal,
    key: Option<String>,
    env: &dyn Env,
    network: &Network,
    tool: &str,
    a: &Args,
    chats_of: impl Fn(&[String]) -> Result<Vec<HostItem>, String>,
) -> ToolResult {
    let name = a.name.split_whitespace().collect::<Vec<_>>().join(" ");
    let group = a.group.split_whitespace().collect::<Vec<_>>().join(" ");
    let named = |n: &str, field: &str| -> Result<(), ToolResult> {
        if n.is_empty() { Err(error(say("meta_prompt.needs", &[("field", field.into())]))) } else { Ok(()) }
    };
    let needed = match tool {
        "make_group" => named(&name, "name"),
        "rename_group" => named(&group, "group").and(named(&name, "name")),
        "delete_group" => named(&group, "group"),
        _ => Ok(()),
    };
    if let Err(e) = needed {
        return e;
    }
    let (label, change): (String, Box<dyn Fn(&mut Settings)>) = match tool {
        "move_chats" => {
            let items = match chats_of(&a.chats) {
                Ok(i) => i,
                Err(e) => return error(e),
            };
            let said = said_chats(network, &items);
            let where_ = if group.is_empty() { say("meta_chats.no_group", &[]) } else { say("meta_chats.group_named", &[("name", group.as_str().into())]) };
            let ids: Vec<String> = items.into_iter().map(|i| i.id).collect();
            let g = group.clone();
            (
                say("meta_chats.moved", &[("chats", said.as_str().into()), ("where", where_.as_str().into())]),
                Box::new(move |s: &mut Settings| {
                    let assigned = s.chat_groups.get_or_insert_with(Default::default);
                    for id in &ids {
                        assigned.insert(id.clone(), g.clone());
                    }
                }),
            )
        }
        "make_group" => {
            let n = name.clone();
            (
                say("meta_chats.made_group", &[("name", name.as_str().into())]),
                Box::new(move |s: &mut Settings| {
                    let made = s.group_names.get_or_insert_with(Vec::new);
                    if !made.contains(&n) {
                        made.push(n.clone());
                    }
                }),
            )
        }
        "rename_group" => {
            let (old, new) = (group.clone(), name.clone());
            (
                say("meta_chats.renamed_group", &[("old", group.as_str().into()), ("new", name.as_str().into())]),
                Box::new(move |s: &mut Settings| crate::row_menu::rename_group(s, &old, &new)),
            )
        }
        "delete_group" => {
            let old = group.clone();
            (
                say("meta_chats.deleted_group", &[("name", group.as_str().into())]),
                Box::new(move |s: &mut Settings| crate::row_menu::delete_group(s, &old)),
            )
        }
        // (show_groups: which the left bar lists is the head's view, not a setting: said, not changed here)
        _ => {
            let names = a.groups.join(", ");
            env.show("groups", &[]);
            return text(say("meta_chats.listed", &[("names", names.as_str().into())]));
        }
    };
    // (what it touched, worked out as it's written, against what's there then)
    let mut touched = None;
    if let Err(e) = env.update_settings(&mut |s| {
        let (chats_before, names_before) = (s.chat_groups.clone().unwrap_or_default(), s.group_names.clone().unwrap_or_default());
        change(s);
        let (chats_after, names_after) = (s.chat_groups.clone().unwrap_or_default(), s.group_names.clone().unwrap_or_default());
        let mut ids: std::collections::BTreeSet<&String> = chats_before.keys().collect();
        ids.extend(chats_after.keys());
        let chats: Vec<(String, Option<String>, Option<String>)> = ids
            .into_iter()
            .filter(|id| chats_before.get(*id) != chats_after.get(*id))
            .map(|id| (id.clone(), chats_before.get(id).cloned(), chats_after.get(id).cloned()))
            .collect();
        let made = names_after.iter().filter(|n| !names_before.contains(n)).cloned().collect();
        let gone = names_before.iter().filter(|n| !names_after.contains(n)).cloned().collect();
        touched = Some(Change::Groups { chats, made, gone });
    }) {
        return error(e);
    }
    let id = journal.record(key, label.clone(), touched.unwrap_or(Change::Groups { chats: Vec::new(), made: Vec::new(), gone: Vec::new() }));
    text(format!("{id}: {label}"))
}

/// An action's change put back (undo) or put again.
async fn apply(env: &dyn Env, network: &Network, change: &Change, undo: bool) -> Result<(), String> {
    match change {
        Change::Setting { name, before, after } => {
            let def = SETTINGS.iter().find(|s| s.name == *name).ok_or("gone")?;
            let value = if undo { json!(before) } else { after.clone() };
            env.update_settings(&mut |s| (def.set)(s, &value))
        }
        Change::Groups { chats, made, gone } => env.update_settings(&mut |s| {
            let assigned = s.chat_groups.get_or_insert_with(Default::default);
            for (id, before, after) in chats {
                match if undo { before } else { after } {
                    Some(g) => assigned.insert(id.clone(), g.clone()),
                    None => assigned.remove(id),
                };
            }
            let names = s.group_names.get_or_insert_with(Vec::new);
            let (add, drop) = if undo { (gone, made) } else { (made, gone) };
            names.retain(|n| !drop.contains(n));
            for n in add {
                if !names.contains(n) {
                    names.push(n.clone());
                }
            }
        }),
        Change::Rename { chat, before, after } => rename(network, chat, if undo { before } else { after }).await,
        Change::Archive { chats, archived } => archive(network, chats, if undo { !archived } else { *archived }).await,
        Change::Model(added) => crate::meta_models::put_back(network, added, undo).await,
        Change::Theme(saved) => crate::meta_themes::put_back(env, network, saved).await,
        // (another shown since, or one picked in Settings: nothing of this one's to undo)
        Change::Preview { after, .. } if undo && env.previewed() != *after => Ok(()),
        // (the one before it gone since: Settings')
        Change::Preview { before, .. } if undo => env.preview_theme(before.as_deref()).or_else(|_| env.preview_theme(None)),
        Change::Preview { after, .. } => env.preview_theme(after.as_deref()),
        Change::Layout { before, after } => env.set_layout(if undo { before } else { after }).map(|_| ()),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn record_clear_remembers_the_limit_without_used_tokens() {
        let model = format!("fresh-meta-test-{}", std::process::id());
        let usage = serde_json::from_value(serde_json::json!({"totalTokens": 999, "maxTokens": 10})).unwrap();
        super::remember_usage(&model, &usage);
        let settings = crate::state::Settings { meta_model: Some(model), ..Default::default() };
        let request = crate::record::meta::first_message(&settings, &AppState::default(), "hello", &"x".repeat(60), "notebook");
        assert_eq!(request, "hello\n\nnotebook");
    }

    #[test]
    fn fresh_turn_keeps_user_text_even_when_the_index_wont_fit() {
        assert_eq!(super::with_room("你好", "index", Some(3)), "你好");
        assert_eq!(super::with_room("abcd", "xyz", Some(3)), "abcd\n\nxyz");
        assert_eq!(super::with_room("abcd", "xyzz", Some(3)), "abcd");
        assert_eq!(super::with_room("abcd", "notes", Some(1)), "abcd");
        assert_eq!(super::with_room("abcd", "notes", None), "abcd\n\nnotes");
    }

    use super::*;

    #[test]
    fn its_tools_are_listed() {
        let names: Vec<String> = tools().into_iter().map(|t| t.name).collect();
        assert_eq!(
            call_key("mcp__app__rename_chat", &serde_json::json!({"title": "a", "chat": "b"})),
            call_key("rename_chat", &serde_json::json!({"chat": "b", "title": "a"}))
        );
        for want in ["frame", "layout", "set_layout", "app_index", "set_setting", "read_chat", "rename_chat", "undo", "redo", "move_chats", "archive_chats"] {
            assert!(names.iter().any(|n| n == want), "{want}");
        }
    }

    /// BaudeInternal#760: the subagents running in every chat are listed, oldest first, each with the chat it's in.
    #[test]
    fn subagents_running_in_every_chat_are_listed() {
        use crate::hosts::{FoundBy, Remote};
        let mut app = AppState::default();
        for (host, chats) in [
            ("work", json!([{"id": "chat-one", "title": "Login bug", "running_subagents": [
                {"id": "toolu_2", "what": "Read the tests", "kind": "Explore", "since": 20, "parent": "toolu_1"},
                {"id": "toolu_1", "what": "Trace the redirect", "since": 10}]}])),
            ("home", json!([{"id": "chat-two", "title": "Pears", "running_subagents": [{"id": "toolu_3", "what": "", "since": 15}]}, {"id": "idle", "title": "Idle"}])),
        ] {
            let mut remote = Remote::new(0, host.into(), wire::Where::default(), FoundBy::Local);
            remote.chats = serde_json::from_value(chats).unwrap();
            app.hosts.remotes.insert(host.into(), remote);
        }
        let rows = section(&Settings::default(), &app, "subagents").unwrap();
        assert_eq!(rows.iter().map(|r| r.split(' ').next().unwrap()).collect::<Vec<_>>(), ["toolu_1", "toolu_3", "toolu_2"]);
        assert!(rows[2].contains("\"Read the tests\" · Explore · chat chat-one \"Login bug\" · started by toolu_1"), "{}", rows[2]);
        let running = running_subagents(&app);
        assert_eq!((running[1].0.host.as_str(), running[1].0.id.as_str()), ("home", "chat-two"));
    }

    #[test]
    fn settings_are_checked_against_what_they_take() {
        let def = SETTINGS.iter().find(|s| s.name == "text_scale").unwrap();
        assert_eq!(checked(def, &json!(1.2)).unwrap(), json!(1.2));
        assert_eq!(checked(def, &json!("1.5")).unwrap(), json!(1.5));
        assert!(checked(def, &json!(9)).is_err());
        let def = SETTINGS.iter().find(|s| s.name == "full_width").unwrap();
        assert_eq!(checked(def, &json!("on")).unwrap(), json!(true));
        let def = SETTINGS.iter().find(|s| s.name == "group_by").unwrap();
        assert!(checked(def, &json!("weekday")).is_err());
        let mut s = Settings::default();
        (def.set)(&mut s, &json!("created"));
        assert_eq!((def.get)(&s), "created");
    }

    #[test]
    fn what_the_user_did_is_told_once_and_never_shown_as_said() {
        let journal = Journal::default();
        journal.record(None, "Renamed Plans".into(), Change::Groups { chats: vec![], made: vec![], gone: vec![] });
        journal.tell(crate::meta_forms::over_said("f1", "New group", Some("made Work")));
        journal.tell_undone("a1", true);
        let told = journal.take_told();
        let sent = with_told("What next?", &told);
        assert!(sent.contains("submitted the form f1, New group: made Work") && sent.contains("undid your action a1: Renamed Plans"), "{sent}");
        assert_eq!(said_of(&sent), "What next?");
        assert_eq!(with_told("Hi", &journal.take_told()), "Hi");
        // (a message that wasn't sent: told with the next, in order)
        journal.tell("(later)".into());
        journal.untold(told.clone());
        assert_eq!(journal.take_told(), [told, vec!["(later)".into()]].concat());
    }

    #[test]
    fn the_link_answers_only_meta_chats_relays() {
        let app = AppState::default();
        use crate::state::{AppToolEvent, AppToolKind};
        let link = Link::default();
        *link.chat.borrow_mut() = Some(HostItem { host: "h".into(), id: "s".into() });
        let ev = |kind, session: Option<&str>, line: Option<&str>| AppToolEvent {
            kind,
            session: session.map(str::to_owned),
            conn: 7,
            name: Some(SERVER.into()),
            line: line.map(str::to_owned),
        };
        let list = ev(AppToolKind::Line, None, Some(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#));
        assert!(link.take(&app, "h", &list).is_empty(), "not open yet");
        assert!(link.take(&app, "h", &ev(AppToolKind::Open, Some("other"), None)).is_empty());
        assert!(link.take(&app, "h", &list).is_empty(), "another chat's relay");
        link.take(&app, "h", &ev(AppToolKind::Open, Some("s"), None));
        match &link.take(&app, "h", &list)[..] {
            [LinkOut::Send { conn: 7, line, .. }] => assert!(line.contains("set_setting")),
            other => panic!("{other:?}"),
        }
        let call = ev(AppToolKind::Line, None, Some(r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"app_index","arguments":{"section":"hosts"}}}"#));
        assert!(matches!(&link.take(&app, "h", &call)[..], [LinkOut::Call { tool, .. }] if tool == "app_index"));
        link.take(&app, "h", &ev(AppToolKind::Close, None, None));
        assert!(link.take(&app, "h", &list).is_empty(), "closed");
    }

    #[test]
    fn bot_relay_only_exposes_frame_and_voice(){
        let app = AppState::default();
        use crate::state::{AppToolEvent, AppToolKind};
        let link=Link::default();
        let event=|kind,line:&str|AppToolEvent{kind,conn:42,name:Some("frames".into()),session:Some("bot".into()),line:Some(line.into())};
        link.take(&app, "host",&event(AppToolKind::Open,""));
        let list=event(AppToolKind::Line,r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#);
        assert!(matches!(&link.take(&app, "host",&list)[..],[LinkOut::Send{line,..}] if line.contains("frame") && line.contains("voice") && !line.contains("set_setting")));
        let call=event(AppToolKind::Line,r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"frame","arguments":{"action":"list"}}}"#);
        assert!(matches!(&link.take(&app, "host",&call)[..],[LinkOut::Send{..}]));
        let _active=crate::voice_route::Active::claim(Some(HostItem{host:"host".into(),id:"bot".into()}));
        assert!(matches!(&link.take(&app, "host",&call)[..],[LinkOut::Call{tool,..}] if tool=="frame"));
        let other=event(AppToolKind::Line,r#"{"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"set_setting","arguments":{}}}"#);
        assert!(!matches!(&link.take(&app, "host",&other)[..],[LinkOut::Call{..}]));
    }

    #[test]
    fn ordinary_voice_chat_can_open_meta_but_cannot_control_frames() {
        use crate::state::{AppToolEvent, AppToolKind};
        let app = AppState::default();
        let link = Link::default();
        let mut event = AppToolEvent {
            kind: AppToolKind::Open, conn: 21, name: Some("voice".into()),
            session: Some("chat".into()), line: None,
        };
        let active = crate::voice_route::Active::claim(Some(HostItem {host:"h".into(),id:"chat".into()}));
        link.take(&app, "h", &event);
        event.kind = AppToolKind::Line;
        event.line = Some(r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#.into());
        let reply = link.take(&app, "h", &event);
        let [LinkOut::Send {line,..}] = &reply[..] else { panic!() };
        let json: serde_json::Value = serde_json::from_str(line).unwrap();
        assert_eq!(json["result"]["tools"].as_array().unwrap().len(), 1);
        assert_eq!(json["result"]["tools"][0]["name"], "voice");
        event.line = Some(r#"{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"voice","arguments":{"action":"meta"}}}"#.into());
        link.take(&app, "h", &event);
        assert_eq!(active.take_route(None), Some(crate::voice_route::Route::Meta));
    }

    #[test]
    fn only_the_voice_owner_can_transfer_or_end_a_call() {
        use crate::hosts::{FoundBy, Remote};
        use crate::state::{AppToolEvent, AppToolKind};
        use crate::voice_route::{Active, Route};
        let mut app = AppState::default();
        for host in ["work", "home"] {
            let mut remote = Remote::new(0, host.into(), wire::Where::default(), FoundBy::Local);
            remote.chats.push(wire::Session {
                id: format!("bot-{host}"),
                bot: Some(Some(wire::BotListing { name: "Juniper".into(), since: None, picture: None })),
                ..Default::default()
            });
            app.hosts.remotes.insert(host.into(), remote);
        }
        let link = Link::default();
        let bot = HostItem { host: "work".into(), id: "bot-work".into() };
        let meta = HostItem { host: "work".into(), id: "meta".into() };
        *link.chat.borrow_mut() = Some(meta.clone());
        for (conn, name, item) in [(1, "frames", &bot), (2, SERVER, &meta)] {
            link.take(&app, "work", &AppToolEvent {
                kind: AppToolKind::Open, conn, name: Some(name.into()), session: Some(item.id.clone()), line: None,
            });
        }
        let invoke = |conn, args: Value| {
            let event = AppToolEvent {
                kind: AppToolKind::Line, conn, name: None, session: None,
                line: Some(json!({"jsonrpc":"2.0","id":9,"method":"tools/call",
                    "params":{"name":"voice","arguments":args}}).to_string()),
            };
            let replies = link.take(&app, "work", &event);
            let [LinkOut::Send { line, .. }] = replies.as_slice() else { panic!("{replies:?}") };
            let reply: Value = serde_json::from_str(line).unwrap();
            reply["result"]["content"][0]["text"].as_str().unwrap().to_owned()
        };
        let lease = Active::claim(Some(bot));
        assert!(invoke(1, json!({"action":"list"})).contains("bot-home"));
        assert!(invoke(1, json!({"action":"switch","target":"Juniper"})).contains("More than one chat"));
        assert!(invoke(2, json!({"action":"end"})).contains("Only"));
        assert_eq!(lease.take_route(None), None);
        invoke(1, json!({"action":"meta"}));
        assert_eq!(lease.take_route(None), Some(Route::Meta));

        let next = Active::claim(None);
        next.take_route(Some(meta.clone()));
        assert!(invoke(1, json!({"action":"end"})).contains("Only"));
        invoke(2, json!({"action":"switch","target":"Juniper","host":"home"}));
        assert_eq!(lease.take_route(None), None);
        assert_eq!(next.take_route(Some(meta.clone())), Some(Route::Bot(HostItem {
            host: "home".into(), id: "bot-home".into(),
        })));
        invoke(2, json!({"action":"end"}));
        assert_eq!(next.take_route(Some(meta)), Some(Route::End));
        assert_eq!(next.take_route(None), None);
    }

    #[test]
    fn meta_on_claude_acts_only_with_run_commands_on() {
        let app = AppState::default();
        let of = |on: Option<bool>| Settings { meta_commands: on, ..Default::default() };
        let acts = start(&of(None), &app, "/", "hello").unwrap();
        assert_eq!(acts.mode.flatten().as_deref(), Some("auto"));
        let held = acts.disallowed_tools.unwrap();
        assert!(held.contains(&"AskUserQuestion".to_owned()) && !held.contains(&"Bash".to_owned()));
        let reads = start(&of(Some(false)), &app, "/", "hello").unwrap();
        assert_eq!(reads.mode.clone().flatten().as_deref(), Some("default"));
        assert!(COMMAND_TOOLS.iter().all(|t| reads.disallowed_tools.as_ref().unwrap().iter().any(|d| d == t)));
        // (the switch changed: a new chat, whichever way; and for one that began before it was kept how)
        for commands in [true, false] {
            let mut settings = of(Some(commands));
            crate::meta_settings::began(&mut settings, "m1", commands);
            assert!(crate::meta_settings::compatible(&settings, "m1", None));
            assert!(!crate::meta_settings::compatible(&settings, "m0", None));
            settings.meta_commands = Some(!commands);
            assert!(!crate::meta_settings::compatible(&settings, "m1", None));
        }
        let mut settings = of(None);
        for n in 0..25 {
            crate::meta_settings::began(&mut settings, &format!("m{n}"), true);
        }
        assert_eq!((settings.meta_chats.unwrap().len(), settings.meta_started.unwrap().len()), (20, 20));
    }

    #[test]
    fn codex_meta_uses_the_app_relay() {
        for (picked, value) in [("codex", "codex/default"), ("gpt-5.5","codex/gpt-5.5"), ("codex/gpt-5.5","codex/gpt-5.5")] {
            let mut settings = Settings { meta_model: Some(picked.into()), ..Default::default() };
            crate::meta_settings::began(&mut settings, "m1", false);
            assert!(crate::meta_settings::uses_codex(&settings));
            let on = |model: &str| wire::Session { model: Some(Some(model.into())), ..Default::default() };
            assert!(!crate::meta_settings::compatible(&settings, "m1", Some(&on("opus"))));
            assert!(crate::meta_settings::compatible(&settings, "m1", Some(&on(value))));
            let empty = start(&settings,&AppState::default(),"/","").unwrap();
            assert!(empty.prompt.is_none());
            assert_eq!(empty.app_tools, Some(vec![SERVER.to_owned()]));
            let start = start(&settings,&AppState::default(),"/","hello").unwrap();
            assert_eq!(start.model.flatten().as_deref(),Some(value));
            assert_eq!(start.app_tools, Some(vec![SERVER.to_owned()]));
            // (it only reads: nothing said of commands, no Auto mode)
            assert_eq!(start.system, Some(system_prompt("Baude", false)));
            assert_eq!((start.mode.flatten().as_deref(), start.disallowed_tools), (Some("default"), None));
        }
        assert!(!crate::meta_settings::uses_codex(&Settings::default()));
    }

    #[test]
    fn a_local_model_runs_meta_with_its_tools_and_no_commands() {
        let on = |model: &str| Settings { meta_model: Some(model.into()), ..Default::default() };
        for model in ["apple", "ollama/qwen3:4b", "openai/desk/qwen3:4b", "mlx-qwen", "agent/studio/mlx-qwen", "agent/studio/apple"] {
            let settings = on(model);
            let chat = start(&settings, &AppState::default(), "/", "hello").unwrap();
            assert_eq!(chat.model.flatten().as_deref(), Some(model));
            assert_eq!(chat.app_tools, Some(vec![SERVER.to_owned()]), "{model}");
            assert_eq!(chat.system, Some(system_prompt("Baude", false)), "{model}");
            assert_eq!((chat.mode.flatten().as_deref(), chat.disallowed_tools), (Some("default"), None), "{model}");
            assert!(crate::record::meta::start(&settings, "/", "hello".into()).is_ok(), "{model}");
        }
        // (its conversation goes on with that very model: another, or another host's of the name, begins a new one)
        let session = |model: &str| wire::Session { model: Some(Some(model.into())), ..Default::default() };
        let mut settings = on("ollama/qwen3:4b");
        crate::meta_settings::began(&mut settings, "m1", false);
        let goes_on = |model: &str| crate::meta_settings::compatible(&settings, "m1", Some(&session(model)));
        assert!(goes_on("ollama/qwen3:4b"));
        assert!(!goes_on("ollama/big") && !goes_on("openai/mesh-desk-ollama/qwen3:4b") && !goes_on("opus"));
        assert!(crate::meta_settings::goes_on(&on("opus"), Some(&session("haiku"))));
        let refused = start(&on("antigravity/default"), &AppState::default(), "/", "hello").unwrap_err();
        assert!(refused.contains("Antigravity") && !refused.contains("antigravity/"), "{refused}");
    }

    #[test]
    fn its_prompt_and_index_read() {
        let p = system_prompt("Baude", true);
        assert!(p.contains("Baude") && p.contains("Commands:"));
        let index = index_text(&Settings::default(), &AppState::default());
        assert!(index.contains("settings: accent=system"));
        assert!(index.contains("chats: 0"));
    }
}

/// A sent prompt is a hint, never part of the next draft. A send can be
/// acknowledged before the host reports Working, or finish between refreshes.
#[derive(Default)]
pub struct PendingPrompt {
    text: String,
    sequence: u64,
    replies: usize,
    saw_work: bool,
    /// When it was sent: stopped with no turn seen ends it only once STALL_S has gone (its agent never started).
    begun: Option<std::time::Instant>,
}

impl PendingPrompt {
    pub fn begin(&mut self, text: &str, replies: usize) -> u64 {
        self.sequence += 1;
        self.text = text.lines().collect::<Vec<_>>().join(" ");
        self.replies = replies;
        self.saw_work = false;
        self.begun = Some(std::time::Instant::now());
        self.sequence
    }

    /// So many more replies held of the conversation, from before what was: none of them this one's answer.
    pub fn earlier(&mut self, replies: usize) {
        self.replies += replies;
    }

    pub fn failed(&mut self, sequence: u64) {
        if self.sequence == sequence {
            self.text.clear();
        }
    }

    pub fn update(&mut self, state: Option<wire::SessionState>, replies: usize) {
        self.update_at(state, replies, std::time::Instant::now());
    }

    /// How long a message to a stopped conversation waits for its turn before it's taken as never started.
    pub const STALL_S: u64 = 45;

    fn update_at(&mut self, state: Option<wire::SessionState>, replies: usize, now: std::time::Instant) {
        use wire::SessionState::{Stopped, Waiting, Working};
        // (sent to a conversation whose agent isn't running (rotated, the host restarted): stopped till it's started
        // for this message, which isn't its end: the message stays shown till its turn's worked and ended, or
        // something's answered; a start that never comes, given up on after STALL_S)
        let stalled = state == Some(Stopped)
            && self.begun.is_some_and(|b| now.duration_since(b) >= std::time::Duration::from_secs(Self::STALL_S));
        if matches!(state, Some(Working | Waiting)) {
            self.saw_work = true;
        } else if self.saw_work || replies > self.replies || stalled {
            self.text.clear();
        }
    }

    pub fn text(&self) -> &str { &self.text }
}

#[test]
fn pending_meta_prompt_follows_the_turn() {
    use wire::SessionState::{Working, Waiting};
    let mut prompt = PendingPrompt::default();
    let first = prompt.begin("open a frame", 0);
    prompt.update(None, 0);
    assert_eq!(prompt.text(), "open a frame");
    prompt.update(Some(Working), 1);
    prompt.update(Some(Waiting), 1);
    assert_eq!(prompt.text(), "open a frame");
    prompt.update(None, 1);
    assert!(prompt.text().is_empty());
    let next = prompt.begin("more", 1);
    prompt.failed(first);
    assert_eq!(prompt.text(), "more");
    prompt.update(None, 2);
    assert!(prompt.text().is_empty());
    let last = prompt.begin("again", 2);
    prompt.failed(next);
    prompt.failed(last);
    assert!(prompt.text().is_empty());
}

#[test]
fn a_prompt_to_a_stopped_conversation_stays_till_its_turn() {
    use wire::SessionState::{Idle, Stopped, Working};
    let mut prompt = PendingPrompt::default();
    prompt.begin("split my window", 3);
    prompt.update(Some(Stopped), 3);
    prompt.update(Some(Idle), 3);
    prompt.update(Some(Stopped), 3);
    assert_eq!(prompt.text(), "split my window");
    prompt.update(Some(Working), 3);
    assert_eq!(prompt.text(), "split my window");
    prompt.update(Some(Idle), 4);
    assert!(prompt.text().is_empty());
    // (its agent never started: given up on once STALL_S has gone, not before)
    prompt.begin("again", 4);
    let begun = prompt.begun.unwrap();
    prompt.update_at(Some(Stopped), 4, begun + std::time::Duration::from_secs(5));
    assert_eq!(prompt.text(), "again");
    prompt.update_at(Some(Stopped), 4, begun + std::time::Duration::from_secs(PendingPrompt::STALL_S));
    assert!(prompt.text().is_empty());
}
