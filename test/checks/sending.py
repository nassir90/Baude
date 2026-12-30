"""D-1 to D-15, D-43 to D-45, D-51: sending, the reply, typing."""
import time

from checks import *


@check("D-1", "D-4", "7-1", "6-1", "5-1", web=True)
def sent_stays(p):
    "A sent message is there in the next frame, once, and stays through the whole answer"
    p.mine()
    words = p.fresh("the lamp needs oil")
    p.press(p.box)
    p.type(words)
    p.until(lambda f: words in p.box.value, "it's typed")
    w = p.watch()
    p.key("cmd+enter")
    p.until(lambda f: p.bubble(words, f), "the message in the chat")
    p.show("The short answer is", 12)
    p.done()
    p.rest(0.3)
    pane = p.pane
    w.stop()
    w.always(words)                             # in the box, then in the chat: never in neither
    sent = lambda f: f.find(words, kind="text", inside=pane)
    w.always(words, after=sent, inside=pane).never_twice(words, after=sent, inside=pane)
    w.one_way(words, after=sent, kind="text", inside=pane)
    expect(p.box.value.strip() == "", f"the box still has {p.box.value!r}")
    expect(p.host_has(words) == 1, f"the host has it {p.host_has(words)} times")


@check("D-1", "D-16", web=True, s=70)
def left_mid_reply(p):
    "Left while it answers and come back to, a chat has all it said: its beginning too, at its own place, and once, also once it's stopped"
    a = p.mine()
    p.say("SLOW 300")
    p.show("The clock keeps the first time", 10, inside=p.pane)
    for _ in range(3):
        p.press(p.row("Fix the slow clock"))
        p.chat_shown("Fix the slow clock")
        p.rest(0.6)
        w = p.watch()
        p.press(p.row(a))
        p.chat_shown(a)
        p.show("The clock keeps the first time", 1, inside=p.pane)
        w.stop()
    p.press(p.box)
    p.key("esc")
    p.done()
    after = p.fresh("and after it")
    p.say(after)
    p.show("The short answer is", 15)
    p.done()
    p.press(p.row("Fix the slow clock"))
    p.chat_shown("Fix the slow clock")
    p.press(p.row(a))
    p.chat_shown(a)
    p.until(lambda f: p.bubble(after, f), after)
    p.rest(1)
    said = [l.rect.y for l in p.now.lines if l.text.startswith("The clock keeps the first time") and l.rect.meets(p.pane)]
    expect(len(said) == 1 and said[0] < p.bubble(after).rect.y, f"what it had said stands at {said}, the message after it at {p.bubble(after).rect.y:.0f}")


@check("D-1", "D-16", ways=(DARK,), own=True, s=80)
def come_to_mid_reply(p):
    "The link gone in the middle of a reply and back, the app opened in the middle of one: all it has said is there, its beginning too, once and at its place"
    # (our host says the unfinished message again to who comes; the Rust one says only what comes after)
    if rigs.DAEMON == (rigs.BINS / "baude-daemon").resolve():
        raise NotBuilt("a host that says it again: run it with BAUDE_DAEMON")
    a = p.mine()
    said = p.fresh("slowly") + " SLOW 400"
    p.say(said)
    first = "The clock keeps the first time it read"
    p.until(lambda f: p.bubble(said, f) and first in f.words(p.pane), "its answer's first words", 10)
    def whole(when):
        p.until(lambda f: p.bubble(said, f) and any(first in l.text and 0 < l.rect.y - p.bubble(said, f).rect.bottom < 40 for l in p.read(f)), f"the answer from its beginning {when}", 6)
        expect(p.is_working(), f"it had ended {when}: nothing was tried")
        expect(p.now.words(p.pane).count(said) == 1, f"the message is there more than once {when}")
        starts = sum(l.text.startswith(first) for l in p.read())
        expect(starts == 1, f"its beginning is there {starts} times {when}")
    p.rig.link("near", "cut")
    p.rest(3)
    p.rig.link("near", "ok")
    p.until(lambda f: not f.has("onnect"), "the link back", 15)
    p.rest(1)
    whole("after the link was gone")
    p.again()
    whole("after a restart")
    p.press(p.box)
    p.key("esc")
    p.done()
    p.rest(1)
    expect(sum(l.text.startswith(first) for l in p.read()) == 1, "stopped, its beginning isn't there once")


@check("D-1", "D-16", near=True, web=True, s=60)
def reopened_mid_reply(p):
    "Quit and opened again while a chat answers, no scrap of the answer stands over the message it answers"
    # (seen and left before, it's kept on this computer, and shown from there while what's newer is read)
    # (a chat of its own: another look of this, on the same rig, writes at the same time)
    a = p.mine()
    p.rest(1)
    p.go_to("Fix the slow clock")
    p.rest(1)
    p.go_to(a)
    p.rest(0.5)
    had = {l.text for l in p.now.lines if l.rect.meets(p.pane)}         # (a run before this one may have left the same answer there)
    said = p.fresh("slowly") + " SLOW 60"
    p.say(said)
    p.until(lambda f: p.bubble(said, f) and any("The clock keeps the first time" in l.text and l.rect.y > p.bubble(said, f).rect.bottom for l in f.lines), "its answer's first words", 10)
    p.rest(1.5)
    p.rig.link("near", "slow")                  # (words come in before what was written since it was last read)
    p.again()
    p.until(lambda f: p.bubble(said, f), said, 10)
    # (its last words, under this message: in a second run the answer before it ends on the same ones)
    p.until(lambda f: p.bubble(said, f) and any("behind what the" in l.text and l.rect.y > p.bubble(said, f).rect.bottom for l in f.lines if l.rect.meets(p.pane)), "the end of its answer", 25)
    p.done()
    p.rig.link("near", "ok")
    p.rest(1)
    at = p.bubble(said).rect
    lines = [l for l in p.now.lines if l.rect.meets(p.pane)]
    answer = " ".join(l.text for l in lines if l.rect.y > at.bottom)
    expect("The clock keeps the first time" in answer, f"its answer is {answer!r}")
    over = [l.text for l in lines if l.rect.bottom < at.y and len(l.text.strip()) > 8 and l.text not in had and l.text.strip() in answer]      # (a table's "2" is no scrap)
    expect(not over, f"{over} of the answer stand over the message")


@check("D-1", "D-2", "3-26", "6-3", "5-7", web=True)
def sent_while_working(p):
    "Sent while the agent works, it's queued in sight, in order, and is taken once"
    p.mine()
    p.say("WORK 5")
    p.until(p.is_working, "working", 6)
    a, b = p.fresh("first"), p.fresh("second")
    w = p.watch()
    p.say(a)
    p.until(lambda f: p.bubble(a, f), a)
    p.say(b)
    p.until(lambda f: p.bubble(b, f), b)
    ra, rb = p.bubble(a), p.bubble(b)
    expect(ra.rect.y < rb.rect.y, "the second is above the first")
    p.until(lambda f: not p.is_working(f), "both answered", 25)
    p.rest(1)
    pane = p.pane
    w.stop().never_twice(a, inside=pane).never_twice(b, inside=pane)
    w.always(a, after=lambda f: f.find(a, kind="text", inside=pane))
    expect(p.host_has(a) == 1 and p.host_has(b) == 1, "the host doesn't have each once")


@check("D-1", ways=(DARK,), web=True)
def resumed(p):
    "A chat whose agent died goes on with the next message, and says so above it"
    p.mine()
    p.say("CRASH")
    p.show("Stderr", 12)
    p.done()
    words = p.fresh("and on we go")
    p.say(words)
    p.show("Resumed from claude binary error", 8)
    p.until(lambda f: p.bubble(words, f), words)
    expect(p.now.find("Resumed from claude binary error").rect.y < p.bubble(words).rect.y, "the line isn't above the message")
    p.until(lambda f: p.host_has(words), "the host to have it", 15)     # (its agent has to start first)
    p.until(p.is_working, "working", 6)
    p.done()
    expect(p.host_has(words) == 1, f"the host has it {p.host_has(words)} times")


@check("D-1", "D-2", "D-16", own=True, ways=(DARK, LIGHT), s=90)
def quit_at_once(p):
    "Quit the moment they're sent, a message and one queued behind it are there again with the host away, and are taken once"
    title = p.mine()
    p.say("WORK 4")
    p.until(p.is_working, "working", 8)
    queued = p.fresh("after that")
    p.say(queued)
    p.until(lambda f: p.bubble(queued, f), queued)
    p.quit()
    p.rig.link("near", "cut")
    p.start(WIDE)
    p.go_to(title)
    p.see("WORK 4", 8, inside=p.pane)
    p.see(queued, 8, inside=p.pane)
    p.rig.link("near", "ok")
    w = p.watch()
    p.until(lambda f: p.host_has(queued), "the host to have it", 40)
    p.rest(4)
    pane = p.pane
    w.stop().always(queued, inside=pane).never_twice(queued, inside=pane)
    expect(p.host_has(queued) == 1 and p.host_has("WORK 4") == 1, f"the host has them {p.host_has('WORK 4')} and {p.host_has(queued)} times")


@check("D-1", "D-2", "3-26", own=True, ways=(DARK,), web=True)
def queue_to_chat(p):
    "Between its host taking a queued message and saying it, it stays in sight, one alone or two joined"
    p.mine()
    p.rig.link("near", "late", '"_said"')
    for n in (1, 2):
        p.say("WORK 3")
        p.until(p.is_working, "working", 6)
        said = [p.fresh(f"kept {n}{i}") for i in "ab"[:n]]
        w = p.watch()
        for words in said:
            p.say(words)
            p.until(lambda f: p.bubble(words, f), words)
        p.until(lambda f: sum(p.host_has(x) for x in said) == n, "the host to have them", 20)
        p.rest(2)
        p.done()
        pane = p.pane
        w.stop()
        for words in said:
            w.always(words, after=lambda f: f.find(words, kind="text", inside=pane), inside=pane).never_twice(words, inside=pane)
            expect(p.host_has(words) == 1, f"the host has {words!r} {p.host_has(words)} times")


@check("D-1", "D-2", "D-10", "2-17", "3-26", web=True)
def sends_on(p):
    "Cmd+Enter while the agent works queues, each time it's pressed; it isn't put into the turn, and the box is empty after each"
    p.mine()
    p.say("WORK 30")
    p.until(p.is_working, "working", 6)
    said = [p.fresh(w) for w in ("then", "after that", "and last")]
    for t in said:
        p.say(t)
        p.until(lambda f: p.bubble(t, f), t)
        p.until(lambda f: p.box.value == "", f"the box empty after {t!r}", 1.5)
    p.rest(1.5)                                 # (longer than a held Cmd+Enter takes to go into the turn)
    queued_over(p, said[-1], ("Delete this queued message",))
    expect(all(p.host_has(t) == 0 for t in said), "it went into the turn that was running")
    p.press(p.box)
    p.key("esc")


def queued_over(p, words, *names):
    """The pointer on a queued message, wherever a reply coming in has moved it to by then: it, and its named buttons."""
    for _ in range(6):
        q = p.bubble(words)
        p.hover(q)
        p.rest(0.3)
        f = p.now
        q = p.bubble(words, f)
        found = [next((h for h in (f.find(n, inside=Rect(p.edge, q.rect.y - 200, 2000, q.rect.h + 260)) for n in ns) if h), None) for ns in names]
        if all(found):
            return q, found
        p.hover(p.pane)                         # (a pointer that hasn't moved says nothing)
        p.rest(0.1)
    p.shot(f"queued_over-{int(time.time())}.png")
    raise NotBuilt(f"{names[found.index(None)][0]} (its message is at {q.rect})")


@check("D-2", "7-2", web=True)
def queued_look(p):
    "A queued message is as high as a sent one, grey, its three buttons level with its last line"
    p.mine()
    p.say("WORK 25")
    p.until(p.is_working, "working", 6)
    sent = p.until(lambda f: p.bubble("WORK 25", f), "the sent one")
    p.say("WORK 26")
    q = p.until(lambda f: p.bubble("WORK 26", f), "the queued one")
    p.rest(0.4)
    f = p.now
    sent, q = p.bubble("WORK 25", f), p.bubble("WORK 26", f)
    expect(abs(sent.rect.h - q.rect.h) < 0.6, f"lines {sent.rect.h} and {q.rect.h} high")
    expect(sent.words[0].size == q.words[0].size, "in another size")
    a, b = int(sent.words[0].ink[6:] or "ff", 16), int(q.words[0].ink[6:] or "ff", 16)
    expect(sent.words[0].ink != q.words[0].ink and b <= a, "it's no greyer than a sent one")
    p.shot(f"queue-before-{p.name}.png")
    q, found = queued_over(p, "WORK 26", ("Delete this queued message", "window-close"), ("Send now", "lucide-arrow-up"), ("Edit:", "view-refresh"))
    hovered = p.now
    p.shot(f"queue-hover-{p.name}.png")
    for c in found:
        expect(abs(c.rect.cy - q.rect.cy) <= 1.5, f"{c.name[:20]!r} is {c.rect.cy - q.rect.cy:+.1f} pt off the last line's middle")
    expect(found[0].rect.x < found[1].rect.x < found[2].rect.x < q.rect.x, "not ✕ ↑ ⟳, left of the message")
    expect(not any("↑" in t.text for t in hovered.texts), "its arrow is a typed character")
    expect(any(t.icon == "lucide-arrow-up" and t.rect.meets(found[1].rect) for t in hovered.texts), "Send now needs the up arrow")
    for last in (False, False, True):           # (the reply coming in may move it from under the pointer)
        p.press(queued_over(p, "WORK 26", ("Edit:", "view-refresh"))[1][0])
        try:
            p.until(lambda f: "WORK 26" in p.box.value, "it's back in the box", 1.5)
            break
        except Wrong:
            if last:
                raise
    p.key("esc")


@check("D-1", "D-3", "5-3", "6-8", own=True, ways=(DARK,), web=True)
def lost_on_the_way(p):
    "A message whose way or answer is lost is kept, seen, and never doubled"
    p.mine()
    for how in ("taken", "lose"):
        words = p.fresh(how)
        p.rig.link("near", how, words)
        w = p.watch()
        p.say(words)
        p.until(lambda f: f.has(words), words)
        p.rest(5)                                # (its connection is gone for 3 s)
        p.rig.link("near", "ok")
        p.until(lambda f: p.host_has(words) >= 1, f"{how}: the host to have it", 15)
        p.rest(1.5)
        w.stop().always(words, after=words).never_twice(words, inside=p.pane)
        expect(p.host_has(words) == 1, f"{how}: the host has it {p.host_has(words)} times")


@check("D-1", "D-3", "D-13", own=True, ways=(DARK,), s=60, web=True)
def host_away(p):
    "With the host away a message is kept in sight and goes by itself or by one press when it's back"
    p.mine()
    p.rig.link("near", "cut")
    p.rest(0.5)
    words = p.fresh("while away")
    w = p.watch()
    p.say(words)
    p.rest(1.5)
    w.stop().always(words, after=words)
    p.rig.link("near", "ok")
    p.rest(4)
    if not p.host_has(words):
        there = p.see(words)
        p.hover(there)
        p.press(p.any("Send now", "Send it", "go-up", "Send"))
    p.until(lambda f: p.host_has(words), "the host to have it", 12)
    p.rest(1)
    expect(p.host_has(words) == 1, "it went twice")


@check("5-4", "D-1", "D-3", own=True, ways=(DARK,), s=60)
def unconfirmed(p):
    "A message its host never said it had is still there after quitting, can be cancelled, and then never goes"
    a = p.mine()
    words = p.fresh("thought better of")
    p.rig.link("near", "lose", words)
    p.say(words)
    p.until(lambda f: p.bubble(words, f), words)
    p.rest(1)
    p.rig.link("near", "cut")                   # (it goes by itself as its host's back, so its host stays away)
    p.until(lambda f: f.find("Cancel", kind="control"), "its Cancel", 6)
    p.again()
    p.go(a)
    b = p.until(lambda f: p.bubble(words, f), "it there after quitting", 10)
    p.press(p.need("Cancel", 4, inside=Rect(p.edge, b.rect.y - 60, 2000, b.rect.h + 120)))
    p.until(lambda f: not p.bubble(words, f) and p.box.value == words, "its words back in the box, to go on with", 3)
    p.key("cmd+a")
    p.key("backspace")
    p.rig.link("near", "ok")
    p.rest(6)
    expect(p.host_has(words) == 0, "what was cancelled went")
    expect(not p.bubble(words), "it's there again")


@check("D-1", "D-3", own=True, ways=(DARK, LIGHT), s=90)
def sent_as_it_restarts(p):
    "Sent while its host restarts, messages are in the chat at once, there after a quit, and taken once in order, the one it had just taken too"
    title = p.mine()
    p.say(p.fresh("before"))
    p.show("The short answer is", 20)
    p.done()
    said = [p.fresh(x) for x in ("just as it went", "while it was gone", "and one more")]
    p.rig.link("near", "taken", said[0])                # (it gets there, and its connection goes before its answer comes)
    w = p.watch()
    p.say(said[0])
    p.until(lambda f: p.host_has(said[0]), "the host to have the first", 10)
    p.rig.stop("workshop")
    p.rig.link("near", "ok")
    for x in said[1:]:
        p.say(x)
        p.until(lambda f: p.bubble(x, f), f"{x!r} in the chat", 2)
    p.rest(1)
    ink = lambda x: p.bubble(x, p.now).words[0].ink
    before = ink(said[2])
    pane = p.pane
    w.stop()
    for x in said:
        w.always(x, after=lambda f, x=x: p.bubble(x, f), inside=pane).never_twice(x, inside=pane)
    p.quit()
    p.start(WIDE)
    p.go_to(title)
    for x in said:
        p.see(x, 8, inside=p.pane)
    p.rig.start("workshop")
    p.rig.save()
    p.until(lambda f: all(p.host_has(x) for x in said), "the host to have all three", 40)
    p.done()
    p.rest(2)
    expect([p.host_has(x) for x in said] == [1, 1, 1], f"the host has them {[p.host_has(x) for x in said]} times")
    at = [p.see(x, inside=p.pane).rect[1] for x in said]
    expect(at == sorted(at), f"they're out of order: {at}")
    expect(ink(said[2]) != before, f"it's in full colour before its host has it: {before}")


@check("D-1", "D-16", own=True, ways=(DARK,), web=True)
def slow_host(p):
    "On a slow host sending is as quick to the eye, and an open chat never blank"
    p.mine()
    p.rig.link("near", "slow")
    words = p.fresh("slowly")
    p.press(p.box)
    p.type(words)
    p.until(lambda f: words in p.box.value, "it's typed")
    w = p.watch()
    p.key("cmd+enter")
    p.until(lambda f: p.bubble(words, f), words, 1)
    p.show("The short answer is", 20)
    w.stop().always(words).never_blank(inside=p.pane)


@check("D-3", ways=(DARK,), web=True)
def refused(p):
    "A send in a chat whose subscription is used up keeps its words"
    p.go_to("Stopped by a limit")
    words = p.fresh("still wanted")
    p.say(words)
    p.rest(2)
    p.show(words)


@check("D-4", "6-43", web=True)
def follows(p):
    "While it's read to the end it follows; scrolled up it doesn't move by itself"
    p.mine()
    # (a fast answer by itself may be whole before it's drawn once)
    p.say("FAST 700 SLOW 60")
    p.until(p.is_working, "working", 6)
    p.rest(1.2)
    for _ in range(6):
        f = p.now
        low = max((l.seen.bottom for l in f.lines if l.seen.meets(p.pane)), default=0)
        expect(low > p.pane.bottom - 140, f"its end isn't in sight: the last line is at {low:.0f} of {p.pane.bottom:.0f}")
        p.rest(0.12)
    p.done(25)
    p.say("SLOW 150")
    p.until(p.is_working, "working", 6)
    p.rest(0.6)
    p.scroll(p.pane, -500)
    p.rest(0.5)
    line = next((l for l in p.now.lines if p.pane.holds(l.seen.cx, l.seen.cy) and len(l.text) > 24), None)
    expect(line, "nothing to read there")
    w = p.watch()
    p.rest(2.5)
    w.stop().still(line.text, kind="text", inside=p.pane)
    p.key("esc")


@check("D-5", ways=BOTH, web=True)
def states(p):
    "Working, waiting, unseen and idle each show their own in the list; a finished turn stops at once"
    rows = {"working": "Working away", "waiting": "May I list the files?", "idle": p.mine()}     # (one just looked at: another check may have left news in any other)
    seen = {}
    for state, title in rows.items():
        r = p.row(title)
        p.move((p.pane.cx, p.pane.cy))          # (off the list: the tip of the row it was turned at would lie over this one)
        p.rest(0.6)
        r = p.row(title)
        # (what stands out most from the row's ground, over a second: a working chat's dot is a grey that comes and goes, as Rust's)
        off, best = 0, None
        for _ in range(1 if state == "waiting" else 6):
            get = p.pixels()
            ground = get(p.side.right - 60, r.rect.y + 2)
            # (a long name reaches as far where there's no mark: its letters aren't one)
            named = [t.rect for t in p.now.texts if not t.icon and t.rect.y < r.rect.cy < t.rect.bottom and t.rect.x < p.side.right]
            for x in range(24, 80):
                if any(n.x - 1 < p.side.right - x / 2 < n.right + 1 for n in named): continue
                c = get(p.side.right - x / 2, r.rect.cy)
                far = sum(abs(a - b) for a, b in zip(c, ground))
                if far > off:
                    off, best = far, c
            p.rest(0.2)
        seen[state] = best if off >= 40 else None
    expect(seen["working"], "a working chat shows no state")
    expect(seen["waiting"], "a waiting chat shows no state")
    expect(not seen["idle"], f"an idle chat shows {seen['idle']}")
    expect(max(abs(a - b) for a, b in zip(seen["working"], seen["waiting"])) > 40, "working and waiting look alike")
    p.mine()
    p.say("SLOW 40")
    p.until(p.is_working, "working", 6)
    last = p.until(lambda f: not p.is_working(f) and f, "the end", 20)
    p.rest(0.5)
    f = p.now
    p.settle(0.4, 2)                            # (a spinner that never stops would go on drawing)


@check("D-6", "6-28", web=True)
def stop(p):
    "Stop stops, by its button and by Escape, and isn't said as words of the person's"
    p.mine()
    for how in ("button", "esc"):
        p.say("SLOW 300")
        p.until(p.is_working, "working", 6)
        p.rest(0.5)
        if how == "button":
            p.press(p.any("=Stop", "Stop (Esc)", "media-playback-stop"))
        else:
            p.press(p.box)
            p.key("esc")
        p.done(3)
        words = p.now.words(p.pane)
        p.rest(0.7)
        expect(not p.is_working(), "it went on")
        p.lack("[Request interrupted")


@check("D-7", "1-41", "6-44", "3-29", web=True)
def select(p):
    "A passage across paragraphs and calls is marked, copied whole, and let go by Escape"
    p.go_to("One of every tool")
    p.scroll(p.pane, -300)
    p.rest(0.3)
    p.settle(0.4, 5)
    # (clear of the edges, where a drag scrolls)
    lines = [l for l in p.read() if p.pane.y + 50 < l.rect.y and l.rect.bottom < p.pane.bottom - 50 and len(l.text) > 14 and l.words[0].size > 11]
    expect(len(lines) > 3, "too little to mark")
    a, b = lines[0], lines[-1]
    was = p.pixels()
    p.drag((a.rect.x + 2, a.rect.cy), (min(b.rect.right, p.pane.right) - 4, b.rect.cy))
    p.rest(0.2)
    now = p.pixels()
    # (a card's own line, a code box's head and the app's notes aren't text of the answer: they take no shade, and aren't copied)
    shaded = lambda get, l: get(l.rect.x + 1, l.rect.y + 1) != was(l.rect.x + 1, l.rect.y + 1)
    marked = [l for l in lines[1:-1] if shaded(now, l)]
    if not marked:
        raise NotBuilt("marking text")
    expect(len(marked) > 1, "hardly anything was marked")
    p.key("cmd+c")
    got = p.copied()
    for l in marked:
        expect(tidy(l.text)[:20] in tidy(got), f"{l.text[:40]!r} is marked but wasn't copied")
    p.key("esc")
    p.rest(0.3)
    now = p.pixels()
    expect(not any(shaded(now, l) for l in marked), "Escape didn't let it go")


@check("D-7", "5-29", "6-45", web=True)
def select_past_edge(p):
    "Marking goes on past the window's edge, scrolling as it does"
    p.go_to("Messages taller than the window")
    p.scroll(p.pane, -1500)
    p.rest(0.3)
    a = p.until(lambda f: next((l for l in f.lines if p.pane.holds(l.seen.cx, l.seen.cy) and l.seen.h >= l.rect.h - 1 and len(l.text) > 14), None), "text to mark")
    was = p.now.scrolled(p.pane)
    p.drag((a.rect.x + 2, a.rect.cy), (a.rect.x + 90, p.pane.bottom + 40), drop=False)
    p.rest(1)
    now = p.now.scrolled(p.pane)
    p.drop()
    expect(now is not None and was is not None and now != was, "it didn't scroll")


@check("D-8", "D-9", "7-9", web=True)
def bypass_accepts(p):
    "Bypass accepts what's being asked at that moment"
    p.mine()
    p.say("ASK")
    p.need("=Allow", 6)
    p.press(p.any("=Manual", "Permission mode"))
    p.press(p.need("Bypass permissions"))
    p.show("Done, one file.", 6)
    # (a claude that wasn't started with it can't be switched to it: the host keeps it for the chat's next start, and that's no refusal)
    p.until(lambda f: re.search("Bypass|Byp\\w*…", f.words()), "the new mode, or that it's saved for the next start", 3)
    expect("Couldn't switch" not in p.now.words(), "it says it couldn't switch, though the host has saved it for the next start")


@check("D-8", ways=(DARK,), web=True)
def effort_and_model(p):
    "Effort and model picked are what the header says, and the next turn runs"
    p.mine()
    p.on_model("Opus 5.6")
    p.press(p.any("=High effort", "=Medium effort", "=Low effort", "Thinking effort"))
    p.press(p.need("Low effort"))
    p.until(lambda f: f.find("Low effort") and not f.find("Medium effort"), "Low effort in the header")
    p.say(p.fresh("go on"))
    p.show("The short answer is", 12)


@check("D-9", "6-56", "6-58", "7-8", web=True)
def permission(p):
    "A permission is the call's own card, can be pressed, and does what it says; twice in a row"
    p.mine()
    for press, says in (("=Allow", "Done, one file."), ("=Deny", "OK, skipped it.")):
        p.say("ASK")
        b = p.need(press, 6)
        p.show("ls -la")
        w = p.watch()
        p.press(b)
        p.show(says, 6)
        p.gone(press, 2)
        w.stop().never_blank(inside=p.pane)
        p.done()


@check("D-9", "6-59", web=True)
def question(p):
    "A question is answered by its choices, several where it takes several"
    p.mine()
    p.say("QUESTION")
    p.need("Which sections should fold?", 6)
    p.press("Client only")
    p.press("Docked")
    p.press("Uncategorised")
    p.press(p.need("=Answer"))
    p.show("Going with Client only", 6)


@check("D-9", web=False, s=90)
def question_quick(p):
    "Answer pressed with no pause after the last choice is taken, five times of five, and sent once"
    def quick(at):
        p.move(at)
        p._button(True, 0, 1)
        p._button(False, 0, 1)
    # (one that isn't lit says so)
    find = lambda f: f.find("=Answer") or f.find("=Answer, dimmed")
    for n in range(5):
        p.mine()
        p.say("QUESTION")
        p.until(lambda f: f.find("Which sections should fold?"), "the question", 25)
        p.rest(0.3)
        p.press("Client only")
        p.rest(0.4)
        answer = p.until(find, "Answer").rect
        # (not lit, it does nothing)
        quick((answer.cx, answer.cy))
        p.rest(0.4)
        expect(find(p.now), "Answer was taken with a question still open")
        last, answer = p.need("Docked").rect, p.until(find, "Answer").rect
        quick((last.cx, last.cy))
        quick((answer.cx, answer.cy))
        p.until(lambda f: not find(f), f"time {n + 1}: the answer taken at the first press", 5)
        p.show("Going with Client only", 8)
        n_there = [json.dumps(r) for r in p.rig.said(p.key_of_chat) if r.get("type") == "user" and "tool_result" in json.dumps(r) and "Docked" in json.dumps(r)]
        expect(len(n_there) == 1, f"time {n + 1}: the answer reached the host {len(n_there)} times")


@check("D-9", web=True)
def question_own(p):
    "A question's Other has a box: typed in, cut, pasted and undone as any other, and what's in it is the answer"
    p.mine()
    p.say("QUESTION")
    p.need("Which sections should fold?", 6)
    p.press("Other")
    own = lambda: p.need("Your own answer", role="field")
    p.until(lambda f: own(), "its box")
    p.type("Neither of them")
    p.until(lambda f: own().value == "Neither of them", "what's typed", 3)
    p.key("cmd+a"); p.key("cmd+x")
    p.until(lambda f: own().value == "", "cut", 3)
    p.key("cmd+v")
    p.until(lambda f: own().value == "Neither of them", "pasted", 3)
    p.key("cmd+z"); p.key("cmd+shift+z")
    p.until(lambda f: own().value == "Neither of them", "undone and done again", 3)
    p.press("Docked")
    p.press("Uncategorised")
    p.press(p.need("=Answer"))
    p.show("Neither of them", 6)


@check("D-10", "2-1", "6-2", "7-16", web=True)
def enter_breaks(p):
    "In a chat's box Enter and Shift+Enter break the line, Cmd+Enter sends"
    p.mine()
    words = p.fresh("over two lines")
    p.press(p.box)
    p.type(words)
    p.key("enter")
    p.type("and")
    p.key("shift+enter")
    p.type("three")
    p.rest(0.2)
    expect(p.box.value.replace("\r", "") == f"{words}\nand\nthree", f"the box has {p.box.value!r}")
    expect(not p.is_working(), "Enter sent it")
    p.key("cmd+enter")
    p.until(lambda f: p.box.value == "", "it's sent")
    p.show(words)


@check("D-11", "D-12", "6-14", "3-24", web=True)
def box_grows(p):
    "The box wraps and grows by a line as it's needed, its earlier lines in sight in every frame"
    p.mine()
    p.press(p.box)
    low = p.box.rect.bottom
    p.type("first line")
    p.rest(0.2)
    w, heights = p.watch(), [p.box.rect.h]
    for i in range(4):
        p.key("enter")
        p.type(f"line {i}")
        p.until(lambda f: f"line {i}" in p.box.value, "it's typed")
        p.rest(0.1)
        heights.append(p.box.rect.h)
    p.type(" and then a long one that goes on until it has to be broken because it is wider than the box it is in, however wide that is, so it goes on and on")
    p.until(lambda f: p.box.value.endswith("on and on"), "it's typed")
    p.rest(0.1)
    heights.append(p.box.rect.h)
    steps = [round(b - a, 1) for a, b in zip(heights, heights[1:])]
    expect(all(s > 10 for s in steps), f"it grew by {steps}")
    # The second line puts the first above the 28-point buttons, reclaiming
    # their width. Later lines each add just the line height (Composer.box).
    line = steps[1]
    extra = max(0, (28 - line) / 2)
    expect(abs(steps[0] - line - extra) < 1, f"wrong clearance above the buttons: {steps}")
    expect(max(steps[1:4]) - min(steps[1:4]) < 1, f"uneven line heights: {steps}")
    expect(abs(p.box.rect.bottom - low) < 1.5, "its foot moved")
    if p.now.has("first line"):
        w.stop().always("first line")
    else:
        w.stop()
        raise Wrong("the first line is out of sight")


@check("D-12", "5-12", web=True)
def focused(p):
    "The box has the keyboard as its chat opens, with a caret of the text's colour"
    p.mine()
    p.type("no press first")
    p.rest(0.6)
    expect("no press first" in p.box.value, "opening the chat didn't put the keyboard in its box")
    c = p.now.carets
    if c:
        ink = next((l.words[0].ink for l in p.now.lines if "no press first" in l.text), "")
        expect(c[-1][1][:6] == ink[:6], f"the caret is {c[-1][1]}, the text {ink}")


@check("D-12", ways=(DARK,), web=True)
def rename(p):
    "Rename opens with the name selected: typing replaces it"
    title = p.spare()
    p.right(p.row(title))
    p.press(p.need("Rename"))
    p.rest(0.4)
    new = p.fresh("Named anew")
    p.type(new)
    p.until(lambda f: f.field and f.field.value == new, "the new name alone in the box", 1)
    p.key("enter")
    p.until(lambda f: f.find(new, inside=p.side), "its new name in the list", 5)


@check("D-13", "D-29", "6-9", "4-27", web=True)
def drafts(p):
    "A draft is kept with its chat, over switching and a restart"
    a, words = p.mine(), p.fresh("half a thought")
    p.press(p.box)
    p.type(words)
    b = p.mine()
    expect(words not in p.box.value, "it's in the other chat's box")
    p.go_to(a)
    expect(p.box.value == words, f"switching left {p.box.value!r}")
    p.rest(1)
    p.again()
    p.until(lambda f: f.lines and p.side, "the list", 10)
    p.go_to(a)
    expect(p.box.value == words, f"a restart left {p.box.value!r}")


@check("D-14", web=True)
def lists_open(p):
    "/ and @ answer in a frame or two, and Escape puts them away"
    p.mine()
    p.press(p.box)
    for c in "/@":
        n = len(p.now.controls)
        w = p.watch()
        p.type(c)
        try:
            p.until(lambda f: len(f.controls) > n + 2, "a list", 1.5)
        except Wrong:
            raise NotBuilt(f"the list after {c}")
        w.stop()
        first = next(f for f in w.frames if len(f.controls) > n + 2)
        typed = p.did[-1]["n"]
        quick(first.n - typed <= 3, f"{c} came {first.n - typed} frames after")
        p.key("esc")
        p.until(lambda f: len(f.controls) <= n + 1, "the list gone", 1)
        expect(p.box.value == c, "Escape took the words too")
        p.key("backspace")


@check("D-15", "6-11", ways=(DARK,), web=True)
def typing_speed(p):
    "Typing costs no more in a chat of ten thousand turns than in an empty one"
    cost = {}
    for title in ("Nothing said yet", "Ten thousand turns"):
        p.go_to(title)
        p.press(p.box)
        p.settle(0.3, 5)
        w = p.watch()
        p.type("the quick brown fox jumps over it", 0.02)
        p.rest(0.2)
        cost[title] = sorted(w.cost())[len(w.stop().frames) // 2]
        p.key("cmd+a")
        p.key("backspace")
    a, b = cost.values()
    quick(b < max(4, a * 2), f"{b:.1f} ms a frame, {a:.1f} in an empty chat")


@check("D-43", ways=(DARK,), web=True)
def ask_from_box(p):
    "What's written while a question waits is queued in sight, and the question can still be answered"
    p.mine()
    p.say("QUESTION")
    p.need("Which sections should fold?", 6)
    words = p.fresh("Put them all by the door")
    p.say(words)
    p.until(lambda f: p.bubble(words, f), "it over the box", 3)     # (not still in the box: the question moves up as it comes)
    p.settle(0.25, 5)
    p.press("Client only")
    p.press("Docked")
    p.press(p.need("=Answer"))
    p.gone("=Answer", 3)
    p.show(words, 3)
    p.until(lambda f: any("Client only" in json.dumps(r) and "Docked" in json.dumps(r) and "tool_result" in json.dumps(r) for r in p.rig.said(p.key_of_chat)), "the chat told what was picked", 8)


@check("D-43", "7-46", own=True, ways=(DARK,), web=True)
def inbox_ask_from_box(p):
    "An Inbox ask is answered by what's written in the box of the chat it came from"
    p.go_to("Count the shelves")
    pane = p.pane
    p.need("What shall the sign say?", inside=pane)
    p.press("=Reply", inside=pane)
    p.until(lambda f: f.field and f.field.rect.y > pane.bottom - 60, "the caret in the chat's box")
    words = p.fresh("Mind the step")
    p.type(words)
    p.key("cmd+enter")
    p.until(lambda f: not f.find("Leave it blank", kind="control", inside=pane), "the ask answered", 8)
    p.rest(1.5)
    expect(p.host_has(words, chat="shelves") <= 1, "the chat was told it twice")


@check("D-44", "7-56", ways=BOTH, s=60, web=True)
def new_session(p):
    "New session opens an empty chat with the keyboard in its box, twice quickly, and a first message goes"
    b = p.any("=New session", "New session")
    p.press(b)
    p.rest(0.15)
    p.press(b)
    p.rest(0.6)
    words = p.fresh("a new start")
    p.type(words)
    p.rest(0.2)
    expect(words in p.box.value, "the keyboard isn't in the new chat's box")
    p.key("cmd+enter")
    p.show(words)
    p.show("The short answer is", 20)


@check("D-45", "1-39", "7-4", "6-49", web=True)
def revert(p):
    "Revert is beside every message of the person's, as large as its neighbours, and puts the words back"
    p.mine()
    words = p.fresh("take this back")
    p.say(words)
    p.show("The short answer is", 12)
    p.done()
    p.rest(0.3)
    b = p.bubble(words)
    p.hover(b)
    r = p.any("Revert", "view-refresh", inside=Rect(p.edge, b.rect.y - 40, 2000, b.rect.h + 80))
    expect(abs(r.rect.w - r.rect.h) < 1 and 20 <= r.rect.h <= 30, f"it's {r.rect}")
    p.press(r)
    p.until(lambda f: words in p.box.value, "the words back in the box", 5)


@check("1-40", s=60)
def revert_with_a_picture(p):
    "A message taken back has its picture in the box again as well as its words: Escape puts back what was there, and sent again the picture goes with it"
    from .composer import picture
    p.mine()
    words = p.fresh("look at this")
    p.press(p.box)
    p.type(words)
    p.verb(f"dropfiles Message <- {picture('harbour.png')}")
    p.need("Remove harbour.png", 6)
    p.key("cmd+enter")
    p.until(lambda f: p.host_has(words) == 1, "its host to have it", 10)
    p.show("The short answer is", 12)
    p.done()
    p.rest(0.5)
    p.press(p.box)
    p.type("half a thought")
    p.verb(f"dropfiles Message <- {picture('lamp.png', 60, 90, (200, 80, 40))}")
    p.need("Remove lamp.png", 6)
    def back():
        b = p.bubble(words)
        p.hover(b)
        p.press(p.any("Revert", inside=Rect(p.edge, b.rect.y - 40, 2000, b.rect.h + 80)))
        p.until(lambda f: p.box.value == words, "its words in the box", 5)
        p.need("Remove pasted image.png", 2)
        expect(not p.now.find("Remove lamp.png"), "what was there before is among it")
    back()
    p.shot(f"revert-picture-{p.name}.png")
    p.key("esc")
    p.until(lambda f: p.box.value == "half a thought" and f.find("Remove lamp.png") and not f.find("Remove pasted image.png"), "what was in the box", 3)
    back()
    p.type(" again")
    p.key("cmd+enter")
    p.until(lambda f: p.host_has(words + " again") == 1, "it with its host", 10)
    sent = next(r for r in p.rig.said(p.key_of_chat) if words + " again" in str(r.get("message", "")) and r["type"] == "user")
    expect(sum(x.get("type") == "image" for x in sent["message"]["content"]) == 1, "its picture isn't with it")


@check("D-45", "1-40", web=True)
def revert_goes(p):
    "What's taken back is only hidden till something's sent: Escape shows it again, sending takes it back for good"
    a = p.mine()
    one, two = p.fresh("the first of them"), p.fresh("the second of them")
    for words in (one, two):
        p.say(words)
        p.show("The short answer is", 12)
        p.until(lambda f: p.bubble(words, f), words)
        p.done()
        p.rest(0.5)
    p.press(p.box)
    p.type("half a thought")
    def back(words):
        b = p.bubble(words)
        p.hover(b)
        p.press(p.any("Revert", inside=Rect(p.edge, b.rect.y - 40, 2000, b.rect.h + 80)))
        p.until(lambda f: p.box.value == words, "its words in the box", 5)
        expect(not p.bubble(words), "it's still in the chat")
    back(two)
    expect(p.bubble(one), "the one before it is gone too")
    p.key("esc")
    p.until(lambda f: p.bubble(two, f) and p.box.value == "half a thought", "all of it as it was", 3)
    back(two)
    p.key("cmd+a")
    other = p.fresh("another way")
    p.type(other)
    p.until(lambda f: p.box.value == other, "it's typed", 3)
    w = p.watch()
    p.key("cmd+enter")
    p.until(lambda f: p.bubble(other, f), other)
    p.show("The short answer is", 12)
    p.done()
    p.rest(0.5)
    w.stop().never(two).always(other)
    p.until(lambda f: p.host_has(other), "what was sent instead with its host", 10)
    expect(p.host_has(other) == 1, "its host was given what was sent instead more than once")
    p.again()
    p.go_to(a)
    p.until(lambda f: p.bubble(other, f), "what was sent instead, after a restart", 10)
    expect(not p.now.has(two), "what was taken back is there again after a restart")


@check("D-45", "D-1", ways=(DARK,), s=120, web=True)
def revert_kept(p):
    "What's sent after a revert, and its answer, are there after each of several restarts, quit in the middle of it too"
    a = p.mine()
    first = p.fresh("the first of them")
    p.say(first)
    p.until(lambda f: p.bubble(first, f), first)
    p.done()
    p.rest(0.5)
    for n in range(3):
        gone, kept = p.fresh("taken back"), p.fresh("in its place")
        p.say(gone)
        p.until(lambda f: p.bubble(gone, f), gone)
        p.done()
        p.rest(0.5)
        b = p.bubble(gone)
        p.hover(b)
        p.press(p.any("Revert", inside=Rect(p.edge, b.rect.y - 40, 2000, b.rect.h + 80)))
        p.until(lambda f: p.box.value == gone, "its words in the box", 5)
        p.key("cmd+a")
        p.type(kept)
        p.until(lambda f: p.box.value == kept, "it's typed", 3)
        p.key("cmd+enter")
        p.until(lambda f: p.bubble(kept, f), kept)
        if n % 2:
            p.done()
        for k in range(3):                      # (the first time perhaps before its host has said it has it)
            p.again()
            p.go(a)
            p.until(lambda f: p.bubble(kept, f), f"round {n}, restart {k}: what was sent instead (its host has it {p.host_has(kept)} times)", 10)
            p.done()
            expect(not p.bubble(gone), f"round {n}, restart {k}: what was taken back is there again")
        p.until(lambda f: p.host_has(kept), "it with its host", 10)
        expect(p.host_has(kept) == 1, "its host was given it more than once")


@check("D-1", "6-6", ways=(DARK,), s=60, web=True)
def taken_back(p):
    "Edit on a queued message puts it back in the box, each time, however soon it's pressed"
    p.mine()
    p.say("SLOW 900")
    p.until(p.is_working, "working")
    for n in range(8):
        words = p.fresh("and that")
        p.say(words)
        p.until(lambda f: p.bubble(words, f), words)
        # A new line of the streaming answer can move Edit between hover and
        # mouse-down. Aim again only if the press missed the button.
        for attempt in range(3):
            q, (edit,) = queued_over(p, words, ("Edit:",))
            start = len(p.did)
            try:
                p.press(edit)
                p.until(lambda f: words in p.box.value, f"round {n}: it back in the box")
                break
            except Wrong:
                if attempt == 2 or not p.bubble(words):
                    raise
                down = next((d for d in p.did[start:] if d["did"] in ("post 4", "mousePressed")), None)
                frame = p.now if not down else next((f for f in reversed(p.frames) if f.n == down["n"]), None)
                if frame is None or any(c.id == edit.id and c.seen.holds(*p.mouse) for c in frame.controls):
                    raise
        p.rest(1)                               # (its host's own draft has come by now)
        expect(p.box.value == words, f"round {n}: the box has {p.box.value!r}")
        expect(not p.bubble(words), f"round {n}: it's still queued")
        p.key("cmd+a")
        p.key("backspace")


@check("D-51", ways=(DARK,), s=60, web=True)
def work_goes_on(p):
    "Background commands go on when a turn is stopped and when the app is quit"
    p.mine()
    p.say("BACKGROUND 20 SLOW 200")
    p.until(p.is_working, "working", 6)
    p.rest(2)
    p.press(p.box)
    p.key("esc")
    p.done(5)
    alive = lambda: next(c for c in p.rig.host().chats().values() if c["id"] == p.rig.ids[p.key_of_chat])
    was = alive()
    p.again()
    p.row("Juniper")      # (the list may come back where it was left, below its top)
    now = alive()
    expect(bool(was.get("tasks")) == bool(now.get("tasks")) and now["state"] != "stopped", f"it was {was['state']}, now {now['state']}")


def goes_where_seen(p, words, there, *nowhere):
    """Sent in the chat that's on screen, it's in that chat, once, and in none of the others."""
    p.say(words)
    p.until(lambda f: p.bubble(words, f), words)
    p.until(lambda f: p.host_has(words, chat=there) == 1, f"the host's {there} to have {words!r}", 20)
    for k in nowhere:
        expect(p.host_has(words, chat=k) == 0, f"{words!r} went to {k} too")


def two(p):
    """Two idle chats of the check's own, each opened once: their titles and keys."""
    out = []
    while len(out) < 2:
        t = p.mine()
        if t not in [x[0] for x in out]:
            out.append((t, p.key_of_chat))
    return out


@check("D-1", "D-16", own=True, ways=(DARK,), s=90, web=True)
def sent_where_seen(p):
    "What's written goes to the chat that's on screen: just switched to, slow to come, and after its host was away"
    (a, ka), (b, kb) = two(p)
    # Half written in one, the other opened: each keeps its own words.
    half = p.fresh("half in b")
    p.press(p.box)
    p.type(half)
    p.press(p.row(a))
    p.type("x")                                 # (no wait: the first key after the press)
    p.until(lambda f: a[:12] in " ".join(l.text for l in f.lines if l.rect.bottom <= 48), a)
    expect(half not in p.box.value, "the other chat's words came along")
    p.key("backspace")
    goes_where_seen(p, p.fresh("in a"), ka, kb)
    p.done()
    p.go_to(b)
    p.until(lambda f: half in p.box.value, "its half-written words")
    p.key("cmd+enter")
    p.until(lambda f: p.host_has(half, chat=kb) == 1, "them sent", 15)
    expect(p.host_has(half, chat=ka) == 0, "b's words went to a")
    p.done()
    # Its text is still on its way.
    p.rig.link("near", "slow")
    c = p.spare()
    kc = p.key_of_chat
    p.press(p.row(c))
    goes_where_seen(p, p.fresh("in c, before its text"), kc, ka, kb)
    p.done(30)
    # Its host goes and comes back with words in the box.
    late = p.fresh("written while it was away")
    p.press(p.box)
    p.type(late)
    p.rig.link("near", "cut")
    p.rest(1)
    p.rig.link("near", "ok")
    p.rest(9)
    expect(late in p.box.value and c[:12] in " ".join(l.text for l in p.now.lines if l.rect.bottom <= 48), "its words or its chat changed")
    p.key("cmd+enter")
    p.until(lambda f: p.host_has(late, chat=kc) == 1, "it sent", 20)
    expect(p.host_has(late, chat=ka) + p.host_has(late, chat=kb) == 0, "it went elsewhere too")


@check("D-1", own=True, ways=(DARK,), s=70, web=True)
def begun_elsewhere(p):
    "A new session that gets its chat while another's open takes neither its place nor what's written there"
    a = p.mine()
    ka = p.key_of_chat
    p.rig.link("near", "slow")
    p.press(p.see("=New session"))
    p.until(lambda f: p.box and p.box.value == "", "an empty box")
    first = p.fresh("begins a chat")
    p.say(first)
    p.press(p.row(a))
    mine = p.fresh("goes on in a")
    p.type(mine)
    p.rest(4)                                   # (the new one has its chat by now)
    expect(a[:12] in " ".join(l.text for l in p.now.lines if l.rect.bottom <= 48), "the new chat took the open one's place")
    expect(mine in p.box.value, f"the box has {p.box.value!r}")
    p.key("cmd+enter")
    p.until(lambda f: p.host_has(mine, chat=ka) == 1, "it in a", 20)
    expect(p.host_has(first, chat=ka) == 0, "the new session's words went to a")


@check("D-6", "1-37", "6-50", "7-5", web=True)
def stopped_calls(p):
    "Escape ends every spinner in the turn: a call still running says it was interrupted, after reopening the chat too"
    title = p.mine()
    p.say("STEPS 1 40")
    p.until(p.is_working, "working", 6)
    p.until(lambda f: any("Bash" in l.text for l in p.read(f)), "its command", 6)
    p.key("esc")
    p.done(3)
    cut = lambda f: any("interrupted" in l.text.lower() for l in p.read(f))
    p.until(cut, "the call said to be interrupted", 2)
    p.rest(1)
    w = p.watch()
    p.rest(1.2)
    w.stop()
    # (in the chat itself: a chat at work in the list goes on moving)
    looks = lambda f: [x for kind in ("fill", "text", "pic") for x in f.raw[kind] if p.pane.holds(x[0] + 1, x[1] + 1) and x[2] > 2]
    moved = [a for a, b in zip(w.frames, w.frames[1:]) if looks(a) != looks(b)]
    expect(len(moved) <= 1, f"something still moves: {len(moved)} frames in 1.2 s")
    p.go_to("Who said what")
    p.go_to(title)
    expect(cut(p.now), "opened again, it doesn't say it was interrupted")


@check("D-1", "5-8", "4-17", web=True)
def nothing_twice(p):
    "Nothing in a chat is there twice: not as it comes, nor when it's opened again"
    title = p.mine()
    first, last = p.fresh("STEPS 3 0.4 what's first"), p.fresh("STEPS 3 0.4 what's last")
    w = p.watch()
    for words in (first, last):
        p.say(words)
        p.until(lambda f: p.is_working(f), "it at work", 6)
        p.done(20)
    p.rest(0.6)
    pane = p.pane
    w.stop().never_twice(first, inside=pane).never_twice(last, inside=pane)
    at_end = lambda: [l.text for l in p.read()]
    was = at_end()
    p.go_to("Who said what")
    p.go_to(title)
    p.rest(0.5)
    expect(at_end() == was, f"opened again it reads otherwise: {[x for x in at_end() if x not in was][:4]} for {[x for x in was if x not in at_end()][:4]}")


@check("D-1", "2-18", "4-2", ways=(DARK,), s=60, web=True)
def two_apps(p):
    "Two apps on one chat show the same messages in the same order, whichever they were sent from"
    title = p.mine()
    key = p.key_of_chat
    with hand(Desktop)(p.rig, name=p.name + "-other", size=NARROW) as q:
        q.go_to(title)
        q.key_of_chat = key
        said = []
        for who, n in ((p, "one"), (q, "two"), (p, "three")):
            words = who.fresh(n)
            said.append(words)
            who.say(words)
            for x in (p, q):
                x.until(lambda f: x.bubble(words, f), f"{words!r} in both", 4)
                x.done(20)
        for x in (p, q):
            lines = [l.text for l in x.read()]
            expect([lines.count(s) for s in said[1:]] == [1, 1], f"not once each: {[lines.count(s) for s in said]}")
            expect(lines.index(said[1]) < lines.index(said[2]), "not in the order they were sent")


def dots_text(p, f=None):
    return next((t for t in reversed((f or p.now).texts) if t.text in ("•", "••", "•••", "●") and t.rect.y > p.pane.bottom - 60 and t.rect.x > p.edge), None)


def dots(p, f=None):
    """The dots at the chat's foot: how many, and their colour. None: there are none."""
    t = dots_text(p, f)
    return t and (t.text, t.ink)


def dots_seen(p):
    """How many of them can be seen: they're all said at once, and uncovered one by one."""
    t = dots_text(p)
    if not t:
        return 0
    get, r = p.pixels(), t.rect
    ground, n, on = get(r.x - 3, r.y + 1), 0, False
    for k in range(0, 60):
        x = r.x - 1 + k / 2
        lit = any(sum(abs(a - b) for a, b in zip(get(x, r.y + y / 2), ground)) > 60 for y in range(0, int(r.h * 2)))
        n, on = n + (lit and not on), lit
    return n


@check("D-5", "3-25", "4-1", "7-6", "1-47", "6-52", own=True, ways=(DARK,), s=80, web=True)
def foot_dots(p):
    "The dots at the chat's foot step while the agent's at it, stand grey when nothing comes, are one amber dot when it asks, and go as it ends or dies"
    p.mine()
    p.say("SLOW 200")
    p.until(p.is_working, "working", 6)
    seen, t = set(), time.time()
    while not {1, 2, 3} <= seen and time.time() < t + 9:
        seen.add(dots_seen(p))
    expect({1, 2, 3} <= seen, f"they don't step: {seen}")
    p.done()
    p.until(lambda f: not dots(p, f), "no dots between turns", 2)
    p.say("ASK")
    amber = p.until(lambda f: (dots(p, f) or ("",))[0] == "●" and dots(p, f), "one dot while it asks", 8)
    p.press(p.any("Allow"))
    p.done()
    p.say("SILENT 24")
    p.until(p.is_working, "working", 6)
    p.rest(17)
    still = {dots(p)}
    for _ in range(5):
        p.rest(0.3)
        still.add(dots(p))
    expect(len(still) == 1 and None not in still, f"with nothing coming they go on: {still}")
    expect(next(iter(still))[1] != amber[1], "it looks as if it asks")
    p.done(20)
    p.say("FETCH 20")
    p.until(p.is_working, "working", 6)
    p.rest(17)
    seen, t = set(), time.time()
    while not {1, 2, 3} <= seen and time.time() < t + 6:
        seen.add(dots_seen(p))
    expect({1, 2, 3} <= seen, f"they stand still while a call of its runs: {seen}")
    p.done(20)
    p.say("BACKGROUND 12")
    p.show("1 background process", 12)
    p.done()
    p.until(lambda f: not dots(p, f) and f.has("1 background process"), "what's left running, and no dots", 3)
    p.say("CRASH")
    p.until(p.is_working, "working", 6)
    p.show("Stderr", 12)
    p.until(lambda f: not dots(p, f) and not p.is_working(f), "no dots after it died", 2)


@check("6-57", web=True, s=100)
def dots_through_a_long_call(p):
    "The dots go on stepping through a call that takes long, whatever it calls"
    p.mine()
    p.say("FETCH 45")
    p.until(p.is_working, "working", 6)
    p.rest(16.5)
    seen, t = set(), time.time()
    while not (len(seen - {0}) >= 2) and time.time() < t + 14:
        seen.add(dots_seen(p))
    expect(len(seen - {0}) >= 2, f"with its call still going they stand: {seen}")
    p.done(40)


@check("3-36", "D-9", "6-57", ways=BOTH, web=True)
def stray_ask(p):
    "A permission for a call the chat hasn't got has a card of its own at its end, and pressing Allow lets it go on"
    p.mine()
    p.say("ASKALONE")
    p.show("ls -la /srv", 8)
    card = p.now.find("ls -la /srv", inside=p.pane)
    p.need("Deny")
    p.shot(f"stray-ask-{p.name}.png")
    allow = p.any("=Allow")
    expect(allow.rect.y > card.rect.y - 2, "its buttons are above it")
    p.press(allow)
    p.show("Done, one file.", 8)
    p.done()
    expect(not p.now.find("=Allow", inside=p.pane), "it still asks")


@check("1-38", "D-6", "2-20", own=True, ways=(DARK,), s=70, web=True)
def stop_deaf(p):
    "An agent that doesn't heed a stop is stopped all the same, with one line however often it's pressed, and answers what's sent next"
    p.mine()
    p.say("DEAF 60")
    p.until(p.is_working, "working", 6)
    p.rest(1)
    p.press(p.box)
    for _ in range(10):
        p.key("esc")
        p.rest(0.1)
    p.done(8)
    p.rest(1)
    said = [l.text for l in p.read()]
    expect(sum("nterrupt" in t or "topped" in t for t in said) <= 1 or len(set(t for t in said if "topped" in t)) == 1 and sum("topped" in t for t in said) == 1, f"said more than once: {[t for t in said if 'nterrupt' in t or 'topped' in t]}")
    words = p.fresh("are you there")
    p.say(words)
    p.show("The short answer is", 12)
    p.done()


@check("D-2", "3-22", own=True, ways=(DARK,), s=70)
def queue_shared(p):
    "A queued message shows in another app on the chat, taking it back there takes it back here, and one that stays is sent once with both gone"
    title = p.mine()
    key = p.key_of_chat
    with hand(Desktop)(p.rig, name=p.name + "-other", size=NARROW) as q:
        q.go_to(title)
        q.key_of_chat = key
        p.say("WORK 14")
        p.until(p.is_working, "working", 6)
        gone, stays = p.fresh("never mind"), p.fresh("this one stays")
        for words in (gone, stays):
            p.say(words)
            q.until(lambda f: q.bubble(words, f), f"{words!r} in the other", 3)
        _, (delete,) = queued_over(q, gone, ("Delete this queued message",))
        q.press(delete)
        p.until(lambda f: not p.bubble(gone, f), "it's taken back here too", 3)
        expect(p.bubble(stays), "the other one is gone too")
    p.quit()
    end = time.time() + 40 * rigs.longer()
    while not p.host_has(stays) and time.time() < end:
        time.sleep(0.5)
    time.sleep(2)
    expect(p.host_has(stays) == 1 and p.host_has(gone) == 0, f"the host has them {p.host_has(stays)} and {p.host_has(gone)} times")
    p.start(WIDE)


@check("D-2", "3-19", "3-20", own=True, ways=(DARK,), s=70, web=True)
def send_now(p):
    "Send now puts a queued message into the turn that's running: its command and its subagents go on to their ends"
    p.mine()
    p.say("AGENTS 2 12")
    p.until(p.is_working, "working", 6)
    p.rest(2)
    words = p.fresh("and mind the gap")
    p.say(words)
    b = p.until(lambda f: p.bubble(words, f), words)
    p.hover(b)
    p.press(p.any("Send now", inside=Rect(p.edge, b.rect.y - 30, 2000, b.rect.h + 60)))
    p.rest(1)
    expect(p.is_working(), "the turn was stopped")
    p.done(40)
    p.rest(1)
    said = " ".join(l.text for l in p.read())
    expect("nterrupted" not in said, "something was interrupted")
    expect(len([l for l in p.now.lines if l.seen.meets(p.pane) and words in l.text]) == 1, "it isn't there once")
    p.lack("Send now")


@check("D-9", own=True, near=True, ways=BOTH, s=60)
def hand_over(p):
    "Circumvent lists the host's models with the chat's own ticked; the one picked gets the task, and the permission is answered no"
    p.rig.link("near", "cut")
    p.rest(0.5)
    p.rig.link("near", "ops")
    p.rest(2)
    p.mine()
    p.say("ASK")
    b = p.until(lambda f: f.find("=Circumvent", inside=p.pane), "Circumvent", 8)
    p.press(b)
    p.until(lambda f: f.find("Search models"), "the models", 2)
    p.shot(f"hand-over-{p.name}.png")
    was = len(p.rig.host().chats())
    p.press(p.until(lambda f: next((l for l in f.lines if l.text.strip() == "Sonnet 5.5" and l.rect.y > 60), None), "another model in the list", 3))
    p.until(lambda f: not f.find("=Allow", inside=p.pane), "the permission answered", 8)
    p.until(lambda f: len(p.rig.host().chats()) > was, "the chat it went to", 10)
    p.done()


@check("B-21", "P237-1", ways=BOTH, web=True, s=60)
def last_turn_said(p):
    "After a turn the foot says beside the folder its turns, seconds, and tokens read and written, and gives way where there's no room"
    p.mine()
    foot = lambda f: f.words(Rect(p.edge, f.size[1] - 40, 2000, 40))
    expect(" tok" not in foot(p.now), "it says one before any turn")
    p.say("Wind the clock")
    p.done()
    said = p.until(lambda f: re.search(r"(\d+) turns · ([\d.]+)s · ↓ ([\d.]+k?) / ↑ ([\d.]+k?) tok", foot(f)) or (p.now.size[0] < 900 and "turns" not in foot(f)), "the last turn's line", 5)
    p.rest(0.3)
    p.shot(f"last-turn-{p.name}.png")
    if said is not True:
        expect(said.groups() == ("2", "1.5", "1k", "50"), f"it says {said.group(0)}")
    boxes = sorted((l.rect.x, l.rect.right) for l in p.now.lines if not re.match(r"[\d.]+k? / ", l.text) if l.rect.y > p.now.size[1] - 40 and l.rect.x > p.edge)
    expect(all(b[0] >= a[1] - 1 for a, b in zip(boxes, boxes[1:])), f"words of the foot lie over each other: {boxes}")


@check("5-4", "D-3", own=True, ways=(DARK,), s=70)
def unconfirmed_queue(p):
    "Losing the connection while queuing gives that bubble Cancel, with the words returned once"
    p.mine()
    p.say("WORK 35")
    p.until(p.is_working, "working", 8)
    words = p.fresh("withdraw this queue entry")
    p.rig.link("near", "lose", words)
    p.say(words)
    p.until(lambda f: p.bubble(words, f), words)
    p.rig.link("near", "cut")
    p.show("Not confirmed", 16)
    p.settle(0.35, 3)
    p.shot(f"cancel-queue-{p.name}.png")
    cancel = next(t for t in p.now.texts if t.text == "Cancel" and t.rect.meets(p.pane))
    p.press((cancel.rect.cx, cancel.rect.cy))
    p.until(lambda f: not p.bubble(words, f) and p.box.value == words, "back in the box")
    p.rig.link("near", "ok")
    p.rest(5)
    expect(not p.bubble(words) and not p.host_has(words), "the cancelled message returned")


@check("5-3", "D-1", own=True, ways=(LIGHT,), s=100)
def slow_remote_queue(p):
    "Two messages on a slow mesh link survive a cut and arrive once in order"
    p.go_to("Sweep the attic stairs")
    p.rig.link("far", "slow")
    p.say("WORK 14")
    p.until(p.is_working, "working on the remote host", 12)
    one, two = p.fresh("first note"), p.fresh("second note")
    p.say(one)
    p.until(lambda f: p.bubble(one, f), one)
    p.rig.link("far", "cut")
    p.rest(1)
    p.say(two)
    p.until(lambda f: p.bubble(two, f), two)
    p.rig.link("far", "ok")
    def delivered(f):
        return p.host_has(two, "attic", "attic/willow-1")
    p.until(delivered, "second note on the remote host", 50)
    p.done(25)
    p.rest(2)
    for words in (one, two):
        expect(p.host_has(words, "attic", "attic/willow-1") == 1, f"{words} missing or repeated")
    transcript = str(p.rig.said("attic/willow-1", "attic"))
    expect(transcript.index(one) < transcript.index(two), "out of order on the remote host")
