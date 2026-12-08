"""Steps run against daemons in one sandbox: a request sent on a connection, the answers carrying its req and the
events that came meanwhile collected. record.py drives it from scenarios.py; run.py from a case's steps."""
import json
import os
import re
import subprocess
import sys
import time

import cases
import sandbox

TIMEOUT = 20


class Driver:
    def __init__(self, command, label="c", sandboxed=None, checkout=None, commands=None):
        self.command = command
        self.commands = commands or {}  # (a daemon's own, by its name: run.py --beta-daemon's)
        self.sb = sandboxed or sandbox.Sandbox(label)
        self.daemons, self.conns, self.reqs = {}, {}, 0
        self.names = cases.Names({"$SB": self.sb.root, "$RUN": self.sb.run})
        for real in (self.sb.root, self.sb.run) if sys.platform == "darwin" else ():  # (macOS's /private/var/...
            self.names.paths.insert(0, ("/private" + real, "$SB" if real == self.sb.root else "$RUN"))  # for the same)
        for real in (self.sb.root, "/private" + self.sb.root):  # (claude's projects/ folder name for a path in it)
            self.names.paths.append((re.sub(r"[^A-Za-z0-9]", "-", real), "$SB_DASHED"))
        self.names.paths.append((checkout or sandbox.ROOT, "$CHECKOUT"))
        commit = subprocess.run(["git", "-C", checkout or sandbox.ROOT, "rev-parse", "HEAD"], capture_output=True,
                                text=True).stdout.strip()
        if commit:  # (the daemon's own commit, whole and as its first 12)
            self.names.paths += [(commit, "$COMMIT"), (commit[:12], "$COMMIT12")]
        self.names.paths.extend((real, label) for label, real in sandbox.machine_names().items())
        self.names.exact = {sandbox.socket.gethostname(): "$hostname"}
        self.names.back["$hostname"] = sandbox.socket.gethostname()
        self.names.paths.sort(key=lambda p: -len(p[0]))
        self.steps, self.late = [], []

    def files(self):
        """What the daemons left on disk now, as files_seen.snapshot says it."""
        import files_seen
        states = {n: os.path.join(self.sb.xdg["data"], "baude", n) for n in ("alpha", "beta")}
        return files_seen.snapshot(self.sb, states)

    def setup(self, names):
        for n in names:
            sandbox.SETUPS[n](self.sb)
        if self.sb.checkout:  # (the daemon's checkout the sandbox's clone: its commit the daemon's)
            commit = subprocess.run(["git", "-C", self.sb.checkout, "rev-parse", "HEAD"], capture_output=True,
                                    text=True).stdout.strip()
            self.names.paths[:0] = [(commit, "$COMMIT"), (commit[:12], "$COMMIT12")]
        if getattr(self.sb, "ollama_host", None):  # (its port: another each run)
            self.names.paths.insert(0, (self.sb.ollama_host, "$OLLAMA"))

    def daemon(self, name="alpha"):
        if name not in self.daemons:
            self.daemons[name] = self.sb.start(self.commands.get(name, self.command), name)
        return self.daemons[name]

    def conn(self, daemon="alpha", conn="main"):
        key = (daemon, conn)
        if key not in self.conns:
            self.conns[key] = sandbox.Client(self.daemon(daemon)[1])
        return self.conns[key]

    def drop(self, daemon="alpha", conn="main"):
        if (c := self.conns.pop((daemon, conn), None)) is not None:
            c.close()

    def stop_daemon(self, name="alpha"):
        for key in [k for k in self.conns if k[0] == name]:
            self.drop(*key)
        if (d := self.daemons.pop(name, None)) is not None:
            self.sb.stop(d[0])
        self.steps.append({"daemon": name, "conn": "main", "send": {"op": "_stop_daemon"}, "answers": [],
                           "events": [], "wait": {"answers": 0}})

    def fixture(self, name, daemon="alpha"):
        """A change to the sandbox between steps (sandbox.FIXTURES), kept as a step ({"op": "_fixture"})."""
        sandbox.FIXTURES[name](self.sb)
        self.steps.append({"daemon": daemon, "conn": "main", "send": {"op": "_fixture", "name": name}, "answers": [],
                           "events": [], "wait": {"answers": 0}})

    def bind_file(self, path, daemon="alpha", conn="main"):
        """A JSON file the sandbox's processes wrote (a task's script: its run's id and token), waited for, its values
        taken as placeholders so later steps can send them; kept as a step ({"op": "_bind_file"}) whose answer is it."""
        real = self.names.denorm(path)
        deadline = time.time() + TIMEOUT
        while not os.path.exists(real) and time.time() < deadline:
            time.sleep(0.1)
        with open(real) as f:
            got = json.load(f)
        self.steps.append({"daemon": daemon, "conn": conn, "send": {"op": "_bind_file", "path": self.names.norm(real)},
                           "answers": [self.names.norm(got)], "events": [], "wait": {"answers": 1}})
        return got

    def step(self, send, daemon="alpha", conn="main", answers=None, until=None, quiet=0.6, timeout=TIMEOUT,
             normalised=False, req=True, want=None):
        """send (as this run's values, or normalised: a case's) on conn; its answers and the events meanwhile.
        answers: how many to wait for (None: at least one, then quiet seconds of nothing more); until: an event's
        signature to wait for too. The step is kept (normalised) in self.steps; its answers returned as they came."""
        c = self.conn(daemon, conn)
        msg = self.names.denorm(send) if normalised else dict(send)
        if "req" not in msg and msg.get("op") != "ping" and req and not (normalised and "req" not in send):
            self.reqs += 1
            msg["req"] = self.reqs
        req = msg.get("req")
        c.send(msg)
        got, events, start, last = [], [], time.time(), time.time()
        seen_until = until is None
        while time.time() - start < timeout:
            new = c.pump(0.1)
            for other in self.conns.values():
                if other is not c:
                    for m in other.pump(0):
                        if m.get("op") not in cases.IGNORED_EVENTS:
                            events.append(m)
            for m in new:
                if m.get("op") in cases.IGNORED_EVENTS:
                    continue
                last = time.time()
                if req is not None and m.get("req") == req:
                    got.append(m)
                elif m.get("req") is not None:
                    self.late.append(m)
                else:
                    events.append(m)
                    if until is not None and cases.signature(m) == until:
                        seen_until = True
            if not seen_until:
                continue
            if answers is not None:
                if len(got) >= answers and time.time() - last >= min(quiet, 0.3):
                    break
            elif (got or req is None) and time.time() - last >= quiet:
                break
            elif not got and time.time() - start >= quiet * 4 and answers == 0:
                break
        norm_send = send if normalised else self.names.norm_send(msg)
        shapes = want or ()
        self.steps.append({"daemon": daemon, "conn": conn, "send": norm_send,
                           "answers": [self.names.norm(m, shape=shapes[i] if i < len(shapes) else None)
                                       for i, m in enumerate(got)],
                           "events": [self.names.norm(m, local={}) for m in events],  # (as they came)
                           "wait": {"answers": len(got), "quiet": quiet, **({"until": until} if until else {}),
                                    **({"timeout": timeout} if timeout != TIMEOUT else {})}})
        if os.environ.get("CONTRACT_TRACE"):
            print(f">> {daemon}/{conn} {str(msg)[:200]}", file=sys.stderr)
            for m in got:
                print(f"   << {str(m)[:400]}", file=sys.stderr)
            print(f"   events {sorted({cases.signature(e) for e in self.steps[-1]['events']})}", file=sys.stderr)
        return got, events

    def close(self, keep=False):
        for c in self.conns.values():
            c.close()
        self.sb.close(keep)
