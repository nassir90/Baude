//! The settings Meta reads, changes (set_setting) and shows (show setting:<name>), as meta.shared_settings and
//! BaudeMeta.make_settings have them: each kept in settings.json (Baude's and Record's), what it takes (a list of
//! names, a range, on or off), and its row's look; and Meta's own (its model, effort, Code mode, Run commands).

use serde_json::{Map, Value, json};

use super::{MODEL, NAME, agent, core::WindowInfo, text::{fmt_scale, said_value, say}};
use crate::state::{self, SettingsFile};

pub type Settings = SettingsFile;

pub const SCALE: (f64, f64) = (0.7, 2.0);
pub const ZOOM: (f64, f64) = (0.6, 2.5);
pub const ACCENTS: [&str; 9] = ["blue", "teal", "green", "yellow", "orange", "red", "pink", "purple", "slate"];
pub const GROUP_BY: [&str; 3] = ["folder", "created", "updated"];
/// What Intelligence offers till claude's listed its own.
pub const MODELS_OFFERED: [(&str, &str); 4] = [("haiku", "Haiku"), ("sonnet", "Sonnet"), ("fable", "Fable"), ("opus", "Opus")];

/// What a setting takes.
#[derive(Clone, Debug, PartialEq)]
pub enum Takes {
    Choice(Vec<String>),
    Range(f64, f64),
    Bool,
}

/// A setting Meta knows.
#[derive(Clone, Debug)]
pub struct Setting {
    pub name: &'static str,
    pub title: String,
    pub takes: Takes,
    pub note: String,
    /// False: Meta only shows it; the user changes it.
    pub meta_sets: bool,
    /// What a choice is shown as on its row (its value, else).
    pub labels: Vec<(String, String)>,
}

impl Setting {
    pub fn takes_said(&self) -> String {
        match &self.takes {
            Takes::Bool => "on|off".into(),
            Takes::Range(lo, hi) => format!("{}–{}", fmt_scale(*lo), fmt_scale(*hi)),
            Takes::Choice(list) => list.join("|"),
        }
    }

    pub fn label_of(&self, value: &str) -> String {
        self.labels
            .iter()
            .find(|(v, _)| v == value)
            .map_or_else(|| value.to_owned(), |(_, l)| l.clone())
    }

    /// value as the setting takes it, or what it takes.
    pub fn coerce(&self, value: &Value) -> Result<Value, String> {
        let s = match value {
            Value::String(s) => s.trim().to_owned(),
            other => other.to_string(),
        };
        match &self.takes {
            Takes::Bool => match value {
                Value::Bool(b) => Ok(json!(b)),
                _ => match s.to_lowercase().as_str() {
                    "on" | "true" | "yes" | "1" => Ok(json!(true)),
                    "off" | "false" | "no" | "0" => Ok(json!(false)),
                    _ => Err(format!("{} is on or off.", self.name)),
                },
            },
            Takes::Range(lo, hi) => {
                let v: f64 = s.parse().map_err(|_| format!("{} is a number from {lo} to {hi}.", self.name))?;
                let v = (v * 100.0).round() / 100.0;
                if v < *lo || v > *hi {
                    return Err(format!("{} is a number from {lo} to {hi}.", self.name));
                }
                Ok(json!(v))
            }
            Takes::Choice(list) => list
                .iter()
                .find(|v| v.to_lowercase() == s.to_lowercase())
                .map(|v| json!(v))
                .ok_or_else(|| format!("{} is one of: {}.", self.name, list.join(", "))),
        }
    }
}

fn get<'a>(st: &'a state::Settings, key: &str) -> Option<&'a Value> {
    st.0.get(key).filter(|v| !v.is_null())
}

/// The model Meta runs on: meta_model, else Haiku.
pub fn model(st: &state::Settings) -> String {
    get(st, "meta_model")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(MODEL)
        .to_owned()
}

/// What Intelligence offers: the models this machine's claude listed last (claude_models), else MODELS_OFFERED; and
/// the ones settings adds (MLX's, the servers'), and Meta's own if it's none of those.
pub fn models(st: &state::Settings) -> Vec<(String, String, Vec<String>)> {
    let mut out: Vec<(String, String, Vec<String>)> = get(st, "claude_models")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter(|m| m["value"].as_str().is_some_and(|v| v != "default"))
                .map(|m| {
                    let value = m["value"].as_str().unwrap().to_owned();
                    let name = m["displayName"].as_str().map_or_else(|| value.clone(), str::to_owned);
                    let efforts = if m["supportsEffort"] == true {
                        m["supportedEffortLevels"]
                            .as_array()
                            .map(|l| l.iter().filter_map(|e| e.as_str().map(str::to_owned)).collect())
                            .unwrap_or_default()
                    } else {
                        Vec::new()
                    };
                    (value, name, efforts)
                })
                .collect()
        })
        .unwrap_or_default();
    if out.is_empty() {
        out = MODELS_OFFERED.iter().map(|(v, n)| ((*v).to_owned(), (*n).to_owned(), Vec::new())).collect();
    }
    for m in get(st, "mlx_models").and_then(Value::as_array).into_iter().flatten() {
        if let Some(value) = m["value"].as_str() {
            out.push((value.to_owned(), m["displayName"].as_str().unwrap_or(value).to_owned(), Vec::new()));
        }
    }
    let chosen = model(st);
    if !out.iter().any(|m| m.0 == chosen || family(&chosen, &m.0)) {
        out.push((chosen.clone(), chosen, Vec::new()));
    }
    out
}

/// Whether an alias (haiku) names a listed model (claude-haiku-4-5, haiku[1m]).
fn family(alias: &str, value: &str) -> bool {
    MODELS_OFFERED.iter().any(|(a, _)| *a == alias)
        && value.split(['-', '[']).any(|word| word == alias)
}

fn entry(st: &state::Settings, value: &str) -> Option<(String, String, Vec<String>)> {
    let all = models(st);
    all.iter()
        .find(|m| m.0 == value)
        .or_else(|| all.iter().find(|m| family(value, &m.0)))
        .cloned()
}

pub fn model_name(st: &state::Settings, value: &str) -> String {
    entry(st, value).map_or_else(
        || MODELS_OFFERED.iter().find(|(v, _)| *v == value).map_or(value.to_owned(), |(_, n)| (*n).to_owned()),
        |m| m.1,
    )
}

/// The effort levels Meta's model takes.
pub fn efforts(st: &state::Settings) -> Vec<String> {
    entry(st, &model(st)).map(|m| m.2).unwrap_or_default()
}

/// How hard Meta thinks: meta_effort if its model takes it, else None (claude's own default).
pub fn effort(st: &state::Settings) -> Option<String> {
    let chosen = get(st, "meta_effort").and_then(Value::as_str)?;
    efforts(st).iter().any(|e| e == chosen).then(|| chosen.to_owned())
}

pub fn effort_label(level: &str) -> String {
    let key = format!("mode_effort.effort_{level}");
    if crate::copy::has(&key) { say(&key, &[]) } else { level.to_owned() }
}

pub fn code_mode(st: &state::Settings) -> bool {
    get(st, "meta_code_mode") == Some(&Value::Bool(true))
}

/// Run commands: on unless it's been turned off.
pub fn commands_on(st: &state::Settings) -> bool {
    get(st, "meta_commands") != Some(&Value::Bool(false))
}

/// Whether Meta's next session runs commands: on Claude's models, Run commands on.
pub fn runs_commands(st: &state::Settings) -> bool {
    commands_on(st) && agent::takes_commands(&model(st))
}

/// Whether a model is one Meta can run now: Claude's, or one this machine has a runner for.
pub fn available(model: &str) -> bool {
    match agent::program(model) {
        "claude" | "pi" | "apple" => true,
        _ => false,
    }
}

/// claude's initialize listed its models: kept as what Intelligence offers (claude_models).
pub fn listed(settings: &SettingsFile, found: &Value) {
    const KEYS: [&str; 6] = ["value", "displayName", "resolvedModel", "description", "supportsEffort", "supportedEffortLevels"];
    let keep: Vec<Value> = found
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| m["value"].as_str().is_some_and(|v| v != "default" && agent::program(v) == "claude"))
        .map(|m| {
            let mut kept = Map::new();
            for k in KEYS {
                if let Some(v) = m.get(k) {
                    kept.insert(k.into(), v.clone());
                }
            }
            Value::Object(kept)
        })
        .collect();
    if keep.is_empty() || get(&settings.current(), "claude_models") == Some(&Value::Array(keep.clone())) {
        return;
    }
    let mut changes = Map::new();
    changes.insert("claude_models".into(), Value::Array(keep));
    let _ = settings.update(changes);
}

/// The settings Meta knows, as they are now (the window's: its themes, its fonts).
pub fn all(st: &state::Settings, window: &WindowInfo) -> Vec<Setting> {
    let s = |name: &'static str, title: String, takes: Takes, note: &str| Setting {
        name,
        title,
        takes,
        note: note.to_owned(),
        meta_sets: true,
        labels: Vec::new(),
    };
    let mut themes = vec!["default".to_owned()];
    themes.extend(window.themes.iter().cloned());
    let mut fonts = window.code_fonts.clone();
    if let Some(now) = get(st, "code_font").and_then(Value::as_str)
        && !fonts.iter().any(|f| f == now)
    {
        fonts.push(now.to_owned());
    }
    if fonts.is_empty() {
        fonts.push("Monospace".into());
    }
    let app = if window.app.is_empty() { "Baude" } else { window.app.as_str() };
    let mut accents = vec!["system".to_owned()];
    accents.extend(ACCENTS.iter().map(|a| (*a).to_owned()));
    let models_now = models(st);
    let mut effort_choices = vec!["default".to_owned()];
    effort_choices.extend(efforts(st));
    let mut out = vec![
        s("accent", say("shared_settings.accent_colour", &[]), Takes::Choice(accents), ""),
        s("theme", say("shared_settings.theme", &[]), Takes::Choice(themes), ""),
        s("code_font", say("shared_settings.code_font", &[]), Takes::Choice(fonts), &format!("takes from {app}'s next start: its row has Restart")),
        s("text_scale", say("meta_settings.text_scale", &[]), Takes::Range(SCALE.0, SCALE.1), ""),
        s("icon_scale", say("meta_settings.icon_scale", &[]), Takes::Range(SCALE.0, SCALE.1), ""),
        s("global_scale", say("meta_settings.global_scale", &[]), Takes::Range(ZOOM.0, ZOOM.1), "what ⌘0 / Ctrl+0 goes back to"),
        s("full_width", say("meta_settings.full_width", &[]), Takes::Bool, ""),
        s("auto_update", say("updates.auto_restart", &[]), Takes::Bool, ""),
        Setting {
            labels: models_now.iter().map(|m| (m.0.clone(), m.1.clone())).collect(),
            ..s("meta_model", say("common.model", &[]), Takes::Choice(models_now.iter().map(|m| m.0.clone()).collect()),
                &format!("{NAME}'s own model, from its next message"))
        },
        Setting {
            labels: effort_choices.iter().map(|e| (e.clone(), if e == "default" { say("meta_settings.effort_default", &[]) } else { effort_label(e) })).collect(),
            ..s("meta_effort", say("meta_settings.effort", &[]), Takes::Choice(effort_choices),
                &format!("how hard {NAME} thinks, of the levels its model takes, from its next message"))
        },
        Setting {
            meta_sets: false,
            ..s("meta_code_mode", say("meta_settings.code_mode", &[]), Takes::Bool,
                &format!("{NAME} acts through run_python, from its next message; the user's to turn on"))
        },
        Setting {
            meta_sets: false,
            ..s("meta_commands", say("meta_settings.run_commands", &[]), Takes::Bool,
                &format!("on Claude's models, {NAME} runs shell commands and edits files, from its next message; the user's to turn on or off"))
        },
        Setting {
            labels: vec![
                ("folder".into(), say("common.folder", &[])),
                ("created".into(), say("sidebar.created", &[])),
                ("updated".into(), say("sidebar.updated", &[])),
            ],
            ..s("group_by", say("sidebar.group_by", &[]), Takes::Choice(GROUP_BY.iter().map(|g| (*g).to_owned()).collect()),
                "the left bar's chats, under their folders, the days they were made, or the days they were last used")
        },
    ];
    out.extend(super::tools::access_settings());
    out
}

pub fn find(st: &state::Settings, window: &WindowInfo, name: &str) -> Option<Setting> {
    all(st, window).into_iter().find(|s| s.name == name)
}

fn scale(st: &state::Settings, key: &str, range: (f64, f64)) -> f64 {
    let v = get(st, key).and_then(Value::as_f64).unwrap_or(1.0);
    (v.clamp(range.0, range.1) * 100.0).round() / 100.0
}

/// A setting's value now.
pub fn value(st: &state::Settings, name: &str, _window: &WindowInfo) -> Option<Value> {
    Some(match name {
        "accent" => json!(get(st, "accent").and_then(Value::as_str).unwrap_or("system")),
        "theme" => json!(get(st, "theme").and_then(Value::as_str).unwrap_or("default")),
        "code_font" => json!(get(st, "code_font").and_then(Value::as_str).unwrap_or("Monospace")),
        "text_scale" => json!(scale(st, "text_scale", SCALE)),
        "icon_scale" => json!(scale(st, "icon_scale", SCALE)),
        "global_scale" => json!(scale(st, "zoom_default", ZOOM)),
        "full_width" => json!(st.full_width()),
        "auto_update" => json!(get(st, "auto_update") != Some(&Value::Bool(false))),
        "meta_model" => json!(entry(st, &model(st)).map_or_else(|| model(st), |m| m.0)),
        "meta_effort" => json!(effort(st).unwrap_or_else(|| "default".into())),
        "meta_code_mode" => json!(code_mode(st)),
        "meta_commands" => json!(runs_commands(st)),
        "group_by" => json!(match get(st, "sidebar_group").and_then(Value::as_str) {
            Some("date") => "updated",
            Some(v) if GROUP_BY.contains(&v) => v,
            _ => "folder",
        }),
        n if n.starts_with("access_") => json!(super::tools::access_said(&n["access_".len()..])),
        _ => return None,
    })
}

/// Whether two values are the same setting (a number's 1 and 1.0 alike).
pub fn same(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => (x - y).abs() < 1e-9,
        _ => a == b,
    }
}

/// A setting put (its value as it takes it): settings.json changed, and what the window applies said.
pub fn put(settings: &SettingsFile, name: &str, value: &Value) -> Result<(), String> {
    let mut changes = Map::new();
    let mut set = |k: &str, v: Value| {
        changes.insert(k.to_owned(), v);
    };
    match name {
        "accent" => set("accent", if value == "system" { Value::Null } else { value.clone() }),
        "theme" => set("theme", if value == "default" { Value::Null } else { value.clone() }),
        "code_font" => set("code_font", value.clone()),
        "text_scale" => set("text_scale", value.clone()),
        "icon_scale" => set("icon_scale", value.clone()),
        "global_scale" => set("zoom_default", value.clone()),
        "full_width" => set("full_width", value.clone()),
        "auto_update" => set("auto_update", value.clone()),
        "meta_model" => set("meta_model", value.clone()),
        "meta_effort" => set("meta_effort", if value == "default" { Value::Null } else { value.clone() }),
        "meta_code_mode" => set("meta_code_mode", value.clone()),
        "meta_commands" => set("meta_commands", value.clone()),
        "group_by" => set("sidebar_group", value.clone()),
        other => return Err(format!("No setting {other:?}.")),
    }
    settings.update(changes).map_err(|e| e.to_string())
}

/// A setting's value as the index says it (said_value).
pub fn said(st: &state::Settings, window: &WindowInfo, name: &str) -> String {
    value(st, name, window).map(|v| said_value(&v)).unwrap_or_default()
}
