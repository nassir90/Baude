"""Accounts, their usage and sign-ins, endpoints, usage alerts, telemetry, themes, deciders and dependencies."""
import base64, contextlib, hashlib, http.server, io, json, os, re, shutil, threading, time, zipfile

# Stands in for claude: signed in where a folder says so, and signs in with one code.
CLAUDE = r'''#!/usr/bin/env python3
import json, os, sys
a, folder = sys.argv[1:], os.environ.get("CLAUDE_CONFIG_DIR") or os.path.join(os.environ["HOME"], ".claude")
mark = os.path.join(folder, "made-up-sign-in")
if a[:1] == ["--version"]: print("2.1.355 (Claude Code)"); sys.exit()
if a[:2] == ["auth", "status"]:
    on = os.path.exists(mark)
    print(json.dumps({"loggedIn": on, "email": "someone@example.com", "orgName": "Made up", "subscriptionType": "max"} if on else {"loggedIn": False}))
    sys.exit(0 if on else 1)
if a[:2] == ["auth", "login"]:
    print("Opening browser to sign in…"); print("If the browser didn't open, visit: https://sign-in.example/authorize?code=true"); print("Paste code here if prompted > ", end="", flush=True)
    if sys.stdin.readline().strip() != "good-code": print("Login failed: Invalid code"); sys.exit(1)
    os.makedirs(folder, exist_ok=True); open(mark, "w").write("x"); print("Login successful."); sys.exit()
if a[:2] == ["auth", "logout"]:
    if os.path.exists(mark): os.remove(mark)
    sys.exit()
for line in sys.stdin:
    try: m = json.loads(line)
    except ValueError: continue
    if m.get("type") == "user":
        # (a turn a usage limit refuses, till 2099; or, where `soon` says when it resets, only the first)
        top = os.path.dirname(os.path.dirname(os.path.abspath(sys.argv[0]))); soon, once = os.path.join(top, "soon"), os.path.join(top, "refused")
        open(os.path.join(top, "asked.jsonl"), "a").write(json.dumps(m) + "\n")
        till = float(open(soon).read()) if os.path.exists(soon) else 4070908800
        sid = next((a[i + 1] for i, x in enumerate(a[:-1]) if x in ("--session-id", "--resume")), "s")
        if "Wait for the limit" in json.dumps(m["message"]):
            print(json.dumps({"type": "system", "subtype": "init", "session_id": sid, "model": "claude-opus-5-5", "tools": []}), flush=True)
            print(json.dumps({"type": "rate_limit_event", "session_id": sid, "rate_limit_info": {"status": "allowed"}}), flush=True)
            open(os.path.join(top, "waiting"), "w").write("x")
            if os.path.exists(os.path.join(top, "watch-crash")):
                import time
                for _ in range(300):
                    if os.path.exists(os.path.join(top, "crash")): sys.exit(19)
                    time.sleep(.1)
            continue
        if "Finish cleanly" in json.dumps(m["message"]):
            print(json.dumps({"type": "result", "subtype": "success", "session_id": sid, "is_error": False, "result": "Done", "num_turns": 1, "duration_ms": 5}), flush=True)
            sys.exit(0)
        if os.path.exists(once):
            for out in ({"type": "system", "subtype": "init", "session_id": sid, "model": "claude-opus-5-5", "tools": []}, {"type": "result", "subtype": "success", "session_id": sid, "is_error": False, "result": "Done", "num_turns": 1, "duration_ms": 5}): print(json.dumps(out), flush=True)
            continue
        if os.path.exists(soon): open(once, "w").write("x")
        for out in ({"type": "system", "subtype": "init", "session_id": sid, "model": "claude-opus-5-5", "tools": []},
                    {"type": "rate_limit_event", "session_id": sid, "rate_limit_info": {"status": "rejected", "resetsAt": till, "rateLimitType": "five_hour", "utilization": 1.0}},
                    {"type": "result", "subtype": "success", "session_id": sid, "is_error": True, "result": "You've hit your limit", "num_turns": 1, "duration_ms": 5}):
            # (all at once, as its host may stop it at the limit; where `hangs` is, no more than the limit)
            if out["type"] == "result" and os.path.exists(os.path.join(top, "hangs")): break
            print(json.dumps(out))
        sys.stdout.flush()
    if m.get("type") == "control_request":
        inner = {"rate_limits": {"five_hour": {"utilization": 97.4, "resets_at": "2099-01-01T00:00:00Z"}, "seven_day": {"utilization": 12, "resets_at": "2099-01-05T00:00:00Z"}}} if m["request"]["subtype"] == "get_usage" else {}
        print(json.dumps({"type": "control_response", "response": {"request_id": m["request_id"], "subtype": "success", "response": inner}}), flush=True)
'''
# (made up, all of them)
TOKEN = "sk-ant-oat01-" + "a" * 80
AT = int(time.time()) - 3600 + 0.123456


def _ids(v, seen=None):
    """An account's id (32 hex) numbered as they come: each host makes its own."""
    seen = {} if seen is None else seen
    if isinstance(v, dict):
        # (one with accounts' ids for its keys, by what each has: the ids' own order is another on each host)
        own = lambda k: isinstance(k, str) and len(k) == 32 and all(c in "0123456789abcdef" for c in k)
        return {_ids(k, seen): _ids(x, seen) for k, x in sorted(v.items(), key=lambda x: ("", ",".join(sorted(x[1])) if isinstance(x[1], dict) else str(x[1])) if own(x[0]) else (x[0], ""))}
    if isinstance(v, list):
        out = [_ids(x, seen) for x in v]
        # (a list of ids alone is in their order, and that's another on each)
        return sorted(out) if out and all(isinstance(x, str) and x.startswith("account-") for x in out) else out
    return seen.setdefault(v, f"account-{len(seen)}") if isinstance(v, str) and len(v) == 32 and all(c in "0123456789abcdef" for c in v) else v


def _heard(t, op, said):
    """A request the Rust host can't read shows nothing: this check's mistake."""
    if said.get("error") == "invalid data type":
        t.bad.append(f"{op} isn't said as the wire has it: {said.get('detail')}")


def _ask(t, op, **more):
    got = t.ask(op, **more)
    _heard(t, op, got)
    return got


def _each(t, op, but=(), **more):
    """Said to both, a value that's a function asked of each side; each side's answer."""
    got = [c.ask({"op": op, **{k: v(c.side) if callable(v) else v for k, v in more.items()}}) for c in t.conns]
    _heard(t, op, got[0])
    compare = got
    if op == "accounts" and got[1].get("last_usage"):
        # Rust's list omits readings kept only in usage_seen.json. Check those
        # against the file, and still compare every provider reading with Rust.
        path = t.sides[1].data / "usage_seen.json"
        seen = json.loads(path.read_text()) if path.exists() else {}
        last = dict(got[1]["last_usage"])
        for key, windows in seen.items():
            if not windows or key not in last or key in (got[0].get("last_usage") or {}):
                continue
            reading = last[key]
            if reading.get("read") != round(max(w["seen"] for w in windows.values())):
                continue
            expected = {k: (v["percent"], v.get("resets")) if (v.get("resets") or float("inf")) > time.time()
                        else (0, None) for k, v in windows.items()}
            if {w["key"]: (w["percent"], w.get("resets")) for w in reading["usage"]} == expected:
                last.pop(key)
        compare = [got[0], {**got[1], "last_usage": last}]
    t.eq(" ".join(str(x) for x in (op, more.get("what", ""), more.get("name", "")) if x), *map(_ids, compare), but=but)
    return got


def _stand_in(t):
    for s in t.sides:
        p = s.root / "bin/claude"
        p.unlink(missing_ok=True)
        p.write_text(CLAUDE)
        p.chmod(0o755)
        for d in ("signed", "plain", "codex-in"):
            (s.root / d).mkdir()
        (s.root / "signed/made-up-sign-in").write_text("x")
        (s.root / "codex-in/auth.json").write_text(json.dumps({"auth_mode": "chatgpt", "tokens": {"access_token": "made-up", "refresh_token": "made-up", "account_id": "a"}}))


def _at(name):
    return lambda side: str(side.root / name)


def _added(t):
    """Both with one account by token; its id on each."""
    _stand_in(t)
    got = _each(t, "accounts", what="add", provider="claude", name="Work", token=TOKEN)
    ids = {c.side.name: next((a["id"] for a in g.get("accounts", []) if a.get("name") == "Work"), "none") for c, g in zip(t.conns, got)}
    return lambda side: ids[side.name]


def added(t):
    "subscriptions added by token, folder, key and Codex home, and what's refused"
    _added(t)
    _each(t, "accounts", what="list")
    for m in ({"provider": "claude", "name": "Short", "token": "nope"}, {"provider": "claude", "name": "work", "token": TOKEN},
              {"provider": "claude", "name": "Plain", "folder": _at("plain")}, {"provider": "claude", "name": "Folder", "folder": _at("signed")},
              {"provider": "codex", "name": "Not in", "home": _at("plain")}, {"provider": "codex", "name": "Chat", "home": _at("codex-in")},
              {"provider": "codex", "name": "Bad key", "token": "x"}, {"provider": "codex", "name": "Key", "token": "sk-proj-" + "c" * 48}):
        _each(t, "accounts", what="add", **m)
    _each(t, "accounts", what="list")


def switched(t):
    "a subscription renamed, its token replaced, its switches, the one new chats use, and removed"
    work = _added(t)
    for m in ({"what": "rename", "id": work, "name": "Office"}, {"what": "rename", "id": "f" * 32, "name": "X"}, {"what": "token", "id": work, "token": "sk-ant-oat01-" + "b" * 80},
              {"what": "auto_disable", "id": work, "on": True}, {"what": "auto_resume", "id": work, "on": True}, {"what": "disable", "id": work, "on": True},
              {"what": "disable", "id": work, "on": False}, {"what": "use", "id": work, "provider": "claude"}, {"what": "remove", "id": work}, {"what": "list"}):
        _each(t, "accounts", **m)


def usage(t):
    "what's used of a subscription and of the host's own"
    work = _added(t)
    _each(t, "accounts", what="usage", id=work, provider="claude")
    _each(t, "accounts", what="usage", id="", provider="claude")


def signed_in(t):
    "a sign-in with its code, and ones with a wrong one"
    _stand_in(t)
    for code in ("good-code", "bad"):
        n = t.new()
        _each(n, "accounts", what="sign_in", provider="claude", name="New")
        time.sleep(1)
        for c in n.conns:
            c.send({"op": "accounts", "what": "code", "code": code})
        n.eq("sign-in " + code, *[_ids(c.told(3)) for c in n.conns])
    n = t.new()
    _each(n, "login")
    for c in n.conns:
        c.send({"op": "login_code", "code": "bad"})
    n.told(3)


def _kept(t, what, s):
    """A chat's file as each keeps it, accounts' ids numbered; where its transcript is, and the accounts' folders that have it."""
    for side in t.sides:
        time.sleep(0.5)
    kept = [json.loads((x.data / f"sessions/{s}.json").read_text()) for x in t.sides]
    plain = lambda side, v: v.replace(re.sub(r"[^A-Za-z0-9]", "-", str(side.root)), "ROOT").replace(str(side.root), "ROOT")
    t.eq(what, *[_ids({**k, "path": plain(x, k.get("path") or "")}) for x, k in zip(t.sides, kept)])
    t.eq(f"{what}: when it's carried on", *[str(k.get("resume_at")) for k in kept])
    t.eq(f"{what}: its transcripts", *[sorted(plain(x, str(p.relative_to(x.root))) for p in x.root.rglob(f"{s}.jsonl")) for x in t.sides])


def moved(t):
    "a chat moved onto other subscriptions and back, its transcript with it"
    work, s = _added(t), t.id("clock")
    got = _each(t, "accounts", what="add", provider="claude", name="Folder", folder=_at("signed"))
    ids = {c.side.name: next((a["id"] for a in g.get("accounts", []) if a.get("name") == "Folder"), "none") for c, g in zip(t.conns, got)}
    for what, to in (("onto a folder's", lambda side: ids[side.name]), ("onto a token's", work), ("onto one that's gone", "f" * 32), ("back to the host's own", "")):
        got = _each(t, "accounts", what="use", provider="claude", session=s, id=to)
        # (two that both refuse are the same, and show nothing)
        if "gone" not in what and any(g.get("error") for g in got):
            t.bad.append(f"{what}: refused by both: {got[1].get('error')} {got[1].get('detail', '')}")
        _kept(t, what, s)
    _each(t, "accounts", what="use", provider="claude", session="99999999-2222-4333-8444-555555555555", id="")


def new_chats(t):
    "a chat started with no account said is on the host's default, or on the one of the chat that starts it"
    # (ours alone: the Rust host takes its program's own sign-in, against Start.request.json, and its apps say the account)
    work = _added(t)
    c, side = t.conns[1], t.sides[1]
    id = work(side)
    added = c.ask({"op": "accounts", "what": "add", "provider": "codex", "name": "Key", "token": "sk-proj-" + "c" * 48})
    key = next(a["id"] for a in added["accounts"] if a.get("name") == "Key")

    def on(what, want, **more):
        got = c.ask({"op": "start", **({} if "fork_from" in more else {"cwd": side.env["HOME"]}), **more})
        s = (got.get("session") or {}).get("id")
        at = side.data / f"sessions/{s}.json"
        until = time.time() + 5
        while s and not at.exists() and time.time() < until: time.sleep(0.05)
        t.eq(what, want, json.loads(at.read_text())["profiles"] if s and at.exists() else got)
        return s

    none, both = {"antigravity": "", "claude": "", "codex": ""}, {"antigravity": "", "claude": id, "codex": key}
    before = on("before there's a default", none, prompt="Hello there")
    # (picked for a chat, it's what new ones take from then on)
    drafts = {m: c.ask({"op": "start", "cwd": side.env["HOME"], "draft": True, "model": m})["session"]["id"] for m in ("opus", "codex/gpt-5.4")}
    use = lambda m, account: c.ask({"op": "accounts", "what": "use", "provider": "codex" if "/" in m else "claude", "session": drafts[m], "id": account})
    use("opus", id)
    t.eq("kept as the defaults", {"claude": id, "codex": key, "antigravity": ""}, use("codex/gpt-5.4", key).get("defaults"))
    first = on("the defaults", both, prompt="Hello there")
    on("a Codex model", both, model="codex/gpt-5.4", prompt="Hello there")
    # (a draft has no file yet: what its listing says)
    draft = c.ask({"op": "start", "cwd": side.env["HOME"], "draft": True}).get("session") or {}
    t.eq("a draft", id, (draft.get("account") or {}).get("id"))
    on("its program's own sign-in asked for", {**both, "claude": ""}, account="", prompt="Hello there")
    on("a fork's is the one it was made from", none, fork_from=t.id("clock"), prompt="And then?")
    on("started by a chat: that one's", none, spawned_by=before, prompt="Hello there")
    use("opus", "")
    on("started by a chat, the default another by now", both, spawned_by=first, prompt="Hello there")


def limited(t):
    "a chat whose turn a usage limit refuses: its subscription off by itself, and its resume kept for when it resets"
    work, s = _added(t), t.id("clock")
    _each(t, "accounts", what="use", provider="claude", session=s, id=work)
    for what in ("auto_disable", "auto_resume"):
        _each(t, "accounts", what=what, id=work, on=True)
    _ask(t, "attach", session=s, live=True, but=["session"])
    _ask(t, "input", session=s, msg={"type": "user", "uuid": "11111111-2222-4333-8444-555555555555", "message": {"role": "user", "content": "Hello"}})
    for c in t.conns:
        for _ in range(40):
            if any(m.get("op") == "turn_ended" or m.get("msg", {}).get("type") == "result" for m in c.told(0.5)):
                break
        else:
            t.bad.append(f"{c.side.name}: no turn's end")
        c.told(2)
    _kept(t, "after the limit", s)
    _each(t, "accounts", what="list")
    t.eq("limits as turns said them", *[_ids(json.loads(p.read_text())) if (p := x.data / "usage_seen.json").exists() else None for x in t.sides])
    # (by hand: on again, and its resume not wanted any more)
    _each(t, "accounts", what="disable", id=work, on=False)
    _each(t, "accounts", what="auto_resume", id=work, on=False)
    _kept(t, "resumes off", s)


def together_at_reset(t):
    "when one agent exhausts the subscription, only turns interrupted by that limit are carried on"
    import rig
    work = _added(t)
    for what in ("auto_disable", "auto_resume"):
        _each(t, "accounts", what=what, id=work, on=True)
    for chat in ("clock", "working", "scratch", "asking"):
        _each(t, "accounts", what="use", provider="claude", session=t.id(chat), id=work)
    for c in t.conns:
        x = c.side
        def ask(chat, text):
            c.ask({"op": "input", "session": t.id(chat), "msg": {"type": "user", "message": {"role": "user", "content": text}}})
        def saved(chat):
            return json.loads((x.data / f"sessions/{t.id(chat)}.json").read_text()).get("resume_at")
        ask("scratch", "Wait for the limit")
        rig.wait(lambda: (x.root / "waiting").exists(), "a turn before manual disable", 20)
        c.ask({"op": "accounts", "what": "disable", "id": work(x), "on": True})
        if saved("scratch"):
            t.bad.append(f"{x.name}: manually disabled chat was scheduled")
        c.ask({"op": "accounts", "what": "disable", "id": work(x), "on": False})
        (x.root / "waiting").unlink()
        ask("asking", "Wait for the limit")
        rig.wait(lambda: (x.root / "waiting").exists(), "a turn before Stop", 20)
        c.ask({"op": "stop", "session": t.id("asking")})
        (x.root / "waiting").unlink()
        ask("working", "Wait for the limit")
        rig.wait(lambda: (x.root / "waiting").exists(), "the other turn to start", 20)
        reset = int(time.time()) + 6
        (x.root / "soon").write_text(str(reset))
        ask("clock", "Hit the limit")
        rig.wait(lambda: saved("clock"), "the first resume", 20)
        if saved("asking"):
            t.bad.append(f"{x.name}: stopped chat was scheduled")
        if saved("scratch"):
            t.bad.append(f"{x.name}: idle chat was scheduled")
        # Rust stops both agents but schedules only the one reporting the limit.
        if x is t.sides[1] and saved("working") != saved("clock"):
            t.bad.append(f"other turn due at {saved('working')}, expected {saved('clock')}")
        if x is t.sides[1]:
            asked = x.root / "asked.jsonl"
            rig.wait(lambda: len(asked.read_text().splitlines()) >= 6, "both turns resumed", 85)
            if saved("working") or saved("clock") or asked.read_text().count("the usage limit has reset") != 2:
                t.bad.append("expected two automatic continuations and no outstanding resumes")


def saved_windows(t):
    "the mesh subscriptions tool sees the token's last windows after the host restarts"
    from hosts.tools import _tools
    original = [(x.root / "bin/claude").read_text() for x in t.sides]
    work = _added(t)
    now = int(time.time())
    windows = {"five_hour": {"percent": 97.4, "resets": now + 600, "seen": now},
               "seven_day": {"percent": 12, "resets": now + 7200, "seen": now}}
    for i, x in enumerate(t.sides):
        x.end()
        (x.root / "bin/claude").write_text(original[i])
        (x.data / "usage_seen.json").write_text(json.dumps({work(x): windows}))
        x.start()
        t.conns[i] = x.first
    seen = _tools(t, "juniper", ("mesh", "subscriptions", {}), but=["[].gave[][].subscriptions[]"])[0]
    ours = next(a for a in seen[1][0]["subscriptions"] if a["id"] == work(t.sides[1]))
    expected = [{"window": k, "percent": v["percent"], "resets": v["resets"], "read": now} for k, v in windows.items()]
    if ours["usage"] != expected:
        t.bad.append(f"expected saved usage {expected}, got {ours['usage']}")


def limited_and_stopped(t):
    "a chat whose agent is stopped at a usage limit before it says its turn's over: its message isn't put back to be sent again"
    work, s = _added(t), t.id("clock")
    for x in t.sides:
        (x.root / "hangs").write_text("")
    _each(t, "accounts", what="use", provider="claude", session=s, id=work)
    _each(t, "accounts", what="auto_disable", id=work, on=True)
    _ask(t, "attach", session=s, live=True, but=["session"])
    _ask(t, "input", session=s, msg={"type": "user", "uuid": "11111111-2222-4333-8444-555555555555", "message": {"role": "user", "content": "Hello"}})
    for c in t.conns:
        if not any(m.get("op") == "exited" for m in _until(c, lambda m: m.get("op") == "exited")):
            t.bad.append(f"{c.side.name}: its agent wasn't stopped")
    time.sleep(1)
    _kept(t, "stopped", s)


def resumed(t):
    "a chat a usage limit stopped, carried on by its host a minute after the limit resets"
    work, s = _added(t), t.id("clock")
    _each(t, "accounts", what="use", provider="claude", session=s, id=work)
    _each(t, "accounts", what="auto_resume", id=work, on=True)
    till = int(time.time()) + 8
    for x in t.sides:
        (x.root / "soon").write_text(str(till))
    _ask(t, "attach", session=s, live=True, but=["session"])
    _ask(t, "input", session=s, msg={"type": "user", "uuid": "11111111-2222-4333-8444-555555555555", "message": {"role": "user", "content": "Hello"}})
    time.sleep(4)
    _kept(t, "waiting", s)
    for _ in range(100):
        if time.time() > till + 62 and all(len((x.root / "asked.jsonl").read_text().splitlines()) > 1 for x in t.sides):
            break
        time.sleep(1)
    time.sleep(3)
    asked = [[json.loads(l) for l in (x.root / "asked.jsonl").read_text().splitlines()] for x in t.sides]
    for x, a in zip(t.sides, asked):
        if len(a) != 2:
            t.bad.append(f"{x.name}: {len(a)} messages reached claude, not the first and the one that carries it on")
    t.eq("what claude was told", *[[m.get("message") for m in a] for a in asked])
    _kept(t, "carried on", s)


def endpoints(t):
    "an endpoint added to settings.json, what isn't one refused, and one taken out"
    _ask(t, "endpoint_add", id="two", url="http://127.0.0.1:9/v1/", name="Two", key="k", window=1000)
    _ask(t, "endpoint_add", id="Two!", url="http://127.0.0.1:9")
    _ask(t, "endpoint_remove", id="three")
    _ask(t, "endpoint_remove", id="two")


def alerts(t):
    "a usage alert put away"
    _ask(t, "usage_alert_dismiss", key="claude:host", window="five_hour", resets=4070908800)


def telemetry(t):
    "what an app tells, and all of it read back"
    row = {"app": "baude", "kind": "turn_ended", "host": "h1", "session": "s1", "turn": "t1", "model": "claude-opus-5-5", "effort": "high", "tokens_input": 10, "tokens_out": 5, "seconds": 1.23456}
    _ask(t, "telemetry", app="baude", pid=7, commit="abcdef0123456789", wire=57, events=[{**row, "at": AT}, {**row, "at": AT + 60, "turn": "t2", "model": "opus"}, {"at": AT, "app": "baude", "kind": "chat_front", "host": "h1", "session": "s1"}],
          links=[{"at": AT, "app": "baude", "kind": "down", "host": "h2", "place": "mesh", "reason": "eof", "cause": "idle", "up_seconds": 3.0, "attempts": 2, "screen": True}],
          errors=[{"app": "baude", "fingerprint": "f1", "kind": "exception", "type": "Oops", "message": "m", "count": 2, "first": AT, "last": AT + 1, "stack": ["a", "b"], "crumbs": [{"at": AT, "action": "click"}], "senders": [{"app": "baude", "host": "h1", "count": 2, "last": AT + 1}]}],
          counters={"at": AT, "from": AT - 60, "app": "baude", "counts": [{"app": "baude", "kind": "op", "name": "send", "count": 3, "seconds": 0.5}, {"app": "baude", "kind": "function", "name": "m:f", "count": 1, "seconds": 1, "own": 0.5, "within": [{"kind": "op", "name": "send", "seconds": 0.5}]}]})
    _ask(t, "telemetry", app="baude", pid=7, commit="abcdef0123456789", errors=[{"app": "baude", "fingerprint": "f1", "kind": "wire", "type": "Other", "message": "later", "count": 1, "first": AT + 5, "last": AT + 5}])
    n = "x" * 300
    _ask(t, "telemetry", app="baude", pid=7, profile={"at": AT, "from": AT - 60, "app": "baude", "lines": [{"file": n, "line": 3, "function": "f", "hits": 2, "seconds": 0.25}], "picked": [{"function": "f", "count": 1, "seconds": 0.5}]},
         memory={"at": AT, "app": "baude", "pid": 7, "took": 0.123456, "objects": 5, "totals": [{"name": n, "bytes": 9}], "held": [{"name": "Str", "count": 2, "bytes": 8}], "sites": [{"where": "a" + n, "bytes": 1, "count": 1}]})
    time.sleep(1.6)
    for what in ("events", "links", "errors", "counters", "usage", "counted", "profiles", "memory", "metrics"):
        # (what's taken of the disk is `disk`'s)
        # (the reference program is older than usage by operator and by minute)
        _ask(t, "telemetry_read", what=[what], but=["disk", "usage.operators", "usage.rate"], **{"from": AT - 1000, "to": AT + 1000})
    _ask(t, "telemetry_read", what=["events"], limit=1, but=["disk"], **{"from": AT - 1000, "to": AT + 1000})


def erred(t):
    "errors the hosts answered, kept with the op, who asked and its trace"
    t.ask("attach", session="99999999-2222-4333-8444-555555555555")
    t.ask("attach", session="99999999-2222-4333-8444-555555555556", trace={"id": "0af7651916cd43dd8448eb211c80319c", "span": "b7ad6b7169203331", "from": {"app": "record", "host": "m1", "pid": 9, "commit": "abc"}})
    t.ask("no_such_op")
    t.ask("accounts")
    time.sleep(1.8)
    got = [c.ask({"op": "telemetry_read", "what": ["errors"], "from": time.time() - 60}) for c in t.conns]
    plain = lambda e: {k: v for k, v in e.items() if k not in ("file", "line", "function", "stack", "wire")}
    # (`wire` is left out: the reference is a version older)
    t.eq("errors", *[sorted((plain(e) for e in g.get("errors", [])), key=lambda e: e["fingerprint"]) for g in got])


def switches(t):
    "telemetry's switches, kept"
    _ask(t, "telemetry_set", on=False, app="record", functions=[" a ", "a", "b"])
    t.files("telemetry/state.json")
    _ask(t, "telemetry_set", on=True, app="record", default=True)


def disk(t):
    "what Baude takes of the disk: the same folders measured"
    got = [c.ask({"op": "telemetry_read", "what": ["usage"], "from": 0, "to": 1}).get("disk") or {} for c in t.conns]
    # (what each host has put in its own folder so far isn't the same: only what both have)
    parts = [{(p.get("path") or "").replace(str(s.root), "ROOT"): p["what"] for p in g.get("parts", [])} for s, g in zip(t.sides, got)]
    both = {k for k in parts[0] if all((s.root / k.removeprefix("ROOT/")).exists() for s in t.sides)}
    t.eq("disk", *[{k: v for k, v in p.items() if k in both} for p in parts])


def sampled(t):
    "the machine sampled after a few seconds: the same things told of it"
    time.sleep(7)
    got = [c.ask({"op": "telemetry_read", "what": ["metrics", "memory"], "from": time.time() - 60}) for c in t.conns]
    t.eq("samples", *[sorted({k for r in g.get("metrics", []) for k in r}) for g in got])
    t.eq("snapshots", *[sorted({x["name"] for r in g.get("memory", []) for x in r.get("totals", [])}) for g in got])


def deps(t):
    "the programs Baude can use, and which are here"
    _ask(t, "deps")
    _ask(t, "deps", only=["git", "claude"])


def themes_from_the_site(t):
    "a theme's package that's here is brought up to date from the site's index: with the newest that works with this host's wire and is what the index says it is, never one that isn't; and it's looked at once an hour"
    ours, asked = t.sides[1], []

    def package(version, **baude):
        at = io.BytesIO()
        with zipfile.ZipFile(at, "w") as z:
            z.writestr("manifest.json", json.dumps({"name": "Reeds", "version": version, "format": 1, "baude": baude}))
            z.writestr("theme.css", f"/* {version} */")
        return at.getvalue()
    made = {v: package(v, **b) for v, b in (("1.0", {"wire_min": 1}), ("1.2", {"wire_min": 1}), ("1.3", {"wire_min": 1}), ("9.0", {"wire_min": 100000}), ("8.0", {"wire_max": 1}))}

    class Site(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            asked.append(self.path)
            body = made.get(self.path.strip("/").removesuffix(".baudetheme"), b"")
            if self.path == "/themes.json":
                offer = lambda v, sha=None: {"name": "Reeds", "version": v, "url": f"{v}.baudetheme", "size": len(made[v]), "sha256": sha or hashlib.sha256(made[v]).hexdigest(), "baude": json.loads(zipfile.ZipFile(io.BytesIO(made[v])).read("manifest.json"))["baude"]}
                body = json.dumps({"themes": [offer("1.0"), offer("9.0"), offer("1.2"), offer("8.0"), *([offer("1.3", "0" * 64)] if lies else []), {**offer("1.2"), "name": "Another"}]}).encode()
            self.send_response(200)
            self.send_header("content-length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *_): pass
    site = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Site)
    threading.Thread(target=site.serve_forever, daemon=True).start()
    at = ours.root / "data/baude/themes/Reeds/package.baudetheme"
    has = lambda: json.loads(zipfile.ZipFile(at).read("manifest.json"))["version"]
    try:
        for lies, ends in ((True, "1.0"), (False, "1.2")):
            at.parent.mkdir(parents=True, exist_ok=True)
            at.write_bytes(made["1.0"])
            asked.clear()
            ours.end()
            ours.env["BAUDE_THEME_SITE"] = f"http://127.0.0.1:{site.server_port}/themes.json"
            ours.start()
            c = t.new().conns[1]
            c.ask({"op": "themes"})
            end = time.time() + 15
            while time.time() < end and (len(asked) < 2 or has() != ends):
                time.sleep(0.1)
            time.sleep(0.5)
            t.eq("one that isn't what it's said to be, left alone" if lies else "the newest that works here", ends, has())
            t.eq("what's asked for", ["/themes.json", "/1.3.baudetheme" if lies else "/1.2.baudetheme"], asked[:])
            c.ask({"op": "themes"})
            time.sleep(1)
            t.eq("asked again at once, it isn't looked at again", 2, len(asked))
    finally:
        site.shutdown()


def themes(t):
    "a theme of one's own kept, listed and taken away"
    # (the three that come with the Rust's program are in a folder beside ours: given ours here from what the Rust host puts out)
    for c in t.conns:
        c.ask({"op": "themes"})
    put = [s.root / "data/baude/themes/.bundled" for s in t.sides]
    if put[0].is_dir():
        put[1].parent.mkdir(parents=True, exist_ok=True)
        shutil.copytree(put[0], put[1], dirs_exist_ok=True)
    _ask(t, "themes")
    _ask(t, "theme_file", name="Claude", offset=100, length=64)
    _ask(t, "theme_save", name="Mine", css="/* mine */")
    _ask(t, "theme_save", name="Set", tokens={"sets": {"b": {"sources": []}}, "modifiers": {"theme": {"contexts": {"light": [], "dark": []}}}, "a": "é"})
    _ask(t, "theme_save", name=" bad", css="x")
    _ask(t, "theme_remove", name="Mine")
    _ask(t, "theme_file", name="Nope", offset=0, length=4)


class _Models(http.server.BaseHTTPRequestHandler):
    """Stands in for an OpenAI-compatible server (/v1), Ollama (/api) and for deciders (/seeing, /blind, /busy), on 127.0.0.1."""
    def log_message(self, *_):
        pass

    def say(self, status, body, kind="application/json"):
        body = body if isinstance(body, bytes) else json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        which = self.path.split("/")[1]
        if self.path == "/v1/models":
            return self.say(200, {"data": [{"id": "small", "name": "Small One", "max_model_len": 9000}, {"id": "sees", "architecture": {"input_modalities": ["text", "image"]}, "supported_parameters": ["tools"]},
                                           {"id": "no-tools", "supported_parameters": ["seed"]}, {"id": "text-embed-3"}, {"nothing": 1}]})
        model = lambda name, **more: {"name": name, "digest": "d-" + name, "size": 1000, **more}
        ollama = {"/api/version": {"version": "0.9.1"}, "/api/tags": {"models": [model("tiny"), model("thinks"), model("embeds")]}, "/api/ps": {"models": [model("tiny", size_vram=900, context_length=8192)]}}
        if self.path in ollama:
            return self.say(200, ollama[self.path])
        if self.path == "/props":
            return self.say(200, {"default_generation_settings": {"n_ctx": 12000}})
        if self.path.endswith("/health") and which in ("seeing", "blind", "busy"):
            return self.say(200, {"status": "ok", "model": f"{which}-1", "vision": which != "blind"})
        self.say(404, {"error": {"message": "no such page"}})

    def do_POST(self):
        body = self.rfile.read(int(self.headers.get("Content-Length") or 0))
        if self.path == "/api/show":
            name = json.loads(body)["model"]
            return self.say(200, {"capabilities": {"tiny": ["completion", "tools", "vision"], "thinks": ["completion", "thinking"]}.get(name, ["embedding"]), "parameters": "num_ctx 6000\nstop x",
                                  "model_info": {"general.architecture": "llama", "llama.context_length": 5000, "llama.block_count": 2, "llama.attention.head_count": 4, "llama.attention.head_count_kv": 2, "llama.embedding_length": 64}})
        if self.path == "/v1/chat/completions":
            # (as it comes: in three parts, and what it was asked with said back)
            self.send_response(200)
            self.send_header("Content-Type", "text/event-stream")
            self.end_headers()
            for part in ({"key": self.headers.get("Authorization"), "accept": self.headers.get("Accept"), "other": self.headers.get("X-Other"), "asked": body.decode()}, {"n": 2}, {"n": 3}):
                self.wfile.write(f"data: {json.dumps(part)}\n\n".encode())
                self.wfile.flush()
                time.sleep(0.3)
            return
        if self.path.endswith("/v1/systemone"):
            asked = json.loads(body)
            if "busy" in self.path:
                return self.say(503, {"detail": "loading"})
            if "refuse" in asked["questions"]:
                return self.say(422, {"detail": "too long"})
            own = {}
            if "which" in asked["questions"]:       # (north, if each question's own picture came along)
                came = json.dumps(asked).count("iVBOR")
                own = {"which": {"type": "choice", "choice": "north" if came >= 3 else "south", "probabilities": {"north": 0.8, "south": 0.2}}, "lit": {"type": "noul", "noul": came / 4}, "bad": {"type": "score", "score": 0.25, "probabilities": [0.75, 0.25]}}
            return self.say(200, {"model": "seeing-1", "latency_ms": 12.5, "asked": asked, "answers": {**own, "spam": {"type": "choice", "choice": "no", "probabilities": {"no": 0.9, "yes": 0.1}}, "score": {"type": "score", "score": 3}, "odd": {"type": "poem"}}})
        self.say(500, b"not JSON", "text/plain")


@contextlib.contextmanager
def _models():
    there = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _Models)
    there.daemon_threads = True
    threading.Thread(target=there.serve_forever, daemon=True).start()
    try:
        yield f"http://127.0.0.1:{there.server_port}"
    finally:
        there.shutdown()
        there.server_close()


def _inferred(c, **more):
    """What's said to an infer: its head, its body in one, and how it ended."""
    n, out, body = c.send({"op": "infer", **more}), [], b""
    end = time.time() + 15
    while time.time() < end:
        for m in c.told(0.3):
            if m.get("req") != n:
                continue
            if m["op"] == "infer_data":
                body += base64.b64decode(m["data"])
                continue
            out.append({k: v for k, v in m.items() if k != "req"})
            if m["op"] in ("infer_end", "error"):
                return {"said": out, "body": body.decode()}
    return {"said": out, "body": body.decode(), "ended": False}


def _found(v, key):
    """What's under `key`, wherever it is."""
    if isinstance(v, dict):
        return v[key] if key in v else next((x for y in v.values() if (x := _found(y, key)) is not None), None)
    return next((x for y in v if (x := _found(y, key)) is not None), None) if isinstance(v, list) else None


def served(t):
    "an endpoint's models found, and what's asked of it through the host: its answer as it comes, its key, and what's refused"
    with _models() as at:
        _ask(t, "endpoint_add", id="here", url=at + "/v1", name="Here", key="made-up")
        time.sleep(2.5)
        found = [_found(c.ask({"op": "hello"}), "providers") for c in t.conns]
        if not found[0]:
            t.bad.append("the Rust host's hello has no providers: this check shows nothing of them")
        t.eq("providers", *found)
        json64 = lambda v: base64.b64encode(json.dumps(v).encode()).decode()
        for name, m in (("streamed", {"path": "/chat/completions", "headers": {"Content-Type": "application/json", "Accept": "text/event-stream", "X-Other": "x"}, "body": json64({"model": "small"})}),
                        ("read", {"method": "GET", "path": "/models"}), ("its error", {"path": "/broken", "body": ""}), ("not there", {"method": "get", "path": "/nowhere"}),
                        ("a way out", {"path": "/../x", "body": ""}), ("another verb", {"method": "PUT", "path": "/models"}), ("no base64", {"path": "/chat/completions", "body": "%%"}), ("no provider", {"provider": "openai/none"})):
            t.eq("infer: " + name, *[_inferred(c, **{"provider": "openai/here", **m}) for c in t.conns])
    # (the server has gone)
    t.eq("infer: gone", *[_inferred(c, provider="openai/here", path="/chat/completions", body="") for c in t.conns])


def local(t):
    "Ollama's models found, one asked through the host, those loaded told of in telemetry, and Ollama among the dependencies"
    with _models() as at:
        for x in t.sides:
            p = x.root / "config/baude/settings.json"
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(json.dumps({**(json.loads(p.read_text()) if p.exists() else {}), "ollama_url": at}))
        # (which has the providers looked for at once)
        _ask(t, "endpoint_remove", id="none")
        _ask(t, "endpoint_add", id="off", url="http://127.0.0.1:9/v1")
        time.sleep(3)
        found = [_found(c.ask({"op": "hello"}), "providers") for c in t.conns]
        if "ollama/tiny" not in json.dumps(found[0]):
            t.bad.append("the Rust host found no Ollama: this check shows nothing of it")
        t.eq("providers", *found)
        body = base64.b64encode(json.dumps({"model": "tiny"}).encode()).decode()
        t.eq("infer: Ollama's", *[_inferred(c, provider="ollama", path="/chat/completions", body=body) for c in t.conns])
        got = _ask(t, "telemetry_read", what=["local_models"], but=["disk"], **{"from": AT})
        if not got.get("local_models"):
            t.bad.append("the Rust host tells of no loaded model")
        t.eq("deps", *[[d for d in _found(c.ask({"op": "deps"}), "deps") or [] if d.get("dep") in ("ollama", "mlx")] for c in t.conns])


def decided(t):
    "questions put to deciders: answered, refused, blind, busy, and none of that name"
    with _models() as at:
        for name in ("Seeing", "Blind", "Busy"):
            _ask(t, "deciders", what="add", name=name, url=f"{at}/{name.lower()}/v1")
        _ask(t, "deciders", what="test", id="blind")
        q = {"spam": {"type": "choice", "instructions": "Is it spam?", "criteria": {"yes": "it is", "no": "it isn't"}}}
        for m in ({"decider": "seeing", "state": "Hello", "questions": q}, {"decider": "SEEING", "state": {"a": 1}, "questions": q, "images": ["aGk="]}, {"questions": q}, {"decider": "Workshop/Seeing", "questions": q},
                  {"decider": "seeing", "questions": {"refuse": q["spam"]}}, {"decider": "blind", "questions": q, "images": ["aGk="]}, {"decider": "busy", "questions": q}, {"decider": "nobody", "questions": q}, {"decider": "elsewhere/x", "questions": q}):
            _ask(t, "decide", **m)
        _ask(t, "deciders", what="list")
        t.files("deciders.json")


def deciders(t):
    "a decider kept where none answers, and removed"
    _ask(t, "deciders", what="list")
    _ask(t, "deciders", what="add", name="Spam / Not spam?", url="http://127.0.0.1:9/v1/systemone")
    _ask(t, "deciders", what="remove", id="spam-not-spam")
    t.files("deciders.json")


def script_decides(t):
    "a task's script puts questions to deciders: one, several, of each kind with pictures of their own, and what it's told when one can't"
    from hosts import tasks
    tasks._sdk(t)
    with _models() as at:
        for name in ("Seeing", "Blind", "Busy"):
            _ask(t, "deciders", what="add", name=name, url=f"{at}/{name.lower()}/v1")
        r = tasks._made(t)
        script = f"""
import base64
import baudetask as task
def no(f):
    try:
        print("did", f())
    except Exception as e:
        print("no", type(e).__name__, str(e))
spam = task.choice("Is it spam?", {{"yes": "it is", "no": "it isn't"}})
got = task.decide("Hello", {{"spam": spam, "score": task.score("How bad?", ["low", "high"])}}, model="seeing")
print(got, got["spam"].scores, got["spam"].model)
pixel = base64.b64decode("{tasks.PIXEL}")
no(lambda: task.decide({{"a": 1}}, {{"spam": spam}}, images=[pixel]))
seen = task.decide("Hello", {{"which": task.choice("Which lamp?", ["north", "south"], images=[pixel]), "lit": task.noul("Is it lit?", images=[pixel]), "bad": task.score("How bad?", ["low", "high"], images=[pixel])}}, model="seeing")
print({{k: str(v) for k, v in seen.items()}})
no(lambda: task.decide("Hello", {{"spam": spam}}, model="blind", images=[pixel]))
no(lambda: task.decide("Hello", {{"spam": spam}}, model="Busy"))
no(lambda: task.decide("Hello", {{"refuse": spam}}, model="Seeing"))
no(lambda: task.decide("Hello", spam, model="nobody"))
print([(d["name"], d["host_name"], d["reachable"]) for d in task.deciders()])
"""
        r.over(r.run(script=script, name="Decides"), 60)


# Stands in for codex: `login` as Codex's own prints it (its callback served on 127.0.0.1); the rest is the fake Codex's.
CODEX = r'''#!/usr/bin/env python3
import base64, http.server, json, os, sys, time
a, folder = sys.argv[1:], os.environ.get("CODEX_HOME", "")
if "login" not in a: os.execv("FAKE", ["FAKE", *a])
how = open(os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(sys.argv[0]))), "how")).read()
def keep():
    # (no access token: nothing's ever asked with it)
    claims = base64.urlsafe_b64encode(json.dumps({"email": "someone@example.com"}).encode()).decode().rstrip("=")
    open(os.path.join(folder, "auth.json"), "w").write(json.dumps({"auth_mode": "chatgpt", "tokens": {"id_token": "h." + claims + ".s"}}))
if "--device-auth" in a:
    print("\x1b[1mFollow these steps to sign in with ChatGPT using device code authorization:\x1b[0m\n\n1. Open this link in your browser\n   \x1b[94mhttps://sign-in.example/codex/device\x1b[0m\n\n2. Enter this one-time code (expires in 15 minutes)\n   \x1b[94mAB12-CD34E\x1b[0m\n", flush=True)
    time.sleep(1.5)
    # ("wait": not finished in the browser till somebody says so)
    for _ in range(600):
        if how != "wait": break
        time.sleep(0.1); how = open(os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(sys.argv[0]))), "how")).read()
    if how == "denied": print("Error logging in with device code: denied", flush=True); sys.exit(1)
    keep(); print("Successfully logged in", flush=True); sys.exit()
if how == "taken": print("Error logging in: Port 127.0.0.1:1455 is already in use", flush=True); sys.exit(1)
class Back(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_): pass
    def do_GET(self):
        if self.path.startswith("/auth/callback") and "code=good" in self.path:
            keep(); self.send_response(302); self.send_header("Location", "/success?done=1"); self.end_headers(); return
        good = self.path.startswith("/success")
        body = b"<p>Signed in</p>" if good else b"<p>Not signed in</p>"
        self.send_response(200 if good else 400); self.send_header("Content-Type", "text/html"); self.send_header("Content-Length", str(len(body))); self.end_headers(); self.wfile.write(body)
        self.server.over = 0 if good else 1
there = http.server.HTTPServer(("127.0.0.1", 0), Back); there.over = None; there.timeout = 60
back = f"http%3A%2F%2Flocalhost%3A{there.server_port}%2Fauth%2Fcallback"
print(f"Starting local login server on http://localhost:{there.server_port}.\nIf your browser did not open, navigate to this URL to authenticate:\n\nhttps://sign-in.example/oauth/authorize?redirect_uri={back}&state=x", flush=True)
end = time.time() + 60
while there.over is None and time.time() < end: there.handle_request()
if there.over != 0: print("Error logging in: the code was refused", flush=True); sys.exit(1)
print("Successfully logged in", flush=True)
'''


def _codex(t):
    """Both started again with the stand-in for codex; connections to them."""
    for x in t.sides:
        p, fake = x.root / "bin/codex", x.root / "bin/codex-of-the-rig"
        # (the rig's own is that very file: moved, or this one would run itself for ever)
        p.rename(fake)
        p.write_text(CODEX.replace("FAKE", str(fake)))
        p.chmod(0o755)
        x.end()
        x.env["BAUDE_CODEX"] = str(p)
        x.start()
    return t.new()


def _until(c, over, s=20):
    """What a connection's told till one `over` is true of (and a moment more)."""
    out, end = [], time.time() + s
    while time.time() < end and not any(over(m) for m in out):
        out += c.told(0.3)
    return out + c.told(0.5)


def _same_port(said):
    """Each login's port, its own on each host, as one word."""
    ports = {str(m["login"]["port"]) for m in said if isinstance(m.get("login"), dict) and m["login"].get("port")}
    text = json.dumps(said)
    for p in ports:
        text = text.replace(p, "1455")
    return _ids(json.loads(text))


def codex_signed_in(t):
    "Codex signed in: in a browser, with a refused code, by a code typed anywhere, and where its port is taken; and the account it's kept as"
    n = _codex(t)
    over = lambda m: m.get("op") == "accounts" and (m.get("signed_in") is not None or m.get("error"))
    for name, how, method, code in (("Browser", "ok", None, "good"), ("Refused", "ok", "browser", "bad"), ("Device", "ok", "device", None), ("Denied", "denied", "device", None), ("Taken", "taken", None, None)):
        for x in t.sides:
            (x.root / "how").write_text(how)
        n = t.new()
        for c in n.conns:
            c.send({"op": "accounts", "what": "sign_in", "provider": "codex", "name": name, **({"method": method} if method else {})})
        said = [_until(c, lambda m: over(m) or (m.get("login") or {}).get("url")) for c in n.conns]
        if code:
            for c, s in zip(n.conns, said):
                port = next((m["login"]["port"] for m in s if (m.get("login") or {}).get("port")), 0)
                if not port:
                    t.bad.append(f"{name}, {c.side.name}: no port was said")
                    continue
                if name == "Browser":
                    s.append(c.ask({"op": "accounts", "what": "callback", "url": "https://elsewhere.example/?code=good", "cb": 1}))
                c.send({"op": "accounts", "what": "callback", "url": f"http://localhost:{port}/auth/callback?code={code}&state=x", "cb": 2})
        said = [s if any(over(m) for m in s) else s + _until(c, over) for c, s in zip(n.conns, said)]
        for c, s in zip(n.conns, said):
            if not any(over(m) for m in s):
                t.bad.append(f"{name}, {c.side.name}: it never ended")
        # (its answers in the order they came; a page and the sign-in's end come by two ways, in no order between them)
        said = [_same_port(sorted((m for m in s if m.get("op") == "accounts"), key=lambda m: "page" in m)) for s in said]
        n.eq(f"sign-in {name}", *said, but=["[].req"])
    n = t.new()
    _each(n, "accounts", what="callback", url="http://localhost:1455/auth/callback?code=x", cb=3)
    _each(n, "accounts", what="list")
    t.eq("their folders", *[sorted(q.name.split("-")[0] for q in (x.data / "accounts").glob("*")) if (x.data / "accounts").is_dir() else None for x in t.sides])


def codex_usage(t):
    "what's used of Codex: the CLI's own by its App Server, a plan's that says no token, an API key's, and one signed out"
    n = _codex(t)
    _stand_in(t)
    for x in t.sides:
        (x.root / "codex-in/auth.json").write_text(json.dumps({"auth_mode": "chatgpt", "tokens": {"id_token": "h.e30.s"}}))
    ids = [{}, {}]
    for name, more in (("Plan", {"home": _at("codex-in")}), ("Key", {"token": "sk-proj-" + "c" * 48})):
        got = _each(n, "accounts", what="add", provider="codex", name=name, **more)
        for k, g in enumerate(got):
            ids[k][name] = next((a["id"] for a in g.get("accounts", []) if a.get("name") == name), "none")
    of = lambda name: lambda side: ids[t.sides.index(side)][name]
    got = _each(n, "accounts", what="usage", provider="codex", id="")
    if not got[0].get("usage"):
        t.bad.append(f"the CLI's own has no limits on the Rust host, which shows nothing: {json.dumps(got[0])[:300]}")
    for name in ("Plan", "Key"):
        _each(n, "accounts", what="usage", provider="codex", id=of(name))
    for x in t.sides:
        (x.root / "codex-in/auth.json").unlink()
    time.sleep(6)
    _each(n, "accounts", what="usage", provider="codex", id=of("Plan"))


# Stands in for agy: signs a folder in, opens a session where one is, and says its quota on 127.0.0.1.
AGY = r'''#!/usr/bin/env python3
import http.server, json, os, sys, threading, time
a = sys.argv[1:]
if a[:1] != ["acp"]: print("1.6.0"); sys.exit()
folder = a[a.index("--gemini-dir") + 1] if "--gemini-dir" in a else ""
mark = os.path.join(folder, "made-up-sign-in")
if "--login" in a:
    how = open(os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(sys.argv[0]))), "how")).read()
    print("Open https://sign-in.example/agy to sign in", flush=True); time.sleep(1)
    if how == "denied": print("Error: access denied", flush=True); sys.exit(1)
    if how == "ok": open(mark, "w").write("x")
    print("Done", flush=True); sys.exit()
class Quota(http.server.BaseHTTPRequestHandler):
    def log_message(self, *_): pass
    def do_POST(self):
        self.rfile.read(int(self.headers.get("Content-Length") or 0))
        bucket = lambda i, f: {"bucketId": i, "remainingFraction": f, "resetTime": "2099-01-01T00:00:00Z"}
        body = json.dumps({"response": {"groups": [{"buckets": [bucket("gemini-5h", 0.75), bucket("3p-weekly", 0.333), {"bucketId": "gemini-weekly", "resetTime": "2099-01-05T00:00:00Z"}, {"bucketId": "other", "remainingFraction": 0.1}]}]}}).encode()
        self.send_response(200); self.send_header("Content-Type", "application/json"); self.send_header("Content-Length", str(len(body))); self.end_headers(); self.wfile.write(body)
there = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Quota); there.daemon_threads = True
threading.Thread(target=there.serve_forever, daemon=True).start()
for line in sys.stdin:
    try: m = json.loads(line)
    except ValueError: continue
    if "id" not in m or "method" not in m: continue
    said = {"result": {}}
    if m["method"] == "initialize": said = {"result": {"protocolVersion": 1, "agentInfo": {"version": "1.6.0"}, "agentCapabilities": {}}}
    if m["method"] == "session/new":
        said = {"result": {"sessionId": "s1", "configOptions": [{"id": "model", "type": "select", "options": [{"value": "gemini-4-neon", "name": "Neon"}, {"value": "flash", "description": "fast"}]}]}} if os.path.exists(mark) else {"error": {"code": -32000, "message": "Authentication required"}}
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], **said}), flush=True)
'''


def antigravity(t):
    "Antigravity signed in, refused and not signed in after all; its quota; and a folder added that is, and one that isn't"
    for x in t.sides:
        p = x.root / "bin/agy"
        p.write_text(AGY)
        p.chmod(0o755)
        for d in ("agy-own", "agy-in", "agy-out"):
            (x.root / d).mkdir()
        (x.root / "agy-in/made-up-sign-in").write_text("x")
        x.end()
        # (its own sign-in's a folder here too: only what runs on that one is ever looked for)
        x.env |= {"BAUDE_ANTIGRAVITY": str(p), "BAUDE_ANTIGRAVITY_HOME": str(x.root / "agy-own")}
        x.start()
    ids = [{}, {}]
    over = lambda m: m.get("op") == "accounts" and (m.get("signed_in") is not None or m.get("error"))
    for name, how in (("Work", "ok"), ("Denied", "denied"), ("Nothing", "nothing")):
        for x in t.sides:
            (x.root / "how").write_text(how)
        n = t.new()
        for c in n.conns:
            c.send({"op": "accounts", "what": "sign_in", "provider": "antigravity", "name": name})
        said = [[m for m in _until(c, over, 60) if m.get("op") == "accounts"] for c in n.conns]
        for c, s in zip(n.conns, said):
            if not any(over(m) for m in s):
                t.bad.append(f"{name}, {c.side.name}: it never ended")
        # (whether the CLI's own sign-in has been looked at yet is a matter of the moment)
        n.eq(f"sign-in {name}", *[_ids(s) for s in said], but=["[].antigravity_cli_pending"])
    n = t.new()
    for name, d in (("In", "agy-in"), ("Out", "agy-out")):
        _each(n, "accounts", what="add", provider="antigravity", name=name, home=_at(d))
    for k, g in enumerate(_each(n, "accounts", what="list")):
        ids[k] = {a["name"]: a["id"] for a in g.get("accounts", [])}
    got = _each(n, "accounts", what="usage", provider="antigravity", id=lambda side: ids[t.sides.index(side)].get("Work", "none"))
    if not got[0].get("usage"):
        t.bad.append(f"no quota on the Rust host, which shows nothing: {json.dumps(got[0])[:300]}")
    _each(n, "accounts", what="remove", id=lambda side: ids[t.sides.index(side)].get("Work", "none"))
    _each(n, "accounts", what="list")


def stopped_children(t):
    "a limit stopping two children leaves one timed summary, no failed waits"
    import rig
    work = _added(t)
    for what in ("auto_disable", "auto_resume"):
        _each(t, "accounts", what=what, id=work, on=True)
    children = [t.id(k) for k in ("juniper-0", "juniper-1")]
    parent, trigger = t.id("juniper"), t.id("clock")
    for s in [*children, trigger]:
        _each(t, "accounts", what="use", provider="claude", session=s, id=work)
    for c in t.conns:
        x = c.side
        meta, ask = _watch_children(t, c, parent, children)
        ask(trigger, "Hit the limit")
        rig.wait(lambda: json.loads((x.data / f"sessions/{trigger}.json").read_text()).get("resume_at"), "the limit")
        rig.wait(lambda: not meta().get("waits_on"), "both followers to finish")
        rows = [r["text"] for r in meta().get("reports", [])]
        if x is t.sides[1] and (len(rows) != 1 or not all(k in rows[0] for k in ("seedlings", "frost", "Resumes", "limit"))):
            t.bad.append(f"expected one summary: {rows}")



def finished_child(t):
    "a finished turn followed by a clean agent exit yields one answer and no failure"
    import rig
    _stand_in(t)
    parent, child = t.id("juniper"), t.id("juniper-0")
    for x, c in zip(t.sides, t.conns):
        def meta():
            return json.loads((x.data / f"sessions/{parent}.json").read_text())
        def send(s, text):
            c.ask({"op": "input", "session": s, "msg": {"type": "user", "message": {"role": "user", "content": text}}})
        send(parent, "Wait for the limit")
        rig.wait(lambda: (x.root / "waiting").exists(), "the parent to start")
        # A waiter for this turn and another one attached just before the agent exits.
        for n in (0, 1):
            on = {"session": child, "host": None, "kind": "chat", "text": "Finish cleanly", "offset": 0,
                  "until": time.time() + 300, "notify": True, "key": str(n), "skip": n}
            c.ask({"op": "waits_on", "session": parent, "on": on})
        rig.wait(lambda: len(meta().get("waits_on") or []) >= 2, "both followers")
        time.sleep(2)
        send(child, "Finish cleanly")
        rig.wait(lambda: not meta().get("waits_on"), "both followers to finish")
        rows = [r for r in meta().get("reports", []) if (r.get("sender") or {}).get("session") == child]
        outcomes = [(r["sender"].get("over"), r["text"]) for r in rows]
        if x is t.sides[1] and outcomes != [("finished", "Done")]:
            t.bad.append(f"after clean exit: {outcomes}")


def _watch_children(t, c, parent, children):
    import rig
    x = c.side
    def meta():
        return json.loads((x.data / f"sessions/{parent}.json").read_text())
    def send(s, text="Wait for the limit"):
        c.ask({"op": "input", "session": s, "msg": {"type": "user", "message": {"role": "user", "content": text}}})
        if text == "Wait for the limit":
            rig.wait(lambda: (x.root / "waiting").exists(), "a busy agent", 15)
            (x.root / "waiting").unlink()
    send(parent)
    for s in children:
        if s == t.id("fern"): (x.root / "watch-crash").touch()
        send(s)
        on = {"session": s, "host": None, "kind": "chat", "text": "Wait for the limit", "offset": 0,
              "until": time.time() + 86400, "notify": True, "skip": 0}
        c.ask({"op": "waits_on", "session": parent, "on": on})
    rig.wait(lambda: len(meta().get("waits_on") or []) >= len(children), "the followers", 10)
    time.sleep(2)
    return meta, send


def deliberate_stops(t):
    "stop, archive and delete are quiet, a real agent failure is reported once"
    import rig
    _stand_in(t)
    children = [t.id(k) for k in ("juniper-0", "juniper-1", "juniper-2", "fern")]
    for x, c in zip(t.sides, t.conns):
        meta, send = _watch_children(t, c, t.id("juniper"), children)
        for op, s in zip(("stop", "archive", "delete"), children):
            c.ask({"op": op, "session": s})
        (x.root / "crash").touch()
        rig.wait(lambda: not meta().get("waits_on"), "stops and a real failure", 15)
        reports = [(r["sender"].get("session"), r["sender"].get("over"), r["text"]) for r in meta().get("reports", [])]
        if x is t.sides[1] and (len(reports) != 1 or reports[0][:2] != (children[-1], "failed") or "19" not in reports[0][2]):
            t.bad.append(f"expected only the real failure: {reports}")


def restart_children(t):
    "restart tells a parent once which of its children need attention"
    import rig
    _stand_in(t)
    children = [t.id(k) for k in ("juniper-0", "juniper-1", "juniper-2")]
    for x, c in zip(t.sides, t.conns):
        meta, send = _watch_children(t, c, t.id("juniper"), children)
        x.end()
        p = x.data / f"sessions/{children[-1]}.json"
        p.write_text(json.dumps({**json.loads(p.read_text()), "resume_at": 4070908860}))
        x.start()
        time.sleep(4)
        reports = [r["text"] for r in meta().get("reports", [])]
        reports += [json.dumps(json.loads(line)["message"]) for line in (x.root / "asked.jsonl").read_text().splitlines()[4:]]
        if x is t.sides[1] and (len(reports) != 1 or not all(k in reports[0] for k in ("restart", "seedlings", "frost")) or "title that goes" in reports[0]):
            t.bad.append(f"restart notices: {reports}")


def switched_off_children(t):
    "one manual switch gives one notice, updated as each stopped child gets going again"
    import rig
    work = _added(t)
    children = [t.id(k) for k in ("juniper-0", "juniper-1")]
    for s in children:
        _each(t, "accounts", what="use", provider="claude", session=s, id=work)
    x, c = t.sides[1], t.conns[1]
    meta, send = _watch_children(t, c, t.id("juniper"), children)
    def reports():
        return [r["text"] for r in meta().get("reports", [])]
    c.ask({"op": "accounts", "what": "disable", "id": work(x), "on": True})
    rig.wait(lambda: not meta().get("waits_on"), "the host to stop both children", 15)
    rows = reports()
    if len(rows) != 1 or not all(k in rows[0] for k in ("disabled", "seedlings", "frost", "No automatic resume")):
        t.bad.append(f"manual switch: {rows}")
    c.ask({"op": "accounts", "what": "disable", "id": work(x), "on": False})
    time.sleep(1)
    send(children[0])
    rows = reports()
    if len(rows) != 1 or "seedlings" in rows[0] or "frost" not in rows[0]:
        t.bad.append(f"one child back: {rows}")
    send(children[1])
    if reports():
        t.bad.append(f"both back: {reports()}")
