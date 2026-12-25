#!/usr/bin/env python3
"""Exercise the Linux Emission binary on a private Xvfb display with a loopback server."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json, os, socket, subprocess, sys, tempfile, threading, time
from pathlib import Path


def document():
    data = b"%PDF-1.4\n"
    offsets = []
    stream = b"BT /F1 23 Tf 42 660 Td (North Coast) Tj 0 -42 Td /F1 14 Tf (Field notes for June) Tj ET"
    for obj in [b"<</Type/Catalog/Pages 2 0 R>>", b"<</Type/Pages/Count 1/Kids[3 0 R]>>",
                b"<</Type/Page/Parent 2 0 R/MediaBox[0 0 540 720]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>",
                b"<</Length %d>>\nstream\n%s\nendstream" % (len(stream), stream),
                b"<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>"]:
        offsets.append(len(data))
        data += b"%d 0 obj\n%s\nendobj\n" % (len(offsets), obj)
    pos = len(data)
    return data + b"xref\n0 6\n0000000000 65535 f \n" + b"".join(
        b"%010d 00000 n \n" % off for off in offsets) + b"trailer\n<</Size 6/Root 1 0 R>>\nstartxref\n%d\n%%%%EOF\n" % pos


seen = []


class Site(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path == "/":
            self.send_response(200)
            self.send_header("Set-Cookie", "fixture=1; Path=/")
            self.send_header("Content-Type", "text/html")
            self.end_headers()
            self.wfile.write(b'<title>Field notes</title><a href="/June.pdf">June</a>')
            return
        if self.path not in ("/June.pdf", "/export", "/notes.txt"):
            self.send_error(404)
            return
        seen.append((self.command, self.path, self.headers.get("Cookie")))
        if "fixture=1" not in (self.headers.get("Cookie") or ""):
            self.send_error(403)
            return
        self.send_response(200)
        if self.path == "/June.pdf":
            self.send_header("Content-Type", "application/pdf")
        else:
            self.send_header("Content-Type", "application/octet-stream")
            filename = "notes.txt" if self.path == "/notes.txt" else "Field notes.PDF"
            self.send_header("Content-Disposition", f'attachment; filename="{filename}"')
        self.end_headers()
        self.wfile.write(b"Field notes" if self.path == "/notes.txt" else document())

    do_POST = do_GET


def until(fn, timeout=20):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        v = fn()
        if v:
            return v
        time.sleep(.15)
    raise AssertionError(f"timeout waiting for {fn}: {seen}")


def run(root, server, binary, out, baseline):
    env = os.environ.copy()
    for var in ["HOME", "XDG_STATE_HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME",
                "BAUDE_RUNTIME_DIR", "XDG_RUNTIME_DIR", "TMPDIR"]:
        d = root / var
        d.mkdir(mode=0o700)
        env[var] = str(d)
    env.update(BAUDE_UPDATE="0", BAUDE_MENU_BAR="0", BAUDE_SSH="false", BAUDE_NO_DOCK="1", GDK_BACKEND="x11")
    url = f"http://127.0.0.1:{server.server_port}"
    with (out / "app.log").open("w") as log:
        proc = subprocess.Popen([binary, "--bot", "pdf-fixture", "--name", "Field notes", url + "/"], env=env, stdout=log, stderr=log)
        try:
            sock = until(lambda: next((root / "BAUDE_RUNTIME_DIR").glob("emission/*.sock"), None))

            def ask(op, **args):
                with socket.socket(socket.AF_UNIX) as s:
                    s.settimeout(25)
                    s.connect(str(sock))
                    s.sendall(json.dumps(dict(op=op, **args)).encode() + b"\n")
                    return json.loads(s.makefile("rb").readline())

            def js(code):
                return ask("javascript", code="return " + code).get("result")

            def snap(name):
                subprocess.run(["import", "-window", "root", str(out / (name + ".png"))], check=True)

            until(lambda: "Field notes" in str(ask("tabs")))
            print(ask("tabs"), flush=True)
            print(ask("navigate", url=url + "/June.pdf"), flush=True)
            time.sleep(3)
            print(ask("tabs"), js("[location.href,document.baseURI,document.title,document.body.innerText.slice(0,200)]"), seen, flush=True)
            snap("page")
            if baseline:
                return
            until(lambda: js("!!window.PDFViewerApplication?.pdfDocument"))
            text = ask("get_text")
            print(text, flush=True)
            assert "North Coast" in text["text"] and "Page 1 of 1" in text["text"]
            assert len(seen) == 1 and not ask("tabs")["downloads"]
            snap("viewer")
            ask("navigate", url="reload")
            until(lambda: len(seen) >= 2 and js("!!window.PDFViewerApplication?.pdfDocument"))
            ask("navigate", url="back")
            until(lambda: js("location.pathname") == "/")
            js("(()=>{let f=document.createElement('form'); f.method='POST'; f.action='/export'; document.body.append(f); f.submit();})()")
            until(lambda: js("!!window.PDFViewerApplication?.pdfDocument"))
            assert "North Coast" in ask("get_text")["text"]
            assert [r[:2] for r in seen] == [("GET","/June.pdf"),("GET","/June.pdf"),("POST","/export")], seen
            assert not ask("tabs")["downloads"]
            ask("navigate", url=url + "/notes.txt")
            downloads = until(lambda: ask("tabs").get("downloads"))
            assert len(downloads) == 1 and downloads[0]["name"] == "notes.txt", downloads
            assert not downloads[0].get("error"), downloads
            target = Path(downloads[0]["path"]).resolve()
            assert target.is_relative_to(root.resolve()) and target.read_bytes() == b"Field notes", downloads
            print("Passed", seen, ask("tabs"), flush=True)
        finally:
            proc.terminate()
            try:
                proc.wait(timeout=5)
            except subprocess.TimeoutExpired:
                proc.kill()
                proc.wait()


if __name__ == "__main__":
    assert os.environ["DISPLAY"].split(".")[0] != ":0"
    out = Path(sys.argv[2])
    out.mkdir(exist_ok=True)
    with ThreadingHTTPServer(("127.0.0.1", 0), Site) as server, tempfile.TemporaryDirectory() as root:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        run(Path(root), server, sys.argv[1], out, "--baseline" in sys.argv)
