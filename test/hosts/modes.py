"""A mode picked for a chat's next start, from two heads (baude-daemon's serve/permission_mode.rs)."""
import pathlib

from hosts.chats import NOT_YET, _say, _turn, _until


def _pick(t, s, mode, rid, **more):
    """A mode picked on both, and what each says to it."""
    ask = {"subtype": "set_permission_mode", "mode": mode, **more}
    for c in t.conns:
        c.send({"op": "input", "session": s, "msg": {"type": "control_request", "request_id": rid, "request": ask}})
    got = [_until(c, lambda m: m.get("msg", {}).get("response", {}).get("request_id") == rid, what=f"an answer to {mode}") for c in t.conns]
    said = [next(m["msg"]["response"] for m in x if m.get("msg", {}).get("response", {}).get("request_id") == rid) for x in got]
    t.eq(f"{mode} {more}", *said)
    return said[1]


def _is(t, head, s, mode, next_):
    """Its mode and the next start's, as another head's told of them."""
    got = [{k: c.ask({"op": "attach", "session": s, "live": True})["session"].get(k) for k in ("mode", "next_permission_mode")} for c in head.conns]
    t.eq("its mode", *got)
    if got[1] != {"mode": mode, "next_permission_mode": next_}:
        t.bad.append(f"ours is {got[1]}, not {mode} then {next_}")


def _hello(t, s):
    t.ask("attach", session=s, live=True, but=NOT_YET)
    _say(t, s, "Hello")
    for c in t.conns:
        _turn(c, s)


def saved_for_next(t):
    "a Bypass its agent can't take: refused unless it's saved for the next start, which has it, once"
    s, phone = t.id("clock"), t.new()
    _hello(t, s)
    for n, more in enumerate(({}, {"save_for_next_launch": False})):
        if _pick(t, s, "bypassPermissions", f"no-{n}", **more).get("subtype") != "error":
            t.bad.append("ours took it")
        _is(t, phone, s, "default", None)
    _pick(t, s, "bypassPermissions", "saved", save_for_next_launch=True)
    _is(t, phone, s, "default", "bypassPermissions")
    t.ask("stop", session=s)
    for c in t.conns:
        _until(c, lambda m: m["op"] == "exited", what="its end")
    _say(t, s, "ASK")
    for c in t.conns:
        _turn(c, s)
    _is(t, phone, s, "bypassPermissions", None)
    for x in t.sides:
        heard = pathlib.Path(x.env["FAKE_CLAUDE_LOG"]).read_text()
        if "set_permission_mode" not in heard or "save_for_next_launch" in heard:
            t.bad.append(f"{x.name}: its agent was told what's the host's own, or nothing")


def let_go_of(t):
    "another mode picked from another head lets go of the one saved"
    s, phone = t.id("clock"), t.new()
    _hello(t, s)
    _pick(t, s, "bypassPermissions", "saved", save_for_next_launch=True)
    _is(t, phone, s, "default", "bypassPermissions")
    for c in phone.conns:
        c.told(1)
    _pick(phone, s, "plan", "plan", save_for_next_launch=True)
    _is(t, t, s, "plan", None)


def bypass_answers(t):
    "Claude's own ask in Bypass about an rm in a script's folder is answered; one about the home folder, or in another mode, is the person's"
    # (ours alone: the Rust host asks the person each time)
    s, c = t.id("clock"), t.conns[1]
    c.ask({"op": "attach", "session": s, "live": True})

    def say(text):
        c.send({"op": "input", "session": s, "msg": {"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": text}]}}})
        got = _until(c, lambda m: m.get("msg", {}).get("type") == "result" or m.get("msg", {}).get("request", {}).get("subtype") == "can_use_tool", what=f"the end of {text}")
        last = got[-1]["msg"]
        if last["type"] == "result":
            return "answered"
        c.send({"op": "input", "session": s, "msg": {"type": "control_response", "response": {"subtype": "success", "request_id": last["request_id"], "response": {"behavior": "deny", "message": "No"}}}})
        _until(c, lambda m: m.get("msg", {}).get("type") == "result", what="its end")
        return "asked"

    if (was := say("RMSTAR")) != "asked":
        t.bad.append(f"by default it's {was}")
    c.send({"op": "input", "session": s, "msg": {"type": "control_request", "request_id": "b", "request": {"subtype": "set_permission_mode", "mode": "bypassPermissions", "save_for_next_launch": True}}})
    _until(c, lambda m: m.get("msg", {}).get("response", {}).get("request_id") == "b", what="an answer to Bypass")
    c.ask({"op": "stop", "session": s})
    _until(c, lambda m: m["op"] == "exited", what="its end")
    c.send({"op": "attach", "session": s, "live": True})
    if (its := _until(c, lambda m: "session" in m and m.get("op") == "attached" or isinstance(m.get("session"), dict), what="the chat")[-1]["session"]).get("next_permission_mode") != "bypassPermissions":
        t.bad.append(f"Bypass isn't saved: {its}")
    for text, want in (("RMSTAR", "answered"), ("RMSTAR 1", "asked"), ("RMSTAR", "answered")):
        if (was := say(text)) != want:
            t.bad.append(f"{text} in Bypass is {was}, not {want}")
