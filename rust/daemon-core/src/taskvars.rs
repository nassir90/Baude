//! A task's variables (baudelib/taskvars.py): names a task declares, each with a type, bound once for the task;
//! what's offered as one's bound is what this host has of that type, and one bound to what isn't there now is
//! warned of (on the task's page, and in a run's log as it starts). The run starts all the same.

use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use serde_json::{Map, Value, json};

use crate::{server::Server, state::text, wording::say};

pub(crate) const TYPES: [&str; 10] = [
    "model",
    "decider",
    "host",
    "browser_host",
    "terminal_host",
    "kube_context",
    "pod",
    "container",
    "database",
    "text",
];
const FIELDS: [&str; 8] = [
    "value",
    "label",
    "effort",
    "host",
    "model",
    "context",
    "namespace",
    "container",
];
const VARIABLES_MAX: usize = 30;
const NAME_MAX: usize = 60;
const DESCRIPTION_MAX: usize = 300;
const VALUE_MAX: usize = 500;
/// What's here of each type, looked at again after this long, at most.
const LISTS_S: Duration = Duration::from_secs(15);
/// Every bound variable of every task looked at again this often, for its warning.
pub(crate) const CHECK_S: Duration = Duration::from_secs(60);
const CHOICES_MAX: usize = 400;
const HOSTS: [&str; 3] = ["host", "browser_host", "terminal_host"];

/// A variable's name as a script reads it as an attribute: "Translation Model" is translation_model.
pub(crate) fn key(name: &str) -> String {
    let lower = name.trim().to_lowercase();
    let mut out = String::new();
    let mut run = false;
    for c in lower.chars() {
        if c.is_alphanumeric() || c == '_' {
            out.push(c);
            run = false;
        } else if !run {
            out.push('_');
            run = true;
        }
    }
    let out = out.trim_matches('_');
    if out.is_empty() {
        "_".to_owned()
    } else {
        out.to_owned()
    }
}

fn words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn cut(text: &str, n: usize) -> String {
    text.chars().take(n).collect()
}

fn clean_variable(v: &Value) -> Result<Value, String> {
    let name = v["name"].as_str().map(words);
    let Some(name) = name.filter(|n| {
        let count = n.chars().count();
        (1..=NAME_MAX).contains(&count) && !n.chars().any(|c| (c as u32) < 0x20 || c as u32 == 0x7f)
    }) else {
        return Err(say("tasks.variable_needs_name", &[]));
    };
    let kind = v["type"]
        .as_str()
        .filter(|t| TYPES.contains(t))
        .unwrap_or("text");
    let mut out = json!({"name": name, "type": kind});
    if let Some(d) = v["description"].as_str().filter(|d| !d.trim().is_empty()) {
        out["description"] = json!(cut(&words(d), DESCRIPTION_MAX));
    }
    Ok(out)
}

pub(crate) fn clean_variables(given: &Value) -> Result<Vec<Value>, String> {
    let out = given
        .as_array()
        .into_iter()
        .flatten()
        .take(VARIABLES_MAX)
        .map(clean_variable)
        .collect::<Result<Vec<_>, _>>()?;
    let keys: std::collections::BTreeSet<_> = out
        .iter()
        .map(|v| key(v["name"].as_str().unwrap()))
        .collect();
    if keys.len() != out.len() {
        return Err(say("tasks.variables_one_name", &[]));
    }
    Ok(out)
}

/// A binding as it's given (TaskBinding, or just its value as text) as it's kept, or None: nothing bound.
pub(crate) fn clean_binding(b: &Value) -> Option<Value> {
    let b = if b.is_string() {
        json!({"value": b})
    } else {
        b.clone()
    };
    if !b["value"].as_str().is_some_and(|v| !v.trim().is_empty()) {
        return None;
    }
    let mut out = Map::new();
    for k in FIELDS {
        if let Some(v) = b[k].as_str().filter(|v| !v.trim().is_empty()) {
            out.insert(k.to_owned(), json!(cut(v.trim(), VALUE_MAX)));
        }
    }
    Some(Value::Object(out))
}

/// {name: binding} for a task's variables (those named, that are bound), as given.
pub(crate) fn clean_bindings(given: &Value, variables: &[Value]) -> Value {
    let names: Vec<_> = variables
        .iter()
        .filter_map(|v| v["name"].as_str())
        .collect();
    let mut out = Map::new();
    for (name, b) in given.as_object().into_iter().flatten() {
        if names.contains(&name.as_str())
            && let Some(b) = clean_binding(b)
        {
            out.insert(name.clone(), b);
        }
    }
    Value::Object(out)
}

/// What this host has of each type, each looked at once and kept for LISTS_S.
#[derive(Default)]
pub(crate) struct Lists {
    kept: BTreeMap<&'static str, (Instant, Value)>,
}

impl Lists {
    pub fn get(&mut self, server: &Server, kind: &'static str) -> Value {
        if let Some((at, got)) = self.kept.get(kind)
            && at.elapsed() <= LISTS_S
        {
            return got.clone();
        }
        let got = match kind {
            "models" => models(server),
            "hosts" => hosts(server),
            // Kubernetes, Docker, databases and deciders are listed by their own modules (BaudeInternal#603,
            // #604): till they're ported here, nothing of them is (Python's answer when one can't be listed).
            _ => json!({"error": format!("{kind}: not listed by this host")}),
        };
        self.kept.insert(kind, (Instant::now(), got.clone()));
        got
    }
}

/// [{value, label, detail, efforts}]: what this host runs (as its hello lists them).
fn models(server: &Server) -> Value {
    let mut out = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for m in server.models.as_array().into_iter().flatten() {
        let Some(v) = m["value"].as_str() else {
            continue;
        };
        if !seen.insert(v.to_owned()) {
            continue;
        }
        let levels = &m["supportedEffortLevels"];
        out.push(json!({
            "value": v,
            "label": text(&m["displayName"]).unwrap_or(v),
            "detail": text(&m["providerName"]).or(text(&m["host"])),
            "host": text(&m["host"]),
            "efforts": levels.as_array().map(|l| l.iter().filter(|x| x.is_string()).cloned().collect::<Vec<_>>()),
        }));
    }
    json!({"items": out})
}

/// [{value (id), label (name), detail, gone}]: this host, the mesh's members, and those reached lately but not now.
fn hosts(server: &Server) -> Value {
    let view = server.mesh.view(server);
    let inactive: Vec<&Value> = view["inactive"].as_array().into_iter().flatten().collect();
    let mut out = vec![
        json!({"value": server.id(), "label": server.name(), "detail": say("tasks.this_host", &[])}),
    ];
    for m in view["members"].as_array().into_iter().flatten() {
        if text(&m["id"]).is_some() && !inactive.contains(&&m["id"]) {
            out.push(json!({"value": m["id"], "label": text(&m["name"]).map_or(&m["id"], |_| &m["name"])}));
        }
    }
    for m in view["gone"].as_array().into_iter().flatten() {
        out.push(json!({"value": m["id"], "label": text(&m["name"]).map_or(&m["id"], |_| &m["name"]), "gone": true}));
    }
    json!({"items": out})
}

fn list_of(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "model" => "models",
        "decider" => "deciders",
        "host" | "browser_host" | "terminal_host" => "hosts",
        "kube_context" => "contexts",
        "pod" => "pods",
        "container" => "containers",
        "database" => "databases",
        _ => return None,
    })
}

/// What one asking must be allowed to read what a variable of kind is of (⌘K's catalogue holds them back too).
pub(crate) fn needs(kind: &str) -> Option<&'static str> {
    match kind {
        "kube_context" | "pod" => Some("kube_read"),
        "container" => Some("docker_read"),
        "database" => Some("databases"),
        _ => None,
    }
}

/// What a variable of kind could be bound to here: [TaskChoice], best first.
pub(crate) fn choices(lists: &mut Lists, server: &Server, kind: &str) -> Vec<Value> {
    let Some(list) = list_of(kind) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in lists.get(server, list)["items"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let mut b = Map::new();
        for k in FIELDS {
            if let Some(v) = text(&it[k]) {
                b.insert(k.to_owned(), json!(v));
            }
        }
        if HOSTS.contains(&kind)
            && let Some(label) = text(&it["label"])
        {
            b = Map::new();
            b.insert("value".to_owned(), json!(label));
            b.insert("label".to_owned(), json!(label));
        }
        let detail = if it["gone"] == true {
            Some(json!(say(
                if kind == "decider" {
                    "tasks.unreachable"
                } else {
                    "tasks.out_of_reach"
                },
                &[]
            )))
        } else {
            Some(it["detail"].clone()).filter(crate::state::truthy)
        };
        let mut choice = json!({"binding": b});
        if let Some(detail) = detail {
            choice["detail"] = detail;
        }
        if crate::state::truthy(&it["efforts"]) {
            choice["efforts"] = it["efforts"].clone();
        }
        out.push(choice);
    }
    out.truncate(CHOICES_MAX);
    out
}

/// Why what a variable of kind is bound to (b) isn't there now (its copy's key), or None.
fn warning(server: &Server, lists: &mut Lists, kind: &str, b: &Value) -> Option<&'static str> {
    if !crate::state::truthy(b) || kind == "text" {
        return None;
    }
    let value = &b["value"];
    if kind == "model" {
        let ok = server
            .models
            .as_array()
            .into_iter()
            .flatten()
            .any(|m| m["value"] == *value)
            || value
                .as_str()
                .is_some_and(|v| !v.contains('/') && crate::sessions::program(value) == "claude");
        return (!ok).then_some("tasks.model_missing");
    }
    let got = lists.get(server, list_of(kind)?);
    if !got["error"].is_null() {
        return None;
    }
    let items: Vec<&Value> = got["items"].as_array().into_iter().flatten().collect();
    if kind == "decider" {
        let hit = items.iter().find(|it| it["value"] == *value);
        return match hit {
            None => Some("tasks.no_decider"),
            Some(it) if it["gone"] == true => Some("tasks.unreachable"),
            _ => None,
        };
    }
    if HOSTS.contains(&kind) {
        let hit = items
            .iter()
            .find(|it| it["value"] == *value || it["label"] == *value);
        return match hit {
            None => Some("tasks.no_host"),
            Some(it) if it["gone"] == true => Some("tasks.out_of_reach"),
            _ => None,
        };
    }
    let has = |pred: &dyn Fn(&Value) -> bool| items.iter().any(|it| pred(it));
    match kind {
        "pod" => (!has(&|it| {
            it["value"] == *value
                && (!crate::state::truthy(&b["context"]) || it["context"] == b["context"])
                && (!crate::state::truthy(&b["namespace"]) || it["namespace"] == b["namespace"])
        }))
        .then_some("common.not_running"),
        "container" => (!has(&|it| it["value"] == *value)).then_some("common.not_running"),
        "kube_context" => (!has(&|it| it["value"] == *value)).then_some("tasks.no_context"),
        "database" => (!has(&|it| {
            it["value"] == *value
                && (!crate::state::truthy(&b["container"]) || it["container"] == b["container"])
        }))
        .then_some("tasks.no_database"),
        _ => None,
    }
}

/// {name: warning} for task's bound variables that aren't there now.
pub(crate) fn warnings(
    server: &Server,
    lists: &mut Lists,
    task: &Value,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for v in task["variables"].as_array().into_iter().flatten() {
        let name = v["name"].as_str().unwrap_or_default();
        let b = &task["bindings"][name];
        if let Some(w) = warning(server, lists, v["type"].as_str().unwrap_or("text"), b) {
            out.insert(name.to_owned(), say(w, &[]));
        }
    }
    out
}

/// What a run's script reads its variables from (BAUDE_TASK_VARS): {name: {type, binding, warning}}.
pub(crate) fn for_script(task: &Value, said: &BTreeMap<String, String>) -> Value {
    let mut out = Map::new();
    for v in task["variables"].as_array().into_iter().flatten() {
        let name = v["name"].as_str().unwrap_or_default();
        let mut entry = json!({"type": v["type"], "binding": task["bindings"].get(name).cloned().unwrap_or(Value::Null)});
        if let Some(w) = said.get(name) {
            entry["warning"] = json!(w);
        }
        out.insert(name.to_owned(), entry);
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_as_a_script_reads_them() {
        assert_eq!(key("Translation Model"), "translation_model");
        assert_eq!(key("  --  "), "_");
        assert_eq!(key("a--b"), "a_b");
    }

    #[test]
    fn bindings_are_cleaned_as_python_cleans_them() {
        assert_eq!(clean_binding(&json!("x ")), Some(json!({"value": "x"})));
        assert_eq!(clean_binding(&json!({"value": " "})), None);
        assert_eq!(clean_binding(&Value::Null), None);
    }
}
