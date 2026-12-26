"""What no other file has: """
import contextlib, json, os, pathlib, re, sqlite3, subprocess, time, uuid
import rig as rigs
from checks import *
from . import dialogs, left, palette, record
from .reading import to_top, word_at
from .signal import CLOCK, TABLES, name as name_at, repository, switch, told    # (`from . import signal` is Python's own)



@check(own=True, web=True, s=50)
def denied_shown(p):
    "A call the person refused says so on its line, once Deny's pressed; one that failed by itself doesn't"
    p.mine()
    p.say("ASK")
    p.press(p.need("=Deny", 8))
    p.show("OK, skipped it.", 8)
    p.see("· denied", 3, inside=p.pane)
    p.say("SHELLS")
    p.rest(4)
    expect(len(p.now.all.split("· denied")) == 2, "another call says it was denied")


@check(own=True, web=True, s=50)
def meter_full(p):
    "Once claude says the prompt is too long the context meter is full and red, whatever was counted; the next turn that ends well has it as it was"
    p.mine()
    p.say("hello")
    p.done()
    count = lambda f: next((l for l in f.lines if re.fullmatch(r"[\d.]+k? / [\d.]+[kM]", tidy(l.text))), None)

    def red_at_end():
        line = p.until(count, "the count in the meter", 5).rect
        p.move((p.pane.cx, p.pane.y + 80))
        p.settle(0.4)
        r, g, b = p.pixels()(line.right - 8, line.cy)
        seen.append(((r, g, b), str(line)))
        return r - max(g, b) > 60
    seen = []
    expect(not red_at_end(), "the meter's full before anything")
    p.say("TOOLONG")
    p.show("Prompt is too long", 8)
    for _ in range(12):                         # (a page that's still says nothing new: looked at anew each time)
        if red_at_end():
            break
        p.rest(0.4)
    else:
        raise Wrong(f"the meter isn't full and red: {seen[-3:]}")
    p.say("hello again")
    p.done()
    p.rest(0.5)
    expect(not red_at_end(), "it stays full")


@check("4-92", own=True, web=True, s=90)
def pages_end_alike(p):
    "Every page of the side panel that's longer than its window ends with the same space under its last row"
    from .files import folder
    from .work import panel
    repository(p.rig)
    folder(p, "ends-shelf", 30)
    p.go_to(CLOCK)
    p.resize(p.now.size[0], 520)
    at = panel(p, "Files")
    p.press(p.until(lambda f: f.find("=ends-shelf", kind="text", inside=at), "the folder's row", 6).rect)
    ends = {}
    for page in ("Files", "Git", "Signal", "Tasks", "Memory", "Processes", "Subagents"):
        tab = p.now.find(page, inside=Rect(at.x, 0, 2000, 130))
        if not tab:
            continue
        p.press(tab)
        p.rest(1)
        p.scroll((at.cx, at.cy), -90000)
        p.move((p.edge + 60, 200))
        p.settle(0.4)
        get, low = p.pixels(), p.now.size[1] - 2
        row = lambda y: [get(x, y) for x in range(int(at.x) + 24, int(at.right) - 24, 3)]
        ground = get(at.x + 24, low)
        last = next((y for y in range(int(low), int(at.y), -1) if any(max(abs(a - b) for a, b in zip(c, ground)) > 8 for c in row(y))), at.y)
        p.shot(f"ends-{page}.png")
        if low - last < 60:                 # (one that's shorter than the window ends where it ends)
            ends[page] = low + 1 - last
    expect(len(ends) >= 2, f"only {ends} is longer than the window")
    expect(max(ends.values()) - min(ends.values()) <= 2 and min(ends.values()) >= 8, f"under their last rows there's {ends}")


def unlike(p, a, b, step=2):
    """Where two pictures of the window differ, but for the message box (its caret blinks) and the scroll bar's edge (it fades): how many places, and the box round them."""
    w, h = (int(n) for n in p.now.size)
    box = p.box.rect
    at = [(x, y) for y in range(0, h, step) for x in range(0, w, step)
          if not p.pane.right - 14 < x < p.pane.right and not (box.x - 4 < x < box.right + 4 and box.y - 4 < y < box.bottom + 4) and max(abs(m - n) for m, n in zip(a(x, y), b(x, y))) > 12]
    return len(at), at and (min(x for x, _ in at), min(y for _, y in at), max(x for x, _ in at), max(y for _, y in at))


@check("6-135", web="only", own=True, s=110)
def nothing_stale(p):
    "After menus, dialogs, pages and panels come and go over a scrolled chat, the window is as if it were drawn anew"
    p.go_to("Forty columns, three hundred rows")
    p.scroll(p.pane, -900)
    p.settle(0.5, 4)

    def menu():
        p.press(p.any("Main menu", "open-menu", "Menu"))
        p.rest(0.5)
        p.key("esc")

    def dialog():
        p.key("ctrl+k")
        p.rest(0.6)
        p.key("esc")

    def pages():
        p.go_to("Fix the slow clock")
        p.go_to("Forty columns, three hundred rows")

    def bar():
        p.key("ctrl+b")
        p.rest(0.5)
        p.key("ctrl+b")

    def panel():
        p.key("ctrl+opt+b")
        p.rest(0.6)
        p.key("ctrl+opt+b")

    def rolled():
        p.scroll(p.pane, 300)
        p.scroll(p.pane, -500)
    w, h = p.now.size
    for did in (menu, dialog, pages, bar, panel, rolled):
        did()
        p.move((w - 3, 3))
        p.rest(0.6 * rigs.longer())
        p.settle(0.4, 4)
        was = p.pixels()
        p.resize(w, h + 40)
        p.rest(0.3)
        p.resize(w, h)
        p.rest(0.6 * rigs.longer())
        p.settle(0.4, 4)
        n, where = unlike(p, was, p.pixels())
        if n > 6:
            p.shot(f"stale-{did.__name__}.png")
        expect(n <= 6, f"after {did.__name__} {n} places aren't as when it's drawn anew: {where}")


@check("6-130", web=True, own=True)
def even_insets(p):
    "The message box is as far from its left as from its right, at every width"
    from .frame import well
    p.go_to("Fix the slow clock")
    for w in (800, 1200, 1900):
        p.resize(w, 800)
        p.settle(0.5, 4)
        inside, box = well(p), p.box.rect
        left, right = box.x - inside.x, inside.right - box.right
        expect(abs(left - right) <= 1.5, f"at {w} the message box is {left:.1f} from the left and {right:.1f} from the right")
