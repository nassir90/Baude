"""The side panel's Processes: what runs in the background, stopped, read as it's written, folded away."""
from checks import *
import reference


def panel(p, page):
    """The side panel at one of its pages, beside the chat that's open; where it is."""
    wide = p.box.rect.right
    p.key("ctrl+opt+b")
    p.until(lambda f: p.box.rect.right < wide - 200, "the side panel", 2)
    p.settle(0.3, 3)
    x = p.box.rect.right + 14
    p.press(p.need(page, inside=Rect(x, 0, 2000, 130)))
    p.rest(0.5)
    p.settle(0.3, 3)
    x = p.box.rect.right + 14
    return Rect(x, 100, p.now.size[0] - x, p.now.size[1] - 100)


def shells(p):
    """Five commands of a chat's own, begun; the panel."""
    p.mine()
    p.say("SHELLS")
    p.show("All five are running", 15)
    at = panel(p, "Processes")
    p.until(lambda f: f.has("Watch the log", at), "the commands", 5)
    return at


def buttons(f, at, what):
    """Its controls of that name, from the top."""
    return sorted((c for c in f.controls if what in tidy(c.name + " " + str(c.value)) and c.seen.meets(at)), key=lambda c: c.rect.y)


def row_of(f, at, words):
    return f.find(words, kind="text", inside=at)


@check("D-5", "6-221", ways=(DARK, LIGHT), s=60, web=True)
def output_runs_on(p):
    "A running command's output follows its end, stays where it's scrolled to, and its row never moves for it"
    at = shells(p)
    log = row_of(p.now, at, "Watch the log")
    open_ = lambda f: next(c for c in buttons(f, at, "Show this process's output") if abs(c.rect.cy - row_of(f, at, "Watch the log").rect.cy) < 16)
    p.press(open_(p.now).rect)
    p.until(lambda f: re.search(r"line \d+|\d+", f.words(at)), "its output", 5)
    p.settle(0.2, 1)
    before = p.now.words(at)
    w = p.watch()
    p.rest(3)
    p.until(lambda f: f.words(at) != before, "more of its output", 4)
    w.stop().still("Watch the log", inside=at, kind="text")
    expect(abs(row_of(p.now, at, "Watch the log").rect.y - log.rect.y) < 1, "opening it moved its row")


@check("D-5", "2-47", ways=(DARK, LIGHT_NARROW), s=60, web=True)
def stopping_a_command(p):
    "Stop stops one command: its mark is another at once, it goes grey, and the others go on"
    at = shells(p)
    p.until(lambda f: len(buttons(f, at, "Stop this process")) == 3, "the two short ones' end", 12)
    # (Watch the log, Hold the port and the long one go on by themselves)
    beside = lambda f: [c for c in buttons(f, at, "Stop this process") if abs(c.rect.cy - row_of(f, at, "Watch the log").rect.cy) < 20]
    expect(beside(p.now), "Watch the log has no Stop")
    p.press(beside(p.now)[0].rect)
    p.until(lambda f: not beside(f), "its Stop gone", 4)
    p.rest(1.2)
    expect(not beside(p.now), "it came back")
    expect(len(buttons(p.now, at, "Stop this process")) == 2, "another stopped too")
    p.show("killed", 2, inside=at)


@check("1-82", "1-83", "6-224", ways=BOTH, s=60, web=True)
def one_whole(p):
    "A command opened in the whole panel has its name on top, Back is where it was, twice over, and another chat and back keeps it"
    at = shells(p)
    for _ in range(2):
        was = row_of(p.now, at, "Watch the log").rect
        whole = next(c for c in buttons(p.now, at, "Open this process in the whole panel") if abs(c.rect.cy - was.cy) < 16)
        p.press(whole.rect)
        p.until(lambda f: not f.has("Run the tests", at), "it alone", 2)
        p.settle(0.2, 2)
        expect(p.now.has("Watch the log", at), "its name went")
        p.key("esc")
        p.until(lambda f: f.has("Run the tests", at), "the list again", 2)
        p.settle(0.2, 2)
        now = row_of(p.now, at, "Watch the log").rect
        expect(abs(now.y - was.y) < 1 and abs(now.x - was.x) < 1, f"its row was at {was}, it's at {now}")
    whole = next(c for c in buttons(p.now, at, "Open this process in the whole panel") if abs(c.rect.cy - row_of(p.now, at, "Watch the log").rect.cy) < 16)
    p.press(whole.rect)
    p.until(lambda f: not f.has("Run the tests", at), "it alone", 2)
    here = reference.titles(p.rig)[p.key_of_chat]
    p.go_to("Fix the slow clock")
    expect(not p.now.has("Watch the log", at), "another chat shows this one's command")
    p.go_to(here)
    p.until(lambda f: f.has("Watch the log", at) and not f.has("Run the tests", at), "it whole again, as it was left", 4)


@check("6-223", "3-80", ways=(DARK, LIGHT), web=True)
def nothing_running(p):
    "With nothing in the background the page says so"
    p.go_to("Fix the slow clock")
    at = panel(p, "Processes")
    p.rest(0.3)
    expect(len(p.now.words(at)) > 10, f"it says {p.now.words(at)!r}")


NAMES = ("Read the clock", "Check the tests", "Look for other clocks", "Count the teeth", "Oil the wheels")


def agents(p, say, first="Read the clock"):
    """Subagents a chat of its own starts with the page already open; the panel."""
    p.mine()
    at = panel(p, "Subagents")
    p.show("No subagents yet", 3, inside=at)
    p.say(say)
    p.until(lambda f: row_of(f, at, first), "the first subagent, with the page open", 10)
    return at


@check("D-5", "6-223", "4-100", ways=BOTH, s=90, web=True)
def subagents_come_and_go(p):
    "Begun with the page open, five subagents show nested under who started them, say what they're at without moving, and end in place"
    at = agents(p, "AGENTS 3 12 2")
    p.until(lambda f: all(row_of(f, at, n) for n in NAMES), "all five", 5)
    p.until(lambda f: f.words(at).count("Reading part") == 5, "what each is at", 6)
    p.rest(0.4)
    f = p.now
    spot = {n: row_of(f, at, n).rect for n in NAMES}
    for n in NAMES[3:]:
        expect(spot[n].x > spot["Read the clock"].x + 8, f"{n} isn't set in under the one that started it")
    order = sorted(NAMES, key=lambda n: spot[n].y)
    i = order.index("Read the clock")
    expect(set(order[i + 1:i + 3]) == set(NAMES[3:]), f"the two it started aren't under it: {order}")
    said = f.words(at)
    w = p.watch()
    p.rest(3)
    p.until(lambda f: f.words(at) != said, "what they're at change", 4)
    w.stop()
    for n in NAMES:
        w.still(n, inside=at, kind="text")
    p.until(lambda f: not f.has("Reading part", at), "their end", 30)
    p.settle(0.3, 4)
    for n in NAMES:
        expect(row_of(p.now, at, n), f"{n} went when it ended")
    expect(not p.now.has("completed", at), "a word says what the tick does")


@check("D-5", "1-81", "1-82", "6-223", "6-224", ways=BOTH, s=90, web=True)
def subagent_read(p):
    "A subagent's transcript opens from its row while it works, goes on growing, and Back is its row again; another chat and back keeps it"
    at = agents(p, "AGENTS 3 25 2")
    p.until(lambda f: all(row_of(f, at, n) for n in NAMES), "all five", 5)
    p.until(lambda f: f.words(at).count("Reading part") == 5, "what each is at", 6)
    p.rest(0.4)
    was = row_of(p.now, at, "Check the tests").rect
    p.press("Check the tests", inside=at, kind="text")
    p.until(lambda f: not f.has("Oil the wheels", at), "it alone", 3)
    p.until(lambda f: f.has("Output", at) or f.has("tool calls", at), "what it has read", 5)
    p.show("general-purpose", 3, inside=at)
    reads = lambda f: len(re.findall(r"\bRead\b", f.words(at)))
    n, seen = reads(p.now), p.now.words(at)
    p.until(lambda f: reads(f) > n or f.words(at) != seen, "more of it", 6)
    p.press("All subagents", inside=at)
    p.until(lambda f: row_of(f, at, "Oil the wheels"), "the list again", 3)
    p.until(lambda f: abs(row_of(f, at, "Check the tests").rect.y - was.y) < 1 and abs(row_of(f, at, "Check the tests").rect.x - was.x) < 1, f"its row back at {was}", 2)
    p.press("Count the teeth", inside=at, kind="text")
    p.until(lambda f: not f.has("Oil the wheels", at), "the one it started, alone", 3)
    here = reference.titles(p.rig)[p.key_of_chat]
    p.go_to("Fix the slow clock")
    expect(not p.now.has("Count the teeth", at), "another chat shows this one's subagent")
    p.go_to(here)
    p.until(lambda f: f.has("Count the teeth", at) and not f.has("Oil the wheels", at), "it open again, as it was left", 5)
    p.show("nothing wrong there", 40, inside=at)
    p.press((at.cx, at.bottom - 60))
    p.key("esc")
    p.until(lambda f: row_of(f, at, "Oil the wheels"), "the list, by Escape", 3)


@check("D-5", "6-223", "1-33", ways=(DARK, LIGHT), s=60, web=True)
def view_from_the_card(p):
    "View on a subagent's card in the chat opens its transcript in the side panel, though that was shut"
    p.mine()
    p.say("AGENTS 2 1")
    p.show("All done", 25)
    p.done()
    p.settle(0.4, 4)
    view = p.now.find("=View", kind="text", inside=p.pane)
    if not view:
        folds = [l for l in p.now.lines if "tool calls" in l.text and l.seen.meets(p.pane)]
        expect(folds, "neither the card nor its fold is there")
        p.press(max(folds, key=lambda l: l.rect.y).rect)
        p.rest(0.4)
        view = p.need("=View", kind="text", inside=p.pane)
    p.press(view)
    p.until(lambda f: f.find("All subagents"), "its page", 4)
    p.until(lambda f: f.has("4 tool calls", Rect(p.box.rect.right + 14, 150, 2000, 2000)) or f.has("tool calls", Rect(p.box.rect.right + 14, 150, 2000, 2000)), "what it did", 5)


def aside(p, words):
    """The chat's Side questions, one of them asked; the panel."""
    at = panel(p, "Side questions")
    p.press(next(c for c in p.now.controls if c.role == "field" and c.seen.meets(at)).rect)
    p.type(words)
    p.key("cmd+enter")
    p.until(lambda f: f.has(words, at) and len(buttons(f, at, "Hide this side question")) >= 1, "the question's thread", 4)
    return at


def boxes(f, at):
    return sorted((c for c in f.controls if c.role == "field" and c.seen.meets(at)), key=lambda c: c.rect.y)


@check("D-5", "1-85", "2-45", "2-46", ways=BOTH, s=90, web=True)
def side_question(p):
    "A question asked at the top of the page is answered under it, the chat goes on without it, and more can be asked of it"
    p.mine()
    at = panel(p, "Subagents")
    none = p.need("No subagents yet", kind="text", inside=at).rect.cy
    p.press(p.need("Side questions", inside=Rect(at.x, 0, 2000, 130)))
    p.rest(0.4)
    box = boxes(p.now, at)[0].rect
    expect(box.h > 60 and abs(box.cy - none) < 6, f"the box ({box}) isn't as tall as the other pages' empty card (its words at {none:.0f})")
    p.press(box)
    p.type("Which way is north SLOW 40")
    p.key("cmd+enter")
    p.until(lambda f: len(boxes(f, at)) == 2 and f.has("the clock keeps", at) or f.has("The clock keeps", at), "its answer coming", 8)
    expect(not boxes(p.now, at)[0].value, "the box over the list still has the question")
    expect(len(buttons(p.now, at, "Stop")) == 1, "nothing stops it")
    expect(not p.now.has("Which way is north", p.pane), "it was said in the chat")
    p.until(lambda f: not buttons(f, at, "Stop"), "its end", 12)
    own = boxes(p.now, at)[1]
    p.press(own.rect)
    p.type("And by night")
    send = p.until(lambda f: next((c for c in buttons(f, at, "Ask (") if c.rect.y > own.rect.y - 4), None), "its own button", 2)
    expect(abs(own.rect.right - send.rect.right) < 14, f"its button ({send.rect}) isn't at the box's end ({own.rect})")
    p.key("cmd+enter")
    p.until(lambda f: f.has("And by night", at) and not boxes(f, at)[-1].value, "what was asked next in its thread", 5)


@check("D-5", "1-82", "2-48", "6-224", ways=BOTH, s=90, web=True)
def side_question_whole(p):
    "A side question fills the page and shrinks back; what was asked is taken back into its box; another chat and back keeps it"
    title = p.mine()
    at = aside(p, "Who winds it")
    p.until(lambda f: not buttons(f, at, "Stop"), "its end", 12)
    w = p.watch()
    p.press(buttons(p.now, at, "Open this side question")[0].rect)
    p.until(lambda f: buttons(f, at, "All side questions"), "its page", 3)
    p.rest(0.6)
    xs = [l.rect.x for f in w.stop().frames for l in f.lines if l.text == "Who winds it" and l.rect.bottom < at.y + 60]
    expect(xs and max(xs) - min(xs) < 30, f"its question slid in sideways: {sorted(set(round(x) for x in xs))}")
    p.settle(0.3, 5)
    own, chats = boxes(p.now, at)[-1].rect, p.box.rect
    expect(abs(own.bottom - chats.bottom) < 1.1, f"its box ends at {own.bottom:.1f}, the chat's at {chats.bottom:.1f}")
    p.press(boxes(p.now, at)[-1].rect)
    p.type("Is it Tuesday")
    p.key("cmd+enter")
    p.until(lambda f: f.has("Is it Tuesday", at) and not buttons(f, at, "Stop"), "the next answer", 12)
    p.rest(0.3)
    said = p.need("=Is it Tuesday", kind="text", inside=at).rect
    p.hover(said)
    p.press(p.any("Revert", inside=Rect(at.x, said.y - 40, at.w, said.h + 80)))
    p.until(lambda f: "Is it Tuesday" in str(boxes(f, at)[-1].value), "its words in the box", 3)
    p.key("esc")
    p.until(lambda f: not boxes(f, at)[-1].value and f.has("Is it Tuesday", at), "it back as it was", 3)
    p.type("half a tho")
    other = p.mine()
    expect(not buttons(p.now, at, "All side questions"), "it's shown beside another chat")
    p.go_to(title)
    p.until(lambda f: buttons(f, at, "All side questions") and boxes(f, at) and "half a tho" in str(boxes(f, at)[-1].value), "it, open and with what was typed", 4)
    p.press(buttons(p.now, at, "All side questions")[0].rect)
    p.until(lambda f: not buttons(f, at, "All side questions") and f.has("Who winds it", at), "the list", 3)


def find_in(p, at, words):
    """⌘F in the side panel, `words` typed: which is gone to, of how many."""
    p.key("cmd+f")
    bar = p.until(lambda f: (c := f.field) and c.name == "Find in chat" and c, "find's box with the keys", 4).rect
    expect(at.x <= bar.x and bar.right <= at.right, f"the find bar ({bar}) isn't in the panel ({at})")
    p.type(words)
    return p.until(lambda f: next(((int(m[1]), int(m[2])) for w in f.texts if (m := re.match(r"(\d+) of (\d+)$", w.text.strip()))), None), "a count", 8)


@check("D-5", "1-48", ways=BOTH, s=90, web=True)
def find_beside(p):
    "⌘F in a subagent's transcript and in a side question's thread looks there, and Escape shuts the bar alone"
    p.mine()
    at = agents(p, "AGENTS 2 1")
    p.show("All done", 25)
    p.done()
    p.press("Check the tests", inside=at, kind="text")
    p.until(lambda f: not f.has("Oil the wheels", at) and buttons(f, at, "All subagents"), "it alone", 4)
    p.show("nothing wrong there", 5, inside=at)
    p.press((at.cx, at.bottom - 60))
    n, of = find_in(p, at, "nothing wrong")
    expect(n >= 1 and of >= 1, f"{n} of {of}")
    p.rest(0.3)
    p.shot("find-agent.png")
    p.key("esc")
    p.until(lambda f: not f.find("Find in chat"), "the bar gone", 3)
    expect(buttons(p.now, at, "All subagents"), "Escape went back to the list as well")
    p.key("esc")
    p.until(lambda f: not buttons(f, at, "All subagents"), "the list, by the next Escape", 3)
    p.press(p.need("Side questions", inside=Rect(at.x, 0, 2000, 130)))
    p.rest(0.5)
    p.press(boxes(p.now, at)[0].rect)
    p.type("Who winds it, the clock")
    p.key("cmd+enter")
    p.until(lambda f: f.has("Who winds it, the clock", at) and buttons(f, at, "Hide this side question"), "the question's thread", 6)
    p.until(lambda f: not buttons(f, at, "Stop"), "its end", 12)
    p.press(boxes(p.now, at)[-1].rect)
    find_in(p, at, "winds")
    p.rest(0.3)
    p.shot("find-thread.png")
    p.key("esc")
    p.until(lambda f: not f.find("Find in chat"), "the bar gone", 3)
    p.type("and on")
    p.until(lambda f: "and on" in str(boxes(f, at)[-1].value), "the keys back in its box", 3)


@check("D-5", ways=BOTH, s=60, web=True)
def artifacts(p):
    "What the chat published is listed newest first, opened with a press and its link copied; none says so"
    p.mine()
    at = panel(p, "Artifacts")
    p.need("No artifacts yet", kind="text", inside=at)
    p.press(p.box)
    p.say("PUBLISH 2")
    p.until(lambda f: f.has("Lamp hours", at) and f.has("Harbour rota", at) and len(buttons(f, at, "Copy link")) == 3, "all three", 15)
    p.done()
    ys = [p.need(t, kind="text", inside=at).rect.y for t in ("Harbour rota", "Lamp hours")]
    expect(ys[0] < ys[1], "the newest isn't first")
    p.press(min(buttons(p.now, at, "Copy link"), key=lambda c: abs(c.rect.cy - ys[1])).rect)
    link = p.copied()
    expect(link.startswith("https://claude.ai/artifact/") and link.endswith("-0"), f"it copied {link!r}")
    p.press(p.need("Lamp hours", kind="text", inside=at))
    p.rest(0.4)
    expect(p.opened() == [link], f"a press opened {p.opened()}")


@check("P2221", web=True, own=True, s=60)
def site_published(p):
    "A ChatGPT Site is one row on Artifacts once it's up, with its title; the chat says it's published in that call's place, its address reads as its title, a page within it as it's written, and a link with words of its own keeps them"
    from checks.chat import on_codex
    on_codex(p)
    p.say("SITEUP")
    p.until(lambda f: "in the garden ↗" in " ".join(l.text for l in p.read(f, inside=p.pane)), "the reply", 20)
    p.done()
    said = " ".join(l.text for l in p.read(inside=p.pane))
    for words in ("Published Garden planner ↗", "up at Garden planner ↗.", "example-0001.chatgpt.site/beds.html", "2 tool calls"): expect(words in said, f"no {words!r} in {said[:500]!r}")
    at = panel(p, "Artifacts")
    p.until(lambda f: f.has("Garden planner", at), "its row", 5)
    p.shot(f"site-{p.name}.png")
    expect(len(buttons(p.now, at, "Copy link")) == 1, f"{len(buttons(p.now, at, 'Copy link'))} rows for one Site")
    p.press(buttons(p.now, at, "Copy link")[0].rect)
    expect(p.copied() == "https://garden-planner-12.example-0001.chatgpt.site", f"it copied {p.copied()!r}")


@check("D-5", "6-252", ways=(DARK,), near=True, s=60)
def tabs_host_away(p):
    "With its host away a Bot's Memory says what's shown is a copy, a task isn't run and says so, and a side question's words are kept"
    p.go_to("Juniper")
    at = panel(p, "Memory")
    tab = lambda name: (p.press(p.need(name, inside=Rect(at.x, 0, 2000, 100))), p.rest(0.5))
    p.until(lambda f: f.has("I look after the lamps", at), "its page", 5)
    p.rig.link("near", "cut")
    p.rest(2)
    tab("Tasks")                                # (never looked at till now: there's no copy)
    p.until(lambda f: f.has("Couldn't load the tasks.", at), "that the tasks couldn't be read", 10)
    p.rig.link("near", "ok")
    p.until(lambda f: f.has("Nightly check", at) and not f.has("Couldn't load", at), "the tasks, once it's back", 30)
    tab("Memory")
    p.rig.link("near", "cut")
    p.rest(2)
    tab("Tasks"), tab("Memory")                 # (it says so once it has been asked for again)
    p.until(lambda f: f.has("Can't connect to the host. Showing the last saved copy.", at), "the line that says it's a copy", 10)
    expect(p.now.has("I look after the lamps", at), "the copy isn't shown")
    tab("Tasks")
    p.until(lambda f: f.has("Nightly check", at), "the tasks as last read", 3)
    p.press(buttons(p.now, at, "Run")[0].rect)
    p.until(lambda f: f.has("Couldn't run the task", at), "why it isn't run", 5)
    tab("Side questions")
    p.press(boxes(p.now, at)[0].rect)
    p.type("Who has the keys")
    p.key("cmd+enter")
    p.until(lambda f: f.has("No connection"), "why it isn't asked", 4)
    expect("Who has the keys" in str(boxes(p.now, at)[0].value), "its words are gone")
    p.rig.link("near", "ok")
    def again(f):
        if not buttons(f, at, "Hide this side question"):
            p.key("cmd+enter"); p.rest(1)
        return f.has("Side answer", at)
    p.until(again, "its answer once the host is back", 20)


@check("D-5", ways=(DARK,), near=True, s=120, web=True)
def agents_host_away(p):
    "Subagents at work as their host goes away stay in sight, one's transcript opens still; once it's back those that ended meanwhile say so"
    at = agents(p, "AGENTS 3 14 2")
    p.until(lambda f: all(row_of(f, at, n) for n in NAMES), "all five", 5)
    p.until(lambda f: f.words(at).count("Reading part") == 5, "what each is at", 6)
    p.press("Check the tests", inside=at, kind="text")
    p.until(lambda f: not f.has("Oil the wheels", at) and f.has("general-purpose", at), "it alone", 4)
    p.rig.link("near", "cut")
    p.rest(3)
    p.shot("agent-away.png")
    expect(p.now.has("Check the tests", at) and p.now.has("general-purpose", at), "its page went with its host")
    p.press("All subagents", inside=at)
    p.until(lambda f: all(row_of(f, at, n) for n in NAMES), "all five with their host away", 3)
    p.settle(0.3, 3)
    p.shot("agents-away.png")
    time.sleep(14)                              # (they end meanwhile)
    expect(all(row_of(p.now, at, n) for n in NAMES), "one went with its host away")
    p.rig.link("near", "ok")
    p.until(lambda f: not f.has("Reading part", at), "that they've ended", 40)
    expect(all(row_of(p.now, at, n) for n in NAMES), "one went as its host came back")


@check("7-72", "6-225", ways=(DARK, LIGHT), s=120)
def rotate_lists_what_runs(p):
    "Rotating a Bot at work lists what would stop, each with its Stop; one stopped goes from the list; Rotate Anyway rotates"
    p.spare()
    me = p.rig.ids[p.key_of_chat]
    name = f"Winder {me[:6]}"
    p.rig.host().ask("bot", session=me, bot={"name": name})
    p.go_to(name)
    p.press(p.box)
    p.say("SHELLS")
    p.show("All five are running", 25)
    p.done()
    p.rest(4)
    p.right(p.row(name))
    p.press(p.see("=Rotate", 2, kind="text"))
    p.see("Still Running in the Background", 5)
    f = p.now
    box = next(c for c in f.controls if c.name == "Rotate Anyway").rect
    at = Rect(box.right - 420, 0, 440, box.y)
    expect(f.has("Rotating stops these", at), "it doesn't say what rotating does")
    stops = lambda f: buttons(f, at, "Stop this process")
    n = len(stops(f))
    expect(n >= 2 and f.has("Watch the log", at), f"{n} listed: {f.words(at)!r}")
    p.shot("rotate.png")
    row = p.need("Watch the log", kind="text", inside=at).rect
    p.press(min(stops(p.now), key=lambda c: abs(c.rect.cy - row.cy)).rect)
    p.until(lambda f: not f.has("Watch the log", at), "its row gone", 6)
    p.press("Rotate Anyway")
    p.until(lambda f: not f.find("Still Running in the Background"), "it shut", 3)
    p.rest(2)
    expect(not p.now.find("Still Running in the Background"), "it was refused again")


@check("2-21", ways=(DARK,), s=70, web=True)
def spared_by_a_stop(p):
    "A turn stopped, the subagent it left in the background goes on: still working on its page, its activity changing, its result in the chat when it's done"
    p.mine()
    at = panel(p, "Subagents")
    p.say("APART 14 SLOW 300")
    p.until(lambda f: row_of(f, at, "Sound the harbour"), "the subagent", 10)
    p.until(p.is_working, "the chat at work", 5)
    p.press(p.box)
    p.key("esc")
    p.done(6)
    fathom = lambda f: max([int(n) for n in re.findall(r"fathom(\d+)", f.words(at))] or [0])
    seen = []
    for _ in range(3):
        n = p.until(lambda f: fathom(f) > (seen[-1] if seen else 0) and fathom(f), "it still at work after the stop", 5)
        seen.append(n)
    expect(row_of(p.now, at, "Sound the harbour"), "its row went")
    expect(not [r for r in p.rig.said(p.key_of_chat) if "was stopped" in json.dumps(r)], "it was stopped with the turn")
    p.until(lambda f: "fathom" not in f.words(at), "its end", 25)
    p.until(lambda f: any("Sound the harbour" in l.text for l in p.read(f)), "the chat to say it's done", 6)


@check("7-73", ways=(DARK,), s=90, own=True)
def not_killed_when_quiet(p):
    "A command left in the background runs to its end with its chat closed and quiet, and the chat's told; a child that's put away says nothing to its parent"
    p.mine()
    chat = p.key_of_chat
    p.say("BACKGROUND 16")
    p.done(12)
    p.go_to("Fix the slow clock")
    p.quit()
    rows = lambda: json.dumps(p.rig.said(chat))
    end = time.time() + 40
    while "Watch the build" not in rows() or "completed (exit code 0)" not in rows():
        expect(time.time() < end, "the command never came to its end")
        expect("143" not in rows() and "was stopped" not in rows(), "it was killed")
        time.sleep(0.4)
    p.start()
    parent, words = "Ask about the frost", p.fresh("count the spare wicks")
    parent = bots_chat(p, parent)
    p.press(p.box)
    p.type("TOOL mesh start_session " + json.dumps({"prompt": words, "wait": False}))
    p.key("cmd+enter")
    host = p.rig.host()
    kid = lambda: next((c for c in host.chats().values() if c.get("spawned_by") == parent), None)
    p.until(lambda f: kid() and kid()["state"] in ("idle", "done", "waiting", "stopped"), "the child and its end", 20)
    p.done()
    p.rest(2)
    was = len(p.rig.said(parent))
    host.ask("archive", session=kid()["id"], archived=True)
    p.rest(4)
    more = p.rig.said(parent)[was:]
    expect(not [r for r in more if r.get("type") == "user"], f"the parent was told of it: {json.dumps(more)[:400]}")


@check("1-80", "2-47", ways=(DARK, LIGHT), s=80, own=True)
def marks_say_it(p):
    "Ended well or cut off, a command's row has its mark and no word; only one that failed says so"
    p.mine()
    at = panel(p, "Processes")
    p.press(p.box)
    p.say("SHELLS")
    p.until(lambda f: f.has("Watch the log", at), "the commands", 15)
    p.until(lambda f: len(buttons(f, at, "Stop this process")) == 3, "the two short ones' end", 14)
    p.rest(0.5)

    def under(name):
        """What's written on that row, under its name."""
        r = row_of(p.now, at, name).rect
        return tidy(" ".join(l.text for l in p.now.lines if l.seen.meets(at) and r.bottom - 2 < l.rect.cy < r.bottom + 14 and abs(l.rect.x - r.x) < 4))
    expect(not re.search(r"complete|finished|done", under("Run the tests"), re.I), f"the one that ended well says {under('Run the tests')!r}")
    p.until(lambda f: re.search(r"failed", f.words(Rect(at.x, row_of(f, at, "Build the site").rect.y - 6, at.w, 44)), re.I), "failed, by the one that did", 3)
    p.rig.bounce("workshop", 1)
    p.until(lambda f: not buttons(f, at, "Stop this process"), "the others cut off with their host", 25)
    p.settle(0.4, 5)
    p.shot("marks.png")
    said = p.now.words(at)
    expect(row_of(p.now, at, "Watch the log"), "its row went")
    expect(not re.search(r"interrupted", said, re.I), f"a word says what the mark does: {said!r}")


@check("1-84", ways=(DARK, LIGHT), s=60, web=True)
def corner_like_its_block(p):
    "Pointed at, a block's Copy has the block's own ground round it: no darker square"
    at = shells(p)
    open_ = next(c for c in buttons(p.now, at, "Show this process's output") if abs(c.rect.cy - row_of(p.now, at, "Watch the log").rect.cy) < 16)
    p.press(open_.rect)
    line = p.until(lambda f: next((l for l in f.lines if l.seen.meets(at) and re.match(r"\s*\d+\s", l.text)), None), "its output", 8)
    p.hover((line.rect.x + 30, line.rect.cy))
    copy = p.until(lambda f: f.find("edit-copy", inside=at, last=True), "its Copy", 3).rect
    p.hover((line.rect.x + 34, line.rect.cy))
    p.rest(0.4)
    p.shot("copy-corner.png")
    get = p.pixels()
    ground = get(copy.x - 12, copy.cy)
    for q in ((copy.x + 1.5, copy.y + 1.5), (copy.right - 2, copy.y + 1.5), (copy.x + 1.5, copy.bottom - 2), (copy.x - 3, copy.cy)):
        expect(sum(abs(a - b) for a, b in zip(get(*q), ground)) < 9, f"the ground at {q} by Copy is {get(*q)}, the block's {ground}")


@check("6-222", ways=(DARK,), s=420, own=True, web=True)
def finished_folds(p):
    "What ended over five minutes ago is under Finished: a press on the word opens it, one on the empty space beside shuts it, a hand over the whole line"
    p.mine()
    p.say("SHELLS")
    p.show("All five are running", 15)
    p.rest(8 * p.slow)
    at = panel(p, "Processes")
    p.until(lambda f: row_of(f, at, "Run the tests"), "what's finished, listed at first", 3)
    ended = time.time()
    # (the app's own five minutes, by its own clock)
    word = p.until(lambda f: next((l for l in f.lines if l.seen.meets(at) and l.text.startswith("Finished")), None), "Finished", 330 / rigs.longer()).rect
    expect(time.time() - ended > 270, f"it folded after {time.time() - ended:.0f} s")
    expect(not row_of(p.now, at, "Run the tests"), "it's open already")
    for x in (word.x + 10, at.cx, at.right - 40):
        p.hover((x, word.cy))
        p.cursor("hand", 1)
    p.press((word.x + 10, word.cy))
    p.until(lambda f: row_of(f, at, "Run the tests"), "what's finished", 3)
    p.press((at.cx + 30, word.cy))
    p.until(lambda f: not row_of(f, at, "Run the tests"), "it shut", 3)


@check("6-219", ways=(DARK, LIGHT), s=120, own=True, web=True)
def cards_one_inset(p):
    "The panel's pages have their cards 10 in from its left, to one right edge, 10 from the top; scrolled to the end 10 are left under the last"
    p.go_to("Juniper")
    p.press(p.box)
    p.say("AGENTS 3 0 2 SHELLS PUBLISH 3")
    p.done(40)
    at = panel(p, "Processes")
    body = Rect(at.x, 0, at.w, p.now.size[1])
    found = {}
    for name in ("Subagents", "Processes", "Side questions", "Artifacts", "Tasks"):
        p.press(p.need(name, inside=Rect(at.x, 0, 2000, 130)))
        p.rest(0.7)
        p.settle(0.4, 5)
        p.move((p.edge + 200, 300))
        p.rest(0.2)
        get = p.pixels()
        p.shot(f"inset-{name}.png")
        found[name] = card_edges(p, get, at)
    lefts, rights = {k: v[0] for k, v in found.items()}, {k: v[1] for k, v in found.items()}
    expect(max(lefts.values()) - min(lefts.values()) <= 0.5 and max(rights.values()) - min(rights.values()) <= 0.5, f"the cards' edges: {found}")
    expect(all(abs(x - 10) <= 1 for x in lefts.values()), f"they begin {lefts} in, not 10")


def card_edges(p, get, at):
    """How far in from the panel's left and right the first card is: where the ground changes, half-way down what's a card's height."""
    left, right = p.box.rect.right + 20, p.now.size[0]
    y = at.y + 40
    ground = get(right - 1.5, y)
    differs = lambda x: sum(abs(a - b) for a, b in zip(get(x, y), ground)) > 5
    xs = [left + i * 0.5 for i in range(int((right - left) * 2))]
    on = [x for x in xs if differs(x)]
    expect(on, "there's no card")
    return round(on[0] - left, 1), round(right - on[-1], 1)


# ---- chats that start chats, and what they're given

def bots_chat(p, title="Water the seedlings"):
    """Opens a Bot's chat, which has the tools; its id."""
    p.go_to(title)
    return next(i for i, c in p.rig.host().chats().items() if c.get("title") == title)


def child_of(p, parent, words):
    """The chat a chat started with these words, as its host has it."""
    return next((c for c in p.rig.host().chats().values() if c.get("spawned_by") == parent and words in json.dumps(c, ensure_ascii=False)), None)


def has_child(p, parent, line, words):
    """Says a line that starts a chat, and waits till it's there."""
    p.press(p.box)
    p.type(line)
    p.key("cmd+enter")
    p.until(lambda f: child_of(p, parent, words), "the child", 20)


@check("7-13", ways=(DARK,), own=True, s=90)
def as_its_parent_may(p):
    "A chat another started has its parent's mode and its always-allowed tools, and asks for nothing the parent may do; told a stricter mode it has that"
    parent = bots_chat(p)
    p.say("ASK")
    p.press(p.any("Always allow Bash", s=8))
    p.done()
    host = p.rig.host()
    mine = lambda: host.chats()[parent]
    p.until(lambda f: mine()["always_allow"], "the tool allowed for good", 5)
    was, words = mine(), p.fresh("trim the wicks")
    has_child(p, parent, "TOOL mesh start_session " + json.dumps({"prompt": f"{words} please ask", "wait": False}), words)
    kid = lambda: child_of(p, parent, words)
    expect(kid()["mode"] == was["mode"] and set(was["always_allow"]) <= set(kid()["always_allow"]), f"its parent has {was['mode']}, {was['always_allow']}; it has {kid()['mode']}, {kid()['always_allow']}")
    p.until(lambda f: kid()["state"] in ("idle", "done", "stopped") or kid()["asks"], "its turn's end", 25)
    expect(not kid()["asks"], f"it asks: {json.dumps(kid()['asks'])[:300]}")
    p.done()
    words = p.fresh("plan the wicks")
    has_child(p, parent, "TOOL mesh start_session " + json.dumps({"prompt": words, "wait": False, "mode": "plan"}), words)
    expect(kid()["mode"] == "plan", f"asked for plan it has {kid()['mode']}")


@check("7-74", ways=(DARK,), own=True, s=90)
def told_its_child_ran_out(p):
    "A chat's told once, by name, when one it started stops because its subscription ran out"
    parent = bots_chat(p)
    words = p.fresh("count the wicks")
    has_child(p, parent, "TOOL mesh start_session " + json.dumps({"prompt": f"{words}, please limit", "wait": False}), words)
    kid = child_of(p, parent, words)
    came = lambda: [r for r in p.rig.said(parent) if r.get("type") == "user" and kid["id"] in json.dumps(r) and "stopped: " in json.dumps(r) and "subscription" in json.dumps(r) and "tool_result" not in json.dumps(r)]
    p.until(lambda f: came(), "word of it to its parent", 30)
    p.rest(5)
    expect(len(came()) == 1, f"it was told {len(came())} times: {[str(r.get('message'))[:500] for r in came()]}")
    expect(words.split()[-1] in json.dumps(came()), f"the child isn't named: {json.dumps(came())[:500]}")


@check("7-75", ways=(DARK,), own=True, s=90)
def several_told_at_once(p):
    "One call tells three chats the same; each shows it as from that chat, and one that isn't there holds up none"
    others = []
    for _ in range(3):
        others.append((p.mine(), p.key_of_chat))
    bots_chat(p)
    words = p.fresh("the oil is in")
    p.press(p.box)
    p.type("TOOL mesh message_chat " + json.dumps({"sessions": [p.rig.ids.get(k, k) for _, k in others] + ["no-such-chat"], "text": words, "wait": False}))
    p.key("cmd+enter")
    for _, k in others:
        p.until(lambda f: p.host_has(words, chat=k) == 1, "it in each of them", 12)
    p.done()
    for title, _ in others:
        p.go_to(title)
        p.show(words, 5)
        expect("Water the seedlings" in p.now.words(p.pane), f"{title!r} doesn't say who it's from: {p.now.words(p.pane)[-300:]}")


@check("7-93", ways=(DARK,), s=60)
def tools_in_its_shell(p):
    "A chat's own shell has its tools as commands, piped as any other; the command's card names the tool it called"
    p.go_to("Ask about the frost")
    p.press(p.box)
    p.type("SHELL mcp__mesh__hosts '{}' | grep -c '\"name\"'")
    p.key("cmd+enter")
    p.show("(exit 0)", 15)
    p.done()
    p.settle(0.4, 4)
    p.shot("shell-tools.png")
    said = p.now.words(p.pane)
    expect(re.search(r"\b[1-9]\d* ?\(exit 0\)", said), f"it didn't count them: {said[-300:]}")
    p.press(p.now.find("Command", inside=p.pane, last=True))
    p.settle(0.4, 4)
    p.shot("shell-tools-open.png")
    expect(any(re.search(r"\b[Hh]osts\b", l.text) and "mcp__" not in l.text for l in p.read()), f"its card doesn't name the tool: {[l.text for l in p.read()][-8:]}")


@check("D-5", ways=(DARK,), s=120)
def a_hundred_subagents(p):
    "A hundred subagents are listed with their count, and the list rolls without a gap to its last"
    at = agents(p, "AGENTS 100 25")
    p.show("100 subagents running", 60)
    listed = lambda f: [l for l in f.lines if l.seen.meets(at) and re.match(r"Read the clock|Check the tests|Look for other|Read the manual", l.text)]
    p.until(lambda f: len(listed(f)) > 5, "them listed", 10)
    ends = lambda f: max((l.rect.bottom for l in listed(f)), default=0)
    for _ in range(12):
        p.scroll((at.x + 100, at.y + 300), 900)
        p.rest(0.15)
        f = p.now
        rows = sorted(l.rect.y for l in listed(f))
        gaps = [b - a for a, b in zip(rows, rows[1:])]
        expect(rows and (not gaps or max(gaps) < 3 * sorted(gaps)[len(gaps) // 2]), f"a gap in the list: {rows}")
    p.shot("subagents-100.png")


@check(ways=(DARK, LIGHT), web=True)
def side_question_stop(p):
    "While a side answer comes in, Stop has a solid danger fill and stops just that answer"
    p.mine()
    at = aside(p, "Which way is north SLOW 100")
    p.until(lambda f: f.has("the clock keeps", at) or f.has("The clock keeps", at), "an answer", 8)
    # In the whole panel the button stays still as more lines arrive.
    p.press(buttons(p.now, at, "Open this side question")[0].rect)
    p.until(lambda f: buttons(f, at, "All side questions"), "the whole thread", 3)
    p.rest(0.6)
    stop = buttons(p.now, at, "Stop")[0].rect
    p.shot(f"stop-{p.name}.png")
    get = p.pixels()
    r, g, b = get(stop.x + 4, stop.cy)
    expect(r - max(g, b) > 85, f"Stop's fill is {(r, g, b)}")
    p.press(stop)
    p.until(lambda f: not buttons(f, at, "Stop") and len(boxes(f, at)) == 1, "ready for another question", 6)


@check(ways=(DARK, LIGHT), web=True)
def side_question_fold(p):
    "Folding and reopening the first answer slides the question below it"
    p.mine()
    at = aside(p, "Older question")
    p.until(lambda f: not buttons(f, at, "Stop"), "first answer", 12)
    p.press(boxes(p.now, at)[0].rect)
    p.type("Newer question")
    p.key("cmd+enter")
    p.until(lambda f: len(boxes(f, at)) == 3 and not buttons(f, at, "Stop"), "second answer", 12)
    p.settle(0.4)
    for action in ("Hide", "Show"):
        watch = p.watch()
        p.press(buttons(p.now, at, action + " this side question")[0].rect)
        p.rest(0.6)
        positions = [round(line.rect.y) for frame in watch.stop().frames for line in frame.lines if line.text == "Older question" and line.rect.x >= at.x]
        p.shot(f"{action}-{p.name}.png")
        expect(len(set(positions)) >= 3, f"{action} jumped through {sorted(set(positions))}")
    p.press(boxes(p.now, at)[1].rect)
    p.type("Follow up")
    p.until(lambda f: boxes(f, at)[1].value == "Follow up", "typing in the reopened thread", 3)
