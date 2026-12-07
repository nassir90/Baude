//! Settings → Dependencies as both desktop frontends draw it (depsview.Page, decidersview.Group): for each host
//! picked, what its features and its machine's apps need and whether it's there, a group for each thing that needs
//! them, as its deps op says them; then the first host's Deciders. Asked again each time the page is shown.

use serde_json::{Value, json};

use crate::copy::{has, say};

/// How long an answer counts as current: a page shown again after it asks again.
pub const ASKED_S: u64 = 2;

pub fn deps_msg() -> Value {
    json!({"op": "deps"})
}

/// A dependency's row: its name, then what's said of it while it's there (Installed, Signed in, Running…), or the
/// command that installs or readies it (with Copy), else its install page.
#[derive(Clone, Debug, PartialEq)]
pub enum DepEnd {
    Said(String),
    Fix(String),
    Link(String),
    Nothing,
}

pub fn dep_end(dep: &Value) -> DepEnd {
    if dep["present"].as_bool() == Some(true) {
        return DepEnd::Said(
            dep["ready"]
                .as_str()
                .map(str::to_owned)
                .unwrap_or_else(|| say("deps.installed", &[])),
        );
    }
    if let Some(fix) = dep["fix"].as_str().filter(|f| !f.is_empty()) {
        return DepEnd::Fix(fix.to_owned());
    }
    if let Some(ready) = dep["ready"].as_str() {
        return DepEnd::Said(ready.to_owned());
    }
    if let Some(link) = dep["link"].as_str().filter(|l| !l.is_empty())
        && dep["check"].as_bool() != Some(true)
    {
        return DepEnd::Link(link.to_owned());
    }
    DepEnd::Nothing
}

/// Copy's toast: what to do next (the app's own: then Restart).
pub fn copied(dep: &Value) -> String {
    say(
        if dep["where"] == "app" {
            "deps.copied_restart"
        } else {
            "deps.copied"
        },
        &[],
    )
}

/// A feature's name as its copy key says it, without a menu item's ….
pub fn feature_name(feature: &str) -> String {
    let said = if has(feature) {
        say(feature, &[])
    } else {
        feature.to_owned()
    };
    said.trim_end_matches('…').to_owned()
}

/// What a feature without dep shows as its heading: "Kubernetes needs kubectl", or "Git isn't installed" where the
/// feature's name is in the dependency's.
pub fn title(dep: &Value, feature: &str) -> String {
    let name = feature_name(feature);
    let dep_name = dep["name"].as_str().unwrap_or_default();
    if dep_name.to_lowercase().contains(&name.to_lowercase()) {
        say("deps.not_installed", &[("dep", dep_name.into())])
    } else {
        say(
            "deps.needs",
            &[("feature", name.into()), ("dep", dep_name.into())],
        )
    }
}

/// A deps answer's dependencies by what needs them: [(its group's title, [dep])], in the order listed. The app's own
/// (where "app") are this process's to say: kept only from this machine's host, which shares its machine.
pub fn grouped(reply: &Value, here: bool) -> Vec<(String, Vec<Value>)> {
    let mut out: Vec<(String, Vec<Value>)> = vec![];
    for dep in reply["deps"].as_array().into_iter().flatten() {
        if dep["where"] == "app" && !here {
            continue;
        }
        let key = dep["group"].as_str().unwrap_or_default().to_owned();
        match out.iter_mut().find(|(k, _)| *k == key) {
            Some((_, list)) => list.push(dep.clone()),
            None => out.push((key, vec![dep.clone()])),
        }
    }
    out.into_iter()
        .map(|(key, deps)| {
            let title = if has(&key) { say(&key, &[]) } else { key };
            (title, deps)
        })
        .collect()
}

pub fn deciders_msg() -> Value {
    json!({"op": "deciders"})
}

pub fn decider_test(id: &str) -> Value {
    json!({"op": "deciders", "what": "test", "id": id})
}

pub fn decider_remove(id: &str) -> Value {
    json!({"op": "deciders", "what": "remove", "id": id})
}

pub fn decider_add(name: &str, url: &str) -> Value {
    json!({"op": "deciders", "what": "add", "name": name, "url": url})
}

/// The deciders a deciders answer lists (this host's own).
pub fn deciders(reply: &Value) -> Vec<Value> {
    reply["deciders"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|d| d["host"].is_null())
        .cloned()
        .collect()
}

/// What a decider's row says of it: Running at its URL, or why it isn't answering.
pub fn decider_status(d: &Value) -> String {
    if d["reachable"].as_bool() == Some(true) {
        return say(
            "deciders.running",
            &[("url", d["url"].as_str().unwrap_or_default().into())],
        );
    }
    let why = d["error"].as_str().unwrap_or_default();
    let mut chars = why.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().collect::<String>() + chars.as_str())
        .unwrap_or_default()
}

/// The URL box's first text.
pub const DECIDER_URL: &str = "http://127.0.0.1:8000";
