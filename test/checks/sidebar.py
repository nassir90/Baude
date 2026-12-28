"""D-32 to D-35: the list of chats."""
from checks import *
import base64, contextlib, os, re


def faces(p):
    """The round pictures at the head of the Bots' rows: name -> a square."""
    out = {}
    for name in ("Juniper", "Willow", "Sorrel", "Bracken"):
        l = p.now.find("=" + name, kind="text", inside=p.side)
        if l and l.seen.h > 8:
            out[name] = l.rect
    return out


@check("D-32", "6-141", "7-52", web=True)
def nesting(p):
    "The lines to a Bot's children meet each child's centre"
    row = p.row("Juniper")
    if not p.now.find("Fern", inside=p.side):
        p.press(p.any("Subchats", "go-next", "pan-end", inside=Rect(p.side.x, row.rect.y, p.side.w, row.rect.h)))
    p.until(lambda f: f.find("Fern", inside=p.side), "Juniper's children")
    top = p.now.find("=Juniper", inside=p.side).rect.y - p.side.y
    if top > 60:                                # (Bots other checks made are over it)
        p.scroll(p.side, top - 8)
    p.settle(0.3, 4)
    p.move((p.edge + 200, 20))
    p.rest(0.2)
    f, get = p.now, p.pixels()
    top = f.find("=Juniper", inside=p.side).rect
    names = ["Fern", "Water the seedlings", "Ask about the frost", "A child with a title"]
    kids = [k for k in (f.find("=" + n, kind="text", inside=p.side) or f.find(n, kind="text", inside=p.side) for n in names) if k and k.seen.h >= k.rect.h - 1]
    expect(len(kids) == len(names), f"only {len(kids)} of Juniper's children in sight")
    ground = get(p.side.x + 2, top.cy)
    drawn = lambda x, y: sum(abs(a - b) for a, b in zip(get(x, y), ground)) > 24
    # one line, down from under the Bot's picture, past every child but the last, and there a corner across at its centre
    last = kids[-1].rect
    first = kids[0].rect
    lines = [x / 2 for x in range(int(p.side.x * 2 + 20), int(first.x * 2)) if all(drawn(x / 2, y / 2) for y in range(int(first.y * 2), int(last.cy * 2) - 3))]
    expect(0 < len(lines) <= 3, f"no one line down past Juniper's children (at {lines})")
    x = lines[0]
    foot = next(y / 2 for y in range(int(last.cy * 2), int(last.bottom * 2) + 20) if not drawn(x, y / 2))
    expect(abs(foot - 0.5 - last.cy) <= 1.5, f"the line ends {foot - 0.5 - last.cy:+.1f} pt off the last child's centre")
    across = [y / 2 for y in range(int(last.y * 2), int(last.bottom * 2)) if all(drawn(x + 1 + k, y / 2) for k in range(6))]
    expect(across and abs((min(across) + max(across)) / 2 + 0.25 - last.cy) <= 1.5, f"the corner's at {across}, the last child's centre at {last.cy}")


@check("D-32", web=True)
def child_appears(p):
    "A new session under a chat is under it at once"
    title = p.spare()
    p.right(p.row(title))
    p.press(p.see("New session", 1.5, kind="text", last=True))    # (the menu's, not the bar's own)
    p.rest(0.4)
    words = p.fresh("child of it")
    p.type(words)
    p.key("cmd+enter")
    p.until(lambda f: f.find(words, inside=p.side), "it in the list", 6)
    a, b = p.now.find(title, kind="text", inside=p.side), p.now.find(words, kind="text", inside=p.side)
    expect(a and b and 0 < b.rect.y - a.rect.y < 45 and b.rect.x > a.rect.x + 6, f"it's at {b and b.rect}, its parent at {a and a.rect}")


@check("D-32", own=True, s=90)
def child_changes_model(p):
    "A new session under a chat or a Bot is given another maker's model and back before anything's said, at once as it opens too, and runs on it"
    head = Rect(p.edge, 0, 2000, 44)

    def pick(name):
        l = p.until(lambda f: next((l for l in f.lines if re.match(r"Opus|Sonnet|Haiku|Fable|GPT|Codex|Default", l.text) and l.rect.y < 44 and l.rect.x > p.edge), None), "a model in the header", 5)
        p.press((l.rect.x + 8, l.rect.cy))
        p.see("Search models", 3)
        p.type(name)
        p.rest(0.4)
        p.key("enter")
        p.until(lambda f: not f.find("Search models"), "the list shut", 3)

    for title, slow in ((p.spare(), False), ("Juniper", False), (p.spare(), True)):
        if slow:
            p.rig.link("near", "slow", "2000000")
        p.right(p.row(title))
        p.press(p.see("New session", 1.5, kind="text", last=True))
        if not slow:
            p.rest(1.5)
        for name in ("GPT 5.4", "Opus 5.6", "GPT 5.4"):
            pick(name)
            try:
                p.until(lambda f: any(l.text.startswith(name) and l.rect.y < 44 for l in f.lines), name, 5)
                p.rest(1.5)
                expect(any(l.text.startswith(name) and l.rect.y < 44 for l in p.now.lines), "it went back")
            except Exception as e:
                p.shot(f"child-model-{p.name}.png")
                raise Wrong(f"under {title}{', over a slow line' if slow else ''}: {name} was picked and the header has {[l.text for l in p.now.lines if l.rect.y < 44 and l.rect.x > p.edge]}: {e}")


@check("D-33", web=True)
def round_pictures(p):
    "Every round picture has the gradient and the inner shadow, in the list, at the head of a chat and for sub-Bots"
    row = p.row("Juniper")
    if not p.now.find("Fern", inside=p.side):
        p.press(p.any("Subchats", "go-next", inside=Rect(p.side.x, row.rect.y, p.side.w, row.rect.h)))
        p.until(lambda f: f.find("Fern", inside=p.side), "Juniper's children")
        p.settle(0.3, 4)
    f, get, flat = p.now, p.pixels(), []
    for name in ("Juniper", "Fern", "Willow", "Sorrel"):
        l = f.find("=" + name, kind="text", inside=p.side)
        letter = f.find("=" + name[0], kind="text", inside=Rect(p.side.x, l.rect.y - 8, max(1, l.rect.x - p.side.x), l.rect.h + 16)) if l else None
        if not letter or l.seen.h < l.rect.h - 1:
            continue
        cx, cy = letter.rect.cx, l.rect.cy
        ground = get(p.side.right - 3, cy)
        far = lambda c: sum(abs(a - b) for a, b in zip(c, ground))
        r = next((k / 2 for k in range(60, 8, -1) if far(get(cx, cy - k / 2)) > 40 and far(get(cx, cy + k / 2 - 1)) > 40), 0)
        expect(r > 5, f"no picture beside {name}")
        above, below = get(cx + r * 0.62, cy - r * 0.45), get(cx + r * 0.62, cy + r * 0.45)
        rim, inside = get(cx, cy + r - 1), get(cx, cy + r - 5)
        if sum(abs(a - b) for a, b in zip(above, below)) < 8:
            flat.append(f"{name}'s has no gradient ({above}, {below})")
        if sum(abs(a - b) for a, b in zip(rim, inside)) < 8:
            flat.append(f"{name}'s has no inner shadow ({rim}, {inside})")
    expect(not flat, "; ".join(flat))


@check("D-34", ways=(DARK, LIGHT_NARROW), own=True, web=True)
def archive_keeps_place(p):
    "Archiving a chat takes its row out and nothing else: the list isn't emptied and stays where it was"
    title = p.spare()
    p.row(title)
    p.settle(0.3, 4)
    p.right(p.row(title))                       # (looked for again: the list may have moved meanwhile)
    item = p.need("Archive")
    f, side = p.now, p.side
    row = f.find("=" + title, kind="text", inside=side)
    others = [tidy(l.text) for l in f.lines if side.holds(l.seen.cx, l.seen.cy) and l.rect.bottom < row.rect.y and len(l.text) > 5]
    place = f.scrolled(side)
    w = p.watch()
    p.press(item)
    p.until(lambda f: not f.find("=" + title, kind="text", inside=side), "its row gone", 4)
    p.rest(0.6)
    w.stop()
    least = max(4, len(others) // 2)
    w.never_blank(inside=side, least=least)
    for f in w.frames:
        expect(abs((f.scrolled(side) or 0) - (place or 0)) < 40, f"the list went from {place} to {f.scrolled(side)}")
    if others:
        w.still(others[-1], by=1, kind="text", inside=side)


@check("D-34", ways=(DARK,), own=True)
def archived_second(p):
    "A chat archived that's second in sight, the one over it cut by the list's edge: the one row over it stays, those under it come up"
    title = p.spare()
    p.row(title)
    p.settle(0.3, 4)
    side = p.side
    for _ in range(3):
        r = p.now.find("=" + title, kind="text", inside=side).rect
        if abs(r.y - side.y - 27) < 3:
            break
        p.fling((side.cx, side.cy), r.y - side.y - 27)      # (a wheel's notch goes further than asked)
        p.settle(0.3, 4)
    r = p.now.find("=" + title, kind="text", inside=side).rect
    p.right((r.cx, r.cy))
    item = p.see("Archive", 3)
    f = p.now
    row = f.find("=" + title, kind="text", inside=side).rect
    over = [tidy(l.text) for l in f.lines if side.holds(l.seen.cx, l.seen.cy) and l.rect.bottom < row.y]
    expect(len(over) == 1, f"over it are {over}, not one")
    w = p.watch()
    p.press(item)
    p.until(lambda f: not f.find("=" + title, kind="text", inside=side), "its row gone", 4)
    p.rest(0.6)
    w.stop().still(over[0], by=1, kind="text", inside=side)


@check("D-34", ways=(DARK,), own=True)
def promote_keeps_list(p):
    "Turning a chat into a Bot never empties the list"
    title = p.spare()
    p.right(p.row(title))
    p.press(p.need("Promote"))
    p.rest(0.5)
    w = p.watch()
    p.press(p.any("=Promote", "=Save", "=Done"))
    p.rest(2.5)
    w.stop().never_blank(inside=p.side, least=6)


@check("D-35", "5-13", "3-52", ways=(DARK,), web=True)
def session_on_host(p):
    "New session starts on the host that was picked beside it"
    b = p.any("=New session", "New session")
    picker = p.any("=local", "=Workshop", kind="text", inside=Rect(b.rect.x, b.rect.y - 4, p.side.w + 20, b.rect.h + 8))
    p.press(picker)
    p.press(p.need("Attic", last=True))
    p.rest(0.5)
    p.press(p.any("=New session", "New session"))
    p.rest(0.5)
    words = p.fresh("up in the attic")
    p.type(words)
    p.key("cmd+enter")
    p.show("The short answer is", 20)
    there = [c for c in p.rig.host("attic").chats().values() if words in json.dumps(c, ensure_ascii=False)]
    expect(there, "the Attic has no such chat")


@check(own=True, ways=(DARK,), s=90)
def host_gone(p):
    "A host picked for new chats stays picked while it's gone and across a restart; New session and the folder at the box's foot say it's gone and open nothing"
    def picker():
        b = p.any("=New session", "New session")
        return Rect(b.rect.x, b.rect.y - 4, p.side.w + 20, b.rect.h + 8)
    p.press(p.any("=local", "=Workshop", kind="text", inside=picker()))
    p.press(p.need("Attic", last=True))
    p.rest(0.5)
    p.press(p.any("=New session", "New session"))
    p.rest(0.6)
    foot = p.until(lambda f: next((t for t in f.texts if t.rect.y > p.box.rect.bottom - 4 and t.text.startswith(("~", "/"))), None), "the folder at its foot", 4).rect
    try:
        p.rig.link("far", "cut")
        # (said over the list all along, and again by what's pressed)
        gone = lambda f: f.all.count("Can't connect to Attic") >= 2
        p.rest(3)
        p.press(p.any("=New session", "New session"))
        said = p.until(gone, "that the Attic's gone", 6)
        p.shot("host-gone.png")
        line = next(l for l in p.now.lines if "Can't connect to Attic" in l.text and l.rect.right < p.edge)
        p.press((line.rect.cx, line.rect.cy), times=3)
        p.key("cmd+c")
        expect(p.copied().startswith("Can't connect to Attic"), f"three presses on the note over the list copied {p.copied()!r}")
        p.rest(5)
        p.press(foot)
        p.until(gone, "the folder saying so", 4)
        expect(not p.now.find("Cancel"), "a dialog opened for a host that isn't there")
        p.again()
        p.until(lambda f: f.find("Attic", inside=picker()), "the Attic still picked", 10)
    finally:
        p.rig.link("far", "ok")


def top_of(p):
    return Rect(0, 40, p.side.w, p.side.y - 40)


@check("6-140", web=True)
def top_rows(p):
    "New session with its host at the right, then Inbox with its count, Meta and Shared, then the search and the two filters: each kind on one line, the rows one height"
    p.row("Juniper")
    names = ["New session", "Inbox", "Meta", "Shared"]
    at = [p.see("=" + n, kind="text", inside=top_of(p)).rect for n in names]
    down = [r.cy for r in at]
    steps = [b - a for a, b in zip(down, down[1:])]
    expect(all(s > 0 for s in steps), f"not in that order: {down}")
    expect(max(steps[1:]) - min(steps[1:]) <= 0.51, f"the rows aren't one height: {steps}")
    expect(max(r.x for r in at) - min(r.x for r in at) <= 0.51, f"their words don't stand in one column: {[r.x for r in at]}")
    host = p.any("=local", "=Workshop", kind="text", inside=top_of(p))
    expect(abs(host.rect.cy - down[0]) <= 1.01 and host.rect.x > at[0].right, f"the host isn't at New session's right: {host.rect}")
    rest = [p.now.find("Search sessions", inside=top_of(p)), p.now.find("=All hosts", kind="text", inside=top_of(p)), p.now.find("=All groups", kind="text", inside=top_of(p))]
    expect(all(rest), "no search or no filters under them")
    expect(down[-1] < rest[0].rect.cy < rest[1].rect.cy and abs(rest[1].rect.cy - rest[2].rect.cy) <= 0.51, "the search and the filters aren't under them")


@check("4-41", web=True)
def meta_row(p):
    "Meta under the Inbox fills the main area, its row lit; pressed away, what was open is back"
    p.go_to("Fix the slow clock")
    row = p.see("=Meta", kind="text", inside=top_of(p)).rect
    lit = lambda f: f.fill(p.side.x + 24, row.cy) != f.fill(p.side.x + 24, p.now.find("=Shared", kind="text", inside=top_of(p)).rect.cy)
    p.press((row.cx, row.cy))
    p.move((p.edge + 200, 300))
    p.until(lit, "Meta's row lit", 3)
    p.see("Rotate", 3, inside=Rect(p.edge, 40, p.now.size[0] - p.edge, p.now.size[1] - 40))
    p.go("Fix the slow clock")
    p.move((p.edge + 200, 300))
    p.until(lambda f: not lit(f), "Meta's row not lit any more", 3)


@check("5-65", web=True)
def title_as_typed(p):
    "A new chat is called by its first message without the marks, the names in it as they were typed"
    n = p.fresh("n").replace(" ", "")
    p.press(p.see("=New session", inside=top_of(p)))
    p.until(lambda f: f.field and f.field.rect.x > p.side.w, "the box has the keys", 1.5)
    p.type(f"Fix **{n}** in `a/__init__.py`")
    whole = f"Fix {n} in a/__init__.py"
    there = lambda f: any(p.side.meets(l.seen) and tidy(l.text) == whole for l in f.lines)
    p.key("cmd+enter")
    p.show("The short answer is", 12)
    p.row(whole)                                # (its folder may be further down)
    expect(there(p.now), "it's called something else")


@check("7-54", "P245-1", web=True)
def written_row(p):
    "A new session being written is a row like the others, its name in their column, and is there in every frame as it's sent, by its first line from then on"
    p.press(p.see("=New session", inside=top_of(p)))
    p.until(lambda f: f.field and f.field.rect.x > p.side.w, "the box has the keys", 1.5)
    words = p.fresh("being written")
    p.type(words)
    listed = lambda f, name: [l for l in f.lines if p.side.holds(l.seen.x + 1, l.seen.cy) and tidy(l.text) == name]
    p.row("New session")
    p.move((p.edge + 200, 300))
    p.settle(0.3, 4)
    row = p.until(lambda f: listed(f, "New session"), "its row", 2)[-1]
    others = [l.rect for l in p.now.lines if p.side.meets(l.seen) and abs(l.rect.x - row.rect.x) <= 0.51 and l.rect.y != row.rect.y]
    expect(others, f"no other row's name starts where its does, at {row.rect.x}")
    expect(any(abs(o.h - row.rect.h) <= 0.51 for o in others), f"it's {row.rect.h} high, the others {[o.h for o in others][:4]}")
    p.press(p.box)
    w = p.watch()
    p.key("cmd+enter")
    p.show("The short answer is", 12)
    p.rest(1)
    w.stop()
    gone = [f for f in w.frames if not listed(f, words) and not listed(f, "New session")]
    expect(not gone, f"it's in no row in {len(gone)} of {len(w.frames)} frames as it's sent")
    expect(listed(p.now, words), "it isn't called by its first line")
    name = next(i for i, f in enumerate(w.frames) if listed(f, words))
    expect(all(listed(f, words) for f in w.frames[name:]), "its name went again")


@check("2-10", own=True, ways=(DARK, LIGHT_NARROW), web=True)
def in_picked_group(p):
    "With one group picked a new chat goes into it, is in the list at once, and still is after a restart"
    from checks import left
    p.row("Juniper")
    p.press("All groups", inside=top_of(p))
    p.press(left.in_menu(p, "Night shift"))
    p.see("Groups (1)", 1.5, inside=top_of(p))
    p.key("esc")
    p.press(p.see("=New session", inside=top_of(p)))
    p.until(lambda f: f.field and f.field.rect.x > p.side.w, "the box has the keys", 1.5)
    words = p.fresh("on the night shift")
    p.type(words)
    p.key("cmd+enter")
    there = lambda f: f.find("=" + words, kind="text", inside=p.side)
    p.until(there, "it in the list", 2)
    p.show("The short answer is", 12)
    mine = [c for c in p.rig.host("workshop").chats().values() if words in json.dumps(c, ensure_ascii=False)]
    expect(mine and mine[0].get("group") == "Night shift", f"its group is {mine and mine[0].get('group')}")
    p.again()
    p.until(there, "it in the list after a restart", 8)


@check("6-163", "1-21", web=True)
def sub_bot_row(p):
    "A sub-Bot has a small picture before its name, and its row is as high as a chat's; a row is its name alone"
    row = p.row("Juniper")
    if not p.now.find("Fern", inside=p.side):
        p.press(p.any("Subchats", "go-next", "pan-end", inside=Rect(p.side.x, row.rect.y, p.side.w, row.rect.h)))
    p.until(lambda f: f.find("Fern", inside=p.side), "Juniper's children")
    top = p.now.find("=Juniper", inside=p.side).rect.y - p.side.y
    if top > 60:
        p.scroll(p.side, top - 8)
    p.move((p.edge + 200, 300))
    p.until(lambda f: not f.has("5-hour limit"), "the notice it starts with gone", 15)      # (it lies over the lowest rows of a small window)
    p.settle(0.3, 4)
    f = p.now
    names = ["Fern", "Water the seedlings", "Ask about the frost", "A child with a title"]
    at = [f.find("=" + n, kind="text", inside=p.side) or f.find(n, kind="text", inside=p.side) for n in names]
    expect(all(at), "Juniper's children aren't all in sight")
    ys = [k.rect.cy for k in at]
    steps = [b - a for a, b in zip(sorted(ys), sorted(ys)[1:])]
    # (Fern's own are open under it, maybe)
    one = min(steps)
    expect(all(abs(s / one - round(s / one)) * one <= 0.51 for s in steps), f"the rows aren't one height: {steps}")
    fern = at[0].rect
    before = [l for l in f.lines if p.side.meets(l.seen) and abs(l.rect.cy - fern.cy) < 8 and l.rect.right <= fern.x]
    expect(any(tidy(l.text) == "F" for l in before), "no picture before its name")
    for k in at[1:]:
        beside = [tidy(l.text) for l in f.lines if p.side.meets(l.seen) and abs(l.rect.cy - k.rect.cy) < 6 and l.rect.x >= k.rect.right]
        expect(not beside, f"beside {k.text!r} stands {beside}")


def ink_of(p, name):
    """How strong a row's name is drawn."""
    l = p.see("=" + name, kind="text", inside=p.side)
    return sum(int(l.words[0].ink[i:i + 2], 16) for i in (0, 2, 4)) / 3


@check("7-7", "D-5", own=True, web=True)
def asleep_row(p):
    "A chat whose subscription is disabled is a grey row with a zzz, and is as before once it's enabled"
    title = p.mine()
    h = p.rig.host("workshop")
    me = p.now.page
    other = next(a["id"] for a in h.ask("accounts", what="list")["accounts"] if a["name"] == "Harbour")
    h.ask("accounts", what="use", session=me, id=other)
    p.move((p.edge + 200, 300))
    p.settle(0.3, 4)
    was, row = ink_of(p, title), p.row(title).rect
    beside = lambda f: {t.text for t in f.texts if p.side.holds(t.rect.x + 1, t.rect.cy) and abs(t.rect.cy - row.cy) < 8}
    plain = beside(p.now)
    h.ask("accounts", what="disable", on=True, id=other)
    p.until(lambda f: abs(ink_of(p, title) - was) > 20, "its name grey", 5)
    expect(beside(p.now) - plain, "no zzz at the end of its row")
    h.ask("accounts", what="disable", on=False, id=other)
    p.until(lambda f: abs(ink_of(p, title) - was) < 3 and beside(f) == plain, "it as before", 5)


@check("4-33", own=True, web=True)
def made_by_hand(p):
    "A session made by hand under a Bot isn't on the clock when it's done: not dimmed, and no Persist in its menu"
    p.right(p.row("Willow"))
    p.press(p.see("New session", 1.5, kind="text", last=True))
    words = p.fresh("by hand")
    p.type(words)
    p.key("cmd+enter")
    p.show("The short answer is", 12)
    p.done()
    p.move((p.edge + 200, 300))
    p.rest(1)
    c = next(c for h in ("workshop", "attic") for c in p.rig.host(h).chats().values() if words in json.dumps(c, ensure_ascii=False))
    expect(c.get("bot_of") and not c.get("bot_child_archive_at"), f"it's {c.get('bot_of')}'s, to be archived at {c.get('bot_child_archive_at')}")
    expect(abs(ink_of(p, words) - ink_of(p, "Sweep the attic stairs")) < 3, "it's dimmed")


@check("4-31", own=True)
def under_spent_bot(p):
    "A Bot's own subscription has run out: a new session under it takes the one picked in the header, and runs on that"
    h = p.rig.host("workshop")
    own, name = next((k, c["bot"]["name"]) for k, c in h.chats().items() if (c.get("bot") or {}).get("name") and p.now.find("=" + c["bot"]["name"], kind="text", inside=p.side))
    spent = next(a["id"] for a in h.ask("accounts", what="list")["accounts"] if a["name"] == "Harbour")
    h.ask("accounts", what="use", session=own, id=spent)
    p.rest(1.5)                             # (the app hears of it with the host's next word of its chats)
    p.right(p.row(name))
    p.press(p.see("New session", 1.5, kind="text", last=True))
    head = Rect(p.edge, 0, 2000, 44)
    p.press(p.until(lambda f: f.find("=Harbour", inside=head), "it starts on the Bot's own", 4))
    p.press(p.see("=CLI default", 3, kind="text"))
    p.until(lambda f: f.find("=CLI default", inside=head), "the one picked in the header", 4)
    p.settle(0.4)
    words = p.fresh("on another")
    p.press(p.box)
    p.type(words)
    p.key("cmd+enter")
    p.show("The short answer is", 12)
    p.done()
    c = next(c for c in h.chats().values() if words in json.dumps(c, ensure_ascii=False))
    expect(c.get("bot_of") and (c.get("account") or {}).get("name") != "Harbour", f"under {c.get('bot_of')}, on {c.get('account')}")
    p.lack("exhausted", 0.3)


@check("7-57", own=True, ways=(DARK,))
def told_archived(p):
    "A Bot that asks which chats there are is told which one is archived"
    gone = p.spare()
    it = p.rig.ids[p.key_of_chat]
    h = next(x for x in map(p.rig.host, ("workshop", "attic")) if it in x.chats())
    h.ask("archive", session=it)
    name, me = next((c["bot"]["name"], k) for k, c in p.rig.host("workshop").chats().items() if (c.get("bot") or {}).get("name") and p.now.find("=" + c["bot"]["name"], kind="text", inside=p.side))
    p.press(p.row(name))
    p.until(lambda f: f.page == me, "the Bot's chat", 5)
    p.settle(0.4, 6)
    p.press(p.box)
    p.type("TOOL mesh chats {}")
    p.key("cmd+enter")
    # (what the tool gave it, as its transcript has it)
    def told():
        for r in p.rig.said(me):
            t = json.dumps(r, ensure_ascii=False).replace("\\", "")
            if it in t:
                return t
    end = time.time() + 15
    while not (t := told()) and time.time() < end:
        p.rest(0.3)
    expect(t, "the chats weren't listed to it")
    one = re.search(r"\{[^{}]*" + it + r"[^{}]*\}", t).group(0)
    other = re.search(r"\{[^{}]*" + me + r"[^{}]*\}", t)
    expect(re.search(r'"archived": ?true', one), f"of the archived one it's told {one}")
    expect(not other or "archived" not in other.group(0), f"of its own {other and other.group(0)}")
    h.ask("unarchive", session=it)


@check(s=60, settings={"text_scale": 2.0})
def large_text_head(p):
    "At the largest text New session is whole, and the host beside it gives way"
    p.rest(1)
    name = p.see("=New session", 5, kind="text", inside=Rect(0, 46, p.edge, 200)).rect
    beside = [t for t in p.now.texts if t.rect.x < p.edge and abs(t.rect.cy - name.cy) < 12 and t.rect.x > name.x + 5]
    p.shot("large-text-head.png")
    expect(all(t.rect.x >= name.right for t in beside) and all(t.rect.right <= p.edge for t in beside), f"New session's {name}, beside it {[(t.text, t.rect) for t in beside]}")
    p.press(next((t.rect.cx, t.rect.cy) for t in beside))
    p.see("=Attic", 3, kind="text")


@check("4-42", "6-234", web=True)
def shared_row(p):
    "Shared under Meta opens the shared pages in the main area, its row lit"
    p.go_to("Fix the slow clock")
    row = p.see("=Shared", kind="text", inside=top_of(p)).rect
    p.press((row.cx, row.cy))
    p.move((p.edge + 200, 300))
    p.until(lambda f: f.fill(p.side.x + 24, row.cy) != f.fill(p.side.x + 24, f.find("=Meta", kind="text", inside=top_of(p)).rect.cy), "its row lit", 3)
    p.until(lambda f: not f.has("Shall I light it at four?"), "the chat out of the way", 3)
    p.see("Home", 5, inside=Rect(p.edge, 40, p.now.size[0] - p.edge, p.now.size[1] - 40))


@check("P902-1", ways=(Way(False, (390, 844)), Way(True, (390, 844))))
def shared_on_a_phone(p):
    "At a phone's width Shared opens the shared pages over the whole window, and the way back is the list"
    p.until(lambda f: f.find("=Shared", kind="text") or f.find("Back"), "the narrow window", 8)
    if not p.now.find("=Shared", kind="text"): p.press("Back")
    p.press(p.see("=Shared", 5, kind="text"))
    home = p.see("Home", 5).rect
    p.lack("Search sessions", 3)
    expect(home.x >= 0 and home.right <= 390, f"Home is at {home}")
    p.settle(0.3, 3)
    p.shot(f"shared-phone-{'light' if p.light else 'dark'}.png")
    p.press("Back")
    p.see("Search sessions", 5)


@check("4-32", "5-21", own=True, web=True)
def persist_kept(p):
    "A Bot's finished chat is dimmed, and Persist in its menu, not on its row, keeps it for good"
    p.go("Willow")
    words = p.fresh("errand")
    p.type('TOOL mesh start_session ' + json.dumps({"prompt": f"{words} please"}))
    p.key("cmd+enter")
    one = lambda: next((c for h in ("workshop", "attic") for c in p.rig.host(h).chats().values() if c.get("spawned_by") and words in json.dumps(c, ensure_ascii=False)), {})
    p.until(lambda f: one(), "the chat it starts", 10)
    p.move((p.edge + 200, 300))
    name = tidy(p.until(lambda f: f.find(words, kind="text", inside=p.side), "its row", 6).text)
    p.until(lambda f: one().get("bot_child_archive_at"), "it on the clock", 40)
    plain = ink_of(p, "Sweep the attic stairs")
    p.until(lambda f: abs(ink_of(p, name) - plain) > 15, "its row dimmed", 5)
    p.move(p.row(name))
    p.rest(0.4)
    expect(not p.now.find("Persist"), "its row has a Persist of its own")
    p.right(p.row(name))
    p.press(p.see("Persist", 1.5, kind="text", last=True))
    p.move((p.edge + 200, 300))
    p.until(lambda f: abs(ink_of(p, name) - plain) < 3, "its row as it was", 5)
    c = one()
    expect(not c.get("bot_child_archive_at") and not c.get("archived"), f"it's still to be archived at {c.get('bot_child_archive_at')}")
    p.right(p.row(name))
    p.see("Archive", 1.5, kind="text", last=True)
    expect(not p.now.find("=Persist"), "Persist is still in its menu")
    p.key("esc")


@check("6-156", "2-16", own=True, web=True)
def desktop_group(p):
    "Chats of a terminal and of Claude's own app aren't in the list till Desktop is picked; one that's written in is an ordinary chat"
    home = pathlib.Path(p.rig.env("workshop")["HOME"])
    folder = pathlib.Path(p.rig.env("workshop")["CLAUDE_CONFIG_DIR"]) / "projects" / re.sub(r"[^A-Za-z0-9]", "-", os.path.realpath(home))
    folder.mkdir(parents=True, exist_ok=True)
    a, b = p.fresh("asked in a terminal"), p.fresh("asked in the app")
    for id, entry, text in (("22222222-2222-4333-8444-000000000001", "cli", a), ("22222222-2222-4333-8444-000000000002", "claude-desktop", b)):
        lines = [{"type": "user", "uuid": id[:-1] + "8", "message": {"role": "user", "content": text}, "timestamp": "2026-12-01T10:00:00.000Z", "cwd": str(home), "entrypoint": entry, "sessionId": id},
                 {"type": "assistant", "uuid": id[:-1] + "9", "message": {"id": f"msg_{entry}", "role": "assistant", "content": [{"type": "text", "text": "It is."}]}, "timestamp": "2026-12-01T10:00:05.000Z"}]
        (folder / f"{id}.jsonl").write_text("".join(json.dumps(l) + "\n" for l in lines))
    host = p.rig.host("workshop")
    p.until(lambda f: sum(c["id"].startswith("22222222-") for c in host.chats().values()) == 2, "both known to the host", 90)
    p.rest(1)
    expect(not any(l.seen.x < p.edge and (a in l.text or b in l.text) for l in p.now.lines), "they're in the list with nothing picked")
    head = Rect(0, 0, p.edge, p.now.size[1])
    p.press("All groups", inside=head)
    first = p.see("Search groups", 1.5).rect
    p.press(p.see("=Desktop", 2, kind="text", inside=Rect(first.x - 40, first.bottom, 300, 60), last=True))
    p.key("esc")
    p.until(lambda f: f.find(a, inside=p.side) and f.find(b, inside=p.side), "both under Desktop", 4)
    p.press(p.see(a, kind="text", inside=p.side))
    p.show("It is.", 6)
    p.type("hi")
    p.key("cmd+enter")
    p.show("The short answer is", 12)
    p.done()
    p.press("Groups (1)", inside=head)
    p.press(p.see("=Desktop", 2, kind="text", inside=Rect(first.x - 40, first.bottom, 300, 60), last=True))
    p.key("esc")
    p.see("All groups", 2, inside=head)
    p.until(lambda f: any(c["id"].endswith("1") and c["id"].startswith("22222222-") and c.get("taken_up") != False for c in host.chats().values()), "it an ordinary chat", 4)
    p.until(lambda f: not f.find(b, inside=p.side), "the other out of the list again", 4)


@check("B-4", own=True, s=170)
def followed_elsewhere(p):
    "A chat going on in a terminal is followed as it's written there; written to from here it goes on with its pictures"
    env = p.rig.env("workshop")
    home = pathlib.Path(env["HOME"])
    folder = pathlib.Path(env["CLAUDE_CONFIG_DIR"]) / "projects" / re.sub(r"[^A-Za-z0-9]", "-", os.path.realpath(home))
    folder.mkdir(parents=True, exist_ok=True)
    asked, id = p.fresh("asked at the terminal"), "55555555-2222-4333-8444-000000000001"
    at = folder / f"{id}.jsonl"
    def says(n, who, content):
        with open(at, "a") as f:
            f.write(json.dumps({"type": who, "uuid": id[:-2] + f"{n:02}", "message": {**({"id": f"msg_{n}"} if who == "assistant" else {}), "role": who, "content": content}, "timestamp": f"2026-12-01T10:00:{n:02}.000Z", "cwd": str(home), "entrypoint": "cli", "sessionId": id}) + "\n")
    lamp = base64.b64encode(rigs.png(320, 200, (196, 92, 74))).decode()
    says(1, "user", [{"type": "text", "text": asked}, {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": lamp}}])
    says(2, "assistant", [{"type": "text", "text": "A red lamp."}])
    host = p.rig.host("workshop")
    p.until(lambda f: id in host.chats(), "it known to its host", 90)
    p.rest(1)
    p.press("All groups", inside=Rect(0, 0, p.edge, p.now.size[1]))
    box = p.see("Search groups", 1.5).rect
    p.press(p.see("=Desktop", 2, kind="text", inside=Rect(box.x - 40, box.bottom, 300, 60), last=True))
    p.key("esc")
    p.press(p.see(asked, 6, kind="text", inside=p.side))
    p.show("A red lamp.", 8)
    shown = lambda f: [r for r in (Rect(*q[:4]) for q in f.raw["pic"]) if p.pane.meets(r) and r.w > 60 and r.y > 50]
    p.until(shown, "its picture", 6)
    for n, words in ((3, "It hangs by the door."), (4, "Somebody lit it.")):
        says(n, "assistant", [{"type": "text", "text": words}])
        p.show(words, 12)
    p.press(p.box)
    p.type("hi")
    p.key("cmd+enter")
    p.show("The short answer is", 15)
    p.until(lambda f: shown(f) and f.has("Somebody lit it.", p.pane), "all of it still there, its picture too", 5)


@check("P442-1", own=True, s=170)
def desktop_of_another(p):
    "A chat of Claude's own app on another machine is under Desktop too, first among the groups, with no Rename or Delete; it opens there and is carried on"
    env = p.rig.env("attic")
    home = pathlib.Path(env["HOME"])
    folder = pathlib.Path(env["CLAUDE_CONFIG_DIR"]) / "projects" / re.sub(r"[^A-Za-z0-9]", "-", os.path.realpath(home))
    folder.mkdir(parents=True, exist_ok=True)
    asked, id = p.fresh("asked upstairs"), "44444444-2222-4333-8444-000000000001"
    lines = [{"type": "user", "uuid": id[:-1] + "8", "message": {"role": "user", "content": asked}, "timestamp": "2026-12-01T10:00:00.000Z", "cwd": str(home), "entrypoint": "claude-desktop", "sessionId": id},
             {"type": "assistant", "uuid": id[:-1] + "9", "message": {"id": "msg_1", "role": "assistant", "content": [{"type": "text", "text": "It is, up here."}]}, "timestamp": "2026-12-01T10:00:02.000Z", "cwd": str(home), "sessionId": id}]
    (folder / f"{id}.jsonl").write_text("".join(json.dumps(l) + "\n" for l in lines))
    host = p.rig.host("attic")
    p.until(lambda f: id in host.chats(), "it known to its host", 90)
    p.rest(1)
    p.press("All groups", inside=Rect(0, 0, p.edge, p.now.size[1]))
    box = p.see("Search groups", 1.5).rect
    at = p.see("=Desktop", 2, kind="text", inside=Rect(box.x - 40, box.bottom, 300, 60), last=True).rect
    p.right((at.cx, at.cy))
    p.rest(0.4)
    expect(not p.now.find("=Rename…") and not p.now.find("=Rename") and not p.now.find("=Delete"), "Desktop can be renamed or deleted")
    p.press((at.cx, at.cy))
    p.key("esc")
    p.press(p.see(asked, 6, kind="text", inside=p.side))
    p.show("It is, up here.", 8)
    p.type("hi")
    p.key("cmd+enter")
    p.show("The short answer is", 15)
    p.until(lambda f: host.chats()[id].get("taken_up") is not False, "it an ordinary chat there", 5)


@check(ways=(Way(False, (390, 780)), Way(True, (390, 780))), web=True)
def place_kept(p):
    "On a phone's width the list is where it was left when one comes back from a chat, though its rows have moved meanwhile"
    p.see("Juniper", 6)
    p.settle(0.5)
    p.scroll((195, 600), 1100)
    p.rest(0.6)
    p.settle(0.4)
    expect(p.now.scrolled(Rect(0, 280, 390, 400)), "it doesn't scroll")
    # (a chat by a name that's there once, in the middle of the page)
    names = [tidy(l.text) for l in p.now.lines]
    l = next(l for l in p.now.lines if 300 < l.rect.y < 600 and l.rect.x < 80 and len(tidy(l.text)) > 14 and names.count(tidy(l.text)) == 1)
    title, at = tidy(l.text), l.rect.y
    top = p.now.find("Baude", inside=Rect(0, 0, 390, 56))
    expect(top, "it isn't the list")
    for _ in range(3):
        p.press(p.see("=" + title, 2, kind="text"))
        p.see("Back", 4, inside=Rect(0, 0, 390, 56))
        p.rest(0.8)
        w = p.watch()
        p.press(p.any("=Back", "Back", inside=Rect(0, 0, 390, 56)))
        p.see("Baude", 4, inside=Rect(0, 0, 390, 56))
        p.rest(0.6)
        w.stop()
        ys = [next((round(l.rect.y, 1) for l in f.lines if tidy(l.text) == title and l.rect.x < 80 and l.rect.y > 56), None) for f in w.frames if f.has("New session")]
        expect(ys and all(y is not None and abs(y - at) < 2 for y in ys), f"{title!r} was at {at}, coming back at {list(dict.fromkeys(ys))}")


@check(web=True)
def renamed_by_key(p):
    "F2 asks for the open chat's name with it in a box, all of it picked; Enter keeps what's typed. A chat that's being written has none"
    title = p.mine()
    p.key("f2")
    p.until(lambda f: f.field and f.field.value == title, "its name in a box", 3)
    p.key("cmd+a")
    new = p.fresh("by key")
    p.type(new)
    p.key("enter")
    p.until(lambda f: f.find("=" + new, kind="text", inside=p.side), "its new name in the list", 4)
    p.press("=New session")
    p.rest(0.4)
    p.key("f2")
    p.rest(0.5)
    expect(not p.now.find("=Rename", kind="control"), "it asks for the name of a chat that's being written")


@check("4-43", own=True, ways=(Way(False, (390, 780)), Way(True, (390, 780))), web=True)
def archived_children(p):
    "On a phone's width a chat whose sub-chats were archived elsewhere shows without them, and the others stay"
    p.see("Juniper", 6)
    p.settle(0.4)
    if not p.now.find("Water the seedlings"):
        row = p.see("=Juniper", kind="text").rect
        p.press(p.any("Subchats", "go-next", "pan-end", inside=Rect(0, row.y, 390, row.h)))
    gone, stays = ("Water the seedlings", "Ask about the frost"), ("Fern", "A child with a title")
    p.until(lambda f: all(f.find(n) for n in gone + stays), "all of Juniper's chats", 4)
    for h in ("workshop", "attic"):
        host = p.rig.host(h)
        for id, c in host.chats().items():
            if c.get("title") in gone:
                host.ask("archive", session=id)
    p.until(lambda f: not any(f.find(n) for n in gone), "the archived ones gone", 5)
    expect(all(p.now.find(n) for n in stays), "the others went too")


@check("3-16", ways=(DARK,), web=True)
def bots_by_name(p):
    "A Bot goes by its name, with its picture, in the search of all chats, in the list a message names chats from and over its chat, never by its first message"
    p.go("Willow")
    p.see("=Willow", 5, inside=Rect(p.edge, 0, 900, 46))
    for how in ("search", "at"):
        if how == "search":
            p.key("cmd+k")
            p.rest(0.4)
            p.type("Willow")
        else:
            p.press(p.box)
            p.type("@Will")
        spot = lambda f: [l for l in f.texts if l.text.strip().startswith("Will") and l.rect.y > 60 and l.rect.x > 130 and not (f.field and f.field.rect.holds(l.rect.cx, l.rect.cy))]
        p.until(spot, f"Willow by the {how}", 4)
        p.settle(0.3)
        r = spot(p.now)[0].rect
        get = p.pixels()
        ground = get(r.right + 400, r.cy)
        drawn = sum(sum(abs(a - b) for a, b in zip(get(r.x - k / 2, r.cy), ground)) > 40 for k in range(6, 80))
        expect(drawn >= 16, f"no picture before it by the {how}")
        p.key("esc")
        p.rest(0.3)
    p.press(p.box)
    p.key("cmd+a")
    p.key("backspace")


def nav(p, name):
    """A row over the list, by its name."""
    return p.see("=" + name, 3, kind="text", inside=Rect(0, 0, p.side.right, 260))


@check("P403-1", own=True, ways=BOTH, s=90)
def open_folder_here(p):
    "Open folder is under New session and over the Inbox: a folder picked there, a blank page gets a new session in it, a chat that's had a message goes on in it"
    home = pathlib.Path(p.rig.env("workshop")["HOME"])
    kites = home / "projects/kites"
    kites.mkdir(parents=True, exist_ok=True)
    p.more["BAUDE_PICK"] = str(kites)
    p.again()
    ys = [nav(p, x).rect.y for x in ("New session", "Open folder", "Inbox")]
    expect(ys == sorted(ys) and len(set(ys)) == 3, f"they're at {ys}")
    under = lambda f: any("projects/kites" in l.text for l in f.lines if p.box and l.rect.y > p.box.rect.bottom)
    p.press(nav(p, "Open folder"))
    p.until(under, "a new session in that folder", 5)
    h = p.rig.host("workshop")
    with contextlib.closing(h):
        before = set(h.chats())
        title = p.spare()
        me = p.rig.ids[p.key_of_chat]
        p.go_to(title)
        p.say(p.fresh("first words"))
        p.show("The short answer is", 20)
        p.done()
        p.until(lambda f: h.chats()[me].get("state") != "working", "its turn over", 5)
        p.rest(1)                                   # (told to the app)
        expect(not h.chats()[me].get("cwd", "").endswith("/kites"), "it was there already")
        if not p.now.find("=Open folder"):          # (a phone's width: back to the list)
            p.press(p.any("=Back", "Back"))
        p.press(nav(p, "Open folder"))
        p.until(lambda f: h.chats()[me].get("cwd", "").endswith("/kites"), "the chat moved to that folder", 6)
        expect(set(h.chats()) <= before | {me}, "another chat was made")


@check("P530-1", "P403-1", "6-299", own=True, ways=BOTH, s=90)
def open_folder_there(p):
    "With another host picked beside New session, Open folder asks which of its folders, Tab taking the only match, and starts a new session in it; that host gone, it says so"
    home = pathlib.Path(p.rig.env("attic")["HOME"])
    (home / "sails/jib").mkdir(parents=True, exist_ok=True)
    p.press(p.need("=local", inside=Rect(0, 0, p.side.right, 200)))
    p.press(p.need("Attic", last=True))
    p.rest(0.5)
    p.press(nav(p, "Open folder"))
    p.show("Open a folder on Attic", 3)
    p.key("cmd+a")
    p.type("~/sai")
    p.until(lambda f: f.find("=sails") and not f.find("=.."), "only what it begins", 4)
    p.key("tab")
    p.need("=jib", 4)
    p.shot("open-folder.png")
    p.type("jib")
    p.key("enter")
    p.until(lambda f: not f.has("Open a folder on Attic") and p.box and any("sails/jib" in l.text for l in f.lines if l.rect.y > p.box.rect.bottom), "a new session there", 5)
    words = p.fresh("trim them")
    p.type(words)
    p.key("cmd+enter")
    h = p.rig.host("attic")
    with contextlib.closing(h):
        p.until(lambda f: any(c.get("cwd", "").endswith("/sails/jib") for c in h.chats().values()), "a chat there, in that folder", 12)
    p.rig.link("far", "cut")
    try:
        p.until(lambda f: any("offline" in (x.icon or "") or "no-connection" in (x.icon or "") for x in f.texts), "a cloud by its chats", 25)
        p.rest(0.5)
        p.press(nav(p, "Open folder"))
        p.until(lambda f: any("Attic" in l.text and l.rect.y > f.size[1] / 2 and l.rect.x > p.side.right - 60 for l in f.lines), "a notice that Attic is gone", 3)
        p.shot("open-folder-gone.png")
        expect(not p.now.has("Open a folder on Attic"), "it asks for a folder there all the same")
        p.quit(); p.start()
        p.need("=Attic", 10, inside=Rect(0, 0, p.side.right, 200))
    finally:
        p.rig.link("far", "ok")


@check("7-55", own=True, ways=(DARK,), s=80, web=True)
def promoted_beside_others(p):
    "A chat under a Bot made a Bot: every other chat under it stays listed, after scrolling away and back and after a restart too"
    from checks.left import scan
    others = ("Order bulbs for spring", "Compare the two catalogues", "Ask about the frost", "A child with a title")
    there = lambda p: [tidy(l.text) for l in p.now.lines if p.side.holds(l.seen.x + 1, l.seen.cy)]
    def all_there(when):
        p.row("Juniper")
        for o in others:
            p.until(lambda f: any(t.startswith(o[:20]) for t in there(p)) or (scan(p, o) and True), f"{o!r} {when}", 4)
    all_there("at first")
    p.right(p.row("Water the seedlings"))
    p.press(p.need("Promote"))
    p.until(lambda f: f.field, "the name's box", 2)
    name = p.fresh("Heather")
    p.key("cmd+a")
    p.type(name)
    p.key("enter")
    p.until(lambda f: any(t == name for t in there(p)), "it in the list by its name", 6)
    all_there("once it's a Bot")
    p.rest(2)                                       # (its picture has loaded)
    p.scroll(p.side, -3000)
    p.settle(0.3, 4)
    p.scroll(p.side, 3000)
    p.settle(0.3, 4)
    all_there("after scrolling away and back")
    p.again()
    p.see("Juniper", 10)
    all_there("after a restart")
    p.row(name)


@check("3-51", own=True, ways=(DARK,), s=100)
def model_not_there(p):
    "A model only one host has, picked for a new session, then the other host picked: the new session there has that host's own default, says no error, and starts"
    attic = pathlib.Path(p.rig.env("attic").get("CLAUDE_CONFIG_DIR") or p.rig.env("attic")["HOME"] + "/.claude")
    attic.mkdir(parents=True, exist_ok=True)
    (attic / "more_models.json").write_text(json.dumps([{"value": "claude-lantern-1", "resolvedModel": "claude-lantern-1", "displayName": "Lantern 1"}]))
    p.rig.stop("attic")
    p.rig.start("attic")
    p.rig.save()
    p.again()
    p.see("Willow", 15)

    def host(was, to):
        p.press(p.need("=" + was, inside=Rect(0, 0, p.side.right, 200)))
        p.press(p.need(to, last=True))
        p.rest(0.4)
        p.press(p.any("=New session", "New session"))
        p.rest(0.6)
    host("local", "Attic")
    p.on_model("Lantern 1")
    host("Attic", "local")
    head = Rect(p.edge, 0, 2000, 44)
    p.until(lambda f: f.find("Opus 5.6", inside=head) and not f.find("Lantern", inside=head), "this host's default in the header", 4)
    words = p.fresh("hello from here")
    p.say(words)
    p.show("The short answer is", 20)
    p.until(lambda f: p.host_has(words, chat=f.page), "its host to have it", 5)
    expect(not p.now.has("can't run"), "it says it can't run it")


@check("4-40", ways=(DARK, LIGHT), s=90)
def found_on_its_card(p):
    "Under a theme whose chats are on cards, the one chat of a Bot's that a search finds is on that Bot's card, and it's the same once the search is cleared"
    from .settings import PAPERS, on_paper, package, put_on
    package(p, "Sheets", {"cards": {"bot": "kraft", "group": "postcard", "big": "greeting", "leaf": ["evergreen"]}, "surfaces": {}})
    p.see("=New session", 10)
    put_on(p, "Default", "Sheets")
    on = lambda f: {tidy(w): at for w, _, at in on_paper(f, p.side, PAPERS)}
    p.until(lambda f: on(f).get("Water the seedlings"), "the chat on a card", 8)
    was = on(p.now)
    expect(len(set(was.values())) > 1, f"every card is alike: {was}")
    expect(was["Water the seedlings"] == was["Juniper"], f"it isn't on its Bot's card: {was}")
    p.press(p.need("Search sessions"))
    p.type("water the seed")
    p.until(lambda f: on(f) and "Sweep the attic stairs" not in on(f), "only what's found", 4)
    p.settle(0.4, 4)
    p.shot(f"found-on-its-card-{p.name}.png")
    expect(on(p.now).get("Water the seedlings") == was["Water the seedlings"], f"found, it's on {on(p.now)}, before on {was['Water the seedlings']}")
    p.key("esc")
    p.until(lambda f: on(f) == was, "the cards as they were", 4)


@check("3-7", "1-24", own=True, s=90)
def update_at_the_foot(p):
    "A newer version there: Update, just that word, at the list's foot, in a chat row's own colour and weight; nothing restarts by itself; pressed, it says this build, the new one and what's new, and Later leaves it"
    import base64, hashlib, http.server, shutil, tempfile, threading
    import mac
    from signing import signed
    if isinstance(p, Web):
        raise NotBuilt("a page has no version of its own")
    seed = b"made up for tests, never a key.."
    more = {"app": "baude-blood", "target": f"{'aarch64' if os.uname().machine == 'arm64' else 'x86_64'}-apple-darwin", "versionCode": 202612250900, "versionName": "1.2.0", "file": "new.zip", "size": 9,
            "sha256": hashlib.sha256(b"not taken").hexdigest(), "commit": "b" * 40, "publishedAt": "2026-12-25T09:00:00Z", "releaseUrl": "", "notes": "Clocks strike on the hour."}
    served = {}

    class Feed(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            body = served.get(self.path, b"")
            self.send_response(200 if body else 404)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *_): pass

    web = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Feed)
    threading.Thread(target=web.serve_forever, daemon=True).start()
    own = p.rig.root / "apps" / p.name
    p.quit()
    try:
        (own / "place").mkdir()
        app = mac.bundle(own / "place", "20260101.0900", "a" * 40, "old", program=p.app)
        # (what's offered is an app that would do: its size and sum are looked at as it's fetched)
        new = mac.bundle(own / "new", "20261225.0900", "b" * 40, "new", "1.2.0", program=p.app)
        subprocess.run(["/usr/bin/ditto", "-c", "-k", "--keepParent", new, own / "new.zip"], check=True)
        raw = (own / "new.zip").read_bytes()
        more |= {"size": len(raw), "sha256": hashlib.sha256(raw).hexdigest()}
        text = "\n".join(["baude app 1", *(str(more[k]) for k in ("app", "target", "versionCode", "versionName", "file", "size", "sha256", "commit", "publishedAt", "releaseUrl", "notes"))])
        served |= {"/new.zip": raw, "/apps.json": json.dumps({"apps": [{**more, "sig": base64.b64encode(signed(seed, text.encode())[1]).decode()}]}).encode()}
        settings = own / "app/settings.json"
        kept = json.loads(settings.read_text()) if settings.exists() else {}
        settings.write_text(json.dumps({**kept, "auto_update": False, "update_feed": {"url": f"http://127.0.0.1:{web.server_address[1]}/apps.json", "key": base64.b64encode(signed(seed, b"")[0]).decode()}}))
        p.app, p.more = app / "Contents/MacOS/Made Up", {**p.more, "BAUDE_APPS_DIR": str(own / "apps")}
        p.start()
        foot = lambda f: Rect(0, f.size[1] - 60, p.side.right, 60)
        b = p.until(lambda f: f.find("=Update", kind="text", inside=foot(f)), "Update at the list's foot", 25)
        p.rest(1)
        p.shot(f"update-foot-{p.name}.png")
        row = p.row("Fix the slow clock")
        look = lambda t: (t.words[0].ink, t.words[0].face, t.words[0].size)
        expect(look(b) == look(row), f"Update is {look(b)}, a chat's row {look(row)}")
        expect(not p.over(), "it restarted by itself")
        p.press(b)
        for words in ("Restart & Update", "Clocks strike on the hour.", "1.2.0", "aaaaaaa"):
            p.see(words, 4)
        p.settle(0.4, 4)
        p.shot(f"update-ask-{p.name}.png")
        p.press("=Later")
        p.gone("Restart & Update", 3)
        expect(p.now.find("=Update", kind="text", inside=foot(p.now)) and not p.over(), "Later didn't leave it there")
    finally:
        web.shutdown()


@check("P856-1", own=True, s=120)
def moved_across(p):
    "A chat of one host goes under a Bot of another: dragged there, cut and pasted, and by the Bot's own agent; it's listed under it, and can come out again"
    shop, attic = p.rig.host("workshop"), p.rig.host("attic")
    bot = next(k for k, c in shop.chats().items() if (c.get("bot") or {}).get("name") == "Sorrel")
    names = []
    for n in range(3):
        words = p.fresh(f"across {n}")
        kid = attic.ask("start", cwd=str(p.rig.root / "attic/home"), prompt=words, title=words)["session"]["id"]
        names.append((words, kid))
    under = lambda kid: (c := attic.chats()[kid]).get("spawned_by") == bot and (c.get("bot_of") or {}).get("name") == "Sorrel" and (c["bot_of"].get("host") or "") != ""
    # two of them, cut and pasted
    for title, kid in names[:2]:
        p.press(p.row(title), mods="cmd")
    p.right(p.row(names[1][0]))
    p.press(p.see("=Cut", 2, kind="text"))
    p.right(p.row("Sorrel"))
    p.press(p.see("Paste 2 Chats Here", 2, kind="text"))
    p.until(lambda f: all(under(kid) for _, kid in names[:2]), "pasted under Sorrel", 8)
    # one dragged
    title, kid = names[2]
    at = p.row(title)
    # (the groups come in at the list's foot as it's dragged: one above it)
    onto, row = next((k, r.rect) for k, c in shop.chats().items() if c.get("title") and (r := p.now.find("=" + c["title"], kind="text", inside=p.side)) and 300 < r.rect.cy < 420)
    p.drag(at, to=row)
    p.until(lambda f: attic.chats()[kid].get("spawned_by") in shop.chats(), f"dragged onto {onto}, a chat of the other host", 8)
    p.rest(1)
    p.row("Sorrel")
    p.shot("moved-across.png")
    p.lack("on Attic", 1, inside=p.side)
    for _, kid in names:
        attic.ask("nest", session=kid, under="")
    expect(not any(attic.chats()[kid].get("bot_of") for _, kid in names), "at the top again they're still the Bot's")
    # by an agent: it names the chat and the Bot, and no host
    title, kid = names[1]
    p.press(p.row("Sorrel"))
    p.until(lambda f: f.page == bot, "Sorrel's chat", 5)
    p.settle(0.4, 6)
    p.press(p.box)
    p.type('TOOL mesh call_op ' + json.dumps({"op": "nest", "args": {"session": kid, "under": bot}}))
    p.key("cmd+enter")
    p.until(lambda f: under(kid), "moved by the agent", 20)
    attic.ask("nest", session=kid, under="")
    expect(not attic.chats()[kid].get("bot_of"), "at the top again it's still the Bot's")


