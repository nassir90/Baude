"""Several people at one Baude: Ada, who is at the app, Sam and Mina, whom test/operators.py adds to the rig's hosts."""
import functools
from checks import *
from checks import inbox, work
from operators import Together

CHAT, SAMS = "Lanterns for the festival", "The light turns slowly"


def with_people(*ids, who="Ada", s=120, **how):
    """The app is one of theirs, on hosts with all three: f(p, t), t being the Together."""
    def put(f):
        @functools.wraps(f)
        def alone(p):
            size = tuple(p.now.size)
            p.kill()
            t = Together(p.rig).__enter__()     # (ended with the rig when f fails: gone sooner, the picture of it would show a lost connection)
            a = t.app(who)
            p.which = a["host"]
            p.more.update(a["env"])
            p.start(size)
            p.see("New session", 15)
            p.until(lambda f: len(f.lines) > 12, "the list", 15)
            try:
                p.settle(0.5, 4)
            except Wrong:
                pass
            f(p, t)
            p.kill()
            t.__exit__()
        return check(*ids, own=True, s=s, **how)(alone)
    return put


def head(p):
    """Where a chat's name is, over it: in a narrow window over the left bar too."""
    return Rect(0, 0, p.now.size[0], 48)


def named(p):
    """The open chat's name up there, however much of it there's room for; None for not a letter."""
    return next((l.rect for l in p.now.lines if l.rect.meets(head(p)) and len(l.text) > 1 and CHAT.startswith(l.text.rstrip("…").rstrip())), None)


def pictures(f, inside, wide):
    """The round pictures of people drawn there, left to right."""
    # (each is drawn as its picture and the light on it)
    return sorted({Rect(*x[:4]) for x in f.raw["pic"] if x[2] == x[3] == wide and Rect(*x[:4]).meets(inside)}, key=lambda r: r.x)


def who(p, pics):
    """What's said of them as they're pointed at."""
    p.move((pics[0].cx, pics[0].cy))
    said = p.until(lambda f: next((l.text for l in f.lines if re.search(r" (is|are) here$", l.text)), None), "who they are", 4)
    p.move((p.edge + 200, 300))
    p.until(lambda f: not f.has(said), "the tip gone", 4)
    return said


@with_people("OP-1")
def someone_comes(p, t):
    "Another operator with the chat in front is on its row and in its header, and gone when they leave; you never are"
    p.go_to(CHAT)
    row = p.row(CHAT).rect
    line = Rect(p.side.x, row.y, p.side.w, row.h)
    # (where the header has room for a few letters only, they're on the row alone)
    room = p.now.size[0] >= 1000
    seen = lambda n: lambda f: len(pictures(f, line, 16)) == n and len(pictures(f, head(p), 20)) == (n if room else 0)
    all_ = lambda: pictures(p.now, head(p), 20) if room else pictures(p.now, line, 16)
    p.until(seen(0), "nobody", 3)
    title = named(p)
    t.here("Sam", "together")
    p.until(seen(1), "one picture on the row and in the header", 4)
    expect(who(p, all_()) == "Sam is here", "it isn't Sam's")
    t.here("Mina", "together")
    p.until(seen(2), "two", 4)
    a, b = all_()
    expect(a.y == b.y and (not room or abs(a.cy - title.cy) <= 1), f"the pictures are at {a} and {b}, the name at {title}")
    expect(who(p, [a]) == "Mina and Sam are here", "they aren't said by name")
    now = named(p)
    expect(title == now or abs(now.x - title.x) < 0.6 and abs(now.y - title.y) < 0.6, f"the chat's name moved: {title} to {now}")
    expect(p.row(CHAT).rect.y == row.y, "its row moved")
    t.away("Sam")
    p.until(seen(1), "one", 4)
    expect(who(p, all_()) == "Mina is here", "it isn't Mina's")
    t.away("Mina")
    p.until(seen(0), "nobody again", 4)


@with_people("OP-2")
def someone_types(p, t):
    "Another operator's typing has a line over the message box, which moves nothing and ends by itself"
    p.go_to(CHAT)
    t.here("Sam", "together")
    row = p.row(CHAT).rect
    p.until(lambda f: pictures(f, Rect(p.side.x, row.y, p.side.w, row.h), 16), "Sam here", 4)
    p.settle(0.4, 4)
    box = p.box.rect
    t.here("Sam", "together", typing=True)
    line = p.see("Sam is typing", 4)
    expect(line.rect.bottom <= box.y + 1, f"it's at {line.rect}, the box at {box}")
    t.here("Mina", "together", typing=True)
    p.see("Mina and Sam are typing", 4)
    t.here("Mina", "together")
    t.here("Sam", "together")
    p.gone("typing", 4)
    expect(p.box.rect == box, f"the box went from {box} to {p.box.rect}")


@with_people("OP-3")
def you_type(p, t):
    "The host is told which chat you have in front, and that you type in it, till you stop"
    p.go_to(CHAT)
    told = lambda: t.told("Ada").get("workshop") or {}
    p.until(lambda f: told().get("session") == p.rig.ids["together"], "the host knowing", 4)
    expect(not told()["typing"], "it says you type before you do")
    p.press(p.box)
    p.type("Good")
    p.until(lambda f: told().get("typing"), "typing told", 3)
    p.rest(7)
    expect(not told()["typing"], "it still says you type 7 s later")
    p.go_to(SAMS)
    p.until(lambda f: told().get("session") == p.rig.ids["sams"], "the other chat told", 4)


@with_people("OP-4")
def whose_message(p, t):
    "Another operator's message says whom it's from, has their colour, and can't be taken for yours"
    p.go_to(CHAT)
    p.see("From Mina", 5, inside=p.pane)
    p.show("From Sam", 5, inside=p.pane)
    expect(not p.now.has("baude-sender"), "the head the agent reads is shown")
    words = p.fresh("The crane is dry again")
    t.says("Sam", "together", words)
    p.until(lambda f: p.bubble(words, f), "his new message", 8)
    b = p.bubble(words)
    p.until(lambda f: [l for l in f.lines if l.text.startswith("From Sam") and 0 < b.rect.y - l.rect.y < 40], "his name on it", 3)
    mine = p.fresh("Then hang it there")
    p.done()
    p.say(mine)
    p.until(lambda f: p.bubble(mine, f), "yours", 8)
    p.settle(0.4, 5)
    m = p.bubble(mine)
    expect(not [l for l in p.now.lines if l.text.startswith("From ") and 0 < m.rect.y - l.rect.y < 30], "yours has a name on it")


@with_people("OP-5")
def in_sams_chat(p, t):
    "In another operator's chat, what has no sender is theirs, and yours is yours"
    p.go_to(SAMS)
    p.see("From Sam", 5, inside=p.pane)
    mine = p.fresh("Try the other wick")
    p.say(mine)
    p.until(lambda f: p.bubble(mine, f), "yours", 8)
    p.done()
    p.settle(0.4, 5)
    m = p.bubble(mine)
    expect(not [l for l in p.now.lines if l.text.startswith("From ") and 0 < m.rect.y - l.rect.y < 30], "yours has a name on it")


@with_people("OP-6")
def only_to_read(p, t):
    "A chat you may only read has no box and says so; when you may write again, the box is back"
    t.lend("Ada", "sams", "read")
    p.go(SAMS)
    p.see("Shared with you to read", 5)
    # (a mark for Tab on the status line is told as a field too, one with no name)
    expect(not [c for c in p.now.controls if c.role == "field" and c.name and c.rect.x >= p.edge and c.rect.y > p.now.size[1] / 2], "there's a box")
    t.lend("Ada", "sams", "write")
    p.gone("Shared with you to read", 5)
    expect(p.box, "no box")


@with_people("OP-7")
def only_to_ask(p, t):
    "In a chat you may only ask, what you send is answered at the side, and the chat hasn't got it"
    t.lend("Ada", "sams", "ask")
    p.go_to(SAMS)
    p.see("Ask on the side", 5)
    q = p.fresh("How long is a turn")
    p.say(q)
    p.until(lambda f: [l for l in f.lines if q in l.text], "the question at the side", 8)
    p.rest(3)
    expect(not p.host_has(q, chat="sams"), "it was said in the chat")


@with_people("OP-8")
def new_session_where(p, t):
    "New session offers no host you may only read"
    p.key("cmd+n")
    p.rest(1)
    p.press(p.any("local", "Workshop", inside=Rect(p.edge, 40, 2000, 2000)))
    p.rest(0.6)
    over = Rect(p.edge, 40, 2000, 2000)
    seen = p.now.has("Attic", over)
    p.key("esc")
    t.level("Ada", "attic", "none")
    p.rest(1)
    p.press(p.any("local", "Workshop", inside=over))
    p.rest(0.6)
    expect(not p.now.has("Attic", over), f"Attic is offered (before: {seen})")


@with_people("OP-9")
def news_and_people(p, t):
    "A chat with news that somebody else has in front has their picture and its dot, side by side, and its name keeps clear of both"
    p.go_to(SAMS)
    t.here("Sam", "together")
    t.says("Sam", "together", p.fresh("The rope is frayed"))
    row = p.row(CHAT).rect
    line = Rect(p.side.x, row.y, p.side.w, row.h)
    dots = lambda f: [Rect(*x[:4]) for x in f.raw["text"] if icons().get(x[11]) == "dot" and Rect(*x[:4]).meets(line)]
    p.until(lambda f: pictures(f, line, 16) and dots(f), "a picture and a dot", 12)
    p.done()
    p.settle(0.4, 6)
    pic, dot, name = pictures(p.now, line, 16)[0], dots(p.now)[0], p.now.find(CHAT, kind="text", inside=line).rect
    expect(pic.right <= dot.x + 1 and dot.right <= line.right, f"the picture's at {pic}, the dot at {dot}")
    expect(abs(pic.cy - dot.cy) <= 1, f"they aren't level: {pic}, {dot}")
    expect(name.right <= pic.x, f"the name at {name} runs under the picture at {pic}")
    expect(p.row(CHAT).rect.h == row.h, "the row's height changed")


@with_people("OP-10")
def who_answered(p, t):
    "An ask somebody else answered says who, over their answer and over Dismissed; one you answered says nobody"
    def raised():
        title = p.fresh("Ask").replace("-", " ") + "?"
        chat = p.rig.ids["together"]
        with contextlib.closing(p.rig.host("workshop")) as h, h.as_(chat) as own:
            return title, own.ask("inbox_raise", session=chat, title=title, body="Which of them?", buttons=[{"label": "First"}, {"label": "Second"}])["ask"]
    def done(title):
        inbox.inbox(p)
        inbox.look_for(p, title)
        head = p.see("Dismissed", 5, inside=inbox.right(p))
        p.rest(0.4)
        if not p.now.find(title, kind="text", inside=Rect(p.edge, head.rect.bottom, 2000, 2000)):       # (open already, from the one before)
            p.press(head)
        p.see(title, 5, inside=inbox.right(p))
    title, ask = raised()
    t.answers("Sam", ask, button=1)
    done(title)
    who = p.see("Answered by Sam", 5, inside=inbox.right(p))
    said = p.see("=Second", 3, inside=inbox.right(p))
    expect(0 < said.rect.y - who.rect.y < 45, f"his name's at {who.rect}, his answer at {said.rect}")
    p.shot("who-answered.png")
    title, ask = raised()
    t.answers("Mina", ask, "inbox_dismiss")
    done(title)
    who = p.see("=Mina", 5, inside=inbox.right(p))
    said = p.see("=Dismissed", 3, inside=Rect(p.edge, who.rect.y, 2000, 2000))
    expect(0 < said.rect.y - who.rect.y < 45, f"her name's at {who.rect}, Dismissed at {said.rect}")
    title, ask = raised()
    inbox.inbox(p, title)
    p.press("First", inside=inbox.right(p))
    done(title)
    p.see("=First", 4, inside=inbox.right(p))
    expect(not p.now.find("Answered by"), "your own answer has a name on it")


@with_people("OP-11", who="Sam")
def kept_back(p, t):
    "On a host where you've Baude Write, what makes a Bot or runs its scripts is greyed and says why, its browser is only watched, and pressed all the same nothing happens"
    needs, bot = "Host Write is needed on Workshop", p.rig.ids["juniper"]
    t.level("Sam", "workshop", "baude_write")
    t.lend("Sam", "juniper", "write")
    t.lend("Sam", "together", "write")
    with contextlib.closing(p.rig.host()) as h:
        h.ask("tasks", session=bot, set={"id": "lamps", "name": "Count the lamps", "runtime": "shell", "script": "echo 12"})
    def says_why(at, what):
        p.move((at.rect.cx, at.rect.cy))
        p.until(lambda f: f.has(needs), f"why {what} can't be pressed", 4)
        p.move((p.edge + 200, 300))
        p.until(lambda f: not f.has(needs), "the tip gone", 4)
    p.right(p.row("Juniper"))
    settings = p.see("Bot Settings", 4)
    says_why(settings, "Bot Settings")
    p.press(settings)
    p.rest(0.5)
    expect(not p.now.find("Save", role="button"), "Bot Settings opened")
    p.key("esc")
    p.right(p.row(CHAT))
    says_why(p.see("Promote", 4), "Promote")
    p.see("=New session", 2, last=True)
    p.key("esc")
    p.rest(0.3)
    p.go_to("Juniper")
    at = work.panel(p, "Tasks")
    p.see("Count the lamps", 8, inside=at)
    run = p.need("Run", inside=at)
    says_why(run, "Run")
    p.press(run)
    p.press(p.see("Count the lamps", 3, inside=at))
    p.see("Triggers", 5, inside=at)
    p.press(p.see("Change", 3, inside=at))
    p.rest(1)
    p.shot("kept-back-tasks.png")
    with contextlib.closing(p.rig.host()) as h:
        lamps = next(x for x in h.ask("tasks", session=bot)["tasks"] if x["id"] == "lamps")
        expect(not lamps.get("last"), f"it ran: {lamps}")
    p.press(p.need("Browser", inside=Rect(at.x, 0, 2000, 130)))
    says_why(p.see("Read-only", 8, inside=Rect(at.x, 40, 2000, 2000)), "Read-only")
    p.shot("kept-back-browser.png")
