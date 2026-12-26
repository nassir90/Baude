"""What a person trusts all day without looking: nothing said twice, nothing lost, the keys always somewhere."""
from checks import *


@check("5-8", "4-17", "D-1", s=70, web=True)
def once_each(p):
    "In a new chat each message and each reply is there once: as it's sent, as it's answered, after another chat and after a restart"
    p.press(p.see("New session"))
    p.until(lambda f: p.box, "its box")
    p.rest(0.4)
    one, two = p.fresh("the first word"), p.fresh("the second word")
    w = p.watch()
    p.say(one)
    p.until(lambda f: p.bubble(one, f), one, 8)
    p.show("The short answer is", 15)
    p.done()
    p.say(two + " TOOLS 3")
    p.until(lambda f: p.bubble(two, f), two, 8)
    p.done(20)
    p.rest(0.6)
    w.stop().never_twice(one, inside=p.pane).never_twice(two, inside=p.pane)
    title = one                                     # (what it was begun with names it)
    was = p.now.words(p.pane)
    p.go("Fix the slow clock")
    p.rest(0.6)
    w = p.watch()
    p.go(title)
    p.until(lambda f: p.bubble(two, f), two, 8)
    p.settle(0.4, 5)
    w.stop().never_twice(one, inside=p.pane).never_twice(two, inside=p.pane)
    expect(p.now.words(p.pane).count("The short answer is") == was.count("The short answer is"), f"opened again it isn't the same: {p.now.words(p.pane)[:300]!r}")
    p.again()
    p.go(title)
    p.until(lambda f: p.bubble(two, f), two, 8)
    p.settle(0.4, 5)
    for x in (one, two):
        expect(p.now.words(p.pane).count(x) == 1, f"{x!r} is there {p.now.words(p.pane).count(x)} times after a restart")


@check("6-13", "D-12", s=70, web=True)
def keys_come_back(p):
    "Whatever's opened and closed over a chat, the next letter typed is in the message box"
    p.mine()
    p.press(p.box)
    p.key("esc")
    said = ""

    def typed(after):
        nonlocal said
        said += "k"
        p.type("k")
        try:
            p.until(lambda f: p.box.value == said, "the letter", 1.5)
        except Wrong:
            raise Wrong(f"after {after} the letter isn't in the message box: it has {p.box.value!r}, not {said!r}")

    typed("a press on it")
    for name, how in (("the main menu", lambda: p.press(p.any("Main menu", "open-menu", "Menu"))), ("Search in chat", lambda: p.key("cmd+f")), ("a row's menu", lambda: p.press(p.row("Fix the slow clock"), button=2)),
                      ("the list's search", lambda: p.press("Search sessions")), ("Settings", lambda: p.key("cmd+,"))):
        how()
        p.rest(0.5)
        p.key("esc")
        p.rest(0.4)
        if name == "the list's search":
            p.key("esc")
            p.rest(0.2)
        typed(name)
    p.press((p.edge + 200, 300))
    typed("a press on the chat")


@check("7-16", "2-1", web=True)
def shift_enter(p):
    "Shift+Enter is a new line in the message box and is never a send"
    p.mine()
    p.press(p.box)
    p.type("one")
    p.key("shift+enter")
    p.type("two")
    p.until(lambda f: p.box.value == "one\ntwo", f"two lines (it has {p.box.value!r})", 2)
    expect(not p.is_working(), "it was sent")


@check("1-101", "5-16", "6-297", web="only", own=True, s=70)
def comes_back_itself(p):
    "A host gone and back is there again by itself: its chats show, what's sent goes, once"
    p.mine()
    was = p.now.words(p.pane)[:80]
    p.rig.bounce("workshop", 4)
    p.until(lambda f: "onnect" not in f.words(p.pane), "it back, with nothing pressed", 15)
    expect(was in p.now.words(p.pane), "the chat isn't as it was")
    said = p.fresh("after the break")
    p.say(said)
    p.show("The short answer is", 20)
    p.rest(0.5)
    expect(p.host_has(said) == 1, f"the host has it {p.host_has(said)} times")
    p.go("May I list the files?")


@check("1-101", own=True, web=True, s=70)
def sent_as_it_restarts(p):
    "What's sent while its host is starting again leaves the box at once, is in the chat, and gets there once"
    p.mine()
    said = p.fresh("while it's away")
    p.press(p.box)
    p.type(said)
    p.rig.stop("workshop")
    p.key("cmd+enter")
    p.until(lambda f: p.box.value == "" and said in f.words(p.pane), "it in the chat, the box empty", 3)
    p.rig.start("workshop"); p.rig.save(); p.rig.ready(("workshop",))
    p.until(lambda f: p.host_has(said) == 1, "it there", 20)
    p.done(20)
    expect(p.host_has(said) == 1, f"the host has it {p.host_has(said)} times")


@check("P267-1", own=True, s=70)
def lost_by_its_host(p):
    "A chat its host has lost is taken up again from its transcript, once, as it was; a new session's empty chat gets another in its place, with what was written in it"
    lines = lambda f: f.words(p.pane)
    p.mine()
    said = p.fresh("the lamps are lit")
    p.say(said)
    p.show("The short answer is", 12)
    p.done()
    host = p.rig.host("workshop")
    was = host.chats()[p.rig.ids[p.key_of_chat]]
    p.rig.stop("workshop")
    kept = next((p.rig.root).rglob(f"sessions/{was['id']}.json"))
    kept.unlink()
    p.rig.start("workshop"); p.rig.save(); p.rig.ready(("workshop",))
    mine = lambda: next((c for c in p.rig.host("workshop").chats().values() if c["id"] == was["id"] and c.get("taken_up") is not False), None)
    p.until(lambda f: mine(), "it taken up again", 20)
    now = mine()
    for k in ("model", "effort", "mode", "cwd", "title"):
        expect(now.get(k) == was.get(k), f"its {k} is {now.get(k)}, it was {was.get(k)}")
    expect(said in lines(p.until(lambda f: said in lines(f) and "onnect" not in lines(f) and f, "what was said, still there", 8)), "gone")
    expect("no longer has" not in lines(p.now), "it's said to be missing")
    more = p.fresh("and now")
    p.say(more)
    p.until(lambda f: p.host_has(more) == 1, "it sent there", 12)
    p.done()
    # A blank one under it is only its host's, which keeps none of those: the box and the place are as they were.
    title = tidy(was["title"])
    p.right(p.row(title))
    p.press(p.see("New session", 1.5, kind="text", last=True))
    blank = lambda: [c for c in p.rig.host("workshop").chats().values() if c.get("draft") and c.get("spawned_by") == was["id"]]
    first = p.until(lambda f: blank(), "the blank one under it", 5)[0]["id"]
    words = p.fresh("half a thought")
    p.type(words)
    p.rest(1)
    p.rig.bounce("workshop", 1)
    p.until(lambda f: blank() and blank()[0]["id"] != first, "another in its place", 20)
    p.until(lambda f: words in p.box.value, "what was written in it", 8)
    expect("no longer has" not in lines(p.now), "it's said to be missing")
    p.key("cmd+enter")
    p.until(lambda f: any(words in (c.get("title") or "") and c.get("spawned_by") == was["id"] for c in p.rig.host("workshop").chats().values()), "it sent, under the same chat", 15)


@check("4-91", "6-88", web=True)
def beside_the_panel(p):
    "The chat's text and its box end before the right panel, however wide the panel's drawn"
    p.go_to("Forty columns, three hundred rows")
    wide = p.box.rect.right
    p.key("ctrl+opt+b")
    p.until(lambda f: p.box.rect.right < wide - 200, "the side panel", 3)
    p.settle(0.3, 4)
    x = p.box.rect.right + 11
    for by in (0, -160, -400):
        if by:
            p.drag((x, 400), by=(by, 0))
            p.settle(0.3, 4)
        at = p.box.rect.right
        expect(at - p.edge >= 90, f"the chat is only {at - p.edge:.0f} wide")
        over = [l for l in p.now.lines if l.rect.x < at - 40 and l.rect.x > p.edge and l.rect.y > 60 and l.seen.right > at + 14]
        expect(not over, f"{over[0].text[:40]!r} runs under the panel: to {over[0].seen.right:.0f}, the box ends at {at:.0f}" if over else "")
        x = at + 11


@check("4-28", "D-44", web=True)
def starts_where_named(p):
    "The window opens on a new session on the host the New session button names, the one picked there before too, and that button's list isn't covered by its tip"
    button = lambda f: next((c for c in f.controls if c.rect.x > 120 and c.rect.y < 90 and c.rect.right < p.edge), None)
    foot = lambda f: Rect(p.edge, f.size[1] - 36, 120, 30)

    def same(what):
        p.until(lambda f: button(f) and f.words(button(f).rect), "the button's host", 6)
        p.rest(1.5)
        name = p.now.words(button(p.now).rect)
        p.until(lambda f: f.words(foot(f)), "the box's foot", 6)
        expect(name in p.now.words(foot(p.now)), f"{what} the button names {name!r}, the box's foot {p.now.words(foot(p.now))!r}")
        return name

    was = same("opened,")
    p.press(button(p.now))
    p.rest(1.5)
    p.lack("The host a new session is made on", 0.5)
    other = next(h for h in ("Attic", "Workshop") if h != was)
    p.press(p.see("=" + other, 1.5, kind="text", last=True, inside=Rect(80, 80, 300, 200)))
    p.rest(0.5)
    p.again()
    expect(same("picked and started again,") == other, f"the button doesn't name {other}")


@check("6-41", "D-16", s=110, web=True)
def at_its_end(p):
    "A long chat opens at its newest message: no frame shows another part of it first"
    end = lambda f: f.words(Rect(p.edge, p.box.rect.y - 120, 2000, 100))[-24:]
    for title in ("Ten thousand turns", "Messages taller than the window"):
        p.go_to(title)
        p.rest(0.5)
        last = end(p.now)
        p.go_to("Fix the slow clock")
        r = p.row(title)
        w = p.watch()
        p.press(r)
        named = lambda f: any(l.text.startswith(title[:3]) and l.rect.bottom <= 48 for l in f.lines)    # (cut to a few letters in a narrow window)
        p.until(lambda f: named(f) and last in f.words(p.pane), f"its end, …{last}", 8)
        p.rest(0.5)
        shown = [f for f in w.stop().frames if named(f) and f.words(Rect(p.edge + 4, 60, 2000, p.box.rect.y - 70))]
        off = [f for f in shown if last not in f.words(p.pane)]
        expect(not off, f"{title}: {len(off)} of {len(shown)} frames weren't at its end, …{last}; the first shows …{off[0].words(p.pane)[-80:] if off else ''}")


@check("6-7", "D-2", "D-13", s=110, web=True)
def queue_is_its_chats(p):
    "What's queued in one chat stays there: another chat opened meanwhile, and a restart, neither move it, lose it nor send it twice"
    a = p.mine()
    ka = p.key_of_chat
    p.say("SLOW 220")
    p.until(p.is_working, "working", 8)
    words = p.fresh("for later")
    p.say(words)
    p.until(lambda f: f.has(words, p.pane) and words not in p.box.value, "it queued", 3)
    p.go_to(p.spare())
    expect(not p.now.has(words, p.pane), "it's shown in the other chat")
    p.again()
    p.go(a)
    p.show(words, 10, inside=p.pane)
    p.until(lambda f: p.host_has(words, chat=ka) == 1, "it sent when the turn was over", 30)
    p.done(20)
    p.rest(0.5)
    n = p.now.words(p.pane).count(words) - p.now.words(p.pane).count("“" + words)
    expect(n == 1 and p.host_has(words, chat=ka) == 1, f"it's shown {n} times, the host has it {p.host_has(words, chat=ka)} times")


@check("2-18", "4-2", "3-22", "2-6", web="only", s=110)
def two_pages(p):
    "Two pages with one chat open: what's sent, queued and answered in one is in the other within a second or so"
    a = p.mine()
    q = type(p)(p.rig, size=(900, 700), name="other")
    try:
        q.go_to(a)
        words, later = p.fresh("from here"), p.fresh("queued here")
        p.say(words + " SLOW 60")
        q.until(lambda f: q.bubble(words, f), "it in the other page", 6)
        q.until(q.is_working, "that it works, there", 3)
        p.say(later)
        q.show(later, 3, inside=q.pane)
        back = q.fresh("from there")
        q.done(25)
        p.done(5)
        q.say(back)
        p.until(lambda f: p.bubble(back, f), "the other's words here", 3)
        p.done(20)
        p.rest(0.5)
        for x, who in ((words, p), (later, p), (back, p), (words, q), (later, q), (back, q)):
            n = who.now.words(who.pane).count(x) - who.now.words(who.pane).count("“" + x)
            expect(n <= 1, f"{x!r} is there {n} times")
    finally:
        q.quit()
