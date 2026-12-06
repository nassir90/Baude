#!/usr/bin/env python3
"""Puts an Inbox scene's state on the sandboxed host (scene_host.py's), as tests/scenes_inbox.py puts it on lab-mac's:
the same asks (tests/scenes_inbox.py's ASKS, read from that file, its pictures tests/inbox_fixture.py's), the Bots and
the chat they're from (Juniper, Fern, and the tokenizer chat whose model asks with its own tool), and whatever the scene
has the host's chats doing (a permission, cut short, at work). What the last scene put is taken off first. Prints
{"asks": {key: ask id}, "chats": {name: session id}} for the apps to open. Fixture data only.

    inbox_seed.py BAUDE_CHECKOUT SOCKET INJECT_DIR SCENE
"""
import ast
import base64
import json
import os
import sys
import time

root, sock, inject, scene = sys.argv[1:5]
sys.path.insert(0, root)
sys.path.insert(0, os.path.join(root, "tests"))
from baudelib import wire  # noqa: E402

here = os.path.dirname(os.path.abspath(__file__))
state = os.path.join(inject, "..", "inbox-seed-state.json")


def scenes_inbox():
    """tests/scenes_inbox.py's ASKS, ORDER, CHAT, CHAT_ASK and AGY_SCRIPT, read without importing it (it needs GTK)."""
    tree = ast.parse(open(os.path.join(root, "tests", "scenes_inbox.py")).read())
    out = {}
    for node in tree.body:
        if isinstance(node, ast.Assign) and isinstance(node.targets[0], ast.Name) and \
                node.targets[0].id in ("ASKS", "ORDER", "CHAT", "CHAT_ASK", "AGY_SCRIPT"):
            out[node.targets[0].id] = eval(compile(ast.Expression(node.value), "scenes_inbox", "eval"),
                                           {"__builtins__": {"dict": dict}})
    return out


S = scenes_inbox()
ASKS, ORDER, CHAT, CHAT_ASK, AGY = S["ASKS"], S["ORDER"], S["CHAT"], S["CHAT_ASK"], S["AGY_SCRIPT"]
BOTS = ("Juniper", "Fern")
RELEASE = "Write the release notes for 2.4"  # (Juniper's chat in the Python scenes: here, the Juniper Bot)

ch, _info = wire.connect_local(sock, timeout=120)
ch.send({"op": "subscribe", "req": 1})
sessions, req = {}, [10]


def pump(until, timeout=60):
    end = time.time() + timeout
    while time.time() < end:
        msg = ch.read()
        if msg is None:
            raise SystemExit(f"the host closed the connection (waiting: {until.__doc__ or until})")
        if msg.get("op") == "sessions" and msg.get("sessions") is not None:
            for s in msg["sessions"]:
                sessions[s["id"]] = s
        if until(msg):
            return msg
    raise SystemExit(f"timed out waiting ({until.__doc__ or ''})")


def request(msg):
    """its answer"""
    req[0] += 1
    ch.send({**msg, "req": req[0]})
    reply = pump(lambda m: m.get("req") == req[0])
    if reply.get("op") in ("error", "refused"):
        raise SystemExit(f"{msg['op']}: {reply}")
    return reply


def idle(sid, prompts):
    def done(_m):
        s = sessions.get(sid) or {}
        return s.get("state") in ("idle", "stopped") and s.get("prompts", 0) >= prompts
    return done


pump(lambda m: m.get("op") == "sessions" and m.get("sessions") is not None)
by_name = lambda name: next((s["id"] for s in sessions.values() if not s.get("archived") and  # noqa: E731
                             ((s.get("bot") or {}).get("name") == name or s.get("title") == name)), None)
folder = os.path.join(os.path.expanduser("~"), "projects", "sessions-proj")
os.makedirs(folder, exist_ok=True)
chats = {}
for name in (*BOTS, CHAT):
    sid = by_name(name)
    if sid is None:
        start = {"op": "start", "cwd": folder, "title": name, "prompt": f"{name}: Keep an eye on the release checklist", "attach": True,
                 "answers": True, "mode": "default"}
        if name in BOTS:
            start["bot"] = {"name": name}
        sid = request(start)["session"]["id"]
        pump(idle(sid, 1), timeout=90)
    chats[name] = sid


def fixture_pictures():
    import inbox_fixture
    out = os.path.join(inject, "..", "inbox-fixture")
    if not os.path.isdir(out) or not os.listdir(out):
        inbox_fixture.make(out)
    return out


def ask_doc(key, stopped=(), proposal=None):
    a, pics_dir = ASKS[key], fixture_pictures()
    pics = [{"name": n, "data": base64.b64encode(open(os.path.join(pics_dir, n), "rb").read()).decode()}
            for n in a["pictures"]]
    buttons = [{"label": b[0], **({"style": b[1]} if b[1] else {}), **({"picture": b[2]} if len(b) > 2 else {})}
               for b in a["buttons"]]
    bodies = [*a.get("versions", ()), a["body"]]
    versions = [{"title": a["title"], "body": body, "pictures": pics, "buttons": buttons, "form": a.get("form") or [],
                 "ago": a["ago"] - i * 600 + 600 * (len(bodies) - 1)} for i, body in enumerate(bodies)]
    return {"id": f"scene{key}", "session": chats[a["bot"]], "bot": a["bot"], "task": f"task{key}",
            "task_name": a["task"], "run": f"run{key}", "ago": versions[0]["ago"],
            "status": "stopped" if key in stopped else "waiting", "versions": versions,
            "proposal": (proposal or {}).get(key)}


def drop(doc):
    """doc applied in the host (scene_host.py), waited for."""
    os.makedirs(inject, exist_ok=True)
    name = f"seed-{time.time_ns()}"
    tmp = os.path.join(inject, name + ".tmp")
    with open(tmp, "w") as f:
        json.dump(doc, f)
    os.rename(tmp, os.path.join(inject, name + ".json"))
    end = time.time() + 30
    while time.time() < end:
        if os.path.exists(os.path.join(inject, name + ".done")):
            os.unlink(os.path.join(inject, name + ".done"))
            return
        if os.path.exists(os.path.join(inject, name + ".failed")):
            raise SystemExit(open(os.path.join(inject, name + ".failed")).read())
        time.sleep(0.1)
    raise SystemExit("the scene host didn't take it")


def chat_ask():
    """The tokenizer chat's model asks with its chat's tool (the fake claude's CHAT TOOL ask_user), its picture a file
    it made in its folder. The ask's id."""
    pics_dir = fixture_pictures()
    os.makedirs(os.path.join(folder, "bench"), exist_ok=True)
    with open(os.path.join(pics_dir, "timings.png"), "rb") as src, \
            open(os.path.join(folder, "bench", "timings.png"), "wb") as dst:
        dst.write(src.read())
    sid = chats[CHAT]
    before = sessions[sid].get("prompts", 0)
    have = {a["id"] for a in request({"op": "inbox"}).get("asks") or []}
    request({"op": "input", "session": sid, "msg": {"type": "user", "message": {
        "role": "user", "content": "CHAT TOOL ask_user " + json.dumps(CHAT_ASK)}}})
    pump(idle(sid, before + 1), timeout=60)
    for _ in range(50):
        new = [a for a in request({"op": "inbox"})["asks"] if a["id"] not in have and not a.get("run")]
        if new:
            return new[0]["id"]
        time.sleep(0.2)
    raise SystemExit("the chat's ask wasn't raised")


# (what the last scene put, taken off)
last = json.load(open(state)) if os.path.exists(state) else {}
drop({"remove_asks": last.get("asks", []), "seen": "all"})
for listed in request({"op": "inbox"}).get("asks") or []:
    if listed["id"] not in last.get("asks", []):
        drop({"remove_asks": [listed["id"]]})

keys, stopped, proposal, extra, asks = ORDER, (), None, {}, {}
if scene in ("inbox-ask-tour", "inbox-ask-tour-viewer-video"):
    keys = ("tour",)
elif scene.startswith("inbox-previews-"):
    keys = (scene[len("inbox-previews-"):].replace("-opened", ""),)
elif scene in ("inbox-chat-ask", "inbox-chat-ask-thread", "inbox-chat-stopped", "inbox-chat-answered",
               "chat-ask-reply", "chat-ask-replying", "inbox-running", "inbox-waiting"):
    keys = ()
elif scene in ("inbox-warnings", "inbox-pending-finished"):
    keys = ("logo",)
elif scene == "inbox-pending-antigravity":
    keys = ("review",)
if scene in ("inbox-stopped", "inbox-ask-stopped"):
    stopped = ("deploy",)
if scene == "inbox-ask-proposal":
    proposal = {"limit": {"model": "opus", "name": "Opus 5.5", "status": "ready", "button": 3,
                          "values": {"cap": 0, "notify": True},
                          "text": "Work resets on Friday and nothing running is urgent; Home and Team are kept for the "
                                  "week."}}
docs = [ask_doc(k, stopped, proposal) for k in keys]
if scene in ("inbox-dismissed", "inbox-dismissed-open", "inbox-markdown-bubble"):
    now = time.time()
    for doc, ago in zip(docs[1:4], (60, 86400 + 60, 3 * 86400 + 60)):
        doc.update(status="answered", ago=ago, done_ago=0,
                   answer={"button": -2, "label": "", "values": {}, "dismissed": True, "at": now})
    if scene == "inbox-markdown-bubble":
        docs[1]["answer"]["text"] = "**Reviewed** the changes:\n- Added a chart\n- Fixed the empty week"
if docs:
    extra["asks"] = docs
for k in keys:
    asks[k] = f"scene{k}"
if scene == "inbox-warnings":
    extra["usage_alerts"] = [
        {"key": "acct-work", "provider": "claude", "name": "Work", "window": "seven_day", "percent": 95,
         "resets_in": 3 * 86400, "chats": 2},
        {"key": "acct-team", "provider": "claude", "name": "Team", "window": "five_hour", "percent": 97,
         "resets_in": 3600, "chats": 1}]
else:
    extra["usage_alerts"] = []
if scene == "inbox-pending-antigravity":
    extra["permissions"] = [{"session": chats["Juniper"], "request_id": "perm-agy", "tool_name": AGY,
                             "input": {"CommandLine": AGY, "toolSummary": "Step through the retry checks"}}]
if scene == "inbox-waiting":
    extra["permissions"] = [{"session": chats["Juniper"], "request_id": "perm-inbox", "tool_name": "Bash",
                             "input": {"description": "Merge PR into main", "command": "git merge --ff-only"}}]
    extra["cut"] = [chats["Fern"]]
if scene == "inbox-pending-finished":
    extra["unseen"] = [chats["Juniper"]]
if scene == "inbox-running":
    with open(os.path.join(fixture_pictures(), "tea-after.png"), "rb") as f:
        jpeg = base64.b64encode(f.read()).decode()
    extra["busy"] = [{"session": chats[CHAT], "doing": ["Ran cargo bench --bench tokenize", "Edit fast.rs"],
                      "peek": {"jpeg": jpeg, "terminal": ["$ cargo bench --bench tokenize",
                                                          "tokenize  time: [2.12 s 2.14 s 2.17 s]",
                                                          "          change: -29.1% (p = 0.00 < 0.05)"]}}]
    extra["task_runs"] = [{"session": chats["Juniper"], "run": "run-scene", "name": "Nightly deploy check"}]
drop(extra)
if scene in ("inbox-chat-list", "inbox-chat-ask", "inbox-chat-ask-thread", "inbox-chat-stopped",
             "inbox-chat-answered", "chat-ask-reply", "chat-ask-replying"):
    aid = chat_ask()
    asks["chat"] = aid
    if scene == "inbox-chat-ask-thread":
        listed = next(a for a in request({"op": "inbox"})["asks"] if a["id"] == aid)
        listed["comments"] = [
            {"id": "q1", "text": "Does the flat array keep the merges' order when two pairs tie?", "ago": 0,
             "pending": False},
            {"id": "r1", "by": CHAT, "ago": -1, "pending": False,
             "text": "Yes: ties go to the lower id, as before. `test_merge_ties` covers it, and the ids match the old "
                     "tokenizer's on the whole corpus."}]
        drop({"comments": {aid: listed["comments"]}})
    if scene == "inbox-chat-stopped":
        drop({"archive": [chats[CHAT]]})
    if scene == "inbox-chat-answered":
        sid = chats[CHAT]
        before = sessions[sid].get("prompts", 0)
        request({"op": "inbox_press", "ask": aid, "button": 0,
                 "values": {"branch": "tokenizer-flat-merge", "bench": True}})
        pump(idle(sid, before + 1), timeout=60)
with open(state, "w") as f:
    json.dump({"asks": list(asks.values())}, f)
print(json.dumps({"asks": asks, "chats": chats}))
