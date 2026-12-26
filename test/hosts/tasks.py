"""A Bot's tasks: set, shown, run, stopped, bound; a script's own words to its host, its ask of a person, a pushed branch."""
import http.server, json, pathlib, shutil, subprocess, threading, time

PIXEL = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="
# How long something took, and what a run's process was; the reference asks no operators.
OWN = ["run.seconds", "run.pgid", "task.last.seconds", "task.last.pgid", "runs[].seconds", "runs[].pgid", "tasks[].last.seconds", "tasks[].last.pgid", "inline[].seconds", "inline[].pgid"]
# A script's own way to its host, with nothing but Python: what the SDK does.
WIRE = """
import json, os, socket, sys
s = socket.socket(socket.AF_UNIX); s.connect(os.environ["BAUDE_SOCKET"]); f = s.makefile("rb"); n = 0
run, token = os.environ["BAUDE_TASK_RUN"], os.environ["BAUDE_TASK_TOKEN"]
def ask(op, **more):
    global n
    n += 1
    s.sendall(json.dumps({"op": op, "req": n, **more}).encode() + b"\\n")
    while True:
        got = json.loads(f.readline())
        if got.get("req") == n:
            return got
"""


class _Runs:
    """Each host's own ids for the runs and asks made, said as one."""

    def __init__(self, t, session):
        self.t, self.s, self.made = t, session, []

    def eq(self, what, *got, but=()):
        out = []
        for k, g in enumerate(got):
            text = json.dumps(g)
            for n, pair in enumerate(self.made):
                text = text.replace(pair[k], f"made-{n}")
            g = json.loads(text)
            # (asked again and again till a run's over, as often as each takes)
            out.append({k: v for k, v in g.items() if k != "req"} if isinstance(g, dict) else g)
        return self.t.eq(what, *out, but=[*OWN, *but])

    def ask(self, op, but=(), n=None, **more):
        """`n`: the made one it's about, as its run or its ask."""
        got = [c.ask({"op": op, "session": self.s, **more, **({} if n is None else {"run": self.made[n][k]})}) for k, c in enumerate(self.t.conns)]
        self.eq(op, *got, but=but)
        return got

    def run(self, but=(), **more):
        got = [c.ask({"op": "run_task", "session": self.s, **more}) for c in self.t.conns]
        if all("run" in g for g in got):
            self.made.append([g["run"]["id"] for g in got])
        self.eq("run_task", *got, but=but)
        return len(self.made) - 1

    def over(self, n, s=20, but=()):
        """The run once it's over, with its log, on both."""
        out = []
        for k, c in enumerate(self.t.conns):
            end = time.time() + s
            while (got := c.ask({"op": "task_run", "session": self.s, "run": self.made[n][k], "pictures": True}))["run"]["status"] in ("running", "asking") and time.time() < end:
                time.sleep(0.1)
            # (what a script says and what it writes come by two ways: in no order between them)
            got["log"].sort(key=lambda l: (l["kind"], l["text"]))
            out.append(got)
        self.eq("task_run", *out, but=but)
        return out


def _made(t):
    # (what the clock's zone is called is found as a host starts)
    time.sleep(0.6)
    return _Runs(t, t.id("juniper"))


def kept(t):
    "a task set, changed, shown and gone; and what's refused"
    r = _made(t)
    r.ask("tasks")
    r.ask("tasks", set={"id": "hi", "name": "  Say   hi ", "runtime": "shell", "script": "echo hi\n", "form": [{"name": "n", "type": "number", "default": 4}, {"name": "who", "type": "text", "required": True, "label": "Who"}],
                        "triggers": [{"id": "s", "kind": "schedule", "every": 30}, {"id": "d", "kind": "schedule", "at": "9:05", "days": [0, 2]}], "variables": [{"name": "Translation Model", "type": "model", "description": " which "}, {"name": "Where", "type": "host"}],
                        "timeout_s": 5, "stop_on": ["BAD", "BAD"], "notify_exit": True})
    r.ask("task", id="hi")
    r.ask("task", id="hi", script=True)
    r.ask("tasks", set={"id": "hi", "name": "Again", "paused": True, "notify_failure": False, "triggers": []})
    r.ask("task", id="hi", script=True)
    r.ask("task_bind", id="hi", name="Translation Model", binding={"value": "claude-nothing-1", "effort": " high "})
    r.ask("task_bind", id="hi", name="Where", binding="Nowhere")
    r.ask("task_bind", id="hi", name="Where", binding=None)
    r.ask("task_bind", id="hi", name="Nothing", binding="x")
    for bad in ({"name": "x"}, {"script": "x", "runtime": "ruby"}, {"script": "x", "stop_on": [""]}, {"script": "x", "form": [{"name": "a", "type": "text"}, {"name": "a", "type": "text"}]}, {"script": "x", "triggers": [{"kind": "moon"}]},
                {"script": "x", "triggers": [{"kind": "schedule", "every": 2}]}, {"script": "x", "triggers": [{"kind": "schedule", "at": "25:00"}]}, {"script": "x", "triggers": [{"kind": "git_push", "repo": "", "branch": "a b"}]},
                {"script": "x", "variables": [{"name": "a b", "type": "text"}, {"name": "A-b", "type": "text"}]}):
        # (the Rust host has no words for two variables with one name, and gives their key)
        r.ask("tasks", set=bad, but=["error"] if len(bad.get("variables", [])) == 2 else [])
    r.ask("task", id="nothing")
    r.ask("run_task", id="nothing")
    r.over(r.run(id="hi", inputs={"n": "many"}))
    n = r.run(id="hi")
    r.ask("task_run", run="nothing")
    r.ask("task_stop", run="nothing")
    r.ask("answer_task", run="nothing", text="x")
    for kind in ("host", "text", "nonsense"):
        r.ask("task_choices", type=kind)
    t.files("bots/Juniper/tasks/tasks.json")
    r.over(n)
    r.ask("tasks", delete="hi")
    t.files("bots/Juniper/tasks")
    r.ask("tasks", session=t.id("clock"))


def ran(t):
    "a task run by hand: its inputs, output, end, one skipped while it goes, one stopped, one that fails, one too slow"
    r = _made(t)
    r.ask("tasks", set={"id": "hi", "name": "Hi", "runtime": "shell", "script": "echo \"$BAUDE_IN_WHO, $BAUDE_IN_N\"; echo oh >&2; echo \"$BAUDE_TASK_NAME $BAUDE_TASK_INPUTS $BAUDE_TASK_PAYLOAD\"", "notify_failure": False,
                        "form": [{"name": "n", "type": "number", "default": 4}, {"name": "who", "type": "text"}]})
    r.over(r.run(id="hi", inputs={"who": "Ada", "n": "7"}, description="Says hi\nto Ada"))
    r.ask("tasks", set={"id": "slow", "name": "Slow", "runtime": "shell", "script": "echo up; sleep 30", "notify_failure": False})
    n = r.run(id="slow")
    time.sleep(0.7)
    r.run(id="slow")
    r.ask("run_task", id="slow", but=["run.id"])
    r.ask("task_stop", n=n, but=["log[]", "run.status", "run.ended", "run.error", "run.exit"])
    r.over(n)
    r.over(r.run(script="echo one; echo it BROKE; sleep 20", runtime="shell", name="Once", stop_on=["BROKE"], waited=True))
    r.over(r.run(script="import sys; print('out'); sys.exit(3)", waited=True))
    r.over(r.run(script="sleep 30", runtime="shell", timeout_s=10, waited=True), 30)
    r.ask("run_task", script=" ")
    r.ask("tasks")
    t.eq("their records", *(sorted(json.loads(p.read_text())["status"] for p in (x.data / "bots/Juniper/tasks/runs").glob("*.json")) for x in t.sides))


def ended(t):
    "a task its Bot's told the end of: a turn of the Bot's own, begun once it's at rest"
    r = _made(t)
    r.ask("tasks", set={"id": "hi", "name": "Hi", "runtime": "shell", "script": "echo done here", "notify_exit": True})
    r.over(r.run(id="hi"))
    said = []
    for x in t.sides:
        def there():
            text = (next((x.root / "claude/projects").glob(f"*/{r.s}.jsonl"))).read_text()
            return text if "done here" in text and "Taken in" in text.split("done here")[-1] else None
        end = time.time() + 15
        while not (got := there()) and time.time() < end:
            time.sleep(0.2)
        last = [m for m in map(json.loads, (got or "{}").splitlines()) if m.get("type") == "user"][-1:]
        said.append([m["message"]["content"] for m in last])
    r.eq("what it's told", *said)


SDK = pathlib.Path(__file__).resolve().parents[2] / "sdk/python"


def _sdk(t):
    """The task SDK in each one's checkout, where a host puts it on a script's path."""
    for x in t.sides:
        shutil.copytree(SDK, pathlib.Path(x.env["BAUDE_CHECKOUT"]) / "sdk/python", ignore=shutil.ignore_patterns("__pycache__"))


def agents(t):
    "a run starts a chat with the SDK and waits for its answer; it's under the run's Bot and kept with the run"
    _sdk(t)
    r = _made(t)
    script = """
import baudetask as task
said = task.agent("Say hello", title="First")
print("sdk", said["failed"], "short answer" in said["text"])
"""
    r.ask("tasks", set={"id": "a", "name": "Agents", "script": script})
    n = r.run(id="a")
    over = r.over(n, 60, but=["log[].at", "run.chats"])
    t.eq("one chat kept with it", *(len(o["run"].get("chats") or []) for o in over))
    _under = lambda c: sorted((s.get("title"), s.get("spawned_by") == r.s, (s.get("task_run") or {}).get("name")) for s in _chats(c) if s.get("task_run"))
    t.eq("as they're listed", *map(_under, t.new().conns))


def _chats(c):
    return c.ask({"op": "subscribe", "archived": True})["sessions"]


def queued(t):
    "a task's question of its Bot at a turn: queued there, asked as the turn ends, answered by its own turn; the listing says the run and its ask"
    _sdk(t)
    r = _made(t)
    listed = lambda c: next(s for s in c.ask({"op": "subscribe", "archived": True})["sessions"] if s["id"] == r.s)
    t.ask("input", session=r.s, msg={"type": "user", "message": {"role": "user", "content": "SLOW 40"}})
    n = r.run(script="import baudetask as task; print(task.ask('Which lamp?'))", name="Asks")
    time.sleep(1.5)
    now = [listed(c) for c in t.new().conns]
    r.eq("as it's listed, its Bot at a turn", *({"state": s["state"], "runs": s["task_runs"], "asks": len(s["task_asks"])} for s in now), but=["runs[].started"])
    r.over(n, 40)
    now = [listed(c) for c in t.new().conns]
    r.eq("as it's listed after", *({"runs": s["task_runs"], "asks": s["task_asks"]} for s in now))


def scripted(t):
    "a script and the task SDK: what it says, masks, shows, asks and reads; what it's refused; and its failure"
    r = _made(t)
    _sdk(t)
    script = f"""
import base64, os, sys, tempfile
import baudetask as task
def no(f):
    try:
        print("did", f())
    except Exception as e:
        print("no", type(e).__name__, str(e).replace(where, "FOLDER"))
print(task.inputs, task.vars.where, task.bot if hasattr(task, "bot") else "")
where = tempfile.mkdtemp()
shot = os.path.join(where, "lamp.png")
open(shot, "wb").write(base64.b64decode("{PIXEL}"))
print(task.secret("hush123"))
task.say("the key is", "hush123", pictures=[shot])
os.mkfifo(os.path.join(where, "pipe.png"))
no(lambda: task.say("x", pictures=[os.path.join(where, "pipe.png")]))
no(lambda: task.say("x", pictures=[os.path.join(where, "gone.png")]))
open(os.path.join(where, "words.png"), "w").write("words")
no(lambda: task.say("x", pictures=[os.path.join(where, "words.png")]))
asked = task.inbox("Oil it?", ["Yes", {{"label": "No", "style": "red"}}], form=[{{"name": "drops", "type": "number", "default": 2}}], pictures=[shot])
print(asked.version, asked.poll(), asked.revise(body="Oil it now?"))
asked.withdraw()
no(asked.poll)
print(asked.status)
no(lambda: task.decide("a lamp", task.noul("Is it lit?", images=[shot])))
print(task.deciders())
print([h.name for h in task.hosts()], task.hosts()[0].id == os.environ["BAUDE_TASK_BOT"].split('"host":')[1].split('"')[1])
no(lambda: task.chats.on("Nowhere").call())
@task.main
def go(inputs):
    raise ValueError("the lamp is out")
"""
    r.ask("tasks", set={"id": "s", "name": "Scripted", "script": script, "notify_failure": False, "form": [{"name": "n", "type": "number", "default": 4}], "variables": [{"name": "Where", "type": "host"}]})
    r.ask("task_bind", id="s", name="Where", binding="Workshop")
    r.over(r.run(id="s"), 60)


class _Decider(http.server.BaseHTTPRequestHandler):
    """Stands in for a decider: what it was asked is in `asked`, its pictures among it."""
    asked = []
    def log_message(self, *_): pass
    def say(self, body):
        body = json.dumps(body).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def do_GET(self): self.say({"status": "ok", "model": "seeing-1", "vision": "blind" not in self.path})
    def do_POST(self):
        asked = json.loads(self.rfile.read(int(self.headers.get("Content-Length") or 0)))
        self.asked.append((self.path, asked))
        answer = {"choice": {"type": "choice", "choice": "brass", "probabilities": {"brass": 0.8, "tin": 0.2}, "confidence": 0.8},
                  "noul": {"type": "noul", "noul": 0.25}, "score": {"type": "score", "score": 1.5, "legend": {"0": "dull", "1": "fair", "2": "bright"}, "probabilities": {"0": 0.1, "1": 0.3, "2": 0.6}, "confidence": 0.6}}
        self.say({"model": "seeing-1", "latency_ms": 12.5, "answers": {k: answer[q["type"]] for k, q in asked["questions"].items()}})


def decided_by_a_script(t):
    "a script's choice, noul and score about pictures, answered by a decider that sees and refused by one that doesn't: each picture sent once"
    r = _made(t)
    _sdk(t)
    _Decider.asked = []
    there = http.server.ThreadingHTTPServer(("127.0.0.1", 0), _Decider)
    there.daemon_threads = True
    threading.Thread(target=there.serve_forever, daemon=True).start()
    try:
        for name in ("Seeing", "Blind"):
            r.ask("deciders", what="add", name=name, url=f"http://127.0.0.1:{there.server_port}/{name.lower()}/v1")
        r.ask("deciders", what="test", id="blind")
        script = f"""
import base64, os, tempfile
import baudetask as task
shot = os.path.join(tempfile.mkdtemp(), "lamp.png")
open(shot, "wb").write(base64.b64decode("{PIXEL}"))
def tell(d): print(d, d.scores, d.model)
tell(task.decide("a lamp", task.choice("Of what?", {{"brass": "yellow", "tin": None}}, images=[shot])))
tell(task.decide("a lamp", task.noul("Is it lit?", true="it glows", images=[shot]), model="seeing"))
tell(task.decide({{"room": "hall"}}, task.score("How bright?", ["dull", "fair", "bright"], images=[shot])))
got = task.decide("two", {{"a": task.choice("Of what?", ["brass", "tin"], images=[shot]), "b": task.noul("Lit?", images=[shot])}}, images=[shot])
for k in sorted(got): tell(got[k])
try: print("did", task.decide("a lamp", task.noul("Lit?", images=[shot]), model="blind"))
except Exception as e: print("no", type(e).__name__, e)
"""
        r.over(r.run(script=script, waited=True), 60)
    finally:
        there.shutdown()
        there.server_close()
    # (both hosts ask it, in no order between them: each question comes twice, the same)
    asked = sorted(_Decider.asked, key=json.dumps)
    t.eq("what the decider was asked", asked[0::2], asked[1::2])
    t.eq("pictures it was given", [1] * 8, [len(a.get("images") or []) for _, a in asked])


def spoken(t):
    "a run's script says things, shows a picture, keeps a secret and asks a person"
    r = _made(t)
    script = WIRE + f"""
print(ask("task_report", run=run, token="no", say="x")["error"])
print(ask("task_report", run=run, token=token, say="starting")["op"])
print(ask("task_report", run=run, token=token, secret="hush123", say="the key is hush123")["op"])
print(ask("task_report", run=run, token=token, secret="ab")["op"])
print("on its own: hush123")
print(ask("task_report", run=run, token=token, say="look", pictures=[{{"name": "a.png", "data": "{PIXEL}"}}, {{"name": "a.png", "data": "{PIXEL}"}}])["op"])
print(ask("task_report", run=run, token=token, say="no", pictures=[{{"name": "b.png", "data": "aGk="}}])["op"])
print(ask("hello", client="task", task={{"run": run, "token": "no"}})["error"])
print(ask("hello", client="task", task={{"run": run, "token": token}})["op"])
a = ask("inbox_raise", run=run, token=token, title="With hush123?", body="Shall I?", buttons=[{{"label": "Yes"}}, {{"label": "No"}}], form=[{{"name": "why", "type": "text"}}])
got = ask("inbox_wait", run=run, token=token, ask=a["ask"], timeout=20)
print({{k: got.get(k) for k in ("op", "status", "answer")}})
"""
    n = r.run(script=script, waited=True)
    made = []
    for c in t.conns:
        end = time.time() + 15
        while not (mine := [a for a in c.ask({"op": "inbox"})["asks"] if a.get("run") in r.made[n]]) and time.time() < end:
            time.sleep(0.1)
        made.append(mine[0]["id"])
        c.asked = mine
    r.made.append(made)
    r.eq("its ask", *(c.asked for c in t.conns), but=["[].for_operator"])
    r.ask("task_run", n=n, but=["log[]", "log"])
    r.eq("answered", *(c.ask({"op": "inbox_press", "ask": a, "button": 0, "values": {"why": "Because"}}) for c, a in zip(t.conns, made)))
    r.over(n, but=["log[].text"])
    logs = [[l["text"] for l in c.ask({"op": "task_run", "session": r.s, "run": r.made[n][k]})["log"] if "'at'" not in l["text"]] for k, c in enumerate(t.conns)]
    r.eq("its log", *(sorted(x) for x in logs))


def pushed(t):
    "a branch pushed to runs its task, with what was pushed"
    r = _made(t)
    for x in t.sides:
        repo = x.root / "home/projects/pushed"
        g = lambda *a, repo=repo: subprocess.run(["git", "-C", str(repo), "-c", "user.name=Ada", "-c", "user.email=ada@example.com", *a], check=True, capture_output=True, env={"PATH": "/usr/bin:/bin", "HOME": str(x.root / "home"), "GIT_AUTHOR_DATE": "1700000000 +0000", "GIT_COMMITTER_DATE": "1700000000 +0000"})
        repo.mkdir(parents=True)
        g("init", "-q", "-b", "main")
        g("commit", "-q", "--allow-empty", "-m", "One")
        x.commit = g
    for c, x in zip(t.conns, t.sides):
        repo = str(x.root / "home/projects/pushed")
        c.got = c.ask({"op": "tasks", "session": r.s, "set": {"id": "p", "runtime": "shell", "script": "echo $BAUDE_TASK_PAYLOAD", "notify_failure": False, "triggers": [{"id": "g", "kind": "git_push", "repo": repo, "branch": "main", "poll_s": 10}, {"id": "h", "kind": "git_push", "repo": repo, "branch": "gone", "poll_s": 10}]}})
    r.eq("tasks", *(c.got for c in t.conns))
    time.sleep(2.5)
    r.ask("task", id="p")
    for x in t.sides:
        x.commit("commit", "-q", "--allow-empty", "-m", "Two: the second")
    end = time.time() + 25
    while time.time() < end and not all(any(x["status"] == "done" for x in c.ask({"op": "task", "session": r.s, "id": "p"})["runs"]) for c in t.conns):
        time.sleep(0.5)
    ran = [c.ask({"op": "task", "session": r.s, "id": "p"})["runs"] for c in t.conns]
    if not r.eq("run by its push", *([x["status"] for x in runs] for runs in ran)) or not ran[0]:
        return t.bad.append(f"no run: {ran}, {[c.ask({'op': 'task', 'session': r.s, 'id': 'p'})['task'] for c in t.conns]}")
    r.made.append([runs[0]["id"] for runs in ran])
    r.ask("task", id="p")
    r.over(0)


def output(t):
    "a background task's output, if its chat's transcript names it"
    s = t.id("clock")
    for c, x in zip(t.conns, t.sides):
        file, no = x.root / "home/b1.output", x.root / "home/other.txt"
        file.write_text("said\n" * 2000)
        no.write_text("no")
        chat = next((x.root / "claude/projects").glob(f"*/{s}.jsonl"))
        with open(chat, "a") as f:
            f.write(json.dumps({"type": "system", "subtype": "note", "text": f"Output is being written to: {file}. Go on."}) + "\n")
        c.got = [c.ask({"op": "task_output", "session": s, "path": str(p), **m}) for p, m in ((file, {}), (file, {"limit": 10}), (file, {"limit": 99999999}), (no, {}), (x.root / "nothing", {}))]
    t.eq("task_output", *(c.got for c in t.conns))
