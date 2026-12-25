"""Emission's own window used by hand (hand.m) on a Mac: python3 emission.py EMISSION HAND.DYLIB OUT CASE…
On Linux (emission_x11.py): xvfb-run -a dbus-run-session -- python3 emission.py EMISSION - OUT CASE…
Cases: keys (⌘C, ⌘X, ⌘V, ⌘A and ⌘Z typed in a page: Ctrl on Linux), tabs (⌘Z in one of two), aim (what's typed goes where
the focus is, not the pointer), shifted, dead (Linux), shut (⌘W with two tabs), signins (Copy Sign-ins to a Bot… whose browser isn't running), said
(a download's banner), over (a menu, then a dialog, over the page). Everything's in a home of its own; a local page;
nothing's opened."""
import contextlib
import hashlib
import http.server
import json
import os
from pathlib import Path
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import uuid

PAGE = b"""<!doctype html><title>Workshop</title><body style="margin:0;font:16px sans-serif;background:#dff0e0">
<textarea id=a style="position:absolute;left:20px;top:20px;width:300px;height:60px">North wind</textarea>
<textarea id=b style="position:absolute;left:20px;top:110px;width:300px;height:60px"></textarea>
<p style="position:absolute;left:20px;top:200px">Plain words</p>
<a id=again href="/" target=_blank style="position:absolute;left:20px;top:300px">Again</a>
<a id=file href="/notes.zip" download style="position:absolute;left:20px;top:260px">A file</a>
<script>window.heard=[];addEventListener('keydown',e=>{heard.push((e.metaKey?'cmd+':'')+e.key);if(e.key==window.kept)e.preventDefault()});for(const k of ['copy','cut','paste'])addEventListener(k,e=>heard.push(k))</script>"""


class Site(http.server.BaseHTTPRequestHandler):
    opened = []

    def do_GET(self):
        self.opened.append(self.path)
        file = self.path == "/notes.zip"
        self.send_response(200)
        self.send_header("Content-Type", "application/zip" if file else "text/html")
        if not file:
            self.send_header("Set-Cookie", "signedin=yes; Max-Age=86400; Path=/")
        self.end_headers()
        self.wfile.write(b"PK\x05\x06" + bytes(18) if file else PAGE)

    def log_message(self, *args):
        pass


# (as profiles.rs names a Bot's profile)
PROFILES = uuid.UUID(int=0x6b1f0d3e_3c4e_4f51_9b0e_7a1e5e6d2c11)

STORES = Path.home() / "Library/WebKit/emission-gpui/WebsiteDataStore"


def until(what, read, ok=bool, seconds=20):
    end = time.monotonic() + seconds
    while True:
        value = read()
        if ok(value):
            return value
        if time.monotonic() > end:
            raise AssertionError(f"no {what}: {value}")
        time.sleep(0.1)


class App:
    # (where a click lands in a window 1000 wide: the profile's menu, two of its items, the sites dialog's tick and Copy)
    MENU, NEW, COPY, SITE, DO = (785, 23), (770, 205), (800, 238), (321, 249), (657, 289)
    PIXELS = 2
    # (whether what's opened in another app is caught, and a message read)
    SHOWS = True

    def __init__(self, root, binary, hand, url, name):
        self.root, self.name, self.url = root, name, url
        self.env = dict(os.environ, BAUDE_UPDATE="0", BAUDE_MENU_BAR="0", BAUDE_SSH="false")
        for key in "HOME XDG_STATE_HOME XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME BAUDE_RUNTIME_DIR XDG_RUNTIME_DIR TMPDIR".split():
            (root / key).mkdir(mode=0o700, exist_ok=True)
            self.env[key] = str(root / key)
        self.env["CFFIXED_USER_HOME"] = self.env["HOME"]
        # (a Bot with a browser of its own, which isn't running)
        self.bot = str(uuid.uuid4())
        self.bots = str(uuid.uuid5(PROFILES, "bot:" + self.bot))
        kept = root / "XDG_DATA_HOME/baude/emission"
        kept.mkdir(parents=True)
        (kept / "profiles.json").write_text(json.dumps({"profiles": [{"name": "Juniper", "id": self.bots, "bot": self.bot}]}))
        self.kept = kept
        self.sock = str(root / "hand.sock")
        self.log = open(root / "app.log", "w")
        self.proc = subprocess.Popen([binary, "--profile", name, "--size", "1000x700", url],
                                     env=dict(self.env, DYLD_INSERT_LIBRARIES=hand, HAND=self.sock), stdout=self.log, stderr=self.log)

    def hand(self, line):
        with socket.socket(socket.AF_UNIX) as s:
            s.settimeout(20)
            s.connect(self.sock)
            s.sendall(line.encode() + b"\n")
            return json.loads(s.makefile("rb").readline())[0]

    def ready(self, url):
        def up():
            assert self.proc.poll() is None, (self.root / "app.log").read_text()[-2000:]
            try:
                views = self.hand("views")
            except (ConnectionRefusedError, FileNotFoundError):
                return None
            return views if isinstance(views, dict) and views["pages"] and views["pages"][0]["url"] == url else None
        until("page", up)
        # (where it is once the window's laid out)
        self.page, before = self.at(), None
        while self.page != before:
            time.sleep(1.5)
            self.page, before = self.at(), self.page

    def view(self):
        return self.hand("views")["pages"][0]

    def at(self):
        return self.view()["at"]

    def ask(self, pid, op, **kwargs):
        """An op of a profile's own Emission, by its socket (as profiles.rs names it); None: none's there."""
        name = hashlib.sha1(f"{self.kept}\0{pid}".encode()).hexdigest()[:20] + ".sock"
        with socket.socket(socket.AF_UNIX) as s:
            s.settimeout(25)
            try:
                s.connect(str(self.root / "BAUDE_RUNTIME_DIR/emission" / name))
            except (FileNotFoundError, ConnectionRefusedError):
                return None
            s.sendall(json.dumps(dict(op=op, **kwargs)).encode() + b"\n")
            return json.loads(s.makefile("rb").readline())

    def bots_own(self):
        """The Bot's browser's processes, by its id: this test's alone."""
        ps = subprocess.run(["ps", "-axo", "pid=,command="], capture_output=True, text=True).stdout
        return [int(line.split()[0]) for line in ps.splitlines() if f"--bot {self.bot}" in line]

    def js(self, expr):
        return self.hand("js " + expr)

    def click(self, x, y):
        self.hand(f"click {self.page[0] + x} {self.page[1] + y}")
        time.sleep(0.3)

    def key(self, keys):
        self.hand("key " + keys)
        time.sleep(0.3)

    def point(self, x, y):
        """The pointer moved: a Mac's keys don't go by it."""

    def bar(self, x, y):
        self.hand(f"click {x} {y}")
        time.sleep(1)

    def bmp(self, png, bmp):
        subprocess.run(["sips", "-s", "format", "bmp", png, "--out", bmp], check=True, stdout=subprocess.DEVNULL)

    def close(self):
        for pid in self.bots_own():
            with contextlib.suppress(ProcessLookupError):  # (gone since)
                os.kill(pid, signal.SIGKILL)
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.proc.kill()
        # (WebKit keeps a profile's store in the person's own Library, by its id: these profiles')
        try:
            profiles = json.loads((self.kept / "profiles.json").read_text())["profiles"]
        except (OSError, ValueError) as why:
            profiles = []
            print("   its stores left in", STORES, why)
        for profile in profiles:
            if profile["name"] in (self.name, "Juniper"):
                for case in (str.lower, str.upper):
                    shutil.rmtree(STORES / case(str(uuid.UUID(profile["id"]))), ignore_errors=True)


def colour(app, png, x, y):
    """A picture's colour (red, green, blue) at a point of the window's."""
    bmp = str(png) + ".bmp"
    app.bmp(str(png), bmp)
    data = Path(bmp).read_bytes()
    os.remove(bmp)
    start, wide, high, bits = (int.from_bytes(data[at:at + n], "little", signed=True) for at, n in ((10, 4), (18, 4), (22, 4), (28, 2)))
    x, y = int(x * app.PIXELS), int(y * app.PIXELS)
    row = (wide * bits // 8 + 3) // 4 * 4
    at = start + (high - 1 - y if high > 0 else y) * row + x * bits // 8
    return data[at + 2], data[at + 1], data[at]


def keys(app, out, check):
    app.hand("clip nothing yet")
    app.click(60, 50)
    check("clicked: the box has the keys", app.js("document.activeElement.id"), "a")
    app.hand("text !")
    check("a letter typed", "!" in app.js("a.value"), True)
    app.key("cmd+a")
    check("⌘A picks all", app.js("a.selectionEnd-a.selectionStart==a.value.length"), True)
    words = app.js("a.value")
    app.key("cmd+c")
    check("⌘C", app.hand("clip"), words)
    app.click(60, 140)
    app.key("cmd+v")
    check("⌘V", app.js("b.value"), words)
    app.key("cmd+a")
    app.key("cmd+x")
    check("⌘X", [app.js("b.value"), app.hand("clip")], ["", words])
    app.key("cmd+z")
    check("⌘Z", app.js("b.value"), words)
    app.key("cmd+shift+z")
    check("⇧⌘Z", app.js("b.value"), "")
    app.hand("clip South wind")
    app.key("cmd+v")
    check("⌘V, copied in another app", app.js("b.value"), "South wind")
    app.js("(window.kept='a',b.setSelectionRange(0,0),1)")
    app.key("cmd+a")
    check("⌘A, kept by the page", app.js("b.selectionEnd"), 0)
    # (the address box focused, then the page: its keys are the page's)
    app.hand("clip East wind")
    app.bar(500, 23)
    app.click(60, 140)
    app.js("(window.kept='',b.value='',1)")
    app.key("cmd+v")
    check("⌘V, after the address box", app.js("b.value"), "East wind")
    print("   the page heard:", app.js("heard.join(' ')"))
    print("   picture:", app.hand(f"shot {out}/keys.png"))


def tabs(app, out, check):
    app.click(60, 140)
    app.hand("text !")
    time.sleep(0.3)
    check("typed in one tab", app.js("b.value"), "!")
    app.click(40, 308)
    time.sleep(3)
    pages = app.hand("views")["pages"]
    check("another in front", [page["hidden"] for page in pages], [True, False])
    app.hand(f"click {pages[1]['at'][0] + 60} {pages[1]['at'][1] + 140}")
    time.sleep(0.5)
    app.key("cmd+z")
    check("⌘Z there leaves the first's words", app.js("b.value"), "!")
    print("   picture:", app.hand(f"shot {out}/tabs.png"))


def aim(app, out, check):
    """What's typed goes where the window's focus is, wherever the pointer is."""
    app.click(60, 140)
    app.point(500, 23)
    app.hand("text ab")
    time.sleep(0.3)
    check("typed for the page, the pointer off it", app.js("b.value"), "ab")
    check("the page knows it has the keys", app.js("document.hasFocus()"), True)
    print("   picture:", app.hand(f"shot {out}/aim-page.png"))
    app.bar(500, 23)
    app.point(300, 400)
    app.hand("text zz")
    time.sleep(0.3)
    check("typed for the address, the pointer on the page", app.js("b.value"), "ab")
    print("   picture:", app.hand(f"shot {out}/aim-address.png"))
    app.click(60, 140)
    app.key("cmd+l")
    app.point(300, 400)
    app.hand(f"text {app.url}aimed")
    app.key("enter")
    until("the address typed from the page", lambda: "/aimed" in Site.opened, seconds=8)


def shifted(app, out, check):
    """A key's page hears Shift with it, and types what the keyboard does."""
    app.click(60, 140)
    app.js("(window.shifts=[],addEventListener('keydown',e=>shifts.push(e.key+(e.ctrlKey?' ctrl':'')+(e.shiftKey?' shift':''))),1)")
    app.hand("text a&")
    app.key("ctrl+shift+7")
    time.sleep(0.3)
    check("typed", app.js("b.value"), "a&")
    check("heard", [k for k in app.js("shifts") if k[0] in "a&"], ["a", "& shift", "& ctrl shift"])


def dead(app, out, check):
    """Accents by dead keys, on Linux: a US keyboard with them."""
    app.hand("layout us intl")
    app.click(60, 140)
    app.key("dead_acute")
    time.sleep(0.5)
    print("   composing:", app.js("b.value"), app.hand(f"shot {out}/dead.png"))
    app.key("e")
    app.key("dead_circumflex")
    app.key("o")
    app.key("x")
    time.sleep(0.5)
    check("composed", app.js("b.value"), "éôx")


def shut(app, out, check):
    """The tab in front closed by its key: the one before it is there, with the keys; and the last, Emission with it."""
    app.click(40, 308)
    time.sleep(3)
    check("another in front", [page["hidden"] for page in app.hand("views")["pages"]], [True, False])
    app.key("cmd+w")
    time.sleep(1.5)
    check("Emission still there", app.proc.poll(), None)
    check("the first tab back", [page["hidden"] for page in app.hand("views")["pages"]], [False])
    app.js("(b.focus(),1)")
    app.hand("text m")
    time.sleep(0.3)
    check("typed in it, unclicked", app.js("b.value"), "m")
    app.key("cmd+w")
    check("the last closed, Emission is done", app.proc.wait(timeout=10), 0)


def said(app, out, check):
    top = app.at()[1]
    app.click(40, 268)
    file = app.root / "HOME/Downloads/notes.zip"
    until("file", file.exists)
    time.sleep(1)
    now = app.view()
    check("the banner's row is over the page", now["at"][1] > top and not now["hidden"], True)
    print("   picture:", app.hand(f"shot {out}/said.png"))
    if app.SHOWS:
        app.bar(960, now["at"][1] - 22)
        check("its Show shows the file", app.hand("opened"), [str(file)])
    time.sleep(9)
    check("gone after 8 s, the page back in its place", app.at()[1], top)


def over(app, out, check):
    app.click(60, 50)
    app.bar(*app.MENU)
    check("a menu: the page out of its way", app.view()["hidden"], True)
    print("   picture:", app.hand(f"shot {out}/over-menu.png"))
    check("a menu: a picture of the page in its place", min(colour(app, f"{out}/over-menu.png", 300, 500)) > 200, True)
    app.bar(*app.NEW)  # (New Profile…)
    check("a dialog: the page out of its way", app.view()["hidden"], True)
    app.hand("text Meadow")
    time.sleep(0.5)
    print("   picture:", app.hand(f"shot {out}/over-dialog.png"))
    check("a dialog: a picture of the page in its place", min(colour(app, f"{out}/over-dialog.png", 300, 500)) > 200, True)
    check("typed in it, not in the page", app.js("a.value"), "North wind")
    app.key("escape")
    time.sleep(1)
    check("closed: the page back", app.view()["hidden"], False)
    app.click(60, 50)
    app.hand("text !")
    time.sleep(0.3)
    check("and typed in again", "!" in app.js("a.value"), True)
    print("   picture:", app.hand(f"shot {out}/over-after.png"))


def signins(app, out, check):
    check("the Bot's browser isn't running", [app.ask(app.bots, "sites"), app.bots_own()], [None, []])
    app.bar(*app.MENU)
    app.bar(*app.COPY)  # (Copy Sign-ins to a Bot…)
    app.bar(*app.SITE)  # (the site)
    print("   picture:", app.hand(f"shot {out}/signins.png"))
    app.bar(*app.DO)  # (Copy)
    if app.SHOWS:
        sheet = until("word of it", lambda: app.hand("sheet"), seconds=40)
        check("said", sheet[:2], ["Sign-ins copied", "“Juniper” is now signed in to 127.0.0.1."])
    else:
        until("the Bot's browser", app.bots_own, seconds=40)
        time.sleep(5)
        check("the page out of the message's way", app.view()["hidden"], True)
        print("   picture:", app.hand(f"shot {out}/signins-said.png"))
    check("the Bot's browser was started", bool(app.bots_own()), True)
    check("signed in there", (app.ask(app.bots, "sites") or {}).get("sites"), ["127.0.0.1"])
    app.hand("press OK")
    time.sleep(1)
    check("the page back", app.view()["hidden"], False)
    for pid in app.bots_own():
        os.kill(pid, signal.SIGTERM)
    time.sleep(3)
    check("the Bot's browser gone when told to stop", app.bots_own(), [])


if __name__ == "__main__":
    binary, hand, out, *cases = sys.argv[1:]
    Path(out).mkdir(parents=True, exist_ok=True)
    if sys.platform == "linux":
        import emission_x11
        App, Site = emission_x11.App, emission_x11.Site
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Site) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        url = f"http://127.0.0.1:{server.server_port}/"
        for case in cases:
            # (a profile no one has: Default's store is by a name every Emission shares)
            root = Path(tempfile.mkdtemp(prefix="eh-", dir="/tmp"))
            app = App(root, binary, hand, url, f"Hand {uuid.uuid4().hex[:8]}")
            try:
                app.ready(url)
                marks = []

                def check(what, got, wanted):
                    marks.append(got == wanted)
                    print(f"  {'ok    ' if marks[-1] else 'FAILED'} {what}: {got!r}" + ("" if marks[-1] else f", not {wanted!r}"))

                globals()[case](app, out, check)
                passed = all(marks)
            except AssertionError as why:
                passed = False
                print("  ", why, "\n", (root / "app.log").read_text()[-1500:])
            finally:
                app.close()
                shutil.rmtree(root, ignore_errors=True)
            print(f"{case} {'passed' if passed else 'FAILED'}", flush=True)
