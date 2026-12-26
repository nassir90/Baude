"""What another person may do here from their own machine: the same asked of Rust's operators host and of ours, each time by
Sam, whose machine (a Rust host of its own, for each) joined by an invitation and is linked straight."""
import json, time

import host, rig

OPERATORS = True
LEVELS = ("none", "baude_read", "host_read", "baude_write", "host_write")
# (each host's own keys, its build, and what other parts give: compared in core.py and access.py)
BUT = ["operator.key", "state.operators[].key", "server"]


def _sam(t, level):
    """Both hosts Ada's, and Sam's machine linked to each. What's said through it, as Sam, to both."""
    exe, template, info = t.sides[0].exe, rig.template(True), None
    info = json.loads((template / "template.json").read_text())
    conns = []
    for x in t.sides:
        x.end()
        x.env = {**x.env, "BAUDE_MESH_ADDRESS": "127.0.0.1"}
        x.start()
        x.first.ask({"op": "operator_set", "name": "Ada"})
        sams = host.Side("Sam's", exe, template, info)
        t.more.append(sams)
        sams.end()
        for f in ("server.json", "mesh-key", "mesh-pins.json", "mesh-seen.json", "links.json"):
            (sams.data / f).unlink(missing_ok=True)
        sams.env = {**sams.env, "BAUDE_MESH_ADDRESS": "127.0.0.1"}
        sams.start()
        sams.first.ask({"op": "operator_set", "name": "Sam"})
        # (its address is looked for once it's up)
        end = time.time() + 15
        while (got := x.first.ask({"op": "operator_invite", "level": level}))["op"] == "error" and time.time() < end:
            time.sleep(0.5)
        joined = sams.first.ask({"op": "operator_join", "code": got.get("code")})
        if joined.get("op") != "operator":
            raise ValueError(f"{x.name}: the invitation: {got}, used: {joined}")
        x.sam = "operator:" + next(o["id"] for o in x.first.ask({"op": "access"})["state"]["operators"] if o["name"] == "Sam")
        x.id = x.first.ask({"op": "hello", "client": "test", "version": 57})["server"]["id"]
        x.sams = sams
        conns.append(_through(x))
    t.conns = [s.first for s in t.sides]
    him = host.Two(t.sides, conns)
    him.bad = t.bad
    n = max(c.n for c in conns)
    for c in conns:
        c.n = n
    return him


def _through(x):
    end = time.time() + 30
    while True:
        c = host.Conn(x.sams)
        got = c.ask({"op": "relay", "to": x.id})
        if got.get("op") == "relayed":
            return c
        c.f.close()
        c.s.close()
        if time.time() > end:
            raise ValueError(f"{x.name}: Sam's machine can't reach it: {got}")
        time.sleep(0.5)


def _gives(t, him, level):
    for x in t.sides:
        x.first.ask({"op": "access_set", "who": x.sam, "level": level})


def _asks(t, s, n):
    """One of each kind there is a rule for."""
    home = "~"
    return [
        ("attach", {"session": s, "live": True}), ("transcript", {"session": s}), ("chat_size", {"session": s}), ("senders", {"session": s}),
        ("rename", {"session": s, "title": f"Named by Sam {n}"}), ("draft_save", {"session": s, "text": f"Sam's words {n}"}), ("archive", {"session": s}), ("unarchive", {"session": s}),
        ("set_cwd", {"session": s, "cwd": home}), ("delete", {"session": "00000000-0000-4000-8000-000000000000"}), ("always_allow", {"session": s, "rule": "Bash(ls:*)"}),
        ("agent_policy_set", {"session": s, "profile": "Read Only"}), ("agent_policy_set", {"session": s, "profile": None}),
        ("access", {}), ("access", {"session": s}), ("access_set", {"who": "operators", "level": "none"}), ("access_set", {"session": s, "who": "operators", "share": "read"}),
        ("access_explain", {}), ("agent_profiles", {}), ("agent_profiles", {"remove": "Nobody's"}),
        ("operator_set", {"name": "Not Sam"}), ("operator_invite", {"level": "none"}), ("restart_status", {}), ("restart", {"do": "pause"}), ("health_seen", {"kind": "oom"}),
        ("list_dir", {"path": home}), ("read_file", {"path": "~/.zshrc"}), ("read_file", {"path": "~/.ssh/id_made_up"}), ("read_file", {"path": "../data/baude/server/access.json"}),
        ("terminal", {"what": "open"}), ("accounts", {"what": "list"}), ("mcp_servers", {}), ("telemetry", {}), ("link", {"where": {"via": "ssh", "dest": "nowhere.test"}}), ("unlink", {"id": "nobody"}),
        ("nonsense", {}),
    ]


def _refusal(m):
    """Whether it was let, or how it was refused: what's answered to one who's let is compared where it's this machine's own user who asks."""
    return {k: m.get(k) for k in ("error", "denied", "detail") if m.get(k) is not None} or "let"


def _refusals(op, got):
    """Rust's and ours. The reference program (06:00, 25 December) tells one who may not write in a chat to rename or archive it
    that they need Host Write; its source since (needs.rs, access.rs `denied_chat`; 08:55) adds that a share would do, as ours."""
    rust, ours = map(_refusal, got)
    if op in ("rename", "archive", "unarchive") and "let" not in (rust, ours) and "Host Write is needed on " in rust.get("detail", "") and "needs to be shared with you" in ours.get("detail", ""):
        ours = {**ours, "detail": rust["detail"]}
    return rust, ours


def let(t):
    "what Sam's let do at each level, and in what words refused"
    him, s = _sam(t, "none"), t.id("plain-0" if "plain-0" in host.IDS else "clock")
    for n, level in enumerate(LEVELS):
        _gives(t, him, level)
        time.sleep(1)
        for op, more in _asks(t, s, n):
            if op == "operator_invite" and level == "host_write":
                continue
            got = [c.ask({"op": op, **more}) for c in him.conns]
            t.eq(f"{level}: {op} {json.dumps(more)[:60]}", *_refusals(op, got))


def seen(t):
    "which chats Sam's told of, by level and by what's shared with him, and how each is said to be his"
    him, s = _sam(t, "none"), t.id("plain-0" if "plain-0" in host.IDS else "clock")

    def listed(what):
        time.sleep(1)
        got = [_through(x).ask({"op": "subscribe", "archived": True}) for x in t.sides]
        t.eq(what, *([{k: c.get(k) for k in ("id", "can", "seen", "operator", "shares")} for c in g.get("sessions", [])] for g in got))
        t.eq(f"{what}: of the host", *(sorted(k for k, v in (g.get("server") or {}).items() if v is not None and k in ("home", "pid", "groups", "heads", "restart", "mesh", "checkout", "id", "name", "operator")) for g in got))
    listed("nothing given")
    for share in ("read", "ask", "write"):
        for x in t.sides:
            x.first.ask({"op": "access_set", "session": s, "who": x.sam, "share": share})
        listed(f"one shared to {share}")
    for level in LEVELS[1:]:
        _gives(t, him, level)
        listed(level)
    for x in t.sides:
        x.first.ask({"op": "access_set", "session": s, "who": x.sam, "share": None})
        x.first.ask({"op": "access_set", "session": s, "only": True})
        x.first.ask({"op": "access_set", "who": x.sam, "level": "baude_read"})
    listed("one that's only for others")


def shared(t):
    "with nothing but a share, what may be done with that chat and with no other"
    him, s, other = _sam(t, "none"), *(t.id(f"plain-{n}" if "plain-0" in host.IDS else ("clock", "scratch")[n]) for n in (0, 1))
    for n, share in enumerate(("read", "ask", "write")):
        for x in t.sides:
            x.first.ask({"op": "access_set", "session": s, "who": x.sam, "share": share})
        time.sleep(1)
        for chat in (s, other):
            for op, more in _asks(t, chat, n)[:13]:
                got = [c.ask({"op": op, **more}) for c in him.conns]
                t.eq(f"{share}, {'that one' if chat == s else 'another'}: {op}", *_refusals(op, got))
