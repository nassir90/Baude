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

SCENES = {
    "transcript-top": (CARDS, "top", False),
    "transcript-reply": (CARDS, "end", False),
    "transcript-open": (CARDS, "top", True),
    "transcript-more": (MORE, "top", False),
    "transcript-more-end": (MORE, "end", False),
}

TOUR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "rust", "frontend-gtk", "scenes",
                    "transcript_tour.py")


def fixtures(proj, record, write_chat):
    """The two chats, from the tour's turns (and the files its replies link to, in proj)."""
    out = os.path.join(proj, ".transcript-tour.json")
    subprocess.run([sys.executable, TOUR, proj, out], check=True)
    with open(out) as f:
        script = json.load(f)
    os.remove(out)
    for sid, turn, title, ask in ((CARDS, "cards", "Broken settings file", "Fix the broken settings file"),
                                  (MORE, "more", "Release checklist", "What's left on the release checklist?")):
        recs = [record("user", sid, proj, {"role": "user", "content": ask})]
        for n, msg in enumerate(script[turn]):
            if "_record" in msg:  # (a raw record: a compaction, its summary, a Bot's message, a task's end)
                rec = msg["_record"]
                recs.append({"uuid": f"{sid[:8]}-{n:012d}", "sessionId": sid, "cwd": proj, "isSidechain": False,
                             "timestamp": "2026-12-06T10:00:00.000Z", **rec})
            else:
                recs.append(record(msg["type"], sid, proj, msg["message"], **msg.get("_extra", {})))
        write_chat(sid, title, recs)


def python_scene(win, name, pump):
    """Put a Python window in the scene's state (as the GTK scenes' python_shot.py --open, --scroll 0)."""
    from gi.repository import Gtk
    import widgets
    _chat, where, opened = SCENES[name]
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
