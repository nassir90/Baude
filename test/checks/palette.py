"""⌘K, find in a chat, search across every chat."""
import re
from checks import *

COUNT = re.compile(r"^(\d+) of (\d+)(\+?)$")


def opened(p):
    """⌘K, open and with the keys."""
    p.key("cmd+k")
    p.see("out of", 6)
    return p.until(lambda f: (c := f.field) and c.name == "Search" and c, "⌘K's box with the keys", 4)


def is_open(f): return bool(f.find("out of", kind="text"))


def rows(f): return [w.text for w in f.texts if " ago" in w.text or "just now" in w.text]


@check("6-13", web=True, s=90)
def names_typed(p):
    "Every letter typed in ⌘K goes in it, each time it's opened"
    for n in range(4):
        opened(p)
        p.type("repaint")
        p.until(lambda f: any(t.text == "repaint" for t in f.texts), f"all the letters, time {n + 1}", 4)
        p.key("esc")
        p.until(lambda f: not is_open(f), "it closed", 4)
    p.key("cmd+k"); p.see("out of", 6)
    p.key("esc"); p.until(lambda f: not is_open(f), "it closed", 4)
    p.type("back in the box")
    p.until(lambda f: f.find("back in the box", kind="text", inside=p.box.rect), "the keys back in the message box", 4)


@check("6-13", web=True, s=90)
def names_opened(p):
    "⌘K finds a chat by a few letters, and Enter, a press on it and a press beside do what they should"
    opened(p)
    p.type("repaint")
    p.until(lambda f: any("Repaint" in w.text or w.text == "Repaint" for w in f.texts), "the chat", 4)
    p.key("enter")
    p.until(lambda f: not is_open(f), "it closed", 4)
    p.chat_shown("Repaint the hands", 8)
    opened(p)
    before = rows(p.now)
    p.key("pagedown", 4)
    p.until(lambda f: rows(f) and rows(f)[0] != before[0], "others, after page down", 4)
    was = rows(p.now)
    where = [w for w in p.now.texts if " ago" in w.text][5]
    p.scroll(where, 240)
    p.until(lambda f: rows(f) and rows(f)[0] != was[0], "others, after the wheel", 5)
    p.settle(0.3, 5)
    p.press([w for w in p.now.texts if " ago" in w.text][4])
    p.until(lambda f: not is_open(f), "it closed as one was pressed", 5)
    opened(p)
    p.press((8, 400))                   # (in a narrow window it leaves 24 points beside it)
    p.until(lambda f: not is_open(f), "it closed as something beside it was pressed", 5)


@check("6-13", web=True, s=90)
def names_of_folder(p):
    "⌘K lists the files of the open chat's folder once its host has said them, and Settings' pages by name"
    p.go_to("Fix the slow clock")
    opened(p)
    p.type("clock.py")
    p.until(lambda f: any(w.text == "clock.py" and w.rect.y > 84 for w in f.texts), "the file, in the list", 15)
    p.shot("names-folder.png")
    p.key("esc")
    p.until(lambda f: not is_open(f), "it closed", 4)
    opened(p)
    p.type("subscriptions")
    p.rest(0.3)
    p.key("enter")
    p.until(lambda f: not is_open(f) and f.find("Add Subscription"), "Settings on that page", 6)


def to_chat(p, title):
    """Opens it by its name."""
    opened(p)
    p.type(title)
    p.until(lambda f: any(title in line.text for line in f.lines) if hasattr(f.lines[0], "text") else f.has(title), title, 6)
    p.key("enter")
    p.until(lambda f: not is_open(f), "it closed", 10)
    p.chat_shown(title, 10)
    p.until(lambda f: f.words(p.pane), "its text", 10)
    p.settle(0.3, 6)


def find(p, words):
    p.key("cmd+f")
    p.until(lambda f: (c := f.field) and c.name == "Find in chat" and c, "find's box with the keys", 5)
    p.type(words)


def count(p, want=None, s=8):
    def said(f):
        for w in f.texts:
            m = COUNT.match(w.text.strip())
            if m and not m[3] and (want is None or int(m[1]) == want):
                return int(m[1]), int(m[2])
    return p.until(said, f"a count{f' at {want}' if want else ''}", s)


@check("1-48", "6-85", "7-27", web=True, s=90)
def find_in_chat(p):
    "⌘F counts, steps on and back and round, and gives the keys back"
    to_chat(p, "Fix the slow clock")
    find(p, "the")
    p.settle(0.4, 6)                            # (it counts as it's typed: "t" is in there more often)
    at, of = count(p)
    expect(of > 2, f"only {of} found")
    p.key("enter"); after = at % of + 1; count(p, after)
    p.key("shift+enter"); count(p, at)
    p.press("Next match"); count(p, after)
    p.press("Previous match"); count(p, at)
    buttons = [p.now.find(n, kind="control").rect for n in ("Previous match", "Next match", "Close")]
    expect(len({(b.w, b.h, b.y) for b in buttons}) == 1, f"the buttons differ: {[str(b) for b in buttons]}")
    p.key("esc")
    p.until(lambda f: not f.find("Find in chat"), "the bar gone", 4)
    p.type("and on")
    p.until(lambda f: f.find("and on", kind="text", inside=p.box.rect), "the keys back in the message box", 4)


@check("1-48", web=True, s=90)
def find_in_folds(p):
    "Find finds what's folded in a call, given or come back, and opens it only while it's looked for"
    to_chat(p, "One of every tool")
    for words in ("oil.plot()", "KillShell came back"):
        expect(not p.now.find(words, kind="text", inside=p.pane), f"{words} was in sight already")
        find(p, words)
        count(p)
        p.until(lambda f: f.find(words, kind="text", inside=p.pane), f"{words}, in sight", 6)
        p.key("backspace", len(words))
        p.until(lambda f: not f.find(words, kind="text", inside=p.pane), f"{words}, folded again", 6)
        p.key("esc")
        p.until(lambda f: not f.find("Find in chat"), "the bar gone", 4)


@check(ways=(DARK,), web=True, s=60)
def find_any_letters(p):
    "Find minds no capitals in any alphabet: ÉDITH finds Édith, ΛΑΜΠΑ λαμπα"
    to_chat(p, p.spare())
    p.say("Édith keeps the λαμπα lit.")
    p.done()
    for words in ("éDITH KEEPS", "ΛΑΜΠΑ LIT"):
        find(p, words)
        count(p)
        p.key("esc")
        p.until(lambda f: not f.find("Find in chat"), "the bar gone", 4)


@check("1-48", web=True, s=90)
def find_in_long(p):
    "In a chat of ten thousand turns the match it's at stays the one it's at as older ones are read in"
    to_chat(p, "Ten thousand turns")
    find(p, "lamp")
    said = lambda f: next((m for w in f.texts if (m := COUNT.match(w.text.strip()))), None)
    p.until(said, "a count", 15)
    p.settle(0.4, 6)
    m = said(p.now)
    left = int(m[2]) - int(m[1])
    for n in range(4):
        p.key("shift+enter")
        p.until(lambda f: (c := said(f)) and int(c[2]) - int(c[1]) == left + n + 1, f"{n + 1} further from the end", 8)


def searching(p, words):
    p.key("cmd+shift+f")
    p.until(lambda f: (c := f.field) and c.name == "Type to search all chats" and c, "the search's box with the keys", 6)
    p.type(words)
    return p.until(lambda f: next((w for w in f.texts if re.match(r"\d+ found$", w.text)), None), "hits", 20)


@check("6-176", "7-58", web=True, s=90)
def search_all(p):
    "The search across chats lists hits with their chats, and Enter opens the chat at the words, found"
    searching(p, "lamp oil")
    p.key("down", 2)
    p.key("enter")
    p.until(lambda f: not f.find("Bots only"), "it closed as one was opened", 6)
    p.until(lambda f: (c := f.field) and c.name == "Find in chat", "find open there", 15)
    p.until(lambda f: any(COUNT.match(w.text.strip()) for w in f.texts), "a count", 20)
    p.until(lambda f: f.find("lamp oil", inside=p.pane), "the words in sight", 10)


@check("7-58", web=True, s=90)
def search_folded(p):
    "A hit that's in something folded opens its chat, never read before, with that unfolded and the words found"
    searching(p, "injected clock")
    p.key("enter")
    p.until(lambda f: (c := f.field) and c.name == "Find in chat", "find open there", 15)
    p.until(lambda f: any(re.match(r"\d+ of \d+$", w.text.strip()) for w in f.texts), "a count", 12)
    p.until(lambda f: "injected clock" in f.words(p.pane), "the words in sight", 6)


@check("6-177", "7-60", web=True, s=90)
def search_narrowed(p):
    "Pills narrow the search without typing again, and give it back"
    searching(p, "lamp oil")
    said = lambda f: next((w.text for w in f.texts if re.match(r"\d+ found$", w.text)), None)
    all_ = said(p.now)
    p.press("Bots only")
    p.until(lambda f: said(f) not in (None, all_), "fewer, Bots' only", 15)
    p.press("Bots only")
    p.until(lambda f: said(f) == all_, "all of them back", 15)


@check("5-72", "B-106", "B-107", "B-109", "P220-1", own=True, s=120, web=True)
def names_lead(p):
    "⌘K: dots go round while the folder's names come, its count is said; a file opens there, a branch in Git's history, a cluster in Kubernetes"
    from checks.signal import repository, CLOCK
    repository(p.rig, slow=True)
    p.go_to(CLOCK)
    opened(p)
    # (beside the count, not a list's in the chat behind)
    dots = lambda f: (n := f.find("out of", kind="text")) and any(re.fullmatch("•{1,3}", t.text) and abs(t.rect.cy - n.rect.cy) < 12 for t in f.texts)
    p.until(dots, "dots while names come", 6)
    (p.rig.root / "slow").unlink()
    p.until(lambda f: not dots(f), "no dots once they're there", 30)
    expect(re.search(r"\d+ out of \d+", p.now.all), "no count")
    def pick(typed, want):
        p.type(typed)
        p.until(lambda f: any(w.text == want and w.rect.y > 84 for w in f.texts), want + ", in the list", 10)
        p.rest(0.2)
        p.key("enter")
        p.until(lambda f: not is_open(f), "it closed", 5)
    pick("wall-colour", "wall-colour")
    side = Rect(p.pane.x, 0, p.now.size[0], p.now.size[1])
    p.until(lambda f: f.find("The wall is green", inside=side), "that branch's history", 15)
    p.shot("names-branch.png")
    opened(p)
    pick("wind.py", "wind.py")
    p.see("MAX_TURNS = 24", 10)
    opened(p)
    pick("fogbound", "fogbound")
    p.until(lambda f: f.find("fogbound", kind="text") and f.find("Kubernetes"), "Kubernetes at that cluster", 25)
    p.shot("names-cluster.png")


@check("6-178", own=True, s=60, ways=(DARK,))
def models_by_family(p):
    "The header's model list has the keys in its search, the models under their family, a tick on the chat's, and narrows as words come; the button's logo is the family's of what's picked"
    p.mine()
    p.press(p.any("=Model", "Model", "Opus 5.6", "Opus"))
    f = p.until(lambda f: f.find("Search models"), "the models", 4) and p.now
    p.settle(0.4, 4)
    p.shot("models-by-family.png")
    expect(p.now.field and "Search models" in (p.now.field.name or ""), "its search hasn't the keys")
    many = [l.text for l in p.now.lines]
    expect("Claude" in " ".join(many), f"no family over them: {many[:30]}")
    p.type("haiku")
    p.until(lambda f: f.find("Haiku 4.5", kind="text") and not f.find("Sonnet 5.5", kind="text"), "only Haiku", 4)
    p.key("backspace", 5)
    p.until(lambda f: f.find("Sonnet 5.5", kind="text"), "all of them again", 4)


UNITS = dict(s=1, m=60, h=3600, d=86400)


def ages(f):
    """How long ago the rows of ⌘K's chats were touched, down the list, in seconds."""
    out = []
    for t in sorted((t for t in f.texts if not t.icon), key=lambda t: t.rect.y):
        m = re.search(r"(?:^|[^\w])(\d+) ?([smhd])\w* ago$", t.text)
        if m or t.text.endswith(("just now", "Just now")): out.append(int(m[1]) * UNITS[m[2]] if m else 0)
    return out


@check("2-52", "6-174", "6-175", web=True, own=True, s=90)
def names_newest(p):
    "⌘K lists the chats touched last first, in order of time; words typed in any order narrow it with each key, the best first, and Escape gives the box its keys"
    title = p.spare()
    p.go_to(title)
    p.say("WORK 2")
    p.show("All done.", 25)
    p.done()
    # (the host tells its list a moment after: ⌘K has it once the left bar has)
    p.until(lambda f: (a := f.find(title, inside=p.side)) and (b := f.find("Fix the slow clock", inside=p.side)) and a.rect.y < b.rect.y, "it above what was used hours ago in the left bar", 20)
    opened(p)
    p.settle(0.3, 6)
    p.shot("names-newest.png")
    was = ages(p.now)
    expect(len(was) > 5, f"only {len(was)} rows say when")
    expect(was == sorted(was), f"not in order of time: {was}")
    lines = [l.text for l in sorted(p.now.lines, key=lambda l: l.rect.y) if " ago" in l.text or "ust now" in l.text]
    # (one at work all the time is as new)
    expect(any(title in l for l in lines[:was.count(0)]), f"{title!r} isn't among the newest: {lines[:4]}")
    left = lambda f: next((int(m[1].replace(",", "")) for l in f.lines if (m := re.search(r"([\d,]+) out of", l.text))), None)
    p.key("esc")
    p.until(lambda f: not is_open(f), "it closed", 4)
    opened(p)
    p.settle(0.3, 6)
    counts = [left(p.now)]
    for word in ("hands", " repa"):
        for c in word:
            p.type(c)
        p.settle(0.3, 6)
        counts.append(left(p.now))
    expect(None not in counts and counts[0] > counts[1] >= counts[2] >= 1, f"out of all it left {counts}")
    first = min((l for l in p.now.lines if "Repaint the hands" in l.text), key=lambda l: l.rect.y, default=None)
    expect(first, "“hands repa” doesn't find Repaint the hands")
    p.shot("names-two-words.png")
    p.key("esc")
    p.until(lambda f: not is_open(f), "it closed", 4)
    p.type("back in the box")
    p.until(lambda f: f.find("back in the box", kind="text", inside=p.box.rect), "the keys back in the message box", 4)


@check("7-61", web=True, own=True, s=120)
def search_hosts(p):
    "A search across chats finds them on every machine, its hits narrowed to one by its pill, each with its host's name before it: 'local' for this one, or its name on a page"
    searching(p, "the")
    p.settle(0.5, 10)
    p.shot("search-hosts.png")
    here = "local" if isinstance(p, Desktop) else "Workshop"
    box = p.now.field.rect
    # (between its own pills and its count: both have the hosts' names beyond them)
    foot = next(t for t in p.now.texts if re.match(r"\d+ found$", t.text)).rect.y
    under = Rect(box.x, box.bottom + 45, box.w, foot - box.bottom - 45)
    pills = lambda f: {t.text for t in f.texts if t.text in (here, "Attic") and under.holds(t.rect.x, t.rect.cy)}
    # (the newest sixty may all be one machine's: each is asked for by its own pill)
    for name in ("Attic", here):
        pill = next(t.rect for t in p.now.texts if t.text == name and box.bottom + 5 < t.rect.y and t.rect.bottom < box.bottom + 40)
        p.press(pill)
        p.until(lambda f: pills(f) == {name}, f"only {name}'s hits, each with its name", 20)
        p.press(pill)
        p.settle(0.4, 10)


@check(ways=BOTH, web=True)
def names_folder_tip(p):
    "The dim line in ⌘K shows the full folder on hover"
    h = p.rig.host()
    try:
        folder = h.chats()[p.rig.ids["scratch"]]["cwd"]
    finally:
        h.close()
    opened(p)
    p.type("repaint")
    p.until(lambda f: f.find("1 out of", kind="text") and rows(f), "the matching chat", 6)
    p.settle(0.3, 5)
    about = next(t for t in p.now.texts if "ago" in t.text and "clock" in t.text)
    p.shot(f"names-before-{p.light}.png")
    p.hover(about)
    p.cursor("hand", 3)
    p.rest(1.5)
    p.shot(f"names-over-{p.light}.png")
    p.see("/".join(folder.split("/")[-2:]), 3, kind="text", inside=Rect(0, about.rect.y - 80, p.now.size[0], 160))


@check("P501-1", own=True, s=90)
def host_pill_one(p):
    "A host's name in a pill is the same small one everywhere: as tall, in the same letters of the same size, and its corners as square, under the message box, in a search, by what's running and by a subscription"
    from .inbox import tell, inbox, reach, right
    from .accounts import subscriptions
    seen = {}
    def take(where, inside, names=("local", "Attic", "Workshop")):
        p.settle(0.3, 6)
        p.move((p.edge + 30, 12)); p.rest(0.2)
        f, get = p.now, p.pixels()
        found = []
        for t in f.texts:
            if t.text not in names or not inside.holds(t.rect.cx, t.rect.cy): continue
            box = min((Rect(*x[:4]) for x in f.raw["fill"] if Rect(*x[:4]).holds(t.rect.cx, t.rect.cy) and x[2] < t.rect.w + 30 and x[3] < 30 and x[8][6:] != "00"), key=lambda r: r.w * r.h, default=None)
            if box is None: continue
            # (how far along its top edge its own colour begins; it may stand on a half of a pixel)
            apart = lambda a, b: sum(abs(x - y) for x, y in zip(a, b))
            top = next(box.y + d for d in (0.25, 0.75, 1.25) if apart(get(box.x + box.w / 2, box.y + d), get(box.x - 2, box.y + d)) > 12)
            middle = get(box.x + box.w / 2, top)
            inset = next(i / 2 for i in range(20) if sum(abs(a - b) for a, b in zip(get(box.x + 0.25 + i / 2, top), middle)) <= 6)
            found.append((round(box.h * 2) / 2, round(t.size, 1), t.face, inset))
        p.shot(f"host-pill-{where.split()[-1]}.png")
        expect(found, f"no host in a pill {where}")
        seen[where] = found[0]
    for c in ("Juniper", "Fern", "Moss", "Order bulbs for spring"): tell(p, c, "STEPS 200 0.5")
    take("under the box", Rect(p.edge, p.box.rect.bottom, 4000, 200))
    searching(p, "the")
    field = p.now.field.rect
    take("in a search", Rect(field.x, field.bottom + 45, field.w, 400))
    p.key("esc"); p.rest(0.4)
    inbox(p)
    reach(p, "Order bulbs", kind="text")
    p.rest(1)
    take("by what's running", right(p))
    p.go_to(p.spare())                          # (what's behind the dialog is drawn too: nothing with a host's name)
    subscriptions(p)
    p.press(p.see("=Provider", 4)); p.rest(0.4)
    p.press("Hosts: local")                     # (a row says its host where there's more than one)
    box = p.see("Search hosts", 3).rect
    p.press(p.see("=Attic", 3, kind="text", inside=Rect(box.x - 40, box.bottom, 320, 240)), mods="shift")
    p.key("esc"); p.gone("Search hosts", 3); p.settle(0.4, 5)
    dialog = p.see("Group By", 3).rect
    take("by a subscription", Rect(dialog.x, dialog.bottom + 10, 800, 450))    # (under the dialog the message box's own is drawn)
    first = seen["under the box"]
    expect(all(x[:3] == first[:3] and abs(x[3] - first[3]) <= 1 for x in seen.values()), f"(tall, letters, face, corners) {seen}")
