"""Hosts, their restart, and the other dialogs."""
import hashlib, json, os, re, signal, socket, subprocess, threading, time, uuid
from checks import *

# The hosts are ours, not the reference ones.
OURS = bool(os.environ.get("BAUDE_DAEMON"))
ASKS = {"Quit Baude": ("Quit Baude?", "Quit"), "Restart Baude": ("Restart Baude?", "Restart"), "Restart Daemon": ("Restart ", "Force Restart")}


def sent(p):
    """What the app has said to any host or asked of its shell, but for its heartbeat."""
    text = (p.rig.root / "apps" / p.name / "wire").read_text(errors="replace")
    return [line for line in text.splitlines() if re.search(r'"op": ?"(quit|restart|restart_status|update)"|^! (run /bin/sh|quits)', line)]


@check("2-55", "3-12", own=True, s=90)
def asks_first(p):
    "☰'s Quit Baude, Restart Baude and Restart Daemon ask first, and nothing's sent as one opens, on Escape, on Enter, by Cancel, by a press beside"
    p.see("New session")
    for row, (heading, does) in ASKS.items():
        for way in ("esc", "enter", "cancel", "beside"):
            before = sent(p)
            p.key("cmd+k"); p.see("out of", 6)
            p.type(row); p.settle(0.2, 4)
            p.key("enter")
            p.until(lambda f: any(t.text.startswith(heading) for t in f.texts) and f.find("Cancel") and f.find(does), f"{row}'s question", 5)
            p.rest(2.5)
            if way == "cancel": p.press("Cancel")
            elif way == "beside": p.press((20, p.now.size[1] - 20) if hasattr(p.now, "size") else (20, 740))
            else: p.key(way)
            p.until(lambda f: not f.find("Cancel"), f"{row} closed by {way}", 4)
            p.rest(0.3)
            expect(sent(p) == before, f"{row}, {way}: {sent(p)[len(before):]}")



class Ear:
    """What listens where an Emission would: it only keeps what it's told."""
    def __init__(self, at):
        self.said, self.s = "", socket.socket(socket.AF_UNIX)
        self.s.bind(str(at))
        self.s.listen(4)
        threading.Thread(target=self.hear, daemon=True).start()

    def hear(self):
        while True:
            c, _ = self.s.accept()
            self.said += c.recv(4096).decode()
            c.close()


@check("P598-1", "2-55", ways=(DARK,), own=True, s=90)
def quit_all(p):
    "☰'s Quit Baude says what runs, and then stops the host, each Bot's browser, the person's own Emission and Baude itself, but not the browser of its own pages"
    if not rigs.MAC: raise NotBuilt("a Mac's Emission here")
    p.mine()
    p.say("WORK 60")
    p.until(p.is_working, "working", 8)
    env, own = p.rig.env("near" if p.near else p.which), p.rig.root / "apps" / p.name
    run = pathlib.Path(env["BAUDE_RUNTIME_DIR"]) / "emission-blood"
    run.mkdir(mode=0o700, exist_ok=True)
    of = lambda what: run / (hashlib.sha1(f"{own}/data/baude/emission-blood\0{what}".encode()).hexdigest()[:20] + ".sock")
    bot, home = Ear(of("a-bot")), of("home")
    expect(home.exists(), "Baude doesn't listen where its host asks it to have a Bot's browser")
    more = p.rig.root / "apps/emission"
    more.mkdir(parents=True, exist_ok=True)
    window = subprocess.Popen(rigs.boxed(p.rig.root, [p.app]), cwd=more, stdin=subprocess.DEVNULL, stdout=open(more / "log", "wb"), stderr=subprocess.STDOUT, start_new_session=True,
                              env={**env, "HOME": str(more), "BAUDE_APP": "emission", "BAUDE_QUIET": "1", "BAUDE_BLOOD_HOME": str(more / "app"), "BAUDE_NEW_TAB": "about:blank"})
    try:
        end = time.time() + 15
        while not list(run.glob("window-*.sock")):
            expect(time.time() < end and window.poll() is None, f"Emission's window never listened: {(more / 'log').read_text()[-400:]}")
            p.rest(0.2)
        pick(p, "Quit Baude")
        p.until(lambda f: f.find("Cancel") and any("host process: " in t.text for t in f.texts), "what runs", 5)
        p.shot("quit-all.png")
        p.rest(0.5)
        expect(not bot.said and window.poll() is None, "it was told to go before anybody said so")
        p.press("=Quit")
        end = time.time() + 12
        while not (p.over() and window.poll() is not None and bot.said):
            expect(time.time() < end, f"Baude gone {p.over()}, Emission's window gone {window.poll()}, a Bot's browser told {bot.said!r}")
            time.sleep(0.1)
        expect('"quit"' in bot.said, f"a Bot's was told {bot.said!r}")
        expect(not home.exists(), "Baude left the socket it listened at")
        expect(window.returncode == 0 and not list(run.glob("window-*.sock")), f"Emission's window ended with {window.returncode}, left {list(run.glob('window-*'))}")
        with socket.socket(socket.AF_UNIX) as s:
            expect(s.connect_ex(f"{p.rig.env(p.which)['BAUDE_RUNTIME_DIR']}/host.sock") != 0, "the host still answers")
    finally:
        if window.poll() is None: os.killpg(window.pid, signal.SIGKILL)


class PresentOnes:
    """Stand-ins for the owner's present Emissions, at the sockets the Rust one has and by the names its program has: ours may neither reach nor start one."""
    def __init__(self, p):
        self.reached, self.went, self.socks = [], p.rig.root / "present-started", []
        for which in ("workshop", "near"):
            env = p.rig.env(which)
            run = pathlib.Path(env["BAUDE_RUNTIME_DIR"]) / "emission"
            run.mkdir(mode=0o700, parents=True, exist_ok=True)
            home, space = pathlib.Path(env["XDG_DATA_HOME"]) / "baude/emission", uuid.UUID("6b1f0d3e-3c4e-4f51-9b0e-7a1e5e6d2c11")
            of = lambda who: hashlib.sha1(f"{home}\0{who}".encode()).hexdigest()[:20] + ".sock"
            for name in (of(uuid.uuid5(space, "bot:chats")), of(uuid.uuid5(space, "Default")), of("home"), "window-1.sock", f"window-{os.getpid()}.sock"):
                s = socket.socket(socket.AF_UNIX)
                s.bind(str(run / name))
                s.listen(8)
                self.socks.append(s)
                threading.Thread(target=self.hear, args=(s, name), daemon=True).start()
        for name in ("emission", "emission-gpui"):
            at = p.rig.root / "bin" / name
            at.write_text(f"#!/bin/sh\necho \"$0 $*\" >> '{self.went}'\nsleep 5\n")
            at.chmod(0o755)

    def hear(self, s, name):
        while True:
            try: c, _ = s.accept()
            except OSError: return
            self.reached.append(name)
            c.close()

    def untouched(self, when):
        time.sleep(0.5)
        expect(not self.reached and not self.went.exists(), f"{when}: the present Emission was reached at {self.reached}, started as {self.went.read_text() if self.went.exists() else 'nothing'}")


@check("P598-1", "P504-1", ways=(DARK,), own=True, s=90)
def present_left_alone(p):
    "The present Emission is neither reached nor started by ours: for a Bot's browser, an address opened or Quit Baude, with one of ours running or none"
    from checks.browser import OURS, asked, by_claude, open_page, panel_of
    if not OURS: raise NotBuilt("the Rust host's Emission is the present one")
    present = PresentOnes(p)

    def tabs(when):
        try: said = json.dumps(by_claude(p, op="tabs"))
        except RuntimeError as e: said = str(e)
        present.untouched(f"a Bot's browser, {when}")
        return said
    # none of ours to be had: a Bot's browser says so, and the present one isn't started in its place
    ours = p.rig.root / "bin/emission-blood-agent"
    ours.rename(ours.with_name("put-by"))
    said = tabs("none of ours to be had")
    expect("isn't installed" in said, f"a Bot's browser with none of ours here: {said[:300]}")
    ours.with_name("put-by").rename(ours)
    # none running, then one that is
    for when in ("none of ours running", "ours running"):
        said = tabs(when)
        expect('"tabs"' in said, f"a Bot's browser, {when}: {said[:300]}")
    open_page(p, panel_of(p), "http://127.0.0.1/harbour")
    present.untouched("an address opened in the panel")
    pick(p, "Browser")
    p.rest(1)
    present.untouched("Browser on this computer")
    pick(p, "Quit Baude")
    p.until(lambda f: f.find("Cancel") and any("host process: " in t.text for t in f.texts), "what runs", 5)
    p.rest(0.5)
    p.press("=Quit")
    end = time.time() + 12
    while not p.over():
        expect(time.time() < end, "Baude's still there")
        time.sleep(0.1)
    time.sleep(1)
    present.untouched("Quit Baude")


def pick(p, row):
    """One of ☰'s rows, by ⌘K."""
    p.key("cmd+k"); p.see("out of", 6)
    p.type(row); p.settle(0.2, 4)
    p.key("enter")


@check("3-17", "5-97", web=True, s=90)
def mesh_of_all(p):
    "☰ → Mesh lists every machine with its code; Restart… asks first; Rename and Remove are in a machine's ⋮ and Escape goes back a step at a time"
    pick(p, "Mesh")
    p.until(lambda f: all(any(t.text == n for t in f.texts) for n in ("Workshop", "Attic", "Daemon")), "both machines", 8)
    if not isinstance(p, Web):                  # (a page isn't on the host's own machine)
        p.until(lambda f: any(t.text == "Baude" for t in f.texts), "this app under its machine", 5)
    p.shot(f"mesh-{'light' if p.light else 'dark'}-{p.width if hasattr(p, 'width') else ''}.png")
    # (its left edge, wherever that is: no ring round all of the card)
    at, blue = p.pixels(), []
    for x in range(4, int(p.now.size[0]) - 4):
        r, g, b = at(x, 420)
        if b > 180 and b - r > 90: blue.append((x, r, g, b))
    expect(not blue, f"a ring round the dialog: {blue[:4]}")
    p.press("=Restart…")
    p.until(lambda f: f.find("Force Restart") and f.find("Cancel"), "its question", 5)
    p.key("enter")
    p.until(lambda f: not f.find("Force Restart") and f.find("=Restart…"), "Mesh again", 5)
    # (another machine's Rename and Remove are in its ⋮, not beside Restart)
    expect(not p.now.find("=Rename") and not p.now.find("=Remove"), "Rename or Remove stands in the row itself")
    p.press(p.see("=More", 3, kind="control", last=True))
    p.see("=Rename", 3)
    p.see("=Remove", 1)
    p.shot(f"mesh-more-{'light' if p.light else 'dark'}.png")
    p.press("=Rename")
    p.until(lambda f: f.field and "Attic" in f.field.value, "its name to write", 4)
    p.key("esc")
    p.until(lambda f: not f.field and f.find("=Restart…"), "Mesh once more", 5)
    p.key("esc")
    p.until(lambda f: not f.find("=Restart…"), "Mesh closed", 5)


@check("6-304", "1-100", web=True, s=60)
def changelog(p):
    "☰ → Changelog opens, with commits or that there are none, and closes"
    pick(p, "Changelog")
    p.until(lambda f: any(t.text == "No changelog" for t in f.texts) or f.find("Show ") or any(re.search(r"\d{4}, \d\d:\d\d", t.text) for t in f.texts), "commits", 10)
    p.shot(f"changelog-{'light' if p.light else 'dark'}.png")
    p.key("esc")
    p.until(lambda f: not any(t.text == "Changelog" for t in f.texts), "it closed", 5)


@check("1-55", web=True, s=60)
def transcript_copied(p):
    "☰ → Copy Transcript for an Issue puts the chat on the clipboard, who said what"
    p.go("Fix the slow clock")
    p.until(lambda f: f.words(p.pane), "its text", 20)
    pick(p, "Copy Transcript")
    p.see("Transcript copied", 5)
    text = p.copied()
    expect("Session: " in text or "Session:" in text, text[:300])
    expect(re.search(r"^## User · \d{4}-\d\d-\d\d \d\d:\d\d:\d\d$", text, re.M), text[:600])
    expect(re.search(r"^## Claude \(\S+\) · \d{4}-\d\d-\d\d", text, re.M), text[:600])
    expect(re.search(r"^Copied: +\d{4}-\d\d-\d\d \d\d:\d\d:\d\d \+0000$", text, re.M), text[:900])


@check("4-94", "5-24", "5-26", "6-121", "6-128", "7-21", "7-22", "6-302", "P768-1", web=True, own=True, s=90)
def manners(p):
    "A dialog has the keys as it opens, Tab goes round its own buttons, the wheel moves nothing behind it, Enter and Escape answer it"
    from checks.left import menu, item
    title = p.spare()
    on = lambda f: next((c.name for c in f.controls if c.id == f.focus), "")
    menu(p, title)
    for words in ("Rename", "Move to Trash", "Promote"):
        expect(not p.now.find(words + "…"), f"{words}… in a menu")
    item(p, "Move to Trash")
    p.until(lambda f: on(f) == "Cancel", "the keys on Cancel", 3)
    cancel, does = p.need("=Cancel", role="button"), p.need("=Move to Trash", role="button")
    expect(abs(cancel.rect.h - 34) < 1 and abs(does.rect.h - 34) < 1, f"buttons {cancel.rect.h} and {does.rect.h} tall, not 34")
    went, looks = [], []
    edge, inside = (cancel.rect.x + 0.75, cancel.rect.cy), (cancel.rect.x + 6, cancel.rect.cy)
    blue = lambda c: c[2] - c[0]
    for next_ in ["Move to Trash", "Cancel"] * 2:
        p.key("tab")
        p.until(lambda f: on(f) == next_, f"Tab to go to {next_} after {went}", 2)
        p.settle(0.2, 2)
        went.append(on(p.now))
        get = p.pixels()
        looks.append((blue(get(*edge)), get(*inside)))
    expect(looks[1][0] > looks[0][0] + 25, f"no ring round Cancel as Tab comes to it: {looks}")
    expect(looks[1][1] == looks[0][1], f"Cancel looks pressed as Tab comes to it: {looks}")
    p.shot(f"tab-{'light' if p.light else 'dark'}.png")
    expect(went == ["Move to Trash", "Cancel"] * 2, f"Tab went to {went}")
    p.key("shift+tab")
    p.until(lambda f: on(f) == "Move to Trash", "Shift+Tab to go back to Move to Trash", 2)
    # (rows may come or change by themselves meanwhile, another host's too, and the list keeps its place: turned, none is where it was)
    rows = lambda: {(t.text, round(t.rect.y)) for t in p.now.texts if p.side.holds(t.rect.x, t.rect.y) and not t.icon}
    behind = rows()
    p.scroll((40, 500), 400); p.scroll(cancel, 400); p.rest(0.3)
    expect(len(behind & rows()) > len(behind) / 2, "the wheel moved what's behind")
    p.key("esc")
    p.gone("=Cancel", 2)
    menu(p, title)
    p.press("Rename", kind="text")
    p.until(lambda f: f.field and f.field.value == title, "its name, with the keys", 3)
    expect(abs(p.now.field.rect.h - 34) <= 2, f"its box is {p.now.field.rect.h} tall")
    p.type("x")
    p.until(lambda f: f.field and f.field.value == "x", "all of it typed over", 2)
    p.key("esc")
    p.gone("=Cancel", 2)
    expect(p.now.find(title, inside=p.side), "Escape renamed it")


@check("P2298", own=True, s=60)
def changelog_given_out(p):
    "Where no host has a checkout, as with an app that was given out, the Changelog is of the commits packed with the app: newest first, no merges, fifty and then the rest"
    p.quit()
    made = p.rig.root / "commits"
    at = int(time.time()) - 86400
    lines = [f"{n:07x}\x1f{at + n * 60}\x1f{n - 1:07x}\x1fTrim lamp {n}" for n in range(60, 1, -1)] + [f"{1:07x}\x1f{at}\x1f\x1fThe first lamp"]
    made.write_text("\n".join([f"{99:07x}\x1f{at + 9000}\x1f{60:07x} {59:07x}\x1fMerge the lamps", *lines]) + "\n")
    p.more["BAUDE_COMMITS"] = str(made)
    p.start()
    p.see("New session", 20)
    pick(p, "Changelog")
    p.until(lambda f: f.find("Trim lamp 60"), "the newest", 8)
    p.shot("changelog-given-out.png")
    expect(p.now.find(f"Version {60:07x}"), "it isn't said whose they are")
    expect(not p.now.find("Merge the lamps"), "a merge is listed")
    for _ in range(12):
        if p.now.find("Show 10 more"): break
        p.scroll(tuple(x / 2 for x in p.now.size[:2]), 900); p.settle(0.2, 3)
    p.press("Show 10 more")
    p.until(lambda f: not f.find("Show 10 more"), "the rest", 4)


@check("3-17", "5-97", "6-304", web=True, own=True, s=120)
def mesh_behind(p):
    "Mesh with a machine behind: how far, Update on it alone, Update All; a commit opens the Changelog for it, fifty and the rest"
    code = p.rig.code()
    p.see("New session", 20)
    pick(p, "Mesh")
    p.until(lambda f: any(t.text == "Newest" for t in f.texts) and any(re.fullmatch(r"\d+ commits? behind", t.text) for t in f.texts), "how far behind", 30)
    p.shot(f"behind-{'light' if p.light else 'dark'}.png")
    expect(len([c for c in p.now.controls if c.name == "Update"]) == 1, f"Update on {[c.name for c in p.now.controls if 'Update' in c.name]}")
    p.need("=Update All", role="button")
    p.press("=" + code["workshop"][:7])
    p.until(lambda f: any(t.text.startswith("Version " + code["workshop"][:7]) for t in f.texts), "that commit's changelog", 10)
    p.shot(f"commits-{'light' if p.light else 'dark'}.png")
    expect(not any(t.text == "Merge the hinge" for t in p.now.texts), "a merge is listed")
    expect(any(re.fullmatch(r"\d+ \w+ \d{4}, \d\d:\d\d", t.text) for t in p.now.texts), "a commit's time isn't on a 24-hour clock")
    for _ in range(12):
        if p.now.find("Show 11 more"): break
        p.scroll(tuple(x / 2 for x in p.now.size[:2]), 900); p.settle(0.2, 3)
    p.press("Show 11 more")
    p.until(lambda f: not f.find("Show 11 more"), "the rest", 4)
    p.key("esc")
    p.until(lambda f: f.find("=Update All"), "Mesh again", 5)
    # (the page keeps no list of what it sent: there, that Attic comes to the newest says it)
    kept = (p.rig.root / "apps" / p.name / "wire").exists()
    before = sent(p) if kept else []
    p.press("=Update", role="button")
    if kept:
        asks = lambda: [l for l in sent(p)[len(before):] if re.search(r'"op": ?"update"', l) and " > " in l]
        p.until(lambda f: asks(), "it asked", 5)
        expect(len(asks()) == 1, f"sent {asks()}")
        # (over the mesh the reference host's Attic lets nobody write: that it wouldn't is said. Ours has its person's machines as itself, and the page comes by the server)
        if not OURS:
            p.until(lambda f: any("Attic couldn't update" in t.text for t in f.texts), "why it didn't", 8)
            return
    p.until(lambda f: sum(t.text == "Newest" for t in f.texts) == 2, "both on the newest, the one that was behind back again", 60)
    expect(not p.now.find("=Update", role="button") and not p.now.find("=Update All"), "Update is still there with nothing behind")
    p.shot(f"updated-{'light' if p.light else 'dark'}.png")


@check("3-17", "P955-1", web=True, own=True, s=90)
def mesh_update_waits(p):
    "Update on a machine with a chat at a command: Waiting For names it, and the machine's on the newest once that's done"
    p.rig.code()
    h = p.rig.host("attic")
    chat = next(c for c in h.chats().values() if c.get("title") and not c.get("bot") and not c.get("archived") and c.get("state") not in ("working", "waiting"))
    p.see("New session", 20)
    pick(p, "Mesh")
    p.until(lambda f: any(re.fullmatch(r"\d+ commits? behind", t.text) for t in f.texts), "how far behind", 30)
    h.ask("input", session=chat["id"], msg={"type": "user", "message": {"role": "user", "content": "STEPS 1 20"}})
    p.rest(1.5)
    p.press("=Update", role="button")
    if (p.rig.root / "apps" / p.name / "wire").exists() and not OURS:
        p.until(lambda f: any("Attic couldn't update" in t.text for t in f.texts), "why it didn't", 8)
        return
    p.until(lambda f: any("it starts once 1 thing running there is done" in t.text for t in f.texts), "what it waits for", 12)
    p.rest(0.6)
    p.shot(f"waits-{'light' if p.light else 'dark'}.png")
    p.until(lambda f: any(chat["title"][:12] in t.text for t in f.texts), "the chat that's at work", 4)
    # Waiting For: that chat a row of its own, and closing it calls nothing off.
    p.press(p.see("=Details", 4))
    p.until(lambda f: f.find("Force Restart") and any(chat["title"][:12] in t.text for t in f.texts), "Waiting For with the chat's row", 5)
    p.rest(0.6)
    p.shot(f"waiting-for-{'light' if p.light else 'dark'}.png")
    p.key("esc")
    p.until(lambda f: not f.find("Force Restart"), "it closed", 4)
    p.until(lambda f: sum(t.text == "Newest" for t in f.texts) == 2, "both on the newest once it's done", 50)


@check("5-25", web=True, s=60)
def menu_by_drag(p):
    "A menu's button opens it on the press, letting go over an item picks it; pressed twice it's shut and stays shut"
    top = Rect(0, 0, p.edge, 280)
    all_ = p.see("=All hosts", 10, inside=top)
    p.grab(all_)
    entry = p.see("=Attic", 2, kind="text", inside=Rect(0, all_.rect.bottom, p.edge, 160))
    p.move(entry, steps=8)
    p.drop()
    p.see("All hosts (1)", 4, inside=top)
    p.gone("local", 3, kind="text", inside=Rect(0, all_.rect.bottom, p.edge, 60))
    p.settle(0.4, 4)
    b = p.see("All hosts (1)", inside=top)
    shut = lambda f: not f.find("Search", kind="text", inside=Rect(0, b.rect.bottom, p.edge, 70))
    p.press(b)
    p.until(lambda f: not shut(f), "the list", 3)
    p.press((b.rect.cx, b.rect.cy))
    p.until(shut, "it shut", 3)
    p.rest(0.6)
    expect(shut(p.now), "it opened again by itself")


@check("6-303", web=True, s=60, ways=(Way(False, (700, 600)), Way(True, (700, 600))))
def long_names_wrap(p):
    "A dialog with a long name in it wraps inside itself, all of it readable, its buttons whole"
    from checks.left import menu, item
    title = p.spare()
    long = "A chat with a name of sixty letters and more so that it wraps over"
    menu(p, title)
    item(p, "Rename")
    p.until(lambda f: f.field and f.field.value == title, "its name in the box", 4)
    p.key("cmd+a")
    p.type(long)
    p.key("enter")
    p.rest(0.6)                                 # (never still: the caret goes on)
    menu(p, long)
    item(p, "Move to Trash")
    no = p.see("=Cancel", 4)
    p.settle(0.3, 4)
    f = p.now
    ask = [l for l in f.lines if l.rect.x > 60 and l.rect.right < 640 and no.rect.y - 260 < l.rect.y < no.rect.y]
    said = " ".join(l.text for l in ask)
    expect("wraps over" in said, f"its name isn't whole: {said[:400]}")
    for c in (no, p.see("=Move to Trash", kind="control")):
        expect(c.rect.x >= 20 and c.rect.right <= 680 and c.rect.bottom <= 590, f"{c.name} is cut: {c.rect}")
    p.key("esc")


def _restart_fixture(p):
    where = "workshop" if isinstance(p, Desktop) else "attic"
    h = p.rig.host(where)
    # This check has a private rig. Its background WORK turns can enter the list mid-check.
    if where == "workshop":
        import heavy
        for key in heavy.LIVE:
            h.ask("stop", session=p.rig.ids[key])
    return where, h


def _restart_of(p, where):
    """The reference host permits restart locally. Mesh rows can arrive in either order."""
    if not p.now.find("=Mesh", inside=Rect(p.edge, 0, 2000, 2000)):
        p.press(p.any("=Menu", "open-menu"))
        top = p.see("Copy Transcript", 5)
        p.settle(0.3, 4)
        if not p.now.find("=Mesh"):
            p.scroll(top, 2000)
            p.settle(0.3, 4)
        p.press(p.see("=Mesh", 3))
    def beside(f):
        name = f.find("=" + where.capitalize(), kind="text", last=True)
        return name and next((l for l in f.lines if l.text in ("Restart", "Restart…") and abs(l.rect.cy - name.rect.cy) < 14 and l.rect.x > name.rect.right), None)
    p.press(p.until(beside, "Restart beside " + where, 10))
    p.until(lambda f: f.find("Force Restart"), "Waiting For", 6)


def _waited_for(f):
    """That box, its rows' names' places, and the rules across it."""
    force = f.find("Force Restart").rect
    box = min((Rect(*x[4:8]) for x in f.raw["fill"] if x[4] < force.x - 60 and x[4] + x[6] > force.right + 60 and x[5] < force.y - 60 and x[5] + x[7] >= force.bottom and x[6] < 800), key=lambda r: r.w * r.h)
    rows = sorted((c.rect for c in f.controls if "See Thread" in (c.name or "") and box.holds(c.rect.cx, c.rect.cy)), key=lambda r: r.y) or sorted((l.rect for l in f.lines if "See Thread" in l.text and box.holds(l.rect.cx, l.rect.cy)), key=lambda r: r.y)
    rules = sorted({round(x[1]) for x in f.raw["fill"] if x[3] <= 1.6 and x[2] > 300 and box.holds(x[0] + x[2] / 2, x[1]) and rows and rows[0].y - 16 < x[1] < force.y - 8})
    return box, rows, rules


@check("3-15", web=True, own=True, s=80)
def rules_between_rows(p):
    "Waiting For with one row has no line under it and no empty band below; with three it has two lines, each between two rows"
    where, h = _restart_fixture(p)
    idle = [c for c in h.chats().values() if c.get("title") and not c.get("archived") and not c.get("bot") and c.get("state") not in ("working", "waiting")][:3]
    work = lambda c: h.ask("input", session=c["id"], msg={"type": "user", "message": {"role": "user", "content": "STEPS 1 90"}})
    low = {}
    for n, more in ((1, idle[:1]), (3, idle[1:])):
        for c in more: work(c)
        if n == 1: _restart_of(p, where)
        p.until(lambda f: len(_waited_for(f)[1]) == n, f"{n} at work", 12)
        p.settle(0.4, 6)
        box, rows, rules = _waited_for(p.now)
        p.shot(f"waiting-rows-{n}-{p.name}.png")
        expect(len(rules) == n - 1 and all(a.bottom <= y <= b.y + 1 for a, b, y in zip(rows, rows[1:], rules)), f"{n} rows at {[(r.y, r.bottom) for r in rows]} have lines at {rules}")
        low[n] = p.now.find("Force Restart").rect.y - rows[-1].bottom
    expect(abs(low[1] - low[3]) <= 2 and low[1] < 60, f"under the last row there's {low}")
    p.key("esc")


@check("3-14", web=True, own=True, s=110)
def waiting_live(p):
    "Waiting For has a row, with See Thread, for each chat a restart waits for; one that's done leaves it within two seconds, the last leaves Nothing running, and nothing restarts while it's open; Force Restart goes at once, and what was queued is there after"
    where, h = _restart_fixture(p)
    idle = [c for c in h.chats().values() if c.get("title") and not c.get("archived") and not c.get("bot") and c.get("state") not in ("working", "waiting")][:2]
    put = lambda c, words: h.ask("input", session=c["id"], msg={"type": "user", "message": {"role": "user", "content": words}})
    names = [c["title"][:12] for c in idle]
    key = idle[0]["id"]
    for c, s in zip(idle, (22, 34)): put(c, f"STEPS 1 {s}")
    _restart_of(p, where)
    p.until(lambda f: len(_waited_for(f)[1]) == 2 and all(f.has(n) for n in names), "a row for each", 10)
    p.press(p.need("=Restart", kind="control"))
    p.press(p.see("Details", 6))
    p.until(lambda f: f.find("Force Restart") and h.ask("restart_status").get("paused"), "Details holds the restart", 6)
    busy = lambda: {b.get("name", "")[:12] for b in h.ask("restart_status")["blockers"]}
    p.until(lambda f: names[0] not in busy(), "the first done", 40)
    p.until(lambda f: len(_waited_for(f)[1]) == 1 and f.has(names[1]), "its row gone, the other's there", 2)
    p.until(lambda f: not busy(), "the second done", 40)
    p.until(lambda f: f.has("Nothing running"), "Nothing running", 2)
    p.rest(4)
    expect(h.ask("restart_status").get("paused") and p.now.find("Force Restart"), "it restarted while it's open")
    p.key("esc")
    p.until(lambda f: f.find("Daemon restarted"), "restart after closing Details", 35)
    h = p.rig.host(where)
    # and at once, with a message waiting its turn
    words = p.fresh("still waiting its turn")
    p.rest(3)
    put(idle[0], "STEPS 1 60")
    p.until(lambda f: busy(), "at work again", 15)
    h.ask("queue", session=key, add=[{"id": str(uuid.uuid4()), "text": words, "content": words}])
    _restart_of(p, where)
    p.press(p.need("=Force Restart", role="button"))

    def gone(_):
        try: h.ask("restart_status")
        except (OSError, ValueError): return True

    p.until(gone, "its host gone", 8)

    def there(_):
        try: return words in json.dumps(p.rig.said(key, where), ensure_ascii=False) or words in json.dumps(p.rig.host(where).chats().get(idle[0]["id"], {}), ensure_ascii=False)
        except (OSError, ValueError): return False      # (it's starting)
    p.until(there, "what was queued, there after", 40)

@check("5-25", own=True, s=90)
def far_host_menu(p):
    "The host menu still chooses the right row by drag with a slow mesh connection"
    p.rig.link("far", "slow")
    try:
        menu_by_drag(p)
    finally:
        p.rig.link("far", "ok")


@check("4-96", "5-26", ways=(DARK, LIGHT))
def menu_labels(p):
    "Databases and Add Subscription have no ellipsis, nor do the chat row actions"
    p.go_to("Fix the slow clock")
    p.right(p.row("Fix the slow clock"))
    p.see("=Move to Trash", kind="text")
    p.see("=Rename", kind="text")
    p.see("=Promote", kind="text")
    p.move(p.see("=Move to Group", kind="text"))
    p.see("=New Group", kind="text")
    p.key("esc")
    p.gone("=New Group", kind="text")
    if p.now.find("=Move to Trash"): p.key("esc")
    p.gone("Move to Trash")
    p.press(p.any("open-menu", "=Menu"))
    p.see("=Databases", kind="text")
    p.press(p.see("=Settings", kind="text"))
    p.press(p.see("=Subscriptions", 5, role="button"))
    p.see("=Add Subscription", 5, kind="text")
