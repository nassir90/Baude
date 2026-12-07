#!/usr/bin/env python3
"""A test script of Baude's, unchanged, with this machine's host process the Rust daemon (BaudeInternal#612): one
started in the test's own process (BAUDE_HOST_IN_PROCESS=1, test_baude's) and one started as a process of its own
(hosts.start_here's, as Record's tests reach it) are the Rust daemon, on the test's own socket and state folder.

    BAUDE_RUST_DAEMON=rust/target/debug/baude-daemon python3 tests/rust_daemon.py tests/test_record.py [ARGS]

tests/rust_daemon_scenes.py is this for tests/screenshots.py, with what its scenes need besides. Each daemon's
started in a process group of its own, stopped as the script ends (or is stopped). The few tests that reach into the
Python host process's own objects (hosts._HERE, serverstate.Session's methods) have nothing to reach here.

It's for sandboxes only: HOME is made a folder of the run's own if it's the real one, and a daemon's never started
(nor a socket used) unless its socket folder, and each of BAUDE_RUNTIME_DIR, XDG_RUNTIME_DIR and XDG_*_HOME that's
set, is a temp folder of the run's own (not /tmp itself, nor this machine's host's), and its state folder isn't
under the real HOME. A socket that already answers, from a daemon this script
didn't start, is refused: it could be a real host's."""
import atexit
import os
import pwd
import tempfile
import runpy
import signal
import socket
import subprocess
import sys
import threading

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.dirname(HERE))

from baudelib import hosts, serverstate, wire  # noqa: E402

EXE = os.path.abspath(os.environ["BAUDE_RUST_DAEMON"])
STARTED = []
# Sockets of daemons started here (what may be used again)
OURS = set()
REAL_HOME = os.path.realpath(pwd.getpwuid(os.getuid()).pw_dir)


def _inside(path, folder):
    path = os.path.realpath(path)
    return path == folder or path.startswith(folder.rstrip(os.sep) + os.sep)


# Where the daemon keeps things besides HOME: each, if set, must be a temp folder of the run's own
FOLDERS = ("BAUDE_RUNTIME_DIR", "XDG_RUNTIME_DIR", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_STATE_HOME",
           "XDG_CACHE_HOME")


def _not_own_temp(folder):
    """Why folder isn't a temp folder of the run's own ("" if it is)."""
    folder = os.path.realpath(folder)
    temps = {os.path.realpath(d) for d in ("/tmp", tempfile.gettempdir())}
    if folder in temps:
        return f"{folder} itself, not a folder of the run's own"
    if not any(_inside(folder, t) for t in temps):
        return f"{folder}, not a temp folder"
    if _inside(folder, os.path.realpath(f"/tmp/baude-{os.getuid()}")):
        return f"{folder}, this machine's host's"
    return ""


def unsandboxed(path):
    """Why a daemon mustn't be started (or reached) on socket path with this environment; "" if it's a sandbox's."""
    home = os.path.realpath(os.path.expanduser("~"))
    if _inside(home, REAL_HOME):
        return f"HOME is the real one ({home})"
    why = _not_own_temp(os.path.dirname(path))
    if why:
        return f"the socket folder is {why}"
    for name in FOLDERS:
        why = os.environ.get(name) and _not_own_temp(os.environ[name])
        if why:
            return f"{name} is {why}"
    if _inside(serverstate.state_home(), REAL_HOME):
        return f"the state folder {serverstate.state_home()} is under the real HOME"
    return ""


def stop():
    """Every daemon started here stopped (their process groups: their agents too)."""
    for p in STARTED:
        # (its group signalled only while its leader's unreaped: once reaped, the group's number can be another's)
        if p.poll() is not None:
            continue
        try:
            os.killpg(p.pid, signal.SIGTERM)
        except OSError:
            continue
        try:
            p.wait(10)
        except subprocess.TimeoutExpired:
            try:
                os.killpg(p.pid, signal.SIGKILL)
            except OSError:
                pass
            p.wait()


def listening(path):
    """Does anything take a connection on socket path (a host of any kind, answering or not)?"""
    with socket.socket(socket.AF_UNIX) as s:
        try:
            s.connect(path)
            return True
        except OSError:
            return False


def refuse(why):
    """The run stopped (from any thread): it isn't a sandbox's."""
    print(f"tests/rust_daemon.py: {why}", file=sys.stderr, flush=True)
    stop()
    os._exit(2)


def start(path, wait):
    """hosts._in_process's stand-in: the Rust daemon started on path (once), with this process's environment."""
    why = unsandboxed(path)
    if why:
        refuse(f"refused to start the Rust daemon on {path}: {why}")
    if path not in OURS and listening(path):
        refuse(f"refused {path}: something already answers there, not a daemon this script started (a real "
               "host's?)")
    if not wire.wait_for_socket(path, 0.1):
        OURS.add(path)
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
    """The Rust daemon in place of the Python host process, for what this process runs from now on (HOME a folder of
    the run's own, if it's the real one)."""
    if _inside(os.path.expanduser("~"), REAL_HOME):
        os.environ["HOME"] = tempfile.mkdtemp(prefix="rd-home-")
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
