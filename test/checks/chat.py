"""The transcript, beyond reading and sending: a chat whose agent sleeps, whose subscription is off, what its cards' text gives."""
import json
import re
import subprocess
import fake_claude
from . import *
from .reading import through


@check("6-83", web=True, s=40)
def show_more_as_its_message(p):
    "Show more, under a message from another chat, is as large as the message's words"
    p.go_to("Juniper")
    more = p.until(lambda f: next((w for w in f.lines if w.text == "Show more"), None), "Show more", 8)
    said = p.until(lambda f: next((w for w in f.lines if w.text.startswith("An instance of")), None), "the message it's under", 3)
    # (by what a letter takes of the line: its own are wider ones, 1.33 times at one size, 1.14 as small as a note)
    expect(more.rect.w / 9 / (said.rect.w / len(said.text)) > 1.25, f"Show more is {more.rect.w} wide, its message's line {said.rect.w} for {len(said.text)} letters")


@check("1-43", "D-1", own=True, web=True, s=60)
def agent_asleep(p):
    "A chat whose agent was stopped while idle looks like any other: nothing's said, no agent starts by looking; the next message starts it"
    title = p.mine()
    chat = p.rig.ids[p.key_of_chat]
    p.say(p.fresh("before it sleeps"))
    p.show("the clock keeps up", 12)            # (the whole of it: its host says it's working only after such a short one)
    p.done()
    p.rest(1)
    was = p.now.words(p.pane)
    other = p.spare()
    h = p.rig.host("workshop")
    h.ask("stop", session=chat)
    p.rest(1)
    p.go_to(other)
    p.go_to(title)
    said = p.now.words(p.pane)
    expect(said.split()[-12:] == was.split()[-12:] and said.count("Resumed") <= was.count("Resumed"), f"it says something: {said[-300:]!r}")
    p.rest(1)
    expect(not h.chats()[chat].get("pid"), "looking at it started its agent")
    words = p.fresh("awake again")
    p.say(words)
    p.until(lambda f: p.bubble(words, f), words)
    p.until(lambda f: p.host_has(words, chat=chat) == 1, "the host to have it", 15)
    p.done()
    p.show("The short answer is", 12)


def mark(p, line, a, b):
    """Drags over those words of a line, and copies them. (In a line of one width of letters they're found by counting.)"""
    said, wide = line.text, line.rect.w / max(len(line.text), 1)
    at = [m.span() for m in re.finditer(r"\S+", said)]
    p.drag((line.rect.x + at[a][0] * wide + 1, line.rect.cy), (line.rect.x + at[b][1] * wide - 0.5, line.rect.cy))
    p.rest(0.15)
    p.key("cmd+c")
    p.rest(0.15)
    return p.copied()


@check("6-47", "3-29", web=True)
def output_copied(p):
    "Three words of a command's output, and of the command, are marked and copied alone"
    p.go_to("Pages it published")
    lit = lambda f: next((l for l in p.read(f) if "the lamp was lit" in l.text and p.pane.y + 60 < l.rect.cy < p.pane.bottom - 60), None)
    if not lit(p.now):
        about = p.see("Read the log", 6, inside=p.pane, last=True).rect
        p.press(p.need("=Output", 3, inside=Rect(p.edge, about.cy - 14, 2000, 28)))
        p.rest(0.3)
        p.scroll(p.pane, 200)
        p.until(lit, "its output", 6)
        p.settle(0.4, 4)
    line = lit(p.now)
    got = mark(p, line, 1, 3)
    expect(got.split() == line.text.split()[1:4], f"{got!r} of {line.text!r}")
    p.key("esc")


@check("4-16", web=True)
def error_copied(p):
    "A turn's error can be marked and copied like any text"
    p.mine()
    p.say("FAIL")
    p.show("API Error", 12)
    p.done()
    p.settle(0.4, 4)
    line = next(l for l in p.read() if "API Error" in l.text)
    got = mark(p, line, 0, len(line.text.split()) - 1)
    expect(tidy(got) == tidy(line.text), f"{got!r} of {line.text!r}")
    p.key("esc")


@check("3-31", web=True)
def script_asked(p):
    "A permission for a script of 60 lines: Always allow is one line that names the tool, the script's in the card's body"
    p.mine()
    p.say("ASKSCRIPT")
    p.need("=Allow", 8)
    p.settle(0.4, 4)
    p.shot(f"script-asked-{p.name}.png")
    always = p.any("Always allow Bash", s=3)
    expect(always.rect.h < 40 and always.rect.right < p.pane.right, f"Always allow is {always.rect}")
    expect(not any("Always allow" in l.text and "step" in l.text for l in p.read()), "it has the script in it")
    p.press("=Allow")
    p.show("Done, one file.", 8)


@check("1-38", "6-51", "2-19", "D-6", web=True)
def stopped_quietly(p):
    "Stopped as it writes: one quiet line says so, as a command runs: its card does; no error, also once it's opened again"
    title = p.mine()
    bad = ("ended with error", "error_during_execution", "Request interrupted", "execution error")
    p.say("SLOW 300")
    p.until(p.is_working, "working", 8)
    p.rest(1)
    p.press(p.box)
    p.key("esc")
    p.done(5)
    p.rest(0.5)
    n = p.now.words(p.pane).count("Interrupted")
    expect(n == 1, f"it says Interrupted {n} times")
    p.say("WORK 60")
    p.until(p.is_working, "working", 8)
    p.rest(2.5)
    p.press(p.box)
    p.key("esc")
    p.done(5)
    p.rest(0.5)
    p.shot(f"stopped-{p.name}.png")
    for again in (False, True):
        if again:
            p.go_to(p.spare())
            p.go_to(title)
        said = p.now.words(p.pane)
        for b in bad:
            expect(b.lower() not in said.lower(), f"it says {b!r}{' when opened again' if again else ''}")


@check("4-3", "D-3", own=True, s=90)
def account_off(p):
    "A message to a chat whose subscription is off is queued, greyed, with its picture; it's sent once by itself when that's on again"
    from .composer import picture
    p.mine()
    chat = p.key_of_chat
    p.say(p.fresh("first"))
    p.show("The short answer is", 12)
    p.done()
    h = p.rig.host("workshop")
    h.ask("accounts", what="disable", provider="claude", id="", on=True)
    p.rest(1)
    shot = picture("harbour.png")
    p.press(p.box)
    p.verb(f"dropfiles Message <- {shot}")
    p.need("Remove harbour.png", 4)
    words = p.fresh("when it is back")
    p.type(words)
    p.key("cmd+enter")
    p.until(lambda f: p.bubble(words, f), "it in the chat", 3)
    p.rest(2)
    p.shot(f"account-off-{p.name}.png")
    expect(p.bubble(words), "it's gone")
    expect(p.host_has(words, chat=chat) == 0, "it was sent though it's off")
    p.lack("Couldn't")
    h.ask("accounts", what="disable", provider="claude", id="", on=False)
    p.until(lambda f: p.host_has(words, chat=chat) == 1, "it sent by itself", 20)
    p.done()
    p.rest(1)
    sent = next(r for r in p.rig.said(chat) if words in str(r.get("message", "")) and r["type"] == "user")
    expect(sum(x.get("type") == "image" for x in sent["message"]["content"]) == 1, "its picture isn't with it")
    expect(p.host_has(words, chat=chat) == 1, "it was sent twice")
    p.lack("Couldn't")


@check("P110-1", "1-29", web=True)
def background_ends(p):
    "A command that ended in the background has the end of what it wrote in its card's Output, open as it ends or opened after; no ticked line beside"
    p.mine()
    p.say("SHELLS")
    p.show("All five are running", 12)
    p.done()
    p.settle(0.4, 4)
    for _ in range(3):                          # (calls in a row are one line first)
        if p.now.has("Run the tests", p.pane):
            break
        p.press(next(l for l in reversed(p.read()) if "tool calls" in l.text))
        p.rest(0.4)
    line = p.see("Run the tests", 3, inside=p.pane)
    out = lambda f, name: f.find(name, kind="control", inside=Rect(p.edge, line.rect.cy - 14, 2000, 28))
    p.until(lambda f: not any("running" in l.text.lower() and abs(l.rect.cy - line.rect.cy) < 14 for l in p.read(f)), "its end", 6)
    p.rest(3)
    line = p.see("Run the tests", 3, inside=p.pane)
    p.press(p.until(lambda f: out(f, "=Output"), "its Output", 3))
    p.rest(0.4)
    p.scroll(p.pane, 150)                       # (it opens downward)
    p.until(lambda f: re.search(r"The first time it read", f.words(p.pane)), "what it wrote", 5)
    p.scroll(p.pane, 150)
    p.until(lambda f: "Behind what the tower says" in f.words(p.pane), "the end of what it wrote", 5)
    p.shot(f"background-ends-{p.name}.png")
    expect("Command running in background" not in p.now.words(p.pane), "it still says it's running")
    expect(not any("Background command ·" in l.text for l in p.read()), "there's a line of its own for it too")


@check("3-42", "D-9", ways=(DARK,), s=60)
def allowed_elsewhere(p):
    "A permission allowed in one app is gone from the other within a second, and the turn goes on in both"
    title = p.mine()
    with hand(Desktop)(p.rig, name=p.name + "-other", size=NARROW) as q:
        q.go_to(title)
        p.say("ASK")
        for x in (p, q):
            x.need("=Allow", 10, inside=x.pane)
        p.press("=Allow", inside=p.pane)
        q.until(lambda f: not f.find("=Allow", inside=q.pane), "its buttons gone from the other", 1)
        for x in (p, q):
            x.show("Done, one file.", 6)


@check("6-54", web=True, s=60)
def ask_splits_a_run(p):
    "An ask raised between calls stands by itself: a folded run before it, one after it"
    p.mine()
    split_runs(p)


@check("6-54", own=True, s=90)
def far_card_runs(p):
    "On a slow link the ask stays between the two runs, once."
    p.go_to("Sweep the attic stairs")
    p.rig.link("far", "slow")
    try:
        split_runs(p)
    finally:
        p.rig.link("far", "ok")


def split_runs(p):
    sent = "TOOLS 3 ASKPERSON TOOLS 3"
    p.say(sent)
    # Earlier turns can already show two runs while this one is still arriving.
    def positions(f):
        lines = p.read(f)
        top = max((l.rect.bottom for l in lines if sent in l.text), default=0)
        lines = [l for l in lines if l.rect.y > top]
        runs = [l.rect.cy for l in lines if l.text.strip().startswith("3 tool calls")]
        asks = [l.rect.cy for l in lines if "Release notes for 2.4" in l.text]
        return (runs, asks) if len(runs) >= 2 and asks else None

    runs, asks = p.until(positions, "two three-call runs and the ask", 40)
    p.shot(f"ask-between-{p.name}.png")
    expect(len(asks) == 1 and runs[-2] < asks[0] < runs[-1], f"runs {runs}, asks {asks}")


@check("P438-1", own=True, web=True, s=60)
def commit_shown(p):
    "A commit's note has Show in Git, which opens the Git page beside the chat at that branch"
    p.go_to("One of every tool")
    p.say("COMMITTED")
    p.show("Committed on main", 12)
    p.done()
    p.settle(0.4, 4)
    p.press(p.need("=Show in Git", 3, inside=p.pane, last=True))
    p.until(lambda f: re.search(r"Night 4\d", f.words(Rect(p.box.rect.right + 10, 60, 2000, 2000))), "the branch's commits beside", 8)
    p.rest(0.5)
    p.shot(f"commit-shown-{p.name}.png")


@check("B-9", web=True)
def line_opened(p):
    "A press on a file named with a line opens it beside the chat with that line in sight"
    from .reading import to_top, word_at
    p.go_to("Files by their names")
    to_top(p)
    p.hover(word_at(p, "clock.py"))
    p.cursor("hand", 4)
    p.press(word_at(p, "clock.py"))
    p.until(lambda f: any("def now" in tidy(l.text) for l in f.lines), "its code", 5)
    p.rest(0.4)
    p.shot(f"line-opened-{p.name}.png")


@check("1-30", "6-347", web=True)
def notices_quiet(p):
    "A background task that ended with its card nowhere in sight is one quiet line, red where it failed, with no tag or id, copied too"
    p.go_to("Who said what")
    line = lambda f, how: next((l for l in p.read(f, inside=p.pane) if "Background command" in l.text and f"Watch the {how} lamp" in l.text), None)
    for f in through(p, 60):
        if line(f, "completed") and line(f, "failed"):
            break
    else:
        raise Wrong("its lines were never in sight")
    p.settle(0.3, 4)
    p.shot(f"notices-{p.name}.png")
    well, bad = (line(p.now, how) for how in ("completed", "failed"))
    red = lambda l: max(int(w.ink[0:2], 16) - max(int(w.ink[2:4], 16), int(w.ink[4:6], 16)) for w in l.words)
    expect(red(bad) > 40 and red(well) < 20, f"their colours: {[w.ink for w in bad.words]}, {[w.ink for w in well.words]}")
    for l in (well, bad):
        expect(not re.search(r"[<>]|b7[cfk]\b|\.output|gone", l.text), f"it says {l.text!r}")
    p.press((p.pane.cx, well.rect.cy))
    p.key("cmd+a")
    p.key("cmd+c")
    p.rest(0.5)
    got = p.copied()
    expect("Watch the failed lamp" in got, "it isn't in what's copied")
    expect("<task" not in got and "<output-file" not in got, f"tags are copied: {got[got.find('<task'):][:80]!r}")


@check("6-347", web=True, s=60)
def lines_kept(p):
    "A message of three lines, one of them empty, is two paragraphs apart from each other in its bubble as it's sent, and just so after its chat's read again"
    p.mine()
    a, b = p.fresh("the first line"), p.fresh("the third line")
    p.press(p.box)
    p.type(a); p.key("shift+enter", 2); p.type(b)
    p.key("cmd+enter")
    def apart(f):
        x, y = (f.find(w, kind="text", inside=p.pane) for w in (a, b))
        return x and y and x.rect.y < p.box.rect.y - 10 and y.rect.y - x.rect.y
    was = p.until(apart, "both lines in its bubble", 6)
    line = p.now.find(a, kind="text", inside=p.pane).rect.h
    expect(was > line * 1.25, f"the empty line isn't there: they're {was:.0f} apart, a line is {line:.0f}")
    p.done()
    there = p.now.find(a, kind="text", inside=p.pane)
    p.again()
    p.show(a, 15, inside=p.pane)
    p.settle(0.4, 5)
    now = apart(p.now)
    expect(there and now and abs(now - was) < 2, f"read again they're {now} apart, and were {was}")


@check("6-63", web=True, s=60)
def code_blocks(p):
    "Code is coloured by its language and in one width of letters; a long block is two thirds of the chat at most and scrolls in itself, a short one doesn't"
    p.go_to("The lamp in every language")
    pane, inks, seen = p.pane, {}, set()
    looked = {"python": "return self.oil", "rust": "pub fn lit", "go": "func (l", "sql": "SELECT lamp", "json": '"lamp": "north"', "css": "color: oklch", "html": "<h1>North"}
    long = None
    for f in through(p, 60):
        lines = [l for l in p.read(f, inside=pane)]
        for lang, said in looked.items():
            for l in lines:
                if said in l.text:
                    inks[lang] = {w.ink for w in l.words}
        part = lambda f: [l for l in p.read(f, inside=pane) if re.match(r"reading_\d+ = ", l.text.strip())]
        if part(f) and not long:
            p.scroll(pane, -120)
            p.rest(0.8)
            rows = part(p.now)
            long = min(l.seen.y for l in rows), max(l.seen.bottom for l in rows)
            p.shot(f"code-long-{p.name}.png")
            for _ in range(3):                  # (a slow machine shows the last turn of the wheel late: the block may still move with the page)
                last = part(p.now)[-1]
                p.scroll((last.rect.x + 40, last.seen.cy), 240)
                p.rest(0.8)
                if not p.now.find("reading_0 =", kind="text", inside=pane) and "reading_0 =" not in p.now.words(pane):
                    break
            else:
                raise Wrong("the block doesn't go on under the wheel")
        if len(inks) == len(looked) and long:
            break
    expect(len(inks) == len(looked), f"never seen: {set(looked) - set(inks)}")
    expect(all(len(v) > 1 for v in inks.values()), f"in one colour: {[k for k, v in inks.items() if len(v) < 2]}")
    expect(long, "the long block was never in sight")
    expect(long[1] - long[0] <= pane.h * 2 / 3 + 4, f"it's {long[1] - long[0]:.0f} tall in a chat of {pane.h:.0f}")


@check("6-70", "6-71", ways=BOTH, web=True, s=60)
def pictures_whole(p):
    "A picture a tool read is whole in its card, 360 tall at most, at one even margin; one in a reply stands under its path, a missing one says what it was"
    p.go_to("Three hundred pictures")
    pane, pics = p.pane, lambda f: [(Rect(*x[:4]), Rect(*x[4:8])) for x in f.raw["pic"]]
    alt = path = drawn = 0
    whole = []
    for f in through(p, 14):
        p.settle(0.2, 2)
        f = p.now
        words = f.words(pane)
        alt = alt or "Gone" in words
        path = path or "pictures/plain.png" in words
        whole += [a for a, b in pics(f) if pane.holds(b.cx, b.cy) and a.h > 60 and abs(a.h - b.h) < 1]
        for r in whole:
            expect(r.h <= 481 and r.x >= pane.x and r.right <= pane.right + 1, f"a picture at {r} in a chat of {pane}")
        if not drawn:
            # (what's pressed mustn't be on its way elsewhere)
            p.settle(0.5, 8)
        for fold in [l for l in p.read(inside=pane) if re.match(r"\d+ tool calls", tidy(l.text))][:1]:
            if not drawn:
                p.press((fold.rect.x + 8, fold.rect.cy))
                p.rest(0.5)
                p.settle(0.3, 3)
                inside = [a for a, b in pics(p.now) if pane.holds(b.cx, b.cy) and a.h > 100 and abs(a.h - b.h) < 1 and a.y > fold.rect.y]
                if inside:
                    drawn = 1
                    p.shot(f"pictures-whole-{p.name}.png")
                    expect(all(a.h <= 361 for a in inside), f"taller than 360: {inside}")
                    expect(len({round(a.x) for a in inside}) == 1, f"their left edges: {[round(a.x) for a in inside]}")
        if alt and path and drawn:
            break
    expect(whole, "no whole picture was in sight")
    expect(alt, "the missing one doesn't say what it was")
    expect(path, "the one in the reply doesn't say where it's from")
    expect(drawn, "no opened call had its picture")


@check("6-72", web=True)
def pictures_in_a_row(p):
    "Large, the arrows go to the picture before and after, = and 0 make it larger and as it was, and Escape gives the box the keys back"
    p.go_to("Three hundred pictures")
    pane, pics = p.pane, lambda f: [(Rect(*x[:4]), Rect(*x[4:8]), x[8]) for x in f.raw["pic"]]
    for f in through(p, 10):
        there = [q for q in pics(f) if pane.holds(q[1].cx, q[1].cy) and q[0].h > 60 and abs(q[0].h - q[1].h) < 1]
        if there:
            break
    p.settle(0.3, 5)
    p.press((there[-1][0].cx, there[-1][0].cy))
    p.until(lambda f: f.find("Close (Esc)"), "it large", 3)
    p.rest(0.6)
    big = lambda: max(pics(p.now), key=lambda q: q[0].w * q[0].h)
    which = lambda: int(re.search(r"(\d+) ?/ ?\d+", " ".join(l.text for l in p.now.lines if l.rect.y < 60)).group(1))
    first = which()
    p.key("left")
    p.rest(0.6)
    expect(which() == first - 1, f"the left arrow goes from {first} to {which()}")
    p.key("right")
    p.rest(0.6)
    expect(which() == first, "the right arrow isn't back at the first")
    fits = big()[0].w
    p.key("=")
    p.rest(0.5)
    expect(big()[0].w > fits * 1.05, f"= left it {big()[0].w:.0f} wide, from {fits:.0f}")
    p.key("0")
    p.rest(0.5)
    expect(abs(big()[0].w - fits) < 2, f"0 made it {big()[0].w:.0f} wide, from {fits:.0f}")
    p.key("esc")
    p.lack("Close (Esc)", 2)
    p.rest(0.4)
    p.type("keys")
    p.until(lambda f: p.box.value == "keys", "the box has the keys", 2)


@check("6-76", web=True, s=60)
def cards_in_words(p):
    "Opened, a call's card says what it did in words: a checklist, the address, what was looked for; never raw JSON or an escaped quote"
    p.go_to("One of every tool")
    pane, been, said = p.pane, set(), []
    folds = lambda f: [l for l in f.lines if re.match(r"\d+ tool calls", tidy(l.text)) and pane.holds(l.seen.cx, l.seen.cy) and l.seen.h > l.rect.h - 1]
    above = lambda l: (tidy(l.text), tidy(max((m for m in p.read(p.now, pane) if m.rect.bottom <= l.rect.y), key=lambda m: m.rect.y, default=l).text))
    for f in through(p, 60):
        for _ in range(8):
            fold = next((l for l in folds(p.now) if above(l) not in been), None)
            if not fold:
                break
            been.add(above(fold))
            p.press((fold.rect.x + 8, fold.rect.cy))
            p.rest(0.4)
    for f in through(p, 90, up=False):
        said.append(f.words(pane))
    whole = " ".join(said)
    for w in ('lamp oil "north wind"', "https://example.com", "Search chats", "Light all"):
        expect(w in whole, f"{w!r} is nowhere")
    for w in ('\\"', '{"', "mcp__", '"force"'):
        expect(w not in whole, f"raw: {whole[max(0, whole.find(w) - 40):][:100]!r}")


@check("3-44", "D-1", web=True)
def count_when_still(p):
    "The context count is there for a chat nothing runs in, and a turn changes it with the chat open"
    p.go_to("One of every tool")
    count = lambda f: next((l.text for l in f.lines if re.fullmatch(r"[\d.]+k? / \d+k", tidy(l.text))), None)
    was = p.until(count, "its count", 5)
    expect(was != "0 / 200k", "it's nothing")
    p.say(p.fresh("go on"))
    p.show("the clock keeps up", 15)
    p.until(lambda f: count(f) not in (None, was), "the count of the turn", 6)


@check("5-42", ways=BOTH, s=60)
def pictures_near(p):
    "Of eighty pictures by their files only those in sight and near it are read, as the chat opens and at each new place; each shows once it's there"
    def read():
        return set(re.findall(r'"op":"read_file","path":"[^"]*plate-(\d+)\.png', (p.rig.root / "apps" / p.name / "wire").read_text(errors="replace")))
    whole = lambda f: [r for r in (Rect(*x[:4]) for x in f.raw["pic"]) if r.w > 200 and r.y < p.pane.bottom and r.bottom > p.pane.y]
    p.go_to("Eighty plates by name")
    p.until(whole, "a picture", 6)
    p.rest(1)
    first = read()
    expect(1 <= len(first) <= 6, f"{len(first)} were read as it opened: {sorted(first, key=int)}")
    p.shot(f"pictures-near-{p.name}.png")
    for i in range(3):
        was = read()
        p.scroll(p.pane, -1.0 * p.pane.h)
        p.rest(0.5)
        p.until(whole, "the pictures of the next place", 5)
        p.rest(0.5)
        expect(len(read() - was) <= 6, f"{len(read() - was)} more were read for one screenful")
    # (far off at once: what's flown past isn't read)
    was = read()
    p.scroll(p.pane, -60000)
    p.until(lambda f: f.has("Show me the plates", p.pane), "its start", 6)
    p.until(whole, "the pictures there", 5)
    p.rest(1)
    more = {n for n in read() - was if int(n) < 60}
    expect(len(more) <= 8, f"{len(more)} of those it flew past were read")


@check("2-27", "P248-1", "6-84", web=True, s=60)
def started_with(p):
    "A chat started from outside has its prompt at its top in a box of its own, 260 points at most; past the box's end the chat scrolls"
    p.press(p.any("=New session", "New session"))
    p.rest(0.6)
    first = "FROM OUTSIDE " + p.fresh("beds")
    p.say(first + " " + " ".join(f"Look at bed {n} again and say what grows in it, and what doesn't." for n in range(1, 36)) + " That was the lastbed.\n")
    p.show("The short answer is", 20)
    p.done()
    p.again()                                   # (from its transcript, which is what says where it's from)
    p.show("The short answer is", 15)
    p.scroll(p.pane, -20000)
    line = lambda words: next(l for l in p.now.lines if words in l.text and l.rect.x > p.edge and l.rect.y > 48)
    p.show("Started with this prompt", 5)
    head, f = line("Started with"), p.now
    top = line("FROM OUTSIDE")
    p.shot("started-with.png")
    expect(any(r[2] > p.pane.w * 0.7 and r[3] <= 2 and top.rect.y < r[1] < line("The short answer").rect.y for r in f.raw["fill"]), "there's no rule under it")
    expect(top.rect.x - head.rect.x < 3, "its words are in a bubble")
    answer = line("The short answer")
    tall = answer.rect.y - head.rect.bottom
    expect(255 < tall < 340, f"the box is {tall:.0f} tall")
    expect(not f.find("lastbed", inside=p.pane), "the prompt's end shows before it's scrolled to")
    at = (top.rect.x + 200, top.rect.cy + 60)
    p.scroll(at, 5000)
    p.until(lambda f: f.find("lastbed", inside=p.pane), "the prompt's end in its box", 3)
    p.shot("started-with-end.png")
    expect(abs(line("The short answer").rect.y - answer.rect.y) < 1, "the chat scrolled with it")
    expect(p.now.find("Started with this prompt"), "the heading went")


def card_of(p, what, name):
    """A named button on a call's own line."""
    line = p.see(what, 6, inside=p.pane)
    return p.until(lambda f: f.find(name, kind="control", inside=Rect(p.edge, p.see(what, 6, inside=p.pane).rect.cy - 14, 2000, 28)), f"{name} beside {what}", 5)


@check("6-65", "5-37", web=True)
def spacing_kept(p):
    "Two lines sent are two lines, a blank one between makes another paragraph; bold, italic and both differ from plain and from each other"
    p.mine()
    a = p.fresh("one")
    p.press(p.box)
    p.type(a)
    p.key("enter")
    p.type("second")
    p.key("enter")
    p.key("enter")
    p.type("third with **heavy** then *slanted* then ***plenty*** of it")
    p.key("cmd+enter")
    p.until(lambda f: p.bubble(a, f) and p.box.value == "", "it's sent")
    p.show("The short answer is", 12)
    one, two, three = p.bubble(a), p.bubble("second"), p.bubble("third with")
    line, gap = two.rect.y - one.rect.y, three.rect.y - two.rect.y
    expect(12 < line < 26, f"the two lines are {line:.0f} apart")
    expect(line + 3 < gap < line * 2.2, f"the paragraph is {gap:.0f} under the last, its lines {line:.0f} apart")
    face = lambda w: next((x.face for x in three.words if w in x.text), None)
    faces = [face(w) for w in ("third", "heavy", "slanted", "plenty")]
    expect(len(set(faces)) == 4 and "*" not in three.text, f"{three.text!r}: faces {faces}")


@check("3-21", "6-220", web=True, s=60)
def to_background(p):
    "A command that's running has Background, one that's done none: pressed, the turn goes on at once, nothing's said to be interrupted and Processes has it"
    p.mine()
    p.say("STEPS 2 9")
    p.press(card_of(p, "Build part 1", "Send to background"))
    p.show("Step 2 of 2", 5)                    # (long before its nine seconds are over)
    running = p.rig.host().chats()[p.rig.ids.get(p.key_of_chat, p.key_of_chat)]["running_tasks"]
    expect(len(running) == 1, f"Processes hasn't got it: {running}")
    p.done(25)
    expect("nterrupted" not in p.now.words(p.pane), "it was interrupted")
    p.until(lambda f: not f.find("Send to background", kind="control", inside=p.pane), "no such button on what's done", 12)


@check("4-21", "D-9", web=True)
def question_once(p):
    "A question's form is in the chat once, with no line that says it again; answered, the form's gone"
    p.mine()
    p.say("QUESTION")
    p.need("Which sections should fold?", 6)
    p.rest(0.5)
    p.shot(f"question-once-{p.name}.png")
    words = p.now.words(p.pane)
    for w in ("Where should each app's category be stored?", "Which sections should fold?"):
        expect(words.count(w) == 1, f"{w!r} is there {words.count(w)} times")
    for w in ("Client only", "Docked", "Uncategorised"):
        p.press(w)
    p.press(p.need("=Answer"))
    p.show("Going with Client only", 6)
    p.gone("=Answer", 1)


@check("3-40", "4-4", web=True, own=True, s=60)
def limit_once(p):
    "A used-up limit is said once under the box, by its subscription's name and when it's back, however many messages wait for it"
    p.go_to("Stopped by a limit")
    p.rest(0.5)
    for n in range(3):
        p.say(p.fresh(f"wait {n}"))
        p.rest(0.6)
    p.rest(1)
    p.shot(f"limit-once-{p.name}.png")
    said = [l.text for l in p.now.lines if l.rect.x > p.edge and re.search(r"exhausted|hit your .*limit|usage limit", l.text, re.I)]
    expect(len(said) <= 2 and len({tidy(t) for t in said}) == len(said), f"it's said {len(said)} times: {said}")
    for n in range(3):
        p.show(f"wait {n}")
    p.need("Subscription Harbour is exhausted")
    p.press("=Subscriptions", inside=p.pane)
    p.until(lambda f: f.find("Add Subscription"), "Settings, at its Subscriptions page", 5)


@check("6-60", web=False, own=True, s=60)
def permission_waits(p):
    "A permission left alone through a lost connection still waits, in the chat and in the Inbox, and is answered then"
    p.mine()
    p.say("ASK")
    p.need("=Allow", 6)
    p.rig.link("near", "cut")
    p.rest(4)
    p.rig.link("near", "ok")
    p.rest(12)
    title = p.key_of_chat
    asks = p.rig.host("workshop").chats()[p.rig.ids[title]].get("asks")
    expect(asks, "its host has no ask any more, which is what the Inbox shows")
    allow = p.see("=Allow", 10, inside=p.pane)
    expect("Done, one file." not in p.now.words(p.pane), "it was answered by itself")
    p.press(allow)
    p.show("Done, one file.", 8)


@check("7-12", web=True, own=True)
def starts_unasked(p):
    "A chat that starts another does so at once: no card asks for it, and nothing's new in the Inbox; its task is that chat's prompt"
    p.go("Willow")
    words = p.fresh("lay out the bulbs")
    p.type('TOOL mesh start_session ' + json.dumps({"prompt": words + " please"}))
    p.key("cmd+enter")
    there = lambda: next((c["title"] for h in ("workshop", "attic") for c in p.rig.host(h).chats().values() if c.get("spawned_by") and words in json.dumps(c, ensure_ascii=False)), None)
    seen = []
    def look(f):
        seen.append(bool(f.find("=Allow", inside=p.pane)))
        return there()
    p.until(look, "the chat it starts", 10)
    p.done()
    expect(not any(seen) and not p.now.find("=Allow", inside=p.pane), "it asked first")
    begun = there()
    p.go(begun)
    p.until(lambda f: any(words in l.text and l.seen.meets(p.pane) and 60 < l.rect.y < p.box.rect.y for l in f.lines), "what it was asked, as that chat's prompt", 8)


@check("1-34", web=True, s=60)
def code_in_cards(p):
    "A command, an edit and a file read are coloured in their cards; a search's pattern is there as it was written, every backslash of it"
    p.mine()
    p.press(p.box)
    p.type("TOOLS 5")
    p.key("enter")
    p.type("SHELL grep -n 'def \\(now\\|then\\)' clock.py | head")
    p.key("cmd+enter")
    p.done(20)
    p.settle(0.4, 4)
    folds = [l for l in p.read() if re.match(r"\d+ tool calls", tidy(l.text))]
    if folds:
        p.press((folds[-1].rect.x + 8, folds[-1].rect.cy))
        p.rest(0.5)
    p.scroll(p.pane, 3000)
    p.rest(0.6)
    p.see("now\\(", 3, inside=p.pane)
    for what, button, said in (("Bash", "=Command", "def \\(now\\|then\\)"), ("Read", "=Output", "import time"), ("Edit", "=Diff", "OFFSET")):
        line = next(l for l in reversed(p.read()) if what in l.text and p.now.find(button, kind="control", inside=Rect(p.edge, l.rect.cy - 14, 2000, 28)))
        p.press(p.need(button, kind="control", inside=Rect(p.edge, line.rect.cy - 14, 2000, 28)))
        p.see(said, 3, inside=p.pane)
        p.rest(0.4)
        inks = {w.ink for l in p.read() if said in l.text for w in l.words}
        p.shot(f"code-in-cards-{button[1:]}-{p.name}.png")
        expect(len(inks) > 1, f"{button[1:]} is in one colour")
        p.press(p.need(button, kind="control", inside=Rect(p.edge, line.rect.cy - 14, 2000, 28)))
        p.rest(0.4)


@check("4-12", web=False, s=60, settings={"code_wrap": True})
def command_whole(p):
    "With Wrap long lines on, an opened command is all there, wrapped, with none of it under Copy"
    p.mine()
    tail = "".join(f"part{n:03d}" for n in range(70))     # (nowhere to break: each line goes as far as it may)
    p.press(p.box)
    p.type("SHELL echo " + tail)
    p.key("cmd+enter")
    p.done(15)
    p.settle(0.4, 4)
    p.press(p.now.find("=Command", kind="control", inside=p.pane, last=True))
    p.rest(0.5)
    head = p.now.find("=Command", kind="control", inside=p.pane, last=True)
    p.scroll(p.pane, head.rect.y - p.pane.y - 60)
    p.rest(0.6)
    p.shot(f"command-whole-{p.name}.png")
    head = p.now.find("=Command", kind="control", inside=p.pane, last=True)
    rows = [l for l in p.read() if l.rect.y > head.rect.bottom and re.search(r"part|\\d{3}", l.text)]
    rows = [l for l in rows if l.words[0].face == rows[0].words[0].face]
    said = "".join(l.text.strip() for l in rows)
    lost = [n for n in range(70) if f"part{n:03d}" not in said]
    expect(not lost, f"parts {lost[:5]}… of it can't be seen")
    expect(all(l.seen.w >= l.rect.w - 1 for l in rows), "a line of it is cut")
    p.move((rows[1].rect.x + 60, rows[1].rect.cy))
    p.rest(0.6)
    p.shot(f"command-copy-{p.name}.png")
    copy = [t.rect for t in p.now.texts if t.icon and "copy" in t.icon and head.rect.bottom < t.rect.cy < rows[-1].rect.bottom]
    expect(copy, "no Copy with the pointer on it")
    expect(not any(min(l.rect.right, c.right) - max(l.rect.x, c.x) > 2 and min(l.rect.bottom, c.bottom) - max(l.rect.y, c.y) > 2 for l in rows for c in copy), "some of it is under Copy")


@check("5-30", web=False, s=60)
def folds_ten_times(p):
    "A run of calls pressed ten times, quickly, near the end and further up: its line's in one place in every frame"
    p.mine()
    p.say("TOOLS 8")
    p.done(20)
    p.settle(0.4, 4)
    runs = lambda f: [l for l in f.lines if re.match(r"\d+ tool calls", tidy(l.text)) and p.pane.holds(l.seen.cx, l.seen.cy)]
    for up in (0, -60, 59):
        if up:
            p.scroll(p.pane, up)
            p.rest(0.8)
        line = runs(p.now)[-1]
        w = p.watch()
        for _ in range(10):
            p.press((line.rect.x + 8, line.rect.cy))
            p.rest(0.08)
        p.rest(0.5)
        for f in w.stop().frames:
            now = min(runs(f), key=lambda l: abs(l.rect.y - line.rect.y), default=None)
            expect(now and abs(now.rect.y - line.rect.y) <= 0.51, f"scrolled {up}: its line moved {0 if not now else now.rect.y - line.rect.y:+.1f} pt")


@check("1-45", web=False, own=True, s=60)
def chat_gone(p):
    "A chat its host hasn't any more says so once, by the host's name and with New chat, and no more lines come"
    p.mine()
    chat = p.rig.ids[p.key_of_chat]
    p.say(p.fresh("soon gone"))
    p.show("The short answer is", 12)
    p.done()
    p.quit()
    print("delete:", p.rig.host("workshop").ask("delete", session=chat))
    p.start()
    p.until(lambda f: "no longer has this chat" in f.words(), "it said", 10)
    p.need("New chat")
    p.rest(8)
    words = p.now.words()
    expect(words.count("no longer has this chat") == 1, "it's said more than once")
    expect(chat[:8] not in words, "its id is on screen")


@check("2-33", web=False, s=60, settings={"text_scale": 2.0})
def last_lines_whole(p):
    "At the largest text the last line of a command, its output and an error is whole in its box, with the usual room under it"
    p.mine()
    p.press(p.box)
    p.type("SHELL printf 'first\\ngrey pigs jump by\\n'; exit 3")
    p.key("cmd+enter")
    p.done(15)
    p.settle(0.4, 4)
    for button, last in (("=Error", "grey pigs jump by"), ("=Command", "printf")):
        p.press(p.until(lambda f: f.find(button, kind="control", inside=p.pane, last=True), button[1:], 4))
        p.rest(0.6)
        p.shot(f"last-lines-{button[1:]}-{p.name}.png")
        head = p.now.find(button, kind="control", inside=p.pane, last=True)
        line = min((l for l in p.read() if last in l.text and l.rect.y > head.rect.bottom), key=lambda l: l.rect.y)
        ground = p.now.fill(line.rect.x + 2, line.rect.y + 2)
        expect(line.seen.h >= line.rect.h - 0.5, f"{line.text!r} is cut: {line.seen.h:.0f} of {line.rect.h:.0f}")
        expect(p.now.fill(line.rect.x + 2, line.rect.bottom + 5) == ground, f"no room under {line.text!r}")
        p.press(head)
        p.rest(0.4)


@check(web=True, s=60)
def open_card_even(p):
    "A tool call's open Command and Output have as much room under them as at their sides, and an argument's name starts where the card's own name does"
    p.mine()
    p.press(p.box)
    p.type("SHELL [timeout 5000] printf 'grey pigs jump by\\n'")
    p.key("cmd+enter")
    p.done(15)
    p.settle(0.4, 4)
    for button, last in (("=Output", "grey pigs jump by"), ("=Command", "timeout")):
        p.press(p.until(lambda f: f.find(button, kind="control", inside=p.pane, last=True), button[1:], 4))
        p.rest(0.8)
        p.shot(f"open-card-{button[1:]}-{p.name}.png")
        head = p.now.find(button, kind="control", inside=p.pane, last=True)
        lines = [l for l in p.read() if l.rect.y > head.rect.bottom]
        line = min((l for l in lines if last in l.text), key=lambda l: l.rect.y)
        name = next(l for l in p.read() if l.text.startswith("Bash") and abs(l.rect.y - head.rect.y) < 12)
        if last == "timeout":
            expect(abs(line.rect.x - name.rect.x) < 1, f"timeout starts at {line.rect.x:.1f}, the card's name at {name.rect.x:.1f}")
        else:
            # (the boxes the words stand in, from the smallest: the output's own, then the card's)
            boxes = sorted((r for r in (Rect(*f[4:8]) for f in p.now.raw["fill"]) if r.holds(line.rect.x + 2, line.rect.cy) and r.w > 60), key=lambda r: r.w * r.h)
            own = boxes[0]
            card = next(r for r in boxes if r.holds(name.rect.x + 1, name.rect.cy))
            side, foot = own.x - card.x, card.bottom - own.bottom
            expect(abs(foot - side) <= 1, f"{side:.1f} at its side, {foot:.1f} under it")
        p.press(head)
        p.rest(0.5)


@check("1-54", "1-53", web=True, s=60)
def cleared_counts_nothing(p):
    "A conversation filled past its model's window and cleared with /clear counts nothing of the old one: hi goes and is answered"
    p.mine()
    p.on_model("Opus 5.6")
    p.say("FILL 210")
    p.see("Context Exhausted", 10)
    p.done()
    p.press(p.box)
    p.type("/clear")
    p.rest(0.4)
    p.key("cmd+enter")
    p.gone("Context Exhausted", 10)
    p.rest(1)
    # (nothing's pressed: the new session's box has the keys, and shows it)
    if p.name.startswith("app") or hasattr(p, "verb"):
        expect(p.now.carets, "the new session's box has no caret")
    hi = p.fresh("hi")
    p.type(hi)
    p.until(lambda f: p.box.value == hi, "it in the box", 3)
    p.key("cmd+enter")
    p.until(lambda f: p.bubble(hi, f), "it in the chat", 5)
    p.show("The short answer is", 12)
    p.lack("Context Exhausted")


@check("4-18", web=False, s=60)
def bar_to_the_end(p):
    "The scrollbar dragged to its end from far up shows the last message, and what comes then is followed"
    p.mine()
    p.say("LONG 12")
    p.done(40)
    p.rest(1)
    p.scroll(p.pane, -900)
    p.rest(0.8)
    x = p.pane.right - 6
    p.move((x, p.pane.cy))
    p.rest(0.5)
    p.shot(f"bar-{p.name}.png")
    fills = [y for y in range(int(p.pane.y) + 4, int(p.pane.bottom) - 4, 4) if p.now.fill(x, y) != p.now.fill(p.pane.right - 16, y)]
    expect(fills, "no scrollbar")
    p.drag((x, (fills[0] + fills[-1]) / 2), (x, p.pane.bottom + 60))
    p.rest(0.8)
    words = p.fresh("and now")
    p.say(words + " LONG 3")
    p.done(20)
    p.rest(0.5)
    last = max(p.read(), key=lambda l: l.rect.bottom)
    expect(last.seen.h >= last.rect.h - 1 and p.pane.bottom - last.rect.bottom < 60, f"its last line {last.text!r} isn't at the end")


@check("6-99", "3-19", web=True, own=True, s=70)
def taken_where(p):
    "A message sent into the turn stands where it was taken in: over what answers it, under what was there, and no longer grey"
    p.mine()
    first = p.fresh("begin")
    p.say(first + " STEPS 6 3")
    p.show("Step 2 of 6", 12)
    words = p.fresh("mind the gap")
    p.say(words)
    b = p.until(lambda f: p.bubble(words, f), words)
    grey = p.now.fill(b.rect.x + 1, b.rect.y - 3)
    from .sending import queued_over
    p.press(queued_over(p, words, ("Send now", "go-up"))[1][0])
    p.show("Also doing what you sent: " + words[:12], 10)
    p.rest(0.6)
    p.shot(f"taken-where-{p.name}.png")
    at = [l for l in p.read() if words in l.text]
    mine = next(l for l in at if "Also doing" not in l.text)
    answer = next(l for l in p.read() if "Also doing" in l.text)
    expect(mine.rect.y < answer.rect.y, "it's under what answers it")
    expect(any("Step" in l.text and l.rect.y < mine.rect.y for l in p.read()), "it's over what was there before it")
    expect(p.now.fill(mine.rect.x + 1, mine.rect.y - 3) != grey, "it's still grey")
    p.key("esc")


@check("7-34", "D-19", web=True, own=True)
def dismissed_shown(p):
    "In its chat an ask dismissed says so, and one answered says with what; never a tag, also once it's opened again"
    from . import inbox
    seen = {}
    for how in ("dismiss", "press"):
        title, ask, chat = inbox.raise_(p, title=None)
        h = p.rig.host("workshop")
        if how == "dismiss":
            print(h.ask("inbox_dismiss", ask=ask))
        else:
            print(h.ask("inbox_press", ask=ask, button=0))
        seen[how] = chat
    for again in (False, True):
        for how, said in (("dismiss", "You dismissed it without answering"), ("press", "First")):
            p.go_to(seen[how])
            p.show(said, 10, inside=p.pane)
            words = p.now.words(p.pane)
            expect("<baude" not in words and "<dismissed" not in words and "/>" not in words, f"a tag: {words[-300:]}")
        if not again:
            p.again()


@check("5-44", web=False, ways=(DARK,), s=60)
def jpeg_being_read(p):
    "A JPEG an agent reads is on its card at once, though the result waits for a command beside it, from outside the chat's folder too; and still once it's come"
    if sys.platform != "darwin":
        return
    at = p.rig.root / "elsewhere"
    at.mkdir(exist_ok=True)
    (at / "a.png").write_bytes(fake_claude.picture(998, 2576))
    subprocess.run(["sips", "-s", "format", "jpeg", str(at / "a.png"), "--out", str(at / "all_4.jpg")], check=True, capture_output=True)
    p.go_to("Repaint the hands")
    p.done()
    pics = lambda f, least: [x for x in f.raw["pic"] if p.pane.holds(x[0] + x[2] / 2, x[1] + min(x[3], 80) / 2) and x[3] > least]
    p.say(f"BESIDE {at}/all_4.jpg 12")
    try:                                        # (small on the closed run's line, then on its card)
        p.until(lambda f: pics(f, 30), "the picture on the run's line while it's read", 6)
        p.press("2 tool calls")
        p.need("Wait for the kiln", 4)
        p.scroll(p.pane, 3000)
        p.until(lambda f: pics(f, 300), "the picture on its card while it's read", 4)
        expect(not p.now.has("Seen."), "it came only with the result")
    finally:
        p.settle(0.4, 3)
        p.shot("jpeg-being-read.png")
    was = pics(p.now, 300)[-1][2:4]
    p.need("Seen.", 25)
    p.settle(0.4, 4)
    p.shot("jpeg-read.png")
    now = [x[2:4] for x in pics(p.now, 60)]
    expect(now == [was], f"{was} while it was read, {now} after")


@check("5-44", web=False, own=True, s=70)
def large_over_its_window(p):
    "A picture opened in a chat's own window is large over that one; from a document it's over the document, and Esc closes only the picture"
    from . import reading
    p.go_to("Repaint the hands")
    p.key("cmd+n")
    p.until(lambda f: len(p.windows) == 2, "a second window", 4)
    p.window(1)
    p.until(lambda f: f.find("Juniper"), "its list", 8)
    p.mine()
    p.say("PICTURE")
    p.done(12)
    p.settle(0.5, 4)
    pics = lambda f: [Rect(*x[:4]) for x in f.raw["pic"] if p.pane.holds(x[0] + x[2] / 2, x[1] + x[3] / 2) and x[3] > 60]
    one = pics(p.now)[-1]
    p.press((one.cx, one.cy))
    p.see("Close (Esc)", 3)
    p.window(0)
    p.rest(0.3)
    expect(not p.now.find("Close (Esc)"), "it's over the first window")
    p.window(1)
    p.key("esc")
    p.gone("Close (Esc)", 3)
    # (a page of notes with a picture in it)
    folder = p.rig.root / "home/projects/clock"
    (folder / "README.md").write_text((folder / "README.md").read_text() + f"\n![The tower]({folder}/docs/tower.png)\n")
    p.go_to("Files by their names")
    reading.to_top(p)
    p.press(reading.word_at(p, "README.md"))
    p.see("What's in", 4)
    p.rest(1.5)
    p.shot("doc-picture.png")
    top = next(l for l in p.now.lines if "What's in" in l.text).rect
    there = [Rect(*x[:4]) for x in p.now.raw["pic"] if x[3] > 100 and x[1] > top.bottom and x[0] >= top.x - 4]
    expect(there, "the document has no picture")
    p.press((there[-1].cx, max(there[-1].y + 20, top.bottom + 60)))
    p.see("Close (Esc)", 3)
    p.rest(0.5)
    p.shot("doc-picture-large.png")
    p.key("esc")
    p.rest(0.6)
    p.show("What's in")


@check("2-35", web=False, own=True, s=60)
def sharpened(p):
    "A picture opened large is there at once and then its own file's, 4000 wide, in the same place at the same zoom"
    from .composer import picture
    p.mine()
    big = picture("tower-large.png", 4000, 2625)
    for d in (p.rig.root / "home/projects").iterdir():
        (d / "docs").mkdir(exist_ok=True)
        (d / "docs/tower.png").write_bytes(open(big, "rb").read())
    p.say("PICTURE")
    p.done(12)
    p.rest(1)
    pics = lambda f: [Rect(*x[:4]) for x in f.raw["pic"]]
    here = lambda f: [r for r in pics(f) if p.pane.holds(r.cx, r.cy) and r.h > 60]
    p.until(here, "its small one in the chat", 8)
    p.settle(0.3, 5)
    one = here(p.now)[-1]
    w = p.watch()
    p.press((one.cx, one.cy))
    p.see("Close (Esc)", 3)
    p.until(lambda f: "4000×2625" in f.words(), "its original", 8)
    p.rest(0.4)
    frames = w.stop().frames
    large = lambda f: max(pics(f), key=lambda r: r.w, default=Rect(0, 0, 0, 0))
    last = large(frames[-1])
    out = next(i for i, f in enumerate(frames) if abs(large(f).w - last.w) < 1)
    # (a file that's read quickly is there before the picture has landed: the small one was what flew)
    own = next(i for i, f in enumerate(frames) if "4000×2625" in f.words())
    expect(any("640×420" in f.words() and large(f).w > one.w for f in frames[:own]), "it wasn't there before its original was")
    wide = [large(f).w for f in frames[:out + 1]]
    expect(all(b > a - 1 for a, b in zip(wide, wide[1:])), f"it jumped on its way: {wide}")
    for f in frames[out:]:
        r = large(f)
        expect(abs(r.x - last.x) < 1 and abs(r.w - last.w) < 1 and abs(r.y - last.y) < 1, f"it moved as it sharpened: {r} then {last}")
    from person import PRECISE
    p.scroll((last.cx, last.cy), -50)
    p.until(lambda f: "125%" in f.words(), "wheel zoom", 3)
    with p.held("cmd"):
        p._wheel(0, 20, PRECISE)
    p.until(lambda f: "138%" in f.words(), "precise zoom about the pointer", 3)
    p.key("=")
    p.until(lambda f: large(f).w > last.w * 1.5, "it to zoom", 3)
    p.key("esc")
    p.gone("Close (Esc)", 3)


@check("7-37", "D-23", web=False, s=60)
def second_of_two(p):
    "The same picture shown twice: the second pressed, it's from the second that it grows, and back into it it goes"
    p.mine()
    for _ in range(2):
        p.say("PICTURE")
        p.rest(0.5)
        p.done(12)
    p.rest(1)
    pics = lambda f: [Rect(*x[:4]) for x in f.raw["pic"]]
    there = lambda: sorted((r for r in pics(p.now) if p.pane.holds(r.cx, r.cy) and r.h > 60), key=lambda r: r.y)
    if len(there()) < 2:
        p.scroll(p.pane, -200)
        p.rest(0.8)
    second = there()[-1]
    w = p.watch()
    p.press((second.cx, min(second.cy, p.pane.bottom - 20)))
    p.see("Close (Esc)", 3)
    p.rest(0.5)
    p.key("esc")
    p.gone("Close (Esc)", 3)
    p.rest(0.5)
    large = [max(pics(f), key=lambda r: r.w * r.h) for f in w.stop().frames if pics(f)]
    grown = [r for r in large if r.w > second.w + 2]
    expect(grown, "it never grew")
    near = lambda r: abs(r.cy - second.cy) / max(r.w / second.w, 1)
    expect(grown[0].w > second.w * 1.6 or abs(grown[0].cy - second.cy) < 120, f"it came from {grown[0]}, not {second}")
    expect(abs(grown[-1].cy - second.cy) < 120, f"it went to {grown[-1]}, not {second}")
    expect(any(abs(r.y - second.y) < 1 and abs(r.w - second.w) < 1 for r in there()), "it isn't back in its place")
    p.need("PICTURE", inside=p.pane)


@check("5-38", web=True, own=True, s=70)
def markdown_alike(p):
    "The same Markdown in a reply and in an ask in the Inbox has the same sizes, faces and gaps, and no # or ** is seen"
    from . import inbox
    text = "# Big\n\n## Middle\n\n### Small\n\nPlain and **bold** words.\n\n- one\n  - inner\n\n3. three\n4. four\n\n> quoted\n\n`code` here"
    title, _, _ = inbox.raise_(p, body=text)
    def measured(where):
        p.rest(0.6)
        out = {}
        for w in ("Big", "Middle", "Small", "Plain", "inner", "three", "four", "quoted", "code"):
            l = next((l for l in p.now.lines if l.rect.meets(where) and any(x.text.strip().startswith(w) for x in l.words)), None)
            expect(l, f"{w!r} isn't there")
            x = next(x for x in l.words if x.text.strip().startswith(w))
            out[w] = (round(x.size, 1), x.face, l.rect.y)
        said = p.now.words(where)
        expect("**" not in said and "# " not in said, f"raw: {said[-200:]!r}")
        top = out["Big"][2]
        return {k: (a, b, round(y - top)) for k, (a, b, y) in out.items()}
    p.mine()
    p.press(p.box)
    p.type("SHELL printf '" + text.replace("\n", "\\n") + "\\n\\n'")
    p.key("cmd+enter")
    p.done(12)
    p.show("(exit 0)", 6, inside=p.pane)
    p.rest(0.5)
    card = p.now.find("=Command", kind="control", inside=p.pane, last=True)
    in_chat = measured(Rect(p.edge, card.rect.bottom + 8, 2000, p.pane.bottom - card.rect.bottom - 8))
    p.shot(f"markdown-chat-{p.name}.png")
    inbox.find_ask(p, inbox.whole(p), title)
    p.press(p.need("Show more"))
    p.show("quoted", 3)
    p.settle(0.3, 4)
    p.shot(f"markdown-inbox-{p.name}.png")
    in_box = measured(Rect(p.edge, 60, 2000, 2000))
    expect(in_chat == in_box, f"{in_chat}\n{in_box}")


@check("1-50", "7-10", web=True, own=True)
def mode_refused(p):
    "A permission mode the agent refuses is put back, with the reason said once, and it's the real one after opening the chat again"
    p.mine()
    p.say("NOAUTO SLOW 10")
    p.until(p.is_working, "working", 6)
    p.done()
    head = Rect(p.edge, 0, 2000, 44)
    p.press(p.any("=Manual", inside=head))
    p.press(p.need("=Auto"))
    p.until(lambda f: "switch to Auto" in f.words(), "the reason", 6)
    p.shot(f"mode-refused-{p.name}.png")
    expect(p.now.words().count("switch to Auto") == 1, "it's said more than once")
    p.until(lambda f: f.find("Manual", inside=head), "the mode it was in", 3)
    p.again()
    p.until(lambda f: f.find("Manual", inside=head), "the real mode after a restart", 10)


def on_codex(p):
    """A new session of its own on a Codex model."""
    head = Rect(p.edge, 0, 2000, 44)
    p.press(p.any("=New session", "New session"))
    p.rest(0.6)
    p.press(p.any("Opus", "Sonnet", "Haiku", "Fable", inside=head))
    p.rest(0.4)
    p.type("codex")
    p.rest(0.3)
    p.key("enter")
    p.until(lambda f: f.find("Codex", inside=head), "a Codex model in the header", 3)
    return head


@check("1-46", "4-10", "2-36", web=True, own=True, s=60)
def codex_said(p):
    "Codex's own log isn't in the chat, but for one plain line that its model can't be used; its calls say what they do; its reply of a hundred words comes whole"
    on_codex(p)
    p.say("LOG LOOK PARAGRAPH")
    p.until(lambda f: "word100" in f.words(p.pane), "the reply's end", 20)
    p.done()
    p.shot(f"codex-said-{p.name}.png")
    said = " ".join(l.text for l in p.read())
    left = [f"word{i}" for i in range(1, 101) if not re.search(rf"\bword{i}\b", said)]
    expect(not left, f"not in the reply: {left}")
    for own in ("codex_core", "codex_otel", "analytics", "metadata", "lampwick", "timestamp", '"level"'):
        expect(own not in said, f"its log's {own} is in the chat")
    expect(len(re.findall(r"ChatGPT", said)) == 1, f"that its model can't be used is said {len(re.findall('ChatGPT', said))} times")
    p.press(next(l for l in p.now.lines if re.fullmatch(r"\d tool calls", l.text.strip())))
    p.need("Search wick in docs", 3, inside=p.pane)
    p.rest(0.4)
    p.shot(f"codex-calls-{p.name}.png")
    said = " ".join(l.text for l in p.read())
    for line in ("Read lamp.py", "List docs", "Search wick in docs", "make lamp"):
        expect(line in said, f"no card says {line}")
    expect("zsh -lc" not in said, "the shell round a command is said")
    long = next((l for l in p.read() if "for f in" in l.text), None)
    expect(long and "part29" not in long.text and long.rect.h < 30, f"a long command isn't cut on one line: {long and long.text[:200]}")


@check("7-10", web=True, own=True, s=60)
def codex_mode(p):
    "Codex's mode changed while a command waits to be allowed: the turn goes on by itself and the command runs with no card"
    head = on_codex(p)
    p.say("RUN")
    p.need("Allow", 10, inside=p.pane)
    p.shot(f"codex-mode-1-{p.name}.png")
    p.press(p.any("=Manual", inside=head))
    p.press(p.need("Bypass"))
    p.until(lambda f: not f.find("Allow", inside=p.pane) and f.find("Bypass", inside=head), "the card gone and the mode in the header", 10)
    p.done()
    p.rest(0.5)
    p.shot(f"codex-mode-2-{p.name}.png")
    expect("Done:" in p.now.words(p.pane), "it didn't go on")
