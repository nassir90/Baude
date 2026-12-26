"""Who may do what, who's who and who's here, beside the Rust host that has operators (BAUDE_RUST: see host.py)."""
import json

OPERATORS = True

LAPTOP = "machine:0c0c0c0c-0000-4000-8000-00000000001a"
# (each host makes its own key; what's another part's, or says which build it is, is compared in core.py)
KEYS = ["operator.key", "state.operators[].key", "server.mesh.operators[].key"]
ELSEWHERE = ["server." + f for f in ("version", "models", "checkout", "behind", "notes", "edits", "health", "tool_names", "update", "commit", "made", "init", "providers", "telemetry", "front", "usage_alerts")]


def _known(t, grants=True):
    """Sam and Mina known to both hosts (their profiles signed by the Rust one as if they'd set themselves up there), and a laptop given a level before."""
    rust, people, profiles = t.sides[0], [], {}
    for name in ("Sam", "Mina"):
        said = rust.first.ask({"op": "operator_set", "name": name})
        rust.end()
        people.append("operator:" + said["operator"]["id"])
        profiles |= json.loads((rust.data / "operators.json").read_text())["profiles"]
        for f in rust.data.glob("operator*"):
            f.unlink()
        rust.start()
    for s in t.sides:
        s.end()
        (s.data / "operators.json").write_text(json.dumps({"profiles": profiles, "certs": {}}, indent=1))
        if grants:
            (s.data / "access.json").write_text(json.dumps({"grants": [{"who": LAPTOP, "level": "baude_read", "by": None, "at": None}]}))
        s.start()
    t.conns = [s.first for s in t.sides]
    return people


def _again(t):
    for s in t.sides:
        s.end()
        s.start()
    t.conns = [s.first for s in t.sides]


def levels(t):
    "levels given, changed, taken and undone; what's said of them, their log and their file, after a restart too"
    SAM, MINA = _known(t)
    t.ask("access")
    t.ask("access", log=True)
    for who, level in ((SAM, "baude_read"), (MINA, "baude_write"), (LAPTOP, "host_read"), (SAM, "host_write"), (SAM, "none"), (MINA, None)):
        t.ask("access_set", who=who, level=level)
    got = [c.ask({"op": "access_set", "who": SAM, "level": "host_read"}) for c in t.conns]
    t.eq("given", *got)
    t.eq("undone", *(c.ask({"op": "access_set", "undo": (g.get("change") or {}).get("id")}) for c, g in zip(t.conns, got)))
    t.ask("access_set", who="operators", level="baude_read")
    t.ask("access", log=True)
    t.files("access.json")
    _again(t)
    t.ask("access", log=True)


def shares(t):
    "a chat shared, with one, with all, for only them; what's listed of it"
    SAM, MINA = _known(t)
    s = t.id("clock")
    t.ask("access", session=s)
    for who, share in ((SAM, "read"), (SAM, "ask"), (MINA, "write"), (SAM, "none"), ("operators", "read"), (MINA, None)):
        t.ask("access_set", session=s, who=who, share=share)
    t.ask("access_set", session=s, only=True)
    t.ask("access", session=s, log=True)
    t.ask("attach", session=s, live=True, but=["session.updated"])
    t.ask("access_set", session="no-such-chat", who=SAM, share="read")
    _again(t)
    t.ask("access", session=s)


def explained(t):
    "who may do what and why, and what a change would do, nothing kept"
    SAM, MINA = _known(t)
    s = t.id("clock")
    t.ask("access_set", who=SAM, level="baude_write")
    t.ask("access_set", session=s, who=MINA, share="ask")
    t.ask("access_explain")
    t.ask("access_explain", session=s)
    t.ask("access_explain", session=s, who=MINA)
    t.ask("access_explain", set={"who": SAM, "level": "none"})
    t.ask("access_explain", set={"who": SAM, "level": "host_write"})
    t.ask("access_explain", set={"session": s, "who": SAM, "share": "write"})
    t.ask("access")


def wrong(t):
    "what can't be given"
    SAM, _ = _known(t)
    for m in ({"who": "Sam", "level": "baude_read"}, {"who": SAM}, {"level": "none"}, {"who": SAM, "level": "all"}, {"who": SAM, "share": "read"}, {"undo": "no-such-change"}, {}):
        t.ask("access_set", **m)
    t.ask("access_set", who="operator:0a0a0a0a-0000-4000-8000-00000000005a", level="baude_read")
    t.ask("operator_picture", operator="no-such-person")
    t.ask("operator_join", code="nonsense")
    t.ask("operator_set", name="")


def named(t):
    "this person's name and colour, on the host and after a restart"
    t.ask("operator_set", name="Ada Example", color="#336699", but=KEYS)
    t.ask("hello", client="test", version=57, but=KEYS + ELSEWHERE)
    t.ask("operator_set", name="Ada", but=KEYS)
    t.told(1, but=KEYS)
    _again(t)
    t.ask("access", but=KEYS)


def present(t):
    "who's at an app: a chat in front, writing in it, and gone"
    t.settled()
    s, other = t.id("clock"), t.new()
    said = lambda what: t.eq(what, *([m for m in c.told(1.5) if m["op"] == "presence"] for c in t.conns))
    for x in (t, other):
        x.ask("hello", client="baude-blood", version=57, but=KEYS + ELSEWHERE)
        x.ask("subscribe", changes=True, but=KEYS + ELSEWHERE)
    # (never answered: said, and seen by the others)
    for at in ({"session": s, "typing": True}, {"session": s}, {"session": "no-such-chat"}, {"session": None}):
        for c in other.conns:
            c.send({"op": "presence_set", **at})
        said(f"told of {at}")
    for c in other.conns:
        c.f.close()
        c.s.close()
    said("told as it goes")


def profiles(t):
    "an agent's profiles and policy, and the chat's row"
    s = t.id("clock")
    t.ask("agent_profiles")
    t.ask("agent_profiles", set={"name": "Mine", "policy": {"sandbox": "read_only", "level": "none"}})
    t.ask("agent_profiles", set={"name": "Workspace", "policy": {"sandbox": "none", "level": "host_write"}})
    t.ask("agent_policy_set", session=s, profile="Mine")
    t.ask("agent_profiles", remove="Mine")
    t.ask("agent_policy_set", session=s, policy={"sandbox": "workspace", "level": "baude_read"})
    t.ask("agent_policy_set", session=s, profile="Gone")
    t.ask("agent_profiles", remove="Mine")
    t.ask("set_cwd", session=s, cwd="~")
    t.ask("access_explain", session=s)
    t.files("agent-profiles.json")
    _again(t)
    t.ask("agent_policy_set", session=s, profile=None)


def older(t):
    "the rules of a host from before operators become levels, once, and what they were is kept"
    for s in t.sides:
        s.end()
        (s.data / "access.json").write_text(json.dumps({"rules": {
            "shell": {"who": "chosen", "members": ["group:mine"]}, "access_write": {"who": "nobody"}, "spawn": {"who": "nobody"}, "manage": {"who": "nobody"},
            "providers": {"who": "nobody"}, "kube": {"who": "nobody"}, "docker_read": {"who": "nobody"}, "databases": {"who": "nobody"}}, "groups": {"mine": [LAPTOP.split(":")[1]]}}))
        s.start()
    t.conns = [s.first for s in t.sides]
    t.ask("access")
    t.files("access.json")
    t.files("access-before-operators.json")
    _again(t)
    t.ask("access", log=True)


def broken(t):
    "an access.json nobody can read is left as it is, and lets nobody in"
    # (ours alone: the reference build is from before Rust's was mended so, d564ac3)
    side = t.sides[1]
    side.end()
    (side.data / "access.json").write_text("{not json")
    side.start()
    said = side.first.ask({"op": "access"})
    if said["state"]["grants"] or (side.data / "access.json").read_text() != "{not json":
        t.bad.append(f"grants {said['state']['grants']}, the file {(side.data / 'access.json').read_text()[:80]!r}")
