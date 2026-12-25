//! Meta's forms (open_form, fill_form): the app's own forms brought up in Meta's pane,
//! under its reply, for the user to finish and submit (Meta never submits one): Add a host, New group, Start a chat.
//! Their fields, what's still wrong with them, what they're said to Meta as, and what submitting one does, here; a
//! head draws them and does what submit says.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::{copy::say, state::{AppState, Settings}};

/// A form's values, by field name.
pub type Values = BTreeMap<String, String>;

/// The forms there are: (name, what it's for), as app_index lists them.
pub const FORMS: [(&str, &str); 3] = [
    ("add_host", "add a host Baude reaches over ssh"),
    ("new_group", "make a group of chats"),
    ("spawn_agent", "start an agent (a session) on a host: the host, then what it offers to run, the folder, group and prompt"),
];

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// One line.
    Text { placeholder: String },
    /// Several lines (a prompt).
    Long,
    /// One of these (value, label).
    Choice(Vec<(String, String)>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: &'static str,
    pub label: String,
    /// What it is, as Meta's told.
    pub what: &'static str,
    pub kind: Kind,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Form {
    pub name: &'static str,
    pub heading: String,
    pub body: String,
    pub verb: String,
    pub fields: Vec<Field>,
}

/// What submitting a form does (the head does it).
#[derive(Clone, Debug, PartialEq)]
pub enum Submit {
    AddHost { address: crate::wire::types::Where, dest: String },
    NewGroup(String),
    /// A chat started on host (its key), running model, in folder, in group, asked prompt.
    Spawn { host: String, model: String, folder: String, group: Option<String>, prompt: String },
}

/// The hosts a chat may be started on: (key, name), this machine's first.
fn hosts(app: &AppState) -> Vec<(String, String)> {
    let mut out: Vec<(String, String, bool)> = app
        .hosts
        .remotes
        .iter()
        .filter(|(_, r)| r.alive() && !r.deactivated)
        .map(|(key, r)| (key.clone(), r.label().unwrap_or(key).to_owned(), r.is_local()))
        .collect();
    out.sort_by_key(|(_, name, local)| (!local, name.to_lowercase()));
    out.into_iter().map(|(k, n, _)| (k, n)).collect()
}

/// What a host offers to run: (value, label).
fn offered(app: &AppState, host: &str) -> Vec<(String, String)> {
    let Some(info) = app.hosts.remotes.get(host).and_then(|r| r.info.as_ref()) else { return Vec::new() };
    crate::models::models_from_info(info)
        .into_iter()
        .filter(|m| m.value != "codex/default" && !m.value.is_empty())
        .map(|m| (m.value.clone(), m.display_name.clone().unwrap_or(m.value)))
        .collect()
}

fn home(app: &AppState, host: &str) -> String {
    app.hosts.remotes.get(host).and_then(|r| r.info.as_ref()?.home.clone()).unwrap_or_else(|| "~".into())
}

/// A form by its name, as it is now (spawn_agent's choices: the hosts up now, what the one picked offers).
pub fn form(name: &str, app: &AppState, values: &Values) -> Option<Form> {
    Some(match name {
        "add_host" => Form {
            name: "add_host",
            heading: say("new_session.add_host", &[]),
            body: String::new(),
            verb: say("common.add", &[]),
            fields: vec![Field {
                name: "destination",
                label: say("new_session.host", &[]),
                what: "user@host, or an alias in ~/.ssh/config",
                kind: Kind::Text { placeholder: say("new_session.host_placeholder", &[]) },
            }],
        },
        "new_group" => Form {
            name: "new_group",
            heading: say("new_session.new_group", &[]),
            body: say("new_session.group_body", &[]),
            verb: say("common.create", &[]),
            fields: vec![Field {
                name: "name",
                label: say("meta_app.its_name", &[]),
                what: "the group's name",
                kind: Kind::Text { placeholder: say("meta_app.its_name", &[]) },
            }],
        },
        "spawn_agent" => {
            let hosts = hosts(app);
            let host = values.get("host").cloned().or_else(|| hosts.first().map(|h| h.0.clone())).unwrap_or_default();
            Form {
                name: "spawn_agent",
                heading: say("new_session.start_chat", &[]),
                body: String::new(),
                verb: say("new_session.start", &[]),
                fields: vec![
                    Field { name: "host", label: say("new_session.host", &[]), what: "the host it runs on", kind: Kind::Choice(hosts) },
                    Field {
                        name: "agent",
                        label: say("common.model", &[]),
                        what: "what runs it: one of the host's",
                        kind: Kind::Choice(offered(app, &host)),
                    },
                    Field {
                        name: "folder",
                        label: say("common.folder", &[]),
                        what: "the folder it starts in, on that host",
                        kind: Kind::Text { placeholder: home(app, &host) },
                    },
                    Field { name: "group", label: say("new_session.group", &[]), what: "its group (or empty)", kind: Kind::Text { placeholder: String::new() } },
                    Field { name: "prompt", label: say("common.prompt", &[]), what: "what it's asked first", kind: Kind::Long },
                ],
            }
        }
        _ => return None,
    })
}

/// A form's values as it opens: what Meta gave, the rest as the form starts (a choice's first, a folder its host's
/// home); a choice given by its label taken as its value.
pub fn start_values(name: &str, app: &AppState, given: &Values) -> Values {
    let mut values = settled(given, |values| form(name, app, values));
    if name == "spawn_agent" && values.get("folder").is_none_or(String::is_empty) {
        let host = values.get("host").cloned().unwrap_or_default();
        values.insert("folder".into(), home(app, &host));
    }
    values
}

/// The values given of the fields a form has, each choice one of its own (the first where it's none of them).
pub fn settled(given: &Values, form: impl Fn(&Values) -> Option<Form>) -> Values {
    let mut values = given.clone();
    // (the host first: what the rest offer follows it)
    for pass in 0..2 {
        let Some(form) = form(&values) else { return values };
        for field in &form.fields {
            if pass == 0 && field.name != "host" {
                continue;
            }
            if let Kind::Choice(choices) = &field.kind {
                let now = values.get(field.name).cloned().unwrap_or_default();
                let picked = choices
                    .iter()
                    .find(|(v, l)| *v == now || l.eq_ignore_ascii_case(&now))
                    .or_else(|| choices.first())
                    .map(|(v, _)| v.clone());
                if let Some(v) = picked {
                    values.insert(field.name.to_owned(), v);
                }
            }
        }
    }
    values
}

/// Values given to a form's fields: with another host, what it offers and its home follow it unless they're given too.
pub fn give(values: &mut Values, form: &Form, given: &Values) {
    if given.get("host").is_some_and(|h| values.get("host") != Some(h)) {
        for k in ["agent", "folder"] {
            values.remove(k);
        }
    }
    values.extend(given.iter().filter(|(k, _)| form.fields.iter().any(|f| f.name == k.as_str())).map(|(k, v)| (k.clone(), v.clone())));
}

/// What open_form (form, values) and fill_form (id, values) are called with.
#[derive(Default, serde::Deserialize)]
#[serde(default)]
pub struct Call {
    pub form: String,
    pub id: String,
    /// (any JSON: a number for a text field is its text)
    pub values: BTreeMap<String, Value>,
}

/// A tool call's values as text, whatever JSON each came as.
pub fn given(values: &BTreeMap<String, Value>) -> Values {
    values.iter().map(|(k, v)| (k.clone(), v.as_str().map_or_else(|| v.to_string(), str::to_owned))).collect()
}

/// A new form's id, as Meta names it.
pub fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..6].to_owned()
}

/// The form an open_form call brought up, by what it answered (opened_said).
pub fn opened_by(call: &crate::history::ToolCall) -> Option<&str> {
    let said = (call.name.rsplit("__").next() == Some("open_form")).then_some(call.output.as_deref()?)?;
    said.strip_prefix("Form ")?.split_whitespace().next()
}

fn state_said(problem: Option<&str>) -> String {
    problem.map_or_else(|| "It's ready for the user to submit.".into(), |p| format!("Still wrong: {p}"))
}

/// What open_form answers Meta.
pub fn opened_said(id: &str, form: &Form, values: &Values, problem: Option<&str>) -> String {
    format!(
        "Form {id} ({}) is up for the user to finish and submit; you don't submit it. Its fields: {}. {}",
        form.heading,
        described(form, values),
        state_said(problem)
    )
}

/// What fill_form answers Meta.
pub fn filled_said(problem: Option<&str>) -> String {
    format!("Filled. {}", state_said(problem))
}

/// What Meta's told, with the next message, of a form the user submitted (what came of it) or cancelled (None).
pub fn over_said(id: &str, heading: &str, done: Option<&str>) -> String {
    match done {
        Some(done) => format!("(The user submitted the form {id}, {heading}: {done})"),
        None => format!("(The user cancelled the form {id}, {heading}.)"),
    }
}

/// What's still wrong with a form's values, if anything (what its button's off for).
pub fn check(name: &str, app: &AppState, settings: &Settings, values: &Values) -> Option<String> {
    let get = |k: &str| values.get(k).map(|v| v.trim()).unwrap_or("");
    match name {
        "add_host" => crate::hosts::ssh_where(get("destination"))
            .is_none()
            .then(|| "Where ssh goes: user@host, or an alias in ~/.ssh/config".to_owned()),
        "new_group" => {
            let n = get("name").split_whitespace().collect::<Vec<_>>().join(" ");
            if n.is_empty() {
                return Some(say("new_session.group_needs_name", &[]));
            }
            let known = crate::desktop::filter_groups(app, settings);
            known.contains(&n).then(|| say("new_session.group_exists", &[("name", n.as_str().into())]))
        }
        "spawn_agent" => {
            let host = get("host");
            let named = hosts(app).into_iter().find(|h| h.0 == host).map(|h| h.1);
            match named {
                None => Some("Pick a host that's up".into()),
                Some(n) if offered(app, host).iter().all(|(v, _)| v != get("agent")) => Some(format!("{n} offers nothing to run")),
                _ => None,
            }
        }
        _ => Some(format!("No form {name}")),
    }
}

/// A form's fields as Meta's told them: each one's name, what it is, its value, and a choice's options.
pub fn described(form: &Form, values: &Values) -> Value {
    Value::Array(
        form.fields
            .iter()
            .map(|f| {
                let mut row = json!({"name": f.name, "what": f.what, "value": values.get(f.name).cloned().unwrap_or_default()});
                if let Kind::Choice(choices) = &f.kind {
                    row["options"] = json!(choices.iter().map(|(v, l)| format!("{l} ({v})")).collect::<Vec<_>>());
                }
                row
            })
            .collect(),
    )
}

/// What submitting it does, if its values are right.
pub fn submit(name: &str, app: &AppState, settings: &Settings, values: &Values) -> Result<Submit, String> {
    if let Some(problem) = check(name, app, settings, values) {
        return Err(problem);
    }
    let get = |k: &str| values.get(k).map(|v| v.trim().to_owned()).unwrap_or_default();
    Ok(match name {
        "add_host" => {
            let dest = get("destination");
            Submit::AddHost { address: crate::hosts::ssh_where(&dest).ok_or("not a destination")?, dest }
        }
        "new_group" => Submit::NewGroup(get("name").split_whitespace().collect::<Vec<_>>().join(" ")),
        _ => Submit::Spawn {
            host: get("host"),
            model: get("agent"),
            folder: Some(get("folder")).filter(|f| !f.is_empty()).unwrap_or_else(|| "~".into()),
            group: Some(get("group")).filter(|g| !g.is_empty()),
            prompt: get("prompt"),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_host_wants_a_destination_and_new_group_a_name() {
        let app = AppState::default();
        let settings = Settings::default();
        let mut v = Values::new();
        assert!(check("add_host", &app, &settings, &v).is_some());
        v.insert("destination".into(), "naza@box".into());
        assert_eq!(check("add_host", &app, &settings, &v), None);
        assert!(matches!(submit("add_host", &app, &settings, &v), Ok(Submit::AddHost { .. })));
        let mut g = Values::new();
        assert!(check("new_group", &app, &settings, &g).is_some());
        g.insert("name".into(), "  Work   things ".into());
        assert_eq!(submit("new_group", &app, &settings, &g), Ok(Submit::NewGroup("Work things".into())));
        assert!(form("nope", &app, &Values::new()).is_none());
    }
}
