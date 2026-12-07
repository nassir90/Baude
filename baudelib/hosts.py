"""A head's way to a host process (baude_headless.py): this machine's, started if it isn't running, or another
machine's over ssh. For the command-line
heads, baude_oneshot.py and baude_headless.py's own commands; Baude has its own (client.Network)."""
import os
import signal
import subprocess
import sys
import time

from baudelib import wire, wording
from baudelib.serverstate import lock_path, running_pid, state_home

HEADLESS = os.path.join(os.path.dirname(os.path.dirname(os.path.realpath(__file__))), "baude_headless.py")


def host_command():
    """What starts this machine's host process: ~/.local/bin/baude-headless if another daemon's installed there (the
    Rust one's launcher, `baude-daemon install`, which Baude's bins leave as they are), else this checkout's
    baude_headless.py."""
    from baudelib import bins
    text, ours = bins._read("baude-headless")
    if text is not None and not ours and text.startswith("#!/bin/sh\n# baude-daemon:") and \
            os.access(bins.path("baude-headless"), os.X_OK):
        return [bins.path("baude-headless")]
    return [sys.executable, HEADLESS]


def start_here(wait=20.0, follow_checkout=True, auto_update=False):
    """This machine's host process, started if it isn't running (in a process of its own, which goes on after this
    one: its output in its state folder's host.log; one started meanwhile by another head is found, as there's one
    each). False if none's there after wait seconds. follow_checkout: its updater restarts it onto what's checked out,
    which this machine's Baude keeps up to date (Baude's way; False: it fetches and fast-forwards the checkout itself,
    for a machine with no Baude on it, connect's); auto_update: its updater's on whatever this machine's Baude
    settings say (--auto-update)."""
    path = wire.socket_path()
    if wire.wait_for_socket(path, 0.2):
        return True
    if os.environ.get("BAUDE_HOST_IN_PROCESS") == "1":  # (the tests': one in this process, gone with it)
        return _in_process(path, wait)
    if (pid := running_pid()) is not None:  # (running, but its socket's gone, its folder taken away: listening again)
        try:
            os.kill(pid, signal.SIGUSR1)
        except OSError:
            pass
        if wire.wait_for_socket(path, 5):
            return True
        if _wedged(pid):  # (there, past its start, not stopping, and not answering: one started now would only find
            return False  # it there and go; a head offers to end it instead, wedged_pid, restart_wedged)
    os.makedirs(state_home(), exist_ok=True)
    with open(os.path.join(state_home(), "host.log"), "ab") as log:
        subprocess.Popen([*host_command(), "serve", *(["--follow-checkout"] if follow_checkout else []),
                          *(["--auto-update"] if auto_update else [])],
                         stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=log, start_new_session=True)
    return wire.wait_for_socket(path, wait)


STARTING_S = 60  # (a host process this new may still be starting: its lock's taken long before it listens)


def _wedged(pid):
    """Is pid this machine's host process, there (holding its lock) STARTING_S or more, not stopping (its agents'
    grace: .stopping), and not answering on its socket?"""
    if pid is None or running_pid() != pid:
        return False
    state = state_home()
    if os.path.exists(os.path.join(state, ".stopping")):
        return False
    try:
        since = os.path.getmtime(lock_path(state))  # (written as it took the lock: its pid)
    except OSError:
        return False
    return time.time() - since >= STARTING_S and not wire.wait_for_socket(wire.socket_path(), 0.5)


def wedged_pid():
    """This machine's host process, if it's wedged (_wedged): its pid, for a head to offer to end it and start
    another (restart_wedged); else None."""
    pid = running_pid()
    return pid if _wedged(pid) else None


def restart_wedged(pid, grace=10.0):
    """A wedged host process (wedged_pid) ended and another started: told to end (SIGTERM, its process group, its
    agents with it, as it leads one), killed (SIGKILL) if it's still there grace seconds on, as a host's own stop
    gives its agents (serverrun.GRACE_S); then start_here's. True once the new one answers."""
    if not _wedged(pid):  # (gone, replaced, or answering again meanwhile: the one there now's found, or started)
        return start_here()
    for sig, wait in ((signal.SIGTERM, grace), (signal.SIGKILL, 2.0)):
        try:
            os.killpg(pid, sig)
        except OSError:
            try:
                os.kill(pid, sig)
            except OSError:
                pass
        end = time.monotonic() + wait
        while running_pid() == pid and time.monotonic() < end:
            time.sleep(0.1)
        if running_pid() != pid:
            break
    return start_here()


def log_path():
    return os.path.join(state_home(), "host.log")


def reach(dest=None, member=None):
    """(channel, info) for a host process: another machine's over ssh (dest: an alias, a host, user@host; its
    ~/.local/bin/baude-headless), a member of the mesh through this machine's (member: its id), else this machine's,
    started if need be (inside a task's run: the host running it, BAUDE_SOCKET). OSError if it can't be."""
    if dest:
        return wire.connect_ssh(dest)
    if os.environ.get("BAUDE_SOCKET") and os.environ.get("BAUDE_TASK_RUN"):
        return wire.connect_mesh(member, os.environ["BAUDE_SOCKET"]) if member else \
            wire.connect_local(os.environ["BAUDE_SOCKET"])
    if not start_here():
        raise OSError(wording.say("host_status.none_started", log=log_path()))
    return wire.connect_mesh(member) if member else wire.connect_local()


_HERE = []


def _in_process(path, wait):
    """(BAUDE_HOST_IN_PROCESS=1, the tests') This machine's host process in this one, on a thread: as one started
    would be, its claudes this process's children."""
    import threading
    from baudelib.server import Server
    from baudelib.serverstate import AlreadyRunning
    if not _HERE:
        try:
            server = Server(socket_path=path, log=lambda _text: None)
        except AlreadyRunning:
            return wire.wait_for_socket(path, wait)
        _HERE.append(server)
        threading.Thread(target=server.serve_forever, daemon=True, name="host-in-process").start()
    return wire.wait_for_socket(path, wait)
