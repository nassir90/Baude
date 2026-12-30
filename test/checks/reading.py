"""D-16 to D-24, D-47: reading a chat, switching between them, searching."""
import colorsys
import pathlib
import re
import subprocess
import sys
import time
import urllib.parse

import rig as rigs
from checks import *

TAGS = ("<baude-", "</baude-", "<task-notification", "<task-id", "<system-reminder", "<ci-monitor", "<command-name", "<command-args", "<local-command", "<pasted_content", "Caveat: the messages below", "[Request interrupted", "\x1b[", "[32m")


def switched(p, title, words, frames, s=6):
    """Opens a chat from the list; its words are there within so many frames of the press let go (a hand holds it some frames), and it's never blank."""
    row = p.row(title)
    w = p.watch()
    p.press(row)
    p.until(lambda f: f.has(words, p.pane), words, s)
    p.rest(0.2)
    up = p.last("up")
    first = next((f for f in w.stop().frames if f.n > up["n"] and f.has(words, p.pane)), None)
    expect(first, f"{words!r} never showed")
    quick(first.n - up["n"] <= frames, f"{title!r} came {first.n - up['n']} frames after the press ({first.ms - up['ms']} ms), not {frames}")
    w.never_blank(inside=p.pane)


def last_line(p):
    p.until(lambda f: len(f.words(p.pane)) > 60, "its text", 8)
    lines = [l for l in p.read() if p.pane.holds(l.seen.cx, l.seen.cy) and l.seen.h >= l.rect.h - 1 and len(l.text) > 14]
    expect(lines, "nothing to read in the chat")
    return tidy(lines[-1].text)


@check("D-16", "6-90", "7-30", web=True)
def switch_seen(p):
    "A chat seen before shows its text in the next frames, where it was left; none is blank on the way"
    p.go_to("Fix the slow clock")
    a = last_line(p)
    p.go_to("Repaint the hands")
    b = last_line(p)
    for title, words in (("Fix the slow clock", a), ("Repaint the hands", b), ("Fix the slow clock", a)):
        switched(p, title, words, 2)
    p.scroll(p.pane, -900)
    p.rest(0.4)
    kept = last_line(p)
    p.go_to("Repaint the hands")
    switched(p, "Fix the slow clock", kept, 2)


@check("D-16", "3-43", own=True, ways=(DARK,), s=60)
def switch_far(p):
    "On a slow host, a chat seen before is as quick, and one never seen isn't a blank screen on its way"
    p.go_to("Fix the slow clock")
    a = last_line(p)
    p.go_to("Repaint the hands")
    p.rig.link("near", "slow")
    switched(p, "Fix the slow clock", a, 3)
    row = p.row("The lamp in every language")
    w = p.watch()
    p.press(row)
    # (Rust's page is bare till it's read; here a spinner says it's being, up by 200 ms)
    spins = lambda f: any("Reading the history…" in t[2:4] for t in f.tree.values())
    p.until(spins, "its spinner", 1)
    p.rest(0.2)
    get, c, reading = p.pixels(), p.pane, spins(p.now)
    if reading:
        ground = get(c.x + 6, c.cy)
        far = max(sum(abs(a - b) for a, b in zip(get(c.cx + x / 2, c.cy + y / 2), ground)) for x in range(-24, 25) for y in range(-24, 25))
        expect(far > 90, f"its spinner can't be seen after 200 ms: {far} from the ground")
    p.until(lambda f: f.has("lamp", p.pane), "its newest page", 12)
    p.rest(0.3)
    fs = w.stop().frames
    for f in fs:
        expect(spins(f) or any(l.seen.meets(p.pane) for l in f.lines), f"a blank page in frame {f.n}, {f.ms - fs[0].ms} ms in")
    expect(not spins(fs[-1]), "it spins on")


@check("D-16", "5-11", own=True, ways=(DARK,), s=60)
def far_first_words(p):
    "A long chat on a slow host shows its last words with no more than their own part of it come over, and the rest comes behind without moving them"
    p.rest(1)
    p.rig.link("near", "slow")
    p.rest(1)
    row = p.row("Ten thousand turns")
    x, y = row.seen.cx, row.seen.cy
    _, before = p.rig.went()
    began = time.time()
    p.press((x, y))
    p.until(lambda f: f.has("lamp --night 99", p.pane), "its last words", 12)
    took, (_, now) = time.time() - began, p.rig.went()
    # (65 KB is that part; the rest is what its host says meanwhile of the chat, its folder and the chats at work. All of its last page was 350)
    expect(now - before < 200_000, f"{(now - before) // 1000} KB came before its first words")
    quick(took < 2, f"its first words took {took:.1f} s at 250 ms each way and 200 kB/s")
    p.settle(0.3, 5)
    def places(f):                              # (said once, so there's no mistaking it)
        all = [l for l in f.lines if l.seen.meets(p.pane)]
        return {l.text: l.seen.y for l in all if sum(o.text == l.text for o in all) == 1}
    was = places(p.now)
    expect(len(was) > 5, f"hardly anything to read: {list(was)}")
    p.until(lambda f: p.rig.went()[1] - before > 300_000, "the rest of its last page", 8)
    p.rest(0.6)
    moved = {t: (was[t], y) for t, y in places(p.now).items() if t in was and abs(was[t] - y) >= 1}
    expect(not moved, f"moved as the rest came: {moved}")


@check("D-16", own=True, ways=(DARK,), s=70)
def switch_away(p):
    "A chat seen before is there with its host out of reach, over a quit too, and goes on from there as the host's back"
    title = p.mine()
    words, more = p.fresh("the glass is dusty"), p.fresh("and wiped")
    p.say(words)
    p.until(lambda f: p.bubble(words, f), words)
    p.done()
    p.rest(3)
    p.quit()
    p.rig.link("near", "cut")
    p.start(WIDE)
    p.go_to(title)
    p.see(words, 5, inside=p.pane)
    p.rig.link("near", "ok")
    p.rest(8)
    w = p.watch()
    p.say(more)
    p.until(lambda f: p.bubble(more, f), more)
    p.done()
    p.rest(1)
    w.stop().always(words, inside=p.pane).never_twice(words, inside=p.pane)
    expect(p.host_has(more) == 1, f"the host has it {p.host_has(more)} times")


@check("D-17", "7-31", web=True)
def tall(p):
    "Messages taller than the window scroll both ways without a jump"
    p.go_to("Messages taller than the window")
    pane = p.pane
    for dy, way in ((-2500, -1), (-2500, -1), (1800, 1), (-600, -1)):
        w = p.watch()
        p.fling(pane, dy)
        p.settle(0.3, 6)                        # (all of one throw is over before the next, the other way)
        w.stop().smooth(pane, way).never_blank(inside=pane)
        expect(len([f for f in w.frames if not f.same]) > 8, "it didn't glide")


@check("D-17", web=True)
def tall_with_pictures(p):
    "A chat of pictures scrolls without a jump while they come"
    p.go_to("Three hundred pictures")
    p.settle(0.5, 5)                            # (one of its last comes from a file: it's to have come before the chat's moved)
    pane = p.pane
    for dy, way in ((-3000, -1), (-3000, -1), (2000, 1)):
        w = p.watch()
        p.fling(pane, dy)
        p.rest(0.5)
        p.settle(0.3, 8)                        # (a page may still be at what the wheel told it)
        w.stop().smooth(pane, way)


def through(p, turns=60, up=True):
    """Every screenful of a chat, from its end up."""
    pane = p.pane
    for _ in range(turns):
        yield p.now
        was = p.now.scrolled(pane), p.now.words(pane)
        p.scroll(pane, pane.h * (-0.8 if up else 0.8))
        try:
            p.until(lambda f: f.words(pane) != was[1], "more of it", 0.6 if up and was[0] == 0 else 3)
        except Wrong:
            return
        p.rest(0.08)


def top(p):
    """To the chat's first message, as a person holding the wheel."""
    for _ in range(40):
        was = p.now.words(p.pane)
        p.scroll(p.pane, -60000)
        try:
            p.until(lambda f: f.words(p.pane) != was, "more above", 1.5)
        except Wrong:
            return


@check("D-18", "6-61", "7-36", web=True)
def tables(p):
    "Tables fill the width, wrap in their columns, go sideways when they must, and have a wrap button"
    p.go_to("Forty columns, three hundred rows")
    pane = p.pane
    found = None
    for f in through(p):
        head = f.find("What went wrong", inside=pane, kind="text")
        if head and f.find("log 2", inside=pane) and head.rect.y > pane.y:
            found = f
            break
    expect(found, "the table of what went wrong was never in sight")
    p.settle(0.3, 4)                            # (it may still be on its way by the last turn of the wheel)
    found = p.now
    head = found.find("What went wrong", inside=pane, kind="text")
    link = found.find("log 2", inside=pane, kind="text")
    expect(pane.right - link.rect.right < 60, f"it ends {pane.right - link.rect.right:.0f} pt before the chat does")
    column = [l for l in found.lines if abs(l.rect.x - head.rect.x) < 3 and l.rect.y > head.rect.y]
    expect(len(column) > 3, f"its long cells don't wrap: {len(column)} lines")
    expect(max(l.rect.right for l in column) < link.rect.x, "a cell runs into the next column")
    p.hover(head)
    p.rest(0.3)
    p.hover(p.any("=wrap"))
    p.see("Each cell on one line, the table scrolled sideways", 2)
    p.press("=wrap")
    p.until(lambda f: len([l for l in f.lines if abs(l.rect.x - head.rect.x) < 3 and l.rect.y > head.rect.y]) < len(column), "each cell on one line")


@check("D-18", web=True)
def wide_table(p):
    "A table wider than the chat goes sideways by itself, the chat doesn't"
    p.go_to("Forty columns, three hundred rows")
    pane, at = p.pane, None
    top(p)
    for f in through(p, 5, up=False):
        at = f.find("Reading 2", inside=pane, kind="text")
        if at and f.find("All forty:", inside=pane):
            break
    expect(at, "the table of forty columns was never in sight")
    head = p.now.find("All forty:", inside=pane, kind="text")
    was = p.now.find("Reading 2", inside=pane).rect
    p.scroll((pane.cx, was.cy + 40), 0, 200)
    # (the next table has a Reading 2 too)
    def gone(f):
        now = next((l for l in f.lines if tidy(l.text) == "Reading 2" and l.seen.w > 4 and abs(l.rect.y - was.y) < 2), None)
        return now is None or now.rect.x < was.x - 50
    p.until(gone, "it gone sideways", 3)
    p.settle(0.3, 3)
    after = p.now.find("All forty:", inside=pane, kind="text")
    expect(after and abs(after.rect.x - head.rect.x) < 0.6 and abs(after.rect.y - head.rect.y) < 0.6, "the chat moved with it")


@check("D-19", "7-33", "4-6", "6-78", web=True)
def voices(p):
    "What isn't the person's words isn't drawn as theirs, and no tag is ever seen"
    p.go_to("Who said what")
    pane = p.pane
    said, mine, theirs = [], None, None
    for f in through(p, 80):
        words = f.words(pane)
        said.append(words)
        for t in TAGS:
            expect(t not in words, f"{t!r} is on screen: {words[max(0, words.index(t) - 60) if t in words else 0:][:160]!r}")
        m, t = f.find("Keep the lamp lit, and tell me", inside=pane, kind="text"), f.find("The oil's come", inside=pane, kind="text")
        mine = f.fill(m.seen.cx, m.seen.cy) if m and m.seen.h > 10 else mine
        theirs = f.fill(t.seen.cx, t.seen.cy) if t and t.seen.h > 10 else theirs
    whole = " ".join(reversed(said))
    for w in ("Juniper, a Bot on", "Light it", "The cheap one, but", "And one I sent while you worked", "It's lit."):
        expect(w in whole, f"{w!r} was nowhere in the chat")
    expect(mine and theirs and mine != theirs, f"Juniper's message is drawn as the person's own: {mine}, {theirs}")


@check("D-20", "7-35", web=True)
def tool_names(p):
    "Tool names read as names, never mcp__…"
    p.go_to("One of every tool")
    pane, said, been = p.pane, "", set()
    folds = lambda f: [l for l in f.lines if re.match(r"\d+ tool calls", tidy(l.text)) and pane.holds(l.seen.cx, l.seen.cy) and l.seen.h > l.rect.h - 1]
    # (each run once: what stands over it tells it from another of as many calls)
    above = lambda l: (tidy(l.text), tidy(max((m for m in p.read(p.now, pane) if m.rect.bottom <= l.rect.y), key=lambda m: m.rect.y, default=l).text))
    for f in through(p, 60):
        for _ in range(8):
            fold = next((l for l in folds(p.now) if above(l) not in been), None)
            if not fold:
                break
            been.add(above(fold))
            p.press((fold.rect.x + 8, fold.rect.cy))
            p.rest(0.4)
    # (and down again with every run open: one's taller than a low window)
    for f in through(p, 90, up=False):
        words = f.words(pane)
        expect("mcp__" not in words, f"{words[words.find('mcp__'):][:60]!r}")
        said += words
    expect("Search chats" in said, "the Mesh call isn't called Search chats")


@check("D-21", "1-28", "6-55", "6-53", web=True)
def folding(p):
    "A run of calls opens and closes without its own line moving, and back to just what it was"
    p.go_to("One of every tool")
    pane = p.pane
    runs = lambda f: [l for l in f.lines if re.match(r"\d+ tool calls", tidy(l.text)) and pane.holds(l.seen.cx, l.seen.cy)]
    for f in through(p, 12):
        if runs(f) and runs(f)[-1].rect.y > pane.y + 60 and runs(f)[-1].rect.y < pane.bottom - 200:
            break
    expect(runs(p.now), "no run of calls in this chat")
    line = runs(p.now)[-1]
    before = [(tidy(l.text), round(l.rect.y)) for l in p.now.lines if pane.holds(l.seen.cx, l.seen.cy)]
    spot = lambda f: min(runs(f), key=lambda l: abs(l.rect.y - line.rect.y), default=None)
    for way in ("open", "close"):
        w = p.watch()
        p.press((line.rect.x + 8, line.rect.cy))
        p.rest(0.5)
        for f in w.stop().frames:
            now = spot(f)
            expect(now and abs(now.rect.y - line.rect.y) <= 0.51, f"its line moved {0 if not now else now.rect.y - line.rect.y:+.1f} pt as it {way}s")
        w.never_blank(inside=pane)
        lines = [(tidy(l.text), round(l.rect.y)) for l in p.now.lines if pane.holds(l.seen.cx, l.seen.cy)]
        expect((lines != before) == (way == "open"), "nothing opened" if way == "open" else "it isn't what it was after closing")


@check("D-22", web=True)
def breaks_and_bold(p):
    "A single line break is kept, bold is bold, code keeps its spaces"
    p.mine()
    a = p.fresh("over")
    p.press(p.box)
    p.type(a)
    p.key("enter")
    p.type("two lines and **bold as brass**")
    p.key("cmd+enter")
    p.until(lambda f: p.bubble(a, f) and p.box.value == "", "it's sent")
    p.show("The short answer is", 12)
    one, two = p.bubble(a), p.bubble("two lines and")
    expect(two.rect.y > one.rect.y + 8, "the line break went")
    faces = {w.face for w in two.words}
    expect(len(faces) > 1 and "**" not in two.text, f"bold isn't: {two.text!r}, faces {faces}")
    p.go_to("The lamp in every language")
    pane = p.pane
    for f in through(p, 60):
        inner, outer = f.find("return 0;", inside=pane, kind="text"), f.find("int main(void)", inside=pane, kind="text")
        if inner and outer:
            x = lambda l: l.rect.x + (len(l.text) - len(l.text.lstrip())) * l.words[0].size * 0.6
            expect(x(inner) - x(outer) > outer.words[0].size, f"its spaces went: {x(outer):.0f}, {x(inner):.0f}")
            return
    raise Wrong("the C code was never in sight")


@check("D-23", web=True)
def picture(p):
    "A picture grows from where it is and goes back there; Escape leaves it and only it"
    p.go_to("Three hundred pictures")
    pane, pics = p.pane, lambda f: [(Rect(*x[:4]), Rect(*x[4:8]), x[8]) for x in f.raw["pic"]]
    whole = lambda f: [q for q in pics(f) if pane.holds(q[1].cx, q[1].cy) and q[0].h > 60 and abs(q[0].h - q[1].h) < 1]
    for f in through(p, 10):
        if whole(f):
            break
    if not whole(p.now):
        raise NotBuilt("a picture in the chat")
    # (till the pictures are there and nothing's moved for them any more; one of them plays, so it's never still)
    was = []
    for _ in range(20):
        now = [(l.text, round(l.rect.y)) for l in p.read(inside=pane)]
        if now == was: break
        was = now
        p.rest(0.6)
    small, words = whole(p.now)[-1], [(l.text, round(l.rect.y)) for l in p.read(inside=pane)]
    p.hover((small[0].cx, small[0].cy))
    p.cursor("hand")
    w = p.watch()
    p.press((small[0].cx, small[0].cy))
    big = lambda f: max(pics(f), key=lambda q: q[0].w * q[0].h, default=(Rect(0, 0, 0, 0),))[0]
    p.until(lambda f: big(f).w * big(f).h > small[0].w * small[0].h * 1.3 or f.find("Close (Esc)"), "it large", 3)
    p.rest(0.5)
    w.stop()
    sizes = [big(f) for f in w.frames if not f.same]
    grown = [r for r in sizes if r.w > small[0].w + 1]
    expect(grown, "it didn't grow")
    expect(any(small[0].w + 1 < r.w < sizes[-1].w - 1 for r in grown), f"it jumped, no size between: {[round(r.w) for r in sizes][:12]}")
    quick(grown[0].w < sizes[-1].w * 0.7 + small[0].w * 0.3, f"it didn't grow from its place: {[round(r.w) for r in sizes][:12]}")
    expect(all(b.w >= a.w - 1 for a, b in zip(grown, grown[1:])), "it grew and shrank")
    w = p.watch()
    p.key("esc")
    p.rest(0.6)
    w.stop()
    back = [big(f) for f in w.frames if not f.same]
    expect(len(back) > 3 and all(b.w <= a.w + 1 for a, b in zip(back, back[1:])), f"it didn't go back in one motion: {[round(r.w) for r in back][:12]}")
    expect([(l.text, round(l.rect.y)) for l in p.read(inside=pane)] == words, "the chat isn't where it was")
    p.box


@check("D-24", web=False, own=True)
def links(p):
    "A link opens with a press; right-press copies it, opens it here or in the browser"
    p.go_to("Forty columns, three hundred rows")
    pane, l = p.pane, None
    for f in through(p):
        l = f.find("log 2", inside=pane, kind="text")
        if l and l.seen.h > 10:
            break
    expect(l, "no link in sight")
    at = p.now.find("log 2", inside=pane, kind="text")
    word = next(w for w in at.words if "log" in w.text)
    p.hover((word.rect.cx, word.rect.cy))
    p.cursor("hand")
    p.press((word.rect.cx, word.rect.cy))
    p.rest(0.4)
    expect(p.opened() == ["https://example.com/log/2"], f"a press opened {p.opened()}")
    p.right((word.rect.cx, word.rect.cy))
    p.press(p.any("Copy link", "Copy Link", "Copy address"))
    p.rest(0.2)
    expect(p.copied() == "https://example.com/log/2", f"it copied {p.copied()!r}")
    p.right((word.rect.cx, word.rect.cy))
    p.any("Open in browser", "Open in the browser", "Open in Browser", "Open in Your Browser")
    p.press(p.any("Open in Internal Browser", "Open in Baude", "Open here", "Open in a tab", "Open link here"))
    from checks import browser
    browser.asked(p, "new_tab", 12, url="https://example.com/log/2")
    p.until(lambda f: any(c.role == "field" and "example.com/log/2" in c.value and c.rect.x > pane.x + 150 for c in f.controls), "its page beside the chat", 8)
    expect(len(p.opened()) == 1, f"it was opened outside too: {p.opened()}")


def word_at(p, said):
    """Where a word of the chat is, by how it's written."""
    for l in p.read():
        for w in l.words:
            if said in w.text and p.pane.holds(w.rect.cx, w.rect.cy):
                return (w.rect.x + min(w.rect.w / 2, 20), w.rect.cy)
    raise Wrong(f"no {said!r} in sight")


def to_top(p):
    """That chat's top, once its pictures have come: it opens at its end and stays there till then."""
    p.until(lambda f: f.has("lamp.py", p.pane), "its end", 6)
    p.settle(0.4, 5)                            # (its pictures come, and it stays at its end)
    p.scroll(p.pane, -3000)
    p.until(lambda f: f.has("What did you change", p.pane), "its top", 4)
    p.settle(0.3, 4)


@check("2-32", "D-24", "4-15", "6-68", "7-38", ways=BOTH)
def file_links(p):
    "A file's name is a link once it's there, and only then; a press opens it, a right press copies its whole path"
    p.go_to("Files by their names")
    folder = f"{p.rig.root}/workshop/home/projects/clock"
    to_top(p)
    p.hover(word_at(p, "clock.py"))
    p.cursor("hand", 4)
    p.hover(word_at(p, "missing.rs"))
    p.cursor("text")
    had = len(p.opened())
    p.press(word_at(p, "page.html"))
    p.until(lambda f: [u.split("/clock/")[-1] for u in p.opened()[had:]] == ["page.html"], "the page, in its own app", 3)
    p.press(word_at(p, "README.md"))
    p.see("What's in", 3)
    p.key("esc")
    p.until(lambda f: not f.has("What's in"), "the reader closed", 3)
    expect(len(p.opened()) == had + 1, f"README.md was opened elsewhere too: {p.opened()[had:]}")
    for said, end in (("clock.py", "/clock/clock.py:3"), ("notes", "/clock/notes.md:12"), ("page.html", "/clock/page.html"), ("tower.png", "/clock/docs/tower.png")):
        p.right(word_at(p, said))
        p.press(p.need("=Copy Path"))
        p.rest(0.2)
        got = p.copied()
        expect(got.startswith("/") and got.endswith(end), f"{said}: it copied {got!r}")
        p.gone("=Copy Path")
    p.right(word_at(p, "the log"[4:]))
    p.press(p.need("=Copy Link"))
    p.rest(0.2)
    expect(p.copied() == "https://example.com/log/9", "the address wasn't copied")
    p.press(word_at(p, "tower.png"))
    p.see("Close (Esc)", 3)
    p.key("esc")
    p.gone("Close (Esc)", 3)


@check("D-7", "6-48", ways=BOTH, web=True)
def right_press(p):
    "A right press on the chat offers Copy and Select All; on a picture only the picture's menu"
    p.go_to("Files by their names")
    to_top(p)
    at = word_at(p, "changed")
    p.right(at)
    p.need("=Select All")
    p.press("=Copy")
    p.rest(0.2)
    expect(p.now.find("=Select All"), "Copy did something with nothing selected")
    p.press("=Select All")
    p.gone("=Select All")
    p.right(at)
    p.press(p.need("=Copy"))
    p.gone("=Select All")
    got = p.copied()
    expect("What did you change?" in got and "work." in got, f"it copied {got[:80]!r}")
    p.key("esc")
    p.scroll(p.pane, 3000)
    p.until(lambda f: f.has("lamp.py's work", p.pane), "its end by a wheel turned over a picture", 4)
    # (one drawn in the text; one that's only named has its link's menu)
    drawn = lambda f: [Rect(*x[:4]) for x in f.raw["pic"] if x[2] > 100 and p.pane.holds(x[0] + x[2] / 2, x[1] + x[3] / 2) and any(l.text.strip() == "Here:" and 0 < x[1] - l.rect.y < 60 for l in p.read(f))]
    pic = p.until(lambda f: next(iter(drawn(f)), None), "the tower", 4)
    p.right((pic.cx, pic.cy))
    p.need("=Copy image")
    p.need("=View")
    expect(not p.now.find("=Select All"), "the words' menu is there too")
    p.key("esc")
    p.gone("=Copy image")


@check("4-14", web=True)
def published(p):
    "An artifact's address reads as its title, or as Claude's where that isn't known, a link with words of its own as them, and opens its address; a file's opens at its line"
    p.go_to("Pages it published")
    p.until(lambda f: f.has("lamp was lit", p.pane) or f.has("Read the log", p.pane), "its end", 6)
    p.settle(0.4, 5)
    p.scroll(p.pane, -3000)
    said = lambda f: " ".join(l.text for l in p.read(f, inside=p.pane)) if f else ""
    p.until(lambda f: "It'll be at Harbour rota ↗" in said(f), "the title in a reply before it was known", 5)
    text = said(p.now)
    expect("beside Claude artifact ↗." in text, f"one nobody named: {text[:200]!r}")
    expect("It's up here ↗, not https://claude.ai/artifact/rota-1 in code" in text, f"after it: {text[:600]!r}")
    p.shot(f"published-{p.name}.png")
    had = len(p.opened())
    p.press(next((w.rect.cx, w.rect.cy) for l in p.read(inside=p.pane) if "It'll be at" in l.text for w in l.words if "Harbour" in w.text))
    p.until(lambda f: p.opened()[had:] == ["https://claude.ai/artifact/rota-1"], "its address, opened", 3)
    for name in ("clock.py:2-3", "lines"):
        at = next((w.rect.cx, w.rect.cy) for l in p.read(inside=p.pane) for w in l.words if name in w.text)
        p.right(at)
        p.press(p.need("=Copy Path"))
        p.rest(0.2)
        expect(p.copied().endswith("/projects/clock/clock.py:2"), f"{name}: {p.copied()!r}")
        p.gone("=Copy Path")


@check("P107-1", web=True)
def shut_at_end(p):
    "The last result opened, read down into and shut: its line stays under the pointer; the room under it goes as the chat's scrolled up"
    p.go_to("Pages it published")
    line = lambda f: next((l for l in p.read(f, inside=p.pane) if "Read the log" in l.text), None)
    p.until(line, "the last call", 6)
    p.settle(0.4, 5)
    was = line(p.now).rect.y
    button = lambda f: f.find("=Output", inside=p.pane, last=True)
    p.press(p.until(button, "its Output", 3))
    p.rest(0.5)
    expect(abs(line(p.now).rect.y - was) < 1, "its line moved as it opened")
    p.scroll((p.pane.cx, line(p.now).rect.y - 30), 90)
    p.until(lambda f: line(f) and line(f).rect.y < was - 60 and f.has("lamp was lit", p.pane), "scrolled down into it", 3)
    p.settle(0.3, 3)
    at = line(p.now).rect.y
    w = p.watch()
    p.press(button(p.now))
    p.until(lambda f: not f.has("lamp was lit", p.pane), "shut", 3)
    p.rest(0.4)
    for f in w.stop().frames:
        expect(line(f) and abs(line(f).rect.y - at) < 1, "its line moved as it shut")
    p.scroll((p.pane.cx, at - 30), -20)
    p.rest(0.3)
    p.scroll((p.pane.cx, at - 30), 500)
    p.rest(0.3)
    expect(abs(line(p.now).rect.y - (at + 20)) < 2, f"the room under it didn't go: {line(p.now).rect.y - at:.0f}, not 20")


def line_of(p, words, turns=14):
    """A line of the chat, whole in sight, scrolling up for it."""
    pane = p.pane
    for _ in range(turns):
        l = next((l for l in p.read(inside=pane) if words in l.text and l.rect.y > pane.y + 8 and l.rect.bottom < pane.bottom - 8), None)
        if l:
            return l
        p.scroll(pane, -pane.h * 0.4)
        p.rest(0.15)
    raise Wrong(f"no {words!r} in the chat")


@check("6-93", "4-11", "3-34", web=True)
def helpers(p):
    "A chat it started is a card that opens it, one it wrote to says whom to; the prompt and what went wrong are a press away"
    p.go_to("Others asked to help")
    expect("no chat here is called that" in " ".join(l.text for l in p.read()), "why a message couldn't be sent isn't said")
    card = line_of(p, "One nobody could start")
    beside = lambda said: next(l for l in p.read() if l.text == said and abs(l.rect.cy - card.rect.cy) < 24)
    p.press(beside("Error"))
    p.until(lambda f: "Error: no host is called Cellar" in [l.text for l in p.read(f)], "its error", 2)
    card = line_of(p, "One nobody could start")
    p.press(beside("Prompt"))
    p.until(lambda f: any("2. Say what's wrong" in l.text for l in p.read(f)), "its prompt", 2)
    link = next(w for w in line_of(p, "Juniper").words if "Juniper" in w.text)
    p.press((link.rect.cx, link.rect.cy))
    p.chat_shown("Juniper", 3, "Juniper's chat")
    p.go_to("Others asked to help")
    p.press(line_of(p, "Repaint the hands"))
    p.chat_shown("Repaint the hands", 3, "the chat it started")


@check("3-41", "6-95", web=True)
def signed_out(p):
    "A chat whose sign-in ran out has one card that signs in there, and sends again what was refused"
    p.mine()
    said = lambda f: " ".join(l.text for l in p.read(f))
    p.type("SIGNEDOUT please")
    p.key("cmd+enter")
    p.until(lambda f: "expired" in said(f) and f.find("=Sign in", inside=p.pane), "the card", 12)
    p.rest(0.3)
    expect(said(p.now).count("Failed to authenticate") == 1, "the error is there beside the card")
    p.press("=Sign in")
    p.until(lambda f: "Open the sign-in page" in said(f), "the way to its page", 8)
    p.press("=Cancel")
    p.until(lambda f: "expired" in said(f) and f.find("=Sign in", inside=p.pane), "the first card again", 5)
    p.press("=Sign in")
    p.until(lambda f: "Open the sign-in page" in said(f), "the way to its page", 8)
    code = p.until(lambda f: next((c for c in f.controls if c.role == "field" and p.pane.holds(c.rect.cx, c.rect.cy)), None), "a box for the code", 3)
    p.press(code)
    p.type("made-up-code")
    p.key("enter")
    p.press(p.see("=Send again", 8))
    p.gone("=Send again", 5)


@check("6-348", web=True, own=True, s=60)
def signed_out_for_another(p):
    "Where the turn that failed for its sign-in was begun by another chat, once signed in the card's Continue tells its agent to go on, and sends nothing typed before"
    chat = p.mine()
    key = p.key_of_chat
    old = p.fresh("SAY the oil is low")
    p.say(old)
    p.done()
    p.go_to("Water the seedlings")          # (a Bot: it has the tool)
    p.press(p.box)
    p.type("TOOL mesh message_chat " + json.dumps({"sessions": [p.rig.ids.get(key, key)], "text": "Count the wicks, please signedout", "wait": False}))
    p.key("cmd+enter")
    p.until(lambda f: p.host_has("please signedout", chat=key) >= 1, "it in the other chat", 12)
    p.go_to(chat)
    said = lambda f: " ".join(l.text for l in p.read(f))
    p.until(lambda f: "expired" in said(f) and f.find("=Sign in", inside=p.pane), "the card", 12)
    p.press("=Sign in")
    p.until(lambda f: "Open the sign-in page" in said(f), "the way to its page", 8)
    p.press(p.until(lambda f: next((c for c in f.controls if c.role == "field" and p.pane.holds(c.rect.cx, c.rect.cy)), None), "a box for the code", 3))
    p.type("made-up-code")
    p.key("enter")
    go = p.see("=Continue", 8, kind="control", inside=p.pane)
    p.until(lambda f: "Signed in to Claude" in said(f), "that it's signed in", 8)
    expect(not p.now.has("Send again", p.pane), "it offers to send again what nobody typed")
    p.shot(f"signed-in-continue-{p.name}.png")
    before = p.host_has(old, chat=key)
    p.press("=Continue", inside=p.pane)
    p.until(lambda f: p.host_has("the sign-in had run out", chat=key) == 1, "its agent told to go on", 8)
    p.gone("=Continue", 5)
    expect(p.host_has(old, chat=key) == before, "what was typed before went again")


@check("P682-1", ways=(DARK,))
def large_from_another(p):
    "A picture of nine million bytes on another machine, more than its host gives at once, comes whole and is shown"
    import random, struct, zlib
    folder = pathlib.Path(p.rig.env("attic")["HOME"]) / "projects/clock"
    folder.mkdir(parents=True, exist_ok=True)
    w, h = 2000, 1500
    raw = b"".join(b"\0" + random.Random(y).randbytes(w * 3) for y in range(h))
    part = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    (folder / "survey.png").write_bytes(b"\x89PNG\r\n\x1a\n" + part(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + part(b"IDAT", zlib.compress(raw, 1)) + part(b"IEND", b""))
    expect((folder / "survey.png").stat().st_size > 8_500_000, "the picture's too small to try this with")
    p.press(p.any("=New session", "New session"))
    p.rest(0.4)
    p.press(p.need("=local", 4, inside=Rect(0, 0, p.side.right, 200)))
    p.press(p.need("Attic", last=True))
    p.until(lambda f: any("Attic" in l.text for l in f.lines if l.rect.y > p.box.rect.bottom), "its host under the box", 3)
    p.say(f"SAY The survey: ![survey]({folder}/survey.png)")
    p.done(20)
    pics = lambda f: [Rect(*x[:4]) for x in f.raw["pic"] if p.pane.holds(x[0] + x[2] / 2, x[1] + x[3] / 2)]
    at = p.until(lambda f: pics(f), "the picture", 20)[0]
    expect(abs(at.w / at.h - w / h) < 0.03 and at.w > 200, f"it's drawn {at.w} by {at.h}")


@check("D-47", web=True)
def search(p):
    "Search goes over every chat on every host: titles at once, what's said in them as it's found"
    p.press(p.any("Search sessions", "=Search"))
    p.type("upstairs")
    p.until(lambda f: f.find("Tall ones upstairs", inside=p.side) or f.find("Four hundred turns upstairs", inside=p.side), "a chat of the other host", 5)
    p.until(lambda f: not f.find("Fix the slow clock", inside=p.side), "the others gone", 2)
    p.key("cmd+a")
    p.type("tide tables")
    p.until(lambda f: f.find("Tide tables for March", inside=p.side), "by its title", 2)
    p.key("esc")
    p.until(lambda f: f.find("Juniper", inside=p.side), "the whole list again", 3)


@check("D-47", web=True)
def search_inside(p):
    "The search over what was said finds words of a chat that was never opened"
    p.key("cmd+shift+f")
    p.rest(0.4)
    f = p.now.field
    if not f:
        raise NotBuilt("the search over transcripts")
    p.type("green tin")
    p.until(lambda f: f.has("Who said what"), "the chat it was said in", 12)


@check("D-51", "P131-1", "P295-1", "2-22", "4-20", web=True, own=True, s=60)
def cut_short(p):
    "A chat its host's restart cut off says so at its end, and Continue goes on with it: the line's gone, and what's typed stays"
    p.go_to("Cut off as the host stopped")
    p.need("Cut short by a restart", inside=p.pane)
    p.press(p.box)
    p.type("a draft")
    p.press("=Continue", inside=p.pane)
    p.show("Continue where you left off", 8, inside=p.pane)
    p.lack("Cut short by a restart", 10, inside=p.pane)
    p.lack("Continuing…", 10, inside=p.pane)
    expect(p.now.has("a draft", p.box.rect), "Continue took what was typed")


@check("P548-1", "3-39", "6-89", web=True, own=True, s=60)
def host_goes_on(p):
    "A chat a usage limit stopped says when its host goes on with it; Cancel lets go of that, and the line's gone"
    p.go_to("Goes on when the limit resets")
    p.see("Resumes ", 4, inside=p.pane)
    p.press("=Cancel", inside=p.pane)
    p.lack("Resumes ", 8, inside=p.pane)


@check("2-24", "P432-1", "P436-1", web=True)
def summary_read(p):
    "A compaction's summary has none of Claude's tags, and its heading stays at the top while it's read; pressed there, it shuts"
    p.go_to("Compacted, then stopped")
    p.move(p.see("Summary of the earlier conversation", inside=p.pane, last=True))
    p.see("Read, ", 3, inside=p.pane)  # (the tools used before it)
    p.press("Summary of the earlier conversation", inside=p.pane, last=True)
    p.settle()
    p.lack("system-reminder", 1, inside=p.pane)
    p.lack("**Primary", 1, inside=p.pane)
    p.scroll(p.pane, 760)
    p.show("Optional Next Step", 5, inside=p.pane)
    p.settle(0.4)
    top = Rect(p.pane.x, p.pane.y, p.pane.w, 34)
    p.see("Summary of the earlier conversation", 2, inside=top)
    p.press("Summary of the earlier conversation", inside=top, last=True)
    p.lack("Primary Request", 2, inside=p.pane)
    p.see("Conversation compacted", 2, inside=p.pane)


@check("2-28", "P287-1", web=True)
def question_answered(p):
    "A question that's been answered says its answers on its line, and by each question when it's opened"
    p.mine()
    p.say("QUESTION")
    p.see("Skip", 10)
    p.press("Client only", inside=p.pane)
    p.press("Docked", inside=p.pane)
    p.press("=Answer", inside=p.pane)
    p.done()
    p.show("Store: Client only · Folding: Docked", 4, inside=p.pane)
    p.press("=Input", inside=p.pane, last=True)
    p.rest(0.4)
    p.scroll(p.pane, 3000)
    p.show("→ Client only", 3, inside=p.pane)


@check("B-10", "P642-1", web=True)
def picked_upward(p):
    "Dragging up from left of a line takes that line whole, as far as where it's let go; dragging down from there begins with it"
    p.mine()
    p.say("SAY The first of them.\n\nThe second of them.\n\nThe third of them.")
    p.done()
    line = lambda words: p.need("=" + words, kind="text", inside=p.pane, last=True).rect
    p.show("The third of them.", 8, inside=p.pane)
    p.settle(0.4, 5)
    first, last = line("The first of them."), line("The third of them.")
    left = first.x - 6
    p.drag((left, last.cy), (left, first.cy))
    p.key("cmd+c")
    p.until(lambda f: p.copied().split() == "The first of them. The second of them. The third of them.".split(), "all three copied", 3)
    p.drag((left, first.cy), (left, last.cy))
    p.key("cmd+c")
    p.until(lambda f: p.copied().split() == "The first of them. The second of them.".split(), "the two it went over copied", 3)


@check("1-35", "1-36", "2-30", "4-14", own=True, ways=BOTH, s=70, web=True)
def pull_tags(p):
    "A pull request named in a chat is a tag of git's logo and its number, in the colour of where it stands; a bare #12 too once it's known to be one, and the pointer resting on it is told its title"
    p.rig.filing()
    states = {31: ("OPEN", False, ""), 32: ("OPEN", True, ""), 33: ("OPEN", False, "CHANGES_REQUESTED"), 34: ("MERGED", False, ""), 35: ("CLOSED", False, "")}
    (p.rig.root / "gh.lists").write_text(json.dumps({"issue": [], "pr": [
        {"number": n, "title": f"The clock, part {n}", "url": f"https://github.com/acme/notes/pull/{n}", "state": s, "isDraft": d, "reviewDecision": r, "headRefName": f"fix/{n}", "isCrossRepository": False} for n, (s, d, r) in states.items()]}))
    # (`filing` starts the host again, and nothing can be sent till the app has it back)
    p.rest(2 * rigs.longer())
    p.mine()
    at = pathlib.Path(next(c for c in p.rig.host().chats().values() if c["id"] == p.rig.ids[p.key_of_chat])["cwd"])
    expect(str(at.resolve()).startswith(str(p.rig.root.resolve())), f"its folder isn't the rig's: {at}")
    env = {"PATH": "/usr/bin:/bin", "HOME": str(p.rig.root / "home")}
    subprocess.run(["git", "init", "-q", str(at)], check=True, env=env)
    subprocess.run(["git", "-C", str(at), "remote", "remove", "origin"], env=env, capture_output=True)
    subprocess.run(["git", "-C", str(at), "remote", "add", "origin", "https://github.com/acme/notes.git"], check=True, env=env)
    page = "https://github.com/acme/notes/pull/"
    p.say(f"Look at {page}31 and [PR #32]({page}32), then #33, PR #34 and {page}35 but not #99, that's older")
    p.show("The short answer is", 12)
    p.done()
    row = lambda f: next((l for l in f.lines if l.seen.meets(p.pane) and "Look at" in l.text), None)
    tag = lambda f, n: next((t for t in f.texts if t.text == str(n) and t.rect.meets(p.pane)), None)
    p.until(lambda f: all(tag(f, n) for n in states), "a tag for each", 15)
    p.shot(f"pull-tags-{p.name}.png")
    f = p.now
    expect(f.has("#99", p.pane) and not f.has("#33", p.pane) and not f.has("PR 34", p.pane), "the numbers aren't as they should be")
    # (the Mac's app has its letters a little lighter, on a dark ground)
    want = {31: "2da44e", 32: "8a8f98", 33: "e5484d", 34: "8957e5", 35: "8a8f98"}
    # (its own hue, as light or dark as it takes to be read on the page)
    def kind(ink):
        h, _, s = colorsys.rgb_to_hls(*(int(ink[i:i + 2], 16) / 255 for i in (0, 2, 4)))
        return "grey" if s < 0.2 else round(h * 12) % 12
    p.until(lambda f: all(kind(tag(f, n).ink) == kind(c) for n, c in want.items()), f"their colours: {[(n, tag(p.now, n).ink) for n in want]}", 6)
    was = len(p.opened())
    t = tag(p.now, 34)
    p.move((t.rect.cx, t.rect.cy))
    p.until(lambda f: f.has("acme/notes#34 · Merged · The clock, part 34"), "its title and state as its tip", 4)
    p.press((t.rect.cx, t.rect.cy))
    p.rest(0.4)
    expect(p.opened()[was:] == [page + "34"], f"a press opened {p.opened()[was:]}")
    p.right((t.rect.cx, t.rect.cy))
    p.press(p.see("Copy Link", 3))
    p.until(lambda f: p.copied() == page + "34", "its address copied", 3)
    line = row(p.now).rect
    p.drag((line.x - 2, line.cy), (p.pane.right - 40, line.cy + line.h * 3))
    p.key("cmd+c")
    p.until(lambda f: "Look at" in p.copied(), "the message copied", 3)
    expect(all(page + str(n) in p.copied() for n in (31, 32, 35)), f"copied without their addresses: {p.copied()!r}")


@check("6-88", ways=BOTH, s=60, web=True)
def right_wide(p):
    "With the side panel dragged wide in a small window, all of the chat ends before it, and a card's buttons are whole"
    p.go_to("One of every tool")
    wide = p.box.rect.right
    p.resize(900, 640)
    p.key("ctrl+opt+b")
    p.until(lambda f: p.box.rect.right < wide - 150, "the side panel", 4)
    p.rest(0.4)
    x = p.box.rect.right + 11                   # (the box ends that far before the chat's edge)
    p.drag((x, 320), (x - 400, 320))
    p.settle(0.3, 4)
    edge = p.box.rect.right + 11
    expect(edge < x - 40, f"the panel didn't widen: the chat ends at {edge:.0f}, it was {x:.0f}")
    pane, seen = Rect(p.pane.x, p.pane.y, edge - p.pane.x, p.pane.h), 0
    for n, f in enumerate(through(p)):
        for c in f.controls:
            if c.role == "button" and (c.value or c.name) in ("Output", "Error", "Command", "Input", "Diff", "Prompt", "View") and pane.x <= c.rect.x < edge and c.seen.meets(pane):
                seen += 1
                expect(c.rect.right <= edge - 4 and c.seen.w >= c.rect.w - 0.6, f"{c.value or c.name} is cut off: {c.rect} at an edge of {edge:.0f}")
        if n == 0:
            p.shot(f"right-wide-{p.name}.png")
        if n > 12:
            break
    expect(seen >= 3, f"only {seen} buttons were seen")


@check("1-31", "6-75", ways=BOTH, web=True)
def edit_card(p):
    "An edit's card opens its change with Diff, old lines on red and new on green, and has no Output for having simply worked"
    p.mine()
    p.say("ASKEDIT")
    p.press(p.until(lambda f: f.find("=Allow", inside=p.pane), "Allow", 8))
    p.show("Done, one file.", 8)
    p.done()
    card = max((l for l in p.read(inside=p.pane) if tidy(l.text).split(" ")[0] == "Edit"), key=lambda l: l.rect.y)     # (the chat may have older ones)
    beside = lambda f: {c.value or c.name: c for c in f.controls if c.role == "button" and abs(c.rect.cy - card.rect.cy) < 8 and p.pane.holds(c.rect.cx, c.rect.cy)}
    expect("Diff" in beside(p.now), f"its buttons are {list(beside(p.now))}")
    expect("Output" not in beside(p.now), "it has an Output")
    if not p.now.has("return time.time()", p.pane):
        p.press(beside(p.now)["Diff"])
        # (a card opens downward and its line stays, at the chat's end too, as in Rust: what's under the edge is scrolled to)
        p.rest(0.3)
        p.scroll(p.pane, 400)
    p.until(lambda f: f.has("return time.time()", p.pane) and f.has("return FIRST", p.pane), "its change", 3)
    p.rest(0.4)
    p.shot(f"edit-card-{p.name}.png")
    get, at = p.pixels(), lambda said: p.now.find(said, kind="text", inside=p.pane).rect
    old, new = (get(p.pane.right - 80, at(w).cy) for w in ("return FIRST", "return time.time()"))
    expect(old[0] > max(old[1:]) + 3 and new[1] > new[0] + 3, f"the old line stands on {old}, the new on {new}")


@check("6-74", ways=BOTH, s=60)
def files_shown(p):
    "The files a reply names show once each under what names them: pictures open large, a film and a plan say what they are, a sound plays there"
    p.resize(p.now.size[0], 1000)
    p.go_to("Pictures, films and sounds by name")
    pics = lambda f: [Rect(*x[:4]) for x in f.raw["pic"] if p.pane.holds(x[0] + x[2] / 2, x[1] + x[3] / 2)]
    p.until(lambda f: len(pics(f)) == 4, "four pictures", 6)
    p.settle(0.4, 5)
    p.shot(f"files-shown-{p.name}.png")
    f = p.now
    line = lambda said: next(l.rect for l in f.lines if said in l.text and l.rect.meets(p.pane))
    alone, *rest = sorted(pics(f), key=lambda r: (round(r.y), r.x))
    expect(line("The dawn is in").y < alone.y < line("The others:").y and abs(alone.h - 200) < 2, f"the lone picture is at {alone}")
    expect(all(line("the last").y < r.y < line("never drawn").y and abs(r.h - 120) < 2 for r in rest), f"the list's are at {rest}")
    expect(not [l for l in f.lines if "gone.png" in l.text and "never" not in l.text], "one that isn't there is shown")
    film, plan = (next(l.rect for l in f.lines if l.text.startswith(n) and l.rect.y > line("There's a film").bottom) for n in ("tour.mp4", "plan.pdf"))
    expect(abs(film.y - plan.y) < 2 and film.right < plan.x and line("There's a film").bottom < film.y < line("all of it").y, f"the film's at {film}, the plan at {plan}")
    had = len(p.opened())
    p.press((plan.cx, plan.y - 40))
    if isinstance(p, Desktop) and sys.platform == "darwin":     # (read large, in its app from there)
        p.press(p.until(lambda f: f.find("=Open"), "Open over it", 5))
    p.until(lambda f: [u.split("/clock/")[-1] for u in p.opened()[had:]] == ["made/plan.pdf"], "the plan in its app", 4)
    if p.now.find("Close (Esc)"):
        p.key("esc")
        p.gone("Close (Esc)", 3)
    p.right((film.cx, film.y - 40))
    p.need("=Copy Path")
    p.key("esc")
    p.gone("=Copy Path")
    p.press(p.need("Play bell.wav"))
    p.until(lambda f: f.find("=Pause") and any("/ 0:06" in l.text for l in f.lines), "the bell to play", 4)
    p.until(lambda f: any(l.text.startswith("0:01") or "0:01 /" in l.text for l in f.lines), "a second of it", 5)
    p.shot(f"files-sound-{p.name}.png")
    p.press(p.need("=Pause"))
    p.until(lambda f: f.find("Play bell.wav"), "it to pause", 3)
    p.press((rest[0].cx, rest[0].cy))
    p.see("Close (Esc)", 3)
    p.key("esc")
    p.gone("Close (Esc)", 3)


@check("6-68", web=True)
def links_say_where(p):
    "The pointer resting on a file's name in a reply says its whole path, under the name, and a press there still opens it"
    p.go_to("Files by their names")
    to_top(p)
    said = lambda f: next((l.rect for l in f.lines if re.search(r"^/.*/projects/clock/clock\.py(:3)?$", l.text)), None)
    for n in range(5):      # (its icon comes as Signal finds it, and moves it from under a pointer that's quite still)
        at = word_at(p, "clock.py")
        p.move((at[0] + n % 2, at[1]))
        try: tip = p.until(said, "its path", 2)
        except Wrong:
            if n == 4: raise
        else: break
    y = at[1] if isinstance(at, tuple) else at.cy
    expect(4 < tip.y - y < 40, f"it's at {tip}, the name at {y}")
    p.shot(f"link-tip-{p.name}.png")
    p.press(at)
    p.until(lambda f: f.has("import time"), "the file's code", 6)


@check("6-74", ways=(DARK,), own=True, s=60)
def pages_and_films_in_a_reply(p):
    "Of this Mac's files a PDF a reply names is shown by its first page and a film by its first picture, a press on the PDF opening it large and Open there in its app; one that can't be read keeps its icon"
    if sys.platform != "darwin":
        return
    from .files import folder, printed
    at = folder(p, "press-shelf")
    printed(at)
    p.mine()
    p.press(p.box)
    p.type(f"SHELL echo 'See {at}/poster.pdf, {at}/field.mp4 and {at}/torn.pdf.'")
    p.key("cmd+enter")
    p.done(15)
    name = lambda n: p.until(lambda f: next((l.rect for l in reversed(f.lines) if l.text.startswith(n[:5]) and "/" not in l.text), None), n, 6)    # (a long one is cut)
    name("poster.pdf")
    p.rest(2)
    p.move((p.edge + 60, 100))
    p.settle(0.3)
    p.shot("reply-faces.png")
    get = p.pixels()
    red, green, none = (get(name(n).cx, name(n).y - 60) for n in ("poster.pdf", "field.mp4", "torn.pdf"))
    left = get(name("field.mp4").x + 4, name("field.mp4").y - 60)
    expect(red[0] > 150 and red[1] < 90, f"the PDF isn't shown by its page: {red}")
    expect(left[1] > 130 and left[0] < 90, f"the film isn't shown by its picture: {left}, {green} at its middle")
    expect(max(none) - min(none) < 40, f"the torn PDF has a picture: {none}")
    p.press((name("poster.pdf").cx, name("poster.pdf").y - 40))
    p.press(p.until(lambda f: f.find("=Open"), "Open over it", 5))
    p.until(lambda f: any(u.endswith("/poster.pdf") for u in p.opened()), "it open in its own app", 4)


@check("6-74", ways=(DARK, LIGHT), own=True, s=90)
def media_it_read(p):
    "A sound an agent read plays on its Read's card and a film has its tile there, with no Output that says they're binary; the path on a card's line can be selected"
    if sys.platform != "darwin":
        return
    import side as sides
    from .files import folder
    at = folder(p, "press-heard")
    subprocess.run([sides.FFMPEG, "-v", "error", "-y", "-f", "lavfi", "-i", "sine=f=440:d=6", str(at / "bell.wav")], check=True)
    green_then_red(at / "reel.mp4")
    for name in ("bell.wav", "reel.mp4"):
        p.mine()
        p.press(p.box)
        p.type(f"READFILE {at}/{name}")
        p.key("cmd+enter")
        p.done(15)
        path = p.until(lambda f: next((l.rect for l in f.lines if l.text.strip().endswith(f"/{name}") and "READFILE" not in l.text and l.rect.meets(p.pane)), None), "its card", 6)
        expect(not p.now.find("=Output", inside=p.pane), "it has an Output that says nothing")
        if name == "bell.wav":
            p.press(p.need("Play bell.wav"))
            p.until(lambda f: any("0:01 / 0:06" in l.text for l in f.lines), "a second of it", 6)
            p.shot(f"read-sound-{p.name}.png")
            p.press(p.need("=Pause"))
        else:
            p.rest(1.5)
            p.shot(f"read-film-{p.name}.png")
        p.drag((path.x + 1, path.cy), (path.right + 4, path.cy))
        p.key("cmd+c")
        p.until(lambda f: p.copied().strip() == f"{at}/{name}", f"its path copied, not {p.copied()!r}", 3)
    p.press((path.x + 60, path.bottom + 70))
    film_goes(p, "reel.mp4")


def green_then_red(at):
    """A film of six seconds, heard too: green for three of them, then red for three, so where it is can be seen."""
    import side as sides
    subprocess.run([sides.FFMPEG, "-v", "error", "-y", "-f", "lavfi", "-i", "color=c=0x10c030:s=640x360:d=3:r=30", "-f", "lavfi", "-i", "color=c=0xd02010:s=640x360:d=3:r=30",
                    "-f", "lavfi", "-i", "sine=f=440:d=6", "-filter_complex", "[0][1]concat=n=2:v=1[v]", "-map", "[v]", "-map", "2", "-pix_fmt", "yuv420p", str(at)], check=True)


def film_goes(p, name):
    """That film, just opened large under this name: all its bar does, and it shut again."""
    clock = lambda f: next(((l, int(m[1])) for l in f.lines if (m := re.fullmatch(r"0:0(\d) / 0:06", tidy(l.text)))), None)
    has = lambda what: lambda f: next((c.rect for c in f.controls if tidy(str(c.value)) == what), None)
    middle = (p.now.size[0] / 2, p.now.size[1] / 2)
    green = lambda c: c[1] > 130 and c[0] < 90
    red = lambda c: c[0] > 150 and c[1] < 90
    p.until(clock, "its time under it", 8)
    p.until(lambda f: (c := clock(f)) and c[1] >= 1, "its time going on by itself", 6)
    expect(green(p.pixels()(*middle)), f"it isn't drawn: {p.pixels()(*middle)}")
    p.key(" ")
    p.until(has(f"Play {name}"), "Play, once Space paused it", 4)
    p.rest(0.4)
    was = clock(p.now)[1]
    p.rest(1.6)
    expect(clock(p.now)[1] == was, f"it goes on though it's paused: {was}, {clock(p.now)[1]}")
    # Three quarters along its line: the red half.
    line, button = clock(p.now)[0].rect, has(f"Play {name}")(p.now)
    from_x, to_x = button.right + 6, line.x - 6
    p.press((from_x + (to_x - from_x) * 0.75, button.cy))
    p.until(lambda f: (c := clock(f)) and c[1] == 4, "the time it was sent to", 4)
    p.until(lambda f: red(p.pixels()(*middle)), "the picture of where it was sent to", 5)
    p.shot("film-large.png")
    p.press(has("Mute")(p.now))
    p.until(has("Unmute"), "Unmute", 3)
    p.press(middle)
    p.until(has("Pause"), "Pause, once a press on it had it go on", 4)
    p.until(has(f"Play {name}"), "Play, once it's at its end", 8)
    expect(clock(p.now)[1] == 6, f"at its end it says {clock(p.now)[0].text}")
    p.key("esc")
    p.until(lambda f: clock(f) is None and not has("Unmute")(f), "it closed", 4)


@check("P719-1", "P640-1", ways=(DARK,), own=True, s=90)
def a_film_plays_large(p):
    "A film of this Mac's opens in the large view and plays there: its line and time go on, Space and a press on it pause it, a press on the line goes there, and it's quiet again once it's closed"
    if sys.platform != "darwin":
        return
    from .files import folder
    at = folder(p, "press-reel")
    green_then_red(at / "reel.mp4")
    p.mine()
    p.press(p.box)
    p.type(f"SHELL echo 'See {at}/reel.mp4.'")
    p.key("cmd+enter")
    p.done(15)
    name = lambda: p.until(lambda f: next((l.rect for l in reversed(f.lines) if l.text.startswith("reel.") and "/" not in l.text), None), "its tile", 6)
    name()
    p.rest(1.5)
    p.press((name().cx, name().y - 40))
    film_goes(p, "reel.mp4")
    p.rest(0.5)
    green, red = (lambda c: c[1] > 130 and c[0] < 90), (lambda c: c[0] > 150 and c[1] < 90)
    spot = lambda: p.pixels()(name().x + 4, name().y - 60)    # (the system picks which of its pictures stands for it)
    p.until(lambda f: green(spot()) or red(spot()), "its picture back in its tile", 4)


BAR = re.compile(r"(?:(\d(?:\.\d)?×) )?(\d+):(\d\d) / \d+:\d\d")


def its_speed(f):
    """What the bar of a film says its speed is; "" at the usual one."""
    return next((m[1] or "" for l in f.lines if (m := BAR.fullmatch(tidy(l.text)))), None)


def film_second(f):
    return next((int(m[2]) * 60 + int(m[3]) for l in f.lines if (m := BAR.fullmatch(tidy(l.text)))), None)


@check("P640-1", ways=(DARK,), own=True, s=90)
def a_film_goes_faster(p):
    "A film held down on its right half goes twice as fast till it's let go of, on its left half as fast, and plays on after either; [ and ] set its speed by 0.2, and a press still pauses it"
    if sys.platform != "darwin":
        return
    import side as sides
    from .files import folder
    at = folder(p, "press-pace")
    subprocess.run([sides.FFMPEG, "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=s=640x360:d=90:r=30", "-f", "lavfi", "-i", "sine=f=440:d=90", "-pix_fmt", "yuv420p", str(at / "pace.mp4")], check=True)
    p.mine()
    p.press(p.box)
    p.type(f"SHELL echo 'See {at}/pace.mp4.'")
    p.key("cmd+enter")
    p.done(15)
    name = p.until(lambda f: next((l.rect for l in reversed(f.lines) if l.text.startswith("pace.") and "/" not in l.text), None), "its tile", 6)
    p.rest(1.5)
    p.press((name.cx, name.y - 40))
    p.until(lambda f: (film_second(f) or 0) >= 1, "it plays", 10)
    w, h = p.now.size
    def held(x, said, least, most):
        p.grab((x, h / 2))
        p.until(lambda f: its_speed(f) == said, f"{said} while it's held", 3)
        a = film_second(p.now)
        p.rest(4)
        b = film_second(p.now)
        p.shot(f"film-held-{said[:-1]}.png")
        p.drop()
        expect(least <= b - a <= most, f"held at {said} it went {b - a} s in 4")
        p.until(lambda f: its_speed(f) == "" and next((c for c in f.controls if tidy(str(c.value)) == "Pause"), None), "its usual speed, and still playing", 3)
    held(w * 0.7, "2×", 7, 10)
    held(w * 0.3, "0.5×", 1, 3)
    for key, said in (("]", "1.2×"), ("]", "1.4×"), ("[", "1.2×"), ("[", ""), ("[", "0.8×")):
        p.key(key)
        p.until(lambda f: its_speed(f) == said, f"{said or 'the usual speed'} after {key}", 3)
    held_from = its_speed(p.now)
    for _ in range(11):
        p.key("]")
    p.until(lambda f: its_speed(f) == "3×", f"3× from {held_from}", 3)
    a = film_second(p.now)
    p.rest(4)
    expect(10 <= film_second(p.now) - a <= 15, f"at 3× it went {film_second(p.now) - a} s in 4")
    p.press((w / 2, h / 2))
    p.until(lambda f: next((c for c in f.controls if tidy(str(c.value)).startswith("Play pace")), None), "a press pauses it", 4)
    p.key("[")
    a = film_second(p.now)
    p.rest(1.5)
    expect(film_second(p.now) == a, "its speed set, a paused film stays paused")
    p.key("esc")


def paged(path, colours, size=(400, 520)):
    "A PDF of as many pages, each all of one colour."
    out, at = [b"%PDF-1.4\n"], []
    n = len(colours)
    things = [b"<</Type/Catalog/Pages 2 0 R>>", b"<</Type/Pages/Count %d/Kids[%s]>>" % (n, b" ".join(b"%d 0 R" % (3 + 2 * i) for i in range(n)))]
    for i, c in enumerate(colours):
        ink = b"%.2f %.2f %.2f rg 0 0 %d %d re f" % (*c, *size)
        things += [b"<</Type/Page/Parent 2 0 R/MediaBox[0 0 %d %d]/Resources<<>>/Contents %d 0 R>>" % (*size, 4 + 2 * i), b"<</Length %d>>stream\n%s\nendstream" % (len(ink), ink)]
    for i, t in enumerate(things):
        at.append(sum(map(len, out)))
        out.append(b"%d 0 obj%s endobj\n" % (i + 1, t))
    start = sum(map(len, out))
    out.append(b"xref\n0 %d\n0000000000 65535 f \n" % (len(at) + 1) + b"".join(b"%010d 00000 n \n" % a for a in at))
    out.append(b"trailer<</Size %d/Root 1 0 R>>\nstartxref\n%d\n%%%%EOF\n" % (len(at) + 1, start))
    path.write_bytes(b"".join(out))


@check("P719-1", ways=(DARK,), own=True, s=90)
def a_pdf_read_large(p):
    "A PDF of this Mac's opens in the large view at its first page and is scrolled through its others there, says which it's at, is zoomed, and closes"
    if sys.platform != "darwin":
        return
    from .files import folder
    at = folder(p, "press-leaves")
    paged(at / "leaves.pdf", [(0.8, 0.1, 0.1), (0.1, 0.7, 0.2), (0.1, 0.2, 0.8), (0.8, 0.7, 0.1)])
    p.mine()
    p.press(p.box)
    p.type(f"SHELL echo 'See {at}/leaves.pdf.'")
    p.key("cmd+enter")
    p.done(15)
    name = lambda: p.until(lambda f: next((l.rect for l in reversed(f.lines) if l.text.startswith("leave") and "/" not in l.text), None), "its tile", 6)
    name()
    p.rest(1.5)
    p.press((name().cx, name().y - 40))
    says = lambda what: p.until(lambda f: any(what in tidy(l.text) for l in f.lines), what, 6)
    middle = (p.now.size[0] / 2, p.now.size[1] / 2)
    at_middle = lambda: p.pixels()(*middle)[:3]
    inked = lambda n: p.until(lambda f: (c := at_middle())[n] > 110 and all(c[k] < 110 for k in range(3) if k != n), f"a page of {'red green blue'.split()[n]} drawn", 5)
    says("Page 1 of 4")
    inked(0)
    p.key("pagedown")
    p.key("pagedown")
    says("Page 2 of 4")
    inked(1)
    p.key("end")
    says("Page 4 of 4")
    p.scroll(middle, -1000)
    says("Page 3 of 4")
    inked(2)
    p.shot("pdf-large.png")
    p.key("home")
    says("Page 1 of 4")
    inked(0)
    p.key("plus")
    says("150%")
    inked(0)
    p.key("0")
    p.key("esc")
    p.until(lambda f: not any("of 4" in l.text for l in f.lines), "it closed", 4)


@check("5-47", ways=(DARK,), own=True, s=150)
def a_far_film_plays_as_it_comes(p):
    "A large film on another host plays within seconds with a few MB of it read, the part that's come in grey ahead; sent further on it plays from there without what's between; closed, no more is read"
    if sys.platform != "darwin":
        return
    import side as sides
    at = p.rig.root / "attic/home/projects/clock/far"
    at.mkdir(parents=True, exist_ok=True)
    # Green for a minute and a half, then red: grain keeps it large.
    subprocess.run([sides.FFMPEG, "-v", "error", "-y", "-f", "lavfi", "-i", "color=c=0x10c030:s=640x360:d=90:r=15", "-f", "lavfi", "-i", "color=c=0xd02010:s=640x360:d=90:r=15",
                    "-filter_complex", "[0][1]concat=n=2:v=1,noise=alls=30:allf=t[v]", "-map", "[v]", "-c:v", "libx264", "-preset", "ultrafast", "-b:v", "6M", "-maxrate", "6M", "-bufsize", "6M", "-g", "15",
                    "-pix_fmt", "yuv420p", "-movflags", "+faststart", str(at / "tour.mp4")], check=True)
    size = (at / "tour.mp4").stat().st_size
    expect(size > 60_000_000, f"the film is only {size} bytes")
    wire = p.rig.root / "apps" / p.name / "wire"
    def read():
        "How much of files has come from hosts so far."
        with open(wire, "rb") as f:
            return sum(len(l) * 3 // 4 for l in f if b'"op":"file"' in l[:4000] and b'"data"' in l and b"far/tour.mp4" in l[:4000])
    p.go_to("Four hundred turns upstairs")
    p.say(f"SAY See {at}/tour.mp4 there.")
    p.show("there.", 15)
    p.done()
    p.settle(0.6, 4)
    name = lambda: p.until(lambda f: next((l.rect for l in reversed(f.lines) if l.text.startswith("tour.") and "/" not in l.text), None), "its tile", 6)
    name()
    p.rest(1)
    p.press((name().cx, name().y - 40))
    clock = lambda f: next(((l, int(m[1]) * 60 + int(m[2])) for l in f.lines if (m := re.fullmatch(r"(\d):(\d\d) / 3:00", tidy(l.text)))), None)
    middle = (p.now.size[0] / 2, p.now.size[1] / 2)
    p.until(lambda f: (c := clock(f)) and c[1] >= 1, "it playing", 6)
    had = read()
    expect(had < size / 3, f"{had} of {size} bytes were read before it played")
    c = p.pixels()(*middle)
    expect(c[1] > c[0] + 40, f"it isn't drawn: {c}")
    p.shot("far-film.png")
    line = clock(p.now)[0].rect
    button = next(c.rect for c in p.now.controls if tidy(str(c.value)) == "Pause")
    from_x, to_x = button.right + 6, line.x - 6
    p.press((from_x + (to_x - from_x) * 0.8, button.cy))
    p.until(lambda f: (c := clock(f)) and c[1] >= 146, "it going on from where it was sent to", 8)
    c = p.pixels()(*middle)
    expect(c[0] > c[1] + 40, f"it's still at the green: {c}")
    expect(read() < size * 0.75, f"{read()} of {size} bytes were read: what's between too")
    p.key("esc")
    p.until(lambda f: clock(f) is None, "it closed", 4)
    p.rest(1)
    was = read()
    p.rest(3)
    expect(read() == was, f"{read() - was} bytes more were read once it was closed")


@check("5-27", web=True)
def copy_all(p):
    "Select All and Copy give the whole chat, the same from its top, its middle and its end, whatever is on screen"
    p.go_to("One of every tool")
    got = []
    for by in (0, -900, -100000):
        if by:
            p.scroll(p.pane, by)
            p.rest(0.6)
        p.press((p.pane.x + 6, p.pane.y + 30))
        p.key("cmd+a")
        p.key("cmd+c")
        p.rest(0.3)
        got.append(p.copied())
        p.key("esc")
    expect(all(x in got[0] for x in ("The upload test is flaky", "And all of them failing:", "Stop there")), f"it copied {len(got[0])} letters: {got[0][:120]!r} … {got[0][-120:]!r}")
    expect(got[0] == got[1] == got[2], f"it copied {[len(g) for g in got]} letters")


@check("5-31", ways=(DARK,), web=True)
def place_held(p):
    "The line at the top of what's read stays there while the side panel opens, is pulled and shuts"
    p.go_to("Ten thousand turns")
    p.settle(0.4, 5)
    for _ in range(6):
        p.scroll(p.pane, -500)
        p.rest(0.1)
    p.settle(0.5, 5)
    top = lambda f: next((l for l in f.lines if p.pane.holds(l.rect.x + 2, l.rect.cy) and l.rect.y >= p.pane.y + 2 and len(l.text) > 12), None)
    was = top(p.now)
    word = " ".join(was.text.split()[:4])
    wide = p.box.rect.right
    for way in ("opened", "shut"):
        p.key("ctrl+opt+b")
        p.until(lambda f: (p.box.rect.right < wide - 150) == (way == "opened"), f"the panel {way}", 4)
        p.settle(0.4, 5)
        now = next((l for l in p.now.lines if p.pane.holds(l.rect.x + 2, l.rect.cy) and l.text.startswith(word)), None)
        expect(now and abs(now.rect.y - was.rect.y) < 60, f"with the panel {way} {word!r} is at {now and now.rect.y}, it was at {was.rect.y}")
    expect(abs(now.rect.y - was.rect.y) < 2, f"back as it was, it's {now.rect.y - was.rect.y:+.1f} pt off")


@check("6-42", "3-27", own=True, ways=(DARK,), s=60, web=True)
def older_above(p):
    "Older messages come in above what's read without moving it, over a slow link too"
    p.go_to("Ten thousand turns")
    p.settle(0.4, 5)
    p.rig.link("near", "slow")
    moved, seen = [], set()
    for _ in range(16):
        p.scroll(p.pane, -2500)
        p.rest(0.15)
        rows, w = None, p.watch()
        p.rest(0.6)
        for f in w.stop().frames:
            now = {l.text: l.rect.y for l in f.lines if p.pane.holds(l.rect.x + 2, l.rect.cy) and len(l.text) > 24}
            same = [now[t] - y for t, y in (rows or {}).items() if t in now]
            if same:
                moved.append(max(same, key=abs))
            rows = now
            seen |= set(now)
        w.never_blank(inside=p.pane)
    expect(len(seen) > 100, f"it stopped after {len(seen)} lines")
    expect(moved and max(map(abs, moved)) < 2.1, f"what was read moved by {max(moved, key=abs) if moved else None} pt with nobody scrolling")


@check("D-7", "7-78", ways=BOTH)
def bookmark(p):
    "A passage picked out in a chat under a Bot is kept, with a note, on that Bot's Bookmarks page; a chat no Bot has to do with offers none"
    def pick():
        l = next(l for l in p.read(inside=p.pane) if len(l.text) > 20 and "tool call" not in l.text and 14 < l.rect.x - p.pane.x < 30 and l.rect.y > p.pane.y + 20 and l.rect.bottom < p.pane.bottom - 20 and l.words[0].size > 11)
        p.drag((l.rect.x + 2, l.rect.cy), (min(l.rect.right, p.pane.right) - 4, l.rect.cy))
        p.right((l.rect.x + 12, l.rect.cy))
        p.need("=Copy")
        return l
    p.go_to("Repaint the hands")
    p.settle(0.3, 4)
    pick()
    p.lack("Bookmark…")
    p.key("esc")
    p.key("esc")
    p.go_to("Water the seedlings")
    p.settle(0.3, 4)
    l = pick()
    p.press(p.need("Bookmark…"))
    p.need("Kept on Juniper's Bookmarks page")
    note = p.fresh("mind the frost")
    p.type(note)
    p.settle(0.3, 4)
    p.shot(f"bookmark-{p.name}.png")
    p.key("enter")
    p.see("Bookmarked on Juniper's Bookmarks page", 5)
    page = p.rig.root / "data/baude/server/bots/Juniper/docs/Bookmarks.md"
    text = page.read_text()
    expect(note in text and " ".join(l.text.split()[1:5]) in text and "Water the seedlings" in text, f"the page says {text[:300]!r}")
    # The page has it, and where it's from opens that chat.
    from .memory import memory
    panel = memory(p)
    p.press(p.need("=docs", inside=panel))
    p.press(p.see("=Bookmarks", 3, kind="text", last=True))
    p.until(lambda f: f.has(note, panel), "the note on the Bookmarks page", 5)
    p.settle(0.3, 4)
    p.press(p.need("Water the seedlings", kind="text", inside=panel))
    p.chat_shown("Water the seedlings", 5)


@check("P947-1", web=True)
def rolls_over_pictures(p):
    "The wheel scrolls a chat with the pointer on a picture as it does beside one"
    p.go_to("Three hundred pictures")
    on = (p.pane.x + 80, p.pane.cy)
    p.move(on)
    p.settle(0.4, 5)
    at = lambda f: {tidy(l.text): l.rect.y for l in f.lines if l.seen.meets(p.pane) and len(l.text) > 24 and l.rect.bottom < p.box.rect.y}
    was = at(p.now)
    expect(was, "no words beside its pictures to go by")
    for _ in range(3):
        p.scroll(on, -200)
        p.rest(0.3)
    p.until(lambda f: all(at(f).get(w, 9999) > y + 150 for w, y in was.items()), "the chat scrolled by three turns of the wheel", 5)


@check("P911-1", web=True)
def said_by_others(p):
    "A chat others write to opens: who each message is from is at its top, and pressing a Bot's name there opens the Bot's chat"
    p.go_to("Who said what")
    p.show("Is it lit?", 6, inside=p.pane)
    p.scroll(p.pane, -20000)
    p.show("The oil's come. Two barrels", 4, inside=p.pane)
    link = next(w for w in line_of(p, "Juniper, a Bot").words if "Juniper" in w.text)
    p.press((link.rect.cx, link.rect.cy))
    # The narrow title is "Juni…". Keep the press narrow, then read the whole title.
    if p.now.size[0] < 1100:
        p.resize(1100, p.now.size[1])
    p.until(lambda f: any("Juniper" in l.text for l in f.lines if l.rect.bottom <= 46), "Juniper's own chat", 4)


@check("P242-1", ways=(DARK,), own=True)
def picture_whole(p):
    "A picture Claude read smaller than its file opens large as it is in the chat, then the file's own takes its place, and Copy gives that one"
    from heavy import png
    p.mine()
    p.say("PICTURE")
    p.done()
    folder = pathlib.Path(next(r["cwd"] for r in p.rig.said(p.key_of_chat) if r.get("cwd")))
    (folder / "docs").mkdir(exist_ok=True)
    (folder / "docs/tower.png").write_bytes(png(1600, 1050, (52, 101, 164), (26, 50, 90)))
    pics = lambda f: [Rect(*x[:4]) for x in f.raw["pic"] if p.pane.holds(x[0] + x[2] / 2, x[1] + x[3] / 2) and x[3] > 60]
    at = p.until(pics, "the picture in the chat", 6)[-1]
    p.settle(0.4, 5)
    p.press((at.cx, at.cy))
    p.see("Close (Esc)", 4)
    p.show("1600×1050", 6)
    p.rest(0.6)
    p.shot("picture_whole.png")
    p.press("=Copy")
    p.rest(0.5)
    p.key("esc")


@check("B-7", ways=(DARK,))
def picture_outside(p):
    "A picture sent in a chat, with no file here, opens in its default app, from its menu and from Open over it large: the same file both times, with what was sent in it"
    p.go_to("Three hundred pictures")
    at = p.see("The last one is the best", 6, kind="text", inside=p.pane).rect
    p.settle(0.4, 5)
    on = (p.pane.right - 60, at.y - 60)
    p.right(on)
    p.press(p.need("Open with default app"))
    first = p.until(lambda f: p.opened(), "what's opened", 4)[-1]
    p.press(on)
    p.see("Close (Esc)", 4)
    p.press("=Open")
    both = p.until(lambda f: p.opened()[1:], "it opened from there", 4)
    expect(both[-1] == first and first.startswith("file:///"), f"opened {p.opened()}")
    path = pathlib.Path(urllib.parse.unquote(first[7:]))
    kind = path.read_bytes()[:4]
    path.unlink()
    expect(kind in (b"\x89PNG", b"\xff\xd8\xff\xe0", b"GIF8", b"RIFF"), f"{path.name} holds {kind}")


@check("B-7", "6-71", ways=BOTH)
def picture_of_the_web(p):
    "A picture a reply names on the web is drawn under its address, opens large, copies, and opens in the browser and in its default app; one of this computer's network isn't fetched, and says what it was"
    from heavy import png
    (p.rig.root / "web").mkdir(exist_ok=True)
    (p.rig.root / "web/lantern.png").write_bytes(png(700, 460, (90, 140, 90), (30, 60, 40)))
    p.mine()
    p.say("SAY Here: \n\n![A lantern](https://example.invalid/pictures/lantern.png?big=1)\n\n![An inner lamp](http://127.0.0.1/lantern.png)")
    p.done()
    pics = lambda f: [Rect(*x[:4]) for x in f.raw["pic"] if p.pane.holds(x[0] + x[2] / 2, x[1] + x[3] / 2) and x[3] > 60]
    at = p.until(pics, "the picture in the chat", 6)[-1]
    p.settle(0.4, 5)
    at = pics(p.now)[-1]
    expect(at.w <= 481 and abs(at.w / at.h - 700 / 460) < 0.02, f"drawn at {at}")
    p.show("An inner lamp", 4, inside=p.pane)
    p.shot(f"picture-of-the-web-{p.name}.png")
    seen = len(p.opened())
    p.right((at.cx, at.cy))
    p.press(p.need("Open in Your Browser"))
    p.until(lambda f: len(p.opened()) > seen, "it in the browser", 4)
    expect(p.opened()[-1] == "https://example.invalid/pictures/lantern.png?big=1", f"opened {p.opened()[-1]}")
    p.press((at.cx, at.cy))
    p.see("Close (Esc)", 4)
    p.see("700×460", 4)
    p.see("lantern.png", 2)
    p.key("esc")
    p.gone("Close (Esc)")


@check("D-23", ways=BOTH)
def picture_over_its_chat(p):
    "A picture opened large lies over the window it came from, which darkens under it: it's not gone at once"
    p.go_to("Three hundred pictures")
    p.see("The last one is the best", 6, kind="text", inside=p.pane)
    p.rest(1.2)                         # (one of them plays: it's never still)
    at = p.see("The last one is the best", 6, kind="text", inside=p.pane).rect
    p.press((p.pane.right - 60, at.y - 60))
    p.see("Close (Esc)", 4)
    p.key("left")                       # (the one before is small: there's window all round it; it moves, so it's never settled)
    p.rest(0.8 * rigs.longer())
    get = p.pixels()
    seen = [sum(get(x, y)) for y in range(130, round(p.now.size[1]) - 70, 4) for x in range(60, 240, 3)]
    p.shot(f"picture-over-its-chat-{'light' if p.light else 'dark'}.png")
    p.key("esc")
    expect(max(seen) - min(seen) > 9, f"nothing of the window is seen under it: from {min(seen)} to {max(seen)}")


@check("P719-1", "B-7", web=True)
def keys_after_large(p):
    "A picture opened large with the mouse and shut with Esc gives the keys back to the message box, with no ring left on the picture"
    p.go_to("Three hundred pictures")
    p.press(p.box)
    at = p.see("The last one is the best", 6, kind="text", inside=p.pane).rect
    p.settle(0.4, 5)
    p.press((p.pane.right - 60, at.y - 60))
    p.see("Close (Esc)", 4)
    p.key("esc")
    p.gone("Close (Esc)")
    p.type("after it")
    p.until(lambda f: f.field and f.field.value.endswith("after it"), "what's typed in the box", 3)
    p.key("cmd+a")
    p.key("backspace")


@check(ways=(DARK,), web=True)
def back_where_it_was(p):
    "Scrolled up and left for a tab beside it, a chat with pictures comes back where it was, not at its end"
    p.go_to("Files by their names")
    p.settle(0.4, 5)
    to_top(p)
    p.settle(0.4, 5)
    # (from the top of what scrolls: the tabs' bar over it is only there with a second one)
    def line(f):
        y = next((l.rect.y for l in f.lines if "I changed" in l.text and l.rect.y > 46), None)
        return y and y - next(s[1] for s in reversed(f.raw["scroll"]) if Rect(*s[:4]).holds(p.pane.cx, p.pane.cy))
    was = line(p.now)
    expect(was, "its first links aren't in sight")
    p.press(word_at(p, "clock.py"))
    p.until(lambda f: line(f) is None, "the file, in a tab beside it", 5)
    p.rest(2.5)                                 # (its pictures out of sight long enough to be let go of)
    p.press(p.see("Files by their names", kind="text", inside=Rect(p.edge, 0, 2000, 100)) if not p.now.find("=Chat", inside=Rect(p.edge, 0, 2000, 100)) else p.see("=Chat", inside=Rect(p.edge, 0, 2000, 100)))
    p.rest(1.5)
    now = line(p.now)
    expect(now and abs(now - was) < 2, f"its first links are at {now}, and were at {was}")


@check("P333-1", web=True, own=True, s=60)
def answer_kept(p):
    "An answer held for a chat shows itself, not the note its agent is given; sent, the card's gone and the chat answers it"
    p.go_to("A message held for it")
    p.show("It went out at three.", 6, inside=p.pane)
    p.lack("The log's read", 1, inside=p.pane)
    p.see("Read the log", 2, inside=p.pane)
    p.move(p.see("It went out at three.", inside=p.pane))
    p.press("Send", inside=p.pane)
    p.until(lambda f: not any(t.text == "held" for t in f.texts), "the row's mark gone", 8)
    p.until(lambda f: f.has("Taken in, thank you.", p.pane), "the chat's answer to it", 10)
    p.lack("It went out at three.", 1, inside=p.pane)


@check("B-5", "10-25", ways=BOTH, own=True, web=True)
def what_a_run_read(p):
    "A folded run of calls has the pictures, films and sounds it read at its line's right end, each file once: four at most, the last dimmed under +N where there are more, which opens it large"
    p.mine()
    p.say("SHELF")
    p.done()
    line = p.until(lambda f: next((l for l in f.lines if l.text.strip().startswith("8 tool calls") and l.rect.meets(p.pane)), None), "the run's line", 6)
    p.settle(0.4, 5)
    more = p.need("+3", kind="text", inside=p.pane).rect
    expect(abs(more.cy - line.rect.cy) < 4, f"+3 is at {more}, the line at {line.rect}")
    pics = lambda f: [Rect(*x[:4]) for x in f.raw["pic"] if abs(x[1] + x[3] / 2 - line.rect.cy) < 6 and x[0] > line.rect.right]
    first = p.until(pics, "the first picture", 5)[0]
    film, sound = (p.need(n, kind="control", inside=p.pane).rect for n in ("Play field.mp4", "Play bell.wav"))
    expect(first.x < film.x < sound.x < more.x, f"they're not in the order they were read: {first}, {film}, {sound}, {more}")
    expect(all(abs(r.w - 36) < 2 and abs(r.h - 36) < 2 for r in (film, sound)), f"they're {film} and {sound}")
    p.shot(f"run-read-{p.name}.png")
    p.press((more.cx, more.cy))
    p.see("Close (Esc)", 4)
    p.show("302×200", 5)
    p.key("esc")
    p.gone("Close (Esc)", 3)
    p.press((line.rect.x + 20, line.rect.cy))
    p.until(lambda f: not f.find("+3", kind="text", inside=p.pane), "the run open, without them", 4)


@check("6-93")
def mesh_card_hover(p):
    "The recipient link underlines on hover."
    p.go_to("Others asked to help")
    r = next(w.rect for w in line_of(p, "Juniper").words if "Juniper" in w.text)
    p.hover((r.x - 8, r.cy))
    p.rest(.25)
    p.shot(f"recipient-away-{p.name}.png")
    before = p.pixels()
    p.hover((r.cx, r.cy))
    p.rest(.25)
    p.shot(f"recipient-over-{p.name}.png")
    over = p.pixels()
    expect(any(sum(before(x, y) != over(x, y) for x in range(int(r.x), int(r.right))) > r.w * .7
               for y in range(int(r.cy), int(r.bottom) + 4)), "no underline under the recipient")


@check("D-9")
def deny_fill(p):
    "Deny has a solid destructive fill and white lettering."
    p.go_to("May I list the files?")
    r = next(w.rect for w in line_of(p, "Deny").words if w.text == "Deny")
    p.shot(f"deny-{p.name}.png")
    pixel = p.pixels()
    red, green, blue = pixel(r.x - 5, r.cy)
    expect(abs(red - 230) + abs(green - 45) + abs(blue - 66) < 15, f"Deny fill {red,green,blue}")
    expect(any(min(pixel(x, y)) > 235 for x in range(int(r.x), int(r.right))
               for y in range(int(r.y), int(r.bottom))), "Deny lettering isn't white")


@check("6-93")
def session_header_tip(p):
    "The session can be opened from its whole header and names the host on hover."
    p.go_to("Others asked to help")
    p.hover(line_of(p, "Repaint the hands"))
    p.see("Open this chat on Workshop", 3)


@check("2-23")
def compact_tip(p):
    "The compaction marker explains what happened on hover."
    p.go_to("Compacted, then stopped")
    p.move(p.see("Conversation compacted", inside=p.pane, last=True))
    p.see("Claude Code summarised", 3)


@check("4-14")
def publication_hover(p):
    "The quiet publication line comes up to full ink under the pointer."
    p.go_to("Pages it published")
    r = line_of(p, "Published Harbour rota").rect
    p.hover((r.right + 15, r.cy))
    p.rest(.3)
    before = p.pixels()
    p.hover((r.cx, r.cy))
    p.rest(.3)
    after = p.pixels()
    # Opacity blends in linear light. Encoded RGB over a dark surface
    # changes by much less than 40% when 60% ink becomes opaque.
    def linear(channel):
        v = channel / 255
        return v / 12.92 if v <= .04045 else ((v + .055) / 1.055) ** 2.4

    def contrast(image):
        base = image(r.x - 3, r.cy)
        return max(sum(abs(linear(a) - linear(b)) for a, b in zip(base, image(x, y)))
                   for x in range(int(r.x), int(r.right)) for y in range(int(r.y), int(r.bottom)))

    dim, full = contrast(before), contrast(after)
    expect(.5 * full < dim < .7 * full, f"publication contrast {dim} to {full}")


@check("4-14")
def publication_menu(p):
    "The publication line has the web link menu for that page."
    p.go_to("Pages it published")
    p.right(line_of(p, "Published Harbour rota"))
    p.see("Copy Link", 3)
    p.press("Copy Link")
    p.gone("Copy Link", 3)
    expect(p.copied() == "https://claude.ai/artifact/rota-1", p.copied())


@check("D-9")
def plan_in_card(p):
    "The plan can be read before granting permission and the agent gets the answer."
    p.mine()
    p.say("PLAN")
    p.see("Drop the cached value", 12, inside=p.pane)
    p.shot(f"plan-ready-{p.name}.png")
    p.press("=Allow", inside=p.pane)
    p.see("Starting on it.", 10, inside=p.pane)


@check("6-74", own=True, s=90)
def filed_sounds(p):
    "Sounds a reply links by their file:// addresses, in a list, have a player each under it, on this computer and on another host, there from a folder that isn't the chat's"
    import side as sides
    for title, home in ((None, f"{p.rig.root}/home"), ("Tall ones upstairs", f"{p.rig.root}/attic/home")):
        at = pathlib.Path(home) / "sound covers"
        at.mkdir(exist_ok=True)
        names = ("01_waltz.mp3", "02_lullaby.mp3")
        for n in names:
            subprocess.run([sides.FFMPEG, "-v", "error", "-y", "-f", "lavfi", "-i", "sine=f=440:d=6", str(at / n)], check=True)
        if title: p.go_to(title)
        else: p.mine()
        link = lambda n: f"[{n}](file://{str(at).replace(' ', '%20')}/{n})"
        p.press(p.box)
        p.type(f"SAY Two of them: {link(names[0])} and {link(names[1])}, by hand.")
        p.key("cmd+enter")
        p.done(20)
        for n in names: p.need(f"Play {n}", 10, inside=p.pane)
        p.press(p.need(f"Play {names[1]}", inside=p.pane))
        p.until(lambda f: any("0:01 / 0:06" in l.text for l in f.lines), "a second of it", 10)
        p.settle(0.2, 3)
        p.shot(f"filed-sounds-{'far' if title else 'here'}.png")
        p.press(p.need("=Pause"))
