#!/usr/bin/env python3
"""Our host beside the Rust one: two copies of one made-up data folder, the same lines said to both, every line back and
every file after compared, with ids, times and paths made alike.

    python3 -I test/host.py                  # every check of test/hosts/*.py
    python3 -I test/host.py core listing     # an area's, or one by its name (or AREA/NAME)
    python3 -I test/host.py --say '{"op":"hello"}' '{"op":"accounts","what":"list"}'     # these lines, what differs

A check is a function in test/hosts/AREA.py: `def renamed(t): "a chat's new name is kept"; t.ask("rename", session=t.id("clock"), title="New")`.
`t.ask` says it to both and compares the answers (`but=["server.pid"]`: known to differ, say why beside it); `t.told()` compares what
each said since without being asked; `t.files("sessions")` the files under that of the data folder; `t.eq(what, rust, ours)`
anything else. `t.new()` is another connection to both. BAUDE_DAEMON names our program (.tmp/baude-daemon).

    BAUDE_RUST=.tmp/reference-bins/operators/baude-daemon python3 -I test/host.py access      # beside the Rust host with operators

The Rust host is from before operators (docs/operators-design.md) unless BAUDE_RUST names one that has them. An area whose file
says `OPERATORS = True` is left out beside the older one.
"""
import contextlib, importlib, inspect, json, os, pathlib, re, secrets, shutil, signal, socket, string, subprocess, sys, time

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import rig

# (a check that needs its classes imports this very module)
sys.modules.setdefault("host", sys.modules[__name__])

OURS = rig.DAEMON if os.environ.get("BAUDE_DAEMON") else rig.TOP / ".tmp/baude-daemon"
RUST = pathlib.Path(os.environ.get("BAUDE_RUST") or rig.BINS / "baude-daemon").resolve()
OPERATORS = "BAUDE_RUST" in os.environ
UUID = re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
# Said by ours alone, beside a Rust host from before operators.
NEW = {"takes_files", "cost", "unpriced"} if OPERATORS else {"cost", "unpriced", "operator", "shares", "can", "profile", "policy", "sandbox", "only", "takes_files"}
# When something was, or how long it took: the same if both say one.
TIMES = {"pid", "took", "mtime", "updated", "said", "created", "at", "since", "started", "ended_at", "used", "uptime", "cpu", "rss", "memory", "free", "elapsed"}
NONE = object()


class Side:
    """One of the two hosts, on a copy of the folder of its own."""

    def __init__(self, name, exe, template, info, **env):
        self.name, self.ids, self.p = name, {}, None
        self.root = rig.TMP / ("bb-" + "".join(secrets.choice(string.ascii_letters + string.digits) for _ in range(8)))
        subprocess.run(["/bin/cp", *(["-Rpc"] if rig.MAC else ["-a", "--reflink=auto"]), str(template), str(self.root)], check=True)
        rig.moved(self.root, info, 9)
        self.env, self.exe = {**rig.env_of(self.root), **{k: v.replace("ROOT", str(self.root)) for k, v in env.items()}}, exe
        self.data = self.root / "data/baude/server"
        self.start()

    def start(self):
        self.log = open(self.root / "host.log", "a+")
        began = time.time()
        args = list(map(str, rig.boxed(self.root, [self.exe, "serve", *getattr(self, "args", ("--name", "Workshop"))])))
        if "/usr/bin/bwrap" in args:
            # (a check that's killed half way takes its hosts with it)
            args.insert(args.index("/usr/bin/bwrap") + 1, "--die-with-parent")
            args[args.index("--") + 1:args.index("--") + 1] = ["/usr/bin/setpriv", "--pdeathsig", "KILL"]
        self.p = subprocess.Popen(args, env=self.env, cwd=self.env["HOME"], stdin=subprocess.DEVNULL, stdout=self.log, stderr=self.log, start_new_session=True)
        self.first = Conn(self)
        self.took = time.time() - began

    def end(self):
        if self.p and self.p.poll() is None:
            try:
                # (one that was told to quit already is on its way)
                with contextlib.suppress(OSError):
                    self.first.send({"op": "quit"})
                try:
                    self.p.wait(5)
                except subprocess.TimeoutExpired:
                    # (one that started again since: that connection went with the one before)
                    with contextlib.suppress(OSError, SystemExit):
                        Conn(self).send({"op": "quit"})
                    self.p.wait(10)
            except subprocess.TimeoutExpired:
                os.killpg(self.p.pid, 9)
                self.p.wait()
        self.log.seek(0)
        return self.log.read()

    def alike(self, v, key=""):
        """`v` with what can't be the same on two hosts said as what it is."""
        if isinstance(v, dict):
            return {self.alike(k): self.alike(x, k) for k, x in v.items()}
        if isinstance(v, list):
            return [self.alike(x, key) for x in v]
        if isinstance(v, str):
            if key == "timestamp":
                return "a time"
            # (Claude Code names a folder's transcripts by its path with dashes, links followed)
            v = v.replace(str(self.root), "ROOT").replace(re.sub(r"[^A-Za-z0-9]", "-", os.path.realpath(self.root)), "-ROOT").replace(re.sub(r"[^A-Za-z0-9]", "-", str(self.root)), "-ROOT")
            v = re.sub(r"\bmsg_[0-9a-f]{20}\b", "msg_ID", v)  # (the fake Claude's, made up each run)
            return UUID.sub(lambda m: m[0] if m[0] in KNOWN else self.ids.setdefault(m[0], f"id-{len(self.ids) + 1}"), v)
        if isinstance(v, (int, float)) and not isinstance(v, bool) and (key in TIMES or v > 1.6e9):
            return "a time"
        return v


class Conn:
    def __init__(self, side):
        self.side, self.n, self.heard = side, 0, []
        path = getattr(side, "path", None) or side.root / "run/host.sock"

        def there():
            if side.p.poll() is not None:
                side.log.seek(0)
                raise SystemExit(f"{side.name}'s host ended ({side.p.returncode}): {side.log.read()[-2000:]}")
            s = socket.socket(socket.AF_UNIX)
            s.connect(str(path))
            return s
        self.s = rig.wait(there, f"{side.name}'s socket", 20)
        self.s.settimeout(20)
        self.f = self.s.makefile("rb")

    def send(self, m):
        self.n += 1
        self.s.sendall(json.dumps({"req": self.n, **m}).encode() + b"\n")
        return self.n

    def ask(self, m):
        n, end = self.send(m), time.time() + 20
        while True:
            if time.time() > end:
                # (pings come all the while: no answer isn't silence)
                return {"op": "(no answer)"}
            line = self.f.readline()
            if not line:
                return {"op": "(closed)"}
            got = json.loads(line)
            if got.get("req") == n:
                return got
            if got.get("op") != "ping":
                self.heard.append(got)

    def told(self, s):
        end = time.time() + s
        while (left := end - time.time()) > 0:
            self.s.settimeout(left)
            try:
                line = self.f.readline()
            except OSError:
                break
            if not line:
                break
            if (got := json.loads(line)).get("op") != "ping":
                self.heard.append(got)
        # (a buffered reader that timed out reads no more: a new one on the same socket)
        self.f = self.s.makefile("rb")
        self.s.settimeout(20)
        heard, self.heard = self.heard, []
        return heard


def differs(a, b, at=""):
    """Where two values differ: [(path, the Rust one's, ours)]."""
    if isinstance(a, dict) and isinstance(b, dict):
        out = []
        for k in [*a, *(k for k in b if k not in a)]:
            if k in a and k in b:
                out += differs(a[k], b[k], f"{at}.{k}" if at else str(k))
            elif k in a or k not in NEW:
                out.append((f"{at}.{k}" if at else str(k), a.get(k, NONE), b.get(k, NONE)))
        return out
    if isinstance(a, list) and isinstance(b, list):
        if len(a) != len(b) and all(isinstance(x, str) and len(x) < 60 for x in [*a, *b]):
            return [(f"{at}[]", " · ".join(a), " · ".join(b))]
        if len(a) != len(b):
            return [(f"{at}[]", f"{len(a)} of them", f"{len(b)} of them")] + [d for i, (x, y) in enumerate(zip(a, b)) for d in differs(x, y, f"{at}[{i}]")][:3]
        return [d for i, (x, y) in enumerate(zip(a, b)) for d in differs(x, y, f"{at}[{i}]")]
    return [] if type(a) is type(b) and a == b or isinstance(a, (int, float)) and isinstance(b, (int, float)) and a == b else [(at, a, b)]


def short(v):
    return "nothing" if v is NONE else (s if len(s := json.dumps(v, ensure_ascii=False)) < 160 else s[:157] + "...")


def shorts(x, y):
    """Both, cut; two long texts from a little before where they part."""
    if isinstance(x, str) and isinstance(y, str) and max(len(x), len(y)) > 140:
        at = max(0, next((i for i, (a, b) in enumerate(zip(x, y)) if a != b), min(len(x), len(y))) - 40)
        x, y = ("..." * (at > 0) + v[at:] for v in (x, y))
    return short(x), short(y)


class Two:
    """Both hosts, for a check."""

    def __init__(self, sides, conns=None):
        # (`more`: hosts a check started beside them, ended with them)
        self.sides, self.bad, self.more = sides, [], []
        self.conns = conns or [Conn(s) for s in sides]

    def new(self):
        t = Two(self.sides)
        t.bad, t.more = self.bad, self.more
        return t

    def id(self, chat):
        return IDS[chat]

    def eq(self, what, rust, ours, but=()):
        a, b = self.sides[0].alike(rust), self.sides[1].alike(ours)
        seen = {}
        for at, x, y in differs(a, b):
            plain = re.sub(r"\[\d+\]", "[]", at)
            if any(plain == n or plain.startswith((n + ".", n + "[")) for n in but):
                continue
            seen.setdefault(plain, []).append((at, x, y))
        for plain, those in seen.items():
            at, x, y = those[0]
            x, y = shorts(x, y)
            self.bad.append(f"{what}: {at or 'it'}: Rust {x}, ours {y}" + (f" (and {len(those) - 1} more like it)" if len(those) > 1 else ""))
        return not seen

    def ask(self, op, but=(), **more):
        got = [c.ask({"op": op, **more}) for c in self.conns]
        if op == "attach":
            # (the Rust host, just up, says of a chat it hasn't read yet that it's empty; ours reads it first: test/hosts/chats.py just_started)
            r, o = (x.get("session") or {} for x in got)
            if r.get("transcript") is None and not r.get("size") and o.get("transcript"):
                but = [*but, *(f"session.{k}" for k in ("transcript", "size", "prompts", "subagents", "said", "title"))]
        self.eq(op, *got, but=but)
        return got[0]

    def told(self, s=0.8, but=()):
        got = [c.told(s) for c in self.conns]
        self.eq("told", *got, but=but)
        return got[0]

    def settled(self):
        """Waits till each has read the chats' transcripts, which it does once it's up: seconds, for a Rust host on a busy machine."""
        for c in self.conns:
            was, end = None, time.time() + 60
            while time.time() < end:
                now = [(x.get("id"), x.get("transcript"), x.get("size")) for x in c.ask({"op": "subscribe"}).get("sessions", [])]
                if now == was and any(x[1] for x in now):
                    break
                was = now
                time.sleep(1)
            c.told(1)
        # (each asked as often as it needed: numbered alike again)
        n = max(c.n for c in self.conns)
        for c in self.conns:
            c.n = n

    def files(self, under="", but=()):
        def read(side):
            out = {}
            top = side.data / under
            for p in sorted([top] if top.is_file() else top.rglob("*")):
                if not p.is_file() or p.suffix in (".log", ".lock", ".tmp"):
                    continue
                text = p.read_bytes().decode(errors="replace")
                try:
                    out[side.alike(str(p.relative_to(side.data)))] = json.loads(text)
                except ValueError:
                    out[side.alike(str(p.relative_to(side.data)))] = text
            return out
        return self.eq("files", *map(read, self.sides), but=but)

    def modes(self, *names):
        for n in names:
            a, b = (oct((s.data / n).stat().st_mode & 0o7777) if (s.data / n).exists() else NONE for s in self.sides)
            self.eq(f"mode of {n}", a if a is not NONE else None, b if b is not NONE else None)


def main(args):
    global KNOWN, IDS
    small = "--small" in args
    lines = args[args.index("--say") + 1:] if "--say" in args else None
    names = [] if lines is not None else [a for a in args if not a.startswith("--")]
    template = rig.template(small)
    info = json.loads((template / "template.json").read_text())
    IDS = info["ids"]
    KNOWN = set()
    for p in template.rglob("*"):
        KNOWN.update(UUID.findall(str(p)))
        if p.suffix in (".json", ".jsonl") and p.is_file():
            KNOWN.update(UUID.findall(p.read_text(errors="replace")))
    checks = []
    for f in sorted((rig.HERE / "hosts").glob("*.py")):
        m = importlib.import_module(f"hosts.{f.stem}")
        if getattr(m, "OPERATORS", False) and not OPERATORS:
            continue
        checks += [(f.stem, n, c) for n, c in inspect.getmembers(m, inspect.isfunction) if c.__module__ == m.__name__ and not n.startswith("_")]
    checks.sort(key=lambda c: (c[0], c[2].__code__.co_firstlineno))
    if lines is not None:
        checks = [("say", "say", lambda t: [t.ask(**json.loads(x)) for x in lines])]
    elif names:
        checks = [c for c in checks if c[0] in names or c[1] in names or f"{c[0]}/{c[1]}" in names]
    failed = 0
    for area, name, check in checks:
        sides, more = [], []
        try:
            for n, exe in (("Rust", RUST), ("ours", OURS)):
                sides.append(Side(n, exe, template, info))
            t = Two(sides, [s.first for s in sides])
            t.more = more
            check(t)
            bad = t.bad
        except Exception as e:
            bad = [f"{type(e).__name__}: {e}"]
        finally:
            logs = [s.end() for s in sides]
            for s in more:
                s.end()
            for s in [*sides, *more]:
                shutil.rmtree(s.root, ignore_errors=True)
        if len(sides) == 2 and sides[1].p.returncode not in (0,):
            bad = [*bad, f"ours ended with {sides[1].p.returncode}: {logs[1][-1500:]}"]
        failed += bool(bad)
        print(f"{'FAIL' if bad else 'ok  '} {area}/{name}" + (f"  (up in {sides[0].took * 1000:.0f} ms, ours {sides[1].took * 1000:.0f} ms)" if len(sides) == 2 else ""), flush=True)
        for b in bad[:40]:
            print("     " + b)
        if len(bad) > 40:
            print(f"     and {len(bad) - 40} more")
    print(f"{len(checks) - failed} of {len(checks)} the same")
    return bool(failed)


if __name__ == "__main__":
    rig.sweep()
    rig.alone()
    # (told to stop, it ends what it started first)
    for n in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(n, lambda n, _: sys.exit(128 + n))
    sys.exit(main(sys.argv[1:]))
