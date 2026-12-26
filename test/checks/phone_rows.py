"""What a phone is to have, a row of the ledger at a time: under a finger in the page, beside a computer's page where it's to be as that is."""
import contextlib, json, math, re, time
from checks import *
from checks.phone import FOOT, NEW, Finger, at_home, finger, fits, lone, paste_picture, pick_menu, said, send, side
from checks.inbox import host_ask, raise_, until_host

TOP = Rect(0, 0, 390, 54)
DOTS = "•"


class Each:
    """Several things looked at in one go: each says for itself what's wrong with it, and the rest go on."""

    def __init__(self, p): self.p, self.wrong = p, []

    @contextlib.contextmanager
    def __call__(self, what):
        try:
            yield
        except (Wrong, NotBuilt) as e:
            self.wrong.append(f"{what}: {str(e)[:170]}")
            self.p.shot(f"row-{self.p.name}-{re.sub(r'[^A-Za-z0-9-]+', '-', what)}.png")

    def end(self): expect(not self.wrong, " / ".join(self.wrong))


def computer(p):
    """The same page on a computer, by mouse, beside this one."""
    q = hand(Web)(p.rig, name=p.name + "-wide")
    q.see("=" + NEW, 20, kind="text")
    q.see("Water the seedlings", 15, kind="text")
    try: q.settle(0.6, 8)
    except Wrong: pass                      # (a chat at work steps its dots)
    return q


def still(p, s=1.2):
    """Till a stroke's glide is over: a tap before that only stops it. (What steps its dots never settles.)"""
    p.rest(s)
    try: p.settle(0.4, 3)
    except Wrong: pass


def bring(p, h, words, up=True, inside=Rect(0, 90, 390, 560), times=40, far=False):
    """What's further up (or down) a page, stroked to slowly enough that it stays where it's found."""
    still(p)                                # (a chat's end comes a moment after the chat)
    for _ in range(times):
        if p.now.find(words, kind="text", inside=inside):
            still(p)
            if t := p.now.find(words, kind="text", inside=inside): return t
        h.stroke(195, 300 if up else 600, 0, (200 if far else 260) * (1 if up else -1), 350 if far else 900)
        still(p, 0.8) if far else p.rest(0.5)
    raise Wrong(f"{words} isn't there: {p.now.all[:300]}")


def icon_by(f, line):
    """The icon at the start of a row, by its words."""
    return max((t for t in f.texts if t.icon and abs(t.rect.cy - line.rect.cy) < 6 and t.rect.right <= line.rect.x), key=lambda t: t.rect.x, default=None)


def pic_by(f, line):
    """The picture before a row's name."""
    return max((Rect(*x[:4]) for x in f.raw["pic"] if abs(x[1] + x[3] / 2 - line.rect.cy) < 6 and x[0] + x[2] <= line.rect.x and x[0] > line.rect.x - 60), key=lambda r: r.x, default=None)


def thin(f, x0, x1, y0, y1):
    """The upright lines of a tree there."""
    return [Rect(*x[:4]) for x in f.raw["fill"] if x[2] <= 1.5 and x[3] > 3 and x0 <= x[0] <= x1 and x[1] < y1 and x[1] + x[3] > y0]


def opened(p, h, name, there):
    """An item of ☰ far down it, pressed till it's open."""
    for left in (2, 1, 0):                   # (a tap that takes a held-up page long is a hold, and opens nothing)
        h.menu()
        h.stroke(280, 400, 0, -300, 300)
        still(p)
        try:
            h.tap(p.see("=" + name, 4))
            p.until(there, name, 6)
            return p.settle(0.4, 6)
        except Wrong:
            if not left: raise
            h.back()


COL = []
def edge(p, r):
    """How a box is drawn at its edge: how far its outermost line is off its own ground, how much darker it is under it than further down, and the page's level there."""
    get, x = p.pixels(), r.x + r.w * 0.5
    at = lambda y: sum(get(x, y)[:3])
    ground = at(r.y + 4)
    ring = max(abs(at(r.y + d) - ground) for d in (0.5, 1.0))
    COL[:] = [r] + [(d, at(r.y + d)) for d in (-3, -2, -1, -0.5, 0, 0.5, 1, 1.5, 2, 4)] + [(d, at(r.bottom + d)) for d in (-2, -1, -0.5, 0, 0.5, 1, 2, 3, 5, 9)]
    return round(ring), round(at(r.bottom + 9) - at(r.bottom + 1)), round(at(r.bottom + 9))


def named(p, title, host="workshop"):
    """A chat by its name, as its host has it."""
    with contextlib.closing(p.rig.host(host)) as h:
        return next((c for c in h.chats().values() if c.get("title") == title), None)


def named_in(f, name):
    """Its row in the list over the box: a name, then where it is, in one line."""
    return next((l for l in f.lines if tidy(l.text).startswith(name) and f.field and l.rect.bottom < f.field.rect.y + 4 and l.rect.y > 60
                 and any(" · " in o.text and abs(o.rect.cy - l.rect.cy) < 3 for o in f.lines)), None)


def in_menu(f, over=()):
    """What an open menu says, in its order."""
    return [tidy(l.text) for l in f.lines if l.seen.h > 1 and tidy(l.text) not in over]


@finger("P327-1", "P340-1", "P846-1", "P826-1", "P361-1", "P562-1", "P401-1", s=100, light=False)
def home_is_the_sidebar(p):
    "Home on a phone is the desktop's left bar: Baude at its top left, New session with its host, Meta right under the Inbox, the search and its filters, chats under their Bots with the tree's lines; icons and pictures as big against their words as there"
    h, each = Finger(p), Each(p)
    p.see("Water the seedlings", 10, kind="text")
    p.settle(0.5, 8)
    f = p.now
    line = lambda n, g=None: (g or f).find("=" + n, kind="text")
    with each("P340-1"):
        t = f.find("=Baude", kind="text", inside=TOP)
        expect(t and t.rect.x < 70, f"Baude is at {t and t.rect}")
    with each("P327-1"):
        new, host = p.see("=" + NEW, kind="text"), p.see("=Workshop", kind="text")
        expect(abs(new.rect.cy - host.rect.cy) < 3 and host.rect.x > 200, f"the host is at {host.rect}")
        p.see("Search sessions", role="field")
        for n in ("All hosts", "All groups"): p.see("=" + n, kind="text")
        x = [line(n).rect.x for n in ("Juniper", "Fern", "Moss")]
        expect(x[0] < line("Water the seedlings").rect.x + 40 and x[1] < x[2], f"they aren't under each other: {x}")
    with each("P846-1"):
        y = [line(n).rect.cy for n in ("Inbox", "Meta", "Shared")]
        expect(0 < y[1] - y[0] < 48 and y[1] < y[2], f"Inbox, Meta and Shared are at {y}")
    with each("P401-1"):
        bot, pic = line("Juniper"), pic_by(f, line("Juniper"))
        child = line("Water the seedlings")
        under = thin(f, pic.x, pic.right, pic.bottom, child.rect.cy)
        trunk = min((r.x for r in under), default=0)
        expect(pic.x < trunk < pic.right, f"Juniper's line is at {trunk}, its picture {pic}")
        chat, sub = line("Order bulbs for spring"), line("Compare the two catalogues")
        under = thin(f, chat.rect.x - 12, chat.rect.x + 30, chat.rect.bottom, sub.rect.cy)
        expect(under and all(0 <= r.x - chat.rect.x <= 16 for r in under), f"a chat's line is at {[r.x for r in under]}, its title at {chat.rect.x}")
    q = computer(p)
    try:
        g = q.now
        with each("P361-1"):
            on = pic_by(g, line("Juniper", g))
            there = min((r.x for r in thin(g, on.x, on.right, on.bottom, line("Water the seedlings", g).rect.cy)), default=0)
            with each("P401-1 as there"): expect(abs((trunk - pic.x) - (there - on.x)) <= 1, f"Juniper's line is {trunk - pic.x} in from its picture's edge, on a computer {there - on.x}")
            ratio = lambda f, n: icon_by(f, line(n, f)).rect.w / line(n, f).words[0].size
            for n in ("Inbox", "Meta", NEW):
                a, b = ratio(f, n), ratio(g, n)
                expect(abs(a - b) < 0.04, f"{n}'s icon is {a:.2f} of its words, on a computer {b:.2f}")
        with each("P562-1"):
            for n in ("Juniper", "Fern"):
                on = [pic_by(x, line(n, x)) for x in (f, g)]
                expect(all(on), f"{n}'s picture: {on} (here, on a computer), its name at {[line(n, x).rect for x in (f, g)]}")
                a, b = (r.w / line(n, x).words[0].size for r, x in zip(on, (f, g)))
                expect(abs(a - b) < 0.06, f"{n}'s picture is {a:.2f} of its name, on a computer {b:.2f}")
    finally:
        q.quit()
    with each("P826-1"):
        from checks.settings import another_writes
        host = next(x for x in json.loads((p.rig.root / "server/server.json").read_text())["hosts"] if x["name"] == "Workshop")
        another_writes(p, {"new_session_host": host["id"], "new_session_host_name": "The workshop behind the old harbour wall"})
        at = Rect(150, 54, 240, 44)
        cut = p.until(lambda f: next((l for l in f.lines if "…" in l.text and at.holds(l.rect.cx, l.rect.cy)), None), "the long name, cut", 5)
        expect(100 < cut.rect.w <= 120.5, f"the host's name is {cut.rect.w:.0f} wide")
    each.end()


WORDS = ("P335-1", "P342-1")


@finger(*WORDS, s=110, light=False)
def said_as_on_a_computer(p):
    "A phone says what the desktop says, word for word: at the top of Home, in ☰, in a chat's menu and a Bot's; its bar's title is in the middle of the bar"
    h, each = Finger(p), Each(p)
    title = "Water the seedlings"
    p.see(title, 10, kind="text")
    q = computer(p)
    try:
        with each("P335-1 Home"):
            top = lambda f, r: [tidy(l.text) for l in f.lines if r.holds(l.rect.cx, l.rect.cy) and not l.text.strip().isdigit()]
            a, b = top(p.now, Rect(0, 54, 390, 284)), top(q.now, Rect(0, 0, q.edge, next(l.rect.bottom for l in q.now.lines if l.text == "All hosts") + 4))
            expect([x for x in a if x != "Baude"] == [x for x in b if x != "Baude"], f"{a}, on a computer {b}")

        def both(what, a, b):
            """A menu's words here and there: the same, but for the keys, which a phone has none of."""
            had = {tidy(l.text) for l in p.now.lines}, {tidy(l.text) for l in q.now.lines}
            a(), b()
            p.settle(0.4, 5), q.settle(0.4, 5)
            mine, theirs = in_menu(p.now, had[0]), in_menu(q.now, had[1])
            theirs = [t for t in theirs if not re.fullmatch(r"((Ctrl|Alt|Shift|Super)\+)+\S+|[⌘⌥⇧⌃]+\S*|F\d+|Esc|Del|\?", t)]
            print(what, mine, theirs, flush=True)
            q.shot(f"row-{q.name}-{what.split()[-1]}.png") if what[0] != "☰" else None
            h.back(), q.key("esc")
            p.settle(0.4, 5), q.settle(0.4, 5)
            expect(len(mine) > 4, f"{what}: only {mine} here")
            plain = lambda t: re.sub(r"\d+", "#", t)
            there = {plain(t) for t in theirs} | {plain(t) for t in had[1]}
            # (searched for in the list's own box there, and in ☰ here: one name, words/transcript_search.blood)
            odd = [t for t in mine if plain(t) not in there and t != "Search all chats"]
            expect(not odd, f"{what}: {odd} aren't on a computer, which has {theirs}")
        with each("P335-1 a Bot"):
            both("a Bot's menu", lambda: h.hold(p.row("Juniper")), lambda: q.right(q.row("Juniper")))
        with each("P335-1 a chat"):
            both("a chat's menu", lambda: h.hold(p.row(title)), lambda: q.right(q.row(title)))
        with each("P335-1 ☰"):
            both("☰", lambda: (h.menu(), p.see("resets in", 10)), lambda: (q.press("open-menu"), q.see("resets in", 10)))
    finally:
        q.quit()
    with each("P342-1"):
        h.list()
        for n in ("Meta", "Inbox"):
            h.tap(p.see("=" + n, kind="text"))
            p.until(lambda f: not at_home(f), n, 5)
            p.settle(0.4, 5)
            t = p.now.find("=" + n, kind="text", inside=TOP)
            expect(t and abs(t.rect.cx - 195) <= 1.5, f"{n}'s title is at {t and t.rect}")
            h.list()
    each.end()


@finger("P362-1", "P658-1", "P668-1", own=True, s=110, light=False)
def every_chat_listed(p):
    "Home on a phone lists every chat, with nothing to press for more; one cut short by a restart has the yellow dot; a Bot's archived chat and an archived fork are in no part of it"
    h, each = Finger(p), Each(p)
    p.see("Water the seedlings", 10, kind="text")
    def chats():
        with contextlib.closing(p.rig.host()) as w: return w.chats()

    def ask(op, **more):
        with contextlib.closing(p.rig.host()) as w: return w.ask(op, **more)
    had = chats()
    bot = next(c for c in had.values() if c.get("title") == "Water the seedlings")
    ask("archive", session=bot["id"])
    ask("start", fork_from=p.rig.ids["scratch"], prompt="And then?", attach=True)
    # (its id is another once its program has started: whatever wasn't there before)
    forks = lambda: {i: c for i, c in chats().items() if i not in had}
    p.until(lambda f: forks() and all(c.get("title") and c.get("state") not in ("working", "starting") for c in forks().values()), "the fork, its turn done", 25)
    p.until(lambda f: not f.find("=Water the seedlings"), "the archived one gone", 15)
    names = {tidy(c["title"]) for c in forks().values()}
    for i in forks(): ask("archive", session=i)
    p.until(lambda f: forks() and all(c.get("archived") for c in forks().values()), "the fork archived", 12)
    want = {tidy(c["title"]) for n in ("workshop", "attic") for c in p.rig.host(n).chats().values() if c.get("title") and not c.get("archived")}
    seen, dots = set(), []
    lacks = lambda: [t for t in want if t not in seen and not any(s and t.startswith(s.rstrip("…")) and len(s) > 20 for s in seen)]

    def through(way):
        """All of the list, a stroke at a time, till it moves no more."""
        was, same = None, 0
        for _ in range(140):
            f = p.now
            for l in f.lines:
                seen.add(tidy(l.text))
                if tidy(l.text) == "Cut off as the host stopped":
                    dots.append(next((t.ink for t in f.texts if t.icon and abs(t.rect.cy - l.rect.cy) < 4 and t.rect.x > 340), ""))
            same = same + 1 if f.all == was else 0
            if same == 3 or way > 0 and not lacks(): return
            was = f.all
            h.stroke(60, 760 if way < 0 else 400, 0, 200 * way, 900)
            p.settle(0.4, 5)
    through(-1)
    if lacks(): through(1)                  # (a machine held up shows a stroke's end only: what it went past is read on the way back)
    dot = next((d for d in dots if d), "")
    with each("P362-1"):
        more = [t for t in seen if re.search(r"\bmore$|^Show ", t)]
        missing = lacks()
        whose = [{k: v for k, v in c.items() if k in ("id", "fork_from", "spawned_by", "archived", "state", "bot", "kind", "hidden", "task")} for n in ("workshop", "attic") for c in p.rig.host(n).chats().values() if missing and tidy(c.get("title") or "") == missing[0]]
        expect(not more and not missing, f"{more} is there, {len(missing)} of {len(want)} aren't: {[m[:30] for m in missing[:3]]} {whose}")
    with each("P658-1"):
        old = [t for t in seen if t.startswith("Archived:") or t == "Water the seedlings" or (t in names and t not in want)]
        expect(not old, f"these are archived: {old}")
    with each("P668-1"):
        expect(dot and dot.startswith("e5a50a"), f"its dot is {dot!r}")
    each.end()


@finger("P675-1", own=True, s=100, light=False)
def finished_child_dimmed(p):
    "On a phone a chat a Bot started is dimmed once it's done, as it's to be archived, and no other is"
    from checks.inbox import tell
    p.see("Water the seedlings", 10, kind="text")
    words = p.fresh("errand")
    tell(p, "Sorrel", "TOOL mesh start_session " + json.dumps({"prompt": f"{words} please"}))
    one = lambda: next((c for c in p.rig.host("workshop").chats().values() if c.get("spawned_by") and words in json.dumps(c, ensure_ascii=False)), {})
    p.until(lambda f: one().get("bot_child_archive_at"), "the chat it starts, done and on the clock", 50)
    p.row("Sorrel")
    # (under the Bot's, or a little further down)
    p.row(words)
    name = tidy(p.until(lambda f: f.find(words, kind="text"), "its row", 8).text)
    level = lambda n: sum(int(p.see("=" + n, 4, kind="text").words[0].ink[i:i + 2], 16) for i in (0, 2, 4)) / 3
    p.settle(0.4, 5)
    other = next(l.text for l in p.now.lines if l.rect.y > 350 and tidy(l.text) in ("Order bulbs for spring", "Ask about the frost", "Sweep the attic stairs", "Count the top shelf", "Compare the two catalogues"))
    expect(level(tidy(other)) - level(name) > 15, f"it's drawn {level(name):.0f}, {other} {level(tidy(other)):.0f}")


@finger("P351-1", "P581-1", "P667-1", s=100, light=False)
def held_menus(p):
    "On a phone New session's host is picked from a list, Open folder lists its folders, a chat held has the desktop's menu and its dialogs, a group held its own, and a Bot's has New session first and Demote among what's done to it"
    h, each = Finger(p), Each(p)
    p.see("Water the seedlings", 10, kind="text")
    with each("P351-1 hosts"):
        at = Rect(200, 54, 190, 44)
        h.tap(p.see("=Workshop", kind="text", inside=at))
        h.tap(p.see("=Attic", 4, kind="text"))
        p.until(lambda f: f.find("=Attic", kind="text", inside=at), "Attic by New session", 4)
        h.tap(p.see("=Attic", kind="text", inside=at))
        p.settle(0.3, 4)
        h.tap(p.see("=Workshop", 4, kind="text"))
        p.until(lambda f: f.find("=Workshop", kind="text", inside=at), "Workshop again", 4)
    with each("P351-1 folder"):
        h.tap(p.see("=Open folder", kind="text"))
        p.see("Open a folder on", 5)
        h.tap(p.see("=projects", 5, kind="text"))
        p.see("=clock", 5, kind="text")
        fits(p, "Open folder")
        h.tap(p.see("=Cancel"))
        p.gone("Open a folder on", 4)
    with each("P581-1"):
        h.hold(p.row("Juniper"))
        p.see("=Demote", 4, kind="text")
        p.settle(0.3, 4)
        rows = [l for l in p.now.lines if tidy(l.text) in ("New session", "Bot Settings", "Edit", "Turn Back into a Chat", "Demote", "Rotate", "Move to Group", "Archive", "Move to Trash") and l.rect.x == p.now.find("=Demote", kind="text").rect.x]
        order = [tidy(l.text) for l in sorted(rows, key=lambda l: l.rect.y)]
        expect(order and order[0] == "New session", f"its menu is {order}")
    with each("P667-1"):
        expect(order == ["New session", "Bot Settings", "Edit", "Turn Back into a Chat", "Demote", "Rotate", "Move to Group", "Archive", "Move to Trash"], f"its menu is {order}")
        y = {tidy(l.text): l.rect.cy for l in rows}
        step = y["Bot Settings"] - y["New session"]
        apart = [b for a, b in zip(order, order[1:]) if y[b] - y[a] > step + 4]
        expect(apart == ["Demote", "Move to Group", "Archive"], f"its groups begin at {apart}")
    with each("P581-1 pressed"):
        h.tap(p.see("=New session", kind="text", last=True))
        p.until(lambda f: not at_home(f), "a new session", 5)
        h.list()
    title = p.spare()
    with each("P351-1 a chat"):
        h.hold(p.row(title))
        h.tap(p.see("=Rename", 4))
        field = p.until(lambda f: f.field, "the name to write", 5)
        fits(p, "Rename")
        p.key("cmd+a")
        new = p.fresh("Named by thumb")
        p.type(new)
        p.key("enter")
        p.until(lambda f: named(p, new), "its host to have the name", 6)
        h.list()
        h.hold(p.row(new))
        h.tap(p.see("=Move to Trash", 4))
        p.settle(0.4, 5)
        expect(p.now.find("=Cancel"), f"it isn't asked first: {p.now.all[-200:]}")
        fits(p, "the question")
        h.tap(p.see("=Cancel"))
        p.rest(0.4)
        expect(named(p, new), "Cancel trashed it")
    with each("P351-1 a group"):
        h.list()
        # (one made here: a host's own can't be renamed. The groups are in their own list, not headings among the chats)
        shelf = p.fresh("Shelf")
        h.hold(p.row(p.spare()))
        h.tap(p.see("=Move to Group", 4, kind="text"))
        h.tap(p.see("=New Group", 4, kind="text"))
        p.until(lambda f: f.field, "a box for its name", 5)
        p.type(shelf)
        h.tap(p.see("=Create", kind="control"))
        p.gone("=Create", 4)
        h.tap(p.see("=All groups", 5))
        p.see("Search groups", 5)
        p.settle(0.3, 4)
        p.type(shelf)
        h.hold(p.until(lambda f: next((l for l in reversed(f.lines) if tidy(l.text) == shelf and l.rect.x < 200 and not (f.field and l.rect.meets(f.field.rect))), None), "it in the groups", 5))
        p.see("=Rename Group", 4, kind="text")
        p.see("=Delete Group", 1, kind="text")
        h.back()
    each.end()


@finger("P352-1", "P341-1", "P364-1", s=100, light=False)
def chat_chrome(p):
    "A chat on a phone has its host, folder and context meter under the box, what it runs on by its name, only there and not on its side pages; the meter's count is dark over what's full and light past it; a chat that waits for its limit says so over the box"
    h, each = Finger(p), Each(p)
    h.open("Repaint the hands")
    p.settle(0.5, 8)
    f = p.now
    box = p.until(lambda f: next((c for c in f.controls if c.role == "field" and c.rect.y > 500), None), "the box", 5)
    runs = lambda f: [tidy(l.text) for l in f.lines if l.rect.bottom < 110 and l.seen.h > 1 and re.search(r"Opus|Sonnet|Haiku|Fable", l.text)]
    with each("P352-1"):
        under = [l for l in f.lines if box.rect.bottom <= l.rect.cy < box.rect.bottom + 40]
        said_ = " ".join(l.text for l in under)
        expect("Workshop" in said_ and "projects/" in said_ and re.search(r"\d+(\.\d)?k / \d+k", said_), f"under its box: {said_!r}")
        expect(runs(f), f"its header has no model: {[l.text for l in f.lines if l.rect.y < 110]}")
    with each("P364-1"):
        n = [t for t in f.texts if re.search(r"k / \d+k", t.text) and t.rect.y > box.rect.bottom - 4]
        expect(len(n) == 2 and n[0].rect == n[1].rect and n[0].ink != n[1].ink, f"the count is drawn {[(t.ink, t.seen) for t in n]}")
        light, dark = sorted(n, key=lambda t: -t.seen.w)
        full = min((Rect(*x[:4]) for x in f.raw["fill"] if x[8][6:] == "ff" and abs(x[1] + x[3] / 2 - light.rect.cy) < 3 and x[0] <= light.rect.x + 1 and 1 < x[2] < 105), key=lambda r: r.w, default=None)
        expect(full and abs(dark.seen.right - full.right) < 1 and dark.seen.right < light.seen.right, f"it turns at {dark.seen.right}, what's full ends at {full and full.right}")
    with each("P341-1"):
        for page in ("Git", "Files"):
            side(p, h, "=" + page)
            p.settle(0.5, 6)
            expect(not runs(p.now), f"{page} has {runs(p.now)}")
    with each("P352-1 banner"):
        h.open("Goes on when the limit resets")
        p.settle(0.4, 6)
        line = p.see("Resumes ", 4, kind="text")
        stop = p.see("=Cancel", 3)
        expect(line.rect.x >= 0 and stop.rect.right <= 390 and line.rect.bottom < box.rect.y + 4, f"it's at {line.rect}, Cancel at {stop.rect}")
    each.end()


@finger("P641-1", "P745-1", s=100, light=False)
def sent_and_streamed(p):
    "On a phone a message is dim till its chat has it, dots step at the chat's foot while it's at work, and a streamed reply's words stay on the screen as its lines are read again from the transcript"
    h, each = Finger(p), Each(p)
    lone(p, h)
    words = p.fresh("SLOW 25 and say")
    page = Rect(0, 60, 390, 690)
    w = p.watch()
    send(p, h, words)
    p.see("The clock keeps", 20)
    p.until(lambda f: not p.is_working(f), "its end", 30)
    p.rest(2.5)
    fr = w.stop().frames
    level = lambda l: sum(int(l.words[0].ink[i:i + 2], 16) * (int(l.words[0].ink[6:], 16) / 255) for i in (0, 2, 4))
    with each("P641-1"):
        seen = [level(l) for f in fr for l in f.lines if words[:14] in l.text and page.holds(l.rect.cx, l.rect.cy) and l.rect.y < 740]
        expect(seen and seen[0] < seen[-1] - 60, f"it's drawn {seen[:3]} at first, {seen[-1:]} after")
        steps = {len(t.text.strip()) for f in fr for t in f.texts if re.fullmatch(r"\s*•{1,3}\s*", t.text) and t.rect.x < 60}
        expect({1, 2, 3} <= steps, f"its dots are {steps}")
    with each("P745-1"):
        first = next(tidy(l.text) for f in fr for l in f.lines if "The clock keeps" in l.text and page.holds(l.rect.cx, l.rect.cy))[:14]
        began = next(i for i, f in enumerate(fr) if f.has(first))
        gone = [i for i, f in enumerate(fr[began:]) if not f.has(first)]
        expect(not gone, f"{first!r} is gone from {len(gone)} of {len(fr) - began} pictures")
    each.end()


@finger("P354-1", "P355-1", "P852-1", s=130, light=False)
def reply_and_cards(p):
    "On a phone a reply is formatted: a table, a block of code, a link that opens; thinking is dim; a command's card has Command and Output, an edit's Diff, each opened by a tap; what one agent wrote another is one bubble with its name"
    h, each = Finger(p), Each(p)
    lone(p, h)
    with each("P354-1"):
        send(p, h, "THINK 1 TABLE 3 4 CODE rust")
        p.until(lambda f: f.has("r4c3") and f.has("let hands"), "its table and its code", 30)
        p.until(lambda f: not p.is_working(f), "its end", 25)
        still(p)
        f = p.now
        expect(not any(re.search(r"\| *r1c1", l.text) for l in f.lines), "its table is told in signs")
        code = [l for l in f.lines if l.words[0].face == 22 and l.rect.x < 200 and 60 < l.rect.y < 760]
        expect(code and not any("```" in l.text or "|--" in l.text for l in f.lines), f"it's told in signs, or has no code: {f.all[:200]}")
        expect(len({l.words[0].ink for l in code} | {w.ink for l in code for w in l.words}) > 2, "its code has no colours")
    with each("P354-1 link"):
        h.open("Forty columns, three hundred rows")
        p.settle(0.5, 6)
        for _ in range(30):
            l = p.now.find("log ", kind="text", inside=Rect(0, 120, 390, 560))
            x = l and next((w for w in l.words if re.match(r"log \d", w.text) and w.rect.right < 380 and w.ink != "ffffffff"), None)
            if x: break
            h.stroke(195, 300, 0, 330, 300)
            p.settle(0.3, 5)
        expect(x, "no link in sight")
        still(p)
        name = x.text
        h.tap(next(w for l in p.now.lines for w in l.words if w.text == name and w.rect.right < 380 and w.rect.y > 90))
        p.until(lambda f: any(u.startswith("https://example.com/log/") for u in p.opened()), "its page asked for", 4)
    with each("P355-1"):
        h.open("One of every tool")
        p.settle(0.4, 6)
        for _ in range(40):
            if p.now.find("The upload test is flaky", kind="text", inside=Rect(0, 90, 390, 500)): break
            h.stroke(195, 300, 0, 400, 250)
            p.settle(0.3, 5)
        had = {}
        for name, calls, button in (("Bash", "4 tool calls", "Command"), ("Edit", "7 tool calls", "Diff")):
            for _ in range(20):
                fold = p.now.find(calls, kind="text", inside=Rect(0, 90, 390, 560))
                if fold: break
                h.stroke(195, 600, 0, -150, 600)
                p.settle(0.3, 5)
            expect(fold, f"no {calls!r}")
            still(p)
            fold = p.see(calls, 3, kind="text", inside=Rect(0, 90, 390, 640))
            y = fold.rect.bottom
            h.tap(fold)
            p.until(lambda f: any(c.rect.y > y and said(c) in ("Command", "Diff", "Output", "Input", "Error") for c in f.controls), f"what {calls!r} folds up", 6)
            p.settle(0.4, 6)
            for _ in range(12):
                l = p.now.find("=" + name, kind="text", inside=Rect(0, 100, 390, 480))
                if l: break
                h.stroke(195, 600, 0, -150, 600)
                p.settle(0.3, 5)
            still(p)
            l = p.now.find("=" + name, kind="text", inside=Rect(0, 90, 390, 640))
            expect(l, f"no {name} in what {calls!r} opened")
            row = Rect(0, l.rect.y - 5, 390, l.rect.h + 10)
            had[name] = {n for n in ("Command", "Output", "Error", "Diff", "Input") if p.now.find("=" + n, inside=row)}
            was = p.now.all
            h.tap(p.see("=" + button, 3, inside=row))
            p.until(lambda f: f.all != was, f"{name}'s card open", 4)
            p.settle(0.3, 4)
            p.shot(f"row-card-{name}.png")
        expect("Command" in had.get("Bash", set()) and had["Bash"] & {"Output", "Error"} and "Diff" in had.get("Edit", set()) and "Command" not in had["Edit"], f"their buttons are {had}")
    with each("P852-1"):
        h.open("Who said what")
        found = None
        for _ in range(30):
            f = p.now
            found = next((l for l in f.lines if "Juniper, a Bot" in l.text and 100 < l.rect.y < 600), None)
            if found: break
            h.stroke(195, 300, 0, 330, 300)
            p.settle(0.3, 5)
        expect(found, "no message of a Bot's")
        g = [Rect(*x[:4]) for x in p.now.raw["fill"] if Rect(*x[:4]).holds(found.rect.cx, found.rect.cy) and 150 < x[2] < 389 and x[3] < 700]
        expect(len(g) == 1 and g[0].h > found.rect.h * 2 and g[0].x >= 0 and g[0].right <= 390, f"it's on {g}")
    each.end()


@finger("P369-1", own=True, s=130, light=False)
def box_has_all(p):
    "The box on a phone: / lists the commands and Baude's own, @ the names, Markdown is styled as it's typed, a question's form is answered by taps, find counts, a compaction leaves its line, and an attached picture opens large"
    h, each = Finger(p), Each(p)
    box = lone(p, h)
    clear = lambda: (p.key("cmd+a"), p.key("backspace"), p.rest(0.3))
    with each("P369-1 /"):
        h.tap(box)
        p.type("/")
        p.see("/compact", 6)
        fits(p, "the commands")
        clear()
    with each("P369-1 @"):
        h.tap(p.until(lambda f: next((c for c in f.controls if c.role == 'field' and c.rect.y > 300 and c.rect.w > 200), None), 'the box', 4))
        clear()
        p.type("@Junip")
        h.tap(p.until(lambda f: named_in(f, "Juniper"), "Juniper in the list", 8))
        p.until(lambda f: f.field and "Juniper" in f.field.value, "the name in the box", 4)
        clear()
    with each("P369-1 Markdown"):
        h.tap(p.until(lambda f: next((c for c in f.controls if c.role == 'field' and c.rect.y > 300 and c.rect.w > 200), None), 'the box', 4))
        clear()
        p.type("a **bold** b")
        p.rest(0.4)
        at = Rect(0, 700, 390, 144)
        t = {tidy(w.text): w for w in p.now.texts if at.holds(w.rect.cx, w.rect.cy)}
        expect("bold" in t and "a" in {k[:1] for k in t} and t["bold"].face != next(w for k, w in t.items() if k.startswith("a")).face, f"it's drawn {[(k, w.face) for k, w in t.items()]}")
        clear()
    with each("P369-1 picture"):
        h.tap(p.until(lambda f: next((c for c in f.controls if c.role == 'field' and c.rect.y > 300 and c.rect.w > 200), None), 'the box', 4))
        clear()
        paste_picture(p)
        p.see("Remove", 6)
        p.rest(0.5)
        r = min((c for c in p.now.controls if 30 < c.rect.w < 380 and c.rect.y > 600 and "pasted image" in said(c) and "Remove" not in said(c)), key=lambda c: c.rect.y, default=None)
        expect(r, f"the picture isn't there to tap: {[said(c) for c in p.now.controls if c.rect.y > 600]}")
        h.tap(r)
        p.until(lambda f: any(x[2] > 300 for x in f.raw["pic"]), "it large", 5)
        h.back()
        p.settle(0.4, 5)
        h.tap(p.see("Remove", 5))
    with each("P369-1 question"):
        h.tap(p.until(lambda f: next((c for c in f.controls if c.role == 'field' and c.rect.y > 300 and c.rect.w > 200), None), 'the box', 4))
        clear()
        send(p, h, "QUESTION")
        p.see("Which sections should fold?", 20)
        still(p)
        for n in ("Client only", "Docked"):
            h.tap(p.see("=" + n, 5, kind="text", inside=Rect(0, 90, 390, 640)))
            p.rest(0.6)
        b = p.until(lambda f: next((c for c in f.controls if said(c) == "Answer" and c.rect.bottom < 775), None) or (h.stroke(195, 500, 0, -120, 300), None)[1], "Answer", 8)
        h.tap(b)
        p.see("Going with Client only", 8)
        p.until(lambda f: not p.is_working(f), "its end", 10)
    with each("P369-1 compacted"):
        h.tap(p.until(lambda f: next((c for c in f.controls if c.role == 'field' and c.rect.y > 300 and c.rect.w > 200), None), 'the box', 4))
        clear()
        send(p, h, "COMPACT")
        p.see("Conversation compacted", 20)
        p.until(lambda f: not p.is_working(f), "its end", 20)
    with each("P369-1 find"):
        h.tap(p.until(lambda f: next((c for c in f.controls if c.role == 'field' and c.rect.y > 300 and c.rect.w > 200), None), 'the box', 4))
        clear()
        h.menu("Find in chat")
        p.type("the")
        p.until(lambda f: re.search(r"\d+ (of|/) \d+", f.all), "how many there are", 5)
    each.end()


@finger("P386-1", s=90, light=False)
def pictures_end_and_wrap(p):
    "On a phone a finger's stroke past the last picture, or before the first, stays on it; on a computer the arrows, on the screen and of the keyboard, go round"
    from .files import folder
    folder(p, "gallery-round", 3)
    h = Finger(p)
    which = lambda f: int((re.search(r"(\d+) / 3", f.words()) or [0, 0])[1])
    h.open("Fix the slow clock")
    side(p, h, "Files")
    h.tap(p.see("Show as a gallery", 5))
    h.tap(p.see("=gallery-round", 6, kind="text"))
    tiles = lambda f: [c for c in f.controls if 60 < c.rect.w < 380 and c.rect.h > 40 and c.rect.y > 100 and c.rect.bottom < 780]
    p.until(lambda f: len(tiles(f)) > 2, "its tiles", 6)
    p.settle(0.4, 5)
    h.tap(tiles(p.now)[0])
    n = p.until(which, "it large", 5)
    p.rest(0.6)
    def stroke(way):
        h.stroke(320 if way > 0 else 70, 420, -240 * way, 0, 200)
        p.rest(1)
        return which(p.now)
    each = Each(p)
    with each("P386-1 finger"):
        for _ in range(3):
            if n > 1: n = stroke(-1)
        expect(stroke(-1) == 1, f"before the first came {which(p.now)}")
        got = [stroke(1) for _ in range(3)]
        expect(got == [2, 3, 3], f"strokes on went to {got}")
    q = computer(p)
    try:
        from checks.work import panel
        q.go_to("Fix the slow clock")
        at = panel(q, "Files")
        q.press(q.see("Show as a gallery", 5, inside=at))
        q.press(q.see("=gallery-round", 6, kind="text", inside=at))
        there = lambda f: [c for c in f.controls if 60 < c.rect.w < 500 and c.rect.h > 40 and c.rect.y > 100 and at.meets(c.rect) and c.role == "button"]
        q.until(lambda f: len(there(f)) > 2, "its tiles there", 6)
        for left in (2, 1, 0):                  # (the row goes on moving as its pictures come)
            q.settle(0.5, 6)
            t = there(q.now)[0].rect
            q.press((t.cx, t.cy))
            try:
                n = q.until(which, "it large there", 4)
                break
            except Wrong:
                if not left: raise
        with each("P386-1 arrows"):
            for key, by in (("left", -1), ("right", 1)):
                seen = [n]
                for _ in range(3):
                    q.key(key)
                    q.rest(0.5)
                    seen.append(which(q.now))
                expect(seen == [(n - 1 + by * k) % 3 + 1 for k in range(4)], f"{key} goes {seen}")
            x = q.any("Next picture", "Next", "go-next")
            seen = [n]
            for _ in range(3):
                q.press((x.rect.cx, x.rect.cy))
                q.rest(0.5)
                seen.append(which(q.now))
            expect(seen == [(n - 1 + k) % 3 + 1 for k in range(4)], f"the arrow on the screen goes {seen}")
    finally:
        q.quit()
    each.end()


def cards(f, title):
    """The grounds an ask is on, the smallest first."""
    t = f.find(title, kind="text", inside=Rect(0, 100, 390, 740))
    return sorted((Rect(*x[:4]) for x in f.raw["fill"] if t and Rect(*x[:4]).holds(t.rect.x + 2, t.rect.cy) and x[2] < 389 and x[3] > 60), key=lambda r: r.w * r.h) if t else []


def in_inbox(p, h, words):
    h.list()
    h.tap(p.see("=Inbox", kind="text"))
    h.tap(p.see("Search the Inbox", 6, role="field"))
    p.key("cmd+a")
    p.type(words)
    p.settle(0.5, 6)


@finger("P572-1", "P710-1", "P833-1", "P853-1", "P669-1", own=True, s=130, light=False)
def inbox_cards(p):
    "The Inbox on a phone: a search and the Bots' and hosts' lists at its top, on the window's own grey with each ask on a card set in from the edges, a queued and a dismissed one too; Forward… lists Bots; what's written to a busy asker is a bubble that says Queued with Send to model now; a long ask's form stays at the foot, and its From line opens its chat"
    from checks.inbox import tell
    h, each = Finger(p), Each(p)
    title, ask, whose = raise_(p)
    busy = p.spare()
    tell(p, busy, "MINUTE")
    late, asked, _ = raise_(p, chat=busy)
    done, gone, _ = raise_(p)
    with contextlib.closing(p.rig.host()) as w: w.ask("inbox_dismiss", ask=gone, quiet=True)
    page = lambda f: f.fill(4, 400)

    def on_card(name):
        p.see(name, 6, kind="text", inside=Rect(0, 100, 390, 740))
        p.settle(0.4, 5)
        c = cards(p.now, name)
        expect(c and 8 <= c[0].x <= 24 and abs(c[0].x - (390 - c[0].right)) < 1.5, f"{name} is on {c}")
        head = p.now.fill(195, 6)
        expect(page(p.now) == head, f"the page is {page(p.now)}, the window's frame {head}")
    in_inbox(p, h, title)
    with each("P833-1"):
        box = p.see("Search the Inbox", role="field")
        lists = [p.see("=" + n, 3, kind="text") for n in ("All Bots", "All hosts")]
        expect(box.rect.y < 130 and all(box.rect.bottom <= l.rect.y < 190 for l in lists), f"they're at {box.rect}, {[l.rect for l in lists]}")
        h.tap(lists[1])
        h.tap(p.see("=Attic", 4, kind="text"))
        p.lack(title, 4, inside=Rect(0, 160, 390, 680))
        still(p)
        h.tap(p.see("All hosts (1)", 4, kind="text"))
        h.tap(p.see("=Attic", 4, kind="text"))
        p.see(title, 5, kind="text", inside=Rect(0, 160, 390, 680))
        still(p)
    with each("P572-1"):
        on_card(title)
    with each("P853-1"):
        h.tap(p.see("Forward…", 4))
        p.see("Search Bots", 4, role="field")
        expect("Route" not in p.now.all, "Route is still said")
        fits(p, "Forward…")
        h.tap(p.see("=Juniper", 4, kind="text", last=True))
        p.settle(0.3, 4)
        h.tap(p.see("=Forward", 4, kind="control"))
        until_host(p, ask, lambda a: "Juniper" in json.dumps(a.get("route") or a.get("routed") or a), "where it went")
    with each("P669-1 queued"):
        in_inbox(p, h, late)
        words = p.fresh("held back")
        h.tap(p.see("Answer this in words", 5, role="field"))
        p.type(words)
        p.key("enter")
        p.see("Queued", 8, kind="text")
        p.settle(0.4, 5)
        t = p.see(words, 4, kind="text", inside=Rect(0, 150, 390, 690))
        b = [Rect(*x[:4]) for x in p.now.raw["fill"] if Rect(*x[:4]).holds(t.rect.cx, t.rect.cy) and x[2] < 330 and x[3] < 90]
        expect(b and b[0].right > 330, f"it's on {b}")
    with each("P710-1 queued"):
        on_card(late)
    with each("P669-1 now"):
        h.tap(p.see("Send to model now", 4))
        p.gone("Queued", 10, kind="text")
    with each("P710-1 dismissed"):
        in_inbox(p, h, done)
        if not p.now.find(done, kind="text", inside=Rect(0, 190, 390, 650)):
            h.tap(p.see("Dismissed", 4, kind="text"))
        on_card(done)
    with each("P669-1 pinned"):
        in_inbox(p, h, "Release notes for 2.4")
        h.tap(p.see("Release notes for 2.4", 5, kind="text", inside=Rect(0, 190, 390, 500)))
        p.until(lambda f: not f.find("Search the Inbox", role="field"), "its own page", 5)
        p.settle(0.4, 5)
        a = p.see("=Offline first", 4, kind="control").rect
        was = p.now.all
        h.stroke(195, 500, 0, -300, 250)
        p.settle(0.4, 6)
        expect(p.now.all != was, "it doesn't scroll")
        b = p.see("=Offline first", 2, kind="control").rect
        expect(a == b and b.bottom > 600, f"its buttons went from {a} to {b}")
    with each("P669-1 from"):
        h.tap(bring(p, h, "Juniper on Workshop"))
        p.until(lambda f: any(c.role == "field" and "Message" in said(c) for c in f.controls), "its chat", 6)
    each.end()


@finger("P665-1", s=60, light=False)
def ask_in_its_chat(p):
    "On a phone an agent's ask is in its chat where the call was, a press on its title opens the ask, and Back from it is the Inbox"
    h = Finger(p)
    h.open("Fix the slow clock")
    title = "Light it an hour early?"
    bring(p, h, title, inside=Rect(0, 90, 390, 640), times=70, far=True)
    expect(not any("ask_user" in l.text or "Ask User" in l.text for l in p.now.lines), "its call is shown as well")
    h.tap(p.see(title, 4, kind="text", inside=Rect(0, 60, 390, 720)))
    p.until(lambda f: f.find("=Inbox", inside=TOP) or not any(c.role == "field" and said(c) == "Message" for c in f.controls), "the ask's own page", 5)
    p.see("The boats come at", 4)
    h.back()
    p.see("Search the Inbox", 5, role="field")


@finger("P671-1", own=True, s=100, light=False)
def inbox_trees(p):
    "In the Inbox on a phone what runs, and what waits, is a tree: a chat under the one that started it, a step in, a line from its parent"
    from checks.inbox import tell
    h, each = Finger(p), Each(p)
    for c in ("Juniper", "Fern", "Moss"): tell(p, c, "STEPS 300 0.4")
    for c in ("Count the shelves", "Count the top shelf"): tell(p, c, "ASK")
    p.rest(2)
    h.list()
    h.tap(p.see("=Inbox", kind="text"))

    def tree(what, names):
        def found(f):
            """A line for each, one under the other (a name's cut where what it asks stands beside it)."""
            out, y = [], 110
            for n in names:
                is_ = lambda t: t == n or len(t) > 3 and t.endswith("…") and n.startswith(t[:-1].strip())
                l = next((l for l in sorted(f.lines, key=lambda l: l.rect.y) if y < l.rect.y < 800 and l.seen.h > 8 and is_(tidy(l.words[0].text))), None)
                if not l: return None
                out.append(l); y = l.rect.y + 4
            return out
        for _ in range(60):
            rows = found(p.now)
            if rows: break
            h.stroke(195, 700, 0, -200, 600)
            p.settle(0.25, 4)
        expect(rows, f"{what} hasn't {names} together: {p.now.all[-300:]}")
        still(p)
        f = p.now
        rows = p.until(found, f"{what}'s rows", 4)
        x = [min([pic_by(f, l).x] if pic_by(f, l) else [l.rect.x]) for l in rows]
        y = [l.rect.cy for l in rows]
        expect(y == sorted(y) and all(b - a > 8 for a, b in zip(x, x[1:])), f"{what}: {names} start at {x}, {y}")
        for a, b in zip(rows, rows[1:]):
            expect(thin(f, 0, b.rect.x, a.rect.bottom, b.rect.cy), f"{what}: no line from {a.text} to {b.text}")
    with each("P671-1 pending"):
        tree("Pending", ["Count the shelves", "Count the top shelf"])
    with each("P671-1 running"):
        tree("Running", ["Juniper", "Fern", "Moss"])
    each.end()


@finger("P677-1", own=True, s=100, light=False)
def picture_fetched_again(p):
    "An ask's picture that can't be fetched is asked for again after 1.5, 3 and 6 seconds, then says so in its place, and a tap there asks once more"
    h = Finger(p)
    # (the page's own requests, as they go out: those for this picture are answered with an error while `refuse` is on)
    p.js("""(() => { const was = WebSocket.prototype.send; globalThis.fetched = []; globalThis.refuse = true
      WebSocket.prototype.send = function (d) { if (typeof d === 'string' && d.includes('fresh-one.png') && !d.includes('inbox_raise')) { fetched.push(performance.now()); if (refuse) d = d.replace('fresh-one.png', 'no-such-one.png') } return was.call(this, d) }; return 1 })()""")
    import base64
    data = base64.b64encode(rigs.png(320, 200, (52, 101, 164))).decode()
    title, ask, _ = raise_(p, body="This one:\n\n![The new one](fresh-one.png)", pictures=[{"name": "fresh-one.png", "data": data}])
    in_inbox(p, h, title)
    p.see(title, 6, kind="text", inside=Rect(0, 190, 390, 600))
    times = lambda: p.js("fetched.slice()")
    p.until(lambda f: len(times()) >= 1, "it asked for", 6)
    p.rest(13)
    t = times()
    gaps = [round((b - a) / 1000, 1) for a, b in zip(t, t[1:])]
    expect(len(gaps) == 3 and all(abs(g - w) < 0.9 for g, w in zip(gaps, (1.5, 3, 6))), f"it was asked for {len(t)} times, {gaps} s apart")
    p.until(lambda f: any("The picture coul" in l.text for l in f.lines), "that it couldn't be fetched", 4)
    at = p.see("This one:", 4, kind="text").rect
    tile = next((Rect(*x[:4]) for x in p.now.raw["fill"] if x[2] > 100 and x[3] > 60 and x[2] < 340 and at.bottom - 2 <= x[1] < at.bottom + 30), None)
    expect(tile and not any(tile.holds(x[0] + x[2] / 2, x[1] + x[3] / 2) and x[2] > 100 for x in p.now.raw["pic"]), f"its place is {tile}")
    p.js("refuse = false")
    h.tap((tile.cx, tile.cy))
    p.until(lambda f: len(times()) == 5, "it asked for once more", 4)
    p.until(lambda f: any(x[2] > 100 and x[1] > 150 for x in f.raw["pic"]), "the picture", 6)


@finger("P610-1", "P650-1", "P715-1", "P755-1", "P831-1", own=True, s=110, light=False)
def memory_by_finger(p):
    "A Bot's Memory on a phone opens formatted and takes typing at once, with no Edit to press, and so do its docs; a / between the parts of where it is; what an agent changed is in the page with Accept and Reject; a chat under the Bot has it too"
    from checks.memory import home, on_disk
    h, each = Finger(p), Each(p)
    h.open("Water the seedlings")
    with each("P715-1"):
        side(p, h, "=Memory")
        p.see("I look after the lamps", 8, kind="text")
    h.open("Juniper")
    side(p, h, "=Memory")
    p.see("I look after the lamps", 8, kind="text")
    p.settle(0.4, 5)
    with each("P610-1"):
        head, plain = p.see("Standing orders", kind="text"), p.see("I look after the lamps", kind="text")
        expect("#" not in head.text and head.words[0].size > plain.words[0].size, f"its heading is {head}")
    with each("P755-1"):
        expect(not p.now.find("=Edit") and not p.now.find("=Done"), "there's an Edit to press")
        h.tap(plain)
        p.key("end")
        words = p.fresh("Trim them")
        p.type(" " + words)
        on_disk(p, lambda t: words in t, "it isn't saved", 10)
        expect(p.see("Standing orders", kind="text").words[0].size == head.words[0].size, "it's no longer formatted")
    with each("P650-1"):
        bar = lambda f: [l for l in f.lines if l.rect.y > 700 and l.rect.y < 785]
        h.tap(p.see("=docs", 4, kind="text"))
        h.tap(p.see("=Lamps", 4, kind="text"))
        p.see("mended", 6)
        p.settle(0.4, 5)
        low = " ".join(tidy(l.text) for l in sorted(bar(p.now), key=lambda l: l.rect.x))
        expect(re.search(r"docs ?/ ?Lamps", low), f"its line is {low!r}")
    with each("P755-1 hunks"):
        p.see("=Reject", 4)
        for _ in range(4):
            if not p.now.find("=Accept"): break
            h.tap(p.see("=Accept", 4))
            still(p)
        expect(not p.now.find("=Accept"), "there's still a change to take")
    with each("P831-1"):
        l = p.see("Both stayed lit all week", 4, kind="text")
        h.tap(l)
        p.key("end")
        words = p.fresh("Oiled")
        p.type(" " + words)
        docs = home(p).parent
        p.until(lambda f: any(words in x.read_text() for x in docs.rglob("*.md")), "it saved", 10)
        expect(not any(t.text.startswith(("# ", "| ")) for t in p.now.lines), "it's told in signs")
    each.end()


@finger("P690-1", s=50, light=False)
def capture_added_flat(p):
    "Send Feedback on a phone adds a capture by a + with no ground of its own, at the note's lower right"
    h = Finger(p)
    h.open("Repaint the hands")
    pick_menu(p, h, "Send Feedback")
    b = p.see("Add a screen capture", 6, kind="control")
    p.settle(0.4, 5)
    f = p.now
    b = f.find("Add a screen capture", kind="control")
    note = f.find("Feedback", role="field")
    icon = next((t for t in f.texts if b.rect.holds(t.rect.cx, t.rect.cy) and t.icon), None)
    expect(icon and icon.icon == "list-add", f"it's drawn with {icon and icon.icon}")
    expect(not [l for l in f.lines if b.rect.holds(l.rect.cx, l.rect.cy) and l.seen.h > 4 and l.rect.w < 60], "there are words on it")
    own = [x for x in f.raw["fill"] if abs(x[0] - b.rect.x) < 3 and abs(x[1] - b.rect.y) < 3 and abs(x[2] - b.rect.w) < 6 and x[8][6:] != "00"]
    expect(not own, f"it has a ground: {own}")
    expect(b.rect.x > 280 and b.rect.y > note.rect.y, f"it's at {b.rect}, the note at {note.rect}")


@finger("P440-1", s=60, light=False)
def subscriptions_of_computers(p):
    "Subscriptions on a phone are its computers': the hosts offered are Workshop and Attic, and never the phone"
    from checks.phone import pages_bar
    h = Finger(p)
    opened(p, h, "Settings", lambda f: len(pages_bar(f)) > 4)
    h.stroke(300, 820, -200, 0, 200)
    still(p)
    h.tap(p.see("=Subscriptions", 4, inside=Rect(0, 780, 390, 64)))
    p.see("CLI default", 8)
    p.settle(0.4, 5)
    b = p.until(lambda f: next((c for c in f.controls if c.role == "button" and "Add" in said(c) and c.seen.h > 8), None), "Add Subscription", 5)
    h.tap(p.see("=Workshop", 4, kind="text", inside=Rect(b.rect.right, b.rect.y - 4, 390 - b.rect.right, b.rect.h + 8)))
    p.until(lambda f: f.find("=Attic", kind="text") and f, "the hosts", 4)
    p.settle(0.3, 4)
    names = {tidy(l.text) for l in p.now.lines if l.seen.h > 8}
    expect({"Workshop", "Attic"} <= names, f"they're {names}")
    odd = [n for n in names if re.search(r"(?i)this phone|android|this device|\bphone\b|this computer|local", n)]
    expect(not odd, f"it offers {odd}")


@finger("P790-1", own=True, s=90, light=False)
def names_listed_once(p):
    "The @ list on a phone narrows with every letter with no wait: its names are gathered as it opens, not at each key"
    h = Finger(p)
    h.tap(lone(p, h))
    p.type("@")
    p.until(lambda f: named_in(f, "Juniper"), "Juniper in the list", 10)
    p.settle(0.4, 5)
    title = p.spare()
    for which in ("workshop", "attic"):
        with contextlib.closing(p.rig.host(which)) as w:
            for c in [c for c in w.chats().values() if c.get("title") == title]:
                w.ask("rename", session=c["id"], title="Bracket by the gate")
    p.rest(6)                                   # (the page is told of it, however busy its machine)
    w = p.watch()
    p.type("Brack")
    p.settle(0.3, 4)
    p.shot(f"names-typed-{p.name}.png")
    expect(p.now.find("Bracken", kind="text") and not p.now.find("Bracket", kind="text"), "the names were gathered again at a key")
    cost = sorted(f.us for f in w.stop().frames)
    quick(cost and cost[len(cost) // 2] < 33000, f"a letter took {cost[len(cost) // 2] / 1000:.0f} ms to draw")
    # (opened again, it has the new name)
    p.key("backspace", 6)
    p.settle(0.3, 4)
    p.type("@Brack")
    p.until(lambda f: named_in(f, "Bracket by the gate"), "the new name, in a list opened after", 6)
    p.key("esc")
    h.list()
    p.row("Bracket by the gate")


@finger("P854-1", light=False, s=60)
def letters_centred(p):
    "The letter of someone with no picture is at its circle's middle on a phone, in the list and in the smaller ones"
    h = Finger(p)
    p.see("Water the seedlings", 10, kind="text")
    p.row("Willow")
    p.settle(0.6, 6)
    get, seen, wide = p.pixels(), {}, {}
    f = p.now
    for t in f.texts:
        if re.fullmatch(r"[A-ZÉ木]", t.text) and t.rect.x < 90 and t.rect.y > 350 and t.seen.h >= t.rect.h - 0.5:
            round_ = min((Rect(*x[:4]) for x in f.raw["fill"] if abs(x[2] - x[3]) < 0.6 and 14 < x[2] < 60 and Rect(*x[:4]).holds(t.rect.cx, t.rect.cy)), key=lambda r: r.w, default=None) or pic_by_letter(f, t)
            if not round_: continue
            ground = get(round_.cx, round_.y + 2.5)
            ink = tuple(int(t.ink[i:i + 2], 16) for i in (0, 2, 4))
            # (the letter's own pixels: nearer its ink than its ground)
            near = lambda c: sum(abs(a - b) for a, b in zip(c, ink)) < sum(abs(a - b) for a, b in zip(c, ground))
            pts = [(x / 2, y / 2) for x in range(int(round_.x * 2) + 4, int(round_.right * 2) - 4) for y in range(int(round_.y * 2) + 4, int(round_.bottom * 2) - 4) if math.hypot(x / 2 - round_.cx, y / 2 - round_.cy) < round_.w / 2 - 2 and near(get(x / 2, y / 2))]
            if pts:
                xs, ys = [a for a, _ in pts], [b for _, b in pts]
                wide[t.text] = (max(xs) - min(xs)) / max(max(ys) - min(ys), 1)
                seen[t.text, round(round_.w)] = ((min(xs) + max(xs)) / 2 - round_.cx, (min(ys) + max(ys)) / 2 - round_.cy)
    expect(len({w for _, w in seen}) >= 1 and seen, f"no letters: {[t.text for t in f.texts if len(t.text) == 1][:12]}")
    off = {k: v for k, v in seen.items() if abs(v[0]) > 1.3 or abs(v[1]) > 1.3}
    expect(not off, f"off their middle: {off}")
    expect(wide.get("W", 0) > 1.1, f"a W is {wide.get('W', 0):.2f} as wide as it's tall: squeezed")


def pic_by_letter(f, t):
    return next((Rect(*x[:4]) for x in f.raw["pic"] if Rect(*x[:4]).holds(t.rect.cx, t.rect.cy) and x[2] < 60), None)


@finger("6-336", s=80, light=False)
def cards_as_on_a_computer(p):
    "A tool's card and its pills on a phone have the fill, the corners and the edge they have on a computer"
    h = Finger(p)
    title = "One of every tool"
    q = computer(p)
    try:
        h.open(title)
        q.go_to(title)

        def looks(x, up):
            """What the first file's card in sight, and its pill, are drawn as: everything of their boxes but where they are. (The command's before it failed, and is red anywhere.)"""
            for _ in range(40):
                f = x.now
                fold = f.find("4 tool calls", kind="text")
                if fold and 100 < fold.rect.y < 420: break
                up()
                x.settle(0.3, 5)
            expect(fold, f"no command's card: {x.now.all[:500]}")
            still(x)
            fold = x.now.find("4 tool calls", kind="text")
            h.tap(fold) if x is p else x.press(fold)
            pill = x.until(lambda f: next((c for c in f.controls if said(c) == "Output" and c.rect.y > fold.rect.y), None), "its Output", 6)
            x.settle(0.5, 6)
            pill = next(c for c in x.now.controls if said(c) == "Output" and c.rect.y > fold.rect.y).rect
            on = sorted((b for b in x.now.raw["fill"] if Rect(*b[:4]).holds(pill.cx, pill.cy) and b[3] < 400 and b[2] < x.now.size[0] - 4), key=lambda b: b[2] * b[3])
            # (where a line lies between two points it's fainter: the clearest of its four sides, and how its colours stand to each other)
            get = x.pixels()
            def line(b):
                ground = get(b[0] + 5, b[1] + 5)[:3]
                near = [get(b[0] + b[2] * 0.5, y + d) for y in (b[1], b[1] + b[3]) for d in (-1, -0.5, 0, 0.5, 1)] + [get(x0 + d, b[1] + b[3] * 0.5) for x0 in (b[0], b[0] + b[2]) for d in (-1, -0.5, 0, 0.5, 1)]
                far = max(near, key=lambda c: sum(abs(a - g) for a, g in zip(c, ground)))
                return max(far[:3]) - min(far[:3])
            return [b[8] for b in on], [line(b) for b in on]
        here = looks(p, lambda: h.stroke(195, 300, 0, 400, 250))
        there = looks(q, lambda: q.scroll((q.now.size[0] * 0.6, 400), -500))
        print(here, there, flush=True)
        expect(len(here[0]) > 1 and here[0] == there[0] and all(abs(a - b) <= 12 for a, b in zip(here[1], there[1])), f"drawn {here}, on a computer {there}")
    finally:
        q.quit()


@finger("P353-1", s=130, light=False)
def sends_as_on_a_computer(p):
    "On a phone a message goes to its host at once; one sent while the chat's at work waits as on a computer, dimmer than a sent one, and goes by itself; a permission is asked in the computer's words"
    h, each = Finger(p), Each(p)
    title = p.spare()
    h.open(title)
    q = computer(p)
    try:
        q.go_to(title)
        with contextlib.closing(p.rig.host("workshop")) as w, contextlib.closing(p.rig.host("attic")) as a:
            state = lambda: next((c.get("state") for x in (w, a) for c in x.chats().values() if c.get("title") == title), None)
            with each("P353-1 at once"):
                send(p, h, "WORK 14")
                p.until(lambda f: state() == "working", "its host at work on it", 2.5)
        ink = lambda x, words: next((l.words[0].ink for l in reversed(x.now.lines) if l.text.strip() == words), None)
        with each("P353-1 queued"):
            send(p, h, "SAY the kites are up")
            for x in (p, q):
                x.until(lambda f: any("SAY the kites" in l.text for l in f.lines), "the one that waits", 5)
            p.rest(0.5)
            here, there = ({"sent": ink(x, "WORK 14"), "waits": ink(x, "SAY the kites are up")} for x in (p, q))
            print(here, there, flush=True)
            expect(here["sent"] and here["waits"] and here["waits"] != here["sent"], f"what waits is drawn as what's sent: {here}")
            expect(here == there, f"drawn {here}, on a computer {there}")
            p.until(lambda f: ink(p, "SAY the kites are up") == here["sent"], "it sent by itself", 30)
            p.until(lambda f: not p.is_working(f), "its end", 20)
        with each("P353-1 permission"):
            send(p, h, "ASKSCRIPT")
            words = lambda x: [said(c) for c in sorted((c for c in x.now.controls if re.match(r"(Always )?[Aa]llow|Deny|Reject", said(c) or "")), key=lambda c: (round(c.rect.y), c.rect.x))]
            for x in (p, q):
                x.until(lambda f: f.find("=Allow"), "its card", 10)
                x.settle(0.5, 6)
            print(words(p), words(q), flush=True)
            expect(len(words(p)) >= 3 and sorted(words(p)) == sorted(words(q)), f"it's asked {words(p)}, on a computer {words(q)}")
            h.tap(p.now.find("=Allow"))
            p.until(lambda f: f.has("Done, one file."), "it goes on", 10)
    finally:
        q.quit()
    each.end()


@finger("5-99", s=60, light=False)
def bar_keeps_still(p):
    "A tap on a page of the bar at a phone's foot leaves the bar where it is while the page's name is all in sight, and moves it just enough for one that's cut off"
    h = Finger(p)
    h.open("Juniper")
    p.settle(0.4, 6)
    bar = lambda f: sorted((c for c in f.controls if c.rect.y > 780 and c.rect.h > 30 and 30 < c.rect.w < 200 and said(c)), key=lambda c: c.rect.x)
    # (a name's own column, whether its end is cut or not)
    at = lambda f: {said(c): (c.rect.x, c.rect.right) for c in bar(f)}
    wide = lambda f: max(c.rect.w for c in bar(f))
    whole = lambda f: [n for n, (a, b) in at(f).items() if a >= 5 and b <= 385.5 and b - a > wide(f) - 1]
    was, names = at(p.now), whole(p.now)
    expect(len(names) > 3 and len(was) > len(names), f"nothing's cut off in {was}")
    for n in names[1:] + names[:1]:
        h.tap(next(c for c in bar(p.now) if said(c) == n))
        p.settle(0.5, 6)
        now = at(p.now)
        expect(all(abs(now.get(k, (999,))[0] - was[k][0]) < 1 for k in names), f"{n} was all in sight, and the bar went from {was} to {now}")
    cut = next(c for c in bar(p.now) if said(c) not in names and c.rect.x > 195)
    n = said(cut)
    h.tap((min(cut.rect.x + 12, 384), cut.rect.cy))
    p.settle(0.5, 6)
    a, b = at(p.now)[n]
    expect(b - a > wide(p.now) - 1 and abs(b - 384) < 2, f"{n} is at {a}–{b}: it isn't just in sight")


@finger("P583-1", own=True, s=120, light=False)
def antigravity_by_finger(p):
    "On a phone a chat on Antigravity's model has its subscriptions to pick between in ☰, what its last turn used under its box, and Add Subscription offers Antigravity by a sign-in or a folder"
    h, each = Finger(p), Each(p)
    for d in ("agy-own", "agy-quay"):
        (p.rig.root / d).mkdir(exist_ok=True)
        (p.rig.root / d / "made-up-sign-in").write_text("x")
    p.rig.agy()
    p.rest(2)
    with contextlib.closing(p.rig.host()) as w:
        got = w.ask("accounts", what="add", provider="antigravity", name="Quay", home=str(p.rig.root / "agy-quay"))
        expect(any(x["name"] == "Quay" for x in got.get("accounts") or []), f"its host won't have the folder: {json.dumps(got)[:300]}")
        p.until(lambda f: (a := w.ask("accounts", what="list")) and a.get("antigravity_cli") and any(x["name"] == "Quay" for x in a["accounts"]), "its host with both", 20)
    p.see("Water the seedlings", 15, kind="text")
    # (first, as a page has what its host has of these when it joins it, and when they're looked at)
    with each("P583-1 add"):
        opened(p, h, "Settings", lambda f: f.find("=General"))
        h.stroke(300, 820, -200, 0, 200)
        still(p)
        h.tap(p.see("=Subscriptions", 4, inside=Rect(0, 780, 390, 64)))
        p.see("Quay", 10, kind="text")
        h.tap(p.see("Add Subscription", 5, kind="control"))
        p.see("Add a Subscription", 4)
        p.settle(0.4, 5)
        h.tap(p.see("=Antigravity", 4, kind="text", last=True))
        p.see("Add Antigravity account", 5)
        fits(p, "Add Antigravity account")
    for _ in range(4):
        if at_home(p.now) and not p.now.find("Group By"): break
        h.back()
        p.rest(1)
        p.settle(0.4, 5)
    # (Antigravity is Workshop's alone, and while its host was away a new session was Attic's)
    at = Rect(200, 54, 190, 44)
    if not p.now.find("=Workshop", kind="text", inside=at):
        h.tap(p.see("=Attic", 4, kind="text", inside=at))
        p.settle(0.3, 4)
        h.tap(p.see("=Workshop", 4, kind="text"))
        p.until(lambda f: f.find("=Workshop", kind="text", inside=at), "Workshop by New session", 4)
    h.tap(p.see("=" + NEW, kind="text"))
    p.until(lambda f: not at_home(f), "a new session", 5)
    row = Rect(0, 50, 390, 60)
    with each("P583-1 picker"):
        h.tap(p.until(lambda f: next((l for l in f.lines if row.holds(l.rect.cx, l.rect.cy) and re.search("Opus|Sonnet|Haiku|Fable", l.text)), None), "its model", 6))
        p.settle(0.4, 5)
        p.type("neon")
        h.tap(p.see("Neon", 15, kind="text", inside=Rect(0, 90, 390, 700)))
        p.see("Neon", 5, kind="text", inside=row)
        fits(p, "its header")
        # (which it runs under is in ☰, at its end: the header has no room for it)
        opened(p, h, "Account", lambda f: f.find("=Quay", kind="text"))
        h.tap(p.see("=Quay", 5, kind="text"))
        h.menu()
        h.stroke(280, 400, 0, -300, 300)
        still(p)
        has = p.see("=Account", 4, kind="text").rect
        expect(any(l.text.strip() == "Quay" and abs(l.rect.cy - has.cy) < 12 for l in p.now.lines), "☰ doesn't say it's Quay's now")
        h.back()
        p.settle(0.4, 5)
    with each("P583-1 latest context"):
        words = p.fresh("RUN by the quay")
        send(p, h, words)
        p.until(lambda f: not p.is_working(f) and f.find(words, kind="text"), "its end", 25)
        box = p.until(lambda f: next((c for c in f.controls if c.role == "field" and c.rect.y > 500), None), "the box", 5)
        p.until(lambda f: any(re.search(r"\b10 / 100\b", l.text) for l in f.lines if l.rect.cy > box.rect.bottom - 2), "10 of 100 under its box", 6)
        with contextlib.closing(p.rig.host()) as w:
            on = [c for c in w.chats().values() if (c.get("account") or {}).get("name") == "Quay"]
        expect(on and on[0]["model"].startswith("antigravity/"), "it doesn't run under Quay")
    each.end()


@finger("P673-1", own=True, s=120, light=False)
def updated_by_finger(p):
    "Mesh on a phone has Update on the machine that's behind, and Update All; a tap on that, and the one that was behind comes to the newest"
    h = Finger(p)
    p.rig.code()
    p.see("Water the seedlings", 20, kind="text")
    opened(p, h, "Mesh", lambda f: f.find("Restart…"))
    p.until(lambda f: any(re.fullmatch(r"\d+ commits? behind", tidy(l.text)) for l in f.lines), "how far behind", 30)
    p.settle(0.5, 6)
    fits(p, "Mesh")
    one = [c for c in p.now.controls if c.name == "Update"]
    expect(len(one) == 1, f"Update is on {len(one)} machines, one's behind")
    all_ = p.see("=Update All", 4, kind="control")
    h.tap(all_)
    p.until(lambda f: any("Attic couldn't update" in l.text for l in f.lines) or sum(tidy(l.text) == "Newest" for l in f.lines) == 2, "both on the newest, or why Attic won't", 60)


@finger("P699-1", "P713-1", s=80, light=False)
def lists_on_cards(p):
    "Every boxed list on a phone, in Settings, in a dialog and over a chat's side, is one kind of card: a ground of its own with a shadow under it and no ring round it"
    h = Finger(p)
    looks, told = {}, {}

    def seen(what, words):
        """The list a row is in: the smallest ground wider than half the screen that holds it and its next."""
        t = p.see(words, 8, kind="text")
        p.settle(0.5, 6)
        t = p.see(words, 4, kind="text").rect
        on = min((x for x in p.now.raw["fill"] if Rect(*x[:4]).holds(t.cx, t.cy) and x[2] > 250 and x[2] < 388 and 24 < x[3] < 600), key=lambda x: x[2] * x[3], default=None)
        expect(on, f"{what}'s list has no ground")
        looks[what] = (on[8], *edge(p, Rect(*on[:4])))
        told[what] = list(COL)
    from checks.phone import pages_bar
    opened(p, h, "Settings", lambda f: len(pages_bar(f)) > 4)
    h.tap(next(c for c in pages_bar(p.now) if said(c) == "General"))
    seen("Settings", "Full-width text")
    h.back()
    p.settle(0.4, 5)
    if not at_home(p.now): h.list()
    opened(p, h, "Mesh", lambda f: f.find("Restart…"))
    seen("Mesh", "Daemon")
    print(looks, flush=True)
    for what, (ground, ring, under, page) in looks.items():
        expect(ring <= 8, f"{what}'s list has a ring round it, {ring} off its ground: {told[what]}")
        expect(under > 2, f"{what}'s list has no shadow under it: {told[what]}")
    expect(len({x[0] for x in looks.values()}) == 1, f"they're drawn {looks}")



@finger("P846-2", own=True, s=70, light=False)
def meta_rotated_by_finger(p):
    "Rotate at the foot of Meta's page on a phone begins a new conversation, and its host still has the one before"
    h = Finger(p)
    h.list()
    h.tap(p.see("=Meta", kind="text"))
    turn = p.see("=Rotate", 6)
    expect(turn.rect.y > 740, f"Rotate isn't at the foot: {turn.rect}")

    # (its host's files: a conversation each)
    told = lambda words: [x.stem for x in (p.rig.root / "claude/projects").glob("*/*.jsonl") if words in x.read_text()]
    first = p.fresh("how is the wick")
    send(p, h, first)
    p.see("The short answer is", 15)
    p.until(lambda f: not p.is_working(f), "the turn's end", 12)
    still(p)
    h.tap(p.see("=Rotate", 4))
    p.gone(first, 5)
    second = p.fresh("and the oil")
    send(p, h, second)
    p.see("The short answer is", 15)
    p.until(lambda f: not p.is_working(f), "the turn's end", 12)
    expect(first not in p.now.all, "the one before is still on the page")
    a, b = told(first), told(second)
    expect(len(a) == 1 and len(b) == 1 and a != b, f"its host has the first in {a}, the second in {b}")


@finger("4-76", own=True, s=90)
def forward_while_away(p):
    "On a phone, a note to a Bot whose host goes away stays in Forward for another try"
    from checks.proven import attic_lost, attic_back
    from checks.inbox import willow_told
    h = Finger(p)
    title, ask, _ = raise_(p)
    in_inbox(p, h, title)
    h.tap("Forward…")
    h.tap(p.see("Search Bots", role="field"))
    p.type("Willow")
    p.settle(0.3, 5)
    h.tap(p.see("=Willow", kind="text", last=True))
    h.tap(p.see("Add a message", role="field"))
    note = p.fresh("Bring the lamps")
    p.type(note)
    p.see(note)
    attic_lost(p)
    try:
        p.rest(4)
        h.tap(p.see("=Forward", kind="control"))
        p.rest(0.8)
        expect(any(c.role == "field" and note in str(c.value) for c in p.now.controls), "the unsent note disappeared")
    finally:
        attic_back(p)
    p.rest(5)
    h.tap(p.see("=Forward", kind="control"))
    willow_told(p, ask, title, note)


@finger("6-185", own=True, s=90)
def phone_reply_cut(p):
    "An answer sent offline stays visible and goes once when the connection returns, without another tap"
    from checks.phone import cut, mend
    from checks.inbox import said_once
    h = Finger(p)
    title, ask, _ = raise_(p)
    in_inbox(p, h, title)
    h.tap(p.see("Answer this in words", role="field"))
    p.type("Before")
    cut(p)
    try:
        p.rest(2)
        p.type(" and after")
        words = p.see("Before and after", kind="text")
        send = next(c for c in p.now.controls if c.role == "button" and c.rect.x > 320 and abs(c.rect.cy - words.rect.cy) < 12)
        h.tap(send)
        p.rest(1)
        p.shot(f"ask-offline-{p.name}.png")
        p.see("Before and after")
        expect(not any(c.role == "field" and "Before and after" in str(c.value) for c in p.now.controls),
               "Send left the offline answer in the field")
    finally:
        mend(p)
    said_once(p, ask, "Before and after", 30)


@finger("3-73", own=True, s=80)
def phone_task_switch(p):
    "A task can be opened, changed and returned to on a phone over a slow link"
    from checks.tasks import made
    h = Finger(p)
    h.open("Juniper")
    p.key_of_chat = "juniper"
    name = made(p)
    p.rig.link("near", "slow")
    try:
        side(p, h, "=Tasks")
        h.tap(p.see(name, 10, kind="text"))
        p.see("Triggers", 8)
        p.settle(0.4, 5)
        fits(p, "the task")
        p.shot(f"task-phone-{p.name}.png")
        h.tap(p.see("Notify on failure", kind="control"))
        with contextlib.closing(p.rig.host()) as host:
            def saved(f):
                return any(t["name"] == name and t.get("notify_failure") is False
                           for t in host.ask("tasks", session=p.rig.ids["juniper"])["tasks"])
            p.until(saved, "the switch saved", 10)
        h.back()
        p.until(lambda f: f.has(name) and not f.has("Triggers"), "back to the task list", 6)
    finally:
        p.rig.link("near", "ok")


@finger("5-76", own=True, s=90)
def notebook_offline(p):
    "An edit made in Memory during a cut stays on the page and reaches the Bot once after reconnecting"
    from checks.memory import on_disk
    from checks.phone import cut, mend
    h = Finger(p)
    h.open("Juniper")
    side(p, h, "=Memory")
    p.see("I look after the lamps", 8, kind="text")
    p.settle(0.4, 5)
    h.tap(p.see("I look after the lamps", kind="text"))
    p.key("end")
    cut(p)
    words = p.fresh("Trim them")
    try:
        p.rest(2)
        p.type(" " + words)
        p.rest(2)
        p.see(words)
        p.shot(f"notebook-offline-{p.name}.png")
    finally:
        mend(p)
    on_disk(p, lambda t: t.count(words) == 1, "the offline change didn't reach the notebook once", 25)
    p.see(words)


@finger(own=True, s=90)
def ask_rotated(p):
    "An opened ask keeps its reply visible with the keyboard up, sideways and back at double text size"
    from checks.settings import another_writes
    h = Finger(p)
    title, ask, _ = raise_(p)
    in_inbox(p, h, title)
    h.tap(p.see(title, 5, kind="text", inside=Rect(0, 190, 390, 500)))
    p.until(lambda f: not f.find("Search the Inbox", role="field"), "its own page", 5)
    another_writes(p, {"text_scale": 2.0})
    p.rest(1)
    h.tap(p.see("Answer this in words", role="field"))
    p.type("Both lamps")
    for w, height in ((390, 440), (844, 390), (390, 844)):
        p.resize(w, height)
        p.rest(0.7)
        p.shot(f"ask-{w}-{height}-{p.name}.png")
        field = p.until(lambda f: next((c for c in f.controls if c.role == "field" and "Both lamps" in str(c.value)), None), "the unsent reply")
        expect(field.rect.bottom <= height and field.seen.h >= field.rect.h - 1, f"reply clipped at {w} by {height}: {field}")
    h.back()
    p.see("Search the Inbox", 6, role="field")
