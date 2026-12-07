"""Settings → Rust daemon: this machine's host process as the Rust daemon (rust/, BaudeInternal#583) or Python's.

On: the Rust daemon already installed here is used, else the newest rust-* release's daemon for this machine is
downloaded; `baude-daemon install --follow release --checkout <this checkout>` puts it in ~/.local/bin/baude-headless
(Python's kept), and the running host process is quit, so the next start (this app's, or ssh's) is the Rust one.
Off: `baude-daemon uninstall` puts Python's back, then the same quit. Chats, Bots and settings carry over both ways: the
two keep the same state folder and socket."""

import json
import os
import platform
import subprocess
import tarfile
import tempfile
import urllib.request

from baudelib import bins

HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
REPO = "nassir90/Baude"
DAEMON_DIR = os.path.join(os.path.expanduser("~"), ".local", "share", "baude", "daemon")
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


def _download():
    """The newest rust-* release's daemon for this machine, unpacked in a temporary folder: its path."""
    triple = target()
    if not triple:
        raise RuntimeError(f"no Rust daemon is built for {platform.system()} {platform.machine()}")
    with urllib.request.urlopen(f"https://api.github.com/repos/{REPO}/releases?per_page=30", timeout=30) as r:
        releases = json.load(r)
    # (the newest published: GitHub lists releases by their tag's commit, not by when they came out)
    found = sorted(((rel.get("published_at") or "", asset) for rel in releases
                    if rel.get("tag_name", "").startswith("rust-") for asset in rel.get("assets", [])
                    if asset.get("name", "").startswith("baude-daemon-")
                    and asset.get("name", "").endswith(f"-{triple}.tar.gz")), key=lambda f: f[0], reverse=True)
    if not found:
        raise RuntimeError(f"no release has a Rust daemon for {triple} yet")
    asset = found[0][1]
    name = asset["name"]
    folder = tempfile.mkdtemp(prefix="baude-daemon-")
    tarball = os.path.join(folder, name)
    urllib.request.urlretrieve(asset["browser_download_url"], tarball)
    with tarfile.open(tarball) as t:
        for m in t.getmembers():  # (Python before 3.12 has no extractall filter: checked by hand)
            if not (m.isfile() or m.isdir()) or os.path.isabs(m.name) or ".." in m.name.split("/"):
                raise RuntimeError(f"{name} holds {m.name}: not unpacking it")
        t.extractall(folder)
    for root, _dirs, files in os.walk(folder):
        if "baude-daemon" in files:
            return os.path.join(root, "baude-daemon")
    raise RuntimeError(f"{name} has no baude-daemon in it")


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
        exe = EXE if os.access(EXE, os.X_OK) else _download()
        _run(exe, "install", "--follow", "release", "--checkout", HERE)
    else:
        if not os.access(EXE, os.X_OK):
            raise RuntimeError(f"{EXE} is missing: run `python3 baude_headless.py install` to put Python's back")
        _run(EXE, "uninstall")
    try:  # (no host process running is fine: the next start is the new one)
        subprocess.run([bins.path("baude-headless"), "quit"], capture_output=True, timeout=30)
    except (OSError, subprocess.TimeoutExpired):
        pass
