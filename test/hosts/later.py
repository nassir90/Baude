"""What an app that comes later is told, and what a message sent now doesn't wait for."""
import json, time

from hosts.chats import NOT_YET, _ended, _queued, _say, _turn


def signed_out(t):
    "an app that opens a chat after its sign-in ran out is told so"
    s = t.id("clock")
    t.ask("attach", session=s, live=True, but=NOT_YET)
    _say(t, s, "SIGNEDOUT")
    for c in t.conns:
        _turn(c, s)
    other = t.new()
    got = other.ask("attach", session=s, but=NOT_YET)
    if not got.get("login"):
        t.bad.append(f"the Rust host's attach says no login: {got.get('login')}")


def made_way(t):
    "a queued message sent now while a command runs: the command goes on in the background, and the message is taken in"
    # (the Rust host leaves it to the app: only ours is asked)
    c, s = t.conns[1], t.id("clock")
    c.ask({"op": "attach", "session": s, "live": True})
    c.ask({"op": "input", "session": s, "msg": {"type": "user", "message": {"role": "user", "content": "STEPS 1 12"}}})
    began, told = time.time(), []
    while not any("tool_use" in json.dumps(m) for m in told):
        told += c.told(0.3)
        if time.time() - began > 15:
            raise ValueError("no command began")
    began = time.time()
    c.ask({"op": "queue", "session": s, "add": [_queued(1, "First")], "upto": _queued(1, "")["id"]})
    told = []
    while not any("tool_result" in json.dumps(m) for m in told):
        told += c.told(0.3)
        if time.time() - began > 15:
            raise ValueError("the command's result never came")
    if time.time() - began > 6:
        t.bad.append(f"the command was waited for: {time.time() - began:.0f} s")
