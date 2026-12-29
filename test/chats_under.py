"""The mesh's `chats` and `archive_chats`, called by a Bot's agent on a rig of two hosts: python3 -I test/chats_under.py (BAUDE_DAEMON names our host)."""
import json, os, pathlib, sys, time
sys.path.insert(0, str(pathlib.Path(__file__).parent))
import rig

r = rig.Rig(f"under{os.getpid()}")
bad = []

def expect(ok, what):
    print("ok  " if ok else "BAD ", what, flush=True)
    if not ok: bad.append(what)

def result_in(x):
    """The tool_result in a line of the wire, its JSON strings looked through too."""
    if isinstance(x, str):
        if "tool_result" not in x: return None
        try: x = json.loads(x)
        except ValueError: return None
    if isinstance(x, dict):
        if x.get("type") == "tool_result": return x
        x = list(x.values())
    return next((y for y in map(result_in, x) if y), None) if isinstance(x, list) else None

def tool(which, session, name, given, seconds=60):
    """What a tool gave the agent of that chat, once its turn's over: parsed, or its error's words."""
    host = r.host(which)
    host.s.settimeout(seconds)
    host.ask("attach", session=session, live=True)
    host.heard.clear()
    host.ask("input", session=session, msg={"type": "user", "message": {"role": "user", "content": f"TOOL mesh {name} " + json.dumps(given)}})
    got, end = None, time.time() + seconds
    while time.time() < end:
        m = host.heard.pop(0) if host.heard else host.next()
        got = got or result_in(m)
        if got and '"num_turns' in json.dumps(m).replace("\\", ""): break
    host.close()
    text = got["content"] if isinstance(got["content"], str) else got["content"][0]["text"]
    try: return json.loads(text)
    except ValueError: return text

class Fresh:
    """A host asked over a connection of its own each time: one left unread is let go of."""
    def __init__(self, which): self.which = which
    def ask(self, *a, **k):
        h = r.host(self.which)
        try: return h.ask(*a, **k)
        finally: h.close()
    def chats(self):
        return {c["id"]: c for c in self.ask("subscribe", archived=True)["sessions"]}

try:
    r.up(owner=os.getpid())
    shop, attic = Fresh("workshop"), Fresh("attic")
    end = time.time() + 30
    while not any(m.get("name") == "Attic" for m in shop.ask("hello", client="test", version=1)["server"]["mesh"]["members"]) and time.time() < end: time.sleep(0.2)
    here, there = shop.chats(), attic.chats()
    bot = next(i for i, c in here.items() if (c.get("bot") or {}).get("name") == "Sorrel")
    plain = lambda all: [i for i, c in all.items() if not c.get("bot") and not c.get("archived") and not c.get("draft") and not c.get("spawned_by") and not c.get("fork_from") and c["state"] in ("idle", "stopped")]
    kid, grand, top = plain(here)[:3]
    far, deep = plain(there)[:2]
    host_id = shop.ask("hello", client="test", version=1)["server"]["id"]
    shop.ask("nest", session=kid, under=bot)
    shop.ask("nest", session=grand, under=kid)
    attic.ask("nest", session=far, under=bot, under_host=host_id)
    attic.ask("nest", session=deep, under=far)
    ids = lambda got: {c["id"] for c in got["chats"]}

    def nested(all):
        """Under the Bot by each chat's own word, however deep."""
        out, more = set(), {bot}
        while more:
            more = {i for i, c in all.items() if (c.get("spawned_by") if c.get("spawned_by") is not None else c.get("fork_from")) in more and i not in out and not c.get("archived") and not c.get("draft")}
            out |= more
        return out
    got = tool("workshop", bot, "chats", {"under": "me"})
    want = nested({**shop.chats(), **attic.chats()})
    expect({kid, grand, far, deep} <= ids(got), "its chats and theirs, on both hosts")
    expect(ids(got) == want and got["total"] == len(want) and "missed" not in got, f"no others: {len(ids(got))} of {len(want)}, missed {got.get('missed')}")
    row = next(c for c in got["chats"] if c["id"] == deep)
    expect(row["spawned_by"] == far and row["host"] and row["last_active"] > 0, f"each with its host, its parent and when: {row}")
    expect(ids(tool("workshop", bot, "chats", {"under": bot})) == want, "the same by its id")
    only = tool("workshop", bot, "chats", {"under": "me", "host": row["host"]})
    expect({far, deep} <= ids(only) and not {kid, grand} & ids(only), "one host's of them")
    shop.ask("nest", session=kid, under="")
    expect(not {kid, grand} & ids(tool("workshop", bot, "chats", {"under": "me"})), "one moved to the top is no longer under it, nor its own")
    shop.ask("nest", session=kid, under=bot)

    seen, offset, pages = [], 0, 0
    while offset is not None and pages < 60:
        page = tool("workshop", bot, "chats", {"limit": 7, "offset": offset})
        seen += [c["id"] for c in page["chats"]]; offset = page.get("next"); pages += 1
    live = {i for i, c in shop.chats().items() if not c.get("archived") and (c.get("bot") or not c.get("draft"))}
    expect(pages > 1 and len(seen) == len(set(seen)) == page["total"] and set(seen) == live, f"every one in {pages} pages: {len(seen)} of {len(live)}")

    done = tool("workshop", bot, "archive_chats", {"sessions": [grand, "nobody", deep]})["chats"]
    expect([c.get("archived") for c in done] == [True, None, True] and "no such chat" in done[1]["error"], f"two archived, one not: {done}")
    expect(shop.chats()[grand]["archived"] and attic.chats()[deep]["archived"], "each on its own host")
    after = ids(tool("workshop", bot, "chats", {"under": "me"}))
    expect(not {grand, deep} & after and {grand, deep} <= ids(tool("workshop", bot, "chats", {"under": "me", "archived": True})), "left out, unless asked for")
    tool("workshop", bot, "archive_chats", {"sessions": [deep], "archived": False})
    expect(not attic.chats()[deep].get("archived"), "taken out again")

    r.stop("attic")
    began = time.time()
    got = tool("workshop", bot, "chats", {"under": "me"}, 90)
    expect(kid in ids(got) and far not in ids(got) and len(got.get("missed") or []) == 1 and got["missed"][0]["error"], f"with one away, the rest, and which is missed ({time.time() - began:.0f} s): {got.get('missed')}")
finally:
    r.down()
sys.exit(1 if bad else 0)
