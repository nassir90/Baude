"""Measure complete, changing JPEGs from a local Emission agent. No remote link or display timing."""
import base64
import http.server
import json
import os
from pathlib import Path
import socket
import statistics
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
        self.wfile.write(b"""<title>Frame test</title><body style="margin:0">
        <canvas id="page"></canvas><script>
        const ctx = page.getContext("2d");
        function draw(t) {
          page.width = innerWidth; page.height = innerHeight;
          ctx.fillStyle = '#172d40'; ctx.fillRect(0,0,page.width,page.height);
          ctx.fillStyle = '#48cdb3'; ctx.fillRect(t/4 % page.width,0,20,page.height);
          ctx.fillStyle = '#fff'; ctx.font = '32px sans-serif'; ctx.fillText(String(t),20,60);
          requestAnimationFrame(draw);
        }
        requestAnimationFrame(draw);
        </script>""")

    def log_message(self, *args):
        pass


def watch(path, size, seconds=4, fitted=False):
    with socket.socket(socket.AF_UNIX) as s:
        s.settimeout(8)
        s.connect(str(path))

        def send(**data):
            s.sendall(json.dumps(data).encode() + b"\n")

        send(op="watch", max_w=size[0], max_h=size[1])
        start = time.monotonic()
        times = []
        last = None
        for line in s.makefile("rb"):
            now = time.monotonic()
            assert now - start < seconds + 10, "no moving picture"
            msg = json.loads(line)
            assert "error" not in msg, msg.get("error")
            if "frame" not in msg:
                continue
            send(ack=msg["frame"])
            if now - start < 1:
                continue
            jpeg = base64.b64decode(msg["jpeg"], validate=True)
            assert jpeg.startswith(bytes.fromhex("ffd8")) and jpeg.endswith(bytes.fromhex("ffd9"))
            assert msg["w"] <= size[0] and msg["h"] <= size[1]
            if fitted:
                assert (msg["w"], msg["h"]) == size
            if jpeg != last:
                times.append(now)
            last = jpeg
            if times and times[-1] - times[0] >= seconds:
                break
        assert len(times) >= 3 and times[-1] - times[0] >= seconds
        gaps = [b-a for a,b in zip(times,times[1:])]
        print(f'{msg["w"]}x{msg["h"]} {len(times)} frames {(len(times)-1)/sum(gaps):.1f} fps, '
              f'median {statistics.median(gaps)*1000:.1f} ms, longest {max(gaps)*1000:.1f} ms', flush=True)


def run(root, binary, port):
    env = dict(os.environ, BAUDE_UPDATE="0", BAUDE_MENU_BAR="0", BAUDE_SSH="false", BAUDE_NO_DOCK="1")
    for key in "HOME XDG_STATE_HOME XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME BAUDE_RUNTIME_DIR XDG_RUNTIME_DIR TMPDIR".split():
        d = root / key
        d.mkdir(mode=0o700)
        env[key] = str(d)
    proc = subprocess.Popen([binary, "--bot", root.name, "--name", "Frame test", "--agent",
                             f"http://127.0.0.1:{port}/"], env=env)
    try:
        until = time.monotonic() + 20
        while not (path := next((root / "BAUDE_RUNTIME_DIR/emission").glob("*.sock"), None)):
            assert proc.poll() is None and time.monotonic() < until
            time.sleep(.1)
        for size in [(320, 240), (640, 480), (960, 720)]:
            watch(path, size)
        # Match the pane's CSS size as well as asking for JPEG bounds.
        with socket.socket(socket.AF_UNIX) as control:
            control.settimeout(8)
            control.connect(str(path))
            control.sendall(b'{"op":"resize","width":320,"height":480}\n')
            reply = json.loads(control.makefile("rb").readline())
            assert "error" not in reply, reply.get("error")
        watch(path, (320, 480), fitted=True)
    finally:
        if proc.poll() is None:
            proc.terminate()
            proc.wait(timeout=10)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp, http.server.ThreadingHTTPServer(("127.0.0.1", 0), Page) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        run(Path(tmp), sys.argv[1], server.server_port)
