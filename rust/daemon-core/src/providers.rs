//! This machine's inference providers (Apple's, MLX's, Ollama's, an OpenAI-compatible endpoint's), as Python's
//! baudelib/providers.py finds them.

/// A deps probe's count (ollama: its models while it answers; mlx: the MLX models downloaded here), None: not ready.
pub(crate) fn probe(_name: &str) -> Option<i64> {
    None
}

use std::path::Path;

use serde_json::Value;

use crate::server::{Host, Sender};

/// Whether the host's Antigravity CLI default is signed in (a probe started in the background when stale).
pub(crate) fn antigravity_cli_signed_in(_host: &Host) -> bool {
    false
}

/// Whether the first look at the Antigravity CLI's sign-in hasn't answered yet.
pub(crate) fn antigravity_cli_pending(_host: &Host) -> bool {
    false
}

/// An Antigravity account signed in: its models looked for now.
pub(crate) fn antigravity_signed_in(_host: &Host, _profile: &str) {}

/// Whether agy, run with an isolated Gemini folder, is signed in there.
pub(crate) fn antigravity_probe_home(_home: &Path) -> bool {
    false
}

/// agy's sign-in for an account (antigravity.launch_spec's login).
pub(crate) fn antigravity_sign_in(
    _host: &Host,
    _conn: u64,
    _msg: &Value,
    _tx: &Sender,
) -> Result<(), baude_accounts::Error> {
    Err(baude_accounts::Error::Say(
        "subscriptions.antigravity_failed",
    ))
}

/// A Codex subscription's limits (its ChatGPT usage endpoint), None for an API-key sign-in.
pub(crate) fn codex_usage(
    _profile: &str,
) -> Result<Option<Vec<baude_accounts::Limit>>, baude_accounts::Error> {
    Ok(None)
}

/// A running Antigravity app's quota pools, if its local server says them.
pub(crate) fn antigravity_limits(_profile: &str) -> Option<Vec<baude_accounts::Limit>> {
    None
}

/// Every local model loaded on this machine now (localmodels.loaded's: MLX's first), each with its chats.
pub(crate) fn local_models(_chats: &[serde_json::Value]) -> serde_json::Value {
    serde_json::json!([])
}
