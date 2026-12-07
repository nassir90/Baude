"""Settings → Rust daemon's download from the Baude site's feed (baude-daemon.json): only this machine's daemon, only
if it's the size and sha256 the feed says, and only a tarball with nothing outside its folder unpacked."""
import hashlib
import http.server
import io
import json
import os
import tarfile
import tempfile
import threading
import unittest
from unittest.mock import patch

from baudelib import rustdaemon


def tarball(members):
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:gz") as t:
        for name, data in members.items():
            info = tarfile.TarInfo(name)
            info.size, info.mode = len(data), 0o755
            t.addfile(info, io.BytesIO(data))
    return buf.getvalue()


class DownloadTests(unittest.TestCase):
    def setUp(self):
        files = self.files = {}

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                body = files.get(self.path)
                self.send_response(200 if body is not None else 404)
                self.send_header("Content-Length", str(len(body or b"")))
                self.end_headers()
                self.wfile.write(body or b"")

            def log_message(self, *a):
                pass

        self.server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=self.server.serve_forever, daemon=True).start()
        self.addCleanup(self.server.server_close)
        self.addCleanup(self.server.shutdown)
        feed = f"http://127.0.0.1:{self.server.server_address[1]}/apps/baude/baude-daemon.json"
        for p in (patch.object(rustdaemon, "FEED", feed), patch.object(rustdaemon, "target", lambda: "t-1")):
            p.start()
            self.addCleanup(p.stop)
        self.folder = tempfile.mkdtemp()

    def feed(self, data, target="t-1", size=None, sha=None):
        self.files["/apps/baude/d.tar.gz"] = data
        self.files["/apps/baude/baude-daemon.json"] = json.dumps({"daemons": [
            {"target": target, "versionCode": 12, "versionName": "abc", "file": "d.tar.gz",
             "size": len(data) if size is None else size, "sha256": sha or hashlib.sha256(data).hexdigest()}]}).encode()

    def test_good(self):
        self.feed(tarball({"baude-daemon-0.1.9-t-1/baude-daemon": b"#!/bin/sh\n"}))
        exe, code = rustdaemon._download(self.folder)
        self.assertEqual((os.path.relpath(exe, self.folder), code), ("baude-daemon-0.1.9-t-1/baude-daemon", 12))

    def test_refused(self):
        good = tarball({"baude-daemon": b"x"})
        for why, kwargs, data in [("site has no", {"target": "t-2"}, good),
                                  ("isn't the one", {"sha": "0" * 64}, good),
                                  ("isn't the one", {"size": len(good) - 1}, good),
                                  ("isn't the one", {"size": len(good) + 1}, good),
                                  ("not unpacking", {}, tarball({"../baude-daemon": b"x"}))]:
            with self.subTest(why=why, kwargs=kwargs):
                self.feed(data, **kwargs)
                with self.assertRaisesRegex(RuntimeError, why):
                    rustdaemon._download(self.folder)
        self.assertFalse(os.path.exists(os.path.join(os.path.dirname(self.folder), "baude-daemon")))


if __name__ == "__main__":
    unittest.main()
