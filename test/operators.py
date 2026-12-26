"""Several people on a rig, till a host of its own can have them: a program between the app and the rig's hosts that adds them to what the
hosts say, and answers what's asked of them (test/access_model.py). The rest goes through as it is.

    with Together(rig) as t:
        p = Desktop(rig, **t.app("Ada"))               # an app of Ada's, on Workshop; t.app("Sam") one of Sam's, on Attic
        t.says("Sam", "together", "Shall we?")         # a message of theirs, from an app that isn't here
        t.here("Sam", "together", typing=True)         # they have it in front, till t.away("Sam")

Not using it is a host of before there were operators: the app as it is today.
"""
import asyncio, contextlib, json, os, pathlib, re, socket, sys, time, uuid

HERE = pathlib.Path(__file__).resolve().parent
sys.path[:0] = [str(HERE)]
from people import ADA, SAM, MINA, PEOPLE, by_name, head
from access_model import A, Access

OWNER = {"workshop": ADA, "attic": SAM}
HOME = {"Ada": "workshop", "Sam": "attic", "Mina": "workshop"}
TYPING_S = 6


def shown(people):
    return [{k: v for k, v in p.items() if k != "bytes"} for p in people]


class Together:
    """A rig's people, from the test's side."""

    def __init__(self, rig):
        self.rig = rig

    def __enter__(self):
        import subprocess, rig as rigs
        r = self.rig
        for who in HOME:
            (r.root / who.lower()).mkdir(exist_ok=True)
        with open(r.root / "people.log", "a") as log:
            p = subprocess.Popen(list(map(str, rigs.boxed(r.root, [sys.executable, "-I", HERE / "operators.py", "_serve", r.root, json.dumps(r.ids)]))),
                                 cwd=r.root, env={**os.environ, "BAUDE_RIG": str(r.root)}, stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True)
        r.d["pids"]["people"] = [p.pid, rigs.born(p.pid)]
        r.save()
        rigs.wait(lambda: self.do("ping"), "the people")
        return self

    def __exit__(self, *_):
        self.rig.stop("people")
        self.rig.save()

    def app(self, who="Ada", **more):
        """What an app of theirs is started with: Desktop(rig, **t.app("Sam"))."""
        return {"name": who.lower(), "host": HOME[who], "env": {"BAUDE_RUNTIME_DIR": str(self.rig.root / who.lower())}, **more}

    def do(self, what, **more):
        with socket.socket(socket.AF_UNIX) as s:
            s.settimeout(10)
            s.connect(str(self.rig.root / "people.sock"))
            s.sendall(json.dumps({"do": what, **more}).encode() + b"\n")
            return json.loads(s.makefile("rb").readline())

    def at(self, chat):
        """(host, session) of a chat by its key in heavy.py, or by its id."""
        return ("attic" if chat.startswith("attic/") else "workshop"), self.rig.ids.get(chat, chat)

    def here(self, who, chat=None, typing=False, since=None):
        host, session = self.at(chat) if chat else ("workshop", None)
        return self.do("here", who=who, host=host, session=session, typing=typing, since=since)

    def away(self, who):
        return self.do("away", who=who)

    def says(self, who, chat, text):
        """Sent by them from elsewhere; the message's uuid."""
        host, session = self.at(chat)
        u, p = str(uuid.uuid4()), by_name(who)
        self.do("said", who=who, host=host, session=session, uuid=u)
        theirs = self.do("starter", host=host, session=session)["id"]
        owner = next(x for x in PEOPLE if x["id"] == theirs)
        h = self.rig.host(host)
        try:
            h.ask("input", session=session, msg={"type": "user", "uuid": u, "message": {"role": "user", "content": ("" if theirs == p["id"] else head(p, owner)) + text}})
        finally:
            h.close()
        return u

    def queues(self, who, chat, text):
        """Queued by them behind the turn that's going on."""
        host, session = self.at(chat)
        p = by_name(who)
        h = self.rig.host(host)
        try:
            i = str(uuid.uuid4())
            self.do("said", who=who, host=host, session=session, uuid=i)
            h.ask("queue", session=session, add=[{"id": i, "text": text, "content": head(p, OWNER[host]) + text}])
            return i
        finally:
            h.close()

    def answers(self, who, ask, op="inbox_press", host="workshop", **how):
        """An ask answered by them from elsewhere: a button's `button`, or op="inbox_dismiss"."""
        self.do("answered", who=who, ask=ask)
        h = self.rig.host(host)
        try:
            return h.ask(op, ask=ask, **how)
        finally:
            h.close()

    def lend(self, who, chat, share, only=False):
        """What they may do in a chat (none, read, ask, write), whatever their level on its host."""
        host, session = self.at(chat)
        return self.do("lend", who=who, host=host, session=session, share=share, only=only)

    def level(self, who, host, level):
        return self.do("level", who=who, host=host, level=level)

    def told(self, who="Ada"):
        """The last presence each host was told by an app of theirs: {host: {session, typing}}."""
        return self.do("told", who=who)["told"]


# ---- the program between

class Between:
    def __init__(self, root, ids):
        self.root, self.ids = root, ids
        self.access = {h: Access(PEOPLE, OWNER[h]["id"], h.title()) for h in OWNER}
        self.lines, self.pretended, self.senders, self.host_ids = set(), {}, {}, {}
        if "sams" in ids:
            self.access["workshop"].starters[ids["sams"]] = SAM["id"]
        self.lent, self.answered = {}, {}

    # What somebody may do in a chat, and whose it is.
    def share(self, host, who, session):
        given = self.lent.get((host, who, session))
        return given or self.access[host].share(who, session)

    def starter(self, host, session):
        return self.access[host].starters.get(session, OWNER[host]["id"])

    # What the hosts say, with the people in it.
    def info(self, host, s):
        self.host_ids[s.get("id")] = host
        s["operator"] = OWNER[host]["id"]
        mesh = s.setdefault("mesh", {})
        mesh["operators"] = shown(PEOPLE)
        for m in mesh.get("members") or []:
            h = str(m.get("name") or m.get("id")).lower()
            m["operator"] = OWNER[h]["id"] if h in OWNER else None
            if h in OWNER:
                self.host_ids[m.get("id")] = h      # (known before an app's first relay to it, whose line would be taken for the first host's)

    def session(self, line, s):
        host, i, a = line.host, s.get("id"), self.access[line.host]
        a.titles[i] = s.get("title") or ""
        if s.get("sandbox"):
            a.sandboxed[i] = s["sandbox"]
        p = a.policy(i)
        s.update(operator=self.starter(host, i), shares=a.shares.get(i, []), can=self.share(host, line.who, i), senders=len(self.senders.get((host, i), {})), profile=p.get("profile"), policy=p.get("policy"), sandbox=a.sandbox(i))

    def told(self, line, m):
        """A host's line, to an app."""
        ask = line.asked.pop(m.get("req"), None) if m.get("req") else None
        if m.get("op") == "relayed":
            line.host = line.next or line.host
        if isinstance(m.get("server"), dict):
            self.info(line.host, m["server"])
        for k in ("sessions", "changed"):
            if isinstance(m.get(k), list):
                for s in m[k]:
                    if isinstance(s, dict) and s.get("id"):
                        self.session(line, s)
                m[k] = [s for s in m[k] if not isinstance(s, dict) or s.get("can") != "none"]
        if isinstance(m.get("session"), dict) and m["session"].get("id"):
            self.session(line, m["session"])
        for a in [m["ask"]] if isinstance(m.get("ask"), dict) else m["asks"] if isinstance(m.get("asks"), list) else []:
            if isinstance(a, dict) and isinstance(a.get("answer"), dict) and not a["answer"].get("by") and a.get("id") in self.answered:
                a["answer"]["operator"] = self.answered[a["id"]]
        if ask and ask.get("op") == "senders":
            held = self.senders.get((line.host, ask["session"]), {})
            m = {"op": "senders", "req": m["req"], "session": ask["session"], "senders": {**(m.get("senders") or {}), **held}, "rev": len(held)}
        elif ask:
            m = self.access[line.host].amend(ask, m, line.who)
        return m

    def asked(self, line, m):
        """An app's line: what goes on to the host, or None and what it's answered with."""
        op, host, a = m.get("op"), line.host, self.access[line.host]
        if op == "relay":
            line.next = "attic" if "attic" in self.of(m.get("to")) else "workshop"
        if op == "presence_set":
            line.at, line.typed = m.get("session"), time.time() if m.get("typing") else 0
            line.since = line.since if line.at == line.was else time.time()
            line.was = line.at
            self.spread(host)
            return None, None
        got = a.answer(m, line.who)
        if got is not None:
            if m.get("req") is not None:
                got["req"] = m["req"]
            if op in ("access_set", "agent_policy_set", "operator_set"):
                asyncio.get_running_loop().call_soon(self.again)
            return None, got
        no = lambda why: (None, {"op": "error", "req": m.get("req"), "error": why, "code": "access_denied"})
        if op == "start" and not (m.get("ephemeral") and m.get("fork_from")) and a.level(line.who) not in ("baude_write", "host_write"):
            return no(A("needs", A("level_baude_write"), host.title()))
        if op in ("input", "queue") and m.get("session") in line.known and self.share(host, line.who, m["session"]) != "write":
            return no(A("share_read"))
        if op in ("inbox_press", "inbox_dismiss", "inbox_say") and m.get("ask"):
            self.answered[m["ask"]] = line.who
        if op == "input" and isinstance(m.get("msg"), dict) and m["msg"].get("type") == "user" and m["msg"].get("uuid"):
            self.note(host, m["session"], m["msg"]["uuid"], line.who)
            theirs = self.starter(host, m["session"])
            if theirs != line.who:
                h, c = head(self.person(line.who), self.person(theirs)), m["msg"]["message"]
                if isinstance(c["content"], str):
                    c["content"] = h + c["content"]
                else:
                    t = next((b for b in c["content"] if b.get("type") == "text"), None)
                    if t:
                        t["text"] = h + t["text"]
        if m.get("req") is not None:
            line.asked[m["req"]] = m
        return m, None

    def of(self, i):
        return self.host_ids.get(i) or str(i).lower()

    def person(self, i):
        return next(p for p in PEOPLE if p["id"] == i)

    def note(self, host, session, u, who):
        self.senders.setdefault((host, session), {})[u] = {"kind": "operator", "name": self.person(who)["name"], "operator": who}

    # Who's here.
    def people(self, line):
        out = []
        for l in self.lines:
            if l.host == line.host and l.at and l is not line:
                out.append({"operator": l.who, "member": self.person(l.who)["machines"][0], "client": "baude", "session": l.at, "typing": time.time() - l.typed < TYPING_S, "since": l.since, "name": self.person(l.who)["name"]})
        for who, x in self.pretended.items():
            if x["host"] == line.host:
                p = by_name(who)
                out.append({"operator": p["id"], "member": p["machines"][0], "client": "baude", "session": x["session"], "typing": x["typing"], "since": x["since"], "name": who})
        return [p for p in out if not p["session"] or self.share(line.host, line.who, p["session"]) != "none"]

    def spread(self, host=None):
        for l in list(self.lines):
            if l.host == (host or l.host) and l.listening:
                now = self.people(l)
                if now != l.said:
                    l.said = now
                    l.write({"op": "presence", "people": now})

    def again(self):
        """Every app is told its chats anew: whose they are or what may be done with them has changed."""
        for l in self.lines:
            for s in l.known.values():
                self.session(l, s)
            changed = [s for s in l.known.values() if s.get("can") != "none"]
            if l.listening and changed:
                l.write({"op": "sessions", "changed": changed, "gone": [i for i, s in l.known.items() if s.get("can") == "none"]})

    async def carry(self, who, read, write):
        line = Line(who, HOME[self.person(who)["name"]], write)
        try:
            r2, w2 = await asyncio.open_unix_connection(str(self.root / ("run" if line.host == "workshop" else "attic/run") / "host.sock"), limit=1 << 28)
        except OSError:
            return write.transport.abort()
        self.lines.add(line)

        async def up():
            while data := await read.readline():
                m = json.loads(data)
                go, back = self.asked(line, m)
                if back:
                    line.write(back)
                if go:
                    w2.write(json.dumps(go).encode() + b"\n")
                    await w2.drain()

        async def down():
            while data := await r2.readline():
                m = self.told(line, json.loads(data))
                for s in (m.get("sessions") or []) + (m.get("changed") or []) if m.get("op") == "sessions" else []:
                    line.known[s["id"]] = s
                line.write(m)
                if m.get("op") == "sessions" and not line.listening:
                    line.listening = True
                    self.spread(line.host)
                await write.drain()
        jobs = [asyncio.create_task(up()), asyncio.create_task(down())]
        try:
            done, _ = await asyncio.wait(jobs, return_when=asyncio.FIRST_COMPLETED)
            for d in done:
                if d.exception() and not isinstance(d.exception(), OSError):
                    raise d.exception()
        finally:
            for j in jobs:
                j.cancel()
            self.lines.discard(line)
            write.close()
            w2.close()
            self.spread(line.host)

    # What a test asks for.
    async def command(self, read, write):
        m = json.loads(await read.readline())
        r = {"ok": True}
        what = m.pop("do")
        if what == "here":
            was = self.pretended.get(m["who"], {})
            self.pretended[m["who"]] = {"host": m["host"], "session": m["session"], "typing": m["typing"], "since": m["since"] or (was.get("since") if was.get("session") == m["session"] else None) or time.time()}
            self.spread()
        elif what == "away":
            self.pretended.pop(m["who"], None)
            self.spread()
        elif what == "said":
            self.note(m["host"], m["session"], m["uuid"], by_name(m["who"])["id"])
        elif what == "answered":
            self.answered[m["ask"]] = by_name(m["who"])["id"]
        elif what == "starter":
            r = {"id": self.starter(m["host"], m["session"])}
        elif what == "lend":
            self.lent[(m["host"], by_name(m["who"])["id"], m["session"])] = m["share"]
            self.again()
        elif what == "level":
            a, w = self.access[m["host"]], f"operator:{by_name(m['who'])['id']}"
            a.grants = [g for g in a.grants if g["who"] != w] + [{"who": w, "level": m["level"], "by": a.owner, "at": time.time()}]
            self.again()
        elif what == "told":
            r = {"told": {l.host: {"session": l.at, "typing": time.time() - l.typed < TYPING_S} for l in self.lines if l.who == by_name(m["who"])["id"]}}
        write.write(json.dumps(r).encode() + b"\n")
        await write.drain()
        write.close()

    async def serve(self):
        keep = [await asyncio.start_unix_server(self.command, str(self.root / "people.sock"))]
        for who in HOME:
            at = self.root / who.lower() / "host.sock"
            at.unlink(missing_ok=True)
            i = by_name(who)["id"]
            keep.append(await asyncio.start_unix_server(lambda r, w, i=i: self.carry(i, r, w), str(at), limit=1 << 28))
        while self.root.exists():                   # (its rig's gone however that ended: so is this)
            await asyncio.sleep(0.25)
            self.spread()                           # (typing that's over)


class Line:
    """An app's connection: who's at it, the host it's on, what it has in front."""

    def __init__(self, who, host, write):
        self.who, self.host, self.next, self.out = who, host, None, write
        self.at, self.was, self.typed, self.since, self.said, self.listening, self.asked, self.known = None, None, 0, 0, [], False, {}, {}

    def write(self, m):
        with contextlib.suppress(OSError, RuntimeError):
            self.out.write(json.dumps(m, ensure_ascii=False).encode() + b"\n")


if __name__ == "__main__" and sys.argv[1:2] == ["_serve"]:
    root = pathlib.Path(sys.argv[2])
    (root / "people.sock").unlink(missing_ok=True)
    asyncio.run(Between(root, json.loads(sys.argv[3])).serve())
