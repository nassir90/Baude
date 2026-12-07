"""The Browser page (schema/ui/Browser.panel.json): a Bot's browser watched in the side panel. Each scene is the Rust side
of a Python one in tests/scenes_panels.py (72d, 72f, 72h), or of a Python window built here the same way (the scenes'
lab network, Juniper open, the page's state set as 72f sets it).

What the page is asked (--scene):
  browser-state:JSON   its browser's state, as the Python scenes set it (tabs, prompts): not watched after
  browser-frame:PATH   a picture shown as its page: not watched after
  browser-acting       the Bot at its tools: the glow round the page and its pointer over it
  browser-out          its browser out in a window of its own: the page says so
  browser-live         a real frame waited for before the shot (the Bot's Emission started on the test page)
  browser-go:URL       an address typed in the bar and Enter pressed, once frames come
  browser-click:X,Y    a click on the page at X,Y (its CSS pixels), pressed and let go where it's drawn
  browser-type:TEXT    text typed on the page, key by key
  browser-window       its browser moved out into its own window; the shot is of that window

The live scenes run a real Emission (emission.py, WebKitGTK) that the sandboxed host starts for the Bot's profile, on
TEST_PAGE (a file the scenes write): a button that counts its clicks (\"Clicked 1×\": a page not loaded again
would say 2 after the Python's shot), a field that echoes what's typed.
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


TEST_PAGE = os.path.join(T.TMP, "browser-live.html")
TEST_URL = "file://" + TEST_PAGE
BUTTON = (150, 110)  # (the test page's button, its middle: CSS pixels)
FIELD = (190, 190)  # (its text field)
TYPED = "hello"


def test_page():
    with open(TEST_PAGE, "w", encoding="utf-8") as f:
        f.write("""<!doctype html><meta charset=utf-8><title>Emission test page</title>
<body style="margin:0;font:18px sans-serif;background:#fff;color:#1f2328">
<h1 style="position:absolute;left:40px;top:16px;margin:0;font-size:26px">Emission test page</h1>
<button id=b style="position:absolute;left:40px;top:80px;width:220px;height:60px;font-size:20px"
 onclick="this.n=(this.n||0)+1;this.textContent='Clicked '+this.n+'\u00d7'">Click me</button>
<input id=t style="position:absolute;left:40px;top:170px;width:300px;height:40px;font-size:20px"
 oninput="document.getElementById('echo').textContent='Typed: '+this.value">
<div id=echo style="position:absolute;left:40px;top:230px">Typed:</div>
</body>""")
    return TEST_URL


def live(host):
    """The Bot (Juniper) with its real Emission started by the host (as its tools start it), on the test page."""
    sid = bot(host)
    test_page()
    got = host.request({"op": "emission", "bot": {"id": sid, "name": "Juniper"},
                        "call": {"op": "navigate", "url": TEST_URL}}, timeout=150)
    if (got.get("result") or {}).get("error"):
        raise RuntimeError(f"the Bot's Emission: {got['result']['error']}")
    return sid


def rust_live(*asks):
    return lambda host: {"session": live(host), "scene": ["browser-live", *asks]}


def py_live(steps=False, window=False):
    """The Python window on the sandboxed host, the Bot open, its Browser page streaming the real Emission; steps:
    the test page loaded again, the button clicked and text typed through the page (BrowserPane.ask, as its own
    input sends them); window: moved out into its own window (BrowserWindow), which is what's shot."""
    def build(app):
        import browserpane
        import scenes_panels as P
        from scenelib import opts
        sid = BOTS["Juniper"]
        win = app.window(opts())
        T.wait_for(lambda: P.session_row(win, sid) is not None, "the Bot's row", 30)
        win.sidebar.on_activate(win.sidebar.list, P.session_row(win, sid))
        T.wait_for(lambda: win.session_id == sid, "the Bot open")
        win.show_panel(True, "browser")
        pane = win.panel.browser
        T.wait_for(lambda: pane.picture.get_paintable() is not None, "its first frame", 60)
        if steps:
            def tab():
                return pane.tab()
            pane.ask({"op": "navigate", "url": TEST_URL, "tab": tab()})
            T.pump(1.5)
            for x, y in (BUTTON, FIELD):
                pane.ask({"op": "click", "tab": tab(), "x": x, "y": y, "css": True, "press": 1, "button": "left",
                          "modifiers": []})
                T.pump(1.5)
            pane.ask({"op": "type", "tab": tab(), "text": TYPED, "anywhere": True})
            T.pump(3)
        if window:
            pane.disembody(True)
            T.wait_for(lambda: sid in browserpane.DISEMBODIED, "its own window")
            out = browserpane.DISEMBODIED[sid]
            T.wait_for(lambda: out.pane.picture.get_paintable() is not None, "the window's first frame", 60)
            T.pump(1.5)
            return out
        T.pump(1)
        return win
    return build


def bot(host):
    if "Juniper" not in BOTS:
        sid = host.start("Write the release notes for 2.4", wait=False)
        host.request({"op": "bot", "session": sid, "bot": {"name": "Juniper"}})  # (made a Bot, as frame.py's is)
        BOTS["Juniper"] = sid
    return BOTS["Juniper"]


def wake_bot(host):
    """Fresh Bots whose Emission has never been started: Rowan for Python, Hazel for Rust (P303)."""
    test_page()
    for name in ("Rowan", "Hazel"):
        if name not in BOTS:
            sid = host.start("Check the release page", wait=False)
            host.request({"op": "bot", "session": sid, "bot": {"name": name}})
            BOTS[name] = sid
    return BOTS["Hazel"]


def py_wake(app):
    """Python wakes a stopped Bot's Emission by submitting a URL in the address bar (P303)."""
    import scenes_panels as P
    from scenelib import opts
    sid = BOTS["Rowan"]
    win = app.window(opts())
    T.wait_for(lambda: P.session_row(win, sid) is not None, "the Bot's row", 30)
    win.sidebar.on_activate(win.sidebar.list, P.session_row(win, sid))
    T.wait_for(lambda: win.session_id == sid, "the Bot open")
    win.show_panel(True, "browser")
    pane = win.panel.browser
    T.wait_for(lambda: pane.idle or pane.picture.get_paintable() is not None, "not started or frame", 30)
    if pane.idle:
        pane.address.set_text(TEST_URL)
        pane.submit_address(pane.address)
    T.wait_for(lambda: pane.picture.get_paintable() is not None, "its first frame", 60)
    T.pump(1.5)
    return win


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
    # the Bot's real Emission, streamed: the test page as its host's frames draw it
    Scene("browser-live", "browser", rust_live(), py_build=py_live(), settle=8),
    # the same, after the page was driven through the Browser page: the test page loaded again from the address
    # bar, its button clicked (it says Clicked), its field clicked and typed in (it echoes what's typed)
    Scene("browser-live-input", "browser",
          rust_live("browser-go:" + TEST_URL, "browser-click:%d,%d" % BUTTON, "browser-click:%d,%d" % FIELD,
                    "browser-type:" + TYPED),
          py_build=py_live(steps=True), settle=16),
    # moved out into its own window (P322): Emission's bar over the same page, the window shot
    Scene("browser-window", "browser", rust_live("browser-window"), py_build=py_live(window=True),
          size=(1170, 810), settle=10),
    # a stopped Bot's Emission started when the user submits a URL in the address bar (P303)
    Scene("browser-wake", "browser",
          lambda host: {"session": wake_bot(host), "scene": ["browser-live", "browser-go:" + TEST_URL]},
          py_build=py_wake, settle=14),
]
