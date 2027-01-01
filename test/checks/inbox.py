"""The Inbox: answering asks, their pages, what waits and what runs. D-36 to D-39, D-9, D-43."""
import collections, contextlib, json, os, re, time
from checks import *
import re
from checks import composer



def raise_(p, body="Which of them?", buttons=("First", "Second"), title=None, chat=None, **more):
    """An ask of a chat no other check uses: (title, its id, its chat's title)."""
    title = title or p.fresh("Ask").replace("-", " ") + "?"
    whose = chat or p.spare()
    h = p.rig.host("workshop")
    session = p.rig.ids[p.key_of_chat]
    with contextlib.closing(h):
        with h.as_(session) as own:
            a = own.ask("inbox_raise", session=session, title=title, body=body, buttons=[b if isinstance(b, dict) else {"label": b} for b in buttons], **more)["ask"]
    return title, a, whose


def host_ask(p, ask, op="inbox", **more):
    """The ask as the host has it; or something its chat does with it."""
    h = p.rig.host("workshop")
    with contextlib.closing(h):
        a = next(a for a in h.ask("inbox")["asks"] if a["id"] == ask)
        if op == "inbox":
            return a
        with h.as_(a["session"]) as own:
            return own.ask(op, ask=ask, **more)


def until_host(p, ask, ready, what, s=6):
    end = time.time() + s * rigs.longer()
    while True:
        a = host_ask(p, ask)
        if ready(a):
            return a
        if time.time() > end:
            raise Wrong(f"the host never had {what}: {json.dumps(a)[:300]}")
        time.sleep(0.1)


def inbox(p, find=None):
    """The Inbox open, narrowed to what says `find`."""
    p.need("Inbox")
    p.press("Inbox", inside=Rect(0, 40, p.edge, 200))
    p.settle(0.2, 6)
    if not p.now.find("Search the Inbox", role="field"):       # (an ask's page is in front)
        p.press("Inbox", inside=Rect(p.edge, 40, 2000, 60))
        p.rest(0.3)
    if not p.now.find("Search the Inbox", role="field"):       # (it's where it was left: further down)
        p.scroll(right(p), -40000)
    p.need("Search the Inbox", role="field")
    if find:
        look_for(p, find)
        p.see(find, kind="text", inside=right(p))
    p.settle(0.2, 6)


def look_for(p, words):
    p.press("Search the Inbox", role="field")
    p.key("cmd+a")
    p.type(words)
    p.until(lambda f: f.field and f.field.value == words, f"{words!r} in the search")
    p.settle(0.25, 6)


def right(p):
    return Rect(p.edge, 84, p.now.size[0] - p.edge, p.now.size[1] - 84)


def box_of(p, **how):
    return p.see("Answer this in words", role="field", **how)


@check("6-185", "5-57", "6-186", web=True)
def ask_in_words(p):
    "An ask answered in words goes at once, once, and leaves the open list."
    for _ in range(2):
        title, ask, _chat = raise_(p)
        inbox(p, title)
        p.press(box_of(p))
        said = p.fresh("answer")
        p.type(said)
        p.see(said)
        p.key("enter")
        p.lack("First", 1.5, inside=right(p))
        a = until_host(p, ask, lambda a: a["status"] == "answered", "the answer")
        expect(a["answer"]["text"] == said and len(a["comments"]) == 1, f"it has {a}")


@check("7-45", "D-37", "6-186", web=True)
def reply_grows(p):
    "A reply wraps and grows, ⇧↩ breaks it, and nothing of it's out of sight."
    title, ask, _chat = raise_(p)
    inbox(p, title)
    box = p.press(box_of(p))
    was = box.rect.h
    words = " ".join(f"word{i}" for i in range(50))
    for part in re.findall(r".{1,40}", words):
        p.type(part)
    p.rest(0.4)
    f = p.now.field
    expect(f and f.rect.h > was + 30, f"the box is {f and f.rect.h} high, it was {was}")
    for w in ("word0", "word25", "word49"):
        p.see(w, inside=f.rect)
    tall = f.rect.h
    p.key("shift+enter")
    p.type("under")
    p.rest(0.3)
    expect(p.now.field.rect.h > tall, "it isn't so")
    expect(host_ask(p, ask)["answer"] is None, "⇧↩ sent it")


@check("3-62", "D-43", web=True)
def button_with_form(p):
    "A button sends the form's values with it."
    form = [{"name": "how_many", "type": "number"}, {"name": "really_sure", "type": "bool"}, {"name": "colour", "type": "choice", "choices": ["Red", "Green"]}]
    title, ask, _chat = raise_(p, buttons=("Do it",), form=form)
    inbox(p, title)
    p.press("really_sure")
    p.press("Red", kind="control")
    p.press("Green")
    p.gone("=Red", 3)                                         # (the list shut: till then a press only shuts it)
    at = p.see("how_many", kind="text")
    p.press((right(p).right - 90, at.rect.cy))
    p.type("12")
    p.rest(0.2)
    p.press("Do it")
    p.lack("Do it", 1.5)
    a = until_host(p, ask, lambda a: a["status"] == "answered", "the answer")
    v = a["answer"]["values"]
    expect(v.get("really_sure") is True and v.get("colour") == "Green" and str(v.get("how_many")) in ("12", "12.0"), f"it has {v}")


@check("asks-while-typing", "4-79", web=True)
def typing_as_asks_come(p):
    "What's typed under an ask stays, at its place, as asks come, change and go."
    word = p.fresh("kite")
    for i in range(5):
        raise_(p, title=f"{word} under {i}")
    title, ask, _chat = raise_(p, title=f"{word} zero")
    inbox(p, title)
    look_for(p, word)
    p.settle(0.4, 6)
    f = p.until(lambda f: f.find(title, kind="text", inside=right(p)), title)
    box = min((c for c in p.now.controls if c.role == "field" and c.name.startswith("Answer this")), key=lambda c: abs(c.rect.y - f.rect.y - 120))
    p.press(box)
    p.until(lambda f: f.field and f.field.name.startswith("Answer this"), "the caret in the reply")
    p.rest(0.2)
    was = p.now.field.rect.y
    words = "a reply that's written while others come"
    others = []
    for i, ch in enumerate(words):
        p.type(ch)
        if i % 9 == 4:
            others.append(raise_(p, title=f"{word} {i}"))
        if i == 20:
            host_ask(p, others[0][1], "inbox_revise", body="Changed.", buttons=[{"label": "Other"}])
        if i == 30:
            host_ask(p, others[1][1], "inbox_dismiss", quiet=True)
        if i > 5:
            f = p.now.field
            expect(f and abs(f.rect.y - was) < 1.5, f"the box is at {f and f.rect.y}, it was at {was}, after {i} letters")
    p.until(lambda f: f.field and f.field.value == words, "all of what's typed in the box")
    p.key("enter")
    a = until_host(p, ask, lambda a: a["status"] == "answered", "the answer")
    expect(a["answer"]["text"] == words, "it isn't so")


@check("asks-while-typing", web=True)
def scrolled_away(p):
    "A reply scrolled out of sight has its words and the keys when it's back, and one left for the search doesn't take them."
    word = p.fresh("away")
    made = [raise_(p, title=f"Row {i} {word}") for i in range(6)]
    inbox(p, word)
    p.settle(0.3, 6)
    p.press(min((c for c in p.now.controls if c.role == "field" and c.name.startswith("Answer this")), key=lambda c: c.rect.y))
    p.type("half")
    p.until(lambda f: f.field and f.field.value == "half", "what's typed")
    p.scroll(right(p), 1500)
    p.until(lambda f: not f.field, "it scrolled off")
    p.rest(0.7)
    p.scroll(right(p), -3000)
    p.until(lambda f: f.field and f.field.value == "half", "the reply again, with the keys")
    p.type(" of it")
    p.until(lambda f: f.field and f.field.value == "half of it", "the rest of it")
    p.press("Search the Inbox", role="field")
    p.type("x")
    host_ask(p, made[0][1], "inbox_revise", body="Changed.")
    p.rest(0.4)
    expect(p.now.field and p.now.field.value.endswith("x") and "away" in p.now.field.value, f"the search says {p.now.field and p.now.field.value!r}")


@check("5-60", web=True)
def wheel_over_anything(p):
    "The list scrolls with the pointer over a reply box, a menu's button, a title or a button."
    for i in range(6):
        raise_(p, title=f"{p.fresh('Wheel')} wheel")
    inbox(p, "wheel")
    p.settle(0.3, 6)
    for name, how in (("Answer this in words", {"role": "field"}), ("Forward", {}), ("First", {}), ("Which of them?", {}), ("wheel", {"kind": "text", "last": True})):
        at = p.see(name, inside=right(p), **how).rect
        was = [round(t.rect.y) for t in p.now.texts if t.rect.x > p.edge and t.rect.y > 90]
        for dy in (90, -90):
            p.scroll((at.x + 12, at.cy), dy)
            p.until(lambda f: [round(t.rect.y) for t in f.texts if t.rect.x > p.edge and t.rect.y > 90] != was, f"it scrolling over {name}", 2)
            p.settle(0.15, 3)
            was = [round(t.rect.y) for t in p.now.texts if t.rect.x > p.edge and t.rect.y > 90]


@check("7-43", "D-36", "6-184", "3-58", "4-49", web=True)
def page_of_an_ask(p):
    "A press on an ask's words opens it in a tab, the caret in its reply; its button closes the tab."
    title, ask, _chat = raise_(p, body="Some words to press on.")
    for _ in range(2):
        inbox(p, title)
        p.press("Some words to press on.", kind="text")
        p.until(lambda f: f.field and f.field.name.startswith("Answer this") and f.field.rect.y > f.size[1] - 120, "the caret in the reply at the foot")
        p.type("x")
        p.key("backspace")
        bar = Rect(p.edge, 40, p.now.size[0] - p.edge, 45)
        p.press("Inbox", inside=bar)
        p.see("Search the Inbox", role="field")
        p.press(title[:12], inside=bar, role="button")
        p.until(lambda f: f.field and f.field.name.startswith("Answer this"), "its page, by its tab")
        if isinstance(p, Web):                      # (a browser's own key: its tab would close)
            p.press("Inbox", inside=bar)
        else:
            p.key("cmd+w")
        p.see("Search the Inbox", role="field")
    p.press("Some words to press on.", kind="text")
    p.until(lambda f: f.field and f.field.name.startswith("Answer this"), "its page")
    p.press("Second")
    p.lack("Some words to press on.", 2)
    until_host(p, ask, lambda a: a["status"] == "answered" and a["answer"]["label"] == "Second", "the answer")


@check("3-59", "6-188", "7-44", web=True)
def cut_ask(p):
    "A long ask is cut with Show more, its buttons whole; Show less folds it."
    title, ask, _chat = raise_(p, body="\n\n".join(f"Paragraph {i} of it." for i in range(30)))
    inbox(p, title)
    p.see("First")
    expect(not p.now.has("Paragraph 25 of it."), "it isn't so")
    p.press("Show more")
    p.see("Paragraph 5 of it.")
    p.see("Paragraph 12 of it.")
    p.scroll(right(p), 4000)
    p.press("Show less")
    p.lack("Paragraph 25 of it.", 2)
    title, ask, _chat = raise_(p, body="A short one.")
    p.scroll(right(p), -8000)
    look_for(p, title)
    p.see("A short one.")
    p.lack("Show more", 1)


@check("6-194", "D-38", "4-63", web=True)
def dismiss_quietly(p):
    "Dismiss, and Dismiss Without Telling beside it; both are under Dismissed after."
    for quiet in (True, False):
        title, ask, _chat = raise_(p)
        inbox(p, title)
        if quiet:
            d = p.see("=Dismiss", kind="text", inside=right(p))
            p.press((d.rect.right + 38, d.rect.cy))
            p.press("Dismiss Without Telling")
        else:
            p.press("=Dismiss", kind="text", inside=right(p))
        p.lack("First", 2, inside=right(p))
        until_host(p, ask, lambda a: a["status"] != "waiting", "it dismissed")
        if not p.now.find(title, kind="text", inside=right(p)):
            p.press("Dismissed", kind="control")
        p.see(title, kind="text", inside=right(p))


@check("6-195", "7-48", "D-38", own=True, s=70, web=True)
def dismiss_many(p):
    "Two picked with ⌘ are dismissed together, after asking."
    made = [raise_(p, title=f"Many {i} of them") for i in range(3)]
    inbox(p, "Many")
    for i in (2, 1):
        p.press(f"Many {i} of them", kind="text", mods="cmd", inside=right(p))
        p.rest(0.2)
    p.press("Dismiss Selected")
    p.press("Dismiss", role="button", last=True)
    p.lack("Many 2 of them", 2)
    for t, a, _ in made[1:]:
        until_host(p, a, lambda a: a["status"] != "waiting", "it dismissed")
    expect(host_ask(p, made[0][1])["answer"] is None, "it isn't so")


@check("D-9", "4-65", "6-183", own=True, s=70, web=True)
def allow_in_place(p):
    "A permission is allowed from the Inbox, in its row."
    inbox(p, "May I list the files?")
    p.press("Allow", kind="control", inside=right(p))
    p.lack("Deny", 5, inside=right(p))


@check("6-196", "4-67", "5-59", web=True)
def filters(p):
    "The search narrows the list and shades what matches; All hosts is a list one is picked from."
    inbox(p, "attic window")
    p.see("Open the attic window?")
    p.press("All hosts", inside=right(p))
    p.press("=Attic", kind="text", inside=right(p))
    p.see("All hosts (1)")
    p.see("Open the attic window?")
    look_for(p, "nothing says this")
    p.lack("Open the attic window?", 2)


@check("3-68", "6-193", "7-51", web=True)
def versions(p):
    "An ask changed while it's open shows its newest buttons; its history has what was."
    title, ask, _chat = raise_(p, body="The first telling.")
    inbox(p, title)
    p.press("The first telling.", kind="text")
    p.until(lambda f: f.field and f.field.name.startswith("Answer this"), "its page")
    p.type("half a rep")
    host_ask(p, ask, "inbox_revise", body="The second telling.", buttons=[{"label": "Newer"}])
    p.see("Newer")
    p.type("ly")
    p.until(lambda f: f.field and f.field.value == "half a reply", "all of what's typed in the box")
    p.lack("Second", 1, inside=right(p))
    p.press("Show thread history")
    p.see("The first telling.")



def said_once(p, ask, words, s=15):
    a = until_host(p, ask, lambda a: any(c["text"] == words for c in a["comments"]) or (a["answer"] or {}).get("text") == words, words, s)
    p.rest(1.5)
    a = host_ask(p, ask)
    n = sum(c["text"] == words for c in a["comments"])
    expect(n <= 1, f"{words!r} is there {n} times")


@check("6-185", "D-3", own=True, ways=(DARK,), s=60)
def answer_cut_off(p):
    "An answer in words sent as the host goes away is kept in sight and gets there once when it's back; what's typed meanwhile stays."
    title, ask, _chat = raise_(p)
    other, second, _chat = raise_(p)
    inbox(p, "Ask")
    f = p.see(title, kind="text", inside=right(p))
    p.press(title, kind="text", inside=Rect(p.edge, 170, 2000, 2000))
    p.until(lambda f: f.field and f.field.name.startswith("Answer this"), "its page")
    words = p.fresh("cut off")
    p.type(words)
    p.rest(0.2)
    p.rig.link("near", "cut")
    p.key("enter")
    p.rest(2.5)
    p.see(words)
    p.rig.link("near", "ok")
    for _ in range(10):                                         # (pressed again till it's connected again, as one would)
        p.rest(1.5)
        if not (p.now.field and p.now.field.value == words):
            break
        p.key("enter")
    said_once(p, ask, words)
    # A second time, the words taken and only their answer lost.
    look = p.fresh("taken")
    p.key("cmd+w") if p.now.has(title, right(p)) and not p.now.has("Search the Inbox") else None
    inbox(p, other)
    p.press(box_of(p))
    p.type(look)
    p.rest(0.6)
    p.rig.link("near", "taken", "inbox_say")
    p.key("enter")
    p.rest(5)
    p.rig.link("near", "ok")
    said_once(p, second, look)


@check("6-185", "D-3", own=True, ways=(DARK,), s=60)
def host_away_as_you_type(p):
    "The host restarts under a half written reply: the reply stays, the keys too, and it's sent after."
    title, ask, _chat = raise_(p)
    inbox(p, title)
    p.press(box_of(p))
    p.type("before it went")
    p.rig.link("near", "cut")
    p.rest(1.5)
    p.type(" and after")
    p.until(lambda f: f.field and f.field.value == "before it went and after", "all that's typed")
    p.rig.link("near", "ok")
    p.rest(4)
    p.until(lambda f: f.field and f.field.value == "before it went and after", "all that's typed, once it's back")
    p.key("enter")
    said_once(p, ask, "before it went and after")


@check("6-187", "4-60")
def answered_elsewhere(p):
    "Answered in another app as you write to it, an ask goes, and what you wrote isn't sent; one answered here goes there."
    title, ask, _chat = raise_(p)
    inbox(p, title)
    p.press(box_of(p))
    p.type("still thinking")
    p.rest(0.6)
    h = p.rig.host("workshop")
    with contextlib.closing(h):
        h.ask("inbox_press", ask=ask, button=1)
    p.lack("First", 3, inside=right(p))
    a = host_ask(p, ask)
    expect(a["answer"]["label"] == "Second" and not a["comments"], f"it has {a['answer']}, {a['comments']}")
    title, ask, _chat = raise_(p)
    look_for(p, title)
    p.press("First")
    h = p.rig.host("workshop")
    with contextlib.closing(h):
        try:
            h.ask("inbox_press", ask=ask, button=1)
        except Exception:
            pass
    p.lack("First", 3, inside=right(p))
    a = host_ask(p, ask)
    expect(a["status"] == "answered" and a["answer"]["label"] in ("First", "Second"), f"it has {a['answer']}")


def whole(p):
    p.press(p.any("Inbox"))
    p.see("Search the Inbox", 5, role="field")
    p.settle(0.3, 5)
    return Rect(p.edge + 2, 0, p.now.size[0], p.now.size[1])


def find_ask(p, page, title):
    """An ask, searched for: other checks' are in the list too."""
    look_for(p, title)
    p.settle(0.3, 5)
    return p.see(title, kind="text", inside=Rect(page.x, 170, page.w, page.h))


@check("D-36", "7-43", web=True)
def ask_page(p):
    "A long ask is cut with Show more in the list; its title opens it as a page"
    page = whole(p)
    title = "Release notes for 2.4"
    at = find_ask(p, page, title)
    expect(not p.now.has("Price", Rect(page.x, at.rect.bottom, page.w, 170)), "it isn't cut in the list")
    p.need("Show more", inside=Rect(page.x, at.rect.bottom, page.w, 260))
    w = p.watch()
    p.press((at.rect.x + 20, at.rect.cy))
    p.until(lambda f: f.has("things to settle", page) and not f.has("Search the Inbox") and not f.has("Every colour of button", page), "its own page", 2)
    p.rest(0.3)
    w.stop().never_blank(inside=page)
    if not p.now.has("Faster sync"):
        p.scroll((page.x + page.w / 2, page.y + page.h / 2), 400)
    p.need("Faster sync")


@check("D-36", "D-43", web=True)
def ask_in_chat(p):
    "In its chat an ask is a card like any message, and its button answers it"
    p.go_to("Fix the slow clock")
    pane = p.pane
    p.need("Light it an hour early?", inside=pane)
    p.need("Yes, at four", inside=pane)


@check("6-356", s=60)
def long_drafts(p):
    "A long reply in the Inbox, and a long draft to Meta, go on down to their box's foot when they're scrolled, as a chat's does"
    from checks.meta import open_meta
    page = whole(p)
    at = find_ask(p, page, "What shall the sign say?")
    p.press((at.rect.x + 10, at.rect.cy))
    p.rest(0.5)
    def down(name):
        p.type(" ".join(f"word{n}" for n in range(500)))
        p.settle(0.5, 6)
        box = p.now.field.rect
        p.scroll(box, -60)
        p.settle(0.4, 5)
        p.shot(f"long-draft-{name}.png")
        low = max((l for l in p.now.lines if box.holds(l.seen.cx, l.seen.cy) and "word" in l.text), key=lambda l: l.rect.y)
        expect(low.rect.bottom > box.bottom - 14, f"in {name} its words end at {low.rect.bottom}, the box at {box.bottom}")
    down("reply")
    open_meta(p)
    p.press(p.box)
    wrench = lambda: max((t for t in p.now.texts if t.icon and t.rect.meets(p.box.rect)), key=lambda t: -t.rect.x).rect
    rows = lambda: sorted({(round(l.rect.y), round(l.rect.x)) for l in p.now.lines if p.box.rect.holds(l.seen.cx, l.seen.cy) and "word" in l.text})
    p.type("word")
    p.settle(0.3, 4)
    p.shot("meta-one-line.png")
    one, mark = rows(), wrench()
    expect(abs(mark.cy - p.box.rect.cy) < 2 and one[0][1] >= mark.right, f"in one line its mark is at {mark}, its words at {one}")
    p.type(" " + " ".join(f"word{n}" for n in range(30)))
    p.settle(0.3, 4)
    p.shot("meta-three-lines.png")
    more, mark = rows(), wrench()
    expect(len(more) > 1 and more[-1][1] == one[0][1] and all(x < mark.right for _, x in more[:-1]) and more[-2][0] + 12 <= mark.y + 4, f"its mark is at {mark}, its rows at {more}")
    p.key("cmd+a")
    down("meta")


@check("D-37", "7-45", web=True)
def reply(p):
    "An ask is answered by typing straight in, over as many lines as it takes; Enter sends there"
    page = whole(p)
    at = find_ask(p, page, "What shall the sign say?")
    p.press((at.rect.x + 10, at.rect.cy))
    p.rest(0.5)
    words = p.fresh("mind the step")
    p.type(words + " and then so many more words that they can't all be on one line of the box, so it has to break them and grow by a line")
    p.rest(0.3)
    box = p.now.field
    expect(box and words in box.value, "the keyboard isn't in its box as it opens")
    lines = [l for l in p.now.lines if box.rect.holds(l.seen.cx, l.seen.cy)]
    expect(len(lines) > 1, "the reply doesn't wrap")
    p.key("shift+enter")
    p.type("below")
    p.rest(0.2)
    expect("\n" in p.now.field.value, "Shift+Enter didn't break the line")


@check("D-38", web=True)
def dismissed(p):
    "Dismissed asks are under Dismissed, and several can be dismissed at once"
    page = whole(p)
    look_for(p, "An old question")
    p.settle(0.3, 5)
    expect(not p.now.has("An old question, number 1", page), "a dismissed one is among the others")
    p.press(p.any("Dismissed", inside=page))
    p.until(lambda f: f.has("An old question, number", page), "the dismissed ones", 3)


@check("D-39", web=True)
def one_column(p):
    "The dots and Bot letters align"
    page = whole(p)
    f = p.now
    dots = [Rect(*x[:4]) for x in f.raw["fill"] if 5 <= x[2] <= 14 and abs(x[2] - x[3]) < 0.6 and x[0] < p.edge]
    xs = sorted({round(d.cx, 1) for d in dots if d.cx > p.edge - 40})
    expect(not xs or xs[-1] - xs[0] <= 1, f"the list's dots stand at {xs}")
    titles = [c for c in f.controls if c.seen.meets(p.side) and 24 < c.rect.h < 34]
    starts = collections.Counter(round(min(l.rect.x for l in f.lines if c.rect.holds(l.rect.cx, l.rect.cy)), 1) for c in titles if any(c.rect.holds(l.rect.cx, l.rect.cy) for l in f.lines))
    expect(len([x for x, n in starts.items() if n > 1]) <= 3, f"titles start at {dict(starts)}")
    letters = [t.rect.cx for t in f.texts if len(t.text) == 1 and t.text.isalpha() and t.seen.meets(page) and t.rect.x < page.x + 90]
    expect(not letters or max(letters) - min(letters) <= 1, f"the asks' letters stand at {sorted({round(x, 1) for x in letters})}")


@check("3-68", "6-193", "7-51", web=True)
def thread(p):
    "An ask's thread has its versions, what changed in each or the whole of it, and what was said; its fold opens and shuts."
    title, ask, _chat = raise_(p, body="Paint it green.\n\nTwo coats will do.")
    host_ask(p, ask, "inbox_revise", body="Paint it red.\n\nTwo coats will do.")
    host_ask(p, ask, "inbox_revise", body="Paint it blue.\n\nTwo coats will do.", buttons=[{"label": "Blue then"}])
    inbox(p, title)
    p.press("Paint it blue.", kind="text")
    p.until(lambda f: f.field and f.field.name.startswith("Answer this"), "its page")
    p.lack("Paint it green.", 0.5, inside=right(p))
    for _ in range(2):
        p.press("Show thread history")
        p.see("Paint it green.", kind="text", inside=right(p))
        p.see("Version 1", inside=right(p))
        p.press("Whole", inside=right(p))
        p.settle(0.2, 4)
        expect(p.now.size[0] < 900 or len(p.now.words(right(p)).split("Two coats will do.")) == 4, "each version isn't whole")
        p.press("Changes", inside=right(p))
        p.settle(0.2, 4)
        if p.now.size[0] < 900:
            p.scroll((p.edge + 200, 350), 300)
        p.see("Paint it red.", kind="text", inside=right(p))
        if p.now.size[0] < 900:
            p.scroll((p.edge + 200, 350), -300)
        p.press("Show thread history")
        p.gone("Paint it green.", inside=right(p))


@check("4-76", "3-66", "6-202")
def forward(p):
    "Forward… lists Bots, is searched, and sends the ask to the one pressed with what's written to it."
    title, ask, _chat = raise_(p)
    inbox(p, title)
    p.press("Forward…", inside=right(p))
    p.see("Search Bots", role="field")
    p.key("esc")
    p.gone("Search Bots", role="field")
    p.press("Forward…", inside=right(p))
    p.see("Search Bots", role="field")
    p.until(lambda f: f.field and f.field.name.startswith("Search Bots"), "the keys in its search")
    p.type("juni")
    p.settle(0.2, 4)
    expect(not p.now.has("Bracken", Rect(p.edge, 0, 2000, 2000)), "the search doesn't narrow the Bots")
    p.press("Juniper", kind="text", inside=Rect(p.edge, 100, 2000, 2000))
    p.press("Add a message", role="field")
    note = p.fresh("note")
    p.type(note)
    p.press("=Forward")
    p.gone("Search Bots", role="field")
    a = until_host(p, ask, lambda a: "Juniper" in json.dumps(a.get("route") or a.get("routed") or a), "where it went")
    expect(a["status"] in ("waiting", "routed", "sent"), a["status"])


@check("6-198", "4-58", "4-57", ways=(DARK,), web=True)
def comment_held(p):
    "What's written to an asker that's busy says Queued, and Send to model now gives it at once."
    chat = p.mine()
    p.say("MINUTE")
    p.until(lambda f: p.is_working(f), "it working")
    title, ask, _chat = raise_(p, chat=chat)
    inbox(p, title)
    p.press(box_of(p))
    words = p.fresh("held")
    p.type(words)
    p.key("enter")
    p.see(words, kind="text")
    p.see("Queued")
    p.press("Send to model now")
    p.gone("Queued", 8)
    def had():
        return sum(words in json.dumps(r) for r in p.rig.said(p.key_of_chat) if r.get("type") in ("user", "attachment"))
    p.until(lambda f: had() > 0, "the chat having it", 10)
    p.rest(1.5)
    expect(had() == 1, f"the chat has it {had()} times")


@check("6-191", "6-190", web=True)
def large_picture(p):
    "An ask's picture opens large, ← and → go through them all, and Esc shuts it back to the ask."
    inbox(p, "Which poster for the launch?")
    p.press("Which poster for the launch?", kind="text", inside=Rect(p.edge, 170, 2000, 2000))
    p.until(lambda f: f.field and f.field.name.startswith("Answer this"), "its page")
    p.settle(0.3, 6)
    at = p.see("Two of them:", kind="text").rect
    for _ in range(2):
        p.press((at.x + 60, at.bottom + 60))
        p.settle(0.3, 6)
        p.see("1 / ", 3)
        p.key("right")
        p.see("2 / ", 3)
        p.key("left")
        p.see("1 / ", 3)
        p.key("esc")
        p.gone("1 / ")
        p.see("Two of them:", kind="text")
    p.see("Which poster for the launch?", kind="text", inside=right(p))


@check("6-207", "4-70", web=True)
def gallery(p):
    "Pictures shows every ask's by day; one opens large; pressed again it's the list."
    inbox(p)
    p.press("Pictures", inside=right(p))
    p.settle(0.3, 6)
    p.lack("Dismiss", 0.3, inside=right(p))
    p.see("Today", inside=right(p))
    p.press("=Asks", inside=Rect(p.edge, 84, 2000, 90))
    p.see("Dismiss", inside=right(p))


@check("4-78", "4-79", "4-62", near=True, web=True)
def comes_back(p):
    "The app started again is at the ask that was open, its half written reply in the box, and headings as they were left."
    title, ask, _chat = raise_(p)
    inbox(p, "Ask")
    p.press(title, kind="text", inside=Rect(p.edge, 170, 2000, 2000))
    p.until(lambda f: f.field and f.field.name.startswith("Answer this"), "its page")
    words = p.fresh("half")
    p.type(words)
    p.rest(1)
    p.again()
    p.see(title, 20, kind="text", inside=right(p))
    p.see(words, 8)
    p.until(lambda f: not f.find("Search the Inbox", role="field"), "its page in front", 8)     # (the list has its words too)
    a = host_ask(p, ask)
    expect(a["status"] == "waiting" and not a["comments"], "it was sent")


@check("6-205", "4-71", "4-53", web=True)
def words_picked(p):
    "Words are picked by dragging across two asks without opening one, copied with ⌘C; a link in one opens."
    title, ask, _chat = raise_(p, body="Alpha beta gamma.\n\nSee [the drawing](https://example.com/drawing).")
    second, _ask, _chat = raise_(p, body="Delta epsilon zeta.", title=title.replace("?", " b?"))
    inbox(p, title[:-1])
    top = p.see("Delta epsilon zeta.", kind="text").rect
    low = p.see("Alpha beta gamma.", kind="text").rect
    p.drag((top.x + 2, top.cy), to=(low.x + 40, low.cy))
    p.settle(0.2, 4)
    p.see("Search the Inbox", role="field")
    p.key("cmd+c")
    got = p.copied()
    expect("epsilon" in got and "Alph" in got, f"⌘C gave {got!r}")
    p.press("the drawing", kind="text")
    p.until(lambda f: any("example.com/drawing" in u for u in p.opened()), "the link asked for")
    p.see("Search the Inbox", role="field")


@check("P2230", web=True)
def link_menu(p):
    "A right press on a link in an ask, as anywhere a web address is drawn, has Open in Your Browser, Open in Internal Browser and Copy Link, and each does it"
    title, _ask, _chat = raise_(p, body="Alpha beta gamma.\n\nSee [the drawing](https://example.com/drawing).")
    p.go_to(_chat)                              # (a browser's page has the person's own browser beside a chat)
    inbox(p, title[:-1])
    at = next(w for w in p.see("the drawing", kind="text").words if "drawing" in w.text).rect
    for does in ("Copy Link", "Open in Your Browser", "Open in Internal Browser"):
        p.right((at.cx, at.cy))
        p.until(lambda f: all(f.find("=" + x) for x in ("Open in Your Browser", "Open in Internal Browser", "Copy Link")), "its three choices", 3)
        p.press(p.now.find("=" + does, last=True))
        if does == "Copy Link":
            p.until(lambda f: p.copied() == "https://example.com/drawing", "its address copied", 3)
            expect(not p.opened(), "it was opened")
        elif does == "Open in Your Browser":
            p.until(lambda f: any("example.com/drawing" in u for u in p.opened()), "it opened outside", 4)
        else:
            from checks import browser
            browser.asked(p, "new_tab", 12, url="https://example.com/drawing")
            expect(len(p.opened()) == 1, f"it was opened outside too: {p.opened()}")


@check("4-52", "6-197", web=True)
def asker(p):
    "The asker's name on an ask opens its chat."
    title, ask, chat = raise_(p)
    inbox(p, title)
    p.press(chat, kind="text", inside=Rect(p.edge, 170, 2000, 2000))
    p.gone("Search the Inbox", role="field")
    p.until(lambda f: f.lines and p.box, "the chat")
    p.lack("Search the Inbox", 0.3)


@check("4-67", "5-59", "3-59", web=True)
def ask_menu(p):
    "An ask's ⋯ has its versions, and Esc shuts it; one picked is shown in its place."
    title, ask, _chat = raise_(p, body="The first of them.")
    host_ask(p, ask, "inbox_revise", body="The second of them.")
    inbox(p, title)
    p.see("The second of them.", kind="text")
    for _ in range(2):
        p.press("More", role="button", inside=right(p))
        p.see("v1 ·", inside=right(p))
        p.key("esc")
        p.gone("v1 ·", inside=right(p))
    p.press("More", role="button", inside=right(p))
    p.press("v1 ·", inside=right(p))
    p.see("The first of them.", kind="text")


def dropped(p, at, *files, do="drop"):
    """Files from outside let go at a point, as the Mac tells it."""
    p.verb("shell files " + json.dumps({"do": do, "x": int(at[0]), "y": int(at[1]), "paths": [str(f) for f in files]}))
    p.settle(0.4, 6)


@check("4-74", "5-58", "6-201")
def attached(p):
    "Pictures and PDFs dropped on an ask or pasted in its reply go with it, are looked at large and taken off; another file's path goes in the words."
    plain, small = p.rig.root / "home/projects/harbour/pictures/plain.png", p.rig.root / "home/projects/lantern/picture.png"
    title, ask, _chat = raise_(p)
    inbox(p, title)
    at = box_of(p).rect
    dropped(p, (at.cx, at.cy), plain, small)
    p.see("Remove plain.png")
    p.see("Remove picture.png")
    p.shot(p.rig.root / "attached.png")
    p.press("=plain.png")
    p.see("1 / 2")
    p.key("esc")
    p.gone("1 / 2")
    p.press("Remove picture.png")
    p.gone("Remove picture.png")
    # (as a browser copies an image: the picture, and the page's words for it)
    p.clips(html='<img src="https://example.com/lamp.png" alt="lamp">', png=str(small))
    p.rest(0.3)
    p.press(box_of(p))
    p.key("cmd+v")
    p.need("Remove paste.png", 5)
    expect("example.com" not in box_of(p).value, f"its address is in the words: {box_of(p).value!r}")
    p.press("Remove paste.png")
    p.gone("Remove paste.png")
    p.press(box_of(p))
    words = p.fresh("with a picture")
    p.type(words)
    p.key("enter")
    a = until_host(p, ask, lambda a: a["comments"], "the reply")
    expect(len(a["comments"][0].get("attachments") or a["comments"][0].get("files") or []) == 1, f"what went with it: {json.dumps(a['comments'][0])[:300]}")


@check("6-201", "10-17", own=True, ways=(DARK,), s=240)
def huge_answer(p):
    "A film of 150 MB with the answer to an ask of another host's: how far it's got is said, Cancel brings it back to the box, and sent again it goes on after its host was gone; its asker's told where it is"
    if not os.environ.get("BAUDE_DAEMON"):
        raise NotBuilt("a host that takes files (BAUDE_DAEMON)")
    film = composer.huge(p.rig.root / "apps" / p.name / "attic.mkv")
    inbox(p, "attic window")
    p.press(box_of(p))
    words = p.fresh("as in this film")
    p.type(words)
    at = box_of(p).rect
    dropped(p, (at.cx, at.cy), film)
    p.need("Remove attic.mkv", 6)
    expect(str(film) not in (p.now.field.value if p.now.field else ""), "its path here is in the words")
    p.rig.link("far", "slow", "12000000")
    p.key("enter")
    far = lambda f: next((float(m[1]) for l in f.lines if (m := re.search(r"Sending attic.mkv: ([0-9.]+) MB of 157", l.text))), None)
    p.until(lambda f: (far(f) or 0) > 8, "how far it's got", 30)
    p.shot(f"huge-answer-{p.name}.png")
    p.press("=Cancel", inside=right(p))
    p.need("Remove attic.mkv", 4)
    expect(far(p.now) is None, "it's still said to be going")
    p.press(box_of(p))
    expect(words in p.now.field.value, f"its words aren't back: {p.now.field.value!r}")
    p.key("enter")
    p.until(lambda f: (far(f) or 0) > 30, "it going again", 40)
    p.rig.link("far", "cut")
    p.rest(4)
    p.rig.link("far", "slow", "40000000")
    end = time.time() + 90 * rigs.longer()
    while True:
        h = p.rig.host("attic")
        with contextlib.closing(h):
            asks = [json.dumps(a) for a in h.ask("inbox")["asks"] if words in json.dumps(a)]
        if asks:
            break
        expect(time.time() < end, "its host never had the answer")
        time.sleep(0.5)
    expect(len(asks) == 1 and asks[0].count("Attached file: [attic") == 1, f"what it's told: {asks[0][:600]}")
    there = composer.far_files(p, "attic")
    expect(len(there) == 1 and composer.same(there[0], film), f"it isn't there whole and once: {there}")


@check("4-73", "7-46", "6-200", "4-59", web=True)
def both_places(p):
    "An ask's in its chat and in the Inbox: answered in one it's answered in the other at once; Reply points the chat's box at it, its cross back."
    title = "Release notes for 2.4"
    chat = p.mine()
    p.say("ASKPERSON")
    p.see("=Offline first", 10, kind="control", inside=p.pane)
    p.done()
    # Reply, and let go of: what's written goes to the chat.
    p.press("=Reply", inside=p.pane)
    p.settle(0.3, 5)
    bar = p.see(title, kind="text", inside=Rect(p.edge, p.pane.bottom - 40, 2000, 80), last=True)
    p.press((p.box.rect.right - 24, bar.rect.cy))
    p.settle(0.3, 5)
    p.press("=Offline first", kind="control", inside=p.pane)
    p.gone("=Offline first", 1, kind="control", inside=p.pane)
    p.until(lambda f: any("Offline first" in json.dumps(r) and "baude-inbox" in json.dumps(r) for r in p.rig.said(p.key_of_chat)), "the chat told", 10)
    # Answered in the Inbox: gone from the chat.
    p.done()
    p.say("ASKPERSON")
    p.see("=Offline first", 10, kind="control", inside=p.pane)
    p.done()
    p.press("=Reply", inside=p.pane)
    p.settle(0.3, 5)
    words = p.fresh("from the chat")
    p.type(words)
    p.key("cmd+enter")
    p.gone("=Offline first", 3, kind="control", inside=p.pane)
    p.until(lambda f: any(words in json.dumps(r) and "baude-inbox" in json.dumps(r) for r in p.rig.said(p.key_of_chat)), "the chat told", 10)
    p.rest(1)
    n = sum(words in json.dumps(r) for r in p.rig.said(p.key_of_chat) if r.get("type") in ("user", "attachment"))
    expect(n == 1, f"the chat was told it {n} times")
    # In the Inbox neither waits any more.
    inbox(p, title)
    p.lack(f"{chat} on ", 0.5, inside=Rect(p.edge, 170, 2000, 2000))


@check("P848-1", ways=(DARK,), web=True)
def bots_in_filter(p):
    "The Inbox's list of Bots has each one's own picture, and letters only for one that has none"
    inbox(p)
    p.press("All Bots")
    row = p.see("=Juniper", 3, kind="text", inside=right(p)).rect
    p.until(lambda f: not any(t.text == "J" and abs(t.rect.cy - row.cy) < 8 and t.rect.x > p.edge for t in f.texts), "Juniper's picture", 5)
    find = lambda: p.now.find("=Willow", kind="text", inside=right(p))
    for _ in range(20):                         # (other checks' Bots may come before it)
        if find():
            break
        p.scroll(row, 150)
        p.rest(0.3)
    other = p.see("=Willow", 1, kind="text", inside=right(p)).rect
    expect(any(t.text == "W" and abs(t.rect.cy - other.cy) < 8 and t.rect.x > p.edge for t in p.now.texts), "Willow's letter")


@check("P848-1", web=True)
def picked_come_first(p):
    "What's picked in the Inbox's lists of Bots and hosts stands first, a line under it; this computer's icon isn't the other hosts'"
    inbox(p)
    top = Rect(p.edge, 84, 2000, 100)
    # (the list is over the page, so drawn last)
    row = lambda f, name: next((t.rect.cy for t in reversed(f.texts) if t.text == name), None)
    p.press("All Bots", inside=top)
    p.until(lambda f: row(f, "Bracken") and row(f, "Juniper") and row(f, "Bracken") < row(f, "Juniper"), "the Bots by name", 4)
    p.press(next(t.rect for t in reversed(p.now.texts) if t.text == "Juniper"))
    p.press("All Bots (1)", inside=top)
    p.until(lambda f: row(f, "Juniper") and row(f, "Bracken") and row(f, "Bracken") - row(f, "Juniper") > 38, "the one that's picked first, apart from the rest", 4)
    p.press(next(t.rect for t in reversed(p.now.texts) if t.text == "Juniper"))
    p.press("All hosts", inside=top)
    p.until(lambda f: row(f, "local"), "this computer first", 4)


def tell(p, chat, text, which="workshop"):
    """What the person writes to a chat, from another app of theirs."""
    import uuid
    import reference
    key = next(k for k, t in reference.titles(p.rig).items() if t == chat)
    h = p.rig.host(which)
    with contextlib.closing(h):
        h.ask("input", session=p.rig.ids[key], msg={"type": "user", "uuid": str(uuid.uuid4()), "message": {"role": "user", "content": text}})


def reach(p, words, s=12, **how):
    """What's somewhere down the list, rolled to: only what's in sight is drawn."""
    end = time.time() + s * rigs.longer()
    how = {"inside": Rect(p.edge, 130, 2000, 2000), **how}
    while time.time() < end:
        p.scroll(right(p), -40000)
        p.rest(0.3)
        # (what a slow page still shows from before isn't there any more once it's pressed)
        with contextlib.suppress(Wrong): p.until(lambda f: (f.scrolled(right(p)) or 0) <= 0, "its top", 3)      # (it begins a little above 0)
        for _ in range(40):
            hit = p.now.find(words, **how)
            if hit:
                return hit
            was = p.now.all
            p.scroll(right(p), p.now.size[1] * 0.6)
            p.rest(0.25)                    # (it's drawn a moment after)
            if p.now.all == was:
                break
    raise Wrong(f"nowhere in the list: {words}. At its end: {p.now.all[-500:]}")


@check("4-50", "4-51", web=True)
def page_foot(p):
    "On a long ask's page only its words scroll: the buttons and the reply box stay, with what's typed."
    title, ask, _chat = raise_(p, body="\n\n".join(f"Paragraph {i} of it, " + "going on for a while " * 6 for i in range(60)))
    inbox(p, title)
    p.press(title, kind="text", inside=Rect(p.edge, 170, 2000, 2000))
    p.settle(0.3, 5)
    first, box = p.see("First", kind="control", inside=right(p)).rect, box_of(p).rect
    p.type("half way")
    for _ in range(4):
        p.scroll(Rect(p.edge + 60, 200, 300, 100), 900)
        p.rest(0.1)
        a, b = p.see("First", kind="control", inside=right(p)).rect, box_of(p).rect
        expect(abs(a.y - first.y) < 1 and abs(b.y - box.y) < 1, f"the foot moved: {first} to {a}, {box} to {b}")
    p.lack("Paragraph 0 of it,", 1, inside=right(p))
    expect(p.now.field and p.now.field.value == "half way", "what was typed went")


@check("3-63", "4-75", web=True)
def answered_back(p):
    "Words settle an ask till its asker is back: with an answer in the thread it waits again as it was, with a new version it shows that."
    title, ask, _chat = raise_(p)
    for how in ("inbox_thread_reply", "inbox_revise"):
        inbox(p, title)
        p.press(box_of(p))
        p.type("why this one?")
        p.key("enter")
        p.lack("First", 3, inside=right(p))
        until_host(p, ask, lambda a: a["status"] == "answered" and not any(c.get("pending") for c in a["comments"]), "the answer told", 15)
        if how == "inbox_thread_reply":
            host_ask(p, ask, how, text="It was the nearest.")
        else:
            host_ask(p, ask, how, body="Another one then.")
        p.see("First", 4, kind="control", inside=right(p))
        a = host_ask(p, ask)
        expect(a["status"] == "waiting" and len(a["versions"]) == (1 if how == "inbox_thread_reply" else 2), f"it has {a['status']}, {len(a['versions'])} versions")
        if how == "inbox_revise":
            p.see("Another one then.", inside=right(p))
        else:
            p.press(title, kind="text", inside=Rect(p.edge, 170, 2000, 2000))
            p.until(lambda f: not f.find("Search the Inbox", role="field"), "its page", 5)     # (the list's card says the same words)
            p.see("It was the nearest.", 4, inside=right(p))
            p.see("First", kind="control", inside=right(p))


@check("4-64", "3-70", "D-9", own=True, ways=(DARK,), s=60, web=True)
def waits_for_me(p):
    "A chat that asks to run something comes to the Inbox by itself, says what it's for, and goes once allowed."
    chat = p.spare()
    inbox(p)
    tell(p, chat, "ASKMCP")
    look_for(p, chat)
    reach(p, "Pending", kind="control")
    reach(p, "=Allow", kind="control")
    p.see("Allow:", 5, kind="text", inside=right(p))
    p.press("=Allow", kind="control", inside=right(p))
    p.gone("=Allow", 5, kind="control", inside=right(p))


@check("4-66", own=True, ways=(DARK,), s=60, web=True)
def unread(p):
    "A chat that finished unseen is under Pending, and goes from there once looked at."
    chat = p.spare()
    inbox(p)
    tell(p, chat, "Say something short")
    look_for(p, chat)
    reach(p, "Pending", kind="control")
    p.press(reach(p, "=" + chat, kind="text"))
    p.until(lambda f: f.lines and p.box, "the chat")
    p.rest(1)
    inbox(p, None)
    look_for(p, chat)
    p.gone("=" + chat, 3, kind="text", inside=Rect(p.edge, 170, 2000, 2000))       # (others it matches may still wait there)
    p.scroll(right(p), 40000)
    p.rest(0.6)
    p.gone("=" + chat, 3, kind="text", inside=Rect(p.edge, 170, 2000, 2000))


@check("4-62", "3-69", "4-68", "4-69", "6-203", "5-56", "5-55", own=True, s=90, web=True)
def running(p):
    "What runs is a tree under who started it, with its model, host and what it's at; its heading folds and stays so."
    for c in ("Juniper", "Fern", "Moss", "Order bulbs for spring"):
        tell(p, c, "STEPS 200 0.5")
    inbox(p)
    reach(p, "Order bulbs", kind="text")
    p.rest(1)
    at = [p.see(c, kind="text", inside=right(p)).rect for c in ("Juniper", "Fern", "Moss", "Order bulbs")]
    expect(all(b.x > a.x and b.y > a.y for a, b in zip(at, at[1:])), f"no tree: {at}")
    p.press(reach(p, "Running", kind="control"))
    p.lack("Order bulbs", 2, inside=right(p))
    p.go_to(p.spare())
    inbox(p)
    p.scroll(right(p), 20000)
    p.rest(0.6)
    p.lack("Order bulbs", 1, inside=right(p))


@check("6-350", ways=(DARK,), own=True, s=60)
def model_on_its_row(p):
    "With chats at work on two hosts, a chat's model is on its own line, never on a line over it"
    tell(p, "Sweep the attic stairs", "STEPS 200 0.5", "attic")
    inbox(p)
    row = reach(p, "Sweep the attic", kind="text").rect
    p.rest(1)
    page = right(p)
    row = p.see("Sweep the attic", kind="text", inside=page).rect
    names = [l for l in p.now.lines if l.rect.meets(page) and re.search("Opus|Sonnet|Haiku|Fable", l.text)]
    p.shot(f"running-models-{p.name}.png")
    expect([l for l in names if abs(l.rect.cy - row.cy) < 8 and l.rect.x > row.right], f"no model on its row: {[(l.text, l.rect) for l in names]}")
    heads = [t for t in p.now.lines if t.rect.meets(page) and t.text.strip().lower() in ("workshop", "attic")]
    expect(len(heads) == 2, f"the hosts over them are {[t.text for t in heads]}")
    expect(not [l for l in names for h in heads if abs(l.rect.cy - h.rect.cy) < 8], "a model stands beside its host, over the chats")


@check("P825-1", "P779-1", ways=(Way(True, (390, 780)),), web="only")
def running_narrow(p):
    "On a page as narrow as a phone, what runs still says its model beside its host"
    p.press("Inbox", inside=Rect(0, 40, 390, 200))
    p.see("Search the Inbox", role="field")
    page = Rect(0, 90, 390, 690)
    p.scroll(page, 60000)
    row = p.see("Working away", 6, kind="text", inside=page).rect
    p.until(lambda f: [l for l in f.lines if abs(l.rect.cy - row.cy) < 8 and l.rect.x > row.x and "Opus" in l.text], "its model on the row", 4)


@check("6-197", "4-80", own=True, ways=(DARK,), s=60)
def host_cloud(p):
    "A host lost leaves its asks where they are, marked with a crossed-out cloud; the mark goes by itself within two seconds of this computer's host having it again."
    # (4-80 wants two seconds from its being back: with a host of ours, that's timed; the Rust one takes up to fifteen to look)
    inbox(p, "attic window")
    was = p.see("Open the attic window?", kind="text", inside=right(p)).rect

    def mark(f):
        return next((t for t in f.texts if "no-connection" in (t.icon or "") and t.seen.meets(right(p))), None)

    expect(not mark(p.now), "it's marked with its host there")
    p.rig.link("far", "cut")
    faces = len(p.now.raw["pic"])
    there = p.until(mark, "the crossed-out cloud", 6)
    expect(len(p.now.raw["pic"]) == faces, f"{faces} pictures were drawn, now {len(p.now.raw['pic'])}")
    p.move((there.rect.cx, there.rect.cy))
    p.see("No connection")
    expect(abs(p.see("Open the attic window?", kind="text", inside=right(p)).rect.y - was.y) < 1, "the ask moved")
    p.rest(8)                                       # (long enough for the tries to have grown apart)
    here = p.rig.host()
    has = lambda m: any(x["name"] == "Attic" for x in ((m.get("server") or {}).get("mesh") or {}).get("members", []))
    expect(not has(here.ask("subscribe")), "this computer's host has it still")
    p.rig.link("far", "ok")
    back = time.time()
    end = back + 20 * rigs.longer()
    while not has(here.next()):
        expect(time.time() < end, "this computer's host never had it again")
    here.close()
    p.until(lambda f: not mark(f), "the mark to go", 2)
    if os.environ.get("BAUDE_DAEMON"):
        expect(time.time() - back < 2.5 * rigs.longer(), f"it went {time.time() - back:.1f} s after the host was back")
    p.see("Open the attic window?", kind="text", inside=right(p))


@check("6-189", "3-61", web=True)
def previews(p):
    "A cut ask shows three of its pictures small in one row; Show more shows them all."
    import base64, heavy
    data = base64.b64encode(heavy.png(320, 200, (52, 101, 164), (26, 50, 90))).decode()
    title, ask, _chat = raise_(p, body="\n\n".join(f"Paragraph {i} of it." for i in range(24)) + "".join(f"\n\n![Shot {i}](s{i}.png)" for i in range(6)), pictures=[{"name": f"s{i}.png", "data": data} for i in range(6)])
    inbox(p, title)
    p.see("Show more")
    p.rest(1)


@check("3-67", own=True, s=60, web=True)
def asker_gone(p):
    "An ask whose chat was archived stays, struck through and saying why, with Remove alone, in the list and opened."
    title, ask, chat = raise_(p)
    h = p.rig.host("workshop")
    with contextlib.closing(h):
        h.ask("archive", session=p.rig.ids[p.key_of_chat])
    inbox(p, title)
    p.see("Not answered", 5, inside=right(p))
    p.see("=Remove", kind="control", inside=right(p))
    expect(not p.now.find("First", kind="control", inside=right(p)), "its buttons are still there")
    p.press("=Remove", kind="control", inside=right(p))
    p.lack(title, 3, inside=Rect(p.edge, 170, 2000, 2000))


@check("P698-1", own=True, web=True, s=70)
def asker_gone_kept(p):
    "What was written in an ask's form is still there to read and copy once its chat's archived, and what's in the chat's box is there once it's back"
    title, ask, chat = raise_(p, form=[{"name": "why", "type": "text", "label": "Why"}])
    p.go(chat)
    p.press(p.box)
    p.type("half a thought")
    inbox(p, title)
    p.press(p.until(lambda f: next((c for w in [f.find("=Why", kind="text", inside=right(p))] if w for c in f.controls if c.role == "field" and abs(c.rect.cy - w.rect.cy) < 12 and c.rect.x > w.rect.x), None), "the form's box", 5))
    p.type("the lamp was out")
    p.rest(2)
    with contextlib.closing(p.rig.host("workshop")) as h:
        h.ask("archive", session=p.rig.ids[p.key_of_chat])
        p.see("Not answered", 5, inside=right(p))
        p.rest(1)
        expect("the lamp was out" in p.now.words(right(p)) or any("the lamp was out" in str(c.value) for c in p.now.controls), "what was written in it is gone")
        h.ask("unarchive", session=p.rig.ids[p.key_of_chat])
    p.go(chat)
    p.until(lambda f: p.box.value and "half a thought" in p.box.value, "what was in the chat's box", 5)


def number_of(p):
    """What the left bar's Inbox row counts."""
    row = p.now.find("Inbox", kind="control", inside=Rect(0, 40, p.edge, 200)) or p.now.find("Inbox", kind="text", inside=Rect(0, 40, p.edge, 200))
    got = [int(l.text) for l in p.now.lines if l.text.strip().isdigit() and l.rect.x < p.edge and abs(l.rect.cy - row.rect.cy) < 10]
    return got[0] if got else 0


@check("3-57", "4-56", own=True, s=60, web=True)
def counted(p):
    "The left bar's Inbox counts what waits on you: up with an ask, down as it's answered elsewhere."
    inbox(p)
    was = number_of(p)
    asks = [raise_(p)[1] for _ in range(2)]
    p.until(lambda f: number_of(p) == was + 2, f"{was + 2} beside Inbox", 5)
    for n, ask in enumerate(asks):
        with contextlib.closing(p.rig.host("workshop")) as h:
            h.ask("inbox_press", ask=ask, button=0)
        p.until(lambda f: number_of(p) == was + 1 - n, f"{was + 1 - n} beside Inbox", 5)


@check("4-72", "3-64", "6-206", web=True)
def ticks(p):
    "Yes or no in an ask is a box before its words: the words tick it, Space unticks it. No field for anything else is added."
    form = [{"name": f"thing_{n}", "type": "bool"} for n in ("one", "two", "three", "four")]
    title, ask, _chat = raise_(p, buttons=("Go on",), form=form)
    inbox(p, title)
    for f in form:
        words = p.see(f["name"], kind="text", inside=right(p))
        box = p.see(f["name"], kind="control", inside=right(p))
        expect(box.rect.x <= words.rect.x and not box.on, f"{f['name']}'s box is at {box.rect}, its words at {words.rect}")
    p.press("thing_two", kind="text", inside=right(p))
    p.until(lambda f: f.find("thing_two", kind="control").on, "a tick")
    p.key("space")
    p.until(lambda f: not f.find("thing_two", kind="control").on, "no tick")
    p.press("thing_three", kind="text", inside=right(p))
    p.until(lambda f: f.find("thing_three", kind="control").on, "a tick")
    fields = [c.name for c in p.now.controls if c.role == "field" and c.seen.meets(right(p))]
    expect(len([n for n in fields if "Search" not in n]) == 1, f"fields: {fields}")
    p.press("Go on", kind="control", inside=right(p))
    v = until_host(p, ask, lambda a: a["status"] == "answered", "the answer")["answer"]["values"]
    expect(v.get("thing_three") is True and not v.get("thing_two"), f"it has {v}")


@check("4-77", "6-199", s=60, web=True)
def cards_in_chat(p):
    "In its chat an ask stands under the call that made it, says nothing of who asks, and once answered in the Inbox says so there."
    def waiting(h): return [a["id"] for a in h.ask("inbox")["asks"] if a.get("session") == p.rig.ids[p.key_of_chat] and a["status"] == "waiting"]
    with contextlib.closing(p.rig.host("workshop")) as h:
        for _ in range(20):                     # (one with no ask of its own yet: an answer to that would set it going)
            title = p.spare()
            if not waiting(h):
                break
    p.go_to(title)
    p.say("ASKPERSON")
    p.see("=Offline first", 10, kind="control", inside=p.pane)
    p.done()
    expect(not p.now.has("on Workshop", p.pane), "it says who asks")
    with contextlib.closing(p.rig.host("workshop")) as h:
        asks = waiting(h)
        expect(len(asks) == 1, f"it has {len(asks)} asks")
        h.ask("inbox_press", ask=asks[0], button=0)
    p.gone("=Offline first", 3, kind="control", inside=p.pane)
    p.need("Answered in the Inbox", inside=p.pane)


@check("7-131", own=True, ways=BOTH, web=True, s=80)
def ask_shown_while_it_waits(p):
    "An ask whose call waits for its answer is in its chat at once, not as a tool's call; its title opens it in the Inbox, and so does its name once it's answered"
    chat = p.mine()
    title = p.fresh("Which bell first")
    def ask():
        p.press(p.box)
        p.type("TOOL chat ask_user " + json.dumps({"title": title, "body": "The small one is quicker.", "buttons": ["Small bell", "Great bell"], "wait_s": 45}))
        p.key("cmd+enter")
    ask()
    b = p.see("=Great bell", 8, kind="control", inside=p.pane)
    expect(not p.now.has('"status"', p.pane), "its call had come back already")          # (the stand-in agent says what came back)
    expect(not p.now.has("Chat / Ask user", p.pane), "its call is shown as well")
    p.shot(f"ask-waits-{p.name}.png")
    t = max((l for l in p.now.lines if tidy(l.text).startswith(title) and l.rect.y < b.rect.y and l.seen.meets(p.pane)), key=lambda l: l.rect.y)
    p.press((t.rect.x + 20, t.rect.cy))
    p.until(lambda f: not p.now.has("TOOL chat", p.pane), "the Inbox", 4)
    p.see(title, 3)
    p.shot(f"ask-opened-{p.name}.png")
    p.press(p.see("=Great bell", 4, kind="control"))
    p.go_to(chat)
    p.see("Answered in the Inbox", 8, inside=p.pane)
    p.done(20)
    p.shot(f"ask-answered-{p.name}.png")
    n = p.see(title, 3, inside=p.pane, last=True)
    n = max((l for l in p.now.lines if tidy(l.text).startswith(title) and l.rect.y < p.need("Answered in the Inbox", inside=p.pane).rect.y and l.seen.meets(p.pane)), key=lambda l: l.rect.y)
    pane = p.pane          # (an answered ask has no box to find it by)
    p.press((n.rect.x + 20, n.rect.cy))
    p.until(lambda f: not f.has("TOOL chat", pane), "the Inbox again", 4)
    p.see("The small one is quicker.", 4)


@check("7-47", "4-61", "6-204", "3-60", web=True)
def as_wide_as_said(p):
    "Full-width text takes the list, an ask's page and its reply to the window's sides at once; off, they're a narrow column."
    title, ask, _chat = raise_(p, body="wide words " * 60)
    inbox(p, title)
    room = right(p).w

    def reach_of(f):
        return max(l.rect.right for l in f.lines if "wide words" in l.text) - min(l.rect.x for l in f.lines if "wide words" in l.text)

    for page in (False, True):
        if page:
            p.press(title, kind="text", inside=Rect(p.edge, 170, 2000, 2000))
            p.until(lambda f: not f.find("Search the Inbox", role="field"), "its page", 5)
            p.settle(0.3, 5)
        wide, box = reach_of(p.now), box_of(p).rect.w
        expect(wide > room * (0.8 if room > 900 else 0.7) and box > room * (0.8 if room > 900 else 0.65), f"{'its page' if page else 'the list'} is {wide} and its box {box} wide of {room}")
        for narrow in (True, False):
            p.press(p.any("=Menu", "open-menu"))
            p.press("Full-width text")
            p.settle(0.3, 5)
            if room > 900:
                expect((reach_of(p.now) < 860) == narrow and (box_of(p).rect.w <= 860) == narrow, f"{reach_of(p.now)} wide, its box {box_of(p).rect.w}, of {room}")


@check("asks-while-typing", s=60)
def written_elsewhere(p):
    "What's being written to an ask in another app stands in its box here, in the list too, and goes on from there."
    title, ask, _chat = raise_(p)
    inbox(p, title)
    with contextlib.closing(p.rig.host("workshop")) as h:
        h.ask("draft_save", ask=ask, text="half of", epoch=0, head="another app")
    p.see("half of", 5, inside=right(p))
    p.press(box_of(p) if p.now.find("Answer this in words", role="field") else p.see("half of", inside=right(p)))
    p.key("end")
    p.type(" an answer")
    p.key("enter")
    a = until_host(p, ask, lambda a: a["status"] == "answered", "the answer")
    expect(a["answer"]["text"] == "half of an answer", f"it has {a['answer']}")


@check("P196-1", ways=(DARK,), web=True)
def lists_by_drag(p):
    "The Inbox's lists of Bots and of hosts, and Forward…'s, open as their button goes down, light the row a held pointer's over, and pick it where it's let go"
    title, _ask, _chat = raise_(p)
    inbox(p, title)
    p.grab(p.any("=Forward…", kind="text", inside=right(p)))
    find = p.see("Search Bots", 4, role="field").rect
    row = p.see("Juniper", 4, kind="text", inside=Rect(find.x - 30, find.bottom, 330, 400))
    p.move(row, steps=8)
    p.rest(0.3)
    ground = lambda f: [r for r in (Rect(*x[:4]) for x in f.raw["fill"]) if abs(r.h - 32) < 0.6 and r.holds(row.rect.cx, row.rect.cy) and 250 < r.w < 320]
    expect(ground(p.now), "the row under the held pointer isn't lit")
    p.drop()
    p.rest(0.3)
    expect(p.now.find("Search Bots", role="field") and ground(p.now), "the row let go over isn't the one picked")
    p.key("esc")
    p.gone("Search Bots", role="field")
    inbox(p)
    p.grab(p.see("=All hosts", 4, inside=Rect(p.edge, 0, 2000, 200)))
    entry = p.see("=Attic", 3, kind="text", inside=Rect(p.edge, 40, 2000, 500))
    p.move(entry, steps=8)
    p.drop()
    p.gone("Search hosts", role="field")
    expect(not p.now.find("=All hosts", inside=Rect(p.edge, 0, 2000, 200)), "no host was picked")


@check("4-76", "3-66", ways=(DARK,), web=True)
def forward_low(p):
    "Forward… pressed near the window's foot: its list, its message and its button are whole, in the window"
    p.press("Inbox", inside=Rect(0, 40, p.edge, 200))
    p.see("Search the Inbox", role="field")
    high = p.now.size[1]
    low = lambda f: next((l for l in f.lines if l.text.startswith("Forward") and l.rect.x > p.edge and high - 160 < l.rect.y < high - 40), None)
    for _ in range(40):
        p.settle(0.3, 4)        # (a page glides on after a notch)
        if low(p.now):
            break
        p.scroll((p.edge + 200, high / 2), 60)
    at = low(p.now)
    expect(at, "no Forward… near the window's foot: nothing to see")
    p.press(at)
    p.see("Search Bots", role="field")
    p.settle(0.2, 4)
    for name, kind in (("Search Bots", "field"), ("Add a message", "field"), ("=Forward", "button")):
        r = p.see(name, role=kind).rect
        expect(0 <= r.y and r.bottom <= high, f"{name} is at {r}, and the window ends at {high}")
    over, under = p.see("Search Bots", role="field").rect, p.see("Add a message", role="field").rect
    # (each row ends with its Bot's host; whichever Bots there are: other checks make some)
    rows = {round(l.rect.cy) for l in p.now.lines if "Workshop" in l.text and over.bottom < l.rect.y and l.rect.bottom <= under.y and over.x < l.rect.right <= over.right + 20}
    expect(len(rows) >= 4, f"its list shows only {len(rows)} rows")
    p.shot(f"forward-low-{p.name}.png")


@check(ways=(DARK,))
def forward_keys(p):
    "Forward…'s list: the arrows and Page keys move what's lit, stop at both ends, and it stays in sight; typing lights the first found; Enter forwards to it"
    title, ask, _chat = raise_(p)
    inbox(p, title)
    p.press("Forward…", inside=right(p))
    p.until(lambda f: f.field and f.field.name.startswith("Search Bots"), "the keys in its search")
    p.settle(0.2, 4)
    top = p.now.field.rect.bottom
    # (a row that's lit has a ground of its own over the list's)
    lit = lambda f: next((r for r in (Rect(*x[:4]) for x in f.raw["fill"]) if abs(r.h - 32) < 0.6 and r.y >= top - 1 and 250 < r.w < 320), None)
    first = p.until(lit, "one lit as it opens", 3)
    p.key("up"); p.rest(0.2)
    expect(abs(lit(p.now).y - first.y) < 1, "↑ on the first left it")
    p.key("pagedown"); p.rest(0.3)
    last = lit(p.now)
    expect(last and last.y > first.y, "Page Down went nowhere")
    p.key("down"); p.rest(0.2)
    expect(abs(lit(p.now).y - last.y) < 1, "↓ on the last left it")
    p.key("pageup"); p.rest(0.3)
    expect(abs(lit(p.now).y - first.y) < 1, "Page Up isn't at the first")
    p.type("juni"); p.settle(0.2, 4)
    p.key("enter")
    p.gone("Search Bots", role="field")
    until_host(p, ask, lambda a: "Juniper" in json.dumps(a.get("route") or a.get("routed") or a), "where it went")


@check("6-10", s=60, web=True)
def reply_kept(p):
    "Words begun under an ask are still in its box after another page and a start anew, in the list and on its own page"
    title, ask, _chat = raise_(p)
    inbox(p, title)
    p.press(box_of(p))
    p.type("not sent yet")
    p.rest(1)
    p.press("Meta", inside=Rect(0, 40, p.edge, 200))
    p.rest(0.4)
    inbox(p, title)
    p.see("not sent yet", 4, inside=right(p))
    p.again()
    inbox(p, title)
    p.see("not sent yet", 6, inside=right(p))
    p.press(title, kind="text", inside=Rect(p.edge, 170, 2000, 2000))
    p.until(lambda f: not f.find("Search the Inbox", role="field"), "its page", 5)
    p.see("not sent yet", 4, inside=right(p))


@check("4-54", "6-192", "6-191", "P640-1", "P719-1", web=True, own=True, s=90)
def clips_move(p):
    "A film and a GIF in an ask move by themselves, on its page and large; the film has its bar there, and ← and → go from one to the other"
    import base64, pathlib, subprocess, tempfile
    import side as sides
    with tempfile.TemporaryDirectory() as at:
        at = pathlib.Path(at)
        for name, one, two in (("walk.mp4", "0xd02010", "0x1030d0"), ("turn.gif", "0x10c030", "0xe0d020")):
            pair = ["-f", "lavfi", "-i", f"color=c={one}:s=320x180:d=0.5:r=10", "-f", "lavfi", "-i", f"color=c={two}:s=320x180:d=0.5:r=10", "-filter_complex", "[0][1]concat=n=2:v=1[v]", "-map", "[v]"]
            subprocess.run([sides.FFMPEG, "-v", "error", "-y", *pair, *(["-pix_fmt", "yuv420p"] if name.endswith("4") else []), str(at / name)], check=True)
        data = {n: base64.b64encode((at / n).read_bytes()).decode() for n in ("walk.mp4", "turn.gif")}
    title, _ask, _chat = raise_(p, body="Here they are.\n\n![Walk](walk.mp4)\n\n![Turn](turn.gif)", pictures=[{"name": n, "data": d} for n, d in data.items()])
    p.settle = lambda *_: p.rest(0.4)          # (what's drawn never stands still: that's what's looked for)
    inbox(p, title)
    p.see("Here they are.", 6)
    of = lambda f: sorted((Rect(*x[:4]) for x in f.raw["pic"] if x[2] > 100 and right(p).holds(x[0] + x[2] / 2, x[1] + x[3] / 2)), key=lambda r: r.y)
    p.until(lambda f: len(of(f)) >= 2, "both of them", 8)
    p.move((p.edge + 30, 100))

    def colours(spots):
        """What each spot shows, over two seconds: by its strongest colour."""
        got = [set() for _ in spots]
        for _ in range(14):
            get = p.pixels()
            for n, (x, y) in enumerate(spots):
                r, g, b = get(x, y)
                got[n].add("red" if r > g + 60 and r > b + 60 else "blue" if b > r + 60 and b > g + 60 else "green" if g > r + 60 else "yellow" if r > 150 and g > 150 and b < 110 else "none")
            p.rest(0.13)
        return got
    p.rest(1)
    walk, turn = of(p.now)[:2]
    film, gif = colours([(walk.cx, walk.cy), (turn.cx, turn.cy)])
    p.shot(f"clips-{p.name}.png")
    expect({"red", "blue"} <= film, f"the film stands still: {film}")
    expect({"green", "yellow"} <= gif, f"the GIF stands still: {gif}")
    p.press((walk.cx, walk.cy))
    p.see("1 / 2", 4)
    p.rest(1.2)
    middle = (p.now.size[0] / 2, p.now.size[1] / 2)
    film = colours([middle])[0]
    expect({"red", "blue"} & film, f"large, the film isn't drawn: {film}")
    p.until(lambda f: any(re.fullmatch(r"0:0\d / 0:01", tidy(l.text)) for l in f.lines), "its time, in its bar", 4)
    p.key("right")
    p.see("2 / 2", 4)
    p.rest(0.6)
    gif = colours([middle])[0]
    expect({"green", "yellow"} <= gif, f"large, the GIF stands still: {gif}")
    p.key("esc")
    p.gone("2 / 2")


@check("4-54", web="only", own=True, ways=(DARK,), s=60)
def ask_film_in_a_browser(p):
    "An ask's film opened large in a browser plays there with its bar: its time goes on, Space and a press on it pause it, a press on the line goes there, and it can be muted"
    import base64
    from .reading import film_goes, green_then_red
    reel = p.rig.root / f"{p.name}-reel.mp4"
    green_then_red(reel)
    title, _ask, _chat = raise_(p, body="Here it is.\n\n![Reel](reel.mp4)", pictures=[{"name": "reel.mp4", "data": base64.b64encode(reel.read_bytes()).decode()}])
    p.settle = lambda *_: p.rest(0.4)
    inbox(p, title)
    p.see("Here it is.", 6)
    of = lambda f: next((Rect(*x[:4]) for x in f.raw["pic"] if x[2] > 100 and right(p).holds(x[0] + x[2] / 2, x[1] + x[3] / 2)), None)
    p.until(of, "it", 8)
    p.rest(1)
    at = of(p.now)
    p.press((at.cx, at.cy))
    film_goes(p, "Reel")


@check("4-55", web=True)
def picture_opens_large(p):
    "A picture in an ask has nothing drawn on it, pointed at or not; pressed, it opens large, and Esc shuts it to the ask as it was"
    import base64, heavy
    data = base64.b64encode(heavy.png(320, 200, (52, 101, 164), (26, 50, 90))).decode()
    title, _ask, _chat = raise_(p, body="Here it is.\n\n![Shot](s.png)", pictures=[{"name": "s.png", "data": data}])
    inbox(p, title)
    p.see("Here it is.", 6)
    of = lambda f: [Rect(*x[:4]) for x in f.raw["pic"] if x[2] > 100 and right(p).holds(x[0] + x[2] / 2, x[1] + x[3] / 2)]
    at = p.until(lambda f: of(f) and of(f)[-1], "the picture", 6)
    over = lambda f: [t.icon or t.text for t in f.texts if at.holds(t.rect.cx, t.rect.cy) and t.seen.h > 0]
    expect(not over(p.now), f"{over(p.now)} is drawn on it")
    p.move((at.cx, at.cy))
    p.rest(0.8)
    expect(not over(p.now), f"pointed at, {over(p.now)} is drawn on it")
    p.press((at.cx, at.cy))
    large = lambda f: [Rect(*x[:4]) for x in f.raw["pic"] if x[2] > at.w * 1.2]
    p.until(large, "it large", 4)
    p.settle(0.4, 4)
    p.shot(f"ask-picture-large-{p.name}.png")
    p.key("esc")
    p.until(lambda f: not large(f) and of(f) and abs(of(f)[-1].y - at.y) < 1, "it back in its place", 4)


@check("7-49", "7-50", own=True, s=90)
def running_columns(p):
    "Running rows, with a picture, an initial, neither, or lines under them, have their dots in one column and only Bot titles inset, each a step in for each level; a row and its lines light as one and open the chat"
    chats = ("Juniper", "Fern", "Moss", "Order bulbs for spring", "Sorrel")
    for c in chats:
        tell(p, c, "STEPS 200 0.5")
    tell(p, "Fix the slow clock", "BACKGROUND 90")
    inbox(p)
    reach(p, "Order bulbs", kind="text")
    p.rest(1.5)
    p.settle(0.5, 4)
    p.shot(f"running-columns-{p.name}.png")
    f, page = p.now, right(p)
    titles = {t.text: t.rect for t in f.lines if t.rect.meets(page) and t.text in {*chats, "Working away", "Streaming slowly", "Fix the slow clock"}}
    rows = {n: next((c.rect for c in f.controls if c.rect.holds(r.cx, r.cy) and c.rect.w > page.w * 0.4 and c.rect.h < 200), None) for n, r in titles.items()}
    rows = {n: r for n, r in rows.items() if r}
    expect(len(rows) >= 4, f"only {list(rows)} are there")
    dot = lambda n: next((x[0] + x[2] / 2 for x in f.raw["fill"] if abs(x[2] - 8) < 0.6 and abs(x[3] - 8) < 0.6 and abs(x[1] + x[3] / 2 - titles[n].cy) < 5 and x[0] > titles[n].right), None)
    dots = {n: dot(n) for n in rows}
    expect(all(dots.values()) and max(dots.values()) - min(dots.values()) < 0.6, f"their dots are at {dots}")
    steps = {n: round(titles[n].x - min(r.x for r in titles.values()), 1) for n in rows}
    expect(any(x == 28 for x in steps.values()) and all(any(abs((x - face) / 18 - round((x - face) / 18)) < 0.06 for face in (0, 28)) for x in steps.values()), f"their titles are {steps} in")
    headings = [t.rect.x for t in f.lines if t.rect.meets(page) and t.text in ("Dismissed", "Pending", "Running")]
    expect(not headings or max(headings) - min(headings) < 1, f"heading starts {headings}")
    name, row = max(rows.items(), key=lambda x: x[1].h)
    p.lack("Build part ", 0.5, inside=page)
    ground = lambda f, y: f.fill(row.x + 3, y)
    p.move((titles[name].cx, titles[name].cy))
    p.rest(0.4)
    lit = ground(p.now, titles[name].cy)
    y = titles[name].cy
    while y < row.bottom - 3:
        p.move((titles[name].cx, y))
        p.rest(0.08)
        seen = {ground(p.now, at) for at in (row.y + 3, (row.y + row.bottom) / 2, row.bottom - 3)}
        expect(seen == {lit}, f"{y - row.y:.0f} down {name}'s row, it's lit {seen}, over its title {lit}")
        y += 5
    p.press((titles[name].cx, row.bottom - 8))
    p.until(lambda f: not f.find("Search the Inbox", role="field") and not f.find("=Running", inside=right(p)) and f.words(right(p)).strip(), "the chat open", 5)


@check("4-81", own=True, ways=(DARK, LIGHT), s=110)
def asks_on_cards(p):
    "Under a theme with several cards, asks of seven Bots are on three papers at least, and each has the same one after a restart"
    import reference, zlib
    from .themes import noticed
    from .settings import package, put_on
    package(p, "Sheets", {"cards": {"bot": "greeting", "group": "postcard", "leaf": ["kraft", "evergreen", "greeting"]}, "surfaces": {}})
    bots = ("Juniper", "Sorrel", "Bracken", "Fern", "Moss", "Édith Ó Néill", "木村")
    h = p.rig.host("workshop")
    raised, expected = {}, {}
    # Group, then each distinct leaf, in the skin's order (Inbox.page.json).
    papers = ("f6eedb", "c4a074", "1e4634", "8e1520")
    with contextlib.closing(h):
        for b in bots:
            key = next(k for k, t in reference.titles(p.rig).items() if t == b and not k.startswith("attic"))
            with h.as_(p.rig.ids[key]) as mine:
                expected[b] = papers[zlib.crc32(p.rig.ids[key].encode()) % len(papers)]
                raised[b] = p.fresh("Card").replace("-", " ") + "?"
                mine.ask("inbox_raise", session=p.rig.ids[key], title=raised[b], body="Which?", buttons=[{"label": "This"}, {"label": "That"}])
    p.see("=New session", 10)
    put_on(p, "Default", "Sheets")

    def looks():
        out = {}
        inbox(p, "Card")
        for b, title in raised.items():
            t = reach(p, title, kind="text").rect
            p.move((p.edge + 4, 60))
            # A limit notice covers the lowest title after a restart on a short window.
            p.until(lambda f: not noticed(f), "the paper clear of notices", 12)
            p.settle(0.4, 4)
            f = p.now
            t = f.find(title, kind="text").rect
            out[b] = (f.fill(t.x + 1, t.y - 4) or "")[:6]
        return out
    was = looks()
    p.shot(f"asks-on-cards-{p.name}.png")
    expect(len(set(was.values())) >= 3, f"they're on {was}")
    expect(was == expected, f"the papers by Bot are {was}, expected {expected}")
    p.again()
    p.see("=New session", 10)
    now = looks()
    expect(now == was, f"after a restart they're on {now}, before on {was}")


@check("P849-1", "4-76", own=True, s=60)
def forward_far(p):
    "An ask forwarded to a Bot on another host: it's told there through its chat, with what's written to it and where the ask is."
    p.rig.link("far", "slow")
    title, ask, _chat = raise_(p)
    inbox(p, title)
    p.press("Forward…", inside=right(p))
    p.until(lambda f: f.field and f.field.name.startswith("Search Bots"), "the keys in its search")
    p.type("willow")
    p.settle(0.2, 4)
    p.press("Willow", kind="text", inside=Rect(p.edge, 100, 2000, 2000))
    p.press("Add a message", role="field")
    note = p.fresh("note")
    p.type(note)
    p.press("=Forward")
    p.gone("Search Bots", role="field")
    willow_told(p, ask, title, note)


def willow_told(p, ask, title, note):
    """The Bot across the link was told the ask, its host and the message with it."""
    until_host(p, ask, lambda a: "Willow" in json.dumps(a), "where it went")
    expect(host_ask(p, ask)["status"] == "waiting", "it's no longer waiting")
    end, said = time.time() + 15 * rigs.longer(), None
    while not said:
        expect(time.time() < end, "the Bot was never told")
        time.sleep(0.2)
        said = next((l for at in (p.rig.root / "attic/claude/projects").rglob(p.rig.ids["attic/willow"] + ".jsonl") for l in at.read_text().splitlines() if note in l), None)
    expect(ask in said and title in said and "Workshop" in said, f"it's told {said[:600]}")


@check("8-6", own=True, ways=(DARK, LIGHT), s=90)
def reply_with_any_file(p):
    "A file of any kind given to an ask's reply is a chip, not its path; it goes to the chat that asked, and the reply says where it is there"
    from checks.composer import any_files
    if not os.environ.get("BAUDE_DAEMON"):
        raise NotBuilt("a host that takes files (BAUDE_DAEMON)")
    film, _ = any_files()
    title, ask, _chat = raise_(p)
    inbox(p, title)
    p.press(box_of(p))
    words = p.fresh("see the film")
    p.type(words)
    at = box_of(p).rect
    p.verb(f"dropfiles Answer this in words <- {film}")
    p.until(lambda f: f.find(f"Remove {film.name}") or str(film) in (box_of(p).value or ""), "it, one way or the other", 8)
    expect(box_of(p).value == words, f"in the box: {box_of(p).value!r}")
    p.see(f"Remove {film.name}")
    p.shot(f"reply-any-file-{p.name}.png")
    p.press(box_of(p))
    p.key("enter")
    a = until_host(p, ask, lambda a: a["comments"], "the reply", 20)
    text = json.dumps(a["comments"], ensure_ascii=False)
    expect(len(a["comments"]) == 1 and words in text and "Attached file: [walk" in text, f"the reply: {text[:400]}")
    there = [f for f in p.rig.root.rglob("walk*.mp4") if "attachments" in str(f) or "-files" in str(f)]
    expect(len(there) == 1 and there[0].read_bytes() == film.read_bytes(), f"it isn't there whole and once: {there}")


@check("3-66", ways=(DARK, LIGHT))
def forward_rows(p):
    "Forward's Bots have a hand pointer and the same 32-point rows as the other pick lists."
    title, _, _ = raise_(p)
    inbox(p, title)
    p.press("Forward…", inside=right(p))
    top = p.see("Search Bots", role="field").rect
    foot = p.see("Add a message", role="field").rect
    p.settle(0.3, 4)
    rows = sorted({round(l.rect.cy) for l in p.now.lines if l.text in ("Workshop", "Attic")
                   and top.bottom < l.rect.y and l.rect.bottom <= foot.y and top.x < l.rect.right <= top.right + 20})
    expect(len(rows) >= 2, f"missing host labels in Forward: {rows}")
    p.hover((top.cx, rows[1]))
    p.rest(0.25)
    p.shot(f"forward-rows-{p.name}.png")
    p.cursor("hand")
    expect(rows[1] - rows[0] == 32, f"Bot rows at {rows}")
