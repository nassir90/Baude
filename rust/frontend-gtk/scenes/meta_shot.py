#!/usr/bin/env python3
"""Meta's scenes, the Python app's side (python_shot.py's, with Meta's --do's: meta-shell, shell-type:TEXT,
type:TEXT, busy, idle, reply:TEXT, form:NAME, act:GROUP, send:TEXT). The Python app's side of a scene (scenes.sh runs it in the sandbox, against the same host process as the Rust
app's): Baude started on a chat, or on a new one, its window drawn to a PNG once it's settled (as tests/screenshots.py's
render_widget draws it), then closed.

    python_shot.py BAUDE_CHECKOUT OUT.png --size WxH [--session ID] [--cwd DIR] [--panel] [--dark]
                   [--theme PACKAGE] [--scroll FRACTION] [--page inbox|ask:ID|meta|shared|feedback] [--do ACTION]...

--page: a page of the main area shown once the window's up (an ask's tab: ask:<id> on this machine's host). --do: what
a scene does then, in order (see act()): pictures, search:WORDS, history, forward, viewer, viewer-next, show-more,
dismissed-open, inbox-foot, bots-filter, reply, replying, attach, foot, step.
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
ap.add_argument("--page")
ap.add_argument("--do", action="append", default=[])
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
kept = {}  # (a popover a scene opened: kept from being freed)


def walk(w):
    yield w
    child = w.get_first_child()
    while child is not None:
        yield from walk(child)
        child = child.get_next_sibling()


def open_page(win):
    """--page: the main area's page, as its row (or an ask's card) opens it."""
    from sessionlist import network
    page = args.page or ""
    if page == "inbox":
        win.open_inbox()
    elif page.startswith("ask:"):
        here = next(r for r in network().remotes() if getattr(r, "mine", False) or r.state == "alive")
        win.open_ask(here.key, page[4:])
    elif page and hasattr(win, f"show_{page}"):
        if page == "meta":
            win.panel.meta.render()
        getattr(win, f"show_{page}")()
    elif page and hasattr(win, f"open_{page}"):
        getattr(win, f"open_{page}")()
    elif page and hasattr(win, "show_main"):
        win.show_main(page)


def inbox_act(win, what):
    """One of --do's: what an Inbox scene does once its page is up (tests/scenes_inbox.py's)."""
    import inboxview
    pages = [w for w in walk(win) if isinstance(w, inboxview.InboxPage)]
    asks = [w for w in walk(win) if isinstance(w, inboxview.AskPage) and w.get_mapped()]
    page, ask = (pages or [None])[0], (asks or [None])[0]
    name, _, value = what.partition(":")
    if name == "pictures" and page is not None:
        page.view_pictures.set_active(True)
    elif name == "search" and page is not None:
        page.search.set_text(value)
    elif name == "dismissed-open" and page is not None:
        if not page.dismissed_open:
            page.toggle_dismissed()
        adj = page.get_vadjustment()
        adj.set_value(adj.get_upper())
    elif name == "inbox-foot" and page is not None:
        adj = page.get_vadjustment()
        adj.set_value(adj.get_upper())
    elif name == "show-more" and page is not None:
        for card in page.cards.values():
            if hasattr(card.view, "set_opened"):
                card.view.set_opened(True)
    elif name == "bots-filter" and page is not None:
        f = page.bots_filter()
        first = f.items(win)[0][0] if f.items(win) else None
        if first is not None:
            f.pick([first])
        f.popup()
        kept["pop"] = f.get_popover()
    elif name == "foot" and ask is not None:
        adj = ask.scroll.get_vadjustment()
        adj.set_value(adj.get_upper() - adj.get_page_size())
    elif name == "history" and ask is not None:
        ask.view.more.popup()
        kept["pop"] = ask.view.more.get_popover()
    elif name == "forward" and ask is not None:
        ask.view.route.popup()
        kept["pop"] = ask.view.route.get_popover()
    elif name in ("viewer", "viewer-next") and ask is not None:
        pic = next((w for w in walk(ask.view) if getattr(w, "image_actions", None) is not None), None)
        if pic is not None:
            pic.image_actions.view()
    elif name == "step":
        win.lightbox.step(1)
    elif name == "attach" and ask is not None and hasattr(ask, "tray"):
        from chatinput import Attachment
        sys.path.insert(0, os.path.join(args.root, "tests"))
        from scenelib import png_bytes
        ask.tray.add(Attachment("chart.png", "image", "image/png", png_bytes(160, 100, 0x3b82f6ff)))
        ask.writing.input.get_buffer().set_text("Here's the chart from staging, for comparison.")
    elif name in ("reply", "replying"):
        go = next((b for b in walk(win.transcript) if isinstance(b, Gtk.Button) and b.has_css_class("ask-reply")),
                  None)
        if name == "replying" and go is not None:
            go.emit("clicked")
            win.input.get_buffer().set_text("Keep it, but call the branch tokenizer-flat and skip the full benchmark")
        adj = win.scroller.get_vadjustment()
        adj.set_value(adj.get_upper())


def act(win, what):
    """One of --do's for Meta's scenes (tests/scenes_chat.py's 66, tests/scenes_panels.py's 98d-98i)."""
    import baudemeta
    meta = win.panel.meta
    name, _, value = what.partition(":")
    store = baudemeta.meta_store()
    if name == "meta-shell":
        win.shell.open()
    elif name == "shell-type":
        win.shell.open()
        meta.composer.get_buffer().set_text(value)
    elif name == "type":
        meta.composer.get_buffer().set_text(value)
    elif name == "busy":
        if value:
            store["messages"].append({"role": "user", "text": value, "t": __import__("time").time()})
            meta.render()
        meta._busy(True)
    elif name == "reply":
        meta._busy(False)
        store["messages"].append({"role": "meta", "text": value, "t": __import__("time").time()})
        meta.render()
    elif name == "act":
        turn = {"actions": [], "items": []}
        meta.make_group(turn, {"name": value}) if hasattr(meta, "make_group") else None
        store["messages"].append({"role": "meta", "text": f"Made the group {value}.", "actions": list(turn["actions"]),
                                  "t": __import__("time").time()})
        meta.render()
        meta._busy(False)
    elif name == "form":
        item = {"kind": "tool", "id": "t1", "name": "open_form", "input": {"form": value}, "state": "done",
                "shown": [], "actions": []}
        turn = {"items": [item], "shown": [], "actions": [], "at": item}
        meta.open_form(turn, {"form": value})
        meta.form_slot(turn["shown"][-1])
        store["messages"].append({"role": "meta", "text": "Here's the form.", "t": __import__("time").time(),
                                  "items": [item]})
        meta.render()
        meta._busy(False)
    elif name == "select-all":
        meta.text_selection.select_all()
    elif name == "send":
        meta.composer.get_buffer().set_text(value)
        meta.submit()
    else:
        inbox_act(win, what)


def shoot():
    ticks["n"] += 1
    if ticks["n"] == 1:
        Adw.StyleManager.get_default().set_color_scheme(
            Adw.ColorScheme.FORCE_DARK if args.dark else Adw.ColorScheme.FORCE_LIGHT)
    wins = [w for w in Gtk.Window.list_toplevels() if isinstance(w, baude.BaudeWindow)]
    if not wins or ticks["n"] < 80:  # (8 s: listed, attached, its transcript read and drawn)
        return True
    win = wins[0]
    acts = 80 + 10 * len(args.do)
    if args.page and ticks["n"] == 80:
        open_page(win)
        return True
    if args.do and ticks["n"] < acts + 20:  # (each a second after the last, then two to settle)
        if ticks["n"] > 80 and (ticks["n"] - 80) % 10 == 0 and (ticks["n"] - 80) // 10 <= len(args.do):
            act(win, args.do[(ticks["n"] - 80) // 10 - 1])
        return True
    if args.page and ticks["n"] < 100:
        return True
    if args.scroll is not None and ticks["n"] == 80:
        adj = win.chat.scroller.get_vadjustment()
        adj.set_value((adj.get_upper() - adj.get_page_size()) * args.scroll)
        return True
    if args.scroll is not None and ticks["n"] < 95:
        return True
    paintable = Gtk.WidgetPaintable.new(win)
    snap = Gtk.Snapshot()
    paintable.snapshot(snap, win.get_width(), win.get_height())
    win.get_native().get_renderer().render_texture(snap.to_node(), None).save_to_png(args.out)
    win.get_application().quit()
    return False


GLib.timeout_add(100, shoot)
sys.exit(baude.main())
