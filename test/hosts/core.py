"""The host itself: who connects, what it's told, its files, its end."""
import json

import host, rig

# Info's fields that other parts give, or that say where the program's from: a part takes its own out as it gives it.
NOT_YET = ["server." + f for f in ("models", "init", "behind", "update", "providers", "mesh", "notes", "edits", "telemetry", "front", "usage_alerts", "tool_names", "commit", "made", "checkout")]

# (how much memory each program takes: never the same)
NOT_YET.append("server.health.memory.host")


def hello(t):
    "what a host says of itself"
    t.ask("hello", client="test", version=1, but=NOT_YET)


def refused(t):
    "what isn't a request, and one that's wrong"
    t.ask("nonsense")
    t.ask("input")
    t.ask("rename", session=5)
    t.ask("restart_status")


def restarting(t):
    "a restart that's paused with none pending changes nothing; one freed, held by nothing, is gone through"
    t.ask("restart", do="pause")
    t.ask("restart_status")
    t.ask("restart", do="free")


def listing(t):
    "every chat as heads list it, archived ones when they're asked for"
    t.settled()
    t.ask("subscribe", but=NOT_YET)
    t.new().ask("subscribe", archived=True, but=NOT_YET)


def only_changes(t):
    "a head that takes changes is sent every chat once, then only one renamed and the id of one deleted"
    c = t.new()
    got = c.ask("subscribe", archived=True, changes=True, but=[*NOT_YET, "sessions"])
    if not got.get("sessions"):
        t.bad.append(f"no chats to begin with: {got}")
    [x.told(3) for x in c.conns]
    for op, chat, more, holds in (("rename", "clock", {"title": "Renamed"}, "changed"), ("delete", "scratch", {}, "gone")):
        t.ask(op, session=t.id(chat), **more)
        said = [[m for m in x.told(3) if m["op"] == "sessions"] for x in c.conns]
        t.eq(f"told of {op}", *([[y["id"] if isinstance(y, dict) else y for y in m.get(holds) or []] for m in x if m.get(holds)][:1] for x in said))
        for side, x in zip(t.sides, said):
            if any("sessions" in m for m in x) or not any(t.id(chat) in json.dumps(m.get(holds)) for m in x):
                t.bad.append(f"{side.name}, {op}: {json.dumps(x)[:300]}")


def quitting(t):
    "told to quit, it says so to everybody"
    t.new().ask("quit")
    t.told(2)


def counted(t):
    "with agents running, it says how many are left as each ends"
    c = t.new()
    for chat in ("clock", "bulbs"):
        c.ask("input", session=t.id(chat), msg={"type": "user", "message": {"role": "user", "content": "SILENT 60"}})
    [x.told(2) for x in c.conns]
    got = []
    for x in c.conns:
        x.send({"op": "quit"})
        got.append([m for m in x.told(4) if m.get("op") == "stopping"])
    for side, said in zip(t.sides, got):
        left = [m["left"] for m in said]
        if not said or left[0] != 2 or left != sorted(left, reverse=True) or left[-1] != 0 or any(m["procs"] != 2 for m in said):
            t.bad.append(f"{side.name}: {said}")
    t.eq("the first and the last", [got[0][0], got[0][-1]], [got[1][0], got[1][-1]])


def kept(t):
    "server.json and the folders' modes"
    t.files("server.json")
    t.modes("server.json", "sessions", ".")


def socket_gone(t):
    "its socket's file taken away: it listens there again, and those connected stay so"
    for x in t.sides:
        (x.root / "run/host.sock").unlink()
    for x, c in zip(t.sides, t.conns):
        rig.wait(lambda: (x.root / "run/host.sock").exists(), f"{x.name}'s socket again", 15)
        if host.Conn(x).ask({"op": "hello"}).get("op") != "hello" or c.ask({"op": "hello"}).get("op") != "hello":
            t.bad.append(f"{x.name}: no answer after its socket was made again")
