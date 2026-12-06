#!/usr/bin/env python3
"""The scenes' host process: baude_headless.py serve, with a way in for what a scene puts in it that no op from a head
can (asks a task's script raised, a subscription near its limit): a JSON file dropped in $BAUDE_SCENE_INJECT is applied
inside the host's process, as tests/scenes_inbox.py puts them on lab-mac's host, then removed, and <name>.done written
beside it (<name>.failed with the error, if it couldn't be). Fixture data only.

    scene_host.py BAUDE_CHECKOUT serve [baude_headless serve's options]

A file holds any of:
    {"asks": [{"id", "session", "bot"?, "task"?, "task_name"?, "run"?, "ago", "status"?, "proposal"?, "comments"?,
               "versions": [{"title"?, "body", "pictures": [{"name", "data": base64}], "buttons", "form"?, "ago"}]}],
     "usage_alerts": [{"key", "provider", "name", "window", "percent", "resets_in", "chats"}],
     "remove_asks": [id, ...],
     "permissions": [{"session", "request_id", "tool_name", "input"}],   (a chat waiting on a permission)
     "cut": [session, ...],                                              (a restart cut its turn short)
     "busy": [{"session", "doing": [text, ...], "peek": {"jpeg": base64, "terminal": [line, ...]}?}],
     "task_runs": [{"session", "run", "task", "name"}],
     "seen": "all" | [session, ...], "unseen": [session, ...],            (its last turn's end seen on a head, or not)
     "archive": [session, ...],                                          (archived: its own asks stop)
     "comments": {ask id: [{"id", "text", "ago", "pending", "by"?}]}}    (an ask's thread)
"""
import json
import os
import sys
import threading
import time
import traceback
import uuid

root = sys.argv[1]
sys.argv = [os.path.join(root, "baude_headless.py")] + sys.argv[2:]
sys.path.insert(0, root)

from baudelib import server as hostserver  # noqa: E402

INJECT = os.environ.get("BAUDE_SCENE_INJECT")


def apply(server, doc):
    now = time.time()
    ib = server.inbox
    for a in doc.get("asks") or []:
        versions = []
        for v in a["versions"]:
            made = ib.version({k: v[k] for k in ("title", "body", "pictures", "buttons", "form") if k in v})
            made["at"] = now - v.get("ago", a.get("ago", 0))
            versions.append(made)
        ask = {"id": a["id"], "session": a["session"], "bot": a.get("bot"), "task": a.get("task"),
               "task_name": a.get("task_name"), "run": a.get("run"), "at": now - a.get("ago", 0),
               "status": a.get("status") or "waiting", "versions": versions, "proposal": a.get("proposal"),
               "sent_to": None, "sent_to_name": None, "answer": a.get("answer"), "comments": a.get("comments") or [],
               **({"chat": a["chat"]} if a.get("chat") else {})}
        for c in ask["comments"]:
            c["at"] = now - c.pop("ago", 0) if "ago" in c else c.get("at", now)
        if ask["status"] in ("answered", "withdrawn"):
            ask["_done"] = now - a.get("done_ago", 0)
        with ib.lock:
            ib.asks[ask["id"]] = ask
        ib.save()
        ib.tell(ask)
    for aid, comments in (doc.get("comments") or {}).items():
        with ib.lock:
            ask = ib.asks.get(aid)
            if ask is not None:
                ask["comments"] = [{**{k: v for k, v in c.items() if k != "ago"}, "at": now - c.get("ago", 0)}
                                   for c in comments]
        if ask is not None:
            ib.save()
            ib.tell(ask)
    for aid in doc.get("remove_asks") or []:
        with ib.lock:
            ask = ib.asks.pop(aid, None)
        if ask is not None:
            ib.save()
            ib.tell(ask, removed=True)
    changed = False
    with server.lock:
        for p in doc.get("permissions") or []:
            server.sessions[p["session"]].asks[p["request_id"]] = {"request": {
                "subtype": "can_use_tool", "tool_name": p["tool_name"], "input": p.get("input") or {}}}
            changed = True
        for sid in doc.get("cut") or []:
            server.sessions[sid].meta["cut"] = now
            changed = True
        for b in doc.get("busy") or []:
            s = server.sessions[b["session"]]
            s.busy = True
            s.doing = [{"text": t, "at": now - 20 * (len(b.get("doing") or []) - i)} for i, t in enumerate(b.get("doing") or [])]
            s.turn_began = now - 60
            if b.get("peek"):
                s.peeks = {"browser": {"at": now}, "terminal": {"at": now, "id": "1.1"}}
                peek = b["peek"]
                server.peek = lambda _peeks, _browser, peek=peek: {
                    "browser": {"jpeg": peek["jpeg"], "w": 240, "h": 150}, "terminal": peek.get("terminal") or []}
            changed = True
        for r in doc.get("task_runs") or []:
            server.tasks.running[r["run"]] = {"sid": r["session"], "task": r.get("task") or "t-scene",
                                              "name": r["name"], "proc": None, "token": "x", "stop": None,
                                              "started": now}
            changed = True
        seen = doc.get("seen")
        for s in server.sessions.values():
            if seen == "all" or s.id in (seen or ()):
                if s.meta.get("ended"):
                    s.meta["seen"] = dict(s.meta["ended"])
                    changed = True
        for sid in doc.get("unseen") or []:
            s = server.sessions[sid]
            s.meta["ended"] = {"uuid": str(uuid.uuid4()), "size": (s.meta.get("ended") or {}).get("size", 0) + 1}
            s.meta.pop("seen", None)
            changed = True
    for sid in doc.get("archive") or []:
        server.sessions[sid].meta["archived"] = True
        ib.chat_gone(sid)
        changed = True
    if changed:
        server.changed()
    if "usage_alerts" in doc:
        alerts = server.usage_alerts
        items = [{**{k: v for k, v in x.items() if k != "resets_in"}, "resets": round(now + x["resets_in"])}
                 for x in doc["usage_alerts"]]
        alerts.look = lambda: None  # (the scene's, not worked out from this machine's subscriptions)
        with alerts.lock:
            alerts.items = items
        server.info_changed()


def watch(server):
    os.makedirs(INJECT, exist_ok=True)
    while True:
        for name in sorted(os.listdir(INJECT)):
            if not name.endswith(".json"):
                continue
            path = os.path.join(INJECT, name)
            try:
                with open(path) as f:
                    doc = json.load(f)
                apply(server, doc)
                open(path[:-5] + ".done", "w").close()
            except Exception:  # noqa: BLE001 (said to the scene, which waits on it)
                with open(path[:-5] + ".failed", "w") as f:
                    f.write(traceback.format_exc())
            finally:
                os.unlink(path)
        time.sleep(0.2)


if INJECT:
    made = hostserver.Server.__init__

    def init(self, *args, **kwargs):
        made(self, *args, **kwargs)
        threading.Thread(target=watch, args=(self,), daemon=True, name="scene-inject").start()
    hostserver.Server.__init__ = init

import baude_headless  # noqa: E402

sys.exit(baude_headless.main())
