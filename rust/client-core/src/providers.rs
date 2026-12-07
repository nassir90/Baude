//! The provider picker left of the model picker (windowdrafts.sync_providers, BaudeInternal#163, #172, #180, #206):
//! where the chat's model runs, each provider that has it, by host (pickers.HostPicker: each host's name a heading,
//! its providers under it, a rule between hosts), the chat's host first and written "local" for this machine. Its
//! button reads "host / provider" (local / Ollama). Hidden while the chat's on Claude's; greyed when only one provider
//! has it. Picking another switches the chat to that provider's copy of its model.
//!
//! What a model's value says (baudelib.providers): "apple", an MLX one's own (mlx-…), "ollama/<name>",
//! "openai/<endpoint id>/<model id>", "agent/<member>/<value there>"; Claude's are the rest.

use serde_json::{Value, json};

use crate::copy::say;

const AGENT: &str = "agent/";
const NAMES: [(&str, &str); 3] = [("apple", "Apple"), ("mlx", "MLX"), ("ollama", "Ollama")];
const ORDER: [&str; 3] = ["apple", "mlx", "ollama"];

/// (the member, its value there) of a model run on another host as an agent (models.proxied).
pub fn proxied(value: &str) -> Option<(&str, &str)> {
    let rest = value.strip_prefix(AGENT)?;
    let (member, inner) = rest.split_once('/')?;
    (!member.is_empty() && !inner.is_empty()).then_some((member, inner))
}

/// A model's provider by its value (providers.provider_of); None for Claude's.
pub fn provider_of(value: &str) -> Option<String> {
    if value.is_empty() {
        return None;
    }
    if let Some((member, inner)) = proxied(value) {
        return Some(format!(
            "{AGENT}{member}/{}",
            if inner == "apple" { "apple" } else { "mlx" }
        ));
    }
    if value == "apple" {
        return Some("apple".into());
    }
    if value.starts_with("mlx-") {
        return Some("mlx".into());
    }
    if value.starts_with("ollama/") {
        return Some("ollama".into());
    }
    if value.starts_with("openai/") && value.matches('/').count() >= 2 {
        return Some(format!(
            "openai/{}",
            value.split('/').nth(1).unwrap_or_default()
        ));
    }
    None
}

fn pid_of(m: &Value) -> Option<String> {
    m["provider"]
        .as_str()
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .or_else(|| provider_of(value(m)))
}

fn value(m: &Value) -> &str {
    m["value"].as_str().unwrap_or_default()
}

fn name(m: &Value) -> &str {
    m["displayName"]
        .as_str()
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| value(m))
}

/// Is a provider a runtime its models are served by (MLX, Ollama, an endpoint)? Apple's has none (has_runtime).
pub fn has_runtime(pid: Option<&str>) -> bool {
    pid.is_some_and(|p| {
        !p.is_empty() && p != "apple" && !(p.starts_with(AGENT) && p.ends_with("/apple"))
    })
}

/// What a model's served as, in any case: its repo or its name to its server (providers.kind).
fn kind(m: &Value) -> Option<String> {
    if !has_runtime(pid_of(m).as_deref()) {
        return None;
    }
    m["resolvedModel"]
        .as_str()
        .or(m["id"].as_str())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
}

/// Whether two models are the same one, on two hosts or served two ways (providers.same).
pub fn same(a: &Value, b: &Value) -> bool {
    match (kind(a), kind(b)) {
        (Some(x), Some(y)) if x != y => return false,
        (Some(_), Some(_)) => {}
        _ if name(a).to_lowercase() != name(b).to_lowercase() => return false,
        _ => {}
    }
    let differ = |k: &str| !a[k].is_null() && !b[k].is_null() && a[k] != b[k];
    let digest = !a["digest"].is_null() || !b["digest"].is_null();
    !(differ("version") || differ("digest") || (differ("window") && !digest))
}

/// Models as one of each: [(the one listed, every one that's the same)], in order (providers.alike).
pub fn alike(models: &[Value], first: &[&str]) -> Vec<(Value, Vec<Value>)> {
    let mut groups: Vec<Vec<Value>> = vec![];
    for m in models {
        match groups.iter_mut().find(|g| g.iter().all(|x| same(m, x))) {
            Some(g) => g.push(m.clone()),
            None => groups.push(vec![m.clone()]),
        }
    }
    groups
        .into_iter()
        .map(|g| {
            let lead = first
                .iter()
                .find_map(|v| g.iter().find(|m| value(m) == *v))
                .unwrap_or(&g[0])
                .clone();
            (lead, g)
        })
        .collect()
}

/// A model's name, told apart from another of listed with its name: its window or version where they differ, else
/// its digest (providers.told_apart).
pub fn told_apart(m: &Value, listed: &[Value]) -> String {
    let n = name(m);
    let named: Vec<&Value> = listed
        .iter()
        .filter(|x| name(x).to_lowercase() == n.to_lowercase())
        .collect();
    if named.len() < 2 {
        return n.to_owned();
    }
    let others: Vec<&&Value> = named.iter().filter(|x| ***x != *m).collect();
    let differs = |k: &str| others.iter().any(|x| x[k] != m[k]);
    let (window, version) = (differs("window"), differs("version"));
    let tags: Vec<String> = [
        window
            .then(|| m["window"].as_u64().map(|w| format!("{}k", w / 1024)))
            .flatten(),
        version
            .then(|| m["version"].as_str().map(|v| format!("v{v}")))
            .flatten(),
        (!window && !version)
            .then(|| {
                m["digest"]
                    .as_str()
                    .map(|d| d.trim_start_matches("sha256:").chars().take(7).collect())
            })
            .flatten(),
    ]
    .into_iter()
    .flatten()
    .collect();
    if tags.is_empty() {
        n.to_owned()
    } else {
        format!("{n} ({})", tags.join(", "))
    }
}

/// A provider's name: Apple, MLX, Ollama, an endpoint's (providers.provider_name, without settings' endpoints).
fn provider_name(pid: &str) -> String {
    if let Some((_, n)) = NAMES.iter().find(|(p, _)| *p == pid) {
        return (*n).to_owned();
    }
    pid.strip_prefix("openai/").unwrap_or(pid).to_owned()
}

fn rank(pid: &str) -> (usize, String) {
    ORDER
        .iter()
        .position(|p| *p == pid)
        .map_or((ORDER.len(), pid.to_owned()), |i| (i, String::new()))
}

/// Models by provider: [(provider id, its name, models)], Claude's and Apple's left out, in ORDER (providers.group).
pub fn group(models: &[Value]) -> Vec<(String, String, Vec<Value>)> {
    let mut out: Vec<(String, String, Vec<Value>)> = vec![];
    for m in models {
        if value(m).is_empty() {
            continue;
        }
        let Some(pid) = pid_of(m).filter(|p| has_runtime(Some(p))) else {
            continue;
        };
        match out.iter_mut().find(|(p, _, _)| *p == pid) {
            Some((_, _, ms)) => ms.push(m.clone()),
            None => {
                let pname = m["providerName"]
                    .as_str()
                    .map(str::to_owned)
                    .unwrap_or_else(|| provider_name(&pid));
                out.push((pid, pname, vec![m.clone()]));
            }
        }
    }
    out.sort_by_key(|(p, _, _)| rank(p));
    out
}

/// The id another member's provider has here as an OpenAI-compatible endpoint (mesh.endpoint_id).
pub fn endpoint_id(member: &str, provider: &str) -> String {
    let mut slug: String = provider
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    if slug.chars().count() > 17 {
        use sha1::Digest;
        let hash = sha1::Sha1::digest(provider.as_bytes());
        let hex: String = hash.iter().take(3).map(|b| format!("{b:02x}")).collect();
        slug = format!("{}-{hex}", slug.chars().take(10).collect::<String>());
    }
    let member: String = member
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .take(8)
        .collect();
    format!("mesh-{member}-{slug}")
}

/// Another host's provider's models as a chat elsewhere runs them: through the mesh's proxy where it serves HTTP,
/// else as an agent there (providers.elsewhere).
pub fn elsewhere(provider: &Value, member: &str) -> (String, Vec<Value>) {
    const KEEP: [&str; 7] = [
        "id", "tools", "window", "version", "digest", "input", "thinking",
    ];
    let pid_inner = provider["id"].as_str().unwrap_or_default();
    let http = provider["http"].as_bool() == Some(true);
    let pid = if http {
        format!("openai/{}", endpoint_id(member, pid_inner))
    } else {
        format!("{AGENT}{member}/{pid_inner}")
    };
    let models = provider["models"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| {
            let inner = m["id"]
                .as_str()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| value(m));
            let v = if http {
                format!("{pid}/{inner}")
            } else {
                format!("{AGENT}{member}/{}", value(m))
            };
            let mut out = json!({"value": v, "provider": pid, "displayName": name(m)});
            for k in KEEP {
                if !m[k].is_null() {
                    out[k] = m[k].clone();
                }
            }
            if m["id"].as_str().is_none_or(str::is_empty)
                && let Some(r) = m["resolvedModel"].as_str()
            {
                out["id"] = json!(r);
            }
            out
        })
        .collect();
    (pid, models)
}

/// A host as the picker sees it: what it's known by, its name, the models it lists itself (its info's models and
/// its claude's) and its providers (Provider: {id, name, http, models}).
#[derive(Clone, Debug, Default)]
pub struct Host {
    pub id: String,
    pub name: String,
    /// This machine's: written "local".
    pub here: bool,
    pub models: Vec<Value>,
    pub providers: Vec<Value>,
}

/// The picker as the chat's host and the mesh have it now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Choices {
    /// [(host name, [(key, label)])], in order.
    pub hosts: Vec<(String, Vec<(String, String)>)>,
    /// The key the chat's model is on.
    pub picked: Option<String>,
    /// Each key's copy of the chat's model: what picking it switches the chat to.
    pub copies: Vec<(String, String)>,
}

impl Choices {
    /// Where the chat's model runs: the chat's host's providers, then every other host's, of the copies of shown.
    pub fn new(chat_host: &Host, others: &[Host], shown: Option<&str>) -> Self {
        let host_name = |h: &Host| {
            if h.here {
                say("senders.local", &[])
            } else {
                h.name.clone()
            }
        };
        // (key, host name, provider name, models): the chat's host's own, then each other host's, run from here
        let mut found: Vec<(String, String, String, Vec<Value>)> = vec![];
        let own: Vec<Value> = chat_host
            .models
            .iter()
            .chain(
                chat_host
                    .providers
                    .iter()
                    .flat_map(|p| p["models"].as_array().into_iter().flatten()),
            )
            .filter(|m| {
                let v = value(m);
                v != "default" && proxied(v).is_none() && !v.starts_with("openai/mesh-")
            })
            .cloned()
            .collect();
        for (pid, pname, ms) in group(&own) {
            found.push((
                format!("{}|{pid}", chat_host.id),
                host_name(chat_host),
                pname,
                ms,
            ));
        }
        for h in others.iter().filter(|h| h.id != chat_host.id) {
            for p in &h.providers {
                if p["models"].as_array().is_none_or(Vec::is_empty) {
                    continue;
                }
                let (_, models) = elsewhere(p, &h.id);
                let pname = p["name"]
                    .as_str()
                    .or(p["id"].as_str())
                    .unwrap_or_default()
                    .to_owned();
                let hname = host_name(h);
                let models = models
                    .into_iter()
                    .map(|mut m| {
                        m["providerName"] = json!(format!("{hname} / {pname}"));
                        m
                    })
                    .collect();
                found.push((
                    format!("{}|{}", h.id, p["id"].as_str().unwrap_or_default()),
                    hname,
                    pname,
                    models,
                ));
            }
        }
        let mut index: Vec<(String, String)> = vec![];
        for (k, _, _, ms) in &found {
            for m in ms {
                if !index.iter().any(|(v, _)| v == value(m)) {
                    index.push((value(m).to_owned(), k.clone()));
                }
            }
        }
        let Some(shown) = shown else {
            return Self::default();
        };
        let all: Vec<Value> = found.iter().flat_map(|(_, _, _, ms)| ms.clone()).collect();
        let shown_model = all
            .iter()
            .find(|m| value(m) == shown)
            .cloned()
            .unwrap_or_else(|| json!({"value": shown}));
        if pid_of(&shown_model).is_none() {
            return Self::default();
        }
        let mut offered: Vec<Value> = vec![];
        for m in all.iter().chain(std::iter::once(&shown_model)) {
            if !offered.iter().any(|o| value(o) == value(m)) {
                offered.push(m.clone());
            }
        }
        let kinds = alike(&offered, &[shown]);
        let copies = kinds
            .into_iter()
            .find(|(_, ms)| ms.iter().any(|m| value(m) == shown))
            .map(|(_, ms)| ms)
            .unwrap_or_default();
        let mut out = Self::default();
        for m in copies {
            let Some(k) = index
                .iter()
                .find(|(v, _)| v == value(&m))
                .map(|(_, k)| k.clone())
            else {
                continue;
            };
            if out.copies.iter().any(|(c, _)| *c == k) {
                continue;
            }
            let (_, host, label, _) = found.iter().find(|(fk, ..)| *fk == k).expect("indexed");
            match out.hosts.iter_mut().find(|(h, _)| *h == *host) {
                Some((_, ks)) => ks.push((k.clone(), label.clone())),
                None => out
                    .hosts
                    .push((host.clone(), vec![(k.clone(), label.clone())])),
            }
            if value(&m) == shown {
                out.picked = Some(k.clone());
            }
            out.copies.push((k, value(&m).to_owned()));
        }
        out
    }

    /// Shown at all: the chat's model has a provider (Claude's has none).
    pub fn visible(&self) -> bool {
        !self.copies.is_empty()
    }

    /// Only one provider has it: greyed.
    pub fn only(&self) -> bool {
        self.copies.len() == 1
    }

    pub fn tip(&self) -> String {
        say(
            if self.only() {
                "chat_header.provider_tip_only"
            } else {
                "chat_header.provider_tip"
            },
            &[],
        )
    }

    /// The button's text: "host / provider" of the key picked.
    pub fn label(&self, key: Option<&str>) -> String {
        let key = key.or(self.picked.as_deref());
        self.hosts
            .iter()
            .find_map(|(host, ks)| {
                ks.iter()
                    .find(|(k, _)| Some(k.as_str()) == key)
                    .map(|(_, l)| format!("{host} / {l}"))
            })
            .unwrap_or_default()
    }

    /// A provider picked: the model the chat switches to (its copy there), if it isn't the one it's on.
    pub fn pick(&self, key: &str) -> Option<&str> {
        let target = self
            .copies
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())?;
        (Some(key) != self.picked.as_deref()).then_some(target)
    }
}

/// A host as the picker sees it, from what it last said (its info's models, its claude's, its providers).
pub fn host_of(remote: &crate::hosts::Remote) -> Option<Host> {
    let info = remote.info.as_ref()?;
    let claude = info
        .init
        .clone()
        .flatten()
        .and_then(|i| i.get("models")?.as_array().cloned())
        .unwrap_or_default();
    let models = claude
        .into_iter()
        .chain(
            info.models
                .iter()
                .flatten()
                .filter_map(|m| serde_json::to_value(m).ok()),
        )
        .collect();
    Some(Host {
        id: info.id.clone(),
        name: info
            .name
            .clone()
            .or_else(|| remote.label().map(str::to_owned))
            .unwrap_or_else(|| remote.key.clone()),
        here: remote.mine(),
        models,
        providers: info
            .providers
            .iter()
            .flatten()
            .filter_map(|p| serde_json::to_value(p).ok())
            .collect(),
    })
}

/// The provider picker for a chat on chat_host (its key) showing the model shown, as the mesh has it now.
pub fn choices(app: &crate::state::AppState, chat_host: &str, shown: Option<&str>) -> Choices {
    let Some(host) = app.hosts.remotes.get(chat_host).and_then(host_of) else {
        return Choices::default();
    };
    let others: Vec<Host> = app
        .hosts
        .remotes
        .values()
        .filter(|r| r.key != chat_host)
        .filter_map(host_of)
        .collect();
    Choices::new(&host, &others, shown)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_model_on_two_hosts_is_one_choice_by_host() {
        let here = Host {
            id: "aaaa1111".into(),
            name: "mac".into(),
            here: true,
            models: vec![
                json!({"value": "ollama/qwen3:8b", "displayName": "qwen3:8b", "provider": "ollama",
                                "id": "qwen3:8b"}),
            ],
            providers: vec![],
        };
        let studio = Host {
            id: "bbbb2222cccc".into(),
            name: "studio".into(),
            here: false,
            models: vec![],
            providers: vec![json!({"id": "ollama", "name": "Ollama", "http": true,
                                   "models": [{"value": "ollama/qwen3:8b", "displayName": "qwen3:8b", "id": "qwen3:8b"}]})],
        };
        let c = Choices::new(&here, &[studio.clone()], Some("ollama/qwen3:8b"));
        assert!(c.visible() && !c.only());
        assert_eq!(c.label(None), "local / Ollama");
        assert_eq!(
            c.hosts.iter().map(|(h, _)| h.as_str()).collect::<Vec<_>>(),
            ["local", "studio"]
        );
        let other = &c.hosts[1].1[0].0;
        assert_eq!(c.pick(other), Some("openai/mesh-bbbb2222-ollama/qwen3:8b"));
        assert_eq!(c.label(Some(other)), "studio / Ollama");
        assert!(!Choices::new(&here, &[studio], Some("opus")).visible());
    }

    #[test]
    fn names_are_told_apart_by_window() {
        let a = json!({"value": "a", "displayName": "coder", "window": 16384});
        let b = json!({"value": "b", "displayName": "coder", "window": 32768});
        assert_eq!(told_apart(&a, &[a.clone(), b]), "coder (16k)");
        assert_eq!(
            endpoint_id("BBBB2222cccc", "Ollama"),
            "mesh-bbbb2222-ollama"
        );
    }
}
