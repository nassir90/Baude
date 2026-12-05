"""localmodels — the local models a host's machine has loaded now, for Settings → Telemetry (telemetry_read's
local_models): MLX's (pi-claude's one mlx_vlm.server, shared by every chat on an MLX model, which holds one model at a
time: its /baude/status says which, and the memory its process takes, which is the model's) and Ollama's (its /api/ps: each loaded
model's size, and how much of it is in GPU memory). Each with the chats running on it (the host's sessions on that
model), each with its context and the cache it holds: its tokens times what a token's keys and values take in that
model (its config). MLX's server holds a chat's cache only while its request is in flight; Ollama keeps a chat's in the
slot it ran in, up to the window the model's loaded with. Asked when it's read, never kept. No GTK."""
import os

from baudelib import atomicfile, models as modelslib, providers

TIMEOUT = 1.0  # (a server on this machine answers at once, or isn't there)
KV_BYTES = 2  # (an MLX model's cache: float16 or bfloat16, a key and a value each)
OLLAMA_KV = {"f16": 2, "q8_0": 1, "q4_0": 0.5}  # (OLLAMA_KV_CACHE_TYPE's, bytes each; f16 unless it's set)


def kv_per_token(config):
    """What a token takes in an MLX model's cache, in bytes, from its config.json (a vision model's text_config's);
    None if it doesn't say. Layers that keep a state of a fixed size (linear attention's) aren't counted."""
    if not isinstance(config, dict):
        return None
    text = config.get("text_config") if isinstance(config.get("text_config"), dict) else {}

    def num(k):
        v = text.get(k, config.get(k))
        return v if isinstance(v, int) and not isinstance(v, bool) and v > 0 else None
    layers, heads = num("num_hidden_layers"), num("num_attention_heads")
    kinds = text.get("layer_types", config.get("layer_types"))
    if isinstance(kinds, list) and kinds:
        layers = sum(1 for k in kinds if k != "linear_attention")
    kv = num("num_key_value_heads") or heads
    dim = num("head_dim") or (num("hidden_size") // heads if num("hidden_size") and heads else None)
    return 2 * layers * kv * dim * KV_BYTES if layers and kv and dim else None


def mlx_config(repo):
    """An MLX model's config.json, by its repo (a folder's path, or its id in the Hugging Face cache); None if not here."""
    path = os.path.expanduser(repo)
    snap = path if os.path.isabs(path) else \
        modelslib.hub_snapshot(os.path.join(modelslib.hf_hub(), "models--" + repo.replace("/", "--")))
    return atomicfile.read_json(os.path.join(snap, "config.json")) if snap else None


def ollama_kv_per_token(shown):
    """What a token takes in an Ollama model's cache, in bytes, from its /api/show's model_info; None if it doesn't say."""
    info = shown.get("model_info") or {}
    arch = info.get("general.architecture")
    if not isinstance(arch, str):
        return None

    def num(k):
        v = info.get(f"{arch}.{k}")
        return v if isinstance(v, (int, list)) and not isinstance(v, bool) else None
    layers, heads, kv = num("block_count"), num("attention.head_count"), num("attention.head_count_kv")
    heads = max(heads) if isinstance(heads, list) and heads else heads
    kv = kv if kv is not None else heads
    if not isinstance(layers, int) or not isinstance(heads, int) or kv is None:
        return None
    total = sum(h for h in kv if isinstance(h, int)) if isinstance(kv, list) else kv * layers  # (heads of every layer)
    emb = num("embedding_length")
    dim = emb // heads if isinstance(emb, int) and heads else None
    key, value = num("attention.key_length"), num("attention.value_length")
    key, value = key if isinstance(key, int) else dim, value if isinstance(value, int) else dim
    if not key or not value:
        return None
    return int(total * (key + value) * OLLAMA_KV.get(os.environ.get("OLLAMA_KV_CACHE_TYPE") or "f16", 2))


def chat_row(c, held, per):
    """A chat on a loaded model (TelemetryLocalChat): held, the tokens of its the server holds now."""
    return {"session": c["session"], "title": c.get("title"), "tokens": c.get("tokens"),
            "cache": int(held * per) if per and held is not None else None}


def mlx(chats, timeout=TIMEOUT):
    """The model MLX's server holds now (a TelemetryLocalModel each, none or one)."""
    try:
        st = providers.fetch(f"http://127.0.0.1:{modelslib.MLX_PORT}/baude/status", timeout=timeout) or {}
    except (OSError, ValueError):
        return []
    repo = st.get("model") if isinstance(st, dict) else None
    if not isinstance(repo, str):
        return []
    entry = next((m for m in modelslib.mlx_list() if m["repo"] == repo), None)
    value = entry["value"] if entry else None
    per = kv_per_token(mlx_config(repo))
    flight = st.get("flight") if isinstance(st.get("flight"), dict) else {}
    on = []
    for c in chats:
        if value and c.get("model") == value:
            f = flight.get(str(c.get("pid"))) or {}  # (its request in flight: the tokens of it the server's read)
            on.append(chat_row(c, f.get("read") if isinstance(f.get("read"), int) else 0, per))
    size = st.get("bytes")
    return [{"provider": "mlx", "model": value or repo, "name": entry["displayName"] if entry else repo.split("/")[-1],
             "bytes": size if isinstance(size, int) else None, "vram": None, "chats": on}]


def ollama(chats, timeout=TIMEOUT):
    """The models Ollama has loaded now (a TelemetryLocalModel each)."""
    url = providers.ollama_url()
    try:
        ps = providers.fetch(url + "/api/ps", timeout=timeout) or {}
    except (OSError, ValueError):
        return []
    out = []
    for m in ps.get("models") or [] if isinstance(ps, dict) else []:
        name = isinstance(m, dict) and (m.get("name") or m.get("model"))
        if not isinstance(name, str):
            continue
        window = m.get("context_length") if isinstance(m.get("context_length"), int) else None
        per = ollama_kv_per_token(providers.ollama_show(url, name, m.get("digest"), timeout))
        on = []
        for c in chats:
            if c.get("model") == f"ollama/{name}":
                tokens = c.get("tokens")
                on.append(chat_row(c, min(tokens, window) if isinstance(tokens, int) and window else tokens, per))
        size, vram = m.get("size"), m.get("size_vram")
        out.append({"provider": "ollama", "model": f"ollama/{name}", "name": name,
                    "bytes": size if isinstance(size, int) else None, "vram": vram if isinstance(vram, int) else None,
                    "chats": on})
    return out


def loaded(chats):
    """Every local model loaded on this machine now, MLX's first (TelemetryLocalModel each), each with its chats, the
    most context first. chats: the host's running sessions, [{session, title, model, tokens, pid}]."""
    out = mlx(chats) + ollama(chats)
    for m in out:
        m["chats"].sort(key=lambda c: -(c.get("tokens") or 0))
    return out
