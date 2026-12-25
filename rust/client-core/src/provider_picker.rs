//! Where the selected chat model can run, as seen from the chat's own host.
use baude_wire::types::{Info, Provider, ProviderModel};

#[derive(Clone, Debug)]
pub struct Choice {
    pub host: String,
    pub provider: String,
    pub value: String,
    pub source: String,
    pub digest: Option<String>,
    pub label: String,
}

#[derive(Clone, Debug)]
pub struct Picker {
    pub choices: Vec<Choice>,
    pub picked: usize,
}

impl Picker {
    pub fn face(&self) -> String {
        let c = &self.choices[self.picked];
        crate::meta_settings::middle(&format!("{} / {}", c.host, c.provider), 24)
    }
}

fn same(a: &ProviderModel, b: &ProviderModel) -> bool {
    let identity = match (a.id.as_deref(), b.id.as_deref()) {
        (Some(a), Some(b)) if !a.is_empty() && !b.is_empty() => a.eq_ignore_ascii_case(b),
        _ => {
            a.display_name.as_ref().unwrap_or(&a.value).to_lowercase()
                == b.display_name.as_ref().unwrap_or(&b.value).to_lowercase()
        }
    };
    identity
        && !matches!((&a.version, &b.version), (Some(a),Some(b)) if a != b)
        && !matches!((&a.digest, &b.digest), (Some(a),Some(b)) if a != b)
        && (a.digest.is_some()
            || b.digest.is_some()
            || !matches!((&a.window,&b.window), (Some(a),Some(b)) if a != b))
}

fn routed_name(http: bool, m: &ProviderModel) -> &str {
    if http {
        m.id.as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or(&m.value)
    } else {
        &m.value
    }
}

/// A provider a chat's host can run a model on: its own, or a mesh member's.
struct Group<'a> {
    /// The member it's on; None: the chat's own host.
    member: Option<&'a str>,
    /// What its models' values start with, picked from the chat's host.
    prefix: String,
    http: bool,
    host: &'a str,
    provider: &'a Provider,
}

/// Every provider info's host reaches, its own first.
fn groups<'a>(info: &'a Info, host: &'a str, local_id: Option<&str>) -> Vec<Group<'a>> {
    let own = info.providers.iter().flatten().map(|p| (None, host, p));
    let remote = info
        .mesh
        .iter()
        .flat_map(|mesh| mesh.members.iter().flatten())
        .filter(|m| !m.id.is_empty() && m.id != info.id)
        .flat_map(|m| {
            let label = if local_id == Some(m.id.as_str()) {
                "local"
            } else {
                m.name.as_deref().unwrap_or(&m.id)
            };
            m.providers
                .iter()
                .flatten()
                .map(move |p| (Some(m.id.as_str()), label, p))
        });
    // Build the proxy endpoint once per provider, never once per model.
    own.chain(remote)
        .map(|(member, host, provider)| {
            let http = member.is_some() && provider.http == Some(true);
            let prefix = match member {
                None => String::new(),
                Some(id) if http => format!("openai/{}/", baude_wire::endpoint_id(id, &provider.id)),
                Some(id) => format!("agent/{id}/"),
            };
            Group { member, prefix, http, host, provider }
        })
        .collect()
}

/// A model another host of the mesh has, as info's host runs it.
pub(crate) struct Elsewhere<'a> {
    pub member: &'a str,
    pub host: &'a str,
    pub provider: &'a Provider,
    pub model: &'a ProviderModel,
    /// What info's host runs it by.
    pub value: String,
}

/// The models the other hosts of info's mesh serve it, in the members' order.
pub(crate) fn elsewhere(info: &Info) -> Vec<Elsewhere<'_>> {
    groups(info, "", None)
        .into_iter()
        .filter_map(|g| Some((g.member?, g)))
        .flat_map(|(member, g)| {
            g.provider.models.iter().flatten().filter(|m| !m.value.is_empty()).map(move |model| Elsewhere {
                member,
                host: g.host,
                provider: g.provider,
                model,
                value: format!("{}{}", g.prefix, routed_name(g.http, model)),
            })
        })
        .collect()
}

/// What info's host runs a model picked by value (and digest, where its name isn't enough) as: its own if it has
/// it, else the first host of its mesh that does. As picked where none's known to have it.
pub fn routed(info: &Info, value: &str, digest: Option<&str>) -> String {
    let same = |v: &str, d: Option<&str>| {
        v.eq_ignore_ascii_case(value) && !matches!((digest, d), (Some(a), Some(b)) if a != b)
    };
    if let Some(own) = crate::models::host_models(info).into_iter().find(|m| same(&m.value, m.digest.as_deref())) {
        return own.value;
    }
    elsewhere(info)
        .into_iter()
        .find(|e| same(&e.model.value, e.model.digest.as_deref()))
        .map_or_else(|| value.to_owned(), |e| e.value)
}

/// A model from's host runs, as to's does: what it is where it runs, then as to reaches that (moved with a chat's
/// options to another host).
pub fn moved(from: &Info, to: &Info, value: &str) -> String {
    let there = elsewhere(from).into_iter().find(|e| e.value == value);
    match &there {
        Some(e) if e.member == to.id => e.model.value.clone(),
        // (the same host still, where both reach it)
        Some(e) => elsewhere(to)
            .into_iter()
            .find(|t| t.member == e.member && t.model.value == e.model.value)
            .map_or_else(|| routed(to, &e.model.value, e.model.digest.as_deref()), |t| t.value),
        None => routed(to, value, None),
    }
}

/// The context window a provider lists the model run by value with.
pub(crate) fn window(info: &Info, value: &str) -> Option<u64> {
    let tokens = |m: &ProviderModel| u64::try_from(m.window.as_ref()?.as_i64()?).ok();
    info.providers
        .iter()
        .flatten()
        .flat_map(|p| p.models.iter().flatten())
        .find(|m| m.value == value)
        .and_then(tokens)
        .or_else(|| elsewhere(info).iter().find(|e| e.value == value).and_then(|e| tokens(e.model)))
}

pub fn picker(info: &Info, host: &str, local_id: Option<&str>, value: &str) -> Option<Picker> {
    if crate::models::runs_on(value) != "pi" {
        return None;
    }
    let groups = groups(info, host, local_id);
    let selected = groups.iter().find_map(|g| {
        let key = value.strip_prefix(g.prefix.as_str())?;
        g.provider.models
            .iter()
            .flatten()
            .find(|m| routed_name(g.http, m) == key)
    })?;
    let mut choices = Vec::new();
    for Group { prefix, http, host, provider, .. } in groups {
        let mut models = provider.models.iter().flatten();
        let Some(m) = models
            .clone()
            .find(|m| std::ptr::eq(*m, selected))
            .or_else(|| models.find(|m| same(m, selected)))
        else {
            continue;
        };
        let value = format!("{prefix}{}", routed_name(http, m));
        if choices.iter().any(|c: &Choice| c.value == value) {
            continue;
        }
        choices.push(Choice {
            host: host.into(),
            source: m.value.clone(),
            digest: m.digest.clone(),
            provider: provider.name.clone().unwrap_or_else(|| provider.id.clone()),
            label: crate::models::RawModel::from(m).name(),
            value,
        });
    }
    let picked = choices.iter().position(|c| c.value == value)?;
    Some(Picker { choices, picked })
}

pub fn sample() -> Picker {
    let choices = [
        ("local", "Ollama", "ollama/sample"),
        ("Studio", "MLX", "agent/studio/sample"),
    ]
    .map(|(h, p, v)| Choice {
        host: h.into(),
        provider: p.into(),
        source: v.into(),
        digest: None,
        value: v.into(),
        label: "Sample".into(),
    });
    Picker {
        choices: choices.into(),
        picked: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn identity_uses_reported_versions_and_windows_and_falls_back_to_display_names() {
        let a = ProviderModel {
            id: Some("repo".into()),
            display_name: Some("Sample".into()),
            version: Some("1".into()),
            window: Some(4096.into()),
            ..Default::default()
        };
        let mut b = a.clone();
        b.id = None;
        assert!(same(&a, &b));
        b.window = Some(8192.into());
        assert!(!same(&a, &b));
        b.digest = Some("abc".into());
        assert!(same(&a, &b));
        b.version = Some("2".into());
        assert!(!same(&a, &b));
    }

    #[test]
    fn one_catalogue_row_can_switch_between_two_hosts_and_back() {
        use crate::models::{ModelChoices, RawModel};
        let model = serde_json::json!({"id":"sample","value":"ollama/sample","digest":"same"});
        let info: Info = serde_json::from_value(serde_json::json!({
            "id":"here","providers":[{"id":"ollama","models":[model]}],
            "mesh":{"members":[{"id":"remote","name":"Studio","providers":[
                {"id":"ollama","models":[model]}
            ]}]}
        })).unwrap();
        let local = picker(&info, "local", None, "ollama/sample").unwrap();
        let rows: Vec<_> = local.choices.iter().map(|choice| RawModel {
            value: choice.source.clone(), ..Default::default()
        }).collect();
        assert_eq!(ModelChoices::new(&rows).models.len(), 1);
        assert_eq!(local.choices.len(), 2);
        let remote = picker(&info, "local", None, &local.choices[1].value).unwrap();
        assert_eq!(remote.choices[remote.picked].host, "Studio");
        assert_eq!(remote.choices[0].value, "ollama/sample");
        assert_eq!(remote.choices[1].value, "agent/remote/ollama/sample");
    }

    #[test]
    fn a_model_only_another_host_has_is_run_there() {
        let info: Info = serde_json::from_value(serde_json::json!({
            "id":"here","providers":[{"id":"ollama","models":[
                {"value":"ollama/both","digest":"a"}, {"value":"ollama/named","digest":"a"}
            ]}],
            "mesh":{"members":[
                {"id":"studio","name":"Studio","providers":[
                    {"id":"ollama","http":true,"models":[
                        {"id":"both","value":"ollama/both","digest":"a"}, {"id":"named","value":"ollama/named","digest":"b"},
                        {"id":"big","value":"ollama/big"}
                    ]},
                    {"id":"mlx","models":[{"value":"mlx-sample"}]}
                ]},
                {"id":"other","providers":[{"id":"ollama","http":true,"models":[{"id":"big","value":"ollama/big"}]}]}
            ]}
        })).unwrap();
        assert_eq!(routed(&info, "ollama/both", Some("a")), "ollama/both", "its own first");
        assert_eq!(routed(&info, "OLLAMA/both", None), "ollama/both");
        assert_eq!(routed(&info, "ollama/named", Some("b")), "openai/mesh-studio-ollama/named", "the model picked, not its namesake");
        assert_eq!(routed(&info, "ollama/big", None), "openai/mesh-studio-ollama/big", "the first host that has it");
        assert_eq!(routed(&info, "mlx-sample", None), "agent/studio/mlx-sample");
        assert_eq!(routed(&info, "opus", None), "opus");
        assert_eq!(picker(&info, "local", None, "openai/mesh-studio-ollama/big").unwrap().face(), "Studio / ollama");
    }

    #[test]
    fn a_draft_moved_to_another_host_keeps_its_model_where_it_is() {
        let host = |id: &str, own: serde_json::Value, others: serde_json::Value| -> Info {
            let members: Vec<_> = others.as_object().unwrap().iter().map(|(id, m)| serde_json::json!({"id": id, "providers": m})).collect();
            serde_json::from_value(serde_json::json!({"id": id, "providers": own, "mesh": {"members": members}})).unwrap()
        };
        let has = |model: &str, window: i64| serde_json::json!([{"id": "ollama", "http": true, "models": [
            {"id": model, "value": format!("ollama/{model}"), "window": window}]}]);
        let here = host("here", has("small", 4096), serde_json::json!({"studio": has("big", 8192)}));
        let studio = host("studio", has("big", 8192), serde_json::json!({"here": has("small", 4096)}));
        let desk = host("desk", serde_json::json!([]), serde_json::json!({"here": has("small", 4096), "studio": has("big", 8192)}));
        assert_eq!(moved(&here, &studio, "openai/mesh-studio-ollama/big"), "ollama/big", "its own there");
        assert_eq!(moved(&here, &desk, "openai/mesh-studio-ollama/big"), "openai/mesh-studio-ollama/big");
        assert_eq!(moved(&here, &studio, "ollama/small"), "openai/mesh-here-ollama/small");
        assert_eq!(moved(&here, &studio, "opus"), "opus");
        assert_eq!((window(&here, "ollama/small"), window(&here, "openai/mesh-studio-ollama/big"), window(&here, "opus")), (Some(4096), Some(8192), None));
    }

    #[test]
    fn chat_stays_on_its_host_while_its_model_uses_a_remote_provider() {
        let info: Info = serde_json::from_value(serde_json::json!({
            "id":"here","providers":[{"id":"ollama","name":"Ollama","models":[{"id":"sample","value":"ollama/sample","digest":"a"}]}],
            "mesh":{"members":[{"id":"studio","name":"Studio","providers":[
                {"id":"mlx","http":true,"models":[{"id":"sample","value":"mlx-sample"}]},
                {"id":"other","models":[{"id":"sample","value":"other","digest":"b"}]},
                {"id":"agent","models":[{"id":"sample","value":"ollama/sample"}]}
            ]}]}
        })).unwrap();
        let found = picker(&info, "local", None, "ollama/sample").unwrap();
        assert_eq!(found.face(), "local / Ollama");
        assert_eq!(found.choices.len(), 3);
        assert_eq!(found.choices[1].value, "openai/mesh-studio-mlx/sample");
        assert_eq!(found.choices[2].value, "agent/studio/ollama/sample");
        assert_eq!(
            picker(&info, "local", None, &found.choices[1].value)
                .unwrap()
                .picked,
            1
        );
        assert!(picker(&info, "local", None, "opus").is_none());
        assert!(picker(&info, "local", None, "apple").is_none());
    }
}
