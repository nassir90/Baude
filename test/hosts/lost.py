"""What was asked by a head whose connection went before the answer came, and asked again: done once (baude-daemon's lost_answer.rs)."""
import json, time

import host
from hosts.bots import _as
from hosts.chats import NOT_YET, _ended, _queued, _say


def _lost(t, **m):
    """Said to both by a head that's gone without the answer."""
    for x in t.sides:
        c = host.Conn(x)
        c.send(m)
        c.f.close()
        c.s.close()
    time.sleep(0.5)


def _once(t, s, *ids, times=1):
    held = [[_has(x, s, i) for i in ids] for x in t.sides]
    t.eq("times the transcript has each", *held)
    if held[1] != [times] * len(ids):
        t.bad.append(f"ours has them {held[1]} times")


def _has(side, s, uuid):
    """As a turn of its own, or taken in the middle of one: Claude Code keeps that as an attachment, with its id as `source_uuid`."""
    lines = [json.loads(l) for p in side.root.rglob(f"{s}.jsonl") if "projects" in p.parts for l in p.read_text().splitlines()]
    return sum(r.get("type") == "user" and r.get("uuid") == uuid or (r.get("attachment") or {}).get("source_uuid") == uuid for r in lines)


def _message(q):
    return {"type": "user", "uuid": q["id"], "message": {"role": "user", "content": q["text"]}}


def queued(t):
    "one queued and never heard of as taken, then sent as an ordinary message"
    s, milk, bread = t.id("clock"), _queued(1, "Buy milk"), _queued(2, "And bread")
    t.ask("attach", session=s, live=True, but=NOT_YET)
    _say(t, s, "STEPS 6 0.5")
    _lost(t, op="queue", session=s, add=[milk])
    t.ask("queue", session=s, add=[bread])
    t.ask("input", session=s, msg=_message(milk))
    for c in t.conns:
        _ended(c, 2)
    t.ask("queue", session=s, add=[milk])
    for x in t.sides:
        kept = json.loads((x.data / f"sessions/{s}.json").read_text())
        if (kept.get("queue") or {}).get("turns"):
            t.bad.append(f"{x.name}: still queued: {kept['queue']}")
    # (as ordinary ones or joined in one turn: either way each host's agent is told each of them once)
    t.eq("times it's told", *(_told(x, s, "Buy milk") for x in t.sides))
    t.eq("times the other's told", *(_told(x, s, "And bread") for x in t.sides))
    if _told(t.sides[1], s, "Buy milk") != 1:
        t.bad.append(f"ours told it {_told(t.sides[1], s, 'Buy milk')} times")


def _told(side, s, words):
    lines = [json.loads(l) for p in side.root.rglob(f"{s}.jsonl") if "projects" in p.parts for l in p.read_text().splitlines()]
    return sum(json.dumps(r.get("message", {}).get("content")).count(words) for r in lines if r.get("type") == "user")


def dropped(t):
    "one deleted from another head stays deleted as it's sent again late; one taken out to be sent now is sent"
    s, milk, bread = t.id("clock"), _queued(1, "Buy milk"), _queued(3, "And bread")
    t.ask("attach", session=s, live=True, but=NOT_YET)
    _say(t, s, "STEPS 6 0.5")
    _lost(t, op="queue", session=s, add=[milk])
    t.ask("queue", session=s, drop=[milk["id"]])
    t.ask("queue", session=s, add=[milk])
    t.ask("queue", session=s, add=[bread])
    t.ask("queue", session=s, drop=[bread["id"]])
    t.ask("input", session=s, msg=_message(bread))
    for c in t.conns:
        _ended(c, 1)
        c.told(3)
    _once(t, s, bread["id"])
    _once(t, s, milk["id"], times=0)


def replied(t):
    "a reply to an ask"
    s, own = t.id("clock"), _as(t, "clock")
    asks = [c.ask({"op": "inbox_raise", "session": s, "body": "Which milk?", "buttons": [{"label": "Oat"}]})["ask"] for c in own.conns]
    said = [{"op": "inbox_say", "ask": a, "text": "The oat one", "id": _queued(1, "")["id"]} for a in asks]
    for x, m in zip(t.sides, said):
        c = host.Conn(x)
        c.send(m)
        c.f.close()
        c.s.close()
    time.sleep(1)
    again = [c.ask(m) for c, m in zip(t.conns, said)]
    t.eq("said again", *({k: v for k, v in g.items() if k != "ask"} for g in again))
    if again[1]["op"] == "error":
        t.bad.append(f"ours refused it: {again[1]}")
    time.sleep(3)
    t.eq("times its agent's told", *(_told(x, s, "The oat one") for x in t.sides))
    if _told(t.sides[1], s, "The oat one") != 1:
        t.bad.append(f"ours told it {_told(t.sides[1], s, 'The oat one')} times")


def started(t):
    "a chat"
    key = _queued(7, "")["id"]
    start = {"op": "start", "mode": "default", "prompt": "Buy milk", "start_key": key}
    _lost(t, **start)
    time.sleep(2)
    got = [c.ask({**start}) for c in t.conns]
    t.eq("asked again", *({"op": g["op"], "key": (g.get("session") or {}).get("start_key")} for g in got))
    chats = [[x["id"] for x in c.ask({"op": "subscribe"})["sessions"] if x.get("start_key") == key] for c in t.conns]
    if [len(x) for x in chats] != [1, 1]:
        t.bad.append(f"chats made: {chats}")
    other = [c.ask({**start, "start_key": _queued(8, "")["id"]}) for c in t.conns]
    for x, o, g in zip(t.sides, other, got):
        if "session" not in o or "session" not in g:
            t.bad.append(f"{x.name}: asked again {json.dumps(g)[:200]}, with another key {json.dumps(o)[:200]}")
        elif o["session"]["id"] == g["session"]["id"]:
            t.bad.append(f"{x.name}: another key gave the same chat")
