"""Run synthetic storage fixtures in macOS WKWebView in an isolated store whose website data is cleared afterward."""
import functools
import http.server
from pathlib import Path
import subprocess
import tempfile
import threading

root = Path(__file__).resolve().parents[2]
with tempfile.TemporaryDirectory(prefix="emission-storage-test-") as temporary:
    binary = str(Path(temporary) / "webkit")
    subprocess.run(["swiftc", str(root / "tests/emission-storage/webkit.swift"), "-o", binary], check=True)
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(http.server.SimpleHTTPRequestHandler, directory=temporary))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        result = subprocess.run([binary, str(root / "vendor/playwright-storage/storage.js"), str(root / "tests/emission-storage/roundtrip.js"), f"http://127.0.0.1:{server.server_port}/"], capture_output=True, text=True, timeout=75)
        print(result.stdout, end="")
        print(result.stderr, end="")
        if result.returncode:
            raise SystemExit(result.returncode)
    finally:
        server.shutdown()
