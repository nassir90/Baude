//! A task's variables (baudelib/taskvars.py): names a task declares, each with a type, bound once for the task;
//! what's offered as one's bound is what this host has of that type, and one bound to what isn't there now is
//! warned of (on the task's page, and in a run's log as it starts). The run starts all the same.

use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use baude_wire::types as wire;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{given, server::Server, wording::say};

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

/// A variable in a task's variables as a head gives it: one, or something that isn't one.
#[derive(Deserialize)]
#[serde(untagged)]
pub(crate) enum VariableGiven {
    Variable(GivenVariable),
    Not(serde::de::IgnoredAny),
}

/// A variable as a head gives it (what isn't a variable's field is left out).
#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct GivenVariable {
    #[serde(deserialize_with = "given::string")]
    name: Option<String>,
    #[serde(rename = "type", deserialize_with = "given::string")]
    kind: Option<String>,
    #[serde(deserialize_with = "given::string")]
    description: Option<String>,
}

fn clean_variable(v: &VariableGiven) -> Result<wire::TaskVariable, String> {
    let none = GivenVariable::default();
    let v = match v {
        VariableGiven::Variable(v) => v,
        VariableGiven::Not(_) => &none,
    };
    let name = v.name.as_deref().map(words);
    let Some(name) = name.filter(|n| {
        let count = n.chars().count();
        (1..=NAME_MAX).contains(&count) && !n.chars().any(|c| (c as u32) < 0x20 || c as u32 == 0x7f)
    }) else {
        return Err(say("tasks.variable_needs_name", &[]));
    };
    let kind = v
        .kind
        .as_deref()
        .filter(|t| TYPES.contains(t))
        .and_then(|t| wire::TaskVariableType::deserialize(Value::String(t.to_owned())).ok())
        .unwrap_or(wire::TaskVariableType::Text);
    Ok(wire::TaskVariable {
        name,
        r#type: kind,
        description: v
            .description
            .clone()
            .filter(|d| !d.trim().is_empty())
            .map(|d| Some(cut(&words(&d), DESCRIPTION_MAX))),
    })
}

/// A task's variables as a head gives them (a list of them, any JSON), as they're kept, or what's wrong.
pub(crate) fn clean_variables(given: &[VariableGiven]) -> Result<Vec<wire::TaskVariable>, String> {
    let out = given
        .iter()
        .take(VARIABLES_MAX)
        .map(clean_variable)
        .collect::<Result<Vec<_>, _>>()?;
    let keys: std::collections::BTreeSet<_> = out.iter().map(|v| key(&v.name)).collect();
    if keys.len() != out.len() {
        return Err(say("tasks.variable_names_clash", &[]));
    }
    Ok(out)
}

/// A binding as it's kept: its value (and each of its fields) trimmed, cut short, left out if blank; None if it has
/// no value.
pub(crate) fn clean_binding(b: &wire::TaskBinding) -> Option<wire::TaskBinding> {
    let tidy = |v: &str| Some(v.trim()).filter(|v| !v.is_empty()).map(|v| cut(v, VALUE_MAX));
    let field = |f: &Option<Option<String>>| f.clone().flatten().as_deref().and_then(tidy).map(Some);
    Some(wire::TaskBinding {
        value: tidy(&b.value)?,
        label: field(&b.label),
        effort: field(&b.effort),
        host: field(&b.host),
        model: field(&b.model),
        context: field(&b.context),
        namespace: field(&b.namespace),
        container: field(&b.container),
    })
}

/// A binding as a head gives it in a task's bindings: its value, or an object of its fields (any JSON: what isn't a
/// text is left out).
#[derive(Deserialize)]
#[serde(untagged)]
pub(crate) enum GivenBinding {
    Value(String),
    Fields(GivenFields),
    Not(serde::de::IgnoredAny),
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub(crate) struct GivenFields {
    #[serde(deserialize_with = "given::string")]
    value: Option<String>,
    #[serde(deserialize_with = "given::string")]
    label: Option<String>,
    #[serde(deserialize_with = "given::string")]
    effort: Option<String>,
    #[serde(deserialize_with = "given::string")]
    host: Option<String>,
    #[serde(deserialize_with = "given::string")]
    model: Option<String>,
    #[serde(deserialize_with = "given::string")]
    context: Option<String>,
    #[serde(deserialize_with = "given::string")]
    namespace: Option<String>,
    #[serde(deserialize_with = "given::string")]
    container: Option<String>,
}

fn binding_given(b: &GivenBinding) -> Option<wire::TaskBinding> {
    let fields = match b {
        GivenBinding::Value(value) => GivenFields { value: Some(value.clone()), ..Default::default() },
        GivenBinding::Fields(f) => f.clone(),
        GivenBinding::Not(_) => return None,
    };
    clean_binding(&wire::TaskBinding {
        value: fields.value?,
        label: Some(fields.label),
        effort: Some(fields.effort),
        host: Some(fields.host),
        model: Some(fields.model),
        context: Some(fields.context),
        namespace: Some(fields.namespace),
        container: Some(fields.container),
    })
}

/// A task's bindings as a head gives them ({name: binding}, any JSON), those of its variables that bind to something.
pub(crate) fn clean_bindings(
    given: &BTreeMap<String, GivenBinding>,
    variables: &[wire::TaskVariable],
) -> BTreeMap<String, wire::TaskBinding> {
    given
        .iter()
        .filter(|(name, _)| variables.iter().any(|v| v.name == **name))
        .filter_map(|(name, b)| Some((name.clone(), binding_given(b)?)))
        .collect()
}

/// Something this host has of a variable's type, as it's offered for one.
#[derive(Clone, Debug, Default)]
struct Item {
    value: String,
    label: Option<String>,
    detail: Option<String>,
    host: Option<String>,
    efforts: Option<Vec<String>>,
    gone: bool,
}

/// What this host has of a type: its items, or why they aren't listed.
#[derive(Clone, Debug)]
enum Listed {
    Items(Vec<Item>),
    Unlisted,
}

/// What this host has of each type, each looked at once and kept for LISTS_S.
#[derive(Default)]
pub(crate) struct Lists {
    kept: BTreeMap<&'static str, (Instant, Listed)>,
}

impl Lists {
    fn get(&mut self, server: &Server, kind: &'static str) -> Listed {
        if let Some((at, got)) = self.kept.get(kind)
            && at.elapsed() <= LISTS_S
        {
            return got.clone();
        }
        let got = match kind {
            "models" => Listed::Items(models(server)),
            "hosts" => Listed::Items(hosts(server)),
            _ => Listed::Unlisted,
        };
        self.kept.insert(kind, (Instant::now(), got.clone()));
        got
    }
}

/// A model as the host's hello lists it: what's read of it here (the list is the providers' own JSON).
#[derive(Default, Deserialize)]
#[serde(default)]
struct ModelListed {
    #[serde(deserialize_with = "given::string")]
    value: Option<String>,
    #[serde(rename = "displayName", deserialize_with = "given::text")]
    display_name: Option<String>,
    #[serde(rename = "providerName", deserialize_with = "given::text")]
    provider_name: Option<String>,
    #[serde(deserialize_with = "given::text")]
    host: Option<String>,
    #[serde(rename = "supportedEffortLevels", deserialize_with = "efforts")]
    efforts: Option<Vec<String>>,
}

/// A model's effort levels: those of a list that are texts (none for anything but a list).
fn efforts<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Vec<String>>, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Array(items) => Some(items.into_iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()),
        _ => None,
    })
}

/// The models the host's hello lists, each read for what's read of it.
pub(crate) fn models_listed(server: &Server) -> Vec<(String, Option<String>)> {
    server
        .claude_models()
        .iter()
        .filter_map(|m| {
            let m = ModelListed::deserialize(serde_json::to_value(m).ok()?).ok()?;
            Some((m.value?, m.host))
        })
        .collect()
}

/// What this host runs (as its hello lists them).
fn models(server: &Server) -> Vec<Item> {
    let mut out = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for m in server.claude_models() {
        let Some(m) = serde_json::to_value(m).ok().and_then(|m| ModelListed::deserialize(m).ok()) else {
            continue;
        };
        let Some(v) = m.value.clone() else {
            continue;
        };
        if !seen.insert(v.clone()) {
            continue;
        }
        let total = m.efforts.is_some();
        out.push(Item {
            label: Some(m.display_name.unwrap_or_else(|| v.clone())),
            detail: m.provider_name.or(m.host.clone()),
            host: m.host,
            efforts: total.then(|| m.efforts.unwrap_or_default()),
            value: v,
            gone: false,
        });
    }
    out
}

/// This host, the mesh's members, and those reached lately but not now.
fn hosts(server: &Server) -> Vec<Item> {
    let view = server.mesh.view(server);
    let inactive = view.inactive.unwrap_or_default();
    let mut out = vec![Item {
        value: server.id().to_owned(),
        label: Some(server.name().to_owned()),
        detail: Some(say("tasks.this_host", &[])),
        ..Default::default()
    }];
    for m in view.members.iter().flatten() {
        if !m.id.is_empty() && !inactive.contains(&m.id) {
            let label = m.name.as_deref().filter(|n| !n.is_empty()).unwrap_or(&m.id);
            out.push(Item { value: m.id.clone(), label: Some(label.to_owned()), ..Default::default() });
        }
    }
    for m in view.gone.iter().flatten() {
        let id = m.id.as_deref().unwrap_or_default();
        let label = m.name.as_deref().filter(|n| !n.is_empty()).unwrap_or(id);
        out.push(Item { value: id.to_owned(), label: Some(label.to_owned()), gone: true, ..Default::default() });
    }
    out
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

/// What a variable of kind could be bound to here, best first.
pub(crate) fn choices(lists: &mut Lists, server: &Server, kind: &str) -> Vec<wire::TaskChoice> {
    let Some(list) = list_of(kind) else {
        return Vec::new();
    };
    let Listed::Items(items) = lists.get(server, list) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for it in items {
        let text = |v: &Option<String>| v.clone().filter(|v| !v.is_empty()).map(Some);
        let binding = if HOSTS.contains(&kind)
            && let Some(label) = it.label.clone().filter(|l| !l.is_empty())
        {
            wire::TaskBinding { value: label.clone(), label: Some(Some(label)), ..Default::default() }
        } else {
            wire::TaskBinding { value: it.value.clone(), label: text(&it.label), host: text(&it.host), ..Default::default() }
        };
        let detail = if it.gone {
            Some(say(if kind == "decider" { "tasks.unreachable" } else { "tasks.out_of_reach" }, &[]))
        } else {
            it.detail.clone().filter(|d| !d.is_empty())
        };
        out.push(wire::TaskChoice {
            binding,
            detail: detail.map(Some),
            efforts: it.efforts.clone().filter(|e| !e.is_empty()).map(Some),
        });
    }
    out.truncate(CHOICES_MAX);
    out
}

/// Why what a variable of kind is bound to (b) isn't there now (its copy's key), or None.
fn warning(server: &Server, lists: &mut Lists, kind: &str, b: Option<&wire::TaskBinding>) -> Option<&'static str> {
    let b = b?;
    if kind == "text" {
        return None;
    }
    let value = b.value.as_str();
    if kind == "model" {
        let ok = models_listed(server).iter().any(|(m, _)| m == value)
            || !value.contains('/') && crate::sessions::program(Some(value)) == "claude";
        return (!ok).then_some("tasks.model_missing");
    }
    let Listed::Items(items) = lists.get(server, list_of(kind)?) else {
        return None;
    };
    if kind == "decider" {
        return match items.iter().find(|it| it.value == value) {
            None => Some("tasks.no_decider"),
            Some(it) if it.gone => Some("tasks.unreachable"),
            _ => None,
        };
    }
    if HOSTS.contains(&kind) {
        let hit = items.iter().find(|it| it.value == value || it.label.as_deref() == Some(value));
        return match hit {
            None => Some("tasks.no_host"),
            Some(it) if it.gone => Some("tasks.out_of_reach"),
            _ => None,
        };
    }
    let has = |pred: &dyn Fn(&Item) -> bool| items.iter().any(pred);
    match kind {
        "pod" | "container" => (!has(&|it| it.value == value)).then_some("common.not_running"),
        "kube_context" => (!has(&|it| it.value == value)).then_some("tasks.no_context"),
        "database" => (!has(&|it| it.value == value)).then_some("tasks.no_database"),
        _ => None,
    }
}

/// {name: warning} for task's bound variables that aren't there now.
pub(crate) fn warnings(
    server: &Server,
    lists: &mut Lists,
    task: &crate::tasks::KeptTask,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for v in &task.variables {
        let kind = crate::state::tag(&v.r#type);
        if let Some(w) = warning(server, lists, &kind, task.bindings.get(&v.name)) {
            out.insert(v.name.clone(), say(w, &[]));
        }
    }
    out
}

/// A variable as a run's script reads it (BAUDE_TASK_VARS).
#[derive(Serialize)]
pub(crate) struct ScriptVariable<'a> {
    r#type: wire::TaskVariableType,
    binding: Option<&'a wire::TaskBinding>,
    #[serde(skip_serializing_if = "Option::is_none")]
    warning: Option<&'a String>,
}

/// What a run's script reads its variables from (BAUDE_TASK_VARS): {name: {type, binding, warning}}.
pub(crate) fn for_script<'a>(
    task: &'a crate::tasks::KeptTask,
    said: &'a BTreeMap<String, String>,
) -> BTreeMap<&'a str, ScriptVariable<'a>> {
    task.variables
        .iter()
        .map(|v| {
            (
                v.name.as_str(),
                ScriptVariable { r#type: v.r#type, binding: task.bindings.get(&v.name), warning: said.get(&v.name) },
            )
        })
        .collect()
}
