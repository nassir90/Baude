"""What the phone's app came to do between 25 December and version 0.1.247 (nassir90/Baude, the number by each), under a finger in the page."""
import contextlib, json, re
from checks import *
from .phone import Finger, finger, lone, send, side, fits, at_home, said, pick_menu, paste_picture
from .phone_rows import Each

BOX = lambda f: next((c for c in f.controls if c.role == "field" and c.rect.y > 300 and c.rect.w > 200 and c.rect.h > 24), None)


def reload(p, h, title):
    """The page opened anew, on that chat."""
    p.again()
    p.rest(1)
    if at_home(p.now) or not p.now.has(title):
        h.open(title)


@finger("P341-1", "D-13", own=True, s=90, light=False)
def box_over_makers(p):
    "A new session's words and picture stay in its box as its model's changed for another maker's, and back (#2210)"
    h = Finger(p)
    h.list()
    h.tap(p.see("=New session", kind="text"))
    box = p.until(BOX, "its box", 8)
    h.tap(box)
    words = p.fresh("What grows here")
    p.type(words)
    paste_picture(p)
    pic = lambda f: next((c for c in f.controls if "Remove" in said(c)), None)
    p.until(pic, "the picture in the box", 6)
    for name in ("GPT 5.4", "Opus 5.6"):
        head = next(l for l in p.now.lines if re.match(r"Opus|Sonnet|Haiku|Fable|GPT|Default", l.text) and l.rect.y < 110)
        h.tap(head)
        p.see("Search models", 5)
        p.settle(0.4, 5)
        h.tap(p.see("Search models"))
        p.type(name)
        p.settle(0.4, 4)
        row = p.until(lambda f: next((l for l in f.lines if l.text == name and l.rect.y > f.find("Search models").rect.bottom), None), name + " in the list", 5)
        w = p.watch()
        h.tap(row)
        p.until(lambda f: not f.find("Search models"), "the list shut", 4)
        p.until(lambda f: any(l.text.startswith(name) and l.rect.y < 110 for l in f.lines), name + " in the header", 6)
        p.rest(1.5)
        w.stop()
        expect(p.now.has(words), f"its words went with {name}: {p.now.all[-300:]}")
        expect(pic(p.now), f"its picture went with {name}")


@finger("7-3", "D-1", own=True, s=90, light=False)
def waiting_once(p):
    "A message to a chat whose subscription is off is there once, as waiting, in every frame; Edit brings it back, and it goes once when it's on again (#2237)"
    h = Finger(p)
    lone(p, h)
    with contextlib.closing(p.rig.host()) as host:
        host.ask("accounts", what="disable", id="", provider="claude", on=True)
        try:
            p.see("is disabled", 8)
            words = p.fresh("count the jars")
            w = p.watch()
            send(p, h, words)
            p.see(words, 8, kind="text", inside=Rect(0, 60, 390, 650))
            p.rest(2)
            w.stop().never_twice(words, inside=Rect(0, 60, 390, 690))
            reload(p, h, words)
            p.see(words, 10)
            p.rest(1)
            expect(len([l for l in p.now.lines if words in l.text]) == 1, "it's there twice after the page is opened anew")
            h.tap(p.see(words, kind="text"))
            h.tap(p.see("Edit: put this message back in the box", 4))
            p.until(lambda f: words in str((BOX(f) or box_none).value), "it in the box", 5)
            w = p.watch()
            h.tap(p.until(lambda f: next((c for c in f.controls if c.rect.x > 300 and re.match("Send|Queue", c.name or str(c.value))), None), "Send", 4))
            p.see(words, 8, kind="text", inside=Rect(0, 60, 390, 650))
            p.rest(1.5)
            expect(p.host_has(words) == 0, "it went to an agent whose subscription is off")
            w.stop().never_twice(words, inside=Rect(0, 60, 390, 690))
        finally:
            host.ask("accounts", what="disable", id="", provider="claude", on=False)
    p.until(lambda f: p.host_has(words) == 1, "it with the agent", 20)
    p.rest(2)
    expect(p.host_has(words) == 1 and len([l for l in p.now.lines if tidy(l.text) == words]) == 1, f"the agent has it {p.host_has(words)} times")


class box_none: value = ""


@finger("D-5", "D-6", own=True, s=70, light=False)
def failed_dumb(p):
    "A turn that failed before a word was said has a quiet line under its message saying why, which stays under it as the next is sent (#2261)"
    h = Finger(p)
    lone(p, h)
    send(p, h, "FAILSDUMB")
    why = p.see("The model isn't served here", 10)
    p.until(lambda f: not p.is_working(f), "its end", 8)
    p.settle(0.3, 4)
    y = lambda f, t: next(l.rect.cy for l in f.lines if t in l.text)
    expect(y(p.now, "The model isn't served here") > y(p.now, "FAILSDUMB"), "it isn't under its message")
    next_ = p.fresh("and then")
    send(p, h, next_)
    p.see(next_, 5)
    p.done()
    p.settle(0.4, 5)
    ys = [y(p.now, t) for t in ("FAILSDUMB", "The model isn't served here", next_)]
    expect(ys == sorted(ys), f"it isn't between the two messages: {ys}")


@finger("P366-1", own=True, s=90, light=False)
def find_to_the_match(p):
    "Find in a long reply goes to the match, not the reply's start, in code and a table too, only that one darker; opened again, its words are selected (#2245)"
    h = Finger(p)
    lone(p, h)
    fill = "\n\n".join(f"Paragraph {i}: " + "the hands fall a little further behind what the tower says. " * 5 for i in range(6))
    send(p, h, "x")
    p.done()
    host = p.rig.host()
    text = f"SAY First quoin here.\n\n{fill}\n\n```\nlet a = 1\nlet b = quoin\n```\n\n{fill}\n\n| Part | Name |\n|---|---|\n| one | quoin |\n\n{fill}\n\nThe last quoin."
    host.ask("input", session=p.rig.ids[p.key_of_chat], msg={"type": "user", "message": {"role": "user", "content": text}})
    host.close()
    p.see("The last quoin", 15)
    p.until(lambda f: not p.is_working(f), "its end", 10)
    h.menu("Find in chat")
    p.type("quoin")
    m = p.until(lambda f: re.search(r"(\d+) (?:of|/) (\d+)", f.all), "how many there are", 6)
    total = int(m[2])
    expect(total >= 4, f"it counts {total}")
    for _ in range(total):
        p.settle(0.4, 5)
        bar = max((c.rect.bottom for c in p.now.controls if c.role == "field" and c.rect.y < 160), default=60)
        inside = [l for l in p.now.lines if "quoin" in l.text and l.rect.y >= bar - 1 and l.rect.bottom < 760]
        expect(inside, f"at {re.search(r'[0-9]+ (?:of|/) [0-9]+', p.now.all)[0]} no match is in sight: {p.now.all[:300]}")
        h.tap(p.any("Previous match", "Previous", "Find previous"))
        p.rest(0.4)
    p.shot("follow-find.png")
    h.tap(p.any("Close find", "Close", "Done"))
    p.rest(0.4)
    h.menu("Find in chat")
    p.rest(0.4)
    p.type("tower")
    p.rest(0.4)
    f = p.now.field
    expect(f and f.value == "tower", f"the old words are still in it: {f and f.value!r}")


@finger("D-5", "D-51", own=True, s=100, light=False)
def running_after_reload(p):
    "A command and subagents still at work are running, not interrupted, when the page is opened anew, and are counted; once the host's agent is gone they're marked and nothing turns (#2245, #2260)"
    h = Finger(p)
    title = p.spare()
    h.open(title)
    send(p, h, "BACKGROUND 90 AGENTS 3 60 2")
    p.see("Watching the build", 15)
    p.until(lambda f: "1 background" in f.all and f.has("3 tool calls"), "their count", 15)
    w = p.watch()
    p.again()
    p.rest(1)
    if at_home(p.now): h.open(title)
    p.until(lambda f: "1 background" in f.all, "their count again", 15)
    p.rest(1.5)
    w.stop()
    expect("nterrupted" not in p.now.all, f"what runs is said to be interrupted: {p.now.all[-500:]}")
    side(p, h, "Subagents")
    names = ("Read the clock", "Check the tests", "Look for other clocks", "Count the teeth", "Oil the wheels")
    p.until(lambda f: all(f.find("=" + n, kind="text") for n in names), "all five", 8)
    x = lambda n: p.now.find("=" + n, kind="text").rect
    expect(x("Count the teeth").x > x("Read the clock").x + 10 and x("Count the teeth").y > x("Read the clock").y, "those one of them started aren't under it")
    p.rest(0.4)
    p.shot("follow-agents.png")
    try: p.settle(0.4, 2)
    except Wrong: pass
    else: raise Wrong("nothing turns beside those that run")
    p.rig.host().ask("stop", session=p.rig.ids[p.key_of_chat])
    p.rest(1)
    p.settle(0.5, 8)
    p.shot("follow-agents-gone.png")


@finger("P368-1", s=70, light=False)
def branches_on_the_line(p):
    "Git's branch list is on the header's line beside its buttons, names the chat's own branch, and its list marks that one (#2260)"
    import git_repo
    git_repo.make(p.rig.root)
    h = Finger(p)
    h.open("Fix the slow clock")
    side(p, h, "=Git")
    p.see("The wheels, each in", 12, kind="text")
    p.settle(0.4, 5)
    p.shot("follow-git.png")
    pick = p.until(lambda f: next((c for c in f.controls if c.role == "button" and "slow-clock" in said(c) and c.rect.y < 130), None), "the branch list, by the chat's own branch", 3)
    line = [c for c in p.now.controls if c.role == "button" and abs(c.rect.cy - pick.rect.cy) < 8 and c.rect.x > pick.rect.right - 2]
    expect(len(line) >= 1, f"no button on its line: {[(said(c), c.rect) for c in p.now.controls if c.rect.y < 160]}")
    h.tap(pick)
    p.see("Search branches", 4)
    p.settle(0.4, 4)
    own = [l for l in p.now.lines if l.text.startswith("slow-clock —")]
    beside = [i for i in p.now.texts if own and abs(i.rect.cy - own[0].rect.cy) < 12 and i.icon]
    expect(beside, f"the chat's own branch isn't marked in the list: {[(i.text, i.icon, i.rect) for i in p.now.texts if own and abs(i.rect.cy - own[0].rect.cy) < 16]} {own}")
    p.shot("follow-git-list.png")


@finger("P340-1", "P342-1", own=True, s=110)
def home_when_off(p):
    "Home: a chat and a Bot whose subscription is off are grey with the zzz; a deactivated host's Bots and chats are grey, its menu has no empty strip, and its chat says it's deactivated (#2224)"
    h, each = Finger(p), Each(p)
    h.list()
    p.row("Juniper")
    ink = lambda t: next(l for l in p.now.lines if tidy(l.text) == t).words[0].ink
    icons = lambda t: [i for i in p.now.texts if i.icon and abs(i.rect.cy - next(l for l in p.now.lines if tidy(l.text) == t).rect.cy) < 9]
    p.settle(0.4, 4)
    awake, plain = ink("Juniper"), len(icons("Juniper"))
    with contextlib.closing(p.rig.host()) as host:
        with each("asleep"):
            host.ask("accounts", what="disable", id="", provider="claude", on=True)
            p.until(lambda f: ink("Juniper") != awake, "the Bot's name grey", 8)
            expect(len(icons("Juniper")) > plain, "no zzz by the Bot")
            p.shot("follow-asleep.png")
        host.ask("accounts", what="disable", id="", provider="claude", on=False)
        p.until(lambda f: ink("Juniper") == awake, "the Bot's name as it was", 8)
    with each("deactivated"):
        h.hold(p.see("=Workshop", kind="text", inside=Rect(200, 54, 190, 44)))
        p.rest(0.5)
        h.tap(p.see("Deactivate", 4))
        p.until(lambda f: ink("Juniper") != awake, "a deactivated host's Bot grey", 8)
        p.settle(0.4, 4)
        p.shot("follow-off.png")
        h.hold(p.row("Juniper"))
        p.settle(0.4, 4)
        p.shot("follow-off-menu.png")
        h.back()
        p.rest(0.5)
        h.tap(p.row("Juniper"))
        p.see("Workshop is deactivated", 5)
    each.end()


@finger("P854-1", own=True, s=80, light=False)
def written_bot_in_sight(p):
    "The Bot just written to is first on Home and in sight when one comes back to it from its chat; further down, Home stays where it was (#2224)"
    h = Finger(p)
    h.list()
    p.row("Juniper")
    # (one under another moves with that one)
    names = lambda: [tidy(l.text) for l in sorted((l for l in p.now.lines if 300 < l.rect.y < 830 and l.rect.x < 60), key=lambda l: l.rect.y)]
    bots = [c["bot"]["name"] for c in p.rig.host().chats().values() if c.get("bot") and not c.get("archived")]
    before = [n for n in names() if n in bots]
    expect(len(before) > 1, f"{before} of {bots}")
    last = before[-1]
    h.open(last)
    send(p, h, p.fresh("good morning"))
    p.done()
    h.back()
    p.until(at_home, "Home", 5)
    p.settle(0.4, 6)
    p.shot("follow-top.png")
    now = [n for n in names() if n in bots]
    expect(last in now and now.index(last) < before.index(last) and p.now.find("=New session", kind="text"), f"{last} was written to, and what's in sight is {now}, was {before}")


@finger("P351-1", own=True, s=80, light=False)
def renamed_by_replacing(p):
    "A dialog that renames has the old name selected, so typing replaces it; Move to Trash asks by the chat's name (#2261)"
    h = Finger(p)
    title = p.spare()
    h.list()
    h.hold(p.row(title))
    h.tap(p.see("=Rename", 4))
    f = p.until(lambda f: f.field, "the name to write", 5)
    new = p.fresh("Anew")
    p.rest(0.3)
    p.type(new)
    p.rest(0.3)
    expect(p.now.field.value == new, f"it's {p.now.field.value!r}")
    p.key("enter")
    h.list()
    h.hold(p.row(new))
    h.tap(p.see("=Move to Trash", 4))
    p.settle(0.4, 5)
    expect(new in p.now.all.replace("\n", " "), f"it doesn't say which: {p.now.all[-250:]}")
    h.tap(p.see("=Cancel"))


@finger("8-1", "D-48", own=True, s=80, light=False)
def restart_on_phone(p):
    "Mesh on a phone: a host's Restart is headed by its name and says what it waits for and what Force Restart stops; closed, nothing's restarted (#2139)"
    h = Finger(p)
    lone(p, h)
    send(p, h, "WORK 60")
    p.until(p.is_working, "it at work", 6)
    h.list()
    pick_menu(p, h, "Mesh")
    row = p.see("Workshop", 8, kind="text")
    p.settle(0.4, 5)
    p.shot("follow-mesh.png")
    b = p.until(lambda f: next((c for c in f.controls if "Restart" in said(c) and c.rect.y > row.rect.y - 30), None), "Restart", 8)
    h.tap(b)
    p.see("Restart Workshop", 5)
    p.settle(0.4, 5)
    p.shot("follow-restart.png")
    fits(p, "the restart dialog")
    p.see("Force Restart", 4)


# ---- what was said of the first builds, as it's met on a phone; Attic is the rig's second host

def far(p, title="Mend the attic window", key="attic/scratch"):
    p.key_of_chat = key
    return title


def far_has(p, words): return p.host_has(words, "attic", p.key_of_chat)


@finger("5-13", "3-52", own=True, s=90, light=False)
def starts_on_attic(p):
    "New session with Attic picked for it starts there: what's sent is with Attic's agent and in no chat of Workshop's, a second one too, and with a picture"
    h = Finger(p)
    chats = lambda host: {i for i, c in p.rig.host(host).chats().items() if not c.get("draft")}
    at = Rect(200, 54, 190, 44)
    for n in (1, 2):
        h.list()
        was, here = chats("attic"), chats("workshop")
        if not p.now.find("=Attic", kind="text", inside=at):
            h.tap(p.see("=Workshop", kind="text", inside=at))
            h.tap(p.see("=Attic", 4, kind="text", last=True))
            p.until(lambda f: f.find("=Attic", kind="text", inside=at), "Attic by New session", 4)
        h.tap(p.see("=New session", kind="text"))
        p.until(BOX, "its box", 8)
        words = p.fresh(f"start upstairs {n}")
        w = p.watch()
        send(p, h, words)
        p.until(lambda f: chats("attic") - was, "it with Attic", 25)
        p.rest(1)
        p.done()
        w.stop()
        w.always(words, after=words)
        w.never_twice(words, inside=Rect(0, 60, 390, 690))
        new = chats("attic") - was
        expect(len(new) == 1, f"Attic has {len(new)} new chats")
        expect(chats("workshop") == here, "Workshop has a new chat")
        expect(p.now.find("Attic", kind="text"), "it doesn't say where it is")


@finger("D-1", "D-45", own=True, s=110, light=False)
def once_on_attic(p):
    "Every message to a chat on Attic is there once, in every frame, at rest and as it works, after the page is opened anew and the chat left and come back to; each has its Revert"
    h = Finger(p)
    title = far(p)
    h.open(title)
    w = p.watch()
    first = p.fresh("first upstairs")
    send(p, h, first)
    p.done()
    send(p, h, "STEPS 20 0.2")
    p.until(p.is_working, "it at work", 6)
    mine = [first]
    for k in ("second", "third"):
        mine.append(p.fresh(k + " upstairs"))
        send(p, h, mine[-1])
        p.see(mine[-1], 4)
    p.until(lambda f: all(far_has(p, m) == 1 for m in mine), "Attic to have all three", 30)
    p.done(30)
    p.rest(1)
    w.stop()
    inside = Rect(0, 60, 390, 680)
    for m in mine: w.never_twice(m, inside=inside)
    def once(when):
        p.settle(0.4, 6)
        for m in mine[1:]:
            n = [l for l in p.now.lines if tidy(l.text) == m]
            expect(len(n) <= 1, f"{when}: {m!r} is there {len(n)} times")
        expect(any(tidy(l.text) == mine[-1] for l in p.now.lines), f"{when}: the last isn't in sight: {p.now.all[-300:]}")
    once("at rest")
    h.list()
    h.open(title)
    once("come back to")
    reload(p, h, title)
    p.see(mine[-1], 10)
    once("opened anew")
    h.tap(p.see(mine[-1], kind="text"))
    p.see("Revert", 4)


@finger("D-16", own=True, s=90, light=False)
def far_text_at_once(p):
    "A chat on Attic opened from a phone's list shows its text at once, seen before or not"
    import time
    h = Finger(p)
    h.list()
    took = []
    for k in range(5):
        title = p.rig.host("attic").chats()[p.rig.ids[f"attic/rest-{k}"]]["title"]
        h.list()
        row = p.row(title)
        p.settle(0.3, 5)
        row = p.row(title)
        a = time.time()
        h.tap(row)
        p.until(lambda f: not at_home(f) and len([l for l in f.lines if 60 < l.rect.y < 700 and len(l.text) > 15]) > 1, "its text", 8)
        took.append(round((time.time() - a) * 1000))
    print(f"  far chats' text after {took} ms")
    expect(sorted(took)[2] < 700 and max(took) < 2000, f"their text came after {took} ms")

@finger("6-302", "7-22", own=True, s=90)
def promote_above_keys(p):
    "With big text the name and both answers of Promote stay accessible as the keyboard comes up, even sideways"
    from checks.settings import another_writes
    h = Finger(p)
    title = p.spare()
    h.list()
    h.hold(p.row(title))
    h.tap(p.see("=Promote", kind="text"))
    p.until(lambda f: f.field, "Promote's name", 5)
    another_writes(p, {"text_scale": 2.0})
    p.type("Lantern")
    p.until(lambda f: f.field and "Lantern" in f.field.value, "the typed name", 5)
    for w, height in ((390, 430), (844, 255), (390, 844)):
        p.resize(w, height)
        p.until(lambda f: tuple(f.size) == (w, height) and f.field, "the resized dialog", 6)
        p.rest(0.5)
        p.shot(f"promote-{w}-{height}-{p.name}.png")
        expect(p.now.field and "Lantern" in p.now.field.value, "the name or focus was lost")
        for control in [p.now.field, *(p.see("="+n, kind="control") for n in ("Cancel", "Promote"))]:
            r = control.seen
            expect(r.h >= 28 and r.w >= 40 and r.bottom <= height and r.right <= w, f"{control.name} clipped at {r} in {w} by {height}")
        if w > height:
            for _ in range(4):
                h.stroke(w / 2, p.now.field.seen.y - 22, 0, -70)
                p.rest(0.35)
            p.until(lambda f: (c := f.find("=Choose Picture", kind="control")) and c.seen.h >= 28,
                    "the last control in the scrolled explanation", 5)
    h.tap("=Cancel")
    p.gone("=Cancel")
    expect(h.home, "cancelling Promote left the list")


@finger("6-334", own=True, s=90)
def menu_turns(p):
    "A group submenu stays reachable after a turn and a lost connection, and Back returns to the list"
    h = Finger(p)
    title = p.spare()
    h.list()
    from checks.phone import cut, mend
    try:
        h.hold(p.row(title))
        h.tap(p.see("=Move to Group"))
        p.see("=New Group", kind="text")
        cut(p)
        p.resize(844, 390)
        p.settle(0.5, 6)
        p.shot(f"group-side-{p.name}.png")
        h.tap(p.see("=Move to Group", kind="text"))
        p.see("=Rename", kind="text")
        h.back()
        p.gone("=Rename")
        p.resize(390, 844)
        p.until(at_home, "back at the list", 5)
    finally:
        mend(p)


@finger("6-342", own=True, s=90)
def home_menu_choices(p):
    "Each reading switch has its own check mark. Back from Search and Browser gets home. Sign out reaches the form"
    from checks.phone import there_and_back
    h = Finger(p)
    h.list()
    labels = ("Full-width text", "Wrap long lines")
    def marks():
        marks = []
        for name in labels:
            row = p.see("="+name, kind="text").rect
            marks.append(any(t.icon and t.rect.x > row.right and abs(t.rect.cy-row.cy) < 9 for t in p.now.texts))
        return marks
    h.menu()
    before = marks()
    for i, label in enumerate(labels):
        for _ in range(2):
            h.tap(p.see("="+label, kind="text"))
            p.gone("=Kubernetes", kind="text")
            h.menu()
            before[i] = not before[i]
            expect(marks() == before, f"{label} left the marks at {marks()}, expected {before}")
    h.back()
    p.gone("=Kubernetes", kind="text")
    there_and_back(p, ("Search all chats", "Browser"), times=1)
    from checks.web_page import page, form
    pick_menu(p, h, "Sign out")
    page(p, form, "the sign-in form")


@finger("6-342", s=65)
def menu_regains_room(p):
    "After the screen grows, a scrolled menu fills the space with reachable rows again"
    h = Finger(p)
    h.list()
    h.menu()
    p.see("=Docker", kind="text")
    p.resize(390, 345)
    p.rest(0.7)
    for _ in range(4):
        h.stroke(300, 235, 0, -160)
        p.rest(0.35)
    p.see("=Changelog", kind="text")
    p.resize(390, 844)
    p.rest(0.8)
    p.shot(f"menu-tall-{p.name}.png")
    p.see("=Docker", 3, kind="text")
    h.tap(p.see("=Changelog", kind="text"))
    p.gone("=Docker", kind="text")
    p.see("Changelog")
    h.back()
    h.list()
