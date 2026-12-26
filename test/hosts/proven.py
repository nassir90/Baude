"""What rows of the ledger say of a chat's host that no other check showed: each beside the Rust host, and what's right said here too, so two that are wrong alike don't pass."""
import json, os, re, socket, struct, subprocess, sys, threading, time

import host, rig
from hosts import accounts, bots, codex, feedback, tasks, tools
from hosts.chats import NOT_YET, UNREAD, MESSAGE, _again, _asks, _began, _ended, _kinds, _queued, _say, _turn, _until


def _of(t, what, rust, ours, right):
    """The same on both, and as it should be."""
    t.eq(what, rust, ours)
    for side, got in zip(t.sides, (rust, ours)):
        if got != right:
            t.bad.append(f"{what}: {side.name} {host.short(got)}, not {host.short(right)}")


def _all(t, f):
    """`f(connection, side)` of both at once: a minute's wait is waited once."""
    from concurrent.futures import ThreadPoolExecutor
    with ThreadPoolExecutor(2) as both:
        return list(both.map(f, t.conns, t.sides))


def _claude(side, code, knows="--chrome --fast-mode"):
    """A claude of its own at a side: `code` (Python; ARGS is what it's started with, FAKE() goes on as the fake one)."""
    fake = side.root / "bin/claude-of-the-rig"
    if not fake.exists():
        (side.root / "bin/claude").rename(fake)
    at = side.root / "bin/claude"
    at.write_text(f"#!{sys.executable} -I\n# options: {knows}\nimport json, os, signal, subprocess, sys, time\nROOT, ARGS = {str(side.root)!r}, sys.argv[1:]\nFAKE = lambda: os.execv({str(fake)!r}, [{str(fake)!r}, *ARGS])\n{code}\n")
    at.chmod(0o755)


def _lines(side, name):
    p = side.root / name
    return [json.loads(l) for l in p.read_text().splitlines()] if p.exists() else []


def _listed(c, s):
    return next((x for x in c.ask({"op": "subscribe", "archived": True})["sessions"] if x["id"] == s), None)


def _interrupt(t, s, id="stop-1"):
    return [c.ask({"op": "input", "session": s, "msg": {"type": "control_request", "request_id": id, "request": {"subtype": "interrupt"}}}) for c in t.conns]


def said_to_others(t):
    "a message sent in the middle of a turn is told at once to the other window that has the chat open, and not to the one that sent it"
    s, other = t.id("clock"), t.new()
    t.ask("attach", session=s, live=True, but=NOT_YET)
    other.ask("attach", session=s, live=True, but=NOT_YET)
    _say(t, s, "STEPS 12 0.5")
    for c in other.conns:
        _until(c, lambda m: m.get("msg", {}).get("type") == "assistant", what="its first words")
    _say(t, s, "And the hands?", uuid=MESSAGE)
    told = [c.told(1.5) for c in other.conns]
    said = [[m["msg"] for m in x if m.get("msg", {}).get("type") == "_said"] for x in told]
    _of(t, "told the other window, its turn still going", *([[m["message"]["content"] for m in x], any(m.get("msg", {}).get("type") == "result" for m in y)] for x, y in zip(said, told)), [["And the hands?"], False])
    t.eq("as it's told", *said)
    back = [[m for m in c.told(1) if m.get("msg", {}).get("type") == "_said"] for c in t.conns]
    _of(t, "told the one that sent it", *back, [])


def flagged(t):
    "a claude that knows --chrome is started with it, one that doesn't or a host told BAUDE_CHROME=0 without; and it's told that a stop is of the turn alone"
    s = t.id("clock")
    got = {side.name: [] for side in t.sides}
    for knows, env in (("--chrome --fast-mode", {}), ("--chrome", {"BAUDE_CHROME": "0"}), ("nothing", {"BAUDE_CHROME": "1"})):
        for side in t.sides:
            _claude(side, "open(ROOT + '/args', 'a').write(json.dumps(ARGS) + '\\n'); FAKE()", knows)
        t.conns = [_again(side, env=env) for side in t.sides]
        t.ask("attach", session=s, live=True, but=UNREAD)
        _say(t, s, "Hello")
        for c, side in zip(t.conns, t.sides):
            _turn(c, s)
            got[side.name].append("--chrome" in [a for a in _lines(side, "args") if "-p" in a or "--print" in a or "--input-format" in a][-1])
    _of(t, "started with --chrome", *got.values(), [True, False, False])
    asked = [[json.loads(l[l.index("{"):])["request"].get("perTaskStopAffordance") for l in (side.root / "fake-claude.log").read_text().splitlines() if '"initialize"' in l and '"control_request"' in l] for side in t.sides]
    _of(t, "each told so", *([len(a) >= 3, set(a) == {True}] for a in asked), [True, True])


def only_its_turn(t):
    "Stop ends a chat's turn alone: what it runs in the background goes on, and is listed so"
    s = t.id("clock")
    t.ask("attach", session=s, live=True, but=NOT_YET)
    _say(t, s, "BACKGROUND 25")
    for c in t.conns:
        _turn(c, s)
    _say(t, s, "SILENT 60")
    [c.told(1.5) for c in t.conns]
    pids = [_pids(side) for side in t.sides]
    _interrupt(t, s)
    for c in t.conns:
        _turn(c, s, 4)
    then = [_listed(c, s) for c in t.new().conns]
    t.eq("listed then", *then, but=[*(x.replace("session.", "") for x in UNREAD), "commands[].id", "running_tasks"])
    _of(t, "at rest, its task going on", *([x["state"], len(x.get("running_tasks") or [])] for x in then), ["idle", 1])
    _of(t, "the same agent", *(was == _pids(side) and len(was) == 1 for was, side in zip(pids, t.sides)), True)


def _pids(side):
    """The claudes a side runs."""
    out = []
    for p in os.listdir("/proc"):
        try:
            if p.isdigit() and "fake_claude.py" in (line := open(f"/proc/{p}/cmdline").read()) and str(side.root) in line and "--input-format" in line:
                out.append(int(p))
        except OSError:
            pass
    return sorted(out)


def deaf_to_it(t):
    "a stop its agent doesn't heed is given 5 s, then the agent's stopped and the turn told over; with nothing running it's over at once"
    s = t.id("clock")
    t.ask("attach", session=s, live=True, but=NOT_YET)
    began = time.time()
    _interrupt(t, s, "at-rest")
    got = [_until(c, lambda m: m.get("msg", {}).get("type") == "control_response", 5, "an answer at rest") for c in t.conns]
    t.eq("at rest", *([m["msg"] for m in x if m.get("msg", {}).get("type") == "control_response"] for x in got))
    if time.time() - began > 3:
        t.bad.append(f"at rest it took {time.time() - began:.1f} s")
    _say(t, s, "DEAF 60")
    [c.told(3) for c in t.conns]
    _interrupt(t, s)

    def over(c, side):
        at = time.time()
        told = _until(c, lambda m: m.get("msg", {}).get("type") == "result", 15, "the turn's end")
        return time.time() - at, told + c.told(2)
    ends = _all(t, over)
    for side, (took, _) in zip(t.sides, ends):
        if not 3.5 < took < 8:
            t.bad.append(f"{side.name}: over after {took:.1f} s, not 5 or so")
    t.eq("what's told", *([m["msg"] for m in x if m.get("msg", {}).get("type") in ("result", "_stderr")] for _, x in ends))
    _of(t, "the turn's end", *([m["msg"].get("subtype") for m in x if m.get("msg", {}).get("type") == "result"] for _, x in ends), ["interrupted"])
    # (the next message starts another)
    _say(t, s, "And now?")
    for c in t.conns:
        _turn(c, s)


def how_full(t):
    "how full a chat's context is, in its listing: asked as it starts and at each turn's end, after a compaction, another model, and a revert"
    s = t.id("clock")
    t.ask("attach", session=s, live=True, but=NOT_YET)
    new, seen = t.new(), {side.name: [] for side in t.sides}

    def look(what):
        [c.told(2) for c in t.conns]
        got = [(_listed(c, s) or {}).get("context") for c in new.conns]
        t.eq(f"after {what}", *got)
        for side, g in zip(t.sides, got):
            seen[side.name].append(json.dumps(g))
    look("nothing")
    for text in ("Hello", "Hello again", "FILL 210", "COMPACT", "FILL 210"):
        _say(t, s, text, **({"uuid": MESSAGE} if text == "FILL 210" and len(seen["ours"]) > 4 else {}))
        for c in t.conns:
            _turn(c, s)
        look(text)
    t.ask("input", session=s, msg={"type": "control_request", "request_id": "m", "request": {"subtype": "set_model", "model": "sonnet"}})
    look("another model")
    t.ask("input", session=s, msg={"type": "control_request", "request_id": "r", "request": {"subtype": "rewind_conversation", "target_message_uuid": MESSAGE}})
    look("a revert")
    for side, x in zip(t.sides, seen.values()):
        if x[1] in ("null", x[0]) or x[1] == x[2] or x[3] == x[2] or x[4] == x[3] or x[6] == x[5] or x[7] == x[6]:
            t.bad.append(f"{side.name}: it doesn't follow what the chat holds: {x}")


def drafts_go(t):
    "a chat begun and never written in goes 30 s after its last window; one written in, and one that's still open, stay"
    home, away = (lambda side: str(side.root / "home")), t.new()
    left = _began(away, "a draft", cwd=home, draft=True, attach=True)
    still = _began(t, "one that's open", cwd=home, draft=True, attach=True)
    used = _began(away, "one written in", cwd=home, draft=True, attach=True)
    for c, i in zip(away.conns, used):
        c.ask({"op": "input", "session": i, "msg": {"type": "user", "message": {"role": "user", "content": "Hello"}}})
        _turn(c, i)
    for c in away.conns:
        c.s.shutdown(2)
    [c.told(12) for c in t.conns]
    there = lambda: [[bool(_listed(c, i)) for i in x] for c, x in zip(t.new().conns, zip(left, still, used))]
    _of(t, "there 25 s after", *there(), [True, True, True])
    [c.told(12) for c in t.conns]
    _of(t, "there 50 s after", *there(), [False, True, True])


def waited_for(t):
    "a permission with a time to answer in isn't answered for its person till 2 minutes after their connection dropped"
    s = t.id("clock")

    def short(data):
        p = data / f"sessions/{s}.json"
        p.write_text(json.dumps({**json.loads(p.read_text()), "ask_timeout": 2, "ask_default": "deny"}))
    t.conns = [_again(side, short) for side in t.sides]
    t.ask("attach", session=s, live=True, but=NOT_YET)
    _say(t, s, "ASK")
    for c in t.conns:
        _until(c, _asks, what="an ask")
    for c in t.conns:
        c.s.shutdown(2)
    watch, began = t.new(), time.time()
    # (another that says it answers nothing, and looks on)
    watch.ask("attach", session=s, live=True, answers=False, but=[*UNREAD, "session.asks", "asks"])
    t.conns = watch.conns

    def over(c, side):
        _until(c, lambda m: m.get("msg", {}).get("type") == "result", 150, "the turn's end")
        return time.time() - began
    for side, took in zip(t.sides, _all(t, over)):
        if not 112 < took < 130:
            t.bad.append(f"{side.name}: answered for them after {took:.0f} s, not 120")


def another_claude(t):
    "with the claude it's told of gone, the one on PATH is used, and nothing's kept of the choice"
    s = t.id("clock")
    t.conns = [_again(side, env={"BAUDE_CLAUDE": "/nowhere/claude"}) for side in t.sides]
    t.ask("attach", session=s, live=True, but=NOT_YET)
    _say(t, s, "Hello")
    for c in t.conns:
        _turn(c, s)
    _of(t, "started", *(len(_pids(side)) for side in t.sides), 1)
    t.files("server.json")


ODD = r"""
if "--input-format" not in ARGS: FAKE()
ARGS_FAKE = [os.path.join(ROOT, "bin/claude-of-the-rig"), *ARGS]
p = subprocess.Popen(ARGS_FAKE, stdout=subprocess.PIPE)
n = 0
for line in p.stdout:
    sys.stdout.buffer.write(line); sys.stdout.flush()
    if b'"content_block_delta"' in line:
        n += 1
        if n == 3:
            for odd in ({"type": "system", "subtype": "task_notification", "task_id": 7, "message": "It's done"}, {"type": "user", "message": "words alone", "uuid": 12, "parent_tool_use_id": 5}, {"type": "assistant", "message": "words alone"},
                        {"type": "assistant", "message": {"id": 9, "content": "not a list"}, "parent_tool_use_id": ["x"]}, {"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": 4, "content": None}, "word", 3]}},
                        {"type": "system", "subtype": "task_started", "task_id": None, "tool_use_id": {}}, {"type": 5}, [], "word", 7, None, {"type": "control_request", "request_id": 3, "request": "x"}):
                print(json.dumps(odd), flush=True)
            sys.stdout.buffer.write(b"not JSON\n{\n"); sys.stdout.flush()
sys.exit(p.wait())
"""


def oddly_said(t):
    "an agent that says things in no known shape in the middle of its answer is still heard to its end, and at the next turn"
    s = t.id("clock")
    for side in t.sides:
        _claude(side, ODD)
    t.ask("attach", session=s, live=True, but=NOT_YET)
    for n, text in enumerate(("SLOW 30", "SLOW 10")):
        _say(t, s, text)
        told = [_turn(c, s) for c in t.conns]
        # (which of the odd ones are passed on is each host's; what the person sees isn't)
        words = ["".join(m["msg"]["event"]["delta"].get("text", "") for m in x if m.get("msg", {}).get("event", {}).get("type") == "content_block_delta") for x in told]
        t.eq(f"what it said, turn {n + 1}", *words)
        for side, w in zip(t.sides, words):
            if len(w.split()) < (30, 10)[n]:
                t.bad.append(f"{side.name}: only {len(w.split())} words of turn {n + 1} came")
        if not n:
            t.eq("its kinds", *(_kinds([m for m in x if not isinstance(m.get("msg", {}).get("type"), int)]) for x in told))
    got = [_listed(c, s) for c in t.new().conns]
    t.eq("listed after", *got, but=[x.replace("session.", "") for x in UNREAD])


STUBBORN = r"""
if "--input-format" not in ARGS: FAKE()
said = lambda what: open(ROOT + "/ends", "a").write(json.dumps([what, time.time()]) + "\n")
signal.signal(signal.SIGTERM, lambda *_: said("told"))
said(os.getpid())
while sys.stdin.readline(): pass
said("asked")
while True: time.sleep(0.1)
"""


def let_end(t):
    "a host told to quit asks its agents first (stdin closed), tells them 5 s on, kills them 5 s after, and goes only then"
    for side in t.sides:
        _claude(side, STUBBORN)
    s = t.id("clock")
    t.ask("input", session=s, msg={"type": "user", "message": {"role": "user", "content": "Hello"}})
    [c.told(2) for c in t.conns]

    def quit(c, side):
        at = time.time()
        c.send({"op": "quit"})
        side.p.wait(25)
        ends = _lines(side, "ends")
        return {"when": [(w if isinstance(w, str) else "began", round(x - at, 1)) for w, x in ends[1:]], "gone": round(time.time() - at, 1), "its agent there": os.path.exists(f"/proc/{ends[0][0]}")}
    for side, got in zip(t.sides, _all(t, quit)):
        when = dict(got["when"])
        if list(when) != ["asked", "told"] or when["asked"] > 1.5 or not 4 < when["told"] < 6.5 or not 9 < got["gone"] < 13 or got["its agent there"]:
            t.bad.append(f"{side.name}: {got}")


def one_queue(t):
    "a chat's queue is its host's: put in from one window, changed and taken from in another, told to both, and sent with nobody there"
    s, other = t.id("clock"), t.new()
    t.ask("attach", session=s, live=True, but=NOT_YET)
    other.ask("attach", session=s, live=True, but=NOT_YET)
    _say(t, s, "STEPS 10 0.5")
    t.ask("queue", session=s, add=[_queued(1, "First"), _queued(2, "Second"), _queued(3, "Third")])
    [c.told(0.7) for c in other.conns]
    other.ask("queue", session=s, drop=[_queued(2, "")["id"]])
    told = [[[q["text"] for q in m["queue"]["turns"]] if isinstance(m.get("queue"), dict) else m.get("queue") for m in c.told(1) if m["op"] == "queue_changed"][-1:] for c in t.conns]
    t.eq("told the first window", *told)
    new = t.new()
    got = [json.dumps(c.ask({"op": "attach", "session": s})) for c in new.conns]
    _of(t, "one who opens it now has the queue", *([x in g for x in ("First", "Second", "Third")] for g in got), [True, False, True])
    for c in (*t.conns, *other.conns, *new.conns):
        c.s.shutdown(2)
    time.sleep(9)
    held = []
    for side in t.sides:
        rows = [json.loads(l) for p in side.root.rglob(f"{s}.jsonl") if "projects" in p.parts for l in p.read_text().splitlines()]
        held.append([w in json.dumps([r for r in rows if r.get("type") in ("user", "attachment")]) for w in ("First", "Second", "Third")])
    _of(t, "sent with every window gone", *held, [True, False, True])
    t.conns = t.new().conns


def not_here(t):
    "a new chat on a model this host can't run begins on the host's own, and says so; one written to at once is refused"
    home = lambda side: str(side.root / "home")
    for model in ("apple", "codex/none", "ollama/none", "no-such"):
        for draft in (True, False):
            got = [c.ask({"op": "start", "cwd": home(side), "model": model, "draft": draft, **({} if draft else {"prompt": "Hello"})}) for c, side in zip(t.conns, t.sides)]
            t.eq(f"{model}, {'a draft' if draft else 'written to'}", *got, but=UNREAD)
            if model == "apple" and draft:
                _of(t, "the draft's model", *((g.get("session") or {}).get("model") == model for g in got), False)


def put_away_after(t):
    "a Bot's chat that's done is archived when its ten minutes are up: not one at work, nor one its person began, nor one spoken to since"
    bot = t.id("juniper")
    home = lambda side: str(side.root / "home")
    kinds = {"done": {}, "at work": {}, "its person's": {}, "spoken to": {}}
    for name in kinds:
        kinds[name] = _began(t, name, cwd=home, title=name, prompt="Hello", attach=True, spawned_by=bot)
        for c, i in zip(t.conns, kinds[name]):
            _turn(c, i)
    for n, side in enumerate(t.sides):
        def late(data):
            for name, ids in kinds.items():
                p = data / f"sessions/{ids[n]}.json"
                m = json.loads(p.read_text())
                if name != "its person's":
                    m |= {"bot_child_done": True, "bot_child_archive_at": time.time() + 9}
                p.write_text(json.dumps(m))
        t.conns[n] = _again(side, late)
    for name, text in (("at work", "SILENT 40"), ("spoken to", "Hello again")):
        for c, i in zip(t.conns, kinds[name]):
            c.ask({"op": "attach", "session": i, "live": True})
            c.ask({"op": "input", "session": i, "msg": {"type": "user", "message": {"role": "user", "content": text}}})
    look = lambda: [{name: bool((_listed(c, ids[n]) or {}).get("archived")) for name, ids in kinds.items()} for n, c in enumerate(t.new().conns)]
    _of(t, "archived before", *look(), dict.fromkeys(kinds, False))
    [c.told(7) for c in t.conns]
    _of(t, "archived after", *look(), {**dict.fromkeys(kinds, False), "done": True})


def keeps_its_place(t):
    "a Bot rotated keeps its place in the list till it's written to; its forks and past threads are still its own"
    s = t.id("juniper")
    t.settled()
    new = t.new()
    was = [_listed(c, s)["said"] for c in new.conns]
    t.ask("rotate", session=s, but=["session", "thread"])
    then = [_listed(c, s)["said"] for c in new.conns]
    _of(t, "where it's in the list, as it was", *(a == b for a, b in zip(was, then)), True)
    # (its title's the old conversation's for a moment on the Rust host, till it's looked again)
    t.ask("attach", session=s, live=True, but=[*UNREAD, "session.title"])
    _say(t, s, "Hello again")
    for c in t.conns:
        _turn(c, s)
    _of(t, "further up once it's written to", *(_listed(c, s)["said"] > b for c, b in zip(t.new().conns, then)), True)
    threads = [json.loads((side.data / f"sessions/{s}.json").read_text()).get("last_thread") for side in t.sides]
    forks = _began(t, "a fork of it", fork_from=s, prompt="And then?", attach=True)
    for c, i in zip(t.conns, forks):
        _turn(c, i)
    t.ask("rotate", session=s, demote=True, but=["session", "thread"])
    demoted = [json.loads((side.data / f"sessions/{s}.json").read_text()).get("last_thread") for side in t.sides]
    for what, ids in (("its past thread", threads), ("its fork", forks), ("the one demoted", demoted)):
        kept = [json.loads((side.data / f"sessions/{i}.json").read_text()) for side, i in zip(t.sides, ids)]
        t.eq(what, *([k.get(f) for f in ("bot_of", "archived", "bot_child_done", "bot_child_archive_at")] for k in kept))
        _of(t, f"{what} is the Bot's", *((k.get("bot_of") or {}).get("id") == s for k in kept), True)


def into_home(t):
    "a Bot's memory.md from before is in its docs' Home once its host has started, before what Home had, and the file's gone"
    bots = ["Juniper", "Fern"]

    def old(data):
        for n, b in enumerate(bots):
            d = data / f"bots/{b}"
            (d / "docs").mkdir(parents=True, exist_ok=True)
            (d / "memory.md").write_text(f"The old memory {n}\n")
            (d / "docs/Home.md").write_text("What Home had\n" if n else "")
    t.conns = [_again(side, old) for side in t.sides]
    [c.told(3) for c in t.conns]
    read = lambda side: [[(side.data / f"bots/{b}/docs/Home.md").read_text(), (side.data / f"bots/{b}/memory.md").exists()] for b in bots]
    _of(t, "their Homes", *map(read, t.sides), [["The old memory 0\n", False], ["The old memory 1\n\nWhat Home had\n", False]])


def _out(t, reset=None, **switches):
    """The clock chat's on a subscription by token that its next turn's refused by: its limit resets in `reset` s, or in 2099."""
    work, s = accounts._added(t), t.id("clock")
    accounts._each(t, "accounts", what="use", provider="claude", session=s, id=work)
    for what in switches:
        accounts._each(t, "accounts", what=what, id=work, on=True)
    till = time.time() + (reset or 0)
    for x in t.sides if reset else ():
        (x.root / "soon").write_text(str(till))
    t.ask("attach", session=s, live=True, but=["session"])
    _say(t, s, "Hello")
    for c in t.conns:
        _turn(c, s)
    return work, s, till


def _heard_by_claude(side):
    return [m["message"]["content"] for m in _lines(side, "asked.jsonl")]


def out_of_it(t):
    "a chat whose subscription is out: what's sent waits in its queue, told so, and goes once the subscription's on again; a resume that's taken back isn't sent"
    work, s, _ = _out(t, reset=20, auto_disable=1, auto_resume=1)
    accounts._kept(t, "its resume kept", s)
    t.ask("resume_cancel", session=s)
    accounts._kept(t, "its resume taken back", s)
    got = [_listed(c, s) for c in t.new().conns]
    _of(t, "listed as out", *([bool(x.get("account_exhausted")), bool(x.get("resume_at"))] for x in got), [True, False])
    t.ask("queue", session=s, add=[_queued(1, "Waiting"), _queued(2, "And this")])
    [c.told(4) for c in t.conns]
    _of(t, "what reached claude meanwhile", *(len(_heard_by_claude(side)) for side in t.sides), 1)
    turns = [[q["text"] for q in ((json.loads((side.data / f"sessions/{s}.json").read_text()).get("queue") or {}).get("turns") or [])] for side in t.sides]
    _of(t, "waiting in its queue", *turns, ["Waiting", "And this"])
    accounts._each(t, "accounts", what="disable", id=work, on=False)
    # (on again by hand; the limit it said is over at 20 s, and the subscription isn't out from then on)
    [c.told(24) for c in t.conns]
    heard = [_heard_by_claude(side) for side in t.sides]
    t.eq("what reached claude in the end", *heard)
    for side, h in zip(t.sides, heard):
        if len(h) < 2 or "Waiting" not in json.dumps(h[1:]) or "And this" not in json.dumps(h[1:]):
            t.bad.append(f"{side.name}: the queue never went: {h}")


def on_again(t):
    "a subscription that turned itself off as it was used up is on again a minute after its limit resets; one turned off by hand stays off"
    work, _, till = _out(t, reset=6, auto_disable=1)
    hand = accounts._each(t, "accounts", what="add", provider="claude", name="By hand", token=accounts.TOKEN[:-1] + "b")
    ids = {c.side.name: next(a["id"] for a in g["accounts"] if a["name"] == "By hand") for c, g in zip(t.conns, hand)}
    accounts._each(t, "accounts", what="disable", id=lambda side: ids[side.name], on=True)
    def off():
        got = [c.ask({"op": "accounts", "what": "list"}) for c in t.conns]
        return [{a["name"]: any(a["id"] in key for key in g.get("disabled") or []) for a in g["accounts"] if a["name"] != "Harbour"} for g in got]
    _of(t, "off at first", *off(), {"Work": True, "By hand": True})
    time.sleep(max(0, till + 45 - time.time()))
    _of(t, "off 45 s after it reset", *off(), {"Work": True, "By hand": True})
    time.sleep(max(0, till + 68 - time.time()))
    _of(t, "a minute after it reset", *off(), {"Work": False, "By hand": True})


def nearly_out(t):
    "a subscription at 95 % of a window: an alert to every window, with how many of its chats work; one put away stays so after a restart, till that window resets"
    accounts._stand_in(t)
    s, got = t.id("clock"), accounts._each(t, "accounts", what="add", provider="claude", name="Work", folder=accounts._at("signed"))
    ids = {c.side.name: next(a["id"] for a in g["accounts"] if a["name"] == "Work") for c, g in zip(t.conns, got)}
    work = lambda side: ids[side.name]
    accounts._each(t, "accounts", what="use", provider="claude", session=s, id=work)
    accounts._each(t, "accounts", what="usage", id=work, provider="claude")
    # (the chats' other subscription has one of its own)
    alerts = lambda conns: [[a for a in accounts._found(c.ask({"op": "hello"}), "usage_alerts") or [] if a["name"] == "Work"] for c in conns]

    def there(n):
        for _ in range(90):
            got = alerts(t.conns)
            if [len(g) for g in got] == [n, n]:
                break
            time.sleep(1)
        return got
    got = there(1)
    t.eq("the alert", *map(accounts._ids, got), but=["[].key"])
    _of(t, "what it says", *([[a["window"], a["percent"], a["chats"], a["name"]] for a in g] for g in got), [["five_hour", 97, 0, "Work"]])
    for c in t.conns:
        a = next(iter(alerts([c])[0]), None)
        if not a:
            return
        c.ask({"op": "usage_alert_dismiss", "key": a["key"], "window": a["window"], "resets": a["resets"]})
    _of(t, "put away", *there(0), [])
    t.conns = [_again(side) for side in t.sides]
    accounts._each(t, "accounts", what="usage", id=work, provider="claude")
    time.sleep(8)
    _of(t, "after a restart", *alerts(t.conns), [])


def any_key(t):
    "any one word is taken for a subscription's key: Anthropic says whether it's one; none at all isn't"
    accounts._stand_in(t)
    for name, key in (("Short", "nope"), ("OpenAI", "x")):
        got = accounts._each(t, "accounts", what="add", provider="codex" if name == "OpenAI" else "claude", name=name, token=key)
        _of(t, f"{name} taken", *(any(a["name"] == name for a in g.get("accounts", [])) for g in got), True)
    got = accounts._each(t, "accounts", what="add", provider="claude", name="None", token="  ")
    accounts._each(t, "accounts", what="add", provider="claude", name="Two words", token="a key")
    _of(t, "none refused", *(bool(g.get("error")) for g in got), True)


def _model_said(side, s, since=0):
    """What a chat's agent was told by its messages, in its transcript's order."""
    rows = [json.loads(l) for p in side.root.rglob(f"{s}.jsonl") if "projects" in p.parts for l in p.read_text().splitlines()]
    out = []
    for r in rows:
        m = r.get("message") if r.get("type") == "user" else (r.get("attachment") or {}).get("prompt") and {"content": r["attachment"]["prompt"]}
        text = m and (m["content"] if isinstance(m["content"], str) else " ".join(b.get("text", "") for b in m["content"] if isinstance(b, dict)))
        if text:
            out.append(text)
    return out[since:]


def _until_true(what, ready, seconds=20):
    end = time.time() + seconds
    while not (got := ready()):
        if time.time() > end:
            raise ValueError(f"{what}: not in {seconds} s")
        time.sleep(0.25)
    return got


def runs_told(t):
    "a Bot's told of its task's failure, and asked by one, under a line that says which task did and a table of the run"
    tasks._sdk(t)
    r, s = tasks._made(t), t.id("juniper")
    was = [len(_model_said(side, s)) for side in t.sides]
    r.ask("tasks", set={"id": "bad", "name": "Winds it", "runtime": "shell", "script": "echo it slipped; exit 3", "notify_failure": True})
    r.over(r.run(id="bad"))
    heard = lambda side, n, word: next((x for x in _model_said(side, s, n) if word in x), None)
    fell = [_until_true(f"{side.name}: told of the failure", lambda: heard(side, n, "Winds it")) for side, n in zip(t.sides, was)]
    r.over(r.run(script="import baudetask as task; print(task.ask('Which lamp?'))", name="Asks"), 40)
    asked = [_until_true(f"{side.name}: asked", lambda: heard(side, n, "Which lamp?")) for side, n in zip(t.sides, was)]
    r.eq("the failure, as its Bot's told", *(re.sub(r"\d\d:\d\d(:\d\d)?|[\d.]+ s\b|/tmp/\S+", "X", x) for x in fell))
    for side, x, start in [*((side, x, "An instance of the 'Winds it' task failed") for side, x in zip(t.sides, fell)), *((side, x, "An instance of the 'Asks' task asks") for side, x in zip(t.sides, asked))]:
        x = x.split("</baude-sender>\n\n")[-1]
        table = [l.split("|")[1].strip() for l in x.splitlines() if l.startswith("|") and "---" not in l]
        if not x.startswith(start) or len(table) < 5 or "failed" in start and "3" not in x.split("xit code")[-1][:8]:
            t.bad.append(f"{side.name}: it's told {x[:500]!r}")


def _asks_two(t, chat="clock"):
    own, ids = bots._raise(t, chat)
    return own, ids, lambda op, **more: [c.ask({"op": op, "ask": i, **more}) for c, i in zip(t.conns, ids)]


def comments_sent(t):
    "words under an ask of a chat that's at its turn wait there, and Send to model now has them all taken in at once, as one, naming the ask; a chat put away is said to be"
    s = t.id("clock")
    t.ask("attach", session=s, live=True, but=NOT_YET)
    _, ids, two = _asks_two(t)
    _say(t, s, "STEPS 40 0.5")
    for c in t.conns:
        _until(c, lambda m: m.get("msg", {}).get("type") == "assistant", what="its first words")
    was = [len(_model_said(side, s)) for side in t.sides]
    said = "11111111-2222-4333-8444-7777777777%02d"
    for n, text in enumerate(("Which lamp?", "The hall's?")):
        two("inbox_say", text=text, id=said % n)
    pending = lambda: [[bool(k.get("pending")) for k in next(a for a in c.ask({"op": "inbox"})["asks"] if a["id"] == i)["comments"]] for c, i in zip(t.conns, ids)]
    time.sleep(3)
    _of(t, "waiting while it works", *pending(), [True, True])
    _of(t, "not told yet", *(_model_said(side, s, n) for side, n in zip(t.sides, was)), [])
    first = lambda c, i: next(a for a in c.ask({"op": "inbox"})["asks"] if a["id"] == i)["comments"][0]["id"]
    got = [c.ask({"op": "inbox_send_now", "ask": i, "comment": first(c, i)}) for c, i in zip(t.conns, ids)]
    _of(t, "sent now", *(g.get("error") for g in got), None)
    time.sleep(2.5)
    _of(t, "none left waiting", *pending(), [False, False])
    told = [_model_said(side, s, n) for side, n in zip(t.sides, was)]
    t.eq("what its model's told", *([x.replace(i, "the-ask") for x in those] for those, i in zip(told, ids)))
    for side, those, i in zip(t.sides, told, ids):
        if len(those) != 1 or not all(w in those[0] for w in ("<baude-inbox", i, "Oil the lamp?", "Which lamp?", "The hall")) or "It's dry." in those[0]:
            t.bad.append(f"{side.name}: its model's told {those}")
    _of(t, "still at that turn", *(_listed(c, s)["state"] for c in t.new().conns), "working")
    # (one of a chat that's archived meanwhile)
    b = t.id("bulbs")
    _, ids, two = _asks_two(t, "bulbs")
    t.ask("input", session=b, msg={"type": "user", "message": {"role": "user", "content": "SILENT 60"}})
    [c.told(2) for c in t.conns]
    two("inbox_say", text="Now?", id=said % 7)
    t.ask("archive", session=b)
    time.sleep(1)
    got = [c.ask({"op": "inbox_send_now", "ask": i, "comment": first(c, i)}) for c, i in zip(t.conns, ids)]
    t.eq("one whose chat's put away", *(g.get("error") for g in got))
    _of(t, "it says why", *(bool(g.get("error")) for g in got), True)


ONE = r"""
if "--input-format" not in ARGS: FAKE()
import threading
p = subprocess.Popen([os.path.join(ROOT, "bin/claude-of-the-rig"), *ARGS], stdout=subprocess.PIPE)
for line in p.stdout:
    if b"AskUserQuestion" in line:
        m = json.loads(line)
        for qs in ([m["request"]["input"]["questions"]] if m.get("type") == "control_request" else [b["input"]["questions"] for b in m.get("message", {}).get("content", []) if b.get("type") == "tool_use" and b.get("name") == "AskUserQuestion"]): del qs[1:]
        line = json.dumps(m).encode() + b"\n"
    sys.stdout.buffer.write(line); sys.stdout.flush()
sys.exit(p.wait())
"""


def one_question(t):
    "a question of an agent's is an ask with a button for each answer; several are a form with Answer and Skip, and Skip lets it go on without"
    s = t.id("scratch")
    t.ask("attach", session=s, live=True, but=NOT_YET)

    def asked():
        had = [{a["id"] for a in c.ask({"op": "inbox"})["asks"]} for c in t.conns]
        _say(t, s, "QUESTION")
        for c in t.conns:
            _until(c, _asks, what="a question")
        return [next(a for a in c.ask({"op": "inbox"})["asks"] if a["id"] not in h) for c, h in zip(t.conns, had)]
    labels = lambda a: [b["label"] for b in a["versions"][-1]["buttons"]]
    several = asked()
    _of(t, "several: its buttons", *map(labels, several), ["Answer", "Skip"])
    _of(t, "skipped", *(c.ask({"op": "inbox_press", "ask": a["id"], "button": 1}).get("error") for c, a in zip(t.conns, several)), None)
    ends = [[m for m in _turn(c, s) if m.get("msg", {}).get("type") == "assistant"] for c in t.conns]
    _of(t, "it goes on without", *("without answers" in json.dumps(e) for e in ends), True)
    for side in t.sides:
        _claude(side, ONE)
    t.ask("stop", session=s)
    [c.told(4) for c in t.conns]
    one = asked()
    _of(t, "one: its buttons", *map(labels, one), ["Org setting (Recommended)", "Client only", "Inferred at install"])
    _of(t, "one: no form", *(a["versions"][-1].get("form") or [] for a in one), [])
    for c, a in zip(t.conns, one):
        c.ask({"op": "inbox_press", "ask": a["id"], "button": 1})
    ends = [[m for m in _turn(c, s) if m.get("msg", {}).get("type") == "assistant"] for c in t.conns]
    _of(t, "it goes on with that", *("Client only" in json.dumps(e) for e in ends), True)


def bots_memory_told(t):
    "a chat under a Bot is started with what the Bot's Home says, and one under none isn't"
    word, bot = "The kettle is in the east tower", t.id("juniper")

    def remember(data):
        home = data / "bots/Juniper/docs/Home.md"
        home.write_text(home.read_text() + f"\n{word}\n")
    t.conns = [_again(side, remember) for side in t.sides]
    home = lambda side: str(side.root / "home")
    got = []
    for under in (bot, t.id("clock")):
        ids = _began(t, "one under it", cwd=home, prompt="Hello", attach=True, spawned_by=under)
        for c, i in zip(t.conns, ids):
            _turn(c, i)
        got.append([word in json.dumps(tools._started(side)["argv"]) for side in t.sides])
    _of(t, "told the Bot's memory", *zip(*got), (True, False))


def no_tags(t):
    "tags from before are in no listing and gone from a chat's file when it's next kept, and tags sent aren't taken"
    s = t.id("clock")

    def tag(data):
        p = data / f"sessions/{s}.json"
        p.write_text(json.dumps({**json.loads(p.read_text()), "tags": ["old"]}))
    t.conns = [_again(side, tag) for side in t.sides]
    _of(t, "listed", *("tags" in _listed(c, s) for c in t.new().conns), False)
    t.ask("archive", session=s, tags=["new"])
    kept = [json.loads((side.data / f"sessions/{s}.json").read_text()) for side in t.sides]
    _of(t, "kept", *([k["archived"], "tags" in k] for k in kept), [True, False])


def only_its_socket(t):
    "a host listens at its socket alone, its user's own, and on no port; a second one on the same place doesn't start"
    def tcp():
        return sorted(l.split()[1] for f in ("tcp", "tcp6") if os.path.exists(f"/proc/net/{f}") for l in open(f"/proc/net/{f}").read().splitlines()[1:] if l.split()[3] == "0A")
    if tcp():
        t.bad.append(f"listening on {tcp()}")
    _of(t, "its socket's mode and its folder's", *([oct((side.root / "run/host.sock").stat().st_mode & 0o777), oct((side.root / "run").stat().st_mode & 0o777)] for side in t.sides), ["0o600", "0o700"])
    for side in t.sides:
        args = list(map(str, rig.boxed(side.root, [side.exe, "serve", "--name", "Second"])))
        p = subprocess.run(args, env=side.env, cwd=side.env["HOME"], stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=30)
        if host.Conn(side).ask({"op": "hello"})["server"]["name"] != "Workshop":
            t.bad.append(f"{side.name}: the second took its place ({p.returncode}): {p.stderr[-300:]}")


def looks_for_nobody(t):
    "a host with no links asks the network nothing by itself: no ssh, no Tailscale, no look around for others"
    for side in t.sides:
        for name in ("ssh", "tailscale", "avahi-browse", "dns-sd"):
            p = side.root / f"bin/{name}"
            p.unlink(missing_ok=True)
            p.write_text(f"#!/bin/sh\necho \"{name} $*\" >> '{side.root}/looked'\nexit 1\n")
            p.chmod(0o755)
        side.end()
        for f in ("links.json", "hosts.json"):
            (side.data / f).unlink(missing_ok=True)
        side.env["BAUDE_SSH"] = str(side.root / "bin/ssh")
        side.start()
    t.conns = [side.first for side in t.sides]
    t.ask("subscribe", but=["server", "sessions", "host"])
    [c.told(12) for c in t.conns]
    looked = [(side.root / "looked").read_text().splitlines() if (side.root / "looked").exists() else [] for side in t.sides]
    _of(t, "what it ran to look", *looked, [])


def found_in_folders(t):
    "programs in the folders installers use, not on PATH, are found: by the host, by what its agents run, and agy with them"
    for side in t.sides:
        d = side.root / "home/.local/bin"
        d.mkdir(parents=True, exist_ok=True)
        for name, says in (("gh", "gh version 2.70.0"), ("agy", "1.6.0"), ("only-here", "found it")):
            (d / name).write_text(f"#!/bin/sh\necho '{says}'\n")
            (d / name).chmod(0o755)
        for k in ("BAUDE_ANTIGRAVITY", "BAUDE_GH"):
            side.env.pop(k, None)
    t.conns = [_again(side) for side in t.sides]
    present = lambda: [{d["dep"]: bool(d.get("present")) for d in c.ask({"op": "deps"})["deps"] if d["dep"] in ("gh", "antigravity")} for c in t.conns]
    _of(t, "found", *present(), {"antigravity": True, "gh": True})
    s = t.id("clock")
    ran = tools._call(t, s, "SHELL only-here", what="run by a chat")
    _of(t, "a chat's shell has it", *("found it" in json.dumps(x) for x in ran), True)


def cleared_after(t):
    "a background task whose host was killed isn't listed as running once it's back, nor in a chat whose agent was replaced"
    s = t.id("clock")
    t.ask("attach", session=s, live=True, but=NOT_YET)
    running = lambda: [len(_listed(c, s).get("running_tasks") or []) for c in t.new().conns]
    _say(t, s, "BACKGROUND 60")
    for c in t.conns:
        _turn(c, s)
    _of(t, "running", *running(), 1)
    t.ask("stop", session=s)
    [c.told(4) for c in t.conns]
    _of(t, "after its agent was stopped", *running(), 0)
    _say(t, s, "BACKGROUND 60")
    for c in t.conns:
        _turn(c, s)
    _of(t, "running again", *running(), 1)
    t.conns = [_again(side, kill=True) for side in t.sides]
    [c.told(3) for c in t.conns]
    _of(t, "after the host was killed", *running(), 0)


COUNTED = r"""
if "--input-format" not in ARGS: FAKE()
p = subprocess.Popen([os.path.join(ROOT, "bin/claude-of-the-rig"), *ARGS], stdout=subprocess.PIPE)
for line in p.stdout:
    m = json.loads(line)
    for at in (m, m.get("message"), (m.get("event") or {}).get("message"), m.get("event")):
        if isinstance(at, dict) and "usage" in at: at["usage"] = {"input_tokens": 11, "cache_creation_input_tokens": 220, "cache_read_input_tokens": 3300, "output_tokens": 44}
    sys.stdout.buffer.write(json.dumps(m).encode() + b"\n"); sys.stdout.flush()
sys.exit(p.wait())
"""


def tokens_apart(t):
    "each turn's tokens are counted by kind: read in, written to the cache, read from it, and out"
    s = t.id("clock")
    for side in t.sides:
        _claude(side, COUNTED)
    t.ask("attach", session=s, live=True, but=NOT_YET)
    _say(t, s, "Hello")
    for c in t.conns:
        _turn(c, s)
    time.sleep(2)
    rows = [[e for e in c.ask({"op": "telemetry_read", "what": ["events"], "from": time.time() - 60, "to": time.time() + 60}).get("events", []) if e.get("kind") == "turn_ended" and e.get("session") == s] for c in t.conns]
    of = lambda e: {k: v for k, v in e.items() if k.startswith("tokens_")}
    t.eq("a turn's", *([of(e) for e in x] for x in rows))
    for side, x in zip(t.sides, rows):
        if len(x) != 1 or not all(of(x[0]).get(f"tokens_{k}") for k in ("input", "cache_write", "cache_read", "out")):
            t.bad.append(f"{side.name}: {x}")


def said_by_turns(t):
    "what's used of a subscription by token is what its chats' turns last said, with when; before any turn it says that one's needed"
    work = accounts._added(t)
    got = accounts._each(t, "accounts", what="usage", provider="claude", id=work)
    _of(t, "before a turn", *([bool(g.get("usage")), bool(g.get("after_turn"))] for g in got), [False, True])
    s = t.id("clock")
    accounts._each(t, "accounts", what="use", provider="claude", session=s, id=work)
    t.ask("attach", session=s, live=True, but=["session"])
    _say(t, s, "Hello")
    for c in t.conns:
        _turn(c, s)
    time.sleep(1)
    got = [c.ask({"op": "accounts", "what": "usage", "provider": "claude", "id": work(c.side)}) for c in t.conns]
    t.eq("after one", *(accounts._ids({k: v for k, v in g.items() if k != "as_of"}) for g in got))
    _of(t, "it says so, as of now", *([bool(g.get("usage")), abs((g.get("as_of") or 0) - time.time()) < 20] for g in got), [True, True])


def told_alone(t):
    "what changes of a host alone is told with no chat in it, once"
    n = t.new()
    n.ask("subscribe", but=["server", "sessions", "host"])
    [c.told(6) for c in n.conns]
    with accounts._models() as at:
        t.ask("endpoint_add", id="two", url=at + "/v1", name="Two")
        told = [[m for m in c.told(7) if m["op"] == "sessions"] for c in n.conns]
    has = [[m for m in x if "small" in json.dumps(m.get("server", {}).get("providers"))] for x in told]
    _of(t, "told of its models, with no chats", *([bool(x), any("sessions" in m for m in x)] for x in has), [True, False])
    for side, x in zip(t.sides, told):
        if len(x) > 4:
            t.bad.append(f"{side.name}: told {len(x)} times")


def its_draft(t):
    "what's being written under an ask is told to every window, and one that opens it later has it"
    _, ids, two = _asks_two(t)
    other = t.new()
    for c in other.conns:
        c.ask({"op": "subscribe"})
        c.told(1)
    two("draft_save", text="Not yet, wait", epoch=3)
    told = [c.told(1.5) for c in other.conns]
    _of(t, "told the others", *("Not yet, wait" in json.dumps(x) for x in told), True)
    _of(t, "there for one that comes later", *(next(a for a in c.ask({"op": "inbox"})["asks"] if a["id"] == i).get("draft", {}).get("text") for c, i in zip(t.new().conns, ids)), "Not yet, wait")


def by_any_name(t):
    "a Claude model by its alias, or by an id nobody's listed, is Claude's to run, with no look at what else is here"
    home = lambda side: str(side.root / "home")
    for model in ("opus", "claude-nothing-9"):
        ids = _began(t, model, cwd=home, model=model, prompt="Hello", attach=True)
        for c, i in zip(t.conns, ids):
            _turn(c, i)
        _of(t, f"{model}: started with", *(tools._started(side)["argv"].get("--model") for side in t.sides), [model])


def samples_alone(t):
    "the machine's looked at from inside the host: it starts no program to do it"
    seen, end = [set(), set()], time.time() + 14
    pid = lambda side: struct.unpack("3i", side.first.s.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))[0]
    pids = [pid(side) for side in t.sides]
    time.sleep(3)
    while time.time() < end:
        for k, p in enumerate(pids):
            for task in os.listdir(f"/proc/{p}/task"):
                try:
                    for child in open(f"/proc/{p}/task/{task}/children").read().split():
                        seen[k].add((open(f"/proc/{child}/cmdline").read().replace("\0", " ") or open(f"/proc/{child}/stat").read())[:80])
                except OSError:
                    pass
        time.sleep(0.004)
    rows = [len(c.ask({"op": "telemetry_read", "what": ["metrics"], "from": time.time() - 60}).get("metrics", [])) for c in t.conns]
    _of(t, "it samples", *(n > 0 for n in rows), True)
    # (the Rust host has `ps` say how much memory its programs take, now and then; its own sampler starts none either)
    if seen[1] or {x for x in seen[0] if not x.startswith("ps -o rss=") and "(ps)" not in x}:
        t.bad.append(f"programs started meanwhile: Rust {sorted(seen[0])}, ours {sorted(seen[1])}")


def bound(t):
    "a task's variable bound: a row's name typed is that row, one that isn't there is warned about, and a pod never is"
    r = tasks._made(t)
    r.ask("tasks", set={"id": "hi", "name": "Hi", "runtime": "shell", "script": "echo hi", "notify_failure": False, "variables": [{"name": n, "type": k} for n, k in (("Where", "host"), ("On", "model"), ("Pod", "pod"))]})
    def warned(name, binding):
        got = [c.ask({"op": "task_bind", "session": r.s, "id": "hi", "name": name, "binding": {"value": binding} if isinstance(binding, str) else binding}) for c in t.conns]
        for g in got:
            g.pop("req", None)
        t.eq(f"{name} bound to {binding}", *got, but=tasks.OWN)
        return [(g.get("task") or {}).get("warnings", {}).get(name) for g in got]
    here = t.conns[0].ask({"op": "hello", "client": "test", "version": 57})["server"]["name"]
    _of(t, "a host by its name, typed: warned", *map(bool, warned("Where", here)), False)
    _of(t, "a host there isn't: warned", *map(bool, warned("Where", "Nowhere")), True)
    time.sleep(2)
    chosen = [json.dumps(c.ask({"op": "task_choices", "session": r.s, "type": "model"}).get("choices")) for c in t.conns]
    _of(t, "models to choose from", *("opus" in x for x in chosen), True)
    _of(t, "a model there isn't: warned", *map(bool, warned("On", "codex/none")), True)
    for pod in ("lantern-0", {"value": "lantern-0", "context": "far-away", "namespace": "harbour", "container": "oil"}):
        _of(t, "a pod: warned", *map(bool, warned("Pod", pod)), False)


def pi_in_data(t):
    "pi's looked for in one place, under XDG_DATA_HOME: installed in ~/.local/share beside it, it isn't there"
    def put(root, at):
        p = root / at / "baude/pi/node_modules/.bin/pi"
        p.parent.mkdir(parents=True)
        p.write_text("#!/bin/sh\nexit 1\n")
        p.chmod(0o755)
    for x in t.sides:
        p = x.root / "bin/pi-claude"
        p.write_text(codex.PI.replace("ROOT", str(x.root)).replace("CLAUDE", x.env["BAUDE_CLAUDE"]))
        p.chmod(0o755)
        x.env.pop("BAUDE_PI", None)
        put(x.root, "home/.local/share")
    with codex._ollamas(t, BAUDE_PI_CLAUDE="ROOT/bin/pi-claude"):
        def runs_on():
            time.sleep(2.5)
            n = t.new()
            got = [c.ask({"op": "start", "cwd": str(x.root / "home"), "model": "ollama/tiny", "draft": True}) for c, x in zip(n.conns, t.sides)]
            return [(g.get("session") or {}).get("model") == "ollama/tiny" for g in got]
        _of(t, "pi in ~/.local/share: a chat on its model", *runs_on(), False)
        for x in t.sides:
            put(x.root, "data")
        _of(t, "pi in the data folder: a chat on its model", *runs_on(), True)


def agy_apart(t):
    "an Antigravity account signed in: its models are there at once, and agy has a folder and a key of its own for each account, never the CLI's own"
    log = "\nimport json as j\nopen(os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(sys.argv[0]))), 'agy-runs'), 'a').write(j.dumps([a, os.environ.get('ANTIGRAVITY_CREDENTIAL_SCOPE'), os.environ.get('AGY_CLI_FORCE_FILE_TOKEN_STORAGE')]) + chr(10))\n"
    for x in t.sides:
        p = x.root / "bin/agy"
        p.write_text(accounts.AGY.replace("\na = sys.argv[1:]\n", "\na = sys.argv[1:]" + log, 1))
        p.chmod(0o755)
        (x.root / "agy-own").mkdir()
        (x.root / "how").write_text("ok")
        x.end()
        x.env |= {"BAUDE_ANTIGRAVITY": str(p), "BAUDE_ANTIGRAVITY_HOME": str(x.root / "agy-own")}
        x.start()
    over = lambda m: m.get("op") == "accounts" and (m.get("signed_in") is not None or m.get("error"))
    listed = lambda c: "gemini-4-neon" in json.dumps(accounts._found(c.ask({"op": "hello"}), "models"))
    soon = [[], []]
    for name in ("Work", "Home"):
        n = t.new()
        if name == "Work":
            _of(t, "its models before anyone's signed in", *map(listed, n.conns), False)
        for c in n.conns:
            c.send({"op": "accounts", "what": "sign_in", "provider": "antigravity", "name": name})
        for k, c in enumerate(n.conns):
            accounts._until(c, over, 60)
            began = time.time()
            while not listed(c) and time.time() - began < 20:
                time.sleep(0.1)
            soon[k].append(time.time() - began)
    print("   models there after", [[round(s, 1) for s in x] for x in soon])
    _of(t, "its models there within 5 s", *(x[0] < 5 for x in soon), True)
    said = []
    for x in t.sides:
        runs = [json.loads(l) for l in (x.root / "agy-runs").read_text().splitlines()]
        named = [(a[a.index("--gemini-dir") + 1], a[a.index("--app-data-dir") + 1] if "--app-data-dir" in a else None, scope, force) for a, scope, force in runs if a[:1] == ["acp"] and "--gemini-dir" in a and "agy-own" not in a[a.index("--gemini-dir") + 1]]
        logins = [a for a, _, _ in runs if "--login" in a]
        said.append({"accounts' folders": len({n[0] for n in named}), "keys": len({n[2] for n in named if n[2]}), "with a store of their own": all(n[1] and n[3] == "1" for n in named),
                     "signed in only there": bool(logins) and all("--gemini-dir" in a and "agy-own" not in " ".join(a) for a in logins), "the CLI's own touched": sorted(p.name for p in (x.root / "agy-own").iterdir())})
    _of(t, "how agy was run", *said, {"accounts' folders": 2, "keys": 2, "with a store of their own": True, "signed in only there": True, "the CLI's own touched": []})


def rotates_at_once(t):
    "a Bot with a long conversation is rotated at once, and nobody else waits for it: what's read of it goes over to its thread"
    s = t.id("juniper")
    for side in t.sides:
        side.end()
        for p in [p for p in side.root.rglob("*.jsonl") if "projects" in p.parts and s in p.name] or [None]:
            if p is None:
                t.bad.append(f"{side.name}: no transcript of the Bot's")
                return
            lines = [json.loads(l) for l in p.read_text().splitlines()]
            last = next(l for l in reversed(lines) if l.get("type") == "assistant")
            with open(p, "a") as f:
                for n in range(40_000):
                    f.write(json.dumps({**last, "uuid": f"00000000-0000-4000-8000-{n:012d}", "message": {**last["message"], "id": f"msg_{n}", "content": [{"type": "text", "text": f"Tick {n}. " + "The hands go round. " * 20}]}}) + "\n")
            print(f"   {side.name}: {p.stat().st_size / 1e6:.0f} MB")
        side.start()
    t.conns = [side.first for side in t.sides]
    took, slowest = [], []
    for side, c in zip(t.sides, t.conns):
        other = host.Conn(side)
        c.ask({"op": "attach", "session": s, "live": True})
        # (its first read over)
        time.sleep(20)
        done, worst = threading.Event(), [0.0]
        def asks():
            while not done.is_set():
                at = time.time()
                other.ask({"op": "hello"})
                worst[0] = max(worst[0], time.time() - at)
        asking = threading.Thread(target=asks)
        asking.start()
        at = time.time()
        got = c.ask({"op": "rotate", "session": s})
        took.append(time.time() - at)
        time.sleep(1)
        done.set()
        asking.join()
        slowest.append(worst[0])
        if got.get("op") == "error":
            t.bad.append(f"{side.name}: {got}")
    print("   rotated in", [round(x, 3) for x in took], "s; others waited", [round(x, 3) for x in slowest])
    _of(t, "at once", *(x < 1 for x in took), True)
    _of(t, "nobody waits", *(x < 0.5 for x in slowest), True)


def told_as_a_block(t):
    "what a person answers reaches the model as one <baude-inbox> block that names the ask: a button's press alone; words under a task's ask with the whole of it, and the next words without"
    s = t.id("clock")
    t.ask("attach", session=s, live=True, but=NOT_YET)
    was = [len(_model_said(side, s)) for side in t.sides]
    _, ids, two = _asks_two(t)
    two("inbox_press", button=1, values={"drops": 5})
    told = [_until_true(f"{side.name}: told of the press", lambda: _model_said(side, s, n)) for side, n in zip(t.sides, was)]
    t.eq("a press, as the model has it", *([x.replace(i, "the-ask") for x in those] for those, i in zip(told, ids)))
    for side, those, i in zip(t.sides, told, ids):
        x = those[-1]
        if x.count("<baude-inbox ") != 1 or f'ask="{i}" title="Oil the lamp?"' not in x or '<pressed index="1">Leave it</pressed>' not in x or "It's dry." in x:
            t.bad.append(f"{side.name}: the press is told as {x[-600:]!r}")
    # (a task's ask, its Bot told what's written under it)
    tasks._sdk(t)
    r, b = tasks._made(t), t.id("juniper")
    was = [len(_model_said(side, b)) for side in t.sides]
    n = r.run(script="import baudetask as task, time\ntask.inbox('It stopped at nine.', ['Yes'], title='Wind it?')\ntime.sleep(60)", name="Winds")
    asks = [_until_true(f"{c.side.name}: its ask", lambda: next((a["id"] for a in c.ask({"op": "inbox"})["asks"] if a.get("run") == r.made[n][k]), None)) for k, c in enumerate(t.conns)]
    heard = [[], []]
    for m, text in enumerate(("How far?", "And now?")):
        for c, i in zip(t.conns, asks):
            c.ask({"op": "inbox_say", "ask": i, "text": text, "id": f"11111111-2222-4333-8444-88888888880{m}"})
        for k, side in enumerate(t.sides):
            heard[k].append(_until_true(f"{side.name}: its Bot told {text!r}", lambda: next((x for x in _model_said(side, b, was[k]) if text in x), None)))
        time.sleep(3)
    r.ask("task_stop", n=n, but=["log", "log[]"])
    _of(t, "the whole ask, by what's written", *([[w in x for w in ("<baude-inbox ", 'title="Wind it?"', "<ask>", "It stopped at nine.")] for x in those] for those in heard), [[True] * 4, [True, True, False, False]])


def pictures_filed(t):
    "a note's captures go to the notes' own repository, on its feedback-shots branch, and its issue shows them from there"
    # (only the app's own code has a repository apart for its notes)
    code = re.search(r'PRIVATE_FEEDBACK: \(str, str\) = \("([^"]+)", "([^"]+)"\)', (rig.HERE.parent / "daemon/bots/fixes.blood").read_text())
    ghs = feedback._with_gh(t)
    for side in t.sides:
        subprocess.run(["git", "-C", str(side.root / "notes"), "remote", "set-url", "origin", f"https://github.com/{code[1]}.git"], check=True)
    t.ask("feedback", note=feedback.NOTE, text="# The hands are slow", captures=[{"png": feedback.PIXEL, "width": 40, "height": 30, "regions": [[1, 2, 10, 10]]}])
    feedback._calls(t, ghs)
    said = [[json.dumps([c["args"], c["said"]]) for c in g.calls()] for g in ghs]
    _of(t, "put on the branch", *(any("PUT" in x and f"repos/{code[2]}/contents/" in x and "feedback-shots" in x for x in those) for those in said), True)
    _of(t, "shown in its issue", *(any("create" in x and f"{code[2]}/blob/feedback-shots/" in x for x in those) for those in said), True)


def slower_when_away(t):
    "the machine's looked at every 5 s, and every 30 s once nothing's been told and no chat's been in front for five minutes"
    began = time.time()
    time.sleep(395)
    rows = [[m["at"] for m in c.ask({"op": "telemetry_read", "what": ["metrics"], "from": began - 5}).get("metrics", [])] for c in t.conns]
    many = lambda ats, a, b: sum(began + a <= x < began + b for x in ats)
    print("   looks in the first minute and the last:", [(many(x, 5, 65), many(x, 335, 395)) for x in rows])
    _of(t, "looks in a minute with somebody there", *(9 <= many(x, 5, 65) <= 14 for x in rows), True)
    _of(t, "and with nobody", *(1 <= many(x, 335, 395) <= 3 for x in rows), True)


def newest_desktop_claude(t):
    "with the claude it's told of gone and none on PATH, the newest build of Claude's desktop app is used, by its version and not its date (a Mac's alone: elsewhere there's none, and it says so)"
    s = t.id("clock")
    for side in t.sides:
        side.end()
        fake = side.root / "bin/claude"
        for n, v in enumerate(("2.1.9", "2.1.100", "2.1.20", "not-one")):
            at = side.root / f"home/Library/Application Support/Claude/claude-code/{v}/b1/claude.app/Contents/MacOS/claude"
            at.parent.mkdir(parents=True)
            at.write_text(f"#!/bin/sh\n# options: --chrome --fast-mode\necho {v} >> '{side.root}/which'\nexec '{side.root}/claude-of-the-rig' \"$@\"\n")
            at.chmod(0o755)
            os.utime(at, (1_790_000_000 + (n == 2) * 9000,) * 2)
        fake.rename(side.root / "claude-of-the-rig")
        side.env |= {"BAUDE_CLAUDE": "/nowhere/claude", "PATH": f"{side.root}/bin:/usr/bin:/bin"}
        side.start()
    t.conns = [side.first for side in t.sides]
    t.ask("attach", session=s, live=True, but=NOT_YET)
    _say(t, s, "Hello")
    if rig.MAC:
        for c in t.conns:
            _turn(c, s)
    else:
        [c.told(4) for c in t.conns]
    ran = [sorted(set((side.root / "which").read_text().split())) if (side.root / "which").exists() else [] for side in t.sides]
    _of(t, "which one ran", *ran, ["2.1.100"] if rig.MAC else [])


def disk_full(t):
    "with its disk full a host goes on: what's changed is there in memory, the file before it stays whole, that's said once, and it's kept once there's room"
    real, size = rig.boxed, 6 << 20
    s = t.id("clock")

    def on_a_small_disk(root, args, *more):
        data = next(x.data for x in t.sides if x.root == root)
        # (its own folder copied onto a disk of 6 MB as it starts)
        return real(root, ["/usr/bin/unshare", "-Urm", "/bin/sh", "-c", f"mkdir -p {root}/small && mount -t tmpfs -o size={size} none {root}/small && cp -a '{data}/.' {root}/small/ && exec \"$0\" \"$@\"", *map(str, args), "--state", f"{root}/small", "--socket", f"{root}/run/host.sock"], *more)
    if rig.MAC:
        t.bad.append("run it on Linux: it needs a small disk of its own")
        return
    rig.boxed = on_a_small_disk
    try:
        t.conns = [_again(side) for side in t.sides]
    finally:
        rig.boxed = real
    pid = lambda c: struct.unpack("3i", c.s.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))[0]
    disks = [f"/proc/{pid(c)}/root{side.root}/small" for c, side in zip(t.conns, t.sides)]
    title = lambda disk: json.loads(open(f"{disk}/sessions/{s}.json").read()).get("title")
    kept = lambda disk: bool(json.loads(open(f"{disk}/sessions/{s}.json").read()).get("archived"))
    t.ask("archive", session=s)
    time.sleep(1)
    _of(t, "kept with room", *map(kept, disks), True)
    for d in disks:
        with open(f"{d}/filler", "wb", buffering=0) as f:
            try:
                while f.write(b"x" * 4096):
                    pass
            except OSError:
                pass
    t.ask("unarchive", session=s)
    t.ask("attach", session=s, live=True, but=UNREAD)
    t.ask("input", session=s, msg={"type": "user", "message": {"role": "user", "content": "Hello"}})
    t.eq("a turn", *(_kinds(_turn(c, s)) for c in t.conns))
    t.ask("queue", session=s, add=[_queued(1, "SILENT 3")])
    t.ask("draft_save", session=s, text="half a word", epoch=9)
    t.ask("archive", session=t.id("bulbs"))
    got = [c.ask({"op": "start", "cwd": str(side.root / "home"), "prompt": "Hello"}) for c, side in zip(t.conns, t.sides)]
    _of(t, "a new chat: refused", *(g.get("error") for g in got), None)
    time.sleep(1)
    _of(t, "in memory", *(bool((_listed(c, s) or {}).get("archived")) for c in t.new().conns), False)
    _of(t, "on the disk still", *map(kept, disks), True)
    logs = [(side.root / "host.log").read_text() for side in t.sides]
    _of(t, "said of that file", *(len([l for l in x.splitlines() if "disk full" in l and f"sessions/{s}.json" in l]) for x in logs), 1)
    for d in disks:
        os.unlink(f"{d}/filler")
    t.ask("draft_save", session=s, text="a whole word", epoch=9)
    time.sleep(1)
    _of(t, "kept once there's room", *map(kept, disks), False)


def promoted_under(t):
    "a Bot's chat made a Bot: nested under it still, a name and a memory of its own and its Bot's told to it too, and no longer put away when it's done"
    word, bot = "The kettle is in the east tower", t.id("juniper")
    home = lambda side: str(side.root / "home")
    t.conns = [_again(side, lambda data: (data / "bots/Juniper/docs/Home.md").write_text(f"{word}\n")) for side in t.sides]
    ids = _began(t, "a chat of the Bot's", cwd=home, prompt="Hello", attach=True, spawned_by=bot, title="Winds")
    for c, i in zip(t.conns, ids):
        _turn(c, i)
    got = [c.ask({"op": "bot", "session": i, "bot": {"name": "Winder"}}) for c, i in zip(t.conns, ids)]
    t.eq("made a Bot", *got, but=[*UNREAD, "session.seen"])
    own = "Wind it at nine"
    said = [c.ask({"op": "memory", "session": i, "text": own}) for c, i in zip(t.conns, ids)]
    _of(t, "its memory written", *(g.get("error") for g in said), None)
    now = time.time()

    def late(data):
        side = next(x for x in t.sides if x.data == data)
        p = data / f"sessions/{ids[t.sides.index(side)]}.json"
        m = json.loads(p.read_text())
        clocks.append(m.get("bot_child_archive_at"))
        p.write_text(json.dumps(m))
    clocks = []
    t.conns = [_again(side, late) for side in t.sides]
    _of(t, "a time to be put away", *clocks, None)
    rows = [_listed(c, i) for c, i in zip(t.new().conns, ids)]
    _of(t, "under its Bot, by its own name", *([r.get("spawned_by"), (r.get("bot") or {}).get("name"), bool(r.get("archived"))] for r in rows), [bot, "Winder", False])
    for c, i in zip(t.conns, ids):
        c.ask({"op": "attach", "session": i, "live": True})
        c.ask({"op": "input", "session": i, "msg": {"type": "user", "message": {"role": "user", "content": "Hello again"}}})
        _turn(c, i)
    argv = [json.dumps(tools._started(side)["argv"]) for side in t.sides]
    _of(t, "told its own memory and its Bot's", *([own in a, word in a] for a in argv), [True, True])
