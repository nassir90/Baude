"""Browsing and terminal tools, with stand-ins for Emission, Multiplex and a person's own MCP servers; a page browsed on a phone."""
import json, time

from hosts.chats import _turn
from hosts.tools import _said, _tools


EMISSION = '''#!/usr/bin/python3
"""A stand-in for Emission: answers on its profile's socket as apps/emission does, and writes down how it was started."""
import hashlib, json, os, socket, sys, threading, uuid
home = os.path.join(os.environ.get("XDG_DATA_HOME") or os.path.expanduser("~/.local/share"), "baude/FOLDER")
space = uuid.UUID("6b1f0d3e-3c4e-4f51-9b0e-7a1e5e6d2c11")
bot = sys.argv[sys.argv.index("--bot") + 1]
with open(os.path.join(home, "started.log"), "a") as f: f.write(json.dumps(sys.argv[1:]) + "\\n")
if "REFUSE" in " ".join(sys.argv): print("no page for you"); sys.exit(4)
pid = str(uuid.uuid5(space, "bot:" + bot))
run = os.path.realpath(os.environ["BAUDE_RUNTIME_DIR"])
name = hashlib.sha1(f"{home}\\0{pid}".encode()).hexdigest()[:20] + ".sock"
path = os.path.join(run, "FOLDER", name)
if len(path) > 100: path = f"/tmp/FOLDER-{os.getuid()}/{name}"
s = socket.socket(socket.AF_UNIX); s.bind(path); s.listen(20)
def one(c):
    f = c.makefile("rwb")
    for line in f:
        m = json.loads(line)
        said = {"asked": m}
        if m["op"] == "info": said = {"agent": True, "bot": bot}
        if m["op"] == "watch":
            for n in range(3): f.write(json.dumps({"frame": n, "w": 4, "h": 3, "jpeg": "AAAA", "view": [4, 3], "state": None if n else {"tabs": []}}).encode() + b"\\n")
            f.flush(); continue
        if m.get("url") == "https://no.test/": said = {"error": "it isn't there"}
        if m["op"] == "ack" or "ack" in m: f.write(json.dumps({"frame": m["ack"] + 100, "w": 1, "h": 1}).encode() + b"\\n"); f.flush(); continue
        f.write(json.dumps(said).encode() + b"\\n"); f.flush()
threading.Timer(60, os._exit, [0]).start()
while True: threading.Thread(target=one, args=(s.accept()[0],), daemon=True).start()
'''


OWN = {"emission": ("emission-blood-agent", "emission-blood"), "multiplex": ("multiplex-blood",)}


def _kept(t):
    """Each side's folder of what its browsers keep."""
    return [side.root / "data/baude" / name for side, name in zip(t.sides, ("emission", "emission-blood"))]


def _stand_in(t, name, text):
    # (our host starts our own, by their own commands' names, which listen in folders of their own)
    # (Emission's two: a Bot's out of sight, and the person's window)
    for side, called, folder in ((t.sides[0], name, name), *((t.sides[1], x, f"{name}-blood") for x in OWN[name])):
        p = side.root / "bin" / called
        p.parent.mkdir(exist_ok=True)
        p.write_text(text.replace("FOLDER", folder))
        p.chmod(0o755)


def browsed(t):
    "a Bot's browser: started for its first call and kept, its answers and errors carried; watched; refused calls; one that can't start"
    _stand_in(t, "emission", EMISSION)
    bot = {"id": t.id("juniper"), "name": "Juniper"}
    t.ask("emission_watch", bot=bot, lazy=True)
    t.ask("emission", bot=bot, call={"op": "tabs"})
    t.ask("emission", bot=bot, call={"op": "navigate", "url": "https://no.test/"})
    t.ask("emission", bot=bot, call={"op": "exit_nodes"})
    t.ask("emission", bot=bot, call={"op": "quit"})
    t.ask("emission", bot=bot)
    t.ask("emission", call={"op": "tabs"})
    t.ask("emission", default=True, call={"op": "tabs"})
    t.ask("emission", default=True, call={"op": "screenshot"})
    t.ask("browser_open")
    t.ask("emission_watch", bot=bot, max_w=400, max_h=300)
    t.told(1)
    t.ask("emission_watch", bot=bot)
    for c in t.conns:
        c.send({"op": "emission_watch_say", "line": {"ack": 2}})
        c.send({"op": "emission_watch_say", "line": {"other": 2}})
    t.told(1)
    t.ask("emission", bot={"id": t.id("fern"), "name": "REFUSE"}, call={"op": "tabs"})
    t.eq("how each was started", *((at / "started.log").read_text() for at in _kept(t)))
    t.eq("the profiles", *(json.loads((at / "profiles.json").read_text()) for at in _kept(t)))


def browsing_tools(t):
    "a chat's and a Bot's browser tools: whose browser each drives, a page's answer, several at once"
    _stand_in(t, "emission", EMISSION)
    for who in ("clock", "juniper", "bulbs"):
        _tools(t, who, ("emission", "tabs_context", {}), ("emission", "navigate", {"url": "https://harbour.test/"}), ("emission", "navigate", {"url": "https://no.test/"}))
    t.eq("whose", *((at / "started.log").read_text() for at in _kept(t)))


def at_its_browser(t):
    "a chat said to be at its browser while it is, and not after"
    _stand_in(t, "emission", EMISSION)
    s = t.id("juniper")
    for c in t.conns:
        c.ask({"op": "attach", "session": s, "live": True})
        c.ask({"op": "input", "session": s, "msg": {"type": "user", "message": {"role": "user", "content": "BROWSE 1"}}})
    # (it opens a page, presses and scrolls in it, then says what it saw)
    seen, end = [[], []], time.time() + 9
    while time.time() < end:
        for c, had in zip(t.conns, seen):
            now = c.ask({"op": "attach", "session": s})["session"]["acting"]
            if not had or had[-1] != now: had.append(now)
        time.sleep(0.05)
    t.eq("at it", *seen)
    if seen[1] not in ([False, True, False], [True, False]): t.bad.append(f"ours: {seen[1]}")


def on_a_phone(t):
    "a Bot's browser on a phone: its calls carried there and answered, a PDF kept here, another phone in its place, and Emission's again"
    _stand_in(t, "emission", EMISSION)
    bot = {"id": t.id("juniper"), "name": "Juniper"}
    phone, other = t.new(), t.new()
    phone.ask("emission_serve", bot=t.id("clock"), on=True)
    phone.ask("emission_serve")
    phone.ask("emission_serve", bot=bot["id"], on=True)
    t.ask("emission_watch", bot=bot)
    pdf = "JVBERi0xLjQK"
    for call, answer in (({"op": "tabs"}, {"result": {"tabs": []}}), ({"op": "navigate", "url": "x"}, {"error": "no page"}), ({"op": "wait"}, {}), ({"op": "save_pdf"}, {"result": {"data": pdf, "title": "A: lamp", "url": "https://harbour.test/", "name": "x"}}),
                         ({"op": "save_pdf", "path": "Lamps/one"}, {"result": {"data": pdf, "title": "", "url": ""}}), ({"op": "save_pdf"}, {"result": {"data": "AAAA"}})):
        sent = [c.send({"op": "emission", "bot": bot, "call": call}) for c in t.conns]
        carried = [next(m for m in c.told(0.6) if m["op"] == "emission_call") for c in phone.conns]
        t.eq("carried", *({k: v for k, v in m.items() if k != "id"} for m in carried))
        for c, m in zip(phone.conns, carried):
            c.send({"op": "emission_answer", "id": m["id"], **answer})
        t.eq(f"{call['op']}, answered", *([m for m in c.told(0.6) if m.get("req") == n] for c, n in zip(t.conns, sent)))
    t.eq("PDFs", *(sorted(str(p.relative_to(side.root)) for p in side.root.rglob("*.pdf")) for side in t.sides))
    other.ask("emission_serve", bot=bot["id"], on=True)
    phone.told(0.5)
    other.ask("emission_serve", bot=bot["id"], on=False, urls=["https://harbour.test/a"], note="Two tabs")
    time.sleep(0.5)
    t.eq("what its next browser tells it", *({p.name: p.read_text() for p in (at / "profiles").glob("*.*")} for at in _kept(t)))
    t.ask("emission", bot=bot, call={"op": "tabs"})


MULTIPLEX = '''#!/usr/bin/python3
"""A stand-in for Multiplex's window: one terminal, on its process's socket."""
import json, os, socket, sys, threading
run = os.path.realpath(os.environ["BAUDE_RUNTIME_DIR"])
if os.path.exists(os.path.join(run, "refuse")): print("no screen"); sys.exit(2)
name = next((n for n in ("multiplex-blood", "multiplex") if os.path.isdir(os.path.join(run, n))), "multiplex")     # (ours has a folder of its own)
path = os.path.join(run, name, f"{os.getpid()}.sock")
if len(os.path.join(run, "multiplex", "4194304.sock")) > 100: path = f"/tmp/multiplex-{os.getuid()}/{os.getpid()}.sock"
s = socket.socket(socket.AF_UNIX); s.bind(path); s.listen(20)
threading.Timer(60, os._exit, [0]).start()
while True:
    c = s.accept()[0]; f = c.makefile("rwb"); m = json.loads(f.readline())
    said = {"asked": {k: v for k, v in m.items() if k != "terminal"}, "argv": sys.argv[1:]}
    if m["op"] == "info": said = {"opens": True}
    if m["op"] == "list": said = {"terminals": [{"id": "T.1", "title": "one"}]}
    if m["op"] == "open": said = {"terminal": "T.1"}
    if m.get("text") == "no": said = {"error": "it's closed"}
    f.write(json.dumps(said).encode() + b"\\n"); f.flush(); c.close()
'''


def terminals(t):
    "terminals: none, the window started for one, those there, typed in, refused calls; and one that can't start"
    _stand_in(t, "multiplex", MULTIPLEX)
    bot = {"id": t.id("juniper"), "name": "Juniper"}
    for side in t.sides:
        (side.root / "run/refuse").touch()
    t.ask("multiplex", bot=bot, call={"op": "open"})
    for side in t.sides:
        (side.root / "run/refuse").unlink()
    t.ask("multiplex", bot=bot, call={"op": "list"})
    t.ask("multiplex", bot=bot, call={"op": "open", "command": "ls"})
    t.ask("multiplex", bot=bot, call={"op": "list"})
    pids = []
    for side in t.sides:
        at = next(p for n in ("multiplex-blood", "multiplex") if (p := side.root / "run" / n).is_dir())
        at = at if len(str(at.resolve() / "4194304.sock")) <= 100 else __import__("pathlib").Path(f"/tmp/multiplex-{__import__('os').getuid()}")
        pids.append([p.stem for p in at.glob("*.sock")])
    for call in ({"op": "type", "text": "x"}, {"op": "type", "text": "no", "timeout": "2"}, {"op": "read"}):
        t.eq(call["op"], *(c.ask({"op": "multiplex", "bot": bot, "call": {**call, "terminal": f"{p[-1]}.1"}}) for c, p in zip(t.conns, pids)))
    t.ask("multiplex", bot=bot, call={"op": "read", "terminal": "1.1"})
    t.ask("multiplex", bot=bot, call={"op": "read", "terminal": "x"})
    t.ask("multiplex", bot=bot, call={"op": "read"})
    t.ask("multiplex", bot=bot, call={"op": "dance"})
    t.ask("multiplex", call={"op": "list"})
    t.ask("multiplex", bot=bot)
    _tools(t, "juniper", ("multiplex", "list_terminals", {}), ("multiplex", "open_terminal", {"command": "ls"}))


def driven_by_a_script(t):
    "a run's script at its Bot's browser and terminals, several steps at once, whose they're said to be, what goes wrong raised; and a chat started by it (ours alone: the Rust host finds the SDK in a checkout only)"
    _stand_in(t, "emission", EMISSION); _stand_in(t, "multiplex", MULTIPLEX)
    c, s = t.conns[1], t.id("juniper")
    script = ("import baudetask, json\nfrom baudetask import emission, terminal, sessions\nsay = lambda x: baudetask.say(json.dumps(x))\n"
              "say(emission.batch(actions=[{'name': 'navigate', 'input': {'url': 'https://harbour.test/'}}, {'name': 'find', 'input': {'query': 'lamp'}}]))\n"
              "say(terminal.open(command='ls'))\n"
              "def tried(f, *a, **k):\n    try: say(['no error', f(*a, **k)])\n    except Exception as e: say([type(e).__name__, str(e)])\n"
              "tried(emission.navigate, url='https://no.test/')\ntried(terminal.type, terminal='1.1', text='no')\n"
              "got = sessions.start('Count the lamps', title='Lamps')\nsay([got.failed, bool(got.text), sorted(got)])\n")
    c.ask({"op": "attach", "session": s, "live": True})
    c.ask({"op": "input", "session": s, "msg": {"type": "user", "message": {"role": "user", "content": "TOOL mesh inline_task " + json.dumps({"script": script, "runtime": "python", "wait": True})}}})
    got = _said(_turn(c, s, 40))[0]["gave"][0]
    t.eq("said", [[{"asked": {"op": "navigate", "url": "https://harbour.test/"}}, {"asked": {"op": "find", "query": "lamp"}}], {"terminal": "T.1"}, ["Refused", "it isn't there"],
                  ["Refused", "no terminal 1.1: its process has gone (list_terminals: the ones there are)"], [False, True, ["failed", "host", "session", "text"]]],
         [json.loads(x["text"]) for x in got["log"] if x["kind"] == "say"])
    kept = json.loads((_kept(t)[1] / "profiles.json").read_text())
    if '"Juniper"' not in json.dumps(kept): t.bad.append(f"whose browser: {kept}")


def reads_containers_and_clusters(t):
    "a run's script reads the made-up Docker and cluster: contexts, objects, a log, and what can't be read raised (ours alone, as driven_by_a_script)"
    c, s = t.conns[1], t.id("juniper")
    script = ("import baudetask, json\nfrom baudetask import docker, kube\nsay = lambda x: baudetask.say(json.dumps(x))\n"
              "say('harbour' in [x.name for x in docker.contexts()])\nsay('harbour-web' in str(docker.ps(context='harbour')))\n"
              "log = lambda **k: len(docker.logs(page='running', id='harbour-web', context='harbour', **k))\nsay(0 < log(tail=3) < log())\n"
              "say('harbour' in [x.name for x in kube.contexts()])\npods = kube.pods(context='harbour')\nsay([len(pods) > 200, len({p.namespace for p in pods}) > 1])\n"
              "web = next(p for p in pods if p.name.startswith('web-') and p.namespace == 'harbour')\nsay(web.name in str(kube.get(web, context='harbour')))\nsay(bool(kube.logs(web, tail=5, context='harbour')))\n"
              "try: say(['no error', str(kube.pods(context='nowhere'))[:80]])\nexcept Exception as e: say([type(e).__name__, bool(str(e))])\n")
    c.ask({"op": "attach", "session": s, "live": True})
    c.ask({"op": "input", "session": s, "msg": {"type": "user", "message": {"role": "user", "content": "TOOL mesh inline_task " + json.dumps({"script": script, "runtime": "python", "wait": True})}}})
    got = _said(_turn(c, s, 40))[0]["gave"][0]
    said = [json.loads(x["text"]) for x in got["log"] if x["kind"] == "say"]
    t.eq("said", [True, True, True, True, [True, True], True, True, ["Refused", True]], said)
    if len(said) != 8: t.bad.append(f"the run: {json.dumps(got)[-900:]}")


SERVER = r'''
import json, sys
for line in sys.stdin:
    msg = json.loads(line)
    mid, method = msg.get("id"), msg.get("method")
    if mid is None or method is None: continue
    if method == "initialize":
        print(json.dumps({"jsonrpc": "2.0", "id": 1, "method": "ping"}), flush=True)
        res = {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "fake", "version": "1"}}
    elif method == "tools/list":
        res = {"tools": [{"name": "fail"}]} if msg.get("params", {}).get("cursor") else {"tools": [{"name": "add"}], "nextCursor": "p2"}
    elif method == "tools/call" and msg["params"]["name"] == "add":
        a = msg["params"]["arguments"]; res = {"content": [{"type": "text", "text": str(a["a"] + a["b"])}]}
    elif method == "tools/call" and msg["params"]["name"] == "stop": sys.exit(1)
    elif method == "tools/call" and msg["params"]["name"] == "sleep": continue
    else: print(json.dumps({"jsonrpc": "2.0", "id": mid, "error": {"code": -32601, "message": "no such method"}}), flush=True); continue
    print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": res}), flush=True)
'''


def servers_of_claudes(t):
    "a script's way to this machine's MCP servers: listed without their secrets, one's tools, a call, and what goes wrong"
    for side in t.sides:
        (side.root / "fake.py").write_text(SERVER)
        at = side.root / "claude/.claude.json"
        d = json.loads(at.read_text()) if at.exists() else {}
        fake = {"command": "${PYTHON_THERE:-python3}", "args": ["-u", str(side.root / "fake.py")], "env": {"K": "v"}}
        d |= {"mcpServers": {"fake": fake, "web": {"type": "http", "url": "https://u:p@mcp.example.test/x?token=1"}}}
        d["projects"] = {**d.get("projects", {}), "/p": {"mcpServers": {"fake": {"command": "no-such-program"}, "db": {"command": "db"}}}, "/q": {"mcpServers": {"db": {"command": "db"}}}}
        at.write_text(json.dumps(d))
    t.ask("mcp_servers")
    t.ask("mcp_call", server="fake")
    t.ask("mcp_call", server="fake", tool="add", arguments={"a": 2, "b": 3})
    for more in ({"tool": "nope"}, {"tool": "stop"}, {"tool": "sleep", "timeout": 1}, {"project": "/p"}):
        t.ask("mcp_call", server="fake", **more)
    for server in ("web", "db", "nobody"):
        t.ask("mcp_call", server=server)


