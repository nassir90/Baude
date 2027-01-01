"""D-40 to D-42, D-50: a Bot's memory, and Record."""
from checks import *


def memory(p, bot="Juniper"):
    """A Bot's Memory in the side panel; where it is."""
    p.go_to(bot)
    wide = p.box.rect.right
    p.key("ctrl+opt+b")
    try:
        p.until(lambda f: p.box.rect.right < wide - 200, "the side panel", 2)
    except Wrong:
        raise NotBuilt("the side panel")
    p.settle(0.3, 3)
    x = p.box.rect.right + 14
    panel = Rect(x, 0, p.now.size[0] - x, p.now.size[1])
    p.press(p.need("Memory", inside=Rect(x, 0, 2000, 130)))
    p.until(lambda f: f.has("I look after the lamps", panel), "Juniper's Home page", 4)
    p.settle(0.3, 4)
    return panel


@check("D-40", "7-62", ways=(DARK, LIGHT), web=True)
def pressing_changes_nothing(p):
    "Pressing in a page changes nothing in how it looks but the pressed line's own signs"
    panel = memory(p)
    bare = lambda t: re.sub(r"^#+ |\*\*|`", "", tidy(t))
    look = lambda f: [(bare(l.text), round(l.rect.x, 1), round(l.rect.y, 1), l.words[0].size, l.words[0].face) for l in f.lines if l.seen.meets(panel)]
    before = look(p.now)
    for words in ("I look after the lamps", "Juniper", "Oil before dusk"):
        at = p.now.find(words, kind="text", inside=panel)
        expect(at, f"{words!r} isn't in the page")
        w = p.watch()
        p.press((at.rect.x + 24, at.rect.cy))
        p.rest(0.3)
        for f in w.stop().frames:
            if look(f) != before:
                a, b = set(before) - set(look(f)), set(look(f)) - set(before)
                raise Wrong(f"pressing {words!r} changed {sorted(a)[:2]} to {sorted(b)[:2]}")


@check("D-40", ways=(DARK,), web=True)
def links_in_tables(p):
    "Links in a page's table are links, and titles aren't cut"
    panel = memory(p)
    p.press(p.need("How the lamps work", kind="text", inside=panel))
    p.until(lambda f: f.has("the gate", panel), "the Lamps page", 3)
    at = p.now.find("the gate", kind="text", inside=panel)
    p.hover((at.rect.x + 8, at.rect.cy))
    p.cursor("hand", 0.5)
    expect(not any("](" in l.text for l in p.now.lines if l.seen.meets(panel)), "a link shows its Markdown")


@check("D-41", "D-50", ways=(DARK, LIGHT), web=True)
def changes_waiting(p):
    "A page with changes waiting looks as it does without, its changes in it, Accept and Reject in reach"
    panel = memory(p)
    p.press(p.need("How the lamps work", kind="text", inside=panel))
    p.until(lambda f: f.has("mended", panel), "the Lamps page with its change", 3)
    p.rest(0.4)
    a = p.any("=Accept", "Accept", "object-select", inside=panel)
    p.any("=Reject", "Reject", "window-close", inside=panel)
    expect(a.seen.h > 14 and a.seen.right <= p.now.size[0], "Accept is out of reach")
    expect(not p.now.has("| Lamp | Oil |", panel) and not p.now.has("**north**", panel), "the page is drawn as Markdown")


@check("D-50", ways=(DARK,), own=True, web=True)
def accept_keeps_words(p):
    "Accepting one change and rejecting another loses no other word"
    panel = memory(p)
    p.press(p.need("How the lamps work", kind="text", inside=panel))
    p.until(lambda f: f.has("mended", panel), "the Lamps page with its change", 3)
    p.press(p.any("=Accept", "Accept", "object-select", inside=panel))
    p.rest(0.6)
    p.press(p.any("=Reject", "Reject", "window-close", inside=panel))
    p.rest(1.5)
    text = next((p.rig.root / "data/baude/server/bots").glob("Juniper/docs/Lamps.md")).read_text()
    for words in ("| North | 2 l | the wall |", "The **north** lamp"):
        expect(words in text, f"{words!r} went from the page: {text[:200]!r}")


def home(p):
    """Juniper's Home as it's on the host's disk, and its file."""
    return next((p.rig.root / "data/baude/server/bots").glob("Juniper/docs/Home.md"))


def on_disk(p, what, name, s=8):
    end = time.time() + s * p.slow
    while time.time() < end:
        if what(home(p).read_text()):
            return
        time.sleep(0.1)
    raise Wrong(f"{name}: {home(p).read_text()!r}")


def write_at(p, panel, line, words):
    """Typed at the end of that line, by a person."""
    at = p.need(line, kind="text", inside=panel)
    p.press((at.rect.right - 2, at.rect.cy))
    p.key("cmd+right")
    p.type(words)


@check("D-40", "D-50", ways=(DARK,), own=True, s=90, web=True)
def written_together(p):
    "What's typed is saved; an agent writing the same page meanwhile loses neither's words; undo takes back one's own only"
    panel = memory(p)
    write_at(p, panel, "I look after the lamps", " And their oil.")
    on_disk(p, lambda t: "lamps. And their oil." in t, "what was typed isn't saved")
    f = home(p)
    write_at(p, panel, "And their oil", " One")
    f.write_text(f.read_text().replace("## Standing orders", "The bell is new.\n\n## Standing orders"))
    p.rig.host().ask("input", session=p.rig.ids["juniper"], msg={"type": "user", "message": {"role": "user", "content": "FAST 20"}})
    for w in (" two", " three", " four", " five"):
        p.type(w)
        time.sleep(0.35)
    p.until(lambda f: f.has("The bell is new", panel), "what the agent wrote", 12)
    expect(p.now.has("And their oil. One two three four five", panel), "words typed meanwhile went")
    on_disk(p, lambda t: "oil. One two three four five" in t and "The bell is new" in t, "one's words went on the disk")
    p.settle(0.3, 4)
    p.type(" six")                              # (what was typed before another's words came can't be undone, as in Rust)
    p.until(lambda f: f.has("four five six", panel), "one more word", 3)
    p.key("cmd+z")
    p.until(lambda f: not f.has("five six", panel), "undo to take back what was typed", 3)
    expect(p.now.has("four five", panel), "undo took back what was typed before the agent's words")
    expect(p.now.has("The bell is new", panel), "undo took back what the agent wrote")


@check("D-50", ways=(DARK,), own=True, s=90, web=True)
def held_accepts_all(p):
    "Accept pressed decides one change; held, all of the page's"
    panel = memory(p)
    p.press(p.need("How the lamps work", kind="text", inside=panel))
    p.until(lambda f: re.search(r"\d+ changes", f.words(panel)), "more than one change", 4)
    n = int(re.search(r"(\d+) changes", p.now.words(panel))[1])
    accept = lambda: p.any("=Accept", "Accept", inside=panel)
    p.press(accept())
    p.until(lambda f: f.has(f"{n - 1} change", panel), "one fewer", 3)
    p.hold(accept(), 1.2)
    p.until(lambda f: not f.find("=Accept", inside=panel), "none left", 3)


@check("D-50", ways=(DARK,), own=True, near=True, s=90)
def one_line_by_two(p):
    "A line changed here and by the Bot at once: what's written stays, the Bot's waits beside it to choose, and it's said once"
    panel = memory(p)
    # (typed while its host's there, and the save lost on its way: with the host away a page can't be written in)
    p.rig.link("near", "lose", "Mine at dusk")
    write_at(p, panel, "I look after the lamps", " Mine at dusk.")
    p.rest(1.5 * p.slow)
    p.rig.link("near", "cut")
    f = home(p)
    f.write_text(f.read_text().replace("I look after the lamps", "I look after the bells", 1))
    p.rig.link("near", "ok")
    p.show("The Bot changed the same lines", 20)
    p.until(lambda f: f.has("Mine at dusk", panel) and f.has("after the bells", panel), "both, one beside the other", 5)
    p.need("Accept", inside=panel)
    p.need("Reject", inside=panel)


@check("D-40", ways=(DARK, LIGHT), own=True, s=60, web=True)
def memory_unreadable(p):
    "Memory its host can't read says so with the reason, and is there on coming back once it can be"
    kept = home(p).parent / "People.md"
    kept.chmod(0)
    try:
        p.go_to("Juniper")
        p.key("ctrl+opt+b")
        p.settle(0.4, 4)
        p.press(p.need("Memory", inside=Rect(p.box.rect.right + 14, 0, 2000, 130)))
        side = Rect(p.box.rect.right + 14, 100, 2000, 2000)
        p.until(lambda f: "Couldn't load the memory" in tidy(f.words(side)) and "ermission denied" in f.words(side), "that it couldn't, and why", 8)
    finally:
        kept.chmod(0o644)
    p.go_to("Fix the slow clock")
    p.go_to("Juniper")
    p.until(lambda f: f.has("I look after the lamps") and "load the memory" not in tidy(f.words()), "its page", 8)


@check("D-40", ways=(DARK, LIGHT), own=True, s=60, web=True)
def dragged_in_a_table(p):
    "Dragged over, a table's letters are lit while it stays a table, and copied they're what was lit"
    given(p, "People.md", "# People\n\n| Who | Does |\n|---|---|\n| Robin | keeps the gate |\n| Wren | rows the boat |\n\nThat is all.\n")
    panel = memory(p)
    to_page(p, panel, "People", "That is all")
    at = p.need("keeps the gate", kind="text", inside=panel).rect
    before = p.pixels()
    p.drag((at.x + 1, at.cy), (at.right - 0.5, at.cy), drop=False)
    p.rest(0.3)
    expect(not p.now.has("| Robin", panel), "it's shown as it's written while it's dragged over")
    get = p.pixels()
    expect(get(at.x + 3, at.y + 1) != before(at.x + 3, at.y + 1), "nothing's lit")
    p.drop()
    p.rest(0.15)                                 # (a hand is slower than a frame)
    p.key("cmd+c")
    got = p.copied()
    expect(got == "keeps the gate", f"copied: {got!r}")


@check("P729-1", ways=BOTH, s=60, web=True)
def one_palette(p):
    "What an agent takes out and puts in on a Bot's page is on Baude's one red and green, the same in light and dark, and its page is tinted in the list"
    panel = memory(p)
    p.press(p.need("How the lamps work", kind="text", inside=panel))
    p.until(lambda f: re.search(r"\d+ changes", f.words(panel)), "more than one change", 4)
    p.press(p.need("All of the Bot's docs", inside=panel))
    p.until(lambda f: f.find("=People", kind="control", inside=panel), "the list", 3)
    p.settle(0.4, 4)
    get, seen = p.pixels(), collections.Counter()
    for y in range(int(panel.y) + 60, int(panel.bottom)):
        for x in range(int(panel.x) + 2, int(min(panel.right, p.now.size[0])) - 2):
            seen[get(x, y)] += 1
    grounds = [c for c, n in seen.most_common(3)]
    over = lambda g, c, a: tuple(m + (n - m) * a for m, n in zip(g, c))
    for what, c, a in (("red", (192, 28, 40), 0.16), ("green", (38, 162, 105), 0.22), ("the list's", (145, 65, 172), 0.28)):
        n = max(sum(n for q, n in seen.items() if max(abs(m - k) for m, k in zip(q, over(g, c, a))) <= 3) for g in grounds)
        expect(n > 150, f"{what}: {n} points of it; most are {seen.most_common(8)}")


@check("D-40", "D-50", ways=(DARK,), own=True, near=True, s=120)
def written_away(p):
    "What's typed as its host goes is kept over a restart, and saved once the host is back"
    panel = memory(p)
    p.rig.link("near", "lose", "while away")
    write_at(p, panel, "I look after the lamps", " Kept while away.")
    p.rest(1.5 * p.slow)
    p.rig.link("near", "cut")
    p.rest(1)
    expect(p.now.has("Kept while away", panel), "it went as the host did")
    p.quit()
    p.rig.link("near", "ok")
    p.start()
    on_disk(p, lambda t: "lamps. Kept while away." in t, "it wasn't saved once the host was back", 15)


@check("1-48", "6-230", "D-50", ways=BOTH, s=60, web=True)
def find_in_memory(p):
    "⌘F on a Bot's page counts what's there, steps through it and gives the page its keys back; another page is looked in anew"
    panel = memory(p)
    p.press(p.need("I look after the lamps", kind="text", inside=panel))
    p.key("cmd+f")
    bar = p.until(lambda f: (c := f.field) and c.name == "Find" and c, "find's box with the keys", 4).rect
    expect(panel.x <= bar.x and bar.right <= panel.right, f"the find bar ({bar}) isn't in the panel ({panel})")
    said = lambda f: next(((int(m[1]), int(m[2])) for w in f.texts if (m := re.match(r"(\d+) of (\d+)$", w.text.strip()))), None)
    p.type("lamp")
    p.until(said, "a count", 4)
    p.rest(0.5)                                 # (its first letters are counted too)
    at, of = said(p.now)
    expect(of > 1, f"only {of} found")
    p.rest(0.3)
    p.shot("find-memory.png")
    p.key("enter")
    p.until(lambda f: said(f) == (at % of + 1, of), "the next", 3)
    p.key("shift+enter")
    p.until(lambda f: said(f) == (at, of), "the one before", 3)
    p.press(p.need("How the lamps work", kind="text", inside=panel))
    p.until(lambda f: said(f) and said(f)[1] != of, "how many the other page has", 4)
    p.press("Close", inside=panel)
    p.until(lambda f: not f.find("Previous match"), "the bar gone", 3)
    p.key("cmd+f")
    p.until(lambda f: (c := f.field) and c.name == "Find", "find's box again", 3)
    p.key("esc")
    p.until(lambda f: not f.find("Previous match"), "the bar gone, by Escape", 3)
    # As on Record's pages: the one it was at is picked, for what's typed next to go there.
    p.key("cmd+f")
    p.until(lambda f: (c := f.field) and c.name == "Find", "find's box once more", 3)
    p.type("lamp")
    p.until(said, "a count", 4)
    p.key("esc")
    p.until(lambda f: not f.find("Previous match"), "the bar gone again", 3)
    p.key("cmd+c")
    p.until(lambda f: p.copied().lower() == "lamp", "the one it was at is picked", 3)


@check("D-40", ways=(DARK,), own=True, s=60)
def file_link_opens(p):
    "A link to a file on a Bot's page opens the file, as one in the chat does"
    kept = p.rig.root / "data/kept log.txt"
    kept.write_text("oil: 2 l\n")
    f = home(p)
    f.write_text(f.read_text().replace("## Standing orders", f"See [the oil log]({p.rig.root}/data/kept%20log.txt).\n\n## Standing orders"))
    panel = memory(p)
    p.press(p.need("the oil log", kind="text", inside=panel))
    p.until(lambda f: p.opened(), "the file asked for", 5)
    expect(len(p.opened()) == 1 and p.opened()[0].endswith("/data/kept%20log.txt"), f"a press opened {p.opened()}")


@check("6-227", ways=(DARK,), s=60, web=True)
def zoomed_with_the_chat(p):
    "Memory's text grows with ⌘+ as the chat's does, and is as it was with ⌘0"
    panel = memory(p)
    mine, theirs = "Standing orders", "Taken in, thank you"
    a, b = p.need(mine, kind="text", inside=panel).rect.w, p.need(theirs, kind="text", inside=p.pane).rect.w
    p.press(p.box)
    p.key("cmd+=", 3)
    p.until(lambda f: f.find(mine, kind="text", inside=panel).rect.w > a * 1.15, "it larger", 3)
    p.settle(0.3, 3)
    p.shot("memory-zoomed.png")
    x, y = p.need(mine, kind="text", inside=panel).rect.w / a, p.need(theirs, kind="text", inside=p.pane).rect.w / b
    expect(abs(x - y) < 0.05, f"it's {x:.2f} as large and the chat {y:.2f}")
    p.key("cmd+0")
    p.until(lambda f: abs(f.find(mine, kind="text", inside=panel).rect.w - a) < 1, "it as it was", 3)


@check("P769-1", ways=(DARK,))
def memory_in_record(p):
    "Open in Record on a Bot's Memory page asks Record for that Bot's docs, and starts nothing of the person's"
    panel = memory(p)
    p.press(p.need("Open in Record", inside=panel))
    wire = p.rig.root / "apps" / p.name / "wire"
    p.until(lambda f: re.search(r'! record \{"host":"[^"]+","notebook":"bot:[^"]+"\}', wire.read_text(errors="replace")), "Record asked to show Juniper's docs", 3)


@check("D-40", ways=(DARK, LIGHT), web=True)
def memory_names(p):
    "@ in a Bot's docs lists the chats, narrows as it's typed, and Enter puts the name in; Escape puts it away"
    panel = memory(p)
    at = p.need("Oil before dusk", kind="text", inside=panel)
    p.press((at.rect.x + 24, at.rect.cy))
    p.key("end")
    p.type(" @")
    p.until(lambda f: any(re.fullmatch(r"\d+ found", tidy(l.text)) for l in f.lines), "the list of names", 3)
    p.type("slow")
    row = lambda f: f.find("Fix the slow clock", kind="control", inside=panel)
    p.until(row, "the chat in the list", 3)
    p.key("esc")
    p.until(lambda f: not row(f), "the list to go", 2)
    p.type(" @slow")
    p.until(row, "the list again", 3)
    p.key("enter")                          # (the first of them)
    p.until(lambda f: not row(f) and any("@{" in l.text and "slow" in l.text.lower() for l in f.lines if l.seen.meets(panel)), "the chat's name in the page", 3)


@check("7-78", own=True, s=90)
def bookmarks_page(p):
    "A sentence picked out of a Bot's chat and bookmarked with a note is first on the Bot's Bookmarks page, with its note and the chat it's from, whose press opens that chat"
    title = "Order bulbs for spring"
    p.go_to(title)
    p.settle(0.4, 5)
    line = next(l for l in p.read(inside=p.pane) if len(l.text.split()) > 5 and "tool call" not in l.text and 14 < l.rect.x - p.pane.x < 30 and p.pane.y + 20 < l.rect.y < p.box.rect.y - 40 and l.words[0].size > 11)
    quote = " ".join(line.text.split()[1:4])
    p.drag((line.rect.x + 2, line.rect.cy), (min(line.rect.right, p.pane.right) - 4, line.rect.cy))
    p.rest(0.2)
    p.right((line.rect.x + 12, line.rect.cy))
    p.press(p.need("=Bookmark…"))
    p.see("A note (optional)", 3)
    who = re.search(r"Kept on (\w+)'s Bookmarks page", p.now.all)
    expect(who, f"whose page it's kept on isn't said: {p.now.all[-300:]}")
    p.type("mind the frost")
    p.press("=Save")
    kept = lambda: "".join(f.read_text() for f in (p.rig.root / "data/baude/server/bots").glob("*/docs/Bookmarks.md"))
    p.until(lambda f: "mind the frost" in kept(), "it on the Bot's page", 6)
    at = kept()
    expect(quote in at and title in at and at.count("mind the frost") == 1, f"the page has {at!r}, not {quote!r} from {title!r}")
    p.see(f"Bookmarked on {who[1]}'s Bookmarks page", 5)
    p.go_to(who[1])
    p.key("ctrl+opt+b")
    p.see("Memory", 4, inside=Rect(p.box.rect.right, 0, 2000, 130))
    p.settle(0.3, 4)  # The tabs move as the side panel opens.
    p.press(p.see("Memory", 4, inside=Rect(p.box.rect.right, 0, 2000, 130)))
    if not p.now.has("mind the frost"):
        if not p.now.find("=Bookmarks"):
            p.press(p.need("All of the Bot's docs"))
        p.press(p.see("=Bookmarks", 5))
        p.settle(0.3, 5)
        p.press(p.need("All of the Bot's docs"))    # (the list takes half of a narrow panel)
        p.settle(0.3, 5)
    p.show("mind the frost", 5)
    p.press(p.see(title, 5, kind="text", inside=Rect(p.box.rect.right + 14, 130, 2000, 2000)))
    # With Memory beside it the chat rewraps and the passage may be above the viewport.
    p.chat_shown(title, 6, "the chat it's from")


@check("6-234", own=True, s=60, web=True)
def shared_elsewhere(p):
    "Shared with the notebook on another host shows its pages and its Home, written in here and saved there"
    docs = p.rig.root / "attic/data/baude/server/shared/docs"
    docs.mkdir(parents=True, exist_ok=True)
    (docs / "Home.md").write_text("The tides are kept here.\n")
    (docs / "Tides.md").write_text("High at 10:00\n")
    # (a host has five seconds to say whether it has pages, and on a busy machine one takes longer: opened again)
    for _ in range(3):
        p.press(p.see("=Shared", 5, kind="text"))
        end = time.time() + 6
        while time.time() < end and not p.now.has("The tides are kept here."):
            p.rest(0.3)
        if p.now.has("The tides are kept here."):
            break
        p.go_to("Willow")
    p.see("The tides are kept here.", 3, kind="text")
    if not p.now.find("=Tides"):
        p.press(p.need("All of the Bot's docs"))
    p.see("=Tides", 5)
    p.settle(0.3, 5)
    at = p.see("The tides are kept here.", kind="text")
    p.press((at.rect.right - 2, at.rect.cy))
    p.key("cmd+right")
    p.type(" And the moon.")
    end = time.time() + 6 * p.slow
    while "here. And the moon." not in (docs / "Home.md").read_text():
        expect(time.time() < end, f"it isn't saved there: {(docs / 'Home.md').read_text()!r}")
        time.sleep(0.1)


def foot(p, tap, name, way=1):
    """One of the chat's pages, along the foot: drawn along with a finger till it's there."""
    was = None
    for _ in range(12):
        there = next((l.rect for l in p.now.lines if l.text == name and l.rect.y > 760 and 5 < l.rect.x and l.rect.right < 385), None)
        if there and there == was:
            return tap(there)
        if there:                                       # (still gliding: a press would only stop it)
            was = there
            p.rest(0.4)
            continue
        at = range(330, 60, -30) if way > 0 else range(60, 330, 30)
        p.call("finger", type="touchStart", x=at[0], y=815)
        for x in at[1:]:
            p.call("finger", type="touchMove", x=x, y=815)
            p.rest(0.02)
        p.rest(0.1)                                     # (put down there: thrown, it would glide on, and a press only stop it)
        p.call("finger", type="touchEnd")
        p.rest(0.5)
        p.settle(0.3, 5)
    p.see("=" + name, 1)


@check("P647-1", "P358-1", web="only", s=100)
def on_a_phone(p):
    "On a phone, Memory's breadcrumb is along the foot and its menus open upwards; Files lists the folder; a task opens to its runs"
    p.call("fingers")
    p.resize(390, 844)

    def tap(r):
        r = p.see(r, 8).rect if isinstance(r, str) else r
        p.call("finger", type="touchStart", x=r.cx, y=r.cy)
        p.call("finger", type="touchEnd")
        p.rest(0.3)
        p.settle(0.3, 5)
    p.until(lambda f: f.find("Search sessions") or f.find("Back"), "the narrow page", 8)
    p.call("finger", type="touchStart", x=200, y=27)      # (its rows are taller once it's a finger's)
    p.call("finger", type="touchEnd")
    p.settle(0.4, 5)
    from .phone import Finger
    h = Finger(p)
    tap("=Juniper")
    foot(p, tap, "Memory")
    docs = p.see("=docs", 8).rect
    expect(docs.cy > 640, f"the breadcrumb is {docs.cy} down of 844")
    tap(docs)
    lamps = p.see("=Lamps", 5).rect
    expect(lamps.cy < docs.cy, "the menu opens upwards")
    p.key("esc")
    foot(p, tap, "Files")
    p.show("lamp.py", 8)
    foot(p, tap, "Tasks", -1)
    tap("Nightly check")
    p.show("Runs", 8)
    p.settle(0.3, 5)


@check("D-40", ways=(DARK,), own=True)
def a_misspelt_word(p):
    "A right press on a misspelt word of a page has what it could be instead; the one picked takes its place, and is on the host"
    page = given(p, "Home.md", home(p).read_text().replace("I look after the lamps.", "I look after the lamps.\n\nThey recieve oil at dusk."))
    panel = memory(p)
    at = p.need("They recieve oil", kind="text", inside=panel)
    p.rest(1.5)                                 # (looked through once the page is open)
    p.right((at.rect.x + 50, at.rect.cy))
    p.press(p.need("receive", 3))
    p.until(lambda f: f.has("They receive oil", panel), "the word put right", 3)
    p.until(lambda f: "They receive oil" in page.read_text(), "it on the host", 6)


def given(p, name, seen, now=None):
    """One of Juniper's pages, on a host of the check's own: as it was last looked through, and as it's now."""
    docs = home(p).parent
    p.rig.stop("workshop")
    (docs / name).write_text(seen if now is None else now)
    marks = docs.parent / ("memory.seen.md" if name == "Home.md" else "docs.seen.json")
    if name == "Home.md":
        marks.write_text(seen)
    else:
        marks.write_text(json.dumps({**json.loads(marks.read_text()), name: seen}))
    p.rig.start("workshop")
    p.rig.save()
    p.rig.ready(("workshop",))
    p.rest(1.5)
    return docs / name


def to_page(p, panel, link, words):
    """Another page, by a link on the one that's shown."""
    p.press(p.need(link, kind="text", inside=panel))
    p.until(lambda f: f.has(words, panel), f"the page with {words!r}", 5)
    p.settle(0.3, 4)


@check("5-76", "D-50", ways=(DARK,), near=True, s=90)
def left_while_saving(p):
    "Typed on a slow link and the page left at once: the last keys are there on coming back, and on the disk"
    f = home(p).parent / "People.md"
    was = f.read_text()
    panel = memory(p)
    to_page(p, panel, "People", "Wren rows")
    p.rig.link("near", "slow")
    said = p.fresh("and mends nets")
    write_at(p, panel, "Wren rows", " " + said)
    p.key("cmd+[")
    p.until(lambda f: f.has("I look after the lamps", panel), "the page before", 5)
    p.press(p.need("People", kind="text", inside=panel))
    p.until(lambda f: f.has("Wren rows " + said, panel), "what was typed, on coming back", 6)
    end = time.time() + 12 * p.slow
    while f"- Wren rows {said}\n" not in f.read_text():
        expect(time.time() < end, f"the last keys never got to the disk: {f.read_text()!r}")
        p.rest(0.2)
    expect(f.read_text() == was.replace("Wren rows", "Wren rows " + said), f"more than what was typed changed: {f.read_text()!r}")


@check("D-50", ways=(DARK,), own=True, near=True, s=120, web=True)
def saved_again_by_itself(p):
    "A page whose save its host refuses, left at once, is saved a while later by itself: said once, nothing pressed and no link gone"
    f = home(p).parent / "People.md"
    was = f.read_text()
    panel = memory(p)
    to_page(p, panel, "People", "Wren rows")
    said = p.fresh("past the weir")
    p.rig.link("near", "refuse", said)
    write_at(p, panel, "Wren rows", " " + said)
    p.rest(1.2)                    # (it's on its way, and the answer's 2 s off)
    p.key("cmd+[")
    p.until(lambda f: f.has("I look after the lamps", panel), "the page before", 5)
    p.show("Couldn't save: the shed is locked", 12)
    expect(said not in f.read_text(), "it was saved though it was refused: nothing's tried here")
    end = time.time() + 45 * p.slow
    while said not in f.read_text():
        expect(time.time() < end, "what was typed never got to the disk")
        p.rest(0.5)
    expect(f.read_text() == was.replace("Wren rows", f"Wren rows {said}"), f"more than what was typed changed: {f.read_text()!r}")


@check("D-50", ways=(DARK,), own=True, near=True, s=120, web=True)
def refused_and_stayed_on(p):
    "A save its host refuses with the page left open: said once, and saved a while later with nothing pressed"
    panel = memory(p)
    said = p.fresh("And their wicks")
    p.rig.link("near", "refuse", said)
    write_at(p, panel, "I look after the lamps", " " + said)
    p.show("Couldn't save: the shed is locked", 12)
    expect(said not in home(p).read_text(), "it was saved though it was refused: nothing's tried here")
    on_disk(p, lambda t: said in t, "what was typed never got to the disk", 30)


@check("D-50", ways=(DARK,), own=True, near=True, s=120)
def ended_while_writing(p):
    "What was typed and never got to its host is there and saved after the app was ended by force"
    panel = memory(p)
    p.rig.link("near", "lose", "a crash")
    write_at(p, panel, "I look after the lamps", " Kept through a crash.")
    p.rest(1.5 * p.slow)
    p.rig.link("near", "cut")
    p.rest(1.5)
    p.kill()
    p.rig.link("near", "ok")
    p.start()
    on_disk(p, lambda t: "lamps. Kept through a crash." in t, "it went with the app", 20)


@check("D-50", ways=(DARK,), own=True, near=True, s=120)
def taken_away_while_written(p):
    "A page the Bot takes away while it's written in: what was written is held, said so, and is on the page once that's rejected"
    f = home(p).parent / "People.md"
    panel = memory(p)
    to_page(p, panel, "People", "Wren rows")
    said = p.fresh("and sings")
    p.rig.link("near", "lose", said)
    write_at(p, panel, "Wren rows", " " + said)
    p.rest(1.5 * p.slow)
    p.rig.link("near", "cut")
    f.unlink()
    p.rig.link("near", "ok")
    p.show("What you wrote goes in once you accept or reject that", 20)
    p.shot("memory-held.png")
    p.press(p.need("Reject", inside=panel))
    end = time.time() + 20 * p.slow
    while not f.exists() or f"Wren rows {said}" not in f.read_text():
        expect(time.time() < end, f"what was written isn't on the page: {f.exists() and f.read_text()!r}")
        p.rest(0.3)
    p.until(lambda f: f.has(said, panel), "what was written, on the page", 6)


@check("5-76", "6-232", "D-50", ways=(DARK,), own=True, s=90, web=True)
def beside_a_proposal(p):
    "A line edited while an agent's waits beside it keeps both; one the agent changes too shows both to choose from, the choice kept"
    panel = memory(p)
    write_at(p, panel, "Oil before dusk", " and dawn")
    on_disk(p, lambda t: "1. Oil before dusk and dawn\n2. Tell the keeper when the wind turns\n" in t, "the two lines aren't both there")
    p.any("=Accept", "Accept", inside=panel)        # (its own line still waits)
    f = home(p)
    # both at one line: the agent's comes between two of one's own letters
    write_at(p, panel, "I look after the lamps", " Mine")
    f.write_text(f.read_text().split("I look after")[0] + "I look after the lamps, and the bell." + f.read_text().split("I look after the lamps.", 1)[1].split("\n", 1)[1].join(["\n", ""]))
    p.type(" too")
    p.rig.host().ask("input", session=p.rig.ids["juniper"], msg={"type": "user", "message": {"role": "user", "content": "FAST 20"}})
    p.until(lambda f: f.has("and the bell", panel) and f.has("Mine too", panel), "both versions of the line", 12)
    p.settle(0.4, 5)
    p.shot("memory-both.png")
    p.again()
    p.until(lambda f: f.has("and the bell") and f.has("Mine too"), "both after a restart", 15)


@check("5-76", "D-50", ways=(DARK,), own=True, s=90, web=True)
def typed_in_a_struck_line(p):
    "Words typed into a line a waiting change takes out are kept with that line: its host has them, Reject leaves them on the page, and Accept puts the change's own line there"
    seen = "# Lamps\n\n- The north lamp is out\n- The south lamp is lit\n\nGood night.\n"
    now = seen.replace("north lamp is out", "north lamp is mended").replace("south lamp is lit", "south lamp is dim")
    panel = memory(p)
    given(p, "Home.md", seen, now)
    docs = home(p).parent
    kept = docs.parent / "memory.seen.md"
    p.until(lambda f: f.has("mended", panel) and f.has("dim", panel), "the page with its two changes", 12)
    for line, words in (("The north lamp is out", " again"), ("The south lamp is lit", " tonight")):
        write_at(p, panel, line, words)
        end = time.time() + 8 * p.slow
        while f"{line}{words}\n" not in kept.read_text():
            expect(time.time() < end, f"its host hasn't {words!r}: {kept.read_text()!r}")
            time.sleep(0.1)
        expect("lamp is mended" in home(p).read_text() and "lamp is dim" in home(p).read_text(), f"a change was lost: {home(p).read_text()!r}")
    p.shot("typed-struck.png")
    p.press(p.any("=Reject", "Reject", "window-close", inside=panel))
    on_disk(p, lambda t: "- The north lamp is out again\n" in t and "mended" not in t, "Reject lost what was typed")
    p.until(lambda f: f.has("out again", panel), "the words still on the page", 4)
    p.press(p.any("=Accept", "Accept", "object-select", inside=panel))
    on_disk(p, lambda t: "- The south lamp is dim\n" in t and "tonight" not in t and "out again" in t, "Accept didn't put its line there")
    p.until(lambda f: not f.has("tonight", panel), "the struck line gone", 4)


@check("4-45", "6-231", ways=(DARK, LIGHT), own=True, s=90, web=True)
def links_go_to_pages(p):
    "[[Page]], a sub-page's and a [name](Page.md) link open the page they name, in any case of letters, and Back returns"
    given(p, "People.md", "# People\n\nFirst [[lamps]] then\n\nsecond [[LAMPS:south]] then\n\nthird [the other](lamps/NORTH.md) then\n\nfourth [by its folder](Lamps/South.md) then\n")
    panel = memory(p)
    to_page(p, panel, "People", "First")
    for link, there in (("lamps", "Lamp"), ("the other", "On the wall, by the steps"), ("by its folder", "It leans")):
        at = p.until(lambda f: next((w for l in f.lines if l.seen.meets(panel) and l.text.startswith(("First", "third", "fourth")) for w in l.words if link in w.text), None), f"the link {link!r}", 3)
        p.hover((at.rect.cx, at.rect.cy))
        p.cursor("hand", 1)
        p.press((at.rect.cx, at.rect.cy))
        p.until(lambda f: f.has(there, panel) and not f.has("fourth", panel), f"{link!r}'s page", 4)
        p.key("cmd+[")
        p.until(lambda f: f.has("fourth", panel), "back", 4)
        p.settle(0.3, 3)
    south = p.until(lambda f: next((w for l in f.lines if l.seen.meets(panel) and l.text.startswith("second") for w in l.words if "south" in w.text.lower()), None), "the sub-page's link", 3)
    p.press((south.rect.cx, south.rect.cy))
    p.until(lambda f: f.has("It leans", panel), "the sub-page", 4)


@check("6-231", ways=(DARK,), own=True, s=80, web=True)
def lists_go_on(p):
    "Enter after an item of a list begins the next: the next number, an empty box after a ticked one"
    f = given(p, "People.md", "# People\n\n1. Robin\n2. Wren\n\n- [x] gate shut\n\nThe end\n")
    panel = memory(p)
    to_page(p, panel, "People", "gate shut")
    write_at(p, panel, "Wren", "\nJay")
    write_at(p, panel, "gate shut", "\nlamp lit")
    end = time.time() + 8 * p.slow
    while f.read_text() != "# People\n\n1. Robin\n2. Wren\n3. Jay\n\n- [x] gate shut\n- [ ] lamp lit\n\nThe end\n":
        expect(time.time() < end, f"it wrote {f.read_text()!r}")
        p.rest(0.2)


RULES = ("# Rules\n\n## Of the *house*\n\n- Doors\n    - the red one\n- Windows\n\n> Shut them before the wind\n\n```\nlatch --all\n```\n\nSee [the gate](Lamps/South.md) for `more`.\n\n", "Bells at noon.\n", "\n## Last\n\nGood night.\n")


def shape_of(f, panel):
    """Each line of the page but those a change is made of: its words, look and place."""
    return {tidy(l.text): (round(l.rect.x, 1), round(l.rect.y, 1), l.words[0].size, l.words[0].face) for l in f.lines
            if l.seen.meets(panel) and l.rect.y > panel.y + 130 and not any(w in l.text for w in ("Bells", "Accept", "Reject", "change"))}


@check("5-74", "D-41", ways=(DARK, LIGHT), own=True, s=90, web=True)
def alike_in_all_states(p):
    "A page of every kind of line looks the same with a change waiting, once it's accepted, and without one: only what's under it moves, by the change's own height"
    a, b, c = RULES
    now = a + "Bells at noon and at six.\n" + c
    given(p, "People.md", a + b + c, now)
    panel = memory(p)
    to_page(p, panel, "People", "Good night")
    p.until(lambda f: f.has("at six", panel) and f.find("=Accept", inside=panel) or f.has("at six", panel) and f.find("Accept", inside=panel), "the change", 5)
    p.move((panel.x - 200, 300))
    p.settle(0.4, 4)
    waiting = shape_of(p.now, panel)
    p.shot("memory-waiting.png")
    expect("Good night." in waiting and "Doors" in " ".join(waiting), f"the page isn't there: {list(waiting)}")
    p.press(p.any("=Accept", "Accept", inside=panel))
    p.until(lambda f: not f.find("=Reject", inside=panel) and not f.find("Reject", inside=panel), "nothing left to decide", 4)
    p.move((panel.x - 200, 300))
    p.settle(0.4, 4)
    done = shape_of(p.now, panel)
    p.shot("memory-accepted.png")
    expect(set(done) == set(waiting), f"other lines: {sorted(set(done) ^ set(waiting))}")
    moved = {}
    for k in done:
        x, y, size, face = waiting[k]
        x2, y2, size2, face2 = done[k]
        expect((x, size, face) == (x2, size2, face2), f"{k!r} was {waiting[k]}, it's {done[k]}")
        moved[k] = round(y - y2, 1)
    under = {v for k, v in moved.items() if k in ("Last", "Good night.")}
    over = {v for k, v in moved.items() if k not in ("Last", "Good night.")}
    expect(over == {0.0}, f"lines over the change moved: {moved}")
    expect(len(under) == 1, f"the lines under it didn't move as one: {moved}")
    expect(not any(re.search(r"[#`]|\*|\]\(", k) for k in done), f"Markdown's signs are drawn: {list(done)}")


@check("3-81", "4-46", ways=(DARK, LIGHT), s=60, web=True)
def folder_of_pages(p):
    "The breadcrumb's parts list the pages at their level; the list beside slides open and shut, drags narrower, folds past its least, and comes back as wide, the panel's own edge still"
    panel = memory(p)
    p.press(p.need("=docs", inside=panel))
    p.see("=Lamps", 3)
    p.press(p.need("=Lamps", kind="text", inside=Rect(panel.x, 60, 2000, 2000)))
    p.until(lambda f: f.has("goes out", panel), "the page picked", 4)
    bar = Rect(panel.x, 90, panel.w, 60)
    p.press(p.need("=Lamps", kind="control", inside=bar))
    p.rest(0.3)
    p.press(p.see("=South", 3, kind="text", last=True))     # (the table has one too, under the menu)
    p.until(lambda f: f.has("It leans", panel), "the page under it", 4)
    edge = lambda f: p.box.rect.right
    was = edge(p.now)
    toggle = lambda: p.press(p.need("All of the Bot's docs", inside=panel))
    # (its own rows, left of the page)
    listed = lambda f: f.find("=People", kind="control", inside=panel)
    expect(not listed(p.now), "the list is open already")
    toggle()
    p.until(listed, "the list", 3)
    p.settle(0.3, 3)
    row = listed(p.now).rect
    p.drag((row.right + 4, row.bottom + 90), by=(-30, 0))
    p.settle(0.3, 3)
    wide = listed(p.now).rect
    expect(abs(wide.w - row.w + 30) < 12, f"dragged 30 narrower it went from {row.w} to {wide.w}")
    w = p.watch()
    p.drag((wide.right + 4, wide.bottom + 90), by=(-wide.w - 20, 0))
    p.until(lambda f: not listed(f), "it folded", 3)
    p.settle(0.3, 3)
    expect(abs(edge(p.now) - was) < 0.6, f"the panel's own edge went from {was} to {edge(p.now)}")
    toggle()
    p.until(listed, "the list again", 3)
    p.settle(0.3, 3)
    w.stop()
    expect(abs(listed(p.now).rect.w - wide.w) < 1, f"it was {wide.w} wide, it came back {listed(p.now).rect.w}")
    expect(abs(edge(p.now) - was) < 0.6, "the panel's own edge moved")


@check("6-228", ways=(DARK, LIGHT), own=True, s=80, web=True)
def drawn_in_place(p):
    "A changed line has its old words struck on red and its new on green right under; \u2713 and \u2717 each settle one and the page is saved so; \u2318Z takes an accept back"
    f = given(p, "People.md", "# People\n\n- Robin keeps the gate\n- Wren rows\n- Jay sings\n\nThe end\n", "# People\n\n- Robin keeps the gate\n- Wren rows and mends\n- Jay sings\n- Finch paints\n\nThe end\n")
    panel = memory(p)
    to_page(p, panel, "People", "Finch paints")
    p.settle(0.4, 4)
    p.shot("memory-in-place.png")
    line = lambda f, t: next((l.rect for l in f.lines if l.seen.meets(panel) and tidy(l.text).lstrip("•- ").startswith(t)), None)
    old, new = line(p.now, "Wren rows"), next(l.rect for l in p.now.lines if l.seen.meets(panel) and "and mends" in l.text)
    expect(old and new.y > old.y and new.y - old.bottom < 12, f"the new words ({new}) aren't right under the old ({old})")
    get = p.pixels()
    ground = get(panel.right - 60, line(p.now, "The end").cy)
    most = lambda r: collections.Counter(get(r.right - 40 + x, r.cy - 7 + y) for x in range(38) for y in range(14)).most_common(1)[0][0]
    red, green = most(old), most(new)
    expect(red[0] - red[1] > ground[0] - ground[1] + 8, f"the old line isn't on red: {red} on {ground}")
    expect(green[1] - green[0] > ground[1] - ground[0] + 8, f"the new line isn't on green: {green} on {ground}")
    p.press(p.any("=Accept", "Accept", inside=panel))
    p.rest(0.6)
    p.press(p.any("=Reject", "Reject", inside=panel))
    end = time.time() + 8 * p.slow
    want = "- Wren rows and mends\n- Jay sings\n\nThe end\n"
    while not f.read_text().endswith(want):
        expect(time.time() < end, f"accepted and rejected it's {f.read_text()!r}")
        p.rest(0.2)
    p.until(lambda f: not f.has("Finch", panel), "the rejected line gone", 3)
    p.press(p.need("The end", kind="text", inside=panel))
    p.key("cmd+z")
    p.until(lambda f: f.has("Wren rows", panel) and not f.has("and mends", panel), "undo to take back what was accepted", 4)


@check("6-229", ways=(DARK,), own=True, s=80, web=True)
def across_pages(p):
    "Next and previous go from change to change and on to the next page with one; Accept held takes all a page has"
    panel = memory(p)
    seen = []
    where = lambda f: next((tidy(l.text) for l in f.lines if l.seen.meets(panel) and l.rect.y > 90 and l.words[0].size > 18), "")
    said = lambda f: next((tidy(l.text) for l in f.lines if l.seen.meets(panel) and re.search(r"change|Page (added|removed|edited)", l.text)), "")
    p.until(said, "what waits", 5)
    for _ in range(8):
        now = (where(p.now), said(p.now))
        if now in seen:
            break
        seen.append(now)
        p.press(p.need("Next change", inside=panel))
        p.rest(0.4)
        p.settle(0.3, 4)
    pages = {x for x, _ in seen}
    expect(len(pages) >= 3, f"next stays on {pages}: {seen}")
    p.press(p.need("Previous change", inside=panel))
    p.rest(0.4)
    p.settle(0.3, 4)
    expect((where(p.now), said(p.now)) in seen, f"previous went to {(where(p.now), said(p.now))}, not one of {seen}")


@check("4-47", ways=(DARK, LIGHT), own=True, s=80, web=True)
def fills_as_its_held(p):
    "Accept held stays where it was pressed and fills from its left over its whole height, clipped to its rounded corners, in 0.9 s; let go sooner only the one is accepted"
    panel = memory(p)
    p.press(p.need("How the lamps work", kind="text", inside=panel))
    n = int(p.until(lambda f: re.search(r"(\d+) changes", f.words(panel)), "more than one change", 5)[1])
    p.hold(p.need("Accept this change", kind="control", inside=panel), 0.3)
    p.until(lambda f: re.search(rf"\b{n - 1} change", f.words(panel)) or (n == 2 and not re.search(r"\d+ changes", f.words(panel))), "one fewer", 3)
    p.rest(0.4)
    expect(p.now.find("Accept", inside=panel), "a short hold took them all")
    p.settle(0.3, 3)
    b = p.need("Accept this change", kind="control", inside=panel).rect
    w = p.watch()
    began = time.time()
    p.grab(b)
    p.rest(0.45)
    get = p.pixels() if not isinstance(p, Web) else None      # (a page's picture takes longer than the hold: there the marks drawn say it)
    if get: p.shot(f"review-hold-{p.name}.png")
    p.until(lambda f: not f.find("Accept", inside=panel), "all accepted", 3)
    took = time.time() - began
    p.drop()
    # What fills it, frame by frame: from its left, its whole height, further along each time.
    of = lambda f: [Rect(*x[:4]) for x in f.raw["fill"] if abs(x[0] - b.x) < 1.5 and abs(x[1] - b.y) < 1.5 and abs(x[3] - b.h) < 2.5 and 3 < x[2] < b.w - 2]
    ws = [max(r.w for r in of(f)) for f in w.stop().frames if of(f)]
    expect(len(ws) >= 3, f"it was never seen part-way: {ws} of {b.w}")
    expect(ws == sorted(ws) and ws[-1] - ws[0] > b.w * 0.3, f"the fill doesn't grow from the left: {ws} of {b.w}")
    expect(took > 0.85, f"all were accepted after {took:.2f} s")
    if get:
        corner, mid = get(b.x + 0.5, b.y + 0.5), get(b.x + 8, b.cy)
        beside = get(b.x - 4, b.y + 0.5)
        expect(sum(abs(x - y) for x, y in zip(corner, beside)) < sum(abs(x - y) for x, y in zip(corner, mid)), f"its corner is filled square: {corner}, beside it {beside}, inside {mid}")


def last_start(p, chat, host="workshop"):
    """What the agent of that chat was told as it last started, whole."""
    log = lambda f: [l for l in pathlib.Path(p.rig.env(host)["FAKE_CLAUDE_LOG"]).read_text(errors="replace").splitlines() if l.startswith("START ") and "--append-system-prompt" in l and chat in l]
    return p.until(log, "its agent's start", 10)[-1]


@check("7-76", ways=(DARK,), own=True, s=80)
def told_what_those_above_know(p):
    "A chat three Bots down is told what each Bot above it has learned, the nearest first"
    docs = p.rig.root / "data/baude/server/bots"
    for bot, fact in (("Juniper", "The spare key is under the blue pot."), ("Fern", "The ferry bell is a semitone flat.")):
        (docs / bot / "docs").mkdir(parents=True, exist_ok=True)
        home = docs / bot / "docs/Home.md"
        home.write_text((home.read_text() if home.exists() else f"# {bot}\n") + f"\n{fact}\n")
    p.go_to("Order bulbs for spring")
    n = p.fresh("how many")
    p.say(n)
    p.done()
    told = last_start(p, p.rig.ids["bulbs"])
    expect("a semitone flat" in told and "under the blue pot" in told, f"it wasn't told what Fern and Juniper know: {told[-600:]}")
    expect(told.index("a semitone flat") < told.index("under the blue pot"), "the furthest comes first")


@check("7-77", ways=(DARK,), own=True, s=60)
def made_a_bot_when_asked(p):
    "A chat asked to make another a Bot does: it's that Bot in the list at once"
    p.mine()
    other = p.key_of_chat
    p.go_to("Ask about the frost")
    name = p.fresh("Notes")
    p.press(p.box)
    p.type("TOOL mesh promote " + json.dumps({"session": p.rig.ids.get(other, other), "name": name}))
    p.key("cmd+enter")
    p.until(lambda f: (p.rig.host().chats()[p.rig.ids.get(other, other)].get("bot") or {}).get("name") == name, "it a Bot on its host", 12)
    p.row(name, 4)


@check("4-44", ways=(DARK,), own=True, s=120)
def memory_from_the_start(p):
    "A new chat under a Bot has the Bot's Memory with its pages before anything's typed, for a Bot under another and one on another host too, and its agent reads them"
    for bot, words in (("Juniper", "I look after the lamps"), ("Moss", "The moss keeps the north wall"), ("Willow", "The willow keeps the attic")):
        if bot != "Juniper":
            host = "attic" if bot == "Willow" else "workshop"
            id = next(c["id"] for c in p.rig.host(host).chats().values() if (c.get("bot") or {}).get("name") == bot)
            p.rig.host(host).ask("bot_docs", session=id, action="write", path="Home.md", text=f"# {bot}\n\n{words}\n")
        p.right(p.row(bot))
        p.press(p.any("=New session", "=New chat", kind="text", last=True))
        p.until(lambda f: f.field and f.field.rect.x > p.side.w, "its box", 4)
        p.settle(0.3, 4)
        if p.box.rect.right > p.now.size[0] - 200:
            p.key("ctrl+opt+b")
            p.settle(0.4, 4)
        panel = Rect(p.box.rect.right + 14, 0, p.now.size[0] - p.box.rect.right - 14, p.now.size[1])
        p.press(p.need("Memory", inside=Rect(panel.x, 0, 2000, 130)))
        p.show(words, 6, panel)
        p.press(p.box)
        p.type("TOOL mesh bot_docs " + json.dumps({"action": "read", "path": "Home.md"}))
        p.key("cmd+enter")
        p.show(words, 15, p.pane)
        p.done()


@check("6-226", ways=(DARK,), own=True, web=True, s=90)
def written_where_its_read(p):
    "Pressed in a heading, a list item or a quote the caret's there and no line moves; what's typed is with the host within 2 s"
    f = given(p, "People.md", "# People\n\nWho does what here.\n\n## Of the harbour\n\n- Robin keeps the gate\n- Wren rows the boat\n\n> Lamps first, supper after\n\nThe end\n")
    panel = memory(p)
    to_page(p, panel, "People", "Lamps first")
    p.settle(0.4, 4)
    where = lambda f: {tidy(l.text).lstrip("#>-•* "): (l.rect.y, l.rect.x) for l in f.lines if l.seen.meets(panel) and l.rect.y > 60}
    for n, words in enumerate(("Of the harbour", "Wren rows the boat", "Lamps first, supper after")):
        was = where(p.now)
        at = p.need(words, kind="text", inside=panel).rect
        w = p.watch()
        p.press((at.right - 1, at.cy))
        p.rest(0.4)
        for g in w.stop().frames:
            now = where(g)
            far = {k: (was[k], now[k]) for k in was if k in now and max(abs(a - b) for a, b in zip(was[k], now[k])) > 1}
            expect(not far, f"pressing {words!r} moved {far}")
        added = f" {'abc'[n]}{n}"
        p.type(added)
        end = time.time() + 2 * p.slow * rigs.longer()
        while words + added not in f.read_text():
            expect(time.time() < end, f"it isn't saved, or isn't where it was pressed: {f.read_text()!r}")
            p.rest(0.05)
        p.settle(0.2, 2)


@check("6-233", ways=(DARK, LIGHT), own=True, s=80)
def rows_alike(p):
    "The Memory page's list has the chat list's rows: as far apart, their words as large and as heavy, and one step in for each level"
    def rows(f, inside, names):
        """Each name's line: from the left, down, and its letters."""
        out = []
        for n in names:
            l = next((l for l in f.lines if l.seen.meets(inside) and tidy(l.text).startswith(n) and l.rect.h < 30), None)
            expect(l, f"{n!r} isn't listed")
            out.append((l.rect.x, l.rect.cy, l.words[0].size, l.words[0].face))
        return out
    p.row("Water the seedlings")
    p.settle(0.3, 3)
    kids = sorted(rows(p.now, p.side, ("Water the seedlings", "Ask about the frost")), key=lambda r: r[1])
    step = kids[1][1] - kids[0][1]
    lines = sorted({round(l.rect.cy, 1) for l in p.now.lines if l.seen.meets(p.side) and kids[0][1] - 1 <= l.rect.cy <= kids[1][1] + 1})
    step = min(b - a for a, b in zip(lines, lines[1:]))
    bots = p.rig.root / "data/baude/server/bots/Juniper/docs"
    (bots / "Lamps").mkdir(exist_ok=True)
    for n in ("Ferry", "Gates"):
        (bots / f"Lamps/{n}.md").write_text(f"# {n}\n\nOne line.\n")
    p.resize(1500, 860)
    panel = memory(p)
    p.press(p.need("All of the Bot's docs", inside=panel))
    p.show("Ferry", 5, panel)
    p.settle(0.3, 3)
    p.shot("rows-alike.png")
    a, b = rows(p.now, panel, ("Ferry", "Gates"))
    expect(abs((b[1] - a[1]) - step) < 0.6, f"its rows are {b[1] - a[1]} apart, the chat list's {step}")
    expect(a[2:] == kids[0][2:], f"its words are {a[2:]}, the chat list's {kids[0][2:]}")


@check("5-75", "4-48", web="only", own=True, s=90)
def written_by_touch(p):
    "On a phone's page a tap in a memory page puts the caret there with no Edit to press first, and what's typed goes in, the rest as it was"
    f = given(p, "People.md", "# People\n\n- Robin keeps the gate\n- Wren rows the boat\n\nThe end\n")
    from pointer import Handheld
    with hand(Handheld)(p.rig, touch=True, size=(390, 780), name=p.name + "-phone") as q:
        q.see("Juniper", 15)
        q.press(q.see("Juniper"))
        q.rest(0.6)
        q.press(q.any("Memory", "Side panel", "Show the side panel", s=5))
        if not q.now.has("I look after the lamps"):
            q.press(q.any("Memory", s=5))
        q.show("I look after the lamps", 8)
        q.shot("memory-touch-home.png")
        q.press(q.any("=People", "People", kind="text", last=True, s=4))
        q.show("Wren rows the boat", 6)
        q.settle(0.4, 4)
        expect(not q.now.find("=Edit"), "there's an Edit to press first")
        at = q.need("Wren rows the boat", kind="text").rect
        was = {tidy(l.text): l.rect.y for l in q.now.lines}
        q.press((at.right - 1, at.cy))
        q.rest(0.6)
        q.type(" at dawn")
        q.show("Wren rows the boat at dawn", 4)
        now = {tidy(l.text): l.rect.y for l in q.now.lines}
        far = {k: (was[k], now[k]) for k in was if k in now and abs(was[k] - now[k]) > 1}
        expect(not far, f"typing moved {far}")
        q.until(lambda _: "- Robin keeps the gate\n- Wren rows the boat at dawn\n" in f.read_text(), "it with its host", 6)
        q.shot("memory-touch.png")


@check("P307-1", ways=(DARK,), near=True, s=60)
def why_not_read(p):
    "A page of a Bot's memory whose host won't read it again stays as it was under a plain line, and what the host said is only in that line's tip"
    panel = memory(p)
    p.press(p.need("How the lamps work", kind="text", inside=panel))
    p.until(lambda f: f.has("mended", panel), "the Lamps page", 5)
    p.rest(1)
    p.rig.link("near", "denies", "memory")
    p.press(p.need("docs", kind="text", inside=panel))
    p.press(p.until(lambda f: f.find("=Home", kind="text"), "the pages under docs", 4))
    said = "Couldn't load the memory. Showing"
    line = p.until(lambda f: f.find(said, kind="text", inside=panel), "the line over the page", 8)
    expect(p.now.has("I look after the lamps", panel), "what was read before is gone")
    p.shot("memory-why.png")
    expect(not p.now.has("the shed is locked"), "the host's words are on the page")
    p.hover((line.rect.cx, line.rect.cy))
    p.until(lambda f: f.has("the shed is locked"), "why, in its tip", 3)


@check("5-74", "D-50", ways=(DARK, LIGHT), own=True, s=90, web=True)
def change_paper(p):
    "Moving the current change leaves the page behind the words alone, including headings, lists, tables and code"
    panel = memory(p)
    seen = "Old line\n\nStill here\n\n## Old heading\n\n- One\n- Old item\n\n| A | B |\n|---|---|\n| Old cell | Two |\n\n```\nOld code\n```\n"
    given(p, "Home.md", seen, seen.replace("Old", "New"))
    p.until(lambda f: f.has("New code", panel) and f.has("New line", panel), "all five changes", 12)
    p.settle(0.3, 5)
    def paper():
        get = p.pixels()
        return [get(panel.right - 60, p.need("New " + word, kind="text", inside=panel).rect.cy)
                for word in ("line", "heading", "item", "cell", "code")]
    first = paper()
    for _ in range(4):
        p.press(p.need("Next change", inside=panel))
        p.rest(0.4)
        p.settle(0.3, 4)
        now = paper()
        expect(now == first, f"page changed colour behind the words {first} to {now}")
