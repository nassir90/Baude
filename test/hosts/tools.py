"""The host's own tools, as a chat's agent has them: the servers it's started with, the rules that let them through, each tool called by
the fake Claude in a chat (TOOL), and as a command in its shell (SHELL)."""
import json, re, select, subprocess, time

import rig

from hosts.chats import _again, _turn
from hosts.policy import _host, _run

# What a chat's told of the Shared docs has their folder's path; what's told besides is compared as it is.
START = re.compile(r"^START cwd=(.*?) argv=(.*)$", re.M)


def _started(side, a="--"):
    """What its last agent (the last given `a`) was started with, its servers apart."""
    where, argv = [x for x in START.findall((side.root / "fake-claude.log").read_text()) if a in x[1]][-1]
    argv = json.loads(argv.replace(str(side.exe), "HOST").replace(str(side.exe.resolve()), "HOST"))
    # (ours alone has its tools in Python: `in_python`)
    argv = [re.sub(r"Your MCP tools are also commands in your shell, .*? in one command(; a tool that asks .*? as the MCP tool)?\.", "THE SHELL'S TOOLS", a) for a in argv]
    argv = [re.sub(r"Your MCP tools also run from your shell, .*?\n- \*\*In Python, import them\*\*: `from baude_tools import .*?\n- \*\*In Bash, .*? lists them\.", "THE SHELL'S TOOLS", a, flags=re.S) for a in argv]
    # (every tool runs from the shell on ours: the reference refuses there those that ask)
    argv = [a.replace("; a tool that asks for approval in this chat only runs as the MCP tool", "") for a in argv]
    # (an option and what it's given on one line, so what differs says which)
    said = []
    for a in argv:
        if a.startswith("--") or not said: said.append([a])
        else: said[-1].append(a)
    out = {"cwd": where, "argv": argv}
    if "--mcp-config" in argv:
        at = argv.index("--mcp-config")
        # (a head's own tools have a token each time)
        out["servers"] = json.loads(re.sub(r'"(?:[0-9a-f]{16}){1,2}"', '"TOKEN"', argv[at + 1]))
        for s in out["servers"]["mcpServers"].values():
            s["env"] = {k: json.loads(v) if v.startswith("{") else v for k, v in s["env"].items()}
        said = [x for x in said if x[0] != "--mcp-config"]
    # (the reference is from before operators: it has no tool to ask who may do what)
    out["argv"] = {x[0]: [a for a in x[1:] if a != "mcp__mesh__access"] for x in said}
    return out


def _said(told):
    """What the agent said and what its tools gave it, in order."""
    out = []
    for m in told:
        msg = m.get("msg", {})
        if msg.get("type") in ("assistant", "user") and isinstance(msg.get("message", {}).get("content"), list):
            for b in msg["message"]["content"]:
                if b.get("type") == "tool_result":
                    c = b["content"]
                    out.append({"error": bool(b.get("is_error")), "gave": [_read(x) for x in c] if isinstance(c, list) else _read(c)})
    return out


def _read(x):
    text = x.get("text") if isinstance(x, dict) else x
    try:
        return json.loads(text)
    except (TypeError, ValueError):
        return x


def _put(t, s, text):
    """Said to a chat on both. (What attach and input answer: hosts/chats.py.)"""
    for c in t.conns:
        c.ask({"op": "attach", "session": s, "live": True})
        c.ask({"op": "input", "session": s, "msg": {"type": "user", "message": {"role": "user", "content": text}}})


def _call(t, s, *lines, but=(), what=None):
    """These lines worked by a chat's agent on both: what each tool gave, compared."""
    _put(t, s, "\n".join(lines))
    got = [_said(_turn(c, s, 60)) for c in t.conns]
    t.eq(what or lines[0].split("{")[0].strip(), *got, but=but)
    return got


def given(t):
    "a chat's, a Bot's and a Bot's chat's agents: the servers they're started with, the rules, and what they're told"
    for who in ("clock", "juniper", "bulbs", "fern"):
        s = t.id(who)
        _put(t, s, "Hello")
        for c in t.conns:
            _turn(c, s)
        t.eq(f"{who}'s agent", *map(_started, t.sides))
    # (Meta: a chat whose head has its app's own tools carried to it)
    got = [c.ask({"op": "start", "prompt": "Hello", "title": "Meta", "cwd": str(side.root / "home"), "app_tools": ["app"], "attach": True}) for c, side in zip(t.conns, t.sides)]
    for c, g in zip(t.conns, got): _turn(c, g["session"]["id"])
    t.eq("Meta's agent", *map(_started, t.sides))
    assert "mesh" in _started(t.sides[1])["servers"]["mcpServers"], "Meta has the mesh's tools"


def _as_app(c, seen, till, seconds=30, holds=False):
    """An app that carries a chat's own tools over its connection, till `till` of what it's been told: `look` says what it was given.
    With `holds`, a call isn't answered: it's given back."""
    end, numbers = time.time() + seconds, {}
    while time.time() < end:
        for m in c.told(0.3):
            seen.append(m)
            if m["op"] != "mcp": continue
            line = json.loads(m["line"])
            if "id" not in line or "method" not in line: continue
            if line["method"] == "tools/call":
                if holds: return m["conn"], line["id"]
                res = {"content": [{"type": "text", "text": "seen " + json.dumps(line["params"]["arguments"], sort_keys=True)}]}
            elif line["method"] == "initialize": res = {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "app", "version": "1"}}
            else: res = {"tools": [{"name": "look", "inputSchema": {"type": "object"}}]}
            c.send({"op": "mcp", "conn": m["conn"], "line": json.dumps({"jsonrpc": "2.0", "id": line["id"], "result": res})})
        if till(seen): return None
    raise ValueError(f"{c.side.name}: not told it in {seconds} s, but {[m.get('op') for m in seen]}")


def _carried(told):
    """What an app's told of its tools' relays, each relay's by itself: its agent's and its shell's are made side by side."""
    relays = {}
    for m in told:
        if m["op"].startswith("mcp"): relays.setdefault(m["conn"], []).append([m["op"], m.get("name"), json.loads(m["line"]) if m.get("line") else None])
    return sorted(relays.values(), key=json.dumps)


def of_its_app(t):
    "a chat's app's own tools: a call carried to it and back; the app gone in one, it fails; one while it's away fails at once; back, it has them again, its late answer is given back to it; the chat deleted, they're let go of"
    over = lambda told: any(m["op"] == "turn_ended" or m.get("msg", {}).get("type") == "result" for m in told)
    say = lambda c, s, text: c.ask({"op": "input", "session": s, "msg": {"type": "user", "message": {"role": "user", "content": text}}})
    got = []
    for c, side in zip(t.conns, t.sides):
        said, app, seen = {}, type(c)(side), []
        app.ask({"op": "hello", "client": "test", "version": 1})
        s = app.ask({"op": "start", "prompt": 'TOOL app look {"at": "the lamp"}', "title": "Its app's", "cwd": str(side.root / "home"), "app_tools": ["app"], "attach": True})["session"]["id"]
        _as_app(app, seen, over)
        said["a call"], said["carried"] = _said(seen), _carried(seen)
        c.ask({"op": "attach", "session": s, "live": True})
        c.told(1)
        say(c, s, 'TOOL app look {"at": "the harbour"}')
        conn, asked = _as_app(app, [], lambda told: False, holds=True)
        app.s.close()
        app.f.close()
        said["gone in one"] = _said(_turn(c, s, 30))
        say(c, s, 'TOOL app look {"at": "the quay"}')
        said["while it's away"] = _said(_turn(c, s, 30))
        app, seen = type(c)(side), []
        app.ask({"op": "hello", "client": "test", "version": 1})
        app.ask({"op": "attach", "session": s, "app_tools": True, "live": True})
        seen += app.told(1)
        app.send({"op": "mcp", "conn": conn, "line": json.dumps({"jsonrpc": "2.0", "id": asked, "result": {"content": []}})})
        seen += app.told(1)
        said["back"] = _carried(seen)
        say(c, s, 'TOOL app look {"at": "the lamp again"}')
        more = []
        _as_app(app, more, over)
        said["and a call"] = _said(more)
        app.told(1)
        c.ask({"op": "delete", "session": s})
        said["deleted"] = _carried(app.told(3))
        got.append(said)
    for k in got[0]: t.eq(k, got[0][k], got[1][k])
    assert "the lamp" in str(got[1]["a call"]) and "isn't connected" in str(got[1]["gone in one"]) and "isn't connected" in str(got[1]["while it's away"]), got[1]
    assert "mcp_late" in str(got[1]["back"]) and "again" in str(got[1]["and a call"]), got[1]


def called(t):
    "a tool of a chat's own called by its agent; one its server hasn't; one of the mesh's by a Bot's"
    _call(t, t.id("clock"), 'TOOL chat shared_docs {"action": "list"}', 'TOOL chat read_ask {"ask": "nothing"}')
    # (its models: Info's, the accounts')
    _call(t, t.id("juniper"), "TOOL mesh hosts {}", but=["[].gave[][].models"])


def in_the_shell(t):
    "its tools as commands in its shell: one that runs, one that isn't there, help, arguments"
    s = t.id("juniper")
    _call(t, s, "SHELL ls $BAUDE_AGENT_DIR/bin | grep -v -e mesh__access -e mesh__archive_chats | xargs echo", what="the commands there are")
    _call(t, s, "SHELL mcp__chat__shared_docs '{\"action\": \"list\"}'", "SHELL mcp__chat__shared_docs --action list", "SHELL mcp__chat__read_ask --help",
          "SHELL mcp__chat__read_ask bare", "SHELL mcp__chat__read_ask --ask nothing")
    # (gone with its agent)
    dirs = [json.loads(json.dumps(x)) for x in ([str(p) for p in (side.root / "run/agents").iterdir()] for side in t.sides)]
    t.eq("its folder", *([re.sub(r".*/", "", d) for d in x] for x in dirs))
    t.ask("stop", session=s)
    for c in t.conns:
        c.told(4)
    t.eq("folders left", *(len(list((side.root / "run/agents").iterdir())) for side in t.sides))


def in_python(t):
    "its tools imported in Python: one for each command, JSON parsed, arguments by name or as a dict and longer than a command's can be, one that is asked about as the MCP tool, and failures raised (ours alone: the reference has none)"
    c, log = _host(t)
    script = t.sides[1].root / "home/ask.py"
    script.write_text("""import os, baude_tools as b
from baude_tools import mcp__mesh__hosts, mcp__chat__shared_docs, ToolError
def tried(f, *a, **k):
    try: return f(*a, **k)
    except ToolError as e: return f"ToolError {e}"
print("same", sorted(os.listdir(os.environ["BAUDE_AGENT_DIR"] + "/bin")) == [n for n in dir(b) if n.startswith("mcp__")])
print("hosts", type(mcp__mesh__hosts()).__name__, "name" in mcp__mesh__hosts()[0])
print("both", mcp__chat__shared_docs(action="list") == mcp__chat__shared_docs({"action": "list"}))
print("asked", "ToolError" not in str(tried(b.mcp__mesh__call_op, op="list_dir", args={"path": os.path.dirname(__file__)})) and "ask.py" in str(tried(b.mcp__mesh__call_op, op="list_dir", args={"path": os.path.dirname(__file__)})), tried(b.mcp__mesh__call_op, op="nothing"))
print("failed", tried(b.mcp__chat__read_ask, ask="nothing"))
print("long", tried(b.mcp__chat__read_ask, ask="x" * 300000)[:9])
print("none", hasattr(b, "mcp__mesh__nothing"))
""")
    c.ask({"op": "attach", "session": (s := t.id("juniper")), "live": True})
    c.ask({"op": "input", "session": s, "msg": {"type": "user", "message": {"role": "user", "content": f"SHELL python3 {script}"}}})
    said, end = "", time.time() + 40
    while time.time() < end and "(exit" not in said:
        said += json.dumps(c.told(0.5))
    for want in ("same True", "hosts list True", "both True", "asked True ToolError mcp__mesh__call_op", "failed ToolError mcp__chat__read_ask", "long ToolError", "none False", "(exit 0)"):
        assert want in said, f"{want!r} isn't in what it said: {re.findall(r'same .{0,1500}', said)[:1] or said[-1500:]}"


def held(t):
    "a chat under a policy has its tools as Claude calls them, and none in its shell (ours alone: the reference is from before policies)"
    c, log = _host(t)
    s = t.id("clock")
    _, start = _run(c, log, s, "hello")
    t.eq("with no policy", [True, True], ["ENV BAUDE_AGENT_DIR=" in start, "chat-tools" in start])
    c.ask({"op": "agent_policy_set", "session": s, "profile": "Workspace"})
    _, start = _run(c, log, s, "again")
    t.eq("with one", [False, True], ["ENV BAUDE_AGENT_DIR=" in start, "chat-tools" in start])
    t.eq("no folder of commands left", [], [p.name for p in (t.sides[1].root / "run/agents").iterdir()])


def _new_ids(g):
    """The ids a tool's answer gives of what it made."""
    if not isinstance(g, dict): return []
    run = g.get("run") if isinstance(g.get("run"), dict) else {}
    return [i for i in (g.get("ask"), run.get("id"), g.get("id") if "runtime" in g else None, g.get("id") if "status" in g else None) if isinstance(i, str)]


def _with_saved_usage(side, subscriptions):
    """Rust only reports provider reads. Expect its saved windows as well when the cache is empty."""
    path = side.data / "usage_seen.json"
    seen = json.loads(path.read_text()) if path.exists() else {}
    out = []
    for row in subscriptions:
        key = row["id"] or ("" if row["provider"] == "claude" else row["provider"])
        windows = seen.get(key, {})
        if windows and not row["usage"]:
            last = round(max(v["seen"] for v in windows.values()))
            usage = []
            for name, v in sorted(windows.items()):
                reset = v.get("resets")
                over = reset is not None and reset <= time.time()
                u = {"window": name, "percent": 0 if over else v["percent"], "read": last}
                if reset and not over:
                    u["resets"] = reset
                usage.append(u)
            row = {**row, "usage": usage}
        out.append(row)
    return out


def _tools(t, chat, *calls, but=(), what=None, seconds=25):
    """Tools called one after another in a chat on both hosts: each (server, tool, input), its input made for a side where it's a function
    of what that side's earlier calls gave, or a list of each side's. What each gave, for each side; and compared, each ask's id as one."""
    s = t.id(chat)
    out, asks = [], ({}, {})
    for server, tool, given in calls:
        got = []
        for k, c in enumerate(t.conns):
            line = f"TOOL {server} {tool} " + json.dumps(given([o[k] for o in out]) if callable(given) else given[k] if isinstance(given, list) else given)
            c.ask({"op": "attach", "session": s, "live": True})
            c.ask({"op": "input", "session": s, "msg": {"type": "user", "message": {"role": "user", "content": line}}})
            try:
                got.append(_said(_turn(c, s, seconds)))
            except ValueError:
                got.append(f"no end in {seconds} s: {line}")
                c.ask({"op": "stop", "session": s})
                c.told(2)
        gave = [g[-1]["gave"] if isinstance(g, list) and g else None for g in got]
        gave = [g[0] if isinstance(g, list) and len(g) == 1 else g for g in gave]
        for k, g in enumerate(gave):
            for i in _new_ids(g): asks[k].setdefault(i, f"id-{len(asks[k])}")
        same = []
        for k, g in enumerate(got):
            text = json.dumps(g)
            for i, name in asks[k].items(): text = text.replace(i, name)
            same.append(json.loads(text))
        if tool == "subscriptions" and isinstance(same[0], list) and same[0] and not same[0][0]["error"]:
            for host in same[0][0]["gave"][0]:
                if "subscriptions" in host:
                    host["subscriptions"] = _with_saved_usage(t.sides[0], host["subscriptions"])
        t.eq(f"{what or chat}: {tool} {json.dumps(given)[:60] if isinstance(given, dict) else ''}", *same, but=but)
        out.append(gave)
    return out


def asked_in_chat(t):
    "a chat asks its person, words its ask anew, reads and takes it back; its answer is its next turn; another's ask isn't its own"
    ask = {"title": "Paint the lantern room", "body": "Which **colour**?", "buttons": ["Blue", {"label": "White", "style": "secondary"}], "form": [{"name": "coats", "type": "number", "default": 2}]}
    first = lambda got: {"ask": got[0]["ask"]}
    made = _tools(t, "clock", ("chat", "ask_user", ask), ("chat", "read_ask", first), ("chat", "revise_ask", lambda got: {"ask": got[0]["ask"], "body": "Which colour, *inside*?"}),
                  ("chat", "reply_ask", lambda got: {"ask": got[0]["ask"], "text": "It has to dry by Monday."}), ("chat", "read_ask", first))
    ids = [x["ask"] for x in made[0]]
    # (another chat's)
    _tools(t, "bulbs", ("chat", "read_ask", [{"ask": i} for i in ids]), what="another's")
    # (its host started again meanwhile: the ask's still its own)
    for n, side in enumerate(t.sides): t.conns[n] = _again(side, lambda data: None)
    for c, i in zip(t.conns, ids):
        c.ask({"op": "attach", "session": t.id("clock"), "live": True})
        c.ask({"op": "inbox_press", "ask": i, "button": 1, "values": {"coats": 3}})
    t.eq("its answer, in its chat", *([m["msg"]["message"]["content"] for m in _turn(c, t.id("clock"), 40) if m.get("msg", {}).get("type") == "user"] for c in t.conns))
    _tools(t, "clock", ("chat", "read_ask", [{"ask": i} for i in ids]), what="answered")
    # (written to in its thread, it may say something back there)
    again = [x["ask"] for x in _tools(t, "clock", ("chat", "ask_user", ask), what="another")[0]]
    for c, i in zip(t.conns, again): c.ask({"op": "inbox_say", "ask": i, "text": "Which side?"}); _turn(c, t.id("clock"), 40)
    _tools(t, "clock", ("chat", "reply_ask", [{"ask": i, "text": "The **seaward** one."} for i in again]), ("chat", "read_ask", [{"ask": i} for i in again]), what="written to")
    _tools(t, "clock", ("chat", "ask_user", ask), ("chat", "withdraw_ask", first), ("chat", "read_ask", first), what="taken back")
    _tools(t, "clock", ("chat", "ask_user", {**ask, "wait_s": 1}), ("chat", "ask_user", {"body": "No buttons", "buttons": []}), ("chat", "autofix", {}), what="refused")


def shared_pages(t):
    "the shared docs, listed, read and written by a chat's tool"
    _tools(t, "clock", ("chat", "shared_docs", {"action": "list"}), ("chat", "shared_docs", {"action": "read", "path": "Home.md"}), ("chat", "shared_docs", {"action": "write", "path": "Paint/Colours.md", "text": "# Colours\n\nBlue.\n"}),
           ("chat", "shared_docs", {"action": "read", "path": "Nothing.md"}), ("chat", "shared_docs", {"action": "read", "path": "../x.md"}))


def the_mesh(t):
    "a Bot's tools for the mesh: its hosts, chats, a chat read, a Bot's docs, subscriptions, any op"
    clock = t.id("clock")
    _tools(t, "juniper", ("mesh", "read_chat", {"session": clock}), ("mesh", "read_chat", {"session": clock, "last": 2}),
           ("mesh", "read_chat", {"session": "nobody"}), ("mesh", "bot_docs", {"action": "list"}), ("mesh", "bot_docs", {"action": "read", "path": "Home.md"}),
           ("mesh", "call_op", {"op": "ping", "args": {}}), ("mesh", "call_op", {"op": "nothing"}))
    # (Codex's own models are Info's to list, not the tool's)
    _tools(t, "juniper", ("mesh", "subscriptions", {}), but=["[].gave[][].subscriptions[].models[]", "[].gave[][].subscriptions[].models"])


def searched(t):
    "every chat searched by a Bot's tool"
    # (it finds its own words too, said at another time on each, after more or less)
    _tools(t, "juniper", ("mesh", "search_chats", {"query": "lamp"}), seconds=60, but=["[].gave[].hits[].offset", "[].gave[].hits[].at"])


def told_and_answered(t):
    "a Bot writes to a chat and waits for its answer; writes to nobody, and to itself"
    clock = t.id("clock")
    _tools(t, "juniper", ("mesh", "message_chat", {"session": clock, "text": "Which lamp is lit?", "timeout_s": 20}), ("mesh", "message_chat", {"session": "nobody", "text": "Hello"}),
           ("mesh", "message_chat", {"session": t.id("juniper"), "text": "Hello"}))
    t.eq("whom from", *(_senders(side, clock) for side in t.sides))


def told_after(t):
    "a Bot's chat writes to a chat and goes on; the chat's answer is sent to it once it's there, as that chat's words"
    _left(t, "fern", "message_chat", {"session": t.id("clock"), "text": "WORK 2", "wait": False, "notify": True})


def _left(t, chat, tool, given):
    """A tool that leaves another chat to it, and what the host itself sends the chat once that's done; whom it's said to be from. What the tool gave, on each."""
    s, out, came = t.id(chat), [], []
    for c in t.conns:
        c.ask({"op": "attach", "session": s, "live": True})
        c.ask({"op": "input", "session": s, "msg": {"type": "user", "message": {"role": "user", "content": f"TOOL mesh {tool} " + json.dumps(given)}}})
        told, end = [], time.time() + 25
        while time.time() < end and not any(m.get("msg", {}).get("type") == "_said" for m in told): told += c.told(0.5)
        said = _said(told)
        out.append(said[0]["gave"][0] if said else None)
        came.append([m["msg"]["message"]["content"] for m in told if m.get("msg", {}).get("type") == "_said"])
    t.eq(f"{tool}", *out)
    t.eq("told of its end", *came)
    t.eq("whom from", *(_senders(side, s) for side in t.sides))
    return out


def _senders(side, s):
    p = side.data / f"senders/{s}.json"
    return sorted(json.loads(p.read_text()).values(), key=json.dumps) if p.exists() else None


def begun_by_a_bot(t):
    "a chat started by a Bot: under it, its answer waited for; those that can't be"
    said = _tools(t, "juniper", ("mesh", "start_session", {"prompt": "Count the lamps", "title": "Lamps", "timeout_s": 20}),
                  ("mesh", "start_session", {"prompt": "x", "model": "no-such-model"}), ("mesh", "start_session", {"prompt": "x", "host": "nowhere"}), ("mesh", "start_session", {"prompt": "x", "cwd": "/no/such/folder"}))
    _begun(t, said[0])


def _begun(t, said):
    if all(isinstance(x, dict) and "session" in x for x in said):
        t.eq("the chat it started", *(_meta(side, x["session"]) for side, x in zip(t.sides, said)))
    else:
        t.eq("started", {"session": 1}, said)


def begun_and_left(t):
    "a chat started by a Bot and left to it: its answer's sent to the Bot"
    _begun(t, _left(t, "fern", "start_session", {"prompt": "WORK 2", "wait": False, "notify": True}))


def begun_and_asking(t):
    "a chat started by a Bot and left to it, which asks its user something: the Bot's told once, and again at its end"
    said = _left(t, "fern", "start_session", {"prompt": "please ask", "title": "Lamps", "wait": False, "notify": True})
    for c, x in zip(t.conns, said):
        a = c.ask({"op": "attach", "session": x["session"], "live": True})["asks"][0]
        c.ask({"op": "input", "session": x["session"], "msg": {"type": "control_response", "response": {"subtype": "success", "request_id": a["request_id"], "response": {"behavior": "allow", "updatedInput": a["request"]["input"]}}}})
    ends = []
    for c in t.conns:
        told, end = [], time.time() + 25
        while time.time() < end and not any(m.get("msg", {}).get("type") == "_said" for m in told): told += c.told(0.5)
        ends.append([m["msg"]["message"]["content"] for m in told if m.get("msg", {}).get("type") == "_said"])
    t.eq("and of its end", *ends)
    if not ends[1]: t.bad.append("ours: not told of its end")
    t.eq("whom from", *(_senders(side, t.id("fern")) for side in t.sides))


def on_a_subscription(t):
    "a Bot sees a subscription added by its person, and starts a chat on it by its name; one there isn't"
    from hosts.accounts import _added
    own = [(side.root / "bin/claude").resolve() for side in t.sides]
    texts = [p.read_text() for p in own]
    work = _added(t)
    # (what's used of the host's own is read, then in the list)
    for c in t.conns: c.ask({"op": "accounts", "what": "usage", "id": "", "provider": "claude"})
    for side, p, text in zip(t.sides, own, texts): (side.root / "bin/claude").write_text(text)
    seen = _tools(t, "juniper", ("mesh", "subscriptions", {}), but=["[].gave[][].subscriptions[]"])[0]
    plain = [[{k: "Work's" if v == work(side) else v for k, v in y.items() if k != "models"} for y in x[0]["subscriptions"]] for side, x in zip(t.sides, seen)]
    plain[0] = _with_saved_usage(t.sides[0], plain[0])
    t.eq("subscriptions", *plain, but=["[].usage[].read"])
    if [u["percent"] for u in plain[1][0]["usage"]] != [97.4, 12]: t.bad.append(f"ours: what's used: {plain[1][0]}")
    said = _tools(t, "juniper", ("mesh", "start_session", [{"prompt": "Hello", "title": "Lamps", "account": work(side), "timeout_s": 20} for side in t.sides]), ("mesh", "start_session", {"prompt": "x", "account": "nobody"}))[0]
    on = lambda side, x: json.loads((side.data / f"sessions/{x['session']}.json").read_text()).get("profiles", {}).get("claude") == work(side)
    t.eq("on the one it was given", True, on(t.sides[0], said[0])); t.eq("on the one it was given", True, on(t.sides[1], said[1]))
    # (by its name, as the tool says it may: ours alone, the Rust host takes its id only)
    c, s = t.conns[1], t.id("juniper")
    c.ask({"op": "input", "session": s, "msg": {"type": "user", "message": {"role": "user", "content": 'TOOL mesh start_session {"prompt": "Hello", "title": "Lamps", "account": "Work", "timeout_s": 20}'}}})
    if not on(t.sides[1], _said(_turn(c, s, 25))[0]["gave"][0]): t.bad.append("ours: not on the one it named")


class _Outside:
    """The host's program as the MCP server an agent outside the apps starts (baude-mcp)."""

    def __init__(self, side):
        at = str(side.first.s.getpeername())
        self.p = subprocess.Popen(list(map(str, rig.boxed(side.root, [side.exe, "mcp", "--socket", at, "--name", "Ada's agent"]))), env=side.env, cwd=side.env["HOME"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        self.n, self.came = 0, {}

    def say(self, method, **params):
        self.n += 1
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.n, "method": method, "params": params}) + "\n"); self.p.stdin.flush()
        return self.n

    def got(self, n, seconds=20):
        end = time.time() + seconds
        while n not in self.came and time.time() < end:
            if select.select([self.p.stdout], [], [], 0.5)[0]:
                m = json.loads(self.p.stdout.readline()); self.came[m["id"]] = m
        m = self.came.get(n, "nothing")
        r = m.get("result") if isinstance(m, dict) else None
        return {"error": bool(r.get("isError")), "gave": [_read(x) for x in r["content"]]} if r and "content" in r else m

    def end(self):
        self.p.stdin.close()
        try: return self.p.wait(10)
        except subprocess.TimeoutExpired: self.p.kill(); return "didn't end"


def outside(t):
    "an agent outside the apps: the tools it's told of, the mesh's called, Record's notebooks read, an edit proposed, worded anew and taken back; several calls at once, one of them taken back"
    from hosts.notes import _store
    _store(t)
    each = [_Outside(side) for side in t.sides]
    try:
        t.eq("begun", *(o.got(o.say("initialize", protocolVersion="2025-06-18")) for o in each))
        # (the reference is from before operators: it has no tool to ask who may do what)
        t.eq("its tools", *([{**x, "description": x["description"].replace(": never through Bash", "")} for x in o.got(o.say("tools/list"))["result"]["tools"] if x["name"] not in ("access", "chats", "archive_chats")] for o in each))
        def call(tool, *given):
            got = [o.got(o.say("tools/call", name=tool, arguments=given[k] if len(given) > 1 else given[0])) for k, o in enumerate(each)]
            # (each host makes its own id for an edit)
            t.eq(f"{tool} {json.dumps(given[0])[:60]}", *(json.loads(re.sub(r"\b(?=[0-9a-f]*\d)[0-9a-f]{10}\b", "ID", json.dumps(g))) for g in got))
            return got
        call("nothing", {}); call("list_notebooks", {}); call("list_pages", {"notebook": "field notes"}); call("read_page", {"notebook": "field notes", "page": "home"}); call("read_page", {"notebook": "field notes", "page": "nowhere"})
        made = call("propose_edit", {"notebook": "field notes", "page": "home", "old_text": "", "new_text": "The lamp is lit."})
        ids = [m["gave"][0]["id"] if isinstance(m["gave"][0], dict) and "id" in m["gave"][0] else None for m in made]
        call("list_edits", {"notebook": "field notes"})
        call("revise_edit", *({"notebook": "field notes", "id": i, "new_text": "The lamp is out."} for i in ids))
        call("withdraw_edit", *({"notebook": "field notes", "id": i} for i in ids))
        call("list_edits", {"notebook": "field notes"})
        # (a wait on a chat, a quick one meanwhile, and the wait taken back: it's never answered, and the server ends when it's told no more)
        took = []
        for o in each:
            slow = o.say("tools/call", name="message_chat", arguments={"session": t.id("clock"), "text": "please work 8", "timeout_s": 60})
            began = time.time(); quick = o.got(o.say("tools/call", name="hosts", arguments={})); quick_s = time.time() - began
            o.p.stdin.write(json.dumps({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": slow}}) + "\n"); o.p.stdin.flush()
            took.append(["error" in quick and quick["error"], quick_s < 6, o.got(slow, 12)])
        t.eq("one at once, one taken back", *took); t.eq("ours", [False, True, "nothing"], took[1])
    finally:
        t.eq("ended", *(o.end() for o in each))


def many_chats(t):
    "thousands of chats, megabytes of a listing, looked through by a tool: no slower than the Rust host's"
    s = t.id("clock")
    for n, side in enumerate(t.sides):
        def more(data):
            one = json.loads((data / f"sessions/{s}.json").read_text())
            for i in range(4000):
                id = f"aaaaaaaa-0000-4000-8000-{i:012d}"
                (data / f"sessions/{id}.json").write_text(json.dumps({**one, "id": id, "title": f"Lamp {i}", "path": None, "cli_id": None, "bot": None}))
        t.conns[n] = _again(side, more)
    took, size = [], []
    for c, side in zip(t.conns, t.sides):
        c.s.settimeout(60)
        size.append(len(json.dumps(c.ask({"op": "subscribe"}))))
        o = _Outside(side)
        try:
            o.got(o.say("initialize")); each = []
            for _ in range(3):
                began = time.time(); got = o.got(o.say("tools/call", name="chats", arguments={}), 60); each.append(time.time() - began)
            took.append(min(each)); print(f"   {side.name}: {size[-1] / 1e6:.1f} MB, {min(each):.2f} s, {len(json.dumps(got))} said")
        finally: o.end()
    if took[1] > max(2, 2 * took[0]): t.bad.append(f"ours takes {took[1]:.1f} s, the Rust host's {took[0]:.1f}")


def made_a_bot(t):
    "a chat made a Bot while its agent's there: it has a Bot's tools at its next message"
    s = t.id("clock")
    _put(t, s, "Hello")
    for c in t.conns: _turn(c, s)
    before = _started(t.sides[1])["servers"]["mcpServers"]
    for c in t.conns: c.ask({"op": "bot", "session": s, "bot": {"name": "Ada"}})
    _tools(t, "clock", ("mesh", "tasks", {}))
    t.eq("its agent", *(_started(side, "--mcp-config") for side in t.sides))
    t.eq("the mesh's, before and after", [False, True], ["mesh" in before, "mesh" in _started(t.sides[1], "--mcp-config")["servers"]["mcpServers"]])


def decided_by_a_script(t):
    "a script's questions put to a decider, one it hasn't, and one that isn't there (ours alone: the Rust host finds the SDK in a checkout only)"
    from hosts.accounts import _models
    c, s = t.conns[1], t.id("juniper")
    with _models() as at:
        c.ask({"op": "deciders", "what": "add", "name": "Seeing", "url": f"{at}/seeing/v1"})
        script = ("import baudetask\nq = baudetask.choice('Is it spam?', {'yes': 'it is', 'no': \"it isn't\"})\nd = baudetask.decide('Hello', {'spam': q})['spam']\nbaudetask.say(repr(d))\n"
                  "try: baudetask.decide('Hello', q, model='nobody')\nexcept Exception as e: baudetask.say(type(e).__name__, e)\nbaudetask.say([x['name'] for x in baudetask.deciders()])\n")
        c.ask({"op": "attach", "session": s, "live": True})
        c.ask({"op": "input", "session": s, "msg": {"type": "user", "message": {"role": "user", "content": "TOOL mesh inline_task " + json.dumps({"script": script, "runtime": "python", "wait": True})}}})
        got = _said(_turn(c, s, 40))[0]["gave"][0]
        t.eq("said", ["Decision(choice='no', confidence=None)", "DecisionUnavailable Workshop has no decider named nobody", "['Seeing']"], [x["text"] for x in got["log"]])


def begun_by_a_run(t):
    "chats a run of a Bot's starts: under its Bot and with the run; what one asks its user waits past a minute, answered it goes on; the run says what each said, and one started with another's word for it is refused"
    s = t.id("juniper")
    runs = [x["run"]["id"] for x in _tools(t, "juniper", ("mesh", "inline_task", {"script": "echo $BAUDE_TASK_TOKEN $BAUDE_SPAWNED_BY; sleep 100", "runtime": "shell", "wait": False}), but=[*RUNS, "[].gave[].log[]"])[0]]
    def log(c, run): return c.ask({"op": "task_run", "session": s, "run": run})
    end = time.time() + 10
    while time.time() < end and not all(log(c, r)["log"] for c, r in zip(t.conns, runs)): time.sleep(0.2)
    words = [log(c, r)["log"][0]["text"].split() for c, r in zip(t.conns, runs)]
    t.eq("whose the run is", *(w[1] for w in words))
    home = str(t.sides[0].root / "home")
    def start(k, prompt, **more):
        return t.conns[k].ask({"op": "start", "prompt": prompt, "title": prompt, "mode": "default", "attach": False, "answers": False, "cwd": home.replace(str(t.sides[0].root), str(t.sides[k].root)), "spawned_by": words[k][1],
                               "task_run": {"run": runs[k], "token": words[k][0]}, **more})
    t.eq("not its word", *(start(k, "Hello", task_run={"run": runs[k], "token": "x"}) for k in (0, 1)))
    quick, asks = [[start(k, p)["session"]["id"] for k in (0, 1)] for p in ("Count the lamps", "please ask, ASK")]
    look = lambda c, i: c.ask({"op": "attach", "session": i})
    time.sleep(4)
    state = lambda ids: [{"asks": len(x["asks"]), **{k: x["session"].get(k) for k in ("state", "spawned_by", "task_run", "title")}} for x in (look(c, i) for c, i in zip(t.conns, ids))]
    for ids, run in ((quick, runs), (asks, runs)): t.eq("a chat of the run's", *(json.loads(json.dumps(x).replace(r, "RUN")) for x, r in zip(state(ids), runs)))
    time.sleep(62)
    t.eq("asks after a minute", *(json.loads(json.dumps(x).replace(r, "RUN")) for x, r in zip(state(asks), runs)))
    t.eq("the run", *(json.loads(json.dumps([log(c, r)["run"].get("chats"), sorted(({k: v for k, v in x.items() if k != "at"} for x in log(c, r)["log"][1:]), key=lambda x: x.get("session") == b)]).replace(a, "QUICK").replace(b, "ASKS")) for c, r, a, b in zip(t.conns, runs, quick, asks)))
    if [x["asks"] for x in state(asks)] != [1, 1]: t.bad.append("its ask didn't wait")


def data_by_a_script(t):
    "a script's queries of a database: read, one that fails, and what's more than a reading refused (ours alone: the Rust host finds the SDK in a checkout only)"
    from hosts.machine import STAND_IN, _change, _made_docker
    _change(t, lambda home: _made_docker(home, STAND_IN))
    c, s = t.conns[1], t.id("juniper")
    script = ("import baudetask, json\nfrom baudetask import db, docker\ndef tried(f, *a, **k):\n    try: baudetask.say(json.dumps(f(*a, **k)))\n    except Exception as e: baudetask.say(type(e).__name__, e)\n"
              "at = dict(server='harbour-db', database='tides')\ntried(db.servers)\ntried(db.query, sql='select * from lamps', **at)\ntried(db.query, sql='select * from broken', **at)\ntried(db.query, sql='select 1; drop table lamps', **at)\n"
              "tried(db.query, sql=\"select pg_terminate_backend(1)\", **at)\n")
    c.ask({"op": "attach", "session": s, "live": True})
    c.ask({"op": "input", "session": s, "msg": {"type": "user", "message": {"role": "user", "content": "TOOL mesh inline_task " + json.dumps({"script": script, "runtime": "python", "wait": True})}}})
    got = _said(_turn(c, s, 40))[0]["gave"][0]
    said = [x["text"] for x in got["log"]]
    t.eq("said", ["harbour-db", "North", ["Refused databases: A query is one statement, with no ; in it", "Refused databases: Queries can't call pg_terminate_backend"]],
         [json.loads(said[0])[1]["container"], json.loads(said[1])[0]["name"], said[3:]])
    if not said[2].startswith("Refused databases: ") or "broken" not in said[2]: t.bad.append(f"one that fails: {said[2]}")


def clusters_by_a_script(t):
    "a script at this machine's clusters and containers: listed, read, a command run in one that takes longer than an answer's waited for, one stopped and started, one deleted, what isn't there refused (ours alone: the Rust host finds the SDK in a checkout only)"
    c, s = t.conns[1], t.id("juniper")
    script = """import baudetask, json
from baudetask import docker, kube
from baudetask_sdk import client
say = lambda *x: baudetask.say(json.dumps(x))
def tried(f, *a, **k):
    try: say("no error", f(*a, **k))
    except Exception as e: say(type(e).__name__, bool(str(e)))
def slowly(f, *a, **k):
    waits, client.WAIT_S = client.WAIT_S, 2
    try: return f(*a, **k)
    finally: client.WAIT_S = waits
say([x.name for x in kube.contexts()])
pods = kube.pods(context="harbour")
p = next(x for x in pods if x.status == "Running")
say(len(pods) > 100, len(kube.pods(context="harbour", namespace=p.namespace)) < len(pods), p.host == baudetask.host()["id"] if callable(getattr(baudetask, "host", None)) else True)
say(p.name in kube.get(p), len(kube.logs(p, tail=5).splitlines()))
got = kube.exec(p, ["echo", "lamp"]); say(got.text, got.status)
got = slowly(kube.exec, p, ["sleep", "5"], timeout=20); say(got.text, got.status)
got = slowly(kube.exec, p, ["sleep", "9"], timeout=1); say(bool(got.status))
say(bool(kube.delete(p)), p.name in [x.name for x in kube.pods(context="harbour", namespace=p.namespace) if x.status == "Running"])
tried(kube.pods, context="nowhere")
d = docker.ps()[0]
say([x.name for x in docker.contexts()], len(docker.containers()) > len(docker.ps()), len(docker.images()) > 0)
say(d.name in docker.inspect(d), len(docker.logs(d, tail=3).splitlines()))
got = docker.exec(d, ["echo", "rope"]); say(got.text, got.status)
got = slowly(docker.exec, d, ["sleep", "5"], timeout=20); say(got.text, got.status)
docker.stop(d); say(d.name in [x.name for x in docker.ps()])
docker.start(d); say(d.name in [x.name for x in docker.ps()])
tried(docker.inspect, page="containers", id="nothing")
"""
    c.ask({"op": "attach", "session": s, "live": True})
    c.ask({"op": "input", "session": s, "msg": {"type": "user", "message": {"role": "user", "content": "TOOL mesh inline_task " + json.dumps({"script": script, "runtime": "python", "wait": True})}}})
    got = _said(_turn(c, s, 80))[0]["gave"][0]
    said = [json.loads(x["text"]) if x["kind"] == "say" else x["text"] for x in got["log"]]
    # (docker says three lines of each of the two it writes to)
    t.eq("said", [[["harbour", "cliff", "fogbound", "slice-10", "slice-2", "Prod"]], [True, True, True], [True, 5], ["lamp\n", 0], ["", 0], [True], [True, False], ["Refused", True],
                  [["harbour", "quiet", "away"], True, True], [True, 6], ["rope\n", 0], ["", 0], [False], [True], ["Refused", True]], said)


def _meta(side, s):
    m = json.loads((side.data / f"sessions/{s}.json").read_text())
    return {k: v for k, v in m.items() if k not in ("context", "usage", "cost", "created", "start_key")}


def tasks_by_tool(t):
    "a Bot sets a task, looks at it, runs it, reads its run and takes it away"
    it = lambda got: {"id": got[0]["id"]}
    _tools(t, "juniper", ("mesh", "set_task", {"name": "Lamps", "script": "print(1 + 1)\n"}), ("mesh", "tasks", {}), ("mesh", "task", lambda got: {**it(got), "script": True}),
           ("mesh", "run_task", lambda got: {"id": got[0]["id"], "wait": True}), ("mesh", "task_run", lambda got: {"run": got[3]["run"]["id"]}), ("mesh", "set_task", lambda got: {**it(got), "delete": True}), ("mesh", "task", it), but=RUNS)


def run_once(t):
    "a script run once by a Bot, one that asks it something, the SDK's reference, an answer to a run that isn't there"
    ask = "import baudetask\nbaudetask.say('Off')\nr = baudetask.ask('Which lamp?', form=[{'name': 'lamp', 'type': 'text'}])\nbaudetask.say('It was ' + r['lamp'])\n"
    _tools(t, "juniper", ("mesh", "inline_task", {"script": "echo hello; exit 3", "runtime": "shell", "wait": True}), ("mesh", "task_sdk", {}), ("mesh", "task_sdk", {"topic": "browser"}),
           ("mesh", "answer_task", {"run": "nothing", "answer": "x"}), but=RUNS)


def asked_by_a_script(t):
    "a Python script finds baudetask on a host with no checkout, asks its Bot, and goes on with the answer (ours alone: the Rust host finds it in a checkout only)"
    ask = ("import baudetask, json, os\nbaudetask.say('Off')\n"
           "say = lambda said: 'Which lamp?\\nTOOL mesh answer_task ' + json.dumps({'run': baudetask.run, 'answer': said})\n"
           "form = [{'name': 'lamp', 'type': 'text'}]\nbaudetask.say('It was ' + baudetask.ask(say({'lamp': 'the red one'}), form=form)['lamp'])\n"
           "try: baudetask.ask('Which lamp?', form=form)\nexcept baudetask.Refused as e: baudetask.say(e)\n")
    c, s = t.conns[1], t.id("juniper")
    def called(tool, given):
        c.ask({"op": "attach", "session": s, "live": True})
        c.ask({"op": "input", "session": s, "msg": {"type": "user", "message": {"role": "user", "content": f"TOOL mesh {tool} " + json.dumps(given)}}})
        return _said(_turn(c, s, 25))[0]["gave"][0]
    run = called("inline_task", {"script": ask, "runtime": "python"})["run"]["id"]
    end = time.time() + 30
    while (got := c.ask({"op": "task_run", "session": s, "run": run}))["run"]["status"] in ("asking", "running") and time.time() < end: time.sleep(1)
    t.eq("answered", ["done", ["Off", "It was the red one", "its Bot didn't answer with its answer_task tool"]], [got["run"]["status"], [x["text"] for x in got["log"] if x["kind"] == "say"]])


# When something was, how long it took, and what a run's process was.
RUNS = [f"[].gave[]{at}" for at in (".run.seconds", ".run.pgid", ".run.command", ".last.seconds", "[].last.seconds", "[].last.pgid", ".last.pgid", ".last.command", "[].last.command", ".seconds", ".pgid", ".log[].at", "[].last.ended", "[].last.started")]
