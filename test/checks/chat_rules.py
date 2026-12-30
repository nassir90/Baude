"""The owner's rules about the chat those no other check proves."""
import contextlib, os, pathlib, time
import difflib, json
import re
from . import *
from .chat import on_codex
from .inbox import inbox, raise_
from .reading import line_of, through

HEAD = lambda p: Rect(p.edge, 0, 2000, 48)
RED = lambda ink: int(ink[0:2], 16) - max(int(ink[2:4], 16), int(ink[4:6], 16)) > 60


def after(p, sent):
    """The chat's lines under the person's own message `sent`."""
    lines = p.read()
    at = max((l.rect.bottom for l in lines if tidy(l.text).startswith(sent)), default=0)
    return [l for l in lines if l.rect.y > at]


def answered(p, words, s=20):
    """Says it and waits for the turn's end; what came under it."""
    p.say(words)
    p.until(p.is_working, "working", 8)
    p.done(s)
    p.settle(0.4, 4)
    return after(p, words.split("\n")[-1])


def over_there(p, key):
    """Its turn's over with its host too: the app shows an answer a moment before."""
    p.until(lambda f: p.rig.host("workshop").chats()[p.rig.ids[key]].get("state") == "idle", "its turn over with its host", 10)


def turned_over(p, title):
    """Another chat and back."""
    p.go_to(p.spare())
    p.go_to(title)


@check("1-27", web=True)
def api_error(p):
    "An API error is the red of a failed call, begins where a card's words do, and API Error is bold in it; opened again too"
    title = p.mine()
    p.say("SHELL ls /nowhere/at/all\nFAIL")
    p.show("API Error", 12)
    p.done()
    for again in (False, True):
        if again:
            turned_over(p, title)
        p.settle(0.4, 4)
        lines = p.read()
        error = next(l for l in reversed(lines) if l.text.startswith("API Error"))
        card = next(l for l in reversed(lines) if tidy(l.text).startswith("Bash") and l.rect.y < error.rect.y)
        first, rest = error.words[0], error.words[1]
        when = " when opened again" if again else ""
        expect(RED(first.ink) and first.ink == rest.ink == card.words[0].ink, f"the error is {first.ink}, the call {card.words[0].ink}{when}")
        expect(abs(first.rect.x - card.words[0].rect.x) < 0.6, f"the error begins at {first.rect.x}, the card at {card.words[0].rect.x}{when}")
        expect(tidy(first.text) == "API Error" and first.face == card.words[0].face != rest.face, f"{first.text!r} is in face {first.face}, the rest in {rest.face}{when}")


@check("1-38", web=True)
def stopped_while_refused(p):
    "Stopped while the model refuses: one quiet line, no error beside it, and the next message is answered; opened again too"
    title = p.mine()
    p.say("RETRY")
    p.until(lambda f: "529" in f.words(), "that it's refused", 8)
    p.press(p.box)
    p.key("esc")
    p.done(6)
    p.rest(0.6)
    for again in (False, True):
        if again:
            turned_over(p, title)
        said = " ".join(l.text for l in after(p, "RETRY"))
        expect(said.count("Interrupted") == 1, f"it says {said!r}")
        expect(not re.search(r"ended with|aborted|error|529", said, re.I), f"it says {said!r}")
    p.say(p.fresh("and then"))
    p.show("The short answer is", 12)


@check("1-42", web=True)
def picture_by_its_path(p):
    "A picture's path over it is the link that opens it; nothing lies on the picture, and pressing that opens it large"
    p.go_to("Files by their names")
    p.settle(0.4, 5)
    pics = lambda f: [Rect(*x[4:8]) for x in f.raw["pic"] if p.pane.holds(x[4] + x[6] / 2, x[5] + x[7] / 2) and x[7] > 60]
    pic = p.until(pics, "the picture", 6)[-1]
    path = p.until(lambda f: next((l for l in p.read(f) if "docs/tower.png" in l.text and l.rect.bottom <= pic.y + 2 and pic.y - l.rect.bottom < 40), None), "its path over it", 3)
    word = next(w for w in path.words if "tower.png" in w.text)
    on = [c for c in p.now.controls if c.role == "button" and pic.holds(c.rect.cx, c.rect.cy) and c.rect.w < pic.w - 4]
    p.hover((pic.right - 12, pic.y + 12))
    p.rest(0.4)
    p.shot(f"picture-path-{p.name}.png")
    on += [c for c in p.now.controls if c.role == "button" and pic.holds(c.rect.cx, c.rect.cy) and c.rect.w < pic.w - 4]
    icons_on = [w.icon for w in p.now.texts if w.icon and pic.holds(w.rect.cx, w.rect.cy)]
    expect(not on and not icons_on, f"on the picture there's {[c.name for c in on]} {icons_on}")
    p.hover((word.rect.x + 20, word.rect.cy))
    p.cursor("hand")
    p.press((word.rect.x + 20, word.rect.cy))
    p.rest(0.8)
    if hasattr(p, "opened") and isinstance(p, Desktop):
        expect(any("tower.png" in str(o) for o in p.opened()), f"it asked to open {p.opened()}")
        p.press((pic.cx, pic.cy))
        p.need("Close (Esc)", 4)


@check("1-52", web=True, own=True, s=70)
def meter_fills(p):
    "The context's count grows while a turn reads, before it ends"
    p.mine()
    count = lambda f: next((float(m[1]) for l in f.lines for m in [re.match(r"([\d.]+)k / ", tidy(l.text))] if m), 0)
    p.say("READS 8")
    p.until(p.is_working, "working", 8)
    seen = []
    def look(f):
        if p.is_working(f) and count(f) and (not seen or seen[-1] != count(f)):
            seen.append(count(f))
        return not p.is_working(f)
    p.until(look, "its end", 25)
    up = seen[1:] if len(seen) > 1 and seen[1] < seen[0] else seen      # (what the chat held before is another agent's count)
    expect(len(up) >= 4 and up == sorted(up) and up[-1] > up[0] + 20, f"while it worked it said {seen}")


@check("2-11", web=True)
def new_session_writes_nothing(p):
    "A new session on another host leaves nothing in the chat that was open"
    title = p.mine()
    chat = p.rig.ids[p.key_of_chat]
    said = [l.text for l in p.read()]
    kept = len(p.rig.said(p.key_of_chat))
    for host in ("Attic", "local" if isinstance(p, Desktop) else "Workshop"):
        p.press(p.until(lambda f: next((c for c in f.controls if Rect(0, 0, 250, 90).holds(c.rect.cx, c.rect.cy) and c.rect.x > 120 and c.rect.y > 46), None), "the host's button"))
        p.press(p.need("=" + host, 3, kind="text", inside=Rect(0, 90, 500, 400)))
        p.rest(0.4)
        p.press(p.any("=New session", "New session"))
        p.rest(0.6)
        p.go_to(title)
        now = [l.text for l in p.read()]
        expect(now == said, f"it says {[l for l in now if l not in said]}")
    expect(len(p.rig.said(p.key_of_chat)) == kept, "its transcript has grown")


@check("2-13", web=True)
def archived_then_back(p):
    "An archived chat has no box and nothing to say why; back from the archive it's written in again, but one that was read-only stays so"
    title = p.mine()
    chat = p.rig.ids[p.key_of_chat]
    box = lambda f: any(c.role == "field" and c.name == "Message" for c in f.controls)
    words = lambda: [l.text for l in p.read(inside=Rect(p.edge, 48, 2000, 2000))]
    h = p.rig.host()
    h.ask("archive", session=chat)
    p.until(lambda f: not box(f), "the box gone", 5)
    p.rest(0.4)
    expect(not any("rchive" in w or "ead-only" in w or "read only" in w for w in words()), f"it's explained: {words()[-3:]}")
    h.ask("unarchive", session=chat)
    p.until(box, "the box back", 5)
    said = p.fresh("back again")
    p.say(said)
    p.until(lambda f: p.host_has(said) == 1, "it with its host", 12)
    p.done()
    def readonly():
        p.press(p.any("=Menu", "open-menu"))
        return p.until(lambda f: next((l for l in f.lines if l.text.strip().startswith("Read-only")), None), "Read-only in the menu", 3)
    r = readonly()
    p.press((r.rect.cx, r.rect.cy))
    p.key("esc") if p.now.find("Read-only", kind="text") else None
    p.until(lambda f: not box(f), "the box gone as it's read-only", 4)
    h.ask("archive", session=chat)
    p.rest(0.8)
    h.ask("unarchive", session=chat)
    p.rest(1.2)
    expect(not box(p.now), "it can be written in, though it was read-only before")
    r = readonly()
    p.press((r.rect.cx, r.rect.cy))
    p.until(box, "the box once it isn't read-only", 4)


@check("2-23", web=True)
def compacted_once(p):
    "A compaction is said as it runs, with a mark that moves, then in one line in the middle with its tokens and how long it took; opened again it's there once"
    title = p.mine()
    p.say("COMPACT")
    line = p.see("Compacting the conversation", 6, inside=p.pane, last=True)
    near = Rect(p.pane.x, line.rect.y - 6, p.pane.w, line.rect.h + 12)
    first = p.pixels()
    p.rest(0.37)
    then = p.pixels()
    x0, x1 = int(line.rect.x) - 40, int(line.rect.right) + 40
    moved = sum(first(x, y) != then(x, y) for x in range(x0, x1) for y in range(int(near.y), int(near.bottom)))
    expect(moved > 4, "nothing by it moves")
    p.done()
    p.settle(0.4, 4)
    for again in (False, True):
        if again:
            turned_over(p, title)
        said = [l for l in after(p, "COMPACT") if re.search(r"ompact", l.text)]
        expect(len(said) == 1, f"it's said by {[l.text for l in said]}{' when opened again' if again else ''}")
        l = said[0]
        expect(re.search(r"/compact.*167k.*→.*18k.*1(\.2)? ?s", tidy(l.text)), f"it says {l.text!r}")
        mid = (p.pane.x + p.pane.right) / 2
        expect(abs(l.rect.cx - mid) < 12, f"its middle is at {l.rect.cx:.0f}, the chat's at {mid:.0f}")


@check("2-26", own=True, web=True, s=60)
def pushed_shown(p):
    "A commit and a push are quiet lines, each with Show in Git, and a push's opens the Git page at its branch; no event's own name shows"
    p.go_to("One of every tool")
    p.say("COMMITTED PUSHED")
    p.show("Pushed main", 12)
    p.done()
    p.settle(0.4, 4)
    for words in ("Committed on main", "Pushed main"):
        l = next(l for l in reversed(p.read()) if l.text.startswith(words))
        expect("Show in Git" in whole(p, l), f"by {words} is {whole(p, l)!r}")
        expect(l.words[0].size < 12, f"{words} is as large as a reply")
    p.press(p.need("=Show in Git", 3, inside=p.pane, last=True))
    p.until(lambda f: re.search(r"Night 4\d", f.words(Rect(p.box.rect.right + 10, 60, 2000, 2000))), "the branch's commits beside", 8)
    p.go_to("Who said what")
    for f in through(p, 80):
        words = f.words(p.pane)
        expect("[system:" not in words and "vcs_state" not in words and "agents_killed" not in words, f"{words[:200]!r}")


@check("2-29", web=True, s=80)
def buttons_beside(p):
    "The button by a message is as far from it and level with its last line, whether that's plain, a bullet or a number; queued, all three are too"
    p.mine()
    ends = [("ends plainly", "ends plainly"), ("first\n- a bullet last", "a bullet last"), ("first\n1. a number last", "a number last")]
    def typed(text):
        p.press(p.box)
        for i, part in enumerate(text.split("\n")):
            if i:
                p.key("shift+enter")
                if re.match(r"- |\d\. ", p.box.value.split("\n")[-1]):
                    p.key("backspace")
            p.type(part)
        p.key("cmd+enter")
    def bubble_right(last):
        """The left edge of the bubble a message is in, by its colour."""
        l = max((l for l in p.read() if tidy(l.text).endswith(last)), key=lambda l: l.rect.y)
        return l
    def gap(last, *names):
        l = bubble_right(last)
        p.hover((l.rect.cx, l.rect.cy))
        p.rest(0.4)
        l = bubble_right(last)
        out = []
        for name in names:
            c = p.any(name, inside=Rect(p.edge, l.rect.y - 30, l.rect.x - p.edge + 6, 70))
            fill = p.now.fill(l.rect.cx, l.rect.cy)
            x = l.rect.x
            while p.now.fill(x, l.rect.cy) == fill and x > c.rect.right:
                x -= 0.5
            out.append((round(x - c.rect.right, 1), round(c.rect.cy - l.rect.cy, 1)))
        return out
    sent = []
    for text, last in ends:
        typed(text)
        p.show("The short answer is", 12)
        p.done()
        p.settle(0.3, 3)
        sent.append(gap(last, "Revert"))
    expect(max(a[0][0] for a in sent) - min(a[0][0] for a in sent) <= 1 and all(abs(a[0][1]) <= 1.5 for a in sent), f"from the bubble and off the line: {sent}")
    p.say("SILENT 40")
    p.until(p.is_working, "working", 8)
    queued = []
    for text, last in ends:
        typed(text.replace("last", "queued").replace("plainly", "queued"))
        p.rest(0.5)
    p.shot(f"buttons-beside-{p.name}.png")
    for text, last in ends:
        queued.append(gap(last.replace("last", "queued").replace("plainly", "queued"), "Edit:", "Send now", "Delete this queued message"))
    p.press(p.box)
    p.key("esc")
    for i in range(3):
        xs, ys = [q[i][0] for q in queued], [q[i][1] for q in queued]
        expect(max(xs) - min(xs) <= 1 and max(map(abs, ys)) <= 1.5, f"queued, from the bubble and off the line: {queued}")


@check("3-28", web=False, own=True, s=80)
def resumed_when_started(p):
    "Left and come back to five times as its turn runs, and written in, a chat has no Resumed; once its host was started again, one"
    title, key = p.mine(), p.key_of_chat
    p.say("hello " + p.fresh("there"))
    p.show("The short answer is", 12)
    p.done()
    over_there(p, key)
    count = lambda: sum("Resumed" in l.text for l in p.read())
    p.say("SLOW 150")
    p.until(p.is_working, "working", 8)
    was = count()
    other = p.spare()
    for _ in range(5):
        for t in (other, title):
            p.go(t)
            p.chat_shown(t, 4)
            p.rest(0.4)
        expect(count() <= was, "it says Resumed after coming back")
    p.say(p.fresh("one more thing"))
    p.done(30)
    over_there(p, key)
    p.rest(1)
    expect(not any("Resumed" in l.text for l in after(p, "SLOW 150")), "it says Resumed though its agent never stopped")
    p.rig.bounce("workshop", 1)
    words = p.fresh("after that")
    p.until(lambda f: p.box, "the box", 10)
    p.say(words)
    p.until(lambda f: p.host_has(words, chat=key) == 1, "it with its host", 20)
    p.done(20)
    p.rest(1)
    p.shot(f"resumed-{p.name}.png")
    said = [l.text for l in p.read() if "Resumed" in l.text]
    near = [l for l in p.read() if words in l.text][-1]
    marks = [l for l in p.read() if "Resumed" in l.text and near.rect.y - 80 < l.rect.y < near.rect.bottom + 120]
    expect(len(marks) == 1, f"by the message it says {said}")


@check("5-7", "7-1", own=True, web=True, s=80)
def queued_over_a_restart(p):
    "Its host started again as a turn runs, a message queued behind it is never out of sight, and stands once above its answer"
    title, key = p.mine(), p.key_of_chat
    p.say("hello " + p.fresh("there"))
    p.show("The short answer is", 12)
    p.done()
    over_there(p, key)
    p.say("SLOW 150")
    p.until(p.is_working, "working", 8)
    p.rest(0.6)
    # (its agent takes a moment to write it down: the app reads the chat before that)
    words = p.fresh("TARDY SLOW 40 one more thing")
    p.say(words)
    p.until(lambda f: any(words in l.text for l in p.read()), "it in sight", 4)
    p.rest(0.6)
    p.rig.bounce("workshop", 1)
    gone = 0
    answered = None
    for _ in range(80):
        lines = p.read(inside=p.pane)
        mine = [l for l in lines if words in l.text]
        gone = 0 if mine else gone + 1
        expect(gone < 2, "it's out of sight")
        answered = mine and [l for l in lines if mine[-1].rect.bottom < l.rect.y < p.box.rect.y - 4 and len(l.text) > 12]
        if answered:
            break
        p.rest(0.15)
    p.shot(f"queued-restart-{p.name}.png")
    expect(answered, "no answer came below it")
    p.rest(2)
    p.shot(f"queued-restart-{p.name}.png")
    there = [l.rect.y for l in p.read(inside=p.pane) if words in l.text]
    below = [l for l in p.read(inside=p.pane) if there and there[0] + 20 < l.rect.y < p.box.rect.y - 4]
    expect(len(there) == 1 and below, f"it's there {len(there)} times, with {[l.text for l in below]} below it")


@check("P131-1", own=True, web=True, s=80)
def cut_by_restart(p):
    "A turn its host's restart ends says so at the chat's end, and Continue goes on with it, what's typed staying; one that was over isn't marked"
    title, key = p.mine(), p.key_of_chat
    p.say("hello " + p.fresh("there"))
    p.show("The short answer is", 12)
    p.done()
    over_there(p, key)
    p.rig.bounce("workshop", 1)
    p.until(lambda f: p.box, "the box", 10)
    p.rest(1.5)
    p.lack("Cut short by a restart", 1, inside=p.pane)
    p.say("SILENT 60")
    p.until(p.is_working, "working", 8)
    p.rest(0.6)
    p.rig.bounce("workshop", 1)
    p.show("Cut short by a restart", 15, inside=p.pane)
    p.shot(f"cut-by-restart-{p.name}.png")
    p.press(p.box)
    p.type("a draft")
    p.press("=Continue", inside=p.pane)
    p.show("Continue where you left off", 8, inside=p.pane)
    p.show("The short answer is", 15, inside=p.pane)
    p.lack("Cut short by a restart", 10, inside=p.pane)
    expect(p.now.has("a draft", p.box.rect), "Continue took what was typed")


@check("3-30", web=True, s=60)
def servers_tools_named(p):
    "A server's tool is GitHub / Create pull request on its card, on its permission and in Always allow, and a tool search lists it so"
    p.mine()
    p.say("ASKMCP")
    p.need("=Allow", 8)
    p.settle(0.4, 4)
    said = [tidy(l.text) for l in p.read()]
    expect(any(s.startswith("GitHub / Create pull request") for s in said), "the card isn't named so")
    expect(any("Always allow GitHub / Create pull request" in s for s in said), "Always allow doesn't name it")
    p.press("=Allow")
    p.done()
    p.go_to("One of every tool")
    seen, been = "", set()
    for f in through(p, 60):
        words = f.words(p.pane)
        expect("mcp__" not in words and "select:" not in words, words[max(0, words.find("mcp__"), words.find("select:")) - 20:][:80])
        while True:
            # (two groups may say the same: what's over one tells them apart; one's opened at a time, as what's under it moves)
            lines = p.read(inside=p.pane)
            over = lambda l: max((o for o in lines if o.rect.bottom <= l.rect.y), key=lambda o: o.rect.y, default=l).text
            shut = [l for l in lines if re.match(r"\d+ tool calls", tidy(l.text)) and p.pane.y + 30 < l.rect.y < p.box.rect.y - 30 and (over(l), l.text) not in been]
            if not shut:
                break
            l = shut[0]
            been.add((over(l), l.text))
            p.press((l.rect.x + 8, l.rect.cy))
            for step in (0, 300, -300):
                # (narrow, what it opened may go on below the page)
                if step:
                    p.scroll(p.pane, step)
                p.rest(0.4)
                words = p.now.words(p.pane)
                expect("mcp__" not in words and "select:" not in words, words[max(0, words.find("mcp__"), words.find("select:")) - 20:][:80])
                seen += words
        seen += words
    expect("ToolSearch" in seen or "Tool search" in seen, "the tool search was never in sight")


def whole(p, card):
    """All that a card's line says: `lines` parts it at its buttons."""
    return " ".join(l.text for l in sorted(p.read(), key=lambda l: l.rect.x) if abs(l.rect.cy - card.rect.cy) < 8)


def beside(p, card):
    """The buttons on a card's own line."""
    return [str(c.value or c.name) for c in p.now.controls if c.role == "button" and abs(c.rect.cy - card.rect.cy) < 9 and p.pane.holds(c.rect.cx, c.rect.cy)]


@check("3-33", "3-32", web=True)
def search_as_typed(p):
    "A web search has its words on its line as they were typed, and no Input that repeats them; opened, what it found has links, bold and wrapped lines"
    p.mine()
    answered(p, "WEBQUOTED")
    card = max((l for l in p.read() if tidy(l.text).startswith("WebSearch")), key=lambda l: l.rect.y)
    said = whole(p, card)
    expect('"tower clock" OR "station clock" escapement' in said and "\\" not in said, f"it says {said!r}")
    names = beside(p, card)
    expect("Output" in names and "Input" not in names, f"its buttons are {names}")
    p.press(p.need("=Output", 3, inside=Rect(p.edge, card.rect.cy - 14, 2000, 28)))
    p.rest(0.4)
    p.scroll(p.pane, 300)
    p.until(lambda f: "The station's" in f.words(p.pane), "what it found", 4)
    p.settle(0.3, 3)
    p.shot(f"search-as-typed-{p.name}.png")
    lines = [l for l in p.read() if l.rect.y > next(l.rect.y for l in p.read() if tidy(l.text).startswith("WebSearch") and l.rect.y > 0)]
    found = " ".join(l.text for l in lines)
    expect("**" not in found and "](" not in found, f"it's raw: {found[:200]!r}")
    word = lambda s: next(w for l in lines for w in l.words if s in w.text)
    expect(word("escapement").face != word("A tower").face, "escapement isn't bold")
    expect(len([l for l in lines if l.rect.right < p.pane.right]) >= 3, "its long line isn't wrapped")
    for s, url in (("Encyclopedia", "https://example.com/escapement"), ("The station's", "https://example.com/station")):
        w = word(s)
        p.hover((w.rect.x + 6, w.rect.cy))
        p.cursor("hand")
        if isinstance(p, Desktop):
            p.press((w.rect.x + 6, w.rect.cy))
            p.rest(0.4)
            expect(any(url in str(o) for o in p.opened()), f"{s} opened {p.opened()}")


@check("3-32", web=True)
def said_once(p):
    "An edit's path is on its line and not over its change, with no Output that says it was edited; a failed one says why"
    p.mine()
    p.say("ASKEDIT")
    p.press(p.need("=Allow", 8))
    p.show("Done, one file.", 8)
    p.done()
    p.settle(0.4, 4)
    card = max((l for l in p.read() if tidy(l.text).split(" ")[0] == "Edit"), key=lambda l: l.rect.y)
    expect("clock.py" in whole(p, card), f"its line says {whole(p, card)!r}")
    names = beside(p, card)
    expect("Output" not in names, f"its buttons are {names}")
    if not p.now.has("return FIRST", p.pane):
        p.press(p.need("=Diff", 3, inside=Rect(p.edge, card.rect.cy - 14, 2000, 28)))
        p.rest(0.3)
        p.scroll(p.pane, 400)
    p.until(lambda f: f.has("return FIRST", p.pane), "its change", 3)
    p.settle(0.3, 3)
    lines = after(p, "ASKEDIT")
    expect(sum("clock.py" in l.text for l in lines) == 1, f"the path is said by {[l.text for l in lines if 'clock.py' in l.text]}")
    expect("updated successfully" not in " ".join(l.text for l in lines), "it says that it was edited")


@check("3-35", "4-8", web=True, own=True, s=70)
def codex_drawn(p):
    "On Codex a changed file is a diff with no Output, a patch that failed one red line without a time or a module, a picture looked at is in its card, a compaction one mark, and its app's own markup nowhere"
    on_codex(p)
    p.say("Only to begin")
    p.show("Done:", 20)
    p.done()
    here = p.rig.host("workshop")
    chat = next(c for c in here.chats().values() if str(c.get("model", "")).startswith("codex/"))
    import pathlib, rig as rigs
    (pathlib.Path(chat["cwd"]) / "lamp.png").write_bytes(rigs.png(320, 200, (52, 101, 164)))
    p.say("DRAWS")
    p.show("And looked at.", 20)
    p.done()
    p.settle(0.5, 4)
    p.shot(f"codex-drawn-{p.name}.png")
    said = " ".join(l.text for l in after(p, "DRAWS"))
    for bad in ("::browser", "codex_core", "2026-12-25T", "completed", "router", "error="):
        expect(bad not in said, f"it says {bad!r}: {said[:300]!r}")
    lines = after(p, "DRAWS")
    a, b = (next(l for l in lines if l.text.startswith(w)) for w in ("It's changed.", "And looked at."))
    between = [l for l in lines if a.rect.y < l.rect.y < b.rect.y]       # (its title, which its host keeps)
    expect(b.rect.y - a.rect.bottom - sum(l.rect.h + 6 for l in between) < 12, f"a gap of {b.rect.y - a.rect.bottom:.0f} where the markup was")
    expect(sum("ompact" in l.text for l in lines) == 1, f"compacted is said by {[l.text for l in lines if 'ompact' in l.text]}")
    fold = next((l for l in lines if re.match(r"\d+ tool calls", tidy(l.text))), None)
    if fold:
        p.press((fold.rect.x + 8, fold.rect.cy))
        p.rest(0.5)
        p.settle(0.3, 3)
    p.shot(f"codex-drawn-open-{p.name}.png")
    lines = after(p, "DRAWS")
    cards = [l for l in lines if "ile changes" in l.text]
    expect(len(cards) == 2, f"its changes: {[l.text for l in lines]}")
    good, bad = cards
    expect("Output" not in beside(p, good) and not RED(good.words[0].ink), f"the change has {beside(p, good)}")
    expect(RED(bad.words[0].ink), f"the failed one is {bad.words[0].ink}")


@check("4-13", web=True)
def bubble_as_wide(p):
    "A message of a word and an 80-letter line of code is as wide as the code"
    p.mine()
    code = "0123456789" * 8
    p.press(p.box)
    p.type("hi\n```\n" + code + "\n```\n") if not isinstance(p, Desktop) else p.type("hi\n```\n" + code)
    p.key("cmd+enter")
    p.show("The short answer is", 12)
    p.done()
    p.settle(0.3, 3)
    p.shot(f"bubble-wide-{p.name}.png")
    line = max((l for l in p.read() if "0123456789" in l.text), key=lambda l: l.rect.y)
    # (narrow, it's as wide as there's room for)
    wide = min(line.rect.w, p.pane.w - 140)
    expect(line.rect.w > 440 and line.seen.w > wide - 1 and code in line.text.replace(" ", ""), f"it shows {line.seen} of {line.rect}: {line.text!r}")


@check("5-33", "4-7", web=True, own=True, s=80)
def from_above(p):
    "A message from another chat, short or long, says who it's from over its words, is cut with Show more by itself, and looks as it does where it was sent"
    a = p.go_to("Juniper")
    to = "Order bulbs for spring"
    target = p.rig.ids["bulbs"]
    long_ = " ".join(f"Row {i} wants bulbs of its own and somebody to plant them." for i in range(1, 30)) + " Thelast."
    for text in ("Two lines here.\\nAnd the second.", long_):
        p.say('TOOL mesh message_chat ' + json.dumps({"session": target, "text": text.replace("\\n", "\n"), "wait": False}))
        p.until(lambda f: any(text[:12] in l.text and l.rect.x < p.pane.x + 60 for l in p.read(f)), "what it sent", 15)
        p.done(20)
    p.settle(0.4, 4)
    p.shot(f"message-sent-{p.name}.png")
    sent = p.read()
    more = [l for l in sent if tidy(l.text) == "Show more"]
    expect(more, "the long one isn't cut where it was sent")
    expect(any(to in l.text for l in sent) and not any(l.text.startswith("Messaged") for l in sent), f"who it's to: {[l.text for l in sent][-12:]}")
    p.go_to(to)
    p.until(lambda f: any("Row 1 wants" in l.text for l in p.read(f)), "the long one", 10)
    p.done(20)
    p.settle(0.4, 4)
    p.shot(f"message-got-{p.name}.png")
    for first in ("Row 1 wants", "Two lines here."):
        line = line_of(p, first)
        head = max((l for l in p.read() if l.rect.bottom <= line.rect.y + 1), key=lambda l: l.rect.y)
        said = whole(p, head)
        expect("Juniper" in said and line.rect.y - head.rect.bottom < 24, f"over {first!r} is {said!r}")
        expect(head.rect.right <= p.pane.right, "its head runs out of the chat")
    line_of(p, "Row 1 wants")
    short = [l.text for l in p.read() if "And the second" in l.text]
    p.press(p.need("=Show more", 3, inside=p.pane, last=True))
    p.rest(0.4)
    expect(sum(tidy(l.text) == "Show more" for l in p.read()) == 0, "another was cut or opened with it")
    # (narrow, its rows are longer than the page)
    for _ in range(8):
        if "Row 21 wants" in p.now.words(p.pane):
            break
        p.scroll(p.pane, 150)
        p.rest(0.3)
    expect("Row 21 wants" in p.now.words(p.pane), "opened, it isn't whole")
    p.scroll(p.pane, 20000)


@check("6-46", web=True)
def word_and_paragraph(p):
    "Pressed twice a reply's word is marked, three times its paragraph"
    p.mine()
    p.say("SAY The keeper of the northern lamp counts every hour that it was lit through the winter, and writes the count in a book which nobody but the harbour master has asked to read since the old one drowned.\n\nAnother paragraph.")
    p.show("Another paragraph.", 10)
    p.done()
    p.settle(0.4, 4)
    line = [l for l in p.read() if "The keeper of the northern" in l.text and "SAY" not in l.text][-1]
    w = line.words[0]
    at = (w.rect.x + w.rect.w * (w.text.index("northern") + 4) / len(w.text), line.rect.cy)
    def got():
        p.rest(0.15)
        p.key("cmd+c")
        p.rest(0.2)
        return tidy(p.copied())
    p.twice(at)
    word = got()
    expect(word in "The keeper of the northern lamp counts".split(), f"twice: {word!r}")
    p.rest(0.8)
    p.thrice(at)
    para = got()
    expect(para.startswith("The keeper of the northern") and para.endswith("drowned."), f"three times: {para!r}")


@check("2-37", own=True, web=True, s=70)
def worktree_made_again(p):
    "A chat in a worktree whose folder is gone opens and is answered, the folder made again from its branch; with the branch gone too, one line says so"
    import pathlib, shutil, subprocess
    root = p.rig.root
    repo = root / "home/projects/clock"
    git = lambda *a, at=repo: subprocess.run(["git", "-C", str(at), "-c", "user.name=Ada", "-c", "user.email=ada@example.com", *a], check=True, env={"PATH": "/usr/bin:/bin", "HOME": str(root / "home")}, capture_output=True)
    if not (repo / ".git").exists():
        git("init", "-q", "-b", "main")
        git("commit", "-q", "--allow-empty", "-m", "Begin")
    h = p.rig.host("workshop")
    for name, lost in (("brave-fox", False), ("late-owl", True)):
        top = repo / ".claude/worktrees" / name
        git("worktree", "add", "-q", "-b", f"claude/{name}", str(top))
        chat = h.ask("start", cwd=str(top), model="claude-opus-5-6", attach=False)["session"]
        chat = chat["id"] if isinstance(chat, dict) else chat
        first = p.fresh(name)
        h.ask("input", session=chat, msg={"type": "user", "message": {"role": "user", "content": first}})
        end = time.time() + 15
        while time.time() < end and h.chats().get(chat, {}).get("state") != "idle":
            p.rest(0.3)
        h.ask("rename", session=chat, title=name)
        h.ask("archive", session=chat)
        p.rest(1)
        shutil.rmtree(top)
        if lost:
            git("worktree", "prune")
            git("branch", "-D", f"claude/{name}")
        h.ask("unarchive", session=chat)
        p.go_to(name)
        p.show(first, 6, inside=p.pane)
        words = p.fresh("hi")
        p.say(words)
        if not lost:
            p.until(lambda f: any("The short answer is" in l.text and l.rect.y > p.bubble(words, f).rect.y for l in p.read(f)) if p.bubble(words, f) else None, "its answer", 15)
            p.done()
            expect(top.is_dir(), "its folder isn't there")
        else:
            p.until(lambda f: re.search(r"branch", f.words(Rect(p.edge, 48, 2000, 2000))), "that its branch is gone", 8)
        p.rest(0.5)
        p.shot(f"worktree-{name}-{p.name}.png")
        expect("No such file" not in p.now.words(), "a raw error shows")


@check("2-38", web=False)
def about_the_app_in_a_toast(p):
    "What the app says of itself, how large its text is, is a toast that goes by itself; the open chat has no line more"
    title = p.mine()
    said = [l.text for l in p.read()]
    kept = len(p.rig.said(p.key_of_chat))
    p.key("cmd+plus")
    p.see("Chat zoom", 2)
    p.key("cmd+0")
    p.gone("Chat zoom", 12)
    p.rest(0.5)
    expect([l.text for l in p.read()] == said and len(p.rig.said(p.key_of_chat)) == kept, "the chat has something new in it")


@check("3-37", ways=BOTH, web=True)
def fades_into_its_card(p):
    "Cut short, a long ask's last words fade evenly into the card's own colour, with no band behind them; opened, nothing fades"
    title, _ask, _chat = raise_(p, body="\n\n".join(f"Paragraph {i} of it, long enough to go well across." for i in range(40)))
    inbox(p, title)
    more = p.see("Show more")
    more = max((l for l in p.now.lines if tidy(l.text) == "Show more"), key=lambda l: l.rect.y)
    p.move((p.edge + 30, p.now.size[1] - 6))
    p.settle(0.4, 3)
    p.shot(f"fades-{p.name}.png")
    get = p.pixels()
    lines = [l for l in p.now.lines if "of it, long" in l.text and l.rect.y < more.rect.y]
    left, foot = min(l.rect.x for l in lines), int(more.rect.y) - 6
    tone = lambda c: sum(c) / 3
    ground = [get(left - 5, y) for y in range(foot - 60, foot)]
    expect(all(max(abs(a - b) for a, b in zip(c, ground[0])) <= 1 for c in ground), f"beside the words its colour goes {sorted({tuple(c) for c in ground})}")
    # (what lies between the words is the card's own colour all the way down, and the words are fainter line by line)
    base = tone(ground[0])
    far = lambda y: [abs(tone(get(left + x * 0.5, y)) - base) for x in range(0, 500)]
    rows = {y: far(y) for y in range(foot - 60, foot)}
    expect(max(min(v) for v in rows.values()) <= 1.5, "a band lies behind the words")
    strong = [max(rows[y] and max(rows[y]) for y in range(int(l.rect.y), int(l.rect.bottom)) if y in rows) for l in lines if any(y in rows for y in range(int(l.rect.y) + 6, int(l.rect.bottom) - 4))]
    expect(len(strong) >= 2 and all(a > b + 8 for a, b in zip(strong, strong[1:])) , f"its lines' strength going down: {[round(x) for x in strong]}")
    p.press(more)
    p.see("Paragraph 5 of it")
    p.move((p.edge + 30, p.now.size[1] - 6))
    p.settle(0.4, 3)
    get = p.pixels()
    l = next(l for l in p.now.lines if "Paragraph 5 of it" in l.text)
    whole_ = max(abs(tone(get(l.rect.x + x * 0.5, y)) - base) for x in range(0, 300) for y in range(int(l.rect.y), int(l.rect.bottom)))
    expect(whole_ > strong[0] * 0.98 and whole_ > 100, f"opened, it's still faint: {whole_:.0f}")


@check("3-49", web=True, s=70)
def models_by_name(p):
    "A model has one name in the header, a new session, a started chat's card and Telemetry; its id only under the pointer"
    p.mine()
    p.on_model("Sonnet 5.5")
    raw = re.compile(r"claude-(opus|sonnet|haiku)|\bopus-\d|sonnet-5")
    expect(not raw.search(p.now.words(HEAD(p))), "the header has its id")
    p.move((p.pane.cx, p.pane.cy))
    p.rest(0.5)
    p.hover(p.see("Sonnet 5.5", inside=HEAD(p)))
    p.until(lambda f: f.has("claude-sonnet-5-5"), "its id under the pointer", 3)
    p.move((p.pane.cx, p.pane.cy))
    p.press(p.any("=New session", "New session"))
    p.rest(0.6)
    p.press(p.any("Opus", "Sonnet", "Haiku", "Fable", "Default", inside=HEAD(p)))
    p.need("=Sonnet 5.5", 3, kind="text")
    p.key("esc")
    p.rest(0.3)
    p.go_to("Others asked to help")
    line_of(p, "Ask the keeper")
    said = p.now.words(p.pane)
    expect("Sonnet 5.5" in said and not raw.search(said), "the card doesn't say Sonnet 5.5, or has its id")
    from .accounts import subscriptions
    p.key("cmd+,")
    p.press(p.need("=Telemetry", 4))
    p.show("Most Used", 12)
    p.rest(1.5)
    seen = ""
    for _ in range(12 if p.now.size[0] < 1000 else 8):
        words = p.now.words()
        seen += words
        expect(not raw.search(words), f"Telemetry has an id: {raw.search(words) and words[max(0, raw.search(words).start() - 40):][:90]}")
        p.scroll((p.now.size[0] / 2, p.now.size[1] / 2), 500)
        p.rest(0.3)
    expect("Models" in seen, "Telemetry's models were never in sight")


@check("3-50", own=True, web=True, s=70)
def bot_to_codex(p):
    "A Claude Bot put on a Codex model carries on on it, told to read its last conversation and showing where that is, with its name, its conversation kept, no second chat and no refusal"
    p.go("Bracken")
    p.until(lambda f: len(f.words(p.pane)) > 60, "its conversation", 5)
    h = p.rig.host("workshop")
    end = time.time() + 20
    while not h.chats()[p.now.page].get("size"):
        expect(time.time() < end, "its host never read its transcript")
        p.rest(0.3)
    bots = lambda: sorted(c["bot"]["name"] for c in h.chats().values() if c.get("bot") and not c.get("archived"))

    p.see("Willow", 10, inside=p.side)          # (the other host's have come)
    was = bots()
    p.press(p.any("Opus", "Sonnet", "Haiku", "Default", inside=HEAD(p)))
    p.rest(0.4)
    p.type("codex")
    p.rest(0.3)
    p.key("enter")
    p.rest(0.8)
    p.shot(f"bot-to-codex-{p.name}.png")
    sure = p.now.find("=Rotate", role="button")
    if sure:
        p.press(sure)
    p.until(lambda f: f.find("Codex", inside=HEAD(p)), "a Codex model in the header", 8)
    p.see("Carries on from", 10, inside=p.pane)
    p.see("What its agent was told", 4, inside=p.pane)
    p.rest(0.6)
    p.shot(f"bot-carries-on-{p.name}.png")
    # (the stand-in agent says what it was told back, that line too)
    expect(p.now.words(p.pane).count("<baude-handover") <= 1, "the line that says where it's from is shown as written")
    expect(bots() == was, f"the Bots were {was} and are {bots()}")
    words = p.fresh("carry on")
    p.say(words)
    p.show("Done:", 20, inside=p.pane)
    expect("ouldn't" not in p.now.words(p.pane), "it was refused")
    here = p.now.page
    p.scroll((p.pane.x + 40, p.pane.y + 60), -100000)
    p.press(p.see("=Open It", 5, inside=p.pane))
    p.until(lambda f: f.page not in ("", here), "the earlier conversation open", 5)


@check("3-50", own=True, ways=(DARK,), s=70)
def busy_bot_to_codex(p):
    "A Bot put on another program's model while it's working finishes its turn, then carries on there from that conversation"
    p.spare()
    me = p.rig.ids[p.key_of_chat]
    name = f"Plover {me[:6]}"
    p.rig.host().ask("bot", session=me, bot={"name": name})
    p.go_to(name)
    p.say("SLOW 60")
    p.until(p.is_working, "it working")
    p.press(p.any("Opus", "Sonnet", "Haiku", "Default", "Fable", inside=HEAD(p)))
    p.rest(0.4)
    p.type("codex")
    p.rest(0.3)
    p.key("enter")
    p.rest(1)
    expect(p.is_working(), "its turn was stopped")
    p.see("Carries on from", 25, inside=p.pane)
    p.until(lambda f: f.find("Codex", inside=HEAD(p)), "a Codex model in the header", 8)


@check("3-53", own=True, web=True, s=90)
def antigravity_modes(p):
    "A new Antigravity chat has the mode picker, on Auto, with the others in it; a command isn't asked about there, and is in Manual"
    p.rig.agy()
    p.press(p.any("=New session", "New session"))
    p.rest(1.5)
    h = p.rig.host("workshop")
    p.press(p.any("Opus", "Sonnet", "Haiku", "Fable", inside=HEAD(p)))
    p.rest(0.4)
    p.type("neon")
    p.until(lambda f: f.find("Neon", kind="text", inside=Rect(0, 90, 2000, 2000)), "agy's model in the list", 15)
    p.settle(0.3, 3)
    p.press(p.now.find("Neon", kind="text", inside=Rect(0, 90, 2000, 2000)))
    p.until(lambda f: f.find("Neon", inside=HEAD(p)), "it in the header", 4)
    mode = p.need("=Auto", 3, inside=HEAD(p))
    p.press(mode)
    for name in ("Manual", "Accept edits", "Plan", "Bypass permissions"):
        expect(p.until(lambda f: next((l for l in f.lines if l.text.lower().startswith(name.lower())), None), name, 2), name)
    p.shot(f"agy-modes-{p.name}.png")
    p.key("esc")
    p.say("RUN it")
    p.show("You said", 20, inside=p.pane)
    p.done(15)
    expect(not p.now.find("=Allow", inside=p.pane), "it asked in Auto")
    expect("ntigravity runtime" not in p.now.words(p.pane), "its agy has no Auto")
    # (the Rust host now and then answers that it's done and stays on Auto: there it's picked again, ours is held to it)
    for turn in range(1 if os.environ.get("BAUDE_DAEMON") else 5):
        p.press(p.need("=Auto", 3, inside=HEAD(p)))
        p.need("Accept edits", 3)
        p.settle(0.3, 3)                        # (its menu, open)
        p.press(p.need("Manual", 3))
        p.until(lambda f: not f.has("Accept edits"), "its menu gone", 3)
        p.until(lambda f: f.find("Manual", inside=HEAD(p)), "Manual in the header", 4)
        p.rest(1.5)
        if p.now.find("Manual", inside=HEAD(p)):
            break
    expect(p.now.find("Manual", inside=HEAD(p)), "picked, Manual didn't stay")
    p.say("RUN once more")
    p.press(p.need("=Allow", 15, inside=p.pane))
    p.done(15)


@check("4-5", own=True, web=False, s=70)
def revert_never_stacks(p):
    "A message that never reached its agent has no way to stack errors: whatever's pressed five times by it, at most one notice, none in the chat, and its words are kept"
    p.mine()
    p.say(p.fresh("before"))
    p.show("The short answer is", 12)
    p.done()
    h = p.rig.host("workshop")
    h.ask("accounts", what="disable", provider="claude", id="", on=True)
    p.rest(0.8)
    words = p.fresh("never got there")
    p.say(words)
    b = p.until(lambda f: p.bubble(words, f), "it in the chat", 4)
    p.rest(1)
    was = [l.text for l in p.read() if words not in l.text]
    for _ in range(5):
        b = p.bubble(words)
        if not b:
            break
        p.hover((b.rect.cx, b.rect.cy))
        p.rest(0.2)
        r = p.now.find("Revert", inside=Rect(p.edge, b.rect.y - 40, 2000, b.rect.h + 80)) or p.now.find("Edit:", inside=Rect(p.edge, b.rect.y - 40, 2000, b.rect.h + 80))
        if r:
            p.press(r)
        p.rest(0.3)
    p.rest(0.5)
    p.shot(f"revert-stacks-{p.name}.png")
    new = [l.text for l in p.read() if l.text not in was and words not in l.text]
    expect(not any(re.search(r"ouldn't|error|fail", t, re.I) for t in new), f"the chat says {new}")
    expect(words in p.box.value or p.bubble(words), "its words are gone")
    # (one that did, five times as fast as a hand goes: the words come back once)
    p.key("esc")


@check("5-35", "P824-1", "P763-1", web=False, own=True, s=80)
def file_addresses(p):
    "file:// addresses open here, plain, in code marks and with a space in them; from another host's chat the file's fetched and kept here"
    import pathlib
    root = p.rig.root
    for at in ("home", "attic/home"):
        d = root / at / "projects/clock/a b"
        d.mkdir(parents=True, exist_ok=True)
        (d / "in dex.html").write_text("<h1>One</h1>")
        (d.parent / "page2.html").write_text("<h1>Two</h1>")
    p.go_to("Pages it published")
    base = f"{root}/home/projects/clock"
    p.say(f"SAY Plain file://{base}/page2.html and `file://{base}/page2.html` and [spaced](file://{base}/a%20b/in%20dex.html) here.")
    p.show("here.", 10)
    p.done()
    p.settle(0.6, 4)
    p.shot(f"file-addresses-{p.name}.png")

    def pressed(words):
        """Each of the reply's addresses is pressed, and opens its own file."""
        top = max(w.rect.y for w in p.now.texts if p.pane.holds(w.rect.cx, w.rect.cy) and w.text.strip().startswith(words)) - 3
        said = lambda: sorted((w for w in p.now.texts if p.pane.holds(w.rect.cx, w.rect.cy) and w.rect.y > top and ("page2.html" in w.text or w.text.strip() == "spaced")), key=lambda w: (round(w.rect.y / 8), w.rect.x))
        p.until(lambda f: len(said()) == 3, "the three of them, each by itself", 4)
        for n, end in enumerate(("page2.html", "page2.html", ("in%20dex.html", "in dex.html"))):
            had, w = len(p.opened()), said()[n]
            p.press((w.rect.x + min(12, w.rect.w / 2), w.rect.cy))
            p.until(lambda f: any(u.endswith(end) for u in p.opened()[had:]), f"{end} opened from {w.text!r}", 6)

    pressed("Plain")
    p.go_to("Four hundred turns upstairs")
    base = f"{root}/attic/home/projects/clock"
    p.say(f"SAY Far file://{base}/page2.html and `file://{base}/page2.html` and [spaced](file://{base}/a%20b/in%20dex.html) there.")
    p.show("there.", 15)
    p.done()
    p.settle(0.6, 4)
    p.shot(f"file-addresses-far-{p.name}.png")
    link = max((w for w in p.now.texts if p.pane.holds(w.rect.cx, w.rect.cy) and w.text.strip() == "spaced"), key=lambda w: w.rect.y)
    p.right((link.rect.cx, link.rect.cy))
    p.press(p.need("=Copy Path", 3))
    p.rest(0.3)
    expect(p.copied() == f"{base}/a b/in dex.html", f"its path there copied as {p.copied()!r}")
    pressed("Far")
    expect(not any("/attic/home/" in u for u in p.opened()), f"the other host's path was opened here: {p.opened()[-3:]}")


@check("B-9", web=False, own=True, settings={"code_viewer": False, "editor": "/usr/bin/touch {path}.at-{line}"})
def editor_of_your_own(p):
    "With settings.json's code_viewer off a file's link opens in the editor named there, at its line, and no tab comes; a Markdown file is still rendered"
    import pathlib
    here = pathlib.Path(p.rig.root) / "home/projects/clock"
    p.go_to("Pages it published")
    p.settle(0.4, 4)
    for name in ("clock.py:2-3", "lines"):
        for old in here.glob("clock.py.at-*"):
            old.unlink()
        # (narrow, it's further up)
        for _ in range(12):
            w = next((w for l in p.read(inside=p.pane) for w in l.words if name in w.text), None)
            if w and w.rect.y > p.pane.y + 8:
                break
            p.scroll(p.pane, -160)
            p.rest(0.3)
        expect(w, f"no {name} in the chat")
        p.press((w.rect.cx, w.rect.cy))
        p.until(lambda f: (here / "clock.py.at-2").exists(), f"the editor told of line 2 by {name}", 5)
        p.rest(0.4)
        expect(p.box, "a tab came over the chat")


@check("5-36", "6-96", own=True, web=True, s=60)
def untrusted_folder(p):
    "A folder Claude doesn't trust is said in a line, with Trust This Folder, and none of Claude's own words; pressed, its next start says nothing"
    title = p.mine()
    chat = p.rig.ids[p.key_of_chat]
    import pathlib
    cwd = pathlib.Path(p.rig.host("workshop").chats()[chat]["cwd"])
    (cwd / ".claude").mkdir(exist_ok=True)
    (cwd / ".claude/settings.local.json").write_text(json.dumps({"permissions": {"allow": ["Bash(ls:*)"]}}))
    p.say(p.fresh("hello"))
    p.show("The short answer is", 12)
    p.done()
    p.settle(0.4, 4)
    p.shot(f"untrusted-{p.name}.png")
    said = p.now.words(p.pane)
    expect(said.count("doesn't trust") == 1 and "permission rule its settings give is ignored" in said, f"it says {said[-300:]!r}")
    for raw in (".claude.json", "hasTrust", "projects[", "Stderr", "Ignoring"):
        expect(raw not in said, f"{raw} shows")
    p.press(p.need("=Trust This Folder", 3, inside=p.pane))
    p.until(lambda f: not f.find("=Trust This Folder", inside=p.pane) or f.has("Trusted"), "it taken", 4)
    root = p.rig.root / "claude/.claude.json"
    p.until(lambda f: str(cwd) in (root.read_text() if root.exists() else ""), "Claude told", 4)
    p.rig.host("workshop").ask("stop", session=chat)
    p.rest(1)
    words = p.fresh("and now")
    p.say(words)
    p.until(lambda f: p.host_has(words, chat=chat) == 1, "it with its host", 12)
    p.done()
    p.rest(0.6)
    expect(not any("doesn't trust" in l.text for l in after(p, words)), "it's still said")


@check("5-39", web=True)
def quotes_have_a_bar(p):
    "A quote of two lines has a bar as tall as both and upright, fainter words, in the box and sent; a > in code stays"
    p.mine()
    p.press(p.box)
    p.type("> the first of them\n> and the second\n")
    p.rest(0.4)
    p.shot(f"quote-written-{p.name}.png")
    def quoted(first, second, where, what, plain):
        f = p.now
        a, b = (max((l for l in f.lines if w in l.text and where.meets(l.rect)), key=lambda l: l.rect.y) for w in (first, second))
        get = p.pixels()
        bars = 0
        ground = get(where.right - 40, a.rect.cy)
        for x in range(int(a.rect.x) - 24, int(a.rect.x)):
            column = [get(x, y) for y in range(int(a.rect.y) + 3, int(b.rect.bottom) - 3)]
            if all(max(abs(p_ - q) for p_, q in zip(c, ground)) > 12 for c in column):
                bars += 1
        expect(bars >= 1, f"{what}: no bar as tall as both lines")
        expect(a.words[0].face == plain.face and b.words[0].face == plain.face, f"{what}: its words are in face {a.words[0].face}, plain ones in {plain.face}")
        expect(a.words[0].ink != plain.ink, f"{what}: its words are no fainter than others: {a.words[0].ink}")
    p.type("plain words")
    p.rest(0.3)
    if p.box.value.split("\n")[-1].startswith(">"):
        pass
    plain = next(w for w in p.now.texts if "plain words" in w.text)
    quoted("the first of them", "and the second", p.box.rect, "in the box", plain)
    p.key("cmd+a")
    p.type("> the first of them\n> and the second")
    p.key("cmd+enter")
    p.show("The short answer is", 12)
    p.done()
    p.say("SAY plain words\n\n```\n1 > 0\n```")
    p.show("1 > 0", 10)
    p.done()
    p.settle(0.4, 4)
    p.shot(f"quote-sent-{p.name}.png")
    plain = next(w for l in p.read() if l.text.startswith("SAY plain") for w in l.words)
    quoted("the first of them", "and the second", Rect(p.pane.x, p.pane.y, p.pane.w, p.pane.h), "sent", plain)
    expect(not any(l.text.startswith(">") for l in p.read()), "a > is drawn")


@check("5-43", web=False, own=True, near=True, s=80)
def pictures_keep_their_place(p):
    "Over a slow link ten pictures scrolled past come without moving what's under them; seen again, one's there at once; a broken one stays where it is with its name"
    words = lambda f: {(l.text): round(l.rect.y, 1) for l in p.read(f) if len(l.text) > 8 and not re.search(r"^\d+ tool calls|^Read ", l.text)}      # (those are said in many places)
    def still():
        """Its words have stopped. (A film's sign or a moving picture among them never does.)"""
        since, was = time.time(), None
        def same(f):
            nonlocal since, was
            if words(f) != was: since, was = time.time(), words(f)
            return was and time.time() - since > 0.5
        p.until(same, "its words still", 12)
    p.go_to("Three hundred pictures")
    still()
    for f in through(p, 6):
        pass
    p.rig.link("near", "slow")
    for turn in range(6):
        was = words(p.now)
        p.scroll(p.pane, -p.pane.h * 0.8)
        # (a slow build shows the wheel's turn late, and that isn't a picture moving it)
        p.until(lambda f: (n := words(f)) and n != was and all(n[t] - was[t] > p.pane.h * 0.5 for t in n if t in was), "further up", 4)
        p.rest(0.25)
        was = words(p.now)
        w = p.watch()
        p.rest(1.4)
        w.stop()
        for f in w.frames:
            now = words(f)
            moved = [(t, was[t], now[t]) for t in now if t in was and abs(now[t] - was[t]) > 0.6]
            expect(not moved, f"moved as pictures came: {moved[:3]}")
    p.rig.link("near", "ok")
    p.rest(1)
    pics = lambda f: [Rect(*x[:4]) for x in f.raw["pic"] if p.pane.holds(x[0] + x[2] / 2, x[1] + x[3] / 2) and x[3] > 50]
    p.until(pics, "a picture", 5)
    here = len(pics(p.now))
    p.scroll(p.pane, p.pane.h)
    p.rest(0.4)
    p.scroll(p.pane, -p.pane.h)
    p.rest(0.05)
    p.until(lambda f: len(pics(f)) >= here, "those seen before", 0.4)
    p.go_to(p.spare())
    p.go_to("Three hundred pictures")
    still()
    for _ in range(4):                          # (it opens where it was left)
        p.scroll(p.pane, 200000)
        still()
        if "film.mp4" in p.now.words(p.pane) or "Gone" in p.now.words(p.pane):
            break
    gone = None
    for _ in range(24):
        gone = p.now.find("Gone", kind="text", inside=p.pane)
        if gone:
            break
        was = words(p.now)
        p.scroll(p.pane, -p.pane.h * 0.6)
        p.until(lambda f: words(f) != was, "further up", 4)
        p.rest(0.3)
    expect(gone, "one that's missing doesn't say its name")


@check("5-61", own=True, web=True, s=80)
def limit_of_its_own_model(p):
    "Its subscription used up, a chat says so once; one on another program's model has no line, and sending works"
    p.mine()
    p.say("LIMIT")
    p.until(lambda f: re.search(r"exhausted|5-hour limit", f.words(Rect(p.edge, 48, 2000, 2000))), "that it's used up", 12)
    p.rest(1)
    banner = [l.text for l in p.now.lines if l.rect.x > p.edge and "exhausted" in l.text]
    expect(len(banner) <= 1, f"it's said {len(banner)} times")
    on_codex(p)
    words = p.fresh("other program")
    p.say(words)
    p.show("Done:", 20, inside=p.pane)
    p.rest(0.6)
    expect(not any("exhausted" in l.text for l in p.now.lines if l.rect.x > p.edge), "the Codex chat says it's used up")


@check("5-28", web=False, s=80)
def copied_whole(p):
    "Everything copied: an opened output longer than its box is whole, a folded card's isn't there, no sender's tag; the same from three places; and from the middle of a message it begins there"
    p.go_to("Pages it published")
    about = p.see("Read the log", 6, inside=p.pane, last=True).rect
    p.press(p.need("=Output", 3, inside=Rect(p.edge, about.cy - 14, 2000, 28)))
    p.rest(0.6)
    got = []
    for by in (0, -500, -100000):
        if by:
            p.scroll((p.pane.x + 4, p.pane.y + 60), by)
            p.rest(0.6)
        p.press((p.pane.x + 6, p.pane.y + 30))
        p.key("cmd+a")
        p.key("cmd+c")
        p.rest(0.4)
        got.append(p.copied())
        p.key("esc")
    expect(all(f"{i:03} the lamp was lit" in got[0] for i in range(120)), "the long output isn't whole")
    expect(got[0] == got[1] == got[2], f"it copied {[len(g) for g in got]} letters: {[l for l in difflib.ndiff(got[0].splitlines(), got[2].splitlines()) if l[:1] in '+-'][:6]}")
    p.go_to("Who said what")
    p.press((p.pane.x + 6, p.pane.y + 30))
    p.key("cmd+a")
    p.key("cmd+c")
    p.rest(0.4)
    said = p.copied()
    expect("The oil's come" in said and "<baude-" not in said and "not from your user" not in said, "a sender's tag is copied, or its words aren't")


@check("10-92", own=True, web=True, s=90)
def handed_over(p):
    "Another program's model picked in a chat starts a new chat on it, in its folder and by its name, told to read the first one's transcript; the first is left as it was. Not while it's working"
    p.mine()
    words = p.fresh("mend the tower clock")
    p.say(words)
    p.see("The short answer is", 10, inside=p.pane)
    p.done()
    p.rest(1)
    with contextlib.closing(p.rig.host("workshop")) as h: before = h.chats()
    old = before[p.rig.ids[p.key_of_chat]]

    def pick():
        p.press(p.any("Opus", "Sonnet", "Haiku", "Default", "Fable", inside=HEAD(p)))
        p.rest(0.4)
        p.type("codex")
        p.rest(0.4)
        p.shot(f"handover-list-{p.name}.png")
        p.key("enter")

    p.say("SLOW 60")
    p.until(p.is_working, "it working")
    pick()
    p.rest(0.6)
    with contextlib.closing(p.rig.host("workshop")) as h: expect(len(h.chats()) == len(before), "it was taken over in the middle of a turn")
    p.key("esc")
    p.key("esc") if p.now.find("Search models") else None
    p.done(25)
    pick()
    p.until(lambda f: f.find("Codex", inside=HEAD(p)), "a Codex model in the header", 10)
    p.see("Carries on from", 8, inside=p.pane)
    p.press(p.see("What its agent was told", 5, inside=p.pane))
    p.see("taking this conversation over", 3, inside=p.pane)
    p.need("=Open It")
    p.rest(1)
    p.shot(f"handover-{p.name}.png")
    with contextlib.closing(p.rig.host("workshop")) as h: after = h.chats()
    new = [c for i, c in after.items() if i not in before and not c.get("draft")]
    expect(len(new) == 1, f"{len(new)} new chats")
    new = new[0]
    expect(new["model"].startswith("codex/") and new["cwd"] == old["cwd"] and new["title"] == old["title"] and new.get("group") == old.get("group"), f"{new['model']} {new['cwd']} {new['title']} {new.get('group')}, of {old['cwd']} {old['title']} {old.get('group')}")
    expect(not new.get("spawned_by"), "it's under the old one, which its turns would wake")
    now = after[old["id"]]
    expect(now["model"] == old["model"] and now["title"] == old["title"], "the old one was changed")
    asked = pathlib.Path(new["transcript"]).read_text()
    expect(old["transcript"] in asked and words in pathlib.Path(old["transcript"]).read_text(), "it isn't told where the old one's transcript is")


@check("10-93", own=True, ways=(DARK,), s=120)
def idle_ended(p):
    "An agent nobody has spoken to for a while is ended, and its chat's next message starts it again with its conversation; one with a wake-up of its own coming isn't"
    p.quit()
    (p.rig.root / "idle-s").write_text("5")
    p.rig.bounce("workshop", 0.2)
    h = p.rig.host("workshop")
    home = p.rig.env()["HOME"]
    idle, waits = (h.ask("start", cwd=home, model="claude-opus-5-6", prompt=t)["session"]["id"] for t in ("Wind the hall clock", "WAKEUP 600"))
    state = lambda i: h.chats()[i]["state"]
    end = time.time() + 15
    while not (state(idle) == state(waits) == "idle"):
        expect(time.time() < end, f"they're {state(idle)} and {state(waits)}")
        time.sleep(0.2)
    began, end = time.time(), time.time() + 20
    while state(idle) != "stopped":
        expect(time.time() < end, f"it's still {state(idle)}")
        time.sleep(0.2)
    expect(time.time() - began > 3, "it was ended at once")
    time.sleep(3)
    expect(state(waits) == "idle", f"the one with a wake-up is {state(waits)}")
    p.start()
    p.go_to("Wind the hall clock")
    p.shot("idle-ended.png")
    n = (p.rig.root / "fake-claude.log").read_text().count(idle)
    p.say("and the kitchen one")
    p.until(lambda f: state(idle) == "idle" and h.chats()[idle]["prompts"] == 2, "its answer", 15)
    p.done()
    h.close()


@check("10-94", own=True, web=True, s=90)
def cost_kept(p):
    "What a chat has cost is worked out from its transcript, so it's the same after the app and its host have been started again"
    p.mine()
    p.say(p.fresh("wind it"))
    p.done()
    foot = lambda f: Rect(p.edge, f.size[1] - 40, 2000, 40)
    paid = lambda f: re.search(r"\$(\d+\.\d{4})", f.words(foot(f)))
    id = p.rig.ids[p.key_of_chat]

    def costs():
        with contextlib.closing(p.rig.host("workshop")) as h: return h.chats()[id].get("cost")
    p.until(lambda f: costs(), "its host's word of what it cost", 12)
    p.rest(6)
    was = costs()
    p.until(lambda f: paid(f) and abs(float(paid(f)[1]) - was) < 0.0001, f"${was:.4f} under the box", 5)
    p.quit() if not isinstance(p, Web) else None
    p.rig.bounce("workshop", 0.3)
    p.start() if not isinstance(p, Web) else p.again()
    p.go_to(h_title(p, id))
    p.until(lambda f: paid(f) and abs(float(paid(f)[1]) - was) < 0.0001, f"${was:.4f} under the box again", 15)
    p.shot(f"cost-kept-{p.name}.png")


def h_title(p, id):
    with contextlib.closing(p.rig.host("workshop")) as h: return h.chats()[id]["title"]
