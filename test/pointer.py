"""The page's pointer, wheel and fingers, as a person has them: python3 -I test/pointer.py [PART]…  (needs test/rig.py up and web/build.sh)"""
import json, pathlib, sys, time
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from person import *

HEAVY = "Ten thousand turns"


def top(p):
    """How far down what scrolls at the right is: more, further down (a chat's: 100,000 for each row above, and how far into its first)."""
    return max((s for s in p.now.raw["scroll"] if s[2] > 300), key=lambda s: s[2] * s[3])[5]


def heavy(p):
    """The heavy chat, open at its end."""
    p.go(HEAVY); p.until(lambda f: any(s[2] > 300 and s[5] > 0 for s in f.raw["scroll"]), "its messages", 15); p.settle(s=8)


def shapes(p):
    p.go("Repaint the hands"); p.settle(s=6)
    p.hover("New session"); p.cursor("hand")
    c = max((c for c in p.now.controls if c.role == "field"), key=lambda c: c.rect.y)
    p.move((c.rect.x + 40, c.rect.cy)); p.cursor("text")
    p.press("New session", button=1)
    time.sleep(0.3)
    if p.js("document.querySelectorAll('dialog, [popover]:popover-open').length"): raise Wrong("the browser's own menu")


def wheel(p):
    heavy(p)
    a = top(p); p.scroll((700, 300), -900)
    p.until(lambda f: top(p) < a - 300, f"the wheel to move it from {a}", 8)
    p.settle(s=4); c = top(p); time.sleep(0.8)
    if abs(top(p) - c) > 0.6: raise Wrong(f"it went on by itself: {c} to {top(p)}")


def fingers(p):
    touch = lambda kind, x=0, y=0: p.call("finger", type=kind, x=x, y=y)
    heavy(p)
    a = top(p)
    p.call("swipe", x=700, y=200, dx=0, dy=240, ms=130); b = top(p)
    if not b < a - 100: raise Wrong(f"the drag moved it from {a} to {b}")
    p.until(lambda f: top(p) < b - 20, f"it to glide on from {b}", 4)
    p.call("swipe", x=700, y=200, dx=0, dy=240, ms=130)
    touch("touchStart", 700, 300); touch("touchEnd"); time.sleep(0.1); d = top(p); time.sleep(0.4)
    if abs(top(p) - d) > 1: raise Wrong("a touch didn't stop it")


class Handheld(Web):
    """A page as narrow as a phone's: the list of chats is the whole of it."""
    side = property(lambda p: max((Rect(*s[:4]) for s in p.now.raw["scroll"] if s[3] > 200), key=lambda r: r.w * r.h, default=None) or p.fail())

    def fail(self): raise Wrong("no list of chats is in sight")


def held(p):
    "A finger held on a word takes it and opens its menu, whose Copy copies it; on a link, the link's; the arrow at the end of a chat goes back there"
    p.go("Fix the slow clock"); p.settle(s=8)
    pane = Rect(0, 60, 390, 520)
    touch = lambda kind, x=0, y=0: p.call("finger", type=kind, x=x, y=y)
    def hold(x, y): touch("touchStart", x, y); time.sleep(0.8); touch("touchEnd")
    def tap(at): touch("touchStart", at.rect.cx, at.rect.cy); touch("touchEnd")
    # (the page goes by what was last used: a mouse, till a finger has been lifted)
    touch("touchStart", 200, 27); touch("touchEnd"); time.sleep(0.4)
    word = lambda f: next((t for t in f.texts if not t.icon and t.text.strip().isalpha() and len(t.text.strip()) > 5 and t.rect.meets(pane) and pane.y + 40 < t.rect.cy < pane.bottom - 60), None)
    p.until(word, "a word of the chat", 8); p.settle(s=4); l = word(p.now)
    hold(l.rect.cx, l.rect.cy)
    copy = p.until(lambda f: f.find("=Copy", inside=None), "the menu", 4)
    p.shot("held-menu.png")
    tap(copy); p.until(lambda f: not f.find("=Copy Message") and not f.find("=Select All"), "the menu gone", 4)
    time.sleep(0.3)
    got = p.copied()
    if got != l.text.strip(): raise Wrong(f"copied {got!r} of {l.text!r}")
    touch("touchStart", 20, 27); touch("touchEnd"); p.until(lambda f: f.has("New session"), "the list again", 4); p.settle(s=4)
    heavy(p)
    p.call("swipe", x=pane.cx, y=pane.y + 120, dx=0, dy=300, ms=100); p.settle(s=6)
    p.call("swipe", x=pane.cx, y=pane.y + 120, dx=0, dy=300, ms=100); p.settle(s=6)
    a = top(p)
    end = p.until(lambda f: f.find("Go to the newest messages"), "the way to the end", 4)
    p.shot("held-end.png")
    tap(end); p.until(lambda f: top(p) > a + 200, "its end again", 6)


PARTS = {"shapes": shapes, "wheel": wheel, "fingers": fingers, "held": held}

if __name__ == "__main__":
    bad = 0
    for name in sys.argv[1:] or PARTS:
        try:
            with Handheld(touch=True, size=(390, 780)) if name == "held" else Web(touch=name == "fingers") as p:
                PARTS[name](p)
                wrong = [x for x in p.call("said") if "WebGPU" not in x and "can't do this" not in x]
            print("ok    ", name, *wrong, flush=True)
        except Exception as e:
            bad += 1
            print("FAILED", name, str(e)[:600], flush=True)
    sys.exit(bool(bad))
