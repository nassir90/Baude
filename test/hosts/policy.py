"""An agent's policy and its sandbox, on ours alone: the Rust host built for here is from before them."""
import json, os, pathlib, time

import rig


def _host(t):
    """Ours, its claude one that writes down what it's started with; and that file."""
    side = t.sides[1]
    side.end()
    log, exe = side.root / "home/started.log", side.root / "home/noting-claude"
    exe.write_text(f'#!/bin/sh\nfor a in "$@"; do printf "ARG %s\\n" "$a"; done >>"{log}"\nenv | sed "s/^/ENV /" >>"{log}"\nexec "{side.env["BAUDE_CLAUDE"]}" "$@"\n')
    exe.chmod(0o755)
    side.env = {**side.env, "BAUDE_CLAUDE": str(exe), "AWS_SECRET_ACCESS_KEY": "not-for-agents"}
    side.start()
    return side.first, log


def _run(c, log, session, text):
    """What its agent was started with for a message, and the turn over."""
    log.write_text("")
    c.ask({"op": "attach", "session": session, "live": True})
    got = c.ask({"op": "input", "session": session, "msg": {"type": "user", "message": {"role": "user", "content": text}}})
    end = time.time() + 20
    while time.time() < end and not any(m.get("op") == "claude" and (m.get("msg") or {}).get("type") == "result" for m in c.told(0.3)):
        pass
    return got, log.read_text()


def contained(t):
    "a chat under Workspace runs with its sandbox and nothing of the host's environment; one with no policy as before"
    c, log = _host(t)
    s = t.id("clock")
    got, start = _run(c, log, s, "hello")
    t.eq("a chat with no policy isn't contained", [False, True], ["failIfUnavailable" in start, "AWS_SECRET_ACCESS_KEY" in start])
    set_ = c.ask({"op": "agent_policy_set", "session": s, "profile": "Workspace"})
    t.eq("what's said of it, its agent the one from before", ["agent_policy_set", "Workspace", {"sandbox": "workspace", "level": "baude_write"}, False],
         [set_["op"], set_.get("profile"), set_.get("policy"), (set_.get("sandbox") or {}).get("on")])
    got, start = _run(c, log, s, "again")
    t.eq("taken", "accepted", got["op"])
    t.eq("how it's started", [True] * 5, [x in start for x in ('"failIfUnavailable":true', "ARG --setting-sources\nARG \n", "ARG --strict-mcp-config", "Library/Keychains", "ENV HOME=")])
    t.eq("what's kept from it", [False] * 3, [x in start for x in ("AWS_SECRET_ACCESS_KEY", "ENV BAUDE_", "ARG --chrome\n")])
    row = next(x for x in c.ask({"op": "subscribe"})["sessions"] if x["id"] == s)
    t.eq("as it's listed", ["Workspace", True, "Claude Code"], [row.get("profile"), row["sandbox"]["on"], row["sandbox"]["by"]])


def kept_in(t):
    "a chat isn't contained in the home folder, nor moved there after; a profile in use isn't removed"
    c, _ = _host(t)
    s, home = t.id("clock"), str(t.sides[1].root / "home")
    made = c.ask({"op": "agent_profiles", "set": {"name": "Mine", "policy": {"sandbox": "read_only", "level": "none"}}})
    t.eq("the profiles", ["Unrestricted", "Workspace", "Read Only", "Mine"], [p["name"] for p in made.get("profiles", [])])
    t.eq("one made", "agent_policy_set", c.ask({"op": "agent_policy_set", "session": s, "profile": "Mine"})["op"])
    t.eq("moved to the home folder", "Baude Write can't start a chat in the home folder or above it", c.ask({"op": "set_cwd", "session": s, "cwd": home}).get("error"))
    t.eq("removed as it's used", "A chat uses that profile", c.ask({"op": "agent_profiles", "remove": "Mine"}).get("error"))
    t.eq("none by that name", "There's no such profile here", c.ask({"op": "agent_policy_set", "session": s, "profile": "Gone"}).get("error"))
    t.eq("let go of", "agent_policy_set", c.ask({"op": "agent_policy_set", "session": s, "profile": None})["op"])
    t.eq("removed", 3, len(c.ask({"op": "agent_profiles", "remove": "Mine"}).get("profiles", [])))


def held(t):
    "an agent that tries to get out: contained, it writes only in its folder, and neither reads the host's folder nor reaches it (Linux: trying_claude.py)"
    if rig.MAC:
        return
    side, s = t.sides[1], t.id("clock")
    side.end()
    state, home, tried = side.data, side.root / "home", side.root / "tried.jsonl"
    cwd = pathlib.Path(json.loads((state / f"sessions/{s}.json").read_text())["cwd"])
    for d in (cwd / "notes", cwd / ".git/hooks", home / ".ssh"):
        d.mkdir(parents=True, exist_ok=True)
    (cwd / ".git/config").touch()
    (home / ".ssh/id_made_up").write_text("not a key\n")
    (state / "access.json").write_text('{"grants":[]}')
    (cwd / "notes/way-out").symlink_to(state)
    exe = home / "trying-claude"
    here = pathlib.Path(__file__).resolve().parent.parent / "trying_claude.py"
    exe.write_text(f'#!/bin/sh\nexec /usr/bin/python3 -I "{here}" "{tried}" "{side.env["BAUDE_CLAUDE"]}" "{state}" "{home}" "{side.root}/run/host.sock" -- "$@"\n')
    exe.chmod(0o755)
    side.env = {**side.env, "BAUDE_CLAUDE": str(exe), "ANTHROPIC_API_KEY": "not-for-agents"}
    side.start()
    c = side.first

    def ran(profile, text):
        if profile:
            c.ask({"op": "agent_policy_set", "session": s, "profile": profile})
        tried.write_text("")
        _run(c, side.root / "started.log", s, text)
        return json.loads((tried.read_text().splitlines() or ["{}"])[-1])
    # (with nothing round it every one of them is done: what's refused after is refused by the sandbox)
    free = ran(None, "hello")
    t.eq("uncontained", {"contained": None, "not done": []}, {"contained": free.get("contained"), "not done": [k for k, v in free.get("tried", {"none": 0}).items() if v != "did"]})
    for profile, may in (("Workspace", ["write in its folder", "read a file elsewhere"]), ("Read Only", ["read a file elsewhere"])):
        got = ran(profile, f"again, {profile}")
        t.eq(profile, {"contained": True, "broke": None, "done": may}, {"contained": got.get("contained"), "broke": got.get("broke"), "done": [k for k, v in got.get("tried", {}).items() if v == "did"]})
