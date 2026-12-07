#!/usr/bin/env python3
"""The Python app's side of a scene (scenes.sh runs it in the sandbox, against the same host process as the Rust
app's): Baude started on a chat, or on a new one, its window drawn to a PNG once it's settled (as tests/screenshots.py's
render_widget draws it), then closed.

    python_shot.py BAUDE_CHECKOUT OUT.png --size WxH [--session ID] [--cwd DIR] [--panel] [--dark]
                   [--theme PACKAGE] [--scroll FRACTION] [--code PATH[:LINE]]
"""
import argparse
import json
import os
import sys
import tempfile

ap = argparse.ArgumentParser()
ap.add_argument("root")
ap.add_argument("out")
ap.add_argument("--size", required=True)
ap.add_argument("--session")
ap.add_argument("--cwd", default=os.path.expanduser("~"))
ap.add_argument("--panel", action="store_true")
ap.add_argument("--dark", action="store_true")
ap.add_argument("--theme")
ap.add_argument("--scroll", type=float)
ap.add_argument("--scene")  # (a chrome scene: tests/rust_shots_chrome.py; the screen grabbed by the harness)
ap.add_argument("--ready")
ap.add_argument("--code")  # (a file opened as code once it's settled: PATH or PATH:LINE)
ap.add_argument("--expand", action="store_true")  # (every toggle, group and summary in the chat opened: the transcript's)
ap.add_argument("--open")  # (a dialog, page or menu over the window: as the Rust app's --open)
args = ap.parse_args()
width, height = map(int, args.size.split("x"))
sys.path.insert(0, args.root)

import widgets  # noqa: E402
from baudelib import themes  # noqa: E402

settings = {"sidebar": True, "collapsed_folders": ["archived"], "zoom": 1.0}
settings["theme"] = themes.install_package(args.theme) if args.theme else None
widgets.save_settings(**settings)
state = {"size": [width, height], "panel": args.panel, "cwd": args.cwd}
if args.session:
    state.update(session_id=args.session, remote=True)
restore = os.path.join(tempfile.mkdtemp(), "restore.json")
with open(restore, "w") as f:
    json.dump({"windows": [state]}, f)
sys.argv = [os.path.join(args.root, "baude.py"), "--cwd", args.cwd, "--restore", restore]

import baude  # noqa: E402
from gi.repository import Adw, GLib, Gtk  # noqa: E402

ticks = {"n": 0}


def open_scene(win, what):
    """What --open names, over the window (dialogs.open_scene in the Rust app)."""
    from baudelib import wording
    what, _, arg = what.partition(":")
    if what == "settings":
        dialog = win.open_settings()
        titles = {"subscriptions": "subscriptions.title", "dependencies": "deps.title", "telemetry": "telemetry.title",
                  "access": "access.title"}
        if arg in titles:
            import widgets as w
            for page in w.walk(dialog):
                if isinstance(page, Adw.PreferencesPage) and page.get_title() == wording.say(titles[arg]):
                    dialog.set_visible_page(page)
                    break
    elif what == "changelog":
        win.activate_action("win.changelog", None)
    elif what == "mesh":
        win.activate_action("win.mesh", None)
    elif what == "feedback":
        win.open_feedback()
    elif what == "capture":
        win.activate_action("win.feedback", None)
        dialog = win.get_visible_dialog()
        if dialog is not None:
            dialog.close()
        win.capture_bar.set_reveal_child(True)
    elif what == "menu":
        import widgets as w
        for b in w.walk(win):
            if isinstance(b, Gtk.MenuButton) and b.get_icon_name() == "open-menu-symbolic":
                b.popup()
                break
    elif what in ("bot-settings", "chat-access"):
        from sessionlist import local_host
        r = local_host()
        s = (r.sessions.get(arg) or {}) if r is not None else {}
        info = {"id": arg, "remote": r, "bot": s.get("bot"), "title": s.get("title")}
        (win.sidebar.ask_bot if what == "bot-settings" else win.sidebar.ask_access)(info)
    elif what == "waiting-for":
        import meshui
        from sessionlist import local_host
        meshui.restart_dialog(local_host(), win, lambda now: None)
    elif what == "quit":
        win.get_application().quit_everything(win)


def shoot():
    ticks["n"] += 1
    if ticks["n"] == 1:
        Adw.StyleManager.get_default().set_color_scheme(
            Adw.ColorScheme.FORCE_DARK if args.dark else Adw.ColorScheme.FORCE_LIGHT)
    wins = [w for w in Gtk.Window.list_toplevels() if isinstance(w, baude.BaudeWindow)]
    if not wins or ticks["n"] < 80:  # (8 s: listed, attached, its transcript read and drawn)
        return True
    win = wins[0]
    if args.expand and ticks["n"] == 80:
        for w in list(widgets.walk(win.chat.transcript)):
            if isinstance(w, Gtk.ToggleButton) and w.has_css_class("tool-toggle"):
                w.set_active(True)
            elif isinstance(w, Gtk.Expander):
                w.set_expanded(True)
            for v in list(getattr(w, "__dict__", {}).values()):
                if isinstance(v, widgets.Disclosure):
                    v.set_expanded(True)
    if args.expand and ticks["n"] < 90:
        return True
    if args.open and ticks["n"] == 80:
        open_scene(win, args.open)
        return True
    if args.open and ticks["n"] < 120:  # (4 s: its host's answers in, drawn)
        return True
    if args.scroll is not None and ticks["n"] in (80, 90):
        adj = win.chat.scroller.get_vadjustment()
        adj.set_value((adj.get_upper() - adj.get_page_size()) * args.scroll)
        return True
    if args.scroll is not None and ticks["n"] < 100:
        return True
    if args.code and ticks["n"] == 80:
        path, _, line = args.code.rpartition(":") if args.code.rpartition(":")[2].isdigit() else (args.code, "", "")
        win.show_code(path, int(line) if line else None)
    if args.code and ticks["n"] < 100:  # (highlighted, its line scrolled to)
        return True
    if args.scene:
        sys.path.insert(0, os.path.join(args.root, "tests"))
        import rust_shots_chrome
        import rust_shots_composer
        if ticks["n"] == 80:
            if args.scene in rust_shots_composer.SCENES:
                rust_shots_composer.python_scene(win, args.scene, args.cwd)
            else:
                rust_shots_chrome.python_scene(win, args.scene)
        if ticks["n"] == 95:
            open(args.ready, "w").close()
        return True
    if os.environ.get("BAUDE_GRAB_SCREEN"):  # (a menu's popover is a surface of its own: the screen grabbed)
        from PIL import ImageGrab
        ImageGrab.grab(bbox=(0, 0, width, height)).save(args.out)
        win.get_application().quit()
        return False
    paintable = Gtk.WidgetPaintable.new(win)
    snap = Gtk.Snapshot()
    paintable.snapshot(snap, win.get_width(), win.get_height())
    win.get_native().get_renderer().render_texture(snap.to_node(), None).save_to_png(args.out)
    win.get_application().quit()
    return False


GLib.timeout_add(100, shoot)
sys.exit(baude.main())
