#!/usr/bin/env python3
"""A Bot's tasks over the wire, fuzzed: a host process (on a Unix socket of the run's own, its Bot the fake claude),
a head on its socket. Each round makes a task (Python, shell, or the Bot's own prompt) with a random form and runs it:
by hand, its form filled at random; failing (handed to its Bot); as a git
push to a repo of the run's own fires it (the payload filling its form); as its schedule comes due; stopped midway.
Each run must end, its record and log must be as the schema has them, and the host must still answer after. Then a
failure is healed end to end (handed to the Bot, which sets the task's script and runs it again with its own tools,
the new run asking it), two pushes during one run are both deployed (by the run after it), a Bot's routines, kept as
they were, are moved to tasks (twice: once only), a deploy's failure falls back to one-shot agents (the library's,
and baude-oneshot's) that nest under the Bot, are kept with the run, and are told the Bot as they finish (a stopped
first turn, then the next that finishes; what's to be told kept over a restart of the host), runs are stopped on their
output (stop_on) with a secret masked in all they keep, questions with pictures reach a decider that sees them (and
not one that can't), and the script library is run outside a task. No GTK.

    python3 tests/test_tasks.py [--rounds N] [--seed S]
"""
import argparse
import json
import os
import random
import shlex
import subprocess
import sys
import tempfile
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.dirname(HERE))
sys.path.insert(0, HERE)
TMP = os.path.realpath(tempfile.mkdtemp(prefix="baude-tasks-"))
for var, sub in (("HOME", "home"), ("XDG_DATA_HOME", "xdg-data"), ("XDG_CONFIG_HOME", "xdg-config"),
                 ("XDG_CACHE_HOME", "xdg-cache"), ("XDG_STATE_HOME", "xdg-state"), ("CLAUDE_CONFIG_DIR", "claude"),
                 ("BAUDE_LAUNCHERS", "Applications"), ("BAUDE_BINS", "bin")):
    os.environ[var] = os.path.join(TMP, sub)
    os.makedirs(os.environ[var], exist_ok=True)
os.environ["KUBECONFIG"] = os.path.join(TMP, "no-kubeconfig")
os.environ["DOCKER_HOST"] = "unix://" + os.path.join(TMP, "no-docker.sock")
os.environ["BAUDE_RUNTIME_DIR"] = tempfile.mkdtemp(prefix="bdt-", dir="/tmp")
os.environ.update(BAUDE_SSH="false", BAUDE_MENU_BAR="0", BAUDE_UPDATE="0", BAUDE_GH="", FAKE_CLAUDE_SESSION_IDS="1",
                  GIT_AUTHOR_NAME="Ada", GIT_AUTHOR_EMAIL="ada@example.com", GIT_COMMITTER_NAME="Ada",
                  GIT_COMMITTER_EMAIL="ada@example.com")
os.environ["PATH"] = os.pathsep.join(p for p in os.environ.get("PATH", "").split(os.pathsep)
                                     if not os.path.exists(os.path.join(p, "claude")))
FAKE = os.path.join(TMP, "fake-claude")
with open(FAKE, "w") as f:
    f.write(f'#!/bin/sh\nexec {shlex.quote(sys.executable)} {shlex.quote(os.path.join(HERE, "fake_claude.py"))} "$@"\n')
os.chmod(FAKE, 0o755)
os.environ["BAUDE_CLAUDE"] = FAKE

import fake_decider  # noqa: E402
from baudelib import meshtools, tasks, wire  # noqa: E402
from baudelib.server import Server  # noqa: E402

PY = '''import json
import baudetask as task
task.say("inputs", task.inputs)
task.say("payload", task.payload)
form = json.loads(%(form)r)
if form:
    got = task.ask("Fill this in.", form=form)
    assert set(got) == {f["name"] for f in form}, got
    task.say("got", got)
print("plain output")
if %(fail)r:
    raise RuntimeError("it went wrong on purpose")
if %(slow)r:
    import time
    time.sleep(30)
'''
SH = '''echo "branch=$BAUDE_IN_BRANCH"
echo "to stderr" >&2
%(fail)s
%(slow)s
'''


PNG = bytes.fromhex("89504e470d0a1a0a0000000d49484452000000010000000108060000001f15c489"
                    "0000000d49444154789c63000100000500010d0a2db40000000049454e44ae426082")
PICTURED = f'''import base64
import baudetask as task
shot = {{"image": base64.b64encode({PNG!r}).decode(), "mime": "image/png", "width": 1, "height": 1}}
task.say("by the tool", task.inputs, pictures=shot)
for n in range(9):
    task.say("more", pictures={{"same.png": {PNG!r}}})
task.say("last", pictures=[shot])
'''


WATCHED = '''import sys, time
import baudetask as task
assert task.secret("ab") == "ab"
early = task.inbox("Early: " + task.inputs.get("code", ""), ["OK"])
code = task.secret(%(secret)r)
print("using", code, flush=True)
task.say("fine so far", code)
late = task.inbox("Use " + code, ["OK " + code[:20], "No"], title=code[:20],
                  form=[{"name": "f", "type": "choice", "choices": [code, "other"], "label": code}])
early.withdraw()
late.withdraw()
%(hit)s
time.sleep(30)
print("never got here")
'''
HITS = {"out": "print('boom: ' + code, flush=True)", "err": "print('boom: ' + code, file=sys.stderr, flush=True)",
        "say": "task.say('boom:', code)", None: "print('quiet', flush=True)\nraise SystemExit(0)"}
DECIDED = '''import json
import baudetask as task
asks = json.loads(%(asks)r)
for model, questions, pictures in asks:
    made = {n: getattr(task, q[0])(*q[1:-1], **({"images": {f"{n}.png": bytes.fromhex(q[-1])}} if q[-1] else {}))
            for n, q in questions.items()}
    try:
        got = task.decide("a sign-in page", made, model=model, images=[bytes.fromhex(p) for p in pictures])
    except task.DecisionUnavailable as e:
        task.say("unavailable:", e)
        continue
    except task.Refused as e:
        task.say("refused:", model, e)
        continue
    task.say("decided", model, json.dumps({k: [a.type, a.confidence] for k, a in got.items()}))
'''


class Head:
    """A head on the host's socket: one request at a time, events set aside."""

    def __init__(self, path):
        self.ch, _ = wire.connect_local(path)
        self.req = 0
        self.lock = threading.Lock()

    def ask(self, msg, timeout=30):
        with self.lock:
            self.req += 1
            self.ch.sock.settimeout(timeout)
            self.ch.send({**msg, "req": self.req})
            while (r := self.ch.reply()) is not None:
                if r.get("req") == self.req:
                    return r
        raise AssertionError(f"no answer to {msg['op']}")


def wait(cond, what, timeout=40):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if (got := cond()):
            return got
        time.sleep(0.1)
    raise AssertionError(f"timed out waiting for {what}")


def fits(name, value):
    out = []
    wire._validate(wire.DEFS[name], value, name, out)
    assert not out, (name, out, value)


def field(rng, i):
    kind = rng.choice(("text", "number", "bool", "choice"))
    f = {"name": f"f{i}", "type": kind}
    if kind == "choice":
        f["choices"] = rng.sample(["red", "green", "blue", "plain \"quoted\""], rng.randint(1, 3))
    if rng.random() < 0.4:
        f["default"] = {"text": "x", "number": 3, "bool": True, "choice": (f.get("choices") or [""])[0]}[kind]
    return f


def given(rng, form):
    return {f["name"]: {"text": rng.choice(["", "hello", "ü 💡"]), "number": rng.randint(-5, 5),
                        "bool": rng.random() < 0.5, "choice": rng.choice(f.get("choices") or [""])}[f["type"]]
            for f in form if rng.random() < 0.7}


def ended(head, sid, rid):
    def done():
        r = head.ask({"op": "task_run", "session": sid, "run": rid})
        assert r["op"] == "task_run", r
        return r if r["run"]["status"] not in ("running", "asking") else None
    got = wait(done, f"run {rid}")
    fits("TaskRun", got["run"])
    for line in got.get("log") or []:
        fits("TaskLogLine", line)
    return got


def git(repo, *args):
    subprocess.run(["git", "-C", repo, *args], check=True, capture_output=True)


def runs_of(head, sid, tid):
    return head.ask({"op": "task", "session": sid, "id": tid})["runs"]


def heal(head, sid):
    """A failure handed to the Bot (the fake claude) as the run's over: it sets the task's script and runs it again
    in that turn, not waiting on it; the new run's ask waits for that turn's end, answered by a turn of its own."""
    tid = head.ask({"op": "tasks", "session": sid, "set": {
        "name": "Heal", "runtime": "python", "notify_failure": True, "timeout_s": 20,
        "script": 'print("HEAL ME")\nraise SystemExit(3)\n'}})["saved"]
    first = head.ask({"op": "run_task", "session": sid, "id": tid})["run"]
    failed = ended(head, sid, first["id"])
    assert failed["run"]["status"] == "failed" and failed["run"]["handed"], failed["run"]
    healed = wait(lambda: next((r for r in runs_of(head, sid, tid) if r["id"] != first["id"]
                                and r["status"] == "done"), None), "the healed run", 60)
    assert healed["version"] != first["version"] and healed["kind"] == "manual", healed
    log = ended(head, sid, healed["id"])["log"]
    assert any(x["kind"] == "answer" and "Looked into it" in x["text"] for x in log), log
    handed = wait(lambda: [x for x in ended(head, sid, first["id"])["log"] if x["kind"] == "answer"],
                  "the hand-off's answer")
    assert "Healed" in handed[0]["text"], handed
    assert not any(r["status"] == "skipped" for r in runs_of(head, sid, tid))
    print("healed: failed, handed over, set, run again, done", flush=True)


def pushes(head, srv, sid, repo):
    """Two pushes while a push's run is going: both deployed, by one run after it (from the head it ran to the
    latest)."""
    tid = head.ask({"op": "tasks", "session": sid, "set": {
        "name": "Deploy", "runtime": "python", "notify_failure": False, "timeout_s": 20,
        "script": 'import time\nimport baudetask as task\ntask.say("deploying", task.payload["after"])\n'
                  'time.sleep(3)\n',
        "triggers": [{"kind": "git_push", "repo": repo, "branch": "main", "poll_s": 10}]}})["saved"]

    def head_of():
        return subprocess.run(["git", "-C", repo, "rev-parse", "HEAD"], capture_output=True, text=True).stdout.strip()
    srv.tasks.polled.clear()
    srv.tasks.due(block=True)  # (its first look: the head seen)
    git(repo, "commit", "-q", "--allow-empty", "-m", "deploy a")
    a = head_of()
    srv.tasks.polled.clear()
    srv.tasks.due(block=True)
    first = wait(lambda: next((r for r in runs_of(head, sid, tid) if r["kind"] == "git_push"), None), "a's run")
    assert first["payload"]["after"] == a and first["status"] == "running", first
    for m in ("deploy b", "deploy c"):
        git(repo, "commit", "-q", "--allow-empty", "-m", m)
        srv.tasks.polled.clear()
        srv.tasks.due(block=True)
    c = head_of()
    assert [r["id"] for r in runs_of(head, sid, tid)] == [first["id"]]
    ended(head, sid, first["id"])
    srv.tasks.due(block=True)
    second = wait(lambda: next((r for r in runs_of(head, sid, tid) if r["id"] != first["id"]), None), "c's run")
    assert second["payload"]["after"] == c and second["payload"]["before"] == a, second
    ended(head, sid, second["id"])
    assert len(runs_of(head, sid, tid)) == 2 and not any(r["status"] == "skipped" for r in runs_of(head, sid, tid))
    head.ask({"op": "tasks", "session": sid, "delete": tid})
    print("pushes: two during a run, deployed by the next", flush=True)


AGENTS = '''import os, subprocess, sys
import baudetask as task
try:
    raise RuntimeError("the deploy went wrong")
except RuntimeError as e:
    got = task.agent(f"The deploy failed: {e}. Find out why.", title="Why the deploy failed")
    task.say("agent", got["session"], got["failed"])
    out = subprocess.run([sys.executable, %(oneshot)r, "--title", "Look again", "Look again."], capture_output=True,
                         text=True)
    task.say("oneshot", out.returncode, out.stderr.strip())
    assert out.returncode == 0
'''


def agents(head, srv, sid):
    """A deploy that fails and falls back to one-shot agents (task.agent, and baude-oneshot run by the script): each
    nests under the Bot, is kept with the run, records the run, and is told the Bot (from it) as its turn ends, the
    run's log saying so too."""
    oneshot = os.path.join(os.path.dirname(HERE), "baude_oneshot.py")
    tid = head.ask({"op": "tasks", "session": sid, "set": {
        "name": "Deploy with fallback", "runtime": "python", "notify_failure": False, "timeout_s": 30,
        "script": AGENTS % {"oneshot": oneshot}}})["saved"]
    rid = head.ask({"op": "run_task", "session": sid, "id": tid})["run"]["id"]
    got = ended(head, sid, rid)
    assert got["run"]["status"] == "done", got
    chats = got["run"].get("chats") or []
    assert len(chats) == 2, got["run"]
    with srv.lock:
        listed = {c: srv.sessions[c].listing() for c in chats}
    for c in chats:
        fits("Session", listed[c])
        assert listed[c]["spawned_by"] == sid and listed[c]["task_run"]["run"] == rid, listed[c]
        assert listed[c]["bot_of"]["id"] == sid, "its Bot's: whose memory its Memory page shows (#400)"

    def told():  # (the Bot's own asks of its user, as it's told: refused, so it goes on to the next)
        senders = bot_senders(srv, sid)
        return {v.get("session") for v in senders if v.get("kind") == "subagent"} >= set(chats)
    wait(told, "the Bot told what its task's agents said")
    for v in bot_senders(srv, sid):  # (who it's from says the run, and how its turn ended: not the message)
        if v.get("session") in chats:
            fits("StoredSender", v)
            assert v["bot"] == sid and v["run"] == rid and v["task"] == tid and v["over"] == "finished", v
    log = wait(lambda: [x for x in ended(head, sid, rid)["log"] if x["kind"] == "agent"] if
               len([x for x in ended(head, sid, rid)["log"] if x["kind"] == "agent"]) == 2 else None, "the agents' log")
    assert {x["session"] for x in log} == set(chats), log
    # run by a member of the mesh: the chat it starts is judged as that member (its started_by), as its tools are
    head.ask({"op": "tasks", "session": sid, "set": {
        "id": tid, "name": "Deploy with fallback", "runtime": "python", "notify_failure": False, "timeout_s": 30,
        "script": 'import baudetask as task\ntask.agent("Look into it.", wait=False)\n'}})
    member = {"id": "member-a", "verified": True}
    with srv.lock:
        st = srv.tasks.store(srv.sessions[sid])
        rid = srv.tasks.start(srv.sessions[sid], st.find(tid), None, "manual", {}, {}, by=member)["id"]
    chat = ended(head, sid, rid)["run"]["chats"][0]
    with srv.lock:
        assert srv.sessions[chat].meta.get("started_by") == member, srv.sessions[chat].meta
    assert srv.started_by(chat) == ("member-a", True)
    with srv.lock:  # (run by a head here: judged as a head here, not as the Bot's own starter)
        srv.sessions[sid].meta["started_by"] = member
        rid = srv.tasks.start(srv.sessions[sid], st.find(tid), None, "manual", {}, {})["id"]
    chat = ended(head, sid, rid)["run"]["chats"][0]
    with srv.lock:
        srv.sessions[sid].meta.pop("started_by")
    assert srv.started_by(chat) is None
    # a chat whose first turn is stopped: the Bot told so, and told again as its next turn finishes; not after that
    os.environ["FAKE_ANSWERS"] = json.dumps({"HELD again": "Found it: the key expired."})
    head.ask({"op": "tasks", "session": sid, "set": {
        "id": tid, "name": "Deploy with fallback", "runtime": "python", "notify_failure": False, "timeout_s": 30,
        "script": 'import baudetask as task\ntask.agent("SUBAGENT OPEN look", wait=False, title="Held")\n'}})
    rid = head.ask({"op": "run_task", "session": sid, "id": tid})["run"]["id"]
    chat = ended(head, sid, rid)["run"]["chats"][0]

    def overs():
        return [v.get("over") for v in bot_senders(srv, sid) if v.get("session") == chat]

    def going():
        with srv.lock:
            c = srv.sessions[chat]
            return c.busy and c.proc is not None and c.listing().get("title")
    wait(going, "the held chat's turn")
    time.sleep(0.5)
    with srv.lock:  # (as a head's Stop interrupts it)
        srv.sessions[chat].proc.send({"type": "control_request", "request_id": "int1",
                                      "request": {"subtype": "interrupt"}})
    wait(lambda: overs() == ["stopped"], "the Bot told the chat stopped")
    wait(lambda: not srv.sessions[chat].busy, "the held chat idle")
    with srv.lock:
        srv.take_input(None, srv.sessions[chat], {"type": "user", "message": {"role": "user", "content": "HELD again"}})
    wait(lambda: overs() == ["stopped", "finished"], "the Bot told the chat finished")
    log = [x for x in ended(head, sid, rid)["log"] if x["kind"] == "agent"]
    assert [x.get("over") for x in log] == ["stopped", "finished"], log
    wait(lambda: not srv.sessions[chat].busy, "the held chat idle again")
    with srv.lock:
        srv.take_input(None, srv.sessions[chat], {"type": "user", "message": {"role": "user", "content": "HELD again"}})
    wait(lambda: not srv.sessions[chat].busy, "its own turn over")
    time.sleep(1)
    assert overs() == ["stopped", "finished"], overs()  # (after its first finished turn: its own chat's)
    head.ask({"op": "tasks", "session": sid, "delete": tid})
    print("agents: a failure's one-shot agents nested under the Bot, kept with the run, told the Bot", flush=True)


def inline(head, srv, rng, sid):
    """Scripts run once (run_task's script, InlineTask), several at once of each runtime, failing or not: each ends,
    kept as the task "inline" (no task of the Bot's made), its inputs as given; the oldest past RUNS_KEPT go, their
    scripts with them."""
    before = {t["id"] for t in head.ask({"op": "tasks", "session": sid})["tasks"]}
    rids = []
    for n in range(6):
        runtime = rng.choice(("python", "shell", "bot"))
        fail = rng.random() < 0.3
        script = (f"import baudetask as task\ntask.say('once', task.inputs)\nprint('n={n}')\n" +
                  ("raise SystemExit(3)\n" if fail else "")) if runtime == "python" else \
            f"echo n={n} $BAUDE_IN_WHO\n" + ("exit 3\n" if fail else "") if runtime == "shell" else f"Once {n}: hi."
        msg = {"op": "run_task", "session": sid, "script": script, "runtime": runtime, "timeout_s": 20,
               "inputs": {"who": "Ada", "n": n, "deep": {"a": [1]}, "bad name": 1}, "waited": rng.random() < 0.5}
        if rng.random() < 0.5:
            msg["name"] = f"Once {n}"
        fits("RunTask", msg)
        got = head.ask(msg)
        assert got["op"] == "task_started", got
        assert got["run"]["task"] == tasks.INLINE and got["run"]["status"] == "running", got
        assert got["run"]["inputs"] == {"who": "Ada", "n": n, "deep": '{"a": [1]}'}, got["run"]
        rids.append((got["run"]["id"], runtime, fail, n))
    for rid, runtime, fail, n in rids:
        run = ended(head, sid, rid)
        want = "failed" if fail and runtime != "bot" else "done"
        assert run["run"]["status"] == want, run
        if runtime != "bot":
            assert any(f"n={n}" in x["text"] for x in run["log"]), run["log"]
    listed = head.ask({"op": "tasks", "session": sid})
    fits("TasksReply", listed)
    assert {t["id"] for t in listed["tasks"]} == before
    assert {rid for rid, *_ in rids} <= {r["id"] for r in listed["inline"]}, listed["inline"]  # (listed as tasks are)
    said = meshtools.Mesh(me=sid, socket=srv.socket_path).inline_task(  # (the Bot's own tool: waited for; what it
        {"script": PICTURED, "inputs": {"who": "Ada"}})                # said with pictures, given back as them)
    assert said["run"]["status"] == "done" and said["run"]["task"] == tasks.INLINE, said
    assert any(x["kind"] == "say" and "by the tool" in x["text"] for x in said["log"]), said
    shown = said[meshtools.IMAGES]
    assert len(shown) == tasks.PICTURES_GIVEN and shown[-1]["mime"] == "image/png", [p["name"] for p in shown]
    assert len({p["name"] for p in shown}) == len(shown), shown
    for line in said["log"]:
        fits("TaskLogLine", line)
    with srv.lock:
        st = srv.tasks.store(srv.sessions[sid])
    pictured = said["run"]["id"]
    assert os.path.isdir(st.pictures_dir(pictured))
    big = head.ask({"op": "run_task", "session": sid, "waited": True, "script": "import baudetask as t, os\n"
                    f"open('Screen Shot 1.png', 'wb').write({PNG!r})\n"
                    "t.say('named from its path', pictures=['Screen Shot 1.png'])\n"
                    f"t.say('too many', pictures=[{PNG!r}] * {tasks.PICTURES_KEPT + 1})\n"
                    "t.say('a video', pictures={'clip.mp4': b'\\0\\0\\0\\x18ftypmp42' + bytes(16)})\n"})
    got = ended(head, sid, big["run"]["id"])  # (what it said kept, its pictures not: why, after it)
    assert got["run"]["status"] == "done", got
    said = [x for x in got["log"] if x["kind"] in ("say", "warning")]
    assert [x["kind"] for x in said] == ["say", "say", "warning", "say", "warning"], said
    assert said[0]["pictures"][0]["name"] == "Screen_Shot_1.png", said[0]
    for bad in ({"script": ""}, {"script": "x", "runtime": "perl"}, {}):
        assert head.ask({"op": "run_task", "session": sid, **bad})["op"] == "error", bad
    with srv.lock:
        st = srv.tasks.store(srv.sessions[sid])
    first = rids[0][0]
    version = st.runs[first]["version"]
    for n in range(tasks.RUNS_KEPT):  # (past what's kept: the first gone, and its script, which nothing else ran)
        got = head.ask({"op": "run_task", "session": sid, "script": f"echo {n}", "runtime": "shell",
                        "waited": True})
        ended(head, sid, got["run"]["id"])
    assert first not in st.runs and pictured not in st.runs and not os.path.exists(st.pictures_dir(pictured))
    assert not any(n.startswith(version) for n in os.listdir(os.path.join(st.folder, "scripts"))) or \
        any(r.get("version") == version for r in st.runs.values())
    watched(head, srv, rng, sid)
    pictured_decisions(head, rng, sid)


def watched(head, srv, rng, sid):
    """Runs watched for their output (stop_on: inline, and a saved task's with run_task's added), each with a secret:
    a line one finds (printed, to stderr, or said) stops it, that line why, the record saying so; one that finds
    none ends as it would. The secret is in nothing kept or told (its log, its error, what its Bot's told, what's
    handed to it) once it's a secret. stop_on is plain text, as given: a regular expression's characters are only
    themselves, and its case counts. A stop_on that isn't texts within the limits is refused before anything runs."""
    for bad in ([""], ["x"] * (tasks.STOP_ON_MAX + 1), 3, "a" * (tasks.STOP_ON_LEN + 1), ["ok", 5]):
        got = head.ask({"op": "run_task", "session": sid, "script": "print(1)", "stop_on": bad})
        assert got["op"] == "error", (bad, got)
    assert head.ask({"op": "tasks", "session": sid, "set": {"name": "Bad", "script": "print(1)",
                                                            "stop_on": [""]}})["op"] == "error"
    saved = head.ask({"op": "tasks", "session": sid, "set": {"name": "Watched", "script": "print(1)",
                                                             "stop_on": r"^never", "notify_failure": False}})
    fits("TasksReply", saved)
    tid = saved["saved"]
    for printed, text, stops in (("b[o]+m: (a+)+$ here", r"b[o]+m: (a+)+$", True), ("boom: here", r"b[o]+m:?", False),
                                 ("BOOM: here", "boom", False), ("x boom: here", "boom", True)):
        started = head.ask({"op": "run_task", "session": sid, "timeout_s": 20, "stop_on": text,
                            "script": f"import time\nprint({printed!r}, flush=True)\ntime.sleep({30 if stops else 2})\n"})
        assert started["op"] == "task_started", started
        rec = ended(head, sid, started["run"]["id"])["run"]
        print(f"literal: {text!r} in {printed!r} -> {rec['status']}", flush=True)
        assert rec["status"] == ("stopped" if stops else "done"), rec
    with srv.lock:
        st = srv.tasks.store(srv.sessions[sid])
    for n in range(6):
        hit = rng.choice(("out", "err", "say", None))
        secret = rng.choice(("hunter2-pass", "ü 💡 sesame", "12345678", "a.b*c(d)", "first-line\nsecond-line"))
        pattern = rng.choice(("boom", "boom: ", "m: ", ["nothing like it", "boom"]))
        script = WATCHED % {"secret": secret, "hit": HITS[hit]}
        if rng.random() < 0.5:
            head.ask({"op": "tasks", "session": sid, "set": {"id": tid, "name": "Watched", "script": script,
                                                             "stop_on": r"^never", "timeout_s": 20,
                                                             "notify_failure": rng.random() < 0.5}})
            msg = {"op": "run_task", "session": sid, "id": tid, "stop_on": pattern}
        else:
            msg = {"op": "run_task", "session": sid, "script": script, "timeout_s": 20, "stop_on": pattern,
                   "waited": rng.random() < 0.5, "inputs": {"code": secret}}
        fits("RunTask", msg)
        started = head.ask(msg)
        assert started["op"] == "task_started", started
        run = ended(head, sid, started["run"]["id"])
        rec, log = run["run"], run["log"]
        print(f"watched {n}: {hit} {pattern!r} {'inline' if 'script' in msg else 'saved'} -> {rec['status']}"
              f" {rec.get('error') or ''}", flush=True)
        assert set([pattern] if isinstance(pattern, str) else pattern) <= set(rec.get("stop_on") or []), rec
        if hit:
            assert rec["status"] == "stopped" and rec["stopped_on"]["kind"] == hit, rec
            assert not any("never got here" in x["text"] for x in log), log
        else:
            assert rec["status"] == "done" and not rec.get("stopped_on"), rec
        task = st.find(rec["task"]) or {"id": tasks.INLINE, "name": rec["name"]}
        told = srv.tasks.finished_text(st, task, rec["id"])
        asked = [a for a in srv.inbox.asks.values() if a.get("run") == rec["id"]]
        said = [x for x in log if not x["text"].startswith("Early:")]  # (logged before it was a secret: as it was)
        kept = json.dumps([rec, said, told, asked], ensure_ascii=False)
        assert len(asked) == 2 and not any(p in kept for p in [secret, *secret.splitlines()]), kept
        assert tasks.MASK in kept and any(x["kind"] == "warning" for x in log), log
        if rec.get("handed"):
            assert any(x["kind"] == "ask" and x.get("error") for x in log), log


def pictured_decisions(head, rng, sid):
    """choice, noul and score given pictures (as say's: bytes, here), decide given some too: they reach a decider
    whose model sees them, all of them; one whose model can't is refused, never asked as text alone."""
    eyes, blind = fake_decider.serve(vision=True), fake_decider.serve()
    for name, d in (("Eyes", eyes), ("Blind", blind)):
        got = head.ask({"op": "deciders", "what": "add", "name": name, "url": f"http://127.0.0.1:{d.server_port}"})
        assert got["tested"]["reachable"], got
    asks, n = [], 0
    for _ in range(4):
        questions = {}
        for i in range(rng.randint(1, 3)):
            n += 1
            picture = (PNG + str(n).encode()).hex() if rng.random() < 0.7 else ""
            questions[f"q{i}"] = rng.choice((["noul", "Is the sign-in form shown?", picture],
                                             ["choice", "Which page is it?", ["home", "sign-in", "error"], picture],
                                             ["score", "How far along is it?", ["not", "half", "done"], picture]))
        pictures = [(PNG + f"d{n}-{k}".encode()).hex() for k in range(rng.randint(0, 2))]
        asks.append([rng.choice(("eyes", "blind")), questions, pictures])
    got = head.ask({"op": "run_task", "session": sid, "waited": True, "timeout_s": 40,
                    "script": DECIDED % {"asks": json.dumps(asks)}})
    run = ended(head, sid, got["run"]["id"])
    assert run["run"]["status"] == "done", run
    said = [x["text"] for x in run["log"] if x["kind"] == "say"]
    print("pictured decisions:", *said, sep="\n  ", flush=True)
    seen = iter(eyes.seen)
    for (model, questions, pictures), line in zip(asks, said):
        sent = len(pictures) + sum(bool(q[-1]) for q in questions.values())
        if model == "eyes":
            assert line.startswith("decided") and len(next(seen)) == sent, (line, eyes.seen)
        else:
            assert line.startswith("refused") if sent else line.startswith("decided"), line
    for d in (eyes, blind):
        d.shutdown()
        d.server_close()


def bot_senders(srv, sid):
    """The Bot's sender store's senders, its own asks of its user refused on the way (so it goes on to the next)."""
    with srv.lock:
        bot = srv.sessions[sid]
        for ask in list(bot.asks):
            srv.take_input(None, bot, {"type": "control_response", "response": {
                "subtype": "success", "request_id": ask, "response": {"behavior": "deny", "message": "no"}}})
        return list((srv.senders(bot) or {}).values())


def restarted(head, srv, sid):
    """A chat a run started finishes while its Bot is busy, and the host stops before the Bot's told: the host
    started again tells it. The new host, once it has."""
    from baudelib.server import Server
    tid = head.ask({"op": "tasks", "session": sid, "set": {
        "name": "Told after a restart", "runtime": "python", "notify_failure": False, "timeout_s": 30,
        "script": 'import baudetask as task\ntask.agent("HELD again", title="Told later")\n'}})["saved"]
    with srv.lock:  # (busy: what the chat says waits)
        srv.sessions[sid].busy = True
    rid = head.ask({"op": "run_task", "session": sid, "id": tid})["run"]["id"]
    chat = ended(head, sid, rid)["run"]["chats"][0]
    wait(lambda: (srv.sessions[chat].meta.get("task_run") or {}).get("pending"), "the report pending")
    time.sleep(0.5)
    assert not any(v.get("session") == chat for v in bot_senders(srv, sid))
    srv.shutdown()
    again = Server(state_dir=srv.state_dir, name="tasks-host", log=lambda _t: None,
                   socket_path=os.path.join(os.environ["BAUDE_RUNTIME_DIR"], "h2.sock"))
    threading.Thread(target=again.serve_forever, daemon=True).start()
    wait(lambda: [v.get("over") for v in bot_senders(again, sid) if v.get("session") == chat] == ["finished"],
         "the Bot told after the restart")
    assert not (again.sessions[chat].meta.get("task_run") or {}).get("pending"), again.sessions[chat].meta
    print("agents: what a chat said, told its Bot after the host restarted", flush=True)
    return again


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--rounds", type=int, default=6)
    ap.add_argument("--seed", type=int, default=None)
    args = ap.parse_args()
    seed = args.seed if args.seed is not None else random.randrange(1 << 30)
    print(f"seed {seed}", flush=True)
    rng = random.Random(seed)
    srv = Server(state_dir=os.path.join(TMP, "state"), name="tasks-host", log=lambda _t: None,
                 socket_path=os.path.join(os.environ["BAUDE_RUNTIME_DIR"], "h.sock"))
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    head = Head(srv.socket_path)
    folder = os.path.join(TMP, "bot")
    os.makedirs(folder)
    started = head.ask({"op": "start", "prompt": "", "cwd": folder, "draft": True})
    sid = started["session"]["id"]
    assert head.ask({"op": "bot", "session": sid, "bot": {"name": "Ada"}})["op"] != "error"
    repo = os.path.join(TMP, "repo")
    os.makedirs(repo)
    git(repo, "init", "-q", "-b", "main")
    git(repo, "commit", "-q", "--allow-empty", "-m", "first")
    runs = 0
    for n in range(args.rounds):
        runtime = rng.choice(("python", "python", "shell", "bot"))
        form = [field(rng, i) for i in range(rng.randint(0, 3))]
        if runtime == "shell" or rng.random() < 0.5:
            form.append({"name": "branch", "type": "text", "default": "main"})
        fail, slow = rng.random() < 0.3, rng.random() < 0.15
        script = PY % {"form": json.dumps(form), "fail": fail, "slow": slow} if runtime == "python" else \
            SH % {"fail": "exit 4" if fail else "", "slow": "sleep 30" if slow else ""} if runtime == "shell" else \
            f"Round {n}: say hello."
        trigger = rng.choice((None, "git_push", "schedule"))
        triggers = [{"kind": "git_push", "repo": repo, "branch": "main", "poll_s": 10}] if trigger == "git_push" else \
            [{"kind": "schedule", "every": rng.choice((5, 60, 1440))}] if trigger == "schedule" else []
        set_ = head.ask({"op": "tasks", "session": sid, "set": {"name": f"Round {n}", "runtime": runtime,
                                                                 "script": script, "form": form,
                                                                 "triggers": triggers, "timeout_s": 20,
                                                                 "notify_failure": rng.random() < 0.7}})
        assert set_["op"] == "tasks", set_
        fits("TasksReply", set_)
        tid = set_["saved"]
        got = head.ask({"op": "task", "session": sid, "id": tid})
        assert got["op"] == "task", got
        assert got["task"]["version"] == tasks.version_of(script)
        fits("TaskReply", got)
        how = rng.choice(("hand", "trigger", "stop"))
        if how == "trigger" and trigger == "git_push":
            srv.tasks.polled.clear()
            srv.tasks.due(block=True)  # (its first look: the head seen, nothing fired)
            git(repo, "commit", "-q", "--allow-empty", "-m", f"push {n}")
            srv.tasks.polled.clear()
            srv.tasks.due(block=True)
            run = wait(lambda: next((r for r in head.ask({"op": "task", "session": sid, "id": tid})["runs"]
                                     if r["kind"] == "git_push"), None), "a push's run")
            assert run["payload"]["message"] == f"push {n}" and run["inputs"].get("branch", "main") == "main", run
        elif how == "trigger" and trigger == "schedule":
            with srv.lock:
                st = srv.tasks.store(srv.sessions[sid])
                st.find(tid)["triggers"][0]["next"] = time.time() - 1
            srv.tasks.due(block=True)
            run = wait(lambda: next((r for r in head.ask({"op": "task", "session": sid, "id": tid})["runs"]
                                     if r["kind"] == "schedule"), None), "a schedule's run")
        else:
            r = head.ask({"op": "run_task", "session": sid, "id": tid, "inputs": given(rng, form)})
            assert r["op"] == "task_started", r
            fits("TaskStarted", r)
            run = r["run"]
            if how == "stop":
                time.sleep(rng.random())
                head.ask({"op": "task_stop", "session": sid, "run": run["id"]})
        got = ended(head, sid, run["id"])
        runs += 1
        status = got["run"]["status"]
        print(f"round {n}: {runtime} {how} {trigger or ''} -> {status}"
              f"{' (handed)' if got['run'].get('handed') else ''}", flush=True)
        kinds = {x["kind"] for x in got["log"]}
        if runtime == "python" and form and how != "stop" and not slow:
            assert {"ask", "answer"} <= kinds, got["log"]
        assert status in ("done", "failed", "stopped"), got["run"]
        if not slow and how != "stop":
            assert (status == "failed") == (fail and runtime != "bot"), got["run"]
        assert head.ask({"op": "tasks", "session": sid})["op"] == "tasks"  # (the host still answering)
        if rng.random() < 0.3:
            assert head.ask({"op": "tasks", "session": sid, "delete": tid})["op"] == "tasks"
    heal(head, sid)
    inline(head, srv, rng, sid)
    pushes(head, srv, sid, repo)
    agents(head, srv, sid)
    # a script's ops, refused without the run's token
    bad = head.ask({"op": "task_report", "run": "nope", "token": "nope", "say": "hi"})
    assert bad["op"] == "error", bad
    # a Bot's routines (as they were kept) moved to tasks
    with srv.lock:
        srv.sessions[sid].meta["routines"] = [{"id": "r1", "name": "Old", "prompt": "Do the old thing", "every": 60,
                                               "paused": False, "last": None, "next": time.time() + 600}]
        srv.tasks.stores.pop(sid, None)
    listed = head.ask({"op": "tasks", "session": sid})
    old = next(t for t in listed["tasks"] if t["name"] == "Old")
    assert old["runtime"] == "bot" and old["triggers"][0]["every"] == 60, old
    assert "routines" not in srv.sessions[sid].meta
    with srv.lock:  # (moved again, as if the host was killed before the routines were dropped: not twice)
        srv.sessions[sid].meta["routines"] = [{"id": "r1", "name": "Old", "prompt": "Do the old thing", "every": 60,
                                               "paused": False, "last": None, "next": time.time() + 600}]
        srv.tasks.stores.pop(sid, None)
    listed = head.ask({"op": "tasks", "session": sid})
    assert sum(t["name"] == "Old" for t in listed["tasks"]) == 1, listed
    # the library outside a task: stand-in answers
    out = subprocess.run([sys.executable, "-c", "import baudetask as t; print(t.ask('x', form=[{'name': 'a', "
                          "'type': 'choice', 'choices': ['p', 'q']}]))"], capture_output=True, text=True,
                         env={k: v for k, v in os.environ.items() if not k.startswith("BAUDE_TASK")} |
                         {"PYTHONPATH": tasks.SCRIPT_DIR})
    assert "{'a': 'p'}" in out.stdout, out
    srv = restarted(head, srv, sid)
    srv.shutdown()
    print(f"ok: {runs} runs", flush=True)


if __name__ == "__main__":
    main()
