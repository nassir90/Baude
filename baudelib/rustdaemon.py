"""Settings → Rust daemon: this machine's host process as the Rust daemon (rust/, BaudeInternal#583) or Python's.

On: the Rust daemon the Baude site publishes for this machine is downloaded (its feed, baude-daemon.json, says its
version code, size and sha256, as baude-android.json does for the Android app: site/build_shots.py), checked to be that
size and sha256, and `baude-daemon install --follow site --version-code N --checkout <this checkout>` puts it in
~/.local/bin/baude-headless (Python's kept); it then updates itself from the same feed. The running host process is
quit, so the next start (this app's, or ssh's) is the Rust one.
Off: `baude-daemon uninstall` puts Python's back, then the same quit. Chats, Bots and settings carry over both ways: the
two keep the same state folder and socket."""

import hashlib
import json
import os
import platform
import subprocess
import tarfile
import tempfile
import urllib.parse
import urllib.request

from baudelib import bins

HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
# (BAUDE_DAEMON_FEED: another, a test's; the Rust daemon reads the same)
FEED = os.environ.get("BAUDE_DAEMON_FEED") or "https://mpts.ie/apps/baude/baude-daemon.json"
# (where `baude-daemon install` keeps it: XDG_DATA_HOME's, as install.rs's folder())
DAEMON_DIR = os.path.join(os.environ.get("XDG_DATA_HOME") or os.path.join(os.path.expanduser("~"), ".local", "share"),
                          "baude", "daemon")
EXE = os.path.join(DAEMON_DIR, "baude-daemon")
MARK = "# baude-daemon:"  # (the first comment of the launcher `baude-daemon install` writes)


def target():
    """This machine's Rust target triple, as the releases name their files; None: no release builds for it."""
    arch = {"arm64": "aarch64", "aarch64": "aarch64", "x86_64": "x86_64", "amd64": "x86_64"}.get(
        platform.machine().lower())
    system = {"Darwin": "apple-darwin", "Linux": "unknown-linux-gnu"}.get(platform.system())
    return f"{arch}-{system}" if arch and system else None


def on():
    """Whether ~/.local/bin/baude-headless is the Rust daemon's launcher."""
    try:
        with open(bins.path("baude-headless")) as f:
            return MARK in f.read(512)
    except (OSError, UnicodeDecodeError):
        return False


def _get(url):
    return urllib.request.urlopen(urllib.request.Request(url, headers={"Cache-Control": "no-cache",
                                                                       "User-Agent": "baude"}), timeout=60)


def _download(folder):
    """The site's Rust daemon for this machine, unpacked in folder: (its path, its version code)."""
    triple = target()
    if not triple:
        raise RuntimeError(f"no Rust daemon is built for {platform.system()} {platform.machine()}")
    with _get(FEED) as r:
        feed = json.load(r)
    entry = next((d for d in feed.get("daemons", []) if d.get("target") == triple), None)
    if not entry:
        raise RuntimeError(f"the Baude site has no Rust daemon for {triple} yet")
    tarball = os.path.join(folder, "daemon.tar.gz")
    sha, got = hashlib.sha256(), 0
    with _get(urllib.parse.urljoin(FEED, entry["file"])) as r, open(tarball, "wb") as f:
        for chunk in iter(lambda: r.read(1 << 16), b""):
            if got + len(chunk) > entry["size"]:  # (more than it says: not read to the end)
                got = f"more than {entry['size']}"
                break
            f.write(chunk)
            sha.update(chunk)
            got += len(chunk)
    if got != entry["size"] or sha.hexdigest() != str(entry["sha256"]).lower():
        raise RuntimeError(f"the Rust daemon downloaded isn't the one the Baude site lists: {got} of {entry['size']} "
                           f"bytes, sha256 {sha.hexdigest()}")
    with tarfile.open(tarball) as t:
        for m in t.getmembers():  # (Python before 3.12 has no extractall filter: checked by hand)
            if not (m.isfile() or m.isdir()) or os.path.isabs(m.name) or ".." in m.name.split("/"):
                raise RuntimeError(f"{entry['file']} holds {m.name}: not unpacking it")
        t.extractall(folder)
    for root, _dirs, files in os.walk(folder):
        if "baude-daemon" in files:
            return os.path.join(root, "baude-daemon"), entry["versionCode"]
    raise RuntimeError(f"{entry['file']} has no baude-daemon in it")


def _run(*argv):
    done = subprocess.run(argv, capture_output=True, text=True, timeout=120)
    if done.returncode:
        lines = (done.stderr or done.stdout).strip().splitlines()
        raise RuntimeError(lines[-1] if lines else f"{os.path.basename(argv[0])} {argv[1]} failed")
    return done.stdout


def switch(rust):
    """This machine's host process switched to the Rust daemon (rust) or Python's, then quit so the next start is it.
    Raises RuntimeError (or OSError) with what went wrong; blocking: run off the main thread."""
    if rust:
        with tempfile.TemporaryDirectory(prefix="baude-daemon-") as folder:  # (install copies it out)
            exe, code = _download(folder)
            _run(exe, "install", "--follow", "site", "--version-code", str(code), "--checkout", HERE)
    else:
        if not os.access(EXE, os.X_OK):
            raise RuntimeError(f"{EXE} is missing: run `python3 baude_headless.py install` to put Python's back")
        _run(EXE, "uninstall")
    try:  # (no host process running is fine: the next start is the new one)
        subprocess.run([bins.path("baude-headless"), "quit"], capture_output=True, timeout=30)
    except (OSError, subprocess.TimeoutExpired):
        pass
