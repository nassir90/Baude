"""Typing in the web page's boxes, as a person and an input method do, and how fast it is with a long text: python3 -I test/boxes.py [PART]…  (needs test/rig.py up and sh web/build.sh)"""
import json, os, pathlib, re, subprocess, sys, time
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
from person import *


def box(p):
    """What's written, and what the page's keyboard has: its text, its selection, and whether it has the keys."""
    f = p.now.field
    a, v, s, e = json.loads(p.js("(a => JSON.stringify([a.className, a.value ?? '', a.selectionStart ?? 0, a.selectionEnd ?? 0]))(document.activeElement)"))
    return f.value if f else None, v, s, e, a == "typing"


def is_(p, want, what, s=2.0):
    end = time.time() + s
    while box(p) != want:
        if time.time() > end:
            raise Wrong(f"{what}: {box(p)!r} and not {want!r}")
        time.sleep(0.02)


def begin(p, chat="Repaint the hands"):
    time.sleep(0.8)
    p.go(chat)
    p.settle(s=6)
    p.press(at(p))
    # (a draft left by another run comes from the host a moment after the chat opens)
    end = time.time() + 6
    while True:
        p.key("cmd+a"); p.key("backspace"); time.sleep(0.8)
        if box(p) == ("", "", 0, 0, True): return
        if time.time() > end: is_(p, ("", "", 0, 0, True), "an empty box with the keys")


def at(p):
    c = max((c for c in p.now.controls if c.role == "field"), key=lambda c: c.rect.y)
    return c.rect.x + 40, c.rect.y + c.rect.h / 2


def composing(p):
    begin(p)
    p.type("one "); p.call("compose", text="ni"); is_(p, ("one ni", "one ni", 6, 6, True), "composed")
    p.call("compose", text="你好"); is_(p, ("one 你好", "one 你好", 6, 6, True), "its candidate")
    p.shot("boxes-compose.png")
    p.call("insert", text="你好"); is_(p, ("one 你好", "one 你好", 6, 6, True), "taken")
    p.call("compose", text="xu"); p.call("compose", text=""); is_(p, ("one 你好", "one 你好", 6, 6, True), "given up")
    p.key("cmd+z"); is_(p, ("", "", 0, 0, True), "one undo takes back what was typed on end")
    p.type("one ")
    # A phone's correction: the word before is taken up again and changed.
    p.type("teh"); p.call("compose", text="the", instead=[4, 7]); p.call("insert", text="the"); is_(p, ("one the", "one the", 7, 7, True), "corrected in its place")
    p.type(" 👩‍👩‍👧"); p.key("backspace"); is_(p, ("one the ", "one the ", 8, 8, True), "an emoji is one")


def amended(p):
    """What the Android app tells the box of its keyboard (kit/edit/ime.blood's Typing), said here by hand: a word composed is one step."""
    begin(p)
    M = "\U0010FFFD"
    has = lambda v, what: is_(p, (v, v, len(v), len(v), True), what)
    give = lambda *all: [p.call("insert", text=t) for t in all]
    p.type("a n"); give(f"{M}_2,3{M}", "i", f"{M}_2,4{M}"); has("a ni", "composed")
    time.sleep(0.3); p.shot("boxes-underlined.png")
    give(f"{M}2,4{M}你", f"{M}_0,0{M}"); has("a 你", "its candidate")
    p.type("x"); p.key("cmd+z"); has("", "one undo takes back the typing and the candidate with it")
    p.key("cmd+shift+z"); has("a 你x", "put back")
    give(f"{M}2,6{M}we"); has("a we", "another word for one that's done")
    p.key("cmd+z"); has("a 你x", "is alone")
    give(f"{M}5,6{M}", f"{M}2,5{M}"); has("a ", "rubbed out")
    p.key("cmd+z"); has("a 你x", "goes together")


def lines(p):
    begin(p)
    p.type("- a"); p.key("enter"); p.type("b")
    is_(p, ("• a\n• b", "\n• b", 4, 4, True), "a list goes on, and the box has the caret's line")
    p.key("home"); p.key("backspace"); is_(p, ("• a• b", "• a• b", 3, 3, True), "back into the line before")
    p.key("shift+left"); p.key("cmd+x"); is_(p, ("• • b", "• • b", 2, 2, True), "cut")
    p.key("end"); p.key("cmd+v"); is_(p, ("• • ba", "• • ba", 6, 6, True), "and pasted")
    p.key("cmd+a"); p.key("cmd+c"); p.key("right"); p.key("enter"); p.key("enter"); p.key("cmd+v")
    p.js("0"); time.sleep(0.2)
    if not (box(p)[0] or "").endswith("ba"):
        raise Wrong(f"copied and pasted: {box(p)!r}")


def keys(p):
    """The keys stay in the box while a reply streams, and go to the search field and back."""
    begin(p)
    p.type("SLOW 20"); p.key("cmd+enter"); is_(p, ("", "", 0, 0, True), "sent")
    for i in range(12):
        p.type(f"w{i} "); time.sleep(0.1)
    want = "".join(f"w{i} " for i in range(12))
    is_(p, (want, want, len(want), len(want), True), "typed while it streams")
    p.press("Search sessions"); p.type("lamp"); time.sleep(0.2)
    if p.value("Search sessions") != "lamp":
        raise Wrong(f"the search has {p.value('Search sessions')!r}")
    p.key("cmd+a"); p.key("backspace")
    p.press(at(p)); p.type("!")
    end = time.time() + 2
    while "!" not in (box(p)[0] or ""):
        if time.time() > end: raise Wrong(f"back in the box: {box(p)!r}")
        time.sleep(0.02)


def finger(p):
    """A tap, a long press on a word, its two handles, and a drag that scrolls."""
    begin(p)
    p.type("alpha beta gamma"); time.sleep(0.2)
    x, y = at(p)
    x0 = x - 40 + 10
    touch = lambda kind, x=0, y=0: p.call("finger", type=kind, x=x, y=y)
    def tap(x, y): touch("touchStart", x, y); touch("touchEnd")
    tap(x0 + 2, y); is_(p, ("alpha beta gamma", "alpha beta gamma", 0, 0, True), "a tap puts the caret")
    time.sleep(0.6)
    touch("touchStart", x0 + 50, y); time.sleep(0.7); touch("touchEnd")
    is_(p, ("alpha beta gamma", "alpha beta gamma", 6, 10, True), "a long press takes the word")
    p.shot("boxes-finger.png")
    g = json.loads(p.js("JSON.stringify([...document.querySelectorAll('.grip')].map(d => { const r = d.getBoundingClientRect(); return [d.hidden, r.x + 22, r.y + 16] }))"))
    if g[0][0] or g[1][0]:
        raise Wrong(f"no handles: {g}")
    time.sleep(0.6)
    touch("touchStart", g[1][1] + 6, g[1][2]); touch("touchMove", g[1][1] + 30, g[1][2]); touch("touchMove", g[1][1] + 120, g[1][2]); touch("touchEnd")
    is_(p, ("alpha beta gamma", "alpha beta gamma", 6, 16, True), "the last handle")
    time.sleep(0.6)
    touch("touchStart", g[0][1] - 6, g[0][2]); touch("touchMove", g[0][1] - 30, g[0][2]); touch("touchMove", 5, g[0][2]); touch("touchEnd")
    b = box(p)
    if sorted(b[2:4]) != [0, 16]:
        raise Wrong(f"the first handle: {b}")


def speed(_):
    """A key in 200 KB of text is worked through to its frame in under 8 ms: the window's own thread's time, in the program as it ships."""
    here = pathlib.Path(__file__).resolve().parent.parent
    app = here / ".tmp/boxes"
    said = subprocess.run([str(here / "sandboxed-blood"), "build", "gallery-edit", "--release", "-o", str(app)], cwd=here, capture_output=True, text=True, timeout=400)
    if said.returncode:
        raise Wrong(said.stdout[-600:] + said.stderr[-600:])
    keys = ["press 100,60", "key cmd+down", "type a", "type bcdefgh", "key enter", "key back", "key up", "wheel 4000", "press 100,60", "type x", "key back"]
    best = {}
    for _ in range(3):
        out = subprocess.run([str(app), "--headless-render", str(here / ".tmp/shots/speed.png"), "--frames", "100000"], env={**os.environ, "EDIT_SCENE": "long", "EDIT_DRIVE": "\n".join(keys)},
                             capture_output=True, text=True, timeout=60)
        for i, us in enumerate(re.findall(r": worked (\d+) us", out.stdout + out.stderr)):
            best[i] = min(best.get(i, 1 << 30), int(us))
    if len(best) != len(keys):
        raise Wrong(f"{len(best)} of {len(keys)} keys were done")
    slow = {keys[i]: us for i, us in best.items() if us >= 8000}
    if slow:
        raise Wrong(f"slower than 8 ms, in us: {slow}")
    print(f"       the slowest of {len(keys)}: {max(best.values()) / 1000:.1f} ms")


PARTS = {"amended": amended, "composing": composing, "lines": lines, "keys": keys, "finger": finger, "speed": speed}


def main(argv):
    bad = 0
    for name in argv or PARTS:
        try:
            if name == "speed":
                speed(None)
                print("ok     speed")
                continue
            with Web(touch=name == "finger") as p:
                PARTS[name](p)
                wrong = [x for x in p.call("said") if "can't do this" not in x]
            print("ok    ", name, *wrong)
        except Exception as e:
            bad += 1
            print("FAILED", name, str(e)[:900])
    return bool(bad)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
