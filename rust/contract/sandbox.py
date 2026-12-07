"""A daemon in a sandbox of its own: a temp HOME and XDG folders, a short runtime folder under /tmp, no ssh, no menu
bar, PATH holding only the system's folders and fakes/ (claude, codex, kubectl, helm, docker, gh: the repo's tests'
stand-ins), so nothing of the machine's own state is read, written or connected to. Used by record.py and run.py.

A daemon command is any argv; it's started with --state, --socket, --name and --group appended after the literal
word {serve} if it has one, else after the whole command (baude_headless.py serve takes them so)."""
import http.server
import json
import os
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(os.path.dirname(HERE))
TESTS = os.path.join(ROOT, "tests")
PYTHON_DAEMON = [sys.executable, os.path.join(ROOT, "baude_headless.py"), "serve", "--no-menu-bar",
                 "--exit-after-hours", "0"]
FAKES = {"claude": "fake_claude.py", "kubectl": "fake_kubectl.py", "helm": "fake_kubectl.py",
         "docker": "fake_docker.py", "gh": "fake_gh.py"}
PING_EVERY = 4
SYSTEM_PATH = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin", "/usr/sbin", "/sbin"]


def machine_names():
    """What names this machine and its user in what a daemon says (its Bonjour name, its computer name, the user's
    home and login): never written into a case, which is public. {placeholder: value}."""
    out = {}
    if sys.platform == "darwin":
        for label, what in (("$bonjour", "LocalHostName"), ("$computer", "ComputerName")):
            try:
                v = subprocess.run(["scutil", "--get", what], capture_output=True, text=True, timeout=5).stdout.strip()
            except (OSError, subprocess.TimeoutExpired):
                v = ""
            if v:
                out[label] = v
    import pwd
    me = pwd.getpwuid(os.getuid())
    out["$userhome"] = me.pw_dir
    out["$user"] = me.pw_name
    return out


REAL_CLIS = ("claude", "codex", "agy", "antigravity", "gemini", "ollama")


def _system_path(root):
    """The system's folders, each holding a real agent CLI (never run here) swapped for a folder of root/ of
    symlinks to all its other files, so the rest of it (/usr/bin's git, python3, sh…) is still found."""
    path = []
    for i, d in enumerate(SYSTEM_PATH):
        if not os.path.isdir(d):
            continue
        if not any(os.path.lexists(os.path.join(d, c)) for c in REAL_CLIS):
            path.append(d)
            continue
        kept = os.path.join(root, "sys", str(i))
        if not os.path.isdir(kept):
            os.makedirs(kept)
            for name in os.listdir(d):
                if name not in REAL_CLIS:
                    os.symlink(os.path.join(d, name), os.path.join(kept, name))
        path.append(kept)
    return path


class Sandbox:
    """A folder for one run: home/, xdg/{config,data,state,cache}, bin/ (the fakes), and a runtime folder under /tmp
    short enough for a socket's path. Removed by close()."""

    def __init__(self, label="c"):
        self.root = tempfile.mkdtemp(prefix=f"baude-contract-{label}-")
        self.run = tempfile.mkdtemp(prefix=f"bc{label}", dir="/tmp")
        self.home = os.path.join(self.root, "home")
        self.bin = os.path.join(self.root, "bin")
        self.xdg = {k: os.path.join(self.root, "xdg", k) for k in ("config", "data", "state", "cache")}
        for d in (self.home, self.bin, *self.xdg.values()):
            os.makedirs(d)
        for name, script in FAKES.items():
            path = os.path.join(self.bin, name)
            with open(path, "w") as f:
                f.write(f"#!/bin/sh\nexec {sys.executable} {os.path.join(TESTS, script)} \"$@\"\n")
            os.chmod(path, 0o755)
        self.logs = os.path.join(self.root, "logs")
        self.tmp = os.path.join(self.root, "tmp")  # (TMPDIR: the fake claude's sign-in mark, agent runs' folders)
        os.makedirs(self.logs)
        os.makedirs(self.tmp)
        self.procs = []
        self.checkout = None  # (setup_checkout's clone, if the case has one)
        self.ollama = None  # (setup_ollama's fake server)

    def env(self, **extra):
        e = {k: v for k, v in os.environ.items() if k in ("LANG", "LC_ALL", "TERM", "USER", "LOGNAME", "SHELL")}
        e.update(HOME=self.home, XDG_CONFIG_HOME=self.xdg["config"], XDG_DATA_HOME=self.xdg["data"],
                 XDG_STATE_HOME=self.xdg["state"], XDG_CACHE_HOME=self.xdg["cache"], XDG_RUNTIME_DIR=self.run,
                 BAUDE_RUNTIME_DIR=self.run, BAUDE_SSH="false", BAUDE_MENU_BAR="0",
                 BAUDE_BINS=os.path.join(self.root, "bins"), BAUDE_LAUNCHERS=os.path.join(self.root, "launchers"),
                 BAUDE_CLAUDE=os.path.join(self.bin, "claude"), BAUDE_KUBECTL=os.path.join(self.bin, "kubectl"),
                 BAUDE_HELM=os.path.join(self.bin, "helm"), BAUDE_DOCKER=os.path.join(self.bin, "docker"),
                 BAUDE_UPDATE="0", BAUDE_AUTOFIX_EVERY="0",
                 # (the agent CLIs with no fake here: never found, though the Python daemon widens PATH with
                 # /opt/homebrew/bin and the like, and looks for agy in its app's folder)
                 BAUDE_HIDE_DEPS="codex,antigravity",
                 FAKE_CLAUDE_LOG=os.path.join(self.logs, "claude.log"),
                 FAKE_KUBECTL_LOG=os.path.join(self.logs, "kubectl.log"),
                 FAKE_DOCKER_LOG=os.path.join(self.logs, "docker.log"),
                 FAKE_GH_STATE=os.path.join(self.root, "gh.json"),
                 GIT_CONFIG_GLOBAL=os.path.join(self.home, ".gitconfig"), GIT_CONFIG_NOSYSTEM="1",
                 CLAUDE_CONFIG_DIR=os.path.join(self.home, ".claude"), FAKE_CLAUDE_TRANSCRIPTS="1",
                 PYTHONDONTWRITEBYTECODE="1", TMPDIR=self.tmp,
                 OLLAMA_HOST=getattr(self, "ollama_host", None) or "127.0.0.1:9",
                 PATH=":".join([self.bin, *_system_path(self.root)]))
        if self.checkout:  # (the daemon's checkout a clone in the sandbox: the Rust daemon's, as its update looks at it)
            e["BAUDE_CHECKOUT"] = self.checkout
        e.update(extra)
        return e

    def start(self, command, name="alpha", **extra):
        """The daemon, its state in data/<name>, its socket run/<name>.sock: (proc, socket path), once it listens."""
        state = os.path.join(self.xdg["data"], "baude", name)
        sock = os.path.join(self.run, f"{name[:8]}.sock")
        args = ["--state", state, "--socket", sock, "--name", name, "--group", name]
        if "{serve}" in command:
            i = command.index("{serve}")
            argv = command[:i] + args + command[i + 1:]
        else:
            argv = list(command) + args
        if self.checkout:  # (the Python daemon run from the clone: its update looks at its own checkout)
            argv = [os.path.join(self.checkout, os.path.relpath(a, ROOT)) if a.startswith(ROOT + os.sep) else a
                    for a in argv]
        log = open(os.path.join(self.logs, f"daemon-{name}.log"), "ab")
        proc = subprocess.Popen(argv, cwd=self.home, env=self.env(**extra), stdin=subprocess.DEVNULL, stdout=log,
                                stderr=subprocess.STDOUT, start_new_session=True)
        self.procs.append(proc)
        deadline = time.time() + 30
        while time.time() < deadline:
            if proc.poll() is not None:
                raise RuntimeError(f"the daemon exited ({proc.returncode}): see {log.name}")
            try:
                s = socket.socket(socket.AF_UNIX)
                s.connect(sock)
                s.close()
                return proc, sock
            except OSError:
                time.sleep(0.1)
        raise RuntimeError(f"the daemon didn't listen on {sock} in 30 s: see {log.name}")

    def stop(self, proc):
        """proc and what it started (its own process group only: started_new_session), nothing else."""
        if proc.poll() is None:
            try:
                os.killpg(proc.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
            try:
                proc.wait(10)
            except subprocess.TimeoutExpired:
                os.killpg(proc.pid, signal.SIGKILL)
                proc.wait(5)
        try:  # (its children it left behind in its group)
            os.killpg(proc.pid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            pass

    def close(self, keep=False):
        for p in self.procs:
            self.stop(p)
        if self.ollama is not None:
            self.ollama.shutdown()
        if not keep:
            shutil.rmtree(self.root, ignore_errors=True)
            shutil.rmtree(self.run, ignore_errors=True)


class Client:
    """One connection: lines out, lines in, each kept with when it came."""

    def __init__(self, path):
        self.sock = socket.socket(socket.AF_UNIX)
        self.sock.connect(path)
        self.sock.settimeout(0.2)
        self.buf = b""
        self.inbox = []
        self.said = time.time()

    def send(self, msg):
        self.sock.sendall((json.dumps(msg) + "\n").encode())
        self.said = time.time()

    def pump(self, wait=0.2):
        """What's come in wait seconds: appended to inbox, and returned. A ping sent if nothing's been said for
        PING_EVERY seconds, as every client does (the daemon takes one silent for SILENT_S for gone)."""
        if time.time() - self.said > PING_EVERY:
            try:
                self.send({"op": "ping"})
            except OSError:
                pass
        got, end = [], time.time() + wait
        while True:
            try:
                chunk = self.sock.recv(1 << 16)
                if not chunk:
                    break
                self.buf += chunk
            except socket.timeout:
                pass
            while b"\n" in self.buf:
                line, self.buf = self.buf.split(b"\n", 1)
                if line.strip():
                    got.append(json.loads(line))
            if time.time() >= end:
                break
        self.inbox.extend(got)
        return got

    def close(self):
        try:
            self.sock.close()
        except OSError:
            pass


def _git(cwd, *args):
    subprocess.run(["git", "-C", cwd, *args], check=True, capture_output=True,
                   env={"PATH": "/usr/bin:/bin", "HOME": cwd, "GIT_CONFIG_NOSYSTEM": "1",
                        "GIT_AUTHOR_NAME": "Fixture", "GIT_AUTHOR_EMAIL": "fixture@example.com",
                        "GIT_COMMITTER_NAME": "Fixture", "GIT_COMMITTER_EMAIL": "fixture@example.com",
                        "GIT_AUTHOR_DATE": "2026-01-01T00:00:00Z", "GIT_COMMITTER_DATE": "2026-01-01T00:00:00Z"})


def setup_proj(sb):
    """home/proj: a git repository with two commits (fixed authors and dates, so the same hashes every run)."""
    proj = os.path.join(sb.home, "proj")
    os.makedirs(os.path.join(proj, "src"))
    with open(os.path.join(proj, "README.md"), "w") as f:
        f.write("# Fixture\n\nA project for the contract's cases.\n")
    with open(os.path.join(proj, "src", "main.py"), "w") as f:
        f.write("print('hello')\n")
    _git(proj, "init", "-q", "-b", "main")
    _git(proj, "add", "-A")
    _git(proj, "commit", "-q", "-m", "First")
    with open(os.path.join(proj, "src", "main.py"), "a") as f:
        f.write("print('again')\n")
    _git(proj, "commit", "-q", "-am", "Second")
    with open(os.path.join(proj, "notes.txt"), "w") as f:
        f.write("uncommitted\n")


def setup_kube(sb):
    """A kubeconfig naming tests/fake_kubectl.py's k3d-dev, as the Kubernetes tests have it."""
    sys.path.insert(0, TESTS)
    import kube_fixture
    path = os.path.join(sb.home, ".kube", "config")
    os.makedirs(os.path.dirname(path), exist_ok=True)
    kube_fixture.make_kubeconfig(path)


def setup_gh(sb):
    with open(os.path.join(sb.root, "gh.json"), "w") as f:
        json.dump({"viewer": "fixture", "issues": [], "prs": [], "calls": []}, f)


GIT_ENV = {"PATH": "/usr/bin:/bin", "GIT_CONFIG_NOSYSTEM": "1", "GIT_AUTHOR_NAME": "Fixture",
           "GIT_AUTHOR_EMAIL": "fixture@example.com", "GIT_COMMITTER_NAME": "Fixture",
           "GIT_COMMITTER_EMAIL": "fixture@example.com", "GIT_AUTHOR_DATE": "2026-01-01T00:00:00Z",
           "GIT_COMMITTER_DATE": "2026-01-01T00:00:00Z"}


def setup_checkout(sb):
    """checkout/: a clone of this checkout's HEAD, the daemon's own for the case (update fetches and fast-forwards
    it, never the real one), its origin origin.git, a bare repository in the sandbox at the same commit."""
    origin, sb.checkout = os.path.join(sb.root, "origin.git"), os.path.join(sb.root, "checkout")
    env = {**GIT_ENV, "HOME": sb.home}
    run = lambda *a: subprocess.run(["git", *a], check=True, capture_output=True, env=env)  # noqa: E731
    run("clone", "-q", "--bare", "--no-local", "--single-branch", ROOT, origin)
    # (its branch main, at this checkout's HEAD, whether that's a branch or detached)
    head = subprocess.run(["git", "-C", ROOT, "rev-parse", "HEAD"], check=True, capture_output=True, text=True,
                          env=env).stdout.strip()
    run("-C", origin, "update-ref", "refs/heads/main", head)
    run("-C", origin, "symbolic-ref", "HEAD", "refs/heads/main")
    run("clone", "-q", "-b", "main", origin, sb.checkout)


def _checkout_git(sb, *args):
    subprocess.run(["git", "-C", sb.checkout, *args], check=True, capture_output=True, env={**GIT_ENV, "HOME": sb.home})


def fixture_checkout_ahead(sb):
    """A newer commit on origin (from a second clone), and a tracked file changed in the checkout."""
    other = os.path.join(sb.root, "other")
    _checkout_git(sb, "clone", "-q", os.path.join(sb.root, "origin.git"), other)
    with open(os.path.join(other, "README.md"), "a") as f:
        f.write("\nA newer commit.\n")
    for a in (("commit", "-qam", "Newer"), ("push", "-q", "origin", "HEAD:main")):
        subprocess.run(["git", "-C", other, *a], check=True, capture_output=True, env={**GIT_ENV, "HOME": sb.home})
    with open(os.path.join(sb.checkout, "README.md"), "a") as f:
        f.write("\nChanged here.\n")


def fixture_plain_folder(sb):
    """home/plain: a folder that isn't a git repository, with a doc in it."""
    os.makedirs(os.path.join(sb.home, "plain", "docs"), exist_ok=True)
    with open(os.path.join(sb.home, "plain", "docs", "a.md"), "w") as f:
        f.write("# A\n")


class _Ollama(http.server.BaseHTTPRequestHandler):
    """A stand-in for Ollama's server: one model, fixture:1b; what it's asked kept in the sandbox's logs."""
    MODEL = {"name": "fixture:1b", "model": "fixture:1b", "size": 1000000, "digest": "0" * 64,
             "details": {"family": "fixture", "parameter_size": "1B", "quantization_level": "Q4_0"}}

    def _json(self, body, status=200):
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        if self.path == "/api/version":
            return self._json({"version": "0.0.0-fixture"})
        if self.path == "/api/tags":
            return self._json({"models": [self.MODEL]})
        if self.path == "/api/ps":
            return self._json({"models": []})
        if self.path == "/v1/models":  # (its OpenAI-compatible API: what infer asks of it)
            return self._json({"object": "list", "data": [{"id": "fixture:1b", "object": "model", "owned_by": "x"}]})
        return self._json({"error": "not found"}, 404)

    def do_POST(self):
        size = int(self.headers.get("Content-Length") or 0)
        body = json.loads(self.rfile.read(size) or b"{}")
        if self.path == "/api/show":
            return self._json({"details": self.MODEL["details"], "capabilities": ["completion"],
                               "model_info": {"fixture.context_length": 4096}})
        if self.path == "/v1/chat/completions":
            return self._json({"id": "chatcmpl-fixture", "object": "chat.completion", "model": body.get("model"),
                               "choices": [{"index": 0, "finish_reason": "stop",
                                            "message": {"role": "assistant", "content": "OK"}}]})
        if self.path in ("/api/generate", "/api/chat"):
            return self._json({"model": body.get("model"), "response": "OK", "done": True})
        return self._json({"error": "not found"}, 404)

    def log_message(self, *a):
        pass


def setup_ollama(sb):
    """A fake Ollama on a free port of 127.0.0.1, in a thread of the runner's: OLLAMA_HOST says where."""
    import threading
    sb.ollama = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _Ollama)
    threading.Thread(target=sb.ollama.serve_forever, daemon=True).start()
    sb.ollama_host = f"127.0.0.1:{sb.ollama.server_address[1]}"


SETUPS = {"proj": setup_proj, "kube": setup_kube, "gh": setup_gh, "checkout": setup_checkout, "ollama": setup_ollama}
# What a case does to its sandbox between steps ({"op": "_fixture", "name": ...}), as a user would.
FIXTURES = {"checkout_ahead": fixture_checkout_ahead, "plain_folder": fixture_plain_folder}
