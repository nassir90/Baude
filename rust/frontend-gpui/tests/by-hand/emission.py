"""Emission's own window used by hand (hand.m) on a Mac: python3 emission.py EMISSION HAND.DYLIB OUT CASE…
Cases: keys (⌘C, ⌘X, ⌘V and ⌘A typed in a page), signins (Copy Sign-ins to a Bot… whose browser isn't running), said
(a download's banner and a dialog over the page). Everything's in a home of its own; a local page; nothing's opened."""
import http.server
import json
import os
from pathlib import Path
import shutil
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
<a id=file href="/notes.zip" download style="position:absolute;left:20px;top:260px">A file</a>
<script>window.heard=[];addEventListener('keydown',e=>heard.push((e.metaKey?'cmd+':'')+e.key));for(const k of ['copy','cut','paste'])addEventListener(k,e=>heard.push(k))</script>"""


class Site(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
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
    def __init__(self, root, binary, hand, url, name):
        self.root, self.name = root, name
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
        self.page = until("page", up)["pages"][0]["at"]
        time.sleep(1)

    def ask(self, op, **kwargs):
        for sock in (self.root / "BAUDE_RUNTIME_DIR/emission").glob("*.sock"):
            with socket.socket(socket.AF_UNIX) as s:
                s.settimeout(25)
                s.connect(str(sock))
                s.sendall(json.dumps(dict(op=op, **kwargs)).encode() + b"\n")
                return json.loads(s.makefile("rb").readline())

    def js(self, expr):
        return self.hand("js " + expr)

    def click(self, x, y):
        self.hand(f"click {self.page[0] + x} {self.page[1] + y}")
        time.sleep(0.3)

    def key(self, keys):
        self.hand("key " + keys)
        time.sleep(0.3)

    def close(self):
        if self.proc.poll() is None:
            self.proc.terminate()
            try:
                self.proc.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.proc.kill()


def keys(app, out):
    said = []

    def check(what, got, wanted):
        said.append(got == wanted)
        print(f"  {'ok    ' if got == wanted else 'FAILED'} {what}: {got!r}" + ("" if got == wanted else f", not {wanted!r}"))

    print("  ", app.hand("views"))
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
    print("   the page heard:", app.js("heard.join(' ')"))
    print("   picture:", app.hand(f"shot {out}/keys.png"))
    return all(said)


if __name__ == "__main__":
    binary, hand, out, *cases = sys.argv[1:]
    Path(out).mkdir(parents=True, exist_ok=True)
    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Site) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        url = f"http://127.0.0.1:{server.server_port}/"
        for case in cases:
            # (a profile no one has: Default's store is by a name every Emission shares)
            root = Path(tempfile.mkdtemp(prefix="eh-", dir="/tmp"))
            app = App(root, binary, hand, url, f"Hand {uuid.uuid4().hex[:8]}")
            try:
                app.ready(url)
                passed = globals()[case](app, out)
            except AssertionError as why:
                passed = False
                print("  ", why, "\n", (root / "app.log").read_text()[-1500:])
            finally:
                app.close()
                shutil.rmtree(root, ignore_errors=True)
            print(f"{case} {'passed' if passed else 'FAILED'}", flush=True)
