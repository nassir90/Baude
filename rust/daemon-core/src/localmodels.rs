//! The local models this machine has loaded now, for telemetry_read's local_models, as baudelib/localmodels.py says
//! them: MLX's (its one server's /baude/status) and Ollama's (its /api/ps), each with the chats running on it and the
//! cache each holds. Asked when it's read, never kept.

use std::{collections::BTreeMap, time::Duration};

use baude_wire::types as wire;
use serde::Deserialize;

use crate::{given::Scalar, models, providers};

const TIMEOUT: Duration = Duration::from_secs(1);
const KV_BYTES: i64 = 2;

/// A chat on a local model now: its session, title, the tokens it holds, its agent's process.
#[derive(Clone, Debug, Default)]
pub(crate) struct LocalChat {
    pub session: String,
    pub title: Option<String>,
    pub model: String,
    pub tokens: Option<i64>,
    pub pid: Option<u32>,
}

/// A count as a model's config says one: a whole number above 0.
fn num(v: Option<&Scalar>) -> Option<i64> {
    match v? {
        Scalar::Int(n) if *n > 0 => Some(*n),
        _ => None,
    }
}

/// An MLX model's config.json, as far as its cache is worked out from it (its text model's, where it has one).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub(crate) struct ModelConfig {
    num_hidden_layers: Option<Scalar>,
    num_attention_heads: Option<Scalar>,
    num_key_value_heads: Option<Scalar>,
    head_dim: Option<Scalar>,
    hidden_size: Option<Scalar>,
    #[serde(deserialize_with = "crate::given::lenient")]
    layer_types: Option<Vec<Scalar>>,
    #[serde(deserialize_with = "crate::given::lenient")]
    text_config: Option<Box<ModelConfig>>,
}

/// What a token takes in an MLX model's cache, in bytes, from its config.json.
pub(crate) fn kv_per_token(config: &ModelConfig) -> Option<i64> {
    let text = config.text_config.as_deref();
    let pick = |f: fn(&ModelConfig) -> &Option<Scalar>| num(text.and_then(|t| f(t).as_ref()).or(f(config).as_ref()));
    let mut layers = pick(|c| &c.num_hidden_layers);
    let heads = pick(|c| &c.num_attention_heads);
    let kinds = text.and_then(|t| t.layer_types.as_ref()).or(config.layer_types.as_ref());
    if let Some(kinds) = kinds.filter(|k| !k.is_empty()) {
        layers = Some(kinds.iter().filter(|k| **k != Scalar::Text("linear_attention".into())).count() as i64);
    }
    let kv = pick(|c| &c.num_key_value_heads).or(heads);
    let dim = pick(|c| &c.head_dim).or_else(|| Some(pick(|c| &c.hidden_size)? / heads?));
    match (layers, kv, dim) {
        (Some(l), Some(k), Some(d)) if l != 0 && d != 0 => Some(2 * l * k * d * KV_BYTES),
        _ => None,
    }
}

fn mlx_config(repo: &str) -> Option<ModelConfig> {
    let path = crate::state::expand(repo);
    let snap = if path.is_absolute() {
        path
    } else {
        models::hub_snapshot(&models::hf_hub().join(format!("models--{}", repo.replace('/', "--"))))?
    };
    crate::given::parse(&std::fs::read(snap.join("config.json")).ok()?)
}

/// A count or counts per layer, as an Ollama model's info says them.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub(crate) enum InfoValue {
    Int(i64),
    List(Vec<Scalar>),
    Other(Scalar),
}

/// What a token takes in an Ollama model's cache, in bytes, from its /api/show's model_info.
pub(crate) fn ollama_kv_per_token(info: &BTreeMap<String, InfoValue>) -> Option<i64> {
    let arch = match info.get("general.architecture")? {
        InfoValue::Other(Scalar::Text(a)) => a.as_str(),
        _ => return None,
    };
    let get = |k: &str| info.get(&format!("{arch}.{k}")).filter(|v| !matches!(v, InfoValue::Other(_)));
    let int = |v: Option<&InfoValue>| match v? {
        InfoValue::Int(n) => Some(*n),
        _ => None,
    };
    let ints = |l: &[Scalar]| -> Vec<i64> {
        l.iter().filter_map(|x| if let Scalar::Int(n) = x { Some(*n) } else { None }).collect()
    };
    let layers = int(get("block_count"))?;
    let heads = match get("attention.head_count")? {
        InfoValue::List(a) if !a.is_empty() => ints(a).into_iter().max()?,
        InfoValue::List(_) => return None,
        InfoValue::Int(n) => *n,
        InfoValue::Other(_) => return None,
    };
    let total = match get("attention.head_count_kv") {
        Some(InfoValue::List(a)) => ints(a).into_iter().sum(),
        Some(InfoValue::Int(n)) => n * layers,
        _ => heads * layers,
    };
    let emb = int(get("embedding_length"));
    let dim = emb.filter(|_| heads != 0).map(|e| e.div_euclid(heads));
    let key = int(get("attention.key_length")).or(dim).filter(|k| *k != 0)?;
    let value = int(get("attention.value_length")).or(dim).filter(|v| *v != 0)?;
    let per = match std::env::var("OLLAMA_KV_CACHE_TYPE").ok().filter(|s| !s.is_empty()).as_deref().unwrap_or("f16") {
        "q8_0" => 1.0,
        "q4_0" => 0.5,
        _ => 2.0,
    };
    Some((total as f64 * (key + value) as f64 * per) as i64)
}

fn chat_row(c: &LocalChat, held: Option<i64>, per: Option<i64>) -> wire::TelemetryLocalChat {
    wire::TelemetryLocalChat {
        session: c.session.clone(),
        title: Some(c.title.clone()),
        tokens: Some(c.tokens.map(Into::into)),
        cache: Some(match (per, held) {
            (Some(p), Some(h)) => Some((h * p).into()),
            _ => None,
        }),
    }
}

/// MLX's server's /baude/status: the model it has, its size, each chat's (by its process) tokens read.
#[derive(Default, Deserialize)]
#[serde(default)]
struct MlxStatus {
    #[serde(deserialize_with = "crate::given::string")]
    model: Option<String>,
    #[serde(deserialize_with = "crate::given::whole")]
    bytes: Option<i64>,
    #[serde(deserialize_with = "crate::given::lenient")]
    flight: BTreeMap<String, crate::given::Lenient<Flight>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Flight {
    #[serde(deserialize_with = "crate::given::whole")]
    read: Option<i64>,
}

fn mlx(chats: &[LocalChat]) -> Vec<wire::TelemetryLocalModel> {
    let Ok(st) = providers::fetch::<MlxStatus>(
        &format!("http://127.0.0.1:{}/baude/status", models::mlx_port()),
        None::<&()>,
        TIMEOUT,
        None,
        None,
    ) else {
        return vec![];
    };
    let Some(repo) = st.model.as_deref() else {
        return vec![];
    };
    let entry = models::mlx_list().into_iter().find(|m| m.repo == repo);
    let value = entry.as_ref().map(|e| e.value.clone());
    let per = mlx_config(repo).and_then(|c| kv_per_token(&c));
    let mut on = vec![];
    for c in chats {
        if let Some(v) = value.as_deref().filter(|v| !v.is_empty())
            && c.model == v
        {
            let read = c.pid.and_then(|p| st.flight.get(&p.to_string())).and_then(|f| f.0.read).unwrap_or(0);
            on.push(chat_row(c, Some(read), per));
        }
    }
    vec![wire::TelemetryLocalModel {
        provider: wire::TelemetryLocalModelProvider::Mlx,
        model: value.clone().filter(|v| !v.is_empty()).unwrap_or_else(|| repo.to_owned()),
        name: entry
            .as_ref()
            .and_then(|e| e.display_name.clone())
            .unwrap_or_else(|| repo.rsplit('/').next().unwrap_or(repo).to_owned()),
        bytes: Some(st.bytes.map(Into::into)),
        vram: Some(None),
        chats: on,
    }]
}

fn ollama(chats: &[LocalChat]) -> Vec<wire::TelemetryLocalModel> {
    let url = providers::ollama_url(&models::settings());
    let Ok(ps) = providers::fetch::<providers::OllamaPs>(&format!("{url}/api/ps"), None::<&()>, TIMEOUT, None, None) else {
        return vec![];
    };
    let mut out = vec![];
    for m in ps.models {
        let Some(name) = m.name() else { continue };
        let window = m.context_length;
        let per = ollama_kv_per_token(&providers::ollama_show(&url, &name, m.digest.as_deref(), TIMEOUT).model_info);
        let mut on = vec![];
        for c in chats {
            if c.model == format!("ollama/{name}") {
                let held = match (c.tokens, window) {
                    (Some(t), Some(w)) if w != 0 => Some(t.min(w)),
                    _ => c.tokens,
                };
                on.push(chat_row(c, held, per));
            }
        }
        out.push(wire::TelemetryLocalModel {
            provider: wire::TelemetryLocalModelProvider::Ollama,
            model: format!("ollama/{name}"),
            name,
            bytes: Some(m.size.map(Into::into)),
            vram: Some(m.size_vram.map(Into::into)),
            chats: on,
        });
    }
    out
}

/// Every local model loaded on this machine now, MLX's first, each with its chats, the most context first.
pub(crate) fn loaded(chats: &[LocalChat]) -> Vec<wire::TelemetryLocalModel> {
    let mut out = mlx(chats);
    out.extend(ollama(chats));
    for m in &mut out {
        m.chats.sort_by_key(|c| -c.tokens.clone().flatten().and_then(|t| t.as_i64()).unwrap_or(0));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn config(v: serde_json::Value) -> ModelConfig {
        serde_json::from_value(v).unwrap()
    }

    fn info(v: serde_json::Value) -> BTreeMap<String, InfoValue> {
        serde_json::from_value(v["model_info"].clone()).unwrap()
    }

    #[test]
    fn caches_as_python_counts_them() {
        // (each as baudelib/localmodels.py gives it)
        let c = json!({"num_hidden_layers": 28, "num_attention_heads": 16, "num_key_value_heads": 8, "hidden_size": 2048});
        assert_eq!(kv_per_token(&config(c)), Some(114688));
        let kinds: Vec<&str> = ["full_attention", "linear_attention"].repeat(24);
        let c = json!({"text_config": {"num_hidden_layers": 48, "num_attention_heads": 32, "head_dim": 128,
                                      "layer_types": kinds, "num_key_value_heads": 4}});
        assert_eq!(kv_per_token(&config(c)), Some(49152));
        let s = json!({"model_info": {"general.architecture": "llama", "llama.block_count": 32,
            "llama.attention.head_count": 32, "llama.attention.head_count_kv": 8, "llama.embedding_length": 4096}});
        assert_eq!(ollama_kv_per_token(&info(s)), Some(131072));
        let s = json!({"model_info": {"general.architecture": "g", "g.block_count": 4,
            "g.attention.head_count": [8, 8, 16, 16], "g.attention.head_count_kv": [2, 2, 4, 4],
            "g.attention.key_length": 256, "g.attention.value_length": 128}});
        assert_eq!(ollama_kv_per_token(&info(s)), Some(9216));
    }
}
