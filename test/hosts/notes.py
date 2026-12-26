"""Record's notebooks as a host gives them to another's Record, Bots' docs among them; the edits proposed to their pages."""
import json, re, socket, threading

BOOKS = {"theme": {"size": 1.50}, "records": [
    {"id": "n1", "name": "Field  Notes", "created": 12.0, "folders": [], "messages": [{"proposals": [{"id": "old1", "page": "Home", "old": "two", "new": "2", "start": 4, "status": "pending", "t": 99.5}]}],
     "pages": {"Home": "one\ntwo\nthree\n", "Ideas:Old": "a — \"b\"\tc\u0007\b", "Ideas:New one": ""}},
    {"name": "no id"}, {"id": "n2", "glossary": "from before pages"}], "meta": {"messages": [{"proposals": [{"id": 7, "notebook": "n1", "page": "Home", "old": "", "new": "end", "status": "pending", "t": 100}]}]}}
# When and how big edits.json is, on each host.
STAMP = ["stamp"]


def _store(t, books=BOOKS):
    for x in t.sides:
        d = x.root / "data/record"
        d.mkdir(parents=True, exist_ok=True)
        (d / "records.json").write_text(json.dumps(books))


def _kept(t, what):
    """Record's store as it is on both."""
    def read(x):
        d = x.root / "data/record"
        names = [re.sub(r"\d{8}-\d{6}", "WHEN", str(p.relative_to(d))) for p in sorted(d.rglob("*")) if p.is_file()]
        return {"names": names, **{n: json.loads((d / n).read_text()) for n in ("records.json", "edits.json") if (d / n).exists()}}
    got = [read(x) for x in t.sides]
    return _alike(t, f"{what}: the store", *got)


def _alike(t, what, *got, but=()):
    """The ids each host made for its edits said as one: in the order they're met."""
    out = []
    for g in got:
        met = {}
        out.append(json.loads(re.sub(r'(?<=")([0-9a-f]{10})(?=\\?")', lambda m: f'edit-{met.setdefault(m[1], len(met) + 1)}', json.dumps(g))))
    return t.eq(what, *out, but=but)


def _ask(t, op, **more):
    """`more`: a value for both, or one a host (a list of two in a tuple)."""
    got = [c.ask({"op": op, **{k: v[i] if isinstance(v, tuple) else v for k, v in more.items()}}) for i, c in enumerate(t.conns)]
    _alike(t, op, *got, but=STAMP)
    return got


def listed(t):
    "notebooks listed, with Bots' docs and the Shared notebook; not those the asker has as they are"
    t.ask("notes")
    _store(t)
    t.ask("bot_docs", session=t.id("juniper"), action="write", path="lamps/Oil.md", text="# Oil\n\n“Two” barrels.\n")
    t.ask("bot_docs", session="shared", action="write", path="Ship.md", text="ship it")
    got = t.ask("notes")
    t.ask("notes", have={"n1": "not this", "n2": "0" * 16})
    # (a digest each of the two works out alone, and the other knows its own by)
    import hashlib
    have = {b["id"]: hashlib.sha1(json.dumps({"id": b["id"], "name": b["name"], "pages": b["pages"]}, ensure_ascii=False, sort_keys=True).encode()).hexdigest()[:16] for b in got["notebooks"]}
    left = t.ask("notes", have=have)
    t.eq("nothing left to send", [], left["notebooks"])
    _kept(t, "listed")
    for x in t.sides:
        (x.root / "data/record/records.json").write_text("{not json")
    t.ask("notes", but=["error"])
    t.ask("edits", but=["error"])


def written(t):
    "notebooks changed from elsewhere: put together with what's here, made, taken away; a page's edits moved with it"
    _store(t)
    _ask(t, "edits")
    t.ask("notes", action="write", changes=[
        {"id": "n1", "name": "Notes", "pages": {"Home": "one\ntwo\nTHREE\n", "Ideas:Old": None, "Ideas:New one": None, "Added": "x"}, "was": {"Home": "ONE\ntwo\nthree\n", "Ideas:New one": "was something"}},
        {"id": "n9", "new": True, "name": "Fresh", "pages": {"Home": "hi"}}, {"id": "n2", "drop": True}, {"id": "nobody", "name": "x"}, {"id": "gone", "drop": True}], moved={"n1": {"Home": "Added"}})
    _kept(t, "written")
    _ask(t, "edits", all=True)
    t.ask("notes", action="write", changes=[{"id": "n1", "name": "Notes"}])
    t.ask("notes", action="write", changes=[])
    t.ask("notes", action="write", changes=[{"id": "", "name": "x"}])
    _kept(t, "written again")


def docs(t):
    "a Bot's docs changed as a notebook: whole or not at all"
    s = "bot:" + t.id("juniper")
    t.ask("bot_docs", session=t.id("juniper"), action="write", path="Plan.md", text="ONE\ntwo\nthree")
    for change in ({"pages": {"Extra": "new", "Plan": "other\ntwo\nthree"}, "was": {"Plan": "one\ntwo\nthree"}}, {"pages": {"Extra:Deep": "new", "Plan": "one\ntwo\nTHREE"}, "was": {"Plan": "one\ntwo\nthree"}},
                   {"pages": {"Plan": None}, "was": {"Plan": "old"}}, {"pages": {"Plan": None}, "was": {"Plan": "ONE\ntwo\nTHREE"}}, {"pages": {"Home": None}}, {"pages": {"../out": "x"}}):
        t.ask("notes", action="write", changes=[{"id": s, **change}, {"id": "bot:nobody", "pages": {"Home": "x"}}, {"id": "bot:" + t.id("clock"), "pages": {"Home": "x"}}])
        t.ask("notes")
    t.ask("notes", action="write", changes=[{"id": "bot:shared", "pages": {"Home": "for all"}}])
    t.ask("bot_docs", session="shared", action="read", path="Home.md")


def handed(t):
    "changes are the running Record's to make, if one is"
    _store(t)
    for says in (b"notes", b"no", b""):
        heard = []
        for x in t.sides:
            at = x.root / "data/record/record.sock"
            at.unlink(missing_ok=True)
            x.record = s = socket.socket(socket.AF_UNIX)
            s.bind(str(at))
            s.listen(1)
            s.settimeout(15)

            def record(s=s, says=says):
                c, _ = s.accept()
                with c, c.makefile("rb") as f:
                    heard.append(json.loads(f.readline()))
                    c.sendall(says)
            x.thread = threading.Thread(target=record, daemon=True)
            x.thread.start()
        t.ask("notes", action="write", changes=[{"id": "n1", "name": "Named there", "pages": {"Home": None}}])
        for x in t.sides:
            x.thread.join(15)
            x.record.close()
        t.eq("what Record's told", *(heard if len(heard) == 2 else [heard, 2]))
    # (its socket's still there, and nobody's at it)
    t.ask("notes", action="write", changes=[{"id": "n1", "name": "Named here"}])


def proposed(t):
    "edits proposed, revised, taken back, decided; where each goes, and those it takes in"
    _store(t)
    last = lambda got: tuple(g.get("edit", {}).get("id", "") for g in got)
    for more in ({"old_text": "one", "new_text": "1"}, {"old_text": "nowhere", "new_text": "1"}, {"old_text": "e", "new_text": "E"}, {"old_text": "e", "new_text": "E", "near": 11}, {"old_text": " three ", "new_text": "3"},
                 {"old_text": "1\ntwo", "new_text": "1 and two"}, {"new_text": "more"}, {"old_text": "2", "new_text": "2"}, {"old_text": "one", "new_text": "uno"}):
        got = _ask(t, "edit_propose", notebook="field notes", page="home", by="  Ada   of the lamps ", **more)
        _ask(t, "edits", notebook="n1")
    _ask(t, "edit_propose", notebook="nowhere", page="Home", new_text="x", by="Ada")
    _ask(t, "edit_propose", notebook="n1", page="Nothing", new_text="x", by="Ada")
    mine = last(_ask(t, "edit_propose", notebook="n1", page="old", old_text="b", new_text="B", by=""))
    _ask(t, "edit_revise", notebook="n1", id=mine, new_text="BB", by="Mina")
    _ask(t, "edit_revise", notebook="n1", id=mine, new_text="A", old_text="a —", by="Mina")
    _ask(t, "edit_revise", notebook="n1", id=mine, new_text="A", old_text="nothing", by="Mina")
    _ask(t, "edit_revise", notebook="n1", id=mine, new_text="a —", by="Mina")
    _ask(t, "edit_revise", notebook="n1", id=mine, new_text="late", by="Mina")
    one, two = (last(_ask(t, "edit_propose", notebook="n1", page="new one", new_text=x, by="Ada")) for x in ("first", "second"))
    _ask(t, "edit_decide", notebook="n1", id=one, accept=True)
    _ask(t, "edit_decide", notebook="n1", id=two, accept=False)
    _ask(t, "edit_withdraw", notebook="n1", id=two)
    _ask(t, "edit_adopt", edits=[{"id": "meta1", "notebook": "n1", "page": "Home", "old": "x", "new": "y", "status": "pending"}, {"id": "meta1", "notebook": "n1", "page": "Home", "old": "", "new": "", "status": "pending"},
                                 {"id": "meta2", "notebook": "zz", "page": "Home", "old": "", "new": "", "status": "pending"}])
    _ask(t, "edits", all=True)
    _ask(t, "edits", page="Home")
    _ask(t, "edits", notebook="n1", page="Home", all=True)
    _kept(t, "proposed")
