//! The model a chat runs on, and what pi's told of it (its models.json): one of MLX's, served by the one MLX server
//! here, or one Ollama or an OpenAI-compatible server serves (providers::resolve).

use std::collections::BTreeMap;

use serde::Deserialize;

use super::pi::{Cost, ModelCompat, PiModel, Provider, ProviderCompat};
use crate::{
    models,
    providers::{self, Resolved, Served},
};

/// The tokens a reply may have (MAX_OUT_THINKING for one that thinks: thinking and answer share it, pi's high
/// budget less 1024 for the answer).
pub(crate) const MAX_OUT: i64 = 4096;
pub(crate) const MAX_OUT_THINKING: i64 = 16384;
/// MLX's window.
pub(crate) const CONTEXT: i64 = models::MLX_WINDOW;
/// A served model's window with less than this has no room for pi's instructions and tools.
pub(crate) const SMALL_WINDOW: i64 = 8192;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Mlx,
    Served(Served),
}

#[derive(Clone, Debug)]
pub(crate) struct Model {
    pub value: String,
    pub repo: String,
    pub display_name: String,
    pub input: Vec<String>,
    pub thinking: bool,
    pub tools: bool,
    pub kind: Kind,
    /// An MLX model found once, not here now (its folder's gone, or not mounted).
    pub gone: bool,
    /// A served one's server, as last asked.
    pub served: Option<Resolved>,
}

/// An MLX model as models.json (and settings.json, and those found) have it.
#[derive(Debug, Deserialize)]
struct MlxEntry {
    value: String,
    repo: String,
    #[serde(rename = "displayName", default)]
    display_name: Option<String>,
    #[serde(default)]
    input: Option<Vec<String>>,
    #[serde(default)]
    thinking: serde_json::Value,
}

impl Model {
    fn mlx(e: MlxEntry) -> Self {
        Self {
            display_name: e.display_name.unwrap_or_else(|| e.value.clone()),
            input: e.input.unwrap_or_else(|| vec!["text".into()]),
            thinking: models::truthy(&e.thinking),
            tools: true,
            kind: Kind::Mlx,
            gone: false,
            served: None,
            value: e.value,
            repo: e.repo,
        }
    }

    pub(crate) fn served(r: Resolved) -> Self {
        Self {
            value: r.value.clone(),
            repo: r.repo.clone(),
            display_name: r.display_name.clone(),
            input: r.input.clone(),
            thinking: r.thinking,
            tools: r.tools,
            kind: Kind::Served(r.kind),
            gone: false,
            served: Some(r),
        }
    }

    /// A served one, its server asked again (it may have started, or the model come, since).
    pub(crate) fn update(&mut self, r: Resolved) {
        *self = Self::served(r);
    }

    /// The model asked for (--model): a served one's, one of MLX's, else (an mlx-… not here now) one that's gone,
    /// else MLX's first.
    pub(crate) fn find(asked: &str) -> Self {
        if let Some(r) = providers::resolve(asked, providers::TIMEOUT) {
            return Self::served(r);
        }
        let mut all: Vec<MlxEntry> = models::mlx_list()
            .into_iter()
            .filter_map(|v| serde_json::from_value(v).ok())
            .collect();
        if let Some(i) = all.iter().position(|e| e.value == asked) {
            return Self::mlx(all.swap_remove(i));
        }
        if asked.starts_with("mlx-") || all.is_empty() {
            return Self {
                value: asked.to_owned(),
                repo: asked.to_owned(),
                display_name: asked.to_owned(),
                input: vec!["text".into()],
                thinking: false,
                tools: true,
                kind: Kind::Mlx,
                gone: true,
                served: None,
            };
        }
        Self::mlx(all.swap_remove(0))
    }

    pub(crate) fn sees_images(&self) -> bool {
        self.input.iter().any(|i| i == "image")
    }

    /// Its window: a served one's, MLX's.
    pub(crate) fn window(&self) -> i64 {
        self.served.as_ref().map_or(CONTEXT, |s| s.window)
    }
}

/// The tokens a reply may have: MAX_OUT (MAX_OUT_THINKING, for one that thinks), no more than a quarter of a small
/// window (half, thinking and answer together).
pub(crate) fn out_room(thinking: bool, window: i64) -> i64 {
    if thinking {
        MAX_OUT_THINKING.min(window / 2)
    } else {
        MAX_OUT.min(window / 4)
    }
}

/// (pi's provider, its entry in pi's models.json) for the model: MLX's server (through the gate, by route), or the
/// one serving it.
pub(crate) fn provider_config(model: &Model, window: i64, route: &str) -> (String, Provider) {
    let cost = Cost::default;
    match (&model.kind, &model.served) {
        (Kind::Served(kind), Some(s)) => {
            let thinks = model.thinking;
            // (as it is: pi reads $NAME and a leading ! itself)
            let key = if s.api_key.is_empty() {
                "none".to_owned()
            } else {
                s.api_key.replace('$', "$$")
            };
            let key = match key.strip_prefix('!') {
                Some(rest) => format!("$!{rest}"),
                None => key,
            };
            let name = if *kind == Served::Ollama {
                "ollama"
            } else {
                "openai"
            };
            (
                name.into(),
                Provider {
                    base_url: s.base_url.clone(),
                    api: "openai-completions",
                    api_key: key,
                    compat: ProviderCompat {
                        supports_developer_role: false,
                        supports_reasoning_effort: thinks,
                        supports_store: false,
                        max_tokens_field: "max_tokens",
                        thinking_format: thinks.then_some("openai"),
                    },
                    models: vec![PiModel {
                        id: model.repo.clone(),
                        name: model.display_name.clone(),
                        input: model.input.clone(),
                        context_window: window,
                        max_tokens: out_room(thinks, window),
                        cost: cost(),
                        reasoning: thinks.then_some(true),
                        compat: None,
                        thinking_level_map: thinks.then(|| BTreeMap::from([("off", "none")])),
                    }],
                },
            )
        }
        _ => (
            "mlx".into(),
            Provider {
                base_url: format!("http://127.0.0.1:{}{route}/v1", models::mlx_port()),
                api: "openai-completions",
                api_key: "local".into(),
                compat: ProviderCompat {
                    supports_developer_role: false,
                    supports_reasoning_effort: false,
                    supports_store: false,
                    max_tokens_field: "max_tokens",
                    thinking_format: None,
                },
                models: vec![PiModel {
                    id: model.repo.clone(),
                    name: model.display_name.clone(),
                    input: model.input.clone(),
                    context_window: CONTEXT,
                    max_tokens: if model.thinking {
                        MAX_OUT_THINKING
                    } else {
                        MAX_OUT
                    },
                    cost: cost(),
                    reasoning: model.thinking.then_some(true),
                    compat: model.thinking.then_some(ModelCompat {
                        thinking_format: "qwen",
                        thinking_token_budget_field: "thinking_budget",
                    }),
                    thinking_level_map: None,
                }],
            },
        ),
    }
}

/// Baude's effort as pi's thinking level (Claude's xhigh and max as high); off for a model that doesn't think.
pub(crate) fn level(model: &Model, effort: Option<&str>) -> &'static str {
    if !model.thinking {
        return "off";
    }
    match effort {
        Some("xhigh" | "max" | "high") => "high",
        Some("minimal") => "minimal",
        Some("low") => "low",
        Some("medium") => "medium",
        _ => "off",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn served(thinking: bool, key: &str) -> Model {
        Model::served(Resolved {
            value: "ollama/qwen3:4b".into(),
            repo: "qwen3:4b".into(),
            display_name: "qwen3:4b".into(),
            input: vec!["text".into()],
            thinking,
            tools: true,
            window: 8192,
            provider: "ollama".into(),
            kind: Served::Ollama,
            url: "http://127.0.0.1:11434".into(),
            base_url: "http://127.0.0.1:11434/v1".into(),
            api_key: key.into(),
            error: None,
        })
    }

    #[test]
    fn served_models_config() {
        let m = served(true, "!op read x");
        let (name, p) = provider_config(&m, m.window(), "");
        assert_eq!(name, "ollama");
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!(v["apiKey"], "$!op read x");
        assert_eq!(v["compat"]["thinkingFormat"], "openai");
        assert_eq!(v["models"][0]["maxTokens"], 4096);
        assert_eq!(v["models"][0]["thinkingLevelMap"]["off"], "none");
        let (_, p) = provider_config(&served(false, "$KEY"), 8192, "");
        let v = serde_json::to_value(&p).unwrap();
        assert_eq!(v["apiKey"], "$$KEY");
        assert!(v["compat"].get("thinkingFormat").is_none());
        assert_eq!(v["models"][0]["maxTokens"], 2048);
    }

    #[test]
    fn levels() {
        let m = served(true, "x");
        assert_eq!(level(&m, Some("max")), "high");
        assert_eq!(level(&m, Some("medium")), "medium");
        assert_eq!(level(&m, Some("bogus")), "off");
        assert_eq!(level(&served(false, "x"), Some("high")), "off");
    }
}
