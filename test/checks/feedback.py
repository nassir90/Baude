"""Send Feedback: what's written, pictured and marked, and where it goes. Nothing leaves the machine: Rig.filing's gh only writes down what it's asked."""
import json, re, time
from checks import *
from checks.reading import word_at
from person import Wrong


def ready(p):
    """A host that files into acme/notes, back after its restart, and one of its chats open."""
    p.rig.filing()
    p.see("Water the seedlings", 25)
    p.press("Water the seedlings")
    p.until(lambda f: f.lines and p.box, "the chat", 8)
    p.settle(0.4, 6)


def to_ongoing(p):
    """Ongoing Feedback by the main menu, which scrolls where the window's lower than it."""
    p.press("Main menu")
    p.see("Full-width text", 4)
    p.settle(0.3, 3)
    if not p.now.find("Ongoing Feedback"): p.scroll("Full-width text", 500)
    p.press("Ongoing Feedback")


def to_list(p):
    """Back to the list, where a narrow window shows it or the one picked."""
    if p.now.find("Back"): p.press("Back")


def went(p):
    """It's filed, and the app says so: what was said till then if it doesn't."""
    said, end = [], time.time() + 30 * rigs.longer()
    while time.time() < end:
        for l in p.now.lines:
            if re.match("Feedback saved|Filed as|Saved, and", l.text) and l.text not in said: said.append(l.text)
        if any(x == "Filed as an issue on acme/notes" for x in said): return
        time.sleep(0.03)
    raise Wrong(f"the app never said it's filed, only {said}; gh made {len(p.rig.filed())}")


def opened(p):
    ready(p)
    p.key("cmd+.")
    p.see("Feedback", kind="text")
    p.see("Mark regions on this capture", 20)


@check("7-20", "6-305", "7-15", "2-76", "6-302", own=True, s=180, web=True)
def feedback_note(p):
    "Its key opens the note with a picture of the window, ⌘↩ saves it, and it's filed once with its Markdown"
    opened(p)
    p.type("# Title"); p.key("enter"); p.type("**bold**"); p.key("enter"); p.type("- item"); p.key("enter"); p.type("next")
    p.key("cmd+enter")
    p.gone("Attach open chat transcripts")
    went(p)
    p.see("Open issue")
    made = p.rig.filed()
    expect(len(made) == 1, f"{len(made)} issues were made")
    body = made[0]["body"]
    expect("# Title\n**bold**\n- item\n- next" in body, f"the note was filed as {body[:200]!r}")
    expect("theme: " in body and "session: " in body, "its context names no theme or session")
    expect("Transcript of" not in body, "a transcript went with it, unasked")


@check("6-307", "4-114", own=True, s=180, web=True)
def feedback_region(p):
    "A region dragged on the capture is kept, counted on it, and its words go with the issue"
    opened(p)
    p.type("Look here")
    p.press("Mark regions on this capture")
    p.see("Drag over what you mean")
    w, h = p.now.size
    p.drag((w * .2, h * .35), (w * .7, h * .7))
    p.press("Done")
    p.see("1 region")
    p.key("cmd+enter")
    went(p)
    body = p.rig.filed()[-1]["body"]
    expect("### Region 1 of capture 1" in body and "## Capture 1" in body, f"the issue has no region: {body[:300]!r}")


@check("feedback", own=True, s=180, web=True)
def feedback_elsewhere(p):
    "A note written on a chat whose host has nowhere to file is filed by the host that has"
    p.rig.filing()
    p.see("Water the seedlings", 25)
    p.go_to("Read the old log, upstairs 14")
    p.key("cmd+.")
    p.see("Mark regions on this capture", 20)
    p.type("From the attic")
    p.key("cmd+enter")
    went(p)
    made = p.rig.filed()
    expect(len(made) == 1 and "From the attic" in made[0]["body"], f"{len(made)} issues were made")


@check("6-306", own=True, s=180, web=True)
def feedback_draft(p):
    "A note closed with Escape is there when it's opened again, after the app starts again too; Cancel lets go of it"
    opened(p)
    words = p.fresh("half a thought")
    p.type(words)
    p.rest(0.7)
    p.key("esc")
    p.gone("Attach open chat transcripts")
    p.key("cmd+.")
    p.see(words, kind="text")
    p.again()
    p.see("Water the seedlings", 25)
    p.key("cmd+.")
    p.see(words, 20, kind="text")
    expect(sum(l.text == "click to mark regions" for l in p.now.lines) <= 1, "another capture was taken over the one kept")
    p.press("=Cancel")
    p.key("cmd+.")
    p.see("Feedback", kind="text")
    p.lack(words)


@check("6-307", own=True, s=180, web=True)
def feedback_kept(p):
    "A note that can't be filed is kept, and said so"
    # (one goes through first: where it can't be said where notes go, there's only that it's saved)
    opened(p)
    p.type("the first")
    p.key("cmd+enter")
    p.until(lambda f: len(p.rig.filed()) == 1, "the first filed", 30)
    p.gone("Attach open chat transcripts")
    p.rig.filing(up=False)
    p.key("cmd+.")
    p.see("Attach open chat transcripts", 10)
    p.type("no way through")
    p.key("cmd+enter")
    p.see("it'll be filed on acme/notes when it can be", 10)
    expect(len(p.rig.filed()) == 1, "it was filed")


@check("feedback", own=True, s=180, web=True)
def feedback_ongoing(p):
    "Ongoing Feedback lists what's open by where it stands, shows one with its rounds and pictures, and asks before a merge"
    ready(p)
    p.rig.ongoing()
    to_ongoing(p)
    p.see("The hour hand jumps at midnight", 15)
    p.see("The bell rings twice")
    p.lack("Make it a sundial")
    p.press("The clock's hands are the same length", kind="text")
    p.see("The minute hand is a third longer now.")
    p.see("The clock at noon")
    if not p.now.find("Not there before this fix"): p.scroll("The clock at noon", 250)
    p.see("Not there before this fix")
    if not p.now.find("12/1/1-after.png"): p.scroll("Not there before this fix", -150)
    p.press("12/1/1-after.png")
    p.see("Close (Esc)", 4)
    p.see("1-after.png", kind="text")
    p.see("2 / 3")
    p.key("esc")
    p.gone("Close (Esc)", 3)
    p.press("=Merge")
    p.see("Merge the fix for notes#12?")
    p.press("=Cancel")
    p.gone("Merge the fix for notes#12?")
    to_list(p)
    p.press("=All")
    p.see("Make it a sundial")


@check("1-97", own=True, s=180)
def feedback_on_disk(p):
    "Ongoing Feedback follows the notes Baude saved on this computer: one that comes, is filed, resolved or goes, with the picked one kept"
    import shutil
    ready(p)
    p.rig.ongoing()
    notes = p.rig.root / "apps" / p.name / "data/baude/feedback"
    def note(name, said, minute):
        at = notes / name
        at.mkdir(parents=True)
        (at / "capture-1.png").write_bytes(rigs.png(640, 400, (74, 140, 196)))
        (at / "feedback.md").write_text(f"# Feedback 2026-12-01 10:{minute}\n\n{said}\n\n## Context\n\n- Window 640x400\n")
        return at
    one = note("20261201-100000", "The chime is too loud\nIt wakes the cat.", "00")
    to_ongoing(p)
    p.press(p.see("The chime is too loud", 15))
    p.see("It wakes the cat.")
    p.settle(0.4, 4); p.shot(f"note-saved-{'light' if p.light else 'dark'}-{p.now.size[0]:.0f}.png")
    to_list(p)
    p.see("The hour hand jumps at midnight", 5)
    began = time.time()
    two = note("20261201-110000", "The strap is short", "05")
    p.see("The strap is short", 3)
    took = time.time() - began
    # (a busy machine tells of a folder's change late now and then, but not each time)
    for n in range(1, 3):
        if took < 0.5: break
        began = time.time()
        more = note(f"20261201-11000{n}", f"The strap is short, again {n}", "05")
        p.see(f"The strap is short, again {n}", 3)
        took = min(took, time.time() - began)
        shutil.rmtree(more)
        p.gone(f"The strap is short, again {n}", 3)
    if not p.now.find("It wakes the cat."): p.press("The chime is too loud")
    p.see("It wakes the cat.")
    (one / "resolution.md").write_text("Quieter **now**.\n")
    p.see("Quieter now.", 3)
    p.see("It wakes the cat.")
    p.see("Resolved 20")
    p.settle(0.4, 4); p.shot(f"note-resolved-{'light' if p.light else 'dark'}-{p.now.size[0]:.0f}.png")
    (two / "issue.json").write_text(json.dumps({"number": 11, "url": "https://github.com/acme/notes/issues/11", "repo": "acme/notes"}))
    to_list(p)
    p.see("The hour hand jumps at midnight", 5)
    p.gone("The strap is short", 3)
    p.press("The hour hand jumps at midnight", kind="text")
    p.settle(0.4, 4); p.shot(f"note-filed-{'light' if p.light else 'dark'}-{p.now.size[0]:.0f}.png")
    shutil.rmtree(one)
    to_list(p)
    p.press("=All")
    p.gone("The chime is too loud", 3)
    expect(took < 0.5 * rigs.longer(), f"a new note took {took:.2f} s to be listed")


@check(own=True, s=180)
def reports_told(p):
    "Baude tells this computer's host of itself while it collects: its process, chats opened and sent to, and what was used, a minute at a time"
    p.press(p.see("Water the seedlings", 25))
    p.until(lambda f: f.lines and p.box, "the chat", 8)
    p.say("hello there")
    to_ongoing(p)
    h = p.rig.host()
    def read(): return h.ask("telemetry_read", what=["events", "metrics", "counters"], **{"from": time.time() - 600})
    def of(r, kind): return [e for e in r.get("events") or [] if e.get("app") == "baude" and e.get("kind") == kind]
    end = time.time() + 90 * rigs.longer()
    while time.time() < end:
        r = read()
        if of(r, "turn_sent") and any(c.get("app") == "baude" for c in r.get("counters") or []): break
        time.sleep(1)
    h.close()
    expect(of(r, "chat_opened") and of(r, "chat_front") and of(r, "turn_sent"), f"events: {str(r.get('events'))[:600]}")
    mine = [c for c in r.get("counters") or [] if c.get("app") == "baude"]
    expect(any(x["name"].startswith("MainMenu.menu/") for c in mine for x in c["counts"]), f"counters: {str(r.get('counters'))[:600]}")
    expect(str(p.p.pid) in str(r.get("metrics")), f"its process isn't sampled: {str(r.get('metrics'))[-600:]}")


def asked_gh(p, *args):
    """What gh has been asked that begins so."""
    return [c for c in map(json.loads, (p.rig.root / "gh.log").read_text().splitlines()) if c["args"][:len(args)] == list(args)]


def picked(p, title):
    ready(p)
    p.rig.ongoing()
    to_ongoing(p)
    p.press(p.see(title, 15, kind="text"))
    p.settle(0.4, 4)


@check(own=True, s=180, web=True)
def feedback_answered(p):
    "Send on what's ready says it on the issue"
    picked(p, "The clock's hands are the same length")
    p.see("Ask for changes")
    p.press("Ask for changes", kind="text")
    p.type("longer still")
    p.press("=Send")
    p.until(lambda f: asked_gh(p, "issue", "comment"), "the words on the issue", 15)
    expect("longer still" in json.dumps(asked_gh(p, "issue", "comment")[0]), f"it said {asked_gh(p, 'issue', 'comment')[0]}")


@check(own=True, s=180, web=True)
def feedback_discarded(p):
    "Discard asks first, then its PR is closed"
    picked(p, "The clock's hands are the same length")
    p.press("=Discard")
    p.see("PR #21 is closed and its branch deleted")
    expect(not asked_gh(p, "pr", "close"), "closed before it was asked")
    p.press([l for l in p.now.lines if l.text == "Discard" and l.rect.y < 600][-1])
    p.until(lambda f: asked_gh(p, "pr", "close"), "the PR closed", 15)


@check(own=True, s=180, web=True)
def feedback_fixed_here(p):
    "Fix here starts a round on that computer"
    picked(p, "The hour hand jumps at midnight")
    p.press("=Fix here")
    # (with a gh that only writes down what it's asked, the round ends at once: that it's begun is all there is to see)
    p.until(lambda f: list((p.rig.root / "data/baude/fixes").rglob("fix.json")), "a round begun there", 20)


def pictures(f):
    """How many captures the note has."""
    return sum(l.text.count("click to mark regions") for l in f.lines)


@check(own=True, s=180, web=True)
def feedback_bar(p):
    "+ puts the note away for a bar along the foot: go to another chat, Capture, and the note has a second picture and what was typed; Cancel brings it back with none"
    opened(p)
    p.type("two of them")
    p.press("Add a screen capture: go to it, then press Capture")
    p.see("Feedback: go to what you want to show, then capture it", 4)
    p.lack("two of them")
    p.press("Ask about the frost")
    p.settle(0.4, 5)
    p.shot(f"bar-{'light' if p.light else 'dark'}-{p.now.size[0]:.0f}.png")
    p.press("=Capture")
    p.see("Drag over what you mean", 15)
    p.press("=Done")
    p.see("two of them", 5)
    p.settle(0.4, 4)
    two = pictures(p.now)
    expect(two == 2, f"{two} pictures, not 2")
    p.press("Add a screen capture: go to it, then press Capture")
    p.see("Feedback: go to what you want to show, then capture it", 4)
    p.press("=Cancel")
    p.see("two of them", 5)
    p.settle(0.4, 4)
    expect(pictures(p.now) == 2, "Cancel changed the pictures")



@check("2-77", own=True, s=180, web=True)
def feedback_transcripts(p):
    "A note has no chat transcript unless its box is ticked, and the box is off again the next time"
    opened(p)
    p.type("without it")
    p.key("cmd+enter")
    p.until(lambda f: len(p.rig.filed()) == 1, "the first filed", 30)
    p.key("cmd+.")
    p.see("Attach open chat transcripts", 10)
    p.settle(0.4, 5)
    p.type("with it")
    p.press("Attach open chat transcripts")
    p.settle(0.3, 3)
    p.key("cmd+enter")
    p.until(lambda f: len(p.rig.filed()) == 2, "the second filed", 30)
    p.key("cmd+.")
    p.see("Attach open chat transcripts", 10)
    p.settle(0.4, 5)
    p.type("without it again")
    p.key("cmd+enter")
    p.until(lambda f: len(p.rig.filed()) == 3, "the third filed", 30)
    has = ["Transcript of" in x["body"] for x in p.rig.filed()]
    expect(has == [False, True, False], f"the three have a transcript: {has}")


@check("6-308", own=True, s=240, web=True)
def feedback_renews(p):
    "Ongoing Feedback shows a status that was changed elsewhere, with nothing pressed"
    ready(p)
    p.rig.ongoing()
    to_ongoing(p)
    p.see("The hour hand jumps at midnight", 15)
    at = p.rig.root / "gh.lists"
    lists = json.loads(at.read_text())
    for x in lists["issue"]:
        if x["number"] == 11: x["title"] = "The hour hand stays put"
    at.write_text(json.dumps(lists))
    p.see("The hour hand stays put", 130)


@check("P820-1", own=True, s=180, ways=(DARK,))
def feedback_not_kept(p):
    "A note that can't be kept on this computer is filed straight from memory; with no host there either, it stays open and says why"
    import os
    opened(p)
    kept = p.rig.root / "apps" / p.name / "app"
    os.chmod(kept, 0o500)
    try:
        p.type("nowhere to keep it")
        p.key("cmd+enter")
        p.until(lambda f: len(p.rig.filed()) == 1, "it filed all the same", 30)
        expect("nowhere to keep it" in p.rig.filed()[0]["body"], "it was filed without its words")
        p.rig.stop("workshop")
        p.rest(2)
        p.key("cmd+.")
        p.see("Attach open chat transcripts", 10)
        p.settle(0.4, 5)
        p.type("nor a host")
        p.key("cmd+enter")
        p.until(lambda f: "permission to save the file" in " ".join(l.text for l in f.lines), "why it wasn't kept", 6)
        p.shot("feedback-not-kept.png")
        p.see("nor a host", 3)
        p.see("Attach open chat transcripts", 3)
    finally:
        os.chmod(kept, 0o700)


@check("P820-1", own=True, s=180, ways=(DARK,))
def feedback_disk_full(p):
    "With no room on this computer's disk the note is filed straight, its box open till it is; not filed either, it stays open and says why"
    p.see("New session")
    p.quit()
    p.more["BAUDE_FAKE_DISK_FULL"] = "1"
    p.start()
    opened(p)
    p.type("filed straight")
    w = p.watch()
    p.key("cmd+enter")
    p.until(lambda f: len(p.rig.filed()) == 1, "it filed", 90)
    p.gone("Attach open chat transcripts", 5)
    p.rig.filing(up=False)
    p.key("cmd+.")
    p.see("Attach open chat transcripts", 10)
    p.settle(0.4, 5)
    p.type("no room for it")
    p.key("cmd+enter")
    p.see("it'll be filed on acme/notes when it can be", 15)
    w.stop()
    expect(any("The disk is full, so it wasn't saved here" in f.all for f in w.frames), "it didn't say the disk is full")
    p.see("Attach open chat transcripts", 2)
    p.see("no room for it", 2)
    p.shot("feedback-disk-full.png")
    p.rig.filing()
    p.press("=Save")
    p.until(lambda f: len(p.rig.filed()) == 2, "it filed as well", 30)
    p.gone("Attach open chat transcripts", 5)


@check("P240-1", own=True, s=90)
def feedback_linked(p):
    "A link in a reply to an issue of where feedback's filed opens it in Ongoing Feedback, a closed one too; one to a pull request or another repository's issue opens its page"
    ready(p)
    p.rig.ongoing()
    p.say("SAY That was [the numbers](https://github.com/acme/notes/issues/14), then [their gate](https://github.com/acme/other/issues/14) and [its change](https://github.com/acme/notes/pull/21).")
    p.show("its change", 12, inside=p.pane)
    p.done()
    p.rest(1)
    had = len(p.opened())
    for said, page in (("gate", "other/issues/14"), ("change", "notes/pull/21")):
        p.press(word_at(p, said))
        p.until(lambda f: p.opened()[-1:] == [f"https://github.com/acme/{page}"], f"{page} in the browser", 3)
    p.press(word_at(p, "numbers"))
    p.see("Bigger, please.", 15)
    expect(len(p.opened()) == had + 2, f"it was opened elsewhere too: {p.opened()[had:]}")

@check("7-17", "7-19", own=True, s=120)
def feedback_shape(p):
    "Send Feedback has one rounded card. Its note wraps, grows through eighteen lines and then scrolls."
    p.resize(1050, 1000)
    opened(p)
    p.settle(0.4, 6)
    def field():
        expect(p.now.field, "note does not have the keyboard")
        return p.now.field.rect
    empty = field()
    get = p.pixels()
    card = min((Rect(*q[:4]) for q in p.now.raw["fill"]
                if q[0] <= empty.x and q[0]+q[2] >= empty.right - 2 and abs(q[1]-empty.y) <= 2 and q[3] > empty.h),
               key=lambda r: r.w*r.h)
    p.shot(f"feedback-empty-{p.name}.png")
    for x, dx in ((card.x, 1), (card.right, -1)):
        for y, dy in ((card.y, 1), (card.bottom, -1)):
            outside, corner, inside = [get(x+dx*d, y+dy*d) for d in (-3, 1.5, 9)]
            expect(corner == outside and inside != outside, f"at {x},{y} outside {outside}, corner {corner}, inside {inside}")
    p.type("First lantern " + "under the bridge " * 17 + "last lantern")
    p.see("last lantern")
    p.settle(0.3, 4)
    first, last = p.see("First lantern", kind="text").rect, p.see("last lantern", kind="text").rect
    expect(last.y > first.y and first.x >= field().x and last.right <= field().right + 1, f"no wrap inside {field()}: {first}, {last}")
    for i in range(5):
        p.key("enter")
        p.type(f"More light {i}")
    p.settle(0.4, 5)
    expect(field().h > empty.h and p.now.has("First lantern") and p.now.has("More light 4"), "the note did not grow with the words")
    p.shot(f"feedback-grown-{p.name}.png")
    p.key("cmd+a")
    p.type("Start here")
    for i in range(17):
        p.key("enter")
        p.type(f"Row {i}")
    p.settle(0.4, 5)
    full = field()
    top = p.see("Start here", kind="text").rect
    expect(top.y >= full.y and p.see("Row 16", kind="text").rect.bottom <= full.bottom, "eighteen lines do not fit")
    p.key("enter")
    p.type("Past the end")
    p.settle(0.4, 5)
    expect(abs(field().h - full.h) < 1 and p.see("Past the end", kind="text").rect.bottom <= full.bottom and p.see("Row 0", kind="text").rect.y <= top.y + 3, "the nineteenth line did not scroll the note")
