#!/usr/bin/env python3
"""tests/screenshots.py's scenes, unchanged, with this machine's host process the Rust daemon instead of the Python one
in this process: what shows Baude's desktop app works against it (BaudeInternal#612). Run it and screenshots.py into
two folders and compare them (tests/rust_daemon_compare.py).

    BAUDE_RUST_DAEMON=rust/target/debug/baude-daemon xvfb-run python3 tests/rust_daemon_scenes.py [-k NAME] --out DIR

Everything's test_baude's throwaway setup (temp HOME, XDG and runtime folders, the fake claude, no ssh); the daemon is
started on that setup's socket and state folder, in a process group of its own, and stopped as this ends. The few
scenes that reach into the Python host process's own objects (hosts._HERE: a restart held, its blockers) have nothing
to reach here, and are said to be so. A scene that changes the environment the host reads restarts the Rust daemon onto
it (the Python one, in this process, reads it as it changes)."""
import atexit
import os
import signal
import subprocess
import sys
import threading

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.dirname(HERE))

import screenshots  # noqa: E402  (test_baude's throwaway environment, set as it's imported)
from baudelib import hosts, serverstate, wire  # noqa: E402

EXE = os.path.abspath(os.environ["BAUDE_RUST_DAEMON"])
STARTED = []


def _stop():
    for p in STARTED:
        try:
            os.killpg(p.pid, signal.SIGTERM)
            p.wait(10)
        except (OSError, subprocess.TimeoutExpired):
            try:
                os.killpg(p.pid, signal.SIGKILL)
            except OSError:
                pass


def _rust_daemon(path, wait):
    """hosts._in_process's stand-in: the Rust daemon started on path (once), with this process's environment."""
    if not wire.wait_for_socket(path, 0.1):
        os.makedirs(serverstate.state_home(), exist_ok=True)
        log = open(os.path.join(serverstate.state_home(), "rust-daemon.log"), "ab")
        STARTED.append(subprocess.Popen(
            [EXE, "serve", "--socket", path, "--state", serverstate.state_home(), "--no-menu-bar",
             "--exit-after-hours", "0"], env=dict(os.environ), stdin=subprocess.DEVNULL, stdout=log, stderr=log,
            start_new_session=True))
        print(f"host process: the Rust daemon, pid {STARTED[-1].pid}", flush=True)
    return wire.wait_for_socket(path, wait)


# A scene that changes the environment the host reads (a fake docker, a kubeconfig, the fake claude's answers) changes
# the Python host process's too, as it's in this process. The Rust one's restarted onto it instead, once the scene's
# code has set it (on GTK's next idle), as a host restarted would be: Baude reconnects as it does to any.
WATCHED = ("BAUDE_", "FAKE_", "KUBECONFIG", "DOCKER_HOST", "PATH", "SHELL", "CLAUDE_CONFIG_DIR", "XDG_")
_pending = []


def _restart():
    if not _pending:
        return False
    _pending.clear()
    if STARTED and STARTED[-1].poll() is None:
        _stop()
        STARTED.clear()
        _rust_daemon(wire.socket_path(), 20)
    return False


def _changed(key):
    if STARTED and key.startswith(WATCHED) and not _pending:
        from gi.repository import GLib
        _pending.append(GLib.idle_add(_restart))


_Environ = type(os.environ)
_set, _del = _Environ.__setitem__, _Environ.__delitem__


def _setitem(self, key, value):
    before = self.get(key) if self is os.environ else None
    _set(self, key, value)
    if self is os.environ and before != value:
        _changed(key)


def _delitem(self, key):
    _del(self, key)
    if self is os.environ:
        _changed(key)


_Environ.__setitem__, _Environ.__delitem__ = _setitem, _delitem
_window = screenshots.T.App.window


def _window_after_restart(self, *args, **kwargs):
    """A scene's window made once the daemon's restarted onto what the last scene set (or put back): restarted on an
    idle, it'd stop under the new window's chat as it starts."""
    _restart()
    return _window(self, *args, **kwargs)


screenshots.T.App.window = _window_after_restart
_reach = wire.reach


def _reach_after_restart(*args, **kwargs):
    """A scene's own request to the host (scenes_telemetry's ask: chats started after it set their answers) made once
    the daemon's restarted onto it too."""
    if threading.current_thread() is threading.main_thread():
        _restart()
    return _reach(*args, **kwargs)


wire.reach = _reach_after_restart
hosts._in_process = _rust_daemon
atexit.register(_stop)
signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))  # (stopped: its daemon stopped with it, by atexit)

if __name__ == "__main__":
    try:
        screenshots.main()
    finally:
        _stop()
