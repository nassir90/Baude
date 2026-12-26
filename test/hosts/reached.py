"""What a chat does through its own tools: a Bot's docs, tasks, sessions and messages, the Inbox, the Shared docs, a host's requests.
Each is called by the fake Claude in a chat on both hosts, and what the tool gives is compared (tools.py: which tools there are)."""
import json, os, re, time

from hosts.chats import _turn
from hosts.tasks import OWN, _sdk
from hosts.tools import _said

HEX = re.compile(r"\b[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}\b|\b(?=[0-9a-f]*\d)[0-9a-f]{8,}\b")
# How long a thing took, and when it was.
WHEN = re.compile(r"\b\d+(\.\d+)? ?s\b|\b20\d\d-\d\d-\d\d[T ][\d:.]+(Z|\+[\d:]+)?")


class _Chat:
    """A chat on both, whose agent calls tools; the ids each host makes up are said as one."""

    def __init__(self, t, name):
        self.t, self.s = t, t.id(name)
        # (another connection, so what others of the check ask isn't mixed with its turns)
        self.conns = t.new().conns

    def alike(self, k, v):
        """Ids, in the order they come."""
        ids = self.__dict__.setdefault(f"ids{k}", {})
        if isinstance(v, str):
            return WHEN.sub("a time", HEX.sub(lambda m: ids.setdefault(m[0], f"made-{len(ids)}"), v))
        if isinstance(v, dict):
            return {self.alike(k, a): self.alike(k, b) for a, b in v.items()}
        return [self.alike(k, x) for x in v] if isinstance(v, list) else v

    def put(self, *lines):
        """`lines`: what's said, or for each host what's said to it."""
        for k, c in enumerate(self.conns):
            c.ask({"op": "attach", "session": self.s, "live": True})
            text = "\n".join(l if isinstance(l, str) else l[k] for l in lines)
            c.ask({"op": "input", "session": self.s, "msg": {"type": "user", "message": {"role": "user", "content": text}}})

    def turn(self, s=60):
        return [_said(_turn(c, self.s, s)) for c in self.conns]

    def call(self, *lines, but=(), what=None, s=60):
        self.put(*lines)
        got = self.turn(s)
        said = lines[0] if isinstance(lines[0], str) else lines[0][0]
        self.t.eq(what or " ".join(said.split()[:3]), *(self.alike(k, g) for k, g in enumerate(got)), but=[*(f"[].gave[].{o}" for o in OWN), *but])
        return [[x["gave"][0] if isinstance(x["gave"], list) and x["gave"] else x["gave"] for x in g] for g in got]


def _tool(server, name, /, **given):
    return f"TOOL {server} {name} {json.dumps(given)}"


def _heard(t, chat, s=30, *words):
    """The last thing said to a chat on each that has all these words, waited for."""
    out = []
    for x in t.sides:
        end, found = time.time() + s, None
        while time.time() < end and not found:
            for p in (x.root / "claude/projects").glob(f"*/{chat}.jsonl"):
                for line in p.read_text().splitlines():
                    m = json.loads(line)
                    if m.get("type") == "user":
                        c = m["message"]["content"]
                        text = c if isinstance(c, str) else " ".join(b.get("text", "") for b in c)
                        if all(w in text for w in words):
                            found = text
            time.sleep(0.2)
        if not found:
            raise ValueError(f"{x.name}: nothing with {words} was said to it in {s} s")
        out.append(found)
    return out


def docs(t):
    "a Bot's docs, its own and another's: listed, read, written; one that isn't there, one outside, a chat that's no Bot"
    j, fern, clock = _Chat(t, "juniper"), t.id("fern"), t.id("clock")
    j.call(_tool("mesh", "bot_docs", action="list"), _tool("mesh", "bot_docs", action="read", path="Home.md"), _tool("mesh", "bot_docs", action="write", path="Lamps/Oil.md", text="# Oil\nTwo barrels.\n"),
           _tool("mesh", "bot_docs", action="read", path="Lamps/Oil.md"), _tool("mesh", "bot_docs", action="read", path="Nothing.md"), _tool("mesh", "bot_docs", action="read", path="../bot.json"))
    j.call(_tool("mesh", "bot_docs", action="list", session=fern), _tool("mesh", "bot_docs", action="write", session="Fern", path="From Juniper.md", text="Hello"),
           _tool("mesh", "bot_docs", action="read", session=fern, path="From Juniper.md"), _tool("mesh", "bot_docs", action="list", session=clock), what="another's docs")
    # (a Bot's chat uses its Bot's)
    _Chat(t, "bulbs").call(_tool("mesh", "bot_docs", action="list"), what="its Bot's docs")


def tasks(t):
    "a Bot makes a task, reads its script, runs it, waits for it, runs one once, stops one, and takes it away; another Bot's"
    _sdk(t)
    j, fern = _Chat(t, "juniper"), t.id("fern")
    j.call(_tool("mesh", "set_task", id="hi", name="Hi", runtime="shell", script="echo hi $BAUDE_IN_N", form=[{"name": "n", "type": "number", "default": 4}]),
           _tool("mesh", "task", id="hi"), _tool("mesh", "tasks"), _tool("mesh", "task", id="nothing"), _tool("mesh", "set_task", id="bad", script="x", runtime="ruby"))
    got = j.call(_tool("mesh", "run_task", id="hi", inputs={"n": 7}, wait=True), what="a task run and waited for")
    runs = [re.search(r'"run"[^}]*?"id": ?"([^"]+)"|"id": ?"([^"]+)"', json.dumps(g)) for g in got]
    if all(runs):
        ids = [m[1] or m[2] for m in runs]
        j.call([_tool("mesh", "task_run", run=i) for i in ids], _tool("mesh", "task_run", run="nothing"), what="its run read again")
    j.call(_tool("mesh", "inline_task", name="Once", script="import baudetask as task\ntask.say('here')\nprint(task.bot['name'] if isinstance(task.bot, dict) else 'x')", wait=True), what="a script run once")
    j.call(_tool("mesh", "set_task", session=fern, id="there", name="There", runtime="shell", script="echo there"), _tool("mesh", "tasks", session=fern),
           _tool("mesh", "run_task", session=fern, id="there"), _tool("mesh", "set_task", session=fern, id="there", delete=True), what="another Bot's tasks")
    j.call(_tool("mesh", "set_task", id="hi", delete=True), _tool("mesh", "tasks"), what="a task taken away")


def asked_of(t):
    "a run asks its Bot, which answers it with its tool, wrongly first; a run not waited for tells it how it ended"
    _sdk(t)
    j = _Chat(t, "juniper")
    # (the question itself says what the fake Claude calls: its turn would be over, unanswered, before another message)
    script = """import json
import baudetask as task
said = "Which lamp?"
for lamp in ("east", "north"):
    said += "\\nTOOL mesh answer_task " + json.dumps({"run": task.run, "answer": {"lamp": lamp}})
print("answered", task.ask(said, form=[{"name": "lamp", "type": "choice", "choices": ["north", "south"]}]))
"""
    first = j.call(_tool("mesh", "inline_task", name="Asks", script=script, wait=False), what="a script that asks, not waited for")
    j.t.eq("the question", *(j.alike(k, a) for k, a in enumerate(_heard(t, j.s, 30, "Which lamp?"))))
    j.t.eq("told how it ended", *(j.alike(k, a) for k, a in enumerate(_heard(t, j.s, 40, "answered"))))
    ids = [re.search(r'"id": ?"([^"]+)"', json.dumps(g)) or re.search(r"\b[0-9a-f]{12,}\b", json.dumps(g)) for g in first]
    if t.eq("a run's id", True, all(ids)) or all(ids):
        j.call([_tool("mesh", "task_run", run=m[m.re.groups]) for m in ids], what="its run after")


def sdk(t):
    "the task SDK's reference: whole, a section by its topic, one there isn't"
    j = _Chat(t, "juniper")
    j.call(_tool("mesh", "task_sdk"), _tool("mesh", "task_sdk", topic="inbox"), _tool("mesh", "task_sdk", topic="sessions"), _tool("mesh", "task_sdk", topic="zebra"))


def read(t):
    "chats listed, read, searched; a host's request called; the hosts' subscriptions"
    j, clock = _Chat(t, "juniper"), t.id("clock")
    j.call(_tool("mesh", "chats", bots=True), _tool("mesh", "read_chat", session=clock, last=3), _tool("mesh", "read_chat", session="nothing"))
    j.call(_tool("mesh", "search_chats", query="clock", limit=3), _tool("mesh", "search_chats", query="(", regex=True), what="search", but=["[].gave[]"])
    j.call(_tool("mesh", "call_op", op="bookmarks", args={"session": j.s}), _tool("mesh", "call_op", op="nonesuch"), _tool("mesh", "call_op", op="rename", args={"session": clock, "title": "Told anew"}), what="call_op")
    # (the models an account has are listed once somebody asks for them: tools.py compares the rest)
    j.call(_tool("mesh", "subscriptions"), what="subscriptions", but=["[].gave[][].subscriptions[].models"])


def started(t):
    "a Bot starts a session and waits for its answer, writes to it, and one that isn't waited for tells it as its turn ends"
    j, home = _Chat(t, "juniper"), [str(x.root / "home/projects/garden") for x in t.sides]
    for h in home:
        os.makedirs(h, exist_ok=True)
    got = j.call([_tool("mesh", "start_session", prompt="Say hello", title="A helper", cwd=h, asked=True) for h in home], what="a session started")
    ids = [re.search(r'"session": ?"([0-9a-f-]{36})"', json.dumps(g)) for g in got]
    if not all(ids):
        return t.eq("a session's id", True, all(ids))
    j.call([_tool("mesh", "message_chat", session=m[1], text="And again") for m in ids], what="a message, its answer waited for")
    j.call([_tool("mesh", "message_chat", session=m[1], text="Once more", wait=False) for m in ids], what="a message not waited for")
    t.eq("told as it ends", *(j.alike(k, x) for k, x in enumerate(_heard(t, j.s, 30, "baude-", "A helper"))))
    listed = [next((s for s in c.ask({"op": "subscribe", "archived": True})["sessions"] if s["id"] == m[1]), {}) for c, m in zip(t.new().conns, ids)]
    t.eq("as it's listed", *({k: s.get(k) for k in ("title", "spawned_by", "bot_of", "bot_child_done", "group")} for s in listed))
    j.call(_tool("mesh", "message_chat", session=j.s, text="To myself"), _tool("mesh", "message_chat", session="Nobody", text="x"), _tool("mesh", "start_session", prompt="x", host="Nowhere"), what="what's refused")


def inbox(t):
    "a chat asks its person in the Inbox, puts a new version, reads the answer, replies under it, takes one back"
    c = _Chat(t, "clock")
    got = c.call(_tool("chat", "ask_user", title="Oil the lamp?", body="It's **dry**.", buttons=[{"label": "Oil it", "style": "primary"}, {"label": "Leave it"}], form=[{"name": "drops", "type": "number", "default": 2}]), what="ask_user")
    asks = [[a for a in x.ask({"op": "inbox"})["asks"] if a.get("title") == "Oil the lamp?"] for x in t.conns]
    c.t.eq("its ask", *(c.alike(k, a) for k, a in enumerate(asks)), but=["[].for_operator"])
    if not all(asks):
        return
    ids = [a[0]["id"] for a in asks]
    c.call([_tool("chat", "revise_ask", ask=i, body="It's *quite* dry.") for i in ids], [_tool("chat", "read_ask", ask=i) for i in ids], [_tool("chat", "reply_ask", ask=i, body="Before they wrote") for i in ids], what="revised, read, replied too early")
    t.eq("its person writes", *(c.alike(k, x.ask({"op": "inbox_say", "ask": i, "text": "How dry?"})) for k, (x, i) in enumerate(zip(t.conns, ids))), but=["for_operator", "asks[].for_operator"])
    c.t.eq("what it's told", *(c.alike(k, a) for k, a in enumerate(_heard(t, c.s, 20, "How dry?"))))
    for x in c.conns:
        _turn(x, c.s, 5)
    c.call([_tool("chat", "reply_ask", ask=i, body="Very.") for i in ids], [_tool("chat", "read_ask", ask=i) for i in ids], what="a reply under it")
    for x, i in zip(t.conns, ids):
        x.ask({"op": "inbox_press", "ask": i, "button": 0, "values": {"drops": 3}})
    c.t.eq("its answer", *(c.alike(k, a) for k, a in enumerate(_heard(t, c.s, 20, "<pressed>"))))
    for x in c.conns:
        _turn(x, c.s, 5)
    c.call([_tool("chat", "read_ask", ask=i) for i in ids], [_tool("chat", "withdraw_ask", ask=i) for i in ids], what="one that's answered")
    c.call(_tool("chat", "ask_user", body="x", buttons=[]), _tool("chat", "ask_user", body="x", buttons=[{"label": "y"}], pictures=["/nowhere.png"]), what="what's no ask")


def shared(t):
    "the Shared docs read, and a page proposed to the person"
    c = _Chat(t, "clock")
    c.call(_tool("chat", "shared_docs", action="list"), _tool("chat", "shared_docs", action="read", path="Home.md"), _tool("chat", "shared_docs", action="write", path="Lamps.md", text="# Lamps\nOil them.\n"),
           _tool("chat", "shared_docs", action="read", path="Lamps.md"), _tool("chat", "shared_docs", action="write", path="../x.md", text="x"))
    c.call(_tool("chat", "autofix"), _tool("chat", "autofix", on=True), what="autofix")


def promoted(t):
    "a Bot makes another chat a Bot by its tool, and that one's next agent has a Bot's tools"
    j, c = _Chat(t, "juniper"), _Chat(t, "clock")
    j.call(_tool("mesh", "promote", session=c.s, name="Ada Clock"))
    c.call(_tool("mesh", "bot_docs", action="list"), what="its own docs, a Bot now")
