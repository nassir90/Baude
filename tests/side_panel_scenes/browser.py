"""The Browser page (schema/ui/Browser.panel.json): a Bot's browser watched in the side panel. Each scene is the Rust side
of a Python one in tests/scenes_panels.py (72d, 72f, 72h), or of a Python window built here the same way (the scenes'
lab network, Juniper open, the page's state set as 72f sets it).

What the page is asked (--scene):
  browser-state:JSON   its browser's state, as the Python scenes set it (tabs, prompts): not watched after
  browser-frame:PATH   a picture shown as its page: not watched after
  browser-acting       the Bot at its tools: the glow round the page and its pointer over it
  browser-out          its browser out in a window of its own: the page says so
"""
import json
import os
import sys

from side_panel_shots import Scene

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
import test_baude as T  # noqa: E402

BOTS = {}

TABS = [
    {"tab": "1", "title": "Release notes 2.4 - Docs", "url": "https://docs.example.com/2.4", "selected": True},
    {"tab": "2", "title": "Pull requests", "url": "https://example.com/pulls"},
    {"tab": "3", "title": "Changelog", "url": "https://example.com/changelog", "loading": True}]
ACTING_TABS = [
    {"tab": "1", "title": "Release notes 2.4 - Docs", "url": "https://docs.example.com/2.4", "acting": True},
    {"tab": "2", "title": "Pull requests", "url": "https://example.com/pulls", "selected": True},
    {"tab": "3", "title": "Changelog", "url": "https://example.com/changelog"}]
ONE_TAB = [{"tab": "1", "title": "Release notes 2.4 - Docs", "url": "https://docs.example.com/2.4",
            "selected": True}]
PROMPTS = [
    {"id": "p1", "tab": "1", "kind": "sign_in", "host": "docs.example.com", "realm": "Staff"},
    {"id": "p2", "tab": "1", "kind": "confirm", "message": "Leave this page? What you typed isn't saved."}]


def page_picture():
    """A page as a Bot's browser would show it, a picture both apps show as the frame."""
    path = os.path.join(T.TMP, "browser-page.png")
    if not os.path.exists(path):
        from PIL import Image, ImageDraw
        im = Image.new("RGB", (1000, 1300), "white")
        d = ImageDraw.Draw(im)
        d.rectangle((0, 0, 1000, 90), fill="#24292f")
        d.text((40, 32), "docs.example.com", fill="white")
        d.text((60, 140), "Release notes 2.4", fill="#1f2328")
        d.rectangle((60, 170, 600, 176), fill="#1f2328")
        for i in range(18):
            y = 220 + i * 48
            d.rectangle((60, y, 940 - (i * 37) % 300, y + 14), fill="#d0d7de")
        d.rounded_rectangle((60, 1120, 300, 1180), 8, fill="#1f883d")
        d.text((110, 1142), "Publish notes", fill="white")
        im.save(path)
    return path


def bot(host):
    if "Juniper" not in BOTS:
        sid = host.start("Write the release notes for 2.4", wait=False)
        host.request({"op": "bot", "session": sid, "bot": {"name": "Juniper"}})  # (made a Bot, as frame.py's is)
        BOTS["Juniper"] = sid
    return BOTS["Juniper"]


def chat(host):
    if "chat" not in BOTS:
        BOTS["chat"] = host.start("Plan the Q1 roadmap", wait=False)
    return BOTS["chat"]


def rust(*asks, of=bot):
    return lambda host: {"session": of(host), "scene": list(asks)}


def state(**kw):
    return "browser-state:" + json.dumps(kw)


def py_juniper(app):
    """The scenes' lab network, Juniper (a Bot) open, its Browser page shown (as 72d/72f build it)."""
    import scenes_panels as P
    win = P.network_window(app, None)
    P.lab_bots(win)
    bot_id = P.NET["ids"]["Write the release notes for 2.4"]
    win.sidebar.on_activate(win.sidebar.list, P.session_row(win, bot_id))
    T.wait_for(lambda: win.session_id == bot_id, "Juniper open")
    win.show_panel(True, "browser")
    T.pump(1)
    return win


class Still:
    """A stand-in for the pane's stream: a frame set by hand stays (what a watch would say doesn't put it out)."""
    size = (800, 600)

    def stop(self):
        pass

    def resize(self, size):
        self.size = size

    def say(self, _line):
        pass


def py_page(acting=False, said=None, read_only=False, tabs=ONE_TAB, prompts=None):
    def build(app):
        from gi.repository import Gdk
        win = py_juniper(app)
        pane = win.panel.browser
        pane.stop(keep=True)
        pane.stream = Still()
        texture = Gdk.Texture.new_from_filename(page_picture())
        pane.got_frame(texture, texture.get_width(), texture.get_height(), None, lambda: None)
        pane.set_state({"tabs": tabs, **({"prompts": prompts} if prompts else {})})
        if read_only:
            pane.read_only.set_active(True)
        if said:
            pane.said.set_label(said)
            pane.said.set_visible(True)
        if acting:
            pane.presence.pointer.set_acting(True)
            pane.presence.pointer.play({"seq": 1, "kind": "hover", "x": 240, "y": 180})
            pane.presence.kick()
        T.pump(1.2)
        return win
    return build


def py_state(**kw):
    def build(app):
        win = py_juniper(app)
        win.panel.browser.set_state(kw)
        T.pump(1)
        return win
    return build


def py_out(app):
    import browserpane
    win = py_juniper(app)
    pane = win.panel.browser
    browserpane.DISEMBODIED[pane.sid] = object()
    win.connect("unrealize", lambda *_: browserpane.DISEMBODIED.pop(pane.sid, None))
    pane.show_out()
    T.pump(0.5)
    return win


SCENES = [
    # a Bot's browser not running, nothing to open again: not started for a blank page (#484)
    Scene("browser-not-started", "browser", rust(), python="72d-panel-browser-not-started", settle=6),
    # a chat's (not a Bot's) Browser page: the chats' shared browser, not started either (P666)
    Scene("browser-chat", "browser", rust(of=chat), python="72d-panel-browser-not-started", settle=6),
    # three tabs: Emission's strip under the bar, no lines between them (#532)
    Scene("browser-tabs", "browser", rust(state(tabs=TABS)), python="72f-panel-browser-tabs"),
    # the Bot at its tools in the first tab: it glows inside its edge (#483)
    Scene("browser-agent-tab", "browser", rust(state(tabs=ACTING_TABS)), python="72h-agent-tab"),
    # a page shown, one tab: no strip; the page set into the panel
    Scene("browser-page", "browser", rust("browser-frame:" + page_picture(), state(tabs=ONE_TAB)),
          py_build=py_page()),
    # the Bot at its tools: the glow round the page, its pointer over it
    Scene("browser-acting", "browser",
          rust("browser-frame:" + page_picture(), state(tabs=ONE_TAB), "browser-acting"),
          py_build=py_page(acting=True)),
    # what the page waits on: a sign-in and a confirm, answerable here
    Scene("browser-prompts", "browser",
          rust("browser-frame:" + page_picture(), state(tabs=ONE_TAB, prompts=PROMPTS)),
          py_build=py_page(prompts=PROMPTS)),
    # read-only: the lock on, everything else greyed
    Scene("browser-read-only", "browser",
          rust("browser-frame:" + page_picture(), state(tabs=TABS), "browser-read-only"),
          py_build=py_page(read_only=True, tabs=TABS)),
    # out in a window of its own: the page says so, the bar only its toggle
    Scene("browser-out", "browser", rust("browser-out"), py_build=py_out),
]
