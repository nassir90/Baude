"""A chat's task handed to a chat on another model."""
import json, time

from hosts.chats import NOT_YET, _asked, _kinds, _say, _turn


def handed(t):
    "a permission handed to a chat on another model: that chat, the permission answered, its answer sent back"
    s = t.id("clock")
    t.ask("circumvent", session=s)
    t.ask("circumvent", session=s, model="opus")
    t.ask("circumvent", session=s, model="opus", request="nothing")
    t.ask("attach", session=s, live=True, but=NOT_YET)
    asks = _asked(t, s, "ASK")
    got = [c.ask({"op": "circumvent", "session": s, "model": "opus", "request": a["request_id"]}) for c, a in zip(t.conns, asks)]
    t.eq("circumvent", *got)
    # (as far as the turn's end: the answer coming back begins another)
    told = [_kinds(_turn(c, s)) for c in t.conns]
    t.eq("what came of the permission", *(k[:next(i for i, x in enumerate(k) if x.startswith("claude/result")) + 1] for k in told))
    # (the Rust host's can wait for a second turn that never comes, the new chat's first one not in its transcript yet as it's looked at)
    def back(x, chat):
        waits = json.loads((x.data / f"sessions/{s}.json").read_text()).get("waits_on")
        said = [l for p in x.root.rglob(f"{s}.jsonl") if "projects" in p.parts for l in p.read_text().splitlines() if "baude-sender" in l and chat in l]
        return not waits and len(said) == 1
    end = time.time() + 15
    while not back(t.sides[1], got[1]["chat"]) and time.time() < end: time.sleep(0.2)
    if not back(t.sides[1], got[1]["chat"]): t.bad.append("ours: the answer of the chat it was handed to didn't come back")
    print("   the answer came back in the Rust host too:", back(t.sides[0], got[0]["chat"]))
    each = [json.loads((x.data / f"sessions/{g['chat']}.json").read_text()) for x, g in zip(t.sides, got)]
    t.eq("the chat it's handed to", *({k: m.get(k) for k in ("title", "prompt", "cwd", "model", "mode", "spawned_by")} for m in each))
