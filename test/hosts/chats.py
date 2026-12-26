"""A chat: opened, written to, what its agent says told as it comes, its turn's end, and what's kept of it."""
import base64, json, os, pathlib, re, shutil, socket, struct, subprocess, sys, time

import host, rig

# Of a chat as it's listed, what parts that aren't here yet give.
NOT_YET = ["session." + f for f in ("autofix", "task_runs", "task_asks", "task_run", "on_phone", "copies", "models")]
# Of a listing, what a look at its transcript that hasn't come yet gives, and where its copy of the folder is.
UNREAD = [*NOT_YET, "session.size", "session.prompts", "session.transcript"]
MESSAGE = "11111111-2222-4333-8444-555555555555"


def _turn(c, session, seconds=20):
    """All a connection's told till a turn's end, and the moment after it."""
    out = []
    for _ in range(int(seconds / 0.5)):
        out += c.told(0.5)
        if any(m.get("op") == "turn_ended" or m.get("msg", {}).get("type") == "result" for m in out):
            return out + c.told(1)
    raise ValueError(f"{c.side.name}: no turn's end in {seconds} s, but {[m.get('msg', {}).get('type') or m['op'] for m in out]}: {(c.side.root / 'host.log').read_text()[-1500:]}")


def _kinds(told):
    """What came, in its order, the agent's words as one."""
    out = []
    for m in told:
        if m["op"] in ("sessions", "ping"):
            continue
        msg = m.get("msg", {})
        k = "/".join(x for x in (m["op"], msg.get("type"), msg.get("subtype"), msg.get("event", {}).get("type")) if x)
        if not out or out[-1] != k:
            out.append(k)
    return out


def _held(side, session, uuid):
    """How often the chat's transcript, on the disk, has a message."""
    lines = [json.loads(l) for p in side.root.rglob(f"{session}.jsonl") if "projects" in p.parts for l in p.read_text().splitlines()]
    return sum(r.get("type") == "user" and r.get("uuid") == uuid for r in lines), len([r for r in lines if r.get("type") == "user"])


def _page(t, **more):
    """A page of a transcript, read: each copy's folder is in it."""
    got = [c.ask({"op": "transcript", **more}) for c in t.conns]
    for side, g in zip(t.sides, got):
        g["data"] = _plain(side, base64.b64decode(g.get("data", "")).decode())
    t.eq("transcript", *got)


def _plain(side, text):
    return text.replace(re.sub(r"[^A-Za-z0-9]", "-", str(side.root)), "ROOT").replace(str(side.root), "ROOT")


def opened(t):
    "a chat opened: what it is, its asks, its draft and queue"
    t.ask("attach", session=t.id("clock"), live=True, but=NOT_YET)
    _page(t, session=t.id("clock"))
    _page(t, session=t.id("clock"), offset=0, limit=5000)
    _page(t, session=t.id("clock"), offset=-1)
    t.ask("attach", session="99999999-2222-4333-8444-555555555555")


def written_to(t):
    "a message starts its agent: what it says is told as it comes, its turn ends, and the transcript has it once"
    s = t.id("clock")
    other = t.new()
    t.ask("attach", session=s, live=True, but=NOT_YET)
    other.ask("attach", session=s, live=True, but=NOT_YET)
    msg = {"type": "user", "uuid": MESSAGE, "message": {"role": "user", "content": "What time is it?"}, "parent_tool_use_id": None, "session_id": ""}
    t.ask("input", session=s, msg=msg)
    told = [_turn(c, s) for c in t.conns]
    t.eq("what came", *map(_kinds, told))
    seen = [_turn(c, s) for c in other.conns]
    t.eq("what came to the other window", *map(_kinds, seen))
    for what, all_ in (("the message, told to the other window", seen), ("the turn's result", told)):
        kind = "_said" if all_ is seen else "result"
        t.eq(what, *([m for m in x if m.get("msg", {}).get("type") == kind] for x in all_), but=["[].msg.duration_ms", "[].msg.duration_api_ms"])
    # (sent again, as a head does that never heard it was taken: taken once)
    t.ask("input", session=s, msg=msg)
    t.eq("said again", *([m for m in c.told(1.5) if m["op"] not in ("sessions",)] for c in t.conns))
    held = [_held(side, s, MESSAGE) for side in t.sides]
    t.eq("times the transcript has it, of so many messages", *held)
    if held[1][0] != 1:
        t.bad.append(f"ours has the message {held[1][0]} times in its transcript")
    # (its transcript's folder is named for the copy's own)
    t.files(f"sessions/{s}.json", but=[f"sessions/{s}.json.path"])
    t.eq("its transcript's path", *(_plain(x, json.loads((x.data / f"sessions/{s}.json").read_text())["path"]) for x in t.sides))
    t.files(f"senders/{s}.json")


def stopped(t):
    "a chat stopped at its turn, and written to again"
    s = t.id("clock")
    t.ask("attach", session=s, live=True, but=NOT_YET)
    t.ask("input", session=s, msg={"type": "user", "uuid": MESSAGE, "message": {"role": "user", "content": "SILENT 60"}})
    for c in t.conns:
        c.told(3)
    t.ask("stop", session=s)
    ends = [[m for m in c.told(4) if m["op"] == "exited"] for c in t.conns]
    t.eq("told of its end", *ends, but=["[].code"])
    # (its stdin's closed and it's told to end at once, by both hosts: it leaves of itself (0) or by the signal, whichever it sees first)
    for side, end in zip(t.sides, ends):
        if [m.get("code") for m in end] not in ([0], [-15]):
            raise ValueError(f"{side.name}: ended with {end}")
    t.ask("input", session=s, msg={"type": "user", "message": {"role": "user", "content": "And now?"}})
    for c in t.conns:
        _turn(c, s)


def _until(c, there, seconds=20, what="it"):
    """All a connection's told till `there` says so of one of them."""
    out = []
    for _ in range(int(seconds / 0.25)):
        out += c.told(0.25)
        if any(there(m) for m in out):
            return out
    raise ValueError(f"{c.side.name}: no sign of {what} in {seconds} s, but {_kinds(out)}: {(c.side.root / 'host.log').read_text()[-1500:]}")


def _asks(m):
    return m.get("msg", {}).get("type") == "control_request"


def _say(t, s, text, **more):
    return t.ask("input", session=s, msg={"type": "user", "message": {"role": "user", "content": text}, **more})


def _asked(t, s, text):
    """Something said that makes its agent ask: what each was asked, alike."""
    _say(t, s, text)
    told = [_until(c, _asks, what="an ask") for c in t.conns]
    t.eq(f"{text}: what came", *map(_kinds, told))
    asks = [next(m for m in x if _asks(m))["msg"] for x in told]
    t.eq(f"{text}: what's asked", *([{**a, "request_id": "", "request": {**a["request"], "tool_use_id": ""}} for a in asks]))
    return asks


def _answer(t, s, asks, response, name="answered"):
    got = [c.ask({"op": "input", "session": s, "msg": {"type": "control_response", "response": {"subtype": "success", "request_id": a["request_id"], "response": response}}})
           for c, a in zip(t.conns, asks)]
    t.eq(name, *got)
    return got


def _last(told):
    """Its last tool's outcome, and its words at the turn's end."""
    return [m["msg"].get("result") or m["msg"].get("message", {}).get("content") for m in told
            if m.get("msg", {}).get("type") == "result" or m.get("msg", {}).get("type") == "user" and "tool_result" in json.dumps(m)]


def _over(t, what):
    told = [_turn(c, None) for c in t.conns]
    t.eq(f"{what}: what came", *map(_kinds, told))
    t.eq(f"{what}: what came of it", *(re.sub(r"toolu_\w+", "toolu", json.dumps(_last(x))) for x in told))
    return told


def _again(side, change=None, env=None, kill=False, exe=None):
    """A host ended (or killed, as by a crash) and started again, a chat's file changed between."""
    if kill:
        # (the host itself, not what holds it in: whoever listens at its socket)
        # (a Mac says who by LOCAL_PEERPID of SOL_LOCAL)
        pid = side.first.s.getsockopt(0, 2) if sys.platform == "darwin" else struct.unpack("3i", side.first.s.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))[0]
        if str(side.exe) not in subprocess.run(["ps", "-o", "command=", "-p", str(pid)], capture_output=True, text=True).stdout:
            raise ValueError(f"{pid} isn't {side.name}'s host")
        os.kill(pid, 9)
        side.p.wait(10)
    else:
        side.end()
    if change:
        change(side.data)
    side.env |= env or {}
    side.exe = exe or side.exe
    side.start()
    return side.first


def allowed(t):
    "a permission asked: the listing says it waits, allowed once, and no more after"
    s = t.id("clock")
    t.ask("attach", session=s, live=True, but=NOT_YET)
    asks = _asked(t, s, "ASK")
    other = t.new()
    got = [c.ask({"op": "attach", "session": s}) for c in other.conns]
    t.eq("how it is, and its asks, to one who opens it now", *([x["session"]["state"], *(a["request"]["tool_name"] for a in x["asks"])] for x in got))
    _answer(t, s, asks, {"behavior": "allow"})
    _over(t, "allowed")
    _answer(t, s, asks, {"behavior": "allow"}, "allowed again")
    _answer(t, s, asks, {"behavior": "deny", "message": "No"}, "refused after")
    t.eq("said since", *([m for m in c.told(1) if m["op"] != "sessions"] for c in t.conns))


def refused(t):
    "a permission refused, with why; a plan sent back"
    s = t.id("clock")
    t.ask("attach", session=s, live=True, but=NOT_YET)
    _answer(t, s, _asked(t, s, "ASKEDIT"), {"behavior": "deny", "message": "Not that file"})
    _over(t, "refused")
    _answer(t, s, _asked(t, s, "PLAN"), {"behavior": "deny", "message": "Shorter"})
    _over(t, "a plan sent back")


def question(t):
    "a question, answered"
    s = t.id("clock")
    t.ask("attach", session=s, live=True, but=NOT_YET)
    asks = _asked(t, s, "QUESTION")
    given = asks[0]["request"]["input"]
    _answer(t, s, asks, {"behavior": "allow", "updatedInput": {**given, "answers": {given["questions"][0]["question"]: "Client only"}}})
    _over(t, "answered")


def always(t):
    "a tool always allowed isn't asked about"
    s = t.id("clock")
    t.ask("attach", session=s, live=True, but=NOT_YET)
    t.ask("always_allow", session=s, tools=["Write", "Bash", "Bash"])
    t.ask("always_allow", session=s, add=["Edit"])
    _say(t, s, "ASK")
    _over(t, "allowed unasked")
    t.ask("always_allow", session=s, tools=[])
    _answer(t, s, _asked(t, s, "ASK"), {"behavior": "deny"})
    _over(t, "asked about again")


def interrupted(t):
    "a turn stopped while it waits on a permission"
    s = t.id("clock")
    t.ask("attach", session=s, live=True, but=NOT_YET)
    _asked(t, s, "ASK")
    t.ask("input", session=s, msg={"type": "control_request", "request_id": "stop-1", "request": {"subtype": "interrupt"}})
    _over(t, "stopped")


def unanswered(t):
    "a permission nobody answers in the time its chat gives it"
    s = t.id("clock")

    def short(data):
        p = data / f"sessions/{s}.json"
        p.write_text(json.dumps({**json.loads(p.read_text()), "ask_timeout": 2, "ask_default": "deny"}))
    t.conns = [_again(side, short) for side in t.sides]
    t.ask("attach", session=s, live=True, answers=False, but=NOT_YET)
    _asked(t, s, "ASK")
    _over(t, "nobody answered")


def _given(side, s):
    p = side.data / f"given/{s}.json"
    return json.loads(p.read_text()) if p.exists() else {}


def _waiting(side, s):
    m = json.loads((side.data / f"sessions/{s}.json").read_text()) | _given(side, s)
    return [q["id"] for q in (m.get("queue") or {}).get("turns", [])], m


def cannot_start(t):
    "ours: an agent that can't start, or ends before it's read anything, keeps what was said to it"
    s, ours = t.id("clock"), t.sides[1]
    for name, text in (("no-interpreter", "#!/nowhere/python3\n"), ("ends", "#!/bin/sh\nexit 3\n")):
        exe = ours.root / f"bin/{name}"
        exe.write_text(text)
        exe.chmod(0o755)
        c = _again(ours, env={"BAUDE_CLAUDE": str(exe)})
        c.ask({"op": "attach", "session": s, "live": True})
        uuid = f"{'1' if name == 'ends' else '2'}{MESSAGE[1:]}"
        c.ask({"op": "input", "session": s, "msg": {"type": "user", "uuid": uuid, "message": {"role": "user", "content": f"Kept: {name}"}}})
        told = c.told(4)
        turns, m = _waiting(ours, s)
        if uuid not in turns or uuid in m.get("taken", []) or m.get("given") or m.get("turning"):
            t.bad.append(f"{name}: queue {turns}, taken {m.get('taken')}, given {m.get('given')}, turning {m.get('turning')}")
        if not any(x["op"] == "queue_changed" and uuid in json.dumps(x) for x in told):
            t.bad.append(f"{name}: nobody was told it's back in the queue: {_kinds(told)}")
        if c.ask({"op": "attach", "session": s})["session"]["state"] != "stopped":
            t.bad.append(f"{name}: it isn't listed as stopped")
    if len(_waiting(ours, s)[0]) != 2:
        t.bad.append(f"both should wait: {_waiting(ours, s)[0]}")


def died(t):
    "ours: the host dies in the middle of a turn; started again, the turn's cut off and nothing's lost"
    s, ours = t.id("clock"), t.sides[1]
    c = t.conns[1]
    c.ask({"op": "attach", "session": s, "live": True})
    c.ask({"op": "input", "session": s, "msg": {"type": "user", "uuid": MESSAGE, "message": {"role": "user", "content": "STEPS 30 0.5"}}})
    _until(c, lambda m: m.get("msg", {}).get("type") == "assistant", what="its first words")
    second = "2" + MESSAGE[1:]
    # (one sent as the host dies, never read: its agent's stopped so it can't be)
    c = _again(ours, kill=True)
    got = c.ask({"op": "attach", "session": s, "live": True})["session"]
    if not got.get("cut"):
        t.bad.append(f"the turn isn't shown as cut off: {got}")
    c.told(6)
    turns, m = _waiting(ours, s)
    if _held(ours, s, MESSAGE)[0] != 1 or turns or m.get("given") or m.get("turning"):
        t.bad.append(f"in the transcript {_held(ours, s, MESSAGE)}, queue {turns}, given {m.get('given')}, turning {m.get('turning')}")
    # one that was taken but never got to its agent
    exe = ours.root / "bin/deaf"
    exe.write_text("#!/bin/sh\nsleep 8\n")
    exe.chmod(0o755)
    kept = ours.env["BAUDE_CLAUDE"]
    c = _again(ours, env={"BAUDE_CLAUDE": str(exe)})
    c.ask({"op": "input", "session": s, "msg": {"type": "user", "uuid": second, "message": {"role": "user", "content": "Never read"}}})
    c = _again(ours, env={"BAUDE_CLAUDE": kept}, kill=True)
    c.ask({"op": "attach", "session": s, "live": True})
    c.told(6)
    turns, m = _waiting(ours, s)
    if turns != [second] or second in m.get("taken", []) or not m.get("cut"):
        t.bad.append(f"never read: queue {turns}, taken {m.get('taken')}, cut {m.get('cut')}")
    # and it goes on
    c.ask({"op": "input", "session": s, "msg": {"type": "user", "message": {"role": "user", "content": "And now?"}}})
    _turn(c, s)
    c.told(2)
    turns, m = _waiting(ours, s)
    if m.get("cut") or turns != [second]:
        t.bad.append(f"after another turn: cut {m.get('cut')}, queue {turns}")
    # (nor as the host starts: it's the person's to send)
    c = _again(ours)
    c.told(4)
    if _waiting(ours, s)[0] != [second] or _held(ours, s, second)[0]:
        t.bad.append(f"sent by itself as the host started: queue {_waiting(ours, s)[0]}")


def _turns(told, n):
    """Whether `n` turns have ended."""
    # (its result: turn_ended is for those who asked for the list)
    return sum(m.get("msg", {}).get("type") == "result" for m in told) >= n


def _ended(c, n, seconds=40):
    out = []
    for _ in range(int(seconds / 0.5)):
        out += c.told(0.5)
        if _turns(out, n):
            return out + c.told(1)
    raise ValueError(f"{c.side.name}: not {n} turns' ends in {seconds} s, but {_kinds(out)}: {(c.side.root / 'host.log').read_text()[-1500:]}")


def _queued(n, text, **more):
    return {"id": f"{n:08d}-2222-4333-8444-555555555555", "text": text, "content": text, **more}


def _of(told, *kinds):
    return [m for m in told if m["op"] in kinds or m.get("msg", {}).get("type") in kinds]


def queued(t):
    "a queue: kept while a turn goes on, changed, sent joined as it ends"
    s = t.id("clock")
    t.ask("attach", session=s, live=True, but=NOT_YET)
    _say(t, s, "STEPS 6 0.4")
    t.ask("queue", session=s, add=[_queued(1, "First"), _queued(2, "Second"), _queued(3, "Third")])
    t.ask("queue", session=s, add=[_queued(1, "First")])
    t.ask("queue", session=s, drop=[_queued(2, "")["id"]])
    # (deleted: not there again for a head that never heard so)
    t.ask("queue", session=s, add=[_queued(2, "Second"), {**_queued(4, "Fourth"), "content": [{"type": "text", "text": "Fourth"}]}])
    t.files(f"sessions/{s}.json", but=[f"sessions/{s}.json.path"])
    told = [_ended(c, 2) for c in t.conns]
    t.eq("what's told of it", *(_of(x, "queue_changed", "_said", "result") for x in told), but=["[].msg.duration_ms", "[].msg.duration_api_ms"])
    # (each of them taken, though they went as one)
    t.ask("queue", session=s, add=[_queued(1, "First")])
    t.files(f"sessions/{s}.json", but=[f"sessions/{s}.json.path"])


def sent_now(t):
    "a queued message sent now: into the turn going on, or beginning one"
    s = t.id("clock")
    t.ask("attach", session=s, live=True, but=NOT_YET)
    _say(t, s, "STEPS 12 0.4")
    t.ask("queue", session=s, add=[_queued(1, "First"), _queued(2, "Second")])
    t.ask("queue", session=s, upto=_queued(1, "")["id"])
    told = [_ended(c, 2) for c in t.conns]
    t.eq("what's told of it", *(_of(x, "queue_changed", "_said") for x in told))
    if len(_of(told[0], "queue_changed", "_said")) != len(_of(told[1], "queue_changed", "_said")):
        t.bad += [f"{side.name}: {_kinds(x)}" for side, x in zip(t.sides, told)]
    t.ask("queue", session=s, add=[_queued(3, "Third")])
    told = [_ended(c, 1) for c in t.conns]
    t.eq("one put in an idle chat's queue", *(_of(x, "queue_changed", "_said") for x in told))
    big = "x" * 8_000_001
    t.ask("queue", session=s, add=[_queued(5, big)])


def left(t):
    "a queue a restart left is sent as the host starts"
    s = t.id("clock")
    for n, side in enumerate(t.sides):
        def leave(data):
            p = data / f"sessions/{s}.json"
            turn = {**_queued(1, "Left"), "at": 1}
            p.write_text(json.dumps({**json.loads(p.read_text()), "queue": {"turns": [turn], "upto": None, "rev": 3}}))
        t.conns[n] = _again(side, leave)
    # (how far its agent is with what was left is a matter of when it's asked)
    t.ask("attach", session=s, live=True, but=[*NOT_YET, "session.state", "session.size", "session.prompts"])
    for c in t.conns:
        _ended(c, 1)
    held = [_held(side, s, _queued(1, "")["id"])[0] for side in t.sides]
    t.eq("times the transcript has it", *held)
    if held[1] != 1:
        t.bad.append(f"ours has it {held[1]} times")


def just_started(t):
    "attached as soon as the host is up again, chats have their own length and the name they were given"
    ids = [t.id("clock"), *[i for k, i in sorted(sys.modules["host"].IDS.items()) if k.startswith("rest-")][:12]]
    for n, s in enumerate(ids):
        t.ask("rename", session=s, title=f"Named {n}")
    for n, side in enumerate(t.sides):
        t.conns[n] = _again(side)
    # (the Rust host answers with an older name and no length till it has read them all)
    for n, s in enumerate(ids):
        x = t.conns[1].ask({"op": "attach", "session": s})["session"]
        if not x["size"] or x["title"] != f"Named {n}":
            t.bad.append(f"{n}: {x['size']} long, named {x['title']!r}")


def seen(t):
    "read to the end, and a message held that isn't there"
    s = t.id("clock")
    t.ask("seen", session=s, upto=0)
    t.ask("seen", session=s, upto=10 ** 9)
    t.ask("held", session=s, id="nothing", send=True)
    t.files(f"sessions/{s}.json")


def crashing(t):
    "ours: an agent that ends whatever it's told isn't started again and again"
    s, ours = t.id("clock"), t.sides[1]
    exe = ours.root / "bin/ends"
    exe.write_text(f"#!/bin/sh\necho x >> '{ours.root}/starts'\nexit 3\n")
    exe.chmod(0o755)
    c = _again(ours, env={"BAUDE_CLAUDE": str(exe)})
    c.ask({"op": "attach", "session": s, "live": True})
    c.ask({"op": "queue", "session": s, "add": [_queued(1, "First"), _queued(2, "Second")]})
    c.told(2)
    c.ask({"op": "queue", "session": s, "add": [_queued(3, "Third")]})
    c.told(6)
    turns, m = _waiting(ours, s)
    starts = len((ours.root / "starts").read_text().split()) if (ours.root / "starts").exists() else 0
    if turns != [_queued(n, "")["id"] for n in (1, 2, 3)] or starts > 2:
        t.bad.append(f"started {starts} times, queue {turns}, given {m.get('given')}")


def _control(t, s, subtype, **more):
    """A control request said to both, and what's answered to it."""
    rid = f"ask-{subtype}"
    t.ask("input", session=s, msg={"type": "control_request", "request_id": rid, "request": {"subtype": subtype, **more}})
    got = [_until(c, lambda m: m.get("msg", {}).get("type") == "control_response", what=f"an answer to {subtype}") for c in t.conns]
    t.eq(f"{subtype} {more}: answered", *([m["msg"] for m in x if m.get("msg", {}).get("type") == "control_response"] for x in got))


def settings(t):
    "a chat's model, effort, speed and mode changed: with no agent, then with one"
    s = t.id("clock")
    t.ask("attach", session=s, live=True, but=NOT_YET)
    for running in (False, True):
        if running:
            _say(t, s, "Hello")
            for c in t.conns:
                _turn(c, s)
        _control(t, s, "set_model", model="sonnet" if running else "opus")
        _control(t, s, "set_effort", effort="high" if running else "low")
        _control(t, s, "apply_flag_settings", settings={"effortLevel": None, "fastMode": running})
        _control(t, s, "set_permission_mode", mode="acceptEdits" if running else "plan")
        _control(t, s, "get_settings")
        t.files(f"sessions/{s}.json", but=[f"sessions/{s}.json.path"])
    # a Bypass for its next start, and another program's model
    _control(t, s, "set_permission_mode", mode="bypassPermissions", save_for_next_launch=True)
    t.files(f"sessions/{s}.json", but=[f"sessions/{s}.json.path"])
    t.ask("stop", session=s)
    for c in t.conns:
        c.told(3)
    _say(t, s, "ASK")
    for c in t.conns:
        _turn(c, s)
    t.files(f"sessions/{s}.json", but=[f"sessions/{s}.json.path"])
    _control(t, s, "set_model", model="codex/default")


def through(t):
    "a permission waited on is let through by Bypass"
    s = t.id("clock")
    t.ask("attach", session=s, live=True, but=NOT_YET)
    _say(t, s, "Hello")
    for c in t.conns:
        _turn(c, s)
    _asked(t, s, "ASK")
    t.ask("input", session=s, msg={"type": "control_request", "request_id": "b", "request": {"subtype": "set_permission_mode", "mode": "bypassPermissions"}})
    told = [c.told(3) for c in t.conns]
    t.eq("what came", *map(_kinds, told))
    got = [c.ask({"op": "attach", "session": s}) for c in t.conns]
    t.eq("how it is then", *([x["session"]["state"], x["session"]["mode"], len(x["asks"])] for x in got))


def to_and_fro(t):
    "ours dies with a message unread; the Rust host takes the folder over, writes in the chat, and hands it back: nothing lost, nothing twice"
    s, ours = t.id("clock"), t.sides[1]
    exe = ours.root / "bin/deaf"
    exe.write_text("#!/bin/sh\nsleep 8\n")
    exe.chmod(0o755)
    claude, mine = ours.env["BAUDE_CLAUDE"], ours.exe
    c = _again(ours, env={"BAUDE_CLAUDE": str(exe)})
    c.ask({"op": "attach", "session": s})
    c.ask({"op": "input", "session": s, "msg": {"type": "user", "uuid": MESSAGE, "message": {"role": "user", "content": "Never read"}}})
    before = _given(ours, s)
    if [g["id"] for g in before.get("given", [])] != [MESSAGE] or not before.get("turning"):
        t.bad.append(f"not kept as given: {before.get('given')}, {before.get('turning')}")
    # the Rust host on the same folder
    c = _again(ours, env={"BAUDE_CLAUDE": claude}, kill=True, exe=t.sides[0].exe)
    got = c.ask({"op": "attach", "session": s, "live": True})
    if got.get("op") != "attached":
        t.bad.append(f"Rust can't open it: {got}")
    # (the person says it again in other words)
    again = "3" + MESSAGE[1:]
    c.ask({"op": "input", "session": s, "msg": {"type": "user", "uuid": again, "message": {"role": "user", "content": "As I was saying"}}})
    _turn(c, s)
    ours.end()
    after = _given(ours, s)
    if after.get("given") != before.get("given") or after.get("turning") != before.get("turning"):
        t.bad.append(f"Rust wrote them otherwise: {after.get('given')}, {after.get('turning')}")
    # (one left behind that did get into the transcript there)
    left = ours.data / f"given/{s}.json"
    left.write_text(json.dumps({**after, "given": [*after["given"], {**after["given"][0], "id": again, "sent": again, "text": "As I was saying", "content": "As I was saying"}]}))
    ours.exe = mine
    ours.start()
    c = ours.first
    got = c.ask({"op": "attach", "session": s, "live": True})["session"]
    if got.get("cut"):
        t.bad.append("cut off, though Rust ended a turn since")
    c.told(6)
    turns, m = _waiting(ours, s)
    if turns != [MESSAGE] or m.get("given") or m.get("turning") or _held(ours, s, MESSAGE)[0]:
        t.bad.append(f"back with ours: queue {turns}, given {m.get('given')}, turning {m.get('turning')}")
    c.ask({"op": "queue", "session": s, "upto": MESSAGE})
    _turn(c, s)
    if _held(ours, s, MESSAGE)[0] != 1:
        t.bad.append(f"sent then, the transcript has it {_held(ours, s, MESSAGE)[0]} times")


def blocking(t):
    "a chat with a command running is what a restart waits for"
    s = t.id("clock")
    t.ask("attach", session=s, live=True, but=NOT_YET)
    t.ask("restart_status")
    _say(t, s, "STEPS 2 6")
    for c in t.conns:
        _until(c, lambda m: m.get("msg", {}).get("type") == "assistant" and "tool_use" in json.dumps(m), what="its command")
    t.ask("restart_status")
    t.ask("stop", session=s)


def _file_but(s):
    """Of a chat's file, what only a look at its transcript gives."""
    return [f"sessions/{s}.json.{f}" for f in ("path",)]


def _each(t, name, what, but=()):
    """The same asked of each, with what differs by its folder: `what(side)` is the request."""
    got = [c.ask(what(side)) for c, side in zip(t.conns, t.sides)]
    t.eq(name, *got, but=but)
    return got


def _files_of(t, s, but=()):
    """The chat's file and its transcript's last line, on both."""
    t.files(f"sessions/{s}.json", but=[f"sessions/{s}.json.{f}" for f in ("path", "written", *but)])
    last = []
    for side in t.sides:
        there = [p for p in side.root.rglob(f"{s}.jsonl") if "projects" in p.parts]
        last.append(json.loads(there[0].read_text().splitlines()[-1]) if there else None)
    t.eq("the transcript's last line", *last)


def renamed(t):
    "a chat's new name: with no agent, with one running, and one it can't have"
    s = t.id("scratch")
    t.ask("rename", session=s, title="  Paint   the hands\n again ", but=UNREAD)
    t.ask("rename", session=s, title="  ")
    _files_of(t, s)
    s = t.id("clock")
    t.ask("attach", session=s, live=True, but=UNREAD)
    _say(t, s, "Hello")
    for c in t.conns:
        _turn(c, s)
    t.ask("rename", session=s, title="The clock, again", but=UNREAD)
    t.eq("told", *([m for m in c.told(1) if m["op"] != "sessions"] for c in t.conns))
    t.ask("stop", session=s)
    for c in t.conns:
        c.told(2)
    t.ask("attach", session=s, but=UNREAD)


def put_away(t):
    "a chat archived, with an agent and without, and brought back"
    for s in (t.id("scratch"), t.id("juniper-0")):
        t.ask("archive", session=s)
        t.ask("attach", session=s, but=UNREAD)
        t.ask("unarchive", session=s)
        t.ask("persist", session=s)
        t.ask("resume_cancel", session=s)
        t.files(f"sessions/{s}.json", but=_file_but(s))
    s = t.id("clock")
    t.ask("attach", session=s, live=True, but=UNREAD)
    _say(t, s, "SILENT 60")
    for c in t.conns:
        c.told(2)
    t.ask("archive", session=s)
    t.eq("told of its end", *([m for m in c.told(4) if m["op"] == "exited"] for c in t.conns))
    t.files(f"sessions/{s}.json", but=_file_but(s))


def moved(t):
    "a chat's folder: another, one that isn't there, and not at its turn"
    s = t.id("clock")
    for side in t.sides:
        (side.root / "home/elsewhere").mkdir()
    _each(t, "set_cwd", lambda x: {"op": "set_cwd", "session": s, "cwd": str(x.root / "home/elsewhere")})
    t.ask("set_cwd", session=s, cwd="/nowhere/at/all")
    t.ask("set_cwd", session=s)
    t.files(f"sessions/{s}.json", but=_file_but(s))
    s = t.id("scratch")
    t.ask("attach", session=s, live=True, but=UNREAD)
    _say(t, s, "SILENT 60")
    for c in t.conns:
        c.told(2)
    _each(t, "at a turn", lambda x: {"op": "set_cwd", "session": s, "cwd": str(x.root / "home/elsewhere")})


def nested(t):
    "a chat put under another, at the top again, and not under itself"
    a, b, deep = t.id("shelves"), t.id("shelves-1"), t.id("shelves-2")
    t.ask("nest", session=a, under=deep)
    t.ask("nest", session=a, under=a)
    t.ask("nest", session=a, under=MESSAGE)
    t.ask("nest", session=a, under=t.id("moss"))
    for s in (a, b, deep):
        t.files(f"sessions/{s}.json", but=_file_but(s))
    t.ask("nest", session=b, under="")
    for s in (a, b, deep):
        t.files(f"sessions/{s}.json", but=_file_but(s))
    t.ask("nest", session=t.id("moss"), under="")
    t.files(f"sessions/{t.id('moss')}.json", but=_file_but(t.id('moss')))
    t.files(f"sessions/{t.id('bulbs')}.json", but=_file_but(t.id('bulbs')))


def _trash(side):
    top = side.root / "data/Trash"
    return sorted(side.alike(str(p.relative_to(top))) for p in top.rglob("*") if p.is_file())


def deleted(t):
    "a chat deleted: its files are in the trash, it's nowhere else, and one at a turn is stopped first"
    other = t.new()
    for name in ("agents", "juniper", "clock"):
        s = t.id(name)
        other.ask("attach", session=s, live=True, but=UNREAD)
        if name == "clock":
            t.ask("attach", session=s, live=True, but=UNREAD)
            _say(t, s, "SILENT 60")
            for c in t.conns:
                c.told(2)
        t.ask("delete", session=s)
        t.eq("told", *([m for m in c.told(1.5) if m["op"] != "sessions"] for c in other.conns))
        t.ask("attach", session=s)
        t.eq("in the trash", *map(_trash, t.sides))
        for side in t.sides:
            left = [str(p.relative_to(side.root)) for p in side.root.rglob(f"*{s}*") if "Trash" not in p.parts]
            if left and side is t.sides[1]:
                t.bad.append(f"ours left {left}")


def boxed(t):
    "a box's draft: kept, told the other windows, emptied by its send, and one from before that not taken"
    s, other = t.id("clock"), t.new()
    other.ask("attach", session=s, but=UNREAD)
    t.ask("draft_save", session=s, text="What ti", epoch=0, head="a window")
    other.told()
    t.ask("draft_save", session=s, text="", epoch=0, sent=MESSAGE)
    t.ask("draft_save", session=s, text="", epoch=0, sent=MESSAGE)
    t.ask("draft_save", session=s, text="What time", epoch=0)
    t.ask("draft_save", session=s, text="x" * 200_001, epoch=1)
    other.told()
    t.files(f"sessions/{s}.json", but=_file_but(s))
    t.ask("attach", session=s, but=UNREAD)


def read_whole(t):
    "who wrote to a chat, how big it is, and its subagents' files"
    for name in ("clock", "juniper", "voices", "pictures", "agents", "tools", "empty"):
        t.ask("senders", session=t.id(name))
        t.ask("chat_size", session=t.id(name))
        s = t.id(name)
        got = [c.ask({"op": "subagents", "session": s}) for c in t.conns]
        for side, g in zip(t.sides, got):
            for f in g.get("files", []):
                f["data"] = _plain(side, base64.b64decode(f["data"]).decode())
        t.eq(f"{name}'s subagents", *got)
    s = t.id("agents")
    t.ask("subagents", session=s, metas=True)
    first = [c.ask({"op": "subagents", "session": s}) for c in t.conns]
    for more in ({}, {"limit": 4096}, {"metas": True}):
        got = [c.ask({"op": "subagents", "session": s, "have": {f["name"]: [f["size"], f["mtime"]] for f in g["files"][:3]}, **more}) for c, g in zip(t.conns, first)]
        for g in got:
            for f in g["files"]:
                f["data"] = len(f["data"])
        t.eq(f"with some of them had, {more}", *got)
    got = [c.ask({"op": "subagents", "session": s, "name": first[0]["files"][0]["name"], "limit": 4096}) for c in t.conns]
    for side, g in zip(t.sides, got):
        for f in g.get("files", []):
            f["data"] = _plain(side, base64.b64decode(f["data"]).decode(errors="replace"))[:3000]
    t.eq("one of them, cut", *got)
    t.ask("subagents", session=s, name="../../nothing")


def trusted(t):
    "a chat's folder trusted in Claude's config, and nothing else in it changed"
    s = t.id("clock")
    cwd = [c.ask({"op": "attach", "session": s})["session"]["cwd"] for c in t.conns]
    config = [pathlib.Path(side.env.get("CLAUDE_CONFIG_DIR") or side.env["HOME"]) / ".claude.json" for side in t.sides]
    for f in config:
        f.write_text(json.dumps({"numStartups": 3, "projects": {"/elsewhere": {"allowedTools": ["Read"]}}}))
    ask = lambda folder, conf: [c.ask({"op": "trust_folder", "session": s, "folder": folder(i), "config": conf(i)}) for i, c in enumerate(t.conns)]
    t.eq("another's folder", *ask(lambda i: "/elsewhere", lambda i: str(config[i])))
    t.eq("another file", *ask(lambda i: cwd[i], lambda i: "/etc/passwd"))
    t.eq("trusted", *ask(lambda i: cwd[i], lambda i: str(config[i])))
    t.eq("the config", *(json.loads(f.read_text()) for f in config))


def _began(t, name, but=(), **more):
    """A chat started, alike on both: each one's id."""
    got = _each(t, name, lambda side: {"op": "start", **{k: (v(side) if callable(v) else v) for k, v in more.items()}}, but=[*UNREAD, *but])
    return [g.get("session", {}).get("id") for g in got]


def _kept(t, ids, but=()):
    """Both chats' files, whatever their ids."""
    was = []
    for side, s in zip(t.sides, ids):
        p = side.data / f"sessions/{s}.json"
        was.append(json.loads(p.read_text()) if p.exists() else None)
    t.eq("its file", *was, but=but)
    return was


def begun(t):
    "a chat started: with a prompt, without one, again by the same key, and what it can't be started with"
    home = lambda side: str(side.root / "home")
    ids = _began(t, "a start", prompt="What time is it?", cwd=home, title="A new one", mode="plan", effort="low", attach=True, start_key=MESSAGE)
    told = [_turn(c, s) for c, s in zip(t.conns, ids)]
    t.eq("what came", *map(_kinds, told))
    _kept(t, ids, but=["path"])
    if _held(t.sides[1], ids[1], "")[1] != 1:
        t.bad.append("ours hasn't one message in its transcript")
    again = _began(t, "the same again", prompt="What time is it?", cwd=home, start_key=MESSAGE)
    if again != ids:
        t.bad.append(f"started twice: {ids}, {again}")
    _kept(t, _began(t, "with nothing said", cwd=home, group="Clocks", model="claude-opus-5-6", fast=True))
    _kept(t, _began(t, "a draft", cwd=home, draft=True))
    _kept(t, _began(t, "with its options", cwd=home, prompt=" ", system="Be brief.", add_dirs=["/tmp"], allowed_tools=["Read"], disallowed_tools=["Bash"], ask_default="allow", ask_timeout=5,
                    env={"LAMP": "lit"}, browser_profile="  My   own ", as_meta=True, mode="bypassPermissions"))
    _began(t, "no such folder", cwd="/nowhere/at/all")
    _began(t, "a word that's a flag", cwd=home, allowed_tools=["--all"])
    _began(t, "an account there isn't", cwd=home, account="nobody")
    _began(t, "a run there isn't", cwd=home, task_run={"run": MESSAGE, "token": "x"})
    _began(t, "too many tools of an app's", cwd=home, app_tools=list("abcde"))
    _began(t, "a tool named as the host's", cwd=home, app_tools=["mesh"])


def copied(t):
    "a chat forked, one started under another, and throwaways that go"
    home = lambda side: str(side.root / "home")
    s = t.id("voices")
    ids = _began(t, "a fork", fork_from=s, prompt="And then?", attach=True)
    for c, i in zip(t.conns, ids):
        _turn(c, i)
    _kept(t, ids, but=["path"])
    t.eq("its senders", *(json.loads(p.read_text()) if (p := side.data / f"senders/{i}.json").exists() else None for side, i in zip(t.sides, ids)))
    _began(t, "a fork elsewhere", fork_from=s, cwd="/")
    _began(t, "a fork of nothing", fork_from=MESSAGE)
    for name in ("clock", "juniper", "bulbs"):
        _kept(t, _began(t, f"one under {name}", spawned_by=t.id(name), cwd=home))
        _kept(t, _began(t, f"one under {name}, asking for more", spawned_by=t.id(name), cwd=home, mode="bypassPermissions"))
    _kept(t, _began(t, "one under a chat elsewhere", spawned_by=MESSAGE, cwd=home, bot_of={"id": t.id("fern"), "name": "Fern", "host": MESSAGE}))
    away = t.new()
    gone = [_began(away, "a throwaway", cwd=home, ephemeral=True, attach=True), _began(away, "one with a while to go", cwd=home, ephemeral=True, attach=True, grace=60)]
    for ids in gone:
        t.eq("there", *(c.ask({"op": "attach", "session": i}).get("op") for c, i in zip(away.conns, ids)))
        for c, i in zip(away.conns, ids):
            c.send({"op": "detach", "session": i})
    for c in t.conns:
        c.told(4)
    t.eq("after a while", *([c.ask({"op": "chat_size", "session": i})["op"] for i in (a, b)] for c, a, b in zip(t.conns, *zip(*gone))))


def taken_up(t):
    "a conversation of Claude Code's own taken up"
    lines = [{"type": "user", "uuid": MESSAGE, "message": {"role": "user", "content": "Is it on?"}, "timestamp": "2026-12-01T10:00:00.000Z"},
             {"type": "assistant", "uuid": MESSAGE[:-1] + "6", "message": {"id": "m1", "role": "assistant", "content": [{"type": "text", "text": "It is."}]}}]
    mine = "22222222-2222-4333-8444-555555555555"
    for side in t.sides:
        p = side.root / f"claude/projects/-elsewhere/{mine}.jsonl"
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text("".join(json.dumps({**l, "sessionId": mine, "cwd": str(side.root / "home")}) + "\n" for l in lines))
    home = lambda side: str(side.root / "home")
    _began(t, "taken up", adopt=mine, cwd=home, title="From a terminal")
    _began(t, "again", adopt=mine, cwd=home)
    _began(t, "one there isn't", adopt=MESSAGE, cwd=home)
    _began(t, "no id", adopt="../x", cwd=home)
    t.files(f"sessions/{mine}.json", but=_file_but(mine))
    t.ask("attach", session=mine, live=True, but=UNREAD)
    _say(t, mine, "Still?")
    for c in t.conns:
        _turn(c, mine)


def lasting(t):
    "a chat started and answered, still there and going on once its host is started again"
    home = lambda side: str(side.root / "home")
    ids = _began(t, "a start", prompt="What time is it?", cwd=home, title="The hall clock", group="Clocks", mode="plan", attach=True, start_key=MESSAGE)
    for c, s in zip(t.conns, ids):
        _turn(c, s)
    conns = [_again(side) for side in t.sides]
    t.eq("there after it", *(next((x for x in c.ask({"op": "subscribe"}).get("sessions", []) if x["id"] == s), None) for c, s in zip(conns, ids)), but=[f.removeprefix("session.") for f in UNREAD])
    t.eq("opened", *(c.ask({"op": "attach", "session": s, "live": True}) for c, s in zip(conns, ids)), but=UNREAD)
    t.eq("the same key", *(c.ask({"op": "start", "prompt": "What time is it?", "cwd": home(side), "start_key": MESSAGE}).get("session", {}).get("id") == s for c, s, side in zip(conns, ids, t.sides)))
    for c, s in zip(conns, ids):
        c.send({"op": "input", "session": s, "msg": {"type": "user", "message": {"role": "user", "content": "And now?"}}})
    t.eq("what came", *(_kinds(_turn(c, s)) for c, s in zip(conns, ids)))
    for side, s in zip(t.sides, ids):
        n = _held(side, s, "")[1]
        if n != 2:
            t.bad.append(f"{side.name}: {n} messages in its transcript, not 2")


def _hosted(c):
    """What a host says of itself as it's subscribed to."""
    got = c.ask({"op": "subscribe"})
    return got.get("host") if isinstance(got.get("host"), dict) else got.get("info") or got


def models(t):
    "the models for the pickers: asked of Claude with no chat, kept, and as a chat's agent is started"
    conns = t.new().conns
    for c in conns:
        c.ask({"op": "subscribe"})
    for c in conns:
        c.told(9)
    t.eq("listed", *({k: _hosted(c).get(k) for k in ("models", "init")} for c in conns))
    t.eq("kept", *({k: json.loads((side.data / "server.json").read_text()).get(k) for k in ("claude_models", "claude_profile", "init")} for side in t.sides))
    s = t.id("clock")
    t.ask("attach", session=s, live=True, but=UNREAD)
    for c in t.conns:
        c.send({"op": "input", "session": s, "msg": {"type": "control_request", "request_id": "first", "request": {"subtype": "initialize"}}})
    got = [_until(c, lambda m: m.get("msg", {}).get("type") == "control_response", what="its initialize's answer") for c in t.conns]
    t.eq("a chat's", *([m["msg"] for m in x if m.get("msg", {}).get("type") == "control_response"] for x in got))


def found(t):
    "Claude Code's own chats here: a terminal's and Claude Desktop's, listed, read as they are, and taken up when written to"
    ids = [f"22222222-2222-4333-8444-{n:012}" for n in range(1, 8)]
    mine, top, copy, away, gone, under, later = ids
    said = lambda text, at, **more: {"type": "user", "uuid": MESSAGE, "message": {"role": "user", "content": text}, "timestamp": at, **more}
    host.KNOWN.update(ids)
    for side in t.sides:
        # (there before the host is: Desktop's own list is read as it starts, then only every 30 s)
        side.end()
        home, folder = str(side.root / "home"), side.root / "claude/projects/-elsewhere"
        folder.mkdir(parents=True, exist_ok=True)
        for id, entry, text in ((mine, "cli", "<system-reminder>x</system-reminder>\nIs it  **on**?"), (top, "claude-desktop", "The top one"), (copy, "claude-desktop", "Before it"),
                                (away, "claude-desktop", "Put away"), (gone, "claude-desktop", "Deleted there"), (under, "claude-desktop", "Under it")):
            lines = [said(text, "2026-12-01T10:00:00.000Z", cwd=home, entrypoint=entry, sessionId=id),
                     {"type": "assistant", "uuid": MESSAGE[:-1] + "6", "message": {"id": "m1", "role": "assistant", "content": [{"type": "text", "text": "It is."}]}, "timestamp": "2026-12-01T10:00:05.000Z"}]
            p = folder / f"{id}.jsonl"
            p.write_text("".join(json.dumps(l) + "\n" for l in lines))
            os.utime(p, (1_796_000_000, 1_796_000_000))
        (folder / f"agent-{mine[:8]}.jsonl").write_text("{}\n")
        desk = side.root / "config/Claude/claude-code-sessions/someone/somewhere"
        desk.mkdir(parents=True, exist_ok=True)
        one = lambda n, **f: (desk / f"local_{n}.json").write_text(json.dumps({"sessionId": f"local_{n}", "cwd": home, **f}))
        one("a", cliSessionId=top, title="Top", lastActivityAt=1_796_000_005_000, createdAt=1_795_000_000_000, priorCliSessionIds=[copy])
        one("b", cliSessionId=under, worktreeName="brave-fox", spawnedFrom={"sideSession": True, "sessionId": "local_a"})
        one("c", cliSessionId=away, title="Old")
        (desk / "archived-sessions.idx").write_text(json.dumps({"archived": ["local_c"]}))
        side.start()
    t.conns = [side.first for side in t.sides]
    conns = t.new().conns
    for c in conns:
        c.ask({"op": "subscribe"})
    for c in conns:
        c.told(9)
    listed = lambda c: {x["id"]: x for x in c.ask({"op": "subscribe"})["sessions"] if x["id"] in ids}
    got = [listed(c) for c in conns]
    t.eq("listed", *got, but=[f"{i}.seen" for i in ids])
    if set(got[1]) != {mine, top, under}:
        t.bad.append(f"ours lists {sorted(got[1])}")
    for s in (mine, top):
        t.ask("attach", session=s, but=["session.seen"])
        t.ask("chat_size", session=s)
        t.ask("subagents", session=s)
        _page(t, session=s)
    t.eq("nothing taken up", *([p.name for p in (side.data / "sessions").glob("22222222*")] for side in t.sides))
    for s in (mine, top):
        _say(t, s, "Still?")
        # (one that was only listed has nobody watching it: opened again once it's the host's, as an app does)
        t.ask("attach", session=s, live=True, but=[*UNREAD, "session.seen", "session.state", "session.context"])
        for c in t.conns:
            _turn(c, s)
        t.files(f"sessions/{s}.json", but=[*_file_but(s), f"sessions/{s}.json.written"])
    for c in conns:
        c.told(6)
    t.eq("listed after", *({i: {k: x.get(k) for k in ("title", "group", "desktop", "taken_up", "copies", "fork_from", "state")} for i, x in listed(c).items()} for c in conns))
    t.ask("delete", session=top)
    t.eq("in the trash", *map(_trash, t.sides))




def looked_for(t):
    "what's said in the chats, searched: as it's typed, by its letters, by a pattern, and again once more is said"
    ask = lambda c, **q: c.ask({"op": "search_chats", **q})
    for q in ({"query": "clock"}, {"query": "clock", "fuzzy": True}, {"query": "clk", "fuzzy": True}, {"query": "the clock", "fuzzy": True, "limit": 3},
              {"query": "cl.ck|time", "regex": True}, {"query": "(", "regex": False}, {"query": "a.b"}, {"query": ""}, {"query": "", "fuzzy": True}, {"query": "e", "limit": 500},
              {"query": "clock", "bots": True}, {"query": "e", "since": 1_790_000_000}, {"query": "'the !clock", "fuzzy": True}, {"query": "nothing has this in it"}):
        t.eq(f"{q}", *(ask(c, **q) for c in t.conns))
    s = t.id("clock")
    t.ask("attach", session=s, live=True, but=UNREAD)
    _say(t, s, "Is the sundial right?")
    for c in t.conns:
        _turn(c, s)
    t.eq("what's just been said", *(ask(c, query="sundial", fuzzy=True) for c in t.conns), but=["hits[].at", "hits[].offset"])


def waiting(t):
    "what a chat waits on: kept, replaced by the same one, and let go of"
    s, other = t.id("clock"), t.id("voices")
    on = {"session": other, "host": None, "kind": "chat", "text": "Is it on?", "offset": 12, "until": 4_000_000_000, "title": "The voices", "key": "one"}
    kept = lambda what: t.eq(what, *(json.loads((side.data / f"sessions/{s}.json").read_text()).get("waits_on") for side in t.sides))
    for bad in ({}, {"on": {}}, {"on": {**on, "host": "../x"}}, {"on": {**on, "session": "x"}}):
        t.ask("waits_on", session=s, **bad)
    t.ask("waits_on", session=s, on=on)
    kept("one")
    t.ask("waits_on", session=s, on={**on, "offset": 13, "skip": 1, "title": "x" * 300})
    t.ask("waits_on", session=s, on={**on, "key": "two", "kind": "subagent"})
    kept("the same again, and another")
    t.ask("waits_on", session=s, on=on, done=True)
    kept("one done")


def _file(side, s):
    return json.loads((side.data / f"sessions/{s}.json").read_text())


def answer_held(t):
    "a wait on another chat, cut short by the host's stop: the answer held for it as the host's back, sent when it's told to"
    s, other = t.id("clock"), t.id("scratch")
    t.ask("attach", session=other, live=True, but=UNREAD)
    _say(t, other, "Buy milk")
    for c in t.conns:
        _turn(c, other)
    on = {"session": other, "host": None, "kind": "chat", "text": "Buy milk", "offset": 0, "until": time.time() + 60, "title": "The hands"}
    def cut_short(data):
        p = data / f"sessions/{s}.json"
        p.write_text(json.dumps({**json.loads(p.read_text()), "waits_on": [on]}))
    t.conns = [_again(side, cut_short) for side in t.sides]
    held = [rig.wait(lambda: _file(side, s).get("held"), f"{side.name}'s held answer", 20) for side in t.sides]
    t.eq("held", *held, but=["[].id"])
    t.eq("no longer waited on", *(_file(side, s).get("waits_on") for side in t.sides))
    t.eq("listed", *(c.ask({"op": "attach", "session": s, "live": True})["session"]["held"] for c in t.conns), but=["[].id"])
    t.eq("sent", *(c.ask({"op": "held", "session": s, "id": h[0]["id"], "send": True}) for c, h in zip(t.conns, held)))
    for c in t.conns:
        _turn(c, s)
    t.eq("held after", *(_file(side, s).get("held") for side in t.sides))
    t.eq("what its agent's told", *(_told_last(side, s) for side in t.sides))


def _told_last(side, s):
    """The last message in a chat's transcript that a person or another chat wrote."""
    rows = [json.loads(l) for p in side.root.rglob(f"{s}.jsonl") if "projects" in p.parts for l in p.read_text().splitlines()]
    texts = [r["message"]["content"] for r in rows if r.get("type") == "user"]
    return _plain(side, json.dumps([x for x in texts if isinstance(x, str) or not any(y.get("type") == "tool_result" for y in x)][-1:]))


def told_of(t):
    "a chat that asked to be told of another's answer has it as a message from that one, once"
    s, other = t.id("clock"), t.id("scratch")
    for x in (s, other):
        t.ask("attach", session=x, live=True, but=UNREAD)
    size = t.ask("chat_size", session=other).get("size") or 0
    t.ask("waits_on", session=s, on={"session": other, "host": None, "kind": "chat", "text": "And bread", "offset": size, "until": time.time() + 86400, "title": "The hands", "notify": True, "skip": 0})  # (skip: as message_chat says it, or a follower late to attach takes the turn for an older one)
    _say(t, other, "And bread")
    for c in t.conns:
        _until(c, lambda m: m.get("session") == s and m.get("msg", {}).get("type") == "result", seconds=30, what="its own turn, told of the answer")
    t.eq("what its agent's told", *(_told_last(side, s) for side in t.sides))
    t.eq("no longer waited on", *(_file(side, s).get("waits_on") for side in t.sides))


def cut_told_once(t):
    "chats a restart cut short are told of to the one that waits on them in one message; one that has been written to since isn't"
    # (ours alone: the Rust host says each in a turn of its own, whatever's come of that chat since)
    s, cut, gone_on = t.id("clock"), [t.id("scratch"), t.id("voices")], t.id("juniper-0")
    side = t.sides[1]

    def leave(data):
        def change(id, **more):
            p = data / f"sessions/{id}.json"
            p.write_text(json.dumps({**json.loads(p.read_text()), **more}))
        for id in cut: change(id, cut=time.time())
        change(gone_on, cut=None)
        said = lambda n, id: {"writer": "Host", "id": f"4444444{n}-2222-4333-8444-555555555555", "text": "Interrupted: its host restarted as it worked.", "at": time.time(),
                              "sender": {"kind": "chat", "name": f"Child {n}", "session": id, "over": "stopped"}}
        change(s, reports=[said(n, id) for n, id in enumerate([gone_on, *cut])])

    c = _again(side, leave)
    c.ask({"op": "attach", "session": s, "live": True})
    rig.wait(lambda: not _file(side, s).get("reports"), "all of them told", 30)
    time.sleep(3)
    rows = [json.loads(l) for p in side.root.rglob(f"{s}.jsonl") if "projects" in p.parts for l in p.read_text().splitlines()]
    texts = [r["message"]["content"] for r in rows if r.get("type") == "user" and "Interrupted: its host" in json.dumps(r["message"]["content"])]
    t.eq("messages that say so", 1, len(texts))
    t.eq("whom they name", [False, True, True], [f"Child {n}" in json.dumps(texts) for n in range(3)])


def _worktree(side, name, branch=None, keep=False):
    """A worktree of a repository in the copy's home, removed as Claude Desktop does: its folder."""
    repo = side.root / "home/lamps"
    git = lambda *a, at=repo: subprocess.run(["git", "-C", str(at), "-c", "user.name=Ada", "-c", "user.email=ada@example.com", *a], check=True, env=side.env, capture_output=True, text=True).stdout
    if not repo.exists():
        repo.mkdir(parents=True)
        git("init", "-q", "-b", "main")
        git("commit", "-q", "--allow-empty", "-m", "Begin")
    top = repo / ".claude/worktrees" / name
    git("worktree", "add", "-q", "-b", branch or f"claude/{name}", str(top))
    (top / "lamp").write_text("on")
    git("add", "lamp", at=top)
    git("commit", "-q", "-m", "On", at=top)
    return repo, top, git


def folder_gone(t):
    "a chat whose worktree was removed: made again from its branch as it's written to, or what to do instead"
    made = {}
    for name in ("lit", "by-hand", "lost", "taken"):
        made[name] = [_worktree(side, name) for side in t.sides]
    ids = {}
    for name in made:
        here = {side.name: str(m[1]) for side, m in zip(t.sides, made[name])}
        ids[name] = _began(t, name, cwd=lambda side: here[side.name], attach=True)
    for i in range(len(t.sides)):
        repo, top, git = made["lit"][i]
        git("worktree", "remove", "--force", str(top))
        shutil.rmtree(made["by-hand"][i][1])
        git("worktree", "remove", "--force", str(made["lost"][i][1]))
        git("branch", "-D", "claude/lost")
        git("worktree", "remove", "--force", str(made["taken"][i][1]))
        git("worktree", "add", "-q", str(repo / "elsewhere"), "claude/taken")
    say = lambda s, text: {"op": "input", "session": s, "msg": {"type": "user", "message": {"role": "user", "content": text}}}
    plain = lambda side, x: json.loads(_plain(side, json.dumps(x)))
    for name in ("lit", "by-hand"):
        t.eq(f"{name}: taken", *(plain(side, c.ask(say(s, "One"))) for side, c, s in zip(t.sides, t.conns, ids[name])), but=["session"])
        told = [_turn(c, s) for c, s in zip(t.conns, ids[name])]
        t.eq(f"{name}: what came", *map(_kinds, told))
        t.eq(f"{name}: its files", *((m[1] / "lamp").read_text() for m in made[name]))
    for name in ("lost", "taken"):
        t.eq(name, *(plain(side, c.ask(say(s, "One"))) for side, c, s in zip(t.sides, t.conns, ids[name])))


# An agent that writes down each message it's given. A turn told to wait ends once the file `go` is there.
HEARING = """#!/bin/sh
while IFS= read -r line; do
    case "$line" in
      *'"type":"control_request"'*)
        id=$(echo "$line" | sed -n 's/.*"request_id":"\\([^"]*\\)".*/\\1/p')
        printf '{"type":"control_response","response":{"request_id":"%s","subtype":"success","response":{}}}\\n' "$id" ;;
      *'"type":"user"'*)
        echo "$line" >> "$HOME/heard"
        case "$line" in *'ask me'*) echo '{"type":"control_request","request_id":"q1","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","tool_use_id":"t1","input":{"questions":[{"question":"Which milk?","options":[{"label":"Oat"},{"label":"Soy"}]}]}}}'; continue ;; esac
        case "$line" in *'wait here'*) i=0; while [ ! -f "$HOME/go" ] && [ "$i" -lt 300 ]; do sleep 0.05; i=$((i+1)); done ;; esac
        echo '{"type":"result","subtype":"success","result":"ok"}' ;;
    esac
done
"""


def lost(t):
    "an answer lost with its connection, and asked again by the same id: taken once, however it was sent"
    # (what the Rust host's own tests/serve/lost_answer.rs asks)
    for n, side in enumerate(t.sides):
        exe = side.root / "bin/hearing"
        exe.write_text(HEARING)
        exe.chmod(0o755)
        t.conns[n] = _again(side, env={"BAUDE_CLAUDE": str(exe)})
    home = lambda side: side.root / "home"
    message = lambda s, n, words: {"op": "input", "session": s, "msg": {"type": "user", "uuid": _queued(n, "")["id"], "message": {"role": "user", "content": words}}}
    put = lambda s, n, words: {"op": "queue", "session": s, "add": [_queued(n, words)]}

    def hang_up_after(what):
        for c, w in zip(t.new().conns, what):
            c.send(w)
            c.f.close()
            c.s.close()
        for c in t.conns:
            c.told(0.3)

    def heard(words, times):
        for c in t.conns:
            c.told(0.7)
        got = [(home(side) / "heard").read_text().count(words) if (home(side) / "heard").exists() else 0 for side in t.sides]
        t.eq(f"{words}: heard", *got)
        if got[1] != times:
            t.bad.append(f"ours heard {words!r} {got[1]} times, not {times}")

    def each(name, what, but=("session", "queue.turns[].at")):
        got = [c.ask(w) for c, w in zip(t.conns, what)]
        t.eq(name, *got, but=but)
        return got

    def go(on):
        for side in t.sides:
            (home(side) / "go").write_text("") if on else (home(side) / "go").unlink(missing_ok=True)

    chat = lambda name: _began(t, name, cwd=lambda side: str(home(side)))
    s = chat("a message")
    hang_up_after([message(x, 1, "buy milk") for x in s])
    heard("buy milk", 1)
    each("said again", [message(x, 1, "buy milk") for x in s])
    heard("buy milk", 1)
    each("said anew", [message(x, 2, "buy milk") for x in s])
    heard("buy milk", 2)

    s = chat("a queued one")
    each("a turn that waits", [message(x, 2, "wait here") for x in s])
    hang_up_after([put(x, 1, "buy bread") for x in s])
    each("queued again", [put(x, 1, "buy bread") for x in s])
    go(True)
    heard("buy bread", 1)
    go(False)
    each("another turn that waits", [message(x, 3, "wait here") for x in s])
    each("another queued", [put(x, 4, "and jam") for x in s])
    each("the one that's gone, queued again", [put(x, 1, "buy bread") for x in s])
    go(True)
    heard("and jam", 1)
    heard("buy bread", 1)

    go(False)
    s = chat("queued, then sent")
    each("a turn that waits", [message(x, 2, "wait here") for x in s])
    hang_up_after([put(x, 1, "buy eggs") for x in s])
    each("another queued", [put(x, 4, "and salt") for x in s])
    each("sent as an ordinary one", [message(x, 1, "buy eggs") for x in s])
    go(True)
    heard("and salt", 1)
    heard("buy eggs", 1)

    go(False)
    s = chat("deleted elsewhere")
    each("a turn that waits", [message(x, 2, "wait here") for x in s])
    hang_up_after([put(x, 1, "buy figs") for x in s])
    each("deleted", [{"op": "queue", "session": x, "drop": [_queued(1, "")["id"]]} for x in s])
    each("sent again late", [put(x, 1, "buy figs") for x in s])
    each("one more", [put(x, 3, "and oil") for x in s])
    each("taken out", [{"op": "queue", "session": x, "drop": [_queued(3, "")["id"]]} for x in s])
    each("and sent now", [message(x, 3, "and oil") for x in s])
    go(True)
    heard("buy figs", 0)
    heard("and oil", 1)

    s = chat("a question")
    each("asked", [message(x, 2, "ask me") for x in s])
    for c in t.conns:
        c.told(1)
    asks = [c.ask({"op": "inbox"}).get("asks") or [{}] for c in t.conns]
    say = lambda n: [{"op": "inbox_say", "ask": a[0].get("id"), "text": "the oat one", "id": _queued(n, "")["id"]} for a in asks]
    hang_up_after(say(1))
    each("answered again", say(1), but=())
    each("a new answer, too late", say(2), but=())

    start = lambda n: {"op": "start", "mode": "default", "prompt": "buy soap", "start_key": _queued(n, "")["id"]}
    hang_up_after([start(1)] * 2)
    heard("buy soap", 1)
    one = [c.ask(start(1)).get("session", {}) for c in t.conns]
    heard("buy soap", 1)
    two = [c.ask(start(2)).get("session", {}) for c in t.conns]
    heard("buy soap", 2)
    if one[1].get("start_key") != _queued(1, "")["id"] or one[1].get("id") == two[1].get("id"):
        t.bad.append(f"started by its key: {one[1].get('id')}, {two[1].get('id')}")


def reverted(t):
    "a chat reverted to before a message: at rest, and at its turn with one queued"
    s = t.id("clock")
    t.ask("attach", session=s, live=True, but=NOT_YET)
    for n, text in ((1, "One"), (2, "Two")):
        t.ask("input", session=s, msg={"type": "user", "uuid": _queued(n, "")["id"], "message": {"role": "user", "content": text}})
        for c in t.conns:
            _turn(c, s)
    _control(t, s, "rewind_conversation", target_message_uuid=_queued(2, "")["id"])
    _control(t, s, "rewind_conversation", target_message_uuid=_queued(9, "")["id"])
    _say(t, s, "Three")
    for c in t.conns:
        _turn(c, s)
    _files_of(t, s)
    t.ask("input", session=s, msg={"type": "user", "uuid": _queued(4, "")["id"], "message": {"role": "user", "content": "STEPS 12 0.4"}})
    t.ask("queue", session=s, add=[_queued(5, "Later")])
    _control(t, s, "interrupt")
    _control(t, s, "rewind_conversation", target_message_uuid=_queued(4, "")["id"])
    told = [c.told(4) for c in t.conns]
    t.eq("what's told of it", *(_of(x, "queue_changed", "_said", "result") for x in told), but=["[].msg.duration_ms", "[].msg.duration_api_ms"])
    _files_of(t, s)
