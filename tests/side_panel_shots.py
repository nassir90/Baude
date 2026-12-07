#!/usr/bin/env python3
"""The side panel's pages, Python beside both Rust frontends: each scene drawn by the Python app (its scene in
tests/scenes_*.py), by the gtk-rs frontend and by the GPUI one, under Default and each theme package given, light and
dark, against one sandboxed host.

Run headless (tests/side_panel_shots.sh, inside Xvfb):

    tests/side_panel_shots.sh --out DIR [--gtk BIN] [--gpui BIN] [--theme PKG.baudetheme ...] [-k NAME]

The scenes are tests/side_panel_scenes/*.py's: each module has SCENES, a list of Scene. A Scene names the Python
scene it's the Rust side of (or builds its own Python window), the side panel page the Rust apps open on (--page), and
a rust(host) function that sets up what the Rust apps show through the sandboxed host (Host: start a chat, send it
the fake claude's prompts, wait for its turn to end) and returns the chat's id and what to ask of the page (--scene).

The sandbox is test_baude's: temp config, data and runtime folders, the fake claude, BAUDE_SSH=false; HOME is the
caller's temp folder. Writes <scene>-<theme>-<scheme>-{python,gtk,gpui}.png, a side-by-side <scene>-<theme>-<scheme>.png
of the three, and index.html. Only the processes started here are stopped.
"""
import argparse
import ctypes
import glob
import html
import importlib.util
import os
import queue
import signal
import subprocess
import sys
import threading
import time
from dataclasses import dataclass, field
from typing import Callable, Optional

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)

import test_baude as T  # noqa: E402  (the sandbox: fake claude, temp config dirs)
from test_baude import Adw  # noqa: E402
from baudelib import wire  # noqa: E402
from PIL import Image, ImageDraw, ImageGrab  # noqa: E402
import screenshots as S  # noqa: E402
from scenelib import SCENES as PY_SCENES, SIDEBAR  # noqa: E402

H = 760


@dataclass
class Scene:
    name: str
    page: str
    """The side panel page the Rust apps open on (client_core::side_panel::Page::key)."""
    rust: Callable
    """rust(host) -> {"session": id, "scene": [what the page is asked], "args": [more flags]}"""
    python: Optional[str] = None
    """The Python scene's name in tests/scenes_*.py; or py_build."""
    py_build: Optional[Callable] = None
    """py_build(app) -> window, when no Python scene fits."""
    size: tuple = (1200 + SIDEBAR, H)
    settle: float = 1.5
    """Seconds the Rust apps are given once drawn (transcripts, pictures in)."""
    notes: list = field(default_factory=list)


class Host:
    """The sandboxed host process, as a window reaches it: chats started, prompts sent, turns waited on."""

    def __init__(self):
        self.req = 10
        self.sessions = {}
        self.messages = []
        self.connect()

    def connect(self):
        """Reached (again, if the link went). What the host sends is read as it comes, by a thread of its own, so the
        host never finds this subscriber stopped reading while the apps draw (it drops one that has: a long pass
        stalled on it)."""
        self.ch, _info = wire.connect_local(wire.socket_path(), timeout=30)
        self.ch.keep_alive()  # (a ping every PING_S: the host takes a silent link for gone, mid-wait on a long turn)
        self.inbox = queue.Queue()
        threading.Thread(target=self._read, args=(self.ch, self.inbox), daemon=True, name="host-read").start()
        self.ch.send({"op": "subscribe", "req": 1})

    @staticmethod
    def _read(ch, inbox):
        while (msg := ch.read()) is not None:
            inbox.put(msg)
        inbox.put(None)

    def pump(self, until, timeout=60, what="a message"):
        end = time.time() + timeout
        while time.time() < end:
            try:
                msg = self.inbox.get(timeout=max(0.05, min(1.0, end - time.time())))
            except queue.Empty:
                continue
            if msg is None:  # (dropped while it wasn't read: reached again, what's waited on asked again by the caller)
                self.connect()
                raise RuntimeError("the host closed the connection")
            if msg.get("op") == "sessions" and msg.get("sessions") is not None:
                for s in msg["sessions"]:
                    self.sessions[s["id"]] = s
            self.messages.append(msg)
            del self.messages[:-2000]
            if until(msg):
                return msg
        raise RuntimeError(f"timed out waiting for {what}")

    def request(self, msg, timeout=60):
        self.req += 1
        n = self.req
        self.ch.send({**msg, "req": n})
        reply = self.pump(lambda m: m.get("req") == n, timeout, f"the reply to {msg['op']}")
        if reply.get("op") in ("error", "refused"):
            raise RuntimeError(f"{msg['op']}: {reply}")
        return reply

    def start(self, prompt, cwd=None, title=None, bot=None, mode="default", wait=True):
        """A chat started in cwd (the scenes' project by default) with its first prompt; its turn waited on."""
        cwd = cwd or PROJ
        os.makedirs(cwd, exist_ok=True)
        start = {"op": "start", "cwd": cwd, "prompt": prompt, "attach": True, "answers": True, "mode": mode}
        if title:
            start["title"] = title
        if bot:
            start["bot"] = {"name": bot}
        sid = self.request(start)["session"]["id"]
        if wait:
            self.idle(sid, 1)
        return sid

    def send(self, sid, prompt, wait=True):
        before = (self.sessions.get(sid) or {}).get("prompts", 0)
        self.request({"op": "input", "session": sid,
                      "msg": {"type": "user", "message": {"role": "user", "content": prompt}}})
        if wait:
            self.idle(sid, before + 1)

    def idle(self, sid, prompts, timeout=90):
        def done(_m):
            s = self.sessions.get(sid) or {}
            return s.get("state") in ("idle", "stopped") and s.get("prompts", 0) >= prompts
        self.pump(done, timeout, f"{sid}'s turn to end")

    def seen(self, pred, timeout=30, what="a message"):
        """The first message (heard already, or to come) pred says is it."""
        for m in self.messages:
            if pred(m):
                return m
        return self.pump(pred, timeout, what)


PROJ = os.path.join(T.TMP, "baude-app")


def load_scenes():
    scenes = []
    for path in sorted(glob.glob(os.path.join(HERE, "side_panel_scenes", "*.py"))):
        spec = importlib.util.spec_from_file_location(f"side_panel_scenes_{os.path.basename(path)[:-3]}", path)
        mod = importlib.util.module_from_spec(spec)
        sys.modules[spec.name] = mod
        spec.loader.exec_module(mod)
        scenes += getattr(mod, "SCENES", [])
    return scenes


# ------------------------------------------------------------------------------------------------------ drawing --

def python_shot(app, scene, scheme, theme, path):
    import themelook
    by_name = {sc[0]: sc for sc in PY_SCENES}
    if scene.py_build is not None:
        build, size = scene.py_build, scene.size
    elif scene.python in by_name:
        _n, _d, size, build = by_name[scene.python]
    else:
        return f"no Python scene {scene.python}"
    return S.shoot(app, build, size, path, scheme, before=lambda: themelook.pick(theme))


_xtst = None


def nudge(size):
    """An event for a GPUI window: it reads X events when its socket is readable, and those read while the window was
    made wait until another comes; on an idle Xvfb none does, so it never draws. This display's own pointer is moved
    (XTest), not anyone's mouse."""
    global _xtst
    try:
        if _xtst is None:
            x11, xtst = ctypes.CDLL("libX11.so.6"), ctypes.CDLL("libXtst.so.6")
            x11.XOpenDisplay.restype = ctypes.c_void_p
            display = x11.XOpenDisplay(os.environ["DISPLAY"].encode())
            _xtst = (x11, xtst, ctypes.c_void_p(display))
        x11, xtst, display = _xtst
        for x, y in ((size[0] // 2, 8), (size[0] + 200, size[1] + 100)):
            xtst.XTestFakeMotionEvent(display, -1, x, y, 0)
            x11.XFlush(display)
    except OSError:
        subprocess.run(["xdotool", "mousemove", str(size[0] // 2), "8"], check=False)


def rust_args(binary_kind, scene, setup, scheme, theme_pkg):
    w, h = scene.size
    args = ["--size", f"{w}x{h}", "--cwd", PROJ, "--page", scene.page]
    dark = scheme == Adw.ColorScheme.FORCE_DARK
    if binary_kind == "gtk":
        if setup.get("session"):
            args += ["--session", setup["session"]]
        if dark:
            args.append("--dark")
    else:
        if setup.get("session"):
            args += ["--chat", setup["session"]]
        args.append("--dark" if dark else "--light")
    for s in setup.get("scene", []):
        args += ["--scene", s]
    if theme_pkg:
        args += ["--theme", theme_pkg]
    return args + list(setup.get("args", []))


def gtk_shot(binary, scene, setup, scheme, theme_pkg, path):
    args = [binary, "--snapshot", path] + rust_args("gtk", scene, setup, scheme, theme_pkg)
    try:
        out = subprocess.run(args, capture_output=True, timeout=120, env=dict(os.environ, GSK_RENDERER="gl"))
    # (gl, not ngl: ngl draws a stale first frame where software GL is broken, as on some Linux hosts)
    except subprocess.TimeoutExpired:
        return "timed out"
    if not os.path.exists(path):
        return f"no picture (exit {out.returncode}): {(out.stdout + out.stderr).decode(errors='replace')[-2000:]}"
    return None


def gpui_shot(binary, scene, setup, scheme, theme_pkg, path):
    ready = path + ".ready"
    proc = subprocess.Popen([binary] + rust_args("gpui", scene, setup, scheme, theme_pkg),
                            env=dict(os.environ, BAUDE_READY_FILE=ready), stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT)
    try:
        deadline, nudged = time.time() + 90, 0.0
        while not os.path.exists(ready):
            if time.time() - nudged > 0.5:
                nudge(scene.size)
                nudged = time.time()
            if proc.poll() is not None or time.time() > deadline:
                code = proc.poll()
                proc.kill()
                return f"no frame (exit {code}): {proc.stdout.read().decode(errors='replace')[-2000:]}"
            time.sleep(0.1)
        end = time.time() + scene.settle
        while time.time() < end:  # (each nudge a frame: what came in meanwhile drawn)
            nudge(scene.size)
            time.sleep(0.25)
        ImageGrab.grab(xdisplay=os.environ["DISPLAY"]).crop((0, 0, *scene.size)).save(path)
        return None
    finally:
        proc.kill()  # (only the one started here)
        proc.wait()
        if os.path.exists(ready):
            os.remove(ready)


def side_by_side(paths, labels, out, title):
    ims = [Image.open(p).convert("RGB") if p and os.path.exists(p) else None for p in paths]
    w = max((im.width for im in ims if im), default=400)
    h = max((im.height for im in ims if im), default=300)
    sheet = Image.new("RGB", (len(ims) * w + (len(ims) + 1) * 12, h + 60), "#2b2b2b")
    draw = ImageDraw.Draw(sheet)
    draw.text((12, 8), title, fill="white")
    for i, (im, label) in enumerate(zip(ims, labels)):
        x = 12 + i * (w + 12)
        draw.text((x, 30), label, fill="white")
        if im:
            sheet.paste(im, (x, 48))
        else:
            draw.rectangle((x, 48, x + w, 48 + h), fill="#804040")
    sheet.save(out)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--gtk", help="the gtk-rs frontend's binary")
    ap.add_argument("--gpui", help="the GPUI frontend's binary")
    ap.add_argument("--theme", action="append", default=[], help="a .baudetheme package, as well as Default")
    ap.add_argument("--scheme", choices=("light", "dark"), help="only this one")
    ap.add_argument("--no-python", action="store_true", help="the Rust pictures only")
    ap.add_argument("-k", default="")
    ap.add_argument("--out", required=True)
    args = ap.parse_args()
    out = os.path.abspath(args.out)
    os.makedirs(out, exist_ok=True)
    scenes = [s for s in load_scenes() if args.k in s.name]
    if not scenes:
        print("no scenes")
        return 1

    log = open(os.path.join(T.TMP, "host.log"), "wb")
    host_proc = subprocess.Popen([sys.executable, os.path.join(os.path.dirname(HERE), "baude_headless.py"), "serve"],
                                 stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True,
                                 # (its chats kept as claude keeps them: what the Rust apps read when they open one)
                                 env=dict(os.environ, FAKE_CLAUDE_TRANSCRIPTS="1"))
    try:
        assert wire.wait_for_socket(wire.socket_path(), 30), "the sandboxed host didn't start"
        os.makedirs(PROJ, exist_ok=True)
        host = Host()
        app = None if args.no_python else T.App()
        if app is not None:
            from theme_sheet import still
            still()
        themes = [(None, None, "default")]
        if args.theme:
            from baudelib import themes as theme_store
            for pkg in map(os.path.abspath, args.theme):
                name = theme_store.install_package(pkg)
                themes.append((name, pkg, os.path.basename(pkg).split("-")[0].split(".")[0].lower()))
        rows, failed = [], 0
        for scene in scenes:
            try:
                host.connect()  # (not read while the last scene was drawn: maybe dropped)
                setup = scene.rust(host) or {}
            except Exception as e:  # noqa: BLE001 (said, and the next one drawn)
                print(f"FAIL  setup {scene.name}: {e!r}")
                failed += 1
                setup = None
            for theme, pkg, label in themes:
                for scheme_name, scheme in (("light", Adw.ColorScheme.FORCE_LIGHT),
                                            ("dark", Adw.ColorScheme.FORCE_DARK)):
                    if args.scheme not in (None, scheme_name):
                        continue
                    stem = os.path.join(out, f"{scene.name}-{label}-{scheme_name}")
                    shots = []
                    if app is not None:
                        why = python_shot(app, scene, scheme, theme, stem + "-python.png")
                        if why:
                            failed += 1
                            print(f"FAIL  python {scene.name} {label} {scheme_name}: {why}")
                        shots.append((stem + "-python.png", "Python"))
                    for kind, binary, fn in (("gtk", args.gtk, gtk_shot), ("gpui", args.gpui, gpui_shot)):
                        if not binary or setup is None:
                            continue
                        path = f"{stem}-{kind}.png"
                        if os.path.exists(path):
                            os.remove(path)
                        why = fn(os.path.abspath(binary), scene, setup, scheme, pkg, path)
                        if why:
                            failed += 1
                            print(f"FAIL  {kind} {scene.name} {label} {scheme_name}: {why}")
                        shots.append((path, {"gtk": "gtk-rs", "gpui": "GPUI"}[kind]))
                    side_by_side([p for p, _ in shots], [n for _, n in shots], stem + ".png",
                                 f"{scene.name} · {label} · {scheme_name}")
                    rows.append(os.path.basename(stem))
                    print(f"done  {os.path.basename(stem)}", flush=True)
        with open(os.path.join(out, "index.html"), "w") as f:
            f.write("<!doctype html><meta charset=utf-8><style>img{max-width:100%}</style>" + "".join(
                f"<h3>{html.escape(s)}</h3><img src='{s}.png'>" for s in rows))
        print(f"{len(rows)} shots, {failed} failures -> {out}/index.html")
        return 1 if failed else 0
    finally:
        try:  # (only the host started here, and what it started: its own process group)
            os.killpg(host_proc.pid, signal.SIGTERM)
            host_proc.wait(10)
        except (ProcessLookupError, subprocess.TimeoutExpired):
            os.killpg(host_proc.pid, signal.SIGKILL)


if __name__ == "__main__":
    sys.exit(main())
