"""A chat on Codex (fake-codex, on both hosts): begun, a command allowed and refused, a message at its turn, taken up again after its agent's end, and
the transcript the host keeps of it; the same on Antigravity and on a local model; and model_setup."""
import contextlib, http.server, json, re, threading, time, uuid

from hosts import accounts
from hosts.chats import NOT_YET, UNREAD, _kinds, _until

# Each host's own program, by its path.
EXE = re.compile(r'/[^"\s]*/baude-daemon')
# The fake names its threads, turns and items by its process.
FAKES = re.compile(r"\b(thread|turn|cmd|msg)_\d+_(\d+)")


def _same(x):
    """What a host tells of a chat, with its own names for agy's messages as the other's are: made-up ids."""
    return json.loads(re.sub(r"\bagy-s1-\d+-\d+\b", lambda m: str(uuid.uuid5(uuid.NAMESPACE_OID, m[0])), json.dumps(x)))


def _begun(t, **more):
    """A Codex chat started on each: its id there."""
    got = [c.ask({"op": "start", "cwd": side.env["HOME"], "model": "codex/gpt-5.4", "attach": True, **more}) for c, side in zip(t.conns, t.sides)]
    if any("session" not in g for g in got):
        raise ValueError(f"not started: {json.dumps(got)[:1500]}")
    t.eq("started", *({k: v for k, v in g.items() if k not in ("session", "req")} for g in got))
    t.eq("the chat", *(g["session"] for g in got), but=[n.removeprefix("session.") for n in [*NOT_YET, *UNREAD]] + ["cwd"])
    return [g["session"]["id"] for g in got]


def _each(t, ids, **m):
    return [c.ask({**m, "session": s}) for c, s in zip(t.conns, ids)]


AGAIN = "77777777-2222-4333-8444-555555555555"


def _said(t, ids, text, **more):
    got = [c.ask({"op": "input", "session": s, "msg": {"type": "user", **more, "message": {"role": "user", "content": text}}}) for c, s in zip(t.conns, ids)]
    if any(g["op"] != "accepted" for g in got):
        raise ValueError(f"not taken: {json.dumps(got)[:1500]}")


def _nth(kind, n):
    """Whether so many of a kind have come: each message is looked at again with every look, so they're known by themselves."""
    seen = set()

    def there(m):
        if m.get("msg", {}).get("type") == kind:
            seen.add(id(m))
        return len(seen) >= n
    return there


def _ends(t, what):
    told = [_until(c, lambda m: m.get("msg", {}).get("type") == "result", what="a turn's end") for c in t.conns]
    t.eq(f"{what}: what came", *map(_kinds, told))
    t.eq(f"{what}: its end", *([m["msg"] for m in x if m.get("msg", {}).get("type") == "result"] for x in told), but=["[].uuid", "[].duration_ms"])


def _kept(t, ids, what):
    """The transcripts the hosts keep: who said what, in order."""
    def read(side, s):
        lines = [json.loads(l) for l in (side.data / f"transcripts/{s}.jsonl").read_text().splitlines()]
        return json.loads(FAKES.sub(r"\1_N_\2", json.dumps([{k: v for k, v in r.items() if k not in ("uuid", "timestamp", "sessionId", "cwd")} for r in _same(lines)])))
    t.eq(f"{what}: its transcript", *(read(side, s) for side, s in zip(t.sides, ids)))


def _ask(t, ids, text):
    _said(t, ids, text)
    told = [_until(c, lambda m: m.get("msg", {}).get("type") == "control_request", what="an ask") for c in t.conns]
    t.eq(f"{text}: what came", *map(_kinds, told))
    asks = [next(m["msg"] for m in x if m.get("msg", {}).get("type") == "control_request") for x in told]
    t.eq(f"{text}: what's asked", *({**a["request"], "tool_use_id": ""} for a in asks))
    return asks


def _reply(t, ids, asks, response):
    t.eq("answered", *({**c.ask({"op": "input", "session": s, "msg": {"type": "control_response", "response": {"subtype": "success", "request_id": a["request_id"], "response": response}}}), "req": 0}
                       for c, s, a in zip(t.conns, ids, asks)))


def talked_to(t):
    "a Codex chat: a turn, a command allowed and one refused, and its transcript"
    ids = _begun(t, prompt="Hello there")
    _ends(t, "its first turn")
    _reply(t, ids, _ask(t, ids, "RUN one"), {"behavior": "allow", "updatedInput": {}})
    _ends(t, "allowed")
    _reply(t, ids, _ask(t, ids, "RUN two"), {"behavior": "deny", "message": "No"})
    _ends(t, "refused")
    _kept(t, ids, "talked to")


def at_its_turn(t):
    "a message sent at a Codex chat's turn is kept where it's taken in; a turn stopped"
    ids = _begun(t, prompt="Hello there")
    _ends(t, "its first turn")
    asks = _ask(t, ids, "RUN one")
    _said(t, ids, "And this too")
    _reply(t, ids, asks, {"behavior": "allow", "updatedInput": {}})
    _ends(t, "sent at it")
    _kept(t, ids, "sent at it")
    _ask(t, ids, "RUN two")
    for c, s in zip(t.conns, ids):
        c.ask({"op": "input", "session": s, "msg": {"type": "control_request", "request_id": "stop", "request": {"subtype": "interrupt"}}})
    _ends(t, "interrupted")


def taken_up(t):
    "a Codex chat whose agent was stopped goes on in its own thread"
    for x in t.sides:
        # (where the fake keeps the threads it has)
        (x.root / "codex").mkdir(exist_ok=True)
    ids = _begun(t, prompt="Hello there")
    _ends(t, "its first turn")
    _each(t, ids, op="stop")
    for c in t.conns:
        _until(c, lambda m: m["op"] == "exited", what="its agent's end")
    was = [json.loads((side.data / f"sessions/{s}.json").read_text()).get("cli_id") for side, s in zip(t.sides, ids)]
    _said(t, ids, "Still there?")
    _ends(t, "gone on")
    now = [json.loads((side.data / f"sessions/{s}.json").read_text()).get("cli_id") for side, s in zip(t.sides, ids)]
    t.eq("the same thread", *(bool(a) and a == b for a, b in zip(was, now)))
    _kept(t, ids, "gone on")


class _Ollama(accounts._Models):
    """Stands in for one host's own Ollama: its models checked, and removed."""
    def do_GET(self):
        if self.path == "/api/tags":
            return self.say(200, {"models": [{"name": n, "digest": "d-" + n, "size": s} for n, s in self.server.has.items()]})
        super().do_GET()

    def do_POST(self):
        if self.path not in ("/api/generate", "/api/embed"):
            return super().do_POST()
        asked = json.loads(self.rfile.read(int(self.headers.get("Content-Length") or 0)))
        self.server.asked.append([self.path, asked])
        if self.path == "/api/embed" and asked["model"] == "broken":
            return self.say(400, {"error": "does not support embeddings"})
        if self.path == "/api/generate" and asked["model"] in ("thinks", "broken"):
            return self.say(500, {"error": "read GGUF metadata: too long"} if asked["model"] == "broken" else {"error": "model requires more system memory"})
        self.say(200, {"response": "OK", "embeddings": [[0.1]]})

    def do_DELETE(self):
        asked = json.loads(self.rfile.read(int(self.headers.get("Content-Length") or 0)))
        self.server.asked.append([self.path, asked])
        if self.server.has.pop(asked.get("model") or asked.get("name"), None) is None:
            return self.say(404, {"error": "no such model"})
        self.say(200, {})


@contextlib.contextmanager
def _ollamas(t, **env):
    """An Ollama for each host, which is started again with it."""
    servers = []
    try:
        for x in t.sides:
            s = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _Ollama)
            s.daemon_threads, s.has, s.asked = True, {"tiny": 4_660_000_000, "thinks": 1000, "embeds": 500_000_000, "broken": 0}, []
            servers.append(s)
            threading.Thread(target=s.serve_forever, daemon=True).start()
            x.end()
            p = x.root / "config/baude/settings.json"
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(json.dumps({**(json.loads(p.read_text()) if p.exists() else {}), "ollama_url": f"http://127.0.0.1:{s.server_port}"}))
            x.env |= {k: v.replace("ROOT", str(x.root)) for k, v in env.items()}
            x.start()
        yield servers
    finally:
        for s in servers:
            s.shutdown()
            s.server_close()


# MLX's models of Baude's own list, named before any other: the Rust host reads them from its checkout, and has none here.
OWN = re.compile(r"((?:(?:Qwen3 4B|Qwen3 8B|Gemma 3 4B|Qwen3-VL 8B|UI-TARS 1\.5 7B) \(not downloaded\)(?:, )?)+)(\n?)(?<=[ \n])")


def _set(t, n, servers, what, **m):
    """model_setup asked of both, each with its own Ollama's port told as one; each side's answer. A question's token is the host's own."""
    got = []
    for c, s in zip(n.conns, servers):
        g = c.ask({"op": "model_setup", "what": what, **{k: v.replace("PORT", str(s.server_port)) if isinstance(v, str) else v for k, v in m.items()}})
        g = json.loads(json.dumps(g).replace(str(s.server_port), "PORT"))
        if isinstance(g.get("said"), str):
            g["said"] = OWN.sub(lambda m: "no models named\n" if m[2] == "\n" else "", g["said"])
        got.append(g)
    if got[0].get("error") in ("invalid data type", "unknown op", "invalid message"):
        t.bad.append(f"{what} isn't said as the wire has it: {json.dumps(got[0])[:200]}")
    if got[0].get("op") != "model_setup_reply" and "error" not in got[0]:
        t.bad.append(f"{what}: the Rust host gave no answer: {json.dumps(got[0])[:200]}")
    n.eq(f"{what} {json.dumps(m)[:80]}", *({**g, "token": bool(g.get("token")), "req": 0} for g in got))
    return got


def _agreed(t, n, servers, what, **m):
    """The same, its question answered yes."""
    first = _set(t, n, servers, what, **m)
    if not all(g.get("token") for g in first):
        t.bad.append(f"{what}: no question was asked: {[json.dumps(g)[:160] for g in first]}")
        return
    got = [c.ask({"op": "model_setup", "what": what, "agreed": g["token"], **{k: v.replace("PORT", str(s.server_port)) if isinstance(v, str) else v for k, v in m.items()}})
           for c, s, g in zip(n.conns, servers, first)]
    n.eq(f"{what}, agreed", *({**json.loads(json.dumps(g).replace(str(s.server_port), "PORT")), "req": 0} for g, s in zip(got, servers)))


def set_up(t):
    "model_setup: what runs models here, Ollama's listed, checked and removed, a server and an MLX model added and taken out, and what's refused"
    with _ollamas(t, HF_HOME="ROOT/hf", LAB_KEY="made-up") as servers:
        for x in t.sides:
            snap = x.root / "hf/hub/models--org--Tiny-4bit/snapshots/abc123"
            snap.mkdir(parents=True)
            (snap / "config.json").write_text(json.dumps({"model_type": "qwen3", "quantization": {"bits": 4}}))
            (snap / "model.safetensors").write_bytes(b"x" * 2000)
            (snap.parent.parent / "refs").mkdir()
            (snap.parent.parent / "refs/main").write_text("abc123")
        n = t.new()
        ask = lambda what, **m: _set(t, n, servers, what, **m)
        ask("report")
        ask("list")
        ask("list", models=["tiny:latest", "tiny"])
        ask("list", models=["gone"])
        for model in ("tiny", "thinks", "embeds", "broken"):
            ask("check", models=[model])
        ask("check")
        ask("remove")
        ask("remove", models=["gone"])
        _agreed(t, n, servers, "remove", models=["thinks", "embeds"])
        ask("list")
        ask("where", models=["gone"])
        ask("where", models=["org/Tiny-4bit"], kind="mlx")
        ask("where", models=["org/Tiny-4bit"], host="Nowhere")
        ask("copy", models=["tiny"])
        ask("copy", models=["tiny"], host="Nowhere")
        ask("add_mlx", repo="org/None")
        ask("add_mlx", repo="org/Tiny-4bit", name="Tiny One", thinking=True)
        ask("add_mlx", repo="org/Tiny-4bit")
        ask("add_server", name="Lab", url="http://127.0.0.1:PORT")
        ask("add_server", name="Lab", url="http://127.0.0.1:PORT/v1", window=9000)
        ask("add_server", name="", url="http://127.0.0.1:PORT/v1")
        ask("add_server", name="Lab", url="http://me:pass@127.0.0.1:PORT/v1")
        ask("add_server", name="Lab", url="http://127.0.0.1:PORT/v1", key_env="NO_SUCH_KEY")
        ask("add_server", name="Far", url="http://lab.invalid:9000/v1")
        _agreed(t, n, servers, "add_server", name="Keyed", url="http://127.0.0.1:PORT/v1", key_env="$LAB_KEY")
        ask("report")
        ask("take_out", id="openai/lab")
        ask("take_out", id="openai/lab")
        ask("take_out", id="mlx-none")
        ask("job", id="none")
        ask("build_apple")
        t.eq("what each Ollama was asked", *(s.asked for s in servers))
        t.eq("settings", *(json.loads((x.root / "config/baude/settings.json").read_text().replace(str(s.server_port), "PORT")) for x, s in zip(t.sides, servers)))


# Stands in for agy: opens a session, says a word back, and asks before it runs what it's told to.
AGY = r'''#!/usr/bin/env python3
import json, os, sys, time
BRAIN = os.environ.get("BAUDE_ANTIGRAVITY_HOME", "")
a = sys.argv[1:]
if a[:1] != ["acp"]: print("1.6.0"); sys.exit()
top = os.path.dirname(os.path.dirname(os.path.abspath(sys.argv[0])))
heard = open(os.path.join(top, "agy-heard.jsonl"), "a")
heard.write(json.dumps(a) + "\n"); heard.flush()
def say(**m): print(json.dumps({"jsonrpc": "2.0", **m}), flush=True)
def update(**u): say(method="session/update", params={"sessionId": "s1", "update": u})
def called(i, title, given, out="ok", ok=True, **more):
    update(sessionUpdate="tool_call", toolCallId=i, title=title, rawInput=given, status="pending", **more)
    if out is not None: update(sessionUpdate="tool_call_update", toolCallId=i, status="completed" if ok else "failed", content=[{"type": "content", "content": {"type": "text", "text": out}}])
def written(at, *lines):
    os.makedirs(os.path.dirname(at), exist_ok=True)
    with open(at, "w") as f: f.write("".join(json.dumps(x) + "\n" for x in lines))
def shows(i):
    for x in ("First ", "thought."): update(sessionUpdate="agent_thought_chunk", content={"type": "text", "text": x})
    update(sessionUpdate="agent_message_chunk", content={"type": "text", "text": "Looking. "})
    update(sessionUpdate="agent_thought_chunk", content={"type": "text", "text": "Second thought."})
    called("w1", '"blood \\"lang\\"" on Web', {}, "# Found\n- one\n- two", kind="search")
    called("w2", '"tea" on example.com', {}, "none", kind="search")
    called("v1", "View a.txt", {"Path": "a.txt", "StartLine": 3, "EndLine": 5}, "text", kind="read")
    called("e1", "Edit a.txt", {"Path": "a.txt", "Target": "x", "Replacement": "y"}, "done", kind="edit")
    called("c1", "Run a long title " + "that goes on " * 30, {"CommandLine": "ls -l"}, "a file", kind="execute")
    called("c2", "Run false", {"CommandLine": "false"}, "exit 1", ok=False, kind="execute")
    called("m1", "MCP Tool chats", {"ServerName": "mesh", "ToolName": "chats", "Arguments": {"host": "Mac"}}, "[]", kind="execute")
    called("o1", "Something of its own " * 12, {"Odd": 1}, "odd")
    brain = os.path.join(BRAIN, "antigravity-acp/brain")
    written(brain + "/s1/.system_generated/subagents/x.json", {"conversationId": "c1", "subagentDescriptor": {"role": "scout"}})
    called("a1", "Start scout", {"Prompt": "look about", "Role": "scout", "TypeName": "explore"}, None)
    written(brain + "/c1/.system_generated/logs/transcript.jsonl",
        {"step_index": 3, "type": "PLANNER_RESPONSE", "content": "I look", "tool_calls": [{"name": "view", "args": {"Path": '"a.txt"'}}]}, {"type": "GENERIC", "status": "ERROR", "error": "gone"},
        {"step_index": 4, "type": "PLANNER_RESPONSE", "tool_calls": [{"name": "send_message", "args": {"Message": "all good", "Recipient": "main"}}]}, {"type": "GENERIC", "content": "ok"})
    time.sleep(3)
    update(sessionUpdate="agent_message_chunk", content={"type": "text", "text": "Done."})
    update(sessionUpdate="usage_update", used=10, size=100)
    say(id=i, result={"stopReason": "end_turn"})
    # (and a word after its turn's over)
    time.sleep(2)
    update(sessionUpdate="agent_message_chunk", content={"type": "text", "text": "One more thing."})
waits = held = None
mode = "default"
for line in sys.stdin:
    try: m = json.loads(line)
    except ValueError: continue
    heard.write(json.dumps(m) + "\n"); heard.flush()
    what, i = m.get("method"), m.get("id")
    if what == "initialize": say(id=i, result={"protocolVersion": 1, "agentInfo": {"version": "1.6.0"}, "agentCapabilities": {"loadSession": True, "sessionCapabilities": {"systemPrompt": {}}}})
    elif what in ("session/new", "session/load", "session/resume"):
        say(id=i, result={"sessionId": "s1", "configOptions": [{"id": "model", "type": "select", "options": [{"value": "gemini-4-neon", "name": "Neon"}, {"value": "flash", "description": "fast"}, {"value": "claude-sonnet-9", "name": "Sonnet 9"}]}], "modes": {"currentModeId": "default", "availableModes": [{"id": "default"}]}})
    elif what == "session/set_mode": mode = m["params"]["modeId"]; say(id=i, result={})
    elif what == "session/prompt":
        text = next((b.get("text", "") for b in m["params"]["prompt"] if b.get("type") == "text"), "")
        if "SHOW" in text: shows(i); continue
        if "QUOTA" in text:
            update(sessionUpdate="agent_message_chunk", content={"type": "text", "text": "\u26a0 Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 3h50m55s."})
            say(id=i, result={"stopReason": "end_turn"}); continue
        if "HOLD" in text: held = i; update(sessionUpdate="agent_message_chunk", content={"type": "text", "text": "Holding. "}); continue
        if held is not None:
            # (said at its turn: taken in at once)
            update(sessionUpdate="agent_message_chunk", content={"type": "text", "text": "Heard at it: " + text[:20]})
            say(id=i, result={"stopReason": "end_turn"}); say(id=held, result={"stopReason": "end_turn"}); held = None; continue
        update(sessionUpdate="agent_message_chunk", content={"type": "text", "text": "You said " + text[:20]})
        if "RUN" in text and mode != "auto":
            waits = i
            say(id="p" + str(i), method="session/request_permission", params={"sessionId": "s1", "toolCall": {"toolCallId": "t1", "title": "run_command", "kind": "execute", "rawInput": {"CommandLine": "ls"}},
                "options": [{"kind": "allow_once", "optionId": "yes", "name": "Yes"}, {"kind": "reject_once", "optionId": "no", "name": "No"}]})
            continue
        update(sessionUpdate="usage_update", used=10, size=100)
        say(id=i, result={"stopReason": "end_turn"})
    elif what == "session/cancel" and (waits or held) is not None: say(id=waits or held, result={"stopReason": "cancelled"}); waits = held = None
    elif what is None and str(i).startswith("p") and waits is not None:
        ok = m.get("result", {}).get("outcome", {}).get("optionId") == "yes"
        update(sessionUpdate="tool_call", toolCallId="t1", title="run_command", kind="execute", rawInput={"CommandLine": "ls"}, status="completed" if ok else "failed", content=[{"type": "content", "content": {"type": "text", "text": "a file" if ok else "refused"}}])
        say(id=waits, result={"stopReason": "end_turn"}); waits = None
    elif what and i is not None: say(id=i, result={})
'''


def _agys(t):
    """An agy for each host, which is started again with it; a connection to each once it has looked at agy's models."""
    for x in t.sides:
        p = x.root / "bin/agy"
        p.write_text(AGY)
        p.chmod(0o755)
        (x.root / "agy-own").mkdir()
        x.end()
        # (its own sign-in's a folder here too: else the machine's processes are looked through for one)
        x.env |= {"BAUDE_ANTIGRAVITY": str(p), "BAUDE_ANTIGRAVITY_HOME": str(x.root / "agy-own")}
        x.start()
    # (its models are what it says as it's looked at, once the host's up)
    n = _listed(t.new(), "antigravity/gemini-4-neon")
    for x in t.sides:
        (x.root / "agy-heard.jsonl").write_text("")
    return n


def on_antigravity(t):
    "a chat on Antigravity: a turn, a command allowed and one refused, its transcript, and what agy was asked"
    n = _agys(t)
    n.eq("a model agy hasn't", *({**c.ask({"op": "start", "cwd": x.env["HOME"], "model": "antigravity/no-such"}), "req": 0} for c, x in zip(n.conns, n.sides)))
    ids = _begun(n, model="antigravity/gemini-4-neon", prompt="Hello there")
    _ends(n, "its first turn")
    _reply(n, ids, _ask(n, ids, "RUN one"), {"behavior": "allow", "updatedInput": {}})
    _ends(n, "allowed")
    _reply(n, ids, _ask(n, ids, "RUN two"), {"behavior": "deny", "message": "No"})
    _ends(n, "refused")
    _kept(n, ids, "on Antigravity")
    t.eq("what agy was asked", *([json.loads(l) for l in EXE.sub("HOST", (x.root / "agy-heard.jsonl").read_text().replace(str(x.root), "ROOT")).splitlines()] for x in t.sides))


def drawn_by_agy(t):
    "all that Antigravity shows, as Claude's is told: a thought at a time, searches, its tools by their names, a subagent's steps and report, and what it says after its turn; a message at its turn; and Stop with a question open"
    n = _agys(t)
    ids = _begun(n, model="antigravity/gemini-4-neon", prompt="Hello there")
    _ends(n, "its first turn")
    plain = lambda told: _same([{k: v for k, v in m["msg"].items() if k not in ("uuid", "session_id", "duration_ms")} for m in told if m.get("msg")])
    _said(n, ids, "SHOW me")
    # (both of its turns: the second is what it said by itself)
    told = [plain(_until(c, _nth("result", 2), what="its second turn's end")) for c in n.conns]
    if len(told[0]) < 25:
        t.bad.append(f"the Rust host tells {len(told[0])} lines of it, which shows little: {json.dumps(told[0])[:300]}")
    n.eq("all it shows", *told)
    n.eq("at rest after", *([g["session"].get("state") for g in _each(n, ids, op="attach")][k] for k in (0, 1)))
    _said(n, ids, "HOLD on")
    for c in n.conns:
        _until(c, lambda m: "Holding" in json.dumps(m), what="its holding")
    _said(n, ids, "And this")
    n.eq("said at its turn", *(plain(_until(c, lambda m: m.get("msg", {}).get("type") == "result", what="a turn's end")) for c in n.conns))
    _ask(n, ids, "RUN one")
    for c, s in zip(n.conns, ids):
        c.ask({"op": "input", "session": s, "msg": {"type": "control_request", "request_id": "stop", "request": {"subtype": "interrupt"}}})
    _ends(n, "stopped with a question open")
    n.eq("nothing left to answer", *({k: g["session"].get(k) for k in ("state", "pending", "asks")} for g in _each(n, ids, op="attach")))
    _kept(n, ids, "all it shows")
    t.eq("what agy was asked", *([json.loads(l) for l in EXE.sub("HOST", (x.root / "agy-heard.jsonl").read_text().replace(str(x.root), "ROOT")).splitlines()] for x in t.sides))


def agy_used_up(t):
    "an Antigravity chat at its limit: said so, with when it's over; a chat on a model of the other family goes on, and isn't said to be"
    n = _agys(t)
    ids = _begun(n, model="antigravity/gemini-4-neon", prompt="Hello there")
    _ends(n, "its first turn")
    other = _begun(n, model="antigravity/claude-sonnet-9", prompt="Me too")
    _ends(n, "the other's")
    _said(n, ids, "QUOTA now")
    _ends(n, "at its limit")
    time.sleep(1)

    def stands(g):
        g = g["session"]
        return {k: g.get(k) for k in ("state", "account_exhausted", "account_disabled", "account_gone", "ended")} | {k: round((g.get(k) or 0) - time.time(), -2) for k in ("resume_at", "account_resets")}
    for what, those in (("the one at its limit", ids), ("the other", other)):
        n.eq(what, *map(stands, _each(n, those, op="attach")), but=["ended.at", "ended.size"])
    _said(n, other, "And on")
    _ends(n, "the other goes on")
    _kept(n, ids, "at its limit")


# Stands in for pi-claude: its flags written down, then the tests' Claude, which takes the same.
PI = """#!/bin/sh
for a in "$@"; do printf '%s\\n' "$a" >> "ROOT/pi-args"; done
printf -- '----\\n' >> "ROOT/pi-args"
exec "CLAUDE" "$@"
"""


def _pi(t):
    """A stand-in for pi and for pi-claude on each: the second keeps what it's started with."""
    for x in t.sides:
        p = x.root / "bin/pi-claude"
        p.write_text(PI.replace("ROOT", str(x.root)).replace("CLAUDE", x.env["BAUDE_CLAUDE"]))
        p.chmod(0o755)
        q = x.root / "bin/pi"
        q.write_text("#!/bin/sh\nexit 1\n")
        q.chmod(0o755)
    return _ollamas(t, BAUDE_PI_CLAUDE="ROOT/bin/pi-claude", BAUDE_PI="ROOT/bin/pi")


# What an app's relay is started with: ids each host makes up.
RELAY = re.compile(r'"[0-9a-f]{16}", ?"app", ?"[0-9a-f]{32}"')


def _pi_args(t):
    plain = lambda x: RELAY.sub('"CONN","app","KEY"', EXE.sub("HOST", (x.root / "pi-args").read_text()).replace(str(x.root), "ROOT"))
    t.eq("pi-claude's flags", *(plain(x).splitlines() for x in t.sides))


def meta_on_a_local_model(t):
    "Meta on Ollama's model: a chat with the app's own tools and its own system prompt, and its turns"
    meta = {"app_tools": ["app"], "system": "You're Meta.", "title": "Meta"}
    with _pi(t):
        time.sleep(2.5)
        n = t.new()
        ids = _begun(n, model="ollama/tiny", prompt="Hello there", **meta)
        _ends(n, "its first turn")
        _said(n, ids, "And again")
        _ends(n, "its second")
        _kept(n, ids, "Meta on a local model")
        _pi_args(t)


def moved_by_its_model(t):
    "a chat moved to another provider's model: before it's begun it goes on there; idle after a turn and in the middle of one it's refused, each time in the same words, and goes on as it was"
    n = _codexes(t)
    ids = _begun(n, model="opus", mode="default")

    def moved(model, what):
        got = []
        for c, s in zip(n.conns, ids):
            c.ask({"op": "input", "session": s, "msg": {"type": "control_request", "request_id": what, "request": {"subtype": "set_model", "model": model}}})
            got.append(c.told(2))
        n.eq(f"{what}: what came", *map(_kinds, got))
        n.eq(f"{what}: its answer", *([m["msg"] for m in x if m.get("msg", {}).get("type") == "control_response"] for x in got))
    moved("codex/gpt-5.4", "before it's begun")
    _said(n, ids, "Hello there")
    _ends(n, "on Codex")
    moved("opus", "after a turn")
    asks = _ask(n, ids, "RUN one")
    moved("opus", "at its turn")
    _reply(n, ids, asks, {"behavior": "allow", "updatedInput": {}})
    _ends(n, "gone on")
    _kept(n, ids, "moved")


def on_a_local_model(t):
    "a chat on Ollama's model: what pi-claude is started with, a turn, and its transcript"
    with _pi(t):
        time.sleep(2.5)
        n = t.new()
        ids = _begun(n, model="ollama/tiny", prompt="Hello there")
        _ends(n, "its first turn")
        _said(n, ids, "And again", uuid=AGAIN)
        _ends(n, "its second")
        _kept(n, ids, "on a local model")
        two = _begun(n, model="ollama/tiny", prompt="Me too")
        _ends(n, "a second chat's")
        loaded = [c.ask({"op": "telemetry_read", "what": ["local_models"], "from": accounts.AT}).get("local_models") for c in n.conns]
        n.eq("the model they share", *loaded)
        if len(loaded[0]) != 1 or len(loaded[0][0].get("chats", [])) != 2:
            t.bad.append(f"the Rust host doesn't tell of one model and two chats: {json.dumps(loaded[0])[:400]}")
        # (reverted to before its second message, and gone on from there)
        for c, s in zip(n.conns, ids):
            c.ask({"op": "input", "session": s, "msg": {"type": "control_request", "request_id": "back", "request": {"subtype": "rewind_conversation", "target_message_uuid": AGAIN}}})
        n.eq("reverted: what came", *(_kinds(c.told(2)) for c in n.conns))
        _said(n, ids, "Another way")
        _ends(n, "gone on after it")
        t.eq("pi-claude's flags", *(EXE.sub("HOST", (x.root / "pi-args").read_text()).splitlines() for x in t.sides))


# Stands in for codex: the fake Codex, but a prompt that says SHOW gets a turn with one of each thing Codex shows, its log beside it.
SHOWS = r'''#!/usr/bin/env python3
import json, subprocess, sys, threading, time
if "app-server" not in sys.argv: raise SystemExit(subprocess.call(["FAKE", *sys.argv[1:]]))
p = subprocess.Popen(["FAKE", *sys.argv[1:]], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, bufsize=1)
lock = threading.Lock()
def out(line):
    with lock: sys.stdout.write(line.rstrip("\n") + "\n"); sys.stdout.flush()
threading.Thread(target=lambda: [out(l) for l in p.stdout], daemon=True).start()
turns = 0
def show(m):
    global turns
    turns += 1
    thread, turn = m["params"]["threadId"], f"turn_0_{turns}00"
    say = lambda method, **q: out(json.dumps({"method": method, "params": {"threadId": thread, "turnId": turn, **q}}))
    def item(type, id, **q):
        say("item/started", item={"type": type, "id": f"{id}_{turns}", **{k: v for k, v in q.items() if k not in ("status", "aggregatedOutput", "exitCode", "results", "error", "result")}, "status": "inProgress"})
        say("item/completed", item={"type": type, "id": f"{id}_{turns}", **q})
    for l in LOG: print(l, file=sys.stderr, flush=True)
    time.sleep(0.3)
    out(json.dumps({"id": m["id"], "result": {"turn": {"id": turn, "status": "inProgress"}}}))
    say("turn/started", turn={"id": turn, "status": "inProgress"})
    say("item/completed", item={"type": "reasoning", "id": f"r_{turns}", "summary": ["think", "more"]})
    item("commandExecution", "c1", command="zsh -c 'cat a.py'", cwd="/w", commandActions=[{"type": "read", "name": "a.py"}, {"type": "search", "path": "p"}, {"type": "listFiles", "path": "."}], status="completed", aggregatedOutput="x = 1\n", exitCode=0)
    item("commandExecution", "c2", command="false", cwd="/w", status="failed", aggregatedOutput="", exitCode=1)
    item("fileChange", "f1", changes=[{"path": "a.py", "kind": {"type": "update"}, "diff": "@@ -1 +1 @@\n-x = 1\n+x = 2\n"}], status="completed")
    item("fileChange", "f2", changes=[{"path": "b.py", "kind": {"type": "add"}, "diff": "y\n"}], status="failed")
    item("webSearch", "w1", query="", action={"query": "rust"}, results=[{"url": "https://a.example", "title": "A"}, {"url": "https://b.example"}])
    item("imageView", "i1", path="/nonexistent/pic.png")
    item("mcpToolCall", "x1", server="mesh", tool="hosts", arguments={"a": 1}, result={"content": [{"type": "text", "text": "ok"}]}, status="completed")
    item("mcpToolCall", "x3", server="emission", tool="screenshot", arguments={}, result={"content": [{"type": "text", "text": "768 wide"}, {"type": "image", "data": "iVBORw0KGgo=", "mimeType": "image/png"}]}, status="completed")
    item("mcpToolCall", "x2", server="s", tool="t", arguments={}, error={"message": "nope"}, status="failed")
    item("contextCompaction", "z1")
    text = 'Done.\n::browser-complete{title="The page is open"}\nBye'
    say("item/started", item={"type": "agentMessage", "id": f"m_{turns}", "text": ""})
    for d in (text[:12], text[12:40], text[40:]): say("item/agentMessage/delta", itemId=f"m_{turns}", delta=d)
    say("item/completed", item={"type": "agentMessage", "id": f"m_{turns}", "text": text})
    say("thread/tokenUsage/updated", tokenUsage={"total": {"totalTokens": 900}, "last": {"inputTokens": 700, "cachedInputTokens": 100, "outputTokens": 200, "totalTokens": 900}, "modelContextWindow": 272000})
    say("turn/completed", turn={"id": turn, "status": "completed", "durationMs": 900})
asking = None
def asks(m):
    # (its own request, of no call it has told of: numbered from 0 in each process)
    global asking
    asking = {"threadId": m["params"]["threadId"], "turnId": "turn_0_900"}
    out(json.dumps({"id": m["id"], "result": {"turn": {"id": "turn_0_900", "status": "inProgress"}}}))
    out(json.dumps({"method": "turn/started", "params": {**asking, "turn": {"id": "turn_0_900", "status": "inProgress"}}}))
    out(json.dumps({"id": 0, "method": "mcpServer/elicitation/request", "params": {**asking, "serverName": "computer", "mode": "form", "message": "Allow it to click?", "requestedSchema": {"type": "object", "properties": {}},
        "_meta": {"codex_approval_kind": "mcp_tool_call", "tool_name": "click", "tool_params": {"x": 1, "y": 2}}}}))
def answered(m):
    global asking
    say = lambda method, **q: out(json.dumps({"method": method, "params": {**asking, **q}}))
    text = "It said " + json.dumps(m.get("result"), sort_keys=True)
    say("item/completed", item={"type": "agentMessage", "id": "msg_0_901", "text": text})
    say("turn/completed", turn={"id": "turn_0_900", "status": "completed", "durationMs": 9})
    asking = None
LOG = LINES
for line in sys.stdin:
    m = json.loads(line)
    if m.get("method") == "turn/start" and "SHOW" in json.dumps(m["params"].get("input")): show(m); continue
    if m.get("method") == "turn/start" and "COMPUTER" in json.dumps(m["params"].get("input")): asks(m); continue
    if "method" not in m and m.get("id") == 0 and asking: answered(m); continue
    p.stdin.write(line); p.stdin.flush()
p.stdin.close(); p.wait()
'''
# (what's Codex's own business, what's a person's, and what's said twice)
LINES = [
    "2026-12-25T10:00:00.000000Z  WARN codex_core::analytics: failed to send events",
    json.dumps({"timestamp": "2026-12-25T10:00:00Z", "level": "WARN", "fields": {"message": "unknown model"}, "target": "codex_core"}),
    "2026-12-25T10:00:00.000000Z ERROR codex_core::exec: the disk is full",
    "2026-12-25T10:00:00.000000Z ERROR codex_core::exec: the disk is full",
    json.dumps({"level": "warn", "fields": {"message": "The 'gpt-5.4' model is not supported when using Codex with a ChatGPT account"}}),
    json.dumps({"level": "warn", "fields": {"message": "The 'gpt-9' model is not supported when using Codex with a ChatGPT account"}}),
    "2026-12-25T10:00:00.000000Z ERROR codex_core::exec: write_stdin failed: Unknown process id 7",
    "not of its log at all",
]


def _shows(t):
    """That Codex for each host, which is started again with it."""
    for x in t.sides:
        # (where the fake keeps the threads it has)
        (x.root / "codex").mkdir(exist_ok=True)
        p = x.root / "bin/codex-shows"
        p.write_text(SHOWS.replace("FAKE", x.env["BAUDE_CODEX"]).replace("LINES", repr(LINES)))
        p.chmod(0o755)
        x.end()
        x.env["BAUDE_CODEX"] = str(p)
        x.start()
    return t.new()


def drawn(t):
    "all that Codex shows, as Claude's is told: commands summed up, file changes, a search, a picture, a tool's error, a compaction, a directive's title; and of its log only what's a person's"
    n = _shows(t)
    ids = _begun(n, prompt="Hello there")
    _ends(n, "its first turn")
    for i in (1, 2):
        _said(n, ids, "SHOW me")
        told = [_until(c, lambda m: m.get("msg", {}).get("type") == "result", what="a turn's end") for c in n.conns]
        # (all of every line, not only its kind; the ids of the lines are each host's own)
        lines = [[{k: v for k, v in m["msg"].items() if k not in ("uuid", "session_id")} for m in x if m.get("msg")] for x in told]
        if len(lines[0]) < 20:
            t.bad.append(f"the Rust host tells {len(lines[0])} lines of it, which shows little: {json.dumps(lines[0])[:300]}")
        n.eq(f"turn {i}", *(json.loads(FAKES.sub(r"\1_N_\2", json.dumps(x))) for x in lines))
    _kept(n, ids, "all it shows")


def asked_outside_a_call(t):
    "what Codex asks outside any call of its own is a card, allowed or refused; and asked again under the same number by a program started again"
    n = _shows(t)
    ids = _begun(n, prompt="Hello there")
    _ends(n, "its first turn")
    for i, answer in enumerate(({"behavior": "allow", "updatedInput": {}}, {"behavior": "deny", "message": "No"}, {"behavior": "allow", "updatedInput": {}})):
        asks = _ask(n, ids, "COMPUTER please")
        n.eq("waited for", *({k: g["session"].get(k) for k in ("state", "asks")} for g in _each(n, ids, op="attach")))
        _reply(n, ids, asks, answer)
        _ends(n, f"answered {i}")
        n.eq("nothing waits", *({k: g["session"].get(k) for k in ("state", "asks")} for g in _each(n, ids, op="attach")))
        if i == 1:
            _each(n, ids, op="stop")
            for c in n.conns:
                _until(c, lambda m: m["op"] == "exited", what="its agent's end")
    _kept(n, ids, "asked outside a call")


# Stands in for codex: the fake one, all it's started with and told written down.
HEARS = """#!/bin/sh
printf 'home %s\\n' "$CODEX_HOME" >> "ROOT/codex-heard"
for a in "$@"; do printf '%s\\n' "$a" >> "ROOT/codex-heard"; done
case "$*" in *app-server*) tee -a "ROOT/codex-heard" | "FAKE" "$@" ;; *) exec "FAKE" "$@" ;; esac
"""


def _listed(n, model):
    """Waits till each host has looked at what its programs offer, and lists `model`."""
    for c in n.conns:
        for _ in range(80):
            if model in json.dumps(c.ask({"op": "hello", "client": "gtk", "version": 4})):
                break
            time.sleep(0.25)
        else:
            raise ValueError(f"{c.side.name}: {model} never listed")
    # (each was asked as often as it took: the check's own connections count their requests from 1)
    return n.new()


def _codexes(t):
    """The fake Codex for each host, which is started again with it, its words kept."""
    for x in t.sides:
        # (where the fake keeps the threads it has)
        (x.root / "codex").mkdir(exist_ok=True)
        p = x.root / "bin/codex-hears"
        p.write_text(HEARS.replace("ROOT", str(x.root)).replace("FAKE", x.env["BAUDE_CODEX"]))
        p.chmod(0o755)
        x.end()
        x.env["BAUDE_CODEX"] = str(p)
        x.start()
    return _listed(t.new(), "codex/gpt-5.4")


def _told_codex(t, but=()):
    """What each one's chats asked of Codex: only a thread's own requests, as the hosts look at its models when they like."""
    got = []
    for x in t.sides:
        lines = [json.loads(l) for l in RELAY.sub('"CONN","app","KEY"', EXE.sub("HOST", FAKES.sub(r"\1_N_\2", (x.root / "codex-heard").read_text().replace(str(x.root), "ROOT")))).splitlines() if l.startswith("{")]
        got.append([{"method": m["method"], "params": m.get("params")} for m in lines if m.get("method", "").startswith(("thread/", "turn/"))])
    t.eq("what Codex was asked", *got, but=but)


def its_mode_changed(t):
    "a Codex chat's mode changed in the middle of a turn takes effect at once: the waiting ask is let through, and the turn goes on; a queued message sent now"
    n = _codexes(t)
    ids = _begun(n, prompt="Hello there", mode="default")
    _ends(n, "its first turn")
    _ask(n, ids, "RUN one")
    for c, s in zip(n.conns, ids):
        c.ask({"op": "input", "session": s, "msg": {"type": "control_request", "request_id": "m1", "request": {"subtype": "set_permission_mode", "mode": "bypassPermissions"}}})
    _ends(n, "in Bypass")
    _said(n, ids, "RUN two")
    _ends(n, "with no card")
    for c, s in zip(n.conns, ids):
        c.ask({"op": "input", "session": s, "msg": {"type": "control_request", "request_id": "m2", "request": {"subtype": "set_permission_mode", "mode": "default"}}})
    _ask(n, ids, "RUN three")
    turn = {"id": "44444444-1111-4111-8111-111111111111", "text": "Sent now", "content": "Sent now"}
    n.eq("queued", *({k: v for k, v in g.items() if k != "session"} for g in _each(n, ids, op="queue", add=[turn])))
    n.eq("sent now", *({k: v for k, v in g.items() if k != "session"} for g in _each(n, ids, op="queue", upto=turn["id"])))
    time.sleep(1)
    for c, s in zip(n.conns, ids):
        c.ask({"op": "input", "session": s, "msg": {"type": "control_request", "request_id": "stop", "request": {"subtype": "interrupt"}}})
    _ends(n, "stopped")
    _kept(n, ids, "its mode changed")
    _told_codex(t)


def listed(t):
    "Codex's models as the picker has them; how full a chat's context is; a question on the side, and one of a copy of it"
    n = _codexes(t)
    n.eq("its models", *([m for m in accounts._found(c.ask({"op": "hello", "client": "gtk", "version": 4}), "models") or [] if str(m.get("value", "")).startswith("codex/")] for c in n.conns))
    ids = _begun(n, prompt="Hello there")
    _ends(n, "its first turn")
    for c, s in zip(n.conns, ids):
        c.ask({"op": "input", "session": s, "msg": {"type": "control_request", "request_id": "full", "request": {"subtype": "get_context_usage"}}})
    full = [_until(c, lambda m: m.get("msg", {}).get("type") == "control_response", what="how full it is") for c in n.conns]
    n.eq("how full it is", *([m["msg"] for m in x if m.get("msg", {}).get("type") == "control_response"] for x in full))
    for more in ({}, {"a copy": True}):
        got = [c.ask({"op": "start", "cwd": x.env["HOME"], "model": "codex/gpt-5.4", "ephemeral": True, "attach": True, "prompt": "RUN aside", **({"fork_from": s} if more else {})}) for c, x, s in zip(n.conns, n.sides, ids)]
        n.eq(f"on the side {more}", *({k: v for k, v in g.items() if k != "session"} for g in got))
        if all("session" in g for g in got):
            told = [_until(c, lambda m: m.get("msg", {}).get("type") in ("result", "control_request"), what="an answer on the side") for c in n.conns]
            n.eq(f"on the side {more}: what came", *map(_kinds, told))
    _told_codex(t)


def a_bot_on_codex(t):
    "a Codex chat made a Bot: its name, its folder and its tools are what Codex is given"
    n = _codexes(t)
    ids = _begun(n, prompt="Hello there")
    _ends(n, "its first turn")
    n.eq("made a Bot", *({k: v for k, v in g.items() if k != "session"} for g in _each(n, ids, op="bot", bot={"name": "Ada"})))
    _said(n, ids, "And now?")
    _ends(n, "as a Bot")
    _kept(n, ids, "a Bot")
    _told_codex(t)


def a_bot_on_antigravity(t):
    "a Bot on Antigravity: its name, and the servers its agent's given"
    n = _agys(t)
    ids = _begun(n, model="antigravity/gemini-4-neon", prompt="Hello there")
    _ends(n, "its first turn")
    n.eq("made a Bot", *({k: v for k, v in g.items() if k != "session"} for g in _each(n, ids, op="bot", bot={"name": "Ada"})))
    _said(n, ids, "And now?")
    _ends(n, "as a Bot")
    heard = [[json.loads(l) for l in EXE.sub("HOST", (x.root / "agy-heard.jsonl").read_text().replace(str(x.root), "ROOT")).splitlines()] for x in t.sides]
    t.eq("what agy was asked", *heard)
    last = [m for m in heard[0] if isinstance(m, dict) and m.get("method", "").startswith("session/") and "mcpServers" in m.get("params", {})][-1]
    if not {"chat", "mesh", "emission", "multiplex"} <= {s["name"] for s in last["params"]["mcpServers"]}:
        t.bad.append(f"the Rust host gives a Bot on Antigravity only {[s['name'] for s in last['params']['mcpServers']]}")


def a_bot_moved(t):
    "a Bot moved onto a model of another kind: rotated, its conversation kept as a past thread, and it goes on there"
    n = _codexes(t)
    got = [c.ask({"op": "start", "cwd": x.env["HOME"], "model": "opus", "attach": True, "prompt": "Hello there"}) for c, x in zip(n.conns, n.sides)]
    ids = [g["session"]["id"] for g in got]
    _ends(n, "its first turn")
    n.eq("made a Bot", *({k: v for k, v in g.items() if k != "session"} for g in _each(n, ids, op="bot", bot={"name": "Ada"})))
    got = _each(n, ids, op="rotate", model="codex/gpt-5.4")
    n.eq("moved", *({k: v for k, v in g.items() if k not in ("session", "thread")} for g in got))
    if any(g.get("op") != "rotated" for g in got):
        t.bad.append(f"not moved: {json.dumps(got)[:600]}")
        return
    kept = ("id", "title", "model", "bot", "bot_of", "rotated", "archived", "cli_id", "state", "mode", "effort")
    for one in ("session", "thread"):
        n.eq(f"its {one}", *({k: (g[one] or {}).get(k) for k in kept} for g in got), but=["bot.rotated_at"])
    for c in n.conns:
        c.told(0.5)
    _said(n, ids, "Still you?")
    _ends(n, "on Codex")
    _kept(n, ids, "moved")


def on_its_own_account(t):
    "a chat on a Codex account of its own: run in that account's folder; another picked for a chat that's there; and one that's gone"
    n = _codexes(t)
    ids = [{}, {}]
    # (by keys, made up: a key has no usage to be asked for anywhere)
    for name in ("One", "Two"):
        got = [c.ask({"op": "accounts", "what": "add", "provider": "codex", "name": name, "token": "sk-proj-" + name[0].lower() * 48}) for c in n.conns]
        if any("accounts" not in g or g.get("error") for g in got):
            raise ValueError(f"not added: {json.dumps(got)[:900]}")
        for k, g in enumerate(got):
            ids[k][name] = next((a["id"] for a in g["accounts"] if a.get("name") == name), "none")
    if "none" in ids[0].values():
        t.bad.append(f"the Rust host added none, which shows nothing: {json.dumps(got[0])[:400]}")
    def homes():
        """The folders Codex ran in since it was last asked, other than the CLI's own, by the key each has."""
        out = []
        for x in t.sides:
            heard = x.root / "codex-heard"
            those = {l[5:] for l in heard.read_text().splitlines() if l.startswith("home ")} - {str(x.root / "codex")}
            heard.write_text("")
            out.append(sorted(json.loads((x.root / h / "auth.json").read_text())["OPENAI_API_KEY"][-3:] for h in those))
        return out
    homes()
    named = lambda v: accounts._ids(v)
    got = [c.ask({"op": "start", "cwd": x.env["HOME"], "model": "codex/gpt-5.4", "attach": True, "prompt": "Hello there", "account": i["One"]}) for c, x, i in zip(n.conns, n.sides, ids)]
    if any("session" not in g for g in got):
        raise ValueError(f"not started: {json.dumps(got)[:900]}")
    chats = [g["session"]["id"] for g in got]
    n.eq("its account", *(named({k: g["session"].get(k) for k in ("account", "profile", "account_gone", "account_disabled")}) for g in got))
    _ends(n, "on One")
    n.eq("run in", *homes())
    # (the fake knows only the threads it has a note of in its folder, and refuses another with the wrong id: each is given them all)
    for x in t.sides:
        homes_of = [q.parent for q in (x.root / "config/baude/accounts").glob("codex-*/auth.json")]
        known = "".join(f.read_text() for h in homes_of if (f := h / "fake-threads").exists())
        for h in homes_of:
            (h / "fake-threads").write_text(known)
    n.eq("another picked", *(named({k: v for k, v in c.ask({"op": "accounts", "what": "use", "provider": "codex", "session": s, "id": i["Two"]}).items() if k != "session"}) for c, s, i in zip(n.conns, chats, ids)))
    _said(n, chats, "And now?")
    _ends(n, "on Two")
    n.eq("then run in", *homes())
    n.eq("taken away", *(named(c.ask({"op": "accounts", "what": "remove", "id": i["Two"]})) for c, i in zip(n.conns, ids)))
    n.eq("its account gone", *(named({k: g["session"].get(k) for k in ("account", "profile", "account_gone", "account_disabled", "state")}) for g in _each(n, chats, op="attach")))
    _kept(n, chats, "on its own account")


def spoken(t):
    "what's said in a voice call is put in a Codex chat's history, with no turn of its own; and what isn't taken"
    ids = _begun(t, prompt="Hello there")
    _ends(t, "its first turn")
    for role, text in (("user", " What time is it? "), ("assistant", "Four."), ("system", "x"), ("user", "  ")):
        got = _each(t, ids, op="input", msg={"type": "realtime_message", "role": role, "text": text})
        t.eq(f"{role} said {text!r}", *({k: v for k, v in g.items() if k != "session"} for g in got))
    told = [c.told(1) for c in t.conns]
    # (the stand-in can't put them in its history and says so, whenever that comes back: between them or after, once or for each)
    told = [[{k: v for k, v in m["msg"].items() if k != "uuid"} for m in x if m.get("msg")] for x in told]
    t.eq("what came", *([m for m in x if m.get("type") != "_stderr"] for x in told))
    t.eq("what went wrong", *(sorted({m["text"] for m in x if m.get("type") == "_stderr"}) for x in told))
    _said(t, ids, "Go on")
    _ends(t, "gone on")
    _kept(t, ids, "spoken")
    # (somebody who hasn't the chat open, and a chat that isn't Codex's)
    n = t.new()
    t.eq("not open", *({k: v for k, v in g.items() if k != "session"} for g in _each(n, ids, op="input", msg={"type": "realtime_message", "role": "user", "text": "Hi"})))
    t.ask("input", session=t.id("clock"), msg={"type": "realtime_message", "role": "user", "text": "Hi"})


def on_its_own_antigravity(t):
    "a chat on an Antigravity account of its own: agy run on that account's folder; another picked for a chat that's there; and one that's gone"
    n = _agys(t)
    ids = [{}, {}]
    named = lambda v: accounts._ids(v)
    for name in ("One", "Two"):
        for x in t.sides:
            (x.root / f"agy-{name}").mkdir()
        got = [c.ask({"op": "accounts", "what": "add", "provider": "antigravity", "name": name, "home": str(x.root / f"agy-{name}")}) for c, x in zip(n.conns, n.sides)]
        if any("accounts" not in g or g.get("error") for g in got):
            raise ValueError(f"not added: {json.dumps(got)[:900]}")
        for k, g in enumerate(got):
            ids[k][name] = next(a["id"] for a in g["accounts"] if a.get("name") == name)
    time.sleep(2)

    def ran():
        """What agy was asked of a chat since it was last looked at, each run's folders with it (a look at its models has no session/prompt)."""
        out = []
        for x in t.sides:
            heard = x.root / "agy-heard.jsonl"
            all = [json.loads(l) for l in EXE.sub("HOST", heard.read_text().replace(str(x.root), "ROOT")).splitlines()]
            heard.write_text("")
            out.append(all)
        return out
    ran()
    got = [c.ask({"op": "start", "cwd": x.env["HOME"], "model": "antigravity/gemini-4-neon", "attach": True, "prompt": "Hello there", "account": i["One"]}) for c, x, i in zip(n.conns, n.sides, ids)]
    if any("session" not in g for g in got):
        raise ValueError(f"not started: {json.dumps(got)[:900]}")
    chats = [g["session"]["id"] for g in got]
    n.eq("its account", *(named({k: g["session"].get(k) for k in ("account", "profile", "account_gone", "account_disabled")}) for g in got))
    _ends(n, "on One")
    heard = ran()
    n.eq("run on One", *heard)
    if "agy-One" not in json.dumps(heard[0]):
        t.bad.append(f"the Rust host's agy isn't run on that account's folder: {json.dumps(heard[0])[:600]}")
    n.eq("another picked", *(named({k: v for k, v in c.ask({"op": "accounts", "what": "use", "provider": "antigravity", "session": s, "id": i["Two"]}).items() if k != "session"}) for c, s, i in zip(n.conns, chats, ids)))
    _said(n, chats, "And now?")
    _ends(n, "on Two")
    n.eq("run on Two", *ran())
    n.eq("taken away", *(named(c.ask({"op": "accounts", "what": "remove", "id": i["Two"]})) for c, i in zip(n.conns, ids)))
    n.eq("its account gone", *(named({k: g["session"].get(k) for k in ("account", "profile", "account_gone", "account_disabled", "state")}) for g in _each(n, chats, op="attach")))
    _kept(n, chats, "on its own Antigravity")


def meta_on_codex(t):
    "Meta on Codex's model: what Codex is asked, with the app's own tools and prompt; a command it wants to run is declined, with nothing asked of its user"
    n = _codexes(t)
    ids = _begun(n, prompt="Hello there", app_tools=["app"], system="You're Meta.", title="Meta")
    _ends(n, "its first turn")
    _said(n, ids, "RUN one")
    told = [_until(c, lambda m: m.get("msg", {}).get("type") in ("result", "control_request"), what="a turn's end") for c in n.conns]
    n.eq("told to run", *map(_kinds, told))
    if any(m.get("msg", {}).get("type") == "control_request" for m in told[0]):
        t.bad.append("the Rust host asks its user")
    for x in t.sides:
        if not re.search(r'"decision": ?"decline"', (x.root / "codex-heard").read_text()):
            t.bad.append(f"{x.name}: the command wasn't declined")
    _kept(n, ids, "Meta on Codex")
    _told_codex(t)


def pictures_to_codex(t):
    "a picture sent in a Codex chat: how it's given to Codex, and how it's kept"
    n = _codexes(t)
    ids = _begun(n, prompt="Hello there")
    _ends(n, "its first turn")
    dot = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="
    _said(n, ids, [{"type": "text", "text": "What's this?"}, {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": dot}}])
    _ends(n, "with a picture")
    _kept(n, ids, "with a picture")
    _told_codex(t)
    if dot[:40] not in (t.sides[0].root / "codex-heard").read_text():
        t.bad.append("the Rust host's Codex is given no picture as one")
