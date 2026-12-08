#!/usr/bin/env python3
"""The Python desktop's side of Baude for the Web's screenshots: the same fixture chats (baude-web-fuzz fixtures DIR
writes them) opened in a real BaudeWindow, light and dark, at the size the web walk shoots its desktop width. Then the
web walk's long-chat measure, on the desktop: how long the long chat takes to open, and the frames while a turn of
STEPS steps streams into it.

    tests/screenshots.sh's way, headless in Xvfb:  python3 rust/web/fuzz/desktop_shots.py FIXTURES OUT
"""
import argparse
import json
import os
import shutil
import sys
import time

REPO = os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
sys.path.insert(0, os.path.join(REPO, "tests"))
FIXTURES, OUT = (os.path.abspath(p) for p in sys.argv[1:3])
STEPS = 300  # (as the web walk's rig.rs STEPS)
os.environ.update(FAKE_STEPS=str(STEPS), FAKE_STEP_S="0.01")

import socket  # noqa: E402
socket.gethostname = lambda: "fixture-host"  # (no real machine's name in a picture that may be published)

import test_baude as T  # noqa: E402  (the throwaway env, before the fixture goes in it)

shutil.copytree(os.path.join(FIXTURES, "claude-config", "projects"),
                os.path.join(os.environ["CLAUDE_CONFIG_DIR"], "projects"), dirs_exist_ok=True)
shutil.copytree(os.path.join(FIXTURES, "kept"),
                os.path.join(os.environ["XDG_DATA_HOME"], "baude", "server", "sessions"), dirs_exist_ok=True)

import screenshots as S  # noqa: E402
from scenes_panels import session_row  # noqa: E402
from test_baude import Adw  # noqa: E402

CHATS = {"chat": "0b1c2d3e-0000-4000-8000-000000000001", "long-chat": "0b1c2d3e-0000-4000-8000-000000000004"}


def scene(sid):
    def build(app):
        cwd = os.path.join(FIXTURES, "home", "projects", "shop")
        win = app.window(argparse.Namespace(cwd=cwd, model=None, resume=None))
        T.wait_for(lambda: session_row(win, sid) is not None, "the fixture chat listed", 30)
        win.sidebar.on_activate(win.sidebar.list, session_row(win, sid))
        T.wait_for(lambda: win.session_id == sid, "the chat open", 30)
        T.pump(1.5)
        return win
    return build


def measure(app):
    """The long chat opened (how long till it's drawn), then STEPS sent to it and its frames timed till the turn ends."""
    sid = CHATS["long-chat"]
    win = app.window(argparse.Namespace(cwd=os.path.join(FIXTURES, "home", "projects", "notes"), model=None, resume=None))
    T.wait_for(lambda: session_row(win, sid) is not None, "the long chat listed", 30)
    started = time.monotonic()
    win.sidebar.on_activate(win.sidebar.list, session_row(win, sid))
    T.wait_for(lambda: win.session_id == sid, "the long chat open", 120)
    T.pump(0.1)
    opened = time.monotonic() - started
    frames, last = [], [None]

    def tick(_widget, clock):
        now = clock.get_frame_time() / 1000.0
        if last[0] is not None:
            frames.append(now - last[0])
        last[0] = now
        return True
    win.add_tick_callback(tick)
    started = time.monotonic()
    T.type_and_send(win, "STEPS")
    T.wait_for(lambda: win.busy, "the turn started", 30)
    T.wait_for(lambda: not win.busy, "the turn ended", 300)
    streamed = time.monotonic() - started
    frames.sort()
    pick = lambda q: round(frames[min(len(frames) - 1, int(len(frames) * q))], 1) if frames else None  # noqa: E731
    return {"open_ms": round(opened * 1000), "streamed_steps": STEPS, "turn_ms": round(streamed * 1000),
            "frame_ms_while_streaming": {"frames": len(frames), "median": pick(0.5), "p95": pick(0.95),
                                         "worst": pick(0.999999)}}


def raise_asks():
    """The web walk's Inbox fixtures (rig.rs seed_inbox's main asks), raised on this window's host as its chat's own
    tools raise them: on the host's socket, as the chat."""
    import socket as sock
    path = os.path.join(os.environ["BAUDE_RUNTIME_DIR"], "host.sock")
    chat = "0b1c2d3e-0000-4000-8000-000000000002"
    body = ("The checkout total is off by the delivery fee on orders over \u20ac50.\n\nI can fix it in `cart/total.py` and add a "
            "test for the threshold.\n\n| Order | Shown | Right |\n|---|---|---|\n| \u20ac49 | \u20ac53.50 | \u20ac53.50 |\n"
            "| \u20ac51 | \u20ac55.50 | \u20ac51.00 |\n\nShall I go ahead?")
    asks = [
        {"op": "inbox_raise", "session": chat, "title": "Fix the delivery fee over \u20ac50?", "body": body,
         "buttons": [{"label": "Fix it", "style": "primary"}, {"label": "Not now"}],
         "form": [{"name": "branch", "label": "Branch", "type": "choice", "choices": ["main", "fix/total"],
                   "default": "fix/total"}, {"name": "test", "label": "Add a test", "type": "bool", "default": True}]},
        {"op": "inbox_raise", "session": chat, "title": "Which payment provider?",
         "body": "Stripe charges 1.4% here, the bank's terminal a flat 20c. Most orders are under \u20ac15.",
         "buttons": [{"label": "Stripe"}, {"label": "The bank's"}]},
    ]
    with sock.socket(sock.AF_UNIX) as s:
        s.connect(path)
        f = s.makefile("rw")
        from baudelib import wire
        for n, msg in enumerate([{"op": "hello", "client": "baude", "version": wire.VERSION, "here": True, "as": chat},
                                 *asks], 1):
            f.write(json.dumps({**msg, "req": n}) + "\n")
            f.flush()
            while json.loads(f.readline()).get("req") != n:
                pass


def inbox_scene(app):
    win = app.window(argparse.Namespace(cwd=os.path.join(FIXTURES, "home", "projects", "shop"), model=None, resume=None))
    T.wait_for(lambda: session_row(win, CHATS["chat"]) is not None, "the fixture chats listed", 30)
    raise_asks()
    win.open_inbox()
    T.pump(2)
    return win


def meta_scene(app):
    """Meta's page with what the web walk asks it (metawalk.rs): fake claude calls highlight_chats then move_chats, and
    the desktop's own Meta runs them, its change marked in the left bar, not kept."""
    win = app.window(argparse.Namespace(cwd=os.path.join(FIXTURES, "home", "projects", "shop"), model=None, resume=None))
    T.wait_for(lambda: session_row(win, CHATS["long-chat"]) is not None, "the fixture chats listed", 30)
    win.show_meta()
    meta = win.panel.meta
    for tool, args in (("highlight_chats", {"chats": ["Long chat"]}),
                       ("move_chats", {"chats": ["Long chat"], "group": "Work"})):
        meta.composer.get_buffer().set_text(f"META TOOL {tool} {json.dumps(args)}")
        meta.send.emit("clicked")
        T.wait_for(lambda: any(f"{tool}:" in (m.get("text") or "") for m in meta.messages()), f"Meta's {tool}", 60)
    T.pump(1.5)
    return win


def main():
    os.makedirs(OUT, exist_ok=True)
    app = T.App()
    failed = 0
    for name, sid in CHATS.items():
        for theme, scheme in (("light", Adw.ColorScheme.FORCE_LIGHT), ("dark", Adw.ColorScheme.FORCE_DARK)):
            why = S.shoot(app, scene(sid), (1250, 760), os.path.join(OUT, f"{name}-desktop-{theme}-python.png"), scheme)
            print(f"{'ok  ' if why is None else 'FAIL'}  {name} {theme} {why or ''}")
            failed += why is not None
    for theme, scheme in (("light", Adw.ColorScheme.FORCE_LIGHT), ("dark", Adw.ColorScheme.FORCE_DARK)):
        why = S.shoot(app, inbox_scene, (1250, 760), os.path.join(OUT, f"inbox-desktop-{theme}-python.png"), scheme)
        print(f"{'ok  ' if why is None else 'FAIL'}  inbox {theme} {why or ''}")
    for theme, scheme in (("light", Adw.ColorScheme.FORCE_LIGHT), ("dark", Adw.ColorScheme.FORCE_DARK)):
        why = S.shoot(app, meta_scene, (1250, 760), os.path.join(OUT, f"meta-desktop-{theme}-python.png"), scheme)
        print(f"{'ok  ' if why is None else 'FAIL'}  meta {theme} {why or ''}")
    if "--meta" in sys.argv:
        return 0
    try:
        measured = measure(app)
    except Exception as e:  # noqa: BLE001
        measured = {"error": repr(e)}
    print(json.dumps(measured))
    with open(os.path.join(OUT, "desktop-measured.json"), "w") as f:
        json.dump(measured, f)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
