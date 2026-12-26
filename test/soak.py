#!/usr/bin/env python3
"""Our host under what a real day does to it, hours pressed into minutes: each scene about a minute, by a seed, so a find can be run again.

    python3 -I test/soak.py                          # every scene, ours
    python3 -I test/soak.py forty killed --seed 7    # these, by that seed
    python3 -I test/soak.py killed --rust            # the Rust host under the same (--both: one after the other)
    ... --rounds 4                                                     # the same scene so often on one host: whether its memory goes on growing

After each: every message is there once and in order, in the transcript and for every head that stayed; nothing it started is left; its memory,
open files and processor are back where they were; its loop was never held long (a head of its own asks `hello` all the while, and how long that took
is said beside the machine's load: on a busy machine it's the machine's too). BAUDE_DAEMON names our program (.tmp/baude-daemon)."""
import base64, calendar, collections, contextlib, hashlib, json, os, pathlib, random, re, resource, selectors, shutil, signal, socket, struct, subprocess, sys, threading, time, uuid

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import host, mesh, rig

MARK = re.compile(r"\bm\d+-\d+\b")


def words_of(v):
    """All that's said in it, as text."""
    return v if isinstance(v, str) else " ".join(map(words_of, v.values() if isinstance(v, dict) else v)) if isinstance(v, (dict, list)) else ""


def cpu(pid):
    f = pathlib.Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()
    return (int(f[11]) + int(f[12])) / os.sysconf("SC_CLK_TCK")


def rss(pid):
    return int(re.search(r"VmRSS:\s+(\d+)", pathlib.Path(f"/proc/{pid}/status").read_text())[1]) / 1024


def files(pid):
    return len(os.listdir(f"/proc/{pid}/fd"))


class Net(threading.Thread):
    """Reads for every head there is, as fast as each wants to."""

    def __init__(self):
        super().__init__(daemon=True)
        self.sel, self.lock, self.new, self.on = selectors.DefaultSelector(), threading.Lock(), [], True
        self.start()

    def add(self, head):
        with self.lock:
            self.new.append(head)

    def run(self):
        slow = []
        while self.on:
            with self.lock:
                new, self.new = self.new, []
            for h in new:
                if h.rate is not None:
                    slow.append(h)
                else:
                    with contextlib.suppress(OSError, ValueError):
                        self.sel.register(h.s, selectors.EVENT_READ, h)
            for key, _ in self.sel.select(0.02) if self.sel.get_map() else (time.sleep(0.02), [])[1]:
                h = key.data
                if not h.read(1 << 18):
                    with contextlib.suppress(KeyError, ValueError):
                        self.sel.unregister(key.fileobj)
                    h.over()
            now = time.time()
            for h in list(slow):
                if h.rate and now >= h.next:
                    h.next = now + 0.1
                    if not h.read(max(1, int(h.rate / 10))):
                        h.over()
                if h.gone:
                    slow.remove(h)


NET = None


class Head:
    """An app at a host. `rate`: bytes a second it reads (None: all, 0: none)."""

    def __init__(self, w, rate=None, client="test", path=None):
        self.w, self.rate, self.next, self.n, self.gone, self.took = w, rate, 0, 0, False, 0
        self.buf, self.back, self.lines, self.told, self.came = bytearray(), {}, collections.defaultdict(list), [], threading.Condition()
        self.s = socket.socket(socket.AF_UNIX)
        if rate is not None:
            self.s.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 8192)
        self.s.connect(str(path or w.root / "run/host.sock"))
        self.sending = threading.Lock()
        NET.add(self)
        self.send({"op": "hello", "client": client, "version": 57})

    def read(self, n):
        try:
            b = self.s.recv(n, socket.MSG_DONTWAIT)
        except (BlockingIOError, InterruptedError):
            return True
        except OSError:
            return False
        if not b:
            return False
        self.took += len(b)
        at = len(self.buf)
        self.buf += b
        if (end := self.buf.rfind(b"\n", at)) < 0:
            return True
        whole = bytes(self.buf[:end])
        del self.buf[:end + 1]
        for line in whole.split(b"\n"):
            if b'"op":"ping"' in line[:40]:
                continue
            if b'"op":"claude"' in line[:40] or b'"op":"claude"' in line[-120:]:
                m = re.search(rb'"session":"([0-9a-f-]{36})"', line[:120]) or re.search(rb'"session":"([0-9a-f-]{36})"', line[-120:])
                self.lines[m[1].decode()].append(line)
                continue
            try:
                got = json.loads(line)
            except ValueError as e:
                self.w.bad(f"a line that isn't JSON: {line[:200]!r}: {e}")
                continue
            with self.came:
                if got.get("req") is not None:
                    self.back[got["req"]] = got
                else:
                    self.told.append(got)
                self.came.notify_all()
        return True

    def over(self):
        self.gone = True
        with self.came:
            self.came.notify_all()

    def send(self, m):
        with self.sending:
            self.n += 1
            n = self.n
            self.s.sendall(json.dumps({"req": n, **m}).encode() + b"\n")
        return n

    def wait(self, n, s=30):
        with self.came:
            self.came.wait_for(lambda: n in self.back or self.gone, s)
            return self.back.pop(n, None)

    def ask(self, op, s=30, **m):
        """Its answer; None if the connection went or it never came."""
        try:
            return self.wait(self.send({"op": op, **m}), s)
        except OSError:
            self.gone = True
            return None

    def close(self, half=False):
        """`half`: in the middle of a line."""
        with contextlib.suppress(OSError):
            if half:
                self.s.sendall(b'{"op":"input","session":"')
            self.s.shutdown(socket.SHUT_RDWR)
        self.gone = True


class Pulse:
    """How long `hello` takes all the while, asked by a process of its own."""

    def __init__(self, w):
        self.p = subprocess.Popen([sys.executable, "-I", __file__, "--pulse", str(w.root / "run/host.sock")], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)

    def over(self):
        with contextlib.suppress(OSError):
            self.p.stdin.close()
        out = self.p.stdout.read()
        self.p.wait()
        return json.loads(out) if out.strip() else None


def pulse(path):
    import select
    s = socket.socket(socket.AF_UNIX)
    s.connect(path)
    f, took, n = s.makefile("rb"), [], 0
    while not select.select([sys.stdin], [], [], 0.02)[0]:
        n += 1
        began = time.perf_counter()
        try:
            s.sendall(b'{"op":"hello","client":"test","version":57,"req":%d}\n' % n)
            while b'"req":%d' % n not in (line := f.readline())[:40] and b'"req":%d}' % n not in line[-40:]:
                if not line:
                    raise OSError
        except OSError:
            break
        took.append((time.perf_counter() - began) * 1000)
    took.sort()
    at = lambda q: round(took[min(len(took) - 1, int(q * len(took)))], 1)
    print(json.dumps({"n": len(took), "half": at(0.5), "p99": at(0.99), "most": at(1), "over50": sum(t > 50 for t in took)} if took else None))


class World(host.Side):
    """A host on a copy of the made-up folder, with an agent that has bad days."""

    def __init__(self, name, exe, seed, args=("--name", "Workshop"), **env):
        self.args = args
        self.r, self.seed, self.wrong, self.said, self.count, self.heads = random.Random(seed), seed, [], collections.defaultdict(list), 0, []
        template = rig.template(False)
        self.info = json.loads((template / "template.json").read_text())
        super().__init__(name, exe, template, self.info, **env)
        c = self.root / "bin/claude"
        c.write_text(c.read_text().replace("fake_claude.py", "rough_claude.py"))
        self.chats = self.info["ids"]

    def bad(self, what):
        if len(self.wrong) < 200:
            self.wrong.append(what)

    def head(self, **k):
        h = Head(self, **k)
        self.heads.append(h)
        return h

    def rested(self, s=60):
        """Its start's own work done: its processor at rest for a second."""
        end = time.time() + s
        while time.time() < end:
            was = cpu(self.p.pid)
            time.sleep(1)
            if cpu(self.p.pid) - was < 0.06 and not rig.family(self.p.pid):
                break

    def measure(self):
        pid = self.p.pid
        was, began = cpu(pid), time.time()
        time.sleep(3)
        return {"memory": round(rss(pid)), "files": files(pid), "processor": round(100 * (cpu(pid) - was) / (time.time() - began), 1), "started": len(rig.family(pid))}

    # What's said to chats, each with a mark of its own.
    def mark(self, s):
        self.count += 1
        m = f"m{self.seed}-{self.count}"
        self.said[s].append(m)
        return m

    def message(self, s, text):
        return {"type": "user", "uuid": str(uuid.UUID(int=self.r.getrandbits(128), version=4)), "message": {"role": "user", "content": f"{self.mark(s)} {text}"}}

    def turn(self, s, text):
        """One for its queue."""
        t = f"{self.mark(s)} {text}"
        return {"id": str(uuid.UUID(int=self.r.getrandbits(128), version=4)), "text": t, "content": t}

    def transcript(self, s):
        found = [p for p in self.root.glob(f"claude/projects/*/{s}.jsonl")]
        out = []
        for p in found:
            for i, line in enumerate(p.read_bytes().split(b"\n")):
                if line:
                    try:
                        out.append(json.loads(line))
                    except ValueError:
                        self.bad(f"{p.name}: line {i + 1} isn't whole: {line[:100]!r}")
        return out

    def marks(self, s):
        """Each mark its agent was given, in order: as a turn's beginning or taken in at one."""
        out = []
        for r in self.transcript(s):
            c = r["message"]["content"] if r.get("type") == "user" and "message" in r else (r.get("attachment") or {}).get("prompt") if r.get("type") == "attachment" else None
            if c:
                out += [m for m in MARK.findall(words_of(c)) if m.startswith(f"m{self.seed}-")]
        return out

    def settled(self, chats, s=60, send=False):
        """Till these are idle with nothing queued. `send`: what waits for a person is sent by one."""
        h, end, left = Head(self), time.time() + s * rig.longer(), {}
        while time.time() < end:
            got = h.ask("subscribe", archived=True)
            if not got:
                h = Head(self)
                time.sleep(0.2)
                continue
            left = {x["id"]: (x.get("state"), len((x.get("queue") or {}).get("turns") or [])) for x in got["sessions"] if x["id"] in chats and (x.get("state") not in ("idle", "stopped") or (x.get("queue") or {}).get("turns"))}
            for c in chats:
                # (the listing doesn't have what's queued)
                a = h.ask("attach", session=c)
                q = ((a or {}).get("queue") or {}).get("turns") or []
                if q:
                    left[c] = (left.get(c, ("idle",))[0], len(q))
                    if send and left[c][0] in ("idle", "stopped"):
                        h.ask("queue", session=c, upto=q[-1]["id"])
            if not left:
                break
            time.sleep(0.5)
        else:
            self.bad(f"still at work or queued after {s} s: {dict(list(left.items())[:5])} of {len(left)}")
        h.close()

    def once(self, chats=None, order=True, may_lack=()):
        """Each message is in its chat's transcript once, in the order they were sent."""
        for s in chats or list(self.said):
            sent = self.said[s]
            has = [m for m in self.marks(s) if m in set(sent)]
            count = collections.Counter(has)
            if lost := [m for m in sent if not count[m] and m not in may_lack]:
                self.bad(f"{s[:8]}: {len(lost)} of {len(sent)} messages lost: {lost[:5]}")
            if twice := [m for m in sent if count[m] > 1]:
                self.bad(f"{s[:8]}: {len(twice)} said more than once: {twice[:5]}")
            if order and (got := [m for m in has if count[m] == 1]) != (want := [m for m in sent if count[m] == 1]):
                at = next(i for i, (a, b) in enumerate(zip(got, want)) if a != b)
                self.bad(f"{s[:8]}: out of order: {got[max(0, at - 1):at + 4]}, sent {want[max(0, at - 1):at + 4]}")

    def followed(self, h, s, mine=(), whole=True):
        """What a head that stayed was told of a chat is what its transcript has: each message, each of the agent's, once and in order, and its pieces make up the whole."""
        rows = {r["uuid"]: r for r in self.transcript(s) if r.get("uuid")}
        order = {u: i for i, u in enumerate(rows)}
        said, last, text, seen, name = collections.Counter(), -1, None, collections.Counter(), f"{h.kind} at {s[:8]}"
        for line in h.lines[s]:
            m = json.loads(line)["msg"]
            if not isinstance(m, dict) or m.get("type") == "assistant" and not isinstance((m.get("message") or {}), dict) or m.get("type") == "assistant" and "content" not in (m.get("message") or {}):
                continue                        # (an agent's rubbish)
            k = m.get("type")
            if k == "_said":
                for x in MARK.findall(words_of(m["message"])):
                    said[x] += 1
            elif k == "stream_event" and not m.get("parent_tool_use_id"):
                e = m["event"] or {"type": ""}
                if e["type"] == "content_block_start":
                    text = "" if e["content_block"]["type"] == "text" else None
                elif e["type"] == "content_block_delta" and e["delta"]["type"] == "text_delta" and text is not None:
                    text += e["delta"]["text"]
            elif k == "assistant" and not m.get("parent_tool_use_id"):
                u = m.get("uuid")
                seen[u] += 1
                all_ = "".join(b.get("text", "") for b in m["message"]["content"] if isinstance(b, dict) and b.get("type") == "text")
                if text is not None and all_ and all_ != text:
                    self.bad(f"{name}: the pieces ({len(text)} letters) aren't the whole ({len(all_)})")
                text = None
                if u in order:
                    if order[u] < last:
                        self.bad(f"{name}: an answer told before an earlier one")
                    last = max(last, order[u])
        own = [x for x in self.said[s] if x not in mine and any(x in json.dumps(r.get("message", {}).get("content", "")) for r in rows.values() if r.get("type") == "user")]
        if lacks := [x for x in own if not said[x]]:
            self.bad(f"{name}: never told of {len(lacks)} of {len(own)} messages: {lacks[:5]}")
        if twice := [x for x, n in said.items() if n > 1]:
            self.bad(f"{name}: told twice of {twice[:5]}")
        if twice := [x for x, n in seen.items() if n > 1 and x]:
            self.bad(f"{name}: {len(twice)} answers told twice")
        # (what was cut short is kept by its agent and never said whole)
        cut = {r.get("parentUuid") for r in rows.values() if "[Request interrupted" in words_of(r.get("message"))}
        heard = [u for u, r in rows.items() if r.get("type") == "assistant" and MARKED(self, s, r) and u not in cut] if whole else []
        if lacks := [u for u in heard if not seen[u]]:
            self.bad(f"{name}: never told of {len(lacks)} of {len(heard)} answers")

    def names(self, want, s=15):
        """Those not named so, once the host has read its transcripts (it does after it's up)."""
        h, end, off = Head(self), time.time() + s, {}
        while time.time() < end:
            has = {x["id"]: x.get("title") for x in (h.ask("subscribe", archived=True) or {"sessions": []})["sessions"]}
            if not (off := {k[:8]: (t, has.get(k)) for k, t in want.items() if has.get(k) != t}):
                break
            time.sleep(0.3)
        h.close()
        return off

    def quit(self):
        """Told to stop; how long that took."""
        began = time.time()
        with contextlib.suppress(OSError, AttributeError):
            Head(self).send({"op": "quit"})
        try:
            self.p.wait(30)
        except subprocess.TimeoutExpired:
            self.bad("told to quit, still there after 30 s")
            os.killpg(self.p.pid, 9)
            self.p.wait()
        return time.time() - began

    def again(self, how="kill"):
        """Gone, and started again: the seconds it was away."""
        kids = rig.family(self.p.pid)
        began = time.time()
        if how == "kill":
            os.kill(self.p.pid, 9)
            self.p.wait()
        elif how == "term":
            os.kill(self.p.pid, 15)
            try:
                self.p.wait(30)
            except subprocess.TimeoutExpired:
                self.bad("told to end by a signal, still there after 30 s")
                os.kill(self.p.pid, 9)
                self.p.wait()
        else:
            self.quit()
        self.left = kids
        self.start()
        return time.time() - began


def MARKED(w, s, r):
    """Whether an answer's from this run, not the made-up chat's past."""
    return r.get("timestamp", "") >= w.began


SCENES = {}


def scene(f):
    SCENES[f.__name__] = f
    return f


def wide(w, chats, kind, rate=None):
    h = w.head(rate=rate)
    h.kind = kind
    h.ask("subscribe", changes=True) if rate is None else h.send({"op": "subscribe", "changes": True})
    for s in chats:
        h.ask("attach", session=s, live=True) if rate is None else h.send({"op": "attach", "session": s, "live": True})
    return h


def some(w, n):
    return [w.chats[k] for k in w.r.sample(sorted(k for k in w.chats if k.startswith("rest-")), n)]


@scene
def forty(w):
    "forty chats streaming at once, with heads of every kind coming and going"
    chats, end = some(w, 40), time.time() + 45
    stay = [wide(w, chats, "a window"), wide(w, chats, "another window")]
    crawl, stuck = wide(w, chats, "a slow link", 40_000), wide(w, chats, "one that never reads", 0)
    says = w.head()
    asks, last = [], {}
    for s in chats:
        asks.append(says.send({"op": "input", "session": s, "msg": w.message(s, w.r.choice(["SLOW 150", "STEPS 20 0.2", "TOOLS 20", "FAST 4000", "LONG 8"]))}))

    def comes_and_goes(r):
        while time.time() < end:
            try:
                h = Head(w)
                h.ask("subscribe", changes=r.random() < 0.7)
                s = r.choice(chats)
                h.ask("attach", session=s, live=True)
                at = max(0, (h.ask("transcript", session=s, offset=-1) or {}).get("size", 0) - 200_000)
                h.ask("transcript", session=s, offset=at)
                time.sleep(r.random() * 1.5)
                h.close(half=r.random() < 0.3)
            except OSError as e:
                w.bad(f"a head couldn't come in: {e}")
    churn = [threading.Thread(target=comes_and_goes, args=(random.Random(w.r.random()),)) for _ in range(5)]
    for t in churn:
        t.start()
    while time.time() < end - 5:
        s, k = w.r.choice(chats), w.r.random()
        if k < 0.6:
            asks.append(says.send({"op": "queue", "session": s, "add": [w.turn(s, w.r.choice(["", "SLOW 30", "FAST 1000", "TOOLS 4", "STEPS 5 0.1"])) for _ in range(w.r.randint(1, 3))]}))
        elif k < 0.75:
            says.send({"op": "input", "session": s, "msg": {"type": "control_request", "request_id": f"i{time.time()}", "request": {"subtype": "interrupt"}}})
        else:
            asks.append(says.send({"op": "queue", "session": s, "add": [t := w.turn(s, "")], "upto": t["id"]}))
        time.sleep(w.r.random() * 0.15)
    for t in churn:
        t.join()
    for n in asks:
        got = says.wait(n)
        if not got or got.get("op") in ("error", "refused"):
            w.bad(f"not taken: {got}")
    w.settled(chats, send=True)
    time.sleep(1.5)
    w.once()
    for h in stay:
        if h.gone:
            w.bad(f"{h.kind} was let go of")
        for s in chats:
            w.followed(h, s)
    w.note(f"the slow link read {crawl.took >> 10} KB{', then let go of' if crawl.gone else ''}; a window {stay[0].took >> 20} MB")


@scene
def ten_thousand(w):
    "a chat of 10,000 turns opened by three heads at once, over and over, while its agent works"
    s, path = w.chats["long"], None
    w.head().ask("input", session=s, msg=w.message(s, "STEPS 60 0.3"))
    path = next(w.root.glob(f"claude/projects/*/{s}.jsonl"))
    took, end = [], time.time() + 30

    def opens(r):
        while time.time() < end:
            h, began = Head(w), time.time()
            a = h.ask("attach", session=s, live=True)
            first = h.ask("transcript", session=s, offset=max(0, path.stat().st_size - 300_000), limit=300_000)
            shown = time.time() - began
            at, whole = 0, hashlib.sha256()
            while True:
                p = h.ask("transcript", session=s, offset=at, limit=r.choice([65536, 1 << 20, 4 << 20]))
                if not p or p.get("offset") != at:
                    w.bad(f"asked from {at}: {str(p)[:200]}")
                    break
                b = base64.b64decode(p["data"])
                if len(b) != p["next"] - at or b and not b.endswith(b"\n"):
                    w.bad(f"a page of {len(b)} bytes, said to be {p['next'] - at}")
                whole.update(b)
                at = p["next"]
                if at >= p["size"] or not b:
                    break
            with open(path, "rb") as f:
                if hashlib.sha256(f.read(at)).digest() != whole.digest():
                    w.bad("what was read isn't what's there")
            took.append((shown, time.time() - began))
            h.close()
    those = [threading.Thread(target=opens, args=(random.Random(w.r.random()),)) for _ in range(3)]
    for t in those:
        t.start()
    for t in those:
        t.join()
    w.settled([s])
    w.once()
    w.note(f"{len(took)} times; its end shown after {sorted(t[0] for t in took)[len(took) // 2] * 1000:.0f} ms, {max(t[0] for t in took) * 1000:.0f} at most; whole after {sorted(t[1] for t in took)[len(took) // 2]:.2f} s ({path.stat().st_size >> 20} MB)")


BAD_DAYS = ["RUBBISH 40", "HALF", "HALVES 5", "ENDLESS 8", "HANG", "SHUTS", "TWICE", "LEAVES", "NOISE 5", "CHILD 600", "BIG 4", "CRASH", "FAIL", "WRONG"]


@scene
def bad_days(w):
    "agents that die, hang, print rubbish or half a line, beside others that go on; each written to again after"
    chats = some(w, 2 * len(BAD_DAYS) + 6)
    sick = list(zip(chats, BAD_DAYS * 2))
    well = chats[len(sick):]
    v = wide(w, chats, "a window")
    for s in well:
        v.ask("input", session=s, msg=w.message(s, "SLOW 200"))
    for i, (s, day) in enumerate(sick):
        v.ask("input", session=s, msg=w.message(s, day))
        if i >= len(BAD_DAYS):
            v.ask("queue", session=s, add=[w.turn(s, "And this?")])
    time.sleep(8)
    for s, day in sick:
        if day in ("HANG", "SHUTS"):
            v.ask("stop", session=s)
    time.sleep(8)
    w.settled(chats, send=True)
    for s, _ in sick:
        got = v.ask("input", session=s, msg=w.message(s, "Are you there?"))
        if not got or got["op"] != "accepted":
            w.bad(f"written to again: {got}")
    w.settled(chats, send=True)
    time.sleep(1)
    w.once()
    for s in chats:
        w.followed(v, s, mine=set(w.said[s]), whole=dict(sick).get(s) not in ("CRASH", "HALF", "LEAVES"))


@scene
def killed(w):
    "the host stopped, killed and started mid-turn over and over, its person's app sending again what it isn't sure of"
    chats, end, away, open_ = some(w, 12), time.time() + 45, [], {}
    lock, stop = threading.Lock(), threading.Event()
    w.up = threading.Event()
    w.up.set()

    def person(r, mine):
        h = None
        while mine and (open_ or not stop.is_set()) or not stop.is_set():
            if h is None or h.gone:
                try:
                    h = Head(w)
                except OSError:
                    time.sleep(0.05)
                    continue
                for s in mine:
                    if not h.ask("attach", session=s, live=True):
                        break
            for s in mine:
                with lock:
                    if s not in open_:
                        if stop.is_set():
                            continue
                        text = r.choice(["", "SLOW 30", "STEPS 8 0.1", "FAST 800", "TOOLS 3", "TARDY"])
                        open_[s] = {"op": "input", "session": s, "msg": w.message(s, text)} if r.random() < 0.5 else {"op": "queue", "session": s, "add": [w.turn(s, text)]}
                    m = open_[s]
                # (the same words and id till it's known to be there, as every app does)
                got = h.ask(**m, s=20)
                if got is None:
                    break
                if got["op"] in ("error", "refused"):
                    w.bad(f"refused: {str(got)[:200]}")
                with lock:
                    open_.pop(s, None)
                time.sleep(r.random() * 0.1)
            if stop.is_set() and not any(s in open_ for s in mine):
                break
        if h:
            h.close()
    those = [threading.Thread(target=person, args=(random.Random(w.r.random()), chats[i::4])) for i in range(4)]
    for t in those:
        t.start()
    how = collections.Counter()
    while time.time() < end:
        time.sleep(w.r.uniform(0.3, 5))
        k = w.r.choice(["kill", "kill", "kill", "term", "quit"])
        how[k] += 1
        away.append((k, w.again(k)))
        # (its agents end when they're told to, in well under a second: a host that takes its whole grace waits for one it never told)
        if away[-1][1] > 9:
            w.bad(f"told to end ({k}), it was away {away[-1][1]:.1f} s")
    stop.set()
    for t in those:
        t.join()
    time.sleep(4)
    w.settled(chats, 90, send=True)
    time.sleep(1)
    # (what waited for its person after a death is sent when they send it, behind what went meanwhile)
    w.once(order=False)
    w.note(f"{dict(how)}; away at most (s) { {k: round(max(x[1] for x in away if x[0] == k), 1) for k in how} }")

# A machine that can be made to misbehave: rough.c, loaded before the host.
ROUGH = {"LD_PRELOAD": str(rig.TOP / ".tmp/rough.so"), "ROUGH": "ROOT/rough"}


def roughly(w, ahead=0.0, slow=0, full=0):
    with open(w.root / "rough", "r+b") as f:
        f.write(struct.pack("dqq", ahead, slow, full))
    w.ahead = ahead


@scene
def clock(w):
    "tasks firing while the clock jumps: forward by minutes, a night asleep, back, a day, over the hour that's skipped and the one that's had twice"
    bot, ticks = w.chats["juniper"], w.root / "ticks"
    h = w.head()
    said = lambda n: [l.split() for l in ticks.read_text().splitlines() if l.split()[0] == n] if ticks.exists() else []
    for id, g in (("often", {"every": 5}), ("daily", {"at": "03:00"}), ("odd", {"at": "01:30"})):
        got = h.ask("tasks", session=bot, set={"id": id, "name": id, "runtime": "shell", "script": f"echo {id} $(date +%s) >> '{ticks}'\n", "notify_failure": False, "triggers": [{"id": "t", "kind": "schedule", **g}]})
        if not got or got["op"] == "error":
            w.bad(f"a task not set: {got}")
    day, now = 86400, time.time()
    ahead = 0.0

    def jump(by, what, often=1, wait=4.0):
        nonlocal ahead
        had = {n: len(said(n)) for n in ("often", "daily", "odd")}
        ahead += by
        roughly(w, ahead)
        end = time.time() + wait
        while time.time() < end and len(said("often")) - had["often"] < max(1, often):
            time.sleep(0.1)
        time.sleep(1)
        ran = {n: len(said(n)) - had[n] for n in had}
        if ran["often"] != often:
            w.bad(f"{what}: the one each 5 minutes ran {ran['often']} times, not {often}")
        return ran
    for _ in range(4):
        jump(301, "5 minutes on", 1)
    jump(60, "a minute on", 0, 1)
    jump(8 * 3600, "8 hours asleep")
    jump(301, "5 minutes after that")
    jump(-7200, "2 hours back", 0, 1)
    jump(301, "5 minutes after it went back 2 hours")
    jump(400 * day, "a year ahead, as a machine whose battery's flat")
    jump(-400 * day, "right again", 0, 1)
    jump(301, "5 minutes after it was right again")
    # (each day at three, over two days: once a day)
    n = 0
    for _ in range(8):
        n += jump(6 * 3600, "6 hours on")["daily"]
    if n != 2:
        w.bad(f"in 48 hours the one at three each day ran {n} times")
    # (Dublin's clocks: an hour skipped in the last night of March, had twice in October's)
    for y, m, d, what in ((2027, 3, 28, "the night an hour's skipped"), (2027, 10, 31, "the night an hour's had twice")):
        start = calendar.timegm((y, m, d - 1, 12, 0, 0))
        jump(start - (time.time() + ahead), f"noon before {what}")
        n = collections.Counter()
        for _ in range(12):
            n.update(jump(2 * 3600, what))
        if n["daily"] != 1 or n["odd"] != 1:
            w.bad(f"{what}: the one at 03:00 ran {n['daily']} times, the one at 01:30 {n['odd']}")
    w.note(f"{len(said('often'))} runs of the one each 5 minutes, {len(said('daily'))} at three, {len(said('odd'))} at half past one")
    roughly(w, 0)
    for id in ("often", "daily", "odd"):
        h.ask("tasks", session=bot, delete=id)
    # (one waiting for its limit goes on by itself with the clock ahead: its agent is stopped at the end as the others are)
    w.said[w.chats["resuming"]]


clock.env = ROUGH


@scene
def limits(w):
    "a subscription's limit hit by eight chats with more queued, some killed over it; all go on once it's reset, each once"
    h, chats = w.head(), some(w, 8)
    h.ask("accounts", what="add", provider="claude", name="Work", token="sk-ant-oat01-" + "b" * 80)
    work = next(a["id"] for a in h.ask("accounts", what="list")["accounts"] if a["name"] == "Work")
    h.ask("accounts", what="auto_resume", id=work, on=True)
    for s in chats:
        h.ask("accounts", what="use", provider="claude", session=s, id=work)
    ahead = 0.0
    for n in range(3):
        for s in chats:
            h.ask("input", session=s, msg=w.message(s, "SLOW 12 LIMIT" if w.r.random() < 0.6 else "SLOW 25"))
            for _ in range(w.r.randint(0, 3)):
                h.ask("queue", session=s, add=[w.turn(s, w.r.choice(["", "SLOW 10", "TOOLS 2"]))])
        time.sleep(3.5)
        for s in chats:
            if w.r.random() < 0.5:
                h.ask("queue", session=s, add=[w.turn(s, "Later")])
        if n == 1:
            w.again("kill")
            h = w.head()
        time.sleep(1)
        out = [a.get("disabled") for a in h.ask("accounts", what="list")["accounts"] if a["id"] == work]
        ahead += 3 * 3600 + 90
        roughly(w, ahead)
        time.sleep(3)
        w.settled(chats, 25, send=n == 1)
    roughly(w, 0)
    w.once(order=False)


limits.env = ROUGH


@scene
def full_disk(w):
    "the disk full for seconds at a time while chats go on; what was said to be kept is, also when the host dies after"
    chats, h, kept = some(w, 10), w.head(), {}
    v = wide(w, chats, "a window")
    for n in range(5):
        for s in chats:
            m = w.message(s, "SLOW 20")
            got = h.ask("input", session=s, msg=m)
            if not got or got["op"] != "accepted":
                w.bad(f"with room: {got}")
        time.sleep(0.5)
        roughly(w, full=1)
        refused = []
        for i, s in enumerate(chats):
            title, q = f"Named {n} {i}", w.turn(s, "Queued with the disk full")
            for m in ({"op": "rename", "session": s, "title": title}, {"op": "queue", "session": s, "add": [q]}, {"op": "draft_save", "session": s, "text": f"half {n} {i}", "rev": 1, "epoch": 0}):
                got = h.ask(**m)
                if got is None:
                    w.bad(f"no answer to {m['op']} with the disk full")
                elif got["op"] == "error":
                    refused.append(m)
                elif m["op"] == "rename":
                    kept[s] = title
        time.sleep(1.5)
        roughly(w)
        for m in refused:
            got = h.ask(**m)
            if not got or got["op"] == "error":
                w.bad(f"refused with the disk full ({m['op']}), and again with room: {str(got)[:200]}")
            elif m["op"] == "rename":
                kept[m["session"]] = m["title"]
        time.sleep(2)
        w.settled(chats, 30, send=True)
        time.sleep(1.5)
        w.again("kill")
        h = w.head()
        if lost := w.names(kept):
            w.bad(f"names said to be kept and lost when the host died with room again: {lost}")
        w.notes_once = refused and len(refused)
        broken = []
        for p in w.data.rglob("*.json*"):
            if p.suffix in (".json", ".jsonl"):
                for i, line in enumerate(p.read_bytes().split(b"\n") if p.suffix == ".jsonl" else [p.read_bytes()]):
                    if line.strip():
                        try:
                            json.loads(line)
                        except ValueError:
                            broken.append(f"{p.relative_to(w.data)}:{i + 1}: {line[:60]!r}")
        if broken:
            w.bad(f"broken files after the disk was full: {broken[:4]} of {len(broken)}")
            break
    w.settled(chats, 40, send=True)
    w.once(order=False)
    w.note(f"{len(kept)} names kept; refused in the last round: {w.notes_once}")


full_disk.env = ROUGH


@scene
def slow_disk(w):
    "a disk that takes 0.15 s for each write: the host still answers, and all's kept"
    chats, h = some(w, 10), w.head()
    v = wide(w, chats, "a window")
    roughly(w, slow=150)
    end = time.time() + 25
    while time.time() < end:
        s = w.r.choice(chats)
        # (one said now goes before what's queued: each chat has one or the other, so their order can be told)
        if chats.index(s) % 2:
            h.send({"op": "queue", "session": s, "add": [w.turn(s, w.r.choice(["", "SLOW 10", "TOOLS 3"]))]})
        else:
            h.send({"op": "input", "session": s, "msg": w.message(s, w.r.choice(["", "FAST 500"]))})
        time.sleep(0.3)
    w.settled(chats, 90, send=True)
    roughly(w)
    time.sleep(2)
    w.once()
    for s in chats:
        w.followed(v, s, mine=set(w.said[s]))


slow_disk.env = ROUGH


@scene
def no_more_files(w):
    "its table of open files full: heads turned away and agents not started, its processor at rest, and all well after"
    chats, h, pid = some(w, 8), w.head(), w.p.pid
    v = wide(w, chats, "a window")
    was = resource.prlimit(pid, resource.RLIMIT_NOFILE)
    for n in range(3):
        for s in chats[:3]:
            h.ask("input", session=s, msg=w.message(s, "SLOW 40"))
        time.sleep(0.5)
        resource.prlimit(pid, resource.RLIMIT_NOFILE, (files(pid) + 1, was[1]))
        more = []
        for _ in range(12):
            with contextlib.suppress(OSError):
                more.append(Head(w))
        asked = [(s, w.message(s, "With no files left")) for s in chats[3:]]
        got = [(s, m, h.ask("input", session=s, msg=m, s=10)) for s, m in asked]
        for s, m, g in got:
            if g is None:
                w.bad("no answer with its files used up")
        busy, began = cpu(pid), time.time()
        time.sleep(4)
        spent = 100 * (cpu(pid) - busy) / (time.time() - began)
        if spent > 50:
            w.bad(f"with its files used up its processor's at {spent:.0f} %")
        resource.prlimit(pid, resource.RLIMIT_NOFILE, was)
        time.sleep(1.5)
        for x in more:
            if not x.gone and not x.ask("hello", s=5, client="test"):
                w.bad("a head that came while its files were used up was never answered")
                break
        for x in more:
            x.close()
        for s, m, g in got:
            if g and g["op"] == "error":
                again = h.ask("input", session=s, msg=m)
                if not again or again["op"] != "accepted":
                    w.bad(f"refused with no files left, and again after: {again}")
        w.settled(chats, 30, send=True)
    w.once(order=False)


@scene
def folders_gone(w):
    "a chat's folder, its transcripts' and the host's own gone and back, while others go on"
    chats, h = some(w, 8), w.head()
    v = wide(w, chats, "a window")
    where = {x["id"]: x.get("cwd") for x in h.ask("subscribe", archived=True)["sessions"]}
    for n in range(4):
        for s in chats:
            h.ask("input", session=s, msg=w.message(s, "SLOW 15"))
        time.sleep(0.4)
        gone = [pathlib.Path(where[chats[0]]), w.data / "sessions", w.data / "transcripts"][n % 3]
        away = gone.with_name(gone.name + ".away")
        if gone.exists():
            gone.rename(away)
        time.sleep(1)
        for s in chats:
            got = h.ask("input", session=s, msg=(m := w.message(s, "Is it there?")))
            if got is None:
                w.bad(f"{gone.name} gone: no answer")
            elif got["op"] == "error":
                w.said[s].remove(MARK.search(m["message"]["content"])[0])
        h.ask("rename", session=chats[1], title=f"While it was gone {n}")
        time.sleep(1)
        if away.exists():
            if gone.exists():
                # (made again meanwhile: what's in it is the newer)
                for p in away.rglob("*"):
                    to = gone / p.relative_to(away)
                    if p.is_file() and not to.exists():
                        to.parent.mkdir(parents=True, exist_ok=True)
                        p.rename(to)
                shutil.rmtree(away)
            else:
                away.rename(gone)
        time.sleep(1)
        w.settled(chats, 40, send=True)
    w.again("quit")
    if off := w.names({chats[1]: "While it was gone 3"}):
        w.bad(f"its new name wasn't kept: {off}")
    w.once(order=False)


@scene
def uploads(w):
    "files sent broken off at any byte, by several heads, over a host that dies: whole at the end, each once"
    chats, bad = some(w, 4), []
    made = threading.Lock()

    def sends(r, s, id, data):
        piece = 200_000
        end, have = time.time() + 50, 0
        while time.time() < end:
            try:
                h = Head(w)
            except OSError:
                time.sleep(0.05)
                continue
            base = {"op": "attach_file", "session": s, "id": id, "name": "a room.bin", "size": len(data)}
            got = h.ask(**base)
            while got and got["op"] == "file_attached":
                have = got["have"]
                if got.get("path"):
                    h.close()
                    if pathlib.Path(got["path"]).read_bytes() != data:
                        w.bad("a file isn't what was sent")
                    return
                m = {**base, "offset": have, "data": base64.b64encode(data[have:have + piece]).decode(), **({"sha256": hashlib.sha256(data).hexdigest()} if have + piece >= len(data) else {})}
                if r.random() < 0.15:
                    line = json.dumps({"req": 999, **m}).encode() + b"\n"
                    with contextlib.suppress(OSError):
                        h.s.sendall(line[:r.randrange(len(line))])
                    break
                got = h.ask(**m)
            if got and got["op"] == "error":
                w.bad(f"refused: {str(got)[:200]}")
                return
            h.close()
        w.bad(f"never whole: {have} of {len(data)}")
    those = []
    for i in range(8):
        r = random.Random(w.r.random())
        data, id, s = r.randbytes(r.randint(1, 12_000_000)), str(uuid.UUID(int=r.getrandbits(128), version=4)), chats[i % 4]
        # (some by two heads at once: a window and a phone on the same draft)
        for k in range(1 + (i % 3 == 0)):
            those.append(threading.Thread(target=sends, args=(random.Random(r.random()), s, id, data)))
    for t in those:
        t.start()
    for _ in range(4):
        time.sleep(w.r.uniform(1, 3))
        w.again("kill")
    for t in those:
        t.join()
    there = [p for s in chats for p in (w.data / "attachments" / s).glob("*")] + [p for p in w.root.glob("data/baude/server-files/*/*")]
    there = [p for p in there if p.suffix != ".done"]
    if len(there) != 8 or any(p.name.startswith(".") for p in there):
        w.bad(f"8 files sent, there: {[p.name for p in there]}")


class Three(mesh.Lab):
    """Two hosts more, `a` and `hub`, beside the one with the chats, `b`."""

    def __init__(self, w):
        self.b = w
        super().__init__("all" if w.exe == host.OURS else "none", "ours" if w.exe == host.OURS else "rust")

    def home(self, name):
        return str(self.b.root) if name == "b" else super().home(name)


@scene
def links(w):
    "three hosts, the ways between them cut, stalled, slowed and gone at every moment, and the two others killed, while people on one work in the chats of another"
    chats, r = some(w, 9), w.r
    stay = wide(w, chats, "a window")
    with Three(w) as lab:
        lab.host("a")
        lab.host("hub")
        ways = [lab.link("a", "b"), lab.link("a", "hub"), lab.link("hub", "b")]
        b, end, stop = lab.id("b"), time.time() + 50, threading.Event()
        pids = lambda: {n: lab.hosts[n].pid for n in ("a", "hub")}
        time.sleep(2)
        was = {n: files(p) for n, p in pids().items()}
        near, slowest, away = [], [0.0], collections.Counter()

        def over():
            h = Head(w, path=lab.socket("a"))
            got = h.ask("relay", to=b, s=15)
            if not got or got["op"] != "relayed":
                away[str((got or {}).get("error"))[:70]] += 1
                h.close()
                raise OSError
            near.append(h)
            return h

        def pings():
            while not stop.wait(5):
                near[:] = [h for h in near if not h.gone]
                for h in list(near):
                    with contextlib.suppress(OSError):
                        h.send({"op": "ping"})

        def person(r, mine):
            h = None
            for turn in range(10000):
                s = r.choice(mine)
                if stop.is_set():
                    break
                text = r.choice(["", "SLOW 30", "FAST 800", "TOOLS 3", "LONG 4"])
                m = {"op": "input", "session": s, "msg": w.message(s, text)} if r.random() < 0.5 else {"op": "queue", "session": s, "add": [w.turn(s, text)]}
                began, got = time.time(), None
                while time.time() - began < 90:
                    if h is None or h.gone:
                        try:
                            h = over()
                            h.ask("attach", session=s, live=True)
                        except OSError:
                            time.sleep(0.1)
                            continue
                    # (one that's stalled is left for another way after a while, as a person's app does)
                    if got := h.ask(**m, s=12):
                        break
                    h.close()
                if not got or got["op"] in ("error", "refused"):
                    w.bad(f"not taken over there: {str(got)[:200]}")
                slowest[0] = max(slowest[0], time.time() - began)
                if r.random() < 0.3:
                    h.ask("transcript", session=s, offset=0)
                time.sleep(r.random() * 0.5)
            if h:
                h.close()
        those = [threading.Thread(target=person, args=(random.Random(r.random()), chats[i::3])) for i in range(3)]
        for t in [*those, threading.Thread(target=pings, daemon=True)]:
            t.start()
        did = collections.Counter()
        while time.time() < end:
            time.sleep(r.uniform(0.02, 0.8))
            way, k = r.choice(ways), r.choice(["cut", "cut", "stall", "slow", "gone", "all cut", "kill a", "kill hub"])
            did[k] += 1
            if k == "cut":
                way.cut()
            elif k == "all cut":
                for x in ways:
                    x.cut()
            elif k == "stall":
                way.stalled = True
                time.sleep(r.choice([0.3, 2, 6]))
                if r.random() < 0.5:
                    way.cut()
                way.stalled = False
            elif k == "slow":
                way.rate = r.choice([20_000, 200_000])
                time.sleep(r.uniform(1, 4))
                way.rate = 0
            elif k == "gone":
                way.gone(True)
                time.sleep(r.uniform(0.2, 4))
                way.gone(False)
            else:
                lab.kill(k[5:])
                lab.host(k[5:])
        stop.set()
        for t in those:
            t.join()
        back = lab.until(30, "each reached again", lambda: lab.hops("a", "b") == 1 and lab.hops("a", "hub") == 1 and lab.hops("hub", "b") == 1)
        w.settled(chats, send=True)
        time.sleep(1)
        w.once(order=False)
        for s in chats:
            w.followed(stay, s)
        # what's read over there is what's here
        h = over()
        for s in chats:
            whole, at = b"".join(p.read_bytes() for p in w.root.glob(f"claude/projects/*/{s}.jsonl")), 0
            got = h.ask("transcript", session=s, offset=0)
            if not got or got.get("size") != len(whole):
                w.bad(f"{s[:8]}: {(got or {}).get('size')} bytes said over there, {len(whole)} here")
        h.close()
        time.sleep(3)
        now = {n: files(p) for n, p in pids().items()}
        if any(now[n] > was[n] + 4 for n in now):
            w.bad(f"files open: {was} before, {now} after")
        for n, p in pids().items():
            before, at = cpu(p), time.time()
            time.sleep(2)
            if (busy := 100 * (cpu(p) - before) / (time.time() - at)) > 4:
                w.bad(f"{n}'s processor is at {busy:.0f} % at rest")
        w.note(f"{dict(did)}; a message took {slowest[0]:.1f} s at most; all reached {back:.1f} s after the last; relays refused: {dict(away)}; memory {({n: round(rss(p)) for n, p in pids().items()})}, files {was} then {now}")


links.args = ("--name", "b", "--mesh", "--group", "test")


def run(name, exe, label, seed, rounds=1):
    began, w = time.time(), None
    notes = []
    try:
        w = World(label, exe, seed, getattr(SCENES[name], "args", ("--name", "Workshop")), **{**ROUGH, **getattr(SCENES[name], "env", {})})
        w.note = notes.append
        w.rested()
        before = w.measure()
        w.began = time.strftime("%Y-%m-%dT%H:%M:%S", time.gmtime())
        beat = Pulse(w) if name not in ("killed", "limits", "full_disk", "folders_gone", "uploads", "no_more_files") else None
        pid = w.p.pid
        ever = set()
        for n in range(rounds):
            # (each round by itself: its heads hadn't come yet when the ones before it were)
            ever |= set(w.said)
            w.said.clear()
            w.began = time.strftime("%Y-%m-%dT%H:%M:%S", time.gmtime())
            SCENES[name](w)
            if rounds > 1:
                for x in w.heads:
                    x.close()
                w.heads.clear()
                h = Head(w)
                for x in w.said:
                    h.ask("stop", session=x)
                h.close()
                time.sleep(3)
                notes.append(f"after round {n + 1}: {round(rss(w.p.pid))} MB, {files(w.p.pid)} files")
        for h in w.heads:
            h.close()
        # (its loop is its first thread, and a write there holds everybody, but for what it keeps before it serves: rough.c)
        on = w.root / "rough.loop"
        if on.exists() and (wrote := collections.Counter(re.sub(r"[0-9a-f]{8}-[0-9a-f-]{27}|\.[0-9a-f]{8,}\.tmp|[0-9]{3,}", "N", x.removeprefix(str(w.data))) for x in on.read_text().splitlines() if not re.search(r"/host-[^/]*lock$|/\.server\.json|/\.running\.json", x))):
            (w.bad if name == "slow_disk" else notes.append)(f"written on its loop: {wrote.most_common(12)}")
        if beat:
            took = beat.over()
            notes.append(f"hello {took}, load {os.getloadavg()[0]:.0f}")
            if w.p.pid == pid and w.p.poll() is not None:
                w.bad(f"the host died: {w.p.returncode}")
        # (its agents at rest are stopped, as a person would)
        h = Head(w)
        for s in ever | set(w.said):
            h.ask("stop", session=s)
        h.close()
        end = time.time() + 15
        while time.time() < end and rig.family(w.p.pid):
            time.sleep(0.2)
        left = {p: subprocess.run(["ps", "-o", "args=", "-p", str(p)], capture_output=True, text=True).stdout.strip()[-150:] for p in rig.family(w.p.pid)}
        if left:
            w.bad(f"{len(left)} left under it: {list(left.values())[:3]}")
        w.rested(20)
        after = w.measure()
        notes.append(f"before {before}, after {after}")
        if after["files"] > before["files"] + 3:
            there = [os.readlink(f"/proc/{w.p.pid}/fd/{f}") for f in os.listdir(f"/proc/{w.p.pid}/fd")]
            w.bad(f"{after['files'] - before['files']} more files open: {collections.Counter(re.sub(r'[0-9]+', 'N', x) for x in there).most_common(4)}")
        if after["memory"] > before["memory"] + 60:
            w.bad(f"{after['memory']} MB at rest, {before['memory']} before")
        if after["processor"] > before["processor"] + 3:
            w.bad(f"its processor's at {after['processor']} %, {before['processor']} before")
        took = w.quit()
        if w.p.returncode != 0:
            w.bad(f"ended with {w.p.returncode}")
        time.sleep(0.3)
        if stray := {p: c[-150:] for p, c in rig.listing() if str(w.root) in c}:
            w.bad(f"{len(stray)} left behind it: {list(stray.values())[:3]}")
        if odd := [str(p.relative_to(w.data)) for p in w.data.rglob("*") if ".tmp" in p.name]:
            w.bad(f"half-written files left: {odd[:5]} of {len(odd)}")
        wrong = w.wrong
    except (Exception, SystemExit) as e:
        import traceback
        wrong = [*(w.wrong if w else []), "".join(traceback.format_exception(e)[-3:])]
    finally:
        if w and w.p:
            with contextlib.suppress(OSError, SystemExit):
                log = w.end()
                pathlib.Path(rig.TOP / f".tmp/soak-{name}-{label}.log").write_text(log)
            for p, c in rig.listing():
                if str(w.root) in c:
                    with contextlib.suppress(OSError):
                        os.kill(p, 9)
            shutil.rmtree(w.root, ignore_errors=True)
    print(f"{'FAIL' if wrong else 'ok  '} {name} {label} seed {seed} ({time.time() - began:.0f} s)", flush=True)
    for x in notes:
        print("       " + x)
    for x in wrong[:25]:
        print("     ! " + x)
    if len(wrong) > 25:
        print(f"     ! and {len(wrong) - 25} more")
    return bool(wrong)


def main(a):
    global NET
    seed = int(a[a.index("--seed") + 1]) if "--seed" in a else 1
    rounds = int(a[a.index("--rounds") + 1]) if "--rounds" in a else 1
    names = [x for x in a if x in SCENES] or list(SCENES)
    NET = Net()
    so, c = rig.TOP / ".tmp/rough.so", rig.HERE / "rough.c"
    if not so.exists() or so.stat().st_mtime < c.stat().st_mtime:
        # (never written over: another run's host may have it loaded)
        mine = uuid.uuid4().hex
        subprocess.run(["cc", "-shared", "-fPIC", "-O1", "-o", f"{so}.{mine}", c, "-ldl", "-lm"], check=True)
        os.replace(f"{so}.{mine}", so)
    which = [("Rust", host.RUST)] if "--rust" in a else [("Rust", host.RUST), ("ours", host.OURS)] if "--both" in a else [("ours", host.OURS)]
    failed = sum(run(n, exe, label, seed, rounds) for n in names for label, exe in which)
    return bool(failed)


if __name__ == "__main__":
    if sys.argv[1:2] == ["--pulse"]:
        pulse(sys.argv[2])
        sys.exit()
    rig.sweep()
    rig.alone()
    resource.setrlimit(resource.RLIMIT_NOFILE, (4096, resource.getrlimit(resource.RLIMIT_NOFILE)[1]))
    rig.tidy()
    sys.exit(main(sys.argv[1:]))
