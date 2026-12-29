"""The owner's rules about what a chat shows, one by one, in chats written for each check as Claude Code writes them (`wrote`)."""
import colorsys
import os
import time
import heavy
from . import *
from .reading import line_of, through
from .chat import on_codex


def wrote(p, fill, **kept):
    """An idle chat that holds only what `fill` writes in it (a heavy.Chat), opened; its title."""
    title = p.spare()
    sid = p.rig.ids[p.key_of_chat]
    at = next((p.rig.root / "claude/projects").glob(f"*/{sid}.jsonl"))
    old = [json.loads(x) for x in at.read_text().splitlines() if x]
    c = heavy.Chat(next(r["cwd"] for r in old if r.get("cwd")), sid, 0)
    c.n = 7000                                  # (ids of its own: what was there may be kept)
    fill(c)
    for i, d in enumerate(c.rows):
        d["timestamp"] = time.strftime("%Y-%m-%dT%H:%M:%S", time.gmtime(time.time() - 60 * (len(c.rows) - i))) + ".000Z"
    at.write_text("".join(json.dumps(d, ensure_ascii=False) + "\n" for d in c.rows))
    p.go_to(title)
    return title


def bright(ink):
    """How far a colour of the text is from its ground: 0 to 255, whatever the theme (its alpha with it)."""
    r, g, b, a = (int(ink[i:i + 2], 16) for i in (0, 2, 4, 6))
    return (r + g + b) / 3 * a / 255 if (r + g + b) / 3 > 127 else (255 - (r + g + b) / 3) * a / 255


def reddish(ink):
    r, g, b = (int(ink[i:i + 2], 16) for i in (0, 2, 4))
    return r - max(g, b) > 40


def beside(p, line, f=None):
    """The buttons on a call's own line, by name."""
    f = f or p.now
    return {tidy(c.value or c.name): c for c in f.controls if c.role == "button" and abs(c.rect.cy - line.rect.cy) < 9 and p.pane.holds(c.rect.cx, c.rect.cy)}


def said(p, f=None):
    return " ".join(l.text for l in p.read(f, inside=p.pane))


OVERLOADED = "API Error: 529 {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}"


@check("6-51", "1-38", web=True, s=60)
def stop_said_once(p):
    "Stopped while it only writes, one quiet line says so; while a command runs, only its card does; an error before the stop is there once"
    p.mine()
    was = said(p).count("Interrupted")
    p.say("SLOW 300")
    p.until(p.is_working, "working", 8)
    p.rest(1)
    p.press("=Stop", inside=Rect(p.edge, 0, 2000, 2000))
    p.done(6)
    p.rest(0.6)
    lines = [l for l in p.read(inside=p.pane) if "Interrupted" in l.text]
    expect(len(lines) == was + 1, f"it's said {len(lines) - was} times")
    dim, text = lines[-1].words[0].ink, next(l for l in p.read(inside=p.pane) if "SLOW 300" in l.text).words[0].ink
    expect(bright(dim) < bright(text) * 0.8 and not reddish(dim), f"it isn't quiet: {dim}, the text is {text}")
    p.say("WORK 60")
    p.until(lambda f: any("Make part" in l.text for l in p.read(f, inside=p.pane)), "a command", 12)
    p.rest(0.4)
    p.press("=Stop", inside=Rect(p.edge, 0, 2000, 2000))
    p.done(6)
    p.rest(0.6)
    p.shot(f"stop-said-{p.name}.png")
    after = [l for l in p.read(inside=p.pane) if l.rect.y > p.bubble("WORK 60").rect.bottom]
    alone = [l.text for l in after if tidy(l.text) == "Interrupted"]
    card = [l for l in after if "Make part" in l.text][-1]
    expect(not any(abs(l.rect.y - card.rect.y) > 30 for l in after if "nterrupted" in l.text), f"it's said away from the card: {[l.text for l in after]}")
    expect(len([l for l in after if "nterrupted" in l.text]) <= 1, f"it's said more than once: {alone}")
    expect("[Request" not in said(p), "Claude's own words for it are there")
    wrote(p, lambda c: (c.user("Go on"), c.says("Half an ans"), c.blocks({"type": "text", "text": OVERLOADED}, isApiErrorMessage=True), c.user([{"type": "text", "text": "[Request interrupted by user]"}])))
    text = said(p)
    expect(text.count("API Error") == 1 and text.count("Overloaded") == 1 and "[Request" not in text, f"the error and the stop: {text[-300:]!r}")


# With wrapping on, "fn" is the entire first line and the corner never overlaps it.
@check("6-64", web=True, settings={"code_wrap": False})
def code_corner(p):
    "A block's first line reads whole to its end; pointed at, its language and Copy come in the corner on the block's own colour, and Copy gives the block, all of it and nothing else"
    first = "fn " + "_".join(f"wick{i}" for i in range(40)) + "() {}"
    code = first + "\nlet oil = 1;"
    wrote(p, lambda c: c.user("Show me").says(f"Before it.\n\n```rust\n{code}\n```\n\nAfter it."))
    line = line_of(p, "fn wick0")
    p.move((p.pane.cx, p.pane.bottom - 10))
    p.rest(0.4)
    block = Rect(p.pane.x, line.rect.y - 3, p.pane.w, line.rect.h)
    there = lambda f: [l.text for l in p.read(f, inside=block) if "wick" not in l.text and "oil" not in l.text and l.rect.meets(block)]
    expect(not there(p.now), f"over its first line: {there(p.now)}")
    p.move((p.pane.cx, line.rect.cy + 16))
    # The code column is centred in a wide pane. Mirror its left inset.
    right = 2 * p.pane.cx - line.rect.x
    corner = Rect(right - 30, line.rect.y - 12, 42, 36)
    copy = p.until(lambda f: next((t for t in f.texts if t.icon and t.rect.meets(corner) and t.ink[6:] != "00"), None), "Copy in its corner", 3)
    p.rest(0.4)
    p.shot(f"code-corner-{p.name}.png")
    expect(abs(copy.rect.right - right) < 12, f"Copy is at {copy.rect}")
    expect(any("rust" in t.lower() for t in there(p.now)), f"its language isn't said: {there(p.now)}")
    get = p.pixels()
    own, there_ = get(p.pane.cx, line.rect.bottom + 3), get(copy.rect.x - 3, copy.rect.y - 2)
    expect(max(abs(a - b) for a, b in zip(own, there_)) < 12, f"the corner stands on {there_}, the block is {own}")
    p.press((copy.rect.cx, copy.rect.cy))
    p.rest(0.4)
    expect(p.copied().rstrip("\n") == code, f"it copied {p.copied()[-60:]!r}")


@check("6-79", web=True, s=60)
def quiet_events(p):
    "A compaction is one centred grey line with how far it went down and its summary folded; a CI event a closed fold titled by what happened; what's sent mid-turn is there once"
    event = "<ci-monitor-event>Watching garden-dev/lamp PR #12\n\n2 CI checks failed on garden-dev/lamp PR #12 at head commit 1a2b3c4. lint, build\n</ci-monitor-event>"
    summary = "This session is being continued from a previous conversation that ran out of context.\n\n1. The wick was short.\n2. The oil's in."
    def fill(c):
        c.user("Light it").says("Lit.")
        c.row("system", subtype="compact_boundary", content="Conversation compacted", compactMetadata={"trigger": "auto", "preTokens": 167000, "postTokens": 18000, "durationMs": 41000})
        c.user(summary, isCompactSummary=True, isVisibleInTranscriptOnly=True)
        c.user("And the CI?").says("Watching.").user(event).says("I'll fix the lint.")
        c.user("Go on").says("First half.")
        c.row("attachment", attachment={"type": "queued_command", "prompt": "One sent meanwhile", "commandMode": "prompt", "source_uuid": "q7"}).says("Second half.")
    wrote(p, fill)
    p.show("Second half.", 5, inside=p.pane)
    p.shot(f"quiet-events-{p.name}.png")
    line = line_of(p, "Conversation compacted")
    expect("167" in line.text and "18" in line.text, f"it doesn't say how far: {line.text!r}")
    expect(abs(line.rect.cx - p.pane.cx) < 14, f"it isn't centred: {line.rect.cx:.0f} of {p.pane.cx:.0f}")
    text = next(l for l in p.read() if tidy(l.text) == "Second half.").words[0].ink
    expect(bright(line.words[-1].ink) < bright(text) * 0.85, f"it isn't grey: {line.words[-1].ink}, the text {text}")
    whole = said(p)
    expect("The wick was short" not in whole and "This session is being" not in whole, "its summary isn't folded")
    fold = line_of(p, "CI")
    ci = next(l for l in p.read() if "failed" in l.text and "PR" in l.text or "CI checks" in l.text)
    expect("1a2b3c4" not in whole and "<ci" not in whole, f"the event is open: {ci.text!r}")
    expect(whole.count("One sent meanwhile") == 1, "what was sent meanwhile isn't there once")
    y = {w: next(l for l in p.read() if w in l.text).rect.y for w in ("First half.", "One sent meanwhile", "Second half.")}
    expect(y["First half."] < y["One sent meanwhile"] < y["Second half."], f"not where it was taken up: {y}")
    p.press((ci.rect.x + 20, ci.rect.cy))
    p.show("1a2b3c4", 3, inside=p.pane)
    p.press(line_of(p, "Summary of the earlier"))
    p.show("The wick was short", 3, inside=p.pane)


@check("6-80", web=True, own=True, s=60)
def background_told(p):
    "Of commands left running each card keeps its spinner till its own ends: well, with what it wrote; badly, red with Error; with its agent, interrupted. No raw notice"
    p.mine()
    chat = p.rig.ids[p.key_of_chat]
    p.say("SHELLS")
    p.show("All five are running", 15)
    p.until(lambda f: any("tool calls" in l.text for l in p.read(f)) or p.now.has("Run the tests", p.pane), "its calls", 5)
    if not p.now.has("Run the tests", p.pane):
        p.press(next(l for l in reversed(p.read()) if "tool calls" in l.text))
        p.rest(0.4)
    at = lambda what: next((l for l in p.read(inside=p.pane) if what in l.text), None)
    p.until(lambda f: all(at(w) for w in ("Run the tests", "Build the site", "Watch the log")), "the three", 5)
    p.until(lambda f: "Error" in beside(p, at("Build the site"), f), "Error beside the one that failed", 15)
    p.shot(f"background-told-{p.name}.png")
    expect("Output" in beside(p, at("Run the tests")), f"the one that ended has {list(beside(p, at('Run the tests')))}")
    expect("Error" not in beside(p, at("Watch the log")), "the one still going has an Error")
    red = lambda what: [w.ink for w in at(what).words if reddish(w.ink)]
    expect(red("Build the site") or any(reddish(t.ink) and abs(t.rect.cy - at("Build the site").rect.cy) < 9 for t in p.now.texts), "the one that failed isn't red")
    p.rig.host("workshop").ask("stop", session=chat)
    p.until(lambda f: any("nterrupted" in l.text and abs(l.rect.cy - at("Watch the log").rect.cy) < 14 for l in p.read(f)), "that the third was interrupted, on its own line", 10)
    p.shot(f"background-told-end-{p.name}.png")
    for raw in ("<task", "Background command \"", "task-notification", ".output"):
        expect(raw not in said(p), f"{raw!r} is in the chat")


@check("6-80", s=60)
def waited_for(p):
    "A command that took a while has what it printed under Output, not its own description again"
    p.mine()
    p.press(p.box)
    p.type("SHELL [told Count the crates] echo $((6*7)) of them")
    p.key("cmd+enter")
    p.see("exit 0", 15, inside=p.pane)
    p.done(15)
    p.settle(0.4, 4)
    p.press(p.now.find("=Output", kind="control", inside=p.pane, last=True))
    p.rest(0.5)
    p.scroll(p.pane, 3000)
    p.rest(0.5)
    p.shot(f"waited-for-{p.name}.png")
    head = p.now.find("=Output", kind="control", inside=p.pane, last=True)
    under = [l.text.strip() for l in p.read(inside=p.pane) if l.rect.y > head.rect.bottom]
    expect(under and under[0] == "42 of them", f"under Output is {under[:3]}")


@check("6-81", "1-27", web=True, s=60)
def error_line(p):
    "An API error is one red line, its 'API Error' bold and its start where a tool card's text starts; tries again are counted in one line"
    p.mine()
    p.say("RETRY")
    tries = lambda f: [l for l in p.read(f, inside=p.pane) if re.search(r"\b[12]\b.*\b10\b", l.text) and "RETRY" not in l.text]
    w = p.watch()
    p.show("Through now.", 12)
    w.stop()
    seen = [[l.text for l in tries(f)] for f in w.frames]
    expect(all(len(s) <= 1 for s in seen), f"more than one line of tries: {max(seen, key=len)}")
    expect(any("1" in s[0].split("10")[0] for s in seen if s) and any("2" in s[0].split("10")[0] for s in seen if s), f"both tries weren't said: {[s for s in seen if s][:3]}")
    p.done()
    p.say("TOOLS 1 FAIL")
    p.show("Overloaded", 12, inside=p.pane)
    p.done()
    p.rest(0.4)
    p.shot(f"error-line-{p.name}.png")
    line = [l for l in p.read(inside=p.pane) if "API Error" in l.text][-1]
    expect(sum("Overloaded" in l.text for l in p.read(inside=p.pane)) == 1, "the error's there more than once")
    bold, rest = next(x for x in line.words if "API Error" in x.text or x.text.strip() == "API"), line.words[-1]
    expect(bold.face != rest.face, f"'API Error' isn't bold: {bold.face}, {rest.face}")
    expect(all(reddish(x.ink) for x in line.words), f"not red: {[x.ink for x in line.words]}")
    card = [l for l in p.read(inside=p.pane) if "clock.py" in l.text][-1]
    tool = min((l for l in p.read(inside=p.pane) if abs(l.rect.cy - card.rect.cy) < 5), key=lambda l: l.rect.x)
    expect(abs(tool.rect.x - line.rect.x) < 1.1, f"its text starts at {line.rect.x:.1f}, a card's at {tool.rect.x:.1f}")


@check("6-82", "7-39", web=True)
def thinking_inline(p):
    "Thinking is dimmed text in its place on a Claude and on another's model, under no count"
    for model in ("claude-opus-5-6", "gemini-3-pro"):
        def fill(c):
            c.user("Why does it go out?")
            for n in ("First the wick is looked at.", "Then the oil, which is low."):
                c.thinks(n)
                c.rows[-1]["message"]["model"] = model
            c.call("Read", {"file_path": f"{c.cwd}/lamp.py"}, "     1\toil = 1")
            c.thinks("So it's the oil.").says("There's no oil.")
        wrote(p, fill)
        p.show("There's no oil.", 5, inside=p.pane)
        p.shot(f"thinking-{model[:6]}-{p.name}.png")
        at = {w: next((l for l in p.read(inside=p.pane) if w in l.text), None) for w in ("First the wick", "Then the oil", "So it's the oil", "There's no oil.")}
        expect(all(at.values()), f"{model}: not in sight: {[w for w, l in at.items() if not l]}")
        ys = [l.rect.y for l in at.values()]
        expect(ys == sorted(ys), f"out of their places: {ys}")
        answer = bright(at["There's no oil."].words[0].ink)
        for w in ("First the wick", "So it's the oil"):
            expect(bright(at[w].words[0].ink) < answer * 0.85, f"{w!r} isn't dimmed")
        expect(not re.search(r"\bThoughts?\b", said(p)), "it's under a count")


@check("6-83", "5-34", "5-33", "4-7", web=True)
def from_others(p):
    "A long message of a Bot's has a line with its picture and name over its words, folds with Show more as tall as one sent to a chat, and the name opens its chat; another chat's has no picture, the Inbox's no icon"
    host = p.rig.host()
    bot, other = p.rig.ids["juniper"], p.rig.ids["bulbs"]
    me = next(iter(host.chats().values())).get("host") or ""
    tag = lambda kind, name, sid: f"<baude-sender kind=\"{kind}\" name=\"{name}\" host=\"{me}\" host_name=\"Workshop\" session=\"{sid}\">A message from {name}, not from your user</baude-sender>\n\n"
    long = "\n\n".join(f"Row {i} of the oil that came by the wall." for i in range(1, 60))
    def fill(c):
        c.user("Tell them.")
        c.call("mcp__mesh__message_chat", {"session": other, "text": "Mine: " + long, "wait": False}, json.dumps({"session": other, "host_name": "Workshop", "sent": True}))
        c.says("Told.")
        c.user(tag("bot", "Juniper", bot) + long).says("Thanks.")
        c.user(tag("chat", "Order bulbs for spring", other) + "The bulbs are in.").says("Good.")
        c.user("<baude-inbox ask=\"a2\" title=\"Which oil?\">\n<wrote>The cheap one.</wrote>\n<ask>Which oil shall I buy?</ask>\n</baude-inbox>").says("The cheap one, then.")
    wrote(p, fill)
    pics = lambda f, l: [Rect(*x[:4]) for x in f.raw["pic"] if abs(x[1] + x[3] / 2 - l.rect.cy) < 14 and p.pane.holds(x[0] + x[2] / 2, x[1] + x[3] / 2)]
    icons_at = lambda f, l: [t.icon for t in f.texts if t.icon and abs(t.rect.cy - l.rect.cy) < 8 and t.rect.right <= l.rect.x + 2 and t.rect.x > l.rect.x - 40]
    p.show("The cheap one, then.", 5, inside=p.pane)
    p.shot(f"from-others-{p.name}.png")
    inbox = line_of(p, "Which oil?")
    expect(not pics(p.now, inbox) and not icons_at(p.now, inbox), f"the Inbox's has a picture or an icon: {icons_at(p.now, inbox)}")
    chat = line_of(p, "Order bulbs for spring")
    expect(not pics(p.now, chat), "a chat that's no Bot has a picture")
    expect(chat.rect.y < line_of(p, "The bulbs are in.").rect.y, "who it's from isn't over its words")
    def tall(first):
        """From a message's first words to its Show more."""
        y = line_of(p, first).rect.y
        p.scroll(p.pane, y - p.pane.y - 60)
        p.rest(0.4)
        y = next(l for l in p.read(inside=p.pane) if first in l.text).rect.y
        more = min((c for c in p.now.controls if "Show more" in (c.name or c.value) and c.rect.y > y), key=lambda c: c.rect.y, default=None)
        expect(more, f"no Show more under {first!r}")
        return more.rect.y - y
    head = line_of(p, "Juniper")
    expect(pics(p.now, head), "the Bot's has no picture")
    p.shot(f"from-a-bot-{p.name}.png")
    theirs = tall("Row 1 of")
    mine = tall("Mine: Row 1")
    expect(abs(theirs - mine) < 1.5, f"one from a Bot folds {theirs:.0f} tall, one sent to a chat {mine:.0f}")
    expect("<baude" not in said(p), "its tag is seen")
    link = next(w for w in line_of(p, "Juniper").words if "Juniper" in w.text)
    p.press((link.rect.cx, link.rect.cy))
    p.until(lambda f: any(l.text.strip().startswith("Jun") for l in f.lines if l.rect.bottom <= 46 and l.rect.x > 120), "Juniper's own chat", 5)


@check("6-87", s=60)
def scrollbar(p):
    "The chat's scrollbar is a thin thumb by itself while it's scrolled, over nothing opaque in any frame, and gone soon after"
    p.go_to("Four of them looking")
    p.go_to("Forty columns, three hundred rows")
    p.settle(0.5, 5)
    pane = p.pane
    edge = lambda f: [r for r in f.raw["fill"] if r[0] >= pane.right - 26 and r[0] + r[2] <= pane.right + 26 and r[2] <= 24 and r[3] > 14 and r[1] < pane.bottom and r[1] + r[3] > pane.y and r[8][6:] != "00" and Rect(*r[4:8]).h > 20]
    p.move((pane.cx, pane.cy))
    p.rest(2.6)
    expect(not edge(p.now), f"something's there before it's scrolled: {edge(p.now)}")
    w = p.watch()
    for _ in range(5):
        p.scroll(pane, -300)
        p.rest(0.12)
    p.rest(0.3)
    p.shot(f"scrollbar-{p.name}.png")
    fs = [f for f in w.stop().frames if not f.same]
    shown = [edge(f) for f in fs]
    expect(any(shown), "no thumb while it's scrolled")
    first = next(i for i, s in enumerate(shown) if s)
    expect(all(shown[first:]), f"it flickers: gone in a frame while it's scrolled: {''.join('|' if s else '.' for s in shown)}")
    for s in shown:
        for r in s:
            expect(r[2] <= 10 and r[3] < pane.h * 0.95, f"a band behind it: {r[:4]}")
    p.until(lambda f: not edge(f), "it gone", 3.2)


@check("6-92", web=True)
def failed_helper(p):
    "A subagent that failed has Prompt, View and Error on its card, and View opens its transcript in the side panel"
    p.mine()
    p.say("AGENTFAILS")
    p.show("It couldn't.", 15, inside=p.pane)
    p.done()
    p.settle(0.4, 4)
    line = line_of(p, "Count the oil")
    p.shot(f"failed-helper-{p.name}.png")
    there = beside(p, line)
    view = next((there[k] for k in there if k == "View" or "subagent" in k), None)
    expect({"Prompt", "Error"} <= set(there) and view, f"its buttons are {list(there)}")
    p.press(there["Error"])
    p.show("failed: no oil", 4, inside=p.pane)
    p.press(there["Error"])
    p.rest(0.4)
    p.press(view)
    side = lambda: Rect(p.box.rect.right + 14, 50, 2000, 2000)
    p.until(lambda f: f.find("All subagents") and f.has("Count the oil", side()), "its page beside the chat", 5)
    p.until(lambda f: f.has("barrel1.txt", side()) or f.has("tool calls", side()), "what it did", 5)


@check("1-32", web=True)
def skill_card(p):
    "A skill that was only launched has Input, with its name and arguments, and no Output"
    wrote(p, lambda c: (c.user("Notes, please"), c.call("Skill", {"skill": "release-notes", "args": "since 2.4, short"}, "Launching skill: release-notes"), c.says("They're ready.")))
    p.show("They're ready.", 5, inside=p.pane)
    line = next(l for l in p.read(inside=p.pane) if "Skill" in l.text)
    there = beside(p, line)
    p.shot(f"skill-card-{p.name}.png")
    expect("Input" in there and "Output" not in there, f"its buttons are {list(there)}")
    p.press(there["Input"])
    p.rest(0.4)
    under = " ".join(l.text for l in p.read(inside=p.pane) if l.rect.y > line.rect.y - 4)
    expect("release-notes" in under and "since 2.4, short" in under, f"it says {under!r}")
    expect("Launching skill" not in said(p), "that it was launched is said")


@check("1-49", ways=(Way(False, (1600, 900)), Way(True, (1600, 900))))
def full_width(p):
    "With no settings yet a long reply runs the whole width of the chat, and Full-width text is ticked in the menu"
    wrote(p, lambda c: c.user("Go on").says("The lamp stays lit while the wind is low and the oil is in. " * 30))
    lines = [l for l in p.read(inside=p.pane) if "lamp" in l.text or "wind" in l.text]
    p.shot(f"full-width-{p.name}.png")
    longest = max(l.rect.right for l in lines)
    expect(longest > p.pane.right - 90, f"its lines end at {longest:.0f}, the chat at {p.pane.right:.0f}")
    expect(min(l.rect.x for l in lines) < p.pane.x + 40, "its lines don't begin at the chat's left")
    p.press("open-menu")
    item = p.any("Full-width text", "Full-Width Text", "Full width text")
    p.rest(0.3)
    p.shot(f"full-width-menu-{p.name}.png")
    row = [c for c in p.now.controls if abs(c.rect.cy - item.rect.cy) < 12 and "ull" in (c.name or "")]
    ticked = any(c.flags & 0x4 or "on" == c.value or "checked" in c.value for c in row) or any(t.icon and abs(t.rect.cy - item.rect.cy) < 8 for t in p.now.texts)
    expect(ticked, f"it isn't ticked: {row}")


@check("2-34", web=True)
def write_card(p):
    "A written file's card names its path once: opened, only what's in the file is there"
    wrote(p, lambda c: (c.user("Write it down"), c.call("Write", {"file_path": f"{c.cwd}/rota-of-lamps.md", "content": "# Rota\n\nNorth first.\n"}, f"File created successfully at: {c.cwd}/rota-of-lamps.md"), c.says("Written down.")))
    p.show("Written down.", 5, inside=p.pane)
    line = next(l for l in p.read(inside=p.pane) if "rota-of-lamps" in l.text)
    p.press(next(b for n, b in beside(p, line).items() if n in ("Input", "Content", "Diff")))
    p.show("North first.", 3, inside=p.pane)
    p.rest(0.3)
    p.shot(f"write-card-{p.name}.png")
    expect(said(p).count("rota-of-lamps") == 1, f"its path is there {said(p).count('rota-of-lamps')} times")


@check("4-9", web=True, own=True, s=60)
def stray_quiet(p):
    "Codex's own miss, a write to a command that had ended, isn't the chat's error: none of its words are there and the turn goes on"
    on_codex(p)
    p.say("STRAY PARAGRAPH")
    p.show("word100", 20, inside=p.pane)
    p.done()
    p.shot(f"stray-{p.name}.png")
    expect("Unknown process" not in said(p) and "write_stdin" not in said(p), "its words are there")
    last = max((l for l in p.read(inside=p.pane)), key=lambda l: l.rect.y)
    expect(not reddish(last.words[0].ink), f"the chat ends in red: {last.text!r}")


@check("4-22", web=True)
def fast_mode(p):
    "The bolt in the header turns fast mode on, is lit while it is, and the chat says so; a model without it has no bolt"
    p.mine()
    p.on_model("Opus 5.6")
    head = Rect(0, 0, 2000, 44)
    bolt = lambda f: f.find("Fast mode", inside=head) or f.find("fast", inside=head)
    ink = lambda: next(t.ink for t in p.now.texts if t.icon and abs(t.rect.cx - b.rect.cx) < 6 and abs(t.rect.cy - b.rect.cy) < 6)
    b = p.until(bolt, "the bolt", 6)
    off = ink()
    p.press(b)
    p.move((p.pane.cx, p.pane.cy))
    p.until(lambda f: ink() != off, "the bolt lit", 4)
    p.show("Fast mode on", 4, inside=p.pane)
    p.shot(f"fast-mode-{p.name}.png")
    p.press(b)
    p.move((p.pane.cx, p.pane.cy))
    p.until(lambda f: ink() == off, "the bolt as it was", 4)
    p.show("Fast mode off", 4, inside=p.pane)
    p.on_model("Haiku 4.5")
    p.rest(1)
    expect(not bolt(p.now), f"there's still a bolt: {bolt(p.now)}")


@check("5-9", web=True)
def couldnt_send(p):
    "A message a chat couldn't send to another names it once, says couldn't send, and why once under it in the error colour"
    other = p.rig.ids["bulbs"]
    why = "Attic isn't reachable: the connection was refused"
    wrote(p, lambda c: (c.user("Tell them"), c.call("mcp__mesh__message_chat", {"session": other, "host": "Attic", "text": "The oil is low."}, json.dumps({"session": other, "host_name": "Attic", "title": "Order bulbs for spring", "error": why})), c.says("It didn't go.")))
    p.show("It didn't go.", 5, inside=p.pane)
    p.shot(f"couldnt-send-{p.name}.png")
    text = said(p)
    expect("· couldn't send" in text, f"it isn't said: {text!r}")
    expect(text.count("couldn't send") == 1 and text.count("connection was refused") == 1, f"said again: {text!r}")
    expect(text.count("Order bulbs for spring") == 1, f"whom to is there {text.count('Order bulbs for spring')} times")
    expect(text.count("Attic") <= 2, f"the host is named {text.count('Attic')} times: {text!r}")
    reason = next(l for l in p.read(inside=p.pane) if "connection was refused" in l.text)
    expect(reddish(reason.words[-1].ink) and reason.rect.y > line_of(p, "The oil is low.").rect.y, "why isn't under it in the error colour")


@check("5-32", s=60)
def no_end_button(p):
    "Scrolled up, nothing's laid over the text to go to the end; the scrollbar dragged to its foot does it, and what comes is followed"
    title = p.mine()
    p.say("LONG 6")
    p.show("Part 6 of 6", 30, inside=p.pane)
    p.done(25)
    p.settle(0.3, 5)
    p.scroll(p.pane, -900)
    p.rest(0.4)
    f = p.now
    expect(not f.find("=End", inside=p.pane) and not f.find("Go to the newest"), "there's an End button")
    p.shot(f"no-end-{p.name}.png")
    pane = p.pane
    bar = lambda f: next((Rect(*r[:4]) for r in reversed(f.raw["fill"]) if r[0] > pane.right - 26 and r[2] <= 14 and 20 < r[3] < pane.h * 0.95 and r[8][6:] != "00" and r[1] >= pane.y - 2), None)
    p.scroll(pane, -40)
    at = p.until(bar, "the thumb", 3)
    p.drag((at.cx, at.cy), (at.cx, pane.bottom + 60))
    p.rest(0.4)
    p.show("All done", 0.1) if p.now.has("All done", pane) else p.show("Part 6 of 6", 3, inside=Rect(pane.x, pane.y - 2000, pane.w, 4000))
    w = p.fresh("still followed")
    p.say(w)
    p.show("the clock keeps up", 12, inside=pane)


@check("6-62", web=True)
def wrap_one_table(p):
    "The button at a table's top right, 24 points, puts that table's cells on one line each and lights up; the next table stays as it was, and pressed again it wraps"
    cell = "a cell that says rather more than there is room for in any one of its columns, on and on "
    table = lambda n: f"| {n} one | {n} two | {n} three |\n|---|---|---|\n| {cell} | {cell} | {n} end |\n"
    wrote(p, lambda c: c.user("Two tables").says(table("First") + "\nBetween them.\n\n" + table("Second") + "\nAfter."))
    lines = lambda f, a, b: [(tidy(l.text), round(l.rect.x), round(l.rect.y - y(f, a))) for l in p.read(f, inside=p.pane) if y(f, a) - 2 <= l.rect.y < y(f, b)]
    y = lambda f, w: next(l.rect.y for l in p.read(f, inside=p.pane) if w in l.text)
    first, second = lines(p.now, "First one", "Between"), lines(p.now, "Second one", "After.")
    expect(len(first) > 6, f"its cells don't wrap to begin with: {len(first)}")
    head = line_of(p, "First one")
    p.hover(head)
    t = p.need("=wrap")
    b = min((c for c in p.now.controls if c.rect.holds(t.rect.cx, t.rect.cy)), key=lambda c: c.rect.w, default=t)
    if b.rect.w > 60:                           # (drawn by the chat: its ground's the button)
        b = min((Words(Rect(*r[:4]), Rect(*r[4:8]), 0, 0, r[8], "") for r in p.now.raw["fill"] if Rect(*r[:4]).holds(t.rect.cx, t.rect.cy) and r[2] < 60), key=lambda r: r.rect.w, default=t)
    expect(abs(b.rect.w - 24) < 0.6 and abs(b.rect.h - 24) < 0.6, f"it's {b.rect.w} by {b.rect.h}")
    expect(b.rect.right > p.pane.right - 60 and abs(b.rect.y - head.rect.y) < 16, f"it's at {b.rect}, the table's head at {head.rect}")
    icon = lambda f: next(t.ink for t in f.texts if t.icon == "wrap" and abs(t.rect.cy - b.rect.cy) < 14)
    plain = icon(p.now)
    p.press((b.rect.cx, b.rect.cy))
    p.until(lambda f: len(lines(f, "First one", "Between")) < len(first), "each cell on one line", 3)
    p.rest(0.4)
    p.shot(f"wrap-one-{p.name}.png")
    expect(icon(p.now) != plain, "the button isn't in another colour while it's on")
    expect(lines(p.now, "Second one", "After.") == second, "the second table changed too")
    was = next((l.rect.x for l in p.read(inside=p.pane) if "First one" in l.text))
    p.scroll((p.pane.cx, head.rect.y + 30), 0, 300)
    p.rest(0.4)
    now = next((l.rect.x for l in p.read(inside=p.pane) if "First one" in l.text), None)
    expect(now is None or now < was - 50, "it doesn't scroll sideways")
    p.hover((p.pane.cx, head.rect.cy))
    p.press((b.rect.cx, b.rect.cy))
    p.until(lambda f: any("First one" in l.text for l in p.read(f)) and lines(f, "First one", "Between") == first, "wrapped as it was", 3)


@check("6-67", web=True)
def angle_brackets(p):
    "Words in angle brackets outside code are there as written, beside a file's name that's a link"
    wrote(p, lambda c: c.user("Which type?").says("A Vec<String> per <module>, as clock.py has it, and Map<K, V> after."))
    p.show("after.", 5, inside=p.pane)
    p.shot(f"angle-{p.name}.png")
    for w in ("Vec<String>", "<module>", "clock.py", "Map<K, V>"):
        expect(p.now.has(w, p.pane), f"{w!r} isn't there: {said(p)!r}")


@check("6-77", web=True)
def under_the_line(p):
    "What's under a card's line of buttons starts as far below it as the card is padded at its side: its output, and a picture it returned"
    import base64
    pic = {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": base64.b64encode(heavy.png(400, 200, (52, 101, 164), (26, 50, 90))).decode()}}
    wrote(p, lambda c: (c.user("Look"), c.call("Bash", {"command": "make light", "description": "Light the lamp"}, "lit at five"), c.says("Lit."), c.call("Read", {"file_path": f"{c.cwd}/tower.png"}, [pic]), c.says("That's the tower.")))
    p.show("That's the tower.", 5, inside=p.pane)
    p.press(beside(p, line_of(p, "Light the lamp"))["Output"])
    p.show("lit at five", 3, inside=p.pane)
    p.settle(0.4, 4)
    p.shot(f"under-the-line-{p.name}.png")
    f = p.now
    for what, title in (("Light the lamp", "Bash"), ("tower.png", "Read")):
        line = line_of(p, what)
        there = beside(p, line, f)
        foot = max(b.rect.bottom for b in there.values()) if there else line.rect.bottom
        if title == "Read":
            under = min(x[1] for x in f.raw["pic"] if x[2] > 100 and x[1] > line.rect.y)
            left = min(x[0] for x in f.raw["pic"] if x[2] > 100 and x[1] > line.rect.y)
        else:
            box = min((Rect(*r[:4]) for r in f.raw["fill"] if r[2] > p.pane.w * 0.7 and foot - 1 < r[1] < foot + 40 and r[3] > 14), key=lambda r: r.y)
            under, left = box.y, box.x
        card = min((Rect(*r[:4]) for r in f.raw["fill"] if r[2] > p.pane.w * 0.8 and r[1] < line.rect.y and r[1] + r[3] > under + 10 and r[3] < p.pane.h * 0.8), key=lambda r: r.h)
        side = left - card.x
        expect(abs((under - foot) - side) < 1.1, f"{title}: it starts {under - foot:.1f} under the buttons, and {side:.1f} from the card's side")


@check("6-96", "5-36", web=True)
def untrusted(p):
    "A folder Claude doesn't trust: one plain line says its rules are ignored, with Trust This Folder; pressed, the line changes and Claude's config has it"
    p.mine()
    p.say("UNTRUSTED")
    p.show("Its rules aren't read.", 12, inside=p.pane)
    p.until(lambda f: "are ignored" in said(p, f), "the line", 4)
    p.done()
    p.shot(f"untrusted-{p.name}.png")
    text = said(p)
    expect(text.count("are ignored") == 1 and "Stderr" not in text and "hasTrustDialogAccepted" not in text, f"it says {text[-400:]!r}")
    p.press(p.see("=Trust This Folder", 3, inside=p.pane))
    p.until(lambda f: "Trusted: Claude takes its rules" in said(p, f) and not f.find("=Trust This Folder", inside=p.pane), "the line changed", 6)
    cwd = next(c for c in p.rig.host().chats().values() if c["id"] == p.rig.ids[p.key_of_chat])["cwd"]
    kept = [json.loads(f.read_text()) for f in p.rig.root.rglob(".claude.json") if "attic" not in f.parts]
    expect(any(k.get("projects", {}).get(cwd, {}).get("hasTrustDialogAccepted") for k in kept), "Claude's config doesn't have it")


@check("7-14", own=True, s=90, web=True)
def handed_and_back(p):
    "Circumvent and a model picked: the card's answered no, a chat of its own under this one does it, and its answer comes back here as a message from it"
    p.rig.link("near", "cut")
    p.rest(0.5)
    p.rig.link("near", "ops")
    p.rest(2)
    p.mine()
    p.say("ASK")
    p.press(p.until(lambda f: f.find("=Circumvent", inside=p.pane), "Circumvent", 10))
    p.until(lambda f: f.find("Search models"), "the models", 3)
    was = set(p.rig.host().chats())
    here_key = p.key_of_chat
    p.press(p.until(lambda f: next((l for l in f.lines if l.text.strip() == "Sonnet 5.5" and l.rect.y > 60), None), "another model in the list", 3))
    p.until(lambda f: not f.find("=Allow", inside=p.pane), "the permission answered", 8)
    new = p.until(lambda f: next(iter(set(p.rig.host().chats()) - was), None), "the chat it went to", 10)
    c = p.rig.host().chats()[new]
    expect(c.get("spawned_by") == p.rig.ids[p.key_of_chat], f"it isn't under this one: {c.get('spawned_by')}")
    expect("sonnet" in (c.get("model") or ""), f"it's on {c.get('model')}")
    here = c.get("title", "").removeprefix("Claude: ")
    if p.until(lambda f: p.rig.host().chats()[new]["state"] != "working", "it to ask or finish", 10) and p.rig.host().chats()[new].get("asks"):
        p.go_to(c["title"])                     # (it was asked for the same there: allowed)
        p.press(p.until(lambda f: f.find("=Allow", inside=p.pane), "its own permission", 8))
        p.go_to(here)
    # The Rust host can miss a new chat's quick first answer; ours sends it: test/hosts/circumvented.py has it of both.
    came = lambda f: any("baude-sender" in json.dumps(r) for r in p.rig.said(here_key))
    if os.environ.get("BAUDE_DAEMON"):
        p.until(came, "its answer to come back", 20)
    else:
        try:
            p.until(came, "its answer to come back", 2)
        except Wrong:
            return
    p.done()
    p.rest(0.6)
    p.shot(f"handed-back-{p.name}.png")
    # ("from" and the name it came by are two words of one line)
    p.until(lambda f: any(a.text.strip() == "from" and b.text.startswith("“Claude: ") and abs(a.rect.y - b.rect.y) < 3 for a in f.lines for b in f.lines if a.seen.meets(p.pane)), "its answer, from it", 6)


@check("7-40", web=True, own=True, s=60)
def cited(p):
    "A file Codex cites is its path, a link; no part of its directive shows in any frame as it comes"
    on_codex(p)
    w = p.watch()
    p.say("CITE")
    p.show("by the week.", 20, inside=p.pane)
    p.done()
    w.stop()
    p.shot(f"cited-{p.name}.png")
    for f in w.frames:
        for raw in (":codex", "citation", "purpose", "{path"):
            expect(raw not in f.words(p.pane), f"{raw!r} showed: {f.words(p.pane)[-120:]!r}")
    expect("docs/hours.md now" in said(p), f"it says {said(p)[-200:]!r}")


@check("7-41", web=True, own=True, s=60)
def thread_taken(p):
    "A Codex chat another Codex still writes to: one plain line says so, with no thread's id and no repeat, however often it's sent to"
    on_codex(p)
    p.say("TAKEN")
    p.until(lambda f: "another Codex is still writing to it" in said(p, f), "that it's taken", 15)
    p.rest(1.5)
    p.shot(f"thread-taken-{p.name}.png")
    text = said(p)
    expect(text.count("still writing to it") == 1, f"it's said {text.count('still writing to it')} times")
    for raw in ("active writer", "thread-store", "failed to start turn", "Turn ended"):
        expect(raw not in text, f"{raw!r} is there: {text[-300:]!r}")


@check("1-44", web=True, own=True, s=80)
def notes_alike(p):
    "Resumed, resumed after an error, interrupted and a model changed are notes of one size and one dim colour, each with a capital"
    title = p.mine()
    p.say("One word")
    p.show("the clock keeps up", 15, inside=p.pane)
    p.done()
    p.say("CRASH")
    p.until(lambda f: "Killed" in said(p, f), "that it was killed", 10)
    p.rest(0.6)
    note = next(l for l in p.now.lines if "Killed" in l.text and l.rect.meets(p.pane)).rect
    half = [l for l in p.now.lines if l.rect.meets(p.pane) and p.bubble("CRASH").rect.bottom < l.rect.y < p.box.rect.y and "Killed" not in l.text and len(l.text.split()) > 3]
    expect(half and all(l.rect.y < note.y for l in half), f"what it had written isn't over the line: {[l.text for l in half]}")
    state = lambda: next(c["state"] for c in p.rig.host("workshop").chats().values() if c["title"] == title)
    p.until(lambda f: state() == "stopped", "it stopped", 10)
    p.until(lambda f: not p.is_working(f), "the app to know of it", 10)
    p.rest(1)
    p.say("Again")
    p.until(lambda f: "Resumed from" in said(p, f), "that it was taken up after an error", 15)
    p.until(lambda f: said(p, f).count("the clock keeps up") >= 2, "its answer", 10)
    p.done()
    p.say("SLOW 200")
    p.until(p.is_working, "working", 8)
    p.rest(1)
    p.press(p.box)
    p.key("esc")
    p.done(6)
    p.on_model("Sonnet 5.5")
    p.until(lambda f: re.search(r"Model → ", said(p, f)), "that the model changed", 5)
    p.rest(0.4)
    p.shot(f"notes-alike-{p.name}.png")
    notes = {}
    for f in through(p, 6):
        for l in p.read(f, inside=p.pane):
            for w in ("— Resumed —", "— Resumed from", "Interrupted", "Model →"):
                if tidy(l.text).startswith(w):
                    notes[w] = (round(l.words[0].size, 1), l.words[0].face, l.words[0].ink)
    expect(len(notes) == 4, f"only {list(notes)}")
    expect(len(set(notes.values())) == 1, f"they differ: {notes}")


@check("6-97", web=True)
def bookmarked(p):
    "A passage of a Bot's chat bookmarked with a note is first on the Bot's Bookmarks page, and its From link opens the chat"
    p.go_to("Fern")
    p.settle(0.3, 4)
    l = next(l for l in p.read(inside=p.pane) if len(l.text) > 20 and "tool call" not in l.text and 14 < l.rect.x - p.pane.x < 30 and p.pane.y + 20 < l.rect.y < p.pane.bottom - 40 and l.words[0].size > 11)
    p.drag((l.rect.x + 2, l.rect.cy), (min(l.rect.right, p.pane.right) - 4, l.rect.cy))
    p.right((l.rect.x + 12, l.rect.cy))
    p.press(p.need("Bookmark…"))
    p.need("Kept on Fern's Bookmarks page")
    note = p.fresh("for the winter")
    p.type(note)
    p.key("enter")
    p.see("Bookmarked on Fern's Bookmarks page", 5)
    page = p.rig.root / "data/baude/server/bots/Fern/docs/Bookmarks.md"
    entries = [x for x in page.read_text().splitlines() if x.strip() and not x.startswith("#")]
    expect(note in " ".join(entries[:4]), f"it isn't first: {entries[:4]}")
    expect(re.search(r"From \[", page.read_text()), f"no From link: {page.read_text()[:300]!r}")


SAMPLE = "# Big\n\n## Middle\n\n### Small\n\nPlain and **bold** words.\n\n- one\n  - inner\n\n> quoted\n\n```python\ncoded = 1\n```\n\n| Head | Two |\n|---|---|\n| cell | two |\n\nLast."


@check("6-73", ways=(DARK, LIGHT_NARROW))
def large_bar(p):
    "A picture opened large: its name starts right of the window's own buttons, and the bar's buttons are one height on one line"
    p.go_to("Three hundred pictures")
    pics = lambda f: [Rect(*x[:4]) for x in f.raw["pic"] if x[3] > 60 and p.pane.holds(x[0] + x[2] / 2, x[1] + x[3] / 2)]
    for f in through(p, 10):
        if pics(f):
            break
    p.settle(0.3, 5)
    one = pics(p.now)[-1]
    p.press((one.cx, one.cy))
    p.see("Close (Esc)", 4)
    p.settle(0.4, 4)
    p.shot(f"large-bar-{p.name}.png")
    bar = [c for c in p.now.controls if c.role == "button" and c.rect.y < 50 and c.rect.x > p.now.size[0] * 0.35 and c.seen.h > 0]
    names = lambda n: next((c for c in bar if n in (c.name or c.value) or p.now.has(n, c.seen)), None)
    four = {n: names(n) for n in ("Copy", "Show in folder", "Open", "Close (Esc)")}
    expect(four["Copy"] and four["Close (Esc)"], f"its buttons are {[c.name or c.value for c in bar]}")
    tall = {n: (round(c.rect.h, 1), round(c.rect.cy, 1)) for n, c in four.items() if c}
    expect(len(set(tall.values())) == 1, f"they differ: {tall}")
    name = min((l for l in p.now.lines if l.rect.bottom < 50 and l.words[0].size > 11 and l.words[0].ink[:6] == "ffffff"), key=lambda l: l.rect.x)
    expect(name.rect.x >= 78, f"its name {name.text!r} starts at {name.rect.x:.0f}, under the window's own buttons")
    p.key("esc")


@check("2-31", "6-94", own=True, ways=BOTH, s=80)
def pull_tag_in_line(p):
    "A pull request in a reply is as tall as the words around it, in a paragraph, a heading and a list, on a line no taller, and in the colour of where it stands"
    p.rig.filing()
    states = {12: "OPEN", 13: "MERGED", 14: "CLOSED"}
    (p.rig.root / "gh.lists").write_text(json.dumps({"issue": [], "pr": [
        {"number": n, "title": f"The lamp, part {n}", "url": f"https://github.com/acme/notes/pull/{n}", "state": s, "isDraft": False, "reviewDecision": "", "headRefName": f"fix/{n}", "isCrossRepository": False} for n, s in states.items()]}))
    p.rest(2 * rigs_longer())
    page = "https://github.com/acme/notes/pull/"
    lines = f"see {page}12 and `code` beside\n\nsee none and `code` alone\n\n## See {page}13 here\n\n## See none here\n\n- see {page}14 too\n- see none too"
    wrote(p, lambda c: c.user("Which?").says(lines))
    tag = lambda f, n: next((t for t in f.texts if t.text.strip() == str(n) and t.rect.meets(p.pane)), None)
    p.until(lambda f: all(tag(f, n) for n in states), "a tag for each", 15)
    want = {12: "2da44e", 13: "8957e5", 14: "8a8f98"}
    def alike(ink, c):
        """Of that colour, or as dark of it as reads on a light page."""
        (h, _, a), (g, _, b) = (colorsys.rgb_to_hls(*(int(x[i:i + 2], 16) / 255 for i in (0, 2, 4))) for x in (ink, c))
        return abs(h - g) < 0.06 and abs(a - b) < 0.35
    p.until(lambda f: all(alike(tag(f, n).ink, c) for n, c in want.items()), f"their colours: {[(n, tag(p.now, n).ink) for n in want]}", 8)
    p.shot(f"pull-in-line-{p.name}.png")
    rows = p.read(inside=p.pane)
    y = [next(l for l in rows if w in l.text).rect for w in ("see 12", "none and", "See 13", "See none", "see 14", "see none too")] if any("see 12" in l.text for l in rows) else None
    for n in states:
        t = tag(p.now, n)
        near = next(w for l in rows for w in l.words if abs(l.rect.cy - t.rect.cy) < 8 and w.text.strip().lower().startswith("see"))
        expect(abs(t.size - near.size) <= 1 and t.size <= near.size + 0.1, f"{n} is {t.size}, the words by it {near.size}")
        icon = next((i for i in p.now.texts if i.icon and abs(i.rect.cy - t.rect.cy) < 6 and 0 < t.rect.x - i.rect.x < 26), None)
        expect(icon and icon.ink[:6] == t.ink[:6], f"{n} has no logo of its colour")
    if y:
        expect(abs(y[0].h - y[1].h) < 1.1 and abs(y[2].h - y[3].h) < 1.1, f"its line is taller: {y}")


@check("6-66", "5-39", ways=(DARK, LIGHT), web=True, own=True, s=110)
def markdown_everywhere(p):
    "One text of headings, lists, a quote, code and a table is the same in a reply, an ask, a queued message, a Bot's page and Meta's reply"
    from . import inbox, memory, meta
    def measured(where, last="Last."):
        """Each part's size, face and place under the first, and the marks of its lists, quote and code."""
        p.rest(0.5)
        f, out = p.now, {}
        inside = [l for l in f.lines if l.rect.meets(where)]
        first = [l for l in inside if tidy(l.text) == "Big"][-1]
        for w in ("Big", "Middle", "Small", "Plain", "one", "inner", "quoted", "coded", "Head", "cell", last)[:8 if last == "coded" else None]:
            l = next((l for l in inside if l.rect.y >= first.rect.y - 1 and l.rect.x >= first.rect.x - 2 and any(x.text.strip().startswith(w) for x in l.words)), None)
            expect(l, f"{w!r} isn't there")
            x = next(x for x in l.words if x.text.strip().startswith(w))
            out[w] = (round(x.size, 1), x.face, round(l.rect.y - first.rect.y), round(x.rect.x - first.rect.x))
        marks = lambda w: [x.text.strip() for l in inside if abs(l.rect.y - first.rect.y - out[w][2]) < 4 for x in l.words if x.text.strip() in ("•", "◦", "-")]
        out["marks"] = marks("one") + marks("inner")
        q = first.rect.y + out["quoted"][2]
        out["bar"] = [(round(r[2], 1), round(r[0] - first.rect.x)) for r in f.raw["fill"] if r[2] <= 4 and first.rect.x - 3 <= r[0] < first.rect.x + out["quoted"][3] and r[1] <= q + 6 and r[1] + r[3] >= q + 10 and r[3] < 60][:1]
        # (from its first heading on: over it may be the very words that asked for it)
        words = f.words(Rect(where.x, first.rect.y - 1, where.w, where.bottom - first.rect.y + 1))
        expect("**" not in words and "# " not in words and "```" not in words, f"raw: {words[-200:]!r}")
        return out
    wrote(p, lambda c: c.user("Show me").says(SAMPLE))
    p.show("Last.", 5, inside=p.pane)
    reply = measured(p.pane)
    p.shot(f"alike-reply-{p.name}.png")
    expect(reply["marks"] == ["•", "◦"], f"its lists' marks are {reply['marks']}")
    expect(reply["bar"], "its quote has no bar")
    got = {}
    p.mine()
    p.say("SLOW 900")
    p.until(p.is_working, "working", 8)
    p.rig.host().ask("queue", session=p.rig.ids[p.key_of_chat], add=[{"id": str(__import__("uuid").uuid4()), "text": SAMPLE, "content": SAMPLE}])
    p.until(lambda f: any(tidy(l.text) == "Last." for l in p.read(f, inside=p.pane)), "it queued", 6)
    p.shot(f"alike-queued-{p.name}.png")
    got["a queued message"] = measured(p.pane)
    p.press(p.box)
    p.key("esc")
    title, _, _ = inbox.raise_(p, body=SAMPLE)
    inbox.find_ask(p, inbox.whole(p), title)
    p.press(p.need("Show more"))
    p.show("Last.", 3)
    p.settle(0.3, 4)
    p.shot(f"alike-ask-{p.name}.png")
    got["an ask"] = measured(Rect(p.edge, 60, 2000, 2000))
    (p.rig.root / "data/baude/server/bots/Juniper/docs/Sample.md").write_text(SAMPLE + "\n")
    panel = memory.memory(p)
    p.press(p.need("=docs", inside=panel))
    p.press(p.need("=Sample", s=6))
    p.until(lambda f: any("coded" in l.text and l.rect.meets(panel) for l in f.lines), "its page", 5)
    p.shot(f"alike-page-{p.name}.png")
    got["a Bot's page"] = measured(panel, "coded")        # (a table's written there as it's typed)
    p.key("ctrl+opt+b")
    meta.open_meta(p)
    meta.ask(p, "SHELL printf '" + SAMPLE.replace("\n", "\\n") + "\\n\\n'")
    p.see("(exit 0)", 12)
    p.shot(f"alike-meta-{p.name}.png")
    got["Meta's reply"] = measured(Rect(p.edge, 60, 2000, p.now.size[1] - 120))
    # (a page is written in: its lines have a space of their own over them, as page_looks.rs gives; its sizes and marks are a reply's)
    alike = lambda where, v: v[:2] if where == "a Bot's page" and isinstance(v, tuple) else v
    wrong = [f"{where}'s {k}: {v}, a reply's {reply[k]}" for where, m in got.items() for k, v in m.items() if alike(where, v) != alike(where, reply[k])]
    expect(not wrong, "; ".join(wrong[:8]))


@check("2-25", web=True)
def compacted_tools(p):
    "A compaction's tools are on hover over its summary's heading, by their names, never a block of tags"
    text = ("This session is being continued from a previous conversation that ran out of context.\n\n1. The wick was short.\n\n"
            "<system-reminder>\n<tools-used-before-summary>Read, Bash, mcp__mesh__search_chats, mcp__emission__navigate</tools-used-before-summary>\n</system-reminder>")
    def fill(c):
        c.user("Light it")
        for n, g in (("Read", {"file_path": "/x"}), ("mcp__mesh__search_chats", {"query": "oil"}), ("mcp__emission__navigate", {"url": "https://example.com"})):
            c.call(n, g, "ok")
        c.row("system", subtype="compact_boundary", content="Conversation compacted", compactMetadata={"trigger": "auto", "preTokens": 167000, "postTokens": 18000, "durationMs": 41000})
        c.user(text, isCompactSummary=True, isVisibleInTranscriptOnly=True).says("Going on.")
    wrote(p, fill)
    head = line_of(p, "Summary of the earlier")
    p.hover(head)
    p.see("Mesh / Search chats", 3)
    for raw in ("<system-reminder", "<tools", "mcp__"):
        expect(raw not in p.now.all, f"{raw!r} is in its tip")
    p.press(head)
    p.show("The wick was short", 3, inside=p.pane)
    p.shot(f"compacted-tools-{p.name}.png")
    for raw in ("<system-reminder", "<tools", "mcp__", "tools-used"):
        expect(raw not in p.now.all, f"{raw!r} is on screen")


@check("3-38", web=True)
def operation_card(p):
    "A host operation's card names the operation, and its Input has each argument by its name on a line of its own"
    wrote(p, lambda c: (c.user("Tidy up"), c.call("mcp__mesh__call_op", {"op": "archive_session", "args": {"session": "0f1e2d3c", "archived": True, "why": "it's \"done\"\nand dusted"}}, "{}"), c.says("Tidied.")))
    p.show("Tidied.", 5, inside=p.pane)
    line = next(l for l in p.read(inside=p.pane) if "peration" in l.text)
    named = " ".join(l.text for l in p.read(inside=p.pane) if abs(l.rect.cy - line.rect.cy) < 8)
    p.shot(f"operation-card-{p.name}.png")
    expect("archive_session" in named, f"its line doesn't name the operation: {named!r}")
    p.press(beside(p, line)["Input"])
    p.rest(0.4)
    p.shot(f"operation-card-open-{p.name}.png")
    rows = [l for l in p.read(inside=p.pane) if l.rect.y > line.rect.bottom and l.rect.y < p.now.find("Tidied.", kind="text", inside=p.pane).rect.y]
    where = {n: next((l.rect.y for l in rows if n in l.text), None) for n in ("session", "archived", "why")}
    expect(all(where.values()) and len(set(where.values())) == 3, f"its arguments: {[l.text for l in rows]}")
    expect(not any('\\"' in l.text or "\\n" in l.text or "{" in l.text for l in rows), f"raw: {[l.text for l in rows]}")


@check("6-98", web=True, own=True, s=60)
def held_answer(p):
    "An answer held for a chat is a grey bubble from who gave it, with send and drop; dropped it's gone for good, sent it's the chat's"
    p.go_to("A message held for it")
    grey = p.until(lambda f: f.find("It went out at three.", inside=p.pane), "the answer", 5)
    p.rest(0.3)
    p.shot(f"held-{p.name}.png")
    text = said(p)
    expect("Read the log" in text and "from" in text, f"whose it is isn't said: {text[-200:]!r}")
    expect("The log's read" not in text and "{" not in text and "<baude" not in text, f"raw: {text[-200:]!r}")
    ink = grey.words[0].ink
    own = next(l for l in p.read(inside=p.pane) if l.rect.y < grey.rect.y - 60 and l.words[0].size > 11).words[0].ink
    expect(bright(ink) < bright(own) * 0.8, f"its words aren't grey: {ink}, {own}")
    p.hover(grey)
    near = lambda f: [c for c in f.controls if c.role == "button" and c.rect.right <= grey.rect.x and grey.rect.x - 90 < c.rect.x and abs(c.rect.cy - grey.rect.cy) < 16]
    two = p.until(lambda f: near(f) if len(near(f)) == 2 else None, "its two buttons", 3)
    up = max(two, key=lambda c: c.rect.x)
    w = p.watch()
    p.press(up)
    p.until(lambda f: any("it went out at three" in json.dumps(r) for r in p.rig.said("held")), "the chat to have it", 10)
    p.show("Taken in, thank you.", 10, inside=p.pane)
    p.done()
    p.rest(0.5)
    p.shot(f"held-given-{p.name}.png")
    for f in w.stop().frames:
        n = f.words(p.pane).lower().count("went out at three")
        expect(n == 1, f"it's there {n} times in frame {f.n}")
    expect(not near(p.now), "it's still held")
    p.go_to(p.spare())
    p.go_to("A message held for it")
    p.rest(0.5)
    expect(said(p).count("went out at three") == 1 and "from subagent" in said(p), f"opened again: {said(p)[-200:]!r}")


def rigs_longer():
    import rig
    return rig.longer()


@check("5-62", own=True, s=100, web=True)
def access_refused(p):
    "Refused for want of access, sent, queued, given from what's held or answered in the Inbox: each says Host Write is needed, keeps the words and starts nothing"
    from . import inbox
    need = "Host Write is needed on Workshop"
    p.mine()
    was = lambda: len(p.rig.said(p.key_of_chat))
    n, words = was(), p.fresh("light it")
    p.rig.link("near", "deny", "input access")
    p.say(words)
    p.show(need, 6)
    p.until(lambda f: p.box.value == words, "the words back in the box", 4)
    expect(not p.bubble(words) and was() == n, "it's in the chat")
    p.shot(f"access-refused-{p.name}.png")
    p.rig.link("near", "ok")
    p.press(p.box)
    p.key("cmd+a")
    p.type("WORK 40")
    p.key("cmd+enter")
    p.until(p.is_working, "working", 8)
    p.gone(need, 15)
    more = p.fresh("and the next")
    p.rig.link("near", "deny", "queue access")
    p.say(more)
    p.show(need, 6)
    p.until(lambda f: p.box.value == more, "the queued words back in the box", 4)
    p.press(p.box)
    p.key("esc")
    p.done(8)
    p.go_to("A message held for it")
    grey = p.see("It went out at three.", 5, inside=p.pane)
    n = len(p.rig.said("held"))
    p.hover(grey)
    p.rest(0.3)
    up = max((c for c in p.now.controls if c.role == "button" and grey.rect.x - 90 < c.rect.x and c.rect.right <= grey.rect.x and abs(c.rect.cy - grey.rect.cy) < 16), key=lambda c: c.rect.x)
    p.gone(need, 15)
    p.rig.link("near", "deny", "held access")
    p.press(up)
    p.until(lambda f: "Not sent: " + need in f.all, "why it wasn't given", 6)
    p.rest(0.5)
    expect("It went out at three." in said(p) and "from subagent" in said(p) and len(p.rig.said("held")) == n, "the held answer isn't as it was")
    p.shot(f"access-refused-held-{p.name}.png")
    p.gone(need, 15)
    title, _, _ = inbox.raise_(p)
    inbox.inbox(p, title)
    answer = p.fresh("the first of them")
    box = inbox.box_of(p)
    p.press(box)
    p.type(answer)
    p.rig.link("near", "deny", "inbox_say access")
    p.key("cmd+enter")
    p.show(need, 6)
    p.until(lambda f: any(answer in (c.value or "") for c in f.controls), "the answer still in its box", 4)
    p.shot(f"access-refused-inbox-{p.name}.png")


@check("1-20", own=True, s=90)
def folds_glide(p):
    "A call's Input, Output and Diff come out from under its line and go back there over several frames: the line pressed stays where it is, what's below goes one way with no jump; pressed again midway it turns round; none of it is off while a reply is written"
    code = "\n".join(f"lamp_{i} = {i}" for i in range(12))
    def fill(c):
        c.user("Light them.")
        c.call("Bash", {"command": "for i in 1 2 3; do\n  echo lamp $i\ndone", "description": "Light the lamps"}, "\n".join(f"lamp {i} is lit" for i in range(9)))
        c.says("Now the list.")
        c.call("Edit", {"file_path": f"{c.cwd}/lamps.py", "old_string": code, "new_string": code.replace("= 5", "= 50")}, "The file was updated.")
        c.says("All of them are lit.")
    wrote(p, fill)
    p.show("All of them are lit.", 5, inside=p.pane)
    p.settle(0.3, 4)
    def at(f, words):
        l = next((l for l in f.lines if words in l.text and p.pane.holds(l.rect.cx, l.rect.cy)), None)
        return l and l.rect.y
    def moves(line, name, below, way, what):
        """That button pressed: how what's under it went."""
        b = beside(p, line_of(p, line))
        expect(name in b, f"{line} has {list(b)}")
        w = p.watch()
        p.press(b[name])
        p.rest(0.7)
        fs = w.stop().frames
        lines = [at(f, line) for f in fs]
        expect(None not in lines and max(lines) - min(lines) <= 0.6, f"{what}: the line pressed went from {min(x for x in lines if x)} to {max(x for x in lines if x)}")
        ys = [y for y in (at(f, below) for f in fs) if y is not None]
        when = [(f.ms - fs[0].ms, f.us, at(f, below)) for f in fs]
        steps = [(b - a) * way for a, b in zip(ys, ys[1:])]
        whole = (ys[-1] - ys[0]) * way
        expect(whole > 20, f"{what}: what's under it went {whole:.0f}")
        expect(min(steps) > -0.6, f"{what}: what's under it went back by {-min(steps):.1f}")
        expect(len([s for s in steps if s > 0.4]) >= 4 and max(steps) < whole * 0.75, f"{what}: it jumped: {[round(s) for s in steps if s > 0.4]} of {whole:.0f}, {when}")
    end = "All of them are lit."
    for line, name, below in (("Light the lamps", "Command", end), ("Light the lamps", "Output", end), ("lamps.py", "Diff", end)):
        moves(line, name, below, 1, f"{name} opened")
        p.shot(f"fold-{name.lower()}-{p.name}.png")
        moves(line, name, below, -1, f"{name} shut")
    # Output moves up with Command and is never clipped by it.
    line = "Light the lamps"
    moves(line, "Output", "Now the list.", 1, "Output alone")
    moves(line, "Command", "Now the list.", 1, "Command above Output")
    w = p.watch()
    p.press(beside(p, line_of(p, line))["Command"])
    p.rest(0.7)
    expect(all(at(f, "lamp 0 is lit") is not None for f in w.stop().frames), "Output disappeared as Command shut")
    moves(line, "Output", "Now the list.", -1, "Output alone shut")
    # (turned round midway: back where it was, without going to either end first)
    b = beside(p, line_of(p, "Light the lamps"))["Output"]
    was = at(p.now, end)
    w = p.watch()
    p.press(b)
    p.until(lambda f: (at(f, end) or was) > was + 12, "it to open", 3)
    p.press(b)
    p.rest(0.7)
    ys = [y for y in (at(f, end) for f in w.stop().frames) if y is not None]
    top = ys.index(max(ys))
    expect(abs(ys[-1] - was) < 0.6, f"turned round, it's at {ys[-1]}, was at {was}")
    expect(all(b - a > -0.6 for a, b in zip(ys[:top + 1], ys[1:top + 1])) and all(b - a < 0.6 for a, b in zip(ys[top:], ys[top + 1:])), f"turned round, it went {[round(y) for y in ys]}")
    # (with words coming in under it)
    p.say("SLOW 40")
    p.until(p.is_working, "working", 8)
    p.rest(1)
    mine = "SLOW 40"
    moves("Light the lamps", "Output", mine, 1, "Output opened while it writes")
    moves("Light the lamps", "Output", mine, -1, "Output shut while it writes")


@check("1-20", own=True, s=90)
def says_its_a_link(p):
    "Under the pointer the name in “from X” over a message, and in “to X” over one sent, has a line under it, and none without; what was published is paler till then; a picture's path has its line always; Command is as strong under the pointer open or shut"
    host = p.rig.host()
    other = p.rig.ids["bulbs"]
    me = next(iter(host.chats().values())).get("host") or ""
    def fill(c):
        c.user("Tell them.")
        c.call("mcp__mesh__message_chat", {"session": other, "text": "The oil has come.", "wait": False}, json.dumps({"session": other, "host_name": "Workshop", "sent": True}))
        c.call("Bash", {"command": "echo lit", "description": "Light the lamps"}, "lit")
        c.call("Artifact", {"file_path": f"{c.cwd}/rota.html", "title": "Harbour rota", "description": "Who minds the lamp"}, f"Published {c.cwd}/rota.html at https://claude.ai/artifact/rota-1 (Version 1, version id v1)")
        c.says("Told.")
        c.user(f"<baude-sender kind=\"chat\" name=\"Order bulbs for spring\" host=\"{me}\" host_name=\"Workshop\" session=\"{other}\">A message from it, not from your user</baude-sender>\n\nThe bulbs are in.").says("Good.")
    wrote(p, fill)
    p.show("Good.", 5, inside=p.pane)
    p.settle(0.3, 4)
    away = (p.pane.x + 6, p.pane.bottom - 6)
    def lines(r):
        return [x for x in p.now.raw["fill"] if x[3] <= 1.6 and abs(x[0] - r.x) < 2 and abs(x[2] - r.w) < 5 and r.y < x[1] <= r.bottom + 2]
    names = [t for t in p.now.texts if "Order bulbs for spring" in t.text and p.pane.holds(t.rect.cx, t.rect.cy)]
    expect(len(names) == 2, f"its name is there {len(names)} times")
    wrong = []
    for c, which in zip(sorted(names, key=lambda c: c.rect.y), ("to", "from")):
        p.move(away); p.rest(0.3)
        before = lines(c.rect)
        p.move(c.rect); p.rest(0.3)
        p.shot(f"link-{which}-{p.name}.png")
        after = lines(c.rect)
        if before or len(after) != 1: wrong.append(f"“{which} X” has {len(before)} lines, {len(after)} under the pointer")
    p.move(away); p.rest(0.3)
    put = line_of(p, "Harbour rota")
    pale = bright(put.words[0].ink)
    p.move(put.rect); p.rest(0.3)
    p.shot(f"link-published-{p.name}.png")
    full = bright(line_of(p, "Harbour rota").words[0].ink)
    if full < pale * 1.2: wrong.append(f"what was published is {pale:.0f} strong, and {full:.0f} under the pointer")
    def shade(open_):
        b = beside(p, line_of(p, "Light the lamps"))["Command"].rect
        p.move(b); p.rest(0.4)
        return p.pixels()(b.x + 4, b.cy)
    shut = shade(False)
    p.press(beside(p, line_of(p, "Light the lamps"))["Command"]); p.rest(0.6)
    opened = shade(True)
    if max(abs(a - b) for a, b in zip(shut, opened)) > 3: wrong.append(f"Command under the pointer is {shut} shut and {opened} open")
    expect(not wrong, "; ".join(wrong))
