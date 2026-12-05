"""mlxserver — the one MLX server on this machine (pi-claude --serve: mlx_vlm.server behind its gate on
models.MLX_PORT), as everything that uses it joins and leaves it: a chat on an MLX model (pi-claude), and a request
from another member of the mesh (mesh.Mesh's infer, for this machine's MLX provider). Each user is a file in
run/users/, named for its process (<pid>, or <pid>-<its own mark> for one of several in a process); the server's
keeper (server.json) stops it IDLE seconds after the last has gone. No GTK."""
import contextlib
import fcntl
import json
import os
import subprocess
import sys
import time
import urllib.request

from baudelib import models as modelslib, paths

START_S = 300  # (the server has this long to come up)


def run_dir(*parts):
    return modelslib.pi_dir("run", *parts)


def base_url():
    """The server's OpenAI-compatible API, through its gate."""
    return f"http://127.0.0.1:{modelslib.MLX_PORT}/v1"


def log_path():
    return modelslib.pi_dir("logs", "server.log")


@contextlib.contextmanager
def run_lock():
    os.makedirs(run_dir("users"), exist_ok=True)
    with open(run_dir("lock"), "w") as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        yield


def pid_alive(pid):
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        pass
    return True


def keeper():
    try:
        with open(run_dir("server.json")) as f:
            return json.load(f).get("pid")
    except (OSError, ValueError):
        return None


def users():
    """How many use the server: users/ files of live processes (the dead ones' cleared)."""
    n = 0
    for name in os.listdir(run_dir("users")):
        pid = name.partition("-")[0]
        if pid.isdigit() and pid_alive(int(pid)):
            n += 1
        else:
            with contextlib.suppress(OSError):
                os.remove(run_dir("users", name))
    return n


def join(user=None, said=None, cancelled=None):
    """Count a user in (user: its mark within this process; None for the process itself), start the server if it
    isn't running (said(text) told so), and wait till it answers. RuntimeError, saying why, if it can't (or once
    cancelled() says whoever it's for has gone)."""
    if not modelslib.mlx_server():
        raise RuntimeError("mlx_vlm.server isn't installed (uv tool install mlx-vlm)")
    with run_lock():
        open(run_dir("users", f"{os.getpid()}-{user}" if user else str(os.getpid())), "w").close()
        pid = keeper()
        if not (pid and pid_alive(pid)):
            pid = subprocess.Popen([sys.executable, os.path.join(modelslib.PI_CLAUDE, "pi-claude"), "--serve"],
                                   start_new_session=True, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                                   stderr=subprocess.DEVNULL).pid
            with open(run_dir("server.json"), "w") as f:
                json.dump({"pid": pid, "port": modelslib.MLX_PORT}, f)
            if said:
                said("starting the MLX server…")
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    t0 = time.time()
    while time.time() - t0 < START_S:
        try:
            opener.open(base_url() + "/models", timeout=2).read()
            return
        except OSError:
            if cancelled and cancelled():
                raise RuntimeError("the request was cancelled while the MLX server started") from None
            if not pid_alive(pid):
                raise RuntimeError(f"the MLX server stopped (see {paths.tilde(log_path())})") from None
            time.sleep(0.25)
    raise RuntimeError(f"the MLX server didn't come up in {START_S // 60} minutes (see {paths.tilde(log_path())})")


def leave(user=None):
    with contextlib.suppress(OSError):
        os.remove(run_dir("users", f"{os.getpid()}-{user}" if user else str(os.getpid())))
