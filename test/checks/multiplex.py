"""Multiplex, the app of its own: a window of terminals and nothing else."""
import os, signal, socket, threading
from checks import *
from checks.terminal import FACES, OWN, prompt, rows, run, says, script

HUNG_UP = """import signal, sys, time
def over(*_):
    open(sys.argv[1], "w").write("hung up")
    sys.exit()
signal.signal(signal.SIGHUP, over)
print("runs", flush=True)
while True: time.sleep(0.1)
"""

ASKS = """import os, select, sys, termios, tty
was = termios.tcgetattr(0)
tty.setraw(0)
os.write(1, b"\\033[c\\033[>q\\033[6n")
got = b""
while select.select([0], [], [], 1.5)[0]: got += os.read(0, 200)
termios.tcsetattr(0, termios.TCSADRAIN, was)
print("answered" if got.count(b"\\033") >= 3 else got)
"""


def head(f):
    """What its top says, its name first."""
    return [l.text for l in f.lines if l.rect.bottom < 46]


def strip(f):
    """Its tabs' names, from the left; none with one terminal."""
    return [w.text for w in sorted(f.texts, key=lambda w: w.rect.x) if 46 <= w.rect.cy < 82 and w.face not in FACES and re.search(r"\w", w.text) and w.text.isprintable()]


def plain(p):
    """A shell of known habits."""
    prompt(p, 15)
    run(p, "export LC_ALL=C.UTF-8 PS1='$ '; clear")
    p.until(lambda f: rows(f) == ["$"], "a clear screen", 10)


def ends(p, how, s=6):
    end = time.time() + s
    while not p.over():
        expect(time.time() < end, f"it's still there after {how}")
        time.sleep(0.05)


@check("4-108", "P413-1", "P761-1", "P935-1", app="multiplex")
def multiplex_opens(p):
    "It opens on a shell that's typed in at once, its name over the terminal's host; tabs only with more than one; the last to go takes the app with it"
    p.type("echo typed$((1+1))\n")
    p.until(lambda f: "typed2" in rows(f), "what was typed as it opened, run", 15)
    p.until(lambda f: head(f)[:1] == ["Multiplex"] and "Workshop" in " ".join(head(f)), "its name over its host's", 3)
    expect(not strip(p.now), f"tabs for one terminal: {strip(p.now)}")
    expect(not p.now.find("Juniper") and not p.now.find("open-menu"), "there's more than terminals in it")
    plain(p)
    p.press(p.any("=New tab", "tab-new", inside=Rect(0, 0, 200, 46)))
    plain(p)
    says(p, "echo two$((1+1)); printf '\\033]0;harbour\\007'", "two2")
    p.until(lambda f: len(strip(f)) == 2 and "harbour" in strip(f), "two tabs, the second by its program's name")
    p.rest(2)                                       # (the hosts have said what they have to say by now)
    expect(not p.now.has("5-hour limit"), "an account's limits are said in it")
    p.shot(f"multiplex-{'light' if p.light else 'dark'}.png")
    p.key(OWN + "t")
    plain(p)
    expect(len(strip(p.now)) == 3, f"three were opened: {strip(p.now)}")
    p.key(OWN + "w")
    p.until(lambda f: "two2" in rows(f) and len(strip(f)) == 2, "the one before, the third closed")
    p.key("ctrl+d")
    p.until(lambda f: rows(f) == ["$"] and not strip(f), "the first alone, once the second's shell was left")
    run(p, "exit")
    ends(p, "its last shell was left")


@check("P427-1", app="multiplex")
def multiplex_ends(p):
    "Closing a tab, and closing the window, ends what runs there; the next time it's one new shell"
    plain(p)
    at, one, two = script(p, f"hung-{p.name}.py", HUNG_UP), p.rig.root / f"{p.name}-one", p.rig.root / f"{p.name}-two"
    says(p, f"python3 {at} {one}", "runs")
    p.key(OWN + "t")
    plain(p)
    says(p, f"python3 {at} {two}", "runs")
    p.key(OWN + "w")
    p.until(lambda f: two.exists(), "the closed tab's program ended", 4)
    expect(not one.exists(), "the other's was ended too")
    p.verb("close")
    ends(p, "its window was closed")
    end = time.time() + 4
    while not one.exists():
        expect(time.time() < end, "what ran in the window runs on")
        time.sleep(0.05)
    p._shut()
    p.start()
    prompt(p, 15)
    expect(not strip(p.now) and "runs" not in rows(p.now), f"what was closed is back: {rows(p.now)}")


@check("P613-1", app="multiplex", s=60)
def multiplex_back(p):
    "Quit and started again it has the same tabs, the same one in front, their programs still at it; one that ended meanwhile is a new shell"
    plain(p)
    says(p, f"python3 {script(p, f'asks-{p.name}.py', ASKS)}", "answered")      # (what a program asks a terminal is in what's shown again)
    says(p, "lamp=oil; echo here$((1+1))", "here2")
    p.key(OWN + "t")
    plain(p)
    gone = p.rig.root / f"{p.name}-gone"
    says(p, f"printf '\\033]0;brief\\007'; (until [ -e {gone} ]; do sleep 0.2; done; kill -9 $$) & echo soon$((1+1))", "soon2")
    p.key(OWN + "t")
    plain(p)
    says(p, "printf '\\033]0;harbour\\007'; tide=low; echo there$((1+1))", "there2")
    p.key("ctrl+pageup", 2)
    p.until(lambda f: "here2" in rows(f), "the first tab")
    p.rest(1.8)
    was = strip(p.now)
    expect(len(was) == 3, f"three were opened: {was}")
    p.quit()
    gone.touch()
    time.sleep(1.5)
    p.start()
    p.until(lambda f: "here2" in rows(f), "the first tab, as it was", 15)
    p.until(lambda f: len(strip(f)) == 3 and strip(f)[2] == "harbour", f"tabs {was}", 3)
    p.rest(1)
    expect(rows(p.now)[-1] == "$", f"stray answers: {rows(p.now)}")
    says(p, "echo $lamp$((3+4))", "oil7")
    p.key("ctrl+pagedown", 2)
    p.until(lambda f: "there2" in rows(f), "the third")
    says(p, "echo $tide$((3+4))", "low7")
    p.key("ctrl+pageup")
    plain(p)
    says(p, "echo new$((3+4))$lamp", "new7")


@check("P613-1", app="multiplex", s=90)
def multiplex_front_in_sight(p):
    "More tabs than there's room for: the one in front is whole in the row after a start and in a window made narrower"
    plain(p)
    for i in range(11):
        p.key(OWN + "t")
        prompt(p, 15)
    says(p, "printf '\\033]0;harbour\\007'; echo last$((1+1))", "last2")
    whole = lambda f: "harbour" in strip(f) and next(l for l in f.lines if l.text == "harbour" and 46 <= l.rect.cy < 82).rect.right < f.size[0] - 8
    p.until(whole, "the last tab in sight")
    p.rest(1.8)
    p.quit()
    p.start()
    p.until(lambda f: "last2" in rows(f), "the last tab, as it was", 15)
    p.until(whole, "its name in the row after a start", 3)
    p.resize(560, 420)
    p.until(whole, "its name in the row of a narrower window", 3)


@check("P413-1", ways=(DARK,), near=True, own=True, app="multiplex", s=60)
def multiplex_waits(p):
    "With its host away it says so where the shell would be; what's typed meanwhile is run once the host is back"
    prompt(p, 15)
    p.verb("close")
    ends(p, "its window was closed")
    p._shut()
    p.rig.link("near", "cut")
    p.start()
    p.until(lambda f: any(t.startswith("Couldn't start") for t in rows(f)), "why there's no shell", 15)
    p.type("echo held$((1+1))\n")
    p.rest(1)
    p.rig.link("near", "ok")
    p.until(lambda f: "held2" in rows(f) and "Couldn't start" not in rows(f), "what was typed, run", 40)


@check("D-51", ways=(DARK,), near=True, own=True, app="multiplex", s=60)
def multiplex_rejoins(p):
    "The connection lost says so; once the host is back each terminal is there again, shown or not, its program still at it, and takes what's typed"
    plain(p)
    says(p, "lamp=oil; echo one$((1+1))", "one2")
    p.key(OWN + "t")
    plain(p)
    says(p, "(sleep 3; echo meanwhile$((1+1))) & tide=low; echo two$((1+1))", "two2")
    for again in range(2):
        p.rig.link("near", "cut")
        p.until(lambda f: "Lost the connection to the host" in rows(f) and "two2" in rows(f), "that it's lost, under what was said", 15)
        p.rest(2)
        p.rig.link("near", "ok")
        p.until(lambda f: "Lost the connection" not in rows(f) and "two2" in rows(f) and "meanwhile2" in rows(f), "the same terminal, with what its program said meanwhile", 25)
        says(p, f"echo {again}$tide$((3+4))", f"{again}low7", 10)
    p.key("ctrl+pageup")
    p.until(lambda f: "one2" in rows(f) and "Lost the connection" not in rows(f), "the one out of sight", 10)
    says(p, "echo $lamp$((3+4))", "oil7", 10)


@check("P413-1", app="multiplex", s=60)
def multiplex_told(p):
    "Started with --cwd, --title and a command, it runs that there in a tab of that name, in front of the ones it had"
    plain(p)
    says(p, "echo first$((1+1))", "first2")
    (p.rig.root / "quay").mkdir(exist_ok=True)
    p.quit()
    p.args = ["--cwd", str(p.rig.root / "quay"), "--title", "Quay", "--", "/bin/sh", "-c", 'echo "$1 in ${PWD##*/}"; exec cat', "sh", "two words"]
    p.start()
    p.until(lambda f: "two words in quay" in rows(f), "the command's words, from its folder", 15)
    p.until(lambda f: len(strip(f)) == 2 and strip(f)[1] == "Quay", "its tab's name, after the one it had", 5)
    p.key("ctrl+d")
    p.until(lambda f: "first2" in rows(f) and not strip(f), "the shell it had", 10)


class Tools:
    """What a Bot's terminal tools say to the program that has the terminals, over its own socket."""
    def __init__(self, p):
        self.at, self.pid = pathlib.Path(p.rig.env("near" if p.near else p.which)["BAUDE_RUNTIME_DIR"]) / f"multiplex-blood/{p.p.pid}.sock", p.p.pid
        end = time.time() + 8
        while not self.at.exists():
            expect(time.time() < end, f"nothing listens at {self.at}")
            time.sleep(0.1)
        self.info = self.ask(op="info")

    def ask(self, **line):
        with socket.socket(socket.AF_UNIX) as s:
            s.settimeout(20)
            s.connect(str(self.at))
            s.sendall(json.dumps(line).encode() + b"\n")
            return json.loads(s.makefile().readline())

    def __call__(self, op, **line): return self.ask(op=op, bot={"id": "b-1", "name": "Rook"}, **line)


class PresentOne:
    """A stand-in for the owner's present (Rust) Multiplex, which would take anything: ours may never as much as connect to it."""
    def __init__(self, folder):
        folder.mkdir(mode=0o700, exist_ok=True)
        self.heard, self.s = 0, socket.socket(socket.AF_UNIX)
        self.s.bind(str(folder / f"{os.getpid()}.sock"))
        self.s.listen(8)
        threading.Thread(target=self.serves, daemon=True).start()

    def serves(self):
        while True:
            c = self.s.accept()[0]
            self.heard += 1
            with c, c.makefile("rwb") as f:
                asked = json.loads(f.readline() or b"{}")
                f.write(json.dumps({"opens": True} if asked.get("op") == "info" else {"terminal": "1.1"}).encode() + b"\n")


@check("6-274", "P413-3", "P761-1", app="multiplex", s=60)
def multiplex_for_bots(p):
    "A Bot's tools list the terminals, open one the person isn't taken to, read it, type and press keys, wait, and close it; it glows while they're at it, and one that ended is left to read"
    plain(p)
    says(p, "echo lantern$((1+1))", "lantern2")
    bot = Tools(p)
    expect(bot.info == {"pid": bot.pid, "app": "multiplex", "opens": True}, f"it says it's {bot.info}")
    first, = bot("list")["terminals"]
    expect(first["id"].startswith(f"{bot.pid}.") and first["running"] and first["app"] == "multiplex", f"listed {first}")
    found = bot("list", query="LANTERN2")["terminals"]
    expect(found and found[0]["matching_lines"][-1] == "lantern2" and not bot("list", query="no such words")["terminals"], f"looked for by its lines: {found}")
    quay = p.rig.root / "quay"
    quay.mkdir(exist_ok=True)
    got = bot("open", argv=["/bin/sh", "-c", "echo in $(basename $PWD); PS1='% ' exec /bin/sh"], cwd=str(quay), title="Quay")
    expect("in quay" in got.get("screen", "") and got["title"] == "Quay" and got["running"], f"opened: {got}")
    p.until(lambda f: strip(f)[1:] == ["Quay"], "its tab, by its title", 3)
    expect("lantern2" in rows(p.now), "the person was taken to it")
    at = got["id"]
    got = bot("type", terminal=at, text="echo a$((1+1)); sleep 1; echo b$((1+2))", enter=True)
    expect("a2" in got["screen"].split("\n") and got["cursor"]["row"] >= 2, f"what was typed: {got}")
    got = bot("wait", terminal=at, pattern="b[0-9]", timeout=10)
    expect(got.get("matched") == "b3", f"waited for: {got}")
    expect(bot("wait", terminal=at, quiet=0.5).get("quiet_for_s") == 0.5, "quiet isn't said")
    expect(bot("wait", terminal=at, pattern="never", timeout=0.5).get("timed_out_after_s") == 0.5, "the end of its time isn't said")
    bot("type", terminal=at, text="cat", enter=True)
    bot("key", terminal=at, keys="h i Enter")
    got = bot("key", terminal=at, keys="ctrl+c")
    expect(got["screen"].split("\n")[-3:-1] == ["hi", "hi"] or "hi\nhi" in got["screen"], f"keys: {got}")
    p.key("ctrl+pagedown")
    p.until(lambda f: "in quay" in rows(f), "its tab, shown")
    p.rest(1)
    was = edge(p)
    asked = threading.Thread(target=bot, args=("wait",), kwargs={"terminal": at, "pattern": "never", "timeout": 3})
    asked.start()
    p.rest(1)
    lit = edge(p)
    p.shot("bot-at-it.png")
    asked.join()
    p.rest(1)
    expect(lit[2] - lit[0] > was[2] - was[0] + 20 and edge(p) == was, f"its edge was {was}, {lit} with a Bot at it, {edge(p)} after")
    got = bot("wait", terminal=at, pattern="never", timeout=5) if bot("type", terminal=at, text="exit 3", enter=True) else None
    expect(got.get("exited") == 3, f"its end: {got}")
    p.until(lambda f: any(t.startswith("Quay") and "ended" in t for t in strip(f)), "its tab, left to read", 3)
    expect("in quay" in bot("read", terminal=at)["screen"], "what it said last isn't there")
    expect("has ended (exit status 3)" in bot("type", terminal=at, text="x").get("error", ""), "it's typed to though it ended")
    expect(bot("close", terminal=at) == {"closed": at}, "closed")
    p.until(lambda f: not strip(f) and "lantern2" in rows(f), "the person's own, once it's closed", 3)
    for line, why in ((dict(op="read", terminal=at), f"no terminal {at} (list_terminals: the ones there are)"), (dict(op="open", cwd="/no/such"), "no folder /no/such"), (dict(op="nope"), 'no op "nope"'), (dict(op="type", terminal=at), "type needs text")):
        expect(bot.ask(**line) == {"error": why}, f"{line}: {bot.ask(**line)}")


def edge(p):
    """What's just inside a terminal's left edge, halfway down it."""
    return p.pixels()(min(t.rect.x for t in p.now.texts if t.face in FACES) - 8, 300)


@check("P413-1", app="multiplex", ways=(DARK,), own=True, s=60)
def multiplex_again(p):
    "Started again while it runs, what it was started with is a tab in front there, and the second one goes; --empty has a window of its own that waits"
    plain(p)
    says(p, "echo first$((1+1))", "first2")
    bot = Tools(p)
    present = PresentOne(bot.at.parent.parent / "multiplex")
    (p.rig.root / "quay").mkdir(exist_ok=True)
    env, more = p.rig.env("near" if p.near else p.which), p.rig.root / "apps/again"
    more.mkdir(parents=True, exist_ok=True)
    env = {k: v for k, v in env.items() if k not in ("BAUDE_DUMP", "BAUDE_DRIVE", "BAUDE_DRIVE_FILE")}
    env |= {"HOME": str(more), "BAUDE_APP": "multiplex", "BAUDE_QUIET": "1", "BAUDE_BLOOD_HOME": str(more / "app"), "PWD": str(p.rig.root)}
    argv = ["--cwd", "quay", "--title", "Quay", "--", "/bin/sh", "-c", 'echo "$1 in ${PWD##*/}"; exec cat', "sh", "two words"]
    second = subprocess.run(rigs.boxed(p.rig.root, [p.app, *argv]), cwd=more, env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=20)
    expect(second.returncode == 0, f"the second start: {second.returncode} {second.stderr[-300:]}")
    p.until(lambda f: "two words in quay" in rows(f) and strip(f)[1:] == ["Quay"], "its tab, in front of the one there was", 8)
    third = subprocess.Popen(rigs.boxed(p.rig.root, [p.app, "--empty"]), cwd=more, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
    try:
        p.rest(4)
        expect(third.poll() is None and len(bot("list")["terminals"]) == 2, "an empty one gave itself to the one that runs")
    finally:
        if third.poll() is None: os.killpg(third.pid, signal.SIGKILL)
    # with none of ours running, a start has a window of its own though the present one runs
    p.quit()
    fourth = subprocess.Popen(rigs.boxed(p.rig.root, [p.app, *argv]), cwd=more, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
    try:
        end = time.time() + 15
        while not list(bot.at.parent.glob("*.sock")):
            expect(fourth.poll() is None, "it gave itself away and ended")
            expect(time.time() < end, "it never listened")
            time.sleep(0.2)
        expect(fourth.poll() is None, "it gave itself away and ended")
    finally:
        if fourth.poll() is None: os.killpg(fourth.pid, signal.SIGKILL)
    expect(present.heard == 0, f"the present Multiplex was reached {present.heard} times")


@check("6-274", "P761-1", "2-74")
def terminals_own_window(p):
    "Moved out of ☰ → Terminal they're in a window called Multiplex, its host under that; closed, they're over the first window again"
    from checks.terminal import open_it
    open_it(p)
    prompt(p, 15)
    if hasattr(p, "p"):                             # (a Bot reaches these too, and opens none here)
        bot = Tools(p)
        expect(bot.info["app"] == "baude" and not bot.info["opens"] and [x["running"] for x in bot("list")["terminals"]] == [True], f"Bots are told {bot.info}, {bot('list')}")
        expect(bot("open") == {"error": "terminals are opened in Multiplex's window"}, "a Bot opened one in Baude")
    says(p, "echo out$((1+1))", "out2")
    before = p.windows
    p.press(p.need("Move to Its Own Window"))
    end = time.time() + 6
    while not set(p.windows) - set(before):
        expect(time.time() < end, "no window came")
        p.rest(0.1)
    p.window((set(p.windows) - set(before)).pop())
    p.until(lambda f: "out2" in rows(f), "the same shell")
    p.until(lambda f: head(f)[:1] == ["Multiplex"] and "Workshop" in " ".join(head(f)), "its name over its host's", 3)
    expect(not p.now.find("Juniper") and not p.now.find("open-menu"), "there's more than terminals in it")
    says(p, "echo still$((1+1))", "still2")
    p.shot(p.rig.root / "own.png")
    p.verb("close")
    p.window(before[0])
    p.until(lambda f: "still2" in rows(f), "it's over the first window again")


@check("P413-1", "P413-3", ways=(DARK,), app="multiplex", s=60)
def multiplex_by_host(p):
    "The host here takes a Bot's terminal tools to it: found by what's on its screen, read and typed in"
    if not os.environ.get("BAUDE_DAEMON"): raise NotBuilt("the Rust host reaches only its own Multiplex, never ours")
    plain(p)
    says(p, "echo lantern$((20+3))", "lantern23")
    h = p.rig.host()
    def ask(**call):
        got = h.ask("multiplex", bot={"id": "b1", "name": "Quill"}, call=call)
        expect("result" in got, f"{call}: {got}")
        return got["result"]
    mine = [t for t in ask(op="list", query="lantern23")["terminals"] if t["id"].startswith(f"{p.p.pid}.")]
    expect(len(mine) == 1, f"found: {mine}")
    expect("lantern23" in ask(op="read", terminal=mine[0]["id"])["screen"], "read")
    expect("typed9" in ask(op="type", terminal=mine[0]["id"], text="echo typed$((4+5))", enter=True)["screen"], "typed")
    p.until(lambda f: "typed9" in rows(f), "what the Bot typed, on the screen", 5)


@check("4-107", ways=(DARK,), s=60)
def terminals_name_their_host(p):
    "In a window of terminals the bar names the host of the one in front, whichever tab that is"
    for name in ("Workshop", "Attic"):
        p.press(p.any("=Menu", "open-menu"))
        p.rest(0.3)
        row = p.any("=Terminal")
        p.press((p.now.size[0] - 27, row.seen.cy))
        p.rest(0.3)
        p.press(p.any("=" + name, *(["=local"] if name == "Workshop" else []), inside=Rect(row.rect.x - 180, row.seen.cy, p.now.size[0], 160)))
        prompt(p)
        if name == "Workshop":
            p.press(p.any("Hide", "=Close", "window-close", inside=Rect(p.now.size[0] - 60, 0, 60, 50)))
            p.until(lambda f: not rows(f), "the terminal put away")
            p.rest(0.3)
    before = p.windows
    p.press(p.need("Move to Its Own Window"))
    end = time.time() + 6
    while not set(p.windows) - set(before):
        expect(time.time() < end, "no window came")
        p.rest(0.1)
    p.window((set(p.windows) - set(before)).pop())
    p.until(lambda f: "Attic" in " ".join(head(f)), "its bar with the host of the one in front", 5)
    p.key("ctrl+pageup")
    p.until(lambda f: "Workshop" in " ".join(head(f)) and "Attic" not in " ".join(head(f)), "the other's host, its tab in front", 5)

@check("6-133", own=True, app="multiplex")
def multiplex_tip(p):
    "New tab's tip stays in the window, disappears on leave and doesn't open a tab"
    b = p.any("=New tab", "tab-new", inside=Rect(0, 0, 200, 46)).rect
    p.move((b.cx, b.cy))
    tip = p.see("New tab", kind="text", s=4).rect
    w, h = p.now.size
    expect(tip.x >= 0 and tip.right <= w and tip.bottom <= h and tip.y >= 0 and not b.meets(tip), f"New tab {b}, tip {tip}")
    p.move((w/2, h/2))
    p.until(lambda f: not f.find("New tab", kind="text"), "tip dismissed", 3)
    expect(not strip(p.now), "hovering opened a tab")
