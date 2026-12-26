"""Baude on a phone, as far as every app shares it: 390 by 844, under a finger in the page, under the pointer in the Mac app at that width. What only the Android app has is in test/phone.py."""
import base64, contextlib, json, math, re, socket, time
from checks import *
from checks.memory import foot

PHONE = (390, 844)
NEW = "New session"


def said(c):
    """What a control's called, in words or by its tip."""
    return tidy(c.name or str(c.value or "")).strip()


def at_home(f):
    """The first page, by the app's name in its bar."""
    return bool(f.find("=Baude", inside=Rect(0, 0, 390, 54)))


class Finger:
    """A finger on the page: taps, holds and strokes, and the ways about that a phone has."""

    def __init__(self, p):
        self.p = p

    def tap(self, at, s=None, **how):
        p = self.p
        hit = p.see(at, s, **how) if isinstance(at, str) else at
        x, y = p._spot(hit)
        self.touch("touchStart", x, y)
        self.touch("touchEnd")
        p.mouse = (x, y)
        return hit

    def touch(self, kind, x=0, y=0): self.p.call("finger", type=kind, x=x, y=y)

    def hold(self, at, s=0.75, up=True, **how):
        p = self.p
        hit = p.see(at, **how) if isinstance(at, str) else at
        x, y = p._spot(hit)
        self.touch("touchStart", x, y)
        time.sleep(s)
        if up:
            self.touch("touchEnd")
        return hit

    def stroke(self, x, y, dx=0, dy=0, ms=250): self.p.call("swipe", x=x, y=y, dx=dx, dy=dy, ms=ms)

    @property
    def home(self): return at_home(self.p.now)

    def back(self):
        """The phone's own Back."""
        self.p.js("history.back()")

    def list(self):
        """The first page."""
        for _ in range(4):
            if self.home:
                break
            self.back()
            self.p.rest(0.7)
        self.p.until(at_home, "the list", 6)
        self.p.settle(0.3, 6)

    def open(self, title):
        """A chat, from the list."""
        self.list()
        for left in (1, 0):
            self.p.row(title)
            self.p.settle(0.3, 6)
            self.tap(self.p.row(title))
            try:
                self.p.until(lambda f: not at_home(f), "the chat " + title, 5)
                break
            except Wrong:
                if not left:
                    raise
        self.p.settle(0.4, 10)

    def menu(self, *names):
        """☰, and then those."""
        self.tap(self.p.any("=Menu", "open-menu"))
        self.p.rest(0.4)
        for n in names:
            self.tap(self.p.see(n))
            self.p.rest(0.4)

    def buttons(self, f=None):
        f = f or self.p.now
        return [c for c in f.controls if c.role in ("button", "switch", "field", "item") and c.seen.w > 1 and c.seen.h > 1]


HAND, HAND_LIGHT = Way(False, PHONE, True), Way(True, PHONE, True)
FOOT = 100          # (the box and what's under it)


def finger(*ids, light=True, **how):
    """A check under a finger, in the page; its light look too when every look is asked for (`--looks`)."""
    return check(*ids, ways=(HAND, HAND_LIGHT) if light else (HAND,), web="only", **how)


def paste_picture(p):
    """A picture of some size, given to the box that has the keys as a phone's keyboard gives one."""
    from .composer import picture
    data = base64.b64encode(picture("phone.png", 640, 480).read_bytes()).decode()
    p.js("""(() => { const t = new DataTransfer(); t.items.add(new File([Uint8Array.from(atob('%s'), c => c.charCodeAt(0))], 'phone.png', { type: 'image/png' }))
      document.activeElement.dispatchEvent(new ClipboardEvent('paste', { clipboardData: t, bubbles: true, cancelable: true })) })()""" % data)


def paste_pdf(p):
    """A PDF of one empty page, given to that box the same way."""
    p.js("""(() => { const t = new DataTransfer(); t.items.add(new File(['%%PDF-1.4\\n1 0 obj<</Type/Catalog/Pages 2 0 R>>endobj 2 0 obj<</Type/Pages/Kids[3 0 R]/Count 1>>endobj 3 0 obj<</Type/Page/Parent 2 0 R/MediaBox[0 0 99 99]>>endobj\\ntrailer<</Root 1 0 R>>'], 'phone.pdf', { type: 'application/pdf' }))
      document.activeElement.dispatchEvent(new ClipboardEvent('paste', { clipboardData: t, bubbles: true, cancelable: true })) })()""".replace("%%", "%"))


def at_line(p, y): return [l for l in p.now.lines if abs(l.rect.cy - y) < 6]


@finger("2-94")
def tool_two_rows(p):
    "A tool's card has its name with its buttons at the right end, and under them what it's about, whole; each button takes a tap"
    h = Finger(p)
    h.open("One of every tool")
    name = p.see("=Read", 6, kind="text", last=True)
    out = p.now.find("Output", inside=Rect(0, name.rect.y - 4, 390, name.rect.h + 8))
    expect(out and out.rect.right > 390 - 16 - 16 - 14, f"its button isn't at the right end: {out}")
    said = [l for l in p.now.lines if name.rect.bottom <= l.rect.cy < name.rect.bottom + 60 and "/" in l.text]
    expect(said and abs(said[0].rect.x - name.rect.x) < 2, f"what it reads isn't under its name: {[l.text for l in p.now.lines][-14:]}")
    whole = "".join(l.text for l in said)
    expect("…" not in whole and whole.rstrip().endswith(".py"), f"it's cut: {whole}")
    expect(all(l.rect.right <= 390 for l in said), "it runs off the screen")
    said_y = said[-1].rect.bottom
    h.tap(out)
    p.until(lambda f: len([l for l in f.lines if l.rect.y > said[-1].rect.y]) and f.find("oil", inside=Rect(0, said_y, 390, 784 - said_y)), "what it gave", 4)


@finger("P390-1")
def message_tapped(p):
    "A tap on your message shows its buttons, centred on its last line; another hides them, scrolling does, and a long press shows them"
    h = Finger(p)
    h.open("Agents at work")
    line = p.see("boats the time should the the.", 6, kind="text", last=True)
    mine = lambda f: [c for c in f.controls if said(c).startswith("Revert") and c.seen.h > 0]
    expect(not mine(p.now), "they show before a tap")
    h.tap(line)
    p.until(mine, "Revert, after a tap", 3)
    p.settle(0.2, 3)
    b = mine(p.now)[0]
    expect(len(mine(p.now)) == 1, "another message's show too")
    expect(abs(b.rect.cy - line.rect.cy) < 2, f"not on its last line: {b.rect.cy}, the line's {line.rect.cy}")
    h.tap(line)
    p.until(lambda f: not mine(f), "Revert gone, after another", 3)
    h.hold(line)
    p.see("=Copy", 3)
    h.back()                                     # (its menu: what shows beside the message stays)
    p.until(lambda f: not f.find("=Copy") and mine(f), "Revert, by a long press", 3)
    h.open("One of every tool")
    h.tap(p.see("One of everything else.", 6, kind="text"))
    p.until(mine, "Revert in another chat", 3)
    h.stroke(195, 300, 0, 160)
    p.until(lambda f: not mine(f), "Revert gone, by scrolling", 3)


SETTINGS = ("General", "Operator", "Access", "Usage", "Subscriptions", "Dependencies", "Telemetry")


def pages_bar(f): return [c for c in f.controls if c.rect.y > 780 and c.rect.h > 40]


def set_on(f):
    """The page of Settings that's shown: the one the bar has lit."""
    hit = [c for c in pages_bar(f) if c.selected]
    return said(hit[0]) if len(hit) == 1 else ""


def pick_menu(p, h, name):
    """An item of ☰, scrolled to as it takes."""
    h.menu()
    for _ in range(8):
        hit = p.now.find("=" + name, kind="control") or p.now.find("=" + name)
        if hit and hit.seen.h >= hit.rect.h - 1:
            break
        h.stroke(280, 400, 0, -170, 300)
        p.settle(0.7, 6)
    else:
        raise Wrong(f"no {name} in the menu: {p.now.all[:300]}")
    h.tap(hit)
    p.rest(0.4)


@finger("3-120", "P448-1", s=70)
def settings_swiped(p):
    "Settings fills a phone's screen; a finger sideways takes its page along to the next and back, stops at the ends, and the bar at its foot follows; a tap there slides to it"
    h = Finger(p)
    pick_menu(p, h, "Settings")
    p.until(set_on, "the bar at its foot", 6)
    h.tap(next(c for c in pages_bar(p.now) if said(c) == "General"))
    p.until(lambda f: set_on(f) == "General", "General", 4)
    p.settle(0.5, 6)
    full = p.see("Full-width text", 4, kind="text")
    expect(p.now.find("Settings", inside=Rect(0, 0, 390, 50)), "no name at its head")
    # It goes with the finger, and back when it's let go of early.
    was = full.rect.x
    h.touch("touchStart", 300, 420)
    for x in range(290, 200, -10):
        h.touch("touchMove", x, 420)
        p.rest(0.02)
    p.until(lambda f: (t := f.find("Full-width text", kind="text")) and -110 < t.rect.x - was < -60, "the page under the finger", 3)
    p.shot("settings-swiped.png")
    p.rest(0.2)
    h.touch("touchEnd")
    p.until(lambda f: (t := f.find("Full-width text", kind="text")) and abs(t.rect.x - was) < 1, "the page back in its place", 3)
    expect(set_on(p.now) == "General", "it turned")
    # A flick turns it, one page at a time, and back.
    for on, to in ((-1, "Operator"), (-1, "Access"), (1, "Operator"), (1, "General")):
        h.stroke(195 - on * 90, 420, on * 180, 0, 160)
        p.until(lambda f: set_on(f) == to, f"{to}, by a flick", 4)
        p.settle(0.4, 6)
    h.stroke(100, 420, 180, 0, 160)
    p.settle(0.5, 6)
    expect(set_on(p.now) == "General" and abs(p.now.find("Full-width text", kind="text").rect.x - was) < 1, "it went past the first")
    # The bar moves only as far as it takes.
    x = pages_bar(p.now)[0].rect.x
    h.tap(next(c for c in pages_bar(p.now) if said(c) == "Usage"))
    p.until(lambda f: set_on(f) == "Usage", "Usage, by a tap", 4)
    p.settle(0.4, 6)
    expect(abs(pages_bar(p.now)[0].rect.x - x) < 1, "the bar slid for a page that was in sight")
    h.stroke(300, 820, -200, 0, 200)
    p.settle(0.5, 6)
    h.tap(p.see("Telemetry", 4, inside=Rect(0, 780, 390, 64)))
    p.until(lambda f: set_on(f) == "Telemetry", "Telemetry", 4)
    p.settle(0.5, 6)
    lit = next(c for c in pages_bar(p.now) if c.selected)
    expect(lit.rect.right <= 391 and lit.rect.x >= 0, f"its place in the bar is cut: {lit.rect}")
    h.back()
    p.until(lambda f: at_home(f) and not set_on(f), "the list, by Back", 4)


@finger("7-98")
def one_line_code(p):
    "One line of code stops short of its copy corner, at both ends of its scrolling and wrapped"
    h = Finger(p)
    h.open("The lamp in every language")
    line = p.see("lamp lamp lamp", 6, kind="text")
    row = Rect(0, line.rect.y - 4, 390, line.rect.h + 8)
    clear = lambda f: (c := next((t for t in f.texts if t.icon == "edit-copy" and t.rect.meets(row)), None)) and all(t.seen.right <= c.rect.x for t in f.texts if not t.icon and t.rect.meets(row) and "lamp" in t.text)
    expect(clear(p.now), "it runs under its corner")
    mine = p.now.find("print('mine')", kind="text")
    if mine:
        tag = [t for t in p.now.texts if t.text == "python" and abs(t.rect.cy - mine.rect.cy) < 14]
        expect(tag and mine.rect.right <= tag[0].rect.x, f"a short one in a message runs under its language: {mine.rect}, {tag and tag[0].rect}")
    far = lambda: max((t.rect.right for t in p.now.texts if "lamp" in t.text and t.rect.meets(row)), default=0)
    for _ in range(24):
        was = far()
        h.stroke(330, line.rect.cy, -300, 0, 70)
        p.settle(0.3, 4)
        if abs(far() - was) < 1:
            break
    ends = [t for t in p.now.texts if "lamp" in t.text and t.rect.meets(row)]
    expect(ends and ends[0].rect.x < 0, "it didn't scroll")
    expect(clear(p.now) and max(t.rect.right for t in ends) <= 390 - 40, f"its end is under its corner: {max(t.rect.right for t in ends)}")


@finger("6-331", "2-95", "P342-1")
def home_close_set(p):
    "Home's icons share one left edge and its words another, its rows are as close-set as the desktop's, and a Bot's line starts under its picture"
    h = Finger(p)
    rows = [p.see("=" + n, 6, kind="text") for n in (NEW, "Open folder", "Inbox", "Meta", "Shared")]
    xs = {round(r.rect.x) for r in rows}
    expect(len(xs) == 1, f"their words aren't on one line: {xs}")
    icons_x = {round(min(t.rect.x for t in p.now.texts if t.icon and abs(t.rect.cy - r.rect.cy) < 6)) for r in rows}
    expect(max(icons_x) - min(icons_x) <= 2, f"nor their icons: {icons_x}")
    # (the desktop's are 28 and one between; a phone's a fifth more)
    apart = [b.rect.cy - a.rect.cy for a, b in zip(rows, rows[1:])]
    expect(all(30 <= d <= 42 for d in apart), f"rows {apart} apart")
    a, b = p.see("Water the seedlings", kind="text"), p.now.find("Ask about the frost", kind="text")
    expect(b and 30 <= b.rect.cy - a.rect.cy <= 38, f"chats {b and b.rect.cy - a.rect.cy} apart")


@finger("7-96", "6-330", "P390-1", s=70)
def places_kept(p):
    "Leaving a chat brings the list back at the row it was at, and the chat opens again where it was left"
    h = Finger(p)
    title = "Fix the slow clock"
    p.row(title)
    p.settle(0.5, 6)
    at = lambda f: next((l.rect.y for l in f.lines if l.text == title and l.rect.y > 300), None)
    where = at(p.now)                            # (its group goes first as it's opened, and the row keeps its place)
    expect(where and p.now.scrolled(p.side) > 200, "the list isn't down where it can be told")
    h.tap(p.now.find("=" + title, kind="text"))
    p.until(lambda f: not at_home(f), "the chat", 5)
    p.settle(0.4, 8)
    for _ in range(2):
        h.stroke(195, 300, 0, 330, 150)
        p.settle(0.4, 8)
    page = Rect(16, 90, 340, 560)
    read = [l.text for l in p.read(inside=page)][2:7]
    expect(read, "nothing to read there")
    for how in ("back", "button"):
        h.back() if how == "back" else h.tap(p.see("Back"))
        p.until(at_home, "the list", 6)
        p.settle(0.4, 6)
        expect(abs((at(p.now) or 0) - where) < 2, f"its row's at {at(p.now)}, it was at {where}")
        h.tap(p.now.find("=" + title, kind="text"))
        p.until(lambda f: all(f.has(t) for t in read[:2]), f"the chat where it was left: {read[:2]}", 6)
        p.settle(0.3, 6)


ITEMS = ("Kubernetes", "Docker", "Databases", "Terminal", "Settings", "Changelog", "Mesh", "Send Feedback", "Ongoing Feedback")


def there_and_back(p, items, times=2):
    h = Finger(p)
    for name in items:
        for _ in range(times):
            pick_menu(p, h, name)
            p.rest(0.8)
            expect(p.now.texts, f"{name} is blank")
            nothing_left(p, name)
            h.back()
            p.rest(0.5)
            expect(p.js("location.href").startswith("http"), f"Back from {name} left the app")
            p.until(lambda f: at_home(f) and f.find("=" + NEW, kind="text"), f"Home, by Back from {name}", 5)
            p.settle(0.3, 5)


@finger("6-342", s=100, light=False)
def pages_and_back(p):
    "Every view of ☰, opened from Home twice: each is there, and Back is Home again, never out of the app"
    there_and_back(p, ITEMS[:4])


@finger("6-342", "P672-1", s=100, light=False)
def pages_and_back_too(p):
    "The rest of ☰, opened from Home twice, and every page of Settings: each is there, and Back is Home again"
    there_and_back(p, ITEMS[4:])
    h = Finger(p)
    was = p.now
    pick_menu(p, h, "Settings")
    p.until(set_on, "Settings", 5)
    under = {t.text for t in was.texts}          # (Home's still there behind it)
    for name in SETTINGS[1:]:
        hit = p.now.find("=" + name, inside=Rect(0, 780, 390, 64))
        if not hit:
            h.stroke(300, 820, -200, 0, 200)
            p.settle(0.4, 5)
        h.tap(p.see("=" + name, 4, inside=Rect(0, 780, 390, 64)))
        p.until(lambda f: set_on(f) == name, name, 4)
        p.settle(0.4, 8)
        wide = [t for t in p.now.texts if t.rect.right > 391 and t.seen.w > 1 and t.rect.y < 780 and t.text not in under]
        expect(not wide, f"{name} runs off the screen: {[(t.text, t.rect) for t in wide[:3]]}")
        nothing_left(p, name)


@finger("6-332", s=70, light=False)
def one_button(p):
    "The box's corner is Send as something's typed, Stop as a turn runs with nothing typed, and no taller than its one line"
    h = Finger(p)
    h.open(p.spare())
    box = p.until(lambda f: next((c for c in f.controls if c.role == "field" and c.rect.y > 600), None), "its box", 6)
    corner = lambda f: [c for c in f.controls if c.rect.x > 300 and c.rect.y > box.rect.y - 8 and c.rect.bottom < 834 and c.rect.w < 60 and c.role == "button"]
    p.until(corner, "its corner", 4)
    h.tap(box)
    p.type("SLOW 60")
    p.until(lambda f: any("Send" in said(c) for c in corner(f)), "Send", 4)
    for c in corner(p.now):
        expect(c.rect.h <= 40, f"{said(c)} is {c.rect.h} tall")
    h.tap(next(c for c in corner(p.now) if "Send" in said(c)))
    p.until(lambda f: any(said(c).startswith("Stop") for c in corner(f)), "Stop as it runs", 6)
    expect(not any("Send" in said(c) for c in corner(p.now)), "Send beside Stop")
    p.type("more")
    p.until(lambda f: any("Send" in said(c) or "Queue" in said(c) for c in corner(f)), "Send, with words to send", 4)
    for _ in range(4):
        p.key("backspace")
    h.tap(p.until(lambda f: next((c for c in corner(f) if said(c).startswith("Stop")), None), "Stop again", 4))
    p.until(lambda f: not any(said(c).startswith("Stop") for c in corner(f)), "the turn's end", 8)


def lone(p, h):
    """An idle chat no other check uses, opened from the list; its box."""
    h.open(p.spare())
    return p.until(lambda f: next((c for c in f.controls if c.role == "field" and c.rect.y > 500), None), "its box", 6)


def send(p, h, words):
    """Written and sent, as it's done there: the box, then Send."""
    # (what's said over it that can be marked is a field too)
    h.tap(p.until(lambda f: next((c for c in f.controls if c.role == "field" and c.rect.y > 300 and c.rect.w > 200 and c.rect.h > 24), None), "the box", 4))
    p.type(words)
    h.tap(p.until(lambda f: next((c for c in f.controls if c.rect.x > 300 and re.match("Send|Queue", c.name or str(c.value))), None), "Send", 4))


def cut(p):
    """The page's way to every host gone: it goes through the server, so the rig's own links (`link`) are none of its."""
    p.rig.stop("server")


def mend(p):
    """The server's back: it answers, or a page loaded at once would find nobody."""
    p.rig.start("server")
    end = time.time() + 20 * rigs.longer()
    while time.time() < end:
        with contextlib.suppress(OSError):
            socket.create_connection(("127.0.0.1", p.rig.d["port"]), 1).close()
            return
        time.sleep(0.1)
    raise Wrong("the server didn't come back")


@finger("3-122", "6-328", "P474-1", "5-7", own=True, s=90, light=False)
def written_offline(p):
    "Three messages written with the host out of reach stay in sight, and go in order, once each, when it's back"
    h = Finger(p)
    lone(p, h)
    cut(p)
    p.rest(1)
    mine = [p.fresh(w) for w in ("first", "second", "third")]
    for w in mine:
        send(p, h, w)
        p.until(lambda f: f.has(w), w + " in sight", 4)
    w = p.watch()
    p.rest(1)
    expect(not any(p.host_has(m) for m in mine), "its host was never away")
    mend(p)
    p.until(lambda f: all(p.host_has(m) for m in mine), "the host to have all three", 25)
    p.rest(2)
    w.stop()
    for m in mine:
        w.always(m)
    expect([p.host_has(m) for m in mine] == [1, 1, 1], f"the host has them {[p.host_has(m) for m in mine]} times")
    said = json.dumps(list(p.rig.said(p.key_of_chat, "workshop")))
    expect(sorted(mine, key=said.index) == mine, "they went out of order")


@finger("6-328", own=True, s=90, light=False)
def sent_through_a_lost_way(p):
    "A message whose way goes just as it's sent, or as its answer's on the way, is there once and stays in sight"
    h = Finger(p)
    lone(p, h)
    for after in (0, 0.12, 0.4):
        words = p.fresh("lost")
        send(p, h, words)
        p.rest(after)
        cut(p)
        p.until(lambda f: f.has(words), words, 4)
        w = p.watch()
        p.rest(2)
        mend(p)
        p.until(lambda f: p.host_has(words) >= 1, f"{after} s: the host to have it", 25)
        p.rest(1.5)
        w.stop().always(words)
        expect(p.host_has(words) == 1, f"{after} s: the host has it {p.host_has(words)} times")
        p.done()


@finger("4-117", own=True, s=90, light=False)
def allowed_offline(p):
    "Allow, tapped as the way to the host is gone, or lost on the way, still allows it"
    h = Finger(p)
    lone(p, h)
    for how in ("away", "lost"):
        send(p, h, "ASK")
        b = p.until(lambda f: f.find("=Allow", kind="control"), "Allow", 10)
        p.settle(0.3, 4)
        at = p.see("=Allow", kind="control")
        if how == "away":
            cut(p)
            p.rest(0.5)
            h.tap(at)
        else:
            h.tap(at)
            cut(p)
        p.rest(2)
        mend(p)
        p.until(lambda f: f.has("Done, one file."), f"{how}: the call done", 25)
        p.until(lambda f: not f.find("=Allow", kind="control"), "the card gone", 4)
        p.done()


@finger("6-334", light=False)
def row_held(p):
    "A chat's row held brings its menu, whole on the screen; Move to Group opens its list in place, and its first row goes back"
    h = Finger(p)
    title = p.spare()
    h.list()
    p.row(title)
    p.settle(0.3, 5)
    h.hold(p.row(title))
    p.see("=Rename", 3)
    rows = [p.see(n, 2) for n in ("=Rename", "=Move to Group", "=Move to Trash")]
    expect(all(0 <= r.rect.x and r.rect.right <= 390 and r.rect.bottom <= 844 for r in rows), f"it's off the screen: {[r.rect for r in rows]}")
    expect(h.home, "the hold opened the chat")
    h.tap("=Move to Group")
    p.until(lambda f: not f.find("=Rename") and f.find("Move to Group"), "the groups, in its place", 3)
    h.tap("Move to Group")
    p.see("=Rename", 3)
    h.back()
    p.until(lambda f: not f.find("=Rename"), "the menu gone", 3)
    expect(h.home, "Back left the list with the menu")


@finger("4-116", "P863-1", s=60, light=False)
def marked_past_the_edge(p):
    "A word held and pulled to the bottom of the screen marks on, the chat going by under it"
    h = Finger(p)
    h.open("Messages taller than the window")
    for _ in range(3):
        h.stroke(195, 300, 0, 350, 150)
        p.settle(0.3, 8)
    p.rest(2.5)                             # (its glide over: a finger put down in one only stops it)
    page = Rect(16, 140, 358, 510)          # (under its name and what it runs on)
    a = p.until(lambda f: next((l for l in f.lines if page.holds(l.rect.x + 4, l.rect.cy) and len(l.text) > 24), None), "words to hold")
    was = p.now.scrolled(page)
    x, y = a.rect.x + 30, a.rect.cy
    h.touch("touchStart", x, y)
    time.sleep(0.8)
    for k in range(1, 13):
        h.touch("touchMove", x + 4 * k, y + (838 - y) * k / 12)
        time.sleep(0.03)
    p.rest(1.2)
    now = p.now.scrolled(page)
    h.touch("touchEnd")
    expect(None not in (was, now) and now > was + 60, f"it didn't go by: {was} then {now}")
    p.rest(0.4)
    p.see("Copy", 3)


@finger("5-85", "7-99", "6-343", s=100)
def agent_live(p):
    "A subagent opened on the phone shows what it was asked, thought, called and said, more of it as it works, to its last words"
    h = Finger(p)
    lone(p, h)
    send(p, h, "AGENTS 3 25 2")
    side(p, h, "Subagents")
    p.until(lambda f: f.has("Check the tests") and f.has("Reading part"), "them at work", 12)
    h.tap(p.see("Check the tests", kind="text"))
    p.until(lambda f: not f.has("Oil the wheels"), "it alone", 4)
    p.until(lambda f: f.has("Read"), "what it calls", 6)
    seen = p.now.all
    p.until(lambda f: f.all != seen, "more of it", 6)
    p.until(lambda f: f.has("nothing wrong there"), "its last words", 40)
    h.back()
    p.until(lambda f: f.has("Oil the wheels"), "the list of them", 4)


@finger("6-337", s=70, light=False)
def pictures_by_finger(p):
    "A picture opens large by a tap, a stroke brings the one beside it, two fingers make it larger, and Back is the folder again"
    from .files import folder
    folder(p, "gallery-phone", 6)
    h = Finger(p)
    h.open("Fix the slow clock")
    side(p, h, "Files")
    h.tap(p.see("Show as a gallery", 5))
    h.tap(p.see("=gallery-phone", 6, kind="text"))
    tiles = lambda f: [c.rect for c in f.controls if 60 < c.rect.w < 380 and c.rect.h > 40 and c.rect.y > 100 and c.rect.bottom < 780]
    p.until(lambda f: len(tiles(f)) > 5, "its tiles", 6)
    p.settle(0.4, 5)
    h.tap(tiles(p.now)[2])
    which = lambda f: int((re.search(r"(\d+) / 6", f.words()) or [0, 0])[1])
    name = lambda f: (re.search(r"p-\d+\.png", f.words(Rect(0, 0, 390, 56))) or [""])[0]
    n = p.until(which, "it large, and which of six", 5)
    p.rest(0.6)
    h.stroke(320, 420, -240, 0, 200)
    p.until(lambda f: which(f) == n + 1, "the next, by a stroke", 3)
    p.rest(0.5)
    h.stroke(70, 420, 240, 0, 200)
    p.until(lambda f: which(f) == n, "the one before, by a stroke back", 3)
    p.rest(0.5)
    before = p.shot("pinch-a.png").read_bytes()
    was = name(p.now)
    p.call("pinch", **{"x": 195, "y": 420, "from": 80, "to": 260})
    p.rest(0.5)
    expect(p.shot("pinch-b.png").read_bytes() != before, "two fingers did nothing")
    expect(name(p.now) == was, "two fingers went to another picture")
    h.back()
    p.until(lambda f: not name(f) and len(tiles(f)) > 5, "the folder again", 4)


@finger("3-121", own=True, s=70, light=False)
def back_after_sleep(p):
    "The way to the host gone for ten seconds: the chat's words stay, only a quiet word says so, and it's live again within a few seconds"
    h = Finger(p)
    lone(p, h)
    page = Rect(0, 60, 390, 690)
    words = next(l.text for l in reversed(p.now.lines) if page.holds(l.rect.cx, l.rect.cy) and len(l.text) > 16)
    w = p.watch()
    cut(p)
    p.rest(10)
    mend(p)
    p.js("dispatchEvent(new Event('online')); 0")      # (as the browser says it when a phone has its network again)
    late = p.fresh("awake")
    p.rest(1)
    send(p, h, late)
    p.until(lambda f: p.host_has(late) == 1, "it live again", 8)
    p.until(lambda f: f.has("The short answer is"), "its answer", 12)
    w.stop().always(words, after=words) if p.now.has(words) else w.stop()
    w.never("can't be reached").never("Try again")


@finger("6-326", s=70, light=False)
def opens_at_its_end(p):
    "A chat opened from the list is at its newest message as soon as it's there, and doesn't move after"
    h = Finger(p)
    for title in ("Messages taller than the window", "One of every tool", "Fix the slow clock"):
        h.list()
        p.row(title)
        p.settle(0.3, 5)
        hit = p.row(title)
        w = p.watch()
        h.tap(hit)
        p.until(lambda f: not at_home(f) and len(f.lines) > 6, title, 5)
        p.rest(1.5)
        w.stop()
        body = Rect(0, 60, 390, 700)
        last = max((l for l in p.now.lines if body.holds(l.rect.cx, l.rect.cy)), key=lambda l: l.rect.bottom)
        expect(last.rect.bottom > 560 or p.now.scrolled(body) in (None, 0), f"{title} isn't at its end: {last}")
        at = p.now.scrolled(body)
        h.stroke(195, 400, 0, -200, 150)
        p.settle(0.3, 4)
        expect(at is None or abs((p.now.scrolled(body) or 0) - at) < 3, f"{title}: there was more under it")


@finger("6-329", s=60, light=False)
def picture_sent(p):
    "A picture put in the box is shown there, goes with its words, and stands in the message"
    h = Finger(p)
    box = lone(p, h)
    words = p.fresh("this one")
    h.tap(box)
    p.type(words)
    paste_picture(p)
    p.see("Remove", 6)
    p.rest(0.5)
    h.tap(p.until(lambda f: next((c for c in f.controls if c.rect.x > 300 and str(c.name or c.value).startswith("Send")), None), "Send", 4))
    p.until(lambda f: p.host_has(words) == 1, "it with its host", 12)
    p.rest(1)
    at = p.see(words, 3, kind="text")
    pic = [c.rect for c in p.now.controls if c.rect.w > 40 and c.rect.h > 40 and c.rect.bottom <= at.rect.y + 4 and c.rect.y > at.rect.y - 420 and c.rect.w < 380]
    expect(pic, "no picture over the words")
    expect(all(r.x >= 0 and r.right <= 390 for r in pic), f"it runs off the screen: {pic}")


@finger("5-100", s=70, light=False)
def typed_after_mention(p):
    "Letters typed after an @ mention come as fast as before it"
    h = Finger(p)
    h.tap(lone(p, h))
    def each(words):
        took = []
        for c in words:
            t = time.monotonic()
            p.type(c)
            took.append(time.monotonic() - t)
        return sorted(took)[len(took) // 2]
    before = each("the quick brown fox ")
    p.type("@lamp")
    p.rest(0.6)
    p.type(".py ")
    p.rest(0.3)
    after = each("jumps over the lazy dog")
    quick(after < before * 1.6 + 0.015, f"a letter took {before * 1000:.0f} ms before it, {after * 1000:.0f} ms after")


@finger("6-341", s=60, light=False)
def model_list_held(p):
    "The model list is 420 tall at most, whole on the screen, scrolls under a finger, and what's in it stays put as it fills"
    h = Finger(p)
    lone(p, h)
    top = Rect(0, 0, 390, 110)
    name = lambda f: next((l for l in f.lines if top.holds(l.rect.cx, l.rect.cy) and re.search(r"Opus|Sonnet|Haiku|Fable", l.text)), None)
    if name(p.now):
        h.tap(name(p.now))
    else:
        h.menu()
        h.tap(p.until(name_in := (lambda f: next((l for l in f.lines if re.search(r"Opus|Sonnet|Haiku|Fable", l.text)), None)), "the model in the menu", 4))
    p.see("Search models", 4, role="field")
    w = p.watch()
    p.rest(1.5)
    rows = [l for l in p.now.lines if l.text.strip() in ("Haiku 4.5", "Opus 5.6", "Sonnet 5.5")]
    expect(rows, f"no models: {p.now.all[:200]}")
    w.stop().still(rows[0].text.strip(), kind="text")
    box = max((Rect(*s[:4]) for s in p.now.raw["scroll"]), key=lambda r: r.y, default=None)
    expect(box is None or box.h <= 420, f"it's {box} tall")


def side(p, h, page):
    """One of the open chat's pages, along the foot."""
    foot(p, h.tap, page.lstrip("="))
    p.rest(0.4)


def fits(p, what):
    wide = [t for t in p.now.texts if t.rect.right > 391 and t.seen.w > 1 and t.seen.right > 390.5]
    expect(not wide, f"{what} runs off the screen: {[(t.text, t.rect) for t in wide[:3]]}")
    nothing_left(p, what)


def nothing_left(p, what):
    """No words cut so short that only their dots, or a letter with them, are left."""
    cut = [t for t in p.now.texts if t.text.endswith("…") and len(t.text) < 4 and t.seen.w > 1 and t.seen.h > 4]
    expect(not cut, f"{what} has words cut to nothing: {[(t.text, t.rect) for t in cut[:4]]}")


@finger("6-334", "P368-1", "P414-1", own=True, s=80)
def git_by_finger(p):
    "Git on a phone: the log with its branches over their commits' titles, a commit's files and a file's diff by a tap each, and back again"
    import git_repo
    git_repo.make(p.rig.root)
    h = Finger(p)
    h.open("Fix the slow clock")
    side(p, h, "=Git")
    row = p.until(lambda f: f.find("The wheels, each in", kind="text"), "its commits", 12)
    fits(p, "the log")
    pill = p.now.find("slow-clock", kind="text", inside=Rect(0, row.rect.y - 200, 390, 500))
    expect(pill, "no branch in the log")
    under = p.see("Not pushed yet", kind="text")
    expect(pill.rect.bottom <= under.rect.y + 6 and under.rect.y - pill.rect.bottom < 16 and abs(under.rect.x - pill.rect.x) < 12, f"its branch isn't over its commit's title: {pill.rect}, {under.rect}")
    h.tap(row)
    p.until(lambda f: f.find("20 files", kind="text") and f.find("=hands.py", kind="text"), "its files", 6)
    fits(p, "a commit")
    h.tap("=hands.py")
    p.until(lambda f: "name.strip().title()" in f.words(), "that file's diff", 5)
    h.tap("Back to the commit")
    p.until(lambda f: f.find("=hands.py", kind="text") and "name.strip()" not in f.words(), "its files again", 4)


@finger("3-124", "4-48", "5-75", s=60)
def notes_by_finger(p):
    "A Bot's notes on a phone are formatted, and go on being as one types in them"
    h = Finger(p)
    h.open("Juniper")
    side(p, h, "=Memory")
    p.until(lambda f: f.has("I look after the lamps"), "its Home page", 6)
    p.settle(0.3, 4)
    head = p.see("Standing orders", kind="text")
    plain = p.see("I look after the lamps", kind="text")
    expect("#" not in head.text, f"its heading is told in signs: {head.text}")
    expect(head.words[0].size > plain.words[0].size or head.words[0].face != plain.words[0].face, "its heading reads as text")
    fits(p, "a note")
    h.tap(plain)
    p.key("end")
    p.type(" Oil.")
    p.until(lambda f: f.has("Oil."), "what's typed", 4)
    head = p.see("Standing orders", kind="text")
    expect("#" not in head.text, "its signs show as it's typed in")


@finger("6-335", "P838-1", s=80, light=False)
def inbox_by_finger(p):
    "The Inbox on a phone: an ask answered by its button, another in words with a picture and a PDF; an ask's own page, and Back is the Inbox"
    from .inbox import raise_, until_host
    h = Finger(p)
    one, ask1, _ = raise_(p)
    two, ask2, _ = raise_(p)
    def there():
        h.list()
        p.now
        h.tap(p.see("=Inbox"))
        p.settle(0.3, 6)
    def only(title):
        box = p.see("Search the Inbox", 5, role="field")
        h.tap(box)
        p.key("cmd+a")
        p.type(title)
        p.until(lambda f: f.find(title, kind="text"), title, 5)
        p.settle(0.3, 5)
    there()
    only(one)
    h.tap(p.see(one, kind="text", inside=Rect(0, 190, 390, 500)))
    p.until(lambda f: not f.find("Search the Inbox", role="field"), "its own page", 5)
    fits(p, "an ask")
    h.back()
    p.until(lambda f: f.find("Search the Inbox", role="field"), "the Inbox again", 5)
    h.tap(p.see("=First", 4))
    until_host(p, ask1["id"] if isinstance(ask1, dict) else ask1, lambda a: a["status"] == "answered", "the answer")
    only(two)
    h.tap(p.see("Answer this in words", role="field"))
    said = p.fresh("see this")
    p.type(said)
    paste_picture(p)
    p.see("Remove", 6)
    paste_pdf(p)
    p.see("phone.pdf", 6)
    h.tap(p.until(lambda f: next((c for c in f.controls if c.role == "button" and c.rect.x > 320 and (b := f.find(said, kind="text")) and abs(c.rect.cy - b.rect.cy) < 12), None), "its button in the box", 4))
    a = until_host(p, ask2["id"] if isinstance(ask2, dict) else ask2, lambda a: a["status"] == "answered", "the answer in words", 10)
    got = json.dumps(a)
    expect(said in got and "phone.pdf" in got and "image/png" in got, f"it has {list(a)} {got[-500:]}")


@finger("P807-2", s=60)
def end_by_finger(p):
    "A chat scrolled up on a phone has a strip back to its newest messages, which takes a tap"
    h = Finger(p)
    h.open("Messages taller than the window")
    page = Rect(16, 90, 340, 560)
    for _ in range(3):
        h.stroke(195, 300, 0, 380, 150)
        p.settle(0.3, 6)
    was = p.now.scrolled(page)
    strip = p.until(lambda f: next((l for l in f.lines if l.text.strip() == "End"), None) or f.find("=End"), "the strip", 4)
    h.tap(strip)
    p.until(lambda f: f.scrolled(page) > was + 100, "its end", 5)
    p.until(lambda f: not any(l.text.strip() == "End" for l in f.lines), "the strip gone", 3)


@finger("P419-1", s=70)
def terminal_by_finger(p):
    "A terminal on a phone: ☰ → Terminal is a shell that's typed in, its keys for a phone take a tap, and what it says fits"
    from .terminal import prompt, rows, run
    h = Finger(p)
    h.list()
    pick_menu(p, h, "Terminal")
    prompt(p)
    run(p, "export LC_ALL=C.UTF-8 PS1='$ '; clear")
    p.until(lambda f: rows(f) == ["$"], "a clear screen")
    run(p, "echo $((6*7))")
    p.until(lambda f: "42" in rows(f), "what it says", 6)
    run(p, "cat")
    p.type("abc")
    h.tap(p.see("=Ctrl", 3))
    p.type("c")
    p.until(lambda f: rows(f)[-1].endswith("$"), "the program stopped by Ctrl's key and c", 4)
    fits(p, "the terminal")


@finger("6-339", "P356-1", "P411-1", "P846-2", s=100, light=False)
def meta_by_finger(p):
    "Meta on a phone: its row on Home opens a page; what's sent shows at once with the working dots, a changed setting's card is undone by a tap, a form is a card that stays once it's made, Rotate starts afresh"
    from .meta import ask, does
    h = Finger(p)
    h.list()
    h.tap(p.see("=Meta", kind="text"))
    turn = p.see("=Rotate", 6)
    fits(p, "Meta")
    box = p.until(lambda f: next((c for c in f.controls if c.role == "field" and c.rect.y > 600), None), "its box", 4)
    h.tap(box)
    w = p.watch()
    ask(p, "SLOW 40")
    p.until(lambda f: f.find("SLOW 40", kind="text", inside=Rect(0, 50, 390, 680)), "what was said, at once", 1.5)
    p.see("The tower says", 30)
    fr = [(f.n, [t.text for t in f.texts if "•" in t.text], len(f.all)) for f in w.stop().frames]
    expect(any(d for _, d, _ in fr), f"no working dots: {fr[::6]}")
    p.until(lambda f: not p.is_working(f) and not any(t.text in ("•", "••", "•••") for t in f.texts), "its turn's end", 25)
    p.rest(1)
    does(p, "set_setting", name="group_by", value="created")
    h.tap(p.see("Undo", 4))
    h.tap(p.see("Redo", 6))
    p.see("Undo", 6)
    ask(p, 'APP open_form {"form": "new_group"}')
    p.see("New group", 20)
    p.until(lambda f: not p.is_working(f), "the turn's end", 20)
    fits(p, "a form of Meta's")
    name = p.fresh("Oil")
    field = p.until(lambda f: next((c for c in f.controls if c.role == "field" and c.rect.y < box.rect.y - 20 and c.seen.h > 10), None), "its field", 4)
    h.tap(field)
    p.type(name)
    h.tap(p.see("=Create", 4, kind="control"))
    p.see(f"Done: {name}", 6)
    p.see("New group", 2)
    h.tap(p.see("=Rotate"))
    p.gone(f"Done: {name}", 5)
    h.back()
    p.until(at_home, "Home, by Back", 4)


@finger("P366-1", s=60, light=False)
def meta_pickers_by_finger(p):
    "Meta's page on a phone has its model, provider and effort in a row under its name, and a model picked there is the one Meta's told to use"
    h = Finger(p)
    h.list()
    h.tap(p.see("=Meta", kind="text"))
    p.see("=Rotate", 6)
    button = lambda f, name: next((c for c in f.controls if c.rect.y < 150 and said(c) == name), None)
    shows = lambda f, name: (b := button(f, name)) and next((t.text for t in f.texts if b.rect.meets(t.rect) and re.search("[a-z]{3}", t.text)), None)
    old = p.until(lambda f: shows(f, "Model"), "its model, under its name", 4)
    fits(p, "Meta, with its pickers")
    expect(button(p.now, "Effort"), "no effort beside the model")
    h.tap(button(p.now, "Model"))
    other = "Sonnet" if "Sonnet" not in old else "Haiku"
    row = p.until(lambda f: next((t for t in f.texts if other in t.text and t.rect.y > 100 and t.rect.y < 740), None), f"{other} in its menu", 4)
    p.settle(0.3, 4)
    h.tap(row)
    p.until(lambda f: other in (shows(f, "Model") or ""), f"{other} under its name, not {old}", 4)

@finger("6-327", s=90, light=False)
def smooth_by_finger(p):
    "In a long chat on a phone, typed in and scrolled as a reply streams, a frame takes less than 50 ms, and a stroke's lines go one way with none left blank"
    h = Finger(p)
    h.open(p.spare())
    box = p.until(lambda f: next((c for c in f.controls if c.role == "field" and c.rect.y > 600), None), "its box", 6)
    send(p, h, "SLOW 120")
    p.until(p.is_working, "working", 8)
    h.tap(box)
    w = p.watch()
    slow = lambda: json.loads(p.js("(() => { const l = globalThis.__long ?? []; globalThis.__long = []; return JSON.stringify(l) })()"))
    p.js("globalThis.__long = []; new PerformanceObserver(l => __long.push(...l.getEntries().map(e => Math.round(e.duration)))).observe({ type: 'longtask' }); setTimeout(() => { const t = performance.now(); while (performance.now() - t < 70); }); 0")
    p.rest(0.6)
    expect(slow(), "the page doesn't tell of a long frame")
    p.type("the lamp is lit and the oil is low, the wick wants a trim before the night", 0.03)
    typed = w.stop().frames
    expect(len(typed) > 20, f"only {len(typed)} frames")
    long = slow()
    print(f"typing: {len(typed)} frames, over 50 ms: {long}")
    quick(not long, f"frames took {long} ms while typing")
    h.open("Ten thousand turns")
    p.settle(0.5, 8)
    slow()
    w = p.watch()
    for _ in range(6):
        h.stroke(195, 250, 0, 330, 130)
        p.rest(0.5)
    w.stop()
    long = slow()
    print(f"scrolling: {len(w.frames)} frames, over 50 ms: {long}")
    quick(not long, f"frames took {long} ms while scrolling")
    w.never_blank(Rect(0, 60, 390, 660))


@finger("6-338", light=False)
def round_and_centred(p):
    "On Home a profile picture is a full circle and not cut, and an icon in the bar at the top is at its button's middle"
    h = Finger(p)
    h.list()
    p.see("Juniper", 6)
    p.settle(0.6, 6)
    get = p.pixels()
    row = p.see("=Juniper", kind="text")
    ground = get(385, 500)
    far = lambda c: sum(abs(a - b) for a, b in zip(c, ground)) > 24
    y = row.rect.cy
    xs = [x / 2 for x in range(8, int(row.rect.x * 2) - 4) if far(get(x / 2, y))]
    expect(xs, "no picture by its name")
    cx, r = (xs[0] + xs[-1]) / 2, (xs[-1] - xs[0]) / 2
    ys = [v / 2 for v in range(int((y - 40) * 2), int((y + 40) * 2)) if far(get(cx, v / 2))]
    expect(abs((ys[-1] - ys[0]) / 2 - r) < 1.1, f"it isn't as tall as it's wide: {ys[-1] - ys[0]}, {xs[-1] - xs[0]}")
    for a in (45, 135, 225, 315):
        dx, dy = math.cos(math.radians(a)), math.sin(math.radians(a))
        expect(far(get(cx + dx * (r - 1.6), y + dy * (r - 1.6))) and not far(get(cx + dx * (r + 1.6), y + dy * (r + 1.6))), f"not round at {a}°")
    bar = [c for c in p.now.controls if c.role == "button" and c.rect.y < 50 and 10 < c.rect.w < 60]
    for c in bar:
        icon = next((t for t in p.now.texts if t.icon and c.rect.holds(t.rect.cx, t.rect.cy)), None)
        expect(icon and abs(icon.rect.cx - c.rect.cx) <= 1 and abs(icon.rect.cy - c.rect.cy) <= 1, f"{said(c)}'s icon is off its middle: {icon and icon.rect}, {c.rect}")


@finger("6-345", s=110, light=False)
def level_memory(p):
    "Five heavy chats, each opened and scrolled through twice on a phone, and all that once more: the second round takes no more memory than the first"
    h = Finger(p)
    names = ["Three hundred pictures", "One of every tool", "Agents at work", "Who said what", "The lamp in every language"]
    def round_():
        for n in names * 2:
            h.open(n)
            h.stroke(195, 250, 0, 380, 130)
            p.rest(0.4)
        return p.js("globalThis.bloodMemory ? bloodMemory() : 0")
    first, second = round_(), round_()
    print(f"after the first {first / 1e6:.0f} MB, after the second {second / 1e6:.0f}")
    expect(first > 0, "the page doesn't say what it takes")
    expect(second <= first * 1.03, f"it grew from {first / 1e6:.0f} to {second / 1e6:.0f} MB")


@finger("6-344", own=True, s=60)
def browser_by_finger(p):
    "A watched browser on a phone: a tap lands where it's made, a stroke scrolls it and stops as the finger lifts, and typing goes to the page"
    from .browser import asked, calls, by_claude, drawn
    h = Finger(p)
    lone(p, h)
    side(p, h, "Browser")
    field = p.until(lambda f: next((c for c in f.controls if c.role == "field" and c.rect.y < 200), None), "the address", 6)
    h.tap(field)
    p.type("http://127.0.0.1/harbour")
    p.key("enter")
    asked(p, "navigate", url="http://127.0.0.1/harbour")
    at = drawn(p, Rect(0, 0, *p.now.size))
    h.tap(Rect(at.x + 89, at.y + 383, 2, 2))
    c = asked(p, "click")
    expect(abs(c["x"] - 90) < 3 and abs(c["y"] - 384) < 3, f"the tap came to {c}")
    p.type("oil")
    p.until(lambda f: "".join(c["text"] for c in calls(p) if c["op"] == "type") == "oil", "what's typed on the page", 8)
    h.stroke(195, 560, 0, -200, 300)
    asked(p, "scroll")
    went = lambda: sum(c["dy"] for c in calls(p) if c["op"] == "scroll")
    was, end = None, time.time() + 15
    while was != went() and time.time() < end:       # (the last of them may be long on their way)
        was = went()
        p.rest(1.5)
    expect(120 <= went() <= 215, f"a stroke of 200 scrolled it {went()}")
    fits(p, "the browser")


@finger("P898-1", "P905-1", "P800-1", own=True, s=80)
def browser_at_work_by_finger(p):
    "A watched browser on a phone: a finger held on the page is the page's own right press, its tabs are one strip with no lines, and the page glows inside its edge while Claude's at it"
    from .browser import asked, by_claude, calls, page
    h = Finger(p)
    lone(p, h)
    side(p, h, "Browser")
    field = p.until(lambda f: next((c for c in f.controls if c.role == "field" and c.rect.y < 200), None), "the address", 6)
    h.tap(field)
    p.type("http://127.0.0.1/harbour")
    p.key("enter")
    asked(p, "navigate", url="http://127.0.0.1/harbour")
    all = Rect(0, 0, *p.now.size)
    asked(p, "resize", s=8)                         # (a page not yet the phone's size is drawn smaller: a press lands elsewhere in it)
    p.rest(0.5)
    at = page(p, all)
    h.hold(Rect(at.cx - 1, at.cy - 1, 2, 2))
    c = asked(p, "click", button="right")
    expect(abs(c["x"] - (at.cx - at.x)) < 6, f"the held finger came to {c}")
    p.rest(1)
    presses = [(c["button"], c["press"], c["x"], c["y"]) for c in calls(p) if c["op"] == "click"]
    expect(len(presses) == 1, f"one held finger is {presses}")
    # the strip: nothing drawn between two tabs
    by_claude(p, op="new_tab", url="http://127.0.0.1/lamps")
    strip = p.until(lambda f: f.find("Lamp", kind="text", inside=Rect(all.w / 2, 60, all.w / 2, at.y)), "a second tab", 8).rect
    end = time.time() + 12 * rigs.longer()
    while True:                                     # (the one Claude was at is lit all round for a while)
        get = p.pixels()
        seen = {get(all.w / 2, y) for y in range(int(strip.y) - 4, int(strip.bottom) + 4)}
        if max(max(q[i] for q in seen) - min(q[i] for q in seen) for i in range(3)) < 8:
            break
        expect(time.time() < end, f"something's drawn between the tabs: {seen}")
        p.rest(0.5)
    # the glow
    end = time.time() + 12 * rigs.longer()
    while True:
        at = page(p, all)
        by_claude(p, op="click", x=100, y=200)
        p.rest(0.25)
        get = p.pixels()
        lit = [get(*q)[2] - get(*q)[0] > 20 for q in ((at.x + 2, at.cy), (at.right - 3, at.cy))]
        if lit == [True, True]:
            break
        expect(time.time() < end, f"no glow on the page's sides at {at}: {lit}")
    p.shot("phone-browser-glow.png")


@finger("P789-1", own=True, s=80)
def many_tabs_by_finger(p):
    "Seven tabs in a phone's browser keep a width a finger can hit and a name can be read in: their row goes sideways under it, and to the one that comes to the front"
    from .browser import asked, by_claude
    h = Finger(p)
    lone(p, h)
    side(p, h, "Browser")
    field = p.until(lambda f: next((c for c in f.controls if c.role == "field" and c.rect.y < 200), None), "the address", 6)
    h.tap(field)
    p.type("http://127.0.0.1/harbour")
    p.key("enter")
    asked(p, "navigate", url="http://127.0.0.1/harbour")
    for n in range(6):
        by_claude(p, op="new_tab", url=f"http://127.0.0.1/lamps?{n}")
    tabs = lambda f: sorted((c for c in f.controls if c.role != "field" and 50 < c.rect.y < 260 and 24 < c.rect.h < 40 and re.search("[Ll]amp|[Hh]arbour", said(c))), key=lambda c: c.rect.x)
    got = p.until(lambda f: (t := tabs(f)) and len(t) >= 3 and t, "the tabs", 8)
    p.settle(0.3, 5)
    got = tabs(p.now)
    expect(all(c.rect.w >= 110 for c in got), f"tabs {[round(c.rect.w) for c in got]} wide")
    y = got[0].rect.cy
    at = [round(c.rect.x) for c in got]
    for _ in range(4):                              # (to its other end, whichever it is at)
        h.stroke(100, y, 230, 0, 200)
        p.rest(0.4)
    first = p.until(lambda f: next((c for c in tabs(f) if "arbour" in said(c) and c.rect.x >= 0), None), f"the first tab, by a finger along the row; they were at {at}", 4)
    h.tap(first)
    p.until(lambda f: any("arbour" in said(c) and c.selected for c in tabs(f)), "the first tab in front", 6)
    p.shot("phone-tabs.png")


@finger("3-123", s=60, light=False)
def field_over_keys(p):
    "A field low in a form on a phone comes up over the keyboard as it rises, whole, and goes on being typed in; a dialog's field and the message box do too"
    from .meta import ask
    h = Finger(p)
    h.list()
    h.tap(p.see("=Meta", kind="text"))
    box = p.until(lambda f: next((c for c in f.controls if c.role == "field" and c.rect.y > 600), None), "Meta's box", 6)
    h.tap(box)
    ask(p, 'APP open_form {"form": "add_host"}')
    p.until(lambda f: f.find("=Add", kind="control") or f.find("=Cancel", kind="control"), "the form", 20)
    p.until(lambda f: not p.is_working(f), "the turn's end", 20)
    p.rest(1)
    fields = lambda f: sorted((c for c in f.controls if c.role == "field" and c.rect.h > 24 and c.seen.h > 10 and "Ask Meta" not in said(c)), key=lambda c: c.rect.y)
    low = p.until(fields, "its fields", 5)[-1]
    h.tap(low)
    p.until(lambda f: f.field and abs(f.field.rect.y - low.rect.y) < 40, "the keys in it", 4)
    p.resize(390, 440)
    whole = lambda f: f.field and f.field.rect.y > 46 and f.field.rect.bottom < 440 and f.field.seen.h >= f.field.rect.h - 1
    p.until(whole, "the field over the keyboard, whole", 4)
    p.type("lamp")
    p.until(lambda f: whole(f) and "lamp" in f.field.value, "what's typed in it", 4)
    p.shot("field-over-keys.png")
    p.resize(390, 844)
    p.rest(0.6)
    title = p.spare()
    h.list()
    h.hold(p.row(title))
    h.tap(p.see("=Rename", 4))
    p.until(lambda f: f.field, "the name's field", 4)
    p.resize(390, 440)
    p.until(whole, "a dialog's field over the keyboard", 4)
    p.resize(390, 844)
    h.back()
    p.rest(0.6)
    lone(p, h)
    h.tap(p.until(lambda f: next((c for c in f.controls if c.role == "field" and c.rect.y > 600 and c.rect.h > 24), None), "its box", 6))
    p.resize(390, 440)
    p.until(whole, "the message box over the keyboard", 4)


@finger("P812-1", "P346-1", "P673-1", s=60, light=False)
def health_and_mesh(p):
    "Home's light tells what's wrong with its hosts and what was said lately, and Mesh's hosts each have their buttons, all within a phone's screen"
    h = Finger(p)
    h.list()
    h.tap(Rect(24, 26, 2, 2))
    p.see("Subscription Harbour is exhausted", 5)
    p.see("Recent", 3, kind="text")
    fits(p, "the light's list")
    h.back()
    p.gone("=Recent", 4)
    pick_menu(p, h, "Mesh")
    p.see("Restart", 8)
    p.settle(0.5, 6)
    fits(p, "Mesh")
    names = [t for t in p.now.texts if t.text in ("Workshop", "Attic") and t.rect.y > 100 and t.rect.x < 120 and t.seen.w > 1]
    bars = [t for t in p.now.texts if "ersion" in t.text or "connect" in t.text.lower()]
    expect(names and bars and all(t.rect.x >= names[0].rect.x for t in bars), f"a host's line starts left of its name: {names}, {bars}")


@finger("P346-1", own=True, s=90, light=False)
def mesh_host_away(p):
    "Mesh on a phone with a host out of reach: it's still listed, greyed, with no Restart, and gets it back when it's there again"
    h = Finger(p)
    h.list()
    p.rig.stop("dial-attic")                      # (it would bring the host up again)
    p.rig.stop("attic")
    pick_menu(p, h, "Mesh")
    row = lambda f, name: next((t for t in f.texts if t.text.startswith(name) and t.rect.y > 100 and t.rect.x < 120 and t.seen.w > 1), None)
    beside = lambda f, r: [c for c in f.controls if r and abs(c.rect.cy - r.rect.cy) < 26 and "Restart" in said(c)]
    p.until(lambda f: row(f, "Workshop") and beside(f, row(f, "Workshop")), "the host that's here, with its button", 12)
    p.until(lambda f: row(f, "Attic") and not beside(f, row(f, "Attic")), "the one that's away, with none", 40)
    p.rest(3)
    r = row(p.now, "Attic")
    expect(r and not beside(p.now, r), f"it has its button again while it's away: {[(round(x.rect.y), x.text) for x in p.now.texts if x.rect.y > 100 and x.seen.h > 1][:14]}")
    fits(p, "Mesh with a host away")
    expect(p.now.find("=Daemon", kind="text"), "what runs there is cut away beside its version")
    p.shot("mesh-host-away.png")
    p.rig.start("attic")
    p.rig.start("dial-attic")
    p.until(lambda f: row(f, "Attic") and beside(f, row(f, "Attic")), "its button, back", 40)


@finger("2-96", s=60, light=False)
def kube_headings(p):
    "Kubernetes' pages: a category's heading is set apart, in a row taller than those under it, and a tap anywhere on it folds it"
    h = Finger(p)
    h.list()
    pick_menu(p, h, "Kubernetes")
    p.settle(0.6, 8)
    h.tap(p.until(lambda f: next((w for w in f.texts if w.text in ("Pods", "Home") and 50 < w.rect.y < 110), None), "the page's name", 8).rect)
    head = p.see("=Workloads", 8, kind="text")
    kind = p.see("=Deployments", 5, kind="text")
    expect(head.words[0].size > kind.words[0].size or head.words[0].face != kind.words[0].face or head.words[0].ink != kind.words[0].ink, f"the heading reads as a row: {head.words[0]} {kind.words[0]}")
    names = [l for l in p.now.lines if l.rect.x == kind.rect.x and l.rect.y > head.rect.y]
    gaps = sorted(round(b.rect.cy - a.rect.cy, 1) for a, b in zip(names, names[1:]))
    expect(gaps and 23 <= gaps[0] <= 40, f"its rows are {gaps[:4]} apart")
    h.tap((330, head.rect.cy))
    p.until(lambda f: not f.find("=Deployments", kind="text"), "it folded, by its far end", 3)
    h.tap(p.see("=Workloads", kind="text"))
    p.until(lambda f: f.find("=Deployments", kind="text"), "it open again", 3)
    h.tap(kind)
    p.until(lambda f: f.find("=Deployments", inside=Rect(0, 46, 390, 64)) and not f.find("=Workloads", kind="text"), "the kind picked, its table back", 6)


@finger("5-78", own=True, s=90, light=False)
def page_written_away(p):
    "A Bot's page edited on a phone with its host away: it can be left and opened again with the edit in it, and it's saved with no tap once the host's back, the app opened anew"
    from .memory import home, on_disk
    h = Finger(p)
    h.open("Juniper")
    side(p, h, "=Memory")
    line = p.see("I look after the lamps", 8, kind="text")
    p.settle(0.4, 5)
    cut(p)
    p.rest(0.5)
    h.tap(line)
    p.key("end")
    words = p.fresh("Kept while away")
    p.type(" " + words)
    p.until(lambda f: f.has(words), "what's typed", 4)
    p.rest(2)
    h.open("Juniper")
    if not p.now.has(words):
        side(p, h, "=Memory")
    p.see(words, 8)
    p.rest(1.5)
    expect(words not in home(p).read_text(), "its host was never away")
    mend(p)
    p.again()
    on_disk(p, lambda t: words in t, "it wasn't saved once the host was back", 30)


@finger("P419-1", "2-72", s=90, light=False)
def pod_shell_by_finger(p):
    "A pod's shell on a phone: Kubernetes' pods found by a word, one's shell opened by its button, typed in, its keys for a phone under it"
    from .docker import names, on_row
    h = Finger(p)
    h.list()
    pick_menu(p, h, "Kubernetes")
    h.tap(p.until(lambda f: next((w for w in f.texts if w.text == "Home" and 50 < w.rect.y < 110), None), "the page's name", 12))
    h.tap(p.see("=Pods", 8, kind="text"))
    p.until(lambda f: f.has("255 pods"), "its pods", 12)
    h.tap(p.see("=Filter"))
    p.type("web")
    p.until(lambda f: f.has("3 pods of"), "web's pods", 8)
    p.settle(0.3, 5)
    h.tap(on_row(p, next(n for n in names(p.now) if n.startswith("web-")), 1).rect)
    p.show("made-up shell", 12)
    p.settle(0.3, 5)
    fits(p, "the shell")
    p.type("echo tide$((40+2))\n")
    p.show("tide42", 8)
    p.type("half a line")
    p.show("half a line", 4)
    h.tap(p.see("=Ctrl", 3))
    p.type("u")
    p.lack("half a line", 4)
    p.type("echo ebb$((40+3))\n")
    p.show("ebb43", 6)


@finger("P350-1", s=60, light=False)
def light_or_dark(p):
    "Settings on a phone has Appearance: Light and Dark are drawn at once, whatever the phone's own is, and Follow System is as that is"
    h = Finger(p)
    pick_menu(p, h, "Settings")
    p.until(set_on, "Settings", 5)
    h.tap(next(c for c in pages_bar(p.now) if said(c) == "General"))
    p.settle(0.4, 5)
    bright = lambda: sum(p.pixels()(380, 400))
    for name, lit in (("Light", True), ("Dark", False), ("Follow System", False)):
        row = p.see("Appearance", 4, kind="text")
        now = p.until(lambda f: next((t for t in f.texts if abs(t.rect.cy - row.rect.cy) < 8 and t.text in ("Light", "Dark", "Follow System")), None), "what it's on", 4)
        h.tap(now)
        h.tap(p.see("=" + name, 4, last=True))
        p.until(lambda f: any(abs(t.rect.cy - row.rect.cy) < 8 and t.text == name for t in f.texts), f"{name} picked", 4)
        p.settle(0.4, 5)
        expect((bright() > 380) == lit, f"{name} is drawn {'light' if bright() > 380 else 'dark'}")


@check("P672-1", ways=(Way(False, (390, 844)),), s=150)
def narrow_window(p):
    "The desktop app at a phone's width, by mouse: every view of ☰, every page of Settings, a chat and its side pages are whole, nothing off the edge or cut to nothing, and Back is Home again"
    top = Rect(0, 0, 390, 56)
    wrong = []
    def look(what):
        p.settle(0.4, 6)
        try: fits(p, what)
        except Exception as e:
            wrong.append(str(e)[:220])
            p.shot(f"narrow-{what.replace(' ', '-')}.png")
    def home():
        menu = lambda f: f.find("Main menu") or f.find("=Menu")
        for _ in range(5):
            if len(p.windows) > 1: p.window(0)
            shut = [c for c in p.now.controls if c.role == "button" and c.rect.y < 80 and said(c).startswith("Close") and c.seen.w > 1]
            back = p.now.find("Back", inside=top)
            if not shut and not back and menu(p.now) and p.now.find("=" + NEW, kind="text"): return
            hit = shut[-1] if shut else back
            if hit: p.press(hit)
            else: p.key("esc")
            p.rest(0.8)
        raise Wrong(f"no way Home: {len(p.windows)} windows, {[(c.role, said(c), c.rect) for c in p.now.controls if c.rect.y < 60][-8:]}")
    def item(name):
        p.press(p.any("=Menu", "Main menu"))
        p.see("Search all chats", 4)
        for _ in range(8):
            hit = p.now.find("=" + name, kind="control") or p.now.find("=" + name)
            if hit and hit.seen.h >= hit.rect.h - 1: break
            p.scroll((280, 400), 160)
            p.settle(0.3, 4)
        p.press(p.need("=" + name))
        p.rest(1)
    look("Home")
    for name in ITEMS:
        item(name)
        look(name)
        if name == "Settings":
            for page in SETTINGS[1:]:
                bar = Rect(0, 780, 390, 64)
                for _ in range(4):
                    hit = p.now.find("=" + page, inside=bar)
                    if hit: break
                    p.scroll((195, 815), 0, 120)
                    p.settle(0.4, 4)
                p.press(p.see("=" + page, 5, inside=bar))
                p.rest(0.4)
                look("Settings " + page)
        home()
    p.go("Sweep the attic stairs")
    look("a chat")
    for page in ("Git", "Files", "Memory", "Processes"):
        bar = Rect(0, 780, 390, 64)
        for n in range(16):
            hit = p.now.find("=" + page, inside=bar)
            if hit and hit.seen.w >= hit.rect.w - 1: break
            p.scroll((195, 815), 0, 120 if n < 8 else -120)      # (it stays where it was slid to)
            p.settle(0.4, 4)
        p.press(p.see("=" + page, 5, inside=bar))
        p.rest(0.6)
        look("side page " + page)
        home()
        p.go("Sweep the attic stairs")
    expect(not wrong, " / ".join(wrong))


@finger(s=100)
def questions_by_finger(p):
    "Ask beside a chat, open the answer, turn the phone, type a follow-up and return without losing it"
    h = Finger(p)
    lone(p, h)
    side(p, h, "Side questions")
    box = lambda f: max((c for c in f.controls if c.role == "field" and c.rect.w > 220), key=lambda c: c.rect.x, default=None)
    h.tap(p.until(box, "the question box"))
    p.type("Which way is north")
    h.tap(p.see("Ask (", 5))
    p.see("Side answer", 12)
    p.shot(f"ask-{p.name}.png")
    h.tap(p.see("Open this side question", 5))
    p.see("All side questions", 5)
    p.resize(844, 390)
    p.rest(0.8)
    p.shot(f"turned-{p.name}.png")
    h.tap(p.until(box, "the follow-up box"))
    p.type("By night")
    p.resize(390, 844)
    p.rest(0.8)
    p.until(lambda f: box(f) and "By night" in str(box(f).value), "the follow-up after turning", 5)
    h.back()
    p.see("Hide this side question", 5)
    p.until(lambda f: any(c.role == "field" and "By night" in str(c.value) for c in f.controls), "the follow-up back in the list", 5)


@finger(own=True, s=90)
def question_offline_by_finger(p):
    "A side question tried offline stays in its box through reconnection and can then be asked"
    h = Finger(p)
    lone(p, h)
    side(p, h, "Side questions")
    box = lambda f: max((c for c in f.controls if c.role == "field" and c.rect.w > 220), key=lambda c: c.rect.x, default=None)
    h.tap(p.until(box, "the question box"))
    words = "Which lamp is lit"
    p.type(words)
    cut(p)
    try:
        p.rest(2)
        h.tap(p.see("Ask (", 5))
        p.see("couldn't be asked", 5)
        expect(box(p.now) and words in str(box(p.now).value), "the question left its box while offline")
    finally:
        mend(p)
    p.until(lambda f: not f.has("No connection") and not f.has("Connecting"), "the host again", 20)
    p.rest(2)
    expect(box(p.now) and words in str(box(p.now).value), "the question vanished on reconnection")
    h.tap(p.see("Ask (", 5))
    p.see("Side answer", 12)


@finger(own=True, s=90)
def terminal_returns_by_finger(p):
    "A terminal keeps its shell when the link is lost and the phone turns"
    from .terminal import prompt, rows, run
    h = Finger(p)
    h.list()
    pick_menu(p, h, "Terminal")
    prompt(p)
    run(p, "export PS1='$ '; clear; road=35; echo ready-$((road+1))")
    p.until(lambda f: "ready-36" in rows(f), "the first command", 8)
    cut(p)
    try:
        p.rest(2)
        p.resize(844, 390)
        p.rest(1)
        expect("ready-36" in rows(p.now), "the terminal went blank offline")
    finally:
        mend(p)
    p.resize(390, 844)
    prompt(p, 25)
    h.tap((120, 140))
    run(p, "echo again-$((road+2))")
    p.until(lambda f: "again-37" in rows(f), "the same shell after reconnecting", 15)


@finger(s=80)
def process_by_finger(p):
    "Open one running command by touch, go back, then stop just that command"
    from checks.tasks import beside
    h = Finger(p)
    lone(p, h)
    send(p, h, "SHELLS")
    p.see("All five are running", 15)
    side(p, h, "Processes")
    area = Rect(0, 50, 390, 740)
    action = lambda f, name: beside(f, area, name, "Watch the log")
    h.tap(p.until(lambda f: action(f, "Open this process"), "the command's expand button", 8))
    p.rest(0.7)
    p.shot(f"whole-{p.name}.png")
    p.see("Watch the log", 6)
    expect(not p.now.has("Run the tests"), "still on the list")
    h.back()
    p.see("Run the tests", 5)
    p.rest(0.8)
    h.tap(p.until(lambda f: action(f, "Stop this process"), "Stop beside the command"))
    p.until(lambda f: not action(f, "Stop this process") and beside(f, area, "Stop this process", "Hold the port"), "only the first stopped", 8)


@finger(s=80)
def artifacts_by_finger(p):
    "Copy the link of one published item by touch"
    from checks.tasks import beside
    h = Finger(p)
    lone(p, h)
    send(p, h, "PUBLISH 2")
    side(p, h, "Artifacts")
    p.see("Harbour rota", 15)
    p.shot(f"links-{p.name}.png")
    h.tap(p.until(lambda f: beside(f, Rect(0, 50, 390, 740), "Copy link", "Lamp hours"), "Copy beside Lamp hours"))
    p.see("Link copied", 5)
    expect(p.copied().endswith("-0"), "the wrong link was copied")


@finger(own=True, s=90)
def question_rejoins_by_finger(p):
    "Coming back after a side answer ended offline leaves its thread ready for a follow-up"
    h = Finger(p)
    lone(p, h)
    side(p, h, "Side questions")
    h.tap(p.until(lambda f: next((c for c in f.controls if c.role == "field" and c.rect.w > 220), None), "the question box"))
    p.type("Which way SLOW 80")
    h.tap(p.see("Ask (", 5))
    p.see("Side answer", 12)
    stopping = lambda f: any("Stop" in c.name + str(c.value) for c in f.controls)
    p.until(stopping, "Stop in the thread", 5)
    cut(p)
    try:
        p.rest(9)
    finally:
        mend(p)
    p.until(lambda f: not stopping(f) and f.has("Side answer"), "the end of the answer", 20)
    h.tap(p.see("Open this side question", 6))
    p.rest(0.8)
    h.tap(p.until(lambda f: next((c for c in f.controls if c.role == "field" and c.rect.w > 220), None), "the question box"))
    p.type("And now")
    h.tap(p.see("Ask (", 6))
    p.see("And now", 10, kind="text")


@finger(s=80)
def terminal_large_keys(p):
    "At twice the text size the terminal still spells out Esc, Tab and Ctrl"
    from checks.settings import another_writes
    from checks.terminal import prompt, run, rows
    h = Finger(p)
    h.list()
    pick_menu(p, h, "Terminal")
    prompt(p)
    run(p, "export PS1='$ '; clear")
    p.until(lambda f: rows(f) == ["$"], "the clear screen")
    def labels(f, minimum):
        return {t.text for t in f.texts if t.rect.h > minimum and t.rect.y > 770 and t.seen.w >= t.rect.w - 1}
    before = p.until(lambda f: next((t.rect.h for t in f.texts if t.text == "Esc" and t.rect.y > 770), None), "Esc")
    another_writes(p, {"text_scale": 2.0})
    p.until(lambda f: {"Esc", "Tab", "Ctrl"} <= labels(f, before * 1.2), "three larger key labels", 10)
    p.lack("5-hour limit", 10)
    p.shot(f"keys-{p.name}.png")
    fits(p, "the terminal")


@finger(own=True, s=90)
def tree_by_finger(p):
    "Two long names with the same beginning keep their extensions, open the right text and return to Files"
    here = p.rig.root / "home/projects/clock"
    stem = "lengthy-name-for-the-minute-hand-and-the-hours-of-the-day"
    for ext in ("py", "txt"):
        (here / (stem + "." + ext)).write_text("hours = 24" if ext == "py" else "plain words")
    h = Finger(p)
    h.open("Fix the slow clock")
    side(p, h, "Files")
    p.see("lengthy-name", 8, kind="text")
    p.shot(f"touch-tree-{p.name}.png")
    names = {t.text: t for t in p.now.texts if t.text.startswith("lengthy-name")}
    expect(len(names) == 2 and all(any(a.endswith("." + ext) for a in names) for ext in ("py", "txt")), f"file names: {list(names)}")
    h.tap(next(t.rect for a, t in names.items() if a.endswith(".py")))
    p.see("hours = 24", 8, kind="text")
    p.resize(844, 390)
    p.settle(0.5, 5)
    p.see("hours = 24", kind="text")
    p.shot(f"touch-script-{p.name}.png")
    p.resize(390, 844)
    p.settle(0.5, 5)
    h.back()
    p.see("lengthy-name", 6, kind="text")


@finger(own=True, s=120)
def tree_reconnect(p):
    "A distant file opened while the link drops arrives when the connection returns"
    here = p.rig.root / "attic/home/projects/garden"
    (here / "watering.py").write_text("watering = 37")
    h = Finger(p)
    h.open("Sweep the attic stairs")
    side(p, h, "Files")
    r = p.see("watering.py", 18, kind="text")
    cut(p)
    try:
        p.rest(1)
        h.tap(r)
        p.rest(2)
        expect(not p.now.has("watering = 37"), "already read without the host")
        p.shot(f"touch-file-cut-{p.name}.png")
    finally:
        mend(p)
    p.see("watering = 37", 25, kind="text")
    h.tap("Wrap long lines")
    p.see("watering = 37", kind="text")


@finger(own=True, s=120)
def git_touch_picker(p):
    "Read a pull request, search branches by touch and select one on a narrow phone"
    import git_repo
    git_repo.make(p.rig.root)
    p.rig.pulls()
    h = Finger(p)
    h.open("Fix the slow clock")
    side(p, h, "Git")
    p.see("Oil wheel number", 20, kind="text")
    p.settle(0.4, 5)
    p.shot(f"touch-git-{p.name}.png")
    h.tap(p.see("=14", kind="text"))
    p.see("The hands went round once", 12, kind="text")
    p.shot(f"touch-pr-{p.name}.png")
    h.tap(p.see("slow-clock", kind="text", inside=Rect(0, 40, 390, 95)))
    p.see("wall-colour", kind="text")
    p.type("wall")
    p.gone("quieter-tick", kind="text")
    p.settle(0.3, 5)
    p.shot(f"touch-picker-{p.name}.png")
    h.tap("wall-colour", kind="text")
    p.see("The wall is green", 12, kind="text")
    p.resize(844, 390)
    p.settle(0.5, 6)
    p.shot(f"touch-git-wide-{p.name}.png")


@finger(own=True, s=100)
def tree_menu_touch(p):
    "Long press a folder, open its gallery and return to the tree"
    from .files import folder
    folder(p, "faces", 3)
    h = Finger(p)
    h.open("Fix the slow clock")
    side(p, h, "Files")
    h.hold(p.see("=faces", 10, kind="text"))
    p.see("Copy Path", 5)
    p.shot(f"touch-tree-menu-{p.name}.png")
    h.tap("Show as a gallery", kind="text")
    p.see("Show as a tree", 6)
    p.shot(f"touch-gallery-{p.name}.png")
    h.tap("Show as a tree")
    p.see("=faces", kind="text")


@finger(own=True, s=90)
def tree_back(p):
    "Back from a file opened in the tree goes back to the same folder"
    h = Finger(p)
    h.open("Fix the slow clock")
    side(p, h, "Files")
    h.tap(p.see("clock.py", 8, kind="text"))
    p.see("import time", 8, kind="text")
    p.settle(0.3, 5)
    h.back()
    p.see("Read the folders again", 5)
    p.see("lamp.py", kind="text")


@finger(own=True, s=120)
def git_reconnect(p):
    "The log survives losing the connection and the commit tapped offline opens when service returns"
    import git_repo
    git_repo.make(p.rig.root)
    h = Finger(p)
    h.open("Fix the slow clock")
    side(p, h, "Git")
    p.see("The wheels, each in", 15, kind="text")
    cut(p)
    try:
        p.rest(1)
        h.tap(p.see("The wheels, each in", kind="text"))
        p.rest(1)
        p.shot(f"touch-git-cut-{p.name}.png")
        p.see("Not pushed yet", kind="text")
    finally:
        mend(p)
    p.see("=hands.py", 25, kind="text")
    h.tap("=hands.py", kind="text")
    p.until(lambda f: "name.strip().title()" in f.words(), "its diff after reconnecting", 10)
    h.back()
    p.see("=hands.py", kind="text")


@finger(own=True, s=90)
def find_on_the_road(p):
    "Search the chat by touch, turn it and step through the cached text with no link"
    h = Finger(p)
    p.rig.link("near", "slow")
    h.open("Repaint the hands")
    h.menu("Find in chat")
    p.see("Find in chat")
    p.type("the")
    def count(f):
        return next((m for l in f.lines if (m := re.search(r"(\d+) of (\d+)", l.text)) and l.rect.y < 150), None)
    a = p.until(count, "matches in the chat", 8)
    first, total = map(int, a.groups())
    expect(total > 1, "too few matches to step")
    p.shot(f"find-up-{p.name}.png")
    cut(p)
    try:
        h.tap("Next match")
        p.until(lambda f: (m := count(f)) and int(m[1]) == first % total + 1, "next with the link cut", 5)
        p.resize(844, 390)
        p.rest(0.7)
        h.tap("Previous match")
        p.until(lambda f: (m := count(f)) and int(m[1]) == first, "previous on its side", 5)
        p.shot(f"find-side-{p.name}.png")
        h.tap("Close", inside=Rect(0, 0, 844, 150))
        p.until(lambda f: not count(f) and not f.has("Next match"), "Find closed", 5)
    finally:
        p.rig.link("near", "ok")
        mend(p)
    p.resize(390, 844)
    p.rest(0.7)
    h.list()


@finger(s=45)
def back_from_find(p):
    "Back in Find closes just the bar; the next Back goes to the list"
    h = Finger(p)
    h.open("Repaint the hands")
    h.menu("Find in chat")
    p.see("Find in chat")
    h.back()
    p.until(lambda f: not f.has("Find in chat") and not f.has("Next match"), "Find dismissed", 5)
    p.rest(0.5)
    expect(not h.home and p.now.has("Repaint the hands"), "Back left the chat as well")
    h.back()
    p.until(at_home, "the list after the second Back", 5)


@finger(s=45)
def find_turned(p):
    "On its side the phone's menu still offers Find in chat and transcript search"
    h = Finger(p)
    h.open("Repaint the hands")
    p.resize(844, 390)
    p.rest(0.7)
    h.menu()
    p.shot(f"find-menu-side-{p.name}.png")
    p.see("Search all chats", 4)
    h.tap("Find in chat", s=4)
    p.see("Next match", 5)


@finger(own=True, s=90)
def copy_code_offline(p):
    "Copy on a received block takes its whole source by finger with the link down"
    h = Finger(p)
    lone(p, h)
    send(p, h, "CODE rust")
    p.show("let hands", 25)
    # Stop can disappear before the streamed source has finished drawing.
    p.until(lambda f: sum(t.text.strip() == "}" for t in f.texts if t.rect.y > 90) >= 2 and f.has("println!") and not p.is_working(f), "both closing braces of the source", 20)
    cut(p)
    try:
        p.rest(1)
        first = p.see("fn main", kind="text")
        button = next((t for t in p.now.texts if t.icon == "edit-copy" and abs(t.rect.cy - first.rect.cy) < 14), None)
        expect(button, "no Copy beside the first line")
        p.shot(f"code-offline-{p.name}.png")
        h.tap(button)
        p.until(lambda f: p.copied().strip().startswith("fn main()"), "the source copied", 5)
        expect(p.copied().strip().endswith('println!("{hand:>8}");\n    }\n}'), "lost the end of the source")
    finally:
        mend(p)
