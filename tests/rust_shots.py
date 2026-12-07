#!/usr/bin/env python3
"""Python-vs-Rust pairs: the same scenes drawn by the Python app and by a Rust frontend, against one sandboxed host.

Run headless (tests/rust_shots.sh, inside Xvfb):

    tests/rust_shots.sh --rust rust/target/debug/frontend-gpui --out DIR [--theme PKG.baudetheme ...] [-k NAME]

A host process (baude_headless.py serve) is started in the test sandbox (test_baude's: temp config, data and runtime
dirs, the fake claude, BAUDE_SSH=false; HOME is the caller's temp dir) and both apps reach it on its socket. Chats are
fixture transcripts written where claude keeps them, so each pair shows the same chat. Writes
<scene>-<theme>-<scheme>-python.png and -rust.png, and pairs.html.
"""
import argparse
import html
import json
import os
import shutil
import subprocess
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import test_baude as T  # noqa: E402  (the sandbox: fake claude, temp config dirs)
from test_baude import Adw, baude  # noqa: E402
from baudelib import wire  # noqa: E402
from PIL import ImageGrab  # noqa: E402
import screenshots as S  # noqa: E402
from scenelib import SIDEBAR, sidebar_sessions  # noqa: E402
import rust_shots_chrome as CHROME  # noqa: E402  (the chat chrome's scenes: #597)
import rust_shots_composer as COMPOSER  # noqa: E402  (the composer's scenes: #597)
import rust_shots_transcript as TRANSCRIPT  # noqa: E402  (the transcript's scenes: #597)

SIZE = (1000 + SIDEBAR, 760)
PROJ = os.path.join(T.TMP, "baude-app")


def record(kind, sid, cwd, message, **extra):
    return {"type": kind, "uuid": f"{sid[:8]}-{abs(hash(json.dumps(message))) % 10**12:012d}", "sessionId": sid,
            "cwd": cwd, "isSidechain": False, "timestamp": "2026-12-06T10:00:00.000Z", "message": message, **extra}


def write_chat(sid, title, records):
    folder = os.path.join(os.environ["CLAUDE_CONFIG_DIR"], "projects", "".join(
        c if c.isalnum() else "-" for c in PROJ))
    os.makedirs(folder, exist_ok=True)
    path = os.path.join(folder, f"{sid}.jsonl")
    with open(path, "w") as f:
        for rec in records + [{"type": "custom-title", "customTitle": title, "sessionId": sid}]:
            f.write(json.dumps(rec) + "\n")
    old = time.time() - 120
    os.utime(path, (old, old))


TURN = "aaaaaaaa-0000-4000-8000-000000000001"
LONG = "aaaaaaaa-0000-4000-8000-000000000002"


def fixtures():
    os.makedirs(PROJ, exist_ok=True)
    sidebar_sessions(PROJ)
    u = lambda text: record("user", TURN, PROJ, {"role": "user", "content": text})  # noqa: E731
    a = lambda *content: record("assistant", TURN, PROJ, {"role": "assistant", "model": "fake",  # noqa: E731
                                                            "content": list(content)})
    write_chat(TURN, "List the files", [
        u("list the files"),
        a({"type": "thinking", "thinking": "The user wants a file listing.", "signature": ""},
          {"type": "text", "text": "## Plan\nI'll **list** the files with `ls`:\n```bash\nls -la\n```\n"},
          {"type": "tool_use", "id": "tool1", "name": "Bash", "input": {"command": "ls -la"}}),
        record("user", TURN, PROJ, {"role": "user", "content": [
            {"type": "tool_result", "tool_use_id": "tool1", "is_error": False, "content": "total 8\nbaude.py"}]}),
        a({"type": "text", "text": "Done, one file."}),
    ])
    text = "\n\n".join(f"**Step {i}.** Checked the {w} module and its tests; nothing changed there, so it's left as it "
                       f"was and the next one's looked at." for i, w in enumerate(
                           ["parser", "lexer", "router", "store", "cache", "auth", "billing", "search", "ui", "api",
                            "cli", "jobs", "mail", "export", "import", "sync", "audit", "metrics", "queue", "admin"], 1))
    recs = [record("user", LONG, PROJ, {"role": "user", "content": "Go through every module and check it"})]
    for part in "ABC":
        recs.append(record("assistant", LONG, PROJ, {"role": "assistant", "model": "fake", "content": [
            {"type": "text", "text": text.replace("**Step ", f"**Part {part}, step ")}]}))
    write_chat(LONG, "Check every module", recs)


# scene: (name, chat to open or None for a new one, side panel shown, chrome scene or None)
SCENES = [("chat", TURN, True, None), ("empty", None, False, None), ("long", LONG, False, None)] + [
    (name, {"chat": TURN, "long": LONG, "missing": CHROME.MISSING}[chat], False, name)
    for name, chat in CHROME.SCENES.items()] + [
    (name, {"chat": TURN, "busy": TURN}.get(chat), False, name) for name, chat in COMPOSER.SCENES.items()] + [
    (name, chat, False, name) for name, (chat, _where, _opened) in TRANSCRIPT.SCENES.items()]


def claude_known():
    """The sandboxed host told what its claude says to initialize (its models and commands), as a host is once any
    chat's claude has started there (serversessions.from_claude keeps it in server.json): what the Rust frontends' pickers
    and / list show before the chat's own claude says, where the Python window's own claude has just told it. The fake
    claude's, written before the host starts."""
    import fake_claude
    from baudelib import atomicfile, serverstate
    state = serverstate.state_home()
    assert os.path.realpath(state).startswith(os.path.realpath(T.TMP)), f"not the sandbox's: {state}"
    os.makedirs(state, exist_ok=True)
    path = os.path.join(state, "server.json")
    me = atomicfile.read_json(path, {})
    me["init"] = {"commands": fake_claude.COMMANDS, "models": fake_claude.MODELS}
    atomicfile.write_json(path, me, indent=1)


def python_shot(app, chat, panel, scheme, theme, path, scene=None):
    import themelook
    from baudelib import themes

    def build(app):
        if theme:
            themelook.pick(themes.install_package(theme))
        o = argparse.Namespace(cwd=PROJ, model=None, resume=chat)
        if chat is None:
            win = app.window(o)
        else:  # (a chat listed, viewed: its claude isn't started till it's written in)
            win = baude.BaudeWindow(app.app, o)
            win.set_default_size(*SIZE)
            win.present()
            T.wait_for(lambda: win.session_id == chat, "the chat")
        if theme:
            win.connect("unrealize", lambda *_: themelook.pick(None))
        T.wait_for(lambda: win.sidebar.list.get_row_at_index(3) is not None, "rows")
        if panel:
            win.show_panel(True)
        T.pump(1.5 if theme else 0.8)
        if scene in TRANSCRIPT.SCENES:
            TRANSCRIPT.python_scene(win, scene, T.pump)
        elif scene in COMPOSER.SCENES:
            COMPOSER.python_scene(win, scene, PROJ)
            T.pump(1.5)
        elif scene:
            CHROME.python_scene(win, scene)
            T.pump(1.5)
        return win
    return CHROME.grab_shoot(S, app, build, SIZE, path, scheme) if scene else S.shoot(app, build, SIZE, path, scheme)


def nudge():
    """An event for the Rust window: gpui reads X events when its socket is readable, and those x11rb already read
    while the window was made (MapNotify, Expose) wait until another comes; on an idle Xvfb none does, so it never
    draws. Xvfb's own pointer is moved in and out (this display's, not anyone's mouse)."""
    points = ((SIZE[0] // 2, 8), (SIZE[0] + 200, SIZE[1] + 100))
    if shutil.which("xdotool"):
        for x, y in points:
            subprocess.run(["xdotool", "mousemove", str(x), str(y)], check=False)
        return
    from Xlib import display  # (python-xlib, where there's no xdotool: the core protocol's pointer warp)
    d = display.Display(os.environ["DISPLAY"])
    try:
        for x, y in points:
            d.screen().root.warp_pointer(x, y)
            d.sync()
    finally:
        d.close()


def rust_shot(binary, chat, panel, scheme, theme, path, scene=None):
    args = [binary, "--size", f"{SIZE[0]}x{SIZE[1]}", "--dark" if scheme == Adw.ColorScheme.FORCE_DARK else "--light",
            "--cwd", PROJ]
    if chat:
        args += ["--chat", chat]
    if panel:
        args.append("--panel")
    if theme:
        args += ["--theme", theme]
    ready = path + ".ready"
    env = dict(CHROME.rust_env(scene) if scene else os.environ, BAUDE_READY_FILE=ready)
    out = open(path + ".log", "wb+")  # (what it said, kept beside its shot)
    proc = subprocess.Popen(args, env=env, stdout=out, stderr=subprocess.STDOUT)
    try:
        deadline, nudged = time.time() + 60, 0.0
        while not os.path.exists(ready):
            if time.time() - nudged > 0.5:  # (see nudge)
                nudge()
                nudged = time.time()
            if proc.poll() is not None or time.time() > deadline:
                code = proc.poll()
                proc.kill()
                proc.wait()
                out.seek(0)
                return f"no frame (exit {code}): {out.read().decode(errors='replace')[-2000:]}"
            time.sleep(0.1)
        time.sleep(1.5)  # (transcripts and images in)
        ImageGrab.grab(xdisplay=os.environ["DISPLAY"]).crop((0, 0, *SIZE)).save(path)
        return None
    finally:
        proc.kill()  # (only the one started here)
        proc.wait()
        out.close()
        if os.path.exists(ready):
            os.remove(ready)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--rust", help="the Rust frontend's binary (none: the Python pictures only)")
    ap.add_argument("--theme", action="append", default=[], help="a .baudetheme package, as well as the default look")
    ap.add_argument("-k", default="", help="only the shots whose names have one of these in them (commas between)")
    ap.add_argument("--out", required=True)
    args = ap.parse_args()
    out = os.path.abspath(args.out)
    os.makedirs(out, exist_ok=True)

    claude_known()
    log = open(os.path.join(T.TMP, "host.log"), "wb")
    host = subprocess.Popen([sys.executable, os.path.join(os.path.dirname(T.HERE), "baude_headless.py"), "serve"],
                            stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True)
    try:
        assert wire.wait_for_socket(wire.socket_path(), 30), "the sandboxed host didn't start"
        fixtures()
        COMPOSER.files(PROJ)
        ask_ids = TRANSCRIPT.fixtures(PROJ, record, write_chat, sock=wire.socket_path())
        for name, sid in ask_ids.items():
            SCENES.append((name, sid, False, name))
        app = T.App()
        rows, failed = [], 0
        for theme in [None, *map(os.path.abspath, args.theme)]:
            label = os.path.basename(theme).split("-")[0].lower() if theme else "default"
            for name, chat, panel, scene in SCENES:
                for scheme_name, scheme in (("light", Adw.ColorScheme.FORCE_LIGHT),
                                            ("dark", Adw.ColorScheme.FORCE_DARK)):
                    stem = f"{name}-{label}-{scheme_name}"
                    if not any(k in stem for k in args.k.split(",")):
                        continue
                    why = python_shot(app, chat, panel, scheme, theme, os.path.join(out, stem + "-python.png"), scene)
                    if why:
                        failed += 1
                        print(f"FAIL  python {stem}: {why}")
                    if args.rust:
                        why = rust_shot(os.path.abspath(args.rust), chat, panel, scheme, theme,
                                        os.path.join(out, stem + "-rust.png"), scene)
                        if why:
                            failed += 1
                            print(f"FAIL  rust {stem}: {why}")
                            if os.environ.get("SHOTS_HOST_LOG"):
                                log.flush()
                                print(open(os.path.join(T.TMP, "host.log"), errors="replace").read()[-4000:])
                    rows.append(stem)
                    print(f"done  {stem}", flush=True)
        with open(os.path.join(out, "pairs.html"), "w") as f:
            f.write("<!doctype html><meta charset=utf-8><style>img{width:49%}</style>" + "".join(
                f"<h3>{html.escape(s)}</h3><img src='{s}-python.png'><img src='{s}-rust.png'>" for s in rows))
        print(f"{len(rows)} pairs, {failed} failures -> {out}")
        return 1 if failed else 0
    finally:
        import signal
        try:  # (only the host started here, and what it started: its own process group)
            os.killpg(host.pid, signal.SIGTERM)
            host.wait(10)
        except (ProcessLookupError, subprocess.TimeoutExpired):
            os.killpg(host.pid, signal.SIGKILL)


if __name__ == "__main__":
    sys.exit(main())
