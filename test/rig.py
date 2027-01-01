"""Throwaway Baude hosts with made-up chats and a fake Claude, as many side by side as you like. All of it is under a new
folder in /tmp; the person's own Baude is never opened (a sandbox refuses it, and the network past this machine).

  python3 -I test/rig.py up [--small] [--name NAME]   two hosts in a mesh, a server, a slow or cut link between them: 3 s
  python3 -I test/rig.py status                       what's up, where, and what's going on in it
  python3 -I test/rig.py down [--all]                 stops only what `up` started, and removes its folder
  python3 -I test/rig.py bounce [server|workshop|attic] [SECONDS]    stops one (3 s), then starts it again
  python3 -I test/rig.py link far|near ok|slow|cut|lose WORDS|taken WORDS|late WORDS|refuse WORDS    far: Workshop to Attic; near: the app to
                                                      Workshop, for an app started with `env near`
  python3 -I test/rig.py env [near|attic]             the environment to run an app in, as NAME=value lines
  python3 -I test/rig.py ask OP [JSON] [--host attic] a request of a host, its answer printed
  python3 -I test/rig.py chats [WORDS]                the made-up chats' keys, ids and names

A rig comes down by itself when nobody has used it for 10 minutes, or when the script it was brought up for has ended, however
that ended (.tmp/rigs.log says so). Coming down it ends all that was started from it, and names what a check left running.

Each work copy has a rig of its own (.tmp/rig.json; --name for another: .tmp/rig-NAME.json). What's on the hosts: heavy.py.
What the fake Claude does: fake_claude.py. The programs are the Rust Baude's, in .tmp/reference-bins (BAUDE_BINS_FROM names others).
"""
import asyncio, base64, contextlib, ctypes, fcntl, functools, hashlib, inspect, json, os, pathlib, re, secrets, shutil, signal, socket, string, subprocess, sys, tempfile, threading, time, urllib.request, uuid

HERE = pathlib.Path(__file__).resolve().parent
TOP = HERE.parent
sys.path.insert(0, str(HERE))
WORK = TOP / ".tmp"
BINS = pathlib.Path(os.environ.get("BAUDE_BINS_FROM", WORK / "reference-bins"))
# The host the apps' checks run on: BAUDE_DAEMON names ours. (What's prepared is always made by the one of `BINS`.)
DAEMON = pathlib.Path(os.environ.get("BAUDE_DAEMON") or BINS / "baude-daemon").resolve()
MAC = sys.platform == "darwin"
TMP = pathlib.Path("/private/tmp" if MAC else "/tmp")
TEMPLATES = TMP / "bb-templates"
ACCOUNT, PASSWORD = "fixture", "fixture password"
FRESH_S = 4 * 3600                               # (one of its chats goes on five hours after it was made)
UNUSED_S = float(os.environ.get("BAUDE_RIG_UNUSED", 600))


def state_file(name=""):
    return HERE.parent / (f".tmp/rig-{name}.json" if name else ".tmp/rig.json")


# A connection to a host: its own lines of JSON.
class Host:
    def __init__(self, path, **hello):
        self.path, self.n = str(path), 0
        self.s = socket.socket(socket.AF_UNIX)
        self.s.settimeout(30)
        self.s.connect(self.path)
        self.f, self.heard = self.s.makefile("rb"), []
        self.ask("hello", client="test", version=1, **hello)

    def send(self, op, **more):
        self.n += 1
        self.s.sendall(json.dumps({"op": op, "req": self.n, **more}).encode() + b"\n")
        return self.n

    def ask(self, op, **more):
        n = self.send(op, **more)
        while True:
            m = self.next()
            if m.get("req") == n:
                if m.get("op") in ("error", "refused"):
                    raise RuntimeError(f"{op}: {m}")
                return m
            self.heard.append(m)

    def next(self):
        line = self.f.readline()
        if not line:
            raise ConnectionError("the host closed the connection")
        return json.loads(line)

    def chats(self):
        """Its chats now, by id."""
        m = self.ask("subscribe", archived=True)
        return {c["id"]: c for c in m["sessions"]}

    @contextlib.contextmanager
    def as_(self, session):
        h = Host(self.path, **{"as": session})
        try:
            yield h
        finally:
            h.close()

    def close(self):
        self.f.close()
        self.s.close()


# Starting and stopping.
@functools.lru_cache(None)
def low_power():
    """Whether this Mac is saving power now: what's waited for has three times as long, and speed isn't measured. (`powermode` is 1 for low, 2 for high, 0
    for automatic; older ones say `lowpowermode`. BAUDE_LOW_POWER=0 or 1 says so instead.)"""
    said = os.environ.get("BAUDE_LOW_POWER")
    if said or not MAC:
        return said == "1"
    out = subprocess.run(["/usr/bin/pmset", "-g"], capture_output=True, text=True).stdout
    return bool(re.search(r"^\s*(low)?powermode\s+1\b", out, re.M))


@functools.lru_cache(None)
def longer():
    """How many times as long as usual what's waited for has: three while the Mac saves power, up to four where more wants to run than there are processors."""
    said = os.environ.get("BAUDE_LONGER")       # (day.py's, for its checks)
    return float(said) if said else max(3 if low_power() else 1, min(4, os.getloadavg()[0] / (os.cpu_count() or 1)))


def wait(ready, what, s=30):
    s *= longer()
    end = time.time() + s
    while time.time() < end:
        try:
            r = ready()
            if r:
                return r
        except (OSError, ConnectionError, ValueError, AttributeError):
            pass
        time.sleep(0.03)
    raise SystemExit(f"waited {s} s for {what}")


def born(pid):
    """When a process began, so a pid used again isn't taken for it; "" for one that has ended, also if nobody has asked how."""
    stat, _, when = subprocess.run(["/bin/ps", "-o", "stat=,lstart=", "-p", str(pid)], capture_output=True, text=True, env={**os.environ, "LC_ALL": "C"}).stdout.strip().partition(" ")   # (written the same whoever asks: another session's language has the day first)
    return "" if stat.startswith("Z") else " ".join(when.split())


def tidy():
    """A script told to end does so by its `finally`s, so what it started ends with it."""
    for s in (signal.SIGTERM, signal.SIGHUP, signal.SIGALRM):
        signal.signal(s, lambda n, _: sys.exit(128 + n))


def children(pid):
    """The processes one has started and that are its own still."""
    if MAC:
        room = (ctypes.c_int * 4096)()
        n = LIBPROC.proc_listpids(6, pid, room, ctypes.sizeof(room))        # (6: by parent)
        return [p for p in room[:max(0, n) // 4] if p]
    try:
        return [int(c) for t in pathlib.Path(f"/proc/{pid}/task").iterdir() for c in (t / "children").read_text().split()]
    except OSError:
        return []


LIBPROC = ctypes.CDLL("/usr/lib/libproc.dylib") if MAC else None


def family(pid):
    """All it has started, and what those have: {pid: born}."""
    found, todo = {}, children(pid)
    while todo:
        c = todo.pop()
        if c not in found:
            found[c] = born(c)
            todo += children(c)
    return {c: b for c, b in found.items() if b}


def listing(env=False):
    """Every process, [(pid, its command)], with its environment after it where that's asked for and shown."""
    how = ["/bin/ps", "-axwwEo" if env else "-axwwo", "pid=,command="] if MAC else ["ps", "axeww" if env else "axww", "-o", "pid=,command="]
    lines = subprocess.run(how, capture_output=True, text=True, errors="replace", check=True).stdout.splitlines()
    return [(int(pid), what.strip()) for pid, _, what in (l.strip().partition(" ") for l in lines)]


def marked(mark):
    """What runs with this in its environment, as all does that a rig or its apps start: {pid: (born, the app's name)}. (On a Mac the system's own
    programs don't show theirs: `keep` follows those. A browser wipes its own: its profile is in the app's folder.)"""
    browser = f"--user-data-dir={mark.split('=', 1)[1]}/"
    if MAC:
        found = {pid: what for pid, what in listing(True) if f" {mark} " in what + " " or browser in what}
    else:
        found = {pid: what for pid, what in listing() if browser in what}
        for d in pathlib.Path("/proc").glob("[0-9]*"):
            with contextlib.suppress(OSError):
                env = (d / "environ").read_bytes().decode(errors="replace").split("\0")
                if mark in env:
                    found[int(d.name)] = " ".join(env)
    app = lambda text: (re.findall(r"(?:BAUDE_RIG_APP|--user-data-dir)=\S*/apps/([^/\s]+)", text) or [""])[0]
    return {p: (b, app(text)) for p, text in found.items() for b in [born(p)] if b}


def above():
    """This process and those it was started by: never ended."""
    up, pid = set(), os.getpid()
    while pid > 1 and pid not in up:
        up.add(pid)
        pid = int(subprocess.run(["/bin/ps", "-o", "ppid=", "-p", str(pid)], capture_output=True, text=True).stdout.strip() or 0)
    return up


# What a Chrome that's started wakes of the owner's: it isn't the check's, and is left alone.
OWNERS = re.compile(r"(^|/)GoogleUpdater( |$)|/GoogleUpdater\.app/|/GoogleSoftwareUpdate/")


def end(those, patience=1.0):
    """Ends those of {pid: born} that don't end by themselves in that time: [(pid, born, what it was)]."""
    those = {p: b for p, b in those.items() if p not in above()}
    until = time.time() + patience * longer()
    while those and time.time() < until:
        those = {p: b for p, b in those.items() if born(p) == b}
        time.sleep(0.05)
    left = []
    for p, b in those.items():
        what = subprocess.run(["/bin/ps", "-o", "command=", "-p", str(p)], capture_output=True, text=True).stdout.strip()
        if what and "<defunct>" not in what and not OWNERS.search(what) and born(p) == b:
            left.append((p, b, what))
            with contextlib.suppress(ProcessLookupError, PermissionError):
                os.kill(p, signal.SIGKILL)
    return left


class Turns:
    """Two runs at a time on this machine (six on a Mac, whose checks take turns too: day.py `slot`), whichever work copies they're of. First come, first served, except that a run of three checks or fewer
    goes before a long one that hasn't begun, two such in a row at most. A place is a file kept locked by the one waiting, so it's given up however that
    one ends: its first line says what it is, its second (as JSON) how many checks, how long they took last time, when it began and how many are done."""
    AT, SHORT, ROW = int(os.environ.get("BAUDE_RUNS") or (6 if sys.platform == "darwin" else 2)), 3, 2

    def __init__(self, q):
        self.q, self.name, self.file, self.what, self.me = q, None, None, "", {}
        q.mkdir(exist_ok=True)

    def queue(self, what, checks=None, est=None):
        self.name = f"{time.time_ns()}-{os.getpid()}"
        self.file = open(self.q / f".{self.name}", "a+")
        fcntl.flock(self.file, fcntl.LOCK_EX)
        self.what, self.me = f"{what.strip()}, in {HERE.parent.name}, pid {os.getpid()}, since {time.strftime('%H:%M:%S')}", {"checks": checks, "est": est, "begun": None, "done": 0}
        self.write()
        (self.q / f".{self.name}").rename(self.q / self.name)

    def write(self):
        # (no moment at which a reader finds it empty)
        body = (self.what + "\n" + json.dumps(self.me)).encode()
        with open(self.q / (self.name if (self.q / self.name).exists() else f".{self.name}"), "r+b") as f:
            f.write(body + b" " * max(0, 1500 - len(body)))

    def done(self, n):
        """So many of its checks are over: those that wait are told."""
        if self.name and n != self.me["done"]:
            self.me["done"] = n
            with contextlib.suppress(OSError):
                self.write()

    def live(self):
        """Every run that's queued or on, first come first: (name, what, about it). About one of a copy that hasn't this yet nothing's known but its place."""
        out = []
        for f in sorted(self.q.glob("[0-9]*")):
            if f.name == self.name:
                out.append((f.name, self.what, self.me))
                continue
            with contextlib.suppress(OSError), open(f) as other:
                try:
                    fcntl.flock(other, fcntl.LOCK_EX | fcntl.LOCK_NB)
                    f.unlink()                      # (its run is over)
                except BlockingIOError:
                    what, _, more = other.read().partition("\n")
                    try:
                        about = json.loads(more)
                    except ValueError:
                        about = {"checks": None, "est": None, "begun": 1 if len(out) < self.AT else None, "done": 0, "old": True}
                    out.append((f.name, what.strip(), about))
        return out

    @classmethod
    def order(cls, live, row=0):
        """Those that wait, in the order they'll begin; `row` short ones have gone before a long one just now."""
        wait, out = [e for e in live if not e[2]["begun"]], []
        short = lambda e: 0 < (e[2]["checks"] or 0) <= cls.SHORT
        while wait:
            one = wait[0]
            if not short(one) and not one[2].get("old") and row < cls.ROW:
                one = next((e for e in wait if short(e)), one)
            row = row + 1 if one is not wait[0] else 0
            wait.remove(one)
            out.append(one)
        return out

    @staticmethod
    def left(about):
        """About how many seconds a run still takes; None where nothing says."""
        n, est, done, begun = about["checks"], about["est"], about["done"], about["begun"]
        if begun and n and done:
            return (time.time() - begun) / done * (n - done)
        return max(5, est - (time.time() - begun if begun else 0)) if est else None

    def begin(self):
        """Whether it's this one's turn: if so it has begun."""
        with open(self.q / ".lock", "a+") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            lock.seek(0)
            said = lock.read().strip()
            row, live = int(said) if said.isdigit() else 0, self.live()
            if sum(1 for e in live if e[2]["begun"]) >= self.AT or self.order(live, row)[0][0] != self.name:
                return False
            before = next(e for e in live if not e[2]["begun"])
            lock.truncate(0)
            lock.write(str(row + 1 if before[0] != self.name else 0))
            self.me["begun"] = time.time()
            self.write()
            return True

    def says(self):
        """What there is before this one, and about how long that takes."""
        with open(self.q / ".lock", "a+") as lock:
            lock.seek(0)
            said = lock.read().strip()
        live = self.live()
        on, wait = [e for e in live if e[2]["begun"]], self.order(live, int(said) if said.isdigit() else 0)
        wait = wait[:next(i for i, e in enumerate(wait) if e[0] == self.name)]
        about = lambda s: "no telling how long" if s is None else f"about {max(1, round(s / 60))} min"
        ends = sorted((self.left(e[2]) or 180) for e in on)[-self.AT:] or [0]
        for e in wait:
            ends[0] += self.left(e[2]) or 180
            ends.sort()
        lines = [f"waiting for {len(on)} on and {len(wait)} before this one, {about(ends[0])}{' (a guess where nothing is said)' if any(self.left(e[2]) is None for e in on + wait) else ''}"]
        for e in on + wait:
            n, d = e[2]["checks"], e[2]["done"]
            lines.append(f"  {'on now' if e[2]['begun'] else 'before'}: {e[1][:90]}{'…' if len(e[1]) > 90 else ''}{e[1][e[1].rfind(', in '):] if len(e[1]) > 90 else ''}; " + (f"{f'{d} of ' if e[2]['begun'] else ''}{n} check{'' if n == 1 else 's'}{' done' if e[2]['begun'] else ''}, " if n else "") + about(self.left(e[2])) + (" left" if e[2]["begun"] and self.left(e[2]) else ""))
        return lines


TURN = None                                      # this run's place in the queue


def turn(what, checks=None, est=None):
    """Waits for this run's turn at the machine, saying how long that may be."""
    global TURN
    TURN = Turns(pathlib.Path(os.environ.get("BAUDE_QUEUE") or TMP / "bb-queue"))       # (harness_test.py's has one of its own)
    TURN.queue(what, checks, est)
    when = 0
    while not TURN.begin():
        if not when or time.time() - when > 60:                   # (all that's before it once, then how long still, each minute)
            print("\n".join(TURN.says()[:1 if when else None]), flush=True)
            when = time.time()
        time.sleep(0.5)


def sweep():
    """Ends the rigs on this machine whose script has gone, of any work copy, and removes the folders of runs that are over."""
    if os.environ.get("BAUDE_RIG_ALONE"):   # (in there the others' processes may be out of sight, and every rig looks left behind: whoever began it swept)
        return
    with contextlib.suppress(BlockingIOError), open(TMP / "bb-sweep.lock", "w") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        for f in WORK.glob("*/.tmp/rig-*.json"):
            m = re.fullmatch(r"rig-(?:day-?|speed|slow|phone|self|small|idle)(\d+)\.json", f.name)
            try:
                d = json.loads(f.read_text())
            except (OSError, ValueError):
                continue
            pid, when = d.get("owner") or (int(m[1]) if m else 0, None)
            # (in any order: what a copy of before wrote has its own language's)
            if pid and (sorted(born(pid).split()) != sorted(when.split()) if when else not born(pid)):
                with contextlib.suppress(Exception):
                    left = Rig(m[1] if m else "", f).down()
                    print(f"ended the hosts {f.parent.parent.name} left up ({f.stem}: pid {pid} has gone){'; and ' + str(len(left)) + ' more it had started' if left else ''}", file=sys.stderr, flush=True)
        for d in WORK.glob("*/.tmp/bb-avd-*"):  # (an emulator of phone.py's)
            with contextlib.suppress(OSError, ValueError):
                pid, when = json.loads((d / "owner").read_text())
                if born(pid) != when:
                    end({p: b for p, (b, _) in marked(f"ANDROID_AVD_HOME={d}").items()})
                    shutil.rmtree(d, ignore_errors=True)
        known = "".join(f.read_text(errors="replace") for at in (WORK, WORK.parent) for f in at.glob("*/.tmp/rig*.json"))
        going = "\n".join(what for _, what in listing(True))
        for d in [d for at in {TMP, pathlib.Path(tempfile.gettempdir())} for d in at.glob("bb-*")]:
            # (its ctime too: a rig just made has its template's mtime. Only what's made here: a rig's folder, a template that was replaced, mac.py's, and the profile of a browser that was killed)
            ours = re.fullmatch(r"bb-\w{8}", d.name) and any((d / x).exists() for x in ("only-here.sb", "links.json")) or re.fullmatch(r"bb-(old-[0-9a-f]{8}|mac-\w{8}|chrome-\w{6})", d.name)
            with contextlib.suppress(OSError):
                if ours and d.is_dir() and not d.is_symlink() and d.stat().st_uid == os.getuid() and time.time() - max(t for x in (d, d / "used") if x.exists() for t in (x.stat().st_mtime, x.stat().st_ctime)) > 900 and d.name not in known and d.name not in going:
                    shutil.rmtree(d, ignore_errors=True)
        # (prepared hosts not used for three hours: of an older version of what makes them)
        for d in TEMPLATES.glob("*"):
            with contextlib.suppress(OSError):
                if d.is_dir() and d.suffix != ".lock" and time.time() - d.stat().st_mtime > 3 * 3600:
                    shutil.rmtree(d, ignore_errors=True)


def running(name=""):
    """The rig of that name, brought up if it isn't."""
    r = Rig(name)
    if r.d and born(r.d["pids"].get("workshop", (0, ""))[0]) != r.d["pids"].get("workshop", (0, "-"))[1]:
        r.down()
    if not r.d:
        print("no hosts up here: starting them", file=sys.stderr, flush=True)
        r.up()
    return r


@contextlib.contextmanager
def whole():
    """What's in it is done to the end: a signal to stop waits for it."""
    came, was = [], {}
    if threading.current_thread() is threading.main_thread():
        for s in (signal.SIGTERM, signal.SIGHUP, signal.SIGALRM, signal.SIGINT):
            was[s] = signal.signal(s, lambda n, _: came.append(n))
    try:
        yield
    finally:
        for s, f in was.items():
            signal.signal(s, f)
        if came:
            os.kill(os.getpid(), came[0])


def end_app(own):
    """Ends the app of a folder under a rig's apps/, if a script left it running."""
    try:
        pid = int((own / "pid").read_text())
    except (OSError, ValueError):
        return
    if str(own) + "/" in subprocess.run(["/bin/ps", "-p", str(pid), "-o", "command="], capture_output=True, text=True).stdout:
        with contextlib.suppress(ProcessLookupError):
            os.kill(pid, signal.SIGKILL)
    (own / "pid").unlink()


def sandbox(root, h=None, shared=None):
    """`h` and `shared` are the person's home and Emission's folder of sockets (or all those of the present apps and ours); test/guard.py gives stand-ins."""
    h = h or pathlib.Path.home()
    shared = "".join(f'(subpath "/private/tmp/{x}")' for x in ([shared] if shared else [f"{n}-{os.getuid()}" for n in ("emission", "emission-blood", "multiplex", "multiplex-blood")]))
    own = "".join(f'(subpath "{h}/{p}")' for p in (".local/share/baude", ".local/state/baude", ".config/baude", ".claude", ".codex", ".gemini", ".ssh", ".aws", ".kube", "Library/Keychains",
                                                   "Library/Application Support/Claude", "Library/Application Support/Record", "Library/Application Support/Record Blood", "Library/Application Support/Baude"))
    text = (f'(version 1)(allow default)(deny file-read* file-write* {own}(literal "{h}/.claude.json"))(deny network-outbound (remote ip))'
            # (before what's allowed: a path refused after it refuses this computer's own address too, and the hosts never reach the server)
            f'(deny network-outbound {shared})(allow network-outbound (remote ip "localhost:*"))'
            f'(deny network-bind (local ip))(allow network-bind (local ip "localhost:*"))'
            # (the person's own programs are never started: Record once was, and outlived the test)
            f'(deny process-exec (subpath "{h}/.local/bin") (subpath "{h}/Applications") (subpath "{h}/.local/share/baude")'
            f'(regex #"^/Applications/(Baude|Record|Emission|Multiplex)") (literal "/usr/bin/open") (literal "/usr/bin/osascript"))(deny lsopen)'
            # (nor what reads their containers, clusters and databases, wherever it's installed: a host has only the made-up ones)
            f'(deny file-read* process-exec (regex #"^/(Applications|opt|usr|nix)/.*/(docker|kubectl|helm|psql|podman|colima|orb|limactl)$") (subpath "{h}/.docker") (subpath "{h}/.orbstack") (subpath "{h}/.rd"))'
            # (where the person's own Emission takes requests when its runtime folder's path is a long one: a rig's is short, so its hosts use their own)
            f'(deny file-read* file-write* {shared})')
    # (the system's name service, which also finds other computers, refuses even an address of this one when it can't be asked: only `dial` may ask it)
    (root / "dial.sb").write_text(text)
    (root / "only-here.sb").write_text(text + '(deny network-outbound (literal "/private/var/run/mDNSResponder"))')


def boxed(root, args, rules="only-here.sb"):
    """A command that can't open the person's own Baude, Claude or keys. (On Linux the network is open to it unless the check is `alone`: `DEAD` is what it finds in place of what a host asks by itself.)"""
    if MAC:
        return ["/usr/bin/sandbox-exec", "-f", str(root / rules), *map(str, args)]
    # (one of these can't be started inside another there)
    return list(map(str, args)) if is_alone() else [*hidden(), *map(str, args)]


def hidden(*more):
    """bwrap, with the person's own things not there."""
    h = pathlib.Path.home()
    hide = [w for p in (".local/share/baude", ".local/state/baude", ".config/baude", ".claude", ".codex", ".gemini", ".ssh", ".aws", ".kube") if (h / p).is_dir() for w in ("--tmpfs", str((h / p).resolve()))]
    hide += [w for p in (".claude.json", ".claude.json.backup") if (h / p).exists() for w in ("--ro-bind", "/dev/null", str((h / p).resolve()))]
    # (the machine's own Docker, clusters and what reads them aren't there at all: a host has only the made-up ones, fake_docker.py's)
    hide += [w for p in ("/usr/bin/docker", "/usr/local/bin/docker", "/usr/bin/kubectl", "/usr/local/bin/kubectl", "/usr/bin/helm", "/usr/bin/podman", "/usr/bin/colima", "/usr/bin/psql", "/run/docker.sock", "/run/podman/podman.sock")
             if os.path.exists(p) for w in ("--ro-bind", "/dev/null", os.path.realpath(p))]
    hide += [w for p in ("/etc/rancher", str(h / ".docker"), str(h / ".colima"), str(h / ".minikube")) if os.path.isdir(p) for w in ("--tmpfs", os.path.realpath(p))]
    run = f"/run/user/{os.getuid()}"
    # (counted with the builds in one group, which has a limit where the owner works too)
    cap = ["/usr/bin/env", f"XDG_RUNTIME_DIR={run}", "/usr/bin/systemd-run", "--user", "--scope", "--quiet", "--collect", "--slice=baudeblood.slice"] if os.path.exists(run + "/systemd/private") else []
    return [*cap, "/usr/bin/bwrap", *more, "--unsetenv", "XDG_RUNTIME_DIR", "--dev-bind", "/", "/", *hide, *(["--tmpfs", run] if os.path.isdir(run) else []), "--"]


def is_alone():
    return not MAC and bool(os.environ.get("BAUDE_RIG_ALONE")) and [n for _, n in socket.if_nameindex()] == ["lo"]


def alone():
    """On Linux, this same check begun again where there's no network but its own 127.0.0.1, and none of the person's own things. (The Mac's rules have both already.)"""
    if MAC or is_alone():
        return
    # (its processes are numbered apart too: what it started ends with it, however it ends, also what heeds no SIGTERM)
    # (an address besides 127.0.0.1, still nobody else's: a call's ends leave that one out. The right to give it goes with the shell that does)
    first = ["/bin/sh", "-c", 'ip addr add 10.77.0.1/32 dev lo; exec /usr/bin/setpriv --inh-caps=-all --ambient-caps=-all "$@"', "sh"]
    args = [*hidden("--unshare-net", "--unshare-pid", "--die-with-parent", "--cap-add", "CAP_NET_ADMIN", "--setenv", "BAUDE_RIG_ALONE", "1")[:-1], "--proc", "/proc", "--", *first, sys.executable, "-I", *sys.argv]
    os.execv(args[0], args)


# What a host, and what it runs, asks of the network by itself, answered by nobody: its updates, the themes' site, Codex's usage, endpoints,
# gh and git (each goes by the proxy), and the machine's own Ollama. A stand-in on 127.0.0.1 is still reached.
NOBODY = "http://127.0.0.1:9"
DEAD = {"BAUDE_THEME_SITE": "0", "BAUDE_DAEMON_FEED": NOBODY + "/none.json", "OLLAMA_HOST": "127.0.0.1:9", "GIT_ALLOW_PROTOCOL": "file",
        **{k: NOBODY for n in ("ALL_PROXY", "HTTPS_PROXY", "HTTP_PROXY") for k in (n, n.lower())}, **{k: "127.0.0.1,localhost,::1,[::1]" for k in ("NO_PROXY", "no_proxy")}}


def env_of(root, which="workshop"):
    """The environment of a host, and of what's run beside it."""
    at = root if which == "workshop" else root / "attic"
    e = {"HOME": at / "home", "XDG_DATA_HOME": at / "data", "XDG_CONFIG_HOME": at / "config", "XDG_CACHE_HOME": at / "cache", "XDG_STATE_HOME": at / "state", "CLAUDE_CONFIG_DIR": at / "claude",
         "CODEX_HOME": at / "codex", "BAUDE_RUNTIME_DIR": at / "run", "BAUDE_LAUNCHERS": at / "Applications", "BAUDE_BINS": at / "bin", "BAUDE_EMISSION_BIN": at / "bin/emission", "BAUDE_EMISSION_BLOOD_AGENT_BIN": at / "bin/emission-blood-agent", "BAUDE_EMISSION_BLOOD_BIN": at / "bin/emission-blood", "BAUDE_CHECKOUT": at / "home", "BAUDE_APPS_DIR": at / "apps", "BAUDE_SSH": "false", "BAUDE_MENU_BAR": "0", "BAUDE_UPDATE": "0", "BAUDE_MESH_ADDRESS": "off", "BAUDE_GH": "",
         "BAUDE_KEEP_FILING": "0", "BAUDE_CLAUDE": root / "bin/claude", "BAUDE_CODEX": root / "bin/codex", "FAKE_CLAUDE_LOG": at / "fake-claude.log", "KUBECONFIG": at / "no-kubeconfig",
         "DOCKER_HOST": f"unix://{at}/no-docker.sock", "PATH": f"{root}/bin:/usr/bin:/bin:/usr/sbin:/sbin", "BAUDE_RIG": root, "TMPDIR": "/tmp", "LANG": "en_GB.UTF-8", "TERM": "xterm-256color", "TZ": "Europe/Dublin"}
    e |= DEAD
    # (a check that wants models served beside this computer's puts its own stand-ins here, and starts the host again)
    if (root / "bin/pi-claude").exists():
        e |= {"BAUDE_PI_CLAUDE": root / "bin/pi-claude", "BAUDE_PI": root / "bin/pi"}
    # (what a Bot's task imports. The daemon looks where it was built, and that folder is gone)
    e |= {"PYTHONPATH": BINS / "sdk"} if (BINS / "sdk/baudetask.py").exists() else {}
    # (made up: fake_docker.py, fake_kubectl.py. Attic has neither)
    e |= {"BAUDE_DOCKER": root / "bin/docker", "BAUDE_KUBECTL": root / "bin/kubectl", "BAUDE_HELM": root / "bin/helm", "KUBECONFIG": root / "kubeconfig"} if which == "workshop" else {"BAUDE_HIDE_DEPS": "docker,kubectl"}
    # (a check of agents ended as they've done nothing for a while: so many seconds, not half an hour)
    if (at / "idle-s").exists(): e["BAUDE_IDLE_S"] = (at / "idle-s").read_text().strip()
    if (root / "bin/gh").exists():
        # (`Rig.filing`: what would be filed is written down and goes nowhere)
        e |= {"BAUDE_GH": root / "bin/gh", "BAUDE_CHECKOUT": root / "notes", "GIT_ALLOW_PROTOCOL": "file"}
    if (at / "bin/pi-claude").exists():
        # (`Rig.models`: what runs a local model there is the fake Claude)
        e |= {"BAUDE_PI_CLAUDE": at / "bin/pi-claude", "BAUDE_PI": at / "bin/pi"}
    if (at / "bin/agy").exists():
        # (`Rig.agy`: the made-up Antigravity of test/hosts/codex.py)
        e |= {"BAUDE_ANTIGRAVITY": at / "bin/agy", "BAUDE_ANTIGRAVITY_HOME": at / "agy-own"}
    if (at / "code/.git").exists():
        # (`Rig.code`: what an update there would build is `true`, and it restarts onto the same program)
        e |= {"BAUDE_CHECKOUT": at / "code", "BAUDE_UPDATE": "1", "BAUDE_BUILD": "true", "GIT_ALLOW_PROTOCOL": "file"}
    return {k: str(v) for k, v in e.items()}


def png(w, h, colour):
    """A picture of one colour with a pale square in it."""
    import struct, zlib
    rows = b"".join(b"\0" + b"".join(bytes((240, 240, 236)) if w // 4 < x < w // 2 and h // 4 < y < h // 2 else bytes(colour) for x in range(w)) for y in range(h))
    def part(kind, data): return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    return b"\x89PNG\r\n\x1a\n" + part(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + part(b"IDAT", zlib.compress(rows)) + part(b"IEND", b"")


GH = """#!{python} -I
# Stands in for gh: writes down what it's asked, says what gh would, and never goes to the network.
import json, sys, time
args = sys.argv[1:]
with open("{log}", "a") as f:
    f.write(json.dumps({{"args": args, "said": sys.stdin.read() if "-" in args else ""}}) + "\\n")
if open("{how}").read().strip() == "down":
    print("error connecting to api.github.com", file=sys.stderr); sys.exit(1)
lists = json.load(open("{lists}"))
if "--head" in args: print(json.dumps([x for x in lists["pr"] if x["headRefName"] == args[args.index("--head") + 1]][:1]))
elif args[:2] == ["pr", "view"] and args[2] in lists.get("pages", {{}}): print(json.dumps(lists["pages"][args[2]]))
elif args[:2] in (["issue", "list"], ["pr", "list"]): print("[]" if "--search" in args else json.dumps(lists[args[0]]))
elif args[:1] == ["api"] and "/issues" in args[-1]: print("HTTP/2.0 200 OK\\r\\n\\r\\n" + json.dumps(json.load(open("{lists}")).get("all", [])))
elif args[:2] == ["repo", "view"]: print("WRITE")
elif args[:2] == ["api", "user"]: print(json.dumps(json.load(open("{lists}")).get("user", {{}})))
elif args[:2] == ["pr", "view"]: print(json.dumps(next((x for x in json.load(open("{lists}"))["pr"] if str(x["number"]) == args[2]), {{}})))
elif args[:2] == ["issue", "create"]: print("https://github.com/acme/notes/issues/9")
else: print("{{}}")
"""


class Rig:
    """One running rig: what .tmp/rig.json says of it."""

    def __init__(self, name="", file=None):
        self.name, self.file, self.d = name, file or state_file(name), None
        if self.file.exists():
            self.d = json.loads(self.file.read_text())
            self.used()

    def used(self):
        """Somebody's using it: it stays up."""
        if self.d and time.time() - getattr(self, "at", 0) > 3:
            self.at = time.time()
            with contextlib.suppress(OSError):
                (self.root / "used").touch()

    @property
    def root(self):
        return pathlib.Path(self.d["root"])

    @property
    def ids(self):
        return self.d["ids"]

    def save(self):
        self.file.parent.mkdir(exist_ok=True)
        t = self.file.with_suffix(".new")
        t.write_text(json.dumps(self.d, indent=1))
        t.replace(self.file)

    def host(self, which="workshop", **hello):
        self.used()
        return Host(self.d["sockets"][which], **hello)

    def env(self, which="workshop"):
        self.used()
        e = env_of(self.root, "attic" if which == "attic" else "workshop")
        if which == "near":
            e["BAUDE_RUNTIME_DIR"] = str(self.root / "near")
        return e

    def start(self, what):
        root, port = self.root, self.d["port"]
        host = "attic" if what in ("attic", "dial-attic") else "workshop"
        daemon = BINS / "baude-daemon" if self.name == "making" else DAEMON
        args = {"workshop": [daemon, "serve", "--name", "Workshop"], "attic": [daemon, "serve", "--name", "Attic"],
                "link": [sys.executable, "-I", HERE / "rig.py", "_link", root],
                "keep": [sys.executable, "-I", HERE / "rig.py", "_keep", root, self.file, UNUSED_S],
                "server": [BINS / "baude-server", "serve", "--listen", f"127.0.0.1:{port}", "--data", root / "server", "--web", HERE.parent / "web/dist"],
                "dial": [BINS / "baude-server", "dial", "--command", root / "bin/host-command"],
                "dial-attic": [BINS / "baude-server", "dial", "--command", root / "bin/attic-command"]}[what]
        env = env_of(root, host)
        if what in ("workshop", "attic"):
            for s in ("host.sock", "host.sock.lock"):
                (pathlib.Path(env["BAUDE_RUNTIME_DIR"]) / s).unlink(missing_ok=True)
        with open(root / f"{what}.log", "a") as log:
            # (the keeper asks `ps`, which nothing in a sandbox may; a host with a file `<its name>.web` beside it starts programs that open web pages, and WebKit asks the name service even for this computer's own address)
            p = subprocess.Popen(list(map(str, args)) if what == "keep" else boxed(root, args, "dial.sb" if what.startswith("dial") or (root / f"{what}.web").exists() else "only-here.sb"), env=env, cwd=env["HOME"], stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True)
        self.d["pids"][what] = [p.pid, born(p.pid)]
        return p

    def stop(self, what):
        self.parted = True                      # (somebody means its apps to lose it: day.py)
        pid, when = self.d["pids"].pop(what, (0, ""))
        if pid and born(pid) == when:
            with contextlib.suppress(ProcessLookupError, PermissionError):
                os.killpg(pid, signal.SIGTERM)
            for _ in range(60):
                with contextlib.suppress(ChildProcessError):
                    os.waitpid(pid, os.WNOHANG)
                if born(pid) != when:
                    return
                time.sleep(0.05)
            with contextlib.suppress(ProcessLookupError, PermissionError):
                os.killpg(pid, signal.SIGKILL)

    def up(self, small=False, server=True, owner=None, crowd=False):
        """`crowd`: with 1,500 chats and the rest of what someone who uses it all day has. `owner`: the pid of the script it's for, which it doesn't outlive."""
        if self.d:
            self.down()
        sweep()
        try:
            return self._up(small, server, owner, crowd)
        except BaseException:           # (a host that never got ready is ended too)
            self.down()
            raise

    def _up(self, small, server, owner, crowd=False):
        t = template(small, crowd)
        info = json.loads((t / "template.json").read_text())
        root = TMP / ("bb-" + "".join(secrets.choice(string.ascii_letters + string.digits) for _ in range(8)))
        subprocess.run(["/bin/cp", *(["-Rpc"] if MAC else ["-a", "--reflink=auto"]), str(t), str(root)], check=True)
        port = free()
        moved(root, info, port)
        self.d = {"root": str(root), "port": port, "url": f"http://127.0.0.1:{port}", "account": ACCOUNT, "password": PASSWORD, "pids": {}, "ids": info["ids"], "asks": info["asks"], "cookie": info["cookie"], "small": small, "owner": owner and [owner, born(owner)],
                  "sockets": {"workshop": str(root / "run/host.sock"), "attic": str(root / "attic/run/host.sock"), "near": str(root / "near/host.sock")}}
        self.save()
        if os.environ.get("BAUDE_RECORD_STAYS"):
            (root / "bin/record-stays").touch()
        self.start("keep")
        for what in ("link", "workshop", "attic") + (("server",) if server else ()):
            self.start(what)
        self.save()
        self.ready()
        import heavy
        if not small:
            heavy.live({"workshop": self.host()}, self.ids)
        if server:
            wait(lambda: urllib.request.urlopen(self.d["url"], timeout=2).status, "the server") if (HERE.parent / "web/dist/index.html").exists() else wait(lambda: socket.create_connection(("127.0.0.1", port), 1), "the server")
            # (a page has no computer of its own to reach a mesh through: each host dials the server)
            self.start("dial")
            self.start("dial-attic")
        self.save()
        if server and (HERE.parent / "web/dist/index.html").exists():
            self.dialled()
        return self

    def dialled(self):
        """Waits for the server to have both hosts on it: until then a page shows no chats."""
        # (the session the prepared hosts were signed in with is good here too; signing in anew takes seconds of a busy machine)
        cookie = self.d.get("cookie")
        try:
            assert urllib.request.urlopen(urllib.request.Request(self.d["url"] + "/api/me", headers={"Cookie": cookie}), timeout=20).status == 200
        except (AssertionError, OSError, TypeError):
            cookie = post(self.d["url"], "/api/login", {"name": ACCOUNT, "password": PASSWORD})[0].split(";")[0]

        def online():
            with socket.create_connection(("127.0.0.1", self.d["port"]), 2) as c:
                c.sendall(f"GET /api/hosts HTTP/1.1\r\nHost: 127.0.0.1:{self.d['port']}\r\nCookie: {cookie}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\n"
                          "Sec-WebSocket-Key: AAAAAAAAAAAAAAAAAAAAAA==\r\n\r\n".encode())
                got = b""
                while got.count(b'"online":') < 2:
                    more = c.recv(4096)
                    if not more:
                        break
                    got += more
                return got.count(b'"online":true') == 2
        wait(online, "Workshop and Attic on the server")

    def ready(self, which=("workshop", "attic")):
        for h in which:
            wait(lambda: self.host(h).close() or True, f"{h}'s socket (its log: {self.root}/{h}.log)")

    def started(self, app=None):
        """What `keep` saw started from here, by an app of this folder or by anything: {pid: born}."""
        with contextlib.suppress(OSError):
            return {d["pid"]: d["born"] for d in map(json.loads, (self.root / "started").read_text().splitlines()) if app is None or d["app"] == app}
        return {}

    def end_of(self, app, seen={}):
        """Ends what an app that has ended left running: [(pid, born, what)]. `seen`: what it was known to have started."""
        return end(self.ours({**self.started(app), **seen}, {p: b for p, (b, _) in marked(f"BAUDE_RIG_APP={self.root}/apps/{app}").items()}))

    def ours(self, seen, named):
        """Of what was `seen` starting from here, what can be shown to be of here, with all that's `named` so: {pid: born}. Something a browser or an
        app woke of the owner's (Google's updater) comes from here too, and isn't: it's passed over. What shows it: this folder in its environment or
        its arguments, being still the child of one that has it, or, for the system's own programs on a Mac, which show no environment
        (/bin/sleep), that `keep` saw it start from one that has it."""
        kept, known, says = dict(named), {**seen, **named}, dict(listing(True))
        name = f"{self.root}/"
        for p, b in seen.items():
            what = says.get(p, "")
            if name in what or f"BAUDE_RIG={self.root} " in what + " " or MAC and what.startswith(("/bin/", "/sbin/", "/usr/", "/System/")):
                kept[p] = b
        kids = [c for p, b in kept.items() if born(p) == b for c in family(p).items()]
        return {p: b for p, b in {**kept, **dict(kids)}.items() if not OWNERS.search(says.get(p, ""))}

    def down(self):
        """Ends the hosts and all that was started from here. Answers with what a check or a chat left running: [(pid, born, what, app)]."""
        with whole():
            return self._down() if self.d else []

    def _down(self):
        root = self.root.resolve()
        assert root.parent == TMP and root.name.startswith("bb-") and len(root.name) == 11
        ours = {pid: when for pid, when in self.d["pids"].values()}
        apps = {}
        for f in root.glob("apps/*/pid"):
            with contextlib.suppress(OSError, ValueError):
                apps[int(f.read_text())] = f.parent.name
                ours[int(f.read_text())] = born(int(f.read_text()))
        whose = {}
        with contextlib.suppress(OSError):
            whose = {d["pid"]: d["app"] for d in map(json.loads, (root / "started").read_text().splitlines())}
        known = self.started()
        for pid in ours:
            if ours[pid] and born(pid) == ours[pid]:
                those = family(pid)
                known.update(those)
                whose.update({p: apps[pid] for p in those if pid in apps})
        for a in list(apps.values()):
            end_app(root / "apps" / a)
        for what in ("people", "dial-attic", "dial", "server", "link", "attic", "workshop"):
            self.stop(what)
        known.update(self.started())
        for p, (b, app) in marked(f"BAUDE_RIG={root}").items():
            known[p] = b
            if app:
                whose[p] = app
        if "keep" not in self.d["pids"]:
            # (a rig from before there was a keeper: what names its folder, but not a shell somebody typed it in)
            known.update({pid: born(pid) for pid, what in listing() if f"{root}/" in what and not re.match(r"\S*sh -", what)})
        known = {p: b for p, b in self.ours(known, {}).items() if p not in ours and p != os.getpid()}
        # (the hosts' own programs, and the fake Claudes and Antigravities they keep, end with them; anything else was left)
        left = [(p, b, what, whose.get(p, "")) for p, b, what in end(known, 0.6)
                if not any(w in what for w in (str(HERE / "fake_claude.py"), str(HERE / "fake_emission.py"), str(HERE / "fake_codex.py"), str(root / "bin/claude"), str(root / "bin/agy"), f"{BINS}/", f"{BINS.resolve()}/", str(DAEMON)))]
        # (the keeper last: if this is ended half-way, it does the rest)
        self.stop("keep")
        shutil.rmtree(root, ignore_errors=True)
        shutil.rmtree(root, ignore_errors=True)
        if self.file.exists() and json.loads(self.file.read_text()).get("root") == str(self.d["root"]):
            self.file.unlink(missing_ok=True)
        self.d = None
        return left

    def bounce(self, what="server", away=3.0):
        # (the server's dialler starts a host where there's none, as it was set up at first: it's away as well)
        dial = {"workshop": "dial", "attic": "dial-attic"}.get(what)
        dial = dial if dial in self.d["pids"] else None
        if dial:
            self.stop(dial)
        self.stop(what)
        time.sleep(away)
        self.start(what)
        if what in ("workshop", "attic"):
            self.ready((what,))
        if dial:
            self.start(dial)
        self.save()

    def link(self, which, how="ok", words=""):
        """ok; slow: 250 ms each way and 200 kB/s, or as many bytes a second as WORDS says; cut; lose WORDS: the next message with them never gets there, its
        connection gone for 3 s; taken WORDS: it gets there, its answer doesn't; ignore WORDS: the next
        line with them never gets there, and nothing tells of it: all else goes on; parts FILE: an ask's picture is that
        film, given a part at a time as a host of today's does; late WORDS: each line from the host with
        them comes a second late, and what's after it no sooner; refuse WORDS: the next message with them is refused, 2 s on; deny OP: the next request of that kind is refused (`OP access`: for want of Host Write, as a host says it); denies OP: each of them is, till the link's told otherwise; other: something that
        isn't a Baude host answers there; ops: as if the host said it takes every op there is (the
        reference's doesn't say which it takes, and what goes by that isn't shown); unwell: its machine is short of memory and disk, and its
        host was ended for want of memory ten minutes ago."""
        self.parted = getattr(self, "parted", False) or how != "ok"
        f = self.root / "links.json"
        with open(self.root / "links.lock", "w") as turn:      # (two checks on one rig: each keeps what the other set)
            fcntl.flock(turn, fcntl.LOCK_EX)
            d = json.loads(f.read_text())
            d[which] = {**{k: d[which][k] for k in ("listen", "to")}, **{"ok": {}, "slow": {"delay": 0.25, "rate": int(words) if words.isdigit() else 200_000}, "cut": {"cut": True}, "lose": {"words": words, "how": "lose"}, "taken": {"words": words, "how": "taken"}, "ignore": {"words": words, "how": "ignore"}, "late": {"words": words, "how": "late"}, "parts": {"words": words, "how": "parts"}, "refuse": {"words": words, "how": "refuse"}, "deny": {"deny": words}, "denies": {"deny": words, "ever": True}, "other": {"cut": True, "other": True},
                 "unwell": {"health": [{"kind": "memory", "level": "critical"}, {"kind": "disk", "free": 700_000_000}, {"kind": "oom", "at": time.time() - 600}]}, "ops": {"ops": sorted(set(re.findall(r'"(\w+)" => \.Some', (HERE.parent / "daemon/base/ops.blood").read_text())))}}[how]}
            t = f.with_suffix(".new")
            t.write_text(json.dumps(d))
            t.replace(f)
        time.sleep(0.12)

    def went(self, which="near"):
        """Bytes that have gone by that link: to its host, and from it."""
        time.sleep(0.12)
        f = self.root / "links.went"
        return tuple(json.loads(f.read_text()).get(which, (0, 0))) if f.exists() else (0, 0)

    def agy(self):
        """Workshop has an Antigravity from now on, a made-up one."""
        from hosts.codex import AGY
        (self.root / "agy-own").mkdir(exist_ok=True)
        one = '"availableModes": [{"id": "default"}]'
        (self.root / "bin/agy").write_text(AGY.replace(one, '"availableModes": [{"id": "default"}, {"id": "accept-edits"}, {"id": "plan"}, {"id": "auto"}]'))
        (self.root / "bin/agy").chmod(0o755)
        self.bounce("workshop", 0.2)

    def filing(self, up=True):
        """Gives Workshop a repository to file in, acme/notes, and a gh that only writes down what it's asked (`filed`). Not `up`: that gh can't get through."""
        at, new = self.root / "bin/gh", not (self.root / "bin/gh").exists()
        (self.root / "gh.how").write_text("up" if up else "down")
        if new:
            (self.root / "gh.log").write_text("")
            (self.root / "gh.lists").write_text('{"issue": [], "pr": []}')
            subprocess.run(["git", "init", "-q", str(self.root / "notes")], check=True, env={"PATH": "/usr/bin:/bin", "HOME": str(self.root / "home")})
            subprocess.run(["git", "-C", str(self.root / "notes"), "remote", "add", "origin", "https://github.com/acme/notes.git"], check=True, env={"PATH": "/usr/bin:/bin", "HOME": str(self.root / "home")})
            at.write_text(GH.format(python=sys.executable, log=self.root / "gh.log", how=self.root / "gh.how", lists=self.root / "gh.lists"))
            at.chmod(0o755)
            self.bounce("workshop", 0.2)

    def models(self, which="workshop", url=""):
        """Gives that host what runs local models (the fake Claude in pi's place) and an Ollama at `url`: a check's own stand-in (checks/providers.py)."""
        at = self.root if which == "workshop" else self.root / "attic"
        for name, does in (("pi-claude", f"exec '{self.root}/bin/claude' \"$@\""), ("pi", "exit 1")):
            (at / "bin" / name).write_text(f"#!/bin/sh\n{does}\n")
            (at / "bin" / name).chmod(0o755)
        p = at / "config/baude/settings.json"
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(json.dumps({**(json.loads(p.read_text()) if p.exists() else {}), "ollama_url": url}))
        self.bounce(which, 0.2)

    def pulls(self, chat="clock"):
        """Gives acme/clock (git_repo.py's) 19 pull requests, one of each state among them, and has a chat (by its key) name them all. What's in them is made up."""
        self.filing()
        repo, long = "https://github.com/acme/clock/pull/", "Every hand of the clock is drawn from its own length, colour and speed"
        some = {12: ("A quieter tick", "MERGED", "quieter-tick"), 14: ("Fix the slow clock", "OPEN", "slow-clock"), 15: ("The wall is green", "CLOSED", "wall-colour"), 16: (long, "OPEN", "faces")}
        rows = []
        for n in range(12, 31):
            name, state, head = some.get(n, (f"Oil wheel number {n}", "OPEN", f"wheel-{n}"))
            rows.append({"number": n, "title": name, "state": state, "isDraft": n in (16, 20), "reviewDecision": "CHANGES_REQUESTED" if n == 21 else "", "headRefName": head, "isCrossRepository": False, "url": f"{repo}{n}"})
        body = "## Why\n\nThe hands went round once every **72 seconds**.\n\n- the minute hand moves\n- the hour hand moves too\n\n| Hand | Degrees |\n|---|---|\n| second | 6 |\n| minute | 0.1 |\n\n```python\nangle = seconds * 0.1 % 360\n```\n"
        who = lambda login, name: {"login": login, "name": name, "email": f"{login}@example.org"}
        page = lambda r: {**r, "body": body if r["number"] == 14 else "", "author": {"login": "rowan"}, "baseRefName": "main", "createdAt": "2026-03-02T09:30:00Z", "commits": [{"authors": [who("rowan", "Rowan Vale"), who("wren", "Wren Hollis")]}]}
        (self.root / "gh.lists").write_text(json.dumps({"issue": [], "pr": rows, "pages": {str(r["number"]): page(r) for r in rows}}))
        log = next(self.root.glob(f"claude/projects/*/{self.ids[chat]}.jsonl"))
        last = next(d for d in map(json.loads, reversed(log.read_text().strip().split("\n"))) if d.get("type") == "assistant")
        with open(log, "a") as out:
            out.write(json.dumps({**last, "parentUuid": last["uuid"], "uuid": str(uuid.uuid4()), "message": {**last["message"], "id": "msg_pulls", "content": [{"type": "text", "text": "Those are " + ", ".join(f"#{r['number']}" for r in rows) + "."}]}}) + "\n")

    def code(self, commits=60, behind=3):
        """Gives both hosts a made-up checkout to say they're from: Workshop the newest commit, Attic `behind` of it. One of them is a merge."""
        origin, env = self.root / "code.git", {"PATH": "/usr/bin:/bin", "HOME": str(self.root / "home"), "GIT_CONFIG_NOSYSTEM": "1", "GIT_ALLOW_PROTOCOL": "file"}
        def git(*a, given=None): return subprocess.run(["git", *map(str, a)], check=True, env=env, input=given, text=True, capture_output=True).stdout.strip()
        git("init", "-q", "--bare", "-b", "main", origin)
        first, said = int(time.time()) - commits * 3600, []
        def commit(ref, n, subject, *parents):
            who = f"Ada <ada@example.com> {first + n * 3600} +0000"
            said.append(f"commit {ref}\nmark :{len([x for x in said if x.startswith('commit')]) + 1}\nauthor {who}\ncommitter {who}\ndata {len(subject.encode())}\n{subject}\n" + "".join(parents) + f"M 100644 inline clock.txt\ndata {len(str(n))}\n{n}\n\n")
        for n in range(1, commits + 1): commit("refs/heads/main", n, f"Wind the clock, turn {n}")
        commit("refs/heads/side", commits, "Oil the hinge", f"from :{commits - 1}\n")
        commit("refs/heads/main", commits + 1, "Merge the hinge", f"from :{commits}\n", f"merge :{commits + 1}\n")
        git("-C", origin, "fast-import", "--quiet", given="".join(said))
        for at, back in ((self.root, 0), (self.root / "attic", behind)):
            git("clone", "-q", origin, at / "code")
            if back: git("-C", at / "code", "reset", "-q", "--hard", f"HEAD~{back}")
        for host in ("workshop", "attic"): self.bounce(host, 0.2)
        return {h: git("-C", at / "code", "rev-parse", "HEAD") for h, at in (("workshop", self.root), ("attic", self.root / "attic"))}

    def ongoing(self):
        """Feedback on acme/notes for Ongoing Feedback to show, one of each kind: open, a round running, ready with pictures, merged, rejected, closed."""
        def when(mins): return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time() - mins * 60))
        def mark(state, n, machine, shots=()): return "<!-- baude-fix " + json.dumps({"state": state, "round": n, "machine": machine, "shots": list(shots)}) + " -->\n### " + state + "\n\n"
        def issue(n, title, body, mins, comments=(), state="OPEN", reason=None):
            return {"number": n, "title": title, "body": body, "author": {"login": "ada"}, "url": f"https://github.com/acme/notes/issues/{n}", "state": state, "stateReason": reason, "createdAt": when(mins + 300), "updatedAt": when(mins),
                    "comments": [{"author": {"login": who}, "authorAssociation": "MEMBER", "body": text, "createdAt": when(at)} for who, text, at in comments]}
        def pull(n, of, state="OPEN", mins=5):
            return {"number": n, "url": f"https://github.com/acme/notes/pull/{n}", "state": state, "headRefName": f"fix/{of}", "headRefOid": "0" * 40, "isCrossRepository": False, "isDraft": False, "mergedAt": when(mins) if state == "MERGED" else None, "updatedAt": when(mins), "closingIssuesReferences": []}
        shots = [{"label": "The clock at noon", "before": "12/1/1-before.png", "after": "12/1/1-after.png"}, {"label": "A second face", "before": None, "after": "12/1/2-after.png"}]
        at = self.root / "data/baude/fixes/shots/12/1"
        at.mkdir(parents=True, exist_ok=True)
        for name, colour, size in (("1-before", (196, 92, 74), (640, 400)), ("1-after", (74, 140, 196), (640, 400)), ("2-after", (92, 168, 110), (300, 500))):
            (at / f"{name}.png").write_bytes(png(*size, colour))
        (self.root / "gh.lists").write_text(json.dumps({"issue": [
            issue(11, "The hour hand jumps at midnight", "It goes **back** an hour.\n\n- seen twice\n- see [the notes](https://example.com/notes)", 40),
            issue(12, "The clock's hands are the same length, so nobody can tell ten past two from ten to three", "Both hands look alike.", 12, [
                ("ada", "Could the minute hand be longer?", 200), ("bot", mark("ready", 1, "workshop", shots) + "The minute hand is a third longer now.", 12)]),
            issue(13, "The bell rings twice", "Every hour.", 3, [("bot", mark("working", 1, "attic"), 3)]),
            issue(14, "Numbers are hard to read", "Bigger, please.", 900, state="CLOSED", reason="COMPLETED"),
            issue(15, "Make it a sundial", "No batteries.", 2000, state="CLOSED", reason="NOT_PLANNED"),
            issue(16, "A typo on the box", "It says clokc.", 3000, state="CLOSED", reason="COMPLETED")],
            "pr": [pull(21, 12), pull(20, 14, "MERGED", 900)]}))

    def filed(self):
        """The issues Workshop has made since: {title, body}."""
        calls = [json.loads(x) for x in (self.root / "gh.log").read_text().splitlines()]
        return [{"title": c["args"][c["args"].index("--title") + 1], "body": c["said"]} for c in calls if c["args"][:2] == ["issue", "create"]]

    def said(self, chat, which="workshop"):
        """A chat's transcript as its host has it: its rows."""
        sid = self.ids.get(chat, chat)
        at = self.root / ("claude/projects" if which == "workshop" else "attic/claude/projects")
        if self.d.get("far"):
            # (hosts on another machine: test/away.py)
            subprocess.run(["rsync", "-a", "-e", "ssh -o BatchMode=yes -o ControlMaster=auto -o ControlPath=/tmp/bb-far-%C -o ControlPersist=300", f"{self.d['far']['host']}:{self.d['far']['root']}/{at.relative_to(self.root)}/", f"{at}/"], check=True, capture_output=True)
        for p in at.glob(f"*/{sid}.jsonl"):
            return [json.loads(x) for x in p.read_text().splitlines() if x]
        return []


def free():
    """A port nobody has."""
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def moved(root, info, port):
    """A copy of the template told it's here now: its name (as long as any other's) and its server's port."""
    old, new = info["name"].encode(), root.name.encode()
    for f in info["files"]:
        p = root / f
        st = p.stat()
        text = p.read_bytes().replace(old, new).replace(b"127.0.0.1:%d" % info["port"], b"127.0.0.1:%d" % port)
        p.write_bytes(text)
        os.utime(p, ns=(st.st_atime_ns, st.st_mtime_ns))
    for at in (root / "claude/projects", root / "attic/claude/projects"):
        for d in list(at.iterdir()) if at.exists() else []:
            d.rename(at / d.name.replace(info["name"], root.name))
    (root / "bin/claude").write_text(f"#!/bin/sh\nexec '{sys.executable}' -I -S '{HERE}/fake_claude.py' \"$@\" --settings-of '{root}/'\n")
    (root / "bin/claude").chmod(0o755)
    (root / "bin/codex").write_text(f"#!/bin/sh\nexec '{sys.executable}' -I -S '{HERE}/fake_codex.py' '{BINS}/fake-codex' \"$@\"\n")
    (root / "bin/codex").chmod(0o755)
    # (its folder in what it's started with: `down` ends it by that)
    for at in (root, root / "attic"):
        (at / "bin").mkdir(exist_ok=True)
        # (the Rust host's, and ours: each has its name and its folders to itself)
        for name, folder in (("emission", "emission"), ("emission-blood-agent", "emission-blood"), ("emission-blood", "emission-blood")):
            (at / "bin" / name).write_text(f"#!/bin/sh\nexec '{sys.executable}' -I -S '{HERE}/fake_emission.py' \"$@\" --folder {folder} --of '{at}/'\n")
            (at / "bin" / name).chmod(0o755)
    (root / "bin/docker").write_text(f"#!/bin/sh\nexec '{sys.executable}' -I -S '{HERE}/fake_docker.py' \"$@\" --at '{root}'\n")
    for tool, first in (("kubectl", ""), ("helm", "helm ")):
        (root / "bin" / tool).write_text(f"#!/bin/sh\nexec '{sys.executable}' -I -S '{HERE}/fake_kubectl.py' {first}\"$@\" --at '{root}'\n")
    for tool in ("docker", "kubectl", "helm"):
        (root / "bin" / tool).chmod(0o755)
    (root / "kube.json").write_text(json.dumps({"gone": [], "began": time.time()}))
    (root / "kubeconfig").write_text(subprocess.run([root / "bin/kubectl", "config-for-the-rig"], capture_output=True, text=True, check=True).stdout)
    # Record, as far as the menu's item goes: says that it was started, and ends. (With bin/record-stays there it doesn't end: harness_test.py)
    (root / "bin/record").write_text(f"#!/bin/sh\necho \"record $HOME $*\" >> '{root}/ran'\n[ -e '{root}/bin/record-stays' ] && exec /bin/sleep 600\nexit 0\n")
    (root / "bin/record").chmod(0o755)


def template(small, crowd=False):
    """The prepared hosts, made once for this seed and these programs, and used by every rig for a day."""
    # (of this file only what the prepared hosts are made with: making them takes a minute or two of a busy machine)
    h = hashlib.sha256("".join(inspect.getsource(f) for f in (make, sandbox, env_of, moved, links, Rig.start)).encode())
    for p in (HERE / "heavy.py", *sorted((HERE / "fixtures").iterdir()), BINS / "baude-daemon", BINS / "baude-server"):
        h.update(p.read_bytes() if p.stat().st_size < 5_000_000 else str(p.stat().st_size).encode())
    key = h.hexdigest()[:12] + ("-small" if small else "-crowd" if crowd else "")
    if os.environ.get("BAUDE_BUTTER"): key += "-butter"
    at, lock = TEMPLATES / key, TEMPLATES / (key + ".lock")
    TEMPLATES.mkdir(exist_ok=True)
    good = lambda: (at / "template.json").exists() and time.time() - (at / "template.json").stat().st_mtime < FRESH_S
    while not good():
        try:
            lock.mkdir()
        except FileExistsError:
            if time.time() - lock.stat().st_mtime > 300:
                with contextlib.suppress(OSError):
                    lock.rmdir()
            time.sleep(0.3)
            continue
        try:
            if not good():
                # (one at a time for every copy on this machine: the server's port is always the same)
                with open(TEMPLATES / "making", "w") as port:
                    fcntl.flock(port, fcntl.LOCK_EX)
                    made = make(small, crowd)
                if at.exists():
                    at.rename(TMP / f"bb-old-{secrets.token_hex(4)}")
                made.rename(at)
        finally:
            lock.rmdir()
    os.utime(at)                                # (`sweep`: in use)
    return at


def make(small, crowd=False):
    import heavy
    began = time.time()
    root, port = TMP / ("bb-" + "".join(secrets.choice(string.ascii_letters + string.digits) for _ in range(8))), free()
    root.mkdir()
    for d in ("run", "near", "attic/run"):
        (root / d).mkdir(parents=True, mode=0o700)
    for d in ("bin", "home", "attic/home"):
        (root / d).mkdir(parents=True)
    sandbox(root)
    heavy.write(root, small, crowd)
    (root / "links.json").write_text(json.dumps({"far": {"listen": str(root / "attic/run/link.sock"), "to": str(root / "attic/run/host.sock")}, "near": {"listen": str(root / "near/host.sock"), "to": str(root / "run/host.sock")}}))
    env = env_of(root)
    there = env_of(root, "attic")
    # (a page reaches Workshop by the link that can be slow or cut, as an app started with `env near` does)
    for name, e in (("host-command", {**env, "BAUDE_RUNTIME_DIR": str(root / "near")}), ("attic-command", there)):
        command = root / "bin" / name
        command.write_text("#!/bin/sh\nexec env -i " + " ".join(f"{k}='{v}'" for k, v in e.items()) + f" '{BINS}/baude-daemon' \"$@\"\n")
        command.chmod(0o755)
    rig = Rig("making")
    rig.file = root / "rig.json"
    rig.d = {"root": str(root), "port": port, "url": f"http://127.0.0.1:{port}", "owner": [os.getpid(), born(os.getpid())], "pids": {}, "ids": heavy.CHATS, "sockets": {"workshop": str(root / "run/host.sock"), "attic": str(root / "attic/run/host.sock")}}
    moved(root, {"name": root.name, "files": []}, port)
    asks = {}
    try:
        rig.save()
        for what in ("keep", "link", "workshop", "attic"):
            rig.start(what)
        rig.save()
        run = lambda *a, given=None: subprocess.run([str(x) for x in a], env=env, cwd=root / "home", input=given, text=True, capture_output=True, check=True, timeout=60).stdout
        run(BINS / "baude-server", "account", "add", ACCOUNT, "--data", root / "server", given=PASSWORD + "\n")
        rig.start("server")
        rig.save()
        rig.ready()
        hosts = {h: rig.host(h) for h in ("workshop", "attic")}
        hosts["workshop"].ask("link", where={"via": "unix", "path": str(root / "attic/run/link.sock")})
        if not small:
            made = heavy.settle(hosts, root, crowd)
            asks = made["asks"]
        cookie = wait(lambda: post(rig.d["url"], "/api/login", {"name": ACCOUNT, "password": PASSWORD})[0].split(";")[0], "the server", 60)
        if "in use" in (root / "server.log").read_text():     # (it's another's that answered: these hosts would be known only there)
            raise SystemExit(f"something else has port {port}")
        for name, e in (("Workshop", env), ("Attic", there)):
            code = json.loads(post(rig.d["url"], "/api/pairings", {}, cookie)[1])["code"]
            subprocess.run([str(BINS / "baude-server"), "pair", rig.d["url"], code, "--name", name], env=e, cwd=e["HOME"], text=True, capture_output=True, check=True, timeout=60)
        wait(lambda: any(m.get("name") == "Attic" for m in hosts["workshop"].ask("hello", client="test")["server"]["mesh"]["members"]), "Attic in Workshop's mesh")
        time.sleep(0.5)
        for h in hosts.values():
            h.close()
    except BaseException:
        for what in list(rig.d["pids"]):
            rig.stop(what)
        if os.environ.get("KEEP"):
            print(f"making the template failed; what's there: {root}", file=sys.stderr)
        else:
            shutil.rmtree(root, ignore_errors=True)
        raise
    for what in ("server", "link", "attic", "workshop", "keep"):
        rig.stop(what)
    if not small:
        heavy.rest(root, made)
    for p in list(root.rglob("*.sock*")) + [root / x for x in ("rig.json", "keep.log", "started", "used")]:
        p.unlink(missing_ok=True)
    files = []
    for p in root.rglob("*"):
        if p.is_file() and not p.is_symlink():
            b = p.read_bytes()
            if root.name.encode() in b or b"127.0.0.1:%d" % port in b:
                files.append(str(p.relative_to(root)))
    (root / "template.json").write_text(json.dumps({"name": root.name, "port": port, "cookie": cookie, "ids": heavy.CHATS, "asks": asks, "files": files}))
    print(f"made the hosts once for every rig: {time.time() - began:.0f} s", file=sys.stderr)
    return root


def post(url, path, body, cookie=None):
    q = urllib.request.Request(url + path, json.dumps(body).encode(), {"Content-Type": "application/json", "Origin": url, **({"Cookie": cookie} if cookie else {})})
    # (signing in is slow on a busy machine, and asked again it's only slower: the server works out each one)
    with urllib.request.urlopen(q, timeout=180) as r:
        return r.headers.get("set-cookie"), r.read()


ON_ITS_WAY = 1 << 20


# The links that can be slow, cut or lossy: one process a rig, told by links.json.
async def links(root):
    f, now, seen = root / "links.json", {}, 0
    open_ = {}
    tally, told = {}, {}                # bytes that went by, to the host and from it (`Rig.went`)

    def look():
        nonlocal seen
        m = f.stat().st_mtime_ns
        if m != seen:
            seen = m
            for name, d in json.loads(f.read_text()).items():
                now[name] = d
                if d.get("cut"):
                    for w in open_.pop(name, set()):
                        w.transport.abort()

    async def line(read):
        """The next line whole, however long it is, without reading on past it."""
        got = b""
        while True:
            try:
                return got + await read.readuntil(b"\n")
            except asyncio.LimitOverrunError as e:
                got += await read.readexactly(e.consumed)
            except asyncio.IncompleteReadError as e:
                return got + e.partial

    async def carry(name, read, write, up, back=None):
        # (no more than this is on its way: a link that took all it's given would have what's sent first hold up what's sent after it,
        # however its ends order theirs)
        due, ahead, going, gone = asyncio.Queue(), 0.0, 0, asyncio.Event()

        async def put(at, data):
            nonlocal going
            while going > ON_ITS_WAY:
                gone.clear()
                await gone.wait()
            going += len(data or b"")
            await due.put((at, data))

        async def out():
            nonlocal going
            while True:
                at, data = await due.get()
                await asyncio.sleep(max(0, at - time.monotonic()))
                if data is None:
                    return
                write.write(data)
                await write.drain()
                going -= len(data)
                gone.set()
        sender = asyncio.create_task(out())
        try:
            while data := await (line(read) if up or now[name].get("how") == "late" else read.read(65536)):
                d = now[name]
                tally.setdefault(name, [0, 0])[0 if up else 1] += len(data)
                if not up and d.get("ops"):         # (said in its hello and again as anything of it changes)
                    data = re.sub(rb'"server":\s*\{(?="id")', lambda m: m.group(0) + b'"ops":' + json.dumps(d["ops"]).encode() + b",", data)
                if not up and d.get("health"):
                    data = re.sub(rb'("health":\s*\{"items":\s*)\[[^\]]*\]', lambda m: m.group(1) + json.dumps(d["health"]).encode(), data)
                if not up and d.get("how") == "late":
                    if d["words"].encode() in data:
                        ahead = time.monotonic() + 1
                    await put(max(ahead, time.monotonic()), data)
                    continue
                if d.get("deaf") and not up:
                    continue
                if up and d.get("deny") and b'"op":"%s"' % d["deny"].split()[0].encode() in data.replace(b'": "', b'":"'):
                    if not d.get("ever"):
                        now[name] = {**d, "deny": ""}
                    back.write(json.dumps({"op": "error", "req": json.loads(data)["req"], **({"error": "the shed is locked"} if " " not in d["deny"] else
                               {"error": "access denied", "code": "access_denied", "detail": "Host Write is needed on Workshop", "denied": "host_write"})}).encode() + b"\n")
                    continue
                if up and d.get("how") == "parts" and b'"op":"inbox_picture"' in data.replace(b'": "', b'":"'):
                    whole, at = json.loads(data), pathlib.Path(d["words"])
                    q = whole.get("msg", whole)         # (passed on by another host, it's wrapped)
                    with open(at, "rb") as f:
                        f.seek(q.get("offset") or 0)
                        part = f.read(min(q.get("limit") or 1 << 22, 1 << 22))
                    tally[name][1] += len(part)
                    said = {"op": "inbox_picture_data", "mime": "video/mp4", "data": base64.b64encode(part).decode(), "size": at.stat().st_size, "req": q["req"]}
                    back.write(json.dumps({"op": "data", "r": whole["t"], "msg": said} if "msg" in whole else said).encode() + b"\n")
                    continue
                if up and d.get("how") == "ignore" and d.get("words") and d["words"].encode() in data.replace(b'": "', b'":"'):
                    now[name] = {**d, "words": ""}
                    continue
                words = up and d.get("how") not in ("late", "parts", "ignore") and d.get("words")
                if words and words.encode() in data and any(b'"op":"%s"' % o in data.replace(b'": "', b'":"') for o in (b"input", b"queue", b"inbox_say", b"start", b"memory", b"bot_docs")):
                    if d["how"] == "refuse":
                        now[name] = {**d, "words": ""}
                        said = json.dumps({"op": "error", "req": json.loads(data)["req"], "error": "the shed is locked"}).encode() + b"\n"
                        asyncio.get_running_loop().call_later(2, back.write, said)
                        continue
                    now[name] = {**d, "words": "", "away": time.monotonic() + 3, "deaf": True}
                    if d["how"] == "taken":
                        write.write(data)
                        await write.drain()
                    await asyncio.sleep(0.3)
                    for w in open_.pop(name, set()):
                        w.transport.abort()
                    return
                if d.get("rate"):
                    ahead = max(ahead, time.monotonic()) + len(data) / d["rate"]
                await put(max(ahead, time.monotonic()) + d.get("delay", 0) if d.get("rate") else time.monotonic() + d.get("delay", 0), data)
        except (OSError, asyncio.IncompleteReadError):
            pass
        await due.put((time.monotonic() + now[name].get("delay", 0), None))
        with contextlib.suppress(OSError):
            await sender
        write.close()

    async def serve(name):
        async def one(read, write):
            d = now[name]
            if d.get("other"):
                write.write(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n")
                await write.drain()
                return await asyncio.sleep(1)
            if d.get("cut") or d.get("away", 0) > time.monotonic():
                return write.transport.abort()
            d.pop("deaf", None)
            try:
                r2, w2 = await asyncio.open_unix_connection(d["to"], limit=1 << 16)
            except OSError:
                return write.transport.abort()
            open_.setdefault(name, set()).update((write, w2))
            await asyncio.gather(carry(name, read, w2, True, write), carry(name, r2, write, False), return_exceptions=True)
            open_.get(name, set()).difference_update((write, w2))
        pathlib.Path(now[name]["listen"]).unlink(missing_ok=True)
        return await asyncio.start_unix_server(one, now[name]["listen"], limit=1 << 16)

    look()
    keep = [await serve(name) for name in now]
    while keep:
        await asyncio.sleep(0.05)
        look()
        if tally != told:
            told = {k: v[:] for k, v in tally.items()}
            (root / "went.new").write_text(json.dumps(told))
            (root / "went.new").replace(root / "links.went")


# What looks after a rig while it's up: one process a rig.
def keep(root, file, unused):
    """Writes down all that's started from it (by the hosts, and by the apps: what was started may outlive what started it), and brings it
    down when it's unused, its script has ended or its folder has gone."""
    seen, rig, n = {}, Rig(file.stem[4:], file), 0
    log = lambda why: open(HERE.parent / ".tmp/rigs.log", "a").write(f"{time.strftime('%d %b %H:%M:%S')} {rig.name or 'rig'} ({root.name}) came down: {why}\n")
    while True:
        time.sleep(0.25)
        n += 1
        try:
            d = json.loads(rig.file.read_text())
        except (OSError, ValueError):
            d = None
        if not root.exists():
            return
        if d and d["root"] == str(root):
            rig.d = d
        todo = [(pid, "") for pid, _ in rig.d["pids"].values() if pid != os.getpid()]
        for f in root.glob("apps/*/pid"):
            with contextlib.suppress(OSError, ValueError):
                todo.append((int(f.read_text()), f.parent.name))
        todo += [(p, a) for p, (_, a) in seen.items()]
        done = set()
        while todo:
            pid, app = todo.pop()
            if pid in done:
                continue
            done.add(pid)
            for c in children(pid):
                if c not in seen:
                    b = born(c)
                    if not b:
                        continue
                    seen[c] = (b, app)
                    with open(root / "started", "a") as out:
                        out.write(json.dumps({"pid": c, "born": b, "app": app}) + "\n")
                todo.append((c, seen[c][1]))
        if n % 40 == 0:
            seen = {p: (b, a) for p, (b, a) in seen.items() if born(p) == b}
        owner = rig.d.get("owner")
        why = ""
        if owner and n % 4 == 0 and born(owner[0]) != owner[1]:
            why = f"the script it was for (pid {owner[0]}) has ended"
        elif n % 4 == 0 and time.time() - ((root / "used").stat().st_mtime if (root / "used").exists() else root.stat().st_mtime) > unused * (6 if owner else 1):      # (a run's own checks may each be on hosts of their own for long)
            why = f"nobody used it for {unused / 60:g} minutes"
        if why:
            rig.d["pids"].pop("keep", None)
            left = rig.down()
            log(why + "".join(f"; left running by {a or 'a chat'}: {what[:120]}" for _, _, what, a in left))
            blame(left)
            return


def blame(left):
    """A check whose run was cut short, and that left something running, has failed: in day.py's own words."""
    with open(HERE.parent / ".tmp/results.jsonl", "a") as out:
        for _, _, what, app in left:
            if app.count("-") >= 3:
                name, on, look, wide = app.split("-")[:4]
                out.write(json.dumps({"at": int(time.time()), "check": name, "ids": [], "way": f"{on} {look}{' narrow' if int(wide) < 1000 else ''}", "result": "failed", "why": f"it left running: {what[:200]}", "s": 0}) + "\n")


def main(argv):
    if argv[:1] == ["_keep"]:
        return keep(pathlib.Path(argv[1]), pathlib.Path(argv[2]), float(argv[3]))
    if argv[:1] == ["_link"]:
        return asyncio.run(links(pathlib.Path(argv[1])))
    name = argv[argv.index("--name") + 1] if "--name" in argv else ""
    if name:
        argv = [a for i, a in enumerate(argv) if a != "--name" and argv[i - 1] != "--name"]
    what, rest = (argv or ["help"])[0], argv[1:]
    rig = Rig(name)
    if what == "up":
        began = time.time()
        rig.up(small="--small" in rest)
        print(json.dumps({**{k: rig.d[k] for k in ("root", "url", "account", "password", "sockets")}, "chats": len(rig.ids), "seconds": round(time.time() - began, 1)}, indent=1))
    elif what == "down":
        for f in sorted((HERE.parent / ".tmp").glob("rig*.json")) if "--all" in rest else [rig.file]:
            n = f.stem[4:]
            for _, _, was, app in Rig(n).down():
                print(f"ended what {app or 'a chat'} left running: {was[:200]}")
    elif not rig.d:
        if what in ("status", "bounce", "link", "env", "ask", "chats"):
            log = HERE.parent / ".tmp/rigs.log"
            print(log.read_text().splitlines()[-1] if log.exists() else "", file=sys.stderr)
            raise SystemExit("no rig up here: python3 -I test/rig.py up")
        print(__doc__)
    elif what == "status":
        for k, (pid, when) in rig.d["pids"].items():
            print(f"{k:9} {'up' if born(pid) == when else 'GONE'}  pid {pid}")
        print(rig.d["root"], rig.d["url"], json.dumps({k: {a: b for a, b in v.items() if a not in ("listen", "to")} or "ok" for k, v in json.loads((rig.root / "links.json").read_text()).items()}))
        for h in ("workshop", "attic"):
            c = rig.host(h).chats().values()
            print(f"{h}: {len(c)} chats,", ", ".join(f"{sum(x['state'] == s for x in c)} {s}" for s in ("working", "waiting", "idle", "stopped")))
    elif what == "bounce":
        rig.bounce(rest[0] if rest else "server", float(rest[1]) if len(rest) > 1 else 3)
    elif what == "link":
        rig.link(rest[0], rest[1], " ".join(rest[2:]))
    elif what == "env":
        print("\n".join(f"{k}={v}" for k, v in rig.env(rest[0] if rest else "workshop").items()))
    elif what == "ask":
        h = "attic" if "--host" in rest else "workshop"
        body = next((r for r in rest[1:] if r.startswith("{")), "{}")
        print(json.dumps(rig.host(h).ask(rest[0], **json.loads(body)), indent=1, ensure_ascii=False))
    elif what == "chats":
        names = {c["id"]: (c.get("bot") or {}).get("name") or c.get("title") for h in ("workshop", "attic") for c in rig.host(h).chats().values()}
        for k, i in rig.ids.items():
            if not rest or " ".join(rest).lower() in f"{k} {names.get(i)}".lower():
                print(f"{k:16} {i}  {names.get(i)}")
    else:
        print(__doc__)


if __name__ == "__main__":
    main(sys.argv[1:])
