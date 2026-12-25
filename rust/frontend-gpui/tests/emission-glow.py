#!/usr/bin/env python3
"""The glow round a page a Bot's at is in no picture of the page (BaudeInternal#820), on a Mac.

emission-glow.py EMISSION-GPUI OUT: a plain page served here, a tool at it, and while the glow's up a screenshot, a
zoom on a corner and a PDF saved to OUT, each looked at along its edges for blue the page hasn't got. Everything the app
keeps is in a directory of its own. It says nothing of whether the window glows: that's looked at.
"""
import base64, http.server, json, os, socket, struct, subprocess, sys, tempfile, threading, time
from pathlib import Path

PAGE = b"""<!doctype html><title>Seed list</title><style>body{margin:0;padding:44px 56px;font:17px/1.7 Georgia,serif;
color:#2c2a26;background:#fffdf8}h1{font-size:32px;margin:0 0 8px}</style><h1>Seed list</h1><p>What goes in the beds
this spring, and when.</p><ul><li>Broad beans, February<li>Beetroot, late March<li>Runner beans, May</ul><button>Add</button>"""


class Page(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.send_response(200)
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        self.wfile.write(PAGE)

    def log_message(self, *args):
        pass


def bluest(path):
    """How much bluer than red the bluest pixel in the 12 along each edge is."""
    bmp = path.with_suffix(".bmp")
    subprocess.run(["sips", "-s", "format", "bmp", path, "--out", bmp], check=True, capture_output=True)
    data = bmp.read_bytes()
    bmp.unlink()
    start, (w, h), bits = struct.unpack_from("<I", data, 10)[0], struct.unpack_from("<ii", data, 18), struct.unpack_from("<H", data, 28)[0]
    size, h = bits // 8, abs(h)
    row = (w * size + 3) // 4 * 4
    most = 0
    for y in range(h):
        for x in range(w) if y < 12 or y >= h - 12 else [*range(12), *range(w - 12, w)]:
            at = start + y * row + x * size
            most = max(most, data[at] - data[at + 2])
    return most


def run(root, binary, out, url):
    env = dict(os.environ, BAUDE_UPDATE="0", BAUDE_MENU_BAR="0", BAUDE_SSH="false", BAUDE_NO_DOCK="1")
    for key in "HOME XDG_STATE_HOME XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME BAUDE_RUNTIME_DIR XDG_RUNTIME_DIR TMPDIR".split():
        d = root / key
        d.mkdir(mode=0o700)
        env[key] = str(d)
    app = subprocess.Popen([binary, "--bot", root.name, "--name", "Garden", "--agent", url], env=env)

    def ask(op, **kwargs):
        sock = next((root / "BAUDE_RUNTIME_DIR/emission").glob("*.sock"))
        with socket.socket(socket.AF_UNIX) as s:
            s.settimeout(25)
            s.connect(str(sock))
            s.sendall(json.dumps(dict(op=op, **kwargs)).encode() + b"\n")
            reply = json.loads(s.makefile("rb").readline())
        assert not reply.get("error"), reply
        return reply

    try:
        end = time.monotonic() + 30
        while True:
            assert app.poll() is None, "Emission went"
            try:
                if "Seed list" in str(ask("tabs")):
                    break
            except (StopIteration, ConnectionRefusedError, FileNotFoundError):
                pass
            assert time.monotonic() < end, "the page never came"
            time.sleep(.1)
        ask("resize", width=760, height=480)

        def at_it():
            ask("click", x=300, y=80, css=True)
            # (a glow that's in the page, as it was before, held at its brightest: a page out of sight has its
            # animations stopped, and it would pass for want of one)
            ask("javascript", code="for (const a of document.getAnimations()) { a.pause(); a.currentTime = 200 }")

        at_it()
        shot = ask("screenshot", width=760)
        (out / "screenshot.jpg").write_bytes(base64.b64decode(shot["image"]))
        at_it()
        zoom = ask("zoom", region=[0, 0, 240, 150])
        (out / "zoom.jpg").write_bytes(base64.b64decode(zoom["image"]))
        at_it()
        ask("save_pdf", path=str(out / "page.pdf"))
        subprocess.run(["sips", "-s", "format", "png", out / "page.pdf", "--out", out / "pdf.png"], check=True, capture_output=True)
    finally:
        if app.poll() is None:
            app.terminate()
            app.wait(timeout=10)
    blue = {p: bluest(out / p) for p in ["screenshot.jpg", "zoom.jpg", "pdf.png"]}
    print(blue, flush=True)
    assert max(blue.values()) < 12, "the glow's in a picture of the page"


if __name__ == "__main__":
    out = Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp, http.server.ThreadingHTTPServer(("127.0.0.1", 0), Page) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        run(Path(tmp), sys.argv[1], out, f"http://127.0.0.1:{server.server_port}/")
