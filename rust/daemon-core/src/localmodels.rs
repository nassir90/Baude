//! The local models this machine has loaded now, for telemetry_read's local_models, as baudelib/localmodels.py says
//! them: MLX's (its one server's /baude/status) and Ollama's (its /api/ps), each with the chats running on it and the
//! cache each holds. Asked when it's read, never kept.

use std::time::Duration;

use serde_json::{Value, json};

use crate::{models, providers};

const TIMEOUT: Duration = Duration::from_secs(1);
const KV_BYTES: i64 = 2;

fn num(v: &Value) -> Option<i64> {
    (!v.is_boolean())
        .then(|| v.as_i64())
        .flatten()
        .filter(|n| *n > 0)
}

/// What a token takes in an MLX model's cache, in bytes, from its config.json.
pub(crate) fn kv_per_token(config: &Value) -> Option<i64> {
    if !config.is_object() {
        return None;
    }
    let text = if config["text_config"].is_object() {
        config["text_config"].clone()
    } else {
        json!({})
    };
    let get = |k: &str| num(text.get(k).unwrap_or(&config[k]));
    let mut layers = get("num_hidden_layers");
    let heads = get("num_attention_heads");
    let kinds = text.get("layer_types").unwrap_or(&config["layer_types"]);
    if let Some(kinds) = kinds.as_array().filter(|k| !k.is_empty()) {
        layers = Some(
            kinds
                .iter()
                .filter(|k| k.as_str() != Some("linear_attention"))
                .count() as i64,
        );
    }
    let kv = get("num_key_value_heads").or(heads);
    let dim = get("head_dim").or_else(|| Some(get("hidden_size")? / heads?));
    match (layers, kv, dim) {
        (Some(l), Some(k), Some(d)) if l != 0 && d != 0 => Some(2 * l * k * d * KV_BYTES),
        _ => None,
    }
}

fn mlx_config(repo: &str) -> Option<Value> {
    let path = crate::state::expand(repo);
    let snap = if path.is_absolute() {
        path
    } else {
        models::hub_snapshot(
            &models::hf_hub().join(format!("models--{}", repo.replace('/', "--"))),
        )?
    };
    crate::state::read_json(&snap.join("config.json"))
}

/// What a token takes in an Ollama model's cache, in bytes, from its /api/show's model_info.
pub(crate) fn ollama_kv_per_token(shown: &Value) -> Option<i64> {
    let info = &shown["model_info"];
    let arch = info["general.architecture"].as_str()?;
    let get = |k: &str| {
        let v = &info[format!("{arch}.{k}")];
        (v.is_i64() || v.is_u64() || v.is_array()).then(|| v.clone())
    };
    let layers = get("block_count").and_then(|v| v.as_i64())?;
    let heads = get("attention.head_count")?;
    let heads = match heads.as_array() {
        Some(a) if !a.is_empty() => a.iter().filter_map(Value::as_i64).max()?,
        Some(_) => return None,
        None => heads.as_i64()?,
    };
    let kv = get("attention.head_count_kv").unwrap_or(json!(heads));
    let total = match kv.as_array() {
        Some(a) => a.iter().filter_map(Value::as_i64).sum(),
        None => kv.as_i64()? * layers,
    };
    let emb = get("embedding_length").and_then(|v| v.as_i64());
    let dim = emb.filter(|_| heads != 0).map(|e| e.div_euclid(heads));
    let key = get("attention.key_length")
        .and_then(|v| v.as_i64())
        .or(dim)
        .filter(|k| *k != 0)?;
    let value = get("attention.value_length")
        .and_then(|v| v.as_i64())
        .or(dim)
        .filter(|v| *v != 0)?;
    let per = match std::env::var("OLLAMA_KV_CACHE_TYPE")
        .ok()
        .filter(|s| !s.is_empty())
        .as_deref()
        .unwrap_or("f16")
    {
        "q8_0" => 1.0,
        "q4_0" => 0.5,
        _ => 2.0,
    };
    Some((total as f64 * (key + value) as f64 * per) as i64)
}

fn chat_row(c: &Value, held: Option<i64>, per: Option<i64>) -> Value {
    json!({"session": c["session"], "title": c.get("title").cloned().unwrap_or(Value::Null), "tokens": c.get("tokens").cloned().unwrap_or(Value::Null),
           "cache": match (per, held) { (Some(p), Some(h)) => json!(h * p), _ => Value::Null }})
}

fn mlx(chats: &[Value]) -> Vec<Value> {
    let Ok(st) = providers::fetch(
        &format!("http://127.0.0.1:{}/baude/status", models::mlx_port()),
        None,
        TIMEOUT,
        None,
        None,
    ) else {
        return vec![];
    };
    let Some(repo) = st["model"].as_str() else {
        return vec![];
    };
    let entry = models::mlx_list().into_iter().find(|m| m.repo == repo);
    let value = entry.as_ref().map(|e| e.value.clone());
    let per = mlx_config(repo).and_then(|c| kv_per_token(&c));
    let flight = if st["flight"].is_object() {
        st["flight"].clone()
    } else {
        json!({})
    };
    let mut on = vec![];
    for c in chats {
        if let Some(v) = value.as_deref().filter(|v| !v.is_empty())
            && c["model"].as_str() == Some(v)
        {
            let f = &flight[crate::text::str_of(&c["pid"])];
            on.push(chat_row(
                c,
                Some(if f["read"].is_i64() {
                    f["read"].as_i64().unwrap()
                } else {
                    0
                }),
                per,
            ));
        }
    }
    vec![
        json!({"provider": "mlx", "model": value.as_deref().filter(|v| !v.is_empty()).unwrap_or(repo),
        "name": entry.as_ref().and_then(|e| e.display_name.as_deref()).unwrap_or_else(|| repo.rsplit('/').next().unwrap_or(repo)),
        "bytes": if st["bytes"].is_i64() { st["bytes"].clone() } else { Value::Null }, "vram": null, "chats": on}),
    ]
}

fn ollama(chats: &[Value]) -> Vec<Value> {
    let url = providers::ollama_url(
        &crate::state::read_json(&models::settings_path()).unwrap_or(json!({})),
    );
    let Ok(ps) = providers::fetch(&format!("{url}/api/ps"), None, TIMEOUT, None, None) else {
        return vec![];
    };
    let mut out = vec![];
    for m in ps["models"].as_array().into_iter().flatten() {
        let name = if models::truthy(&m["name"]) {
            &m["name"]
        } else {
            &m["model"]
        };
        let Some(name) = name.as_str() else { continue };
        let window = m["context_length"].as_i64();
        let per = ollama_kv_per_token(&providers::ollama_show(
            &url,
            name,
            m["digest"].as_str(),
            TIMEOUT,
        ));
        let mut on = vec![];
        for c in chats {
            if c["model"] == format!("ollama/{name}") {
                let tokens = c["tokens"].as_i64();
                let held = match (tokens, window) {
                    (Some(t), Some(w)) if w != 0 => Some(t.min(w)),
                    _ => tokens,
                };
                on.push(chat_row(c, held, per));
            }
        }
        out.push(json!({"provider": "ollama", "model": format!("ollama/{name}"), "name": name,
            "bytes": if m["size"].is_i64() { m["size"].clone() } else { Value::Null },
            "vram": if m["size_vram"].is_i64() { m["size_vram"].clone() } else { Value::Null }, "chats": on}));
    }
    out
}

/// Every local model loaded on this machine now, MLX's first, each with its chats, the most context first.
pub(crate) fn loaded(chats: &[Value]) -> Vec<Value> {
    let mut out = mlx(chats);
    out.extend(ollama(chats));
    for m in &mut out {
        if let Some(cs) = m["chats"].as_array_mut() {
            cs.sort_by_key(|c| -c["tokens"].as_i64().unwrap_or(0));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caches_as_python_counts_them() {
        // (each as baudelib/localmodels.py gives it)
        let c = json!({"num_hidden_layers": 28, "num_attention_heads": 16, "num_key_value_heads": 8, "hidden_size": 2048});
        assert_eq!(kv_per_token(&c), Some(114688));
        let kinds: Vec<&str> = ["full_attention", "linear_attention"].repeat(24);
        let c = json!({"text_config": {"num_hidden_layers": 48, "num_attention_heads": 32, "head_dim": 128,
                                      "layer_types": kinds, "num_key_value_heads": 4}});
        assert_eq!(kv_per_token(&c), Some(49152));
        let s = json!({"model_info": {"general.architecture": "llama", "llama.block_count": 32,
            "llama.attention.head_count": 32, "llama.attention.head_count_kv": 8, "llama.embedding_length": 4096}});
        assert_eq!(ollama_kv_per_token(&s), Some(131072));
        let s = json!({"model_info": {"general.architecture": "g", "g.block_count": 4,
            "g.attention.head_count": [8, 8, 16, 16], "g.attention.head_count_kv": [2, 2, 4, 4],
            "g.attention.key_length": 256, "g.attention.value_length": 128}});
        assert_eq!(ollama_kv_per_token(&s), Some(9216));
    }
}
