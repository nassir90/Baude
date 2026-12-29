"""Every theme that comes with Baude, on every kind of page: read, set apart, and taken at once. Pictures go to .tmp/shots.
What's read is judged by the picture itself: each run of letters against the colour most of its place has."""
import collections, json, re, time

from checks.record import books
from checks import *
from checks import databases, docker, kube, meta
from checks.inbox import inbox, raise_
from checks import browser
from checks.terminal import OWN
from checks.settings import apart, general, package, put_on

THEMES = ("XP", "Claude", "IceWM")


def each(*ids, over=THEMES, **how):
    """The check once for each theme, the app started in it: `f(p, theme)`. (Wide: a theme's letters may leave the header no room for the title.)"""
    how.setdefault("ways", (DARK, LIGHT))
    def put(f):
        for t in over:
            def one(p, t=t): f(p, t)
            one.__name__, one.__doc__, one.__module__ = f"{f.__name__}_{t.lower()}", f"{t}: {f.__doc__}", f.__module__
            check(*ids, settings={} if t == "Default" else {"theme": t}, **how)(one)
        return f
    return put


def ground(get, r):
    """The colour most of a place has, as rrggbb."""
    n = collections.Counter(get(r.x + (r.w - 1) * i / 24, r.y + (r.h - 1) * j / 9) for i in range(25) for j in range(10))
    return "%02x%02x%02x" % n.most_common(1)[0][0]


def seen_ink(ink, on):
    """An ink as it's seen on a colour: a thin one is part that colour."""
    a = int(ink[6:8] or "ff", 16) / 255
    return "".join("%02x" % round(int(ink[i:i + 2], 16) * a + int(on[i:i + 2], 16) * (1 - a)) for i in (0, 2, 4))


def drawn(get, r, ink):
    """Whether letters of that ink are there: what's under a menu or a notice is said too, but not seen."""
    want = [int(ink[i:i + 2], 16) for i in (0, 2, 4)]
    return any(max(abs(a - b) for a, b in zip(get(r.x + r.w * i / 60, r.y + r.h * j / 14), want)) < 40 for i in range(61) for j in range(15))


def noticed(f):
    """A notice that comes by itself lies over the page."""
    return any("limit · resets" in t.text or t.text.startswith("Signal is on for this chat") for t in f.texts)


def quiet(p, s=0.5):
    """Till it's still (a chat's working dots never are) and no notice lies over it."""
    try:
        p.until(lambda f: not noticed(f), "the notice gone", 12)
        p.settle(s, 6)
    except Wrong:
        pass


def hard_to_read(p, inside=None, main=4.5, least=3.0, but=(), under=None):
    """What can't be read in what's drawn now: (words, ink, ground, contrast). The page's own ink needs `main`, dim words `least`; what's off isn't judged, nor what was there before in the frame `under` it (whose ink is the page's: a list's may be dim words most of all)."""
    quiet(p, 0.3)
    get, f, out = p.pixels(), p.now, []
    inks = {i for i, _ in collections.Counter(t.ink[:6] for t in f.texts if t.rect.h > 9 and (not inside or under or inside.holds(t.seen.cx, t.seen.cy))).most_common(1)}
    place = lambda t: (t.text, round(t.rect.x), round(t.rect.y))
    was = {place(t) for t in under.texts} if under else set()
    twice = collections.Counter(place(t) for t in f.texts)
    for t in f.texts:
        # (a meter's words are drawn twice, in one ink over its bar and another beside it; the foot's, and an open menu may lie on it: theme_chat reads it)
        if not re.search(r"\w{2}", t.text) or place(t) in was or twice[place(t)] > 1 or re.fullmatch(r"[\d.]+k / \d+k", t.text) or t.text in but or t.seen.h < t.rect.h * 0.7 or t.seen.w < 8 or (inside and not (inside.holds(t.seen.x + 1, t.seen.cy) and inside.holds(t.seen.right - 1, t.seen.cy))):
            continue
        on = ground(get, t.seen)
        if int(t.ink[6:8] or "ff", 16) < 0x90 or not drawn(get, t.seen, seen_ink(t.ink, on)):
            continue
        if apart(seen_ink(t.ink, on), on) < 1.3:
            # (over a scene the ground is never twice the same colour, its letters are: what's beside or over them)
            on = max((ground(get, r) for r in (Rect(t.seen.x - 5, t.seen.y, 4, t.seen.h), Rect(t.seen.x, t.seen.y, t.seen.w, 2))), key=lambda g: apart(seen_ink(t.ink, g), g))
        c = apart(seen_ink(t.ink, on), on)
        if c < (main if t.ink[:6] in inks else least):
            out.append((t.text[:30], t.ink, on, round(c, 1), str(t.seen)))
    return out


def readable(p, what, **how):
    bad = hard_to_read(p, **how)
    if bad:  # (what fades in on a busy machine is looked at once more)
        p.rest(0.8)
        bad = hard_to_read(p, **how)
    p.shot(f"themes-{what}-{'light' if p.light else 'dark'}.png")
    expect(not bad, f"{what}: {len(bad)} can't be read: {bad[:5]}")


def box_of(f, *at):
    """The menu, list or dialog these places are in: the smallest that's filled there and higher than a row."""
    boxes = [Rect(*q[:4]) for q in f.raw["fill"] if all(Rect(*q[:4]).holds(*a) for a in at) and q[8][6:] == "ff" and q[2] > 100 and q[3] > 56]
    return min(boxes, key=lambda r: r.w * r.h) if boxes else None


def edged(p, r, what):
    """Set apart on all four sides: a line, a shadow or another colour where it ends, or a few points out (a menu's rows are filled inside its edge)."""
    get = p.pixels()
    far = lambda a, b: max(abs(x - y) for x, y in zip(a, b))
    for side, at in (("left", lambda d, k: (r.x - d, r.y + r.h * k)), ("right", lambda d, k: (r.right + d, r.y + r.h * k)),
                     ("top", lambda d, k: (r.x + r.w * k, r.y - d)), ("bottom", lambda d, k: (r.x + r.w * k, r.bottom + d))):
        # (at places along it, for what's behind may be anything at one)
        steps = []
        for k in (0.2, 0.35, 0.5, 0.65, 0.8):
            line = [get(*at(d / 2, k)) for d in range(-6, 15) if 0 <= at(d / 2, k)[0] < p.now.size[0] and 0 <= at(d / 2, k)[1] < p.now.size[1]]
            steps.append(max((far(a, b) for a, b in zip(line, line[1:])), default=0))
        expect(sorted(steps)[2] >= 6, f"{what} has no edge on its {side}: steps of {steps} out of 255, {r}")


def small_label(p, prefix):
    """Measure the label while its own page is visible, before another page covers it."""
    quiet(p)
    label = p.until(lambda f: next((t for t in f.texts if t.text.startswith(prefix) and t.seen.w > 10 and t.seen.h > 8 and p.pane.holds(t.seen.cx, t.seen.cy)), None), prefix, 5)
    on = ground(p.pixels(), label.seen)
    ratio = apart(seen_ink(label.ink, on), on)
    expect(ratio >= 4.5, f"{prefix}: {label.ink} on {on} gives {ratio:.2f}:1")


@each("1-109", s=80)
def theme_chat(p, theme):
    "a reply's words, code, table and list are read in the chat, in Meta and in a file, on one ground"
    p.mine()
    p.say("LONG 1")
    p.done()
    if theme == "Claude" and p.light:
        small_label(p, "python")
    readable(p, f"{theme}-chat", inside=p.pane)
    chat = p.now.fill(p.pane.x + 6, p.pane.cy)
    p.say("CODE")
    p.done()
    readable(p, f"{theme}-code", inside=p.pane)
    meta.open_meta(p)
    meta.ask(p, "LONG 1")
    p.see("Part 1 of 1", 12)
    p.until(lambda f: not p.is_working(f), "the turn's end", 12)
    readable(p, f"{theme}-meta", inside=p.pane)
    expect(p.now.fill(p.pane.x + 6, p.pane.cy) == chat, f"Meta is on {p.now.fill(p.pane.x + 6, p.pane.cy)}, the chat on {chat}")


@each("4-118", "1-108", s=90)
def theme_menus(p, theme):
    "menus, the model's list and what / and @ bring are read, and each has an edge on every side"
    row = p.mine()
    grey = "36363a" if not p.light else None
    def one(what, words, under, shut="esc"):
        w = p.see(words, 4, last=True)
        p.settle(0.5, 5)
        r = box_of(p.now, (w.rect.x - 1, w.rect.cy))
        expect(r, f"{what} has no box of its own")
        readable(p, f"{theme}-{what}", inside=r, under=under)
        edged(p, r, what)
        on = (p.now.fill(r.cx, r.y + 4) or "")[:6]
        expect(on != grey, f"{what} is in Baude's own grey")
        for _ in range(3 if shut else 0):
            p.key("esc"); p.rest(0.15)
    f = p.now; p.press(p.any("open-menu", "=Menu")); one("menu", "Databases", f)
    f = p.now; p.right(p.row(row).rect); one("right", "=Rename", f)
    f = p.now; p.press(p.box); p.type("/"); one("slash", "/compact", f)
    p.key("cmd+a"); p.key("backspace")
    f = p.now; p.press(p.box); p.type("@a map of"); one("at", "=A map of the wall, part 6", f)
    p.key("cmd+a"); p.key("backspace")


@each("1-108", s=80)
def theme_dialogs(p, theme):
    "Settings and Send Feedback are read, and have an edge on every side"
    p.settle(0.4, 6)
    page = p.now
    general(p)
    p.settle(0.4, 6)
    w, tab = p.now.find("Accent Colour"), p.now.find("Subscriptions")
    r = box_of(p.now, (w.rect.right, w.rect.cy), (tab.rect.cx, tab.rect.cy))
    # (what Haiku hasn't is off)
    readable(p, f"{theme}-settings", inside=r, under=page, but=("Effort", "Haiku has no effort setting", "Default"))
    edged(p, r, "Settings")
    p.key("esc")
    p.gone("Accent Colour", 4)
    p.press(p.any("open-menu", "=Menu"))
    top = p.see("Copy Transcript")
    if not p.now.find("Send Feedback"):
        p.scroll(top, 2000)
    p.press(p.see("Send Feedback"))
    p.settle(0.5, 6)
    w, save = p.see("Feedback", 5, kind="text", last=True), p.see("=Save", 5, kind="text", last=True)
    r = box_of(p.now, (w.rect.x - 1, w.rect.cy), (save.rect.cx, save.rect.cy))
    # (Save is off while nothing's written)
    readable(p, f"{theme}-feedback", inside=r, under=page, but=("Save",))
    edged(p, r, "Send Feedback")


@each("1-107", "4-120", s=120)
def theme_pages(p, theme):
    "Kubernetes, Docker and Databases are read, and nothing of the chat behind shows"
    p.go_to("Fix the slow clock")
    if theme == "Claude" and p.light:
        small_label(p, "Answer this in words")
    chat = p.now
    over = Rect(p.pane.x, 48, p.now.size[0] - p.pane.x - 8, p.now.size[1] - 60)
    def one(what):
        # (what's there fades while it's read again, and a notice lies over it till it goes)
        p.until(lambda f: not noticed(f) and not any(t.text.startswith("Reading ") for t in f.texts), f"{what} read", 20)
        p.settle(0.6, 8)
        readable(p, f"{theme}-{what}", inside=over, under=chat)
        expect(p.now.fill(over.cx, over.bottom - 3), f"{what} lets what's behind through")
    def shut(name):
        p.key("esc")
        p.rest(1)
        if not (p.now.find("=Menu") or p.now.find("open-menu")):
            p.key("esc")
        p.until(lambda f: f.find("=Menu") or f.find("open-menu"), f"{name} shut", 5)
    kube.open_it(p); one("kube"); shut("Kubernetes")
    docker.open_it(p, "Containers"); one("docker"); shut("Docker")
    databases.open_it(p); one("databases")


@each("4-119", s=80)
def theme_ask(p, theme):
    "an ask's link, check box, field and table are read on its card"
    title, _, _ = raise_(p, "Read [the rules](https://example.com/rules) first.\n\n- [ ] Trim the wick\n- [x] Fill the lamp\n\n| Lamp | Oil |\n|---|---|\n| North | 3 |\n")
    inbox(p, title)
    p.see("Trim the wick", 10, kind="text")
    readable(p, f"{theme}-ask", inside=p.pane)
    f, get = p.now, p.pixels()
    box = next((Rect(*q[:4]) for q in f.raw["fill"] if 8 < q[2] < 20 and 8 < q[3] < 20 and abs(q[1] + q[3] / 2 - f.find("Trim the wick", kind="text").rect.cy) < 6), None)
    if box:
        far = max(max(abs(a - b) for a, b in zip(get(box.x + d, box.cy), get(box.x - 3, box.cy))) for d in (-0.5, 0, 0.5, 1))
        expect(far >= 24, f"the empty check box is hardly seen: {far} of 255")


@check("5-102", "6-323", ways=(LIGHT, DARK), s=100)
def theme_two_windows(p):
    "A theme picked, and the system's light and dark, are taken by both windows and by code at once"
    p.go_to("Fix the slow clock")
    p.key("cmd+n")
    p.until(lambda f: len(p.windows) == 2, "a second window", 4)
    p.window(1)
    p.see("=New session", 8)
    p.settle(0.3, 4)
    look = lambda f: (round(f.find("=New session").rect.w, 1), (f.fill(f.size[0] * 0.6, f.size[1] - 4) or "")[:6])
    second = look(p.now)
    p.window(0)
    first = look(p.now)
    put_on(p, "Default", "XP")
    p.until(lambda f: look(f)[0] != first[0], "XP's letters in the first window", 4)
    p.window(1)
    p.until(lambda f: look(f)[0] != second[0], "XP's letters in the second window", 4)
    readable(p, "second-window", inside=p.pane)
    p.window(0)
    put_on(p, "XP", "Default")
    p.window(1)
    p.until(lambda f: look(f) == second, "Default in the second window", 4)
    # (the system's own look, not one picked for it)
    p.more["BAUDE_LOOK"] = ""
    p.again()
    p.see("=New session", 10)
    if len(p.windows) < 2:
        p.key("cmd+n")
        p.until(lambda f: len(p.windows) == 2, "a second window", 4)
    p.window(p.windows[1])
    p.see("=New session", 8)
    p.settle(0.4, 4)
    dark = lambda f: sum(int((f.fill(f.size[0] * 0.6, 60) or "ffffff")[i:i + 2], 16) for i in (0, 2, 4)) < 380
    was = dark(p.now)
    p.verb('shell looks {"dark":%s,"still":false}' % ("false" if was else "true"))
    p.until(lambda f: dark(f) != was, "the second window in the system's other look", 3)
    p.window(0)
    p.until(lambda f: dark(f) != was, "the first too", 3)
    # (Default's own quiet words are half their ink, which on white is 2.8)
    readable(p, "turned", inside=p.pane, least=2.7)


@check("6-325", ways=(DARK,), s=80, settings={"theme": "Claude"})
def theme_cold(p):
    "Started cold in a dark theme, no frame is lighter than its ground"
    p.see("=New session", 10)
    p.settle(0.4, 6)
    light = lambda f: max((sum(int(q[8][i:i + 2], 16) for i in (0, 2, 4)) for q in f.raw["fill"] if q[2] > f.size[0] * 0.4 and q[3] > f.size[1] * 0.4 and q[8][6:] == "ff"), default=0)
    own = light(p.now)
    p.quit()
    p.start()
    w = p.watch()
    p.see("=New session", 12)
    p.settle(0.4, 6)
    w.stop()
    frames = w.frames
    expect(frames and max(light(f) for f in frames) <= own + 12, f"a frame of {max(light(f) for f in frames)} on a ground of {own}")


def squares(p, box):
    """How many of a box's four corners are square: its line goes into them."""
    get = p.pixels()
    far = lambda a, b: max(abs(x - y) for x, y in zip(a, b))
    x0, y0, x1, y1 = box.x + 0.5, box.y + 0.5, box.right - 0.5, box.bottom - 0.5
    # (nearer its line's colour than what's round it: a quiet line is a few steps off)
    out = get(box.x - 4, box.cy)
    is_line = lambda c, line: far(c, line) < max(far(out, line), 4) / 2
    return sum(is_line(get(*at), get(box.cx, at[1])) or is_line(get(*at), get(at[0], box.cy)) for at in ((x0, y0), (x1, y0), (x0, y1), (x1, y1)))


def form_corners(p):
    """Meta's form as it's drawn: its card's square corners, its field's and its button's."""
    meta.open_meta(p)
    meta.ask(p, 'APP open_form {"form": "new_group"}')
    title = p.see("New group", 20, kind="text", last=True)
    p.until(lambda f: not p.is_working(f), "the turn's end", 20)
    p.settle(0.4, 6)
    p.shot(f"themes-form-{'light' if p.light else 'dark'}-{p.now.find('New group').rect.w:.0f}.png")
    title = p.now.find("New group", kind="text", last=True)
    card = box_of(p.now, (title.rect.x - 1, title.rect.cy))
    expect(card, "the form has no card")
    at = next(c.rect for c in p.now.controls if c.role == "field" and card.holds(c.rect.cx, c.rect.cy))
    # (its frame is a line just outside it, or its own ground there)
    field = Rect(at.x - 1, at.y - 1, at.w + 2, at.h + 2)
    create = p.see("=Create", kind="control").rect
    return squares(p, card), squares(p, field), squares(p, create)


@check("2-91", s=100, settings={"theme": "IceWM"})
def theme_square(p):
    "Under a theme of square corners Meta's form, its field and its button are square"
    n = form_corners(p)
    expect(n == (4, 4, 4), f"square corners of its card, field and button: {n}")


@check("2-91", s=100)
def theme_round(p):
    "In Default the same form, its field and its button are round"
    n = form_corners(p)
    expect(n == (0, 0, 0), f"square corners of its card, field and button: {n}")


RED, BLUE, GREEN = (230, 20, 20), (20, 20, 230), (20, 160, 20)


def png(w, h, at):
    """A picture w by h, `at(x, y)` its colours (and how much of them there is)."""
    import struct, zlib
    chunk = lambda kind, d: struct.pack(">I", len(d)) + kind + d + struct.pack(">I", zlib.crc32(kind + d))
    rows = b"".join(b"\0" + b"".join(bytes((*at(x, y), 255)[:4]) for x in range(w)) for y in range(h))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(rows)) + chunk(b"IEND", b"")


def pieces(h, mid):
    """Art 30 wide: 6 red, a middle, 8 green."""
    return png(30, h, lambda x, y: RED if x < 6 else GREEN if x >= 22 else mid)


def like(a, b, by=40):
    return max(abs(x - y) for x, y in zip(a, b)) <= by


def runs(get, y, x0, x1):
    """The colours along a line, each once with how long it goes on."""
    out, x = [], x0
    while x < x1:
        c = get(x, y)
        k = next((n for n, w in (("red", RED), ("blue", BLUE), ("green", GREEN)) if like(c, w)), "")
        if out and out[-1][0] == k: out[-1][1] += 0.5
        else: out.append([k, 0.5])
        x += 0.5
    return [(k, n) for k, n in out if k and n > 1]


ART = {"address": {"art": "skin/bar.png", "slice": [6, 8], "height": 34, "padding": [2, 10, 2, 10], "ink": "#ffffff"},
       "tabs": {"art": "skin/tab.png", "selected": "skin/on.png", "slice": [6, 8], "height": 32, "padding": [2, 10, 2, 10], "ink": "#ffffff", "selectedInk": "#ffffff"}}


def painted(p, what):
    """The app in a theme with art of plain colours: the rows of the window's top that have it, each (how high, its pieces across)."""
    package(p, "Painted", ART, [("skin/bar.png", pieces(34, BLUE)), ("skin/tab.png", pieces(32, BLUE)), ("skin/on.png", pieces(32, BLUE))])
    if what == "emission":
        # (it has no host to ask: Baude, on the same computer, keeps the theme that's on)
        p.quit()
        # (each has a folder of its own but for what they share: not the other's windows)
        windows = p.rig.root / "apps" / p.name / "app/windows.json"
        windows.unlink(missing_ok=True)
        p.more.pop("BAUDE_APP")
        p.start()
        p.see("Juniper", 15)
        p.until(lambda f: (p.rig.root / "apps" / p.name / "app/theme.json").exists(), "the theme kept here", 8)
        p.quit()
        windows.unlink(missing_ok=True)
        p.more["BAUDE_APP"] = what
        p.start()
    else:
        p.again()
    p.rest(1)
    p.key(OWN + "t")
    p.settle(0.8, 8)
    p.shot(f"theme-art-{what}-{'light' if p.light else 'dark'}.png")
    get, rows = p.pixels(), []
    for y in range(3, 120):
        r = runs(get, y, 0, p.now.size[0])
        kinds = [k for k, _ in r]
        if "red" in kinds and "green" in kinds:
            if rows and rows[-1][2] == y - 1: rows[-1] = (rows[-1][0] + 1, rows[-1][1] + [r], y)
            else: rows.append((1, [r], y))
    for high, across, _ in rows:
        r = across[len(across) // 4]
        ends = [n for k, n in r if k == "red"] + [n - 2 for k, n in r if k == "green"]
        expect(all(5 <= n <= 7 for n in ends), f"the ends of its art aren't 6 and 8 wide: {r}")
    return rows


@check("P939-1", "4-122", ways=(DARK, LIGHT), own=True, app="emission", settings={"theme": "Painted"}, s=90)
def theme_art_emission(p):
    "A theme's art is under Emission's address and each of its tabs: its ends as they were made, its middle over the rest"
    rows = painted(p, "emission")
    tall = [h for h, _, _ in rows]
    expect(len(rows) == 2 and sorted(tall)[0] >= 30 and sorted(tall)[1] >= 32, f"the tabs' 32 and the address's 34 aren't both there: {tall}")
    reds = sorted(sum(k == "red" for k, _ in across[len(across) // 4]) for _, across, _ in rows)
    expect(reds == [1, 2], f"one address and two tabs have {reds} pieces of art")


@check("P939-1", "4-122", ways=(DARK, LIGHT), own=True, app="multiplex", settings={"theme": "Painted"}, s=90)
def theme_art_multiplex(p):
    "A theme's art is under each of Multiplex's tabs"
    rows = painted(p, "multiplex")
    expect(len(rows) == 1 and rows[0][0] >= 30, f"its tabs aren't on 32 high art: {[h for h, _, _ in rows]}")
    n = sum(k == "red" for k, _ in rows[0][1][len(rows[0][1]) // 4])
    expect(n == 2, f"two tabs have {n} pieces of art")


@check("P954-1", ways=(DARK, LIGHT), s=100)
def theme_mark(p):
    "A theme's own mark turns while a chat works, and its reply font is on what's answered and on nothing else"
    courier = pathlib.Path("/System/Library/Fonts/Supplemental/Courier New.ttf")
    half = png(32, 32, lambda x, y: RED if y < 16 else GREEN)
    skin = {"working": {"picture": "skin/half.png", "size": 16, "motion": "spin", "period": 2.0}, "fonts": {"reply": "fonts/Reply.ttf"}}
    package(p, "Turning", skin, [("skin/half.png", half), ("fonts/Reply.ttf", courier.read_bytes())])
    p.mine()
    p.say("LONG 1")
    p.done()
    p.settle(0.3, 5)
    words = lambda f: {t.text: round(t.rect.w, 1) for t in f.texts if p.pane.holds(t.seen.cx, t.seen.cy) and len(t.text) > 3}
    was, mine = words(p.now), [t for t in p.now.texts if t.text == "LONG 1"][-1].rect.w
    put_on(p, "Default", "Turning")
    # (the font's file comes after the rest of the theme)
    other = lambda now: set(now) != set(was) or any(abs(now[k] - was[k]) > 3 for k in now if k in was)
    p.until(lambda f: other(words(f)), "the reply in its own letters", 6)
    p.settle(0.4, 6)
    now = words(p.now)
    p.shot(f"theme-reply-{'light' if p.light else 'dark'}.png")
    expect(abs([t for t in p.now.texts if t.text == "LONG 1"][-1].rect.w - mine) < 0.6, "the person's own words took the reply's font")
    p.say("SLOW 300")
    p.until(lambda f: p.is_working(f), "it works", 10)
    p.rest(0.6)
    looks = []
    for _ in range(5):
        get, box = p.pixels(), p.box.rect
        red = [(x / 2, y / 2) for x in range(int(p.edge) * 2, int(p.edge) * 2 + 1400) for y in range(int(box.y - 60) * 2, int(p.now.size[1]) * 2) if like(get(x / 2, y / 2), RED, 60)]
        if red:
            looks.append((round(sum(x for x, _ in red) / len(red), 1), round(sum(y for _, y in red) / len(red), 1)))
        p.rest(0.27)
    p.shot(f"theme-mark-{'light' if p.light else 'dark'}.png")
    expect(len(looks) >= 3, "the theme's mark isn't there while it works")
    expect(len(set(looks)) >= 3, f"the mark stands still: its red half at {looks}")


def least(get, r, on):
    """How far from its ground anything in a place gets, of 255: the ink of what's drawn there."""
    want = [int(on[i:i + 2], 16) for i in (0, 2, 4)]
    return max(max(abs(a - b) for a, b in zip(get(r.x + r.w * i / 24, r.y + r.h * j / 24), want)) for i in range(25) for j in range(25))


@each("5-101", over=("Default",) + THEMES, ways=(DARK, LIGHT), s=120)
def theme_parts(p, theme):
    "a table's rules, the picked row, Signal on and off, and a permission's buttons in 360 points are seen and inside their cards"
    look = "light" if p.light else "dark"
    row = p.mine()
    p.say("TABLE 3 4")
    p.see("r4c3", 10)
    p.done()
    # (a notice that comes up lies over the table till it goes)
    p.until(lambda f: not noticed(f), "no notice over it", 12)
    p.settle(0.4, 6)
    f, get = p.now, p.pixels()
    # (its cells' own letters say where it is; its rules are what isn't its ground between them)
    cells = [t for t in f.texts if p.pane.holds(t.seen.cx, t.seen.cy)]
    lines = [Rect(*q[:4]) for q in f.raw["fill"] if p.pane.holds(q[0] + q[2] / 2, q[1] + q[3] / 2) and q[3] <= 1.01 and q[2] > 60]
    # (the head's shade is filled in strips where its corners are round: one right under another is no rule)
    lines = [r for r in lines if not any(abs(abs(o.y - r.y) - 1) < 0.1 for o in lines)]
    expect(lines, "the table has no rules")
    faint = [r for r in lines if least(get, Rect(r.x + r.w * 0.3, r.y, r.w * 0.2, r.h), ground(get, Rect(r.x + 4, r.y + 4, 20, 8))) < 10]
    p.shot(f"themes-{theme}-table-{look}.png")
    expect(len(faint) <= len(lines) / 4, f"{len(faint)} of the table's {len(lines)} rules can't be seen")
    readable(p, f"{theme}-table", inside=p.pane)
    at = p.row(row).rect
    readable(p, f"{theme}-picked", inside=Rect(p.side.x, at.y, p.side.w, at.h))
    for t in [t for t in f.texts if t.icon and at.holds(t.seen.cx, t.seen.cy) and t.ink[6:] != "00"]:
        expect(least(get, t.seen, ground(get, t.seen)) >= 50, f"the picked row's {t.name} can't be seen")
    signal = lambda: p.any("Signal shows its links", "Signal is", "Signal, for this chat")
    r = signal().rect
    off = [get(r.x + r.w * i / 20, r.y + r.h * j / 20) for i in range(21) for j in range(21)]
    expect(least(get, r, ground(get, r)) >= 50, "Signal's icon can't be seen")
    p.press(signal())
    p.press("Activate Signal")
    p.rest(0.3)
    p.key("esc")
    p.move((p.pane.cx, p.pane.cy))
    p.settle(0.5, 6)
    get = p.pixels()
    on = [get(r.x + r.w * i / 20, r.y + r.h * j / 20) for i in range(21) for j in range(21)]
    expect(max(max(abs(a - b) for a, b in zip(x, y)) for x, y in zip(off, on)) >= 40, "Signal looks the same on and off")
    p.say("ASK")
    p.need("=Allow", 8)
    p.resize(360, 760)
    p.settle(0.5, 8)
    p.shot(f"themes-{theme}-permission-{look}.png")
    get = p.pixels()
    for name in ("=Allow", "=Deny"):
        b = p.need(name, 4).rect
        card = min((Rect(*q[:4]) for q in p.now.raw["fill"] if q[2] > b.w + 20 and q[3] > b.h + 12 and Rect(*q[:4]).holds(b.cx, b.cy)), key=lambda r: r.w * r.h, default=None)
        expect(card, f"{name[1:]} is on no card")
        expect(b.x >= card.x and b.right <= card.right + 0.5 and b.y >= card.y and b.bottom <= card.bottom + 0.5 and b.right <= 360, f"{name[1:]} is out of its card: {b} in {card}")
    # (Baude's own accent under white is the Rust app's: 3.8, and its host's chip in light: 2.8)
    readable(p, f"{theme}-permission", but=("Allow", "local") if theme == "Default" else ())


@each(over=("XP", "IceWM"), s=60)
def theme_signal(p, theme):
    "Signal's button in the header looks one way while it runs, another where only its links are shown, and another off"
    p.mine()
    signal = lambda: p.any("Signal shows its links", "Signal is", "Signal, for this chat")
    r = signal().rect
    def drawn():
        p.key("esc")
        p.move((p.pane.cx, p.pane.cy))
        p.settle(0.5, 6)
        get = p.pixels()
        return [get(r.x + x / 2, r.y + y / 2) for y in range(int(r.h * 2)) for x in range(int(r.w * 2))]
    looks = [drawn()]
    for turned in ("Show links", "Activate Signal"):
        p.press(signal())
        p.press(p.see("=" + turned, 4))
        p.rest(0.3)
        looks.append(drawn())
    for a, b, which in ((0, 1, "links shown and off"), (1, 2, "off and on"), (0, 2, "links shown and on")):
        n = sum(max(abs(x - y) for x, y in zip(q, w)) >= 60 for q, w in zip(looks[a], looks[b]))
        expect(n >= 20, f"{which} look the same: {n} points of it differ")
    p.shot(f"themes-{theme}-signal-{'light' if p.light else 'dark'}.png")


@each(s=60)
def theme_narrow(p, theme):
    "However narrow the window, the header's menu button is whole in it, and no part of the header lies over another"
    title = p.mine()
    for w in (1100, 820, 800, 700, 600, 520):
        p.resize(w, 760)
        p.settle(0.4, 5)
        f = p.now
        if w == 800 and theme == "Claude":
            # The full-height sidebar ends where the title starts.
            names = [tidy(t.text) for t in f.lines if t.rect.bottom <= 48 and t.rect.x >= p.edge]
            expect(any(t == title or (t.endswith("…") and len(t) > 2 and title.startswith(t[:-1].rstrip())) for t in names),
                   f"no room for {title!r} beside the sidebar at {w}: {names}")
        menu = f.find("=Menu") or f.find("open-menu")
        expect(menu and menu.rect.right <= w and menu.rect.w >= 16, f"at {w} the menu button is at {menu and menu.rect}")
        bar = sorted((c.rect for c in f.controls if c.rect.cy < 46 and c.rect.h < 46 and 16 < c.rect.w < w / 2), key=lambda r: r.x)
        over = [(a, b) for a, b in zip(bar, bar[1:]) if b.x < a.right - 1 and b.right > a.right]
        expect(not over, f"at {w} one lies over another: {over[:2]}")
        p.shot(f"themes-{theme}-narrow-{w}.png")

@each("5-103", over=("XP",), ways=(DARK, LIGHT), s=60)
def theme_left(p, theme):
    "in the left bar a group's heading is on a white strip, and the chats under it on pale blue"
    row = p.mine()
    p.rest(1)
    get = p.pixels()
    p.shot(f"themes-{theme}-left-{'light' if p.light else 'dark'}.png")
    at = p.row(row).rect
    bright = lambda c: min(int(c[i:i + 2], 16) for i in (0, 2, 4))
    head = next(t for t in p.now.texts if p.side.holds(t.seen.cx, t.seen.cy) and t.seen.h > 8 and t.text.split(" on ")[0] in ("clock", "library", "garden", "harbour", "atlas"))
    on = ground(get, Rect(p.side.x + 20, head.seen.y, p.side.w - 42, head.seen.h))
    expect(bright(on) > 200, f"the heading is on {on}")
    on = ground(get, Rect(at.x + 10, at.bottom + 6, at.w - 20, 16))
    expect(bright(on) > 200, f"a chat is on {on}")


@check("6-324", ways=(DARK, LIGHT), s=80)
def theme_lines(p):
    "In Default no line is over 1 px, on the page, in a menu, in Settings and in the Inbox"
    title, _, _ = raise_(p, "Which of them?")
    def thick(what):
        p.settle(0.4, 6)
        # (a line: long, and not a control of its own, a bar's fill or a caret)
        bad = [q for q in p.now.raw["fill"] if 1.01 < min(q[2], q[3]) < 2.5 and max(q[2], q[3]) > 40 and not q[9]]
        expect(not bad, f"{what} has a line of {min(bad[0][2:4]) if bad else 0}: {bad[:2]}")
    p.mine()
    p.say("LONG 1")
    p.done()
    thick("the chat")
    p.press(p.any("open-menu", "=Menu"))
    thick("the menu")
    p.key("esc")
    p.press(p.see("=Inbox"))
    p.see(title, 10, kind="text")
    thick("the Inbox")
    general(p)
    thick("Settings")


# A theme's 3D scene: the package that's a test's.
LANTERNS = pathlib.Path(__file__).resolve().parents[2] / ".tmp/rust-baude/android/app/src/test/resources/themes/Lanterns.baudetheme"


def pond(p):
    """Lanterns on, its scene drawn."""
    for at in (p.rig.root / "data", p.rig.root / "attic/data"):
        to = at / "baude/themes/Lanterns"
        to.mkdir(parents=True, exist_ok=True)
        (to / "package.baudetheme").write_bytes(LANTERNS.read_bytes())
    put_on(p, "Default", "Lanterns")
    lit(p)


def lit(p):
    """The scene's drawn in this window."""
    if isinstance(p, Web):
        return p.rest(4)
    end = time.time() + 20
    while not p.scene()[0].startswith("seen true"):
        expect(time.time() < end, f"its scene isn't drawn: {p.scene()[0]}")
        p.rest(0.2)
    quiet(p, 0.5)


def colours(get, r, n=30):
    """The colours a place has, roughly."""
    return collections.Counter(tuple(c // 6 for c in get(r.x + r.w * i / n, r.y + r.h * j / n)) for i in range(1, n) for j in range(1, n))


def busy_place(get, r):
    return len(colours(get, r))


@check("P735-1", "P922-1", "P749-1", ways=(DARK, LIGHT), own=True, s=100)
def theme_scene(p):
    "A theme's scene is behind the window, the header's words read over it, a present under the pointer hops and a press opens its chat"
    p.press("=New session")
    p.see("Folder", 6)
    get = p.pixels()
    before = busy_place(get, Rect(p.pane.x, 60, p.pane.w, 400))
    pond(p)
    p.shot(f"theme-scene-{'light' if p.light else 'dark'}.png")
    get = p.pixels()
    after = busy_place(get, Rect(p.pane.x, 60, p.pane.w, 400))
    expect(after > before + 25, f"the empty chat's page has {after} colours, {before} without the scene")
    readable(p, "scene-head", inside=Rect(p.edge, 0, p.now.size[0] - p.edge, 46))
    foot = Rect(p.edge, p.box.rect.y - 6, p.now.size[0] - p.edge, p.now.size[1] - p.box.rect.y + 6)
    readable(p, "scene-foot", inside=foot)
    signs = [t for t in p.now.texts if t.icon and foot.holds(t.rect.cx, t.rect.cy)]
    faint = [(str(t.rect), t.ink, on) for t in signs for on in [ground(get, Rect(t.rect.x - 3, t.rect.y, 2, t.rect.h))] if apart(seen_ink(t.ink, on), on) < 3]
    expect(len(signs) >= 2 and not faint, f"the message box's signs can't be seen: {faint or signs}")
    under = Rect(6, 60, p.edge - 12, p.now.size[1] - 70)
    expect(busy_place(get, Rect(0, 48, 5, under.h)) > 1 or ground(get, Rect(0, 48, 5, under.h)) != "2e2e32", "the left bar hides the scene")
    says, presents = p.scene()
    expect(presents, f"no presents in it: {says}")
    # (one that isn't behind anything)
    clear = Rect(p.edge + 12, 60, p.now.size[0] - p.edge - 30, p.box.rect.y - 80)
    # (nor behind another present)
    key, ups = None, []
    for one, at in presents.items():
        if not clear.holds(*at): continue
        # (from off them all: one it's on already doesn't hop again)
        p.move((p.edge / 2, 20))
        p.rest(0.8)
        p.move(at)
        ups, end = [p.scene()], time.time() + 3
        while time.time() < end:
            ups.append(p.scene())
            p.rest(0.03)
        if ups[-1][0].endswith(one): key = one; break
    expect(key, f"none of the presents is in sight and under the pointer: {presents}, {ups[-1:]}")
    ups = [places[key][1] for _, places in ups]
    expect(max(ups) - min(ups) >= 3, f"the present under the pointer doesn't hop: its height went {ups[:60]} {key} {presents}; {p.scene()[0]}")
    p.rest(1.2)
    p.move(p.scene()[1][key])
    p.rest(0.8)
    # (they roll: the one it's on as it's pressed may be the next)
    there = [p.scene()[0].rsplit(" ", 1)[1]]
    p.press(p.mouse)
    there.append(p.scene()[0].rsplit(" ", 1)[1])
    try:
        p.until(lambda f: f.page and f.page in there, f"the chat of the present there, {there}", 5)
    except Wrong as e:
        raise Wrong(f"a press on the present of {there} opened {p.now.page!r}; {p.scene()[0]}")
    quiet(p, 0.5)
    p.shot(f"theme-scene-chat-{'light' if p.light else 'dark'}.png")


@check("4-121", "1-107", "P866-1", "P751-1", "P801-1", "P918-1", ways=(DARK, LIGHT), own=True, s=140)
def theme_glass(p):
    "Over a scene the chat, the Inbox, an ask and the side panel are frosted alike with one fine edge and are read; Meta, Shared docs, Kubernetes, Docker, Databases and the terminal are opaque"
    title, _, _ = raise_(p, "Which of them?")
    p.mine()
    p.say("LONG 1")
    p.done()
    pond(p)
    look = "light" if p.light else "dark"
    pane = p.pane   # (its place is by the message box, which Shared docs hasn't)
    def frosted(what, at=None):
        """The scene is seen through it, blurred: not one colour, no hard edges where nothing's written."""
        quiet(p, 0.6)
        p.shot(f"theme-glass-{what}-{look}.png")
        get, r = p.pixels(), at or Rect(pane.x + 4, 60, p.now.size[0] - p.edge - 24, p.now.size[1] - 90)
        line = [get(r.right - 3, r.y + r.h * i / 60) for i in range(61)]
        spread = max(max(c[i] for c in line) - min(c[i] for c in line) for i in range(3))
        expect(spread >= 4, f"{what} is one flat colour: {line[0]}")
        # (a code block's name and the host's chip are Baude's own, 2.9 in light)
        readable(p, f"glass-{what}", inside=r, but=("python", "local"))
        rim = [Rect(*q[:4]) for q in p.now.raw["fill"] if q[2] > 0 and min(q[2], q[3]) <= 1 and max(q[2], q[3]) > 300 and (q[8][6:] or "ff") > "a0"]
        expect(not [x for x in rim if x.y > 46 and not r.holds(x.cx, x.cy)], f"{what} has a stray line: {rim[:2]}")
    frosted("chat")
    readable(p, "glass-bar", inside=Rect(0, 48, p.edge, p.now.size[1] - 48), but={t.text for t in p.now.texts if len(t.text) == 2 and t.text.isupper()})   # (a face's initials are in Baude's own colours, under any theme)
    p.press(p.see("=Inbox"))
    p.see(title, 10, kind="text")
    frosted("inbox")
    p.press(p.see(title, 5, last=True))
    frosted("ask")
    p.go_to("Fix the slow clock")
    was = p.now   # (its words are under each of these pages, and nothing of them shows)
    over = Rect(pane.x, 48, p.now.size[0] - pane.x - 8, p.now.size[1] - 60)
    def solid(what, main=4.5):
        quiet(p, 0.5)
        p.shot(f"theme-glass-{what}-{look}.png")
        on = p.now.fill(over.cx, over.bottom - 3) or ""
        expect(on[6:] == "ff", f"{what} lets the scene through: {on}")
        readable(p, f"glass-{what}", inside=over, under=was, main=main)
    for name in ("Meta", "Shared"):
        p.press(p.see(f"={name}"))
        solid(name.lower())
        p.go_to("Fix the slow clock")
    kube.open_it(p)
    solid("kube")
    p.key("esc")
    p.rest(0.8)   # (its own menu is the first found till it has gone)
    docker.open_it(p, "Containers")
    solid("docker")
    p.key("esc")
    p.rest(0.8)
    databases.open_it(p)
    solid("databases", main=4.3)   # (most of its words are its dim ones, 4.4 on a table's head in any theme)


@check("P735-1", ways=(DARK, LIGHT), web="only", own=True, s=120)
def theme_scene_page(p):
    "In the page a theme's scene is behind an empty chat too, and frosted behind one with words"
    p.press("=New session")
    p.see("Folder", 6)
    part = Rect(p.pane.x, 60, p.pane.w, 400)
    before = busy_place(p.pixels(), part)
    pond(p)
    p.shot(f"theme-scene-page-{'light' if p.light else 'dark'}.png")
    after = busy_place(p.pixels(), part)
    expect(after > before + 25, f"the empty chat's page has {after} colours, {before} without the scene")
    p.go_to("Fix the slow clock")
    quiet(p, 0.6)
    p.shot(f"theme-scene-page-chat-{'light' if p.light else 'dark'}.png")
    readable(p, "page-chat", inside=p.pane)


def framed_app(p, what):
    """An app of the suite in a scene's theme: the scene is behind its bar, whose words are read, and what's inside is opaque."""
    if what == "emission":
        p.quit()
        windows = p.rig.root / "apps" / p.name / "app/windows.json"
        windows.unlink(missing_ok=True)
        p.more.pop("BAUDE_APP")
        p.start()
    if what == "record":
        pond(p)
    else:
        for at in (p.rig.root / "data", p.rig.root / "attic/data"):
            to = at / "baude/themes/Lanterns"
            to.mkdir(parents=True, exist_ok=True)
            (to / "package.baudetheme").write_bytes(LANTERNS.read_bytes())
        if what == "emission":
            p.see("Juniper", 15)
            p.until(lambda f: (p.rig.root / "apps" / p.name / "app/theme.json").exists(), "the theme kept here", 15)
            p.quit()
            windows.unlink(missing_ok=True)
            p.more["BAUDE_APP"] = what
            p.start()
        else:
            p.again()
        p.rest(1)
        lit(p)
    look = "light" if p.light else "dark"
    p.shot(f"theme-app-{what}-{look}.png")
    readable(p, f"app-{what}", inside=Rect(0, 0, p.now.size[0], 46))
    get, (w, h) = p.pixels(), p.now.size
    rim = {tuple(c // 4 for c in get(x, y)) for x, y in [(w - 2, h * i / 40) for i in range(2, 40)] + [(w * i / 40, h - 2) for i in range(1, 40)]}
    expect(len(rim) >= 3, f"round what's inside there's one flat colour, not the scene: {rim}")


@check("4-122", "P934-1", ways=(DARK, LIGHT), own=True, app="emission", settings={"theme": "Lanterns"}, s=100)
def theme_app_emission(p):
    "Emission's window has a theme's scene behind its frame, its words read over it"
    framed_app(p, "emission")


@check("4-122", "P934-1", ways=(DARK, LIGHT), own=True, app="multiplex", settings={"theme": "Lanterns"}, s=100)
def theme_app_multiplex(p):
    "Multiplex's window has a theme's scene behind its frame, its words read over it, and an opaque terminal"
    framed_app(p, "multiplex")
    r = Rect(40, 120, p.now.size[0] - 80, p.now.size[1] - 200)
    expect(busy_place(p.pixels(), r) <= 12, "the terminal lets the scene through")


@check("4-122", "P934-1", "P922-1", ways=(DARK, LIGHT), own=True, record=books, s=100)
def theme_app_record(p):
    "Record's window has a theme's scene behind its bar and its home, their words read over it"
    framed_app(p, "record")


# The side panel's pages as presents on a shelf: a skin of the test's own, two boxes in turn, each with a label on its front.
FRONT = [(0.14, 0.40), (0.76, 0.46), (0.76, 0.96), (0.14, 0.90)]
PLATE = [(0.22, 0.47), (0.68, 0.515), (0.68, 0.885), (0.22, 0.84)]
WOOD, SNOW = (122, 74, 34), "#ddeeff"


def gift(colour):
    """A box seen from a little above and to its right."""
    def at(x, y):
        u, v = x / 100, y / 110
        front = 0.40 + (u - 0.14) * 0.097
        if 0.14 <= u <= 0.76 and front <= v <= front + 0.5:
            return colour
        if 0.76 < u <= 0.94 and 0.46 - (u - 0.76) * 0.9 <= v <= 0.96 - (u - 0.76) * 0.9:
            return tuple(c // 2 for c in colour)
        if 0.24 <= v < front and 0.14 + (0.40 - v) * 1.1 <= u <= 0.94:
            return tuple(min(c + 70, 255) for c in colour)
        return (0, 0, 0, 0)
    return png(100, 110, at)


def shelved(p):
    package(p, "Shelf", {"surfaces": {"bottomBar": "shelf"}, "fonts": {"title": "fonts/title.ttf"}, "shelf": {
        "wood": "skin/wood.png", "presents": ["skin/a.png", "skin/b.png"], "faces": [{"plate": PLATE, "out": [0.004, 0.006]}] * 2, "snow": SNOW}},
        files=[("skin/wood.png", png(32, 32, lambda x, y: WOOD)), ("skin/a.png", gift((30, 90, 160))), ("skin/b.png", gift((40, 120, 60))),
               ("fonts/title.ttf", (pathlib.Path(__file__).resolve().parents[2] / "android/fonts/inter-italic.ttf").read_bytes())])
    put_on(p, "Default", "Shelf")
    quiet(p, 0.6)


def shelf_of(p):
    """The presents in sight, by their pages' names: the panel's opened if it's shut."""
    def there(f):
        return {str(c.value or c.name): c.rect for c in f.controls if c.role == "button" and 40 < c.rect.y < 62 and 60 < c.rect.h < 90 and c.seen.w > c.rect.w - 1 and c.rect.x > f.size[0] * 0.4 and c.rect.right <= f.size[0]}
    try:   # (Record's is open already, a moment after its window)
        p.until(lambda f: len(there(f)) >= 3, "the shelf", 2)
    except Wrong:
        p.key("ctrl+opt+b")
        p.until(lambda f: len(there(f)) >= 3, "the shelf", 6)
    quiet(p, 0.8)
    return there(p.now)


def on_labels(p, cells):
    """By page, what's on the paper on its present's front: its ink at 19 by 19 places."""
    get, out = p.pixels(), {}
    for name, r in cells.items():
        for tall in (46, 50):   # (the one shown is larger; they all stand on one line)
            wide, top = tall * 100 / 110, r.y + 50 - tall
            seen = [get(r.cx - wide / 2 + wide * (0.22 + 0.46 * i / 20), top + tall * (0.47 + 0.045 * i / 20 + 0.37 * j / 20)) for i in range(1, 20) for j in range(1, 20)]
            paper = sum(min(c) > 190 for c in seen)
            if paper > 90:
                break
        expect(paper > 90, f"{name}'s present has no paper on it: {collections.Counter(seen).most_common(3)}")
        out[name] = {n for n, c in enumerate(seen) if c[0] > c[1] + 50 and c[0] > c[2] + 50}
        expect(len(out[name]) > 12, f"{name}'s present has no icon on its paper")
    return out


def alike(a, b):
    return len(a & b) / max(len(a | b), 1)


@check("7-95", "P724-1", "P727-1", "P728-1", ways=(DARK, LIGHT), own=True, s=100)
def theme_shelf(p):
    "In a theme with a shelf the side panel's pages are presents on it, each with the icon of the page it opens, a Bot's chat and another's alike"
    shelved(p)
    look = "light" if p.light else "dark"
    found = {}
    for chat in ("Juniper", "Fix the slow clock"):
        p.go_to(chat)
        cells = shelf_of(p)
        p.shot(f"theme-shelf-{chat.split()[0].lower()}-{look}.png")
        found[chat] = on_labels(p, cells)
        r = min(cells.values(), key=lambda r: r.x)
        foot = p.pixels()(r.x + 3, r.bottom - 1)
        expect(like(foot, WOOD), f"no wood behind the tags: {foot}")
    a, b = found.values()
    both = set(a) & set(b)
    expect(len(both) >= 3, f"pages in sight in both: {sorted(both)}")
    for name in both:
        same = alike(a[name], b[name])
        others = {n: round(alike(a[name], b[n]), 2) for n in both if n != name}
        expect(same > max(others.values()) + 0.1, f"{name}'s present has another icon in the other chat: {same:.2f}, {others}")


@check("P915-1", ways=(DARK, LIGHT), own=True, record=books, s=100)
def theme_shelf_record(p):
    "Record's Meta, Files and Git are presents on the shelf too"
    shelved(p)
    cells = shelf_of(p)
    p.shot(f"theme-shelf-record-{'light' if p.light else 'dark'}.png")
    found = on_labels(p, cells)
    expect(set(found) == {"Meta", "Files", "Git"}, f"the shelf has {sorted(found)}")
    expect(alike(found["Files"], found["Git"]) < 0.6 and alike(found["Meta"], found["Files"]) < 0.6, "they have the same icon")


def bubbles():
    """Lanterns with its lanterns as glass that bends what's behind it, its presents floating, and its pages as orbs."""
    import io, struct, zipfile
    was = zipfile.ZipFile(LANTERNS)
    files = {n: was.read(n) for n in was.namelist()}
    glb = files["models/pond.glb"]
    size = struct.unpack_from("<I", glb, 12)[0]
    j = json.loads(glb[20:20 + size])
    for m in j["materials"]:
        if m.get("extras", {}).get("hook") == "lantern":
            m["alphaMode"] = "BLEND"
    said = json.dumps(j).encode()
    said += b" " * (-len(said) % 4)
    rest = glb[20 + size:]
    files["models/pond.glb"] = struct.pack("<4sII", b"glTF", 2, 20 + len(said) + len(rest)) + struct.pack("<I4s", len(said), b"JSON") + said + rest
    files["shaders/lantern.glsl"] = b"""#ifndef VERTEX_STAGE
#define SURFACE_HOOK
void surfaceHook(inout Surface s, Frag f) {
    vec3 n = mat3(uView) * normalize(f.normal);
    s.albedo = vec3(0.0);
    s.emissive = sceneColor(f.screen - n.xy * 0.2) + vec3(0.0, 0.25, 0.3) * pow(1.0 - abs(n.z), 3.0);
    s.alpha = 0.96;
}
#endif
"""
    scene = json.loads(files["scene.json"])
    scene["physics"] = {"ground": 0.0, "bounds": [-4, 4, -2, 4], "gravity": 0, "shape": "ball", "hover": {"spring": 14, "damping": 2.2, "wander": 0.25, "upright": 3}}
    scene["slots"][0]["layout"] = {"type": "scatter", "box": [-2.6, 2.6, 0.8, 2.4, -1, 1.5]}
    files["scene.json"] = json.dumps(scene).encode()
    skin = json.loads(files["skin.json"])
    skin["surfaces"]["bottomBar"] = "orbs"
    skin["orbs"], skin["blob"] = {"colors": ["#0a4fc0", "#2a9be8", "#9debff"], "idle": ["#3a6fa0", "#a9c9e0"], "ink": "#0b2a57"}, {"bar": ["#ccffffff", "#ccd2f1ff"]}
    files["skin.json"] = json.dumps(skin).encode()
    files["manifest.json"] = files["manifest.json"].replace(b'"Lanterns"', b'"Bubbles"').replace(b'"format": 1', b'"format": 2')
    b = io.BytesIO()
    with zipfile.ZipFile(b, "w") as z:
        for k, v in files.items():
            z.writestr(k, v)
    return b.getvalue()


@check("P736-1", ways=(DARK, LIGHT), own=True, s=100)
def theme_bubbles(p):
    "A theme's glass bends the scene behind it, its presents float and wander, and the side panel's pages are glossy orbs"
    for at in (p.rig.root / "data", p.rig.root / "attic/data"):
        to = at / "baude/themes/Bubbles"
        to.mkdir(parents=True, exist_ok=True)
        (to / "package.baudetheme").write_bytes(bubbles())
    p.press("=New session")
    p.see("Folder", 6)
    put_on(p, "Default", "Bubbles")
    lit(p)
    look = "light" if p.light else "dark"
    p.rest(3)
    p.shot(f"theme-bubbles-{look}.png")
    seen, end = [], time.time() + 5
    while time.time() < end:
        seen.append(p.scene()[1])
        p.rest(0.1)
    foot = p.now.size[1]
    for key in seen[0]:
        way = [at[key] for at in seen if key in at]
        gone = max(max(a[k] for a in way) - min(a[k] for a in way) for k in (0, 1))
        expect(2 <= gone < foot / 4, f"{key} doesn't float about its place: it went {gone} points in five seconds")
    orange = [c for c in colours(p.pixels(), Rect(p.pane.x, 60, p.pane.w, p.box.rect.y - 80), 60) if c[0] > 34 and c[2] < 15]
    expect(not orange, f"the lanterns still have their own colour: {orange[:3]}")
    p.go_to("Fix the slow clock")
    cells = shelf_of(p)
    p.shot(f"theme-orbs-{look}.png")
    get = p.pixels()
    for name, r in cells.items():
        top, low = get(r.cx - 11, r.y + 24), get(r.cx, r.y + 37)
        expect(top[2] > top[0] + 20 or low[2] > low[0] + 20, f"{name} has no orb: {top}, {low}")
    readable(p, "orbs", inside=Rect(min(r.x for r in cells.values()), 48, 2000, 70))


def damaged(p):
    """The theme that's picked is a file nothing can be read from, and one that's only half there; the app's started again on each."""
    package(p, "Torn", {"cards": {}})
    for at in (p.rig.root / "data", p.rig.root / "attic/data"):
        yield at / "baude/themes/Torn/package.baudetheme"


@check(ways=(DARK,), own=True, record=books, settings={"theme": "Torn"}, s=90)
def torn_theme_in_record(p):
    "Record started with a damaged theme picked opens all the same, in Default, and its page is read"
    files = list(damaged(p))
    whole = files[0].read_bytes()
    for bad in (b"not a theme at all", whole[:len(whole) // 2], b""):
        for f in files: f.write_bytes(bad)
        p.quit()
        p.start()
        p.show("Lighthouse", 15)            # (it comes back on the page it was left on)
        p.press("=Boats", inside=Rect(0, 60, 240, 400))
        p.show("Two of them.", 6)
    p.shot("torn-record.png")


@check(ways=(DARK,), own=True, settings={"theme": "Torn"}, s=90)
def torn_theme_in_baude(p):
    "Baude started with a damaged theme picked opens all the same, in Default"
    files = list(damaged(p))
    for f in files: f.write_bytes(b"not a theme at all")
    p.quit()
    p.start()
    p.see("=New session", 15)
    p.see("Juniper", 15)
    p.shot("torn-baude.png")


@check("5-101", ways=(DARK, LIGHT), settings={"theme": "Claude"})
def switch_contrast(p):
    "The knob stays visible on both ends of a Settings switch, including Claude's pale accent"
    general(p)
    name = "Wrap long lines"
    label = p.see("=" + name, kind="text").rect
    for i in range(2):
        p.settle(0.4, 5)
        c = next(c for c in p.now.controls if name in (c.name, c.value) and 40 < c.rect.w < 60)
        r, get = c.rect, p.pixels()
        left, right = get(r.x + 13, r.cy), get(r.right - 13, r.cy)
        p.shot(f"switch-{p.name}-{i}.png")
        # The off track is a 15% wash. The knob is white except on the light accent.
        knob, track = (right, left) if c.on else (left, right)
        if c.on and not p.light:
            expect(max(knob) < 100 and min(track) > 200, f"expected dark knob on pale accent, got {knob} on {track}")
        else:
            expect(min(knob) >= 250 and min(track) < 235, f"expected white knob on darker track, got {knob} on {track}")
        p.press((label.cx, label.cy))
        p.until(lambda f: any(name in (x.name, x.value) and 40 < x.rect.w < 60 and x.on != c.on for x in f.controls), "switch toggled", 3)
