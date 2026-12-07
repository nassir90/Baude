"""The transcript's scenes (BaudeInternal#597) for tests/rust_shots.py: the tour's turns (rust/frontend-gtk/scenes/
transcript_tour.py: thoughts, a run of tool calls, a reply with headings, lists, a table, code, file and pull request
links; a compaction, a Bot's message, a picture, mesh calls, a long table, a task's end, an API error) written as two
chats on disk, each drawn at its top, at its end, and with everything that opens opened. The Rust frontends put
themselves in the scene from BAUDE_SCENE (frontend-gpui's shell/transcript.rs transcript_scene); python_scene is the
Python app's side. Fixture names only.

    name: (the chat it opens, where it's scrolled: "top" or "end", everything opened)
"""
import json
import os
import subprocess
import sys

CARDS = "bbbbbbbb-0000-4000-8000-000000000001"
MORE = "bbbbbbbb-0000-4000-8000-000000000002"
EXTRA = "bbbbbbbb-0000-4000-8000-000000000003"

SCENES = {
    "transcript-top": (CARDS, "top", False),
    "transcript-reply": (CARDS, "end", False),
    "transcript-open": (CARDS, "top", True),
    "transcript-more": (MORE, "top", False),
    "transcript-more-open": (MORE, "top", True),
    "transcript-more-end": (MORE, "end", False),
    "transcript-extra": (EXTRA, "top", True),
    "transcript-extra-end": (EXTRA, "end", False),
    # (a file opened as code beside the chat: Python's 38b-code-view sample, at its claim())
    "transcript-code": (CARDS, "code", False),
}

ASK_FIXTURE = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "rust", "frontend-gtk", "scenes",
                           "transcript_fixture.json")
SEED = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "rust", "frontend-gtk", "scenes", "seed.py")
TOUR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "rust", "frontend-gtk", "scenes",
                    "transcript_tour.py")


def seed_asks(proj, sock):
    """Seed the four live ask chats (permission, question, ask_user, ask_user with pictures) on the sandboxed host
    so GPUI shoots the exact same ask scenes GTK does (B-6, P287-1, P663-1, P664-1, P726-1)."""
    import inbox_fixture
    art = os.path.join(proj, "art")
    inbox_fixture.make(art)
    fixture = json.load(open(ASK_FIXTURE))
    asks_only = {
        "folders": {"proj": os.path.relpath(proj, os.path.expanduser("~"))},
        "chats": [c for c in fixture["chats"] if c["key"].startswith("ask")],
    }
    tmp = os.path.join(proj, ".asks-fixture.json")
    with open(tmp, "w") as f:
        json.dump(asks_only, f)
    try:
        root = os.path.abspath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
        out = subprocess.check_output([sys.executable, SEED, root, sock, tmp], text=True)
        ids = json.loads(out)
    finally:
        if os.path.exists(tmp):
            os.remove(tmp)
    mapping = {
        "transcript-ask": ids["askperm"],
        "transcript-question": ids["askq"],
        "transcript-askuser": ids["askuser"],
        "transcript-askpics": ids["askpics"],
    }
    for name, sid in mapping.items():
        SCENES[name] = (sid, "end", False)
    return mapping


def code_file(proj):
    """The code scene's file in proj (scenes_chat.CODE_SCENE_SOURCE, read out of its scene) and its claim()'s line;
    BAUDE_SCENE_CODE says them to the Rust app."""
    import ast
    here = os.path.dirname(os.path.abspath(__file__))
    tree = ast.parse(open(os.path.join(here, "scenes_chat.py")).read())
    src = next(n.value.value for n in tree.body if isinstance(n, ast.Assign)
               and any(getattr(t, "id", "") == "CODE_SCENE_SOURCE" for t in n.targets))
    path = os.path.join(proj, "svc", "queue.py")
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        f.write(src)
    line = next(i for i, text in enumerate(src.splitlines(), 1) if "def claim" in text)
    os.environ["BAUDE_SCENE_CODE"] = f"{path}:{line}"
    return path, line


def fixtures(proj, record, write_chat, sock=None):
    """The tour chats from the tour's turns (and the files its replies link to, in proj) plus live ask chats."""
    code_file(proj)
    out = os.path.join(proj, ".transcript-tour.json")
    subprocess.run([sys.executable, TOUR, proj, out], check=True)
    with open(out) as f:
        script = json.load(f)
    os.remove(out)
    for sid, turn, title, ask in ((CARDS, "cards", "Broken settings file", "Fix the broken settings file"),
                                  (MORE, "more", "Release checklist", "What's left on the release checklist?"),
                                  (EXTRA, "extra", "Release matrix", "Check the release matrix and artifacts")):
        recs = [record("user", sid, proj, {"role": "user", "content": ask})]
        for n, msg in enumerate(script[turn]):
            if "_record" in msg:  # (a raw record: a compaction, its summary, a Bot's message, a task's end)
                rec = msg["_record"]
                recs.append({"uuid": f"{sid[:8]}-{n:012d}", "sessionId": sid, "cwd": proj, "isSidechain": False,
                             "timestamp": "2026-12-06T10:00:00.000Z", **rec})
            else:
                recs.append(record(msg["type"], sid, proj, msg["message"], **msg.get("_extra", {})))
        write_chat(sid, title, recs)
    if sock:
        return seed_asks(proj, sock)
    return {}


def python_scene(win, name, pump):
    """Put a Python window in the scene's state (as the GTK scenes' python_shot.py --open, --scroll 0)."""
    from gi.repository import Gtk
    import widgets
    _chat, where, opened = SCENES[name]
    if where == "code":
        path, _, line = os.environ["BAUDE_SCENE_CODE"].rpartition(":")
        win.show_code(path, int(line))
        pump(1.5)
        return
    if opened:
        for w in list(widgets.walk(win.chat.transcript)):
            if isinstance(w, Gtk.ToggleButton) and w.has_css_class("tool-toggle"):
                w.set_active(True)
            elif isinstance(w, Gtk.Expander):
                w.set_expanded(True)
            for v in list(getattr(w, "__dict__", {}).values()):
                if isinstance(v, widgets.Disclosure):
                    v.set_expanded(True)
        pump(1.0)
    if where == "top":
        for _ in range(2):
            win.chat.scroller.get_vadjustment().set_value(0)
            pump(0.8)
