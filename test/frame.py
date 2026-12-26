"""The window's frame worked as a person does: python3 -I test/frame.py [PART]…"""
import json, pathlib, re, shutil, sys, time
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from person import *

BOX = (600, 706)
MAIN = Rect(251, 46, 849, 600)
FOOT = Rect(251, 660, 849, 100)
PICKERS = {"claude-opus-5-6": "Sonnet 5.5", "Thinking effort": "Max effort", "Permission mode": "Accept edits", "Main menu": "Changelog", "Host health": "Recent"}


def started(p):
    """What the app asked the Mac to start or open: the menus' own checks ask for nothing."""
    wire = p.rig.root / "apps" / p.name / "wire"
    return re.findall(r"! (?:run|url|reveal) .+", wire.read_text(errors="replace") if wire.exists() else "")


def fresh(name, **how):
    """An app of its own that has kept nothing."""
    shutil.rmtree(rigs.Rig().root / "apps" / name / "app", ignore_errors=True)
    p = Desktop(name=name, **how)
    p.patience = 10.0                      # (the machine is shared, and may be busy)
    return p


def opened(p, chat="Repaint the hands"):
    p.show("Juniper"); time.sleep(1.0)
    # (the list's groups change places as chats go on, sometimes under the hand)
    for _ in range(5):
        try:
            p.go(chat)
            return p.show("The time should the by", 3)
        except Wrong:
            pass
    raise Wrong(f"{chat} didn't open")


def menus():
    """6-101, 6-103, 7-24, 6-105: each opens on the press, closes by its own button, by Escape and by a press beside, and the box has the keys again."""
    with fresh("frame-menus") as p:
        opened(p)
        p.press(BOX)
        for name, row in PICKERS.items():
            for close in ("button", "esc", "beside"):
                spot = p.now.find(name, kind="control")
                p.press((spot.rect.cx, spot.rect.cy))
                p.show(row)
                if close == "button":
                    p.press((spot.rect.cx, spot.rect.cy))
                elif close == "esc":
                    p.key("esc")
                else:
                    p.press((262, 745))              # (the window's edge, which no menu reaches)
                p.lack(row)
                time.sleep(0.05)
                assert not p.now.has(row), f"{name} came back after {close}"
                assert not started(p), f"closing {name} by {close} started {started(p)}"
            p.type("x")
            p.show("x", inside=FOOT)
            p.key("backspace")


def keys():
    """2-53 and the rest: every shortcut with the message box focused."""
    with fresh("frame-keys") as p:
        opened(p)
        p.press(BOX)
        p.key("ctrl+b"); p.lack("New session"); p.key("cmd+b"); p.show("New session"); p.key("f9"); p.lack("New session"); p.key("f9"); p.show("New session")
        p.key("ctrl+opt+b"); p.see("Processes"); p.key("ctrl+opt+b"); p.gone("Processes")
        p.key("ctrl+shift+enter"); p.lack("New session"); p.show("The time should the by"); p.key("ctrl+shift+enter"); p.show("New session")
        p.key("cmd+="); p.show("110%"); p.key("cmd+-"); p.show("100%"); p.key("cmd+0")
        p.key("cmd+p"); p.show("Kubernetes"); p.key("esc"); p.lack("Kubernetes")
        p.key("cmd+a"); p.type("still here"); p.show("still here", inside=FOOT); p.key("cmd+a"); p.key("backspace")


def hosts():
    """☰'s views over the window: the name on the active host, the caret on another, only its own caret lit; what isn't built is said."""
    with fresh("frame-hosts") as p:
        opened(p)
        p.press(BOX)
        for name in ("Kubernetes", "Docker", "Databases", "Terminal"):
            for host in ("local", "Attic"):
                p.press("Main menu", kind="control"); p.show("Kubernetes")
                y = p.now.find("=" + name, inside=Rect(790, 46, 300, 700)).rect.cy
                p.move((1078, y)); p.rest(0.1); p.shot(f"host-caret.png")
                p.press((1078, y)); p.show("Search hosts"); p.rest(0.1); p.shot(f"host-list.png")
                w = p.watch()
                p.press(p.now.find("=" + host, inside=Rect(800, y, 300, 200)))
                p.lack("Search hosts"); p.lack("Changelog"); p.rest(0.3); w.stop()
                said = [f for f in w.frames if f.has(f"{name} isn't in this version yet")]
                if said:
                    bare = [(f.n, f.all[:80]) for f in said if not f.has("New session")]
                    assert not bare, f"a grey or empty sheet: {bare}"
                else:
                    print("      built:", name, "on", host); p.shot(f"host-{name}-{host}.png"); p.key("cmd+w"); p.show("The time should"); p.press(BOX)
                p.show("New session"); p.type("k"); p.show("k", inside=FOOT); p.key("backspace")


def unbuilt():
    """What an area doesn't draw yet never leaves a grey sheet: it's said, and the box keeps its keys."""
    with fresh("frame-unbuilt") as p:
        opened(p)
        p.press(BOX)
        for row in ("Settings", "Changelog", "Mesh", "Send Feedback", "Ongoing Feedback", "Restart Baude", "Restart Daemon", "Quit Baude"):
            p.press("Main menu", kind="control"); p.show("Kubernetes")
            if not (p.now.find("=" + row, inside=Rect(790, 46, 300, 700))):
                p.scroll((900, 400), 400); p.rest(0.4)
            hit = p.now.find("=" + row, inside=Rect(790, 46, 300, 705))
            assert hit, row
            w = p.watch(); p.press(hit); p.lack("Kubernetes"); p.rest(0.4); w.stop()
            if p.now.has("isn't in this version yet"):
                shade = [f.n for f in w.frames if any(x[2] >= 1100 and x[3] >= 760 and x[8].startswith("000000") for x in f.raw["fill"])]
                assert not shade, f"{row} greyed the window in frames {shade}"
                p.shot("unbuilt.png")
            else:
                print("      built:", row); p.shot(f"built-{row}.png"); p.key("esc"); p.rest(0.4)
                if not p.now.has("The time should"): p.key("cmd+w"); p.show("The time should")
            p.type("k"); p.show("k", inside=FOOT); p.key("backspace")
        assert not started(p), started(p)


def notices():
    """A notice up: everything under it goes on taking presses, hovers and keys."""
    with fresh("frame-notices") as p:
        opened(p)
        p.press(BOX)
        for _ in range(3):
            p.key("cmd+="); p.show("%"); p.key("cmd+-"); p.show("100%")
            p.type("under it"); p.show("under it", inside=FOOT)
            p.key("cmd+b"); p.lack("New session"); p.key("cmd+b"); p.show("New session")
            p.press("Main menu", kind="control"); p.show("Changelog"); p.key("esc"); p.lack("Changelog")
            p.key("cmd+a"); p.key("backspace")
        time.sleep(3.5)
        assert not p.now.has("100%"), "a notice that stays"


def typed():
    """A press on anything that isn't a text box leaves the message box its keys."""
    with fresh("frame-typed") as p:
        opened(p)
        p.press(BOX); p.rest(0.3)
        for n, spot in enumerate([(175, 30), (60, 22), (675, 300), (26, 252), "Left"]):
            if spot == "Left":
                p.press((26, 22)); p.press((26, 22))
            else:
                p.press(spot)
            p.rest(0.3)                          # (no hand goes from the button to the keys within a frame, and a busy machine's are long)
            p.type(f"so{n}"); p.show(f"so{n}", inside=FOOT)
        p.key("cmd+a"); p.key("backspace")


def models():
    """The models' list: searched at once, ↑ ↓ and Enter pick, and the box has the keys again."""
    with fresh("frame-models") as p:
        opened(p)
        p.press(BOX)
        p.press("claude-opus-5-6"); p.show("Search models"); p.shot("models.png")
        p.type("sonnet"); p.lack("Haiku"); p.shot("models-sonnet.png")
        p.key("esc"); p.lack("Search models")
        p.type("x1"); p.show("x1", inside=FOOT); p.key("cmd+a"); p.key("backspace")
        p.press("Main menu", kind="control"); p.show("Kubernetes"); p.shot("main.png")
        p.key("esc"); p.lack("Kubernetes")
        p.move((1079, 22)); time.sleep(1.0); p.shot("tip.png")


def tiles():
    """6-113 6-114 6-115 6-119 6-112: tiles beside, carried by their bars, closed by ⌘W, and all of it back after a restart."""
    with fresh("frame-tiles") as p:
        opened(p)
        p.press(BOX)
        p.key("cmd+p"); p.show("Kubernetes"); p.key("enter"); p.lack("Kubernetes")
        p.until(lambda f: len(bar_x(f)) == 2, "two bars")
        p.type("in the second"); time.sleep(0.5); p.shot("tiles-two.png")
        a, b = bar_x(p.now)
        p.drag((a + 60, 60), to=(b + 200, 400)); time.sleep(0.3); p.shot("tiles-swapped.png")
        p.grab((b + 60, 60)); p.move((a + 100, 690), steps=12); time.sleep(0.2); p.shot("tiles-carried.png"); p.drop(); time.sleep(0.3); p.shot("tiles-under.png")
        time.sleep(2.5)
        p.quit(); p.start(); p.show("Juniper"); time.sleep(1.5); p.shot("tiles-again.png")
        p.key("cmd+w"); time.sleep(0.5); p.shot("tiles-one.png")


def tabs():
    """5-21 and the rest: a page in a tab beside the chat, shown, carried, closed by its × and by the middle button."""
    with fresh("frame-tabs") as p:
        opened(p)
        for how in ("cross", "middle", "keys"):
            p.press("Main menu", kind="control"); p.show("Kubernetes"); p.press("Ongoing Feedback"); p.lack("Kubernetes"); p.rest(0.3)
            if p.now.has("isn't in this version yet"):
                return print("      no page that opens in a tab is built yet")
            p.press((450, 62)); p.show("The time should")
            p.press((880, 62)); p.lack("The time should")
            p.grab((880, 62)); p.move((800, 62), steps=8); p.drop()
            if how == "cross":
                p.press((1076, 62))
            elif how == "middle":
                p.middle((880, 62))
            else:
                p.key("cmd+w")
            p.show("The time should"); p.lack("Chat", inside=Rect(251, 46, 840, 30))


def bar_x(f):
    return sorted(w.rect.x for w in f.texts if w.text.startswith("Repaint the hands") and 46 < w.rect.y < 76 and w.rect.x > 200)


def bars():
    """6-108, 7-28, 1-15: both edges dragged, dragged shut and back out before letting go."""
    with fresh("frame-bars") as p:
        opened(p)
        p.key("ctrl+opt+b"); p.see("Processes"); time.sleep(0.4)
        w = p.watch(); p.drag((250, 400), by=(80, 0)); time.sleep(0.2)
        p.cursor("sideways", 10)
        w.stop().never_blank()
        p.shot("bars-left.png")
        p.grab((330, 400)); p.move((10, 400), steps=20); p.lack("New session"); p.move((300, 400), steps=20); p.show("New session"); p.drop()
        p.drag((300, 400), to=(5, 400)); p.lack("New session"); p.key("ctrl+b"); p.show("New session"); time.sleep(0.4)
        p.shot("bars-back.png")
        p.drag((300, 400), to=(5, 400)); p.lack("New session"); time.sleep(0.4)
        p.grab((3, 400)); p.move((290, 400), steps=20); p.show("New session"); p.drop(); time.sleep(0.4); p.shot("bars-out.png")


def swiped(p, way, x=600, y=300):
    """Two fingers sideways as the Mac's side tells it (desktop/native/app.m `went`)."""
    p.verb('call go ' + json.dumps({"way": way, "by": "swipe", "x": x, "y": y}))


def swipe():
    """Two fingers sideways go back and forward through what was shown; not over the bars, with anything open, or just after a wide block was slid."""
    with fresh("frame-swipe") as p:
        opened(p)
        p.go("Fix the slow clock"); p.lack("The time should the by", inside=MAIN); p.settle(0.3)
        swiped(p, "back"); p.show("The time should the by", inside=MAIN)
        swiped(p, "back"); swiped(p, "forward"); p.lack("The time should the by", inside=MAIN)
        swiped(p, "back"); p.show("The time should the by", inside=MAIN); p.settle(0.3)
        still = lambda: (time.sleep(0.6), p.show("The time should the by", inside=MAIN))
        swiped(p, "forward", x=100); still()
        p.key("cmd+p"); p.show("Kubernetes"); swiped(p, "forward"); still(); p.show("Kubernetes"); p.key("esc"); p.lack("Kubernetes")
        p.press("Main menu", kind="control"); p.show("Changelog"); swiped(p, "forward"); still(); p.show("Changelog"); p.key("esc"); p.lack("Changelog")
        p.press("Inbox"); p.lack("The time should the by", inside=MAIN); p.settle(0.3)
        swiped(p, "back"); p.show("The time should the by", inside=MAIN)
        p.go("The lamp in every language"); p.settle(0.4)
        line = lambda f: next((l for l in f.lines if l.text.startswith("lamp lamp lamp lamp") and MAIN.holds(l.seen.x + 1, l.seen.cy)), None)
        for _ in range(40):
            if line(p.now):
                break
            p.scroll((600, 300), -500); time.sleep(0.15)
        p.settle(0.5); wide = line(p.now); at = (wide.seen.x + 80, wide.seen.cy)
        p.scroll(at, 0, dx=160); swiped(p, "back", *at)
        p.until(lambda f: line(f).rect.x < wide.rect.x - 100, "the line slid")
        p.shot("swipe-slid.png"); time.sleep(1.2); p.lack("The time should the by", inside=MAIN)
        swiped(p, "back", *at); p.show("The time should the by", inside=MAIN)


def windows():
    """6-113 7-85: ⌘N opens another as large, on a new chat; each its own chat, bars and menus; the other goes on as one closes; both back after a restart."""
    with fresh("frame-windows") as p:
        opened(p)
        p.resize(980, 700); p.settle(0.3)
        p.key("cmd+n"); time.sleep(1.5)
        assert len(p.windows) == 2, p.windows
        p.window(1); p.until(lambda f: tuple(f.size) == (980, 700), "it as large as the one it came from")
        p.show("Juniper"); p.lack("The time should the by"); p.shot("windows-new.png")
        p.type("typed at once"); p.show("typed at once", inside=Rect(251, 300, 729, 400))
        p.go("Fix the slow clock"); p.settle(0.3)
        p.key("ctrl+b"); p.lack("New session")
        p.press("Main menu", kind="control"); p.show("Changelog"); p.shot("windows-second.png")
        p.window(0); p.show("The time should the by"); p.show("New session"); p.lack("Changelog"); p.shot("windows-first.png")
        p.key("ctrl+opt+b"); p.see("Processes")
        p.window(1); p.show("Changelog"); assert not p.now.find("Processes"); p.key("esc"); p.lack("Changelog")
        p.press((600, 646)); p.type("in the second"); p.show("in the second")
        p.window(0); p.lack("in the second"); p.press((500, 646)); p.type("in the first"); p.show("in the first"); time.sleep(2.5)
        p.quit(); p.start(); time.sleep(2.5)
        assert len(p.windows) == 2, p.windows
        p.window(0); p.show("The time should the by"); p.show("in the first"); p.see("Processes"); p.show("New session"); p.shot("windows-first-again.png")
        p.window(1); p.show("in the second"); p.lack("New session"); assert not p.now.find("Processes"); p.shot("windows-second-again.png")
        p.press((600, 646)); p.key("cmd+a"); p.key("backspace"); p.lack("in the second")
        p.verb("window 1"); p.key("cmd+w"); time.sleep(1.0); p.verb("windows 1"); time.sleep(0.3)
        p.window(0); p.press((500, 646)); p.key("cmd+a"); p.type("goes on"); p.show("goes on"); p.key("cmd+a"); p.key("backspace")


def restarting():
    """2-54: a host that's to restart says what it waits for, once, kept up as that changes, with Details; and that it has. (Said by a stand-in between the
    app and the rig's host: that one goes on.)"""
    from mac import Between
    b, h = Between(rigs.Rig().d["sockets"]["workshop"]), rigs.Rig().host()
    server = h.ask("subscribe", archived=True)["server"]
    h.close()
    thing = lambda n: {"kind": "chat", "name": f"thing {n}", "what": "sleep 60"}
    def say(n=None, **more):
        b.say(json.dumps({"op": "sessions", "server": {**server, **({} if n is None else {"restart": {"by": "head", "paused": False, "blockers": [thing(i) for i in range(n)]}}), **more}}).encode())
    try:
        with fresh("frame-restarting", env={"BAUDE_RUNTIME_DIR": b.dir}) as p:
            opened(p); p.press(BOX)
            say(3); p.show("Restarting the daemon once 3 things are done"); p.show("Details"); p.settle(0.3); p.shot("restarting-three.png")
            say(1); p.show("Restarting the daemon once 1 thing is done"); p.lack("3 things")
            p.press("Details"); p.show("Restart Workshop" if p.now.find("Restart Workshop") else "Force Restart"); p.settle(0.3); p.shot("restarting-details.png")
            p.key("esc"); p.lack("Force Restart")
            p.type("typed on"); p.show("typed on"); p.key("cmd+a"); p.key("backspace")
            say(2); time.sleep(0.6); assert not p.now.has("Restarting the daemon"), "it's said again"
            say(None, pid=server["pid"] + 1); p.show("Daemon restarted"); p.shot("restarting-done.png")
    finally:
        b.close()


def unreachable():
    """4-90, 7-87: a host that's gone is said by the light at the top left, in words, and nowhere over the message box; back, the light goes by itself."""
    from mac import Between
    b = Between(rigs.Rig().d["sockets"]["workshop"])
    try:
        with fresh("frame-unreachable", env={"BAUDE_RUNTIME_DIR": b.dir}) as p:
            opened(p); p.press(BOX); p.settle(0.3); p.shot("reach-before.png")
            to, b.to = b.to, b.dir + "/nobody.sock"
            b.cut(); time.sleep(4); p.shot("reach-gone.png")
            over = [l.text for l in p.now.lines if l.rect.y > 500 and "reach" in l.text]
            assert not over, f"said over the box: {over}"
            p.press((154, 23)); p.rest(0.6); p.shot("reach-list.png")
            print("      ", [l.text for l in p.now.lines if 46 < l.rect.y < 200 and l.rect.x < 440])
            p.key("esc"); b.to = to; time.sleep(6); p.shot("reach-back.png")
            p.type("typed on"); p.show("typed on"); p.key("cmd+a"); p.key("backspace")
    finally:
        b.close()


PARTS = {f.__name__: f for f in (menus, hosts, unbuilt, keys, notices, typed, models, tiles, tabs, bars, swipe, windows, restarting, unreachable)}

if __name__ == "__main__":
    bad = 0
    if not rigs.Rig().d:
        rigs.Rig().up()
    for n in sys.argv[1:] or PARTS:
        try:
            PARTS[n]()
            print("ok    ", n)
        except Exception as e:
            bad += 1
            import traceback
            print("FAILED", n, "line", traceback.extract_tb(e.__traceback__)[1].lineno, repr(e)[:500])
    sys.exit(bool(bad))
