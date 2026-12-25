//! Settings → Meta (Baude's and Record's; Meta's own page shows the same rows): Model, Provider,
//! Effort, Run commands and Code mode, kept in settings.json (meta_model, meta_effort, meta_commands,
//! meta_code_mode) and followed live by every app here.

use std::collections::BTreeMap;

// settings.json holds free-form user preferences (`meta_*` keys).

use crate::{
    copy::say,
    state::{AppState, Settings},
};

/// Meta's model unless one's picked.
pub const DEFAULT_MODEL: &str = "haiku";
/// What Model offers till claude has listed its own.
const OFFERED: [(&str, &str); 4] = [
    ("haiku", "Haiku"),
    ("sonnet", "Sonnet"),
    ("fable", "Fable"),
    ("opus", "Opus"),
];

/// A model Model lists: its value, name, effort levels, and where it runs (None: claude runs it).
#[derive(Clone, Debug, PartialEq)]
pub struct MetaModel {
    pub value: String,
    pub label: String,
    /// What claude or its server calls it (claude-opus-5-5 for opus), where that's said.
    pub slug: Option<String>,
    pub efforts: Vec<String>,
    /// (provider id, its host's name, the provider's name).
    pub provider: Option<(String, String, String)>,
}

fn local_catalog(app: &AppState) -> Option<(&crate::wire::types::Info, Vec<crate::models::RawModel>)> {
    let info = app.hosts.remotes.values()
        .find(|host| host.mine() && host.alive())?.info.as_ref()?;
    let models = crate::models::models_from_init(info.init.as_ref()?.as_ref()?);
    models.iter().any(|m| !m.value.is_empty() && m.value != "default")
        .then_some((info, models))
}

/// Preserve the original descriptors, including fields this version doesn't use.
pub fn local_models_change(settings: &Settings, app: &AppState) -> Option<impl FnOnce(&mut Settings) + use<>> {
    let (info, _) = local_catalog(app)?;
    let models = info.init.as_ref()?.as_ref()?.get("models")?;
    if settings.rest.get("claude_models") == Some(models) {
        return None;
    }
    let models = models.clone();
    Some(move |current: &mut Settings| {
        current.rest.insert("claude_models".into(), models);
    })
}

/// What Model offers: the local host's Claude models (settings.json only while offline), then every host's providers'
/// models that take tools, this machine's first; Meta's own last if none of them has it.
pub fn models(settings: &Settings, app: &AppState) -> Vec<MetaModel> {
    let mut out: Vec<MetaModel> = local_catalog(app)
        .map(|(_, models)| models)
        .or_else(|| settings.claude_models())
        .map(|listed| {
            listed
                .into_iter()
                .filter(|m| !m.value.is_empty() && m.value != "default")
                .map(|m| {
                    let efforts = if m.supports_effort == Some(true) {
                        m.supported_effort_levels.unwrap_or_default()
                    } else {
                        vec![]
                    };
                    let label = m.display_name.unwrap_or_else(|| m.value.clone());
                    MetaModel {
                        value: m.value,
                        label,
                        slug: m.resolved_model,
                        efforts,
                        provider: None,
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    if out.is_empty() {
        out = OFFERED
            .iter()
            .map(|(value, label)| MetaModel {
                value: (*value).into(),
                label: (*label).into(),
                slug: None,
                efforts: vec![],
                provider: None,
            })
            .collect();
    }
    let hosts = crate::host_filter::host_list(app, crate::host_filter::Listed::Reached)
        .into_iter()
        .filter(|h| h.alive)
        .filter_map(|h| Some((app.hosts.remotes.get(&h.remote)?, h.local(), h.name)));
    for (host, local, name) in hosts {
        let Some(info) = host.info.as_ref() else {
            continue;
        };
        // Meta starts on this host. Include its Codex catalog alongside Claude.
        if local {
            for m in crate::models::models_from_info(info) {
                if crate::models::program(&m.value) == "codex" && !out.iter().any(|e| e.value == m.value) {
                    out.push(MetaModel {
                        label: m.display_name.unwrap_or_else(|| m.value.clone()),
                        value: m.value,
                        slug: m.resolved_model,
                        efforts: m.supported_effort_levels.unwrap_or_default(),
                        provider: None,
                    });
                }
            }
        }
        for provider in info.providers.iter().flatten() {
            let pid = provider.id.as_str();
            let pname = provider.name.as_deref().unwrap_or(pid);
            for model in provider.models.iter().flatten() {
                if model.tools == Some(false) {
                    continue;
                }
                let value = model.value.as_str();
                out.push(MetaModel {
                    value: value.to_owned(),
                    label: model
                        .display_name
                        .clone()
                        .unwrap_or_else(|| value.to_owned()),
                    slug: model.resolved_model.clone().or_else(|| model.id.clone()),
                    efforts: vec![],
                    provider: Some((pid.to_owned(), name.clone(), pname.to_owned())),
                });
            }
        }
    }
    let picked = model(settings);
    if !out.iter().any(|m| m.value == picked) && entry(&picked, &out).is_none() {
        out.push(MetaModel {
            label: picked.clone(),
            value: picked,
            slug: None,
            efforts: vec![],
            provider: None,
        });
    }
    out
}

/// The models Model lists: one entry per kind (the same name served two ways or on two hosts is one), Meta's own
/// standing for its kind.
pub fn listed(settings: &Settings, offered: &[MetaModel]) -> Vec<MetaModel> {
    let picked = model(settings);
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    let mut out: Vec<MetaModel> = vec![];
    for m in offered {
        let kind = format!("{}\u{0}{}", m.provider.is_some(), m.label);
        match seen.get(&kind) {
            Some(&at) if m.value == picked => out[at] = m.clone(),
            Some(_) => {}
            None => {
                seen.insert(kind, out.len());
                out.push(m.clone());
            }
        }
    }
    out
}

/// Meta's model (settings.json's meta_model), else Haiku.
pub fn model(settings: &Settings) -> String {
    let value = settings.meta_model.as_deref().filter(|v| !v.is_empty()).unwrap_or(DEFAULT_MODEL);
    match value {
        "codex" => "codex/default".to_owned(),
        id if id.starts_with("gpt-") => format!("codex/{id}"),
        _ => value.to_owned(),
    }
}

pub fn uses_codex(settings: &Settings) -> bool {
    crate::models::program(&model(settings)) == "codex"
}

/// A chat of Meta's keeps its provider and whether it runs commands: either changed since (or not known), Meta needs a
/// new one.
pub fn compatible(settings: &Settings, id: &str, current: Option<&crate::wire::types::Session>) -> bool {
    let provider = |value: &str| crate::models::runs_on(value) == crate::models::runs_on(&model(settings));
    settings.meta_started.as_ref().and_then(|s| s.get(id)) == Some(&runs_commands(settings))
        && current.and_then(|s| s.model.as_ref()?.as_deref()).is_none_or(provider)
}

/// A chat of Meta's kept as begun, with whether it runs commands (the last 20: older ones are listed in the left bar
/// again).
pub fn began(settings: &mut Settings, id: &str, commands: bool) {
    let all = settings.meta_chats.get_or_insert_with(Vec::new);
    all.push(id.to_owned());
    all.drain(..all.len().saturating_sub(20));
    let started = settings.meta_started.get_or_insert_with(Default::default);
    started.insert(id.to_owned(), commands);
    started.retain(|id, _| all.contains(id));
}

/// The entry for a model value: its own, else the claude model an alias names (haiku → claude-haiku-4-5).
pub fn entry<'a>(value: &str, offered: &'a [MetaModel]) -> Option<&'a MetaModel> {
    offered.iter().find(|m| m.value == value).or_else(|| {
        let alias = OFFERED.iter().any(|(v, _)| *v == value);
        alias
            .then(|| {
                offered.iter().find(|m| {
                    m.provider.is_none()
                        && (m.value.split(['-', '[']).any(|w| w == value)
                            || m.label
                                .to_lowercase()
                                .split_whitespace()
                                .any(|w| w == value))
                })
            })
            .flatten()
    })
}

/// The levels Meta's model takes.
pub fn efforts(settings: &Settings, offered: &[MetaModel]) -> Vec<String> {
    entry(&model(settings), offered)
        .map(|m| m.efforts.clone())
        .unwrap_or_default()
}

/// Meta's effort if its model takes it, else None (claude's default).
pub fn effort(settings: &Settings, offered: &[MetaModel]) -> Option<String> {
    let chosen = settings.meta_effort.clone()?;
    efforts(settings, offered)
        .contains(&chosen)
        .then_some(chosen)
}

/// An effort level's name as the pickers say it.
pub fn effort_label(level: &str) -> String {
    match level {
        "off" | "low" | "medium" | "high" | "xhigh" | "max" => {
            say(&format!("mode_effort.effort_{level}"), &[])
        }
        other => crate::prefs::accent_label(other),
    }
}

pub fn code_mode(settings: &Settings) -> bool {
    settings.meta_code_mode == Some(true)
}

/// Run commands: on unless turned off.
pub fn commands_on(settings: &Settings) -> bool {
    settings.meta_commands != Some(false)
}

/// Whether Meta's model runs commands: Claude's, run by claude (others only read).
pub fn takes_commands(settings: &Settings) -> bool {
    crate::models::runs_on(&model(settings)) == "claude"
}

/// Whether Meta runs commands: its model does, and Run commands is on.
pub fn runs_commands(settings: &Settings) -> bool {
    commands_on(settings) && takes_commands(settings)
}

/// Meta's model's name as Model lists it.
pub fn model_name(settings: &Settings, offered: &[MetaModel]) -> String {
    let value = model(settings);
    entry(&value, offered).map_or(value, |m| m.label.clone())
}

/// Effort's subtitle: only where its model takes none (a state the row can't otherwise show).
pub fn effort_note(settings: &Settings, offered: &[MetaModel]) -> Option<String> {
    efforts(settings, offered).is_empty().then(|| {
        say(
            "meta_settings.no_effort",
            &[("model", model_name(settings, offered).into())],
        )
    })
}

/// Run commands' subtitle: why it's greyed, where it is.
pub fn commands_note(settings: &Settings, offered: &[MetaModel]) -> Option<String> {
    (!takes_commands(settings)).then(|| {
        say(
            "meta_settings.only_reads",
            &[("model", model_name(settings, offered).into())],
        )
    })
}

/// The Provider row: the providers that have Meta's model, by host, this machine's first ((host, [(pid, name)])),
/// and the one picked; None where claude runs it (the row's hidden).
pub fn providers(
    settings: &Settings,
    offered: &[MetaModel],
) -> Option<(Vec<(String, Vec<(String, String)>)>, String)> {
    let picked = entry(&model(settings), offered)?;
    let (pid, ..) = picked.provider.clone()?;
    let mut by_host: Vec<(String, Vec<(String, String)>)> = vec![];
    for m in offered.iter().filter(|m| m.label == picked.label) {
        let Some((id, host, name)) = &m.provider else {
            continue;
        };
        match by_host.iter_mut().find(|(h, _)| h == host) {
            Some((_, list)) if !list.iter().any(|(i, _)| i == id) => {
                list.push((id.clone(), name.clone()))
            }
            Some(_) => {}
            None => by_host.push((host.clone(), vec![(id.clone(), name.clone())])),
        }
    }
    Some((by_host, pid))
}

/// The model value a provider pick moves Meta to: its copy of Meta's model there.
pub fn provider_model(settings: &Settings, offered: &[MetaModel], pid: &str) -> Option<String> {
    let picked = entry(&model(settings), offered)?;
    offered
        .iter()
        .find(|m| m.label == picked.label && m.provider.as_ref().is_some_and(|(id, ..)| id == pid))
        .map(|m| m.value.clone())
}

/// The Provider button's face: "<host> / <provider>", shortened in the middle past 30 characters.
pub fn provider_face(host: &str, name: &str) -> String {
    middle(&format!("{host} / {name}"), 30)
}

/// text shortened in its middle to at most n characters.
pub fn middle(text: &str, n: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= n {
        return text.to_owned();
    }
    let head = (n - 1) / 2;
    let tail = n - 1 - head;
    chars[..head].iter().collect::<String>()
        + "…"
        + &chars[chars.len() - tail..].iter().collect::<String>()
}

/// text cut with … past n characters.
pub fn ellipsize(text: &str, n: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= n {
        text.to_owned()
    } else {
        chars[..n - 1].iter().collect::<String>() + "…"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hosts::{FoundBy, Remote};
    use crate::state::LinkState;
    use crate::wire::types::{Info, Where, WhereVia};
    use serde_json::json;

    #[test]
    fn local_claude_takes_precedence_over_the_saved_list() {
        let mut app = AppState::default();
        let mut settings = Settings::default();
        settings.rest.insert("claude_models".into(), json!([{"value":"opus","displayName":"Opus 5.5"}]));
        assert_eq!(models(&settings, &app)[0].label, "Opus 5.5");
        let local = Where { via: WhereVia::Local, ..Default::default() };
        let mut remote = Remote::new(0, "local".into(), local, FoundBy::Local);
        remote.link = LinkState::Connected;
        remote.info = Some(Info {
            init: Some(Some(BTreeMap::from([("models".into(), json!([
                {"value":"default"},
                {"value":"opus","displayName":"Opus 5.6","supportsEffort":true,"supportedEffortLevels":["high"]}
            ]))]))),
            ..Default::default()
        });
        app.hosts.remotes.insert("local".into(), remote);
        let got = models(&settings, &app);
        assert_eq!(got[0].label, "Opus 5.6");
        assert_eq!(got[0].efforts, ["high"]);
        settings.meta_model = Some("opus".into());
        settings.meta_effort = Some("high".into());
        local_models_change(&settings, &app).unwrap()(&mut settings);
        assert!(local_models_change(&settings, &app).is_none());
        let local = app.hosts.remotes.get_mut("local").unwrap();
        local.info.as_mut().unwrap().init = Some(Some(BTreeMap::from([
            ("models".into(), json!([{"value":"default"}]))
        ])));
        assert!(local_models_change(&settings, &app).is_none());
        app.hosts.remotes.clear();
        let mut saved: Settings = serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
        let offline = models(&saved, &app);
        assert_eq!(offline[0].label, "Opus 5.6");
        assert_eq!(effort(&saved, &offline).as_deref(), Some("high"));
        saved.meta_effort = Some("low".into());
        assert_eq!(effort(&saved, &offline), None);
    }
}
