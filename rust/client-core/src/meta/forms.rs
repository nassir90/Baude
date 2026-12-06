//! Meta's forms (open_form, fill_form): add_host, new_group and spawn_agent, as the app's own dialogs have them
//! (windowremote's host_form, group_form, spawn_form), kept with the reply that brought them up as their spec
//! ({kind: form, form, id, values, state, pinned, error, said}). Their fields, what's wrong with them and what
//! submitting does are here; the frontends draw them (view) and pass edits back (MetaCore::form_edit…).

use serde_json::{Value, json};

use super::{
    core::{Answer, Effect, Event, HostAsk, MetaCore},
    tools,
    text::say,
};
use crate::state::HostItem;

/// What a form open in this window holds beyond its spec: a submit sent and not answered yet.
#[derive(Clone, Debug, Default)]
pub struct Live {
    pub sending: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FieldKind {
    /// A line of text (its placeholder).
    Text(String),
    /// A picked one of (value, label, tooltip).
    Choice(Vec<(String, String, String)>),
    /// Lines of text.
    Long,
}

#[derive(Clone, Debug)]
pub struct Field {
    pub name: &'static str,
    pub label: String,
    pub about: &'static str,
    pub kind: FieldKind,
    pub value: String,
}

/// A form as it's drawn: its heading, what it says, its fields as they're filled, what's wrong, its state.
#[derive(Clone, Debug)]
pub struct FormView {
    pub id: String,
    pub form: String,
    pub heading: String,
    pub body: String,
    pub verb: String,
    pub fields: Vec<Field>,
    /// What's wrong, shown once something's typed (or it was submitted wrong).
    pub wrong: Option<String>,
    /// Whether it can be submitted now.
    pub ready: bool,
    pub state: String,
    /// What came of it, once it's submitted or cancelled.
    pub said: Option<String>,
    pub pinned: bool,
    pub tooltip: Option<String>,
}

impl FormView {
    pub fn open(&self) -> bool {
        self.state == "open"
    }
}

/// The app's forms: (name, what it's for).
pub fn forms() -> Vec<(&'static str, &'static str)> {
    vec![
        ("add_host", "add a host Baude reaches over ssh"),
        ("new_group", "make a group of chats"),
        ("spawn_agent", "start a chat (a session) on a host: the host, then what it offers to run, the folder, group and prompt"),
    ]
}

fn copy(key: &str, fallback: &str) -> String {
    if crate::copy::has(key) { say(key, &[]) } else { fallback.to_owned() }
}

/// What ssh can be pointed at: user@host, or an alias in ~/.ssh/config.
fn is_dest(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with('-')
        && text.chars().all(|c| c.is_ascii_alphanumeric() || "@.-_:[]".contains(c))
        && text.matches('@').count() <= 1
}

/// The models a host offers: (value, name, slug), its own, else Claude's.
fn offered(core: &MetaCore, host: &str) -> Vec<(String, String, String)> {
    let listed: Vec<Value> = core
        .network
        .as_ref()
        .map(|n| {
            n.read(|app| {
                app.hosts
                    .remotes
                    .get(host)
                    .and_then(|r| r.info.as_ref())
                    .and_then(|i| serde_json::to_value(i).ok())
                    .and_then(|i| i["models"].as_array().cloned())
                    .unwrap_or_default()
            })
        })
        .unwrap_or_default();
    let out: Vec<(String, String, String)> = listed
        .iter()
        .filter_map(|m| {
            let value = m["value"].as_str()?;
            (value != "codex/default").then(|| {
                let name = m["label"].as_str().or(m["name"].as_str()).unwrap_or(value).to_owned();
                (value.to_owned(), name, m["slug"].as_str().unwrap_or(value).to_owned())
            })
        })
        .collect();
    if out.is_empty() {
        super::settings::MODELS_OFFERED.iter().map(|(v, n)| ((*v).to_owned(), (*n).to_owned(), (*v).to_owned())).collect()
    } else {
        out
    }
}

/// A host's folder last used (remote_folders), else its home; this machine's: the window's folder.
fn folder_for(core: &MetaCore, host: &str) -> String {
    let st = core.settings.current();
    if let Some(f) = st.0.get("remote_folders").and_then(|r| r.get(host)).and_then(Value::as_str) {
        return f.to_owned();
    }
    let local = core.network.as_ref().is_some_and(|n| n.read(|app| app.hosts.remotes.get(host).is_some_and(|r| r.is_local())));
    if local && let Some(cwd) = core.window.cwd.as_ref() {
        return cwd.to_string_lossy().into_owned();
    }
    core.network
        .as_ref()
        .and_then(|n| {
            n.read(|app| {
                app.hosts.remotes.get(host).and_then(|r| r.info.as_ref()).and_then(|i| serde_json::to_value(i).ok()).and_then(|i| i["home"].as_str().map(str::to_owned))
            })
        })
        .unwrap_or_else(|| "~".into())
}

/// The hosts a chat can start on: connected ones, this machine's first.
fn spawn_hosts(core: &MetaCore) -> Vec<(String, String, String)> {
    let Some(network) = core.network.as_ref() else {
        return vec![("local".into(), copy("new_session.this_machine", "This machine"), String::new())];
    };
    let mut out: Vec<(bool, String, String)> = network.read(|app| {
        app.hosts
            .remotes
            .iter()
            .filter(|(_, r)| r.alive())
            .map(|(k, r)| {
                let name = if r.is_local() { copy("new_session.this_machine", "This machine") } else { r.label().unwrap_or(k).to_owned() };
                (!r.is_local(), k.clone(), name)
            })
            .collect()
    });
    out.sort();
    out.into_iter().map(|(_, k, n)| (k, n, String::new())).collect()
}

/// The form's fields, filled from its spec's values.
fn fields(core: &MetaCore, name: &str, values: &Value) -> Vec<Field> {
    let v = |f: &str| values[f].as_str().map(str::to_owned);
    match name {
        "add_host" => vec![Field {
            name: "destination",
            label: copy("meta_forms.destination", "Destination"),
            about: "user@host, or an alias in ~/.ssh/config",
            kind: FieldKind::Text(copy("new_session.host_placeholder", "user@host")),
            value: v("destination").unwrap_or_default(),
        }],
        "new_group" => vec![Field {
            name: "name",
            label: copy("meta_app.its_name", "Name"),
            about: "the group's name",
            kind: FieldKind::Text(copy("meta_app.its_name", "Name")),
            value: v("name").unwrap_or_default(),
        }],
        "spawn_agent" => {
            let hosts = spawn_hosts(core);
            let host = v("host").filter(|h| hosts.iter().any(|x| &x.0 == h)).or_else(|| hosts.first().map(|h| h.0.clone())).unwrap_or_default();
            let models = offered(core, &host);
            let agent = v("agent").filter(|a| models.iter().any(|m| &m.0 == a)).or_else(|| models.first().map(|m| m.0.clone())).unwrap_or_default();
            vec![
                Field { name: "host", label: copy("new_session.host", "Host"), about: "the host it runs on", kind: FieldKind::Choice(hosts), value: host.clone() },
                Field { name: "agent", label: copy("common.model", "Model"), about: "what runs it: one of the host's", kind: FieldKind::Choice(models), value: agent },
                Field {
                    name: "folder",
                    label: copy("common.folder", "Folder"),
                    about: "the folder it starts in, on that host",
                    kind: FieldKind::Text(String::new()),
                    value: v("folder").unwrap_or_else(|| folder_for(core, &host)),
                },
                Field { name: "group", label: copy("new_session.group", "Group"), about: "its group (or empty)", kind: FieldKind::Text(String::new()), value: v("group").unwrap_or_default() },
                Field { name: "prompt", label: copy("common.prompt", "Prompt"), about: "what it's asked first", kind: FieldKind::Long, value: v("prompt").unwrap_or_default() },
            ]
        }
        _ => Vec::new(),
    }
}

fn heading(name: &str) -> (String, String, String) {
    match name {
        "add_host" => (copy("new_session.add_host", "Add a host"), String::new(), copy("common.add", "Add")),
        "new_group" => (copy("new_session.new_group", "New group"), copy("new_session.group_body", ""), copy("common.create", "Create")),
        _ => (copy("new_session.start_chat", "Start a chat"), String::new(), copy("new_session.start", "Start")),
    }
}

/// What's wrong with a form as it's filled, if anything.
fn check(core: &MetaCore, name: &str, fields: &[Field]) -> Option<String> {
    let get = |f: &str| fields.iter().find(|x| x.name == f).map(|x| x.value.trim().to_owned()).unwrap_or_default();
    match name {
        "add_host" => (!is_dest(&get("destination"))).then(|| "Where ssh goes: user@host, or an alias in ~/.ssh/config".to_owned()),
        "new_group" => {
            let n = get("name").split_whitespace().collect::<Vec<_>>().join(" ");
            if n.is_empty() {
                Some(copy("new_session.group_needs_name", "A group needs a name"))
            } else if tools::known_groups(core).contains(&n) {
                Some(if crate::copy::has("new_session.group_exists") { say("new_session.group_exists", &[("name", &n)]) } else { format!("There's a group {n} already") })
            } else {
                None
            }
        }
        "spawn_agent" => {
            if get("host").is_empty() {
                Some("No host is connected".into())
            } else if get("agent").is_empty() {
                Some("That host offers nothing to run".into())
            } else {
                None
            }
        }
        _ => Some(format!("No form {name}")),
    }
}

/// Values put in a form's fields (a choice by its value or its label, any case): the fields that took none.
fn fill(core: &MetaCore, name: &str, values: &mut Value, given: &Value) -> Vec<String> {
    let mut missed = Vec::new();
    let Some(given) = given.as_object() else { return missed };
    // (the host first: what it offers depends on it)
    let mut keys: Vec<&String> = given.keys().collect();
    keys.sort_by_key(|k| *k != "host");
    for key in keys {
        let raw = &given[key];
        let text = raw.as_str().map_or_else(|| raw.to_string(), str::to_owned);
        let all = fields(core, name, values);
        let Some(field) = all.iter().find(|f| f.name == key) else {
            missed.push(key.clone());
            continue;
        };
        let value = match &field.kind {
            FieldKind::Choice(choices) => {
                let t = text.trim().to_lowercase();
                match choices.iter().find(|(v, l, s)| v.to_lowercase() == t || l.to_lowercase() == t || s.to_lowercase() == t) {
                    Some((v, _, _)) => v.clone(),
                    None => {
                        missed.push(key.clone());
                        continue;
                    }
                }
            }
            _ => text,
        };
        values[field.name] = json!(value);
        if field.name == "host" {
            // (another host: its folder and what it runs, unless they're given too)
            if !given.contains_key("folder") {
                values["folder"] = json!(folder_for(core, &value));
            }
            if !given.contains_key("agent") {
                values.as_object_mut().unwrap().remove("agent");
            }
        }
    }
    missed
}

fn values_of(fields: &[Field]) -> Value {
    Value::Object(fields.iter().map(|f| (f.name.to_owned(), json!(f.value))).collect())
}

/// A form's spec as it's drawn.
pub fn view(core: &MetaCore, spec: &Value) -> FormView {
    let name = spec["form"].as_str().unwrap_or("").to_owned();
    let (heading, body, verb) = heading(&name);
    let all = fields(core, &name, &spec["values"]);
    let state = spec["state"].as_str().unwrap_or("open").to_owned();
    let open = state == "open";
    let problem = if open { check(core, &name, &all) } else { None };
    let filled = all.iter().any(|f| !f.value.trim().is_empty() && !matches!(f.kind, FieldKind::Choice(_)) && f.name != "folder");
    let error = spec["error"].as_str().map(str::to_owned);
    let pinned = spec["pinned"].as_bool().unwrap_or(true);
    let body = if name == "spawn_agent" {
        let st = core.settings.current();
        let runs: Vec<String> = [core.window.effort.clone(), core.window.mode.clone()].into_iter().flatten().collect();
        let _ = st;
        if runs.is_empty() { body } else { format!("With the top bar's {}", runs.join(" · ")) }
    } else {
        body
    };
    let said = match state.as_str() {
        "submitted" => Some(if crate::copy::has("meta.form_done") {
            say("meta.form_done", &[("said", spec["said"].as_str().unwrap_or(&verb))])
        } else {
            spec["said"].as_str().unwrap_or("").to_owned()
        }),
        "cancelled" => Some(copy("meta.cancelled", "Cancelled")),
        _ => None,
    };
    FormView {
        id: spec["id"].as_str().unwrap_or("").to_owned(),
        form: name,
        heading,
        body,
        verb,
        ready: open && problem.is_none() && !core.forms.get(spec["id"].as_str().unwrap_or("")).is_some_and(|l| l.sending),
        wrong: if open && (filled || error.is_some()) { error.or(problem) } else { None },
        fields: all,
        state,
        said: said.filter(|s| !s.is_empty()),
        pinned,
        tooltip: open.then(|| if pinned { copy("meta.unpin_tip", "Right-click to unpin") } else { copy("meta.pin_tip", "Right-click to pin") }),
    }
}

/// Every form shown in the conversation and the turn going, as kept, the newest last.
pub fn all_specs(core: &MetaCore) -> Vec<Value> {
    let mut out = Vec::new();
    let mut take = |items: &Value| {
        for it in items.as_array().into_iter().flatten() {
            for s in it["shown"].as_array().into_iter().flatten() {
                if s["kind"] == "form" {
                    out.push(s.clone());
                }
            }
        }
    };
    for m in &core.store.messages {
        take(&m["items"]);
    }
    if let Some(t) = core.turn.as_ref() {
        take(&Value::Array(t.items.clone()));
        for s in &t.shown {
            if s["kind"] == "form" && !out.iter().any(|o| o["id"] == s["id"]) {
                out.push(s.clone());
            }
        }
    }
    out
}

/// The form pinned over the conversation: the last one open and pinned (the frontends pin it once its place has
/// scrolled up past the pane's top).
pub fn pinnable(core: &MetaCore) -> Option<String> {
    all_specs(core)
        .into_iter()
        .rev()
        .find(|s| s["state"].as_str().unwrap_or("open") == "open" && s["pinned"].as_bool().unwrap_or(true))
        .and_then(|s| s["id"].as_str().map(str::to_owned))
}

pub fn open_form(core: &mut MetaCore, args: &Value) -> Result<Answer, String> {
    let name = args["form"].as_str().unwrap_or("").trim().to_owned();
    if !forms().iter().any(|(n, _)| *n == name) {
        return Err(format!("No form {name:?}: they're {} (app_index forms).", forms().iter().map(|f| f.0).collect::<Vec<_>>().join(", ")));
    }
    let mut values = values_of(&fields(core, &name, &json!({})));
    let missed = fill(core, &name, &mut values, &args["values"]);
    let all = fields(core, &name, &values);
    let values = values_of(&all);
    let id = uuid::Uuid::new_v4().simple().to_string()[..6].to_owned();
    core.show(json!({"kind": "form", "form": name, "id": id, "values": values, "state": "open", "pinned": true}));
    core.forms.insert(id.clone(), Live::default());
    let described: Vec<Value> = all
        .iter()
        .map(|f| {
            let mut d = json!({"field": f.name, "what": f.about, "value": f.value});
            if let FieldKind::Choice(c) = &f.kind {
                d["choices"] = json!(c.iter().map(|(v, l, _)| if v == l { v.clone() } else { format!("{v} ({l})") }).collect::<Vec<_>>());
            }
            d
        })
        .collect();
    let (heading, _, _) = heading(&name);
    let problem = check(core, &name, &all);
    Ok(Answer::text(format!(
        "Form {id} ({heading}) is up for the user to finish and submit; you don't submit it. Its fields: {}. {}{}",
        serde_json::to_string(&described).unwrap_or_default(),
        if missed.is_empty() { String::new() } else { format!("Not filled (no such field, or not one of its choices): {}. ", missed.join(", ")) },
        problem.map_or("It's ready to submit.".to_owned(), |p| format!("Still wrong: {p}"))
    )))
}

pub fn fill_form(core: &mut MetaCore, args: &Value) -> Result<Answer, String> {
    let id = args["id"].as_str().unwrap_or("").trim().to_owned();
    let spec = core.form_spec_mut(&id).map(|s| s.clone()).ok_or_else(|| format!("No form {id:?} of yours: open_form gives a form's id."))?;
    let state = spec["state"].as_str().unwrap_or("open");
    if state != "open" {
        return Err(format!("That form is {state} already."));
    }
    let name = spec["form"].as_str().unwrap_or("").to_owned();
    let mut values = spec["values"].clone();
    let missed = fill(core, &name, &mut values, &args["values"]);
    let all = fields(core, &name, &values);
    let problem = check(core, &name, &all);
    if let Some(s) = core.form_spec_mut(&id) {
        s["values"] = values_of(&all);
        s["error"] = Value::Null;
    }
    core.save();
    core.push_effect(Effect::RedrawLive);
    let missed = if missed.is_empty() { String::new() } else { format!(" Not filled: {}.", missed.join(", ")) };
    Ok(Answer::text(match problem {
        Some(p) => format!("Filled.{missed} Still wrong: {p}"),
        None => format!("Filled:{missed} it's ready for the user to submit."),
    }))
}

/// A field typed in or picked, by the user.
pub fn edited(core: &mut MetaCore, id: &str, field: &str, value: &str) {
    let Some(spec) = core.form_spec_mut(id).map(|s| s.clone()) else { return };
    if spec["state"].as_str().unwrap_or("open") != "open" {
        return;
    }
    let name = spec["form"].as_str().unwrap_or("").to_owned();
    let mut values = spec["values"].clone();
    fill(core, &name, &mut values, &json!({field: value}));
    let all = fields(core, &name, &values);
    if let Some(s) = core.form_spec_mut(id) {
        s["values"] = values_of(&all);
        s["error"] = Value::Null;
    }
    core.save();
    core.push_effect(Effect::RedrawLive);
}

fn closed(core: &mut MetaCore, id: &str, state: &str, said: Option<String>) {
    if let Some(s) = core.form_spec_mut(id) {
        s["state"] = json!(state);
        s["error"] = Value::Null;
        if let Some(said) = said {
            s["said"] = json!(said);
        }
    }
    core.forms.remove(id);
    core.save();
    core.push_effect(Effect::Redraw);
}

fn wrong(core: &mut MetaCore, id: &str, error: String) {
    if let Some(s) = core.form_spec_mut(id) {
        s["error"] = json!(error);
    }
    if let Some(l) = core.forms.get_mut(id) {
        l.sending = false;
    }
    core.push_effect(Effect::RedrawLive);
}

pub fn submit(core: &mut MetaCore, id: &str) {
    let Some(spec) = core.form_spec_mut(id).map(|s| s.clone()) else { return };
    if spec["state"].as_str().unwrap_or("open") != "open" || core.forms.get(id).is_some_and(|l| l.sending) {
        return;
    }
    let name = spec["form"].as_str().unwrap_or("").to_owned();
    let all = fields(core, &name, &spec["values"]);
    if let Some(problem) = check(core, &name, &all) {
        return wrong(core, id, problem);
    }
    let get = |f: &str| all.iter().find(|x| x.name == f).map(|x| x.value.trim().to_owned()).unwrap_or_default();
    let (heading, _, _) = heading(&name);
    match name.as_str() {
        "add_host" => {
            let to = get("destination");
            let address = serde_json::from_value(json!({"via": "ssh", "dest": to})).ok();
            let added = match (core.network.as_ref(), address) {
                (Some(n), Some(a)) => n.add(a, true).is_some(),
                _ => false,
            };
            if !added {
                return wrong(core, id, "Where ssh goes: user@host, or an alias in ~/.ssh/config".into());
            }
            if crate::copy::has("hosts.looking_for_baude") {
                core.toast(say("hosts.looking_for_baude", &[("dest", &to)]));
            }
            let said = format!("looking for Baude on {to}");
            core.tell(format!("(The user submitted the form {id}, {heading}: {said})"));
            closed(core, id, "submitted", Some(said));
        }
        "new_group" => {
            let n = get("name").split_whitespace().collect::<Vec<_>>().join(" ");
            let st = core.settings.current();
            let mut names = tools::made_groups(&st);
            names.push(n.clone());
            let mut map = serde_json::Map::new();
            map.insert("group_names".into(), json!(names));
            if let Err(e) = core.settings.update(map) {
                return wrong(core, id, e.to_string());
            }
            core.push_effect(Effect::MarksChanged);
            let said = format!("made group {n}");
            core.tell(format!("(The user submitted the form {id}, {heading}: {said})"));
            closed(core, id, "submitted", Some(said));
        }
        "spawn_agent" => {
            let host = get("host");
            let Some(client) = core.network.as_ref().and_then(|n| n.client(&host)) else {
                return wrong(core, id, "That host isn't connected".into());
            };
            let folder = if get("folder").is_empty() { "~".to_owned() } else { get("folder") };
            let model = get("agent");
            let mode = if model.starts_with("codex") { "default".to_owned() } else { core.window.mode.clone().unwrap_or_else(|| "auto".into()) };
            let request = json!({"op": "start", "prompt": get("prompt"), "cwd": folder, "model": model,
                "effort": core.window.effort, "mode": mode, "group": get("group"), "attach": true});
            let mut map = serde_json::Map::new();
            let mut folders = core.settings.current().0.get("remote_folders").cloned().unwrap_or_else(|| json!({}));
            folders[&host] = json!(folder);
            map.insert("remote_folders".into(), folders);
            let _ = core.settings.update(map);
            if let Some(l) = core.forms.get_mut(id) {
                l.sending = true;
            }
            let events = core.events.clone();
            let what = HostAsk::Started { host: host.clone(), form: id.to_owned(), group: get("group"), folder };
            let job = async move {
                let reply = tools::ask_host(&client, request, "started").await.map_err(|e| e.to_string());
                let _ = events.send(Event::Host { what, reply });
            };
            if let Ok(h) = tokio::runtime::Handle::try_current() {
                h.spawn(job);
            } else if let Some(h) = tools::RUNTIME.get() {
                h.spawn(job);
            }
            core.push_effect(Effect::RedrawLive);
        }
        _ => {}
    }
}

/// A chat started from spawn_agent: opened, and the form submitted; else what went wrong said on it.
pub fn started(core: &mut MetaCore, what: HostAsk, reply: Result<Value, String>) {
    let HostAsk::Started { host, form, .. } = what else { return };
    match reply {
        Ok(r) => {
            let session = r["session"].as_str().or(r["id"].as_str()).unwrap_or("").to_owned();
            let name = spawn_hosts(core).into_iter().find(|h| h.0 == host).map(|h| h.1).unwrap_or(host.clone());
            let said = format!("starting it on {name}");
            core.tell(format!("(The user submitted the form {form}, {}: {said})", heading("spawn_agent").0));
            closed(core, &form, "submitted", Some(said));
            if !session.is_empty() {
                core.open_chat(HostItem { host, id: session });
            }
        }
        Err(e) => wrong(core, &form, e),
    }
}

pub fn cancel(core: &mut MetaCore, id: &str) {
    let Some(spec) = core.form_spec_mut(id).map(|s| s.clone()) else { return };
    if spec["state"].as_str().unwrap_or("open") != "open" {
        return;
    }
    let (heading, _, _) = heading(spec["form"].as_str().unwrap_or(""));
    core.tell(format!("(The user cancelled the form {id}, {heading}.)"));
    closed(core, id, "cancelled", None);
}

pub fn set_pinned(core: &mut MetaCore, id: &str, pinned: bool) {
    if let Some(s) = core.form_spec_mut(id) {
        s["pinned"] = json!(pinned);
    }
    core.save();
    core.push_effect(Effect::RedrawLive);
}

/// A scene's: a reply that brought a form up (open_form, as Meta calls it), kept in the conversation.
pub fn scene_form(core: &mut MetaCore, name: &str, said: &str) {
    let mut turn = super::core::Turn::default();
    turn.items.push(json!({"kind": "tool", "id": "t1", "name": "open_form", "input": {"form": name}, "state": "done", "shown": [], "actions": []}));
    turn.at = Some(0);
    core.turn = Some(turn);
    let _ = open_form(core, &json!({"form": name}));
    let items = core.turn.take().map(|t| t.items).unwrap_or_default();
    core.store.messages.push(json!({"role": "meta", "text": said, "t": 0, "items": items}));
    core.push_effect(Effect::Redraw);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destinations() {
        assert!(is_dest("user@host"));
        assert!(is_dest("alias"));
        assert!(!is_dest("-oProxyCommand=x"));
        assert!(!is_dest("a b"));
        assert!(!is_dest(""));
    }
}
