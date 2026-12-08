"""What record.py drives the Python daemon through: one function a case, each a fresh sandbox (its setups made
first). d.step(request, ...) sends it and returns (answers, events), as driver.Driver.step says."""
import base64
import os
import uuid

SCENARIOS = {}
VERSION = None


def case(name, setup=(), daemons=("alpha",)):
    def wrap(fn):
        SCENARIOS[name] = {"fn": fn, "setup": list(setup), "daemons": list(daemons)}
        return fn
    return wrap


def user(text):
    return {"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": text}]}}


def allow(rid, behavior="allow", **kw):
    resp = {"behavior": behavior, **({"updatedInput": kw.pop("updated")} if "updated" in kw else {}), **kw}
    if behavior == "deny":
        resp.setdefault("message", "No")
    return {"type": "control_response", "response": {"subtype": "success", "request_id": rid, "response": resp}}


def hello(d, conn="main", daemon="alpha", **kw):
    from baudelib import wire
    return d.step({"op": "hello", "client": "tool", "version": wire.VERSION, **kw}, conn=conn, daemon=daemon)


def start(d, cwd="proj", **kw):
    got, _ = d.step({"op": "start", "cwd": os.path.join(d.sb.home, cwd), **kw})
    return got[0]["session"]["id"]


@case("core_chat", setup=["proj"])
def core_chat(d):
    hello(d)
    d.step({"op": "subscribe"})
    sid = start(d)
    d.step({"op": "attach", "session": sid, "live": True})
    d.step({"op": "input", "session": sid, "msg": user("list the files")}, until="claude:control_request")
    d.step({"op": "input", "session": sid, "msg": allow("perm1")}, answers=0, until="turn_ended")
    d.step({"op": "input", "session": sid, "msg": user("again please")}, until="claude:control_request")
    d.step({"op": "input", "session": sid, "msg": allow("perm2", "deny")}, answers=0, until="turn_ended")
    d.step({"op": "seen", "session": sid, "upto": 2})
    d.step({"op": "transcript", "session": sid})
    d.step({"op": "senders", "session": sid})
    d.step({"op": "chat_size", "session": sid})
    d.step({"op": "rename", "session": sid, "title": "Fixture chat"})
    d.step({"op": "peek", "session": sid})
    d.step({"op": "subagents", "session": sid})
    d.step({"op": "stop", "session": sid})
    d.step({"op": "archive", "session": sid})
    d.step({"op": "subscribe", "archived": True})
    d.step({"op": "unarchive", "session": sid})
    d.step({"op": "detach", "session": sid}, answers=0)
    d.step({"op": "delete", "session": sid})


@case("resume_after_restart", setup=["proj"])
def resume_after_restart(d):
    """A chat's turn, the daemon stopped (SIGTERM) and started again on the same state: the chat listed as it was,
    its next message resuming its claude."""
    hello(d)
    d.step({"op": "subscribe"})
    sid = start(d)
    d.step({"op": "attach", "session": sid, "live": True})
    d.step({"op": "input", "session": sid, "msg": user("list the files")}, until="claude:control_request")
    d.step({"op": "input", "session": sid, "msg": allow("perm1")}, answers=0, until="turn_ended")
    d.stop_daemon()
    hello(d)
    d.step({"op": "subscribe"})
    d.step({"op": "attach", "session": sid, "live": True})
    d.step({"op": "input", "session": sid, "msg": user("carry on")}, until="claude:control_request")
    d.step({"op": "input", "session": sid, "msg": allow("perm1")}, answers=0, until="turn_ended")
    d.step({"op": "transcript", "session": sid})


@case("interrupt_and_held", setup=["proj"])
def interrupt_and_held(d):
    """A turn held open (HOLD), a message queued and interrupted; drafts, queue, waits and the rest of a chat's
    settings."""
    hello(d)
    d.step({"op": "subscribe"})
    sid = start(d)
    d.step({"op": "attach", "session": sid, "live": True})
    d.step({"op": "input", "session": sid, "msg": user("LONGRUN please")}, until="claude:assistant")
    d.step({"op": "queue", "session": sid, "add": [{"id": "q1", "text": "next one", "content": "next one"}]})
    d.step({"op": "queue", "session": sid, "drop": ["q1"]})
    d.step({"op": "input", "session": sid, "msg": {"type": "control_request", "request_id": "int1",
                                                   "request": {"subtype": "interrupt"}}}, until="turn_ended")
    d.step({"op": "draft_save", "session": sid, "text": "half a thought", "epoch": 0, "head": "h1"})
    d.step({"op": "draft_save", "session": sid, "text": "", "epoch": 0, "sent": "s1", "head": "h1"})
    d.step({"op": "draft_save", "session": sid, "text": "stale", "epoch": 0, "head": "h1"})
    d.step({"op": "always_allow", "session": sid, "tools": ["Bash"], "add": ["Bash(ls:*)"]})
    d.step({"op": "waits_on", "session": sid, "on": {"session": sid, "kind": "chat"}})
    d.step({"op": "waits_on", "session": sid, "on": {"session": sid, "kind": "chat"}, "done": True})
    d.step({"op": "held", "session": sid, "id": "nope"})
    d.step({"op": "resume_cancel", "session": sid})
    d.step({"op": "set_cwd", "session": sid, "cwd": os.path.join(d.sb.home, "proj", "src")})
    d.step({"op": "trust_folder", "session": sid, "folder": os.path.join(d.sb.home, "proj"), "config": "local"})
    d.step({"op": "autofix", "session": sid})
    d.step({"op": "persist", "session": sid})
    d.step({"op": "rotate", "session": sid})
    d.step({"op": "stop", "session": sid, "restart": True})


@case("question_ask", setup=["proj"])
def question_ask(d):
    """claude's AskUserQuestion, answered by the head."""
    hello(d)
    d.step({"op": "subscribe"})
    sid = start(d)
    d.step({"op": "attach", "session": sid, "live": True})
    d.step({"op": "input", "session": sid, "msg": user("QUESTION time")}, until="claude:control_request")
    d.step({"op": "input", "session": sid, "msg": allow("perm1", updated={"questions": [], "answers": {
        "Where should each app's category be stored?": "Client only", "Which sections should fold?": "Docked"}})},
        answers=0, until="turn_ended")


BOT_SCRIPT = """import json, os, time
with open(os.path.join(os.environ["HOME"], "run.json"), "w") as f:
    json.dump({"run": os.environ["BAUDE_TASK_RUN"], "token": os.environ["BAUDE_TASK_TOKEN"]}, f)
print("started", flush=True)
time.sleep(float(os.environ.get("HOLD_S", "25")))
print("done", flush=True)
"""


def make_bot(d, name="Fixture Bot"):
    sid = start(d)
    d.step({"op": "bot", "session": sid, "bot": {"name": name}})
    return sid


@case("bot_tasks", setup=["proj"])
def bot_tasks(d):
    """A Bot: its memory, docs, tasks set, run by hand and inline; a running script's reports, asks and Inbox asks
    sent with its run's token."""
    hello(d)
    d.step({"op": "subscribe"})
    sid = make_bot(d)
    d.step({"op": "bot_picture", "session": sid})
    got, _ = d.step({"op": "memory", "session": sid})
    d.step({"op": "memory", "session": sid, "text": "# Fixture Bot\n\n- remembers things\n",
            "base_mtime": got[0].get("mtime") if got else None})
    d.step({"op": "memory", "session": sid})
    d.step({"op": "bot_docs", "session": sid, "action": "list"})
    d.step({"op": "bot_docs", "session": sid, "action": "write", "path": "Home.md", "text": "# Home\n"})
    d.step({"op": "bot_docs", "session": sid, "action": "read", "path": "Home.md"})
    d.step({"op": "bot_docs", "session": sid, "action": "list", "review": True})
    d.step({"op": "tasks", "session": sid})
    d.step({"op": "tasks", "session": sid, "set": {"id": "t1", "name": "Echo", "runtime": "shell",
                                                    "script": "echo hello from the task"}})
    d.step({"op": "task", "session": sid, "id": "t1", "script": True})
    got, _ = d.step({"op": "run_task", "session": sid, "id": "t1"})
    d.step({"op": "task_choices", "session": sid, "type": "model"})
    d.step({"op": "task_choices", "session": sid, "type": "host"})
    d.step({"op": "task_bind", "session": sid, "id": "t1", "name": "nothing", "binding": None})
    got, _ = d.step({"op": "run_task", "session": sid, "script": BOT_SCRIPT, "name": "Holder", "timeout_s": 60})
    run = d.bind_file("$SB/home/run.json")
    task = {"run": run["run"], "token": run["token"]}
    d.step({"op": "hello", "client": "tool", "task": task}, conn="task")
    d.step({"op": "task_report", **task, "say": "halfway there"}, conn="task")
    d.step({"op": "task_report", **task, "secret": "hunter22"}, conn="task")
    d.step({"op": "task_report", **task, "say": "the password is hunter22"}, conn="task")
    got, _ = d.step({"op": "inbox_raise", **task, "title": "Approve the fixture", "body": "Shall it go on?",
                     "buttons": [{"label": "Yes", "style": "primary"}, {"label": "No"}]}, conn="task")
    ask = got[0].get("ask") if got else None
    d.step({"op": "inbox"})
    if isinstance(ask, dict):
        ask = ask.get("id")
    if ask:
        d.step({"op": "inbox_wait", **task, "ask": ask, "timeout": 0}, conn="task")
        d.step({"op": "inbox_revise", **task, "ask": ask, "body": "Shall it go on, really?"}, conn="task")
        d.step({"op": "inbox_say", "ask": ask, "text": "Looking at it"})
        d.step({"op": "inbox_press", "ask": ask, "button": 0})
        d.step({"op": "inbox_wait", **task, "ask": ask, "timeout": 2}, conn="task")
    got, _ = d.step({"op": "task_ask", **task, "text": "Which colour?", "form": [
        {"name": "colour", "type": "choice", "choices": ["red", "blue"]}]}, conn="task", answers=1, timeout=5)
    d.step({"op": "decide", **task, "questions": {"fine": {"type": "noul", "instructions": "Is it fine?"}}}, conn="task",
           timeout=8)
    d.step({"op": "answer_task", "session": sid, "run": run["run"], "answer": {"colour": "red"}})
    d.step({"op": "task_run", "session": sid, "run": run["run"]})
    d.step({"op": "task_stop", "session": sid, "run": run["run"]})
    d.step({"op": "task_output", "session": sid, "path": "nothing.txt"})
    d.step({"op": "tasks", "session": sid, "delete": "t1"})
    d.step({"op": "bot", "session": sid, "bot": None})


@case("inbox_chat_asks", setup=["proj"])
def inbox_chat_asks(d):
    """A chat's own Inbox asks (on its tools' connection, hello as), answered, withdrawn, removed, dismissed."""
    hello(d)
    d.step({"op": "subscribe"})
    sid = start(d)
    hello(d, conn="tools", **{"as": sid})
    asks = []
    for title in ("First ask", "Second ask", "Third ask", "Fourth ask"):
        got, _ = d.step({"op": "inbox_raise", "session": sid, "title": title, "body": f"{title}, in words.",
                         "buttons": [{"label": "OK"}]}, conn="tools")
        a = got[0].get("ask") if got else None
        asks.append(a.get("id") if isinstance(a, dict) else a)
    d.step({"op": "inbox"})
    if all(asks):
        d.step({"op": "inbox_thread_reply", "ask": asks[0], "text": "a reply"}, conn="tools")
        d.step({"op": "inbox_send_now", "ask": asks[0], "comment": "send it"})
        d.step({"op": "inbox_withdraw", "session": sid, "ask": asks[1]}, conn="tools")
        d.step({"op": "inbox_dismiss", "ask": asks[2]})
        d.step({"op": "inbox_remove", "ask": asks[2]})
        d.step({"op": "inbox_route", "ask": asks[3], "note": "to someone"})
        d.step({"op": "inbox_picture", "ask": asks[3], "version": 1, "name": "none.png"})
        d.step({"op": "draft_save", "ask": asks[3], "text": "an answer half written", "epoch": 0})
        d.step({"op": "inbox_press", "ask": asks[3], "button": 0, "values": {}})
    d.step({"op": "inbox"})


@case("notes_shared", setup=["proj"])
def notes_shared(d):
    """Record's notebooks (notes, edits), and the Shared notebook's docs."""
    hello(d)
    d.step({"op": "notes"})
    d.step({"op": "notes", "action": "write", "changes": [
        {"id": "nb1", "name": "Fixture", "new": True, "pages": {"Intro": "Hello\n"}}]})
    d.step({"op": "notes"})
    d.step({"op": "edits"})
    d.step({"op": "edit_propose", "notebook": "Fixture", "page": "Intro", "new_text": "More\n", "by": "Meta"})
    got, _ = d.step({"op": "edits", "notebook": "Fixture", "all": True})
    edit = None
    for a in got:
        for e in a.get("edits") or []:
            edit = edit or e.get("id")
    if edit:
        d.step({"op": "edit_revise", "notebook": "Fixture", "id": edit, "new_text": "Even more\n", "by": "Meta"})
        d.step({"op": "edit_decide", "notebook": "Fixture", "id": edit, "accept": True})
    d.step({"op": "edit_propose", "notebook": "Fixture", "page": "Intro", "new_text": "Gone\n", "by": "Meta"})
    got, _ = d.step({"op": "edits", "all": True})
    edit = None
    for a in got:
        for e in a.get("edits") or []:
            edit = e.get("id")
    if edit:
        d.step({"op": "edit_withdraw", "notebook": "Fixture", "id": edit})
    d.step({"op": "edit_adopt", "edits": []})
    d.step({"op": "bot_docs", "session": "shared", "action": "list"})
    d.step({"op": "memory", "session": "shared"})


@case("host_reads", setup=["proj", "kube", "gh"])
def host_reads(d):
    """What a head reads of the host: files, folders, git, kube, docker, databases, deps, themes, accounts,
    deciders, catalogue, fixes."""
    hello(d)
    proj = os.path.join(d.sb.home, "proj")
    sid = start(d)
    d.step({"op": "list_dir", "path": proj})
    d.step({"op": "read_file", "path": os.path.join(proj, "README.md")})
    d.step({"op": "read_file", "path": os.path.join(proj, "missing.md")})
    d.step({"op": "git", "cwd": proj, "what": "log"})
    got, _ = d.step({"op": "git", "cwd": proj, "what": "log", "limit": 1})
    d.step({"op": "git", "cwd": proj, "what": "page", "limit": 5, "session": sid})
    d.step({"op": "read_file", "path": os.path.join(proj, "src", "main.py"), "session": sid, "limit": 10})
    d.step({"op": "signal_names", "cwd": proj})
    d.step({"op": "catalogue", "cwd": proj, "wait": True}, timeout=90)
    d.step({"op": "kube", "what": "contexts"})
    d.step({"op": "kube", "what": "connect", "context": "k3d-dev"}, timeout=30)
    d.step({"op": "kube", "what": "list", "context": "k3d-dev", "page": "pods"}, timeout=30)
    d.step({"op": "kube", "what": "check", "context": "gone"})
    d.step({"op": "kube_follow", "what": "logs", "context": "k3d-dev", "namespace": "default", "pod": "web-0",
            "container": "web"},
           conn="follow", quiet=1.5)
    d.drop(conn="follow")
    d.step({"op": "docker", "what": "contexts"}, timeout=30)
    d.step({"op": "docker", "what": "list", "context": "colima", "page": "containers"}, timeout=30)
    d.step({"op": "docker_follow", "what": "logs", "context": "colima", "page": "containers", "id": "shop-api-1"},
           conn="follow", quiet=1.5)
    d.drop(conn="follow")
    d.step({"op": "databases", "what": "servers"}, timeout=30)
    d.step({"op": "deps"})
    d.step({"op": "themes"})
    d.step({"op": "theme_save", "name": "fixture", "css": "window { color: red; }"})
    d.step({"op": "theme_file", "name": "fixture"})
    d.step({"op": "theme_remove", "name": "fixture"})
    d.step({"op": "accounts", "what": "list"})
    d.step({"op": "deciders"})
    d.step({"op": "deciders", "what": "list"})
    d.step({"op": "fixes", "what": "list"}, timeout=30)
    d.step({"op": "usage_alert_dismiss", "key": "claude", "window": "five_hour"})
    d.step({"op": "health_seen", "kind": "oom"})
    d.step({"op": "search_chats", "query": "anything"})


@case("telemetry", setup=["proj"])
def telemetry(d):
    hello(d)
    d.step({"op": "ping"}, answers=0)
    d.step({"op": "telemetry", "app": "baude", "pid": 4242, "commit": "abcdef123456", "wire": 57, "events": [],
            "errors": []}, answers=0)
    d.step({"op": "telemetry_set", "on": True})
    d.step({"op": "telemetry_read", "from": 0})
    d.step({"op": "telemetry_read", "from": 0, "what": ["events", "errors", "usage"], "limit": 10})
    d.step({"op": "telemetry_set", "line_profiling": False})


@case("terminal", setup=["proj"])
def terminal(d):
    hello(d)
    d.step({"op": "terminals"})
    d.step({"op": "terminal", "argv": ["/bin/sh", "-c", "echo fixture-out; read x; echo got $x"],
            "cwd": os.path.join(d.sb.home, "proj"), "columns": 80, "rows": 24}, conn="term", quiet=1.0)
    d.step({"op": "terminal_resize", "columns": 100, "rows": 30}, conn="term", answers=0)
    d.step({"op": "terminal_in", "data": base64.b64encode(b"yes\n").decode()}, conn="term", quiet=1.0)
    d.step({"op": "terminals"})
    d.step({"op": "terminal_close"}, conn="term", answers=0)


@case("mesh_two_hosts", setup=["proj"], daemons=("alpha", "beta"))
def mesh_two_hosts(d):
    """Two sandboxed daemons: alpha links to beta's socket, they say hello (join), a chat on beta is started through
    alpha's relay, and the link let go of."""
    hello(d)
    hello(d, daemon="beta")
    beta_sock = d.daemon("beta")[1]
    d.step({"op": "link", "where": {"via": "unix", "path": beta_sock}}, quiet=3)
    got, _ = d.step({"op": "subscribe"}, quiet=2)
    d.step({"op": "subscribe"}, daemon="beta", quiet=1)
    import time
    time.sleep(2)
    got, _ = d.step({"op": "hello", "client": "tool"})
    members = (got[0]["server"].get("mesh") or {}).get("members") or [] if got else []
    beta = next((m.get("id") for m in members if m.get("name") == "beta"), None)
    if beta:
        d.step({"op": "relay", "to": beta}, conn="relay", answers=0, quiet=1)
        d.step({"op": "hello", "client": "tool"}, conn="relay")
        d.step({"op": "start", "cwd": os.path.join(d.sb.home, "proj")}, conn="relay")
        d.drop(conn="relay")
        d.step({"op": "deactivate", "id": beta})
        d.step({"op": "activate", "id": beta})
    d.step({"op": "unlink", "where": {"via": "unix", "path": beta_sock}}, quiet=2)


MESH_SCRIPT = """import baudetask as task
hosts = task.hosts()
beta = next(h for h in hosts if h.name == "beta")
task.say("[hosts]", sorted(h.name for h in hosts), beta.reachable)
task.say("[models on beta]", len(task.models(host=beta)) > 0)
"""


@case("mesh_mixed", setup=["proj"], daemons=("alpha", "beta"))
def mesh_mixed(d):
    """Two daemons linked (run.py --beta-daemon: either the other kind, BaudeInternal#612): a Bot on alpha runs a task
    that asks beta through the mesh (the task SDK's host=); a chat on beta started through alpha's relay, its turn's
    permission answered there; and beta's relay to alpha, the other way."""
    hello(d)
    hello(d, daemon="beta")
    beta_sock = d.daemon("beta")[1]
    d.step({"op": "link", "where": {"via": "unix", "path": beta_sock}}, quiet=3)
    import time
    time.sleep(2)
    got, _ = d.step({"op": "hello", "client": "tool"})
    members = (got[0]["server"].get("mesh") or {}).get("members") or [] if got else []
    beta = next((m.get("id") for m in members if m.get("name") == "beta"), None)
    got, _ = d.step({"op": "hello", "client": "tool"}, daemon="beta")
    members = (got[0]["server"].get("mesh") or {}).get("members") or [] if got else []
    alpha = next((m.get("id") for m in members if m.get("name") == "alpha"), None)
    bot = make_bot(d, "Mesh Bot")
    got, _ = d.step({"op": "run_task", "session": bot, "script": MESH_SCRIPT, "name": "Across", "timeout_s": 60})
    run = (got[0].get("run") or {}).get("id") if got else None
    if run:
        time.sleep(8)
        d.step({"op": "task_run", "session": bot, "run": run})
    if beta:
        d.step({"op": "relay", "to": beta}, conn="relay", answers=0, quiet=1)
        d.step({"op": "hello", "client": "tool"}, conn="relay")
        got, _ = d.step({"op": "start", "cwd": os.path.join(d.sb.home, "proj")}, conn="relay")
        sid = got[0]["session"]["id"] if got and got[0].get("session") else None
        if sid:
            d.step({"op": "attach", "session": sid, "live": True}, conn="relay")
            d.step({"op": "input", "session": sid, "msg": user("list the files")}, conn="relay",
                   until="claude:control_request")
            d.step({"op": "input", "session": sid, "msg": allow("perm1")}, conn="relay", answers=0,
                   until="turn_ended")
        d.drop(conn="relay")
    if alpha:
        d.step({"op": "relay", "to": alpha}, daemon="beta", conn="back", answers=0, quiet=1)
        d.step({"op": "hello", "client": "tool"}, daemon="beta", conn="back")
        d.step({"op": "inbox"}, daemon="beta", conn="back")
        d.drop(daemon="beta", conn="back")
    d.step({"op": "unlink", "where": {"via": "unix", "path": beta_sock}}, quiet=2)


@case("quit_restart", setup=["proj"])
def quit_restart(d):
    hello(d)
    d.step({"op": "restart", "do": "pause"})
    d.step({"op": "quit", "if_idle": True}, quiet=1)


@case("access_accounts", setup=["proj"])
def access_accounts(d):
    """The access rules, the subscription accounts, claude's sign-in (the fake's), feedback (the fake gh's)."""
    hello(d)
    d.step({"op": "access"})
    d.step({"op": "access_set", "groups": {"friends": ["fixture-member"]}})
    d.step({"op": "access_set", "capability": "kube_read", "rule": {"who": "chosen", "members": ["group:friends"]}})
    d.step({"op": "access"})
    sid = start(d)
    d.step({"op": "access", "session": sid})
    d.step({"op": "accounts", "what": "add", "provider": "claude", "name": "Fixture", "token": "sk-ant-oat01-" + "x" * 80})
    got, _ = d.step({"op": "accounts", "what": "list"})
    acc = next((a.get("id") for a in (got[0].get("accounts") or [])), None) if got else None
    if acc:
        d.step({"op": "accounts", "what": "rename", "id": acc, "name": "Fixture two"})
        d.step({"op": "accounts", "what": "disable", "id": acc, "on": True})
        d.step({"op": "accounts", "what": "auto_disable", "id": acc, "on": False})
        d.step({"op": "accounts", "what": "auto_resume", "id": acc, "on": False})
        d.step({"op": "accounts", "what": "use", "id": acc, "session": sid})
        d.step({"op": "accounts", "what": "remove", "id": acc})
    d.step({"op": "login", "args": ["auth", "login"]}, conn="login", quiet=2)
    d.step({"op": "login_code", "code": "bad#code"}, conn="login", quiet=2)
    d.drop(conn="login")
    d.step({"op": "feedback", "text": "A fixture's feedback", "check": True}, timeout=30)


@case("bots_nest_and_tools", setup=["proj"])
def bots_nest_and_tools(d):
    """A chat put under a Bot; a Bot rotated; the Bot's terminal tools; the phone's browser bits; Waiting For."""
    hello(d)
    d.step({"op": "subscribe"})
    bot = make_bot(d)
    chat = start(d)
    d.step({"op": "nest", "session": chat, "under": bot})
    d.step({"op": "rotate", "session": bot})
    d.step({"op": "multiplex", "bot": {"id": bot}, "call": {"op": "list"}}, timeout=30)
    d.step({"op": "emission_serve", "bot": bot, "on": False})
    d.step({"op": "emission_answer", "id": "nothing", "error": "no such call"}, answers=0)
    d.step({"op": "emission_watch_say", "line": {"ack": 1}}, answers=0)


@case("agent_relays", setup=["proj"])
def agent_relays(d):
    """What a chat elsewhere asks of this machine's models and MCP relays, with none here to give it: refused as
    the Python daemon refuses it."""
    hello(d)
    d.step({"op": "agent", "model": "nothing-here"}, conn="agent", quiet=1.5)
    d.drop(conn="agent")
    d.step({"op": "infer", "provider": "nothing", "method": "GET", "path": "/v1/models"}, conn="infer", quiet=1.5)
    d.drop(conn="infer")
    d.step({"op": "files", "method": "GET", "path": "/"}, conn="files", quiet=1.5)
    d.drop(conn="files")
    d.step({"op": "mcp_relay", "run": "nothing", "name": "mesh", "token": "nothing"}, conn="relay", quiet=1.5)
    d.drop(conn="relay")
    for op in ({"op": "mcp", "conn": 1, "line": "{}"}, {"op": "mcp_close", "conn": 1}, {"op": "mcp_line", "line": "{}"},
               {"op": "in", "line": "{}"}, {"op": "close"}, {"op": "kill"}):
        d.step(op, conn="loose", quiet=0.8, timeout=3, req=False)


@case("join_as_host", setup=["proj"])
def join_as_host(d):
    """A connection that says it's another host's link (join), as a mesh member's does."""
    hello(d, conn="peer")
    d.step({"op": "join", "host": {"id": str(uuid.UUID(int=0x5eed)), "name": "gamma", "group": "gamma",
                                   "version": hello.__globals__["_version"]()}}, conn="peer", quiet=1.5, timeout=4)


@case("update_sandboxed", setup=["checkout"])
def update_sandboxed(d):
    """update, on the sandbox's clone of the checkout (its origin a bare repository in the sandbox, never the real
    one): nothing newer; newer, but a tracked file's changed here. Neither restarts the daemon (one that would, onto
    a newer commit, builds and re-executes it: not done here)."""
    hello(d)
    d.step({"op": "update"}, timeout=60)
    d.fixture("checkout_ahead")
    d.step({"op": "update"}, timeout=60)


@case("login_flow", setup=["proj"])
def login_flow(d):
    """claude auth login run for a head (the fake claude's): a code that's refused, then one that signs in; its
    status after. The fake's sign-in mark is in the sandbox's TMPDIR."""
    hello(d)
    d.step({"op": "login", "args": ["auth", "login"]}, conn="login", quiet=2)
    d.step({"op": "login_code", "code": "good#fixture"}, conn="login", quiet=2)
    d.drop(conn="login")
    d.step({"op": "login", "args": ["auth", "status", "--json"]}, conn="status", quiet=2)
    d.drop(conn="status")
    d.step({"op": "login", "args": ["auth", "login"]}, conn="again", quiet=2)
    d.step({"op": "login_code", "code": "no-hash"}, conn="again", quiet=2)
    d.drop(conn="again")
    d.step({"op": "login_code", "code": "good#late"}, quiet=1)


@case("themes_files")
def themes_files(d):
    """The theme files a head keeps here: saved, saved over, read, listed, removed; names that aren't one's."""
    hello(d)
    d.step({"op": "themes"})
    d.step({"op": "theme_save", "name": "fixture", "css": "window { color: red; }"})
    d.step({"op": "theme_save", "name": "fixture", "css": "window { color: blue; }"})
    d.step({"op": "theme_save", "name": "Second one", "css": ""})
    d.step({"op": "themes"})
    d.step({"op": "theme_file", "name": "fixture"})
    d.step({"op": "theme_file", "name": "missing"})
    for bad in ("../escape", "a/b", "", ".hidden"):
        d.step({"op": "theme_save", "name": bad, "css": "x"})
        d.step({"op": "theme_file", "name": bad})
        d.step({"op": "theme_remove", "name": bad})
    d.step({"op": "theme_remove", "name": "fixture"})
    d.step({"op": "theme_remove", "name": "fixture"})
    d.step({"op": "themes"})


@case("catalogue_folders", setup=["proj"])
def catalogue_folders(d):
    """The catalogue (what a chat's @ offers) of a git project, waited for and not; of a plain folder; of one
    that isn't there."""
    hello(d)
    proj = os.path.join(d.sb.home, "proj")
    d.step({"op": "catalogue", "cwd": proj, "wait": True}, timeout=90)
    d.step({"op": "catalogue", "cwd": proj}, timeout=30)
    d.fixture("plain_folder")
    plain = os.path.join(d.sb.home, "plain")
    d.step({"op": "catalogue", "cwd": plain, "wait": True}, timeout=90)
    d.step({"op": "catalogue", "cwd": os.path.join(d.sb.home, "missing"), "wait": True}, timeout=30)


@case("infer_ollama", setup=["ollama"])
def infer_ollama(d):
    """infer and agent with a (fake) Ollama here: its models looked at through infer; requests that aren't one's
    refused; an agent asked of a model that's Claude's, or that this host can't run."""
    hello(d)
    d.step({"op": "infer", "provider": "ollama", "method": "GET", "path": "/models"}, conn="infer", quiet=1.5)
    d.drop(conn="infer")
    d.step({"op": "infer", "provider": "ollama", "method": "POST", "path": "/chat/completions",
            "headers": {"Content-Type": "application/json", "X-Dropped": "1"},
            "body": base64.b64encode(b'{"model": "fixture:1b", "messages": []}').decode()}, conn="infer", quiet=1.5)
    d.drop(conn="infer")
    d.step({"op": "infer", "provider": "ollama", "method": "GET", "path": "/nothing"}, conn="infer", quiet=1.5)
    d.drop(conn="infer")
    for bad in ({"method": "GET", "path": "/../etc"}, {"method": "DELETE", "path": "/models"},
                {"method": "GET", "path": "http://elsewhere/"}, {"method": "POST", "path": "/chat/completions",
                                                                 "body": "not base64!"}):
        d.step({"op": "infer", "provider": "ollama", **bad}, conn="infer", quiet=1)
        d.drop(conn="infer")
    d.step({"op": "infer", "provider": "nothing", "method": "GET", "path": "/models"}, conn="infer", quiet=1)
    d.drop(conn="infer")
    for model in ("opus", "claude-sonnet-5-5", "ollama/fixture:1b", "mlx-community/nothing"):
        d.step({"op": "agent", "model": model}, conn="agent", quiet=1.5)
        d.drop(conn="agent")


def _version():
    from baudelib import wire
    return wire.VERSION


@case("refusals")
def refusals(d):
    """Every request the inventory has, refused by the schema's checks: an unknown field, a field of the wrong type,
    a required one left out. And an op no daemon takes."""
    import json
    inv = json.load(open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "inventory.json")))
    hello(d)
    d.step({"op": "no_such_op"})
    for r in inv["requests"]:
        op = r["op"]
        if op == "ping":
            continue
        d.step({"op": op, "zz_not_a_field": 1}, timeout=5, answers=1, quiet=0.05)
        fields = [f for f in r["fields"] if f["name"] not in ("op", "req", "trace")]
        if fields:
            f = fields[0]
            bad = {} if "string" in f["types"] or "integer" in f["types"] or "number" in f["types"] else "x"
            if f["types"] == ["object"] or "object" in f["types"]:
                bad = 12345 if "integer" not in f["types"] else "x"
            if "array" in f["types"] and "string" in f["types"]:
                bad = 12345
            d.step({"op": op, f["name"]: bad}, timeout=5, answers=1, quiet=0.05)
        required = [f["name"] for f in fields if f["required"]]
        if required:
            d.step({"op": op}, timeout=5, answers=1, quiet=0.05)
