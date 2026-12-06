#!/usr/bin/env python3
"""Seeds a sandboxed Baude host process with the scenes' chats (scenes.sh runs it in its throwaway HOME): each chat in
fixture.json started through the host, as a window would, its prompts sent one turn at a time to the fake claude
(tests/fake_claude.py, its answers fixture.json's), a Bash call allowed where a chat says so. Prints {key: session id}.

    seed.py BAUDE_CHECKOUT SOCKET FIXTURE
"""
import json
import os
import sys
import time

root, sock, fixture_path = sys.argv[1:4]
sys.path.insert(0, root)
from baudelib import wire  # noqa: E402

fixture = json.load(open(fixture_path))
home = os.path.expanduser("~")
ch, _info = wire.connect_local(sock, timeout=30)
ch.send({"op": "subscribe", "req": 1})
sessions, req = {}, [10]


def pump(until, timeout=60):
    """Messages read till until(msg) says one's it; the listings kept as they come."""
    end = time.time() + timeout
    while time.time() < end:
        msg = ch.read()
        if msg is None:
            raise SystemExit("the host closed the connection")
        if msg.get("op") == "sessions" and msg.get("sessions") is not None:
            for s in msg["sessions"]:
                sessions[s["id"]] = s
        if until(msg):
            return msg
    raise SystemExit(f"timed out waiting ({until.__doc__ or ''})")


def request(msg):
    req[0] += 1
    ch.send({**msg, "req": req[0]})
    reply = pump(lambda m: m.get("req") == req[0])
    if reply.get("op") in ("error", "refused"):
        raise SystemExit(f"{msg['op']}: {reply}")
    return reply


def idle(sid):
    """Waits till its turn's over: not working, not asking."""
    def done(_m):
        s = sessions.get(sid) or {}
        return s.get("state") in ("idle", "stopped") and s.get("prompts", 0) >= want[0]
    return done


ids = {}
for chat in fixture["chats"]:
    folder = os.path.join(home, fixture["folders"][chat["folder"]])
    os.makedirs(folder, exist_ok=True)
    start = {"op": "start", "cwd": folder, "title": chat["title"], "prompt": chat["prompts"][0], "attach": True,
             "answers": True, "mode": "default"}
    if chat.get("bot"):
        start["bot"] = {"name": chat["bot"]}
    started = request(start)
    sid = started["session"]["id"]
    ids[chat["key"]] = sid
    for n, prompt in enumerate(chat["prompts"]):
        want = [n + 1]
        if n:
            request({"op": "input", "session": sid,
                     "msg": {"type": "user", "message": {"role": "user", "content": prompt}}})
        if chat.get("ask"):  # (left asking: its permission, or its question, not answered)
            pump(lambda m: m.get("op") == "claude" and m.get("session") == sid
                 and (m.get("msg") or {}).get("type") == "control_request")
            break
        if chat.get("allow"):
            asked = pump(lambda m: m.get("op") == "claude" and m.get("session") == sid
                         and (m.get("msg") or {}).get("type") == "control_request")
            request({"op": "input", "session": sid, "msg": {
                "type": "control_response", "response": {
                    "subtype": "success", "request_id": asked["msg"]["request_id"],
                    "response": {"behavior": "allow", "updatedInput": asked["msg"]["request"]["input"]}}}})
        pump(idle(sid), timeout=90)
    time.sleep(0.3)  # (each a little later than the last: the sidebar's order is when each was last used)
print(json.dumps(ids))
