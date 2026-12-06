"""local_models_fixture — stand-ins for the servers Settings → Telemetry's Local Models asks (baudelib.localmodels),
with values like a real machine's: pi-claude's MLX server (its /baude/status: Qwen3 8B held, the memory its process
takes, and the chat whose request is in flight) and Ollama (its /api/ps, /api/show, /api/tags, /api/version: qwen3:30b
loaded with an 8k window). serve() starts both on one port of their own, on a thread; env() is what a host is started
with to ask them, and to run its chats on those models with the fake claude in place of pi-claude."""
import http.server
import json
import os
import socket
import sys
import threading

MLX_REPO = "mlx-community/Qwen3-8B-4bit"  # (pi-claude/models.json's mlx-qwen3-8b)
MLX_BYTES = 5_368_709_120 + 412 * (1 << 20)  # (its weights, 4-bit, and what MLX keeps for reuse: Activity Monitor's)
QWEN3_8B = {"architectures": ["Qwen3ForCausalLM"], "model_type": "qwen3", "hidden_size": 4096,
            "num_hidden_layers": 36, "num_attention_heads": 32, "num_key_value_heads": 8, "head_dim": 128,
            "max_position_embeddings": 40960}
OLLAMA = "qwen3:30b"
OLLAMA_SHOW = {"capabilities": ["completion", "tools", "thinking"], "parameters": "",
               "model_info": {"general.architecture": "qwen3moe", "qwen3moe.block_count": 48,
                              "qwen3moe.attention.head_count": 32, "qwen3moe.attention.head_count_kv": 4,
                              "qwen3moe.attention.key_length": 128, "qwen3moe.attention.value_length": 128,
                              "qwen3moe.embedding_length": 2048, "qwen3moe.context_length": 262144}}
OLLAMA_PS = {"models": [{"name": OLLAMA, "model": OLLAMA, "size": 19_873_652_736, "size_vram": 19_873_652_736,
                         "digest": "ad815644918f", "context_length": 8192, "expires_at": "2099-01-01T00:00:00Z"}]}
IN_FLIGHT = 6_144  # (the tokens of its prompt the server's read so far, the chat at a turn)


def in_flight():
    """The chat at a turn: the fake claude's process running on the MLX model, the first found (Linux's /proc)."""
    for pid in sorted(int(p) for p in os.listdir("/proc") if p.isdigit()) if os.path.isdir("/proc") else []:
        try:
            with open(f"/proc/{pid}/cmdline", "rb") as f:
                args = f.read().split(b"\0")
        except OSError:
            continue
        if any(a.endswith(b"fake_claude.py") for a in args) and b"mlx-qwen3-8b" in args:
            return {str(pid): {"prompt_tokens": 11_800, "read": IN_FLIGHT, "sure": True}}
    return {}


class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def answer(self, body):
        said = json.dumps(body).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(said)))
        self.end_headers()
        self.wfile.write(said)

    def do_GET(self):
        if self.path == "/baude/status":
            return self.answer({"model": MLX_REPO, "bytes": MLX_BYTES, "flight": in_flight()})
        if self.path == "/api/ps":
            return self.answer(OLLAMA_PS)
        if self.path == "/api/tags":
            return self.answer({"models": [{"name": OLLAMA, "model": OLLAMA, "size": 18_556_686_336,
                                            "digest": OLLAMA_PS["models"][0]["digest"]}]})
        if self.path == "/api/version":
            return self.answer({"version": "0.13.1"})
        if self.path.startswith("/v1/models"):
            return self.answer({"data": [{"id": MLX_REPO}]})
        self.send_error(404)

    def do_POST(self):
        self.rfile.read(int(self.headers.get("Content-Length") or 0))
        if self.path == "/api/show":
            return self.answer(OLLAMA_SHOW)
        self.send_error(404)


def serve():
    """Both servers on a port of their own, on a thread: the port."""
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
    server = http.server.ThreadingHTTPServer(("127.0.0.1", port), Handler)
    server.daemon_threads = True
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return port


def env(folder, port):
    """A host's environment to ask the stand-ins on port, with Qwen3 8B said to be downloaded (its config, in a Hugging
    Face cache in folder) and the fake claude in place of pi-claude."""
    snap = os.path.join(folder, "hf", "models--" + MLX_REPO.replace("/", "--"), "snapshots", "0")
    os.makedirs(snap, exist_ok=True)
    with open(os.path.join(snap, "config.json"), "w") as f:
        json.dump(QWEN3_8B, f)
    os.makedirs(os.path.join(os.path.dirname(os.path.dirname(snap)), "refs"), exist_ok=True)
    with open(os.path.join(os.path.dirname(os.path.dirname(snap)), "refs", "main"), "w") as f:
        f.write("0")
    fake = os.path.join(os.path.dirname(os.path.abspath(__file__)), "fake_claude.py")
    for name, body in (("pi", f"exec env -u FAKE_CLAUDE_TRANSCRIPTS {sys.executable} {fake} \"$@\""),
                       ("agent", "exit 0"), ("mlx_vlm.server", "exit 0")):
        with open(os.path.join(folder, name), "w") as f:
            f.write(f"#!/bin/sh\n{body}\n")
        os.chmod(os.path.join(folder, name), 0o755)
    return {"BAUDE_MLX_PORT": str(port), "OLLAMA_HOST": f"http://127.0.0.1:{port}",
            "HF_HUB_CACHE": os.path.join(folder, "hf"), "BAUDE_PI_CLAUDE": os.path.join(folder, "pi"),
            "BAUDE_PI": os.path.join(folder, "agent"), "PATH": folder + os.pathsep + os.environ.get("PATH", "")}
