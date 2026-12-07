//! What the status bar under a chat shows (windowproc.update_status, update_tasks_indicator, chatparts.ContextMeter),
//! read from the network and the chat's transcript: the working dots, the host, the folder and what the last turn did,
//! the background tasks, the cost, the context. Each frontend draws it.

use std::collections::HashMap;

use serde_json::Value;

use crate::{
    copy::say,
    desktop,
    model_menus::{self as mm, Dots, HostModels, Meter},
    state::{AppState, HostItem},
    transcript::History,
    wire::types::{Session, SessionState},
};

/// What the status bar shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub dots: Dots,
    /// "local", or the chat's host's name.
    pub host: String,
    pub host_tip: String,
    /// The folder as people say it, then what the last turn did (status_extra).
    pub folder: String,
    pub extra: String,
    /// The background tasks button: its label and tooltip; None: hidden.
    pub tasks: Option<(String, String)>,
    pub cost: String,
    pub meter: Meter,
}

impl Status {
    /// The bar with no chat (a new one).
    pub fn empty() -> Self {
        Self {
            meter: Meter::new(None, None, false),
            host: say("senders.local", &[]),
            cost: mm::cost(0.0, None),
            ..Default::default()
        }
    }

    /// The folder, then what the last turn did, as the bar's one line has them.
    pub fn line(&self) -> String {
        if self.extra.is_empty() {
            self.folder.clone()
        } else {
            format!("{}   {}", self.folder, self.extra)
        }
    }
}

/// Whether a chat's turn is running (working, or asking).
pub fn busy(chat: &Session) -> bool {
    matches!(
        chat.state,
        Some(SessionState::Working | SessionState::Waiting)
    )
}

/// What the bar's read from, besides the network.
pub struct Facts<'a> {
    /// The open chat (None: a new one) and the host it's (to be) on.
    pub item: Option<&'a HostItem>,
    pub host: Option<&'a str>,
    /// What the chat's agent said of its context (get_context_usage), when it has.
    pub usage: Option<Value>,
    pub history: &'a History,
    /// The window each model was last seen with (maxTokens), kept by the window across chats.
    pub windows: &'a mut HashMap<String, u64>,
    /// Seconds since the chat was last heard from.
    pub since: f64,
    /// The window's folder, for a chat that hasn't said its own.
    pub cwd: &'a str,
}

/// The bar, and whether the chat's turn is running.
pub fn read(app: &AppState, facts: Facts) -> (Status, bool) {
    let item = facts.item;
    let chat = item.and_then(|item| app.session(item));
    let remote = facts.host.and_then(|host| app.hosts.remotes.get(host));
    let ended = item.and_then(|item| serde_json::to_value(remote?.turn_ended.get(&item.id)?).ok());
    let usage = facts
        .usage
        .or_else(|| chat.and_then(|c| serde_json::to_value(c.context.clone().flatten()?).ok()));
    // (the window its model has before its session says: as its provider lists it, else as its last session said)
    let model = chat
        .and_then(|c| c.model.clone().flatten())
        .unwrap_or_else(|| "default".into());
    let window = facts
        .host
        .map(|host| HostModels::read(app, host))
        .and_then(|m| {
            m.host_models
                .iter()
                .find(|x| x["value"] == model.as_str())?["window"]
                .as_u64()
        })
        .or_else(|| facts.windows.get(&model).copied());
    let mine = remote.is_some_and(|r| r.mine());
    // (kept by its value for a chat here, with its host for another's: window_key)
    let key = match facts.host {
        Some(host) if !mine => format!("{model}@{host}"),
        _ => model.clone(),
    };
    let window = window.or_else(|| said_window(&key));
    if let Some(max) = usage
        .as_ref()
        .and_then(|u| u["maxTokens"].as_u64())
        .filter(|m| *m > 0)
    {
        facts.windows.insert(model.clone(), max);
        remember_window(&key, max);
    }
    let name = remote.map(|r| r.label().unwrap_or(&r.key).to_owned());
    let home = remote.and_then(|r| r.info.as_ref()?.home.clone());
    let address = remote.and_then(|r| r.through().map(str::to_owned));
    let busy = chat.is_some_and(busy);
    let asking = chat.is_some_and(|c| c.state == Some(SessionState::Waiting));
    let running = chat.map(|c| running(c, facts.history)).unwrap_or_default();
    let path = chat
        .and_then(|chat| chat.cwd.clone().flatten())
        .unwrap_or_else(|| facts.cwd.to_owned());
    let said_model = chat.and_then(|c| c.model.clone().flatten());
    let extra = ended
        .as_ref()
        .map(|e| &e["result"])
        .filter(|r| r.is_object() && r.get("usage").is_some())
        .map(mm::last_turn)
        .unwrap_or_default();
    let account = chat
        .and_then(|c| serde_json::to_value(c.account.clone().flatten()?).ok())
        .and_then(|a| a["name"].as_str().map(str::to_owned));
    let status = Status {
        dots: mm::dots(busy, asking, facts.since, !running.is_empty()),
        host: if mine || name.is_none() {
            say("senders.local", &[])
        } else {
            name.unwrap_or_default()
        },
        host_tip: mm::host_tip(
            (!mine).then_some(address.as_deref()).flatten(),
            account.as_deref(),
        ),
        folder: desktop::pretty_path(&path, home.as_deref()),
        extra,
        tasks: mm::tasks(&running),
        cost: mm::cost(facts.history.cost.unwrap_or(0.0), said_model.as_deref()),
        meter: Meter::new(usage.as_ref(), window, false),
    };
    (status, busy)
}

/// The chat's background tasks (is it a subagent, what it is): its running tasks as its transcript says them, then
/// its commands.
fn running(chat: &Session, history: &History) -> Vec<(bool, String)> {
    let value = serde_json::to_value(chat).unwrap_or_default();
    let mut out: Vec<(bool, String)> = value["running_tasks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| t.as_str())
        .map(|id| {
            history.tasks.get(id).map_or((false, id.to_owned()), |t| {
                (
                    t.task_type.as_deref() == Some("local_agent"),
                    t.description.clone().unwrap_or_else(|| id.to_owned()),
                )
            })
        })
        .collect();
    for command in value["commands"].as_array().into_iter().flatten() {
        let what = command["what"]
            .as_str()
            .or(command["command"].as_str())
            .unwrap_or("");
        out.push((false, what.to_owned()));
    }
    out
}

/// Where the windows sessions have said their models have are kept, for Baude and Record alike
/// (models.said_windows_path: the cache folder's baude/windows.json).
fn said_windows_path() -> Option<std::path::PathBuf> {
    let configured = |key: &str| {
        std::env::var_os(key)
            .filter(|p| !p.is_empty())
            .map(std::path::PathBuf::from)
    };
    let cache = configured("XDG_CACHE_HOME").or_else(|| configured("HOME").map(|h| h.join(".cache")))?;
    Some(cache.join("baude").join("windows.json"))
}

fn said_windows() -> serde_json::Map<String, Value> {
    said_windows_path()
        .and_then(|path| std::fs::read(path).ok())
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default()
}

/// The window a session of a model (its window_key) last said it had (models.said_window).
pub fn said_window(key: &str) -> Option<u64> {
    said_windows().get(key)?.as_u64().filter(|n| *n > 0)
}

/// A session of a model's said its window: kept for its next one's, before it says (models.remember_window).
pub fn remember_window(key: &str, tokens: u64) {
    if key.is_empty() || tokens == 0 || said_window(key) == Some(tokens) {
        return;
    }
    let Some(path) = said_windows_path() else { return };
    let mut all = said_windows();
    all.insert(key.to_owned(), tokens.into());
    let Some(folder) = path.parent() else { return };
    // (whole, then in its place)
    let _ = std::fs::create_dir_all(folder).and_then(|()| {
        let mut file = tempfile::NamedTempFile::new_in(folder)?;
        std::io::Write::write_all(&mut file, &serde_json::to_vec(&Value::Object(all))?)?;
        file.persist(&path).map(|_| ()).map_err(|e| e.error)
    });
}
