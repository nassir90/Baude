"""Bots: made, named anew and undone, their docs and memory, bookmarks; and the Inbox, what's asked there and answered."""
import base64, json, re, subprocess, time

HELLO = ["server"]              # (what a host says of itself is core's to compare)
PIXEL = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="


# What the chats' part doesn't give yet: what a chat's read was seen to.
NOT_YET = ["session.seen"]
# (a field of the operators' contract, which the reference is from before)
FOR = ["asks[].for_operator"]


def _same(t, what, ids, *got, but=()):
    """`ids`: an ask's on each host, said as one."""
    return t.eq(what, *(json.loads(json.dumps(g).replace(i, "the-ask")) for g, i in zip(got, ids)), but=but)


def _as(t, chat):
    """A connection of a chat's own tools."""
    n = t.new()
    n.ask("hello", client="mcp", but=HELLO, **{"as": t.id(chat)})
    return n


def _kept(t, under, but=()):
    """The files of a folder, git's own left out."""
    def read(side):
        out, top = {}, side.data / under
        for p in sorted([top] if top.is_file() else top.rglob("*")):
            if p.is_file() and ".git" not in p.parts:
                text = p.read_bytes().decode(errors="replace")
                try:
                    out[side.alike(str(p.relative_to(side.data)))] = json.loads(text)
                except ValueError:
                    out[side.alike(str(p.relative_to(side.data)))] = text
        return out
    return t.eq(f"{under}'s files", *map(read, t.sides), but=but)


def _history(side, folder):
    """What a Bot's docs' git has: each change's subject and the files it's of."""
    return subprocess.run(["git", "-C", str(side.data / folder), "log", "--format=%s", "--name-status"], capture_output=True, text=True).stdout


def _listed(t, *keys):
    """Each chat as it's listed, of these fields only."""
    got = [c.ask({"op": "subscribe", "archived": True}) for c in t.new().conns]
    t.eq("the listing", *({t.sides[0].alike(s["id"]): {k: s.get(k) for k in keys} for s in g["sessions"]} for g in got))


def listed(t):
    "whose each chat is, in the listing"
    _listed(t, "bot", "spawned_by", "bot_child_done", "working", "at_work", "delivery_hold")


def made(t):
    "a chat made a Bot, named anew, its picture changed and taken away, and it's no Bot any more"
    s = t.id("clock")
    t.ask("bot", but=NOT_YET, session=s, bot={"name": " Ada  Clock ", "picture": PIXEL})
    t.ask("bot_picture", session=s)
    t.ask("bot_picture", session=t.id("scratch"))
    t.ask("bot", but=NOT_YET, session=s, bot={"name": "Mina"})
    t.ask("bot", but=NOT_YET, session=s, bot={"name": "juniper"})
    t.ask("bot", but=NOT_YET, session=s, bot={"name": "juniper", "picture": ""})
    t.ask("bot", but=NOT_YET, session=s, bot={"name": "  "})
    t.ask("bot", but=NOT_YET, session=s, bot={"name": "x", "picture": "not base64!"})
    t.ask("bot", but=NOT_YET, session=s, bot={"name": 5})
    t.ask("bot", but=NOT_YET, session="99999999-2222-4333-8444-555555555555", bot={"name": "x"})
    _kept(t, "bots")
    # (where its transcript is: kept once it's been read, sooner or later)
    t.files(f"sessions/{s}.json", but=[f"sessions/{s}.json.path"])
    t.ask("bot", but=NOT_YET, session=s, bot=None)
    t.ask("bot", but=NOT_YET, session=s, bot=None)
    _listed(t, "bot")
    # (where its transcript is: kept once it's been read, sooner or later)
    t.files(f"sessions/{s}.json", but=[f"sessions/{s}.json.path"])


def documents(t):
    "a Bot's docs: listed, read, written, refused when they've changed, and looked through"
    s = t.id("juniper")
    t.ask("bot_docs", session=s, action="list")
    t.ask("bot_docs", session=s, action="read", path="Home.md")
    first = t.ask("bot_docs", session=s, action="write", path="lamps/Oil.md", text="# Oil\n\nTwo barrels.\n")
    t.ask("bot_docs", session=s, action="write", path="lamps/Oil.md", text="# Oil\n\nThree barrels.\n", was="# Oil\n\nTwo barrels.\n")
    t.ask("bot_docs", session=s, action="write", path="lamps/Oil.md", text="other", was="# Oil\n\nTwo barrels.\n")
    t.ask("bot_docs", session=s, action="read", path="lamps/Oil.md")
    t.ask("bot_docs", session=s, action="write", path="../out.md", text="x")
    t.ask("bot_docs", session=s, action="read", path="nothing.md")
    t.ask("bot_docs", session=s, action="write", path="lamps/Oil.txt", text="x")
    t.ask("bot_docs", session=s, action="list")
    # (its agent's own writing, still to be looked through)
    for side in t.sides:
        folder = next(p for p in (side.data / "bots").iterdir() if p.name == "Juniper")
        (folder / "docs/lamps/Oil.md").write_text("# Oil\n\nFour barrels, by the wall.\n")
        (folder / "docs/New.md").write_text("new\n")
    seen = [c.ask({"op": "bot_docs", "session": s, "action": "list"}) for c in t.conns]
    t.eq("listed, with what its agent wrote", *seen)
    t.ask("bot_docs", session=s, action="read", path="lamps/Oil.md", review=True)
    t.ask("bot_docs", session=s, action="review", path="lamps/Oil.md", decision=True)
    t.ask("bot_docs", session=s, action="review", path="New.md", decision=False)
    t.ask("bot_docs", session=s, action="list")
    t.ask("bot_docs", session=t.id("clock"), action="list")
    t.ask("bot_docs", session=s, action="nonsense")
    _kept(t, "bots/Juniper", but=[])
    t.eq("their history", *(_history(x, "bots/Juniper") for x in t.sides))


def remembered(t):
    "a Bot's memory: read, written, seen, and refused when its agent's changed it"
    s = t.id("fern")
    got = t.ask("memory", session=s)
    t.ask("memory", session=s, text="Likes shade.\n")
    t.ask("memory", session=s)
    t.ask("memory", session=s, seen="Likes shade.\n")
    t.ask("memory", session=s, text="Likes sun.\n", base_mtime=1.5)
    t.ask("memory", session=s, text="x" * 200000)
    t.ask("memory", session=t.id("clock"))
    _kept(t, "bots/Fern")


def bookmarked(t):
    "bookmarks kept in a Bot's memory"
    for s in (t.id("fern"), t.id("clock")):
        t.ask("bookmarks", session=s)
        t.ask("bookmark_add", session=s, quote="Two  barrels\nby the wall", note="Order more", title="Oil", source_label="Clock", source_link=f"chat:{t.id('clock')}")
        t.ask("bookmark_add", session=s, quote="", note="")
        t.ask("bookmark_add", session=s, note="Only a note")
        t.ask("bookmarks", session=s)
    _kept(t, "bots/Fern")


def shared(t):
    "the Shared notebook, laid out and answered as a Bot's docs are"
    t.ask("bot_docs", session="shared", action="list")
    t.ask("bot_docs", session="shared", action="write", path="Tides.md", text="High at six.\n")
    t.ask("bot_docs", session="shared", action="read", path="Tides.md")
    t.ask("bot_docs", session="shared", action="list")
    t.ask("memory", session="shared")


def asked(t):
    "the Inbox as it's listed, open and gone by, and its pictures"
    got = t.ask("inbox", but=FOR)
    for a in got["asks"]:
        for v in a["versions"]:
            for p in v.get("pictures") or []:
                t.ask("inbox_picture", ask=a["id"], version=v["n"], name=p["name"])
    t.ask("inbox_picture", ask="nothing", version=1, name="x")


def raised(t):
    "a chat's own tools ask, change what they asked and take it back; nobody else's may"
    own, other = _as(t, "clock"), _as(t, "scratch")
    s = t.id("clock")
    but = ["ask"]
    a = [c.ask({"op": "inbox_raise", "session": s, "title": "Oil the lamp?", "body": "It's **dry**.", "buttons": [{"label": "Oil it", "style": "primary"}, {"label": "Leave it"}],
                "form": [{"name": "drops", "type": "number", "default": 3, "min": 1}, {"name": "why", "type": "text", "label": "Why"}], "pictures": [{"name": "lamp.png", "data": PIXEL}]}) for c in own.conns]
    if any("ask" not in x for x in a):
        raise ValueError(f"not asked: {a}")
    ids = [x["ask"] for x in a]
    _same(t, "inbox_raise", ids, *a)
    both = lambda c, op, **more: _same(t, op, ids, *(x.ask({"op": op, "ask": i, **more}) for x, i in zip(c.conns, ids)))
    both(other, "inbox_revise", body="mine")
    both(t, "inbox_revise", body="mine")
    both(own, "inbox_revise", body="Drier still.", buttons=[{"label": "Oil it now"}])
    both(own, "inbox_wait", timeout=0.2)
    both(own, "inbox_revise", buttons=[])
    both(t, "inbox_press", button=4)
    both(t, "inbox_press", button=0, values={"drops": 0})
    both(t, "inbox_press", button=0, values={"drops": "many"})
    both(own, "inbox_withdraw", session=s)
    both(own, "inbox_withdraw", session=s)
    both(t, "inbox_press", button=0)
    for bad in ({"body": ""}, {"body": "x", "buttons": "no"}, {"body": "x", "buttons": [{"label": ""}]}, {"body": "x", "buttons": [{"label": "a"}], "pictures": [{"name": "../x", "data": PIXEL}]},
                {"body": "x", "buttons": [{"label": "a"}], "pictures": [{"name": "x.png", "data": "aGk="}]}, {"body": "x", "buttons": [{"label": "a"}], "form": [{"name": "a b", "type": "text"}]}):
        own.ask("inbox_raise", session=s, **{"buttons": [{"label": "a"}], **bad})
    t.ask("inbox_raise", session=s, body="x", buttons=[{"label": "a"}])
    _inbox(t, ids)


def _inbox(t, *ids):
    """The Inbox as it's listed now and as it's kept; `ids`: the asks made in this check, a pair for each."""
    def read(side, c, k):
        got = json.dumps([c.ask({"op": "inbox"})["asks"], json.loads((side.data / "inbox/asks.json").read_text())])
        for n, pair in enumerate(ids):
            got = got.replace(pair[k], f"ask-{n}")
        listed, kept = json.loads(got)
        # (kept in the order of their ids, which are each host's own)
        return {"listed": listed, "kept": sorted(kept["asks"], key=lambda a: a["id"])}
    t.eq("the Inbox", *(read(x, c, k) for k, (x, c) in enumerate(zip(t.sides, t.conns))), but=["listed[].for_operator", "kept[].for_operator", "listed[].question", "kept[].question"])


def _raise(t, chat="clock"):
    own = _as(t, chat)
    a = [c.ask({"op": "inbox_raise", "session": t.id(chat), "title": "Oil the lamp?", "body": "It's dry.", "buttons": [{"label": "Oil it"}, {"label": "Leave it"}], "form": [{"name": "drops", "type": "number", "default": 3}]}) for c in own.conns]
    return own, [x["ask"] for x in a]


def drafted(t):
    "what's written under an ask and not sent yet is kept, and stays when its chat is archived and brought back"
    _, ids = _raise(t)
    two = lambda op, **more: _same(t, op, ids, *(x.ask({"op": op, "ask": i, **more}) for x, i in zip(t.conns, ids)))
    two("draft_save", text="Not yet, ", epoch=1)
    two("draft_save", text="Not yet, wait", epoch=2)
    two("draft_save", text="old", epoch=1)
    _inbox(t, ids)
    for op in ("archive", "unarchive"):
        t.ask(op, session=t.id("clock"))
        _inbox(t, ids)
        for side, c in zip(t.sides, t.conns):
            if not any((a.get("draft") or {}).get("text") == "Not yet, wait" for a in c.ask({"op": "inbox"})["asks"]):
                t.bad.append(f"{side.name}: what was written is gone once its chat is {op}d")


def answered(t):
    "an ask answered by a button, in words, or let go: what its asker's told and what's kept"
    made = []
    for how in ({"op": "inbox_press", "button": 1, "values": {"drops": 5}}, {"op": "inbox_say", "text": "Ask Ada.", "id": "11111111-2222-4333-8444-666666666666"}, {"op": "inbox_dismiss"}, {"op": "inbox_dismiss", "quiet": True}):
        own, ids = _raise(t)
        made.append(ids)
        waits = [c.send({"op": "inbox_wait", "ask": i, "timeout": 8}) for c, i in zip(own.conns, ids)]
        _same(t, how["op"], ids, *(c.ask({**how, "ask": i}) for c, i in zip(t.conns, ids)))
        _same(t, f"{how['op']}, as its asker's told", ids, *([m for m in c.told(1) if m.get("req")] for c in own.conns))
        _same(t, f"{how['op']} again", ids, *(c.ask({**how, "ask": i}) for c, i in zip(t.conns, ids)))
    _inbox(t, *made)


def threaded(t):
    "words under an ask, with a picture; its asker's reply there, with new buttons; a comment sent it at once"
    own, ids = _raise(t)
    said = "11111111-2222-4333-8444-7777777777%02d"
    two = lambda c, op, **more: _same(t, op, ids, *(x.ask({"op": op, "ask": i, **more}) for x, i in zip(c.conns, ids)))
    two(own, "inbox_thread_reply", text="Before anybody wrote")
    two(t, "inbox_say", text="Which lamp?", id=said % 1, attachments=[{"name": "lamp.png", "mime": "image/png", "data": PIXEL}])
    two(t, "inbox_say", text="Which lamp?", id=said % 1)
    two(t, "inbox_say", text="", id=said % 2)
    two(t, "inbox_send_now", comment=said % 1)
    two(t, "inbox_send_now", comment=said % 9)
    two(own, "inbox_thread_reply", text="The one by the stairs.")
    two(own, "inbox_thread_reply", text="")
    two(own, "inbox_revise", buttons=[{"label": "The stairs' one"}])
    two(t, "inbox_press", button=0)
    _inbox(t, ids)


def routed(t):
    "an ask sent on to another Bot to answer, and back to its person"
    _, ids = _raise(t)
    two = lambda op, **more: _same(t, op, ids, *(x.ask({"op": op, "ask": i, **more}) for x, i in zip(t.conns, ids)))
    two("inbox_route", bot=t.id("clock"))
    two("inbox_route", bot="99999999-2222-4333-8444-555555555555")
    two("inbox_route", bot=t.id("fern"), note="You know the lamps.")
    two("inbox_route", bot=None)
    _inbox(t, ids)


def proposed(t):
    "ours: a model asked what it would answer in its person's place, in a chat nobody's listed: what it said is its proposal"
    # (the reference looks for the connection of a start of its own, there is none, and it ends: sessions.rs 528)
    c, s = t.conns[1], t.id("clock")
    own = _as(t, "clock").conns[1]
    ask = own.ask({"op": "inbox_raise", "session": s, "title": "Oil the lamp?", "body": "It's dry.", "buttons": [{"label": "Oil it"}, {"label": "Leave it"}]})["ask"]
    now = lambda: next(a for a in c.ask({"op": "inbox"})["asks"] if a["id"] == ask)
    before = {x["id"] for x in t.new().conns[1].ask({"op": "subscribe", "archived": True})["sessions"]}
    got = c.ask({"op": "inbox_route", "ask": ask, "model": "claude-opus-5-6", "effort": "low"})
    t.eq("asked", got.get("error"), None)
    end = time.time() + 20
    while (now().get("proposal") or {}).get("status") == "answering" and time.time() < end:
        time.sleep(0.2)
    p = now()["proposal"]
    # (the stand-in's answer names no button)
    t.eq("its proposal", {"model": p["model"], "status": p["status"], "said": "side answer" == p.get("text")}, {"model": "claude-opus-5-6", "status": "failed", "said": True})
    t.eq("the ask waits on", now()["status"], "waiting")
    t.eq("no chat's listed for it", {x["id"] for x in t.new().conns[1].ask({"op": "subscribe", "archived": True})["sessions"]} - before, set())
    no = c.ask({"op": "inbox_route", "ask": ask, "model": "apple"})
    t.eq("one that can't be run here", no.get("error") or no, f"{no.get('error', '').split(' can')[0]} can't run apple: it, or its program, isn't here")


def questioned(t):
    "an agent's questions of its person are an ask too: answered in the Inbox its turn goes on, answered in the chat the ask's over"
    s, ids, had = t.id("scratch"), [], []
    asks = lambda c: {a["id"]: a for a in c.ask({"op": "inbox"})["asks"]}
    t.ask("attach", session=s, live=True, but=NOT_YET)
    for how in ("inbox", "chat"):
        had = [set(asks(c)) for c in t.conns]
        t.ask("input", session=s, msg={"type": "user", "message": {"role": "user", "content": "QUESTION"}})
        came = [_heard(c, "control_request") for c in t.conns]
        made = [[a for i, a in asks(c).items() if i not in h] for c, h in zip(t.conns, had)]
        if [len(m) for m in made] != [1, 1]:
            raise ValueError(f"not one ask each: {made}")
        ids.append([m[0]["id"] for m in made])
        _same(t, f"the ask, for {how}", ids[-1], *(m[0] for m in made), but=["for_operator", "question"])
        if how == "inbox":
            _same(t, "inbox_press, its questions", ids[-1], *(c.ask({"op": "inbox_press", "ask": i, "button": 0, "values": _firsts(m[0])}) for c, i, m in zip(t.conns, ids[-1], made)))
        else:
            for c, m in zip(t.conns, came):
                asked = m["request"]["input"]
                c.ask({"op": "input", "session": s, "msg": {"type": "control_response", "response": {"subtype": "success", "request_id": m["request_id"], "response": {
                    "behavior": "allow", "updatedInput": {**asked, "answers": {q["question"]: q["options"][0]["label"] for q in asked["questions"]}}}}}})
        for c in t.conns:
            _heard(c, "result")
    _inbox(t, *ids)


def _heard(c, kind, seconds=20):
    """The first message of a kind its agent says from now."""
    end = time.time() + seconds
    while time.time() < end:
        for m in c.told(0.25):
            if m.get("msg", {}).get("type") == kind:
                return m["msg"]
    raise ValueError(f"{c.side.name}: no {kind} in {seconds} s")


def _firsts(ask):
    """The first choice of each field of its form."""
    return {f["name"]: (f["options"][0] if not isinstance(f["options"][0], dict) else f["options"][0].get("value", f["options"][0].get("label"))) for f in ask["versions"][-1].get("form") or [] if f.get("options")}
