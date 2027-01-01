"""The hosts as the window shows them: one that's gone, one short of memory, one added; and what's told of their chats outside the window."""
import contextlib, os, pathlib, signal, subprocess, time

from checks import *


def told(p):
    """What the app gave the system to post: its lines, "TITLE | WORDS", with " | with a picture" after one that has one."""
    return re.findall(r"! notify (.*)", (p.rig.root / "apps" / p.name / "wire").read_text(errors="replace"))


def foot(p, f=None):
    """The words over the message box, a little above it."""
    f = f or p.now
    boxes = [c.rect for c in f.controls if c.role == "field" and c.rect.x >= 100 and c.rect.y > f.size[1] * 0.5]
    # (with a menu or a list open nothing behind it is said to be a control: a one-line box is where it always is)
    top = max(boxes, key=lambda r: r.bottom).y if boxes else f.size[1] - 73
    # (a notice floating there, as of a subscription at its limit, isn't of it)
    return " ".join(tidy(l.text) for l in f.lines if l.rect.x > p.edge and top - 110 < l.rect.cy < top and " limit · resets " not in l.text)


def clouded(side, name, f):
    """Whether the chat's row in the list there has the crossed-out cloud."""
    row = f.find("=" + name, kind="text", inside=side)
    return row and any("no-connection" == t.icon and abs(t.rect.cy - row.rect.cy) < 14 and side.meets(t.rect) for t in f.texts)


def on_attic(p):
    """New session with the Attic picked for it."""
    p.press(p.any("=local", kind="text", inside=Rect(0, 0, p.side.right, 200)))
    p.press(p.need("Attic", last=True))
    p.rest(0.5)
    p.press(p.any("=New session", "New session"))
    p.rest(0.5)


@check("5-14", own=True, ways=(DARK, LIGHT_NARROW), s=90)
def start_out_of_reach(p):
    "A new session for a host that's gone starts nowhere, says why at the foot and keeps its words; Send again changes nothing; the host back, the same Send starts it there, once"
    on_attic(p)
    words = p.fresh("oil the hinges")
    p.press(p.box)
    p.type(words)
    def there(host):
        with contextlib.closing(p.rig.host(host)) as h:
            return sum(words in json.dumps(c) for c in h.chats().values())
    p.rig.link("far", "cut")
    try:
        p.until(lambda f: "Can't connect to Attic" in f.all, "that the Attic's gone", 15)
        for n in range(2):
            p.press(p.box)
            p.key("cmd+enter")
            p.rest(1.5)
            p.shot(f"start-out-of-reach-{n + 1}.png")
            expect(words in p.box.value, f"Send {n + 1} took the words out of the box: {p.box.value!r}")
            expect("Attic" in foot(p), f"Send {n + 1}: over the box it says {foot(p)!r}")
        expect(there("workshop") == 0 and there("attic") == 0, "a session started")
    finally:
        p.rig.link("far", "ok")
    p.until(lambda f: "Attic" not in foot(p, f), "nothing over the box any more", 25)
    p.press(p.box)
    p.key("cmd+enter")
    p.until(lambda f: there("attic") == 1, "it started on the Attic", 15)
    p.rest(1)
    expect(there("attic") == 1 and there("workshop") == 0, "it started more than once")


@check("1-102", "5-17", "6-298", own=True, ways=(DARK,), s=150)
def gone_said_alike(p):
    "This computer's own host is called the daemon when it's gone, another by its name; the chat's row, its box and the hosts' list say so together, and are right again together"
    p.mine()
    p.settle(0.3, 5)
    # its own: only ever the daemon, there a moment ago or not there from the start
    w = p.watch()
    p.rig.link("near", "cut")
    try:
        p.until(lambda f: "Can't connect to daemon at the moment" in foot(p, f), "that the daemon can't be reached", 20)
        over = {foot(p, f) for f in w.stop().frames}
        expect(not any("Workshop" in o for o in over), f"it's called by its name: {over}")
        dots = {o for o in over if o.startswith("Lost the connection to daemon")}
        expect(len(dots) >= 3 and all(set(o[len("Lost the connection to daemon"):]) <= {"."} for o in dots), f"the connection lost isn't said with dots that step: {over}")
        p.shot("daemon-gone.png")
        p.quit()
        p.start()
        p.until(lambda f: "Can't connect to daemon at the moment" in f.all, "that it isn't there", 20)
        expect(any("Looking for daemon…" in f.all for f in p.frames), "it never said that it looks for it")
        expect("Can't connect to Workshop" not in p.now.all, "it's called by its name")
    finally:
        p.rig.link("near", "ok")
    p.until(lambda f: "daemon" not in f.all, "nothing said of it any more", 20)
    # another's: by its name, in all three places
    with contextlib.closing(p.rig.host("attic")) as h:
        title = next(c["title"] for c in h.chats().values() if c.get("title") and not c.get("archived") and not c.get("bot_of"))
    p.go_to(title)
    p.row(title)
    p.settle(0.3, 5)
    side = p.side                           # (the hosts' list, once open, scrolls there too)
    light = sorted((c for c in p.now.controls if c.role == "button" and c.rect.bottom <= 46 and c.rect.x < p.edge and c.rect.w > 20), key=lambda c: c.rect.x)[1]
    p.press(light)
    p.see("Recent", 3)
    listed = lambda f: any("Can't connect to Attic" in l.text or "Looking for Attic" in l.text for l in f.lines if l.rect.y < 300 and l.rect.x < 500)
    places = {"its row": lambda f: clouded(side, title, f), "its box": lambda f: "Attic" in foot(p, f), "the hosts' list": listed}
    p.until(lambda f: not any(x(f) for x in places.values()), "the Attic there in all three", 30)
    for how, gone in (("cut", True), ("ok", False)):
        w = p.watch()
        p.rig.link("far", how)
        try: p.until(lambda f: all(bool(x(f)) == gone for x in places.values()), f"all three saying it's {'gone' if gone else 'back'}", 30)
        except Wrong: raise Wrong(f"not all three say it's {'gone' if gone else 'back'}: { {n: bool(x(p.now)) for n, x in places.items()} }, {side}, {[(t.icon, t.rect[:2]) for t in p.now.texts if t.icon and t.rect.x < p.edge]}")
        w.stop()
        at = {n: next((f.ms for f in w.frames if bool(x(f)) == gone), None) for n, x in places.items()}
        p.shot(f"attic-{how}.png")
        first, last = min(v for v in at.values() if v is not None), max(v for v in at.values() if v is not None)
        expect(last - first <= 2000, f"{'gone' if gone else 'back'}, they said so {last - first:.0f} ms apart: {at}")


@check("1-104", own=True, ways=(DARK, LIGHT_NARROW), s=90)
def host_added(p):
    "Add Host… has a heading, its field and its button and no paragraph; added, it's shut, the host's in the list to pick from, and nothing's said about looking for it"
    # (a stand-in for ssh: whoever's asked for, it's the rig's other host that answers, which the app hears of no other way)
    ssh = p.rig.root / "bin/ssh-stand-in"
    ssh.write_text(f"#!/bin/sh\necho \"$@\" >> '{p.rig.root}/ssh-asked'\nexec '{p.rig.root}/bin/attic-command' connect\n")
    ssh.chmod(0o755)
    p.quit()
    p.rig.link("far", "cut")
    p.more = {**p.more, "BAUDE_SSH": str(ssh)}
    p.start()
    p.settle(0.5, 8)
    where = lambda: p.any("=local", kind="text", inside=Rect(0, 0, p.side.right, 200))
    p.press(where())
    p.settle(0.3, 4)
    expect(not p.now.find("=Attic", kind="text", inside=Rect(0, 0, 420, 320)), "it's there before it's added")
    p.key("esc"); p.settle(0.2, 3)
    p.right(where())
    p.press(p.see("Add Host", 3, kind="text"))
    add = p.until(lambda f: f.find("=Add"), "its button", 4)
    p.settle(0.3, 4)
    p.shot("add-host.png")
    f = p.now
    field = f.field.rect
    inside = Rect(field.x - 30, field.y - 60, field.w + 60, add.rect.bottom - field.y + 80)
    said = [tidy(l.text) for l in f.lines if inside.holds(l.rect.cx, l.rect.cy)]
    expect(all(len(x.split()) <= 5 for x in said) and len(said) <= 5, f"it says more than a heading, a field and buttons: {said}")
    w = p.watch()
    p.type("ada@lighthouse.invalid")
    p.key("enter")
    p.until(lambda f: not f.find("=Add"), "it shut", 4)
    p.rest(3)
    w.stop()
    over = {l.text for f in w.frames for l in f.lines if "Looking for" in l.text and "lighthouse" in l.text}
    expect(not over, f"left behind: {over}")
    expect("ada@lighthouse.invalid" in (p.rig.root / "ssh-asked").read_text(), "it was never asked for")
    p.press(where())
    p.see("=Attic", 10, kind="text", inside=Rect(0, 0, 420, 320))
    p.shot("host-added.png")
    p.key("esc")


@check("3-55", "5-64", "6-321", own=True, ways=(DARK,), s=120)
def bot_told(p):
    "A Bot's turn that ends out of sight posts one notification: its picture, its name, the reply's words without marks and none about the app; pressed, its chat's in front; looked at, it's taken back"
    import base64
    with contextlib.closing(p.rig.host("workshop")) as h:
        bot = next(c for c in h.chats().values() if (c.get("bot") or {}).get("name") == "Sorrel")
        photo = base64.b64encode((rigs.HERE / "photos/clear.png").read_bytes()).decode()
        h.ask("bot", session=bot["id"], bot={"name": "Sorrel", "picture": photo})
    p.go_to("Sorrel")
    p.settle(0.4, 6)
    p.say("TOOLS 1")                        # (by its words, not by Stop: a busy host lists what's at work seconds late)
    p.see("All done.", 15)
    p.rest(2)
    n = len(told(p))
    p.say("SLOW 60")
    p.see("The clock keeps", 8, last=True)
    other = p.mine()
    p.verb('call looked {"on":false}')
    p.until(lambda f: len(told(p)) > n, "a notification of its end", 25)
    p.rest(2)
    got = told(p)[n:]
    expect(len(got) == 1, f"it's told {len(got)} times: {got}")
    title, words = got[0].split(" | ")[:2]
    expect(title == "Sorrel", f"its title is {title!r}")
    expect(words and "Baude" not in got[0] and not re.search(r"\*\*|`|^#", words), f"it says {words!r}")
    expect(got[0].endswith(" | with a picture"), f"without its picture: {got[0]}")
    p.verb('call looked {"on":true}')
    p.verb("call opened " + json.dumps({"host": "here", "id": bot["id"]}))
    p.until(lambda f: f.page == bot["id"], "its chat in front", 5)
    p.until(lambda f: "! unnotify" in (p.rig.root / "apps" / p.name / "wire").read_text(errors="replace"), "it taken back", 5)


@check("6-322", own=True, ways=(DARK,), s=90)
def looked_at_elsewhere(p):
    "A chat that ends while it's in front on another machine of the person's is told on none"
    first = p.mine()
    chat = p.rig.ids[p.key_of_chat]
    with contextlib.closing(p.rig.host("workshop")) as h, contextlib.closing(p.rig.host("attic")) as far:
        here = h.ask("hello")["server"]["id"]
        front = lambda kind: far.ask("telemetry", app="baude", pid=os.getpid(), events=[{"at": time.time(), "app": "baude", "kind": kind, "host": here, "session": chat}], counts=[])
        p.verb('call looked {"on":false}')
        front("chat_front")
        p.until(lambda f: any(x["session"] == chat for x in far.ask("hello")["server"].get("front") or []), "the Attic saying it's in front there", 5)
        p.rest(1)
        say = lambda: h.ask("input", session=chat, msg={"type": "user", "message": {"role": "user", "content": "SLOW 10"}})
        idle = lambda: h.chats()[chat].get("state") != "working"
        def turn():
            say()
            p.rest(2)
            p.until(lambda f: idle(), "its end", 20)
            p.rest(2)
        turn()
        expect(not told(p), f"it was told though it's looked at: {told(p)}")
        front("chat_left")
        p.rest(1)
        turn()
        expect(len(told(p)) == 1 and told(p)[0].startswith(first), f"in front nowhere, it's told {told(p)}")
        p.verb('call looked {"on":true}')


@check("5-15", ways=(DARK, LIGHT_NARROW), s=90)
def picked_alone(p):
    "In every list of hosts to filter by, Subscriptions', Dependencies', the sidebar's and the Inbox's, a press picks one alone and shuts it, a press with Shift or Command adds one and leaves it open"
    def list_of(where, all_, one):
        """`where`: which part of the window its button's in; its words with none picked and with how many."""
        at = p.see(all_, 6, inside=where()).rect
        p.press((at.cx, at.cy))
        p.settle(0.3, 3)
        row = lambda name: p.see("=" + name, 3, kind="text", inside=Rect(at.x - 160, at.bottom, 480, 260))
        try:
            p.press(row("Attic"))
            p.until(lambda f: f.find(one, inside=where()), "one picked", 3)
            p.settle(0.3, 3)
            b = p.now.find(one, inside=where()).rect
            try: p.until(lambda f: not f.find("Search hosts"), "", 2)
            except Wrong: raise Wrong("the list's still open after a press") from None
            p.rest(0.6)
            p.press(p.see(one, 3, inside=where()))
            p.settle(0.3, 3)
            p.press(row("local"), mods="cmd")
            p.rest(0.6)
            expect(p.now.find("=Attic", kind="text", inside=Rect(b.x - 160, b.bottom, 480, 260)), "the list shut at a press with Command")
        finally:
            p.key("esc")
            p.rest(0.4)
    left = lambda: Rect(0, 60, p.edge, 260)
    right = lambda: Rect(p.edge, 40, 2000, 160)
    list_of(left, "All hosts", "All hosts (1)")
    p.press("=Inbox")
    p.see("Search", 6, inside=Rect(p.edge, 40, 2000, 200))
    list_of(right, "All hosts", "All hosts (1)")
    p.key("cmd+,")
    for page in ("Subscriptions", "Dependencies"):
        p.press(p.see("=" + page, 5, role="button"))
        p.rest(0.5)
        list_of(lambda: Rect(0, 0, *p.now.size), "Hosts: ", "Hosts: Attic")


@check("4-98", own=True, ways=(DARK,), s=120)
def agents_end(p):
    "Restarted with three agents at work that don't end when they're told to, the host says it's restarting and how many are left, is back within some ten seconds, and none of the old agents' processes is left"
    home = pathlib.Path(p.rig.env()["CLAUDE_CONFIG_DIR"])
    (home / "lingers").write_text("600")
    for _ in range(3):
        p.mine()
        p.say("STEPS 1 90")
        p.until(p.is_working, "it at work", 10)
    def agents():
        """The agents' processes of this rig: pid to its command line."""
        out = subprocess.run(["ps", "-axwwo", "pid=,command="], capture_output=True, text=True).stdout.splitlines()
        return {int(l.split(None, 1)[0]): l.split(None, 1)[1] for l in out if str(p.rig.root) in l and ("fake_claude" in l or "/bin/claude" in l)}
    p.until(lambda f: len(agents()) >= 3, "three agents running", 10)
    old = agents()
    (home / "lingers").unlink()                     # (those started after are as ever)
    p.key("cmd+k"); p.see("out of", 6)
    p.type("Restart Daemon"); p.settle(0.2, 4)
    p.key("enter")
    p.settle(0.4, 5)
    w = p.watch()
    p.press(p.see("Force Restart", 5, role="button"))
    p.until(lambda f: any("estarting" in g.all for g in p.frames[-60:]), "that it's restarting", 10)
    p.until(lambda f: "Cut short by a restart" in f.all and "estarting" not in f.all and "stopped" not in foot(p, f), "it back, and the chat cut short", 40)
    w.stop()
    says = [(f.ms, tidy(l.text)) for f in w.frames for l in f.lines if "estarting" in l.text]
    took = (says[-1][0] - says[0][0]) / 1000
    said = list(dict.fromkeys(x for _, x in says))
    p.rest(1)
    left = {pid: c[c.find("fake_claude"):][:700] for pid, c in agents().items() if pid in old}
    expect(not left, f"still running: {left}")
    wire = [l[:260] for l in (p.rig.root / "apps" / p.name / "wire").read_text(errors="replace").splitlines() if '"procs"' in l or "quitting" in l]
    expect(any(re.search(r"Daemon restarting — \d of \d+ process(es)? to stop", x) for x in said), f"it never counted them down in {took:.0f} s: {says[:2]} {says[-1]} {wire[-8:]}")
    expect(7 < took < 16, f"it was away {took:.0f} s; it said {said}")


@check("7-92", own=True, ways=(DARK,), s=150)
def many_waiting(p):
    "Stopped with ten chats waiting on each other, some of them archived since or gone, the host answers at once as it starts, drops the waits on what's gone, and is still up a while later; the window shows it away for a moment only"
    with contextlib.closing(p.rig.host()) as h:
        all = [c["id"] for c in h.chats().values() if not c.get("archived") and not c.get("bot") and not c.get("busy")][:10]
        expect(len(all) == 10, f"only {len(all)} chats to do it with")
        until = time.time() + 3600
        for i, s in enumerate(all):
            for other in (all[(i + 1) % 10], all[(i + 3) % 10]):
                h.ask("waits_on", session=s, on={"session": other, "host": None, "kind": "chat", "text": "Is it wound?", "offset": 0, "until": until, "title": "The hands", "key": other[:8]})
        gone = "0" * 32
        h.ask("waits_on", session=all[0], on={"session": gone, "host": None, "kind": "chat", "text": "Is it wound?", "offset": 0, "until": until, "title": "Gone", "key": "gone"})
        for s in all[7:]: h.ask("archive", session=s)
    file = lambda s: next(p.rig.root.rglob(f"sessions/{s}.json"))
    expect(len(json.loads(file(all[0]).read_text()).get("waits_on") or []) == 3, "its waits weren't kept")
    title = p.mine()
    p.settle(0.3, 5)
    w = p.watch()
    p.rig.bounce("workshop", away=1.0)
    began = time.time()
    def answers(_):
        try:
            with contextlib.closing(p.rig.host()) as h: return bool(h.chats())
        except OSError: return False
    p.until(answers, "the host to answer", 10)
    took = time.time() - began
    p.until(lambda f: "daemon" not in foot(p, f), "the window has it again", 15)
    expect(took < 4, f"it answered after {took:.1f} s")
    p.rest(60)                              # (what the owner saw: it fell over as each wait went off)
    w.stop()
    away = [f.ms for f in w.frames if "daemon" in foot(p, f)]
    expect(not away or away[-1] - away[0] < 8000, f"the window showed it away for {(away[-1] - away[0]) / 1000:.0f} s" if away else "")
    expect(answers(None), "it's down a minute later")
    left = json.loads(file(all[0]).read_text()).get("waits_on") or []
    expect(not any(x["session"] == gone for x in left), f"it still waits on a chat that's gone: {left}")
    words = p.fresh("still there")
    p.say(words)
    p.until(lambda f: p.host_has(words), "the host to have what's sent after", 15)


@check("2-97", own=True, ways=(DARK,), s=90)
def claude_cleared_away(p):
    "The Claude it ran is cleared away while newer ones are there: a new chat, and one that was open, are answered by the newest"
    root = p.rig.root
    title = p.mine()
    p.say(p.fresh("before"))
    p.show("The short answer is", 20)
    p.done()
    was = root / "bin/claude"
    script = was.read_text()
    ran = root / "claude-builds-run"
    for v in ("2.1.9", "2.1.10", "2.0.88"):
        at = pathlib.Path(p.rig.env()["HOME"]) / f"Library/Application Support/Claude/claude-code/{v}/a1/claude.app/Contents/MacOS/claude"
        at.parent.mkdir(parents=True)
        at.write_text(script.replace("#!/bin/sh\n", f"#!/bin/sh\necho {v} >> '{ran}'\n"))
        at.chmod(0o755)
    was.rename(root / "claude-cleared-away")
    for name in ("a new chat", "the open one"):
        ran.unlink(missing_ok=True)
        if name == "a new chat":
            p.press(p.any("=New session", "New session"))
            p.settle(0.5, 5)
        else:
            with contextlib.closing(p.rig.host()) as h: h.ask("stop", session=p.rig.ids[p.key_of_chat])
            p.go_to(title)
        words = p.fresh(name)
        p.press(p.box)
        p.type(words)
        p.key("cmd+enter")
        p.until(lambda f: f.find(words, kind="text", inside=p.pane, last=True) and any("The short answer is" in l.text and l.rect.y > f.find(words, kind="text", inside=p.pane, last=True).rect.y for l in f.lines), f"{name} answered", 25)
        p.done()
        by = set(ran.read_text().split()) if ran.exists() else set()
        if name == "a new chat" or by: expect(by == {"2.1.10"}, f"{name} was answered by {by}")


@check("D-16", ways=(DARK,), s=60)
def far_chat_first(p):
    "The app opened again and gone straight to a chat on another host: its last words are there at once, and that host's chats are all listed, each once"
    p.go_to("Four hundred turns upstairs")
    p.again()
    began = time.time()
    p.go("Four hundred turns upstairs")
    p.until(lambda f: f.words(p.pane), "its text", 6)
    took = time.time() - began
    p.shot("far-chat-first.png")
    quick(took < 3, f"its text took {took:.1f} s")
    # (the oldest of them: what comes last)
    for title in ("Read the old log, upstairs 14", "Tall ones upstairs", "Willow"):
        p.row(title)
    p.settle(0.4, 4)
    p.shot("far-chats-listed.png")


def far_pictures(p, link):
    """A chat on Attic opened over a link of so many bytes a second, its dozen large pictures asked for and on their way. What's come by it since."""
    from checks.composer import noise
    far = p.rig.root / "attic/home/projects/clock/plates"
    far.mkdir(parents=True, exist_ok=True)
    for k in range(12): noise(far / f"plate{k}.png")
    with contextlib.closing(p.rig.host("attic")) as h:
        chat = next(c["id"] for c in h.chats().values() if c.get("title") == "Mend the attic window")
        h.ask("input", session=chat, msg={"type": "user", "message": {"role": "user", "content": "SAY " + "\n\n".join(f"![{k}]({far}/plate{k}.png)" for k in range(12)) + "\n\nall there."}})
        p.until(lambda f: h.chats()[chat]["state"] in ("idle", "stopped") and "all there." in json.dumps(p.rig.said(chat, "attic")[-3:]), "its plates said", 20)
    p.rest(0.5)
    p.rig.link("far", "slow", str(link))
    before = p.rig.went("far")[1]
    p.go("Mend the attic window")
    p.show("all there.", 15, inside=p.pane)
    for _ in range(4):
        p.scroll(p.pane, -p.pane.h * 0.9)
        p.rest(0.15)
    return lambda: p.rig.went("far")[1] - before


@check("6-22", own=True, ways=(DARK,), s=90)
def far_chat_past_pictures(p):
    "A chat on another host opens at once while another's large pictures are still coming over the same slow link"
    came = far_pictures(p, 1_000_000)
    began = time.time()
    p.go("Sweep the attic stairs")
    p.until(lambda f: len(f.words(p.pane).split()) > 30 and "all there." not in f.words(p.pane), "its text", 40)
    took, by = time.time() - began, came()
    p.shot("far-chat-past-pictures.png")
    expect(took < 5, f"its text took {took:.1f} s, {by} bytes of the pictures before it")
    p.rest(2)
    expect(came() > by + 1_000_000, f"the pictures were all there by then: {by}, {came()}")
    # (and they come all the same)
    p.go("Mend the attic window")
    last = [came()]
    p.until(lambda f: (last.append(came()) or last[-1] > 9_000_000), "the pictures too", 40)


@check("6-22", own=True, ways=(DARK,), s=90)
def far_picture_sent_past_pictures(p):
    "Words and a picture sent to a chat on another host get there while another chat's large pictures are still coming: it isn't left at 0 bytes sent"
    from checks.composer import picture
    p.go_to("Sweep the attic stairs")
    p.settle(0.3, 4)
    came = far_pictures(p, 1_000_000)
    p.go("Sweep the attic stairs")
    p.until(lambda f: p.box and "all there." not in f.words(p.pane), "it", 5)
    words = p.fresh("see this one")
    p.press(p.box)
    p.type(words)
    p.verb(f"dropfiles Message <- {picture('lantern.png', 1400, 900)}")
    p.need("Remove lantern.png", 4)
    began, zero = time.time(), 0
    p.key("cmd+enter")
    def there(f):
        nonlocal zero
        if any("Sending lantern.png: 0 " in l.text for l in f.lines): zero = time.time() - began
        return p.host_has(words, "attic", p.rig.ids["attic/willow-1"]) == 1
    p.until(there, "it with its host", 40)
    took, by = time.time() - began, came()
    p.shot("far-picture-past-pictures.png")
    expect(took < 6, f"it took {took:.1f} s, at 0 bytes till {zero:.1f}, {by} bytes of the pictures before it")


def waits_on(p, chat, **more):
    """A chat's wait on one of Attic's, as its host has one kept (`baude-daemon follow`): the program."""
    import rig as rigs
    with contextlib.closing(p.rig.host("attic")) as h: far = h.ask("hello", client="test")["server"]["id"]
    on = {"session": chat, "host": far, "kind": "chat", "text": "words nobody ever said", "offset": 0, "until": time.time() + 3600, "notify": True, "skip": 0, "resumed": True, **more}
    one = subprocess.Popen([str(rigs.DAEMON), "follow", "--socket", p.rig.d["sockets"]["workshop"], p.rig.ids["juniper"]],
                           stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, env={**p.rig.env("workshop"), "HOME": str(p.rig.root)})
    one.stdin.write(json.dumps(on) + "\n")
    one.stdin.close()
    one.stdin = None        # (`communicate` would write to it)
    return one


@check(own=True, ways=(DARK,), s=110)
def far_wait_reads_once(p):
    "A chat waiting on one of another host's over a slow link reads that one's transcript once, however long it takes, and goes on waiting; on one that's been archived it waits no more"
    chat = p.rig.ids["attic/willow-1"]
    at = next((p.rig.root / "attic").rglob(f"{chat}.jsonl"))
    line = next(x for x in reversed(at.read_text().splitlines()) if '"assistant"' in x)
    row = json.loads(line)
    with open(at, "a") as f:
        for k in range(40):
            row = {**row, "uuid": f"00000000-0000-4000-8000-{k:012}", "parentUuid": row["uuid"], "message": {**row["message"], "content": [{"type": "text", "text": base64.b64encode(os.urandom(60_000)).decode()}]}}
            f.write(json.dumps(row) + "\n")
    whole = at.stat().st_size * 4 / 3
    p.rig.link("far", "slow", "200000")     # (some 22 s of it: longer than a silent channel is kept)
    before = p.rig.went("far")[1]
    one = waits_on(p, chat)
    try:
        p.rest(whole / 200_000 + 24)
        came = p.rig.went("far")[1] - before
        expect(one.poll() is None, f"it's over: {one.stdout.read() if one.poll() is not None else ''}")
        expect(whole * 0.9 < came < whole * 1.25, f"{came} bytes came, of a transcript of {whole:.0f} as it's sent")
    finally:
        one.terminate()
    p.rig.link("far", "ok")
    with contextlib.closing(p.rig.host("attic")) as h: h.ask("archive", session=chat)
    two = waits_on(p, chat)
    try: said = two.communicate(timeout=10)[0]
    except subprocess.TimeoutExpired: two.kill(); raise Wrong("it still waits on a chat that's archived")
    expect(json.loads(said)["superseded"], f"it told of it: {said}")


@check(own=True, ways=(DARK,), s=90)
def waits_end_with_host(p):
    "However often a host starts again, each wait of its chats is followed once: what followed it before goes as the host does, updated or killed, and what an older version left running is ended"
    sock = p.rig.d["sockets"]["workshop"]
    def followers():
        out = subprocess.run(["ps", "-axww", "-o", "pid=,command="], capture_output=True, text=True).stdout
        (p.rig.root / "ps.txt").write_text(out)
        return {int(x.split()[0]) for x in out.splitlines() if sock in x and " follow --" in x}
    # (a Mac's `ps` can't be run in the hosts' sandbox: theirs says what was listed here)
    (p.rig.root / "bin/ps").write_text(f"#!/bin/sh\nexec cat {p.rig.root}/ps.txt\n")
    (p.rig.root / "bin/ps").chmod(0o755)
    with contextlib.closing(p.rig.host("attic")) as h:
        far = h.ask("hello", client="test")["server"]["id"]
        chats = list(h.chats())[:2]
    with contextlib.closing(p.rig.host("workshop")) as h:
        h.ask("hello", client="test")
        for c in chats:
            h.ask("waits_on", session=p.rig.ids["juniper"], done=False, on={"session": c, "host": far, "kind": "chat", "text": "words nobody ever said", "offset": 0, "until": time.time() + 86400, "notify": True, "key": c[:8]})
    left = waits_on(p, chats[0])            # (as versions up to 1.0.93 start one: nothing ends it)
    try:
        for how in ("updated", "killed"):
            for _ in range(40):
                was = followers()
                if len(was) == (3 if how == "updated" else 2): break
                time.sleep(0.25)
            expect(len(was) == (3 if how == "updated" else 2), f"{len(was)} follow its waits before it's {how}")
            if how == "updated":
                with contextlib.closing(p.rig.host("workshop")) as h:
                    h.ask("hello", client="test")
                    h.ask("quit", restart=True)
            else:
                pid = p.rig.d["pids"]["workshop"][0]
                os.kill(pid, signal.SIGKILL)
                with contextlib.suppress(ChildProcessError): os.waitpid(pid, 0)
                p.rig.start("workshop")
            for _ in range(60):
                time.sleep(0.25)
                left.poll()                 # (this check's own child: else it's listed when it's ended)
                now = followers()
                if len(now) == 2 and not now & was: break
            expect(len(now) == 2 and not now & was, f"its host {how}: {len(now)} follow its 2 waits, {len(now & was)} of them from before")
    finally:
        left.kill()


@check(own=True, ways=(DARK,), s=60)
def child_cut_short_answers(p):
    "A host restarted in the middle of a child's turn tells the chat that started it so once; and carried on with Continue, the child's answer still comes to that chat, once"
    chat, parent = p.rig.ids["juniper-0"], p.rig.ids["juniper"]
    def kept(id): return next(x for x in p.rig.root.rglob(f"{id}.jsonl") if "attic" not in x.relative_to(p.rig.root).parts)
    at = kept(chat)
    def say(h, text): h.ask("input", session=chat, msg={"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": text}]}})
    def told():
        mine = kept(parent).read_text()
        return mine.count("Host restarted"), mine.count('over=\\"finished\\"'), mine.count('over=\\"failed\\"')
    was = told()
    with contextlib.closing(p.rig.host("workshop")) as h:
        h.ask("hello", client="test")
        on = {"session": chat, "host": None, "kind": "chat", "text": "WORK 60", "offset": at.stat().st_size, "until": time.time() + 86400, "notify": True, "skip": 0, "key": "cut"}
        say(h, "WORK 60")
        h.ask("waits_on", session=parent, done=False, on=on)
        p.rest(4)
        h.ask("quit", restart=True)
    def since(): return tuple(a - b for a, b in zip(told(), was))
    for _ in range(60):
        if since()[0]: break
        p.rest(0.25)
    expect(since() == (1, 0, 0), f"as its host restarted it was told (restarted, finished, failed) {since()}")
    with contextlib.closing(p.rig.host("workshop")) as h:
        h.ask("hello", client="test")
        say(h, "Continue where you left off: a restart cut your last turn short.")
    for _ in range(80):
        if since()[1]: break
        p.rest(0.25)
    p.rest(2)
    expect(since() == (1, 1, 0), f"once the child went on and answered it was told {since()}")


@check(own=True, ways=(DARK,), s=60)
def far_child_cut_short_answers(p):
    "The same of a chat on another host, as that host restarts: cut short, told of once, and its answer once it has gone on"
    chat = p.rig.ids["attic/willow-1"]
    at = next(x for x in p.rig.root.rglob(f"{chat}.jsonl") if "attic" in x.relative_to(p.rig.root).parts)
    def say(h, text): h.ask("input", session=chat, msg={"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": text}]}})
    def over(one):
        try: return json.loads(one.communicate(timeout=25)[0])
        except subprocess.TimeoutExpired: one.kill(); raise Wrong("nothing came of it")
    how = {"text": "WORK 60", "offset": at.stat().st_size, "resumed": False}
    with contextlib.closing(p.rig.host("attic")) as h:
        h.ask("hello", client="test")
        say(h, "WORK 60")
        p.rest(2)
        one = waits_on(p, chat, **how)
        p.rest(3)
        h.ask("quit", restart=True)
    got = over(one)
    expect(got.get("cut") and not got["superseded"], f"as its host restarted: {got}")
    two = waits_on(p, chat, **how, cut=True)
    try:
        p.rest(4)
        expect(two.poll() is None, "it's told of again")
        with contextlib.closing(p.rig.host("attic")) as h:
            h.ask("hello", client="test")
            say(h, "Continue where you left off: a restart cut your last turn short.")
        got = over(two)
    finally: two.kill()
    expect(got["over"] == "finished" and got["text"] and not got["cut"], f"once it went on: {got}")


@check(own=True, ways=(DARK,), s=40)
def host_away_is_no_answer(p):
    "A chat waiting on one of a host that isn't in the mesh just now isn't told that it failed: it goes on waiting"
    one = waits_on(p, p.rig.ids["attic/willow-1"], host="0f0e0d0c-0b0a-4908-8706-050403020100")
    try:
        p.rest(8)
        expect(one.poll() is None, f"it's over: {one.stdout.read() if one.poll() is not None else ''}")
    finally: one.kill()


@check("6-22", own=True, ways=(DARK,), s=80)
def far_page_lost(p):
    "What a chat on another host is asked for is lost on its way while its host is there all along: it's asked for again by itself, and the chat's there without the app being opened again"
    p.row("Sweep the attic stairs")
    p.rig.link("far", "ignore", '"op":"transcript"')
    p.go("Sweep the attic stairs")
    p.rest(4)
    expect(len(p.now.words(p.pane).split()) < 30, "it was there at once: nothing was lost")
    p.until(lambda f: len(f.words(p.pane).split()) > 30, "its text, asked for again", 45)
    expect("Can't connect" not in p.now.all, "its host is said to be gone")
    p.shot("far-page-lost.png")


@check("6-22", own=True, ways=(DARK,), s=80)
def far_upload_lost(p):
    "What a picture's host is asked as it's sent is lost on its way while it's there all along: it goes on by itself, and isn't left at 0 bytes sent"
    from checks.composer import picture
    p.go_to("Sweep the attic stairs")
    p.settle(0.3, 4)
    words = p.fresh("and this one")
    p.press(p.box)
    p.type(words)
    p.verb(f"dropfiles Message <- {picture('wick.png', 1400, 900)}")
    p.need("Remove wick.png", 4)
    p.rig.link("far", "ignore", '"op":"attach_file"')
    p.key("cmd+enter")
    p.until(lambda f: any("Sending wick.png: 0 " in l.text for l in f.lines), "it at 0 bytes", 5)
    p.rest(3)
    expect(any("Sending wick.png: 0 " in l.text for l in p.now.lines), "it got on at once: nothing was lost")
    p.until(lambda f: p.host_has(words, "attic", p.rig.ids["attic/willow-1"]) == 1, "it with its host", 45)
    p.until(lambda f: not any("Sending wick.png" in l.text for l in f.lines), "nothing more said of it going", 5)
    p.shot("far-upload-lost.png")
