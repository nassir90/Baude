"""How many ssh logins the mesh's retrying links start an hour (bench, not a test): links straight to members found
(mesh.Found) and links made from here (mesh.Out), whose names fail as a laptop away from home sees them (a guessed
name.local that doesn't resolve, a refused login, a host key that doesn't match, a machine that doesn't answer), while
this machine's network changes every few minutes. The real Found and Out run, on their own threads, with time sped up
(SCALE); wire.reach is faked, and counts a login for every name it's asked to reach.

    python3 tests/bench_mesh_retries.py [hours] [minutes between network changes]
"""
import os
import sys
import threading
import time
import types

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from baudelib import mesh, wire  # noqa: E402

SCALE = 600  # (virtual seconds a real one)
_t0 = time.monotonic()


def now():
    return (time.monotonic() - _t0) * SCALE


class Fast(threading.Event):
    def wait(self, timeout=None):
        return super().wait(None if timeout is None else timeout / SCALE)


ERRORS = {
    "a.local": "ssh: Could not resolve hostname a.local: nodename nor servname provided, or not known",
    "b.local": "ssh: Could not resolve hostname b.local: nodename nor servname provided, or not known",
    "c.local": "ssh: Could not resolve hostname c.local: nodename nor servname provided, or not known",
    "b-host": "user@b-host: Permission denied (publickey).",
    "c-host": "ssh: connect to host c-host port 22: Operation timed out",
    "d-host": "Host key verification failed.",
    "e-host": "ssh: connect to host e-host port 22: Connection refused",
}
FOUND = {"member-a": ["a.local"], "member-b": ["b-host", "b.local"], "member-c": ["c.local", "c-host"]}
OUTS = ["d-host", "e-host"]
spawns = []


def reach(where, timeout=0):
    spawns.append((now(), where["dest"]))
    raise OSError(ERRORS[where["dest"]])


class Sim:
    """What Found and Out ask of the mesh, and Mesh's own network_changed and backoff_of."""

    def __init__(self):
        self.lock, self.refused, self.outs, self.found, self.backoffs = threading.RLock(), set(), [], {}, {}
        self.running = True

    def name_of(self, member):
        return member

    def wants(self, member, found=None):
        return self.running

    def wheres(self, member):
        return [{"via": "ssh", "dest": d, "strict": True} for d in FOUND[member]]

    def changed(self):
        pass

    def save(self):
        pass

    def log(self, line):
        pass

    def unfound(self, found):
        pass

    network_changed = mesh.Mesh.network_changed
    if hasattr(mesh.Mesh, "backoff_of"):
        backoff_of = mesh.Mesh.backoff_of


def run(hours, every_min):
    mesh.time = types.SimpleNamespace(monotonic=now, time=time.time, sleep=time.sleep)
    if hasattr(mesh, "backoff"):
        mesh.backoff.time = mesh.time
    wire.reach = reach
    m = Sim()
    links = []
    for k, dests in FOUND.items():
        f = mesh.Found(m, k, m.wheres(k))
        f.wake = Fast()
        m.found[k] = f
        links.append(f)
    for d in OUTS:
        o = mesh.Out(m, {"via": "ssh", "dest": d, "strict": True})
        o.wake = Fast()
        m.outs.append(o)
        links.append(o)
    for x in links:
        threading.Thread(target=x._run, daemon=True).start()
    end, changes, nxt = hours * 3600, 0, every_min * 60 if every_min else None
    while now() < end:
        if nxt is not None and now() >= nxt:
            m.network_changed("the network changed")
            changes, nxt = changes + 1, nxt + every_min * 60
        time.sleep(0.002)
    m.running = False
    for x in links:
        x.stop()
    per = {}
    for _t, d in spawns:
        per[d] = per.get(d, 0) + 1
    print(f"{hours} h, a network change every {every_min} min ({changes}): {len(spawns)} ssh logins, "
          f"{len(spawns) / hours:.1f} an hour")
    for d in sorted(per):
        print(f"  {d:8} {per[d] / hours:6.1f} an hour  ({ERRORS[d].split(': ', 1)[-1][:50]})")


if __name__ == "__main__":
    run(float(sys.argv[1]) if len(sys.argv) > 1 else 4, float(sys.argv[2]) if len(sys.argv) > 2 else 5)
