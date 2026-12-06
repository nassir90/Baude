//! This machine's inference providers (Apple's, MLX's, Ollama's, an OpenAI-compatible endpoint's), as Python's
//! baudelib/providers.py finds them.

/// A deps probe's count (ollama: its models while it answers; mlx: the MLX models downloaded here), None: not ready.
pub(crate) fn probe(_name: &str) -> Option<i64> {
    None
}
