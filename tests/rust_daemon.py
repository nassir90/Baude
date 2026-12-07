#!/usr/bin/env python3
"""A test script of Baude's, unchanged, with this machine's host process the Rust daemon (BaudeInternal#612): one
started in the test's own process (BAUDE_HOST_IN_PROCESS=1, test_baude's) and one started as a process of its own
(hosts.start_here's, as Record's tests reach it) are the Rust daemon, on the test's own socket and state folder.

    BAUDE_RUST_DAEMON=rust/target/debug/baude-daemon python3 tests/rust_daemon.py tests/test_record.py [ARGS]

tests/rust_daemon_scenes.py is this for tests/screenshots.py, with what its scenes need besides. Each daemon's
started in a process group of its own, stopped as the script ends (or is stopped). The few tests that reach into the
Python host process's own objects (hosts._HERE, serverstate.Session's methods) have nothing to reach here."""
import atexit
import os
import runpy
import signal
import subprocess
import sys
import threading

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.dirname(HERE))

from baudelib import hosts, serverstate, wire  # noqa: E402

EXE = os.path.abspath(os.environ["BAUDE_RUST_DAEMON"])
STARTED = []


def stop():
    """Every daemon started here stopped (their process groups: their agents too)."""
    for p in STARTED:
        try:
            os.killpg(p.pid, signal.SIGTERM)
            p.wait(10)
        except (OSError, subprocess.TimeoutExpired):
            try:
                os.killpg(p.pid, signal.SIGKILL)
            except OSError:
                pass


def start(path, wait):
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


# What's pending: a restart onto the environment a test changed (restart_soon), done before the next window or request
_pending = []


def restart():
    """The Rust daemon started here restarted onto this process's environment now, if a restart's pending."""
    if not _pending:
        return False
    _pending.clear()
    if STARTED and STARTED[-1].poll() is None:
        stop()
        STARTED.clear()
        start(wire.socket_path(), 20)
    return False


# A test that changes the environment the host reads (a fake docker, a kubeconfig, the fake claude's answers) changes
# the Python host process's too, as it's in the test's process. The Rust one's restarted onto it instead: before the
# test's next request to the host (wire.reach) or, with GTK running, on its next idle.
WATCHED = ("BAUDE_", "FAKE_", "KUBECONFIG", "DOCKER_HOST", "PATH", "SHELL", "CLAUDE_CONFIG_DIR", "XDG_")


def _changed(key):
    if STARTED and key.startswith(WATCHED) and not _pending:
        _pending.append(True)
        if "gi.repository.GLib" in sys.modules:
            from gi.repository import GLib
            GLib.idle_add(restart)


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


_reach = wire.reach


def _reach_after_restart(*args, **kwargs):
    if threading.current_thread() is threading.main_thread():
        restart()
    return _reach(*args, **kwargs)


def install():
    """The Rust daemon in place of the Python host process, for what this process runs from now on."""
    _Environ.__setitem__, _Environ.__delitem__ = _setitem, _delitem
    wire.reach = _reach_after_restart
    hosts._in_process = start
    hosts.start_here = lambda wait=20.0, **_: start(wire.socket_path(), wait)  # (one of its own: started, and stopped)
    atexit.register(stop)
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(143))  # (stopped: its daemons stopped with it, by atexit)


if __name__ == "__main__":
    script = sys.argv[1]
    sys.argv = sys.argv[1:]
    sys.path.insert(0, os.path.dirname(os.path.abspath(script)))
    install()
    try:
        runpy.run_path(script, run_name="__main__")
    finally:
        stop()
