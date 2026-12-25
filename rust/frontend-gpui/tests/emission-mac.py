"""macOS native page smoke test. Pass the emission-gpui binary. No shared profile or clipboard."""
import base64
import http.server
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import threading
import time


class Page(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        self.wfile.write(b'<title>Workshop</title><body style="height:5000px"><textarea>North</textarea>')

    def log_message(self, *args):
        pass


def until(read, ok=bool):
    end = time.monotonic() + 20
    while True:
        value = read()
        if ok(value):
            return value
        if time.monotonic() > end:
            raise AssertionError(value)
        time.sleep(.1)


def run(root, binary, url):
    env = dict(os.environ, BAUDE_UPDATE="0", BAUDE_MENU_BAR="0", BAUDE_SSH="false", BAUDE_NO_DOCK="1")
    for key in "HOME XDG_STATE_HOME XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME BAUDE_RUNTIME_DIR XDG_RUNTIME_DIR TMPDIR".split():
        d = root / key
        d.mkdir(mode=0o700)
        env[key] = str(d)
    for launch in range(2):
        args = [binary, "--bot", root.name, "--name", "Workshop", "--agent"]
        proc = subprocess.Popen(args + ([] if launch else [url]), env=env)
        try:
            def ask(op, **kwargs):
                with socket.socket(socket.AF_UNIX) as s:
                    s.settimeout(25)
                    s.connect(str(sock))
                    s.sendall(json.dumps(dict(op=op, **kwargs)).encode() + b"\n")
                    result = json.loads(s.makefile("rb").readline())
                    assert not result.get("error"), result
                    return result

            def js(expr):
                return ask("javascript", code="return " + expr).get("result")

            def ready():
                assert proc.poll() is None
                nonlocal sock
                sock = next((root / "BAUDE_RUNTIME_DIR/emission").glob("*.sock"), None)
                try:
                    return sock and "Workshop" in str(ask("tabs"))
                except (ConnectionRefusedError, FileNotFoundError):
                    return False

            sock = None
            until(ready)
            until(lambda: js("location.href"), lambda v: v == url)
            def both_tabs():
                return [(t["url"], t["selected"]) for t in ask("tabs")["tabs"]]

            expected_tabs = [(url, True), (url + "map", False)]
            if launch:
                until(both_tabs, lambda tabs: tabs == expected_tabs)
                print("Restored both tabs and the first selection", flush=True)
                break
            ask("click", x=40, y=21, css=True)
            until(lambda: js("document.activeElement.tagName"), lambda v: v == "TEXTAREA")
            ask("key", keys="cmd+a")
            until(lambda: js("document.activeElement.selectionEnd-document.activeElement.selectionStart"), lambda v: v == 5)
            ask("key", keys="x")
            for key, expected in [(None, "x"), ("cmd+z", "North"), ("cmd+shift+z", "x")]:
                if key:
                    ask("key", keys=key)
                until(lambda: js("document.querySelector('textarea').value"), lambda v: v == expected)
                print(key or "replace", expected, flush=True)
            ask("scroll", x=300, y=200, dy=400, css=True)
            print("Scroll", until(lambda: js("scrollY"), lambda v: v > 0), flush=True)
            for w, h in [(640, 420), (900, 600)]:
                ask("resize", width=w, height=h)
                until(lambda: js("[innerWidth,innerHeight]"), lambda v: v == [w, h])
                shot = ask("screenshot", width=w)
                assert (shot["width"], shot["height"]) == (w, h)
                assert base64.b64decode(shot["image"]).startswith(bytes.fromhex("ffd8"))
                print("Viewport and JPEG", w, h, flush=True)
            first = ask("tabs")["tabs"][0]["tab"]
            ask("new_tab", url=url + "map")
            until(lambda: js("location.href"), lambda v: v == url + "map")
            ask("select_tab", tab=first)
            until(both_tabs, lambda tabs: tabs == expected_tabs)

            def saved():
                for path in root.rglob("*.open"):
                    data = json.loads(path.read_text())
                    if data.get("urls") == [url, url + "map"] and data.get("selected") == 0:
                        return True
                return False

            until(saved)
        finally:
            if proc.poll() is None:
                proc.terminate()
                proc.wait(timeout=10)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp, http.server.ThreadingHTTPServer(("127.0.0.1", 0), Page) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        run(Path(tmp), sys.argv[1], f"http://127.0.0.1:{server.server_port}/")
