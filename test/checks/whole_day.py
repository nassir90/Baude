"""One person's day, in one run of the app: what the parts tried apart don't show is what breaks between them."""
from checks import *
from checks.reading import last_line, picture, through
from checks.settings import general
from checks.window import MENUS


@check("D-1", "D-4", "D-9", "D-23", "D-26", "D-29", "D-37", "D-44", ways=(DARK, LIGHT), own=True, s=100)
def whole_day(p):
    "One day through in one app: read, send, queue, stop, answer, copy, a picture, the Inbox, another host, a Bot, its memory, feedback, the theme, quit and back"
    did, left = [], []

    def step(what):
        """Each part of the day is tried even when one before it isn't there; what's missing is said at the end."""
        def run(f):
            try:
                f()
                did.append(what)
            except NotBuilt as e:
                left.append(f"{what}: no {e}")
            except Wrong as e:
                left.append(f"{what}: {str(e)[:160]}")
                p.shot(f"day-{what.replace(' ', '-')}-{'light' if p.light else 'dark'}.png")
            for _ in range(2):
                p.key("esc")                    # (whatever it left open)
            p.rest(0.1)
        return run

    mine = p.spare()
    pane = lambda: p.pane

    @step("reads back")
    def _():
        p.go_to(mine)
        w = p.watch()
        p.fling(pane(), -900)
        p.rest(0.2)
        p.fling(pane(), 4000)
        p.rest(0.2)
        w.stop().never_blank(inside=pane()).smooth(pane())

    @step("sends and sees it stay")
    def _():
        p.go_to(mine)
        words = p.fresh("is the lamp lit")
        w = p.watch()
        p.say(words + " TOOLS 2")
        p.until(lambda f: p.bubble(words, f), "the message")
        p.show("All done", 20)                  # (not working yet isn't done: what's said next would be taken into this turn)
        p.done(20)
        w.stop().always(words, after=words).never_twice(words, inside=pane())

    @step("queues two, edits one, stops")
    def _():
        p.go_to(mine)
        p.say("SLOW 400")
        p.until(p.is_working, "working")
        a, b = p.fresh("then this"), p.fresh("and that")
        for t in (a, b):
            p.say(t)
            p.until(lambda f: p.bubble(t, f), t)
        q = p.bubble(b)
        p.hover(q)
        p.press(p.any("Edit:", "view-refresh", inside=Rect(p.edge, q.rect.y - 30, 2000, q.rect.h + 60)))
        p.until(lambda f: b in p.box.value, "it back in the box")
        p.type(", sooner")
        p.key("cmd+enter")
        p.until(lambda f: p.bubble("sooner", f), "it edited")
        p.press(p.box)
        p.key("esc")
        p.until(lambda f: not f.has("[Request interrupted"), "no words that aren't mine")
        p.done(25)

    @step("answers a permission")
    def _():
        p.go_to(mine)
        p.say("ASK")
        p.press(p.need("=Allow", 6))
        p.show("Done, one file.", 6)

    @step("answers a question")
    def _():
        p.go_to(mine)
        p.say("QUESTION")
        p.need("Which sections should fold?", 6)
        for c in ("Client only", "Docked", "Uncategorised"):
            p.press(c)
        p.press(p.need("=Answer"))
        p.show("Going with Client only", 6)

    @step("copies a passage")
    def _():
        p.go_to("Fix the slow clock")
        last_line(p)
        at = next(l for l in p.read(inside=pane()) if len(l.text) > 20 and l.seen.h >= l.rect.h - 1 and l.rect.y > pane().y + 20)
        words = tidy(at.text)                   # (one near the top: the last may be an ask's note, which isn't the chat's text)
        p.drag((at.rect.x + 1, at.rect.cy), (at.rect.right + 6, at.rect.cy))
        p.key("cmd+c")
        p.rest(0.1)
        got = p.copied()
        expect(tidy(got)[:12] == words[:12], f"it copied {got[:60]!r}, not {words[:60]!r}")

    step("opens a picture and leaves it")(lambda: picture(p))

    @step("answers an ask in the Inbox")
    def _():
        from checks.inbox import find_ask, whole
        page = whole(p)
        at = find_ask(p, page, "What shall the sign say?")
        p.press((at.rect.x + 10, at.rect.cy))
        p.rest(0.4)
        words = p.fresh("Mind the step")
        p.type(words)
        p.key("enter")
        # (answered, it leaves the list: the box it was searched in has its words still)
        p.until(lambda f: not [l for l in f.lines if l.text == "What shall the sign say?" and l.rect.y > at.rect.y - 20 and l.rect.x > p.edge], "the ask gone from the list", 4)

    @step("starts a session on another host")
    def _():
        from checks.sidebar import session_on_host
        session_on_host(p)

    @step("makes a Bot")
    def _():
        p.right(p.row(mine))
        p.press(p.need("Promote"))
        p.rest(0.4)
        p.press(p.any("=Promote", "=Save", "=Done"))
        p.until(lambda f: not f.find("=Promote", kind="control"), "the dialog gone", 6)
        p.row("Juniper")                        # (the list may be scrolled)

    @step("reads its memory")
    def _():
        from checks.memory import memory
        memory(p)
        p.key("ctrl+opt+b")

    @step("sends feedback")
    def _():
        p.key("cmd+.")
        p.need("Save")
        p.type(p.fresh("the lamp is crooked"))
        p.key("cmd+enter")
        p.gone("=Save", 3)

    @step("changes the theme")
    def _():
        ink = lambda: p.see("=Inbox", kind="text").words[0].ink
        plain = ink()
        general(p)
        p.press(p.need("Theme: Default"))
        for k in ("down", "down", "enter", "esc"):
            p.rest(0.2)
            p.key(k)
        p.until(lambda f: ink() != plain, "the window in the theme's colours", 5)
        general(p)
        p.press(p.see("Theme: ", 5))
        p.press(p.see("=Default", 3, last=True))
        p.key("esc")
        p.until(lambda f: ink() == plain, "Default's own colours again", 5)

    @step("quits and is back where it was")
    def _():
        p.go_to("Fix the slow clock")
        p.scroll(pane(), -600)
        p.rest(1)
        words = last_line(p)
        p.quit()
        p.start()
        p.until(lambda f: f.has(words), f"the chat where it was, at {words[:40]!r}", 8)

    if left:
        raise (Wrong if any(": no " not in l for l in left) else NotBuilt)(f"{len(did)} of {len(did) + len(left)} parts done; " + "; ".join(left))
