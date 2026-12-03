"""A host's health, as its heads show it (the light at a window's top left, BaudeInternal#521, #537): what's wrong on
this machine now (memory pressure, disk pressure), whether its last run was OOM killed, and the memory it and its
agents take. Looked at again every LOOK_S on a thread of its own; the server told when it changes (changed)."""
import glob
import json
import os
import re
import shutil
import subprocess
import sys
import threading
import time

from baudelib import telemetry

LOOK_S = 15
DISK_LOW = 1 << 30  # (bytes free where the host keeps its state, below which: disk pressure)
STALL_PRESSURE = 10.0  # (Linux PSI: the share of the last 10 s some task stalled on memory, from which: pressure)
BEAT = "heartbeat.json"  # (in the state folder while it runs: {pid, at}; a clean stop takes it away)


class Health:
    def __init__(self, state_dir, changed=lambda: None, log=lambda _t: None):
        self.state_dir, self.changed, self.log = state_dir, changed, log
        self.stopped = threading.Event()
        self.items, self.memory, self.lock = [], {}, threading.Lock()
        self.watch = []  # (looked at with it, each LOOK_S: usagealerts.UsageAlerts.look)
        self.oom = None  # ({"at": when it was killed} if the run before this one was: worked out on its thread, start)
        self.was = self.previous_beat()  # (read before this run's own is written over it)
        self.beat()

    def start(self, pids=lambda: []):
        """Looked at every LOOK_S till stop(), pids() the agents' process ids now."""
        self.pids = pids
        threading.Thread(target=self._run, daemon=True, name="health").start()

    def _run(self):
        try:  # (journalctl, dmesg: slow at times; not in the host's start)
            self.oom = self.last_run_killed()
        except Exception as e:  # noqa: BLE001
            self.log(f"health: {type(e).__name__}: {e}")
        while True:
            for look in (self.look, *self.watch):
                try:
                    look()
                except Exception as e:  # noqa: BLE001 (looked at again next time)
                    self.log(f"health: {type(e).__name__}: {e}")
            if self.stopped.wait(LOOK_S):
                return
            self.beat()

    def stop(self):
        """A clean stop: the heartbeat taken away, so the next start knows this run wasn't killed."""
        self.stopped.set()
        try:
            os.remove(os.path.join(self.state_dir, BEAT))
        except OSError:
            pass

    def beat(self):
        path = os.path.join(self.state_dir, BEAT)
        try:
            with open(path + ".tmp", "w") as f:
                json.dump({"pid": os.getpid(), "at": time.time()}, f)
            os.replace(path + ".tmp", path)
        except OSError:  # (a full disk, say: disk pressure says so)
            pass

    def look(self):
        items = []
        mem = telemetry.memory()
        if mem.get("memory_pressure") in ("warning", "critical") or (mem.get("memory_stall") or 0) >= STALL_PRESSURE:
            items.append({"kind": "memory", "level": mem.get("memory_pressure") or "warning"})
        try:
            free = shutil.disk_usage(self.state_dir).free
            if free < DISK_LOW:
                items.append({"kind": "disk", "free": free})
        except OSError:
            pass
        if self.oom is not None:
            items.append({"kind": "oom", **self.oom})
        memory = {"total": mem.get("memory_total"), "host": rss([os.getpid()]),
                  "agents": rss(list(getattr(self, "pids", lambda: [])()))}
        with self.lock:
            changed = [(i["kind"], i.get("level"), i.get("at")) for i in items] != \
                [(i["kind"], i.get("level"), i.get("at")) for i in self.items]
            self.items, self.memory = items, memory
        if changed:
            self.changed()

    def seen(self, kind):
        """A head's said it's been seen: an OOM kill's report goes (the others go as they stop being true)."""
        if kind == "oom" and self.oom is not None:
            with self.lock:
                self.oom = None
            self.look()

    def state(self):
        with self.lock:
            return {"items": list(self.items), "memory": dict(self.memory)}

    def previous_beat(self):
        try:
            with open(os.path.join(self.state_dir, BEAT)) as f:
                beat = json.load(f)
            return int(beat["pid"]), float(beat["at"])
        except (OSError, ValueError, KeyError, TypeError):
            return None

    def last_run_killed(self):
        """Was the run before this one killed for memory (its heartbeat left, and the system says it killed it)? Its
        time, else None."""
        if self.was is None:
            return None
        pid, at = self.was
        if pid == os.getpid():
            return None
        return {"at": at} if oom_killed(pid, at) else None


def oom_killed(pid, since):
    """Did the system kill pid for memory, from about since on (macOS: a JetsamEvent report naming it; Linux: the
    kernel's OOM killer's line for it)?"""
    if sys.platform == "darwin":
        for path in glob.glob("/Library/Logs/DiagnosticReports/JetsamEvent-*.ips") + \
                glob.glob(os.path.expanduser("~/Library/Logs/DiagnosticReports/JetsamEvent-*.ips")):
            try:
                if os.path.getmtime(path) < since - 60:
                    continue
                with open(path, errors="replace") as f:
                    f.readline()  # (the report's header, a line of JSON of its own)
                    body = json.loads(f.read())
            except (OSError, ValueError):
                continue
            if any(p.get("pid") == pid and p.get("reason") for p in body.get("processes") or [] if isinstance(p, dict)):
                return True
        return False
    for cmd in (["journalctl", "-k", "--no-pager", "-q", "--since", f"@{int(since - 60)}"], ["dmesg"]):
        try:
            out = subprocess.run(cmd, capture_output=True, text=True, timeout=10).stdout
        except (OSError, subprocess.TimeoutExpired):
            continue
        if re.search(rf"Killed process {pid}\b|oom-kill.*pid={pid}\b", out):
            return True
    return False


def rss(pids):
    """The memory pids take now, in bytes (resident), all told; None if it can't be told."""
    pids = [p for p in pids if isinstance(p, int) and p > 0]
    if not pids:
        return 0
    try:
        out = subprocess.run(["ps", "-o", "rss=", "-p", ",".join(map(str, pids))], capture_output=True, text=True,
                             timeout=5).stdout
        return sum(int(x) for x in out.split() if x.isdigit()) * 1024
    except (OSError, subprocess.TimeoutExpired, ValueError):
        return None
