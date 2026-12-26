"""D-25 to D-31, D-46, D-48, D-49, D-53: the pointer, menus, side bars, keys, starting again."""
from checks import *
from checks.inbox import raise_


@check("D-25", "6-100", "7-23", web=True)
def pointer(p):
    "The pointer is a hand over what's pressed, a caret over text, a splitter over an edge, at once"
    p.go_to("Fix the slow clock")
    pane, f = p.pane, p.now
    words = p.until(lambda f: next((l for l in reversed(f.lines) if pane.holds(l.seen.cx, l.seen.cy) and l.seen.h > l.rect.h - 1 and len(l.text) > 24), None), "an answer to point at")
    button = p.any("=New session", "New session")
    row = p.row("Repaint the hands")
    tour = [(row, "hand", "a chat's row"), ((words.rect.x + 40, words.seen.cy), "text", "an answer's words"), (button, "hand", "New session"), (p.box, "text", "the message box"),
            ((p.edge, pane.cy), "sideways", "the left bar's edge"), (row, "hand", "the row again"), ((words.rect.x + 60, words.seen.cy), "text", "the words again")]
    for at, shape, what in tour:
        p.move(at)
        try:
            p.cursor(shape, 0.4)
        except Wrong:
            raise Wrong(f"over {what} the pointer is {p.now.cursor}, not {shape}")


def shown(p, more=1):
    """How many things can be pressed; a menu open adds its rows."""
    return len(p.now.controls)


def four_ways(p, button, items, what, elsewhere=None):
    """Opens and closes a menu every way there is; it's left closed."""
    is_open = lambda f: all(f.find(i) for i in items)
    elsewhere = elsewhere or (p.pane.x + 8, p.pane.bottom - 8)       # (asked now: what's behind an open menu can't be found)
    b = p.any(*button)
    p.press(b)
    try:
        p.until(is_open, what, 2)
    except Wrong:
        raise NotBuilt(f"{what} with {', '.join(items)}")
    p.rest(0.3)
    p.press((b.rect.cx, b.rect.cy))
    p.until(lambda f: not is_open(f), f"{what} closed by its button", 1.5)
    w = p.watch()
    p.rest(0.6)
    w.stop()
    expect(not any(is_open(f) for f in w.frames) and not is_open(p.now), f"{what} opened again by itself after its button closed it")
    for how in ("esc", "elsewhere"):
        p.press(p.any(*button))
        p.until(is_open, f"{what} open again", 1.5)
        p.rest(0.25)
        if how == "esc":
            p.key("esc")
        else:
            p.press(elsewhere)
        p.until(lambda f: not is_open(f), f"{what} closed by {how}", 1.5)
        p.rest(0.25)
        expect(not is_open(p.now), f"{what} came back after {how}")


MENUS = {"menu": (("=Menu", "open-menu"), ("Open in Record", "Copy Transcript")),
         "mode": (("=Manual", "Permission mode", "=Auto"), ("Accept edits", "Plan")),
         "model": (("Opus", "Model", "Sonnet"), ("Opus", "Haiku")),
         "effort": (("Thinking effort", "=High", "High effort", "=Medium"), ("Low", "Medium")),
         "groups": (("Group by", "view-more"), ("Folder", "Created", "Updated"))}


@check("D-26", "D-53", "6-101", "7-24", web=True)
def main_menu(p):
    "The main menu opens, closes by its button and stays closed, by Escape, by a press elsewhere; picks; says its keys"
    p.go_to("Fix the slow clock")
    # (it may reach the window's foot: beside it's the chat)
    four_ways(p, *MENUS["menu"], "the main menu", (p.pane.x + 60, 300))
    p.press(p.any(*MENUS["menu"][0]))
    top = p.see("Copy Transcript")
    p.rest(0.2)
    # (a low window's menu ends under what's shown of it)
    if not p.now.find("=Send Feedback"):
        p.scroll(top, 2000)
        p.see("=Send Feedback")
    f = p.now
    for item, key in (("Settings", "⌘,"), ("Send Feedback", "⌘.")):
        at = f.find(item)
        beside = f.words(Rect(at.rect.x, at.rect.y + 2, 400, at.rect.h - 4))
        there = key if sys.platform == "darwin" else key.replace("⌘", "Ctrl+")
        expect(there in beside.replace(" ", ""), f"{item} doesn't show {there}: {beside!r}")
    p.press("=Mesh")
    p.until(lambda f: not (f.find("Send Feedback") and f.find("Mesh")), "the menu gone when picked", 2)
    expect(not p.now.find("Record"), "a press meant to close the menu ran Open in Record")


@check("D-26", ways=(DARK,))
def record_item(p):
    "The menu's item asks for Record, once, and the app goes on (in a test nothing is started: it says what it would)"
    p.press(p.any(*MENUS["menu"][0]))
    p.press(p.need("Open in Record"))
    asked = lambda: re.findall(r"! record (.+)$", (p.rig.root / "apps" / p.name / "wire").read_text(errors="replace"), re.M)
    end = time.time() + 4 * rigs.longer()
    while not asked() and time.time() < end:
        time.sleep(0.05)
    p.rest(0.4)
    expect(len(asked()) == 1, f"it was asked for {len(asked())} times")


@check("D-26", "D-53", web=True)
def menu_typed_at_once(p):
    "What's typed right after the press that opens a menu is in its search, all of it, five times of five; after Escape the message has the keys again"
    p.go_to("Fix the slow clock")
    p.type("before ")
    p.need("before")
    opens = p.any(*MENUS["model"][0]).rect
    short = []
    for i in range(5):
        p.press((opens.cx, opens.cy))
        p.type("haiku", pause=0)
        try:
            p.until(lambda f: f.find("Haiku") and not any(l.text.strip() == "Sonnet 5.5" and not l.rect.meets(opens) for l in f.lines) and any(l.text.strip() == "haiku" for l in f.lines), "the list narrowed", 3)
        except Wrong:
            short.append(i + 1)
            p.shot(f"menu_typed_at_once-{i}.png")
        p.key("esc")
        p.rest(0.4)
    expect(not short, f"letters were lost in rounds {short}")
    p.type("and after")
    p.need("before and after")
    p.key("cmd+a")
    p.key("backspace")


@check("D-48", "D-49", s=60, own=True)
def opened_typed_at_once(p):
    "What's typed right after the key or the press that opens a tab, a find bar or a dialog is in it, all of it, five times of five; after it the message has the keys again"
    short = []

    def said(what, there, shut=None):
        try:
            p.until(there, what, 4)
        except Wrong:
            short.append(what)
            p.shot(f"typed_at_once-{len(short)}.png")
        if shut:
            p.key(shut)
            p.rest(0.4)

    p.go_to("Fix the slow clock")
    p.type("before ")
    p.need("before")
    line = lambda text: lambda f: any(l.text.strip() == text for l in f.lines)
    for i in range(5):
        p.key("cmd+f")
        p.type("tide", pause=0)
        said(f"find {i + 1}", line("tide"), "esc")
        p.key("cmd+k")
        p.type("hands", pause=0)
        said(f"names {i + 1}", line("hands"), "esc")
    from checks import left, terminal
    for i in range(5):
        left.menu(p, "Fix the slow clock")
        p.move(p.see("Move to Group", kind="text"))
        p.press(p.see("New Group", 2, kind="text"))
        p.type("shelf", pause=0)
        said(f"a group's name {i + 1}", lambda f: line("shelf")(f) or f.field and f.field.value == "shelf", "esc")
    p.type("and after")
    said("the message", line("before and after"))
    p.key("cmd+a")
    p.key("backspace")
    terminal.open_it(p)
    for i in range(5):
        p.key(terminal.OWN + "t")
        for c in f"echo n{i}$((1+1))":
            p._text(c)
        p.key("enter")
        said(f"terminal {i + 1}", lambda f: f"n{i}2" in terminal.rows(f))
    expect(not short, f"letters were lost: {short}")


@check("D-26", "D-53", web=True)
def menu_search(p):
    "The search over a menu's list copies, cuts and pastes, and finds what's pasted"
    p.go_to("Fix the slow clock")
    p.press(p.any(*MENUS["model"][0]))
    p.see("Haiku")
    p.type("sonnet")
    p.gone("Haiku")
    p.key("cmd+a")
    p.key("cmd+x")
    p.see("Haiku")
    p.until(lambda f: p.copied() == "sonnet", "what was cut on the clipboard", 2)
    p.key("cmd+v")
    p.gone("Haiku")
    p.see("Sonnet")
    p.key("esc")
    p.until(lambda f: not (f.field and f.field.value == "sonnet"), "the menu gone", 2)     # (the header may say Sonnet too)


@check("D-26", "D-53", web=True)
def header_menus(p):
    "Mode, model, effort and Group by each open, close by their button and stay closed, by Escape and elsewhere"
    p.go_to("Fix the slow clock")
    missing = []
    for name in ("mode", "effort", "model", "groups"):
        try:
            # (the groups' reaches over the chat's lower left corner)
            four_ways(p, *MENUS[name], f"the {name} menu", (p.pane.cx, p.pane.bottom - 8) if name == "groups" else None)
        except NotBuilt as e:
            missing.append(str(e))
    if missing:
        raise NotBuilt("; ".join(missing))


@check("D-26", "D-53", web=True)
def chat_menu(p):
    "A chat's menu opens at the pointer on a right-press, on another row at once, and closes"
    a, b = p.row("Fix the slow clock"), None
    p.right(a)
    x, y = p.mouse
    r = p.need("Rename")
    # (up to it, where there's no room under it)
    last = p.need("Move to Trash")
    expect(abs(r.rect.x - x) < 60 and r.rect.y - 80 < y < last.rect.bottom + 60, f"it opened at {r.rect}, the pointer at {x:.0f},{y:.0f}")
    p.key("esc")
    p.gone("Rename", 1.5)
    b = p.row("Repaint the hands")
    p.right(b)
    p.see("Rename", 1.5)
    for i in ("Archive", "Move to Trash"):
        p.need(i)
    p.press((p.pane.cx if p.now.find("Message") else p.now.size[0] - 40, 300))
    p.gone("Rename", 1.5)


@check("D-27", "D-49", "1-15", web=True)
def left_bar(p):
    "The left bar's edge drags with the hand, the chat rewrapping with it; drags shut, and back"
    p.go_to("Ten thousand turns")
    p.settle(0.3, 6)
    y, x = p.pane.cy, p.edge
    p.hover((x, y))
    p.cursor("sideways")
    w = p.watch()
    p.drag((x, y), by=(90, 0), steps=24)
    p.rest(0.2)
    w.stop()
    expect(abs(p.edge - x - 90) < 4, f"drawn 90 pt it went {p.edge - x:.0f}")
    gaps = []
    for f in w.frames:
        try:
            edge = next(Rect(*s[:4]).right for s in f.raw["scroll"] if s[0] < 60 and s[2] < f.size[0] * 0.6 and s[3] > 200)
        except StopIteration:
            continue
        inside = [l.rect.x for l in f.lines if l.seen.x > edge and l.rect.h < 40 and l.seen.cy > 80]
        if inside:
            gaps.append(round(min(inside) - edge))
    expect(len(set(gaps)) and max(gaps) - min(gaps) <= 3, f"the chat lagged behind the hand: {sorted(set(gaps))}")
    slow = sorted(w.cost())[-2] if len(w.frames) > 3 else 0
    quick(slow < 16, f"a frame took {slow:.0f} ms while dragging")
    p.drag((p.edge, y), (4, y), steps=20)
    p.rest(0.6)
    expect(not p.now.find("New session"), "dragged to the window's edge it didn't shut")
    p.hover((2, y))
    p.cursor("sideways")
    p.drag((2, y), (260, y), steps=20)
    p.rest(0.6)
    p.see("New session", 1.5)


@check("D-27", web=True)
def right_bar(p):
    "The side panel opens by its key and button, drags, drags shut, and back"
    p.go_to("Fix the slow clock")
    wide = p.box.rect.right
    p.key("ctrl+opt+b")
    try:
        p.until(lambda f: p.box.rect.right < wide - 200, "the side panel", 2)
    except Wrong:
        raise NotBuilt("the side panel by its key")
    p.rest(0.4)
    x = next((x for x in range(int(p.box.rect.right), int(p.now.size[0] - 200)) if _sideways(p, x)), None)
    expect(x, "no edge to take hold of")
    y = p.pane.cy
    before = p.box.rect.right
    p.drag((x, y), by=(-60, 0))
    p.rest(0.3)
    expect(abs(before - p.box.rect.right - 60) < 5, f"drawn 60 pt it went {before - p.box.rect.right:.0f}")
    p.drag((x - 60, y), (p.now.size[0] - 3, y), steps=24)
    p.rest(0.6)
    expect(p.box.rect.right > wide - 4, "dragged to the window's edge it didn't shut")
    p.drag((p.now.size[0] - 2, y), by=(-380, 0), steps=24)
    p.rest(0.6)
    expect(p.box.rect.right < wide - 200, "it doesn't drag back from the edge")


def _sideways(p, x):
    p.move((x, p.pane.cy))
    time.sleep(0.02)
    return p.now.cursor == "sideways"


@check("D-28", "2-53", "7-20", web=False)
def keys(p):
    "The window's keys work with the message box focused"
    p.go_to("Fix the slow clock")
    p.press(p.box)
    missing, box = [], p.box.id                 # (what opens over the chat covers its box)

    def does(chord, ready, what, undo="esc"):
        try:
            p.key(chord)
            p.until(ready, what, 1.5)
            p.rest(0.3)
            if undo:
                p.key(undo)
                p.rest(0.4)
        except Wrong:
            missing.append(f"{chord} ({what})")
            p.key("esc")
            p.rest(0.2)
    does("ctrl+b", lambda f: not f.find("Juniper"), "hides the left bar", "ctrl+b")
    does("f9", lambda f: not f.find("Juniper"), "hides the left bar", "f9")
    before = len(p.now.controls)
    does("cmd+k", lambda f: f.field and f.field.rect.y < f.size[1] * 0.6 and f.field.id != box, "the palette, its box focused")
    does("cmd+f", lambda f: f.has("Find in chat") or f.field and "Find" in f.field.name, "the find bar")
    does("cmd+shift+f", lambda f: f.field and f.field.rect.y < f.size[1] * 0.5, "the search of every chat")
    does("cmd+.", lambda f: f.find("Save") and f.find("Cancel"), "Send Feedback")
    does("cmd+,", lambda f: f.find("=General") and f.find("=Subscriptions"), "Settings")
    size = lambda f: next((l.words[0].size for l in f.lines if "the script:" in l.text), 0)
    was = size(p.now)                           # (an ask in the chat stays as large as the Inbox's)
    does("cmd+plus", lambda f: size(f) > was, "larger text", None)
    does("cmd+0", lambda f: abs(size(f) - was) < 0.1, "its own size again", None)
    does("cmd+-", lambda f: 0 < size(f) < was, "smaller text", "cmd+0")
    does("ctrl+m", lambda f: f.find("Meta", kind="text", inside=Rect(f.size[0] * 0.5, 0, 2000, 2000)), "Meta", "ctrl+m")
    if missing:
        raise (NotBuilt if len(missing) > 4 else Wrong)("nothing by " + ", ".join(missing))


# (not on the web: there ⌘W is the browser's)
@check("D-28", ways=(DARK,))
def closing(p):
    "Cmd+W closes the tab, then the window"
    p.go_to("Fix the slow clock")
    p.press(p.any("Inbox"))
    p.rest(0.5)
    p.key("cmd+w")
    p.until(lambda f: p.now.find("Fix the slow clock") and p.box, "the chat again", 2)
    p.key("cmd+w")
    p.rest(0.6)
    p.verb("windows 0")                         # (the app gives up if that doesn't come true)
    p.rest(4.6)
    expect(not p.over(), "the window stayed, or the app went with it")


@check("D-29", ways=BOTH)
def starting_again(p):
    "Quit and started again it's the same chat, at the same place, with the same list and size"
    p.go_to("Fix the slow clock")
    p.scroll(p.pane, -700)
    p.rest(0.4)
    p.resize(1000, 700)
    p.settle(0.3, 5)
    p.rest(1)
    before, side = p.now.words(p.pane), p.edge
    p.quit()
    p.start()
    p.until(lambda f: tuple(f.size) == (1000, 700), "its size", 3)
    p.until(lambda f: f.lines and f.find("Juniper"), "the list", 8)
    p.settle(0.3, 6)
    expect(abs(p.edge - side) < 1, f"the left bar is {p.edge:.0f}, it was {side:.0f}")
    now = p.now.words(p.pane)
    same = sum(w in now for w in before.split()[:60])
    expect(now[:120] == before[:120] or before[20:100] in now, f"it's elsewhere: {now[:80]!r}, it was {before[:80]!r}")


@check("D-30", web=True)
def button_heights(p):
    "Buttons in a row are one height"
    p.go_to("Fix the slow clock")
    f, bad = p.now, []
    for name, y0, y1 in (("the header", 0, 48), ("the message box", p.box.rect.y - 6, p.box.rect.bottom + 6)):
        row = [c for c in f.controls if c.role == "button" and c.rect.x > p.edge and y0 <= c.rect.cy <= y1]
        for a, b in zip(row, row[1:]):
            if abs(a.rect.cy - b.rect.cy) < 6 and abs(a.rect.h - b.rect.h) > 0.6:
                bad.append(f"in {name} {a.name or a.role!r} is {a.rect.h:g} high, {b.name or b.role!r} {b.rect.h:g}")
        if name == "the header" and len(row) < 3:
            raise NotBuilt("the header's buttons")
        bad += [f"in {name} {c.name!r} is only {c.rect.h:g} high" for c in row if c.rect.h < 24]
    expect(not bad, "; ".join(bad))


@check("D-31", web=True)
def one_motion(p):
    "The left bar slides away and back in one motion, and nothing is blank on the way"
    p.go_to("Fix the slow clock")
    for way in ("away", "back"):
        w = p.watch()
        p.key("f9")
        p.rest(0.7)
        w.stop()
        right = Rect(260, 60, p.now.size[0] - 280, p.now.size[1] - 160)
        w.never_blank(inside=right)
        edges = [min((l.seen.x for l in f.lines if len(l.text) > 24 and l.seen.cy > 60 and l.seen.right > 400), default=0) for f in w.frames if not f.same]
        steps = [b - a for a, b in zip(edges, edges[1:]) if abs(b - a) > 1]
        if not steps:
            raise NotBuilt("the left bar by F9")
        expect(all(s < 0 for s in steps) or all(s > 0 for s in steps), f"it went back and forth: {[round(e) for e in edges]}")
        expect(len(steps) > 3, f"it jumped {way}, in {len(steps)} steps")


@check("D-31", web=True)
def nothing_flashes(p):
    "Opening the Inbox, Settings and a chat never shows an empty frame"
    p.go_to("Fix the slow clock")
    whole = Rect(p.edge + 4, 0, p.now.size[0], p.now.size[1])
    for open_, shut in ((lambda: p.press(p.any("Inbox")), None), (lambda: p.go("Fix the slow clock"), None), (lambda: p.key("cmd+,"), "esc")):
        w = p.watch()
        open_()
        p.rest(0.8)
        w.stop().never_blank(inside=whole)
        if shut:
            p.key(shut)
            p.rest(0.3)


@check("D-46", ways=(DARK,), web=True)
def page_beside(p):
    "A web page beside a chat is in sight, whole, under a menu, a dialog and Send Feedback"
    from checks.browser import drawn, open_page, panel_of
    panel = panel_of(p)
    open_page(p, panel, "harbour.example/tides")
    was = drawn(p, panel)
    for open_ in ("cmd+.", "cmd+,"):
        p.key(open_)
        p.rest(0.6)
        r, _, b = p.pixels()(was.x + 195, was.y + 384)
        expect(b > 45 and r < b / 2, f"the page went as {open_} opened: its blue button is {r}, {_}, {b} there")     # (dimmed under a dialog, which leaves its right end in sight)
        p.key("esc")
        p.rest(0.4)


@check("D-48", "7-81", web=True, ways=(DARK,))
def no_update(p):
    "Update isn't offered while what's running is the newest"
    p.rest(1.5)
    f = p.now
    expect(not f.find("=Update", inside=Rect(0, f.size[1] - 120, 300, 120)), "it's offered")


@check("D-31", "D-28", web=True)
def feedback(p):
    "Send Feedback opens over whatever is open, focused, keeps its words, and is left by Escape"
    p.go_to("Fix the slow clock")
    p.key("cmd+.")
    p.need("Save")
    words = p.fresh("the lamp is crooked")
    p.type(words)
    p.rest(0.3)
    expect(p.now.has(words), "the note isn't focused as it opens")
    p.key("cmd+0")
    p.rest(0.1)
    expect(p.now.has(words), "a key took the words away")


@check("P498-1", "P466-1", ways=(DARK,), web=True)
def subscription_seen(p):
    "Where a host has a subscription added, the chat's is said in the header by itself, with nothing opened first"
    p.go_to("Repaint the hands")
    p.see("CLI def", 6, inside=Rect(p.side.right, 0, 900, 44))


@check("D-27", ways=(DARK,), web=True)
def tabs_level(p):
    "The side panel's tabs have their names on one line, whatever their length and the panel's width"
    p.go_to("Repaint the hands")
    p.key("ctrl+opt+b")
    p.see("Git", 3, kind="text")
    for w in (1100, 1180, 1260, 1400):
        p.resize(w, 760)
        p.rest(0.4)
        g = p.now.find("Git", kind="text", last=True).rect
        row = [t for t in p.now.texts if t.rect.x > p.box.rect.right and abs(t.rect.cy - g.cy) < 24 and t.text.strip()[:1].isalpha()]
        off = [l.text for l in row if abs(l.rect.cy - g.cy) > 1.5]
        expect(len(row) >= 6 and not off, f"{w} wide: {len(row)} names, not level: {off}")


@check("P352-1", ways=(Way(False, (390, 780)),), web=True)
def notes_at_the_end(p):
    "In a narrow window's menu, what's picked now stands at the right of its row, all of them level"
    p.press("Search sessions", role="field")
    p.type("Repaint")
    p.press(p.see("Repaint the hands", 3))
    p.press("Main menu", kind="control")
    p.see("Permission mode", 2)
    ends = [next(l.rect.right for l in p.now.lines if l.text.strip() == t) for t in ("CLI default", "High effort", "Manual")]
    expect(max(ends) - min(ends) < 2, f"they end at {[round(x) for x in ends]}")


@check("6-137", "6-138", ways=(DARK,), s=30)
def hidden(p):
    "A window covered or minimised draws nothing, whatever goes on; in sight again it shows what's come since at once, and no notice whose time was up meanwhile"
    p.until(lambda f: f.has("5-hour limit"), "the notice it starts with", 15)
    p.go_to("Working away")
    p.verb('call seen {"on":false}')
    p.rest(2.6)                                     # (what was moving lands in one frame, and what was to end in a while, a scroll bar's two seconds, does)
    p.drawn_so_far()                                # (the last of it may be drawn as it's asked, and told a moment after)
    p.rest(0.3)
    n = p.drawn_so_far()
    # (its picture is the last one drawn, so the notice stays in that however long its time's been up)
    p.rest(6)
    now = p.drawn_so_far()
    expect(now <= n + 2, f"{now - n} frames drawn in 6 s with nobody to see them")          # (one for being asked)
    count = lambda f: next((l.text for l in f.lines if l.text.isdigit() and l.rect.x < p.edge and abs(l.rect.cy - f.find("=Inbox").rect.cy) < 6), "0")
    was = count(p.now)
    raise_(p, title=p.fresh("while nobody looked"))
    p.rest(2)
    n = p.drawn_so_far()
    expect(n <= now + 1, f"news was drawn for nobody, {n - now} frames")
    p.verb('call seen {"on":true}')
    p.until(lambda f: count(f) != was and not f.has("5-hour limit"), "what came meanwhile, and the notice gone", 3)
    n = p.drawn_so_far()
    end = time.time() + 10
    while p.drawn_so_far() <= n + 3:
        expect(time.time() < end, "nothing moves in it any more")
        p.rest(0.5)


@check("D-28", ways=(DARK,))
def feedback_stays_shut(p):
    "Send Feedback closed before its picture has come stays closed"
    p.go_to("Fix the slow clock")
    for _ in range(3):
        p.key("cmd+.")
        p.need("=Save", 5)
        p.key("esc")
        p.until(lambda f: not f.find("=Save"), "it closed", 2)
        p.rest(1.5)
        expect(not p.now.find("=Save"), "it opened again by itself")


@check("D-23", "D-26", s=60)
def closing_lets_through(p):
    "A press right after Escape goes to what's under a picture, menu, dialog or palette that's still closing: it's never lost"
    from checks.reading import through
    p.go_to("Three hundred pictures")
    pane = p.pane
    whole = lambda f: [q for x in f.raw["pic"] for q in [(Rect(*x[:4]), Rect(*x[4:8]))] if pane.holds(q[1].cx, q[1].cy) and q[0].h > 60 and abs(q[0].h - q[1].h) < 1]
    for f in through(p, 10):
        if whole(f):
            break
    p.settle(0.3, 5)
    inbox, menu = p.any("Inbox").rect, p.any("=Menu", "open-menu").rect
    lost, tried = [], 0
    for what, show in (("a picture", lambda: p.press((whole(p.now)[-1][0].cx, whole(p.now)[-1][0].cy))), ("the main menu", lambda: p.press((menu.cx, menu.cy))),
                       ("the palette", lambda: p.key("cmd+k")), ("Send Feedback", lambda: p.key("cmd+."))):
        for after in (0, 0.1):
            was = len(p.now.controls)
            show()
            try:
                p.until(lambda f: abs(len(f.controls) - was) > 2, what, 2)
            except Wrong:
                continue                        # (its own check says it isn't there)
            tried += 1
            p.rest(0.5)
            p.key("esc")
            p.rest(after)
            p.press((inbox.x + 30, inbox.cy))
            try:
                p.see("Search the Inbox", 2, role="field")
                p.go_to("Three hundred pictures")
                p.settle(0.3, 5)
            except Wrong:
                lost.append(f"{what}, {p.last('down')['ms'] - p.last('key')['ms']} ms after")
                p.key("esc")
                p.rest(0.6)
    if not tried:
        raise NotBuilt("anything that opens over the window")
    expect(not lost, "the press on Inbox was lost while it closed: " + "; ".join(lost))


def limits_with(p, more):
    """☰ open on a subscription that has these limits too: where each one's name is."""
    import json, pathlib
    here, day = p.rig.env("workshop"), time.time() + 86400
    at = pathlib.Path(here.get("CLAUDE_CONFIG_DIR") or here["HOME"] + "/.claude") / "more_limits.json"
    at.write_text(json.dumps({k: {"utilization": n, "resetsAt": day} for k, n in more.items()}))
    p.go_to("Repaint the hands")
    p.press("Main menu", kind="control")
    names = ["Week", "5h", *(k.capitalize() for k in more)]
    p.until(lambda f: all(f.find("=" + n) for n in names), f"its limits: {names}", 8)
    p.settle(0.3)
    return [p.now.find("=" + n).rect for n in names]


@check("7-86", "6-169", own=True, web=False)
def four_limits(p):
    "In ☰ a subscription's four limits are two by two, each with its bar, its share and its time"
    a, b, c, d = limits_with(p, {"extra": 12, "daily": 90})
    expect(a.y == b.y < c.y == d.y and a.x == c.x < b.x == d.x, f"four aren't two by two: {a}, {b}, {c}, {d}")
    for part in ("64%", "38%", "12%", "90%"):
        p.need(part)
    p.shot("four-limits.png")


@check("7-86", own=True, web=False)
def three_limits(p):
    "In ☰ a subscription's three limits are one under another"
    a, b, c = limits_with(p, {"monthly": 12})
    expect(a.x == b.x == c.x and a.y < b.y < c.y, f"three aren't one under another: {a}, {b}, {c}")


@check("P711-1", ways=(DARK,), web=True)
def week_first(p):
    "In ☰ a subscription's week is over its five hours, as Subscriptions has them"
    p.go_to("Repaint the hands")
    p.press("Main menu", kind="control")
    p.until(lambda f: f.find("=Week") and f.find("=5h"), "its limits", 6)
    expect(p.now.find("=Week").rect.y < p.now.find("=5h").rect.y, "the five hours are over the week")


@check("D-25", web=True, s=60)
def bar_under_menus(p):
    "A menu opened over a list just scrolled covers its scrollbar"
    side = p.side
    bar = lambda f: [(i, Rect(*q[:4])) for i, q in enumerate(f.raw["fill"]) if q[2] in (6, 8) and q[3] >= 38 and side.right - 20 < q[0] < side.right]
    w = p.watch()
    p.scroll((side.cx, side.bottom - 60), 100)
    p.until(bar, "the list's scrollbar", 3)
    p.right((side.cx, side.y + 20))
    p.see("Move to Trash", 4)
    p.rest(0.6)
    w.stop()
    both = 0
    for f in w.frames:
        if not f.find("Move to Trash"):
            continue
        for i, thumb in bar(f):
            # (the menu's ground: narrower than the page, and starting where the pointer was)
            grounds = [j for j, q in enumerate(f.raw["fill"]) if 100 < q[2] < 400 and q[3] > 150 and abs(q[0] - side.cx) < 12 and q[8][6:] == "ff" and Rect(*q[:4]).meets(thumb)]
            both += bool(grounds)
            expect(not grounds or i < min(grounds), f"the scrollbar at {thumb} is drawn on the menu")
    expect(both, "the menu never lay over the scrollbar")
    p.key("esc")
    p.gone("Move to Trash", 3)
