//! Where the selected chat model can run, as seen from the chat's own host.
use baude_wire::types::{Info, Provider, ProviderModel};

#[derive(Clone, Debug)]
pub struct Choice {
    pub host: String,
    pub provider: String,
    pub value: String,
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

fn route(member: Option<&str>, provider: &Provider, m: &ProviderModel) -> String {
    match member {
        None => m.value.clone(),
        Some(id) if provider.http == Some(true) => {
            let endpoint = baude_wire::endpoint_id(id, &provider.id);
            let name =
                m.id.as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&m.value);
            format!("openai/{endpoint}/{name}")
        }
        Some(id) => format!("agent/{id}/{}", m.value),
    }
}

fn name(model: &ProviderModel) -> &str {
    model
        .id
        .as_deref()
        .filter(|s| !s.is_empty())
        .or(model.display_name.as_deref())
        .unwrap_or(&model.value)
}

pub fn picker(info: &Info, host: &str, local_id: Option<&str>, value: &str) -> Option<Picker> {
    if crate::models::runs_on(value) != "pi" {
        return None;
    }
    let own = info.providers.iter().flatten().map(|p| (None, host, p));
    let remote = info
        .mesh
        .iter()
        .flat_map(|mesh| mesh.members.iter().flatten())
        .filter(|m| !m.id.is_empty())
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
    let groups: Vec<_> = own.chain(remote).collect();
    let selected = groups.iter().find_map(|(id, _, p)| {
        p.models
            .iter()
            .flatten()
            .find(|m| route(*id, p, m) == value)
    })?;
    let mut choices = Vec::new();
    for (member, host, provider) in groups {
        let models = provider.models.iter().flatten();
        let same = |m: &&ProviderModel| {
            name(m).eq_ignore_ascii_case(name(selected))
                && !matches!((&selected.digest, &m.digest), (Some(a), Some(b)) if a != b)
        };
        let Some(m) = models
            .clone()
            .find(|m| route(member, provider, m) == value)
            .or_else(|| models.clone().find(same))
        else {
            continue;
        };
        let value = route(member, provider, m);
        if choices.iter().any(|c: &Choice| c.value == value) {
            continue;
        }
        choices.push(Choice {
            host: host.into(),
            provider: provider.name.clone().unwrap_or_else(|| provider.id.clone()),
            label: m.display_name.clone().unwrap_or_else(|| name(m).into()),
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
