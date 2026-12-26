"""operators.sh press: what several people do with Baude, done in their real apps (no windows on screen) with the presses
and keys a person gives (frontend-gpui's steps.rs), each result asked of the daemons (client-core's at-app), never read
off a picture. operators.sh starts it with its box, its programs and who and what is in it.

    1  who's in a chat and typing, both ways, from two apps at once
    2  a level tried, applied and undone
    3  a chat shared, changed, kept to whom it's shared with, its agent given a profile; a profile made, edited, removed
    4  my name, colour and picture on the others' machines; an invitation used; a machine made mine
    5  a question asked on the side of a chat only to ask about
    6  what's kept back on somebody else's host, below Host Write

ONLY="1 4" for some of them. Prints a line for each thing checked, with a picture of each app where one isn't so, and
exits 1; part 6 leaves pictures of what it greys (kept-back-*.png).
"""

import json, os, re, subprocess, sys, threading, time

told = json.loads(sys.argv[1])
box, app, at_app = told["box"], told["app"], told["at_app"]
ada, sam, mina = told["ada"], told["sam"], told["mina"]
plan, rota, notes = told["plan"], told["rota"], told["notes"]
only = os.environ.get("ONLY", "").split()
failed, started, apps = [], [], []


def run(host, *command, log):
    said = open(f"{box}/{log}.log", "a")
    p = subprocess.Popen([f"{box}/in", host, f"BAUDE_SSH={box}/ssh", *command], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=said, text=True, bufsize=1, cwd=box)
    started.append(p)
    return p


class At:
    """Somebody's machine, asking hosts what they'd say to an app there."""

    def __init__(self, host):
        self.host, self.p = host, run(host, at_app, log=f"press-at-{host}")

    def line(self, line):
        self.p.stdin.write(line + "\n")
        return json.loads(self.p.stdout.readline())

    def ask(self, host, **asked):
        return self.line(f"{host} {json.dumps(asked)}")

    def here(self, host, chat):
        return self.line(f"{host} presence {chat}")

    def chat(self, host, chat):
        return self.line(f"{host} chat {chat}")

    def level(self, host, who):
        return next((g["level"] for g in self.ask(host, op="access")["state"]["grants"] if g["who"] == who), None)

    def shares(self, host, chat):
        said = self.ask(host, op="access", session=chat).get("chat") or {"shares": []}
        return {s["who"]: s["level"] for s in said["shares"]}, bool(said.get("only"))

    def profiles(self, host):
        return {p["name"]: p["policy"] for p in self.ask(host, op="agent_profiles")["profiles"] if not p.get("built_in")}


class App:
    """Somebody's Baude, used."""

    def __init__(self, host, *flags, size="1250x1500"):
        self.host = host
        shot = f"{box}/press-{host}.png"
        self.p = run(host, "/usr/bin/env", "BAUDE_STEPS=1", app, "--light", "--size", size, "--cwd", f"{box}/{host}/home", "--snapshot", shot, *flags, log=f"press-app-{host}")
        self.read("ready")
        apps.append(self)

    def read(self, until="ok"):
        marks = []
        while True:
            line = self.p.stdout.readline()
            if not line:
                raise RuntimeError(f"{self.host}'s app went")
            if not line.startswith("step: "):
                continue
            said = line[6:].rstrip("\n")
            if said.startswith("mark\t"):
                marks.append(said.split("\t", 2)[1:])
            elif said == until:
                return marks
            else:
                raise RuntimeError(said)

    def do(self, *steps):
        for step in steps:
            self.p.stdin.write(step + "\n")
            try:
                marks = self.read()
            except RuntimeError as why:
                raise RuntimeError(f"{step}: {why}") from None
        return marks

    def marks(self, prefix=""):
        return dict(self.do(f"marks {prefix}"))

    def says(self, id):
        return self.marks(id).get(id)

    def pick(self, face, label):
        """A drop-down opened, one of its options picked."""
        self.do(f"click face-{face}", f"pick opt-{face}-={label}")

    def close(self):
        apps.remove(self)
        if self.p.poll() is None:
            self.p.stdin.write("quit\n")
            self.p.wait(30)


def check(what, is_so, within=0.0):
    """is_so: called till it's true (or says something), for within seconds."""
    until = time.time() + within
    while True:
        try:
            got = is_so()
        except RuntimeError as why:
            got, within = False, 0
            what = f"{what} ({why})"
        if got or time.time() >= until:
            break
        time.sleep(0.25)
    print(("yes  " if got else "NO   ") + what, flush=True)
    if not got:
        failed.append(what)
        for one in apps:
            shot = f"{told['out']}/press-{len(failed)}-{one.host}.png"
            try:
                one.do(f"shot {shot}")
                print(f"     {one.host}'s app: {shot}", flush=True)
            except (RuntimeError, OSError, ValueError):
                pass
    return got


def wait_marks(one, prefix, within=10):
    until = time.time() + within
    while not (marks := one.marks(prefix)) and time.time() < until:
        time.sleep(0.25)
    if not marks:
        raise RuntimeError(f"nothing's drawn as {prefix}")
    return marks


def part(number, title):
    def of(does):
        if only and number not in only:
            return
        print(f"\n{number}. {title}", flush=True)
        try:
            does()
        except (RuntimeError, OSError, StopIteration, AttributeError, TypeError, KeyError, json.JSONDecodeError) as why:
            check(f"done to its end: {why}", lambda: False)
        apps.clear()
        for p in [p for p in started if p not in (studio.p, desk.p, loft.p)]:
            if p.poll() is None:
                p.kill()
    return of


studio, desk, loft = At("studio"), At("desk"), At("loft")


@part("1", "Who's in a chat, and typing")
def presence():
    hers = App("studio", "--session", plan)
    his = App("desk")
    check("Studio says nobody else is in it yet", lambda: studio.here("Studio", plan) == [])
    his.do(f"click chat:{plan}")
    check("Sam opens it: Studio says Sam's there", lambda: studio.here("Studio", plan) == [["Sam", "here"]], 5)
    check("and Ada's app does", lambda: hers.says("header-here") == "Sam is here", 5)
    check("Sam's says Ada is", lambda: his.says("header-here") == "Ada is here", 5)
    his.do("click composer", "type Could we")
    check("Sam types: Studio says so", lambda: studio.here("Studio", plan) == [["Sam", "typing"]], 5)
    check("and Ada's app does", lambda: hers.says("typing") == "Sam is typing", 5)
    his.do("empty")
    check("Sam's box emptied: not typing, at once", lambda: studio.here("Studio", plan) == [["Sam", "here"]], 2)
    check("nor in Ada's app", lambda: hers.says("typing") == "", 3)
    his.do("type Could")
    check("Sam types again", lambda: studio.here("Studio", plan) == [["Sam", "typing"]], 5)
    check("and stops, the words left there: let go of in seconds", lambda: studio.here("Studio", plan) == [["Sam", "here"]], 12)
    hers.do("click composer", "type Yes")
    check("Ada types: Desk's app says so", lambda: his.says("typing") == "Ada is typing", 5)
    check("and Studio, asked from Desk", lambda: desk.here("Studio", plan) == [["Ada", "typing"]], 2)
    hers.do("empty")
    check("and stops", lambda: his.says("typing") == "", 3)
    his.close()
    check("Sam's app closed: Studio says nobody's there", lambda: studio.here("Studio", plan) == [], 5)
    check("nor in Ada's app", lambda: hers.says("header-here") is None, 5)
    hers.close()


@part("2", "A level: tried, applied, undone")
def access():
    hers = App("studio", "--session", plan, "--open", "settings:access")
    face = next(id for id in wait_marks(hers, "face-access-") if id.endswith(f"operator:{sam}"))[5:]
    was = studio.level("Studio", f"operator:{sam}")
    check(f"Sam has Baude Write to begin with", lambda: was == "baude_write")
    hers.pick(face, "Host Write")
    check("Host Write picked: what it would do is said", lambda: hers.says("try-said"), 5)
    print("     “" + (hers.says("try-said") or "") + "”")
    check("and nothing's changed yet", lambda: studio.level("Studio", f"operator:{sam}") == was)
    hers.do("click try-cancel")
    check("cancelled: still nothing", lambda: hers.says("try-said") is None and studio.level("Studio", f"operator:{sam}") == was, 3)
    hers.do(f"click face-{face}", "key down", "key enter")
    check("by keyboard: the next level tried", lambda: hers.says("try-said"), 5)
    hers.do("click try-cancel", f"click face-{face}", "key escape")
    check("Escape closes the list alone", lambda: not hers.marks("opt-") and hers.says(f"face-{face}"), 5)
    hers.pick(face, "Host Read")
    check("Host Read tried", lambda: hers.says("try-said"), 5)
    hers.do("click try-apply")
    check("applied: Studio has Sam at Host Read", lambda: studio.level("Studio", f"operator:{sam}") == "host_read", 5)
    check("and tells Sam's machine", lambda: desk.ask("Studio", op="access")["state"]["level"] == "host_read", 5)
    check("the page says it", lambda: hers.says(f"face-{face}") == "Host Read", 5)
    change = studio.ask("Studio", op="access", log=True)["log"][0]
    check("its change is Ada's", lambda: change["by"] == ada and change["now"] == "host_read")
    hers.do(f"click undo-{change['id']}")
    check("undone: Sam's at Baude Write again", lambda: studio.level("Studio", f"operator:{sam}") == "baude_write", 5)
    check("and the page says so", lambda: hers.says(f"face-{face}") == "Baude Write", 5)
    hers.close()


@part("3", "A chat shared, and agents' profiles")
def share():
    seeds = told["seeds"]
    hers = App("studio", "--session", seeds, "--open", f"share:{seeds}")
    add = next(id for id in wait_marks(hers, "face-share-") if id.endswith("-add"))[5:]
    place = add[:-4]
    check("it's shared with nobody", lambda: studio.shares("Studio", seeds) == ({}, False))
    hers.pick(add, "Mina")
    check("Mina added: tried first", lambda: hers.says("try-said") and studio.shares("Studio", seeds) == ({}, False), 5)
    hers.do("click try-apply")
    check("applied: Studio has it shared with Mina to read", lambda: studio.shares("Studio", seeds) == ({f"operator:{mina}": "read"}, False), 5)
    hers.pick(f"{place}-operator:{mina}", "Write")
    check("Write tried", lambda: hers.says("try-said"), 5)
    hers.do("click try-apply")
    check("applied: Mina may write in it", lambda: studio.shares("Studio", seeds)[0] == {f"operator:{mina}": "write"}, 5)
    check("and Mina's machine hears so", lambda: loft.chat("Studio", seeds).get("can") == "write", 5)
    hers.do("click share-only")
    check("only those it's shared with: tried", lambda: hers.says("try-said"), 5)
    hers.do("click try-apply")
    check("applied: Studio keeps it to them", lambda: studio.shares("Studio", seeds)[1], 5)
    hers.pick(f"{place}-operator:{mina}", "Remove")
    check("removing Mina tried", lambda: hers.says("try-said"), 5)
    hers.do("click try-apply")
    check("applied: shared with nobody", lambda: studio.shares("Studio", seeds) == ({}, True), 5)
    check("Mina, at Baude Read there, no longer hears of it", lambda: loft.chat("Studio", seeds) is None, 5)
    check("Sam does: whoever has Host Read or more can read its file", lambda: desk.chat("Studio", seeds) is not None)
    hers.do("click share-only")
    check("open to its host's levels again: tried", lambda: hers.says("try-said"), 5)
    hers.do("click try-apply")
    check("applied", lambda: not studio.shares("Studio", seeds)[1], 5)
    check("and Mina reads it", lambda: (loft.chat("Studio", seeds) or {}).get("can") == "read", 5)
    agent = next((id for id in hers.marks("face-agent-")), None)
    if check("its agent's profile can be picked", lambda: agent):
        hers.pick(agent[5:], "Read Only")
        check("Read Only picked: Studio has it", lambda: (studio.chat("Studio", seeds).get("policy") or {}).get("sandbox") == "read_only", 8)
        ran = lambda: studio.chat("Studio", seeds)["sandbox"]["on"]
        check("its agent, running, isn't in it yet, and the page says so", lambda: ran() is False and hers.marks("agent-sandbox").get("agent-sandbox") == "No sandbox till its next message", 5)
        hers.do("click share-close", "click composer", "type And the peas?", "key cmd-enter")
        check("it is from its next message", lambda: ran() is True, 20)
        hers.do(f"open share:{seeds}")
        check("and the page says by what", lambda: hers.marks("agent-sandbox").get("agent-sandbox", "").startswith("Sandboxed by"), 5)
    hers.do("click share-close", "open settings:access")
    # (Studio's own list of profiles, the first host's)
    new = next(iter(wait_marks(hers, "profile-new-")))
    host = new[len("profile-new-"):]
    hers.do(f"click {new}", "click profile-name", "type Careful")
    hers.pick("profile-sandbox", "Writes nothing")
    hers.do("click profile-save")
    check("a profile made", lambda: studio.profiles("Studio").get("Careful", {}).get("sandbox") == "read_only", 5)
    hers.do(f"click profile-{host}-Careful", "click profile-name", "empty", "type Careful too")
    hers.pick("profile-level", "Host Read")
    hers.do("click profile-save")
    check("edited and renamed: one, by its new name", lambda: {n: p["level"] for n, p in studio.profiles("Studio").items()} == {"Careful too": "host_read"}, 5)
    hers.do(f"click profile-{host}-Careful too", "click profile-remove")
    check("removed", lambda: studio.profiles("Studio") == {}, 5)
    hers.close()


def person(at, host, who):
    return next((o for o in at.ask(host, op="access")["state"].get("operators", []) if o["id"] == who), {})


@part("4", "Who I am, an invitation, and a machine made mine")
def operator():
    hers = App("studio", "--session", plan, "--open", "settings:operator")
    wait_marks(hers, "operator-name")
    had = person(desk, "Desk", ada)
    hers.do("click operator-name", "empty", "type Ada B", "click operator-save")
    check("a new name: Studio has it", lambda: person(studio, "Studio", ada).get("name") == "Ada B", 5)
    check("and Desk, asked there", lambda: person(desk, "Desk", ada).get("name") == "Ada B", 15)
    check("and Loft", lambda: person(loft, "Loft", ada).get("name") == "Ada B", 15)
    colour = next(id for id, on in hers.marks("colour-").items() if on != "on")
    hers.do(f"click {colour}")
    check("a new colour: Desk has it", lambda: person(desk, "Desk", ada).get("color", "").lower() == colour[7:].lower(), 15)
    hers.do(f"file {told['picture']}", "click picture-pick")
    check("a new picture: Desk has one that's not the last", lambda: person(desk, "Desk", ada).get("picture") not in (None, had.get("picture")), 15)
    now = person(desk, "Desk", ada).get("picture")
    got = desk.ask("Desk", op="operator_picture", operator=ada)
    check("and gives it", lambda: got.get("op") == "operator_picture" and now)
    hers.do("click picture-none")
    check("taken away: Desk has none", lambda: not person(desk, "Desk", ada).get("picture"), 15)

    attic = next((id for id in hers.marks("claim-")), None)
    if check("Attic can be made Ada's", lambda: attic):
        hers.do(f"click {attic}")
        check("This Is Mine: Attic says it's Ada's", lambda: studio.ask("Attic", op="access")["state"].get("owner") == ada, 15)
        check("and it's no longer offered", lambda: not hers.marks("claim-"), 10)
    hers.close()


@part("4b", "An invitation made in one app and used in another")
def invitation():
    # (a new machine and person: Shed's, whom nobody knows)
    hers = App("studio", "--session", plan, "--open", "settings:operator")
    hers.do("click operator-invite")
    hers.pick("invite-level", "Baude Write")
    hers.do("click invite-make")
    check("an invitation made", lambda: hers.says("invite-code"), 10)
    code = hers.says("invite-code")
    shed = At("shed")
    theirs = App("shed")
    theirs.do("open settings:operator")
    wait_marks(theirs, "operator-name")
    theirs.do("click operator-name", "type Noor", "click operator-save")
    check("Noor set up on Shed", lambda: shed.ask("Shed", op="access")["state"].get("owner"), 5)
    noor = shed.ask("Shed", op="access")["state"].get("owner")
    check("Studio doesn't know Noor", lambda: not person(studio, "Studio", noor))
    # (the page takes the name in, and what's under it moves up)
    check("and their page has it", lambda: not theirs.marks("operator-save"), 10)
    theirs.do("click operator-join", "click join-code", "type not a code", "click join-do")
    check("a wrong code isn't taken, and why's said", lambda: theirs.says("join-failed"), 5)
    print("     “" + (theirs.says("join-failed") or "") + "”")
    theirs.do("click join-code", "empty", f"type {code}", "click join-do")
    check("the code used: the dialog closes", lambda: not theirs.marks("join-do"), 15)
    check("Studio has Noor at Baude Write", lambda: studio.level("Studio", f"operator:{noor}") == "baude_write", 10)
    check("and Shed reaches Studio with it", lambda: shed.ask("Studio", op="access")["state"]["level"] == "baude_write", 10)
    theirs.do("click operator-join", "click join-code", f"type {code}", "click join-do")
    check("used once only: refused again", lambda: theirs.says("join-failed"), 10)
    print("     “" + (theirs.says("join-failed") or "") + "”")
    theirs.close(), hers.close()


def transcript(at, host, chat):
    return at.ask(host, op="transcript", session=chat, offset=0, limit=10_000_000)


@part("5", "A question on the side of a chat only to ask about")
def side():
    before = transcript(desk, "Desk", rota)
    said = desk.chat("Desk", rota)
    listed = desk.line("Desk chats")
    check("Ada may only ask in it", lambda: studio.chat("Desk", rota).get("can") == "ask")
    hers = App("studio", "--session", rota)
    check("the app says a question goes to the side", lambda: hers.says("shared-with-me"), 5)
    hers.do("click composer", "type Who waters on Friday?", "key cmd-enter")
    check("answered on the side", lambda: "Who waters on Friday?" in (hers.says("side:Who waters on Friday?") or ""), 20)
    print("     “" + (hers.says("side:Who waters on Friday?") or "") + "”")
    check("nothing's in the box any more", lambda: hers.says("composer") == "")
    after = transcript(desk, "Desk", rota)
    check("Desk's transcript of the chat is as it was", lambda: {**after, "req": 0} == {**before, "req": 0} and "Friday?" not in json.dumps(after))
    now = desk.chat("Desk", rota)
    check("nothing queued or said in it", lambda: now.get("prompts") == said.get("prompts") and now.get("said") == said.get("said") and now.get("updated") == said.get("updated"))
    check("and no chat more is listed there", lambda: desk.line("Desk chats") == listed)
    refused = studio.ask("Desk", op="input", session=rota, msg={"type": "user", "message": {"role": "user", "content": "Friday?"}})
    check("Desk itself refuses a message from Ada in it", lambda: refused["op"] == "error")
    print("     “" + refused.get("message", refused.get("error", "")) + "”")
    hers.close()


@part("6", "What's kept back on Desk, Sam's, where Ada has Baude Write")
def kept_back():
    needs = "Host Write is needed on Desk"
    # (Sam's Bot there with a task, Ada let to write to it, and a page in Desk's Shared docs)
    desk.ask("Desk", op="bot", session=rota, bot={"name": "Rota"})
    task = {"id": "water", "name": "Say who waters", "runtime": "shell", "script": "echo Ada"}
    check("Sam's Bot has a task", lambda: [t["id"] for t in desk.ask("Desk", op="tasks", session=rota, set=task).get("tasks", [])] == ["water"], 5)
    desk.ask("Desk", op="access_set", session=rota, who=f"operator:{ada}", share="write")
    page = "# Shared\n\nWater before nine.\n"
    desk.ask("Desk", op="memory", session="shared", text=page, seen=page)
    kept = lambda: desk.ask("Desk", op="memory", session="shared").get("text")
    check("Desk's Shared docs have a page", lambda: kept() == page, 5)
    check("Ada may write to the Bot", lambda: studio.chat("Desk", rota).get("can") == "write", 5)

    hers = App("studio", "--session", rota, "--panel", "--page", "tasks")
    hers.do(f"right chat:{rota}")
    check("the Bot's menu: Bot Settings greyed, and why", lambda: needs in hers.marks("barred-").values(), 5)
    print("     " + ", ".join(k[7:] for k in hers.marks("barred-")))
    hers.do(f"shot {told['out']}/kept-back-menu.png")
    hers.do("key escape")
    check("its tasks are listed, Run greyed, and why", lambda: hers.says("run:water") == needs, 10)
    hers.do("click run:water", "wait 1500", f"shot {told['out']}/kept-back-tasks.png")
    check("pressed all the same: Desk ran nothing", lambda: not desk.ask("Desk", op="task_get", session=rota, id="water").get("runs"))
    refused = studio.ask("Desk", op="run_task", session=rota, id="water")
    check("asked by hand, Desk refuses it", lambda: refused["op"] == "error")
    hers.close()

    hers = App("studio", "--session", rota, "--panel", "--page", "browser")
    check("the Bot's browser: only watched, and why", lambda: hers.says("browser-barred") == needs, 10)
    hers.do("click nav-shared")
    check("Desk's Shared docs open, to be read, and why", lambda: hers.says("docs-barred") == needs and "before nine" in (hers.says("docs-page") or ""), 15)
    hers.do(f"shot {told['out']}/kept-back-docs.png")
    hers.do("click docs-page", "type xyz", "wait 3000")
    check("typed in all the same: Desk's page is as it was", lambda: kept() == page)
    hers.close()

    # (a chat of Ada's own there: no more than its host takes)
    hers = App("studio", "--session", plan)
    hers.do("click new-host")
    offered = wait_marks(hers, "new-host-")
    check("New session's hosts: Desk, not Loft", lambda: "Desk" in offered.values() and "Loft" not in offered.values())
    hers.do("pick new-host-=Desk")
    before = desk.line("Desk chats")
    hers.do("click nav-new", "wait 1500", "click mode")
    modes = [m for m in wait_marks(hers, "menu-").values()]
    check("its modes: none that doesn't ask first", lambda: modes and not any("Bypass" in m or "Auto" == m for m in modes))
    print("     " + ", ".join(modes))
    hers.do("key escape", "click composer", "type Draw the south wall", "key cmd-enter")
    check("sent: a chat more on Desk", lambda: len(desk.line("Desk chats")) == len(before) + 1, 20)
    new = lambda: next((c for c in desk.line("Desk all") if c.get("operator") == ada), {})
    check("Ada's, its agent running in a sandbox", lambda: (new().get("policy") or {}).get("sandbox") == "workspace" and new()["sandbox"]["on"] is True, 20)
    print("     " + json.dumps({k: new().get(k) for k in ("mode", "policy", "sandbox")}))
    hers.close()


for p in started:
    if p.poll() is None:
        p.kill()
print(f"\n{len(failed)} not so" if failed else "\nall so")
sys.exit(1 if failed else 0)
