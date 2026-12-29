"""Rows of the ledger that had only been read in the code, shown in the running app. A row a check, or a few that are one thing."""
import contextlib, json, os, re, subprocess, time
from checks import *
import signal      # (after the star, which has checks/signal.py by that name once it's loaded)
from checks.left import head, in_list, menu
from checks.reading import through, line_of


def attic_lost(p):
    """Attic out of reach: of the app by the mesh, of a page by the server."""
    if isinstance(p, Web): p.rig.stop("dial-attic")
    else: p.rig.link("far", "cut")


def attic_back(p):
    if isinstance(p, Web):
        p.rig.start("dial-attic")
        p.rig.save()
    else: p.rig.link("far", "ok")


def under_box(p, f=None):
    """What's said in the line under the message box."""
    return [l for l in (f or p.now).lines if l.rect.y > p.box.rect.bottom - 1 and l.rect.x > p.edge]


def shade(ink):
    return [int(ink[i:i + 2], 16) for i in (0, 2, 4)]


def is_red(ink):
    r, g, b = shade(ink)
    return r > g + 40 and r > b + 40


def is_grey(ink):
    return max(shade(ink)) - min(shade(ink)) < 26


def new_chat(p):
    p.press(p.any("=New session", "New session"))
    p.until(lambda f: p.box.value == "" and f.field and f.field.name == "Message", "a new session with the keys in its box", 5)
    p.rest(0.4)


def names_rows(p, f=None):
    """The rows of the list over the box: each its words, left to right, by height."""
    rows = []
    for l in sorted((f or p.now).lines, key=lambda l: l.rect.x):
        if p.pane.y < l.rect.cy < p.box.rect.y and l.rect.x > p.edge - 40:
            row = next((r for r in rows if abs(r[0].rect.cy - l.rect.cy) < 6), None)
            row.append(l) if row else rows.append([l])
    return rows


def card_buttons(p, line, f=None):
    """The buttons on a call's own line."""
    return {c.value or c.name: c for c in (f or p.now).controls if c.role == "button" and abs(c.rect.cy - line.rect.cy) < 9 and p.pane.holds(c.rect.cx, c.rect.cy)}


@check("B-36", "B-134", "B-135", web=True)
def new_chat_bare(p):
    "A new session: an empty column with no words of welcome, the header its name, model, Auto and the default effort; the foot the host, the folder, $0.0000 and — of what the model holds"
    p.go_to("Fix the slow clock")
    new_chat(p)
    p.move((p.edge + 200, 400))
    p.settle(0.3, 5)
    said = [tidy(l.text) for l in p.read() if l.seen.meets(Rect(p.edge + 4, 60, p.now.size[0], p.box.rect.y - 70))]
    expect(not said, f"the empty chat says {said}")
    top = " ".join(tidy(l.text) for l in p.now.lines if l.rect.bottom <= 48 and l.rect.x > p.edge)
    if p.now.size[0] >= 1000:
        for w in ("New session", "Auto", "effort"):
            expect(w in top, f"no {w!r} in the header: {top!r}")
        expect(re.search(r"Opus|Sonnet|Fable|Haiku", top), f"no model in the header: {top!r}")
    low = " ".join(tidy(l.text) for l in under_box(p))
    expect("$0.0000" in low and re.search(r"— / [\d.]+[kM]", low), f"its foot says {low!r}")
    expect(re.search(r"\bWorkshop\b", low) and "~" in low, f"no host or folder in {low!r}")


@check("B-133", "B-132", "B-20", web=True, s=60)
def effort_noted(p):
    "Efforts are listed in the model's order with the one in force ticked; one picked reaches the agent and is said in one small grey line, one it's already on says nothing"
    p.mine()
    p.on_model("Opus 5.6")
    p.say(p.fresh("begin"))
    p.show("The short answer is", 12)
    p.done()
    top = Rect(p.edge, 0, 2000, 48)
    levels = ["Low effort", "Medium effort", "High effort", "Extra-high effort", "Max effort"]
    def listed(f):
        out = [(l.rect.y, tidy(l.text), l) for l in f.lines if tidy(l.text) in levels and l.rect.y > 48]
        return [(t, l) for _, t, l in sorted(out, key=lambda x: x[0])]
    def ticked(f):
        rows = listed(f)
        ticks = [t for t in f.texts if t.icon and "select" in t.icon or t.text.strip() == "✓"]
        return [n for n, l in rows if any(abs(t.rect.cy - l.rect.cy) < 6 and abs(t.rect.x - l.rect.x) < 260 for t in ticks)]
    p.press(p.any("=High effort", "=Medium effort", "=Low effort", inside=top))
    p.until(lambda f: len(listed(f)) >= 3, "the levels", 3)
    p.rest(0.3)
    order = [n for n, _ in listed(p.now)]
    expect(order == [n for n in levels if n in order], f"they're in the order {order}")
    was = next(n for n in levels if p.now.find("=" + n, inside=top))
    expect(ticked(p.now) == [was], f"ticked: {ticked(p.now)}, the header says {was}")
    to = "Low effort" if was != "Low effort" else "Medium effort"
    p.press(next(l for n, l in listed(p.now) if n == to))
    said = p.see(f"Thinking effort → {to}", 5, inside=p.pane)
    expect(is_grey(said.words[0].ink), f"it's said in {said.words[0].ink}")
    for _ in range(2):                          # the same again: nothing more is said
        p.press(p.see("=" + to, 3, inside=top))
        p.until(lambda f: len(listed(f)) >= 3, "the levels", 3)
        p.rest(0.3)
        expect(ticked(p.now) == [to], f"ticked: {ticked(p.now)}, picked was {to}")
        p.press(next(l for n, l in listed(p.now) if n == to))
        p.rest(0.6)
    n = p.now.words(p.pane).count("Thinking effort →")
    expect(n == 1, f"it's said {n} times")
    p.say(p.fresh("go on"))
    p.done()
    c = p.rig.host("workshop").chats()[p.rig.ids[p.key_of_chat]]
    expect(c.get("effort") == to.split()[0].lower(), f"the host has it at {c.get('effort')}")


@check("P938-1", "P937-1", web=True, s=110)
def named_plainly(p):
    "A Bot in the @ list and in ⌘K is in the weight of any other name, its dim line says where and when, never what kind of thing it is"
    p.mine()
    def look(at, which):
        rows = [r for r in at(p.now) if any(l.text.strip().startswith(which) for l in r)]
        expect(rows, f"no row of {which}")
        return rows[0]
    everywhere = lambda f: [[l for l in f.lines if abs(l.rect.cy - n.rect.cy) < 7 and l.rect.x >= n.rect.x - 1 and l.rect.right < n.rect.x + 700] for n in f.lines if n.rect.y > 90]
    for how in ("at", "search"):
        faces = {}
        for name, typed in (("Juniper", "Juni"), ("Repaint the hands", "Repaint")):
            if how == "at":
                p.press(p.box)
                p.type("@" + typed)
                at = lambda f: names_rows(p, f)
            else:
                p.key("cmd+k")
                p.see("out of", 6)
                p.type(typed)
                at = everywhere
            p.until(lambda f: any(any(l.text.strip().startswith(name) for l in r) for r in at(f)), f"{name} by the {how}", 6)
            p.settle(0.4, 5)
            row = look(at, name)
            faces[name] = next(l for l in row if l.text.strip().startswith(name)).words[-1].face     # (what was typed is lit in it, at its start)
            said = " ".join(tidy(l.text) for l in row)
            rest = said.replace(name, "", 1)
            expect(re.search(r"ago|just now|\d", rest), f"{name}'s row doesn't say when: {said!r}")
            expect(not re.search(r"\b(Bot|Chat|chat|Session)\b", rest), f"{name}'s row says its kind: {said!r}")
            p.key("esc")
            p.rest(0.2)
            if how == "at":
                p.key("cmd+a")
                p.key("backspace")
        expect(len(set(faces.values())) == 1, f"by the {how} the faces are {faces}")


@check("P784-1", web=True)
def bullets_undone(p):
    "A nested list pasted over a selection is bullets by depth and code left as it is; one undo gives the draft back exactly, one redo the list"
    p.mine()
    p.press(p.box)
    p.type("- one\n")
    p.key("tab")
    p.type("two\n\n\n")
    p.key("cmd+a"); p.key("cmd+c")
    whole = p.box.value
    expect("• one" in whole and "two" in whole and whole.split("\n")[1].strip()[0] != "•", f"the bullets aren't by depth: {whole!r}")
    p.key("cmd+a"); p.key("backspace")
    p.type("keep THIS here")
    p.key("home")
    for _ in range(5): p.key("right")
    for _ in range(4): p.key("shift+right")
    p.key("cmd+v")
    p.until(lambda f: "one" in p.box.value and "two" in p.box.value, "the list pasted", 3)
    pasted = p.box.value
    expect("THIS" not in pasted and pasted.startswith("keep ") and pasted.endswith(" here"), f"pasted over the selection it reads {pasted!r}")
    p.key("cmd+z")
    p.until(lambda f: p.box.value == "keep THIS here", f"the draft back by one undo", 2)
    p.key("cmd+shift+z")
    p.until(lambda f: p.box.value == pasted, "the list back by one redo", 2)


@check("P772-1", web=True, s=110)
def quote_typed(p):
    "A > typed at a line's start is a rule and never a sign, on every line of the quote; Backspace at its start takes the quote off and leaves the words"
    p.mine()
    p.press(p.box)
    p.type("> said once\n> and twice")
    p.rest(0.4)
    inside = lambda f: [l for l in f.lines if p.box.rect.meets(l.seen) and l.rect.x < p.box.rect.right - 60]
    expect(p.box.value.count("> ") == 2, f"the box has {p.box.value!r}")
    expect(any("said once" in l.text for l in inside(p.now)), "its words aren't in the box")
    expect(not any(">" in l.text and l.words[0].ink[6:] != "00" for l in inside(p.now)), f"the sign shows: {[l.text for l in inside(p.now)]}")
    quoted = next(l for l in inside(p.now) if "and twice" in l.text).rect
    rules = [f for f in p.now.raw["fill"] if 1 <= f[2] <= 5 and f[3] > 12 and f[0] < quoted.x and p.box.rect.holds(f[0] + 1, f[1] + f[3] / 2)]
    expect(rules, "there's no rule beside it")
    p.key("home")
    p.key("backspace")
    p.until(lambda f: p.box.value == "> said once\nand twice", f"the second line out of the quote (the box has {p.box.value!r})", 2)


@check("P111-1", web=True, s=110)
def slash_where_typed(p):
    "/ opens the commands at the start, after a space and on a new line; not inside a word, not in code, not pasted"
    p.mine()
    p.press(p.box)
    shown = lambda f: bool(f.find("/compact", kind="control"))
    def clear():
        p.key("esc") if shown(p.now) else None
        p.key("cmd+a"); p.key("backspace")
        p.until(lambda f: p.box.value == "", "an empty box", 2)
    for before in ("", "look ", "look\n"):
        p.type(before + "/")
        p.until(shown, f"the commands after {before!r}", 3)
        p.type("comp")
        p.until(lambda f: shown(f) and not f.find("/btw", kind="control"), "them narrowed", 3)
        clear()
    for before in ("src", "`a ", "```\nls "):
        p.type(before + "/")
        p.rest(0.7)
        expect(not shown(p.now), f"it opened after {before!r}")
        clear()
    p.type("/")
    p.key("esc")
    p.key("cmd+a"); p.key("cmd+x")
    p.until(lambda f: p.box.value == "", "it cut", 2)
    p.rest(0.3)
    p.key("cmd+v")
    p.until(lambda f: p.box.value == "/", "the sign pasted", 2)
    p.rest(0.7)
    expect(not shown(p.now), "it opened for one that was pasted")


@check("P290-1", web=True)
def tab_indents(p):
    "Tab and Shift+Tab move a list's item a level, its bullet another at each; a line of code four spaces; words that are no list stay as they are"
    p.mine()
    p.press(p.box)
    p.type("- one\ntwo")
    sign = lambda: p.box.value.split("\n")[1].strip()[0]
    first = sign()
    p.key("tab")
    p.until(lambda f: p.box.value.split("\n")[1].startswith("  ") and sign() != first, "the item a level in, with another bullet", 2)
    p.key("shift+tab")
    p.until(lambda f: p.box.value == "• one\n• two", "it back", 2)
    p.key("cmd+a"); p.key("backspace")
    p.type("```\nrun")
    p.key("tab")
    p.until(lambda f: "    run" in p.box.value, f"the code four spaces in (the box has {p.box.value!r})", 2)
    p.key("shift+tab")
    p.until(lambda f: "\nrun" in p.box.value, "it back", 2)


@check("P97-1", web=True, s=110)
def api_error_shown(p):
    "An API error is in the error's colour, API Error in bold before what it was, level with the calls' text; the same as it comes and when the chat's opened again"
    title = p.mine()
    p.say("TOOLS 1 FAIL")
    p.show("API Error", 12, inside=p.pane)
    p.done()
    p.rest(0.4)
    for when in ("as it came", "opened again"):
        lines = [l for l in p.read() if tidy(l.text).startswith("API Error")]
        expect(len(lines) == 1, f"{when} it's there {len(lines)} times")
        l = lines[0]
        first, last = l.words[0], l.words[-1]
        expect(is_red(first.ink) and is_red(last.ink), f"{when} it's in {first.ink} and {last.ink}")
        expect(first.face != last.face, f"{when} API Error is in the weight of the rest")
        expect("Overloaded" in p.now.words(p.pane), f"{when} it reads {l.text!r}")
        call = next(l for l in reversed(p.read()) if re.match(r"(Bash|Read|Edit|Grep|Write|Glob)\b", tidy(l.text)))
        expect(abs(call.rect.x - l.rect.x) < 1.5, f"{when} it starts at {l.rect.x:.0f}, the call's text at {call.rect.x:.0f}")
        if when == "as it came":
            p.go_to("Repaint the hands")
            p.go_to(title)


@check("P273-1", "P97-2", web=True, s=90)
def stopped_said_once(p):
    "A turn stopped as it writes ends in one dim line and no error, after an API error too, which stays; the same opened again"
    title = p.mine()
    p.say("FAIL")
    p.show("API Error", 12, inside=p.pane)
    p.done()
    p.say("SLOW 300")
    p.until(p.is_working, "working", 8)
    p.rest(1.2)
    p.press(p.box)
    p.key("esc")
    p.done(5)
    p.rest(0.6)
    for when in ("as it stopped", "opened again"):
        said = [l for l in p.read() if "nterrupted" in l.text]
        expect(len(said) == 1, f"{when} it's said {len(said)} times: {[l.text for l in said]}")
        expect(is_grey(said[0].words[0].ink), f"{when} it's in {said[0].words[0].ink}")
        words = p.now.words(p.pane)
        expect(words.count("API Error") == 1, f"{when} API Error is there {words.count('API Error')} times")
        expect("error_during" not in words and "ended with error" not in words and "aborted" not in words, f"{when} the stop is drawn as an error")
        if when == "as it stopped":
            p.go_to("Repaint the hands")
            p.go_to(title)


@check("P178-1", web=True)
def cut_call_marked(p):
    "A call that ran as the turn was stopped is marked in the error's colour and interrupted, with no line of its own beside; nothing in it turns"
    p.mine()
    p.say("STEPS 1 40")
    p.until(lambda f: any("Bash" in l.text for l in p.read(f)), "its command", 8)
    p.rest(0.8)
    p.press(p.box)
    p.key("esc")
    p.done(5)
    said = p.until(lambda f: next((l for l in p.read(f) if "interrupted" in l.text.lower()), None), "it said", 3)
    p.rest(0.6)
    expect(sum("interrupted" in l.text.lower() for l in p.read()) == 1, "it's said more than once")
    expect("Bash" in said.text or any("Bash" in l.text and abs(l.rect.cy - said.rect.cy) < 8 for l in p.read()), f"not on the call's line: {said.text!r}")
    expect(any(is_red(w.ink) for w in said.words if "nterrupted" in w.text), f"it's in {[w.ink for w in said.words]}")


@check("P264-1", "P234-1", web=True)
def cost_whole(p):
    "What a chat has cost stands whole under the box at every width of window, and no model's name or id does"
    p.mine()
    p.say(p.fresh("count it"))
    p.done()
    for w in (1300, 1000, 820, 700):
        p.resize(w, 760)
        p.settle(0.3, 5)
        low = [tidy(l.text) for l in under_box(p)]
        expect(any(re.fullmatch(r"\$\d+\.\d{4}", t) for t in low) or any(re.search(r"\$\d+\.\d{4}(?!…)", t) for t in low), f"{w} wide the foot says {low}")
        expect(not any(re.search(r"claude|opus|sonnet|haiku", t, re.I) for t in low), f"{w} wide it names the model: {low}")


@check("P207-1", "P218-1", web=True)
def revert_fades(p):
    "Revert comes in just left of a message as the pointer's on its row and goes as it leaves, by degrees, and can't be pressed once it's gone"
    p.mine()
    words = p.fresh("take it")
    p.say(words)
    p.show("The short answer is", 12)
    p.done()
    p.rest(0.4)
    away = (p.pane.x + 60, p.pane.y + 30)
    p.move(away)
    p.rest(0.5)
    b = p.bubble(words).rect
    near = Rect(b.x - 70, b.y - 10, 60, b.h + 20)
    sign = lambda f: next((t for t in f.texts if t.icon and near.holds(t.rect.cx, t.rect.cy) and t.ink[6:] != "00"), None)
    expect(not sign(p.now), "it's there with the pointer elsewhere")
    w = p.watch()
    p.move((b.cx, b.cy))
    p.until(sign, "Revert by the bubble", 2)
    p.rest(0.4)
    strong = [int(sign(f).ink[6:] or "ff", 16) for f in w.stop().frames if sign(f)]
    expect(strong == sorted(strong) and strong[-1] > 120, f"it came as {strong[:12]}")
    quick(any(0 < x < 250 for x in strong), f"it came at once: {strong[:12]}")
    w = p.watch()
    p.move(away)
    p.until(lambda f: not sign(f), "Revert gone", 2)
    gone = [int(sign(f).ink[6:] or "ff", 16) for f in w.stop().frames if sign(f)]
    quick(any(0 < x < 250 for x in gone), f"it went at once: {gone[:12]}")
    p.move((near.cx, b.cy + 300 if b.cy + 300 < p.box.rect.y else p.pane.y + 30))
    expect(not p.now.find("Revert", kind="control", inside=near) or not sign(p.now), "it can be pressed unseen")


@check("B-126", "B-127", "B-128", web=True, s=60)
def find_bar(p):
    "⌘F takes the marked words, shades what it finds, the one it's at stronger; counts, says No matches, steps round, tells what each button does, and its × shuts it as Escape does"
    p.go_to("Repaint the hands")
    line = next(l for l in reversed(p.read()) if l.text.startswith("The time should") and l.seen.h > l.rect.h - 1)
    word = next(w for w in line.words if "should" in w.text)
    p.drag((word.rect.x + 1, line.rect.cy), (word.rect.right - 1, line.rect.cy))
    p.rest(0.2)
    p.key("cmd+c")
    p.rest(0.2)
    marked = tidy(p.copied())
    expect(marked, "a word drawn over isn't marked")
    p.key("cmd+f")
    bar = p.until(lambda f: f.field if f.field and f.field.rect.y < 110 else None, "the bar with the keys", 3)
    expect(tidy(bar.value) == marked, f"it opened with {bar.value!r}, marked was {marked!r}")
    p.key("cmd+a")
    p.key("backspace")
    p.see("Find in chat", 2)
    p.type("the")
    count = lambda f: next((re.fullmatch(r"(\d+) of (\d+)\+?", tidy(l.text)) for l in f.lines if re.fullmatch(r"(\d+) of (\d+)\+?", tidy(l.text))), None)
    m = p.until(count, "how many", 4)
    p.settle(0.4, 5)
    marks = lambda f: [x for x in f.raw["fill"] if p.pane.holds(x[0] + x[2] / 2, x[1] + x[3] / 2) and x[1] > 90 and 10 < x[2] < 40 and 10 < x[3] < 30]
    kinds = {x[8] for x in marks(p.now)}
    expect(len(marks(p.now)) > 1 and len(kinds) > 1, f"the matches are shaded {kinds}")
    at, of = map(int, count(p.now).groups())
    for _ in range(of - at + 1):
        p.key("enter")
    p.until(lambda f: count(f) and count(f).group(1) == "1", "it back at the first", 3)
    for name in ("Previous match (Shift+Enter)", "Next match (Enter)"):
        p.move((p.pane.cx, p.pane.cy))
        p.move(p.need(name.split(" (")[0], kind="control"))
        p.see(name, 3, kind="text")
    p.press("Find in chat", role="field")
    p.key("cmd+a")
    p.type("zzqx")
    p.see("No matches", 5)
    p.press("Close", kind="control", inside=Rect(p.edge, 48, 2000, 60))
    p.until(lambda f: not f.find("Find in chat", role="field"), "the bar shut", 2)
    p.type("on")
    p.until(lambda f: p.box.value.endswith("on"), "the keys in the message box", 2)


# ------------------------------------------------------------------ the list, its menus and dialogs --

def items_of(p, f=None):
    """The open row menu's words, top to bottom, with where they are."""
    f = f or p.now
    at = f.find("=Move to Trash", kind="text") or f.find("=Archive", kind="text")
    return [(tidy(l.text), l) for l in sorted(f.lines, key=lambda l: l.rect.y) if abs(l.rect.x - at.rect.x) < 2 and len(tidy(l.text)) > 1] if at else []


def dimmer(a, b, ground):
    far = lambda l: sum(abs(x - y) for x, y in zip(shade(l.words[0].ink), shade(ground))) * int(l.words[0].ink[6:] or "ff", 16) / 255
    return far(a) < far(b) * 0.75


def lists_folder(p, on="Folder"):
    p.press("All groups", inside=head(p))
    p.press(p.see("=" + on, 2, kind="text"))
    p.rest(0.4)


@check("B-113", "B-114", web=True, s=60)
def rename_asks(p):
    "Rename asks under Rename session with the name in its box; blank or the same changes nothing, Escape and Cancel neither, spaces are tidied and 80 letters kept; a Bot's is Rename Bot"
    title = p.spare()
    p.go(title)
    def asked(name, heading):
        menu(p, name)
        if heading == "Rename Bot":
            p.move(p.see("=Edit", 2, kind="text"))
        p.press(p.see("=Rename", 2, kind="text"))
        p.until(lambda f: f.field and f.field.value == name, "its name in a box with the keys", 3)
        p.see("=" + heading, 2, kind="text")
    title_now = lambda: next(c for h in ("workshop", "attic") for i, c in p.rig.host(h).chats().items() if i == p.rig.ids[p.key_of_chat])["title"]
    for typed, end in (("", "enter"), ("   ", "enter"), (f"  {title} ", "enter"), ("Another name", "esc"), ("Another name", "Cancel")):
        asked(title, "Rename session")
        p.key("cmd+a")
        p.key("backspace")
        p.type(typed)
        if end == "Cancel":
            p.press("=Cancel", kind="control")
        else:
            p.key(end)
        p.rest(0.5)
        if p.now.find("=Rename session", kind="text"):          # (a blank one may leave it open)
            p.key("esc")
            p.gone("=Rename session", 2, kind="text")
        expect(title_now() == title and in_list(p, title), f"{typed!r} by {end} made it {title_now()!r}")
    asked(title, "Rename session")
    long = "Lamps  and   " + "wicks " * 20
    p.key("cmd+a")
    p.type(long)
    p.press("=Rename", kind="control")
    want = " ".join(long.split())[:80]
    end = time.time() + 5
    while title_now().strip() != want.strip() and time.time() < end:
        p.rest(0.1)
    expect(title_now().strip() == want.strip(), f"it's {title_now()!r}")
    asked("Sorrel", "Rename Bot")
    p.key("esc")


@check("B-115", web=True)
def trash_asks(p):
    "Move to Trash names the chat, a Bot by its name, and where it goes: the trash of the host it's on; Cancel has Enter, and leaves it"
    p.row("Willow")
    for name, host in ((p.spare(), "Workshop"), ("Sorrel", "Workshop"), ("Willow", "Attic")):
        menu(p, name)
        p.press(p.see("=Move to Trash", 2, kind="text"))
        p.show(f"Move “{name}” to the trash?", 3)
        said = p.now.all
        expect(f"moved to the trash on {host}" in said or host == "Workshop" and "moved to your trash" in said, f"for {name} it says {said[said.find('Move “'):][:200]!r}")
        p.key("enter")
        p.gone("=Cancel", 2)
        expect(in_list(p, name), f"{name} is gone")


@check("P840-1", web=True)
def promote_words(p):
    "Making a chat a Bot is Promote in the menu, over the dialog and on its button; Make Bot is nowhere"
    title = p.spare()
    menu(p, title)
    expect("Make Bot" not in p.now.all, "the menu says Make Bot")
    p.press(p.see("=Promote", 2, kind="text"))
    p.until(lambda f: f.field, "the name's box", 3)
    p.rest(0.3)
    there = [l for l in p.now.lines if tidy(l.text) == "Promote" and l.seen.h > 4]
    expect(len(there) >= 2 and p.now.find("=Promote", role="button"), f"Promote is there {len(there)} times")
    expect("Make Bot" not in p.now.all, "the dialog says Make Bot")
    p.key("esc")
    p.until(lambda f: not f.find("=Promote", role="button"), "the dialog gone", 2)
    expect(in_list(p, title), "Escape made it one")


@check("P874-1", "P591-1", own=True, web=True, s=80)
def bots_items(p):
    "A working Bot's menu has Rotate and Archive, dim, and they do nothing; Stop is there; a finished chat of a Bot's has Persist just before Archive"
    p.go("Sorrel")
    p.press(p.box)
    p.type("SLOW 400")
    p.key("cmd+enter")
    p.until(p.is_working, "working", 8)
    menu(p, "Sorrel")
    p.rest(0.3)
    f = p.now
    now = dict(items_of(p, f))
    for n in ("Rotate", "Archive", "Stop", "New session"):
        expect(n in now, f"no {n} among {list(now)}")
    ground = f.fill(now["Archive"].rect.x - 3, now["Archive"].rect.cy)
    for n in ("Rotate", "Archive"):
        expect(dimmer(now[n], now["New session"], ground), f"{n} isn't dim")
    p.press((now["Archive"].rect.cx, now["Archive"].rect.cy))
    p.rest(0.6)
    p.key("esc")
    expect(in_list(p, "Sorrel") and p.is_working(), "Archive did something")
    p.press(p.box)
    p.key("esc")
    p.done()
    p.rest(1)
    words = p.fresh("errand")
    p.press(p.box)
    p.type('TOOL mesh start_session ' + json.dumps({"prompt": f"{words} please"}))
    p.key("cmd+enter")
    one = lambda: next((c for c in p.rig.host("workshop").chats().values() if c.get("spawned_by") and c.get("bot_child_archive_at") and words in json.dumps(c, ensure_ascii=False)), None)
    p.until(lambda f: one(), "the chat it started, done", 40)
    p.move((p.edge + 200, 300))
    name = tidy(p.until(lambda f: f.find(words, kind="text", inside=p.side), "its row", 6).text)
    # (the host has it done a moment before the list does)
    for _ in range(4):
        menu(p, name)
        p.rest(0.3)
        order = [n for n, _ in items_of(p)]
        if "Persist" in order: break
        p.key("esc")
        p.rest(1)
    expect("Persist" in order and order.index("Persist") + 1 == order.index("Archive"), f"its menu has {order}")
    p.key("esc")


@check("P856-1", own=True, web=True, s=90)
def picked_together(p):
    "Chats picked with ⌘ and Shift stay lit as the list changes; their menu archives or trashes all, asking first, or cuts them, shown cut, to paste under a Bot"
    p.go_to("Repaint the hands")
    away = lambda: p.move((p.edge + 300, 300))
    a, b, c, d = "Tide tables for March", "Spare wicks, part 2", "Spare wicks, part 3", "The gate squeaks"
    p.press(p.row(a), mods="cmd")
    p.press(p.row(b), mods="cmd")
    away()
    p.row(a)
    p.until(lambda f: p.lit(a, f), f"{a} lit", 2)
    p.say("WORK 2")                             # the list drawn anew meanwhile
    p.done(15)
    p.row(a); away()
    p.until(lambda f: p.lit(a, f), f"{a} still lit", 2)
    p.right(p.row(b))
    for n in ("Archive 2 Chats", "Move 2 Chats to Trash", "=Cut"):
        p.see(n, 2, kind="text")
    ink = in_list(p, b).words[0].ink
    p.press("=Cut", kind="text")
    p.rest(0.4)
    p.row(b); away()
    p.until(lambda f: in_list(p, b, f) and in_list(p, b, f).words[0].ink != ink, "it shown cut", 3)
    p.right(p.row("Sorrel"))
    p.press(p.see("Paste 2 Chats Here", 2, kind="text"))
    ids = {x["title"]: x for x in p.rig.host("workshop").chats().values()}
    def under():
        now = {x["title"]: x for x in p.rig.host("workshop").chats().values()}
        return all((now[n].get("bot_of") or {}).get("name") == "Sorrel" or now[n].get("spawned_by") == next(i for i, x in p.rig.host("workshop").chats().items() if (x.get("bot") or {}).get("name") == "Sorrel") for n in (a, b))
    p.until(lambda f: under(), "both under Sorrel at the host", 6)
    # a stretch by Shift: from one to another, those between too
    p.press(p.row(c), mods="cmd")
    p.press(p.row(d), mods="cmd")
    p.right(p.row(d))
    p.press(p.see("Move 2 Chats to Trash", 2, kind="text"))
    p.see("Move 2 chats to the Trash?", 2)
    p.key("enter")
    p.gone("Move 2 chats to the Trash?", 2)
    expect(all(n in ids and n in {x["title"] for x in p.rig.host("workshop").chats().values()} for n in (c, d)), "Enter trashed them")
    p.right(p.row(d))
    p.press(p.see("Move 2 Chats to Trash", 2, kind="text"))
    p.see("Move 2 chats to the Trash?", 2)
    p.press(p.now.find("Trash", role="button", last=True))
    p.until(lambda f: not {c, d} & {x["title"] for x in p.rig.host("workshop").chats().values()}, "both trashed", 6)


@check("P786-1", web=True, s=110)
def menus_letters(p):
    "Every right-click menu has a letter for each item that can be picked, none twice in it, a submenu its own; pressed alone it picks"
    title = p.spare()
    def letters(f, near):
        return [tidy(l.text) for l in f.lines if len(tidy(l.text)) == 1 and tidy(l.text).isalpha() and near.x < l.rect.x < near.x + 330 and near.y - 300 < l.rect.y < near.y + 500 and l.rect.x > near.right]
    menu(p, title)
    p.rest(0.3)
    rows = items_of(p)
    keys = letters(p.now, rows[0][1].rect)
    # (one that opens another menu has its arrow there: its letter's M, so Move to Trash has the T)
    plain = [n for n, _ in rows if n != "Move to Group"]
    expect(len(keys) == len(plain) and len(set(keys)) == len(keys) and "M" not in keys, f"{plain} have {keys}")
    p.type("m")
    p.see("No Group", 3, kind="text")
    p.key("esc")
    p.rest(0.3)
    if not p.now.find("=Archive", kind="text"):
        menu(p, title)
    p.type(keys[plain.index("Move to Trash")].lower())
    p.see("to the trash?", 3)
    p.key("esc")
    p.go_to(title)
    words = next(l for l in p.read() if len(l.text) > 20 and l.seen.h > l.rect.h - 1)
    p.right(words)
    p.see("=Select All", 2, kind="text")
    p.rest(0.3)
    at = p.now.find("=Select All", kind="text").rect
    keys = letters(p.now, at)
    expect(keys == ["S"], f"the chat's own menu, with nothing marked, has {keys}")
    p.key("esc")


@check("P780-1", web=True)
def search_shades(p):
    "What's searched for is shaded in each name it's in, in the tint of the find bar's, only while it's searched for; a long name fades out with no …"
    p.press(p.see("Search sessions", inside=head(p)))
    p.type("bulbs")
    p.until(lambda f: in_list(p, "Order bulbs for spring", f), "the one with it", 3)
    p.settle(0.3, 5)
    p.move((p.edge + 300, 300))
    p.rest(0.2)
    def marks(f, l):
        return [x for x in f.raw["fill"] if x[0] >= l.rect.x - 3 and x[0] + x[2] <= l.rect.right + 6 and abs(x[1] + x[3] / 2 - l.rect.cy) < 6 and x[2] < l.rect.w * 0.6]
    row = in_list(p, "Order bulbs for spring")
    m = marks(p.now, row)
    expect(len(m) == 1, f"{len(m)} shades in its name")
    n = len("Order ") / len(row.text) * row.rect.w
    expect(abs(m[0][0] - row.rect.x - n) < 14 and 15 < m[0][2] < 50, f"the shade is at {m[0][0] - row.rect.x:.0f}, {m[0][2]:.0f} wide; the word about {n:.0f} in")
    listed = [tidy(l.text) for l in p.now.lines if p.side.holds(l.seen.x + 2, l.seen.cy) and len(l.text) > 5]
    expect(not any("…" in t for t in listed), f"names are cut with …: {listed}")
    p.key("esc")
    p.row("Order bulbs for spring")
    p.settle(0.3, 5)
    expect(not marks(p.now, in_list(p, "Order bulbs for spring")), "it's still shaded")


@check("P144-1", "P561-1", "P310-2", web=True)
def list_by_folder(p):
    "By folder: Inbox over the search, the Bots first with no heading, each folder's heading over its chats and folding them, and a row is only its name"
    p.see("Juniper", 6, inside=p.side)
    while p._turned(p.side, -20000): pass
    p.settle(0.3, 5)
    inbox, search = p.see("=Inbox", inside=head(p)), p.see("Search sessions", inside=head(p))
    expect(inbox.rect.cy < search.rect.cy, "the Inbox is under the search")
    rows = sorted((l for l in p.now.lines if p.side.holds(l.seen.x + 2, l.seen.cy) and len(tidy(l.text)) > 1), key=lambda l: l.rect.y)
    expect(tidy(rows[0].text) in ("Willow", "Juniper", "Sorrel", "Bracken"), f"the list begins with {tidy(rows[0].text)!r}")
    expect(not p.now.find("=Bots", kind="text", inside=p.side), "the Bots have a heading")
    row = p.row("Repaint the hands")
    beside = [tidy(l.text) for l in p.now.lines if p.side.holds(l.seen.x + 2, l.seen.cy) and abs(l.rect.cy - row.rect.cy) < 6]
    expect(beside == ["Repaint the hands"], f"its row says {beside}")
    folder = max((l for l in p.now.lines if p.side.holds(l.seen.x + 2, l.seen.cy) and tidy(l.text) in ("clock", "clock on Workshop") and l.rect.y < row.rect.y), key=lambda l: l.rect.y, default=None)
    expect(folder, "no heading clock over it")
    p.move((folder.rect.cx, folder.rect.cy))
    p.rest(0.3)
    p.press(p.see("Collapse " + tidy(folder.text), 2, kind="control"))
    p.until(lambda f: not in_list(p, "Repaint the hands", f), "its chats folded away", 3)
    p.press(p.see("Expand " + tidy(folder.text), 2, kind="control"))
    p.until(lambda f: in_list(p, "Repaint the hands", f), "them back", 2)


@check("P654-1", web=True)
def cut_waits(p):
    "A chat its host's restart cut off has the dot of one that waits, as the one that asks has; one with nothing going on has none"
    p.press(p.see("Search sessions", inside=head(p)))
    def dot(title):
        p.key("cmd+a")
        p.type(title)
        p.until(lambda f: in_list(p, title, f), title, 4)
        p.settle(0.2, 3) if title != "May I list the files?" else p.rest(0.4)
        row = in_list(p, title).rect
        return [t.ink[:6] for t in p.now.texts if t.icon == "dot" and p.side.holds(t.rect.cx, t.rect.cy) and abs(t.rect.cy - row.cy) < 8]
    asks, cut, idle = dot("May I list the files?"), dot("Cut off as the host stopped"), dot("Repaint the hands")
    expect(cut and cut == asks, f"its dot is {cut}, that of one that asks {asks}")
    expect(not idle, f"an idle chat has {idle}")
    r, g, b = shade(cut[0])
    expect(r > b + 50 and g > b + 20, f"it's {cut[0]}: not amber")


@check("P146-5", "P146-6", "P655-1", "B-39", own=True, web=True, s=110)
def groups_made(p):
    "New Group in the groups' list makes one that's listed empty; what's picked there is as it was after a restart; renamed its chats go with it, deleted they're in none; Desktop has no menu"
    a, b = p.fresh("shelf"), p.fresh("rack")
    title = p.spare()
    p.press("All groups", inside=head(p))
    end = p.see("=Group by", 2, kind="text")
    p.scroll((end.rect.cx, end.rect.cy), 600)
    p.press(p.see("New Group", 2, kind="text"))
    p.until(lambda f: f.field and f.find("Create", kind="control"), "a box for its name", 2)
    p.type(f"  {a} ")
    p.key("enter")
    p.gone("=Create", 2)
    def alone(name):
        p.press(p.any("=All groups", "Groups (", inside=head(p)))
        p.see("Search groups", 2)
        p.type(name)
        return p.until(lambda f: next((l for l in reversed(f.lines) if tidy(l.text) == name and not (f.field and f.field.rect.holds(l.rect.cx, l.rect.cy)) and l.rect.y > 60), None), f"{name} listed", 3)
    p.press(alone(a))
    p.see("Groups (1)", 2, inside=head(p))
    p.key("esc")
    p.rest(1)
    p.again()
    p.see("Groups (1)", 10, inside=head(p))
    expect(not in_list(p, "Willow"), "the others are listed after a restart")
    p.press(alone(a))                           # let go of it
    p.see("All groups", 2, inside=head(p))
    p.key("esc")
    menu(p, title)
    p.move(p.see("Move to Group", kind="text"))
    p.see("No Group", 3, kind="text")
    p.press(p.until(lambda f: next((l for l in reversed(f.lines) if tidy(l.text) == a), None), "the empty group there", 3))
    p.rest(0.4)
    p.right(alone(a))
    p.press(p.see("Rename Group", 2, kind="text"))
    p.until(lambda f: f.field and f.field.value == a, "its name in a box", 2)
    p.key("cmd+a")
    p.type(b)
    p.key("enter")
    p.rest(0.5)
    p.press(alone(b))
    p.until(lambda f: in_list(p, title, f), "its chat under the new name", 3)
    p.right(alone(b))
    p.press(p.see("Delete Group", 2, kind="text"))
    p.until(lambda f: f.has(f"Group “{b}” deleted"), "that it's deleted", 3)


@check("B-138", web=True)
def group_joined(p):
    "New Group from a chat's Move to Group puts that chat in it; a name that's there already is that group, not a second one"
    a, b, name = p.spare(), p.spare(), p.fresh("crate")
    for title in (a, b):
        menu(p, title)
        p.move(p.see("Move to Group", kind="text"))
        p.press(p.see("New Group", 2, kind="text"))
        p.until(lambda f: f.field and f.find("Create", kind="control"), "a box for its name", 2)
        p.type(name)
        p.press("Create", kind="control")
        p.gone("=Create", 2)
        p.rest(0.3)
    p.press("All groups", inside=head(p))
    p.see("Search groups", 2)
    p.type(name)
    p.rest(0.5)
    there = [l for l in p.now.lines if tidy(l.text) == name and not (p.now.field and p.now.field.rect.holds(l.rect.cx, l.rect.cy))]
    expect(len(there) == 1, f"it's listed {len(there)} times")
    p.press(there[0])
    p.until(lambda f: in_list(p, a, f) and in_list(p, b, f), "both chats in it", 4)


@check("P845-1", own=True, web=True, s=60)
def meta_page(p):
    "Meta is under the Inbox and opens over the chat, by Ctrl+M too, its name in the header; Rotate at its foot starts anew and keeps the old conversation; there's no Copy and no Clear"
    p.go_to("Repaint the hands")
    y = lambda n: p.see("=" + n, 3, kind="text", inside=head(p)).rect.cy
    expect(0 < y("Meta") - y("Inbox") < 45, "it isn't right under the Inbox")
    p.key("ctrl+m")
    p.until(lambda f: any(tidy(l.text) == "Meta" and l.rect.bottom <= 48 and l.rect.x > p.edge for l in f.lines), "Meta over the page", 4)
    foot = lambda f: Rect(p.edge, f.size[1] - 60, 2000, 60)
    p.until(lambda f: f.find("=Rotate", inside=foot(f)), "Rotate at its foot", 4)
    low = p.now.words(foot(p.now))
    expect("Copy" not in low and "Clear" not in low, f"its foot has {low!r}")
    words = p.fresh("how is the wick")
    p.type(words)
    p.key("cmd+enter")
    p.show("The short answer is", 15)
    p.until(lambda f: not p.is_working(f), "the turn's end", 12)
    kept = lambda: [f for f in p.rig.root.rglob("*.jsonl") if words in f.read_text(errors="replace")]
    had = kept()
    p.press("=Rotate", kind="control")
    p.lack(words, 4)
    p.rest(0.5)
    expect(had and kept(), "the old conversation isn't kept")
    p.key("ctrl+m")
    p.chat_shown("Repaint the hands", 4, "the chat it was over")


@check("P827-1", web=True, s=110)
def chat_alone(p):
    "☰ has Maximise the Chat under the chat's own items: it slides both bars away, and again brings back just what was there"
    p.go_to("Repaint the hands")
    p.key("ctrl+opt+b")
    p.see("Processes", 4)
    p.settle(0.4, 5)
    was = p.pane, p.now.size[0]
    def item():
        p.press(p.any("=Menu", "Main menu"))
        p.see("Open in Record", 3)
        p.rest(0.2)
        p.press(p.see("Maximise", 2, kind="text"))
    w = p.watch()
    item()
    p.until(lambda f: any(c.name == "Message" and c.rect.w > was[1] - 160 for c in f.controls) and not f.find("New session", kind="text") and not f.find("Processes"), "the chat alone", 3)
    p.settle(0.4, 5)
    wide = {round(c.rect.w) for f in w.stop().frames for c in f.controls if c.role == "field" and c.name == "Message"}
    quick(len(wide) > 2, f"it didn't slide: the box was {sorted(wide)} wide")
    item()
    p.until(lambda f: f.find("New session", kind="text") and f.find("Processes"), "both bars back", 3)
    p.settle(0.4, 5)
    now = p.pane
    expect(abs(now.x - was[0].x) < 1.5 and abs(now.right - was[0].right) < 1.5, f"it was {was[0]}, it's {now}")


@check("P730-1", "P418-1", web=True)
def menu_sections(p):
    "☰'s first section is the chat's: Open in Record with no …, Copy Transcript for an Issue, Read-only; then how it's looked at, the views on a host, and the app's own; a rule between each"
    p.go_to("Repaint the hands")
    p.resize(1100, 1000)
    p.press(p.any("=Menu", "Main menu"))
    at = p.see("Open in Record", 3, kind="text")
    p.settle(0.3, 5)
    expect(tidy(at.text) == "Open in Record", f"it reads {at.text!r}")
    y = {}
    for n in ("Open in Record", "Copy Transcript for an Issue", "Read-only session", "Maximise", "Full-width text", "Kubernetes", "Docker", "Databases", "Terminal", "Browser", "Settings", "Changelog", "Mesh", "Send Feedback", "Ongoing Feedback"):
        l = next((l for l in p.now.lines if tidy(l.text).startswith(n) and l.rect.x > at.rect.x - 30 and l.rect.y > 48), None)
        expect(l, f"no {n}")
        y[n] = l.rect.cy
    order = sorted(y, key=y.get)
    expect(order == list(y), f"they're in the order {order}")
    rules = sorted(f[1] for f in p.now.raw["fill"] if f[3] <= 1.5 and f[2] > 150 and f[0] > at.rect.x - 40)
    between = lambda a, b: any(y[a] < r < y[b] for r in rules)
    expect(between("Read-only session", "Maximise") and between("Browser", "Settings") and between("Full-width text", "Kubernetes"), f"the rules are at {rules}, the items at {y}")
    expect(not between("Open in Record", "Read-only session"), "a rule goes through the chat's own")
    p.key("esc")


@check("P387-1", web=True)
def row_tips(p):
    "A row's tip has the chat's name, its folder and its host; a Bot's is its name, never what was first said to it"
    p.rest(0.5)
    for name, more in (("Mend the attic window", ("clock", "On Attic")), ("Willow", ("On Attic",)), ("Repaint the hands", ("clock", "On Workshop"))):
        r = p.row(name)
        p.move((p.edge + 300, 300))
        p.rest(0.4)
        p.move((r.seen.x + 30, r.seen.cy))
        tip = p.until(lambda f: next((l for l in f.lines if (tidy(l.text) == more[-1] if "On" in more[-1] else more[-1] in l.text and "/" in l.text)), None), f"{name}'s tip", 4)
        near = p.now.words(Rect(tip.rect.x - 4, tip.rect.y - 60, 400, 120))
        for m in (name, *more):
            expect(m in near, f"the tip on {name} says {near!r}, not {m!r}")
        p.move((p.edge + 300, 300))
        p.rest(0.3)


# --------------------------------------------------------------------------- the chat and its calls --

def unfold(p, pane):
    """Opens the folded runs in sight."""
    for _ in range(6):
        fold = next((l for l in p.read(inside=pane) if re.match(r"\d+ tool calls", tidy(l.text)) and pane.holds(l.seen.cx, l.seen.cy) and l.seen.h > l.rect.h - 1 and (tidy(l.text), round(l.rect.x)) not in unfold.been), None)
        if not fold:
            return
        unfold.been.add((tidy(fold.text), round(fold.rect.x)))
        p.press((fold.rect.x + 8, fold.rect.cy))
        p.rest(0.4)


@check("B-6", web=True, s=60)
def asked_in_its_card(p):
    "In Manual a call that asks does so in its own card, Allow, Always allow and Deny in it: a command with what it'd run, an edit with its change, an app's tool by its name and never mcp__; no second question under the chat"
    p.mine()
    for cue, asked, shows in (("ASK", "Bash", "ls -la"), ("ASKEDIT", "Edit", None), ("ASKMCP", None, None)):
        p.say(cue)
        b = p.see("=Allow", 10, inside=p.pane)
        p.see("=Deny", 1, inside=p.pane)
        p.rest(0.4)
        no = p.now.find("=Deny", inside=p.pane, last=True)
        always = p.now.find("Always allow", inside=p.pane, last=True)
        expect(b.rect.x < always.rect.x < no.rect.x and abs(b.rect.cy - no.rect.cy) < 3, f"they're at {b.rect}, {always.rect}, {no.rect}")
        said = p.now.words(p.pane)
        expect("mcp__" not in said, "a tool goes by its raw name")
        expect(sum(tidy(l.text) == "Allow" for l in p.read()) == 1, "it's asked twice")
        if asked:
            head_ = next((l for l in reversed(p.read()) if tidy(l.text).startswith(asked)), None)
            expect(head_ and 0 < b.rect.y - head_.rect.y < 400, f"no {asked} card over its buttons")
        if shows:
            p.show(shows, 2, inside=p.pane)
        if cue == "ASKEDIT":
            card = next(l for l in reversed(p.read()) if tidy(l.text).startswith("Edit"))
            expect("Diff" in card_buttons(p, card), f"the edit's card has {list(card_buttons(p, card))}")
        p.press(p.now.find("=Allow", inside=p.pane, last=True))
        p.gone("=Allow", 5, inside=p.pane)
        p.done()


@check("B-5", "P106-1", "P126-1", "P603-1", web=True, s=100)
def cards_buttons(p):
    "Each kind of call has just the buttons it needs: Command and Output for a command, Diff for an edit and MultiEdit, no Output for one that only says it worked, nor for a Skill that only says it launched; a failed one has Error; a run's line counts them and those that failed"
    p.go_to("One of every tool")
    pane, has, heads = p.pane, {}, set()
    unfold.been = set()
    names = ("Bash", "Edit", "MultiEdit", "Write", "Skill", "Grep", "WebSearch", "Read")
    for f in through(p, 60):
        unfold(p, pane)
        for l in p.read(inside=pane):
            t = tidy(l.text)
            if re.match(r"\d+ tool calls", t):
                heads.add(t)
            for n in names:
                if re.match(rf"{n}\b", t) and l.rect.x < pane.x + 60:
                    has.setdefault(n, set()).add(tuple(sorted(k for k in card_buttons(p, l) if k)))
    kinds = lambda n: {b for v in has.get(n, ()) for b in v}
    expect({"Command", "Output"} <= kinds("Bash"), f"Bash has {has.get('Bash')}")
    for n in ("Edit", "MultiEdit"):
        expect("Diff" in kinds(n) and "Input" not in kinds(n), f"{n} has {has.get(n)}")
    # those that failed, found by the words over them
    p.key("cmd+f")
    p.type("all of them failing")
    over = p.until(lambda f: next((l for l in p.read(f) if "all of them failing" in l.text and l.seen.h > l.rect.h - 1), None), "the words over the failed calls", 10)
    p.key("esc")
    p.settle(0.4, 5)
    over = next(l for l in p.read() if "all of them failing" in l.text)
    fold = min((l for l in p.read() if re.match(r"\d+ tool calls", tidy(l.text)) and l.rect.y > over.rect.y), key=lambda l: l.rect.y)
    heads.add(tidy(fold.text))
    failed = {}
    if not any(re.match(r"(MultiEdit|NotebookEdit)\b", tidy(l.text)) and l.rect.y > fold.rect.y for l in p.read()):
        p.press((fold.rect.x + 8, fold.rect.cy))
    for _ in range(12):
        p.settle(0.2, 3)
        for l in p.read():
            for n in ("MultiEdit", "Skill"):
                if re.match(rf"{n}\b", tidy(l.text)) and l.seen.h > l.rect.h - 1: failed.setdefault(n, set(k for k in card_buttons(p, l) if k))
        if len(failed) == 2: break
        p.scroll(pane, 300)
    expect(len(failed) == 2 and all("Error" in v and "Output" not in v for v in failed.values()), f"the failed ones have {failed}")
    expect(any("failed" in h for h in heads) and any("failed" not in h for h in heads), f"the runs' lines: {heads}")


@check("P106-1", "P126-1", "P603-1", web=True)
def nothing_to_say(p):
    "An edit that only worked has Diff and no Output, and its open diff doesn't say the path again; pressed again it shuts"
    p.mine()
    p.say("ASKEDIT")
    p.press(p.see("=Allow", 10, inside=p.pane))
    p.show("Done, one file.", 8)
    p.done()
    p.rest(0.4)
    card = next(l for l in reversed(p.read()) if tidy(l.text).startswith("Edit"))
    b = card_buttons(p, card)
    expect("Diff" in b and "Output" not in b, f"its card has {list(b)}")
    path = next(w for w in re.findall(r"\S+\.py", " ".join(l.text for l in p.read() if abs(l.rect.cy - card.rect.cy) < 9)))
    count = lambda: p.now.words(p.pane).count(path)
    was = count()
    p.press(b["Diff"])
    p.rest(0.4)
    p.scroll(p.pane, 400)
    p.until(lambda f: f.has("return time.time()", p.pane), "its change", 3)
    expect(count() <= was, "the path is said again over the change")


@check("P103-1", web=True)
def toggle_stays(p):
    "A card's button or a run's arrow pressed at the chat's end stays under the pointer in every frame, what opens going down from it; scrolled back to the end the chat follows again"
    p.mine()
    p.say("TOOLS 8")
    p.done(20)
    p.rest(0.6)
    run = lambda f: next((l for l in reversed(p.read(f)) if tidy(l.text).startswith("8 tool calls")), None)
    line = p.until(run, "the run of eight", 5)
    def holds(at, find, what):
        w = p.watch()
        p.press(at)
        p.rest(0.7)
        ys = [find(f).rect.y for f in w.stop().frames if find(f)]
        expect(ys and max(ys) - min(ys) <= 0.6, f"{what} moved between {min(ys):.0f} and {max(ys):.0f}")
    holds((line.rect.x + 8, line.rect.cy), run, "the run's line")
    p.scroll(p.pane, 200)
    p.settle(0.3, 4)
    first = lambda f: next((c for c in f.controls if c.role == "button" and (c.value or c.name) == "Output" and p.pane.holds(c.rect.cx, c.rect.cy) and c.rect.y > run(f).rect.y), None) if run(f) else None
    b = p.until(first, "a call's Output", 3)
    holds(b, first, "its button")
    p.scroll(p.pane, 60000)
    p.rest(0.6)
    words = p.fresh("and on")
    p.say(words)
    p.until(lambda f: p.bubble(words, f) and p.bubble(words, f).seen.h > 8, "what's sent next in sight", 4)
    p.done()
    p.show("The short answer is", 4, inside=p.pane)


@check("P222-1", web=True, s=60)
def pictures_path(p):
    "A picture's path is the link over it, and opens it; no button lies on the picture; a right press there has View and Copy Path"
    p.go_to("Files by their names")
    p.scroll(p.pane, 3000)
    over = p.until(lambda f: next((l for l in reversed(p.read(f)) if tidy(l.text) == "docs/tower.png"), None), "the line over the picture", 6)
    p.settle(0.4, 5)
    over = next(l for l in reversed(p.read()) if tidy(l.text) == "docs/tower.png")
    pic = next((Rect(*x[:4]) for x in p.now.raw["pic"] if x[2] > 100 and 0 < x[1] - over.rect.y < 40), None)
    expect(pic, "there's no picture under its line")
    word = next(w for w in over.words if "tower.png" in w.text).rect
    p.move((word.right - 12, word.cy))
    p.cursor("hand")
    p.move((pic.cx, pic.cy))
    p.rest(0.4)
    on = [c for c in p.now.controls if c.role == "button" and c.rect.w < 60 and pic.holds(c.rect.cx, c.rect.cy)]
    expect(not on, f"on it lies {[c.name for c in on]}")
    p.right((word.right - 12, word.cy))
    p.see("=View", 2, kind="text")
    p.see("=Copy Path", 2, kind="text")
    p.key("esc")
    p.press((word.right - 12, word.cy))
    p.until(lambda f: any(x[2] > pic.w * 1.2 for x in f.raw["pic"]), "it opened by its path", 4)


@check("P321-1", web=True, s=60)
def compacting(p):
    "While the conversation's compacted the chat says so with dots; then one line says how it came to be, from how much to how much and how long; its summary names what was used by number; the same opened again"
    title = p.mine()
    p.say("COMPACT")
    p.until(lambda f: f.has("Compacting the conversation", p.pane) or any("Compacting" in l.text for l in f.lines), "that it's compacting", 8)
    p.done(15)
    p.rest(0.5)
    for when in ("as it came", "opened again"):
        l = p.until(lambda f: next((l for l in p.read(f) if "Conversation compacted" in l.text), None), f"its line {when}", 5)
        said = p.now.words(Rect(p.pane.x, l.rect.y - 4, p.pane.w, l.rect.h + 8))
        expect(re.search(r"Conversation compacted.*167k.*→ 18k", said) and "1s" in said, f"{when} it says {said!r}")
        expect("Compacting the conversation" not in p.now.words(p.pane), "it's compacting still")
        expect("ran out of context" not in p.now.words(p.pane), "its summary is all on screen")
        if when == "as it came":
            p.go_to("Repaint the hands")
            p.go_to(title)


@check("P602-1", "P311-1", web=True, own=True, s=80)
def started_by_another(p):
    "A chat another started has the prompt as it was written, with who it's from and no raw tag"
    p.go("Willow")     # (a Bot's chat: another has no such tool)
    words = p.fresh("count the wicks")
    p.press(p.box)
    p.type("TOOL mesh start_session " + json.dumps({"prompt": f"{words}, please", "title": "Wicks counted", "wait": False}))
    p.key("cmd+enter")
    p.until(lambda f: f.find("=Wicks counted", kind="text"), "it in the list", 20)
    p.go_to("Wicks counted")
    p.show(words, 8, inside=p.pane)
    p.done(30)
    p.scroll(p.pane, -20000)
    p.settle(0.4, 5)
    said = p.now.words(p.pane)
    expect("<baude" not in said and "baude-sender" not in said and "not from your user" not in said, f"the raw tag shows: {said[:200]!r}")
    expect("Willow" in said, f"who it's from isn't said: {said[:200]!r}")

@check("P847-1", "P872-1", "P879-1", "P911-1", web=True, s=80)
def others_words(p):
    "What another agent wrote is one grey bubble in the chat's column, who it's from at its top; a Bot has its picture there, a chat none; one that couldn't be sent says so and why once, in the error's colour"
    p.go_to("Who said what")
    pane, found = p.pane, {}
    for f in through(p, 80):
        for who in ("Juniper, a Bot", "Order bulbs for spring"):
            l = next((l for l in p.read(f, pane) if who in l.text and l.seen.h > l.rect.h - 1 and l.rect.y > pane.y + 20), None)
            if l and who not in found:
                p.settle(0.2, 3)
                l = next((l for l in p.read(p.now, pane) if who in l.text), l)
                found[who] = l.rect, p.now.fill(l.rect.cx, l.rect.cy), [t for t in p.now.texts if abs(t.rect.cy - l.rect.cy) < 12 and t.rect.right <= l.rect.x + 1 and t.rect.x > pane.x], [x for x in p.now.raw["pic"] if abs(x[1] + x[3] / 2 - l.rect.cy) < 12 and x[0] < l.rect.x and x[2] < 40]
                expect(l.rect.right <= pane.right and l.rect.x >= pane.x, f"{who}'s line is at {l.rect} in {pane}")
        if len(found) == 2:
            break
    expect(len(found) == 2, f"seen only {list(found)}")
    bot, chat = found["Juniper, a Bot"], found["Order bulbs for spring"]
    expect(bot[1] == chat[1] and is_grey(bot[1] or "ff0000"), f"their grounds are {bot[1]} and {chat[1]}")
    expect(bot[3] or bot[2], "the Bot has no picture")
    expect(not chat[3], "the chat has one")
    p.go_to("Others asked to help")
    why = [l for l in p.read() if "no chat here is called that" in l.text]
    expect(len(why) == 1 and is_red(why[0].words[-1].ink), f"why it couldn't be sent: {[(l.text, l.words[-1].ink) for l in why]}")
    expect(sum("couldn't send" in l.text for l in p.read()) == 1, "that it couldn't isn't said once")


@check("P287-1", web=True)
def question_form(p):
    "A question is a form in its card: one of several by a round mark, any of several by a square one, each with what it means, Other with a box; Answer is off till each has one"
    p.mine()
    p.say("QUESTION")
    p.need("Which sections should fold?", 10)
    p.rest(0.4)
    answer = p.now.find("=Answer", kind="control", inside=p.pane)
    expect(answer and answer.off, "Answer can be pressed with nothing chosen")
    roles = {}
    for n in ("Client only", "Docked", "Uncategorised"):
        c = p.now.find(n, kind="control", inside=p.pane)
        roles[n] = c.role
        about = [l for l in p.read() if l.rect.y >= c.rect.y - 2 and l.rect.bottom <= c.rect.bottom + 24 and l.rect.x >= c.rect.x and n not in l.text]
        expect(about, f"{n} doesn't say what it means")
    get = p.pixels()
    def corner(n):
        """How far its mark's corner is from its card's ground: nothing for a round one."""
        l = p.now.find(n, kind="text", inside=p.pane).rect
        ground, at = get(l.x - 4, l.cy), [get(l.x - dx, l.cy + dy) for dx in (23, 23.7, 24.4) for dy in (-5.5, 5.5)]
        return max(sum(abs(a - b) for a, b in zip(x, ground)) for x in at)
    marks = {n: corner(n) for n in roles}
    expect(marks["Docked"] > marks["Client only"] + 30 and marks["Uncategorised"] > marks["Client only"] + 30, f"the corners of their marks: {marks}")
    p.press("Client only")
    p.rest(0.2)
    expect(p.now.find("=Answer", kind="control", inside=p.pane).off, "Answer can be pressed with one of two answered")
    p.press("Docked")
    p.until(lambda f: not f.find("=Answer", kind="control", inside=p.pane).off, "Answer to be pressed", 2)
    p.press("=Answer", inside=p.pane)
    p.show("Going with Client only", 6)


@check("P400-1", "P288-1", "B-40", web=True, s=80)
def sent_while_away(p):
    "Two messages queued in a chat go when its turn ends though another chat is open, as one, each word once; what it did meanwhile is there on coming back; nothing of it shows in the other"
    a = p.mine()
    ka = p.key_of_chat
    p.say("SLOW 120")
    p.until(p.is_working, "working", 8)
    one, two = p.fresh("first of all"), p.fresh("and then")
    for t in (one, two):
        p.say(t)
        p.until(lambda f: p.bubble(t, f), t, 4)
    p.go_to("Repaint the hands")
    w = p.watch()
    p.until(lambda f: p.host_has(one, chat=ka) == 1 and p.host_has(two, chat=ka) == 1, "both sent with the other chat open", 40)
    p.rest(1.5)
    w.stop().never(one, inside=p.pane).never(two, inside=p.pane)
    p.go_to(a)
    p.show("The short answer is", 12, inside=p.pane)
    p.done()
    for t in (one, two):
        n = p.now.words(p.pane).count(t) - p.now.words(p.pane).count("“" + t)
        expect(n == 1 and p.host_has(t, chat=ka) == 1, f"{t!r} is shown {n} times, the host has it {p.host_has(t, chat=ka)}")


@check("P552-1", web=True, own=True, s=60)
def resumed_said(p):
    "— Resumed — stands over a message only when the agent had to be started again for it: not at the next one, nor by opening the chat"
    title = p.mine()
    p.say(p.fresh("one"))
    p.show("The short answer is", 12)
    p.done()
    n = lambda: p.now.words(p.pane).count("Resumed")
    was = n()
    p.say(p.fresh("two"))
    p.done()
    p.rest(0.6)
    expect(n() == was, "it's said with the agent running")
    p.rig.host("workshop").ask("stop", session=p.rig.ids[p.key_of_chat])
    p.rest(1)
    p.go_to("Repaint the hands")
    p.go_to(title)
    expect(n() == was, "it's said by opening the chat")
    words = p.fresh("three")
    p.say(words)
    l = p.until(lambda f: next((l for l in p.read(f) if "— Resumed —" in l.text), None), "— Resumed —", 15)
    p.done()
    p.rest(0.5)
    expect(n() == was + 1, f"it's said {n() - was} times")
    line = next(l for l in p.read() if "— Resumed —" in l.text)
    expect(line.rect.y < p.bubble(words).rect.y and is_grey(line.words[0].ink), "it isn't over the message, in grey")


@check("P195-1", "P221-1", "P759-2", web=True, own=True, s=90)
def one_line_over(p):
    "What's in a chat's way is one muted line over its box: the connection lost, then that the host can't be reached, never two; what's sent stays in sight and goes; the line goes by itself as the host's back"
    p.mine()
    p.press(p.box)
    p.type("kept meanwhile")
    said = lambda f: [tidy(l.text) for l in f.lines if l.rect.x > p.edge and re.search(r"onnect|Looking for", l.text) and "Not confirmed" not in l.text and l.rect.y > 60]     # (a message says of itself that it isn't confirmed)
    p.until(lambda f: not said(f), "nothing in its way with its host there", 25)
    p.rig.host("workshop")
    w = p.watch()
    p.rig.link("near", "cut")
    p.until(said, "that it's lost", 12)
    p.until(lambda f: any("Can't connect to" in t for t in said(f)), "that it can't be reached", 25)
    p.press(p.box)
    p.key("cmd+enter")
    p.rest(0.5)
    # (sent, it's in the chat from then on and goes once the host's back: must D-1)
    expect(p.now.has("kept meanwhile"), "what was typed is gone")
    p.rig.link("near", "ok")
    p.until(lambda f: not said(f), "the line gone by itself", 40)
    frames = w.stop().frames
    two = [f for f in frames if len(said(f)) > 1]
    expect(not two, f"two at once: {two and said(two[0])}")
    seen = {t for f in frames for t in said(f)}
    print(seen)
    expect(any("onnection" in t for t in seen) and all("Workshop" in t or "daemon" in t or "host" in t.lower() for t in seen), f"it said {seen}")
    p.until(lambda f: p.host_has("kept meanwhile") == 1, "it sent once the host's back", 25)


@check("B-29", web=True)
def zoomed(p):
    "⌘+ makes the chat's words a tenth larger each time and says how large, ⌘− smaller, ⌘0 as they were; the list and the header stay; it's kept over a restart; Full-width text drops the reading width"
    p.go_to("Repaint the hands")
    p.key("cmd+0")
    p.settle(0.4, 5)
    big = lambda: next(l.words[0].size for l in p.read() if "The time should" in l.text)
    rest = lambda: (p.now.find("=Inbox", kind="text").words[0].size, p.now.find("=Repaint the hands", kind="text", inside=p.side).words[0].size)
    was, others = big(), rest()
    for n in ("110%", "120%", "130%"):
        p.key("cmd+plus")
        p.see(n, 3)
    p.until(lambda f: abs(big() - was * 1.3) < 0.3, f"its words 1.3 times {was}", 2)
    expect(rest() == others, "the list grew too")
    p.rest(1)
    p.again()
    p.go_to("Repaint the hands")
    expect(abs(big() - was * 1.3) < 0.3, f"after a restart they're {big()}, not {was * 1.3:.1f}")
    p.key("cmd+-")
    p.see("120%", 3)
    p.key("cmd+0")
    p.until(lambda f: abs(big() - was) < 0.1, "them as they were", 2)
    p.resize(1700, 760)
    p.settle(0.4, 5)
    left = lambda f: next(l.rect.x for l in p.read(f) if "The time should" in l.text)
    was = left(p.now)
    for _ in range(2):
        before = left(p.now)
        p.press(p.any("=Menu", "open-menu"))
        p.press(p.see("Full-width text", 3, kind="text"))
        p.until(lambda f: abs(left(f) - before) > 60, "the text's width changed", 3)
        p.settle(0.4, 5)
        p.key("esc")
    expect(abs(left(p.now) - was) < 1.5, "it isn't as it was")


@check("P847-1", "P911-1", web=True, own=True, s=100)
def long_from_another(p):
    "A long message from one chat to another is one grey bubble at both ends, cut with Show more, whom it's to or from at its top, all of it in the chat's column; Show less cuts it again"
    to, frm = p.spare(), p.fresh("oil")
    its = p.rig.ids[p.key_of_chat]
    p.go("Willow")     # (a Bot's chat: another has no such tool)
    long = "\n\n".join(f"{frm} line {i}" for i in range(24))
    p.press(p.box)
    p.type("TOOL mesh message_chat ")
    p.rest(0.2)
    p.type(json.dumps({"session": its, "text": long}))
    p.key("cmd+enter")
    p.until(lambda f: p.box.value == "", "it sent", 8)
    p.done(30)
    # (where it was sent the words are in what the person typed too: what's under that)
    def under(f, end):
        typed = [l.rect.bottom for l in p.read(f) if '"}' in l.text or '"chat"' in l.text] if end == "where it was sent" else []
        top = max(typed, default=p.pane.y)
        return Rect(p.pane.x, top, p.pane.w, p.pane.bottom - top)
    def look(end):
        more = p.until(lambda f: next((l for l in p.read(f) if tidy(l.text) == "Show more" and l.seen.h > l.rect.h - 1 and under(f, end).holds(l.rect.cx, l.rect.cy)), None), f"Show more {end}", 10)
        p.settle(0.4, 5)
        more = next(l for l in reversed(p.read()) if tidy(l.text) == "Show more")
        ground = p.now.fill(more.rect.cx, more.rect.y - 14)
        expect(ground and is_grey(ground), f"{end} it isn't in a grey bubble: {ground}")
        expect(f"{frm} line 23" not in p.now.words(under(p.now, end)), f"{end} it's all there")
        p.press((more.rect.cx, more.rect.cy))
        p.rest(0.4)
        for _ in range(8):
            out = [l.text for l in p.read() if frm in l.text and l.rect.right > p.pane.right + 1 or l.rect.x < p.pane.x - 1]
            expect(not out, f"{end}, past the chat's column: {out[:2]}")
            if p.now.find("=Show less", kind="text", inside=p.pane): break
            p.scroll(p.pane, 250)
            p.settle(0.2, 2)
        expect(f"{frm} line 23" in p.now.words(under(p.now, end)), f"{end} Show more shows no more")
        p.press(p.see("=Show less", 2, kind="text", inside=p.pane))
        p.until(lambda f: f"{frm} line 23" not in f.words(under(f, end)), "it cut again", 3)
    look("where it was sent")
    p.go_to(to)
    look("where it came")
    p.scroll(p.pane, -300)
    p.show("Willow", 3, inside=p.pane)


# ------------------------------------------------------------------------- beside the chat, and Settings --

@check("B-23", "P186-1", web=True, own=True, s=80)
def btw(p):
    "/btw asks on the side while the turn goes on: answered in Side questions, in Plan mode, and the conversation has nothing of it, here or at its host"
    p.mine()
    p.say("SLOW 150")
    p.until(p.is_working, "working", 8)
    asked = p.fresh("which way is north")
    p.press(p.box)
    p.type("/btw " + asked)
    p.key("cmd+enter")
    side = lambda f: Rect(p.box.rect.right + 14, 60, 2000, 2000)
    p.until(lambda f: f.has(asked, side(f)) and p.box.value == "", "it in the side panel", 8)
    expect(p.is_working(p.now), "the turn stopped for it")
    p.until(lambda f: "Side answer" in f.words(side(f)), "its answer there", 15)
    expect(asked not in p.now.words(p.pane), "it's in the chat")
    expect(p.host_has(asked) == 0, "the conversation has it")
    p.done(40)
    expect("nterrupted" not in p.now.words(p.pane), "it stopped the turn")
    starts = [l for f in p.rig.root.rglob("*") if f.is_file() and f.suffix in (".log", "") and f.stat().st_size < 5e6 for l in f.read_text(errors="replace").splitlines() if l.startswith("START cwd=")]
    modes = [m[1] for l in starts for m in [re.search(r'"--permission-mode", "(\w+)"', l)] if m]
    expect("plan" in modes, f"no agent was started in Plan: {modes[-6:]}")


@check("P219-1", web=True)
def nothing_asked(p):
    "Side questions with none asked is its box alone: no words that there are none"
    p.go_to(p.spare())
    wide = p.box.rect.right
    p.key("ctrl+opt+b")
    p.until(lambda f: p.box.rect.right < wide - 200, "the side panel", 3)
    p.settle(0.3, 3)
    x = p.box.rect.right + 14
    p.press(p.need("Side questions", inside=Rect(x, 0, 2000, 130)))
    p.rest(0.5)
    said = [tidy(l.text) for l in p.now.lines if l.rect.x > x and l.rect.y > 90 and l.seen.h > 4 and tidy(l.text)]
    field = [c for c in p.now.controls if c.role == "field" and c.rect.x > x]
    expect(len(field) == 1, f"it has {len(field)} boxes")
    beyond = [t for t in said if not any(field[0].rect.holds(l.rect.cx, l.rect.cy) for l in p.now.lines if tidy(l.text) == t)]
    expect(not beyond, f"it says {beyond}")


@check("P223-1", web=True, s=80)
def chat_comes_forward(p):
    "Whatever's over the chat, a chat pressed in the list, New session and ⌘K's pick bring the chat to the front"
    p.go_to("Repaint the hands")
    here = lambda f: next((c for c in f.controls if c.role == "field" and c.name == "Message" and c.seen.h > 4), None)
    ways = {"the list": lambda: p.press(p.row("Fix the slow clock")), "New session": lambda: p.press(p.any("=New session", "New session")),
            "⌘K": lambda: (p.key("cmd+k"), p.see("out of", 6), p.type("Repaint the ha"), p.until(lambda f: any(tidy(l.text).startswith("Repaint the hands") and l.rect.x > 150 and l.rect.y > 90 and not p.side.holds(l.rect.right, l.rect.cy) for l in f.lines), "it found", 5), p.key("enter"))}
    for over in ("Inbox", "Shared"):
        for how, go in ways.items():
            if over == "Shared" and how == "⌘K": continue    # (its page has the keys there)
            p.press(p.see("=" + over, inside=head(p)))
            p.until(lambda f: not here(f), f"{over} in the chat's place", 4)
            p.rest(0.3)
            go()
            p.until(here, f"the chat in front by {how}, from {over}", 5)


@check("P283-1", "B-108", web=True, s=60)
def names_latest_first(p):
    "⌘K with nothing typed lists what was touched last first; words are found in any order, what was typed lit in each; down and Enter open that one"
    p.key("cmd+k")
    p.see("out of", 6)
    p.settle(0.4, 5)
    ages = {"just now": 0}
    unit = {"s": 1, "sec": 1, "min": 60, "m": 60, "h": 3600, "hour": 3600, "d": 86400, "day": 86400, "week": 604800, "w": 604800, "month": 2592000, "year": 31536000}
    def age(t):
        if "just now" in t: return 0
        m = re.search(r"(\d+) ?([a-z]+?)s? ago", t)
        return int(m[1]) * unit[m[2]] if m and m[2] in unit else None
    listed = [age(t.text) for t in sorted(p.now.texts, key=lambda t: t.rect.y) if " ago" in t.text or "just now" in t.text]
    listed = [a for a in listed if a is not None]
    expect(len(listed) > 4 and listed == sorted(listed), f"their ages from the top: {listed}")
    p.type("hands repaint")
    line = p.until(lambda f: next((l for l in f.lines if tidy(l.text).startswith("Repaint the hands") and l.rect.x > p.edge - 200 and l.rect.y > 90 and len({w.face for w in l.words} | {w.ink for w in l.words}) > 2), None), "it found by its words the other way round, them lit", 5)
    p.key("enter")
    p.chat_shown("Repaint the hands", 6)


@check("P862-1", web=True)
def bubble_of_code(p):
    "A message with a block of code is as wide as the code needs, and never wider than the chat"
    p.mine()
    def sent(code, words):
        p.press(p.box)
        p.type(words + "\n```\n" + code + "\n```")
        p.key("cmd+enter")
        p.until(lambda f: p.bubble(words, f) and p.box.value == "", "it sent", 6)
        p.done()
        p.settle(0.4, 5)
        l = next(l for l in reversed(p.read()) if code[:12] in l.text)
        around = [Rect(*x[4:8]) for x in p.now.raw["fill"] if not x[9] and x[4] <= l.rect.x and x[4] + x[6] < p.pane.right + 2 and x[5] <= l.rect.cy <= x[5] + x[7] and x[6] > 40]
        return min((r for r in around if r.w > l.seen.w), key=lambda r: r.w), l
    short, _ = sent("oil = 1", p.fresh("look"))
    code = "lamps = dict(north=1, south=2, east=3, west=4, tower=5)"
    wide, l = sent(code, p.fresh("and"))
    expect(wide.w > short.w + 60 and l.rect.right <= wide.right and code in l.text, f"{short.w:.0f} wide, then {wide.w:.0f}, its code {l.rect}")
    long, _ = sent("lamp_" * 40, p.fresh("then"))
    expect(long.right <= p.pane.right + 1 and long.x >= p.pane.x - 1, f"it's {long} in {p.pane}")


@check("P166-2", web=True, own=True, s=80)
def host_off(p):
    "Deactivate in a host's menu greys its chats and says so, in its chat too; Activate brings them back; each is said once as a notice"
    button = lambda: p.until(lambda f: next((c for c in f.controls if head(p).holds(c.rect.cx, c.rect.cy) and c.rect.x > 120 and c.rect.y < 90), None), "the host's button")
    p.go_to("Mend the attic window")
    def choose(what):
        p.right(button())
        return p.see(what, 2, kind="text")
    p.right(button())
    p.rest(0.4)
    said = [tidy(l.text) for l in p.now.lines]
    p.key("esc")
    if not any("Attic" in t and "eactivate" in t for t in said):       # (its menu is the picked host's)
        p.press(button())
        p.press(p.see("=Attic", 4, kind="text", last=True))
        p.until(lambda f: any(tidy(l.text) == "Attic" and head(p).holds(l.rect.cx, l.rect.cy) and l.rect.y < 90 for l in f.lines), "Attic beside New session", 6)
        p.go_to("Mend the attic window")
    before = in_list(p, "Mend the attic window").words[0].ink
    p.press(choose("Deactivate"))
    p.see("Attic deactivated", 4)
    p.until(lambda f: f.has("Attic is deactivated", Rect(p.edge, 60, 2000, 2000)), "the chat saying so", 5)
    row = in_list(p, "Mend the attic window")
    expect(row, "its chat left the list")
    expect(row.words[0].ink != before, f"its row's in the same ink, {before}")
    p.press(choose("Activate"))
    p.see("Attic activated", 4)
    p.until(lambda f: not f.has("Attic is deactivated", Rect(p.edge, 60, 2000, 2000)) and in_list(p, "Mend the attic window", f) and in_list(p, "Mend the attic window", f).words[0].ink == before, "its chats as they were", 15)


@check("P943-1", "P946-1", web=True)
def rows_bare(p):
    "Settings' rows are a name and what's picked: no row explains itself under its name, and Meta's is its model and effort alone"
    from checks.settings import general
    general(p)
    from checks.record_rows import meta_line
    model = p.until(meta_line, "Meta's line", 4)[0].rect
    # (a switch that's off says why; a toast isn't a row's)
    lines = sorted((l for l in p.now.lines if l.rect.y > model.y - 4 and l.rect.x > model.x - 4 and "Restart on binary change instead" not in l.text and "-hour limit" not in l.text), key=lambda l: l.rect.y)
    text = [tidy(l.text) for l in lines]
    expect(not any(len(t.split()) > 7 for t in text), f"it explains: {[t for t in text if len(t.split()) > 7]}")
    expect(all(any(t.startswith(n) for t in text) for n in ("Accent Colour", "Full-width text", "Wrap long lines", "Text Scale")), f"its rows are {text}")


@check("P791-1", web=True, s=80)
def wrap_picked(p):
    "Wrap long lines, turned in Settings, wraps a command that's opened; off, it's one line that goes on; a call's summary is one line either way"
    from checks.settings import general
    title = p.mine()
    p.say("SHELL echo " + "lamp-oil-and-wicks " * 14)
    p.done(40)
    p.until(lambda f: any(tidy(l.text).startswith("Bash") for l in p.read(f)), "its call", 10)
    rows = {}
    for turn in range(2):
        general(p)
        p.press(p.see("Wrap long lines", 3, kind="control"))
        p.rest(0.3)
        p.shot(f"wrap-set-{turn}.png")
        p.key("esc")
        p.go_to(title)
        p.settle(0.3, 4)
        card = lambda: next(l for l in reversed(p.read()) if tidy(l.text).startswith("Bash"))
        if "Command" in card_buttons(p, card()) and not p.now.find("echo lamp-oil", kind="text", inside=Rect(p.pane.x, card().rect.bottom, p.pane.w, 300)):
            p.press(card_buttons(p, card())["Command"])
            p.rest(0.5)
        under = [l for l in p.read() if "lamp-oil" in l.text and l.rect.x > p.pane.x + 24 and card().rect.bottom < l.rect.y < card().rect.bottom + 160]
        rows[turn] = len({round(l.rect.y) for l in under})
        p.shot(f"wrap-{turn}.png")
        expect(card().rect.h < 30, "the call's own line wraps")
    expect(sorted(rows.values())[0] < sorted(rows.values())[1], f"lines of it: {rows}")


@check("P844-1", "P951-1", web=True, own=True)
def fast_kept(p):
    "The bolt left of the model turns Fast on for the chat, its host has it, and it's still on when the chat's opened again; it's off by the same press"
    title = p.mine()
    p.on_model("Opus 5.6")
    top = Rect(p.edge, 0, 2000, 46)
    bolt = lambda: p.until(lambda f: f.find("Fast", inside=top, kind="control") or f.find("fast", inside=top, kind="control"), "the bolt", 4)
    model = p.now.find("Opus 5.6", inside=top).rect
    expect(0 < model.x - bolt().rect.right < 260, f"it's at {bolt().rect}, the model at {model}")
    kept = lambda: bool(p.rig.host("workshop").chats()[p.rig.ids[p.key_of_chat]].get("fast"))
    was = kept()
    p.press(bolt())
    p.until(lambda f: kept() != was, "its host having it", 5)
    p.go_to("Repaint the hands")
    p.go_to(title)
    p.rest(0.4)
    expect(kept() != was, "it's gone")
    p.press(bolt())
    p.until(lambda f: kept() == was, "it as it was", 5)


@check("P501-1", web=True, own=True, s=80)
def usage_where_there_is(p):
    "☰ has the subscription's usage in a chat on a subscription, and none in one on a key, that has no limits"
    seen = {}
    with contextlib.closing(p.rig.host("workshop")) as h:
        # (a chat on an Anthropic key, that has no limits)
        h.ask("accounts", what="add", provider="claude", name="Quarry", token="sk-ant-api03-pretend")
        key = next(a["id"] for a in h.ask("accounts", what="list")["accounts"] if a["name"] == "Quarry")
        h.ask("accounts", what="use", session=next(i for i, c in h.chats().items() if c.get("title") == "Files by their names"), id=key)
    for title in ("Repaint the hands", "Files by their names"):
        p.go_to(title)
        p.press(p.any("=Menu", "Main menu"))
        p.see("Open in Record", 3)
        has = lambda f: any(re.fullmatch(r"\d+%", tidy(t.text)) and t.rect.x > f.size[0] / 2 and 46 < t.rect.y for t in f.texts)
        end = time.time() + 6
        while time.time() < end and not has(p.now): p.rest(0.2)
        seen[title] = has(p.now)
        p.shot(f"menu-usage-{len(seen)}.png")
        p.key("esc")
    expect(seen["Repaint the hands"] != seen["Files by their names"], f"{seen}")


# ----------------------------------------------------------- the Inbox, the side panel, the machines' views --

@check("P662-1", "P686-1", web=True, s=80)
def ask_cut_in_chat(p):
    "In its chat a long ask is cut with Show more, a short one isn't and has none; neither says who asks"
    chat = p.mine()
    def asks(**given):
        p.press(p.box)
        p.type("TOOL chat ask_user " + json.dumps(given))
        p.key("cmd+enter")
        p.until(lambda f: p.box.value == "", "it sent", 10)
        p.done(30)
    asks(title="Long", body="\n\n".join(f"Part {i}." for i in range(30)), buttons=["Yes"])
    p.see("=Yes", 10, kind="control", inside=p.pane)
    p.settle(0.4, 5)
    card = lambda f: [tidy(l.text) for l in p.read(f) if '"' not in l.text]     # (not the message that made it)
    expect("Part 1." in card(p.now) and "Part 25." not in card(p.now), "it isn't cut")
    expect(not any(f"{chat} on" in t for t in card(p.now)), "it says who asks")
    p.press(p.see("=Show more", 3, kind="text", inside=p.pane, last=True))
    p.until(lambda f: "Part 25." in card(f), "all of it", 4)
    p.press(p.see("=Show less", 4, kind="text", inside=p.pane, last=True))
    p.until(lambda f: "Part 25." not in card(f), "it cut again", 3)
    asks(title="Short", body="A short one.", buttons=["No"])
    p.see("=No", 10, kind="control", inside=p.pane)
    p.settle(0.4, 5)
    under = next(l for l in reversed(p.read()) if tidy(l.text) == "A short one.").rect
    expect(not any(tidy(l.text) == "Show more" and l.rect.y > under.y for l in p.read()), "a short one has Show more")

@check("P696-1", web=True, s=60)
def reply_lists(p):
    "A reply to an ask goes on with a list as a chat's box does: Enter begins the next item, Tab sets it in, and what's sent is the Markdown"
    from checks.inbox import raise_, inbox, box_of, until_host
    title, ask, _chat = raise_(p)
    inbox(p, title)
    p.press(box_of(p))
    p.type("- one")
    p.key("enter")
    p.type("two")
    p.key("tab")
    value = p.until(lambda f: f.field and "two" in f.field.value and f.field.value, "it typed", 3)
    one, two = value.split("\n")
    expect("•" in one or one.startswith("- "), f"the first is {one!r}")
    expect(len(two) - len(two.lstrip()) >= 2 and two.strip() != "two", f"the second is {two!r}")
    p.key("cmd+enter")
    a = until_host(p, ask, lambda a: a["status"] == "answered", "the answer")
    expect(re.fullmatch(r"- one\n +- two", a["answer"]["text"]), f"it was sent as {a['answer']['text']!r}")


@check("P778-1", web=True, s=60)
def tab_by_subject(p):
    "An opened ask's tab has its subject for a name, the new one once the ask's changed"
    from checks.inbox import raise_, inbox, host_ask
    title, ask, _chat = raise_(p)
    inbox(p, title)
    p.press(title, kind="text", inside=Rect(p.edge, 170, 2000, 2000))
    bar = Rect(p.edge, 40, 2000, 50)
    p.see(title[:12], 5, kind="text", inside=bar)
    new = p.fresh("Another").replace("-", " ") + "?"
    host_ask(p, ask, "inbox_revise", title=new, body="Which now?")
    p.see(new[:12], 6, kind="text", inside=bar)
    expect(not p.now.find(title[:12], kind="text", inside=bar), "it has the old one too")


@check("P161-1", web=True, own=True, s=80)
def at_all_kinds(p):
    "@ finds chats, files, branches, pods and databases, each named by what it is; Enter puts the one that's lit in and never sends"
    import git_repo
    git_repo.make(p.rig.root)
    p.go_to("Fix the slow clock")
    p.press(p.box)
    seen = {}
    for kind, typed, name in (("a chat", "Repaint", "Repaint the hands"), ("a file", "clock.p", "clock.py"), ("a branch", "wall-c", "wall-colour"), ("a pod", "ferry", "ferry")):
        p.type("@" + typed)
        try:
            p.until(lambda f: any(name in " ".join(tidy(l.text) for l in r) for r in names_rows(p, f)), kind, 8)
            seen[kind] = True
        except Wrong:
            seen[kind] = False
        p.key("esc")
        p.key("cmd+a"); p.key("backspace")
    expect(all(seen.values()), f"found: {seen}")
    p.type("@wall-c")
    p.until(lambda f: any("wall-colour" in " ".join(tidy(l.text) for l in r) for r in names_rows(p, f)), "the branch", 6)
    p.key("enter")
    p.until(lambda f: "wall-colour" in p.box.value, "it in the box", 3)
    p.rest(0.5)
    expect("wall-colour" in p.box.value and not p.bubble("wall-colour"), "it was sent")


@check("P567-1", "P864-1", web=True, own=True, s=120)
def machine_counted(p):
    "Telemetry's Machine has the disk and what's read and written, its processes a line each of the last minutes and a Total in bold at their end; Sample the Machine is a switch of its own"
    from checks.settings import general
    general(p)
    p.press("=Telemetry")
    p.see("Tokens by Day", 8)
    at = p.see("=Host", kind="text").rect
    if p.now.find("=Attic", inside=Rect(at.right, at.y - 12, 2000, at.h + 24)):
        p.press(p.see("=Attic", inside=Rect(at.right, at.y - 12, 2000, at.h + 24)))
        p.press(p.see("=local" if isinstance(p, Desktop) else "=Workshop", 3, last=True))
    said, bold, still = set(), None, 0
    for _ in range(40):
        f = p.now
        said |= {tidy(l.text) for l in f.lines}
        total, one = f.find("=Total", kind="text", last=True), f.find("Host Process", kind="text")
        if total: bold = total.words[0].face
        was = f.words()
        p.scroll((p.now.size[0] * 0.55, p.now.size[1] * 0.6), 300)
        p.rest(0.25)
        still = still + 1 if p.now.words() == was else 0
        if still > 4: break
    text = " | ".join(said)
    with contextlib.closing(p.rig.host("workshop")) as h:
        if '"disk_read"' not in json.dumps(h.ask("telemetry_read", what=["metrics"], **{"from": time.time() - 900})): raise NotBuilt("disk reads from this host (a newer one, or ours: BAUDE_DAEMON)")
    for w in ("Disk", "Disk Reads · Writes", "Sample the Machine"):
        expect(any(w in t for t in said), f"{w} isn't there: {text[-9000:]}")
    expect(any(re.search(r"(GB|TB).*(of|/).*(GB|TB)", t) for t in said), "the disk's room isn't said")


@check("P104-1", web=True, own=True, s=80)
def branch_long(p):
    "A branch with a very long name is cut in its middle in Git's picker, whole in its tip, and the side panel's no wider for it"
    import git_repo, subprocess
    from checks.work import panel
    git_repo.make(p.rig.root)
    repo = next(d for d in (p.rig.root / "home/projects").iterdir() if (d / ".git").exists() and "clock" in d.name)
    long = "keeper/" + "-".join(["the-lamp-that-never-goes-out"] * 4) + "-at-the-end"
    subprocess.run(["git", "-C", str(repo), "checkout", "-q", "-b", long], check=True, env={"PATH": os.environ["PATH"], "HOME": str(p.rig.root / "home")})
    p.go_to("Fix the slow clock")
    at = panel(p, "Git")
    top = Rect(at.x, at.y - 10, at.w, 80)
    l = p.until(lambda f: next((l for l in f.lines if re.search(r"…|\.\.\.", l.text) and l.text.strip().startswith("keep") and top.meets(l.rect)), None), "its name cut", 12)
    expect(re.search(r"end( \+\d+)?$", tidy(l.text)) and l.rect.right <= p.now.size[0], f"it reads {l.text!r}")
    p.move((l.rect.cx, l.rect.cy))
    p.until(lambda f: long in f.words().replace("\n", "").replace(" ", "") or long in f.all, "all of it in its tip", 4)


@check("P487-1", web=True)
def docker_states(p):
    "Docker's Status says how a container stands: running with its health, or exited with its code"
    from checks.docker import open_it, to_page
    open_it(p)
    to_page(p, "All")
    p.rest(0.5)
    said = set()
    for _ in range(12):
        said |= set(re.findall(r"Running \([^)…]*[)…]?|Exited \(\d+\)|Running", p.now.words()))
        p.scroll((p.now.size[0] * 0.6, p.now.size[1] * 0.6), 400)
        p.rest(0.2)
    expect(any(s.startswith("Running (") for s in said) and any(s.startswith("Exited (") for s in said), f"it says {said}")


@check("P480-1", web=True)
def pods_counted(p):
    "Kubernetes' line at the foot says how many pods there are, and of usage only why there's none"
    from checks.kube import open_it
    open_it(p)
    p.until(lambda f: not f.has("Reading pods"), "the pods read", 15)
    foot = p.until(lambda f: next((" ".join(tidy(l.text) for l in f.lines if l.rect.y > f.size[1] - 40 and l.rect.x > 200) for _ in (0,) if any("pods" in l.text and l.rect.y > f.size[1] - 40 for l in f.lines)), None), "the line at the foot", 12)
    expect(re.fullmatch(r".*\$[\d.]+ (— )?\d+ pods( · [^·]*(metrics|usage)[^·]*)?", foot, re.I), f"it says {foot!r}")


@check("B-44", web=True, own=True, s=80)
def meter_fills(p):
    "The context meter says what a turn's calls came back with while the turn goes on, not only at its end"
    p.mine()
    count = lambda f: next((tidy(l.text) for l in f.lines if re.fullmatch(r"[\d.]+k? / \d+k", tidy(l.text))), None)
    was = count(p.now)
    w = p.watch()
    p.say("STEPS 6 1")
    p.until(p.is_working, "it working", 10)
    p.done(60)
    seen = []
    for f in w.stop().frames:
        c = count(f)
        if c and p.is_working(f) and (not seen or seen[-1] != c): seen.append(c)
    expect(set(seen) - {was}, f"as it worked it said {seen}, before it {was}")


@check("P489-1", "P526-1", "P593-1", web=True, own=True, s=100)
def waiting_for(p):
    "Waiting For is 560 wide, a chat a line, a Bot by its name, a rule between them and none under the last"
    # (this Rust host lets nobody restart it over the mesh, as the app reaches Attic: there it's the app's own)
    where, named = ("workshop", "Sorrel") if isinstance(p, Desktop) else ("attic", "Willow")
    h = p.rig.host(where)
    chats = h.chats().values()
    idle = [c for c in chats if c.get("title") and not c.get("archived") and c.get("state") not in ("working", "waiting")]
    bot, plain = next(c for c in idle if (c.get("bot") or {}).get("name") == named), next(c for c in idle if not c.get("bot"))
    for c in (bot, plain):
        h.ask("input", session=c["id"], msg={"type": "user", "message": {"role": "user", "content": "STEPS 1 40"}})
    p.press(p.any("=Menu", "open-menu"))
    p.press(p.see("=Mesh", 3))
    # (its own: the other machine's may be there before it)
    p.press(p.until(lambda f: (a := f.find("=" + where.capitalize(), kind="text", last=True)) and next((l for l in f.lines if l.text in ("Restart", "Restart…") and abs(l.rect.cy - a.rect.cy) < 14 and l.rect.x > a.rect.right), None), "Restart beside its name", 10))
    p.until(lambda f: f.find("Force Restart"), "what it asks", 6)
    p.until(lambda f: f.has(named) and f.has(plain["title"][:12]), "both chats", 8)
    p.settle(0.4, 5)
    f = p.now
    force = f.find("Force Restart").rect
    box = min((Rect(*x[4:8]) for x in f.raw["fill"] if x[4] < force.x - 60 and x[4] + x[6] > force.right + 60 and x[5] < force.y - 80 and x[5] + x[7] >= force.bottom and x[6] < 800), key=lambda r: r.w * r.h)
    rows = [next(l for l in f.lines if n in l.text and box.holds(l.rect.cx, l.rect.cy)).rect for n in (named, plain["title"][:12])]
    expect(abs(box.w - 560) < 3, f"it's {box.w} wide")
    low, high = max(r.y for r in rows), min(r.y for r in rows)
    rules = [x[1] for x in f.raw["fill"] if x[3] <= 1.6 and x[2] > 300 and box.holds(x[0] + x[2] / 2, x[1])]
    expect(any(high < y < low + 2 for y in rules), f"no rule between them: {rules}, rows at {high}, {low}")
    p.key("esc")


@check("P132-1", web=True, s=80)
def agents_card(p):
    "A subagent's card has Prompt and View, and no Output where it did what it was asked"
    p.mine()
    p.say("AGENTS 2 1")
    p.show("All done", 25)
    p.done()
    p.settle(0.4, 4)
    fold = next((l for l in reversed(p.read()) if re.match(r"\d+ tool calls", tidy(l.text))), None)
    if not p.now.find("=View", kind="text", inside=p.pane) and fold:
        p.press((fold.rect.x + 8, fold.rect.cy))
        p.rest(0.5)
    v = p.see("=View", 4, inside=p.pane)
    line = next(l for l in p.read() if abs(l.rect.cy - v.rect.cy) < 9)
    b = card_buttons(p, line)
    left = [n for n, c in sorted(b.items(), key=lambda x: x[1].rect.x) if n]
    left = ["View" if "Open this subagent" in n else n for n in left]
    expect(left[:2] == ["Prompt", "View"] and "Output" not in left, f"its card has {left}")


@check("P148-1", web=True, own=True, s=60)
def worktrees_chat(p):
    "A chat in a worktree is listed by its name alone, no pill beside it; its tip says which worktree, and the search finds it by that"
    import git_repo
    git_repo.make(p.rig.root)
    repo = next(d for d in (p.rig.root / "home/projects").iterdir() if (d / ".git").exists() and "clock" in d.name)
    tree = repo / ".claude/worktrees/lantern-room"
    tree.mkdir(parents=True)
    title = p.fresh("In the lantern").replace("-", " ")
    h = p.rig.host("workshop")
    h.ask("start", cwd=str(tree), title=title, prompt="Say something short")
    p.row(title)
    row = p.until(lambda f: in_list(p, title, f), "it in the list", 20)
    beside = [tidy(l.text) for l in p.now.lines if p.side.holds(l.seen.x + 2, l.seen.cy) and abs(l.rect.cy - row.rect.cy) < 6]
    expect(beside == [title], f"its row says {beside}")
    p.move((row.rect.x + 30, row.rect.cy))
    p.see("lantern-room", 4)
    p.press(p.see("Search sessions", inside=head(p)))
    p.type("lantern-room")
    p.until(lambda f: in_list(p, title, f), "it found by its worktree", 5)


@check("B-8", "B-117", "B-118", web=True, s=80)
def table_drawn(p):
    "A table's first row is bold on a ground of its own; a column of long words wraps in the chat's width and a short one is as wide as its words, laid out anew as the window's sized"
    p.go_to("Forty columns, three hundred rows")
    pane = p.pane
    for f in through(p):
        h = f.find("What went wrong", inside=pane, kind="text")
        if h and f.find("log 2", inside=pane) and pane.y + 20 < h.rect.y < pane.bottom - 120:
            break
    else:
        raise Wrong("the table was never in sight")
    p.settle(0.3, 4)
    def look():
        f = p.now
        h = f.find("What went wrong", inside=p.pane, kind="text")
        cell = min((l for l in p.read(f) if l.rect.y > h.rect.bottom and abs(l.rect.x - h.rect.x) < 3), key=lambda l: l.rect.y)
        link = f.find("log 2", inside=p.pane, kind="text")
        return h, cell, link
    h, cell, link = look()
    expect(h.words[0].face != cell.words[0].face, "its head isn't bold")
    expect(p.now.fill(h.rect.x - 3, h.rect.cy) != p.now.fill(cell.rect.x - 3, cell.rect.cy), "its head has no ground of its own")
    expect(link.rect.right <= p.pane.right, "it runs past the chat")
    wide = link.rect.right
    w, tall = p.now.size
    p.resize(w - 160, tall)
    p.settle(0.5, 5)
    f = p.now
    ends = [l for l in p.read(f) if re.match(r"log \d", tidy(l.text))]
    expect(ends and max(l.rect.right for l in ends) <= p.pane.right + 1 and abs(max(l.rect.right for l in ends) - wide) > 60, f"made narrower its last column ends at {ends and max(l.rect.right for l in ends)}, before {wide}, the chat at {p.pane.right}")


@check("P153-1", web=True, own=True, s=100)
def meta_as_one(p):
    "What Meta changes in the left bar in one turn is one bar with one Undo, which takes back all of it"
    from checks.meta import open_meta, ask
    a, group = p.spare(), p.fresh("Lamps")
    ida = p.rig.ids[p.key_of_chat]
    b = p.spare()
    idb = p.rig.ids[p.key_of_chat]
    open_meta(p)
    p.type(f"APP move_chats {json.dumps({'chats': [ida], 'group': group})}")
    p.key("shift+enter")
    p.type(f"APP rename_chat {json.dumps({'chat': idb, 'title': group + ' renamed'})}")
    p.key("cmd+enter")
    p.until(lambda f: re.search(r"\d+ changes? in the left bar", f.words()), "the bar", 20)
    p.settle(0.5, 6)
    said = re.findall(r"(\d+) changes? in the left bar", p.now.words())
    expect(said == ["2"], f"it says {said}")
    p.press(p.need("Undo"))
    p.gone("in the left bar", 4)
    p.until(lambda f: p.rig.host("workshop").chats()[idb].get("title") == b, "the name back", 6)


@check("P185-1", web=True, s=80)
def places_picked(p):
    "No model in the list says its provider or host after its name"
    p.mine()
    top = Rect(p.edge, 0, 2000, 46)
    p.on_model("Opus 5.6")
    p.press(p.any("Opus 5.6", inside=top))
    p.see("Search models", 3)
    p.settle(0.3, 4)
    names, heads = [], []
    for _ in range(14):
        for l in p.now.lines:
            if l.rect.y > 60 and tidy(l.text) and tidy(l.text) not in names and l.rect.x > p.now.size[0] * 0.3: names.append(tidy(l.text))
        was = p.now.words()
        l = p.now.find("Search models")
        p.scroll((l.rect.cx, l.rect.bottom + 160), 200)
        p.rest(0.2)
        if p.now.words() == was: break
    expect(len(names) > 6, f"the list has {names}")
    expect(not any(re.search(r"\((MLX|Ollama|LM Studio|Apple)\)", n) for n in names), f"a model's name says its provider: {names}")


@check("P649-1", "P652-1", "P653-1", web=True, s=80)
def docs_list_plain(p):
    "A Bot's docs: plain / between the breadcrumb's parts and no picture on any; in the list beside, a page is its name alone, those under it set in, all rows one height"
    from checks.memory import memory
    panel = memory(p)
    bar = Rect(panel.x, 90, panel.w - 80, 44)
    p.press(p.need("=docs", inside=panel))
    p.press(p.see("=Lamps", 3, kind="text", last=True))
    p.until(lambda f: f.has("goes out", panel), "the page picked", 4)
    p.settle(0.3, 3)
    crumb = p.need("=Lamps", kind="control", inside=bar).rect
    on = sorted((t for t in p.now.texts if abs(t.rect.cy - crumb.cy) < 8 and panel.x < t.rect.cx < crumb.right), key=lambda t: t.rect.x)
    said = [t.text for t in on]
    expect("/" in said and not any(t.icon for t in on), f"the breadcrumb is {said}")
    p.press(p.need("All of the Bot's docs", inside=panel))
    people = p.see("=People", 3, kind="control", inside=panel).rect
    p.settle(0.3, 3)
    say = lambda c: tidy(str(c.name or c.value))
    side = Rect(people.x, people.y - 200, people.w, 500)
    rows = [c for c in p.now.controls if c.rect.w == people.w and abs(c.rect.x - people.x) < 0.6 and c.rect.h < 60 and side.holds(c.rect.cx, c.rect.cy)]
    expect(len(rows) >= 4 and len({round(c.rect.h, 1) for c in rows}) == 1, f"its rows are {[(say(c), c.rect.h) for c in rows]}")
    def of(name):
        c = next((c for c in rows if say(c) == name), None)
        expect(c, f"no {name} among {[say(c) for c in rows]}")
        return sorted((t for t in p.now.texts if c.rect.holds(t.rect.cx, t.rect.cy)), key=lambda t: t.rect.x)
    expect([t.text for t in of("People")] == ["People"], f"People's row has {[t.text for t in of('People')]}")
    lamps, south = of("Lamps"), of("South")
    expect(not lamps[0].icon and lamps[0].text == "Lamps" and [t.text for t in south] == ["South"], "a picture before a page's name")
    expect(south[0].rect.x > lamps[0].rect.x + 6, "the page under Lamps isn't set in")


@check(own=True, s=70)
def opened_starts_host(p):
    "Opened with no host on this computer, the app starts the one that's installed, and its chats come; one that's quit while the app is open stays away"
    import pathlib, shlex, rig as rigs
    env = p.rig.env("workshop")
    p.quit()
    p.rig.stop("workshop")
    at = pathlib.Path(env["BAUDE_BINS"]) / "baude-headless"
    at.parent.mkdir(parents=True, exist_ok=True)
    kept = at.read_bytes() if at.exists() else None
    # (the app's folders aren't the host's in a test: the command has the host's)
    at.write_text("#!/bin/sh\n" + "".join(f"export {k}={shlex.quote(v)}\n" for k, v in env.items() if k == "HOME" or k.startswith("XDG_")) + f"exec {shlex.quote(str(rigs.DAEMON))} \"$@\"\n")
    at.chmod(0o755)
    there = lambda: subprocess.run([at, "list"], env=env, capture_output=True).returncode == 0
    expect(not there(), "a host is there before the app is opened")
    # (as in use: straight to the host's own socket, and not by the rig's line to it, which is there with no host)
    near, p.near = p.near, False
    try:
        p.start()
        p.until(lambda f: there(), "a host, started by the app", 30)
        p.row("Sweep the attic stairs", 30)
        subprocess.run([at, "quit"], env=env, capture_output=True, timeout=20)
        wait_for = time.time() + 14
        while time.time() < wait_for and there(): time.sleep(0.3)
        expect(not there(), "it didn't quit")
        p.rest(13)
        expect(not there(), "one that was quit was started again")
    finally:
        p.near = near
        subprocess.run([at, "quit"], env=env, capture_output=True, timeout=20)
        at.write_bytes(kept) if kept is not None else at.unlink()
        p.rig.start("workshop"); p.rig.save(); p.rig.ready(("workshop",))


@check("P345-1", "P349-1", "P886-1", "P384-1", web=True, own=True, s=100)
def other_host_lost(p):
    "A host that can't be reached: its chats' rows have a crossed-out cloud and no word; Mesh still lists it by its name, dim, with one line that says it can't be connected to and its Rename and Remove"
    title = "Sweep the attic stairs"
    p.settle(0.3, 4)
    row = p.row(title).rect
    on = lambda f: {t.text for t in f.texts if p.side.holds(t.rect.x + 1, t.rect.cy) and abs(t.rect.cy - row.cy) < 12}
    p.settle(0.3, 4)
    was = on(p.now)
    attic_lost(p)
    p.until(lambda f: on(f) - was, "a mark on its row", 25)
    p.rest(0.5)
    more = [t for t in p.now.texts if abs(t.rect.cy - row.cy) < 12 and p.side.holds(t.rect.x + 1, t.rect.cy) and t.text not in was]
    expect(more and all(t.icon for t in more), f"its row says {[t.text for t in more]}")
    from checks.dialogs import pick
    pick(p, "Mesh")
    head = p.see("=Attic", 8, kind="text", last=True).rect
    p.show("Can't connect to Attic at the moment", 12)
    said = [l.text for l in p.now.lines if "Can't connect to" in l.text and l.rect.x >= head.x - 4]
    expect(len(said) == 1, f"it's said {said}")
    icons = [t for t in p.now.texts if t.icon and abs(t.rect.cy - head.cy) < 14 and t.rect.x > head.x]
    expect(len(icons) >= 2, "no Rename and Remove beside its name")
    here = p.need("=Workshop", kind="text", last=True).words[0].ink
    get = p.pixels()
    # (how far its ink stands from its ground: brighter in dark, darker in light)
    dark = lambda r: max(abs(sum(get(r.x + i * 0.5, r.y + j * 0.5)) - sum(get(r.x - 3, r.cy))) for i in range(int(r.w * 2)) for j in range(int(r.h * 2)))
    w = p.need("=Workshop", kind="text", last=True).rect
    expect(dark(head) < dark(w) * 0.8, f"its name is as bright as a host's that's there: {dark(head)}, {dark(w)}, {here}")
    p.key("esc")
    attic_back(p)
    p.until(lambda f: on(f) == was, "the mark gone by itself", 30)


@check("P611-1", "P633-1", "P631-2", "P595-1", web=True, s=80)
def kinds_of_subscription(p):
    "Subscriptions has one Add Subscription, and no heading of a provider its hosts have none of; it asks which kind, a Host row first, and one whose program isn't there is dim and says so"
    from checks.accounts import subscriptions
    subscriptions(p)
    p.show("CLI default", 8)
    p.settle(0.3, 4)
    adds = [c for c in p.now.controls if c.role == "button" and "Add" in c.name]
    expect(len(adds) == 1, f"its buttons to add one: {[c.name for c in adds]}")
    expect(not any(tidy(l.text) == "Antigravity" for l in p.now.lines), "a provider with no subscription has its place")
    p.press(adds[0])
    p.see("Add a Subscription", 3)
    p.settle(0.3, 3)
    top = p.need("Add a Subscription", kind="text").rect
    y = lambda n: next((l.rect.y for l in p.now.lines if tidy(l.text) == n and l.rect.y > top.y), None)
    host, kinds = y("Host"), {n: y(n) for n in ("Claude", "Codex", "Antigravity")}
    expect(host and all(k and k > host for k in kinds.values()), f"Host at {host}, the kinds at {kinds}")
    off = next((l for l in p.now.lines if "ot installed on Workshop" in tidy(l.text) and abs(l.rect.y - kinds["Antigravity"]) < 40), None)
    expect(off, "Antigravity isn't said to be missing")
    p.press((off.rect.x + 4, off.rect.cy))
    p.rest(0.5)
    expect(p.now.find("Add a Subscription"), "one that's missing can be picked")


@check("P292-1", web=True, own=True, s=60)
def file_link_copied(p):
    "A link to a file in a reply is copied as its path, never as an address of Baude's own"
    p.go_to("Fix the slow clock")
    p.say("SAY See [the clock](src/clock.rs:12) for it")
    p.done()
    p.settle(0.3, 5)
    link = p.see("the clock", 5, kind="text", inside=p.pane, last=True)
    p.right(link)
    p.press(p.see("Copy Path", 3))
    p.rest(0.4)
    got = p.copied()
    expect(got.endswith("clock.rs:12") or got.endswith("clock.rs"), f"it copied {got!r}")
    expect("://" not in got and "baude-open" not in got, f"it copied {got!r}")


@check("P294-1", web=True, s=60)
def ask_box_level(p):
    "The box to ask a side question grows with its lines, its button staying level with the last"
    from checks.work import panel, boxes
    p.mine()
    at = panel(p, "Side questions")
    p.press(boxes(p.now, at)[0].rect)
    p.type("one")
    p.rest(0.3)
    def off():
        b = boxes(p.now, at)[0].rect
        line = max((l for l in p.now.lines if l.rect.meets(b) and l.text.strip() and not any(t.icon for t in l.words if hasattr(t, "icon"))), key=lambda l: l.rect.y)
        near = Rect(b.x, b.y - 6, b.w + 60, b.h + 12)
        send = next(c for c in p.now.controls if "Ask (" in str(c.name) + str(c.value) and near.holds(c.rect.cx, c.rect.cy))
        return b.h, send.rect.cy - line.rect.cy
    h, one = off()
    for w in ("two", "three"):
        p.key("shift+enter")
        p.type(w)
    p.rest(0.4)
    tall, three = off()
    expect(tall > h + 8, f"it didn't grow: {h}, {tall}")
    expect(abs(one) < 2 and abs(three) < 2, f"its button is {one:+.1f} pt off the line of one, {three:+.1f} off the last of three")


@check("P471-1", "P510-1", "P601-1", web=True, s=80)
def task_page_bare(p):
    "A task's page has Triggers, Inputs and Runs and nothing of its script; a run that was pressed for has no picture of that"
    from checks.work import panel
    p.go_to("Juniper")
    at = panel(p, "Tasks")
    p.until(lambda f: f.has("Nightly check", at), "the tasks", 6)
    p.press(p.need("Nightly check", kind="text", inside=at))
    p.until(lambda f: f.has("Triggers", at) and f.has("Runs", at), "its page", 5)
    p.press(p.need("=Run", role="button", inside=at))
    p.rest(2)
    p.settle(0.4, 5)
    words = p.now.words(at)
    expect("Inputs" in words and "Form" not in words, f"it says {words[:200]}")
    expect(not re.search(r"\b(def |import |async |await |Script\b)", words), f"its script is there: {words[:300]}")
    runs = p.need("=Runs", kind="text", inside=at).rect
    icons = {t.text for t in p.now.texts if t.icon and at.holds(t.rect.cx, t.rect.cy) and t.rect.y > runs.bottom + 4}
    expect(icons and not any("playback-start" in i for i in icons), f"its runs have {icons}")


def held(p, turns):
    """Scrolled to the top of what's there, with no more able to come."""
    for _ in range(12):
        p.scroll(p.pane, -30000)
        p.rest(0.15)
    p.rest(0.5)
    expect(turns(), "nothing turns at the top while they're fetched")
    expect(not p.now.has("Show earlier"), "it asks to be pressed for them")


@check("P473-1", web=True, own=True, s=80)
def older_on_their_way(p):
    "While older messages are on their way a spinner turns at the top of the chat, and no words; it goes with them there"
    p.go_to("Ten thousand turns")
    p.settle(0.4, 5)
    spot = Rect(p.pane.x + p.pane.w / 2 - 9, p.pane.y + 5, 18, 18)
    def turns():
        """Something moves there with nobody touching it."""
        looks = []
        for _ in range(3):
            get = p.pixels()
            looks.append([get(spot.x + i, spot.y + j) for i in range(18) for j in range(18)])
            p.rest(0.13)
        return sum(a != b for a, b in zip(looks[0], looks[1])) > 8 and sum(a != b for a, b in zip(looks[1], looks[2])) > 8
    expect(not turns(), "something turns there with nothing on its way")
    # (its way stands still, not cut: what's asked for is still on its way)
    pid = p.rig.d["pids"]["link"][0]
    those = [pid, *rigs.family(pid)]
    for one in those: os.kill(one, signal.SIGSTOP)
    try:
        held(p, turns)
    finally:
        for one in those: os.kill(one, signal.SIGCONT)
    p.until(lambda f: not turns(), "it gone once they're there", 40)


def f_ink(_p, name):
    """The accents a switch is of, as Settings has them."""
    return {"Red": "e62d42", "Green": "3a944a", "Purple": "9141ac", "Orange": "ed5b00"}[name]


@check("P154-1", web=True, own=True, s=60)
def accent_blends(p):
    "Another accent picked in Settings: what's in the accent goes from the one to the other through what lies between, and doesn't jump"
    from checks.settings import general
    general(p)
    p.press("Accent Colour: System")
    p.press(p.see("=Red", 3))
    p.see("Accent Colour: Red", 3)
    p.settle(0.4, 4)
    # (its switches that are on are of the accent)
    on = p.see("Collect Telemetry" if p.now.find("Collect Telemetry") else "Full-width text", kind="control").rect
    inks = lambda f: {x[8] for x in f.raw["fill"] if x[8][6:] == "ff"}
    now, between = "Red", set()
    for to in ("Green", "Purple", "Orange", "Green", "Red"):        # (a page that's slow has few frames in 200 ms)
        p.press(f"Accent Colour: {now}")
        p.press(p.see(f"={to}", 3))
        w = p.watch()
        p.see(f"Accent Colour: {to}", 3)
        p.rest(0.6)
        a, b = shade(f_ink(p, now)), shade(f_ink(p, to))
        for f in w.stop().frames:
            between |= {i for i in inks(f) if all(min(x, y) - 2 <= c <= max(x, y) + 2 for c, x, y in zip(shade(i), a, b)) and min(sum(abs(c - x) for c, x in zip(shade(i), e)) for e in (a, b)) > 24}
        now = to
    expect(between, "nothing lay between one and the next")


@check("P637-1", web=True, own=True, s=80)
def access_by_host(p):
    "Access has a Hosts filter; a second host picked in it has a section of its own under its name, and Subscriptions' own filter is as it was"
    from checks.access import page
    page(p, "Access")
    b = p.see("Hosts: ", 6)
    p.settle(0.3, 4)
    names = lambda f: [tidy(l.text) for l in f.lines if tidy(l.text) in ("Workshop", "Attic") and l.rect.y > b.rect.bottom]
    groups = lambda f: sum(tidy(l.text) == "Host Groups" for l in f.lines)
    expect(p.now.has("Attic") is False or "Attic" not in names(p.now), "Attic is there before it's picked")
    p.press(b)
    box = p.see("Search hosts", 3).rect
    p.press(p.see("=Attic", 3, kind="text", inside=Rect(box.x - 40, box.bottom, 340, 240)), mods="shift")
    p.key("esc")
    p.until(lambda f: "Attic" in names(f), "Attic's own section", 8)
    expect(set(names(p.now)) == {"Workshop", "Attic"}, f"its sections: {names(p.now)}")
    p.press(p.see("=Subscriptions", 3, role="button"))
    p.see("Add Subscription", 6)
    expect("Attic" not in str(p.see("Hosts: ", 3).name) + str(p.see("Hosts: ", 3).value), "Subscriptions took Access's filter")


@check("P917-1", "P916-1", web=True, s=90)
def two_whole_chats(p):
    "Two chats side by side are each whole: the one with the keys names the window and what's typed goes to it alone, and pressed, the other has both"
    a, first = p.mine(), p.key_of_chat
    b, second = p.spare(), p.key_of_chat
    other = p.rig.ids[second]
    p.key("ctrl+m")
    p.need("=Rotate")
    p.until(lambda f: f.field, "Meta's box with the keys", 3)
    p.type("APP set_layout " + json.dumps({"layout": {"row": [{"pane": "chat"}, {"kind": "chat", "chat": other}]}}))
    p.key("cmd+enter")
    p.see("Laid out 2 panes", 30)
    p.key("ctrl+m")
    fields = lambda f: sorted((c for c in f.controls if c.role == "field" and c.name == "Message"), key=lambda c: c.rect.x)
    p.until(lambda f: len(fields(f)) == 2, "two boxes", 8)
    p.settle(0.3)
    left, right = fields(p.now)
    named = lambda f: " ".join(tidy(l.text) for l in f.lines if l.rect.bottom < 48 and l.rect.x > 120)
    for at, title, words in ((right, b, "to the second"), (left, a, "to the first")):
        p.press((at.rect.x + 30, at.rect.cy))
        p.until(lambda f: title[:10] in named(f), f"the window named {title}", 4)
        p.type(words)
        p.rest(0.3)
    left, right = fields(p.now)
    expect((left.value, right.value) == ("to the first", "to the second"), f"the boxes have {left.value!r}, {right.value!r}")
    p.key("cmd+enter")
    p.until(lambda f: p.host_has("to the first", chat=first) == 1, "it sent to the first", 10)
    expect(not p.host_has("to the second", chat=second) and fields(p.now)[1].value == "to the second", "the other's went too")


@check("P398-1", web=True, own=True, s=80)
def once_under_its_bot(p):
    "A chat a Bot started on another host is listed once, under that Bot"
    p.go("Juniper")
    words = p.fresh("Rafters")
    p.press(p.box)
    p.type("TOOL mesh start_session " + json.dumps({"host": "Attic", "prompt": f"{words}, please", "title": words, "wait": False}))
    p.key("cmd+enter")
    p.until(lambda f: any(words in (c.get("title") or "") for c in p.rig.host("attic").chats().values()), "it on Attic", 30)
    p.move((p.edge + 300, 300))
    p.settle(0.5, 6)
    rows = lambda f: [l for l in f.lines if l.text.startswith(words[:12]) and p.side.holds(l.rect.x + 2, l.rect.cy)]
    p.until(rows, "it in the list", 8)
    seen, y = 0, None
    p.scroll((p.edge / 2, 500), -20000); p.settle(0.2, 3)
    for _ in range(12):
        seen = max(seen, len(rows(p.now)))
        p.scroll((p.edge / 2, 500), 300); p.rest(0.2)
    expect(seen == 1, f"it's {seen} times in the list")
    p.scroll((p.edge / 2, 500), -20000); p.settle(0.2, 3)
    mine, j = p.row(words[:12]).rect, p.row("Juniper").rect
    # (a Bot's name stands after its picture: what's right under it begins where its other chats do, before the next Bot)
    kid, after = p.row("Water the seedlings").rect, p.row("Willow").rect
    expect(mine.y > j.y and not j.y < after.y < mine.y and abs(mine.x - kid.x) < 1, f"it isn't under Juniper: {mine}, {j}, another of its {kid}, the next Bot {after}")


@check("P464-1", "P893-1", web=True, s=100)
def machine_said(p):
    "Telemetry's Machine has Swap only where there's some, and memory's pressure by a word; each length of time on it is said the one way"
    from checks.settings import general
    general(p)
    p.press("=Telemetry")
    p.see("Tokens by Day", 8)
    p.settle(0.4, 5)
    mid = p.see("Tokens by Day").rect
    lines = []
    for _ in range(40):
        lines += [(round(l.rect.y), l.rect.x, tidy(l.text)) for l in p.now.lines if tidy(l.text)]
        if p.now.find("Host Process"): break
        p.scroll((mid.x + 40, p.now.size[1] * 0.6), 220)
        p.rest(0.25)
    said = [t for _, _, t in lines]
    expect("Load" in " ".join(said) and "Memory" in " ".join(said), f"no Machine: {said[-30:]}")
    import subprocess
    swap = open("/proc/meminfo").read() if os.path.exists("/proc/meminfo") else ""
    has = int((re.search(r"SwapTotal:\s+(\d+)", swap) or [0, 1])[1]) > 0
    expect(("Swap" in said) == has or has, f"Swap is there: {'Swap' in said}; this machine has some: {has}")
    odd = [t for t in said if re.search(r"\b\d+ (seconds|minutes|hours)\b|\b\d+:\d\d:\d\d\b|\b\d{3,}s\b", t)]
    expect(not odd, f"said another way: {odd}")


@check("P625-1", web=True, s=80)
def reply_moves_on(p):
    "An ask opened and answered in words: its tab closes once the reply is with the host; its asker's name opens the chat it came from"
    from checks.inbox import raise_, inbox, box_of, until_host
    title, ask, _chat = raise_(p, body="A long one.\n\n" + "\n\n".join(f"Reason {i} for it." for i in range(40)))
    inbox(p, title)
    p.press(title, kind="text", inside=Rect(p.edge, 130, 2000, 2000))
    tab = lambda f: [l for l in f.lines if l.text.startswith(title[:8]) and l.rect.bottom < 90 and l.rect.x > p.edge]
    p.until(tab, "its tab", 4)
    p.settle(0.3, 4)
    p.press(box_of(p))
    p.type("the brass one")
    p.key("enter")
    a = until_host(p, ask, lambda a: a["status"] == "answered", "the answer")
    expect(a["answer"]["text"] == "the brass one", f"{a['answer']}")
    p.until(lambda f: not tab(f), "its tab closed", 5)


@check("P472-1", "P631-1", "P608-1", web=True, own=True, s=80)
def limits_kept_shown(p):
    "Subscriptions opened again has its limits in its first frames, dim, while its host is asked anew"
    from checks.accounts import subscriptions
    subscriptions(p)
    p.show("64%", 12)
    p.settle(0.4, 5)
    p.key("esc")
    p.gone("Add Subscription", 4)
    p.rest(3)
    p.rig.link("near", "slow")
    w = p.watch()
    subscriptions(p)
    p.show("64%", 4)
    p.rest(2)
    frames = [f for f in w.stop().frames if f.find("Add Subscription")]
    first = next((i for i, f in enumerate(frames) if f.has("64%")), None)
    expect(first is not None and first <= 3, f"its limits came at frame {first} of {len(frames)}")


@check("P891-1", web=True, s=60)
def times_said(p):
    "An ask's time is 09:12 today, with its day's name within the week and as 3 Nov before that, and never a count of days"
    from checks.inbox import inbox, right
    inbox(p)
    seen = set()
    for word in ("Dismissed", "Answered"):
        if b := p.now.find("=" + word, kind="text", inside=right(p)):
            p.press(b)
            p.rest(0.4)
    for _ in range(20):
        for l in p.now.lines:
            if l.rect.x > p.edge and l.rect.y > 90:
                seen |= set(re.findall(r"(?:\b(?:Mon|Tue|Wed|Thu|Fri|Sat|Sun) )?\b\d?\d:\d\d(?: [AP]M)?|\b\d+ (?:days?|hours?|minutes?|weeks?) ago|\byesterday\b|\b\d?\d (?:Jan|Feb|Mar|Apr|May|Jun|Jul|Aug|Sep|Oct|Nov|Dec)\b", tidy(l.text), re.I))
        p.scroll(right(p), 500)
        p.rest(0.15)
    ago = [s for s in seen if "ago" in s or "yesterday" in s.lower()]
    expect(any(":" in s for s in seen) and not ago, f"times are said {sorted(seen)}")


@check("P250-1", web=True, s=60)
def meta_words_picked(p):
    "In Meta a drag from one message to the next picks both, a press with Shift takes it further, and it's copied in the order it's read"
    from checks.meta import open_meta
    open_meta(p)
    for w in ("first lamps", "second wicks"):
        p.until(lambda f: f.field, "its box with the keys", 3)
        p.type(w)
        p.key("cmd+enter")
        p.until(lambda f: any(l.text.startswith(w) and l.rect.bottom < f.field.rect.y for l in f.lines), "it sent", 6)
        p.until(lambda f: not p.is_working(f), "its answer", 20)
    p.settle(0.4, 5)
    a, b = (p.see(w, 3, kind="text", last=False).rect for w in ("first lamps", "second wicks"))
    p.drag((a.x + 1, a.cy), to=(b.x + 30, b.cy + 1))
    with p.held("shift"):
        p.press((b.right + 2, b.cy))
    p.key("cmd+c")
    p.rest(0.3)
    got = p.copied()
    expect(got.startswith("first lamps") and "You asked" in got and got.rstrip().endswith("second wicks"), f"it copied {got!r}")


@check("P524-1", "P538-1", web=True, own=True, s=100)
def usage_after_a_message(p):
    "A subscription by token whose chats have had no turn says its usage comes after a message; the others, with or without limits, don't"
    from checks.accounts import form
    form(p)
    p.press("=Token")
    p.press("Account name")
    p.type("Quarry")
    p.key("tab")
    p.type("sk-ant-oat01-pretend")
    p.key("enter")
    p.gone("Add Claude account", 10)
    mine = p.see("=Quarry", 6, kind="text").rect
    kept = " ".join(f.read_text(errors="replace") for d in ("config", "data", "state") for f in (p.rig.root / d).rglob("*") if f.is_file() and f.stat().st_size < 1 << 20)
    expect("sk-ant-oat01-pretend" in kept, f"the token's kept as {re.findall('.{0,24}pretend', kept)[:3]}")
    try:
        p.show("Usage available after a message", 10)
    except Wrong:
        with contextlib.closing(p.rig.host("workshop")) as h:
            q = next(a for a in h.ask("accounts", what="list")["accounts"] if a["name"] == "Quarry")
            said = h.ask("accounts", what="usage", id=q["id"])
            expect(False, f"kept so: {re.findall('.{0,60}pretend.{0,12}', kept)[:3]}; the host says {({k: said.get(k) for k in ('usage', 'api_key', 'after_turn')})} of {q}")
    p.settle(0.4, 5)
    mine = p.see("=Quarry", 3, kind="text").rect
    said = [l.rect for l in p.now.lines if tidy(l.text) == "Usage available after a message"]
    expect(len(said) == 1 and abs(said[0].y - mine.y) < 40, f"it's said at {said}, Quarry's at {mine}")
    expect(p.now.has("CLI default"), "there's no other to compare it with")


@check("P765-1", web=True, own=True, s=80)
def exhausted_said(p):
    "A chat on a subscription that's used up says so over its box, by its name and when it's back, and the button there opens Subscriptions"
    p.mine()
    h = p.rig.host("workshop")
    other = next(a["id"] for a in h.ask("accounts", what="list")["accounts"] if a["name"] == "Harbour")
    over = lambda f: next((tidy(l.text) for l in f.lines if "is exhausted" in l.text and l.rect.x > p.edge and l.rect.bottom < p.box.rect.y + 2), None)
    expect(not over(p.now), "it says so before")
    h.ask("accounts", what="use", session=p.now.page, id=other)
    said = p.until(over, "that it's used up", 20)
    expect(re.match(r"Subscription Harbour is exhausted, resets in \d+", said), f"it says {said!r}")
    p.press(p.see("=Subscriptions", 3, role="button"))
    p.see("Add Subscription", 5)


@check("P644-1", web=True, own=True, s=80)
def read_before_opens(p):
    "A chat read before opens with what it had though its host can't be asked, and what came meanwhile is added once it can"
    a, one = p.mine(), p.fresh("lamps lit")
    p.say("SAY " + one)
    p.done()
    key = p.now.page
    p.mine()
    p.settle(0.4, 5)
    p.rig.link("near", "cut")
    p.rest(1)
    p.press(p.row(a))
    p.until(lambda f: any(tidy(l.text) == one for l in p.read(f)), "what it had", 6)
    more = p.fresh("wicks trimmed")
    with contextlib.closing(p.rig.host("workshop")) as h:
        h.ask("input", session=key, msg={"type": "user", "message": {"role": "user", "content": "SAY " + more}})
    p.rest(2)
    expect(not any(more in l.text for l in p.read()), "the way to its host isn't cut")
    p.rig.link("near", "ok")
    p.until(lambda f: any(tidy(l.text) == more for l in p.read(f)), "what came meanwhile", 40)


@check("P499-1", web=True, s=60)
def run_form_bare(p):
    "The form to run a task has Cancel and Run and nothing else to press, and its run no mark of a trial"
    from checks.tasks import bot, made, tasks, beside
    bot(p)
    name = made(p, "import baudetask\nbaudetask.say('Took it')\n", form=[{"name": "litres", "label": "Litres", "type": "number", "default": 2}])
    at = tasks(p)
    p.need(name, kind="text", inside=at)
    p.press(beside(p.now, at, "Run", name).rect)
    p.show("Litres", 3)
    p.settle(0.3, 3)
    run, off = p.see("=Run", role="button", last=True).rect, p.see("=Cancel", role="button", last=True).rect
    line = {tidy(str(c.name or c.value)) for c in p.now.controls if c.role == "button" and abs(c.rect.cy - run.cy) < 14 and min(run.x, off.x) - 200 < c.rect.x < max(run.right, off.right) + 60}
    expect(abs(run.cy - off.cy) < 2 and line == {"Run", "Cancel"}, f"it has {line}")
    expect(not re.search(r"\b(dummy|dry|trial|test run)\b", p.now.words(), re.I), "it offers a run that isn't one")
    p.key("enter")
    p.until(lambda f: beside(f, at, ": done", name), "it run", 12)
    expect(not re.search(r"\b(dummy|dry|trial)\b", p.now.words(at), re.I), "its run has a mark")


@check("P232-1", web=True, own=True, s=150)
def one_of_two_cases(p):
    "A model two hosts name in different case is once in the list"
    from checks.frame import served
    for name, body in (("pi-claude", f'exec "{p.rig.root}/bin/claude" "$@"'), ("pi", "exit 1")):
        at = p.rig.root / "bin" / name
        at.write_text(f"#!/bin/sh\n{body}\n")
        at.chmod(0o755)
    for which in ("workshop", "attic"):
        p.rig.stop(which)
        p.rig.start(which)
    p.rig.save()
    p.rig.ready()
    with served("small") as one, served("Small") as two, contextlib.closing(p.rig.host("workshop")) as h, contextlib.closing(p.rig.host("attic")) as far:
        h.ask("endpoint_add", id="alpha", url=one, name="Alpha")
        far.ask("endpoint_add", id="alpha", url=two, name="Alpha")
        def known(which):
            with contextlib.closing(p.rig.host(which)) as other:
                return json.dumps(other.ask("hello")["server"]).lower()
        end = time.time() + 40 * rigs.longer()
        while time.time() < end and not all('openai/alpha/small' in known(w) for w in ("workshop", "attic")):
            time.sleep(0.5)
        p.again()
        p.see("=New session", 20)
        new_chat(p)
        head = Rect(p.edge, 0, 2000, 46)
        def rows(f):
            return [t for t in f.texts if t.text == "Small One" and t.rect.y > 46]
        p.press(p.until(lambda f: next((l.rect for l in f.lines if l.rect.meets(head) and re.search("Opus|Sonnet|Haiku|Fable|Small One", l.text)), None), "its model in the header", 10))
        p.see("Search models", 4)
        p.type("small one")
        p.until(rows, "it in the list", 12)
        p.rest(1)
        expect(len(rows(p.now)) == 1, f"it's in the list {len(rows(p.now))} times")


@check("P630-1", web=True, own=True, s=80)
def mark_goes_in_inbox(p):
    "An ask whose host is lost stays where it is with a crossed-out cloud; the mark goes by itself as its host is back"
    from checks.inbox import inbox, right
    inbox(p, "attic window")
    title = lambda: p.see("Open the attic window?", kind="text", inside=right(p)).rect
    was = title()
    mark = lambda f: next((t for t in f.texts if "no-connection" in (t.icon or "") and t.seen.meets(right(p))), None)
    expect(not mark(p.now), "it's marked with its host there")
    attic_lost(p)
    p.until(mark, "the crossed-out cloud", 20)
    expect(abs(title().y - was.y) < 1, "the ask moved")
    attic_back(p)
    p.until(lambda f: not mark(f), "the mark gone", 30)
    title()


@check("P687-1", web=True, s=60)
def memory_of_its_bot(p):
    "A chat under a Bot has that Bot's Memory in its side panel; a chat under none has no Memory"
    from checks.work import panel
    p.go_to("Water the seedlings")
    at = panel(p, "Memory")
    p.until(lambda f: f.has("I look after the lamps", at), "Juniper's page", 6)
    p.go_to("Repaint the hands")
    p.settle(0.4, 5)
    expect(not p.now.find("=Memory", inside=Rect(at.x, 0, 2000, 130)), "a chat under no Bot has Memory")


@check("P582-1", "P766-1", web=True, own=True, s=90)
def begun_under_a_bot(p):
    "A new session begun under a Bot is on the subscription its header shows and in the Bot's folder, its first message in sight from the press that sends it"
    h = p.rig.host("workshop")
    bot = next(c for c in h.chats().values() if (c.get("bot") or {}).get("name") == "Juniper")
    p.right(p.row("Juniper"))
    p.press(p.see("New session", 1.5, kind="text", last=True))
    p.until(lambda f: in_list(p, "New session", f), "it under the Bot", 3)
    p.settle(0.4, 5)
    p.see("Subscription this chat runs on", 5)
    shown = next(tidy(l.text) for l in p.now.lines if l.rect.bottom < 46 and re.search("default|Harbour", l.text))
    words = p.fresh("Under it")
    p.press(p.box)
    p.type(words)
    w = p.watch()
    p.key("cmd+enter")
    c = None
    end = time.time() + 15 * rigs.longer()
    while not c and time.time() < end:
        c = next((c for c in h.chats().values() if words in (c.get("title") or "") and not c.get("draft")), None)
        p.rest(0.2)
    expect(c, "the host never had it")
    p.done(30)
    frames = w.stop().frames
    first = next(i for i, f in enumerate(frames) if any(words in l.text and l.rect.bottom < p.box.rect.y for l in p.read(f)))
    gone = [i for i, f in enumerate(frames[first:]) if not any(words in l.text for l in p.read(f))]
    expect(not gone, f"its first message went out of sight in {len(gone)} frames")
    expect(c.get("cwd") == bot.get("cwd"), f"it's in {c.get('cwd')}, the Bot in {bot.get('cwd')}")
    name = (c.get("account") or {}).get("name") or "CLI default"
    expect(name in shown, f"its header showed {shown!r}, it runs on {name!r}")


@check("P306-1", web=True, own=True, s=80)
def bot_renamed(p):
    "Rename on a Bot's row renames the Bot, not its conversation"
    me = next(c for c in p.rig.host("workshop").chats().values() if (c.get("bot") or {}).get("name") == "Sorrel")
    p.right(p.row("Sorrel"))
    p.press(p.see("=Edit", 2, kind="text", last=True))
    p.press(p.see("Rename", 3, kind="text", last=True))
    p.rest(0.4)
    p.key("cmd+a")
    p.type("Tamarisk")
    p.key("enter")
    p.until(lambda f: f.find("=Tamarisk", inside=p.side), "the new name in the list", 6)
    now = p.rig.host("workshop").chats()[me["id"]]
    expect(now["bot"]["name"] == "Tamarisk" and now.get("title") == me.get("title"), f"the host has {now['bot']['name']!r}, {now.get('title')!r}")


@check("P396-1", web=True, own=True, s=60)
def menu_of_a_gone_row(p):
    "A row's menu open as its chat goes elsewhere: nothing is done to another chat, and the app goes on"
    title = p.spare()
    key = p.rig.ids[p.key_of_chat]
    p.go_to("Fix the slow clock")
    p.right(p.row(title))
    p.see("Archive", 2, kind="text", last=True)
    was = {i: (c.get("title"), c.get("archived")) for i, c in p.rig.host("workshop").chats().items() if i != key}
    p.rig.host("workshop").ask("archive", session=key)
    p.rest(3)
    p.shot("menu-of-a-gone-row.png")
    p.rest(1)
    now = {i: (c.get("title"), c.get("archived")) for i, c in p.rig.host("workshop").chats().items() if i != key}
    expect(all(now.get(i) == v for i, v in was.items()), f"another chat changed: {[(was[i], now.get(i)) for i in was if now.get(i) != was[i]]}")
    p.key("esc")
    expect(p.rig.host("workshop").chats()[key].get("archived"), "its chat isn't archived")
    p.until(lambda f: not in_list(p, title, f), "its row gone", 12)
    p.press(p.box)
    p.type("still here")
    p.until(lambda f: p.box.value == "still here", "the app going on", 3)


@check("P184-1", web=True, s=80)
def host_form_plain(p):
    "The form to add a host has its fields and nothing that explains linking or ssh"
    from checks.meta import open_meta, ask
    open_meta(p)
    ask(p, 'APP open_form {"form": "add_host"}')
    p.until(lambda f: not p.is_working(f), "the turn's end", 20)
    p.settle(0.4, 5)
    top = p.until(lambda f: next((l.rect.y for l in f.lines if re.match(r"Add (a )?host", l.text, re.I) and l.rect.x > p.edge and l.rect.y > 60), None), "the form", 5)
    said = [tidy(l.text) for l in p.now.lines if l.rect.y >= top and l.rect.x > p.edge]
    expect(any(c.role == "field" and c.rect.y > top for c in p.now.controls), "it has no field")
    expect(not [t for t in said if len(t.split()) > 8 or "link" in t.lower()], f"it explains: {said}")


@check("P816-1", web=True, s=60)
def no_end_strip(p):
    "Scrolled up in a long chat, nothing over its foot leads back to the end: that's the scrollbar's"
    p.go_to("Ten thousand turns")
    p.settle(0.4, 5)
    low = Rect(p.edge, p.box.rect.y - 60, 2000, 58)
    p.scroll(p.pane, -6000)
    p.settle(0.4, 5)
    over = [c for c in p.now.controls if c.role == "button" and low.holds(c.rect.cx, c.rect.cy) and re.search(r"end|latest|bottom|newest|down", f"{c.name} {c.value}", re.I)]
    expect(not over and not any(tidy(l.text) in ("End", "Jump to end") for l in p.now.lines), f"there's {[(c.name, c.value) for c in over]}")


@check("P200-1", "P291-1", "P944-1", web=True, s=100)
def side_rows_level(p):
    "The rows of Subagents and of Processes are one size, edge to edge; what runs says what it's at, what ended says nothing its icon does, one that was stopped too"
    from checks.work import panel, row_of
    p.mine()
    p.say("SHELLS")
    p.show("All five are running", 20)
    at = panel(p, "Processes")
    p.until(lambda f: f.has("Watch the log", at), "the commands", 6)
    p.settle(0.4, 5)
    rows = lambda: sorted({(round(c.rect.x, 1), round(c.rect.w, 1), round(c.rect.h, 1)) for c in p.now.controls if c.seen.meets(at) and c.rect.w > at.w * 0.8 and 20 < c.rect.h < 80})
    said = p.now.words(at)
    expect(not re.search(r"\b(interrupted|completed|done|succeeded)\b", said, re.I), f"a word says what an icon does: {said[:300]}")
    sizes = rows()
    expect(len(sizes) == 1, f"its rows are {sizes}")
    p.say("AGENTS 2 60")
    p.press(p.need("Subagents", inside=Rect(at.x, 0, 2000, 130)))
    p.until(lambda f: f.words(at).count("Reading part") >= 2, "what each is at", 20)
    p.rest(0.6)                             # (what runs turns its wheel: it's never still)
    agents = rows()
    expect(len(agents) == 1 and abs(agents[0][1] - sizes[0][1]) < 1 and agents[0][0] == sizes[0][0], f"subagents' rows are {agents}, processes' {sizes}")
    # (cut off with their host: the stand-in's go on over a turn that's stopped)
    p.rig.bounce("workshop", 1)
    p.until(lambda f: "Reading part" not in f.words(at), "they ended", 30)
    expect("interrupted" not in p.now.words(at).lower(), f"it says so in words: {p.now.words(at)[:300]}")
    p.settle(0.4, 5)
    expect(rows() == sizes, f"with one line each, subagents' rows are {rows()}, processes' {sizes}")


@check("P133-1", web=True, s=80)
def agent_in_its_cutout(p):
    "A subagent's chat in the side panel is on the ground the main chat has, set in from the panel as that is from the window"
    from checks.work import agents
    at = agents(p, "AGENTS 2 4")
    p.done(40)
    p.settle(0.4, 5)
    p.press("Read the clock", inside=at, kind="text")
    p.until(lambda f: f.has("general-purpose", at), "its page", 5)
    p.settle(0.4, 5)
    get = p.pixels()
    chat, page = get(p.pane.x + 6, p.pane.cy), get(at.cx, at.bottom - 90)
    panel_ = get(p.now.size[0] - 3, 100)
    expect(chat == page, f"the chat's on {chat}, its on {page}")
    expect(page != panel_, "it's not set in: the panel's edge has the same ground")
    top = next((y for y in range(48, 400) if get(at.cx, y) == page), None)
    left = next((x for x in range(int(at.x) - 16, int(at.x) + 60) if get(x, at.bottom - 90) == page and x > p.box.rect.right + 6), None)
    expect(top and left, "no edge of it was found")


@check("P407-1", web=True, s=80)
def bots_not_agents(p):
    "Menus and pages speak of Bots and chats, never of agents"
    from checks.dialogs import pick
    from checks.settings import general
    seen = []
    def look(where):
        p.settle(0.3, 4)
        seen.extend((where, tidy(l.text)) for l in p.now.lines if re.search(r"\bagents?\b", l.text, re.I) and not (l.rect.x < p.edge and l.rect.y > 280))
        seen.extend((where, tidy(f"{c.name} {c.value}")) for c in p.now.controls if re.search(r"\bagents?\b", f"{c.name} {c.value}", re.I) and c.role == "button")
    new_chat(p)
    look("a new chat")
    p.press(p.any("open-menu", "=Menu")); look("the main menu"); p.key("esc")
    p.right(p.row("Juniper")); look("a Bot's menu"); p.key("esc")
    p.right(p.row("Repaint the hands")); look("a chat's menu"); p.key("esc")
    p.press("Inbox", inside=Rect(0, 40, p.edge, 200)); look("the Inbox")
    general(p); look("Settings"); p.key("esc")
    seen = [x for x in seen if not x[1].startswith("Shared: the docs and skills every agent")]     # (the tip says so in the Rust app too)
    expect(not seen, f"it says {seen[:6]}")


@check("B-3", web=True, own=True, s=80)
def fork_under(p):
    "A fork of a chat is under the chat it came from in the left bar, set in, and says only what's its own of its name"
    title = p.mine()
    of = p.rig.ids[p.key_of_chat]
    p.say("SAY a first word")
    p.done()
    h = p.rig.host("workshop")
    h.ask("start", cwd=h.chats()[of]["cwd"], title=f"{title} (its other way)", prompt="Say something short", fork_from=of)
    row = p.until(lambda f: f.find("its other way", kind="text", inside=p.side), "the fork in the list", 20).rect
    p.settle(0.4, 5)
    row = p.now.find("its other way", kind="text", inside=p.side)
    over = in_list(p, title)
    expect(over, "the chat it came from isn't in sight")
    expect(tidy(row.text) == "its other way", f"it says {row.text!r}")
    expect(0 < row.rect.y - over.rect.y < 40 and row.rect.x > over.rect.x + 8, f"the fork is at {row.rect}, the chat it came from at {over.rect}")


@check("P157-1", web=True, own=True, s=60)
def page_edit_card(p):
    "An edit Meta proposes of a page has a card that opens its change: the old line on red, the new on green"
    from checks.meta import open_meta
    open_meta(p)
    p.type('TOOL app propose_edit {"page": "p1", "old_text": "The harbour lamp is green", "new_text": "The harbour lamp is amber"}')
    p.key("cmd+enter")
    line = p.until(lambda f: next((l for l in f.lines if re.search(r"[Pp]ropose|[Ee]dit", l.text) and any(n in ("Diff", "Input") for n in card_buttons_at(f, l))), None), "its card", 20)
    b = card_buttons_at(p.now, line)
    p.press(b.get("Diff") or b["Input"])
    p.settle(0.4, 5)
    at = {w: max((l for l in p.now.lines if w in l.text and "TOOL" not in l.text and "old_text" not in l.text and l.rect.y > line.rect.bottom), key=lambda l: l.rect.y, default=None) for w in ("lamp is green", "lamp is amber")}
    expect(all(at.values()), f"its change isn't there: {p.now.words()[-500:]}")
    get = p.pixels()
    old, new = (get(l.rect.right + 12, l.rect.cy) for l in at.values())
    expect(old[0] > max(old[1:]) + 3 and new[1] > new[0] + 3, f"the old line stands on {old}, the new on {new}")


def card_buttons_at(f, line):
    return {c.value or c.name: c for c in f.controls if c.role == "button" and abs(c.rect.cy - line.rect.cy) < 9}


@check("P585-1", web=True, s=60)
def codex_under_gpt(p):
    "In the list of models Codex's are under GPT, its own default one too"
    p.mine()
    top = Rect(p.edge, 0, 2000, 46)
    p.press(p.any("Opus", "Sonnet", "Haiku", "Fable", inside=top))
    p.see("Search models", 3)
    p.settle(0.3, 3)
    p.type("codex")
    p.settle(0.4, 3)
    said = [tidy(l.text) for l in sorted(p.now.lines, key=lambda l: l.rect.y) if 90 < l.rect.y < p.now.size[1] and l.rect.x > p.edge]
    p.shot("codex-under-gpt.png")
    expect("GPT" in said, f"no GPT over them: {said[:20]}")
    expect(not any(w == "Codex" for w in said[:said.index("GPT")]), f"Codex is before GPT: {said[:20]}")
    expect(len(said) > said.index("GPT") + 1, "nothing's under GPT")


@check("P797-1", web=True, own=True, s=90)
def at_in_a_large_folder(p):
    "@ in a chat begun in a folder of eight thousand files, no Git over it, has the one named by its letters in a moment"
    big = p.rig.root / "home/attic-boxes"
    for i in range(80):
        d = big / f"box-{i:02}/inner"
        d.mkdir(parents=True)
        for k in range(100):
            (d / f"thing-{i:02}-{k:03}.txt").touch()
    (big / "box-41/inner/quillwort-lamp.txt").touch()
    title = p.fresh("In the boxes").replace("-", " ")
    p.rig.host("workshop").ask("start", cwd=str(big), title=title, prompt="Say something short")
    p.go(title)
    p.done()
    p.press(p.box)
    began = time.time()
    p.type("@quillwort")
    p.until(lambda f: [r for r in names_rows(p, f) if any("quillwort-lamp" in l.text for l in r)], "the one file of its name", 6)
    first = time.time() - began
    p.key("esc")
    p.key("cmd+a")
    p.key("backspace")
    began = time.time()
    p.type("@thing-79")
    p.until(lambda f: len([r for r in names_rows(p, f) if any("thing-79" in l.text for l in r)]) >= 3, "those of another name", 6)
    again = time.time() - began
    expect(first < 4 * p.slow and again < 2 * p.slow, f"the list took {first:.1f} s, then {again:.1f} s")


@check("P463-1", web=True, own=True, s=90)
def cli_missing(p):
    "A program its host hasn't, Antigravity's, has its row from Dependencies in Subscriptions, with what installs it and a Copy, and no raw error; the same as on Dependencies"
    from checks.accounts import subscriptions
    subscriptions(p)
    def how(f):
        r = next((t.rect for t in f.texts if t.text.startswith("Antigravity") and t.seen.h > 4 and t.rect.y > 60), None)
        said = tidy(" ".join(t.text for t in sorted(f.texts, key=lambda t: t.rect.x) if r and abs(t.rect.cy - r.cy) < 16 and t.rect.x > r.right + 4 and not t.icon))
        return said if len(said) > 8 else None
    try: said = p.until(how, "Antigravity's row with what installs it", 20)
    except Wrong: raise Wrong(f"no row with what installs it: {[(t.text, str(t.rect)) for t in p.now.texts if 'ntigrav' in t.text or 'curl' in t.text]}")
    expect("install" in said or "http" in said, f"it says {said!r}")
    expect(not re.search(r"No such file|ENOENT|os error|errno", p.now.words()), "a raw error's shown")
    p.press(p.see("=Dependencies", 5, role="button"))
    there = p.until(how, "it on Dependencies", 12)
    expect(there[:20] == said[:20], f"there it's {there!r}, in Subscriptions {said!r}")


@check("P702-1", web=True, s=90)
def groups_of_subscriptions(p):
    "Subscriptions grouped by Provider, the same button pressed again groups them no more; in a narrow window nothing is past its edge"
    from checks.accounts import subscriptions
    subscriptions(p)
    p.show("64%", 12)
    heads = lambda f: [tidy(l.text) for l in f.lines if tidy(l.text) == "Claude"]
    press = lambda: (p.press(p.see("=Provider", role="button", last=True)), p.settle(0.3, 4))
    was = len(heads(p.now))
    press()
    one = len(heads(p.now))
    press()
    expect(abs(one - was) == 1 and len(heads(p.now)) == was, f"its heading was there {was}, {one}, {len(heads(p.now))} times")
    p.resize(620, 700)
    p.settle(0.5, 5)
    p.show("64%", 6)
    p.shot("subscriptions-narrow.png")
    out = [c.name or c.value for c in p.now.controls if c.role == "button" and c.seen.w > 0 and c.rect.right > p.now.size[0] + 0.5]
    out += [l.text for l in p.now.lines if l.seen.w > 0 and l.rect.right > p.now.size[0] + 0.5]
    expect(not out, f"past the window's edge: {out[:6]}")


@check("P945-1", "P693-1", web=True, s=80)
def ask_said_briefly(p):
    "An ask in the Inbox says whose it is by its chat's name on its host, with no word its icon says; dismissed without a word to its chat, it says so"
    from checks.inbox import raise_, inbox, host_ask
    title, ask, chat = raise_(p)
    inbox(p, title)
    about = lambda f: [tidy(l.text) for l in f.lines if l.rect.x > p.edge and " on Workshop" in tidy(l.text)]
    said = p.until(about, "whose it is", 6)
    expect(any(t.startswith(chat[:12]) for t in said) and not any(re.match(r"(?i)(from|chat|session)\b", t) for t in said), f"it says {said}")
    host_ask(p, ask, "inbox_dismiss", quiet=True)
    p.press(p.see("Dismissed", 4, inside=Rect(p.edge, 40, 2000, 2000)))
    p.show("Dismissed without telling", 8)


@check("B-34", "P236-1", web=True, own=True, s=80)
def keys_in_a_page(p):
    "With the keys in the message box Ctrl+B folds the left bar and brings it back, Ctrl+Alt+B the side panel, Ctrl+F finds in the chat, and Escape stops a turn (Ctrl+N is the browser's own)"
    p.mine()
    p.press(p.box)
    box = lambda f: next((c.rect for c in f.controls if c.role == "field" and c.name == "Message"), Rect(0, 0, 0, 0))
    x = p.box.rect.x
    p.key("ctrl+b")
    p.until(lambda f: 0 < box(f).x < x - 150, "the left bar away", 4)
    p.key("ctrl+b")
    p.until(lambda f: abs(box(f).x - x) < 1, "the left bar back", 4)
    wide = p.box.rect.right
    p.key("ctrl+alt+b".replace("alt", "opt"))
    p.until(lambda f: 0 < box(f).right < wide - 200, "the side panel", 4)
    p.key("ctrl+opt+b")
    p.until(lambda f: abs(box(f).right - wide) < 1, "the side panel away", 4)
    p.press(p.box)
    p.key("ctrl+f")
    p.until(lambda f: f.field and "ind" in f.field.name, "Find with the keys", 4)
    p.key("esc")
    p.say("STEPS 30 1")
    p.until(lambda f: p.is_working(f), "it working", 10)
    p.rest(1)
    p.key("esc")
    p.done(12)


@check("P472-1", "P608-1", web=True, own=True, s=80)
def usage_read_anew(p):
    "Subscriptions shown again asks its host again, the last reading greyed meanwhile, and in full once it's been read"
    from checks.accounts import subscriptions
    subscriptions(p)
    p.show("64%", 12)
    p.settle(0.5, 6)
    strong = lambda f: max((int(t.ink[6:8] or "ff", 16) for t in f.texts if tidy(t.text) == "Week"), default=0)
    full = strong(p.now)
    p.key("esc")
    p.gone("Add Subscription", 4)
    p.rest(1)
    p.rig.link("near", "slow")
    w = p.watch()
    subscriptions(p)
    p.rest(4)
    p.settle(0.5, 6)
    seen = [strong(f) for f in w.stop().frames if f.find("Add Subscription") and strong(f)]
    p.rig.link("near", "ok")
    expect(seen and min(seen) < full - 40, f"it's never greyed while it's read again: {sorted(set(seen))}, {full} before")
    expect(strong(p.now) == full, f"read, it's {strong(p.now)}, {full} before")

@check("P865-1", web=True, own=True, s=80)
def foot_gives_way(p):
    "With things running in the background and the side panel open, the line under the box fits the narrow chat: what's running is cut short, nothing stands over anything"
    from checks.work import panel
    p.mine()
    p.say("SHELLS")
    p.show("All five are running", 20)
    p.settle(0.4, 5)
    whole = [l for l in under_box(p) if re.search(r"running|process|background", l.text, re.I)]
    expect(whole, f"the foot doesn't say what's running: {[l.text for l in under_box(p)]}")
    panel(p, "Processes")
    p.resize(860, 700)
    p.settle(0.5, 6)
    p.shot("foot-gives-way.png")
    foot = sorted((t for t in p.now.texts if t.seen.w > 1 and t.rect.y > p.box.rect.bottom - 1 and p.box.rect.x - 4 < t.rect.x < p.box.rect.right), key=lambda t: t.rect.x)
    expect(len(foot) >= 3 and foot[-1].seen.right <= p.box.rect.right + 6, f"it goes on past the chat: {foot and foot[-1].seen}, the box ends at {p.box.rect.right}")
    over = [(a.text, b.text) for a, b in zip(foot, foot[1:]) if b.seen.x < a.seen.right - 1 and a.text != b.text]     # (the meter's words are drawn twice, on its fill and off it)
    expect(not over, f"one stands over another: {over}")
    now = sum(t.seen.w for t in foot if re.search(r"running|process|background", t.text, re.I))
    expect(now < whole[0].rect.w - 20, f"what's running is as wide as before: {now:.0f} of {whole[0].rect.w:.0f}")


@check("P568-1", web=True, own=True, s=80)
def picture_buttons(p):
    "An ask's buttons with pictures are large framed pictures, each over a button as wide with its label: the picture opens large, the button answers"
    from checks.inbox import inbox, right
    inbox(p, "Which poster for the launch?")
    p.press("Which poster for the launch?", kind="text", inside=Rect(p.edge, 170, 2000, 2000))
    p.until(lambda f: f.field and f.field.name.startswith("Answer this"), "its page", 6)
    p.settle(0.3, 6)
    labels = lambda f: {n: next((c.rect for c in f.controls if c.role == "button" and tidy(c.name or c.value) == n and c.rect.w > 200), None) for n in ("Blue", "Amber")}
    for _ in range(8):
        if all(labels(p.now).values()) and all(r.bottom < p.now.size[1] - 60 for r in labels(p.now).values()): break
        p.scroll((right(p).cx, 300), 250)
        p.settle(0.2, 3)
    blue, amber = labels(p.now).values()
    expect(blue and amber, f"no wide buttons Blue and Amber: {[(c.name, round(c.rect.w)) for c in p.now.controls if c.role == 'button'][-12:]}")
    expect(abs(blue.y - amber.y) < 1 and abs(blue.w - amber.w) < 1 and blue.w >= 234, f"they are at {blue} and {amber}")
    pics = [Rect(*x[:4]) for x in p.now.raw["pic"]]
    over = [r for r in pics if blue.x - 2 <= r.cx <= blue.right + 2 and blue.y - 340 < r.cy < blue.y and r.h > 80]
    expect(over, f"no picture over Blue: {[str(r) for r in pics][:6]}")
    p.shot("picture-buttons.png")
    p.press((over[-1].cx, over[-1].cy))
    p.until(lambda f: re.search(r"\d / \d", f.words()), "it large", 5)
    p.key("esc")
    p.settle(0.4, 5)
    p.press(labels(p.now)["Blue"])
    p.until(lambda f: not all(labels(f).values()), "it answered", 8)


@check("P689-1", web=True, own=True, s=90)
def cut_one_waits(p):
    "A chat whose turn its host's restart cut off is among the Inbox's Pending, with Continue, and pressed it goes on and leaves"
    from checks.inbox import inbox, look_for, reach, right
    chat = p.mine()
    p.say("STEPS 40 1")
    p.until(lambda f: p.is_working(f), "it working", 10)
    p.rest(2)
    p.rig.bounce("workshop", 1)
    p.show("Continue", 25, inside=p.pane)
    inbox(p)
    look_for(p, chat)
    reach(p, "Pending", kind="control")
    p.see(chat[:20], 8, kind="text", inside=right(p))
    p.settle(0.6, 8)
    p.press(p.see("=Continue", 4, inside=right(p)))
    p.until(lambda f: not f.find("=Continue", inside=right(p)), "it gone from Pending", 12)
    p.until(lambda f: p.host_has("Continue where you left off") == 1, "its chat told to go on", 8)


@check("P306-1", web=True, own=True, s=90)
def bots_by_date(p):
    "Sorted by date a Bot sits among the chats by its time, one that's just been written to over those of days ago"
    title = p.mine()
    p.press(p.see("All groups", inside=head(p)))
    p.press(p.see("=Updated", 2, kind="text"))
    p.settle(0.3, 5)                    # (the open chat stays in sight, however far down the days have it)
    p.scroll((p.side.w / 2, 500), -20000)
    p.until(lambda f: any(f.find("=" + d, kind="text", inside=p.side) for d in ("Today", "Yesterday", "Older")), "days for headings", 5)
    p.go_to("Sorrel")
    p.say("SAY good morning")
    p.until(lambda f: any(tidy(l.text) == "good morning" for l in p.read(f)), "its answer", 15)
    p.go_to(title)
    p.say("SAY and to you")
    p.until(lambda f: any(tidy(l.text) == "and to you" for l in p.read(f)), "its answer", 15)
    while p._turned(p.side, -20000): pass
    p.settle(0.4, 5)
    p.shot("bots-by-date.png")
    at = lambda f, n: (lambda l: l and l.rect.y)(in_list(p, n, f))
    p.until(lambda f: at(f, title) and at(f, "Sorrel") and at(f, title) < at(f, "Sorrel"), "what was written to last over Sorrel", 15)
    y = {n: at(p.now, n) for n in (title, "Sorrel")}
    juniper = p.now.find("Juniper", kind="text", inside=p.side)
    expect(not juniper or y["Sorrel"] < juniper.rect.y, f"Sorrel, just written to, is under Juniper: {y}, {juniper and juniper.rect}")
    over = [c for c in p.now.lines if p.side.holds(c.seen.x + 2, c.seen.cy) and y["Sorrel"] < c.rect.y and tidy(c.text) in ("Where should they go?", "May I list the files?", "Streaming slowly")]
    expect(over, "no chat stands under the Bot: it isn't among them")

@check("P306-1", web=True, own=True, near=True, s=90)
def memory_host_away(p):
    "A Bot's Memory whose host can't be reached stays, greyed, with a line that says so, and takes no writing; it goes as the host's back"
    from checks.memory import memory
    panel = memory(p)
    was = p.see("I look after the lamps", kind="text", inside=panel)
    get = p.pixels()
    bright = lambda get, r: max(max(get(r.x + k / 2, r.y + q / 2)) for k in range(int(min(r.w, 120) * 2)) for q in range(int(r.h * 2)))
    full = bright(get, was.rect)
    p.rig.link("near", "cut")
    # (the Mac app's own host is its daemon, and it says so)
    p.show("Lost the connection to daemon" if isinstance(p, Desktop) else "Can't connect to Workshop", 40)
    p.go_to("Willow")
    p.go_to("Juniper")
    p.until(lambda f: "Showing the last saved copy" in tidy(f.words(panel)), "a line that says so", 12)
    p.settle(0.5, 5)
    p.shot("memory-host-away.png")
    now = p.see("I look after the lamps", 3, kind="text", inside=panel)
    dim = bright(p.pixels(), now.rect)
    expect(dim < full - 40, f"it isn't greyed: {dim}, {full} before")
    p.press((now.rect.x + 20, now.rect.cy))
    p.type("zzq")
    p.rest(4)
    expect("zzq" not in p.now.words(panel), "it takes writing")
    p.rig.link("near", "ok")
    p.until(lambda f: bright(p.pixels(), p.see("I look after the lamps", 3, kind="text", inside=panel).rect) > full - 20, "it whole again", 40)
    p.rest(1)
    expect("zzq" not in p.now.words(panel), "what was typed at it meanwhile went in as its host was back")


@check("P158-1", web=True, own=True, s=80)
def meta_model_row(p):
    "Meta's model in Settings lists what this machine's Claude has, and the effort beside it has the levels of the one picked"
    from checks.settings import general
    general(p)
    p.settle(0.3, 4)
    from checks.record_rows import meta_line
    line = lambda: sorted(p.until(meta_line, "Meta's line", 4), key=lambda c: c.rect.x)
    p.press(line()[0])
    p.see("Search models", 4)
    p.settle(0.3, 3)
    for name in ("Opus 5.6", "Haiku 4.5"):
        p.until(lambda f: any(tidy(l.text).startswith(name) for l in f.lines if l.seen.h > 4), name, 3)
    p.type("opus 5.6")
    p.settle(0.3, 3)
    p.key("enter")
    p.until(lambda f: not f.find("Search models"), "the list away", 3)
    p.settle(0.5, 3)
    p.press(line()[-1])
    p.settle(0.4, 3)
    said = {tidy(l.text) for l in p.now.lines if l.seen.h > 4}
    p.shot("meta-effort.png")
    expect({"Low", "Medium", "High"} <= said or {"Low effort", "Medium effort", "High effort"} <= said, f"its levels aren't listed: {sorted(said)[:40]}")


@check("P269-1", web=True, own=True, s=90)
def side_code_tall(p):
    "With the text made much larger, a block of code in the side panel is as tall as its words: none is cut above or below"
    from checks.settings import general
    from checks.work import shells, buttons, row_of
    at = shells(p)
    log = row_of(p.now, at, "Watch the log")
    general(p)
    p.scroll("=Accent Colour", 400)
    for _ in range(6):
        p.press(p.see("Text Scale +", 3))
    p.key("esc")
    p.settle(0.5, 5)
    panel = Rect(p.box.rect.right + 10, 100, 2000, 2000)
    row = p.until(lambda f: f.find("Watch", kind="text", inside=panel), "its row", 5)
    p.press(min((c for c in p.now.controls if "Show this process's output" in tidy(c.name + " " + str(c.value))), key=lambda c: abs(c.rect.cy - row.rect.cy)))
    words = p.until(lambda f: f.find("tail -f", kind="text", inside=panel), "its command", 6)
    p.settle(0.5, 5)
    words = p.now.find("tail -f", kind="text", inside=panel)
    expect(words.rect.h > log.rect.h, f"the words are no larger: {words.rect}, {log.rect} before")
    expect(words.seen.h > words.rect.h - 0.6, f"its command is cut: {words.seen} of {words.rect}")
    behind = [Rect(*x[:4]) for x in p.now.raw["fill"] if Rect(*x[:4]).holds(words.rect.cx, words.rect.cy) and x[2] < panel.w and x[2] > words.rect.w and x[3] < 200]
    box = min(behind, key=lambda r: r.h, default=None)
    expect(box and box.h >= words.rect.h + 8, f"its block is {box}, its words {words.rect}")


@check("P528-1", web=True, own=True, s=80)
def typed_in_settings(p):
    "What's being typed in a row of Settings, its caret and where the page is scrolled to stay as the page is written anew under it"
    from checks.settings import general, another_writes
    general(p)
    p.press(p.see("=Dependencies", 3, role="button"))
    p.settle(0.4, 5)
    p.scroll((p.now.size[0] / 2, 400), 4000)
    p.settle(0.4, 5)
    boxes = lambda f: [c for c in f.controls if c.role == "field" and c.seen.h > 8 and 160 < c.rect.x < 900 and c.rect.y > 80 and "Message" not in c.name]
    if not boxes(p.now): p.press(p.any("Add a decider", "Add Decider", "Add…", "=Add"))
    box = p.until(lambda f: (boxes(f) or [None])[-1], "a box to type in", 5)
    p.press(box)
    p.key("cmd+a")
    p.type("Ada of the")
    p.until(lambda f: f.field and f.field.value == "Ada of the", "it typed", 4)
    at = p.now.field.rect.y
    another_writes(p, {"accent": "orange"})
    p.rest(1)
    p.type(" lamps")
    p.until(lambda f: f.field and f.field.value == "Ada of the lamps", "the rest of it in the same box", 4)
    expect(abs(p.now.field.rect.y - at) < 1, "the page moved under it")


@check("P551-1", web=True, own=True, s=90)
def draft_through_a_drop(p):
    "What's typed as the connection is lost stays this one's and is saved by itself once it's back, though another device wrote meanwhile"
    p.mine()
    chat = p.rig.ids[p.key_of_chat]
    p.press(p.box)
    p.rig.link("near", "cut")
    p.type("written in the dark")
    p.rest(1.5)
    with contextlib.closing(p.rig.host("workshop")) as h:
        with contextlib.suppress(RuntimeError): h.ask("draft_save", session=chat, text="from the phone", epoch=0, head="phone")
    p.rig.link("near", "ok")
    p.rest(4)
    p.until(lambda f: "written in the dark" in p.box.value, "what was typed, in its box", 20)
    kept = lambda: any("written in the dark" in f.read_text(errors="replace") for d in ("data", "state") for f in (p.rig.root / d).rglob("*") if f.is_file() and f.stat().st_size < 1 << 21)
    p.until(lambda f: kept(), "its host having it", 20)


@check("P582-1", web=True, own=True, s=90)
def begun_under_a_far_bot(p):
    "A new session under a Bot of another host is begun there, in the Bot's folder and under it, its first message in sight from the press that sends it"
    with contextlib.closing(p.rig.host("attic")) as h:
        bot = next(c for c in h.chats().values() if (c.get("bot") or {}).get("name") == "Willow")
    p.go_to("Willow")
    p.right(p.row("Willow"))
    p.press(p.see("New session", 1.5, kind="text", last=True))
    p.until(lambda f: in_list(p, "New session", f), "it under the Bot", 3)
    p.settle(0.4, 5)
    words = p.fresh("Far under it")
    p.press(p.box)
    p.type(words)
    w = p.watch()
    p.key("cmd+enter")
    found = []
    def there(_):
        with contextlib.closing(p.rig.host("attic")) as h:
            found[:] = [c for c in h.chats().values() if words in (c.get("title") or "") and not c.get("draft")]
        return found
    p.until(there, "it on the Bot's host", 20)
    p.done(30)
    frames = w.stop().frames
    first = next(i for i, f in enumerate(frames) if any(words in l.text and l.rect.bottom < p.box.rect.y for l in p.read(f)))
    gone = [i for i, f in enumerate(frames[first:]) if not any(words in l.text for l in p.read(f))]
    expect(not gone, f"its first message went out of sight in {len(gone)} frames")
    expect(found[0].get("cwd") == bot.get("cwd"), f"it's in {found[0].get('cwd')}, the Bot in {bot.get('cwd')}")


@check("D-1", web=True, own=True, s=120)
def over_its_reply(p):
    "A message whose answer was lost on the way, its turn over before the connection's back, stands over its reply and not under it"
    p.mine()
    for how in ("taken", "cut"):
        words, reply = p.fresh("lamps"), p.fresh("lit")
        p.press(p.box)
        p.type(f"SAY {reply} {words}")
        if how == "taken": p.rig.link("near", "taken", words)
        p.key("cmd+enter")
        if how == "cut":
            p.until(lambda f: p.host_has(words) >= 1, "its host having it", 10)
            p.rig.link("near", "cut")
        p.rest(6)
        p.rig.link("near", "ok")
        def lines(f):
            sent = [l for l in p.read(f) if l.text.startswith("SAY " + reply)]
            said = [l for l in p.read(f) if l.text.startswith(reply)]
            return sent and said and (sent[-1].rect.y, said[-1].rect.y, len(sent), len(said))
        p.until(lines, "it and its reply", 30)
        p.rest(4)
        p.settle(0.5, 6)
        a, b, n, m = lines(p.now)
        expect(a < b and n == 1 and m == 1, f"{how}: it's at {a:.0f}, its reply at {b:.0f}; {n} and {m} of them")


@check("P125-1", web=True, own=True, s=240)
def active_elsewhere(p):
    "A chat Claude's own app is writing says it's active elsewhere and has no box, and has it back a minute after; one a terminal's writing keeps its box and says nothing"
    env = p.rig.env("workshop")
    home = pathlib.Path(env["HOME"])
    folder = pathlib.Path(env["CLAUDE_CONFIG_DIR"]) / "projects" / re.sub(r"[^A-Za-z0-9]", "-", os.path.realpath(home))
    folder.mkdir(parents=True, exist_ok=True)
    asked = {"cli": p.fresh("asked at a terminal"), "claude-desktop": p.fresh("asked in its app")}
    ids = {"cli": "77777777-2222-4333-8444-000000000001", "claude-desktop": "77777777-2222-4333-8444-000000000002"}
    n = {k: 0 for k in ids}
    def says(entry, who, words):
        n[entry] += 1
        with open(folder / f"{ids[entry]}.jsonl", "a") as f:
            f.write(json.dumps({"type": who, "uuid": ids[entry][:-2] + f"{n[entry] + 10:02}", "message": {**({"id": f"msg_{entry}{n[entry]}"} if who == "assistant" else {}), "role": who, "content": [{"type": "text", "text": words}]}, "timestamp": time.strftime("%Y-%m-%dT%H:%M:%S.000Z", time.gmtime()), "cwd": str(home), "entrypoint": entry, "sessionId": ids[entry]}) + "\n")
    for e in ids:
        says(e, "user", asked[e])
        says(e, "assistant", "It is.")
    # (its app's own record of it: without one it's a terminal's)
    own = (pathlib.Path(env["XDG_CONFIG_HOME"]) / "Claude" if env.get("XDG_CONFIG_HOME") else home / "Library/Application Support/Claude") / "claude-code-sessions/a/b"
    own.mkdir(parents=True, exist_ok=True)
    (own / "local_1.json").write_text(json.dumps({"sessionId": "local_1", "cliSessionId": ids["claude-desktop"], "cwd": str(home), "title": asked["claude-desktop"]}))
    host = p.rig.host("workshop")
    p.until(lambda f: all(i in host.chats() for i in ids.values()), "both known to the host", 90)
    p.rest(1)
    p.press("All groups", inside=head(p))
    first = p.see("Search groups", 1.5).rect
    p.press(p.see("=Desktop", 2, kind="text", inside=Rect(first.x - 40, first.bottom, 300, 60), last=True))
    p.key("esc")
    line = "This session is currently active elsewhere"
    has_box = lambda f: any(c.role == "field" and c.name == "Message" for c in f.controls)
    for e in ids:
        p.press(p.see(asked[e], 6, kind="text", inside=p.side))
        p.show("It is.", 8)
        for k in range(3):
            says(e, "assistant", f"More of it, {k}.")
            p.show(f"More of it, {k}.", 15)
        p.settle(0.5, 5)
        if e == "cli":
            expect(has_box(p.now) and not p.now.has(line), "one a terminal writes has no box, or says it's active elsewhere")
        else:
            p.until(lambda f: f.has(line) and not has_box(f), "the line, and no box", 6)
    p.until(lambda f: has_box(f) and not f.has(line), "its box back once it's quiet", 100)


@check("P870-2", web=True, own=True, s=120)
def group_of_the_open(p):
    "A chat begun while one group is picked is in that group; put in another, that's its group: it leaves the list, though it's open, and is back with its new group picked too"
    a, b, words = p.fresh("shelf"), p.fresh("rack"), p.fresh("lamps")
    for name in (a, b):
        title = p.spare()
        menu(p, title)
        p.move(p.see("Move to Group", kind="text"))
        p.press(p.see("New Group", 2, kind="text"))
        p.until(lambda f: f.field and f.field.role == "field", "a box for its name", 2)
        p.type(name)
        p.key("enter")
        p.rest(0.6)
    def pick(name, over, mods=""):
        p.press(over, inside=head(p))
        p.see("Search groups", 2)
        p.type(name)
        at = p.until(lambda f: next((l for l in reversed(f.lines) if tidy(l.text) == name and l.rect.y > head(p).y), None), "it in the groups", 3)
        p.press((at.rect.cx, at.rect.cy), mods=mods)
        p.rest(0.3)
        p.key("esc")
        p.rest(0.3)
    pick(a, "All groups")
    p.press(p.need("New session", 2))
    p.settle(0.4, 4)
    p.press(p.box)
    p.type(f"SAY yes {words}")
    p.key("cmd+enter")
    named = lambda f: next((l for l in f.lines if words in l.text and l.rect.x < p.edge and l.rect.y > p.side.y), None)
    p.until(named, "it in the list, in the group picked", 20)
    p.done(30)
    p.until(named, "it still there", 5)
    p.move((p.edge + 300, 300))
    p.rest(0.4)
    mine = tidy(p.see(words, 3, kind="text", inside=p.side).text)
    try:
        menu(p, mine)
    except Wrong:
        def opens(t):
            try: menu(p, t)
            except Wrong: return False
            p.key("esc"); p.rest(0.4)
            return True
        c = next(({k: c.get(k) for k in ("id", "draft", "state", "group", "title", "taken_up", "spawned_by")} for c in p.rig.host("workshop").chats().values() if words in (c.get("title") or "")), None)
        other, again = opens(title), opens(mine)
        p.again()
        expect(False, f"its menu doesn't open; another's {other}, again {again}, after a restart {opens(mine)}; {c}")
    p.move(p.see("Move to Group", 2, kind="text"))
    p.press(p.until(lambda f: next((l for l in reversed(f.lines) if tidy(l.text) == b), None), "the other group", 3))
    p.until(lambda f: not named(f), "it out of the list, though open", 5)
    expect(p.now.has(words, p.pane), "it isn't open any more")
    pick(b, p.any("Groups (1)", "=" + a, inside=head(p)), "cmd")
    p.until(named, "it back, its new group picked too", 5)


@check("P837-1", web="only", own=True, s=90)
def reply_with_files(p):
    "A picture and a PDF given to an ask's reply stand over its box, one can be taken off, and they go with the words; the chat's own box has none of them"
    from checks.inbox import raise_, inbox, box_of, until_host
    from checks.web_files import paste, drop
    title, ask, chat = raise_(p)
    inbox(p, title)
    p.press(box_of(p))
    p.settle(0.3, 4)
    paste(p, "png('image.png')")
    p.until(lambda f: f.find("Remove"), "the pasted picture over the box", 8)
    at = box_of(p).rect
    drop(p, "png('harbour.png')", (int(at.cx), int(at.cy)))
    p.see("Remove harbour.png", 8)
    drop(p, "t.items.add(new File(['%PDF-1.4 lamp'], 'tides.pdf', { type: 'application/pdf' }))", (int(at.cx), int(at.cy)))
    p.see("Remove tides.pdf", 8)
    p.shot("reply-files.png")
    p.press("Remove harbour.png")
    p.gone("Remove harbour.png")
    p.press(box_of(p))
    words = p.fresh("with a picture")
    p.type(words)
    p.key("enter")
    a = until_host(p, ask, lambda a: a["comments"], "the reply")
    sent = a["comments"][0].get("attachments") or a["comments"][0].get("files") or []
    expect(words in json.dumps(a["comments"][0]) and len(sent) == 2, f"what went with it: {json.dumps(a['comments'][0])[:300]}")
    p.go_to(chat)
    p.settle(0.4, 5)
    under = Rect(p.box.rect.x, p.box.rect.y - 80, p.box.rect.w, 120)
    expect(not p.now.find("Remove tides.pdf", inside=under), "they're on the chat's own box")


@check("P940-1", web=True, own=True, s=80)
def no_kind_word(p):
    "A row of the @ list says what it is by its icon alone: its name, and a file's folder or a chat's as one short place, never the kind in words"
    import git_repo
    git_repo.make(p.rig.root)
    p.go_to("Fix the slow clock")
    p.press(p.box)
    said = {}
    for typed, name in (("Repaint", "Repaint the hands"), ("clock.p", "clock.py"), ("wall-c", "wall-colour"), ("ferry", "ferry")):
        p.type("@" + typed)
        row = p.until(lambda f: next((r for r in names_rows(p, f) if any(name in l.text for l in r)), None), name, 10)
        said[name] = [tidy(l.text) for l in row if not l.text.startswith("Answer this in words")]     # (the line over the box, of an ask in that chat)
        p.key("esc")
        p.key("cmd+a"); p.key("backspace")
    rest = {k: " ".join(v).replace(k, "", 1) for k, v in said.items()}
    kinds = re.compile(r"\b(chat|session|file|branch|pod|database|folder)\b", re.I)
    expect(not any(kinds.search(v) for v in rest.values()), f"a kind's said in words: {said}")
    expect(all(v.count("/") <= 2 for v in rest.values()), f"a place isn't short: {said}")


@check("P310-1", web=True, own=True, s=80)
def tabs_open_and_shut(p):
    "The browser's bar has New tab, and a row of tabs only while there are two or more; the one in front has its close beside its name, which shuts that one, and with one left the row's gone and its page is there"
    from checks.browser import panel_of, open_page, drawn, asked, address
    panel = panel_of(p)
    open_page(p, panel, "http://127.0.0.1/harbour")
    drawn(p, panel)
    under = Rect(panel.x, 0, panel.w, 200)
    named = lambda f, n: next((l for l in f.texts if tidy(l.text) == n and under.holds(l.rect.cx, l.rect.cy)), None)
    expect(not named(p.now, "Harbour"), "one tab has a row of its own")
    p.press(p.need("New tab", inside=panel))
    asked(p, "new_tab")
    p.rest(0.4)
    open_page(p, panel, "http://127.0.0.1/lamps")
    p.until(lambda f: named(f, "Harbour") and named(f, "Lamps"), "both in a row", 8)
    p.settle(0.4, 5)
    mine, other = named(p.now, "Lamps").rect, named(p.now, "Harbour").rect
    shut = [c for c in p.now.controls if c.rect.w < 26 and abs(c.rect.cy - mine.cy) < 10 and c.rect.x > panel.x]
    expect(len(shut) == 1 and 0 < shut[0].rect.x - mine.right < 60 and not mine.x < other.x < shut[0].rect.x, f"its close is at {[c.rect for c in shut]}, its name at {mine}, the other at {other}")
    p.press(shut[0])
    asked(p, "close_tab")
    p.until(lambda f: not named(f, "Lamps") and not named(f, "Harbour"), "the row gone with one left", 8)
    p.until(lambda f: "harbour" in str(address(p, panel).value), "the other's address", 5)
