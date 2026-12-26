"""The window round its pages: menus held and let go, the title, the gutters, back and forward, dialogs, tips, notices, several windows."""
import os
from checks import *
import signal      # (after the star: proven.py says why)

SECOND = "Fix the slow clock"
HEADER = {"model": (("Opus 5.6", "claude-opus"), "Sonnet 5.5"), "effort": (("High effort", "Thinking effort"), "Low effort"), "mode": (("Manual", "Permission mode"), "Accept edits")}


def well(p, f=None):
    """The middle of the window, inside its border."""
    f = f or p.now
    # (the side panel beside it may be the wider)
    all = [c.rect for c in f.controls if c.role == "group" and c.rect.y >= 40 and c.rect.h > f.size[1] * 0.6 and c.rect.w > 100]
    left = [r for r in all if r.x < p.edge + 12]
    return max((r for r in left or all), key=lambda r: r.w * r.h)


def words_in(p):
    """What's in the message box, wherever the left bar leaves it."""
    fields = [c for c in p.now.controls if c.role == "field" and c.rect.y > p.now.size[1] * 0.5]
    return max(fields, key=lambda c: c.rect.bottom).value if fields else None


def cut_to(said, whole):
    """Whether that's what is said, in full or as much of it as there's room for."""
    return whole in said or said.endswith("…") and len(said) > 3 and whole.startswith(said[:-1].rstrip())


@check("1-16", "6-102", "6-103", web=True)
def held(p):
    "A menu's open as the button goes down; let go over an item it's picked, let go beside it nothing is"
    p.go_to(SECOND)
    for what, (button, item) in HEADER.items():
        b = p.any(*button)
        p.grab(b)
        row = p.until(lambda f: f.find(item), f"{what} open before it's let go", 1.5)
        p.move((row.rect.cx, row.rect.cy), steps=6)
        p.rest(0.4)                         # (let go sooner it's a plain press, which leaves it open)
        p.drop()
        p.until(lambda f: not f.find("=Search models") and any(cut_to(l.text, item) and l.rect.y < 46 for l in f.lines), f"{item} picked in {what}", 3)
        p.rest(0.3)
    away = (p.pane.x + 40, p.pane.cy)           # (what's behind an open menu can't be found)
    b = p.any("=Menu", "Main menu")
    p.grab(b)
    p.until(lambda f: f.find("Open in Record"), "the menu open before it's let go", 1.5)
    p.move(away, steps=6)
    p.rest(0.4)
    p.drop()
    p.until(lambda f: not f.find("Open in Record"), "the menu closed as it's let go beside it", 1.5)
    p.press(p.any("=Menu", "Main menu"))
    p.rest(0.6)
    expect(p.now.find("Open in Record"), "a plain press doesn't leave the menu open")


@check("3-10", "6-122", web=True)
def menu_keeps(p):
    "The main menu is as wide as it'll ever be from its first frame, and its wheel moves nothing behind it"
    p.go_to(SECOND)
    p.scroll(p.pane, -300)
    p.rest(0.5)
    before = p.now.words(p.pane)[:200]
    w = p.watch()
    p.press(p.any("=Menu", "Main menu"))
    row = p.until(lambda f: f.find("Maximise"), "the menu", 2)
    p.rest(2.5)
    w.stop()
    seen = [r for r in (f.find("Maximise") for f in w.frames) if r]
    wide = {(round(r.rect.x), round(r.rect.w)) for r in seen}
    expect(len(wide) == 1, f"it was {sorted(wide)}")
    for _ in range(12):
        p.scroll((row.rect.cx, row.rect.cy + 60), 300)
    p.rest(0.3)
    p.key("esc")
    p.until(lambda f: not f.find("Maximise") and not f.find("Changelog"), "the menu closed", 1.5)
    p.rest(0.3)
    expect(p.now.words(p.pane)[:200] == before, "the chat behind it moved")


@check("6-110", web=True)
def title(p):
    "The chat's name is in the middle, glides as the window's sized, and is never under a button"
    p.go_to(SECOND)
    was = None
    for wide in range(1600, 780, -60):
        p.resize(wide, 700)
        p.settle(0.25)
        f = p.now
        t = next((l for l in f.lines if l.rect.bottom <= 46 and l.text[:3] == SECOND[:3]), None)
        expect(t, f"at {wide} its first three letters aren't there")
        near = [c for c in f.controls if c.role == "button" and c.rect.bottom <= 46]
        under = [c for c in near if c.rect.meets(t.rect)]
        expect(not under, f"at {wide} it's under {[tidy(c.name) for c in under]}")
        free = max(c.rect.right for c in near if c.rect.x < t.rect.x), min(c.rect.x for c in near if c.rect.x > t.rect.x)
        # (the window's middle, or where the buttons leave no room for that the middle of what they leave)
        expect(min(abs(t.rect.cx - wide / 2), abs(t.rect.cx - sum(free) / 2)) < 5, f"at {wide} its middle is {t.rect.cx:.0f}, the buttons leave {free}")
        expect(was is None or was >= t.rect.cx - 0.5, f"at {wide} it went back the other way")
        was = t.rect.cx
    # (a wide first letter, at the narrowest that has both bars' room)
    p.go_to("Working away")
    p.resize(800, 700)
    p.settle(0.25)
    p.shot("title-800.png")
    expect(any(l.rect.bottom <= 46 and l.text.startswith("Wor") for l in p.now.lines), f"at 800: {[l.text for l in p.now.lines if l.rect.bottom <= 46]}")


@check("6-110", "D-31", near=True)
def title_stands_at_start(p):
    "The app opened again, the chat's name is where it stays from the first frame, the subscription's list beside it too, also while its host is slow to say which there are"
    name = p.go_to("Fix the slow clock")
    p.need("Subscription this chat runs on", 6, inside=Rect(p.edge, 0, 2000, 48))
    p.rest(1)
    p.again()
    p.rest(0.5)
    for link in ("ok", "slow"):
        p.rig.link("near", link)
        p.again()
        try: p.rest(2)
        finally: p.rig.link("near", "ok")
        at = [(l.rect.x, [t.text for t in f.lines if t.rect.bottom < 46]) for f in list(p.frames) for l in f.lines if l.rect.bottom < 46 and l.rect.x > 150 and len(l.text) > 1 and name.startswith(l.text.rstrip("… "))]
        expect(len(at) > 1, f"its name wasn't seen ({link})")
        xs = [x for x, _ in at]
        expect(max(xs) - min(xs) < 1, f"the link {link}, its name went from {xs[0]} to {xs[-1]} over {len(xs)} frames")
        expect(all(said == at[-1][1] for _, said in at), f"the link {link}, the header first said {at[0][1]}, then {at[-1][1]}")


@check("6-109", "7-29", web=True)
def gutters(p):
    "With both bars shut the chat is 8 from the window's left, right and foot"
    p.go_to(SECOND)
    side = p.edge
    r = well(p)
    expect(abs(r.x - side) <= 1, f"beside the bar it starts at {r.x}, the bar ends at {side}")
    p.key("ctrl+b")
    p.until(lambda f: well(p, f).x < 20, "the left bar shut", 2)
    p.settle(0.3)
    r, (w, h) = well(p), p.now.size
    expect([round(r.x), round(w - r.right), round(h - r.bottom)] == [8, 8, 8], f"it's {r.x}, {w - r.right}, {h - r.bottom} from left, right and foot")


@check("6-120", web=False)
def back_and_forward(p):
    "Back twice and forward once goes through the chats shown; the box keeps its own arrows"
    names = [SECOND, "Repaint the hands", "The lamp in every language"]
    for n in names:
        p.go_to(n)
    for keys, n in (("cmd+opt+left", names[1]), ("cmd+opt+left", names[0]), ("cmd+opt+right", names[1])):
        p.key(keys)
        p.chat_shown(n, 2)
    p.press(p.box)
    p.key("cmd+a")
    p.type("lamp")
    p.key("cmd+left")
    p.type("a ")
    p.until(lambda f: p.box.value == "a lamp", "the caret moved in the box", 2)
    p.chat_shown(names[1], 1, "the page it was on")
    p.key("cmd+a")
    p.key("backspace")
    p.rest(0.6)


@check("6-120", own=True, web=False)      # (a page's Back is the browser's)
def back_past_what_is_gone(p):
    "Back opens a file's closed tab again if the file's still there, and passes over one that's gone"
    from .reading import to_top, word_at
    p.go_to("Files by their names")
    p.settle(0.4, 5)
    to_top(p)
    p.press(word_at(p, "clock.py"))
    p.until(lambda f: f.has("import time"), "the file's code", 6)
    p.go_to("Repaint the hands")
    p.middle(p.until(lambda f: f.find("clock.py", kind="control"), "its tab", 3))
    p.until(lambda f: not f.find("clock.py", kind="control"), "its tab closed", 3)
    p.key("cmd+opt+left")
    p.until(lambda f: f.has("import time"), "the file again", 5)
    p.go_to("Repaint the hands")
    p.middle(p.now.find("clock.py", kind="control"))
    p.until(lambda f: not f.find("clock.py", kind="control"), "its tab closed", 3)
    (p.rig.root / "home/projects/clock/clock.py").unlink()
    p.key("cmd+opt+left")
    p.chat_shown("Files by their names", 5)
    p.until(lambda f: not any("clock.py" in str(c.value) and c.rect.y < 80 for c in f.controls), "no tab for the file that's gone", 3)    # (the chat has a link to it too)
    p.key("cmd+opt+right")
    p.chat_shown("Repaint the hands", 5)


@check("6-124", web=True)
def left_where_it_was(p):
    "The chat and the Inbox are where they were left when they're shown again"
    p.go_to("Repaint the hands")
    p.go_to("The lamp in every language")
    for _ in range(3):
        p.scroll(p.pane, -700)
    p.settle(0.4)
    first = lambda: next(((l.text[:30], round(l.rect.y)) for l in p.read() if len(l.text) > 5), None)
    was = first()
    p.go_to("Repaint the hands")
    p.press(p.any("Inbox"))
    p.rest(0.6)
    p.go_to("The lamp in every language")
    p.settle(0.4)
    now = first()
    expect(now and now[0] == was[0] and abs(now[1] - was[1]) <= 2, f"it was {was}, it's {now}")


@check("6-121", web=True)
def modal(p):
    "A dialog has every wheel, key and Tab till it's closed"
    p.go_to(SECOND)
    p.scroll(p.pane, -300)
    p.settle(0.4)
    before = p.now.words(p.pane)[:160]
    spot = (p.pane.x + 6, p.pane.cy)
    p.key("cmd+,")
    p.any("General", "Add Subscription", s=4)
    p.settle(0.3)
    f = p.now
    room = Rect(f.size[0] * 0.02, 0, f.size[0] * 0.96, f.size[1])
    for _ in range(4):
        p.scroll(spot, 200)
    p.type("zz")
    seen = set()
    for _ in range(24):
        p.key("tab")
        p.rest(0.05)
        on = next((c for c in p.now.controls if c.id == p.now.focus), None)
        seen.add(p.now.focus)
        expect(on is None or on.rect.meets(room), f"Tab went to {on}")
    expect(len(seen) > 2, "Tab goes nowhere in it")
    p.key("esc")
    p.until(lambda f: not f.find("General") and not f.find("Add Subscription"), "it closed", 2)
    p.settle(0.4)
    expect(p.now.words(p.pane)[:160] == before, "the chat behind it moved")
    expect("zz" not in (p.box.value or ""), "the box behind it was typed in")


@check("6-139", web=True)
def notices(p):
    "Each notice is there once, the newest in the last one's place, clear of the message box"
    p.go_to(SECOND)
    p.press(p.box)
    w = p.watch()
    note = None
    for want in ("110%", "120%", "130%"):
        p.key("cmd+=")
        note = p.until(lambda f: next((l for l in reversed(f.lines) if want in l.text), None), want, 2)
    w.stop()
    for f in w.frames:
        n = [t for t in ("110%", "120%", "130%") if f.has(t)]
        expect(len(n) <= 1, f"{n} at once")
    expect(not note.rect.meets(p.box.rect), "it covers the box")
    p.lack("130%", 6)
    p.key("cmd+0")


@check("1-17", web=True)
def meta_key(p):
    "Control+M shows Meta with its box ready, and again gives the chat's box its keys back"
    a = p.mine()
    p.press(p.box)
    p.type("before ")
    p.key("ctrl+m")
    p.rest(0.8)
    p.type("to meta")
    p.show("to meta", 3)
    expect("to meta" not in " ".join(l.text for l in p.now.lines if "before" in l.text), "the chat's box got it")
    p.key("cmd+a")
    p.key("backspace")
    p.key("ctrl+m")
    p.rest(0.8)
    p.type("after")
    p.until(lambda f: p.box.value == "before after", "the chat's box typed in again", 3)


@check("6-133", ways=(DARK,), web=True)
def tips(p):
    "A tip is off the button it names, inside the window, and goes as the pointer leaves"
    p.go_to(SECOND)
    size = p.now.size
    for b in [c for c in p.now.controls if c.role == "button" and c.rect.bottom <= 46 and c.rect.w > 2]:       # (not what keeps the keys, a point in the corner)
        p.move((p.pane.cx, p.pane.cy))
        p.rest(0.25)
        base = {(l.text, round(l.rect.x), round(l.rect.y)) for l in p.now.lines}
        p.move((b.rect.cx, b.rect.cy))
        new = lambda f: [l for l in f.lines if (l.text, round(l.rect.x), round(l.rect.y)) not in base]
        try:
            p.until(new, "a tip", 1.6)
        except Wrong:
            raise Wrong(f"no tip on the button at {b.rect.x:.0f}")
        p.rest(0.25)
        tip = [l for l in new(p.now) if l.rect.x > p.edge or l.rect.y < 100]      # (the list may move meanwhile)
        for l in tip:
            expect(not l.rect.meets(b.rect), f"{l.text!r} covers its button")
            expect(l.rect.x >= 0 and l.rect.right <= size[0] and l.rect.y >= 0, f"{l.text!r} is cut by the window at {l.rect}")
        p.move((p.pane.cx, p.pane.cy))
        p.until(lambda f: not [l for l in new(f) if any((l.text, l.rect.y) == (t.text, t.rect.y) for t in tip)], "the tip gone", 1.5)


@check("6-133", ways=(DARK,), web=True)
def tip_after_tap(p):
    "Tapped, down and up at once, a button's tip stays away till the pointer has left it, and then comes again"
    p.go_to(SECOND)
    away = (p.pane.cx, p.pane.cy)
    for name, says in (("=Inbox", words_of(p, "=Inbox")), ("=Shared", words_of(p, "=Shared"))):
        at = p.see(name, inside=Rect(0, 46, p.edge, 190)).seen
        p.move(away)
        p.rest(0.5)
        p.move((at.cx, at.cy))
        p._button(True, 0, 1)
        p._button(False, 0, 1)
        p.rest(1.2)
        expect(not p.now.has(says), f"{name}: its tip is over what's under it: {says!r}")
        p.move(away)
        p.rest(0.4)
        p.move((at.cx, at.cy))
        p.show(says, 2)


@check("6-133", ways=(DARK,), web=True, s=60)
def tip_under_a_still_pointer(p):
    "What opens under a pointer that rests shows no tip till the pointer moves: Settings by its key, its × where the pointer is"
    p.go_to(SECOND)
    p.key("cmd+,")
    p.see("=General", 5)
    at = p.see("Close", 3, role="button").rect
    p.settle(0.2, 3)
    was = {(l.text, round(l.rect.y)) for l in p.now.lines}
    p.key("esc")
    p.lack("=General")
    p.move((at.cx, at.cy))
    p.rest(1)
    p.key("cmd+,")
    p.see("=General", 5)
    p.rest(1.5)
    new = lambda f: [l.text for l in f.lines if (l.text, round(l.rect.y)) not in was and l.rect.meets(Rect(at.x - 80, at.y, at.w + 160, 90))]
    expect(not new(p.now), f"a tip under a pointer that never moved: {new(p.now)}")
    p.move((at.cx + 2, at.cy + 1))
    p.until(new, "its tip, once it moves", 2)


def words_of(p, name):
    """What the tip of that says, by resting on it."""
    at = p.see(name, inside=Rect(0, 46, p.edge, 190)).seen
    p.move((p.pane.cx, p.pane.cy))
    p.rest(0.4)
    was = {l.text for l in p.now.lines}
    p.move((at.cx, at.cy))
    return p.until(lambda f: next((l.text for l in f.lines if l.text not in was and l.rect.y > at.bottom - 2 and l.rect.y < at.bottom + 30), None), f"the tip of {name}", 2)


@check("6-113", "7-85", "3-18", "6-112", "6-107", s=90)
def several_windows(p):
    "Another window is as large, on a new chat, each its own; one closed the other goes on; a restart brings both back"
    one, two = p.spare(), p.spare()             # (what's written in them is in no other check's way)
    p.go_to(one)
    p.resize(980, 700)
    p.settle(0.3)
    p.key("cmd+n")
    p.until(lambda f: len(p.windows) == 2, "a second window", 4)
    p.window(1)
    p.until(lambda f: tuple(f.size) == (980, 700) and f.find("Juniper"), "it as large as the first, with its list", 8)
    p.go_to(two)
    p.press(p.box)
    p.type("in the second")
    p.key("ctrl+b")
    p.lack("New session")
    p.window(0)
    p.show("New session")
    expect("in the second" not in (words_in(p) or ""), "the first has the second's words")
    p.key("ctrl+opt+b")
    p.see("Processes")
    p.press(p.box)
    p.type("in the first")
    p.rest(2.5)
    p.quit()
    p.start()
    p.until(lambda f: len(p.windows) == 2, "both windows again", 12)
    p.window(0)
    p.until(lambda f: f.find("Processes") and words_in(p) == "in the first", "the first as it was", 8)
    p.window(1)
    p.until(lambda f: not f.find("New session") and words_in(p) == "in the second", "the second as it was", 8)
    p.key("cmd+w")
    p.rest(0.8)
    p.window(0)
    p.press(p.box)
    p.type(" goes on")
    p.until(lambda f: words_in(p) == "in the first goes on", "the first going on", 3)


@check("5-46", s=60)
def second_window(p):
    "A chat in another window does there what it does in the first: its files, links and menus open in that window, and the first keeps its own page"
    from checks import reading
    p.go_to(SECOND)
    p.key("cmd+n")
    p.until(lambda f: len(p.windows) == 2, "a second window", 4)
    p.window(1)
    p.until(lambda f: f.find("Juniper"), "its list", 8)
    reading.file_links(p)
    p.scroll(p.pane, 5000)                  # (left at its top, it's there again)
    reading.right_press(p)
    p.window(0)
    p.rest(0.3)
    p.chat_shown(SECOND)
    expect(not p.now.has("What's in") and not p.now.find("Close (Esc)") and not p.now.find("=Copy Path"), "something of the second window's is over the first")
    expect(p.now.field, "nothing has the keys in the first")


@check("P453-1", own=True, ways=(DARK,), s=90)
def windows_freed(p):
    "A window opened and closed over and over leaves nothing of itself in memory"
    from speed import footprint
    p.go_to(SECOND)

    def round(n):
        for _ in range(n):
            p.key("cmd+n")
            p.rest(0.8)
            p.window(1)
            p.until(lambda f: f.find("Juniper") and not f.has("Upload files"), "a second window's list", 8)
            p.key("cmd+w")
            p.rest(0.6)
            p.window(0)                         # (what it shows is the first's again: the second's gone)
        p.until(lambda f: f.has("Upload files"), "the first alone", 6)
        p.rest(1.5)
        return footprint(p)

    round(4)
    sizes = [round(8) for _ in range(3)]
    print(f"        {sizes} MB")
    each = (sizes[2] - sizes[0]) / 16
    expect(each < 1, f"{each:.1f} MB stay of each window closed: {sizes}")


@check("5-23", web=True)
def whole_window(p):
    "One key gives the chat the whole window, and again gives both bars back as they were"
    p.go_to(SECOND)
    p.key("ctrl+opt+b")
    p.see("Processes", 4)
    p.settle(0.4)
    p.drag((p.edge, 400), by=(60, 0))
    p.settle(0.4)
    was, size = well(p), p.now.size
    p.press(p.box)
    p.key("ctrl+shift+enter")
    p.until(lambda f: well(p, f).w > size[0] - 30, "the chat over the whole window", 3)
    p.settle(0.4)
    p.key("ctrl+shift+enter")
    p.until(lambda f: well(p, f).w < size[0] - 200, "the bars again", 3)
    p.settle(0.4)
    now = well(p)
    expect(abs(now.x - was.x) < 1.5 and abs(now.w - was.w) < 1.5 and p.now.find("Processes"), f"it was {was}, it's {now}")
    # With only one there, only that one comes back.
    p.key("ctrl+opt+b")
    p.until(lambda f: not f.find("Processes"), "the side panel shut", 3)
    for _ in range(2):
        p.key("ctrl+shift+enter")
        p.settle(0.5)
    expect(p.now.find("New session") and not p.now.find("Processes"), "what came back isn't what was there")


@check("6-104", "7-25", web=True)
def letters(p):
    "A row's menu has a letter by each item, none twice, and the letter alone picks it"
    title = p.spare()
    p.right(p.row(title))
    first = p.until(lambda f: f.find("Rename"), "the row's menu", 2)
    p.settle(0.2)
    keys = [l.text for l in p.now.lines if len(l.text) == 1 and l.text.isalpha() and l.rect.x > first.rect.x]
    expect(len(keys) >= 4 and len(keys) == len(set(keys)), f"its letters are {keys}")
    p.type("r")
    p.until(lambda f: f.field and (f.field.value or "").startswith(title[:6]), "its name, to be changed", 3)
    p.key("esc")


@check("6-105", web=True)
def hang(p):
    "Each of the header's lists hangs under the middle of its button, or as near as the window lets it, whole"
    p.go_to(SECOND)
    p.on_model("Opus 5.6")
    size = p.now.size
    buttons = {n: p.any(*b).rect for n, (b, _) in HEADER.items()}
    for name, b in buttons.items():
        p.press((b.cx, b.cy))
        # (below the bar: another check may have put the chat itself at that effort, and the button says so)
        under = Rect(0, 48, size[0], size[1] - 48)
        sign = lambda f: f.find(HEADER[name][1], inside=under) or f.find("Low effort", inside=under)
        p.until(sign, name, 2)
        p.settle(0.25)
        # (a note may come up meanwhile: only the ground round the list's own words counts)
        r = sign(p.now).rect
        grounds = [Rect(*x[:4]) for x in p.now.raw["fill"] if x[3] > 60 and x[2] < size[0] * 0.6 and 46 <= x[1] < 64]
        around = [g for g in grounds if g.holds(r.cx, r.cy)]
        expect(around, f"{name}: no ground round its rows")
        g = max(around, key=lambda g: g.h)
        expect(g.x >= 0 and g.right <= size[0] and g.bottom <= size[1], f"{name} is cut by the window: {g}")
        # (its button is lit while it's open: the middle is that ground's, its arrow included)
        lit = [Rect(*x[:4]) for x in p.now.raw["fill"] if x[1] < 14 and 24 < x[3] < 46 and x[2] < 300 and x[0] <= b.cx <= x[0] + x[2]]
        expect(lit, f"{name}: its button isn't lit")
        b = min(lit, key=lambda x: x.w)
        off = abs(g.cx - b.cx)
        expect(off < 2 or min(g.x, size[0] - g.right) < 12, f"{name} hangs {off:.0f} from its button's middle, with {min(g.x, size[0] - g.right):.0f} to the window's side")
        p.key("esc")
        p.settle(0.3)


@check("6-106", web=True)
def pick_list(p):
    "The models' list: its box has the keys, two words narrow by both, arrows and Enter pick, Escape closes"
    p.mine()
    p.on_model("Opus 5.6")
    b = p.any("Opus 5.6", "claude-opus")
    p.press(b)
    p.until(lambda f: f.find("=Sonnet 5.5"), "the list", 2)
    p.type("son 5")
    p.until(lambda f: f.find("=Sonnet 5.5") and not f.find("=Haiku 4.5"), "only what has both words", 2)
    p.key("cmd+a")
    p.key("backspace")
    p.until(lambda f: f.find("=Haiku 4.5"), "all of them again", 2)
    p.key("esc")
    p.until(lambda f: not f.find("=Haiku 4.5"), "it closed", 2)
    p.press((b.rect.cx, b.rect.cy))
    p.until(lambda f: f.find("=Sonnet 5.5"), "the list again", 2)
    p.rest(0.3)
    p.key("down")
    p.key("enter")
    p.until(lambda f: not f.find("=Haiku 4.5") and any("Sonnet 5.5" in l.text and l.rect.y < 46 for l in f.lines), "the next one picked", 3)


@check("6-131", web=True)
def grounds(p):
    "The left bar, the header and the side panel have one ground, the chat another"
    p.go_to(SECOND)
    p.key("ctrl+opt+b")
    p.see("Processes", 4)
    p.settle(0.4)
    f = p.now
    r = well(p)
    at = {"the header": (r.x + 4, 3), "the left bar": (3, f.size[1] - 3), "the side panel": (f.size[0] - 2, f.size[1] - 3)}
    said = {k: f.fill(*v) for k, v in at.items()}
    expect(len(set(said.values())) == 1, f"they are {said}")
    expect(f.fill(r.x + 5, r.y + 40) not in said.values(), "the chat's is the same")


@check("4-93", "6-119", web=True)
def in_a_tab(p):
    "A page opened beside the chat has a tab: pointed at, all of it is lit, its × too; closed by the ×, the middle button and Cmd+W, the chat is left alone"
    p.go_to(SECOND)
    chat = lambda f: f.find("=Chat", inside=Rect(p.edge, 44, 2000, 40))
    # (in a browser Cmd+W shuts the browser's own tab)
    for how in ("cross", "middle") if isinstance(p, Web) else ("cross", "middle", "key"):
        p.press(p.any("=Menu", "Main menu"))
        p.press(p.need("Ongoing Feedback"))
        p.until(chat, "the bar of tabs", 4)
        p.settle(0.4)
        f = p.now
        tab = max((c for c in f.controls if 44 < c.rect.y < 60 and c.rect.w > 100 and c.role == "button"), key=lambda c: c.rect.x)
        cross = next(c for c in f.controls if tidy(str(c.value)) == "Close" and tab.rect.holds(c.rect.cx, c.rect.cy))
        if how != "cross":                   # (from behind the chat too)
            p.press((chat(f).rect.cx, chat(f).rect.cy))
            p.until(lambda f: p.now.words(p.pane), "the chat again", 3)
        p.move((tab.rect.x + 60, tab.rect.cy))
        p.settle(0.3)
        one = [p.now.fill(x, tab.rect.y + 3) for x in (tab.rect.x + 8, tab.rect.cx, tab.rect.right - 8)]
        p.move((cross.rect.cx, cross.rect.cy))
        p.settle(0.3)
        two = [p.now.fill(x, tab.rect.y + 3) for x in (tab.rect.x + 8, tab.rect.cx, tab.rect.right - 8)]
        expect(len(set(one + two)) == 1, f"over its words it's {one}, over its × {two}")
        if how == "cross":
            p.press((cross.rect.cx, cross.rect.cy))
        elif how == "middle":
            p.middle((tab.rect.x + 60, tab.rect.cy))
        else:
            p.press((tab.rect.x + 60, tab.rect.cy))
            p.rest(0.4)
            p.key("cmd+w")
        p.until(lambda f: not chat(f) and f.words(p.pane), f"only the chat, by the {how}", 3)
        p.rest(0.3)


@check("4-91", web=True)
def chat_least(p):
    "With both bars open the side panel can be pulled wider till the chat is 116 pt, the same on each page, and never covers it"
    p.go_to(SECOND)
    p.resize(1280, 760)
    p.key("ctrl+opt+b")
    p.see("Processes", 4)
    p.settle(0.4)
    left = p.edge
    for page in ("Git", "Files", "Signal"):
        p.press(p.any("=" + page, page)); p.settle(0.4)
        r = well(p)
        p.drag((r.right + 4, 400), to=(left + 30, 400))
        p.settle(0.4)
        r = well(p)
        expect(114 <= r.w <= 118 and abs(r.x - left) <= 1, f"beside {page} the chat is {r.w} wide, at {r.x}")
        p.drag((r.right + 4, 400), to=(900, 400))
        p.settle(0.3)


@check("6-108", "7-28", web=True)
def pulled_shut(p):
    "Each bar pulled to the window's side shuts while it's held, opens again pulled back, stays shut let go, and its key opens it as wide as it was"
    p.go_to(SECOND)
    W = p.now.size[0]
    p.key("ctrl+opt+b")
    p.see("Processes", 4)
    p.settle(0.4)
    # (the chat between them keeps its least width: the right one goes no further than that)
    # (left, then right: its edge, where it's pulled to first, the window's side, a sign it's open, its key)
    for name, edge, to, side, sign, key in (("left", lambda: p.edge, 320, 6, "New session", "cmd+b"), ("right", lambda: well(p).right + 4, max(W - 400, 450), W - 6, "Processes", "ctrl+opt+b")):
        p.drag((edge(), 400), to=(to, 400))
        p.settle(0.3)
        expect(abs(edge() - to) < 3, f"the {name} one's edge is at {edge()}, pulled to {to}")
        p.grab((edge(), 400))
        p.move((side, 400), steps=20)
        p.until(lambda f: not f.find(sign), f"the {name} one shut, still held", 3)
        p.move((to, 400), steps=20)
        p.until(lambda f: f.find(sign), f"the {name} one open again, still held", 3)
        p.move((side, 400), steps=20)
        p.drop()
        p.settle(0.4)
        expect(not p.now.find(sign), f"the {name} one is open, let go shut")
        p.key(key)
        p.see(sign, 3)
        p.settle(0.4)
        expect(abs(edge() - to) < 3, f"the {name} one opens at {edge()}, it was at {to}")


@check("3-8", "7-26", web=True)
def carets(p):
    "The small arrows at the ends of the main menu's rows are flat till pointed at, and then lit round their middle"
    p.press(p.any("=Menu", "Main menu"))
    p.see("Kubernetes", 3)
    p.settle(0.3)
    for name in ("Kubernetes", "Docker", "Databases", "Terminal"):
        row = p.now.find("=" + name).rect
        sign = max((l.rect for l in p.now.texts if abs(l.rect.cy - row.cy) < 8 and l.rect.x > row.right), key=lambda r: r.x)
        flat = p.now.fill(sign.cx, row.y - 2)
        expect(flat == p.now.fill(row.right + 12, row.y - 2), f"{name}'s arrow has a ground of its own")
        p.move((sign.cx, sign.cy), steps=4)
        # (waited for: with nothing drawn since the pointer moved, it's still before it, on a slow Mac)
        light = lambda f: [Rect(*x[:4]) for x in f.raw["fill"] if x[2] < 60 and x[3] < 45 and x[0] <= sign.cx <= x[0] + x[2] and x[1] <= sign.cy <= x[1] + x[3]]
        p.until(light, f"{name}'s arrow lit, pointed at", 1)
        g = min(light(p.now), key=lambda r: r.w)
        expect(abs(g.cx - sign.cx) <= 1.01 and abs(g.cy - sign.cy) <= 1.01, f"{name}'s arrow is at {sign.cx}, {sign.cy}, its light round {g.cx}, {g.cy}")
    p.key("esc")


@check(ways=(Way(False, (390, 780)),), web=True)
def first_page(p):
    "On a phone's width the list has a bar over it: the health light, the app's name and a menu with Settings; the light's list and the menu open whole"
    top = Rect(0, 0, 390, 56)
    p.see("Baude", 4, inside=top)
    expect(p.now.find("New session").rect.y > 50, "the list lies under the bar")
    p.press(p.any("=Menu", "Main menu"))
    p.see("Search all chats", 3)
    p.see("Kubernetes", 2)
    p.settle(0.3)
    inside = [l for l in p.now.lines if l.text in ("Search all chats", "Kubernetes", "Full-width text")]
    expect(all(0 <= l.rect.x and l.rect.right <= 390 for l in inside), f"the menu's cut: {inside}")
    expect(not p.now.find("Read-only session") and not p.now.find("Maximise"), "a chat's own items are there with no chat")
    p.key("esc")
    p.gone("Search all chats", 2)
    # (On a Mac the window's own buttons are before it.)
    p.press(min((c for c in p.now.controls if c.role == "button" and c.rect.bottom <= 56 and c.rect.w > 2), key=lambda c: c.rect.x))
    p.until(lambda f: f.find("Recent") and any(56 < l.rect.y < 130 and ":" in l.text for l in f.lines), "the light's list", 3)
    p.key("esc")
    p.press(p.row("Repaint the hands") if p.now.find("Repaint the hands") else p.need("Juniper"))
    p.see("Back", 4, inside=top)
    p.press(p.any("=Back", "Back", inside=top))
    p.see("Baude", 4, inside=top)


@check("6-86", web=True)
def wheel_zoom(p):
    "The wheel turned over a chat with Cmd held makes its words larger and smaller, says so, and doesn't scroll"
    p.go_to(SECOND)
    p.key("cmd+0")
    p.settle(0.3)
    size = lambda: max(l.words[0].size for l in p.read())
    was = size()
    with p.held("cmd"):
        p.scroll(p.pane, -40)
        p.see("110%", 3)
        p.settle(0.3)
        big = size()
        p.scroll(p.pane, 40)
        p.see("100%", 3)
        p.settle(0.3)
    expect(big > was and size() == was, f"its words were {was}, {big}, then {size()}")


@check("6-114", "6-115")
def side_by_side(p):
    "Another chat beside the first: the gap between them drags, with Option held one's dragged onto the other from its middle and they change places, its cross gives the room back"
    p.go_to(SECOND)
    bars = lambda f: {("first" if l.text.startswith(SECOND[:4]) else "new"): l.rect for l in f.lines if 48 < l.rect.y < 72 and l.rect.x > p.edge and l.text[:4] in (SECOND[:4], "Repa")}
    p.key("cmd+p")
    p.see("Kubernetes", 3)
    p.key("enter")
    p.until(lambda f: sum(l.text.startswith(SECOND[:4]) and 48 < l.rect.y < 72 and l.rect.x > p.edge for l in f.lines) == 2, "two tiles", 3)
    p.settle(0.3)
    p.press(p.row("Repaint the hands"))         # (it opens in the one with the keys, the new one)
    p.until(lambda f: len(bars(f)) == 2, "another chat in the second", 6)
    p.settle(0.4)
    a = bars(p.now)
    expect(a["first"].x < a["new"].x, f"the new one isn't at the right: {a}")
    gap = a["new"].x - 13                       # (its name starts 8 points in, past half the gap)
    p.move((gap, 400), steps=3)
    p.cursor("sideways", 3)
    p.drag((gap, 400), by=(-80, 0))
    p.settle(0.4)
    b = bars(p.now)
    far = a["new"].x - b["new"].x               # (a narrow window's stops sooner: a tile has its least width)
    expect(abs(far - 80) < 4 or p.now.size[0] < 900 and far > 20, f"the gap's pulled by 80: {a['new']} to {b['new']}")
    with p.held("opt"):
        p.drag((p.edge + 90, 300), to=((b["new"].x + p.now.size[0]) / 2, 380))
    p.settle(0.4)
    p.until(lambda f: len(bars(f)) == 2 and bars(f)["new"].x < bars(f)["first"].x, "the two in each other's places", 3)
    c = bars(p.now)
    x = max((k.rect for k in p.now.controls if tidy(str(k.value)) == "Close" and abs(k.rect.cy - c["new"].cy) < 8 and k.rect.x < c["first"].x), key=lambda r: r.x)
    p.press((x.cx, x.cy))
    p.until(lambda f: not bars(f) and well(p, f).w > (p.now.size[0] - p.edge) * 0.9, "the first alone", 3)


@check("6-116", web=True)
def laid_by_meta(p):
    "Meta lays out the chat on the left and three others in rows on the right in one step, the bars as they were; they're there after a restart; Undo puts the old layout back"
    import json
    main = p.mine()
    others, ids = [], {}
    while len(others) < 3:                      # (told apart by their names, asked for by their ids)
        t = p.spare()
        if t[:8] not in [o[:8] for o in [main, *others]]:
            others.append(t)
            ids[t] = p.rig.ids[p.key_of_chat]
    was, side = p.edge, p.now.find("Processes") is not None
    spec = {"row": [{"pane": "chat"}, {"column": [{"kind": "chat", "chat": ids[t]} for t in others]}], "sizes": [2, 1]}

    def tell(tool, **given):
        p.type(f"APP {tool} {json.dumps(given)}")
        p.until(lambda f: f.field and "APP " in f.field.value, "it's typed in Meta's box")
        p.key("enter")
        p.see(tool.replace("_", " ").capitalize(), 20)
        p.until(lambda f: f.field and f.field.value == "" and not p.is_working(f), f"{tool}, done", 20)

    def bars(f):
        """The panes' names over them, from the top."""
        got = [(t, l.rect) for t in others for l in f.lines if l.text[:8] == t[:8] and l.rect.x > f.size[0] * 0.5 and any(tidy(str(k.value)) == "Close" and abs(k.rect.cy - l.rect.cy) < 8 for k in f.controls)]
        return [t for t, _ in sorted(got, key=lambda x: x[1].y)]

    p.key("ctrl+m")
    p.need("=Rotate")
    p.until(lambda f: f.field, "its box has the keys", 3)
    tell("set_layout", layout=spec)
    p.see("Laid out 4 panes")
    p.key("ctrl+m")
    p.until(lambda f: bars(f) == others, "the three in rows at the right, in that order", 6)
    p.settle(0.4)
    p.shot("laid-by-meta.png")
    expect(p.edge == was and (p.now.find("Processes") is not None) == side, "the bars aren't as they were")
    p.again()
    p.until(lambda f: bars(f) == others, "the same after a restart", 12)
    # What it did is this run's: laid out anew, then taken back.
    p.key("ctrl+m")
    p.need("=Rotate")
    p.until(lambda f: f.field, "its box has the keys", 3)
    tell("set_layout", layout={"column": [{"pane": "chat"}, {"kind": "chat", "chat": ids[others[1]]}]})
    p.see("Laid out 2 panes")
    p.press(p.need("Undo"))
    p.gone("Laid out 2 panes")
    p.key("ctrl+m")
    p.until(lambda f: bars(f) == others, "the four again", 6)
    p.key("ctrl+m")
    p.need("=Rotate")
    p.until(lambda f: f.field, "its box has the keys", 3)
    tell("set_layout", layout={"kind": "chat"})
    p.see("The window's own chat (pane chat) stays in the layout.")


@check("3-9", "2-58", web=True)
def split_rows(p):
    "The main menu's views are split rows: the name opens it on the host in use, the caret has the hosts; each named so, with no …"
    p.go_to(SECOND)
    menu = Rect(p.now.size[0] - 330, 46, 330, p.now.size[1] - 46)
    names = ("Kubernetes", "Docker", "Databases", "Terminal", "Browser")
    p.press(p.any("=Menu", "Main menu"))
    p.see("Kubernetes", 3, inside=menu)
    p.settle(0.3)
    for n in names:
        expect(p.now.find("=" + n, inside=menu, kind="text"), f"there's no {n}")
    expect(not any("…" in l.text for l in p.now.lines if menu.holds(l.rect.cx, l.rect.cy) and any(n in l.text for n in names)), "a … after one that opens a page")
    row = p.now.find("=Docker", inside=menu, kind="text").rect
    p.press((p.now.size[0] - 22, row.cy))
    p.see("Search hosts", 3)
    p.settle(0.3)
    listed = [l.text for l in p.now.lines if l.rect.y > row.cy and menu.holds(l.rect.cx, l.rect.cy)]
    expect(len(listed) >= 2, f"the hosts: {listed}")
    p.key("esc")
    p.lack("Search hosts", 2)
    if p.now.find("=Kubernetes", inside=menu, kind="text"):
        p.key("esc")
    p.lack("Kubernetes", 2, inside=menu)
    # (Docker, not Browser: that would start the owner's own.)
    p.press(p.any("=Menu", "Main menu"))
    p.press(p.see("=Docker", 3, inside=menu, kind="text"))
    p.until(lambda f: not f.find("=Databases", inside=menu, kind="text") and f.find("Docker"), "Docker opened by its name", 6)


def shelf():
    names = [f"Shelf {n}" for n in range(1, 21)]
    return {"records": [{"id": "aaaaaaaaaaaa", "name": "Lighthouse", "page": "Shelf 1", "open": names, "created": 1.0, "messages": [], "folders": [], "pages": {n: f"What's on {n}." for n in names}}],
            "open": "aaaaaaaaaaaa", "notes": "markdown", "full_width": False, "meta": {"messages": []}}


@check("1-14", "6-118", record=shelf, ways=(Way(False, (1000, 760)),))
def many_tabs(p):
    "Twenty tabs keep a width their names can be read in; the bar slides under a finger by what it moves, glides from a wheel's notch, and stops at the last"
    p.show("What's on Shelf 1.", 6)
    p.settle(0.4)
    bar = Rect(p.edge, 40, p.now.size[0] - p.edge, 36)
    tabs = lambda f: {l.text: l.rect for l in f.lines if l.text.startswith("Shelf ") and l.rect.x > p.edge and 40 < l.rect.cy < 76}
    first = tabs(p.now)
    expect(4 <= len(first) <= 9, f"{len(first)} tabs in sight, whole: {list(first)}")
    at = (bar.cx, bar.cy)
    def slides(what):
        """How far the bar went in each frame drawn."""
        w = p.watch()
        what()
        p.rest(0.9)
        w.stop()
        out, was = [], None
        for f in w.frames:
            now = tabs(f)
            both = sorted((k for k in now if was and k in was), key=lambda k: -now[k].x)
            if both:
                out.append(round(was[both[0]].x - now[both[0]].x, 1))
            was = now or was
        return [s for s in out if s]
    far = slides(lambda: p.fling(at, 300))
    expect(abs(sum(far) - 300) < 6 and all(0 < s <= 70 for s in far), f"under a finger, by 300: {far}")
    notch = slides(lambda: p.scroll(at, 120))
    expect(abs(sum(notch) - 120) < 3 and len(notch) >= 4 and all(s > 0 for s in notch), f"a notch of 120: {notch}")
    for _ in range(12):
        p.fling(at, 600)
    p.settle(0.4)
    last = tabs(p.now)
    expect("Shelf 20" in last and last["Shelf 20"].right < p.now.size[0], f"the last isn't in sight: {last}")
    p.press((last["Shelf 20"].cx, last["Shelf 20"].cy))
    p.show("What's on Shelf 20.", 4)


@check(web=True, ways=(DARK,))
def switcher_slides(p):
    "The side panel at its narrowest has more pages than fit: the wheel slides them to the last, which opens, and another chat's page shown is slid to"
    p.go_to(SECOND)
    p.key("ctrl+opt+b")
    wide = int(p.now.size[0])
    pages = lambda f: sorted((c for c in f.controls if c.role == "button" and c.rect.x > p.box.rect.right + 4 and 40 < c.rect.y < 60 and c.rect.h > 24), key=lambda c: c.rect.x)
    p.until(lambda f: p.box.rect.right < wide - 150 and len(pages(f)) > 4, "the side panel", 3)
    p.settle(0.4)
    def edge(x):
        p.move((x, p.pane.cy))
        p.rest(0.03)
        return p.now.cursor == "sideways"
    x = next(x for x in range(int(p.box.rect.right), wide) if edge(x))
    names = [tidy(str(c.value or c.name)) for c in pages(p.now)]
    p.drag((x, p.pane.cy), by=(wide - x - 200, 0), steps=16)
    p.settle(0.4)
    few = [c for c in pages(p.now) if c.rect.right <= wide - 4]
    expect(3 < len(few) < len(names) and tidy(str(few[-1].value or few[-1].name)) != names[-1], f"{len(few)} of {len(names)} pages in {wide - p.box.rect.right:.0f} pt")
    at = (few[2].rect.cx, few[2].rect.cy)
    for _ in range(8):
        p.scroll(at, 60)
        p.rest(0.05)
    p.settle(0.3)
    last = pages(p.now)[-1]
    expect(tidy(str(last.value or last.name)) == names[-1] and last.rect.right <= wide, f"it slid to {last}, not {names[-1]}")
    p.press((last.rect.cx, last.rect.cy))
    p.settle(0.3)
    expect(tidy(str(pages(p.now)[-1].value or pages(p.now)[-1].name)) == names[-1], "pressed, the last is out of sight")


@check("P592-1", "P518-1", "3-11", web=True, own=True, ways=(DARK,), s=60)
def provider_picked(p):
    "A disabled subscription is dim in the header's list and can still be picked; the one picked is what the next new chat on its host takes"
    p.mine()
    h = p.rig.host("workshop")
    h.ask("accounts", what="disable", on=True, id=next(a["id"] for a in h.ask("accounts", what="list")["accounts"] if a["name"] == "Harbour"))
    h.close()
    b = p.any("=CLI default", "Subscription", inside=Rect(p.edge, 0, 2000, 44))
    p.press(b)
    p.see("=Harbour", 3, kind="text")
    p.rest(0.6)                             # (the list's read again as it's opened)
    row = lambda name: max((t for t in p.now.texts if t.text == name and t.rect.y > 46), key=lambda t: t.rect.x)
    strong = lambda t: sum(int(t.ink[i:i + 2], 16) for i in (0, 2, 4))
    expect(strong(row("Harbour")) < strong(row("CLI default")) * 0.8, f"Harbour's {row('Harbour').ink}, CLI default {row('CLI default').ink}")
    p.press((row("Harbour").rect.cx, row("Harbour").rect.cy))
    head = Rect(p.edge, 0, 2000, 44)
    p.until(lambda f: f.find("=Harbour", inside=head), "Harbour in the header", 6)
    p.press(p.any("=New session"))
    p.until(lambda f: f.find("New session", inside=head) and f.find("=Harbour", inside=head), "a new chat on Harbour", 6)


@check("2-71", "3-95", s=90)
def view_moved_out(p):
    "Docker, Kubernetes and Databases move to a window of their own with their controls in its title bar and nothing empty above; closed, the view's back as it was"
    from checks import databases, docker, kube
    p.resize(1180, 760)
    p.settle(0.3)

    def out(title, top, had):
        """Moved out, looked at, asked for again from the menu, and back by its window's closing."""
        there = lambda f: {w.text for w in f.texts if w.rect.y < 46 and not "\ue000" <= w.text[0] <= "\uf8ff"}
        bar = there(p.now)
        before = set(p.windows)
        p.press(p.need("Move to Its Own Window"))
        p.until(lambda f: set(p.windows) - before, "a window of its own", 5)
        n = (set(p.windows) - before).pop()
        p.until(lambda f: not f.find("Move to Its Own Window") and f.find("New session"), "what it covered", 4)
        bar -= there(p.now)                 # (what was under it is said too)
        p.window(n)
        p.until(lambda f: had(f), "the same in its own window", 8)
        p.rest(0.5)                        # (a log that's followed never rests)
        p.shot(f"moved-{title}.png")
        f = p.now
        name = next((w for w in f.texts if w.text == title and w.rect.y < 46), None)
        expect(name, f"{title} isn't in the title bar")
        expect(abs(name.rect.cy - 23) < 3, f"{title} is at {name.rect.cy:.0f}, not in the middle of the title bar")
        expect(name.rect.x > 70, "the title's under the window's own buttons")
        expect(bar - {title} <= there(f) | {title}, f"not in the title bar: {bar - there(f)}")
        expect(not f.find("Close (Esc)") and not f.find("Move to Its Own Window"), "it has a close and a way out of its own there")
        first = min((w.rect.y for w in f.texts if w.rect.y > 44 and w.rect.h > 6), default=999)
        expect(first < top, f"an empty band: the first words under the bar are at {first:.0f}")
        # Asked for again: that window, nothing over the first.
        p.window(0)
        p.press(p.any("=Menu", "open-menu"))
        p.rest(0.3)
        p.press(p.any("=" + title))
        p.rest(0.6)
        expect(p.now.find("New session"), "it opened a second time")
        expect(set(p.windows) == before | {n}, "another window came")
        p.window(n)
        p.key("cmd+w")
        p.rest(0.6)
        p.window(0)
        p.others.pop(n, None)               # (the next one out has its number)
        p.until(lambda f: f.find("Move to Its Own Window") and had(f), "it back over the first window", 5)
        expect(bar <= there(p.now), f"its bar isn't as it was: {bar - there(p.now)}")
        p.key("esc")
        p.rest(0.3)

    docker.open_it(p)
    name = docker.names(p.now)[0]
    p.press(docker.on_row(p, name, 0).rect)
    p.until(lambda f: any(w.rect.y > 400 and len(w.text) > 12 for w in f.texts), "its log", 6)
    out("Docker", 90, lambda f: name in docker.names(f) and any(w.text.startswith(name + " ·") and w.rect.y > 380 for w in f.texts))
    p.key("esc")
    p.rest(0.3)
    kube.open_it(p)
    out("Kubernetes", 90, lambda f: f.has("harbour") and f.has("Workloads"))
    # (its tables stand in the middle of a canvas that begins right under the bar)
    databases.open_it(p)
    out("Databases", 999, lambda f: f.has("captains") and f.has("8 tables"))


@check("5-22", "4-90", web=True)
def health_light(p):
    "The light at the window's top left is a button by itself, 12 from the sidebar's; pressed it lists what was said of late, and nothing else moves"
    p.go_to(SECOND)
    p.move((p.edge + 200, 300))
    p.settle(0.3)
    near = sorted((c for c in p.now.controls if c.role == "button" and c.rect.bottom <= 46 and c.rect.x < p.edge and c.rect.w > 20), key=lambda c: c.rect.x)
    expect(len(near) >= 2, f"there's {[tidy(c.name) for c in near]} at the top left")
    side, light = near[0].rect, near[1].rect
    expect(abs(light.x - side.right - 12) <= 1, f"it's {light.x - side.right} from the sidebar's button")
    expect(abs(light.cy - side.cy) <= 1, f"their middles are {light.cy - side.cy} apart")
    room = p.pane
    words = lambda f: {(tidy(l.text), round(l.rect.y)) for l in f.lines if room.meets(l.seen) and len(l.text) > 20 and l.rect.y > 420}
    was = words(p.now)
    expect(was, "nothing of the chat's in sight")
    p.press((light.cx, light.cy))
    p.see("Recent", 2)
    expect(words(p.now) >= was, "the chat moved for it")
    p.key("esc")
    p.gone("Recent", 2)


@contextlib.contextmanager
def served(name):
    """A stand-in for a server of models, with one: where it is."""
    import http.server
    class Models(http.server.BaseHTTPRequestHandler):
        def log_message(self, *_): pass
        def do_GET(self):
            body = json.dumps({"data": [{"id": name, "name": "Small One", "max_model_len": 9000}]} if self.path == "/v1/models" else {}).encode()
            self.send_response(200 if self.path == "/v1/models" else 404)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
    there = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Models)
    there.daemon_threads = True
    threading.Thread(target=there.serve_forever, daemon=True).start()
    try:
        yield f"http://127.0.0.1:{there.server_port}/v1"
    finally:
        there.shutdown()
        there.server_close()


@check("P189-1", "P192-1", own=True, ways=(DARK,), s=120, web=True)
def place_moves(p):
    "A model two hosts have is one in the list; its other place picked in the middle of a turn takes the chat there once that's over, said once"
    if not isinstance(p, Web): p.quit()
    for which in ("workshop", "attic"):
        p.rig.stop(which)
    for name, body in (("pi-claude", f'exec "{p.rig.root}/bin/claude" "$@"'), ("pi", "exit 1")):
        at = p.rig.root / "bin" / name
        at.write_text(f"#!/bin/sh\n{body}\n")
        at.chmod(0o755)
    for which in ("workshop", "attic"):
        p.rig.start(which)
    p.rig.save()
    end = time.time() + 10 * rigs.longer()
    while time.time() < end and not all(pathlib.Path(p.rig.d["sockets"][w]).exists() for w in ("workshop", "attic")):
        time.sleep(0.1)
    with served("small") as one, served("small") as two, contextlib.closing(p.rig.host("workshop")) as h, contextlib.closing(p.rig.host("attic")) as far:
        h.ask("endpoint_add", id="alpha", url=one, name="Alpha")
        far.ask("endpoint_add", id="alpha", url=two, name="Alpha")
        end, known = time.time() + 40 * rigs.longer(), ""
        while known.count('"openai/alpha/small"') < 2 and time.time() < end:
            time.sleep(0.5)
            with contextlib.closing(p.rig.host("workshop")) as other:
                known = json.dumps(other.ask("hello")["server"])
        expect(known.count('"openai/alpha/small"') >= 2, f"the host knows it {known.count('openai/alpha/small')} times: {known[known.find('openai/alpha') - 300:][:900]}")
        # (a connection that's said nothing for a while is let go: a new one each time)
        def anew(does):
            with contextlib.closing(p.rig.host("workshop")) as c: return does(c)
        chat = anew(lambda c: c.ask("start", cwd=p.rig.env()["HOME"], model="openai/alpha/small", prompt="Hello there"))["session"]["id"]
        model = lambda: anew(lambda c: c.chats())[chat]["model"]
        p.again() if isinstance(p, Web) else p.start()
        p.go_to("Hello there")
        head = Rect(p.edge, 0, 2000, 44)
        place = lambda f: next((t for t in f.texts if "Alpha" in t.text and t.rect.meets(head)), None)
        p.until(place, "where it runs, in the header", 10)
        p.done()
        p.press(p.need("Small One", inside=head))
        p.rest(0.5)
        many = [t.text for t in p.now.texts if t.text == "Small One" and t.rect.y > 46]
        expect(len(many) == 1, f"the model's in the list {len(many)} times")
        p.key("esc")
        p.say("WORK 6")
        p.until(p.is_working, "working", 6)
        p.press(place(p.now))
        under = p.until(lambda f: next((t for t in f.texts if t.text == "Attic" and t.rect.y > 46 and t.rect.x > p.edge), None), "Attic, among its places", 4)
        p.press(next(t for t in p.now.texts if t.text == "Alpha" and t.rect.y > under.rect.y))
        p.rest(1.5)
        expect(p.is_working() and model() == "openai/alpha/small", f"it moved before its turn was over: {model()}")
        p.done(20)
        p.until(lambda f: model() != "openai/alpha/small", "it at the other", 15)
        p.until(lambda f: any("Attic" in t.text for t in f.texts if t.rect.meets(head)), f"{model()} in the header", 5)
        p.say("Still there?")
        p.done(20)
        p.rest(0.5)
        said = [l.text for l in p.now.lines if "model →" in l.text.lower()]
        expect(len(said) <= 1, f"it's said {len(said)} times: {said}")


@check("4-99", "P804-1", own=True, ways=(DARK,), s=90)
def killed_for_memory(p):
    "The host killed for want of memory: the light's list says so with this computer's name, as long as it's open; read once, it's gone from the next"
    import sys
    kept = p.rig.root / "data/baude/server/heartbeat.json"
    p.quit()
    p.rig.stop("workshop")
    kept.write_text(json.dumps({"pid": 987654, "at": time.time() - 5}))
    if sys.platform == "darwin":            # (the system's own report of it, in the host's own home)
        logs = pathlib.Path(p.rig.env()["HOME"]) / "Library/Logs/DiagnosticReports"
        logs.mkdir(parents=True, exist_ok=True)
        (logs / "JetsamEvent-made-up.ips").write_text('{"bug_type":"298"}\n' + json.dumps({"processes": [{"pid": 987654, "reason": "per-process-limit"}]}))
    p.rig.start("workshop")
    p.rig.ready(("workshop",))
    p.rig.save()
    p.start()
    told = lambda: [x["kind"] for x in host_says().get("items", [])]
    def host_says():
        with contextlib.closing(p.rig.host("workshop")) as h:
            return h.ask("hello")["server"].get("health") or {}
    p.until(lambda f: "oom" in told(), "the host to know it was killed", 15)
    light = lambda: p.need("Host health", 8, role="button")
    p.press(light())
    p.see("OOM Killed", 4)
    p.see("=Workshop's host", 2)
    p.until(lambda f: "oom" not in told(), "the host told it's been read", 6)
    p.rest(1)
    p.see("OOM Killed", 1)
    p.key("esc")
    p.gone("OOM Killed", 2)
    p.press(light())
    p.see("Recent", 3)
    p.rest(0.3)
    expect(not p.now.find("OOM Killed"), "read, it's in the list again")


@check("P804-1", "4-99", own=True, s=60)
def health_said(p):
    "Short of memory or disk, or its host ended for want of memory, this computer has a warning for its light, whose list says what's wrong by the computer's name, and goes on saying it while it's open though it's over by then"
    at = lambda: sorted((c for c in p.now.controls if c.role == "button" and c.rect.bottom <= 46 and c.rect.x < p.edge and c.rect.w > 20), key=lambda c: c.rect.x)[1].rect
    p.quit()
    p.rig.link("near", "unwell")
    p.start()
    p.see("Juniper", 25)
    p.settle(0.4, 5)
    light = at()
    p.press((light.cx, light.cy))
    p.see("Recent", 3)
    p.settle(0.3)
    def said(f):
        """The list's lines, from its title to Recent."""
        lines = [tidy(l.text) for l in f.lines if l.rect.x < 420]
        return lines[lines.index("Workshop's host"):lines.index("Recent")] if "Workshop's host" in lines and "Recent" in lines else []
    was = said(p.now)
    p.shot(f"health-{'light' if p.light else 'dark'}.png")
    expect(any(re.search(r"OOM Killed .*\d", x) for x in was), f"it doesn't say when it was ended for want of memory: {was}")
    expect(any(re.search(r"Host .+ agents .+ of .+", l.text) for l in p.now.lines), "it doesn't say what takes the memory")
    for t in ("Workshop", "emory", "isk"): expect(any(t in x for x in was), f"nothing of {t} in {was}")
    top = lambda f: said(f)[:5]
    expect(any("Attic: Disk" in x for x in was), f"it says {was}")
    p.rig.link("near", "cut")                       # (come back, the host says anew how it is; the rows of the others' are as they are now)
    p.rig.link("near", "ok")
    p.until(lambda f: not any("Attic: Disk" in x for x in said(f)), "the host heard to be well again", 30)
    expect(top(p.now) == was[:5], f"it said {was[:5]}, and with the list still open {top(p.now)}")
    p.key("esc")
    p.gone("Recent", 2)
    p.press((light.cx, light.cy))
    p.see("Recent", 3)
    p.until(lambda f: not any("isk" in x for x in said(f)), "nothing wrong any more, once it's opened again", 3)
@check("P533-1", own=True, ways=(DARK,), s=60)
def front_told(p):
    "The host of your machine lists the chat in front of you, for every app of the mesh to know, and that it's no longer in front once another is"
    def fronts(host):
        with contextlib.closing(p.rig.host(host)) as h:
            return [x["session"] for x in h.ask("hello")["server"].get("front") or []]
    p.mine()
    one = p.rig.ids[p.key_of_chat]
    p.until(lambda f: one in fronts("workshop"), "it in front, as its host says", 15)
    p.mine()
    two = p.rig.ids[p.key_of_chat]
    p.until(lambda f: fronts("workshop") == [two], "the other in its place", 15)


@check("7-87", own=True, s=60)
def another_program_there(p):
    "Something else on the host's socket: the light's list says it answered, but not as a Baude host, in whole words, selected or not"
    p.quit()
    p.rig.link("near", "other")
    p.start()
    p.rest(2)
    near = sorted((c for c in p.now.controls if c.role == "button" and c.rect.bottom <= 46 and c.rect.x < p.edge and c.rect.w > 20), key=lambda c: c.rect.x)
    p.press((near[1].rect.cx, near[1].rect.cy))
    said = "it answered, but not as a Baude host"
    all = lambda f: " ".join(l.text for l in f.lines)
    p.until(lambda f: said in all(f), "why it isn't there", 6)
    p.settle(0.3, 4)
    l = next(l for l in p.now.lines if "Baude host" in l.text)
    p.shot("another-program.png")
    p.shot("another-program.png")
    p.drag((l.rect.x + 2, l.rect.cy), to=(l.rect.right - 2, l.rect.cy))
    p.rest(0.3)
    expect(said in all(p.now), f"selected it's {[x.text for x in p.now.lines if 'answered' in x.text or 'Baude host' in x.text]}")
    p.key("esc")
    p.rig.link("near", "ok")
    p.see("CLI default", 15)


@check("P759-1", own=True, ways=(DARK,), s=60)
def refused_said(p):
    "A host that refuses a chat's request says so over that chat's box, and only there"
    p.mine()
    p.rig.link("near", "deny", "input")
    head = Rect(p.edge, 0, 2000, 44)
    p.press(p.any("Permission mode", "Manual", inside=head))
    p.press(p.see("=Plan", 3, kind="text"))
    p.show("the shed is locked", 6)
    p.shot("refused.png")
    p.go_to(SECOND)
    p.lack("the shed is locked", 0.5)


@check("frame", own=True, ways=(DARK,), s=60)
def menu_rows_hold(p):
    "As the usage in the main menu is told, no row under it moves from beneath the pointer; off it, the usage takes the room it needs and no more"
    import os, signal
    from checks.accounts import under_limits
    chat = p.mine()
    here = p.rig.env("workshop")
    p.press(p.any("open-menu", "=Menu", "Main menu"))
    p.until(lambda f: len(under_limits(f)[1]) == 2, "its two limits", 10)
    p.key("esc")
    p.rest(1)
    p.quit()
    # (it can't be read now: one line of words, where two limits were; its host is another, that hasn't read it)
    (pathlib.Path(here.get("CLAUDE_CONFIG_DIR") or here["HOME"] + "/.claude") / "no_usage").write_text("true")
    p.rig.bounce("workshop", 0.2)
    p.start()
    p.go_to(chat)
    p.rest(1)
    pid = p.rig.d["pids"]["workshop"][0]
    os.kill(pid, signal.SIGSTOP)
    try:
        p.press(p.any("open-menu", "=Menu", "Main menu"))
        p.until(lambda f: f.find("Mesh") and f.find("Settings"), "the menu", 5)
        p.settle(0.4, 4)
        at = lambda f: {n: round(f.find(n, kind="text").rect.y) for n in ("Copy Transcript for an Issue", "Settings", "Mesh", "Send Feedback")}
        was = at(p.now)
        p.hover(p.see("Mesh", kind="text"))
        w = p.watch()
    finally:
        os.kill(pid, signal.SIGCONT)
    p.rest(3 * rigs.longer())
    frames = [f for f in w.stop().frames if f.find("Mesh")]
    moved = next((at(f) for f in frames if at(f) != was), None)
    expect(not moved, f"rows moved: {was} -> {moved}")
    p.hover(p.see("Copy Transcript for an Issue", kind="text"))
    said = p.see("Usage unavailable for this sign-in", 5)
    p.settle(0.3, 3)
    p.shot("menu-rows-hold.png")
    gap = p.now.find("Settings", kind="text").rect.y - p.now.find("Usage unavailable for this sign-in").rect.bottom
    expect(gap < 40, f"{gap} points are left empty under it")


@check("4-97", "6-298", "P793-1", own=True, ways=(DARK,), s=150)
def host_hangs(p):
    "This computer's host is there and doesn't answer: the box's line names its process, and Restart It ends that one and starts another"
    import os, signal
    root = p.rig.root
    e = p.rig.env("workshop")
    data = pathlib.Path(e["XDG_DATA_HOME"])
    pid = p.rig.d["pids"]["workshop"][0]
    lock = next((data / "baude/server").glob("host-*.lock"))
    expect(int(lock.read_text()) == pid, f"the lock's {lock.read_text()}'s, the rig's host is {pid}")
    # (the app has folders of its own in a rig: here it has its host's, and what starts one only says it was asked)
    bins = root / "hung-bins"
    bins.mkdir()
    (bins / "baude-headless").write_text(f"#!/bin/sh\necho \"$@\" > '{root}/asked-to'\n")
    (bins / "baude-headless").chmod(0o755)
    p.quit()
    p.more = {**p.more, "XDG_DATA_HOME": str(data), "BAUDE_BINS": str(bins)}
    p.start()
    p.go_to(SECOND)
    p.quit()
    os.utime(lock, (time.time() - 120,) * 2)
    os.kill(pid, signal.SIGSTOP)
    try:
        opened = time.time()
        p.start()
        p.show(f"Daemon (pid {pid}) is running but not answering", 10)
        said = time.time() - opened
        expect(said < 10 * rigs.longer(), f"it was said {said:.1f} s after the app was opened")
        p.settle(0.3, 4)
        p.shot("host-hangs.png")
        p.press(p.need("=Restart It"))
        pressed = time.time()
        p.show("Daemon restarting…", 3)
        until = time.time() + 25
        while time.time() < until and not (root / "asked-to").exists():
            p.rest(0.3)
        expect((root / "asked-to").exists() and (root / "asked-to").read_text().strip() == "serve", "another wasn't started")
        gone = subprocess.run(["ps", "-o", "stat=", "-p", str(pid)], capture_output=True, text=True).stdout.strip()
        expect(not gone or gone.startswith("Z"), f"the one that hung is still there: {gone}")
    finally:
        with contextlib.suppress(OSError):
            os.kill(pid, signal.SIGCONT)
    p.rig.start("workshop")
    p.until(lambda f: "not answering" not in f.all and "Daemon restarting" not in f.all and not f.find("=Restart It"), "the host again", 15)
    back = time.time() - pressed
    expect(back < 15 * rigs.longer(), f"the new one was up {back:.1f} s after Restart It")
    print(f"said after {said:.1f} s, back {back:.1f} s after the press")


@check("6-117", web=True)
def code_tab(p):
    "A file of code opens in a tab beside the chat, at the line that was said; closed, the bar of tabs goes with it"
    from checks.reading import word_at, to_top
    p.go_to("Files by their names")
    to_top(p)
    was = well(p)
    expect(not p.now.find("Close Tab"), "there's a bar of tabs with only a chat")
    p.press(word_at(p, "clock.py"))
    p.until(lambda f: f.find("clock.py", inside=Rect(p.edge, 40, p.now.size[0] - p.edge, 50)), "its tab", 4)
    p.settle(0.3)
    names = [tidy(l.text) for l in sorted((l for l in p.now.lines if p.edge < l.rect.x and 46 <= l.rect.cy < 90), key=lambda l: l.rect.x)]
    expect(names and names[0] == "Chat", f"the chat isn't the first of {names}")
    if isinstance(p, Web):
        # (⌘W is the browser's: the × at the tab's end)
        p.press(p.until(lambda f: next((c for c in f.controls if c.role == "button" and c.rect.w == 20 and 40 < c.rect.y < 80 and c.rect.x > p.now.size[0] - 60), None), "the tab's ×"))
    else:
        p.key("cmd+w")
    p.until(lambda f: abs(well(p, f).y - was.y) < 1 and not f.find("=Chat", inside=Rect(p.edge, 40, p.now.size[0] - p.edge, 50)), "the bar gone with it", 3)


@check("6-125", web=True)
def sides_glide(p):
    "Either side bar goes as it came: one way, in one motion, in about the same time"
    p.go_to(SECOND)
    p.settle(0.3)
    edges = lambda f: (round(well(p, f).x, 1), round(well(p, f).right, 1))
    for key, at in (("ctrl+b", 0), ("ctrl+opt+b", 1)):
        took = []
        for _ in range(2):
            with p.watch() as w:
                p.key(key)
                p.rest(0.6)
            xs = [(f.ms, edges(f)[at]) for f in w.frames]
            steps = [(m, b - a) for (_, a), (m, b) in zip(xs, xs[1:]) if abs(b - a) > 0.5]
            expect(steps, f"{key}: nothing moved")
            expect(all(s > 0 for _, s in steps) or all(s < 0 for _, s in steps), f"{key}: it went back and forth: {[x for _, x in xs]}")
            took.append(steps[-1][0] - steps[0][0])
        expect(abs(took[0] - took[1]) < 120 and max(took) < 600, f"{key}: one way took {took[0]} ms, the other {took[1]}")


@check("P564-1", ways=(Way(False, (390, 780)), Way(True, (390, 780))), web=True)
def bot_in_header(p):
    "On a phone's width a Bot's chat has its round picture before its name in the bar; another chat has its name alone"
    p.go("Juniper")
    top = Rect(0, 0, 390, 56)
    name = p.see("=Juniper", 4, kind="text", inside=top).rect
    p.settle(0.3)
    get = p.pixels()
    ground = get(388, 52)
    far = lambda x, y: sum(abs(a - b) for a, b in zip(get(x, y), ground)) > 40
    wide = sum(far(name.x - k / 2, name.cy) for k in range(8, 90)) / 2
    expect(20 <= wide <= 40, f"before its name there's {wide} pt of a picture")
    p.press(p.any("=Back", "Back", inside=top))
    p.go("Sweep the attic stairs")
    name = p.see("Sweep", 4, kind="text", inside=top).rect
    p.settle(0.3)
    p.shot("chat-390.png")


@check("3-95", own=True, s=60)
def moved_out_kept(p):
    "A view in a window of its own is there again after a restart, in a window of its own"
    from checks import docker
    docker.open_it(p)
    name = docker.names(p.now)[0]
    p.press(p.need("Move to Its Own Window"))
    p.until(lambda f: len(p.windows) == 2, "a window of its own", 5)
    p.rest(2)
    p.again()
    p.until(lambda f: len(p.windows) == 2, "both windows again", 12)
    p.window(1)
    p.until(lambda f: name in docker.names(f) and not f.find("New session"), "Docker in it, by itself", 10)


@check(web=True)
def edge_dragged(p):
    "The side panel's edge dragged there and back over a long chat: every frame has its words, laid out for the width it has, and they end as they were"
    p.go_to(SECOND)
    if well(p).right > p.now.size[0] - 60:
        p.key("ctrl+opt+b")
        p.until(lambda f: well(p, f).right < f.size[0] - 100, "the side panel", 4)
    p.settle(0.5)
    was = well(p)
    w = p.watch()
    p.grab((was.right, 400))
    for x in [*range(0, -200, -10), *range(-200, 0, 10), 0]:
        p.move((was.right + x, 400))
        p.rest(0.016)
    p.drop()
    p.rest(0.4)
    w.stop()
    now = well(p)
    expect(abs(now.right - was.right) < 2, f"it ends at {now.right}, it was at {was.right}")
    least = min(well(p, f).w for f in w.frames)
    expect(least < was.w - 60, f"it was never narrower than {least} of {was.w}")
    w.never_blank(inside=lambda f: well(p, f), least=6)
    for f in w.frames:
        r = well(p, f)
        out = [l.text for l in f.lines if l.rect.x > r.x + 4 and l.rect.x < r.right - 60 and 60 < l.rect.cy < r.bottom - 90 and l.seen.right > r.right + 1]
        expect(not out, f"in frame {f.n} {out[:2]} go past the chat's edge at {r.right}")


@check("6-123", web=True)
def ends_there(p):
    "The chat, the Inbox and Settings scroll as far as their content: twice as far a turn of the wheel moves nothing more, and the last of it is in sight"
    p.go_to(SECOND)
    for name, open_it in (("the chat", lambda: None), ("the Inbox", lambda: p.press("=Inbox")), ("Settings", lambda: p.key("cmd+,"))):
        open_it()
        p.rest(0.8)
        at = (p.now.size[0] / 2 + 100, 400)
        def lines():
            """What's there once it's turned as far as it goes, by its words; words that count or tell the time go on changing by themselves."""
            p.scroll(at, 60000)
            p.rest(0.6)
            return {l.text: round(l.rect.y) for l in p.now.lines if l.rect.x > p.edge and l.rect.y > 60 and not re.search(r"\d", l.text)}
        # (a row may come or go meanwhile, which moves the rest: looked at again)
        for n in range(3):
            a, b = lines(), lines()
            both = a.keys() & b.keys()
            if both and all(a[t] == b[t] for t in both): break
        else:
            raise Wrong(f"{name} went on past its end: {[(t, a[t], b[t]) for t in both if a[t] != b[t]][:4]}")
        tall = p.now.size[1]
        low = max((l.rect.bottom for l in p.now.lines if l.rect.x > p.edge and 60 < l.rect.y < tall - 100), default=0)
        expect(low > tall * 0.6, f"the last of {name} ends at {low}, high above its foot")
        p.key("esc")


@check("2-54", "3-13", "4-95", "6-296", own=True, ways=(DARK,), s=100)
def restart_waits(p):
    "A restart that waits is said at once with how much it waits for; Details lists that and holds the restart while it's open, with Restart and Force Restart; shut, it goes off once the work's done, counts what's to stop, and the chat goes on"
    h = p.rig.host("workshop")
    ask = lambda: h.ask("restart_status")
    title = p.mine()
    p.say("STEPS 1 16")                         # (a call at work is what a restart waits for)
    p.until(lambda f: any(b.get("name") == title for b in ask()["blockers"]), "its command at work", 8)
    p.key("cmd+k"); p.see("out of", 6)
    p.type("Restart Daemon"); p.settle(0.2, 4)
    p.key("enter")
    p.until(lambda f: f.find("Force Restart") and f.find("=Restart"), "its question", 5)
    p.press(p.need("=Restart", kind="control"))
    p.until(lambda f: any(l.text.startswith("Restarting the daemon once") for l in f.lines), "that it waits", 3)
    p.settle(0.4, 4)
    p.press(p.need("Details"))
    p.until(lambda f: f.find("Force Restart") and f.find("=Restart") and f.find("See Thread"), "what it waits for", 4)
    p.settle(0.4, 4)
    p.shot("restart-waits.png")
    f = p.now
    see, force = f.find("See Thread").rect, f.find("Force Restart").rect
    over = [r for r in (Rect(*x[:4]) for x in f.raw["fill"]) if r.holds(see.cx, see.cy) and r.holds(force.cx, force.cy)]
    expect(any(abs(r.w - 560) < 1 for r in over), f"it isn't 560 wide: {[r.w for r in over]}")
    rows = [c.rect for c in f.controls if tidy(c.name) == "See Thread"]
    expect(all(round(b.y - a.y) == round(rows[1].y - rows[0].y) for a, b in zip(rows, rows[1:])), f"a row of what it waits for is over more than one line: {rows}")
    def held(f):
        try: return ask()
        except OSError: raise Wrong("it went off while Details was open") from None
    p.until(lambda f: held(f)["paused"], "the restart held", 4)
    p.until(lambda f: not any(b.get("name") == title for b in held(f)["blockers"]), "its command done", 25)
    p.rest(1.5)
    expect(ask()["pending"], "it went off while Details was open")
    w = p.watch()
    p.key("esc")

    def gone(_):
        try:
            ask()
        except OSError:
            return True
    p.until(gone, "its host gone once Details is shut", 20)
    p.until(lambda f: f.find("Daemon restarted"), "that it has restarted", 30)      # (it starts again in its own place)
    w.stop()
    expect(any(f.has("restarting") for f in w.frames), "it never said that it's restarting")
    words = p.fresh("still there")
    p.say(words)
    p.until(lambda f: p.host_has(words), "the host to have what's sent after", 15)


@check("1-106", own=True, ways=(DARK,), s=100)
def notified(p):
    "A chat that ends or asks while the person's elsewhere posts the system's notification, with its name and what it said, and pressed it's opened; in front of them it posts none"
    wire = p.rig.root / "apps" / p.name / "wire"
    told = lambda: re.findall(r"! notify (.*)", wire.read_text(errors="replace"))
    first = p.mine()
    p.say(p.fresh("looked at"))
    p.show("The short answer is", 20)
    p.done()
    p.rest(1.5)
    expect(not told(), f"it was notified in front of the person: {told()}")
    p.say("SLOW 40")
    p.until(p.is_working, "working", 6)
    p.verb('call looked {"on":false}')
    p.until(lambda f: told(), "a notification of its end", 20)
    expect(len(told()) == 1 and told()[0].startswith(first + " | ") and len(told()[0]) > len(first) + 6, f"it says {told()}")
    p.verb('call looked {"on":true}')
    p.rest(0.5)
    second = p.mine()
    asked = p.rig.ids[p.key_of_chat]
    p.say("ASK")
    p.verb('call looked {"on":false}')
    p.until(lambda f: len(told()) == 2, "a notification that it asks", 12)
    expect(told()[1].startswith(second + " | "), f"it says {told()[1]}")
    p.verb('call looked {"on":true}')
    p.go_to(first)
    p.verb('call opened ' + json.dumps({"host": "here", "id": asked}))
    p.until(lambda f: f.page == asked, "the chat it's about in front", 5)


@check("6-134", "P762-1", own=True, ways=(DARK,), s=60, web=True)
def said_picked(p):
    "The words of an error over the message box, and of a dialog, are picked by a drag or three presses and copied; the message box has the keys again after it"
    p.mine()
    p.say("SLOW 200")
    p.until(p.is_working, "working", 6)
    p.type("/cd /tmp")
    p.key("cmd+enter")
    line = p.until(lambda f: next((l for l in f.lines if "before changing folder" in l.text), None), "why it can't", 5)
    p.rest(0.4)
    line = next(l for l in p.now.lines if "before changing folder" in l.text)
    y = line.rect.cy
    p.move((line.rect.x + 1, y))
    p._button(True, 0, 1)
    p.move((line.rect.x + line.rect.w * 0.4, y), 6)
    p._button(False, 0, 1)
    p.rest(0.2)
    p.shot("error-picked.png")
    p.key("cmd+c")
    said = p.copied()
    expect(tidy(line.text).startswith(tidy(said)) and 8 < len(said) < len(line.text), f"copied {said!r} of {line.text!r}")
    p.press((line.rect.x + 40, y), times=3)
    p.rest(0.2)
    p.key("cmd+c")
    expect(tidy(p.copied()) == tidy(line.text), f"three presses copied {p.copied()!r} of {line.text!r}")
    p.type("still here")
    p.until(lambda f: "still here" in (p.box.value or ""), "the box to have the keys", 2)
    p.key("cmd+k"); p.see("out of", 6)
    p.type("Quit Baude"); p.rest(0.6)
    p.key("enter")
    p.until(lambda f: f.find("=Quit") and f.find("Cancel"), "the question", 5)
    p.rest(0.6)
    body = next(l for l in p.now.lines if "its daemon and Emission" in l.text)
    p.move((body.rect.x + 1, body.rect.cy))
    p._button(True, 0, 1)
    p.move((body.rect.x + body.rect.w * 0.9, body.rect.cy), 6)
    p._button(False, 0, 1)
    p.rest(0.2)
    p.key("cmd+c")
    expect(len(p.copied()) > 8 and tidy(p.copied())[:12] in tidy(body.text), f"of the dialog it copied {p.copied()!r}, not {body.text!r}")
    p.key("esc")
    p.until(lambda f: not f.find("Cancel"), "it closed", 2)


@check("6-126", ways=(DARK,), s=60)
def still_motion(p):
    "Asked for less motion, the left bar, the side panel, a menu and a dialog are in their end state in the first frame they're in"
    p.go_to(SECOND)
    p.verb('shell looks {"dark":true,"still":true}')
    p.rest(0.5)
    if p.now.find("Processes"):
        p.key("ctrl+opt+b")
        p.rest(0.5)
    places = lambda f: tuple(tuple(round(x) for x in s[:4]) for s in f.raw["scroll"] if s[3] > 200)
    for what, does in (("the left bar shut", "ctrl+b"), ("the left bar", "ctrl+b"), ("the side panel", "ctrl+opt+b"), ("the side panel shut", "ctrl+opt+b")):
        w = p.watch()
        p.key(does)
        p.rest(0.6)
        w.stop()
        chat = [next((s for s in sorted(places(f), key=lambda s: -s[2])), None) for f in w.frames]
        seen = [c for i, c in enumerate(chat) if not i or c != chat[i - 1]]
        expect(len(seen) == 2, f"{what}: the chat was at {seen}")
    for what, does, words in (("a menu", lambda: p.press(p.any("=Menu", "Main menu")), "Changelog"), ("the palette", lambda: p.key("cmd+k"), "out of")):
        w = p.watch()
        does()
        p.rest(0.6)
        w.stop()
        # (by its right edge: the palette's count grows leftwards as more names come)
        side = (lambda r: r.right) if words == "out of" else (lambda r: r.x)
        at = [(round(side(t.rect)), round(t.rect.y), t.ink) for f in w.frames for t in f.texts if words in t.text]
        expect(at and len(set(at)) == 1, f"{what} was at {sorted(set(at))}")
        p.key("esc")
        p.rest(0.4)


@check("6-111", ways=(DARK,), s=40)
def beside_buttons(p):
    "On a Mac what's in the bar begins right of the window's own buttons, on the bar's middle, with the left bar there or shut, and nothing's under them"
    p.go_to(SECOND)
    for _ in range(2):
        p.settle(0.3, 4)
        bar = [c for c in p.now.controls if c.rect.y < 46 and c.rect.bottom <= 47 and c.rect.w > 2 and c.role == "button"]
        first = min(bar, key=lambda c: c.rect.x)
        expect(first.rect.x >= 78, f"{first.name!r} is under them, at {first.rect}")
        expect(all(abs(c.rect.cy - 23) <= 0.5 for c in bar), f"not on the middle: {[(c.name, c.rect.cy) for c in bar if abs(c.rect.cy - 23) > 0.5]}")
        under = [l.text for l in p.now.lines if l.seen.h > 1 and l.seen.y < 46 and l.seen.x < 78]
        expect(not under, f"{under} is under them")
        p.key("ctrl+b")


@check("6-127", ways=(DARK,), s=80)
def icons_level(p):
    "An icon is on the middle of the words beside it, in the chat, its header, the lists, a menu, the side panel, the Inbox and Settings"
    p.go_to(SECOND)

    def level(where, first=None):
        """`first`: the words what's in front begins with: what's drawn before them is under it."""
        f, off = p.now, []
        drawn = f.texts[next(i for i, t in enumerate(f.texts) if t.text == first) - 1:] if first else f.texts
        for x in drawn:
            if not x.icon or x.rect.w > 26 or not x.seen.h:
                continue
            beside = [t for t in drawn if not t.icon and t.text.strip() and -1 <= t.rect.x - x.rect.right < 16 and abs(t.rect.cy - x.rect.cy) < 9]
            if beside and abs(beside[0].rect.cy - x.rect.cy) > 1:
                off.append((x.icon, beside[0].text[:20], round(beside[0].rect.cy - x.rect.cy, 1)))
        expect(not off, f"{where}: {off[:5]}")

    p.settle(0.3, 4)
    level("a chat")
    p.press(p.any("=Menu", "Main menu"))
    p.rest(0.5)
    level("the menu")
    p.key("esc")
    p.key("ctrl+opt+b")
    for page in ("Processes", "Subagents", "Files", "Git"):
        p.press(p.need("=" + page, kind="control"))
        p.rest(0.7)
        level(page)
    p.key("ctrl+opt+b")
    p.press("=Inbox")
    p.rest(0.7)
    level("the Inbox")
    p.key("cmd+,")
    p.rest(0.7)
    level("Settings", "General")


@check("7-32", ways=(DARK,), s=60)
def edge_smooth(p):
    "The side panel's edge dragged to and fro for 4 s over a chat of ten thousand turns: of 100 frames 95 take less than 33 ms and none over 120"
    p.go_to("Ten thousand turns")
    if well(p).right > p.now.size[0] - 60:
        p.key("ctrl+opt+b")
        p.until(lambda f: well(p, f).right < f.size[0] - 100, "the side panel", 4)
    p.settle(0.5)
    was = well(p)
    w = p.watch()
    p.grab((was.right, 400))
    end = time.time() + 4
    x, step = 0, -9
    while time.time() < end:
        x += step
        if not -220 < x < 0:
            step = -step
        p.move((was.right + x, 400))
        p.rest(0.012)
    p.drop()
    took = sorted(w.cost())
    expect(len(took) > 60, f"only {len(took)} frames in 4 s")
    late = took[int(len(took) * 0.95)]
    print(f"{len(took)} frames, 95 of 100 under {late:.1f} ms, the slowest {took[-1]:.1f}")
    expect(late < 33 and took[-1] < 120, f"95 of 100 took up to {late:.0f} ms, the slowest {took[-1]:.0f}")


def side_pages(p):
    """The side panel opened, and its pages' buttons by name, as many as are in sight."""
    if well(p).right > p.now.size[0] - 60:
        p.key("ctrl+opt+b")
        p.until(lambda f: well(p, f).right < f.size[0] - 100, "the side panel", 4)
        p.settle(0.4, 5)
    left = p.box.rect.right + 4
    at = sorted((c for c in p.now.controls if c.role == "button" and c.rect.x > left and 40 < c.rect.y < 60 and c.rect.h > 24 and c.rect.right <= p.now.size[0]), key=lambda c: c.rect.x)
    return {n: c.rect for n, c in ((tidy(str(c.value or c.name)), c) for c in at) if len(n) > 1}


def room_of(p):
    """The side panel, from the chat's edge to the window's."""
    return Rect(well(p).right, 90, p.now.size[0] - well(p).right, p.now.size[1] - 90)


@check("6-129", ways=(DARK, LIGHT))
def columns_level(p):
    "Two chats side by side begin and end at one height, their boxes and the rows under them too; what rules off one column is level with what rules off the next"
    p.go_to(SECOND)
    p.key("cmd+p")
    p.see("Kubernetes", 3)
    p.key("enter")
    p.until(lambda f: sum(l.text.startswith(SECOND[:4]) and 48 < l.rect.y < 72 and l.rect.x > p.edge for l in f.lines) == 2, "two tiles", 3)
    p.settle(0.3)
    p.press(p.row("Repaint the hands"))
    p.see("Repaint", 5, inside=Rect(p.edge, 40, 2000, 40))
    p.settle(0.5, 5)
    f = p.now
    tall = f.size[1]
    tiles = sorted({(round(c.rect.x), round(c.rect.y, 1), round(c.rect.bottom, 1)) for c in f.controls if c.role == "group" and c.rect.h > tall * 0.6 and c.rect.w > 200 and c.rect.x > p.edge - 2})
    boxes = [c.rect for c in f.controls if c.role == "field" and c.rect.y > tall - 90 and c.rect.x > p.edge]
    expect(len(boxes) == 2, f"{len(boxes)} message boxes")
    expect(abs(boxes[0].y - boxes[1].y) <= 1 and abs(boxes[0].bottom - boxes[1].bottom) <= 1, f"the boxes are at {[(b.y, b.bottom) for b in boxes]}")
    for n, what in ((1, "begin"), (2, "end")):
        at = [t[n] for t in tiles if t[0] > p.edge - 2]
        near = [(a, b) for a in at for b in at if 1 < abs(a - b) < 6]
        expect(tiles and not near, f"the tiles {what} at {tiles}")
    # (a thin line of one column a few points off one of its neighbour's reads as a mistake)
    lines = [(x, y + h / 2, w) for x, y, w, h in (m[4:8] for m in f.raw["fill"]) if 0 < h <= 1.6 and w > 120 and (y < 110 or y > tall - 110)]
    off = [(a, b) for a in lines for b in lines if a[0] + a[2] <= b[0] + 2 and 1 < abs(a[1] - b[1]) < 10]
    expect(not off, f"lines a little off each other: {off[:3]}")
    foot = [l.rect.cy for l in f.lines if l.rect.y > boxes[0].bottom and l.rect.x > p.edge and l.rect.cy > tall - 40]
    expect(foot and max(foot) - min(foot) <= 2, f"the rows under them are at {sorted(set(foot))}")


@check("4-92", own=True, ways=(DARK,), s=100)
def panel_ends(p):
    "Each page of the side panel with more than there's room for ends with 10 under its last row, in a low window"
    p.go_to("Files by their names")
    side_pages(p)
    ends = {}
    pages = {"Files by their names": ("Files", "Git", "Signal"), "Juniper": ("Memory", "Tasks", "Files")}
    for chat, names in pages.items():
        p.resize(1100, 760)
        p.settle(0.2, 4)
        p.press(p.row(chat))
        p.settle(0.6, 6)
        p.resize(1100, 340)
        p.settle(0.4, 5)
        for name in names:
            at = side_pages(p).get(name)
            if not at: continue
            p.press((at.cx, at.cy))
            p.settle(0.8, 6)
            room = room_of(p)
            def area():
                r = [Rect(*s[:4]) for s in p.now.raw["scroll"] if s[0] > room.x - 2 and s[3] > 100]
                return max(r, key=lambda r: r.w * r.h) if r else None
            try: p.until(lambda f: area() and any(l.rect.x > area().x and l.rect.y > area().y for l in f.lines), f"{name}'s rows", 8)
            except Wrong: continue
            p.settle(0.5, 4)
            a = area()
            deep = lambda f: f.scrolled(a) or 0
            p.scroll((a.cx, a.cy), 60000)
            try: p.until(lambda f: deep(f) > 0, "it scrolled", 1.5)
            except Wrong: continue                  # (all of it fits)
            p.settle(0.4, 3)
            boxes = [Rect(*m[:4]) for m in p.now.raw["fill"] if m[0] >= a.x - 1 and m[0] + m[2] <= a.right + 1 and m[2] > a.w * 0.8 and m[3] > 18]
            boxes += [c.rect for c in p.now.controls if c.role in ("button", "row", "link") and c.rect.x >= a.x - 1 and c.rect.w > a.w * 0.6]
            ends[f"{chat[:7]}: {name}"] = round(a.bottom - max((b.bottom for b in boxes if b.y < a.bottom), default=0), 1)
            p.shot(f"panel-end-{name}.png".replace(" ", "-"))
    expect(len(ends) >= 3, f"only {ends} had more than there's room for")
    expect(all(abs(x - 10) <= 1 for x in ends.values()), f"under the last row there's {ends}")


@check("6-130", web=True, ways=tuple(Way(False, (w, 760)) for w in (800, 1200, 1900)), s=90)
def insets(p):
    "What fills the chat, the Inbox and the side pages stands as far from its left as from its right, in a narrow window and a wide one"
    def uneven(area):
        r = [Rect(*m[4:8]) for m in p.now.raw["fill"] if m[8][6:] != "00"]
        r = [x for x in r if x.x > area.x + 1 and x.right < area.right - 1 and x.w > area.w * 0.7 and x.h > 8 and x.y >= area.y and x.bottom < area.bottom]
        # (one that shares its line, as the Inbox's search with its filters, ends where they begin)
        shares = lambda x: any(c.role == "button" and c.rect.x >= x.right and c.rect.right < area.right and x.y < c.rect.cy < x.bottom for c in p.now.controls)
        r = [x for x in r if not shares(x)]
        return sorted({(round(x.x - area.x, 1), round(area.right - x.right, 1)) for x in r if abs((x.x - area.x) - (area.right - x.right)) > 1}), len(r)
    bad, n = {}, 0
    def look(name, area):
        nonlocal n
        off, some = uneven(area)
        n += some
        if off: bad[name] = off
    p.go_to(SECOND)
    look("the chat", well(p))
    p.press("=Inbox"); p.settle(0.4, 5)
    look("the Inbox", well(p))
    p.shot(f"insets-inbox-{p.now.size[0]:.0f}.png")
    p.go_to(SECOND)
    for name, at in side_pages(p).items():
        p.press((at.cx, at.cy))
        p.settle(0.4, 5)
        look(name, room_of(p))
    p.shot(f"insets-{p.now.size[0]:.0f}.png")
    expect(n > 5, f"only {n} cards seen")
    expect(not bad, f"left and right differ: {bad}")


@check("6-135", ways=(DARK, LIGHT), s=120)
def nothing_stale(p):
    "After a menu, a dialog, another page and a chat scrolled, opened and shut over each other, what's on screen is to the pixel what it is once all of it is laid out and drawn anew"
    import side as sides
    p.go_to("Repaint the hands")
    size = tuple(p.now.size)
    def picture():
        path = p.shot(f"stale-{os.getpid()}-{id(p)}.png")
        data = bytearray(subprocess.run([sides.FFMPEG, "-v", "error", "-i", str(path), "-f", "rawvideo", "-pix_fmt", "rgb24", "-"], capture_output=True, check=True).stdout)
        w, h = sides.png_size(path)
        # (a state's dot pulses and the caret blinks: left out)
        for r in [t.rect for t in p.now.texts if t.icon] + [c[0] for c in p.now.carets]:
            if r.w > 20: continue
            x, wide = max(0, int((r.x - 3) * w / size[0])), int((r.w + 6) * w / size[0])
            for y in range(max(0, int((r.y - 3) * w / size[0])), min(h, int((r.bottom + 3) * w / size[0]))):
                data[(y * w + x) * 3:(y * w + x + wide) * 3] = bytes(wide * 3)
        return bytes(data), (w, h)
    def same(what):
        p.move((p.edge + 200, 20))                 # (off everything that lights up)
        for n in range(2):
            p.settle(0.5, 6)
            a, (w, h) = picture()
            p.resize(size[0] - 40, size[1] - 30)
            p.settle(0.3, 4)
            p.resize(*size)
            p.settle(0.5, 6)
            b, _ = picture()
            if a == b: return
            rows = [y for y in range(h) if a[y * w * 3:(y + 1) * w * 3] != b[y * w * 3:(y + 1) * w * 3]]
            cols = [i // 3 for y in rows[:40] for i in range(0, w * 3, 3) if a[y * w * 3 + i:y * w * 3 + i + 3] != b[y * w * 3 + i:y * w * 3 + i + 3]]
            k = w / size[0]
            patch = Rect(min(cols) / k, rows[0] / k, (max(cols) - min(cols) + 1) / k, (rows[-1] - rows[0] + 1) / k)
        p.shot("stale.png")
        raise Wrong(f"after {what} it isn't what it is drawn anew, at {[round(x) for x in patch[:4]]}")
    p.scroll(p.pane, 500); p.rest(0.1); p.scroll(p.pane, -160)
    same("the chat scrolled")
    p.press(p.any("=Menu", "Main menu")); p.see("Open in Record", 3); p.settle(0.2)
    p.key("esc"); p.gone("Open in Record", 2)
    same("the menu opened and shut")
    p.key("cmd+,"); p.see("Telemetry", 4); p.settle(0.2)
    p.key("esc"); p.gone("Telemetry", 3)
    same("Settings opened and shut")
    p.press("=Inbox"); p.settle(0.3, 5)
    same("the Inbox opened")
    p.go_to(SECOND)
    p.key("ctrl+opt+b"); p.see("Processes", 4); p.settle(0.3, 4)
    p.key("ctrl+opt+b"); p.gone("Processes", 4)
    same("the side panel opened and shut")


@check("P804-1", own=True, s=90, ways=(DARK,))
def health_kill_said(p):
    "This computer's host killed for want of memory: the light is a warning, its list says so by the host's name with when, and it stays while the list is open though the host has been told it's seen"
    pid = p.rig.d["pids"]["workshop"][0]
    p.quit()
    os.killpg(pid, signal.SIGKILL)
    at = p.rig.root / "home/Library/Logs/DiagnosticReports"
    at.mkdir(parents=True, exist_ok=True)
    (at / "JetsamEvent-made-up.ips").write_text('{"bug_type":"298"}\n' + json.dumps({"processes": [{"pid": pid, "name": "baude-daemon", "reason": "vm-pageshortage"}]}))
    p.rig.bounce("workshop", 0.5)
    h = p.rig.host()
    p.start()
    p.see("New session", 20)
    near = sorted((c for c in p.now.controls if c.role == "button" and c.rect.bottom <= 46 and c.rect.x < p.edge and c.rect.w > 20), key=lambda c: c.rect.x)
    p.press((near[1].rect.cx, near[1].rect.cy))
    p.see("OOM Killed", 10)
    p.see("Workshop's host", 2)
    p.shot("health-kill.png")
    p.rest(4)
    p.see("OOM Killed", 1)
    p.key("esc")
    p.gone("OOM Killed", 5)
    p.rest(3)
    p.press((near[1].rect.cx, near[1].rect.cy))
    p.see("Recent", 3)
    p.rest(1)
    p.lack("OOM Killed")
    h.close()
