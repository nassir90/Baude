"""The side panel's Browser page, on the rig's stand-in for Emission (test/fake_emission.py): D-90's browser and musts 3-82 to 7-71."""
import base64, contextlib, http.server, os, re, shutil, signal, subprocess, sys, threading
from checks import *

OURS = bool(os.environ.get("BAUDE_DAEMON"))        # (which host the rig runs: the Rust one has browsers of its own)


def calls(p, host=""):
    """What the host's browser has been asked to do."""
    at = p.rig.root / host / f"data/baude/{'emission-blood' if OURS else 'emission'}/calls.jsonl"
    return [json.loads(x) for x in at.read_text().splitlines()] if at.exists() else []


# (what a browser on this machine takes for ⌘)
MOD = "cmd" if sys.platform == "darwin" else "ctrl"


def asked(p, op, s=4, n=1, host="", **has):
    """Waits for the n-th request of that kind with those values."""
    end = time.time() + s * rigs.longer()
    while time.time() < end:
        hits = [c for c in calls(p, host) if c["op"] == op and all(c.get(k) == v for k, v in has.items())]
        if len(hits) >= n:
            return hits[n - 1]
        time.sleep(0.05)
    raise Wrong(f"the browser was never asked to {op} {has or ''}: {[c['op'] for c in calls(p, host)][-8:]}, {str([c for c in calls(p, host) if c['op'] == op][-2:])[:300]}")


def by_claude(p, **call):
    """One of the browser tools, as a Claude calls it: the chats of a host have one browser between them."""
    with contextlib.closing(p.rig.host()) as h:
        return h.ask("emission", bot={"id": "chats", "name": "Chats"}, call=call)


def by_claude_of(p, bot, **call):
    """The same of a Bot's own browser."""
    with contextlib.closing(p.rig.host()) as h:
        return h.ask("emission", bot={"id": bot, "name": bot.title()}, call=call)


def panel_of(p):
    """The Browser page beside an idle chat of its own; where it is."""
    p.mine()
    wide = p.box.rect.right
    p.key("ctrl+opt+b")
    try:
        p.until(lambda f: p.box.rect.right < wide - 200, "the side panel", 2)
    except Wrong:
        raise NotBuilt("the side panel")
    p.rest(0.4)
    x = p.box.rect.right + 14
    panel = Rect(x, 0, p.now.size[0] - x, p.now.size[1])
    p.press(p.need("Browser", inside=Rect(x, 0, 2000, 130)))
    p.need("Reload", inside=panel)
    p.settle(0.2, 4)
    return panel


def address(p, panel):
    return p.until(lambda f: next((c for c in f.controls if c.role == "field" and c.seen.meets(panel) and c.rect.y < 200), None), "the address", 4)


def open_page(p, panel, url):
    p.press(address(p, panel))
    p.type(url)
    p.key("enter")
    asked(p, "navigate", url=url)


def page(p, panel):
    """Where the page is drawn."""
    seen = lambda f: max((Rect(*x[:4]) for x in f.raw["fill"] + f.raw["pic"] if x[0] >= panel.x - 8 and x[1] > 80), key=lambda r: r.w * r.h, default=None)
    return seen(p.now) or p.until(seen, "the page's room", 4)


def drawn(p, panel):
    """Where the page is, once the harbour's own picture of itself is there: its blue button."""
    end = time.time() + 20 * rigs.longer()
    while True:
        at = page(p, panel)
        r, _, b = p.pixels()(at.x + 90, at.y + 384)
        if b > 190 and r < 60:
            return at
        expect(time.time() < end, "the page isn't drawn: its button isn't where it is")
        p.rest(0.2)


@check("3-82", "4-103", "6-259", "7-71", ways=(DARK, LIGHT_NARROW), web=True, own=True)
def idle_browser(p):
    "Any chat has a Browser page; before it's used it says nothing and starts nothing"
    panel = panel_of(p)
    p.rest(1.5)
    said = [l.text for l in p.now.lines if l.seen.meets(panel) and l.rect.y > 100]
    expect(not [t for t in said if not t.startswith("Search or")], f"it says {said}")
    expect(p.now.find("web-browser", inside=panel), "its picture isn't there")
    expect(not calls(p), "a browser was started")


@check("6-253", "6-254", "4-103", ways=(DARK, LIGHT_NARROW), web=True, own=True, s=60)
def browse(p):
    "An address opens a page; a press lands where it's made, back and forward and reload go there, tabs are picked and closed"
    panel = panel_of(p)
    open_page(p, panel, "http://127.0.0.1/harbour")
    at = drawn(p, panel)
    p.press((at.x + 90, at.y + 200))
    c = asked(p, "click")
    expect(abs(c["x"] - 90) < 2 and abs(c["y"] - 200) < 2, f"a press at 90, 200 came to {c['x']}, {c['y']}")
    open_page(p, panel, "http://127.0.0.1/lamps")
    p.until(lambda f: "lamps" in (address(p, panel).value or f.words(panel)), "the new address")
    for name, url in (("Back", "back"), ("Forward", "forward"), ("Reload", "reload")):
        p.press(p.need(name, inside=panel))
        asked(p, "navigate", url=url)
    p.press(p.need("New tab", inside=panel))
    asked(p, "new_tab")
    p.show("Lamps", 4, panel)
    p.press(p.need("Lamps", kind="text", inside=panel))
    asked(p, "select_tab")


@check("6-255", "6-254", ways=(DARK,), web=True, own=True, s=60)
def typing_goes_where_pressed(p):
    "What's typed goes to the page after a press on it, and to the app's own boxes after a press on them"
    panel = panel_of(p)
    open_page(p, panel, "http://127.0.0.1/harbour")
    at = drawn(p, panel)
    p.press((at.cx, at.y + 40))
    p.type("oil")
    p.key("enter")
    # (in one piece or several: what's typed while one is on its way goes with the next)
    asked(p, "key", s=10)
    came = "".join(c["text"] for c in calls(p) if c["op"] == "type")
    expect(came == "oil", f"the page was typed {came!r}")
    p.press(p.box)
    p.type("wick")
    p.show("wick", 3)
    expect(not any("wick" in (c.get("text") or "") for c in calls(p)), "the chat's words went to the page")


@check("3-83", "4-104", "6-258", ways=(DARK, LIGHT), web=True, own=True)
def page_asks(p):
    "What a page asks is over it, with its buttons, and the answer gets there"
    panel = panel_of(p)
    open_page(p, panel, "http://127.0.0.1/ask")
    p.show("Leave the lamps lit?", 5, panel)
    p.press(p.need("OK", inside=panel))
    asked(p, "answer_prompt", accept=True)
    p.lack("Leave the lamps lit?", 4, panel)
    open_page(p, panel, "http://127.0.0.1/sign-in")
    p.show("asks to sign in", 5, panel)
    p.press(p.need("Cancel", inside=panel))
    asked(p, "answer_prompt", accept=False)


@check("3-82", "3-83", "4-104", "6-258", ways=(DARK, LIGHT_NARROW), web=True, own=True, s=60)
def follows_claude(p):
    "A chat's Claude at its browser: the page opens beside it, with its address, and glows until it's done"
    panel = panel_of(p)

    def glows():
        """The page's left edge is of the accent, halfway down it."""
        at = page(p, panel)
        r, _, b = p.pixels()(at.x + 2, at.cy)
        return b - r > 20
    p.say("BROWSE 6")
    asked(p, "navigate", s=10, url="http://127.0.0.1/harbour")
    p.until(lambda f: "harbour" in f.words(panel), "the page's address", 8)
    asked(p, "click", s=8)
    asked(p, "scroll", s=8)
    end = time.time() + 6 * rigs.longer()
    while not glows():
        expect(time.time() < end, "the page doesn't glow while Claude's at it")
        p.rest(0.2)
    p.done(30)
    p.rest(1.2)
    expect(not glows(), "the page still glows once Claude has done")


def new_window(p, before):
    """The window that has come since, in hand; all of it."""
    end = time.time() + 6
    while not set(p.windows) - set(before):
        expect(time.time() < end, "no window came")
        p.rest(0.1)
    p.window((set(p.windows) - set(before)).pop())
    p.settle(0.2, 4)
    return Rect(0, 0, *p.now.size)


@check("6-253", "4-103", "7-71", ways=(DARK, LIGHT), own=True, s=60)
def own_window(p):
    "The browser moves to a window of its own, with a menu and its keys, and the panel says so till it's put back"
    saves = p.rig.root / f"{p.name}-saves"
    saves.mkdir(exist_ok=True)
    p.more["BAUDE_SAVE"] = str(saves)
    p.again()
    panel = panel_of(p)
    open_page(p, panel, "http://127.0.0.1/harbour")
    framed(p, drawn(p, panel))
    before = p.windows
    p.press(p.need("Move to Its Own Window", inside=panel))
    p.show("Currently disembodied", 4, panel)
    all = new_window(p, before)
    p.show("Harbour — Chats", 4)
    p.show("Chats · local", 2)          # (an app's own host goes by "local")
    at = drawn(p, all)
    p.shot("own_window.png")
    framed(p, at)
    expect(at.w > all.w - 20, f"the page is {at.w} wide in a window of {all.w}")
    p.press((at.x + 90, at.y + 200))
    c = asked(p, "click")
    expect(abs(c["x"] - 90) < 3 and abs(c["y"] - 200) < 3, f"a press at 90, 200 came to {c['x']}, {c['y']}")
    p.press(p.need("Menu", inside=all))
    p.press(p.need("Save as PDF…"))
    asked(p, "save_pdf")
    p.show("Saved Harbour.pdf", 6)
    expect((saves / "Harbour.pdf").read_bytes().startswith(b"%PDF"), "it isn't the PDF")
    p.lack("Saved Harbour.pdf", 8)
    p.key("cmd+t")
    asked(p, "new_tab")
    p.key("cmd+w")
    asked(p, "close_tab")
    p.window(before[0])
    p.press(p.need("Put Back in the Side Panel", inside=panel))
    p.lack("Currently disembodied", 4, panel)
    drawn(p, panel)


# The frame round the work and the line of what's set into it, in the dark and the light: the schema's baude.frame, and libadwaita's borders over baude.inside.
FRAMES = {False: ((46, 46, 50), (63, 63, 66)), True: ((235, 235, 237), (224, 224, 225))}


def framed(p, at):
    """The page is set into the frame: beside it the frame's own colour, then one line, then the page."""
    get, (frame, line) = p.pixels(), FRAMES[p.light]
    row = [get(at.x - 5 + i / 2, at.y + at.h / 2) for i in range(14)]
    near = lambda a, b: all(abs(x - y) <= 2 for x, y in zip(a, b))
    kinds = ["frame" if near(c, frame) else "line" if near(c, line) else "page" for c in row]
    expect([k for i, k in enumerate(kinds) if i == 0 or kinds[i - 1] != k] == ["frame", "line", "page"], f"from the frame to the page it's {row}")


def attics_window(p):
    """Browser, Attic in the menu, once that host is back in the mesh: its window here, which what follows is about."""
    before, end = p.windows, time.time() + 20 * rigs.longer()
    while True:
        p.press(p.any("=Menu", "open-menu"))
        p.rest(0.3)
        row = p.any("=Browser", kind="text", inside=Rect(p.now.size[0] - 330, 46, 330, p.now.size[1] - 46))
        p.press((p.now.size[0] - 26, row.rect.cy))
        with contextlib.suppress(NotBuilt):
            p.press(p.any("=Attic", s=1))
            break
        expect(time.time() < end, "Attic isn't among the hosts")
        p.key("esc")
        p.key("esc")
        p.rest(1)
    # (it isn't still for long: a picture comes as its page does)
    p.until(lambda f: set(p.windows) - set(before), "a window for it", 10)
    p.window((set(p.windows) - set(before)).pop())


@check("P504-1", ways=(DARK,), own=True)
def own_emission(p):
    "☰ → Browser on this computer brings the person's own Emission forward: no window or panel of Baude's comes for it"
    before = p.windows
    p.press(p.any("=Menu", "open-menu"))
    p.rest(0.3)
    p.press(p.any("=Browser", kind="text", inside=Rect(p.now.size[0] - 330, 46, 330, p.now.size[1] - 46)))
    wire = p.rig.root / "apps" / p.name / "wire"
    p.until(lambda f: "! emission" in wire.read_text(errors="replace"), "it asked for", 4)
    p.rest(0.6)
    expect(p.windows == before, "a window of Baude's came")


@check("6-256", "7-71", "P504-1", ways=(DARK,), own=True, s=60)
def another_hosts(p):
    "☰ → Browser on another host is that machine's own browser in a window, with the network its pages go out by"
    before = p.windows
    p.rest(3)
    p.press(p.any("=Menu", "open-menu"))
    p.rest(0.3)
    row = p.any("=Browser", kind="text", inside=Rect(p.now.size[0] - 330, 46, 330, p.now.size[1] - 46))
    p.press((p.now.size[0] - 26, row.rect.cy))
    p.rest(0.3)
    p.shot("another_hosts-menu.png")
    p.press(p.any("=Attic", inside=Rect(0, 0, *p.now.size)))
    all = new_window(p, before)
    p.show("Default · Attic", 20)
    p.show("Exit Node · Profile host", 5)
    p.press(p.need("Exit Node · Profile host", inside=all))
    p.rest(0.3)
    p.press(p.any("=Lighthouse"))
    asked(p, "exit_node", host="attic", node="lighthouse")
    p.show("Exit Node · Lighthouse", 4)


class Quay(http.server.BaseHTTPRequestHandler):
    """Pages of this machine's own, for a real browser: /start is the harbour, anything else is called by its name."""
    def do_GET(self):
        name = self.path.strip("/").split("?")[0]
        body = (HARBOUR if name == "start" else f"<!doctype html><title>{name.title()}</title><body style='margin:0;background:#108040'><h1>{name.title()}</h1>").encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/html; charset=utf-8")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        with contextlib.suppress(OSError):
            self.wfile.write(body)

    def log_message(self, *a):
        pass


@contextlib.contextmanager
def quay():
    s = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Quay)
    threading.Thread(target=s.serve_forever, daemon=True).start()
    try:
        yield f"http://127.0.0.1:{s.server_port}"
    finally:
        s.shutdown()


def alive(pid):
    with contextlib.suppress(ProcessLookupError):
        os.kill(pid, 0)
        return True
    return False


@contextlib.contextmanager
def persons_window(p, site, lines):
    """Attic's own Emission is the real app, unseen, started by its host as it's asked for; it does `lines` (desktop/drive.blood). Yields what it says as it goes."""
    if not OURS: raise NotBuilt("the Rust host reaches only its own Emission, never ours")
    at = p.rig.root / "attic"
    ours = p.rig.root / "bin/emission-real"
    shutil.copy(built_emission(), ours)
    said, mark = at / "window.said", at / "window.pid"
    (p.rig.root / "attic.web").touch()
    p.rig.bounce("attic", 0.5)
    (at / "window.lines").write_text("\n".join(["patience 90000", *lines]))
    env = {"BAUDE_APP": "emission", "BAUDE_QUIET": "1", "BAUDE_BLOOD_HOME": at / "window", "BAUDE_NEW_TAB": site + "/start", "BAUDE_LOOK": "dark", "BAUDE_SAVE": at / "saved",
           "BAUDE_DRIVE_FILE": at / "window.lines", "BAUDE_EMISSION_BLOOD_AGENT_BIN": ours}
    was = (at / "bin/emission-blood").read_text() if (at / "bin/emission-blood").exists() else None
    (at / "bin/emission-blood").write_text(f"#!/bin/sh\necho $$ >> '{mark}'\n" + "".join(f"export {k}='{v}'\n" for k, v in env.items()) + f"exec '{p.app}' >> '{said}' 2>&1\n")
    (at / "bin/emission-blood").chmod(0o755)
    try:
        yield lambda: said.read_text(errors="replace") if said.exists() else ""
    except Wrong as e:
        steps = [l[:200] for l in said.read_text(errors="replace").splitlines() if not l.startswith("  ")] if said.exists() else []
        raise Wrong(f"{e} (the window there: {'; '.join(steps[-12:])})")
    finally:
        p.quit()
        end_emission(mark)
        if was is not None: (at / "bin/emission-blood").write_text(was)


SEA, LAMP, GREEN = (0x10, 0x40, 0xe0), (0xe0, 0x80, 0x10), (0x10, 0x80, 0x40)


def lit(p, room, colour, s):
    """Waits for a patch of a real page's own colour in `room`: where it is."""
    end = time.time() + s * rigs.longer()
    while time.time() < end:
        p.rest(0.3)
        get = p.pixels()
        hits = [(x, y) for x in range(int(room.x) + 4, int(room.right) - 4, 10) for y in range(int(room.y) + 90, int(room.bottom) - 4, 10)
                if sum(abs(a - b) for a, b in zip(get(x, y), colour)) < 60]
        if len(hits) > 40:
            xs, ys = [h[0] for h in hits], [h[1] for h in hits]
            return Rect(min(xs), min(ys), max(xs) - min(xs), max(ys) - min(ys))
    p.shot("never-lit.png")
    raise Wrong(f"no patch of {colour} came: the page isn't shown")


@check("P504-1", ways=(DARK,), own=True, s=150)
def another_hosts_window(p):
    "Browser on another host, where that host runs ours: its own window's page is shown and pressed from here, a tab opened or closed on either side is on both, and it's there again after the link was cut"
    if p.app is None or not rigs.MAC: raise NotBuilt("the Mac's own window")
    with quay() as site, persons_window(p, site, [
            "see Lighthouse", "rest 4000", "key cmd+w", "gone Lighthouse", "see Jetty", "gone Jetty", "see Quay", "quit"]) as said:
        attics_window(p)
        p.show("Default · Attic", 30)
        all = Rect(0, 0, *p.now.size)
        # (known by then to be the person's to use, as a host that's only just back isn't)
        p.show("Exit Node", 15)
        lamp = lit(p, all, SEA, 60)
        p.press((lamp.cx, lamp.cy))
        lit(p, all, LAMP, 15)
        p.shot("another_hosts_window.png")
        # a tab made here is there, and closed there it's gone here
        p.key("cmd+t")
        p.rest(0.5)
        p.type(site + "/lighthouse")
        p.key("enter")
        lit(p, all, GREEN, 20)
        p.shot("another_hosts_window-tab.png")
        lit(p, all, LAMP, 20)
        # the link's cut: what was last seen stays, and it goes on when it's back
        p.rig.link("far", "cut")
        try:
            p.rest(4)
        finally:
            p.rig.link("far", "ok")
        p.show("Default · Attic", 40)
        lit(p, all, LAMP, 40)
        p.key("cmd+t")
        p.rest(0.5)
        p.type(site + "/jetty")
        p.key("enter")
        lit(p, all, GREEN, 20)
        # closed here, it's closed there
        p.key("cmd+w")
        lit(p, all, LAMP, 20)
        # (it goes when all it was to see has come true there: this last tab is the word for it)
        p.key("cmd+t")
        p.rest(0.5)
        p.type(site + "/quay")
        p.key("enter")
        pid = int((p.rig.root / "attic/window.pid").read_text().split()[0])
        end = time.time() + 30
        while alive(pid) and time.time() < end: p.rest(0.5)
        expect("FAILED" not in said() and not alive(pid), "the window there: " + said()[-600:])


HARBOUR = """<!doctype html><title>Harbour</title><body style="margin:0;height:2000px;background:#fff">
<button id=b aria-label="Light the lamp" style="position:absolute;left:20px;top:340px;width:160px;height:90px;border:0;background:#1040e0" onclick="document.title = 'Lit ' + event.isTrusted; this.style.background = '#e08010'"></button>
<input aria-label=Keeper style="position:absolute;left:20px;top:20px;width:200px;height:40px" oninput="document.title = this.value">"""


def built_emission():
    """out/emission, built if it isn't there or its source is newer."""
    if not rigs.MAC:
        raise NotBuilt("out/emission is the Mac's")
    top = rigs.HERE.parent
    real = top / "out/emission"
    source = [f for d in ("apps/emission", "desktop/native") for f in (top / d).rglob("*") if f.suffix in (".blood", ".m", ".h")]
    if not real.exists() or real.stat().st_mtime < max(f.stat().st_mtime for f in source):
        real.parent.mkdir(exist_ok=True)
        done = subprocess.run([str(top / "sandboxed-blood"), "build", "apps/emission", "-o", "out/emission"], cwd=top, capture_output=True, text=True, timeout=1200)
        if done.returncode:
            raise NotBuilt("out/emission: " + (done.stdout + done.stderr)[-400:])
    return real


@contextlib.contextmanager
def our_emission(p, itself=False):
    """The host's Emission is ours, the real one; ended after. Its page is a stream of pictures here, or in the panel `itself`."""
    if not OURS: raise NotBuilt("the Rust host reaches only its own Emission, never ours")
    real = built_emission()
    # (a copy in the rig's folder: taking the rig down ends what runs from there)
    ours = p.rig.root / "bin/emission-real"
    shutil.copy(real, ours)
    mark = p.rig.root / "emission.pid"
    (p.rig.root / "bin/emission-blood-agent").write_text("#!/bin/sh\n" + ("" if itself else """case "$*" in *--pages*) echo '{"no":"a program of its own in this check"}' >&0; exit 0;; esac\n""") + f"echo $$ >> '{mark}'\nBAUDE_QUIET=1 exec '{ours}' \"$@\"\n")
    if itself:
        p.quit()
        p.rules = "dial.sb"
        # (the profiles and the sockets are where the host has them, as on a person's own Mac)
        p.near, p.unseen = False, True
        p.more["XDG_DATA_HOME"] = p.rig.env()["XDG_DATA_HOME"]
        p.start(p.now.size)
    try:
        yield lambda: end_emission(mark)
    finally:
        # (it outlives its host, as the present one does; a panel still open on it would have it started again)
        p.quit()
        end_emission(mark)


def end_emission(mark):
    """Every one that was started, and waits till they're gone: on a slow machine the host may have started two, the later of which gives way."""
    pids = [int(x) for x in mark.read_text().split()] if mark.exists() else []
    mark.unlink(missing_ok=True)
    end = time.time() + 10
    for pid in pids:
        with contextlib.suppress(ProcessLookupError):
            os.kill(pid, signal.SIGTERM)
            while time.time() < end:
                os.kill(pid, 0)
                time.sleep(0.05)


@check("6-253", "6-254", "4-103", ways=(DARK,), own=True, s=60)
def real_page(p):
    "The host starts Emission itself: a page drawn by the Mac shows in the panel, takes a press and typing from it, and Claude's tools work on the same page"
    with our_emission(p):
        lit_and_typed(p)


@check("6-253", "4-103", "4-104", ways=(DARK,), own=True, s=90)
def the_one_claude_drives(p):
    "On a host of the present app's the panel shows the very browser Claude drives, however long it's looked at, though this app has one of its own to start"
    if OURS: raise NotBuilt("this one is a Rust host's: page_itself is ours")
    ours, mark = p.rig.root / "bin/emission-real", p.rig.root / "emission.pid"
    shutil.copy(built_emission(), ours)
    (p.rig.root / "bin/emission-blood-agent").write_text(f"#!/bin/sh\necho $$ >> '{mark}'\nexec '{ours}' \"$@\"\n")
    p.quit()
    p.rules, p.near, p.unseen = "dial.sb", False, True
    p.more["XDG_DATA_HOME"] = p.rig.env()["XDG_DATA_HOME"]
    p.start(p.now.size)
    try:
        panel = panel_of(p)
        open_page(p, panel, "http://127.0.0.1/harbour")
        drawn(p, panel)
        # (one of the app's own is asked for ten seconds on, once this one has rested)
        p.rest(22)
        p.shot("the_one_claude_drives.png")
        drawn(p, panel)
        for where in ("lamps", "harbour"):
            by_claude(p, op="navigate", url=f"http://127.0.0.1/{where}")
            p.until(lambda f: where in (address(p, panel).value or f.words(panel)), f"the address Claude went to, {where}", 8)
        drawn(p, panel)
    finally:
        p.quit()
        end_emission(mark)


def hand(p, kind, x, y, **more):
    """The Mac's own event at a point of the window, for what's over the app's drawing: a page of this app's."""
    p.verb("shell event " + json.dumps({"kind": kind, "x": round(x), "y": round(y), **more}))


def hosts_it(p, bot="chats"):
    """Waits till the app says that Bot's browser is in it."""
    log = p.rig.root / "apps" / p.name / "wire"
    end = time.time() + 40 * rigs.longer()
    while f"! hosts {bot}" not in log.read_text(errors="replace"):
        expect(time.time() < end, "the browser never came into the app")
        p.rest(0.3)


def lies_over(p):
    """The Mac's own order of the window's views: the page's is over the app's drawing, and the one for menus, dialogs and tips is over both. (The test's picture of the window is put together from them, and can't tell a menu's ground from the page's.)"""
    log = p.rig.root / "apps" / p.name / "wire"
    n = log.read_text(errors="replace").count("! over ")
    p.verb('shell event {"kind":"over"}')
    end = time.time() + 5 * rigs.longer()
    while (said := re.findall(r"! over (.*)", log.read_text(errors="replace")))[n:] == []:
        expect(time.time() < end, "the app didn't say how its views lie")
        p.rest(0.1)
    views = said[-1].split()
    expect("Holder" in views and views[-1] == "UiOverlayMetalView", f"the views lie so, the topmost last: {views}")


def told_of(p, words, s=15):
    """Waits till Claude's tools say so of its tabs."""
    end = time.time() + s * rigs.longer()
    while words not in json.dumps(by_claude(p, op="tabs")):
        expect(time.time() < end, f"the page never came to {words}: {json.dumps(by_claude(p, op='tabs'))[:300]}")
        p.rest(0.2)


@check("6-253", "6-254", "4-103", "3-85", ways=(DARK,), own=True, s=120)
def page_itself(p):
    "A Bot's browser on this Mac is in the panel itself, no pictures of it: it takes the Mac's own presses and keys, Claude's tools work on it, a menu and a dialog are whole over it, and it keeps to a panel that's moved, narrowed and shut"
    if not rigs.MAC: raise NotBuilt("a page in the panel is the Mac's")
    with quay() as site, our_emission(p, itself=True):
        panel = panel_of(p)
        p.press(address(p, panel))
        p.type(site + "/start")
        p.key("enter")
        hosts_it(p)
        lamp = lit(p, panel, SEA, 10)
        p.shot("page_itself.png")
        for kind in ("move", "down", "up"): hand(p, kind, lamp.cx, lamp.cy)
        told_of(p, "Lit true")
        lamp = lit(p, panel, LAMP, 10)
        # its box: the Mac's own keys
        for kind in ("move", "down", "up"): hand(p, kind, lamp.x + 40, lamp.y - 300)
        p.rest(0.3)
        for c, code in (("w", 13), ("i", 34), ("c", 8), ("k", 40)): p.verb("shell event " + json.dumps({"kind": "key", "chars": c, "code": code}))
        told_of(p, '"wick"')
        # Claude types while the person does, in the chat: each has their own
        p.press(p.box)
        p.type("sea")
        by_claude(p, op="click", x=60, y=40, css=True)
        by_claude(p, op="type", text="ed")
        p.type(" air")
        told_of(p, '"wicked"')
        p.until(lambda f: "sea air" in (p.box.value or ""), "what the person typed, in their box", 3)
        # what's over it
        p.press(p.any("=Menu", "open-menu"))
        p.rest(0.5)
        row = p.now.find("=Settings", kind="text") or p.now.find("Settings", kind="text")
        get = p.pixels()
        ground = get(row.rect.x + 2, row.rect.y - 3)
        ink = max((get(row.rect.x + x / 2, row.rect.y + y / 2) for x in range(int(row.rect.w * 2)) for y in range(int(row.rect.h * 2))), key=lambda c: sum(abs(a - b) for a, b in zip(c, ground)))
        p.shot("page_itself-menu.png")
        lies_over(p)
        expect(sum(abs(a - b) for a, b in zip(ink, ground)) > 250, f"the menu's words aren't seen over the page: {ink} on {ground}")
        p.key("esc")
        p.key("cmd+,")
        p.rest(0.8)
        p.shot("page_itself-settings.png")
        lies_over(p)
        p.key("esc")
        p.rest(0.5)
        # the panel shut and there again, and the window narrower: the page is as it was, where its place is
        p.key("ctrl+opt+b")
        p.rest(0.8)
        get = p.pixels()
        expect(not any(sum(abs(a - b) for a, b in zip(get(x, y), LAMP)) < 60 for x in range(int(panel.x), int(p.now.size[0]) - 4, 12) for y in range(100, int(p.now.size[1]) - 4, 12)), "the page is seen though its panel's shut")
        told_of(p, '"wicked"')
        p.key("ctrl+opt+b")
        lit(p, panel, LAMP, 10)
        w, h = p.now.size
        p.resize(w - 160, h - 60)
        p.rest(1)
        side = Rect(p.box.rect.right + 14, 0, p.now.size[0] - p.box.rect.right - 14, p.now.size[1])
        lamp = lit(p, side, LAMP, 10)
        expect(lamp.x >= side.x, f"the page is over the chat: {lamp}, the panel from {side.x}")
        told_of(p, '"wicked"')


class Tools:
    """A chat's browser tools, from the host's own tool server, as its Claude has them."""
    def __init__(self, p, chat):
        env = p.rig.env()
        env["BAUDE_SESSION"] = p.rig.ids[chat]
        env["BAUDE_BOT_OF"] = env["BAUDE_BROWSER_AS"] = json.dumps({"id": "lamps", "name": "Lamps"})
        self.p = subprocess.Popen(rigs.boxed(p.rig.root, [rigs.DAEMON, "emission-tools", "--socket", p.rig.d["sockets"]["workshop"]]), env=env, cwd=env["HOME"], stdin=subprocess.PIPE,
                                  stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        self.n = 0

    def raw(self, tool, **given):
        self.n += 1
        self.p.stdin.write(json.dumps({"jsonrpc": "2.0", "id": self.n, "method": "tools/call", "params": {"name": tool, "arguments": given}}).encode() + b"\n")
        self.p.stdin.flush()
        while True:
            line = self.p.stdout.readline()
            expect(line, f"the tool server ended at {tool}")
            m = json.loads(line)
            if m.get("id") == self.n:
                return m["result"]

    def __call__(self, tool, **given):
        r = self.raw(tool, **given)
        said = "\n".join(c.get("text", "") for c in r["content"])
        expect(not r.get("isError"), f"{tool} {given}: {said[:400]}")
        return said

    def end(self):
        self.p.stdin.close()
        self.p.wait(10)


BOOK = """<!doctype html><title>Order book</title><body style="margin:0;height:4000px;font:16px sans-serif"><h1>Lamps wanted</h1>
<button onclick="setTimeout(() => { const p = document.createElement('p'); p.textContent = 'Lamp ordered'; this.after(p) }, 300)">Order a brass lamp</button>
<button>Send back a glass lamp</button><label>Keeper's name <input id=k></label><label>Colour <select><option>red</option><option>green</option></select></label>
<iframe title=Tides style="width:300px;height:120px" srcdoc="<title>Tides</title><button onclick=&quot;this.textContent='High water'&quot;>Low water</button><iframe title=Moon srcdoc='<p>Full moon</p>'></iframe>"></iframe>
<div oncontextmenu="document.title = 'Asked for its menu'; event.preventDefault()" onclick="document.title = 'Pressed'" role=button aria-label="The jetty" style="width:200px;height:60px;background:#1040e0"></div>
<p style="position:absolute;top:2600px"><a href="lamps.html">All the lamps we have</a></p>"""


@check("5-86", ways=(DARK,), own=True, s=90)
def real_tools(p):
    "A Bot's browser tools, from the tool server through the host to Emission itself: what each says of a page, each chat at a tab of its own, and the tabs back when it starts again"
    home = p.rig.root / "home"
    (home / "book.html").write_text(BOOK)
    (home / "lamps.html").write_text("<!doctype html><title>All lamps</title><h1>Brass and glass</h1>")
    ref = lambda text, name: re.search(r"ref_[\w.-]+", next(l for l in text.splitlines() if name in l and "ref_" in l))[0]
    a, b = Tools(p, "rest-1"), Tools(p, "rest-2")
    try:
        with our_emission(p) as end_it:
            opened = a("tabs_create", url=f"file://{home}/book.html")
            expect("Order book" in opened, opened[:300])
            # each chat keeps to the tab it was at, with no tab named
            expect("All lamps" in b("tabs_create", url=f"file://{home}/lamps.html"), "the second chat's page")
            expect("Lamps wanted" in a("get_page_text") and "Brass and glass" in b("get_page_text"), "a chat isn't at its own tab")
            # what's found, best first, its words in any order; the closest where nothing has them all
            found = a("find", query="the lamp brass button")
            expect(found.index("Order a brass lamp") < (found.index("glass lamp") if "glass lamp" in found else 1e9), found[:400])
            expect("closest" in a("find", query="purple brass anchor"), "nothing's said to be only the closest")
            # what an action changed, with refs, and what a wait saw come
            pressed = a("click", ref=ref(found, "Order a brass lamp"))
            waited = a("wait", text="Lamp ordered", timeout=5)
            expect("Lamp ordered" in pressed + waited, f"what changed isn't said: {pressed[:300]} / {waited[:300]}")
            typed = a("type", text="Otter", query="keeper name")
            expect(a("javascript_tool", action="javascript_exec", text="document.getElementById('k').value").count("Otter") == 1, f"typed: {typed[:300]}")
            # several at once, each step under its name
            steps = a("browser_batch", actions=[{"name": "find", "input": {"query": "colour"}}, {"name": "scroll", "input": {"dy": 2300}}])
            expect("find" in steps and "scroll" in steps and "All the lamps we have" in steps, f"a batch's steps: {steps[:500]}")
            a("scroll", dy=-4000)
            # a page's frames, one inside the other
            page = a("read_page", filter="all")
            expect("Tides" in page, page[:600])
            tides = ref(page, "Tides")
            inner = a("read_page", frame=tides, filter="all")
            a("click", ref=ref(inner, "Low water"))
            expect("High water" in a("read_page", frame=tides), "a press in a frame")
            expect("Full moon" in a("get_page_text", frame="iframe[title=Tides] >> iframe"), "a frame in a frame")
            # its other button is the page's own
            a("click", ref=ref(a("find", query="the jetty"), "The jetty"), button="right")
            expect("Asked for its menu" in a("tabs_context"), "a right press isn't the page's")
            # pictures no larger than asked for
            for most, given in ((768, {}), (400, {"width": 400})):
                r = a.raw("screenshot", **given)
                pic = next(c for c in r["content"] if c["type"] == "image")
                w, h = size_of(base64.b64decode(pic["data"]))
                expect(max(w, h) <= most if not given else w <= most, f"a picture of {w} by {h}")
            r = a.raw("zoom", region=[0, 0, 200, 100])
            expect(any(c["type"] == "image" for c in r["content"]), f"zoomed: {json.dumps(r)[:300]}")
            told = a("save_pdf", path=str(home / "Order.pdf"))
            expect((home / "Order.pdf").read_bytes()[:4] == b"%PDF", told)
            # ended, and started again by the next call: the same tabs
            a("click", ref=ref(a("find", query="the jetty"), "The jetty"))
            p.rest(2.5)
            front = lambda: [(t["url"].rsplit("/", 1)[-1], t["selected"]) for t in by_claude_of(p, "lamps", op="tabs")["result"]["tabs"] if t["url"] != "about:blank"]
            was = front()
            expect(sorted(x[1] for x in was) == [False, True], f"which tab's in front: {was}")
            end_it()
            p.rest(1.5)
            tabs = b("tabs_context")
            expect("book.html" in tabs and "lamps.html" in tabs and "about:blank" not in tabs, f"after a restart: {tabs[:500]}")
            expect(front() == was, f"its tabs in order, the same in front: {front()}, not {was}")
    finally:
        a.end()
        b.end()


def size_of(jpeg):
    """A JPEG's width and height, from its own header."""
    i = 2
    while i < len(jpeg):
        kind, n = jpeg[i + 1], int.from_bytes(jpeg[i + 2:i + 4], "big")
        if 0xC0 <= kind <= 0xC3:
            return int.from_bytes(jpeg[i + 7:i + 9], "big"), int.from_bytes(jpeg[i + 5:i + 7], "big")
        i += 2 + n


def lit_and_typed(p):
    at = p.rig.root / "home/harbour.html"
    at.write_text(HARBOUR)
    panel = panel_of(p)
    p.press(address(p, panel))
    p.type(f"file://{at}")
    p.key("enter")
    spot = drawn(p, panel)
    p.press((spot.x + 90, spot.y + 384))
    told = lambda: json.dumps(by_claude(p, op="tabs"))
    end = time.time() + 15
    while "Lit true" not in told():
        expect(time.time() < end, f"the press never reached the page: {told()[:300]}")
        p.rest(0.2)
    p.press((spot.x + 60, spot.y + 40))
    p.rest(0.5)
    p.type("wick")
    end = time.time() + 15
    while '"wick"' not in told():
        expect(time.time() < end, f"the typing never reached the page: {told()[:300]}")
        p.rest(0.2)
    seen = json.dumps(by_claude(p, op="read_page"))
    expect("Keeper" in seen and "wick" in seen, f"Claude doesn't read what the panel shows: {seen[:300]}")


# ---- a page and what's over it

BLUE = (90, 384)                                # (in the stand-in's page: on its button)


def blue(get, at, k=1.0):
    r, _, b = get(at.x + BLUE[0] * k, at.y + BLUE[1] * k)
    return b > 45 and r < b / 2


@check("3-85", ways=(DARK, LIGHT), web=True, own=True, s=60)
def over_the_page(p):
    "A notice, a menu and a dialog lie over a web page, whole; a press on them never reaches the page"
    panel = panel_of(p)
    open_page(p, panel, "http://127.0.0.1/harbour")
    at = drawn(p, panel)
    n = lambda: len([c for c in calls(p) if c["op"] == "click"])
    p.press(p.any("=Menu", "open-menu"))
    p.rest(0.4)
    f = p.now
    p.shot("over-page-menu.png")
    row = f.find("=Settings", kind="text", inside=Rect(at.x, 40, 2000, 700)) or f.find("Settings", kind="text", inside=Rect(at.x, 40, 2000, 700))
    expect(row and at.holds(row.rect.cx, row.rect.cy), f"the menu isn't over the page: {row}")
    get = p.pixels()
    ground = get(row.rect.x + 2, row.rect.y - 3)
    ink = max((get(row.rect.x + x / 2, row.rect.y + y / 2) for x in range(int(row.rect.w * 2)) for y in range(int(row.rect.h * 2))), key=lambda c: sum(abs(a - b) for a, b in zip(c, ground)))
    expect(sum(abs(a - b) for a, b in zip(ink, ground)) > 250, f"the menu's words aren't seen over the page: {ink} on {ground}")
    p.press(row)
    p.rest(0.6)
    p.key("esc")
    p.rest(0.6)
    expect(n() == 0, "the page had the press on the menu")
    # what's over it gone, it's the page's again
    at = drawn(p, panel)
    p.press((at.x + 90, at.y + 200))
    asked(p, "click")


@check("4-101", "7-70", ways=(DARK, LIGHT), web=True, own=True, s=70)
def dialog_over_the_page(p):
    "Send Feedback and Settings stand whole over the page, which stays in sight beside them, scrolled as it was, and takes presses once they're shut"
    panel = panel_of(p)
    open_page(p, panel, "http://127.0.0.1/harbour")
    at = drawn(p, panel)
    p.scroll((at.cx, at.y + 200), -40)
    c = asked(p, "scroll")
    p.settle(0.4, 5)
    down = sum(c["dy"] for c in calls(p) if c["op"] == "scroll")
    was = p.pixels()
    here = [(at.right - 20 - 9 * i, at.bottom - 30 - 11 * i) for i in range(8)]
    for keys in ("cmd+.", "cmd+,"):
        p.key(keys)
        p.rest(0.7)
        get = p.pixels()
        p.shot(f"over-page-{keys[-1].replace('.', 'feedback').replace(',', 'settings')}.png")
        r, g, b = get(at.right - 12, at.bottom - 12)
        wr, wg, wb = was(at.right - 12, at.bottom - 12)
        expect(abs((r + g + b) - (wr + wg + wb)) < 0.75 * (wr + wg + wb) and r + g + b > 60, f"the page isn't in sight beside it as {keys} is open: {(r, g, b)}, it was {(wr, wg, wb)}")
        p.press((at.right - 12, at.bottom - 12))        # (beside it: that shuts it, or does nothing)
        p.rest(0.4)
        p.key("esc")
        p.rest(0.5)
        expect(not [c for c in calls(p) if c["op"] == "click"], "the page had a press while the dialog was open")
    get = p.pixels()
    expect(all(sum(abs(a - b) for a, b in zip(get(*q), was(*q))) < 30 for q in here), "the page isn't as it was")
    expect(sum(c["dy"] for c in calls(p) if c["op"] == "scroll") == down, "it was scrolled meanwhile")
    p.press((at.x + 60, at.y + 120))
    asked(p, "click")


@check("3-86", ways=(DARK,), own=True, s=60, web=True)
def edits_in_the_page(p):
    "\u2318A, \u2318C, \u2318X, \u2318V and \u2318Z with the page in hand are the page's, on this machine's clipboard: copied there, pasted in the chat, and back"
    panel = panel_of(p)
    open_page(p, panel, "http://127.0.0.1/harbour")
    at = drawn(p, panel)
    p.press((at.cx, at.y + 40))
    p.type("three barrels")
    p.until(lambda f: "".join(c["text"] for c in calls(p) if c["op"] == "type") == "three barrels", "the typing", 6)
    p.key("cmd+a")
    asked(p, "key", keys=MOD + "+a")
    p.key("cmd+c")
    asked(p, "copy")
    p.rest(0.5)
    p.press(p.box)
    p.key("cmd+v")
    p.until(lambda f: p.box.value == "three barrels", f"it in the chat's box", 4)
    p.type(" and a wick")
    p.key("cmd+a")
    p.key("cmd+c")
    p.press((at.cx, at.y + 40))
    p.key("cmd+v")
    asked(p, "paste", text="three barrels and a wick")
    p.key("cmd+z")
    asked(p, "key", keys=MOD + "+z")
    p.key("cmd+x")
    asked(p, "copy", cut=True)


@check("3-84", "6-257", ways=(DARK, LIGHT), web=True, own=True, s=80)
def glow_keeps_to_it(p):
    "While Claude's at it the glow is on the page's own edges, whatever the window and the panel are made; the page never leaves its frame"
    panel = panel_of(p)
    by_claude(p, op="navigate", url="http://127.0.0.1/harbour")
    p.until(lambda f: "harbour" in f.words(panel), "the page", 8)

    def around(size=None):
        """Where the page is, with its glow: along each of its edges, half-way."""
        p.settle(0.4, 5)
        edge = p.box.rect.right + 14
        inside = Rect(edge, 0, p.now.size[0] - edge, p.now.size[1])
        end = time.time() + 12 * rigs.longer()
        while True:
            at = page(p, inside)
            by_claude(p, op="click", x=500, y=300)
            p.rest(0.25)
            get = p.pixels()
            ends = {"left": (at.x + 2, at.cy), "right": (at.right - 3, at.cy), "top": (at.cx, at.y + 2), "bottom": (at.cx, at.bottom - 3)}
            lit = {k: get(*q)[2] - get(*q)[0] > 20 for k, q in ends.items()}
            if all(lit.values()):
                return at
            expect(time.time() < end, f"the glow isn't on {[k for k, v in lit.items() if not v]} of the page, at {at} of a window of {p.now.size}")
    a = around()
    p.resize(900, 640)
    b = around()
    expect(b.right <= 900 and b.bottom <= 640 and (b.w, b.h) != (a.w, a.h), f"the page is {b} in a window of 900 by 640")
    p.resize(1400, 860)
    c = around()
    expect(c.right <= 1400 and c.bottom <= 860 and c.h > b.h, f"the page is {c} in a window of 1400 by 860")
    p.shot("glow-large.png")
    grip = p.box.rect.right + 13
    p.drag((grip, 500), by=(-150, 0))
    d = around()
    expect(d.w > c.w + 100 and d.right <= 1400, f"the panel dragged wider, the page went from {c} to {d}")


@check("4-102", "5-91", ways=(DARK,), web=True, own=True, s=60)
def tabs_at_once(p):
    "A tab picked is lit at once and its page soon after, though another's still loading; one that can't be drawn leaves the bar and the others working"
    p.resize(1700, 860)                   # (where the three have room: a tab's 120 at least, and a bar they don't fit in goes along to the one in front)
    panel = panel_of(p)
    open_page(p, panel, "http://127.0.0.1/harbour")
    drawn(p, panel)
    for name in ("lamps", "slow/tides"):
        p.press(p.need("New tab", inside=panel))
        asked(p, "new_tab", n=1 if name == "lamps" else 2)
        p.rest(0.4)
        open_page(p, panel, f"http://127.0.0.1/{name}")
    row = lambda name: next((l for l in p.now.lines if l.seen.meets(panel) and l.rect.y < 200 and tidy(l.text) == name), None)
    p.until(lambda f: row("Harbour") and row("Lamps") and row("Tides"), "three tabs", 4)
    worst = 0
    for i in range(10):
        to = ("Harbour", "Lamps", "Tides")[i % 3]
        r = row(to).rect
        t = time.time()
        p.press(r)
        p.until(lambda f: ("tides" if to == "Tides" else to.lower()) in str(address(p, panel).value), f"{to}'s address", 3)
        worst = max(worst, time.time() - t)
        p.rest(0.1)
    quick(worst < 0.5, f"a tab picked took {worst:.2f} s to be the one shown")
    n = len([c for c in calls(p) if c["op"] == "select_tab"])
    expect(n >= 9, f"{n} of 10 picks got there")


@check("5-90", ways=(DARK,), web=True, own=True, s=90)
def presses_land(p):
    "Presses on a page watched land where they were put, however the window and the panel are made and after its picture has changed"
    panel = panel_of(p)
    open_page(p, panel, "http://127.0.0.1/harbour")
    drawn(p, panel)
    n = 0
    for w, h in ((1100, 760), (1400, 860), (980, 640), (1240, 900)):
        p.resize(w, h)
        p.settle(0.4, 5)
        edge = p.box.rect.right + 14
        p.rest(0.6)
        at = page(p, Rect(edge, 0, w - edge, h))
        for x, y in ((0.1, 0.15), (0.5, 0.5), (0.9, 0.8)):
            n += 1
            to = (at.x + at.w * x, at.y + at.h * y)
            p.press(to)
            c = asked(p, "click", n=n)
            seen = [k for k in calls(p) if k["op"] == "click"][-1]
            expect(abs(seen["x"] - at.w * x) < 3 and abs(seen["y"] - at.h * y) < 3, f"in a window of {w} by {h} a press at {at.w * x:.0f}, {at.h * y:.0f} came to {seen['x']}, {seen['y']}")
            p.rest(0.45)


@check("1-105", ways=(DARK,), own=True)
def own_browser_from_the_start(p):
    "A new Claude chat is started with its own browser's tools on, nothing to turn on first"
    # (a Claude that has them says so in its program, where the host looks)
    claude = p.rig.root / "bin/claude"
    claude.write_text(claude.read_text().rstrip("\n") + "\n# --chrome\n")
    p.rig.bounce("workshop", 1)
    p.see("Juniper", 15)
    # (nothing's sent to a host that said it's stopping, till it's heard from again)
    p.lack("Daemon stopping", 15)
    p.press(p.any("=New session", "New session"))
    p.until(lambda f: f.field and f.field.rect.x > p.side.w, "its box", 3)
    p.type(p.fresh("open the page"))
    p.key("cmd+enter")
    p.show("The short answer is", 12)
    log = pathlib.Path(p.rig.env("workshop")["FAKE_CLAUDE_LOG"]).read_text(errors="replace")
    argv = json.loads([l for l in log.splitlines() if l.startswith("START ") and "--append-system-prompt" in l][-1].split(" argv=", 1)[1])
    expect("--chrome" in argv, f"it was started without: {[a for a in argv if a.startswith('--')]}")


@check("3-87", ways=(DARK,), own=True, s=80)
def window_as_it_was_left(p):
    "The browser out in its own window again is as large as it was left, after a restart too"
    panel = panel_of(p)
    open_page(p, panel, "http://127.0.0.1/harbour")
    drawn(p, panel)

    def out():
        # (a window that was closed gives its number to the next)
        for n in [n for n in p.others if n != p.win]:
            del p.others[n]
        before = p.windows
        p.press(p.need("Move to Its Own Window", inside=Rect(p.box.rect.right + 14, 0, 2000, 200)))
        return before, new_window(p, before)
    before, all = out()
    p.resize(940, 610)
    p.rest(0.6)
    expect(p.now.size[0] == 940, f"it's {p.now.size}")
    p.window(before[0])
    p.press(p.need("Put Back in the Side Panel"))
    p.rest(0.8)
    _, all = out()
    expect((round(all.w), round(all.h)) == (940, 610), f"left 940 by 610 it opens {all.w} by {all.h}")
    p.window(before[0])
    p.press(p.need("Put Back in the Side Panel"))
    p.rest(0.8)
    p.again()
    p.see("Juniper", 10)
    p.settle(0.4, 5)
    _, all = out()
    expect((round(all.w), round(all.h)) == (940, 610), f"after a restart it opens {all.w} by {all.h}")


@check("P867-1", ways=(DARK,), web=True, own=True, s=60)
def not_started_blank(p):
    "A Bot's Browser page starts no browser while it would only be blank: its address is there, nothing's asked of one however long it's left; an address typed starts it and opens the page"
    p.go_to("Juniper")
    wide = p.box.rect.right
    p.key("ctrl+opt+b")
    p.until(lambda f: p.box.rect.right < wide - 200, "the side panel", 4)
    p.settle(0.3, 3)
    x = p.box.rect.right + 14
    panel = Rect(x, 0, p.now.size[0] - x, p.now.size[1])
    p.scroll((x + 60, 66), 0, -2000)            # (the row of pages opens at the one last in front, which may be past the Browser's)
    p.settle(0.3, 4)
    p.press(p.see("Browser", inside=Rect(x, 0, 2000, 130)))
    address(p, panel)
    p.rest(7)                                   # (it's looked for again every five seconds)
    expect(not calls(p), f"one was started, and asked {[c['op'] for c in calls(p)]}")
    expect(not p.now.find("Try Again", inside=panel) and not any(c[2] > 200 and c[0] >= x for c in p.now.raw["pic"]), "it isn't empty")
    open_page(p, panel, "http://127.0.0.1/harbour")
    p.until(lambda f: any(c[2] > 200 and c[0] >= x for c in f.raw["pic"]), "the page's picture", 8)


# (not on the web: a page leaves that key to the browser it is in)
@check("P798-1", ways=(DARK,), own=True, s=70)
def address_by_key(p):
    "⌘L puts the keys in the browser's address with all of it picked, so what's typed goes over it: beside a chat, and from the page itself"
    panel = panel_of(p)
    open_page(p, panel, "http://127.0.0.1/harbour")
    p.settle(0.4, 5)
    for n, where in enumerate(("the page", "the address")):
        if where == "the page":
            at = panel
            p.press((at.x + at.w / 2, at.y + at.h * 0.7))
            p.rest(0.4)
            expect(not (p.now.field and p.now.field.id == address(p, panel).id), "a press on the page left the keys in the address")
        p.key(MOD + "+l")
        p.until(lambda f: f.field and f.field.id == address(p, panel).id, f"the keys in the address, from {where}", 3)
        url = f"http://127.0.0.1/over-{n}"
        p.type(url)
        p.until(lambda f: address(p, panel).value == url, f"only what's typed in it, from {where}", 3)
        p.key("enter")
        asked(p, "navigate", url=url)
        p.settle(0.4, 5)


@check("P304-1", web=True, own=True, s=60)
def streams_while_shown(p):
    "The Browser page is streamed to only while it's shown: another page of the side panel, or the panel shut, ends it, and it's there again as it's shown"
    panel = panel_of(p)
    open_page(p, panel, "http://127.0.0.1/harbour")
    drawn(p, panel)
    def to(n):
        at = [f for f in (p.rig.root / "data/baude").glob("emission*/watched")]
        return at and (sum(int(f.read_text() or 0) for f in at) > 0) == bool(n)
    p.until(lambda f: to(1), "it streamed to", 5)
    p.press(p.need("Files", inside=Rect(panel.x, 0, 2000, 130)))
    p.until(lambda f: to(0), "the stream ended with Files in front", 8)
    p.press(p.need("Browser", inside=Rect(panel.x, 0, 2000, 130)))
    p.until(lambda f: to(1), "it streamed to again", 8)
    drawn(p, panel)
    p.key("ctrl+opt+b")
    p.until(lambda f: to(0), "the stream ended with the panel shut", 8)

@check("D-26", own=True, app="emission", s=70)
def emission_menu_edges(p):
    "Emission's menu stays inside the window, closes by its button and Escape, and keeps unavailable actions visible"
    p.resize(800, 600)
    p.settle(0.4, 5)
    b = p.see("=Menu", kind="control").rect
    for how in ("button", "escape"):
        p.press((b.cx,b.cy))
        p.see("New Private Window")
        p.settle(0.3, 5)
        for label in ("New Window", "Reopen Closed Tab"):
            r = p.see("="+label).rect
            expect(r.x >= 0 and r.right <= p.now.size[0] and r.y >= 0 and r.bottom <= p.now.size[1], f"{label} is clipped at {r}")
        p.scroll(p.see("New Private Window"), 2000)
        p.settle(0.4, 5)
        last = p.see("=Print…", kind="text")
        expect(last.seen.h >= last.rect.h - 1 and last.rect.bottom <= p.now.size[1], f"Print clipped after scrolling at {last.rect}")
        p.shot(f"own-menu-{p.name}.png")
        if how == "button": p.press((b.cx,b.cy))
        else: p.key("esc")
        p.gone("New Private Window")
        p.rest(0.4)
        expect(not p.now.has("New Private Window"), "Emission's menu reopened")
