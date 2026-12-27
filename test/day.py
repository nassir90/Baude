#!/usr/bin/env python3
"""A person's day, done by a script as a person does it: every check of test/checks at once, each in an app of its own.

    python3 -I test/day.py                    all of it, about a minute
    python3 -I test/day.py D-26 menus 3-14    those D-ids, checks or musts
    ... --light --dark --web  only those ways (--app: without the page; --looks: the page in every look)    --twice  each two times in a row     --jobs N (5 at most on a Mac)
    ... --rig NAME            on a host of yours that's up (`main` is rig.py's own), not one made for the run
    ... --failed              what failed the last time        --list  what there is
    ... --once                each in one look (dark and wide where it has that)    --not A,B    without those    --minutes N    stops then, saying what's left
    ... --long                a part of something longer (round.py's): on a Mac it shares the long runs' two places, however few it has
    ... --again               what fails is tried once more, by itself, at the end: it says which only fail beside others

One run at a time on a machine: a second waits for its turn, saying so. However it ends, all it started ends with it; a check that left
something running (a program the app opened, say) has failed, by name.

Prints passed, failed and not built, by D-id; a failure's picture is in .tmp/shots. Results are added to .tmp/results.jsonl.
"""
import collections, concurrent.futures as futures, contextlib, fcntl, functools, json, os, pathlib, re, select, signal, subprocess, sys, tempfile, threading, time, traceback
HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import rig as rigs
import checks

TOP = HERE.parent
RESULTS = TOP / ".tmp/results.jsonl"


class TooLong(Exception):
    pass


def record(rows):
    RESULTS.parent.mkdir(exist_ok=True)
    with open(RESULTS, "a") as out:
        for r in rows:
            out.write(json.dumps({"at": int(time.time()), **r}) + "\n")


def row(c, way, outcome, why, s):
    return {"check": c.name, "ids": c.ids, "way": way, "result": outcome, "why": why[:400], "s": round(s, 1)}


def fresh(app, web):
    """Says when what's built is older than what it's built from."""
    from_ = [f for d in ("wire", "words", "look", "kit", "client", "views", "desktop", "web") for f in (TOP / d).rglob("*") if f.suffix in (".blood", ".m", ".js", ".css") and "dist" not in f.parts]
    for wanted, built, of, how in ((app, "desktop/baude", [f for f in from_ if "web" not in f.relative_to(TOP).parts], "./sandboxed-blood build desktop -o desktop/baude"), (web, "web/dist/surface.wasm", [f for f in from_ if "desktop" not in f.relative_to(TOP).parts], "./web/build.sh")):
        if built == "desktop/baude" and os.environ.get("BAUDE_DESKTOP"):
            print("the app: " + os.environ["BAUDE_DESKTOP"], flush=True)
            continue
        if wanted and not (TOP / built).exists():
            sys.exit(f"no {built}: {how}")
        if wanted and (TOP / built).stat().st_mtime < max(f.stat().st_mtime for f in of):
            print(f"{built} is older than its sources: {how}")


def likely(todo, jobs, minutes=None):
    """About how many seconds these checks take: as long as each took last time here."""
    took = {}
    with contextlib.suppress(OSError):
        for l in RESULTS.read_text().splitlines():
            with contextlib.suppress(ValueError, KeyError):
                d = json.loads(l)
                took[d["check"], d["way"]] = d["s"]
    s = [took.get((c.name, says(on, w)), 15) for c, on, w, _ in todo]
    est = 20 + max(max(s), sum(s) / jobs)
    return round(min(est, 60 * minutes) if minutes else est)


@functools.cache
def capped():
    """Whether what's started here is held to a group's limit of memory and processes: more browsers than three don't fit in it."""
    r = subprocess.run(["systemctl", "--user", "show", "baudeblood.slice", "-p", "MemoryMax", "--value"], capture_output=True, text=True).stdout.strip() if sys.platform == "linux" else ""
    return r.isdigit() and int(r) < 8 << 30


ASKS = threading.Lock()


@contextlib.contextmanager
def slot(many=False):
    """A turn at the machine: every copy's runs together have so many checks going at once (three where what's started is held to a limit, on a Mac
    what its processors can do), and one waiting its turn isn't yet on its own clock. On a Mac a run of `many` has two of them at most, with every
    other such run, so that a few checks needn't wait for hundreds. One check of a run asks at a time, so a run with many at once has no more turns
    than another. Let go of by itself, however this ends."""
    if not capped() and not rigs.MAC:
        yield
        return
    at = pathlib.Path("/tmp/bb-slots")
    at.mkdir(exist_ok=True)
    files = [open(at / str(n), "w") for n in range(3 if capped() else 2 if many else os.cpu_count() // (3 if rigs.low_power() else 2))]
    def had():
        for f in reversed(files):           # (the two that long runs may have, last)
            with contextlib.suppress(BlockingIOError):
                fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
                return True
    try:
        with ASKS:
            while not STOPPED.is_set() and not had():
                time.sleep(0.2)
        yield
    finally:
        for f in files:
            f.close()


def ways(c, web, every=False):
    """The ways a check is run: the window's looks, then the page if it's asked of it too, in its first look (`every`: in each)."""
    return [("app", w) for w in c.ways if c.web != "only"] + ([("web", w) for w in (c.ways if every else c.ways[:1])] if web and c.web else [])


def says(on, way):
    return f"{on} {'light' if way.light else 'dark'}{' narrow' if way.size[0] < 1000 else ''}"


def one(name, on, way, n, rig_name):
    """One check in this process: (outcome, why, seconds)."""
    c = next(c for c in checks.ALL if c.name == name)
    way = checks.Way(*way)
    began, p, own, tag = time.time(), None, None, f"{name}-{on}-{'light' if way.light else 'dark'}-{way.size[0]}{'-2' if n else ''}"

    def late(*_):
        raise TooLong()

    def alone(parent=os.getppid()):
        while os.getppid() == parent:
            time.sleep(0.5)
        os.kill(os.getpid(), signal.SIGTERM)    # (day.py was ended with no time to say so)
    rigs.tidy()
    threading.Thread(target=alone, daemon=True).start()
    signal.signal(signal.SIGALRM, late)
    signal.alarm(int((c.seconds + (15 if c.own else 0)) * rigs.longer()))
    try:
        if c.own:
            own = rigs.Rig(f"day-{os.getpid()}")
            own.up(owner=os.getpid())
        r = own or rigs.Rig(rig_name)
        if not r.d:
            raise SystemExit("the hosts have gone")
        if c.settings and on != "web":
            (r.root / "apps" / tag / "app").mkdir(parents=True, exist_ok=True)
            (r.root / "apps" / tag / "app/settings.json").write_text(json.dumps(c.settings))
        if on == "web":
            p = checks.hand(checks.Web)(r, name=tag, light=way.light, size=way.size, touch=way.touch)
        elif c.record:
            notes = r.root / "notes" / tag
            notes.mkdir(parents=True, exist_ok=True)
            (notes / "records.json").write_text(json.dumps(c.record()))
            p = checks.hand(checks.Desktop)(r, name=tag, light=way.light, size=way.size, near=c.near, env={"BAUDE_APP": "record", "RECORD_BLOOD_DATA": str(notes)})
            p.notes = notes
        else:
            p = checks.hand(checks.Desktop)(r, name=tag, light=way.light, size=way.size, near=c.near, env={"BAUDE_APP": c.app} if c.app else {})
        p.see(("Home" if c.record()["records"] else "Make a Notebook") if c.record else "Multiplex" if c.app == "multiplex" else "Default" if c.app == "emission" else "Juniper", 15)
        try:
            p.settle(0.5, 4)                    # (the list sorts itself as the hosts' chats come)
        except checks.Wrong:
            pass
        c.f(p)
        got = ("not measured", "low power: " + "; ".join(checks.LATE)) if checks.LATE else ("passed", "")
    except checks.NotBuilt as e:
        got = "not built", f"no {e}"
    except checks.Wrong as e:
        got = "failed", str(e)
    except StopIteration as e:
        where = [f for f in traceback.extract_tb(e.__traceback__) if "/checks/" in f.filename]
        got = "failed", f"what it looks for isn't there, at {where[-1].line if where else '?'}"
    except TooLong:
        where = [f for f in traceback.extract_tb(sys.exc_info()[2]) if "/checks/" in f.filename]
        got = "failed", f"not done after {c.seconds * rigs.longer():.0f} s, at line {where[-1].lineno if where else '?'}: {where[-1].line if where else ''}"
    except (Exception, SystemExit) as e:
        # (what went wrong is its last line, and only so much is kept: not the marks a newer Python puts under each)
        got = "broke", "\n".join(l for l in "".join(traceback.format_exception(type(e), e, e.__traceback__)[-3:]).splitlines() if l.strip(" ~^"))[-700:]
    # (not where the check parted them itself: that failure is the app's)
    if got[0] in ("failed", "broke") and p and not getattr(p.rig, "parted", False) and any("Lost the connection to daemon" in f.all for f in p.frames[-400:]):
        got = "not measured", "the app lost its own host for a moment: " + got[1]
    signal.alarm(20)
    try:
        if got[0] in ("failed", "not built") and p and not p.over():
            try:
                p.shot(f"{tag}.png")
            except Exception:
                pass
            if on == "web":
                try:                    # (why it gave a host up, as the page's console has it: web/page/baude.js)
                    lost = [str(x) for x in p.call("said") if re.match("baude: .*(ended by|closed by|held up)", str(x))]
                    got = got[0], got[1] + "".join(f"\n          {x}" for x in lost[-6:])
                    held = max((float(x) for x in re.findall(r"page was held up ([\d.]+) s", "\n".join(lost))), default=0)
                    if got[0] == "failed" and held > 3 and os.getloadavg()[0] > 2 * os.cpu_count():
                        # (nothing of the page's ran for so long, on a machine with twice the work it can do: it says nothing of the page)
                        got = "not measured", f"this machine held the page up {held:.0f} s: {got[1]}"
                except Exception:
                    pass
    finally:
        left = []
        try:
            if p:
                p.kill()
                left = p.left()
        except BaseException:
            pass
        signal.alarm(0)
        if own:
            left += [what for _, _, what, _ in own.down()]
        if left:
            got = "failed", f"it left running: {'; '.join(w[:200] for w in left)}" + (f" (and {got[1]})" if got[1] else "")
    return (*got, time.time() - began)


def blame(results, done, born, what, app):
    """What was still running at the end fails the check that left it: known by its app; for what a chat on a host started, whichever were on as it began."""
    when = next((time.mktime(time.strptime(born, f)) for f in ("%a %d %b %H:%M:%S %Y", "%a %b %d %H:%M:%S %Y") if parses(born, f)), 0)
    named = [i for i, (c, way, *_) in enumerate(results) if app.startswith(f"{c.name}-{'-'.join(way.split()[:2])}-") and ("narrow" in way) == (int(app.split("-")[3]) < 1000)]
    on = named or [i for i, r in enumerate(results) if done[i] - r[4] - 1 <= when <= done[i]]
    for i in on:
        c, way, outcome, why, s = results[i]
        said = f"it left running: {what[:200]}" if len(on) == 1 else f"it, or one of the {len(on) - 1} beside it, left running: {what[:200]}"
        results[i] = c, way, "failed", said, s
        print(f"failed    {c.name} ({way}): {said}", flush=True)
    if not on:
        print(f"failed    a check cut short{' (' + app + ')' if app else ''} left running: {what[:200]}", flush=True)


def parses(text, form):
    try:
        return bool(time.strptime(text, form))
    except ValueError:
        return False


GOING, STOPPED = {}, threading.Event()


def stop():
    """Ends the checks that are on, each with what it started, and starts no more."""
    STOPPED.set()
    for p in list(GOING):
        with contextlib.suppress(ProcessLookupError):
            os.kill(p.pid, signal.SIGTERM)
    until = time.time() + 12
    while GOING and time.time() < until:
        time.sleep(0.1)
    for p in list(GOING):
        with contextlib.suppress(ProcessLookupError):
            os.killpg(p.pid, signal.SIGKILL)


def apart(c, on, way, n, rig_name, many=False):
    with slot(many):
        return in_turn(c, on, way, n, rig_name)


class Forks:
    """The checks loaded once, in a process that does nothing else, and each begun as a copy of it: loading them takes a new process seconds
    of a busy machine's time, more than many a check. Gone when this one is, and its checks with it (`alone`)."""

    def __init__(self):
        self.p = subprocess.Popen([sys.executable, "-I", __file__, "--forks"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1, start_new_session=True)
        self.lock, self.news, self.n, self.pids, self.over = threading.Lock(), threading.Condition(), 0, {}, set()
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        for line in self.p.stdout:
            what, n, pid = line.split()
            with self.news:
                if what == "on":
                    self.pids[int(n)] = int(pid)
                else:
                    self.over.add(int(n))
                self.news.notify_all()
        with self.news:
            self.p.wait()
            self.news.notify_all()


class Forked:
    """One of them, as much of a Popen as is asked of it here."""

    def __init__(self, forks, args):
        self.of, self.said = forks, tempfile.NamedTemporaryFile("r", prefix="bb-check-", errors="replace")
        with forks.lock:
            forks.n += 1
            self.n = forks.n
            forks.p.stdin.write(json.dumps([self.n, self.said.name, args]) + "\n")
            forks.p.stdin.flush()
        with forks.news:
            forks.news.wait_for(lambda: self.n in forks.pids or forks.p.poll() is not None, 60)
        if self.n not in forks.pids:
            raise ValueError("the process the checks are begun from has gone")
        self.pid = forks.pids[self.n]

    def ended(self, timeout=None):
        with self.of.news:
            return self.of.news.wait_for(lambda: self.n in self.of.over or self.of.p.poll() is not None, timeout)

    def out(self):
        self.said.seek(0)
        return self.said.read()

    def communicate(self, timeout=None):
        if not self.ended(timeout):
            raise subprocess.TimeoutExpired("the check", timeout)
        return self.out(), None


FORKS = None


def forks():
    """The process checks are begun from: reads a line for each, says when it's on and when it's over."""
    checks.load()
    signal.signal(signal.SIGCHLD, lambda *_: None)
    wakes, wake = os.pipe()
    os.set_blocking(wake, False)
    signal.set_wakeup_fd(wake, warn_on_full_buffer=False)
    on, half = {}, b""
    say = lambda *w: os.write(1, (" ".join(map(str, w)) + "\n").encode())
    while True:
        ready = select.select([0, wakes], [], [])[0]
        if wakes in ready:
            os.read(wakes, 4096)
            while on:
                pid, _ = os.waitpid(-1, os.WNOHANG)
                if not pid:
                    break
                say("over", on.pop(pid), pid)
        if 0 in ready:
            got = os.read(0, 1 << 16)
            if not got:
                return 0
            *lines, half = (half + got).split(b"\n")
            for l in lines:
                n, said, args = json.loads(l)
                pid = os.fork()
                if pid:
                    on[pid] = n
                    say("on", n, pid)
                    continue
                code = 1
                try:
                    os.setsid()
                    signal.set_wakeup_fd(-1)
                    signal.signal(signal.SIGCHLD, signal.SIG_DFL)
                    null, to = os.open(os.devnull, os.O_RDONLY), os.open(said, os.O_WRONLY)
                    for a, b in ((null, 0), (to, 1), (to, 2)):
                        os.dup2(a, b)
                    for fd in (wakes, wake, null, to):
                        os.close(fd)
                    print("\n" + json.dumps({"one": one(*args)}))
                    code = 0
                except BaseException:
                    traceback.print_exc()
                finally:
                    with contextlib.suppress(BaseException):
                        sys.stdout.flush()
                        sys.stderr.flush()
                    os._exit(code)


def in_turn(c, on, way, n, rig_name):
    """`one` in a process of its own, ended with all it started if it doesn't end by itself."""
    began = time.time()
    if STOPPED.is_set():
        return "broke", "cut short", 0
    try:
        p = Forked(FORKS, [c.name, on, way, n, rig_name])
    except (ValueError, OSError) as e:
        return "broke", str(e), time.time() - began
    GOING[p] = 1
    try:
        out = p.communicate(timeout=c.seconds * rigs.longer() + 60)[0]
        return json.loads(out[out.rindex("\n{") + 1 if "\n{" in out else out.index("{"):])["one"]
    except (subprocess.TimeoutExpired, ValueError) as e:
        try:
            os.killpg(p.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        return "broke", f"{type(e).__name__}: {(p.out() or str(e))[-500:]}", time.time() - began
    finally:
        GOING.pop(p, None)


def main(argv):
    if {"--help", "-h"} & set(argv):
        return print(__doc__.strip())
    if argv == ["--forks"]:
        return forks()
    rigs.tidy()
    if sys.platform == "darwin" and os.nice(0) < 12:
        os.nice(12 - os.nice(0))  # (the owner works on this machine: a run waits for what they do)
    flags = {a for a in argv if a.startswith("--")}
    if {"--dark", "--light"} <= flags:
        flags -= {"--dark", "--light"}  # (both is every look)
    jobs = int(argv[argv.index("--jobs") + 1]) if "--jobs" in flags else 3 if capped() else min(5, os.cpu_count())
    if rigs.MAC and jobs > 5:
        print("5 at once at most on this Mac")
        jobs = 5
    rig_name = argv[argv.index("--rig") + 1] if "--rig" in flags else f"day{os.getpid()}"
    want = [a for i, a in enumerate(argv) if not a.startswith("--") and argv[i - 1] not in ("--jobs", "--rig", "--not", "--minutes")]
    without = set(argv[argv.index("--not") + 1].split(",")) if "--not" in flags else set()
    rig_name = "" if rig_name == "main" else rig_name
    every = checks.load()
    if "--failed" in flags:
        last = {}
        for l in RESULTS.read_text().splitlines():
            d = json.loads(l)
            last[d["check"], d["way"]] = d["result"]
        want += sorted({c for (c, _), r in last.items() if r in ("failed", "broke")})
    chosen = [c for c in every if not want or c.name in want or c.f.__name__ in want or c.f.__module__.split(".")[-1] in want or set(c.ids) & set(want)]
    missing = [w for w in want if not any(c.name == w or c.f.__name__ == w or w in c.ids or c.f.__module__.endswith("." + w) for c in every)]
    if missing:
        print("no check for " + ", ".join(missing))
    if "--list" in flags:
        for c in chosen:
            print(f"{c.name:22} {' '.join(c.ids):24} {c.what}")
        return 0
    todo = []
    for c in chosen:
        looks = [] if c.name in without else ways(c, "--app" not in flags, "--looks" in flags)
        looks = [(on, w) for on, w in looks if not (("--light" in flags and not w.light) or ("--dark" in flags and w.light) or ("--web" in flags and on != "web"))]
        if "--once" in flags:
            looks = [next((l for l in looks if l[1] == checks.DARK), looks[0])] if looks else []
        for on, w in looks:
            todo += [(c, on, w, n) for n in range(2 if "--twice" in flags else 1)]
    if not todo:
        print("nothing to run: no check that's asked for has that look (--list says what there is)")
        return 1
    fresh(any(on == "app" for _, on, _, _ in todo), any(on == "web" for _, on, _, _ in todo))
    rigs.sweep()
    # (one check by its name goes beside a run; where there's a limit `slot` shares the machine out, check by check)
    if not capped() and len({c.name for c, *_ in todo}) > 1:
        rigs.turn("day.py " + " ".join(argv), len(todo), likely(todo, jobs, float(argv[argv.index("--minutes") + 1]) if "--minutes" in flags else None))
    if rigs.longer() > 1:
        print(f"{'This Mac is saving power, and speed is not measured' if rigs.low_power() else 'This machine is busy'}: what's waited for has {rigs.longer():.1f} times as long.", flush=True)
    os.environ["BAUDE_LONGER"] = str(rigs.longer())
    global FORKS
    FORKS = Forks()
    r = rigs.Rig(rig_name)
    mine = not r.d
    if mine:
        r.up(owner=os.getpid())
    # (the longest first, so nothing long is left to the end)
    todo.sort(key=lambda t: -(t[0].seconds + 60 * t[0].own))
    began, results, written, done, whole = time.time(), [], [], [], False
    ends = time.time() + 60 * float(argv[argv.index("--minutes") + 1]) if "--minutes" in flags else 0
    try:
        with futures.ThreadPoolExecutor(jobs) as pool:
            going = {pool.submit(apart, c, on, w, n, rig_name, len(todo) > 60 or "--long" in flags): (c, on, w) for c, on, w, n in todo}
            try:
                for f in futures.as_completed(going, ends - time.time() if ends else None):
                    c, on, w = going[f]
                    outcome, why, s = f.result()
                    if "SystemExit: the hosts have gone" in why:
                        raise SystemExit("the hosts have gone: .tmp/rigs.log says why")
                    results.append((c, says(on, w), outcome, why, s))
                    written.append(results[-1])
                    record([row(*results[-1])] if why != "cut short" else [])
                    done.append(time.time())
                    if rigs.TURN:
                        rigs.TURN.done(len(results))
                    whole = len(results) == len(todo)
                    if outcome != "passed" or want:
                        print(f"{outcome:9} {c.name} ({says(on, w)}, {s:.0f} s): {why[:600] or c.what}", flush=True)
            except BaseException as e:
                for f in going:
                    f.cancel()
                stop()
                if not isinstance(e, futures.TimeoutError):
                    raise
                had = {(c.name, way) for c, way, *_ in results}
                print("not run in that time: " + ", ".join(sorted({c.name for c, on, w, _ in todo if (c.name, says(on, w)) not in had})), flush=True)
        if "--again" in flags:
            for i, (c, way, outcome, why, _) in enumerate(results):
                if outcome in ("failed", "broke"):
                    on, w = next((on, w) for d, on, w, _ in todo if d is c and says(on, w) == way)
                    outcome, why2, s = apart(c, on, w, 1, rig_name)
                    results[i] = (c, way, "beside others" if outcome == "passed" else outcome, why if outcome == "passed" else why2, s)
                    print(f"by itself: {outcome:9} {c.name} ({way}, {s:.0f} s): {why2[:600] or c.what}", flush=True)
    finally:
        for _, born, what, app in r.down() if mine else []:
            blame(results, done, born, what, app)
        record([row(*r) for r, was in zip(results, written) if r != was and r[3] != "cut short"])       # (what being tried again, or what it left, has changed)
        if not whole:
            print(f"cut short: {len(results)} of {len(todo)} done; all it started has ended", flush=True)
    by = collections.defaultdict(set)
    for c, _, outcome, _, _ in results:
        for i in c.ids:
            if i.startswith("D-"):
                by[i].add(outcome)
    line = lambda want: " ".join(sorted((i for i, o in by.items() if want(o)), key=lambda i: int(i[2:]))) or "none"
    count = collections.Counter(o for _, _, o, _, _ in results)
    print(f"\n{len(results)} in {time.time() - began:.0f} s: " + ", ".join(f"{n} {o}" for o, n in count.most_common()))
    print("passed    " + line(lambda o: o == {"passed"}))
    print("failed    " + line(lambda o: o & {"failed", "broke"}))
    if "--again" in flags:
        print("failed only beside others  " + line(lambda o: "beside others" in o and not o & {"failed", "broke"}))
    print("not built " + line(lambda o: "not built" in o and not o & {"failed", "broke"}))
    if rigs.low_power():
        print("not measured " + line(lambda o: "not measured" in o and not o & {"failed", "broke", "not built"}))
    if not want:
        print("no check  " + (" ".join(f"D-{n}" for n in range(1, 54) if n != 52 and f"D-{n}" not in by) or "none") + "   (D-52, and what else must be quick: speed.py)")
    return 0 if set(count) <= {"passed", "not measured"} else 1


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
