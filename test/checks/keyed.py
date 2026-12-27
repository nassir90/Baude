"""What the keys do where no mouse is used: Settings, lists of hosts and branches, a terminal, and what had the keys as something over it shuts."""
import time
from checks import *
from checks.record import books, until_disk
from person import Wrong
from checks.terminal import open_it, prompt, rows


def held(f):
    """What has the keys: its words, as a reader of the screen has them."""
    return next(((c.name or c.value) for c in f.controls if c.id == f.focus), "")


def what(f):
    return next((c for c in f.controls if c.id == f.focus), None)


def ringed(p):
    """Whether what has the keys has a ring round it: beside its left edge, or just inside it, the ground is another than further out."""
    r, get = what(p.now).rect, p.pixels()
    far = lambda a, b: sum(abs(x - y) for x, y in zip(a, b))
    side = [get(r.x + d, r.cy) for d in (-3, -2.5, -2, -1.5, -1, 0.5, 1, 1.5)]
    return any(far(c, get(r.x - 6, r.cy)) > 45 and c[2] > c[0] + 20 for c in side)


def to(p, name, by="tab", most=80):
    """Tab (or `by`) till the keys are on something of that name: every place on the way is in sight."""
    for _ in range(most):
        was = p.now.focus
        p.key(by)
        p.until(lambda f: f.focus != was, f"{by} to move on from {held(p.now)!r}", 3)
        p.settle(0.1, 2)
        c = what(p.now)
        expect(c, "the keys are nowhere")
        expect(c.rect.y >= 0 and c.rect.bottom <= p.now.size[1] + 1 and c.seen.h > 4, f"{held(p.now)!r} has the keys out of sight at {c.rect}")
        if name in held(p.now): return c
    raise Wrong(f"{by} never came to {name}")


@check("9-4", s=120, own=True, web=True)
def rings_in_settings(p):
    "Settings by the keys alone: Tab goes round its pages and rows and never behind it, each scrolled to; Enter opens a page, Space turns a switch, Down and Up pick a drop-down's next, and Escape shuts only its open list"
    p.mine()
    p.press(p.box)
    p.key("cmd+,")
    p.need("General", 5)
    p.settle()
    to(p, "General")
    p.settle()
    expect(ringed(p), "no ring round a page's name")
    p.key("enter")
    p.see("Full-width text", 4)
    p.settle()
    c = to(p, "Full-width text")
    p.settle()
    p.shot("keyed-switch.png")
    expect(ringed(p), "no ring round the switch")
    was = c.on
    p.key("space")
    p.until(lambda f: what(f) and what(f).on != was, "the switch turned", 3)
    p.key("space")
    p.until(lambda f: what(f) and what(f).on == was, "the switch turned back", 3)
    to(p, "Accent")
    p.settle()
    p.shot("keyed-drop.png")
    expect(ringed(p), "no ring round the drop-down")
    was = held(p.now)
    p.key("down")
    p.until(lambda f: "Accent" in held(f) and held(f) != was, "the next accent, with nothing opened", 3)
    p.key("up")
    p.until(lambda f: held(f) == was, "the one before", 3)
    p.key("enter")
    p.rest(0.4)
    p.key("esc")
    p.rest(0.4)
    expect(p.now.find("Full-width text"), "the same Escape shut Settings")
    expect(held(p.now) == was, f"{held(p.now)!r} has the keys once the list is shut")
    seen, first = [], p.now.focus
    for _ in range(80):
        to(p, "")
        seen.append(held(p.now))
        if p.now.focus == first: break
    expect(p.now.focus == first, "Tab never comes round")
    expect("" not in seen and not any("dimmed" in x for x in seen), f"it stops at what has no name or is greyed: {seen}")
    expect(len(seen) == len(set(seen)), f"it stops twice at one: {seen}")
    expect("Notifications" in seen and "Send Feedback" in seen, f"it doesn't come to all of them: {seen}")
    expect(not any("New session" in x or "Message" == x for x in seen), f"it goes behind Settings: {seen}")
    (rigs.HERE.parent / ".tmp/tabs.txt").write_text("\n".join(seen))
    p.shot("keyed-round.png")
    p.key("shift+tab")
    p.settle(0.1, 2)
    expect(held(p.now) == seen[-2], f"back from {seen[-1]!r} is {held(p.now)!r}, not {seen[-2]!r}")
    # a press draws none, and takes away the one there is
    p.press("Wrap long lines")
    p.press("Wrap long lines")
    p.settle()
    p.shot("keyed-pressed.png")
    p.key("esc")
    p.gone("Full-width text", 3)
    p.rest(0.3)
    p.type("w")
    p.until(lambda f: p.box.value.endswith("w"), "the box with the keys again", 3)


@check("9-5", s=120, own=True, web=True)
def lists_lit_by_keys(p):
    "In the lists of hosts and groups Down lights the first and Enter picks it; with nothing lit Enter picks nothing; typing lights the first that has it; Escape gives the box the keys back, and Settings' own keys open it over a list"
    p.mine()
    p.press(p.box)
    bar = lambda f: [t.text for t in f.lines if t.rect.x < 260 and ("hosts" in t.text or "groups" in t.text or t.text.startswith("Groups"))]
    p.press(p.need("=All groups"))
    p.see("Search groups")
    p.rest(0.3)
    get = p.pixels()
    row = p.see("=Night shift", kind="text").rect
    at = lambda r: (r.right + 12, r.cy)
    plain = get(*at(row))
    p.key("enter")
    p.rest(0.3)
    expect(p.now.find("Search groups") and p.now.find("=All groups"), "Enter picked one with none lit")
    p.key("down", 3)
    p.settle(0.2, 2)
    p.shot("keyed-list.png")
    get = p.pixels()
    expect(get(*at(p.see("=Night shift", kind="text").rect)) != plain, "Down lights nothing")
    expect(get(*at(p.see("=Release 2.4", kind="text").rect)) == plain, "more than one is lit")
    p.key("up")
    p.key("down")
    p.key("cmd+enter")
    p.until(lambda f: f.find("Search groups") and not f.find("=All groups"), "it picked, the list still open", 3)
    p.key("up")
    p.key("cmd+enter")
    p.key("esc")
    p.until(lambda f: "Groups (2)" in " ".join(bar(f)), "both picked", 3)
    p.rest(0.3)
    p.type("typed on")
    p.until(lambda f: p.box.value.endswith("typed on"), "the box with the keys again", 3)
    p.press(p.see("Groups (2)", kind="text"))
    p.see("Search groups")
    p.type("rele")
    p.key("enter")
    p.gone("Search groups", 3)
    p.until(lambda f: "(1)" in " ".join(bar(f)) or "Release 2.4" in " ".join(bar(f)), "that one alone", 3)
    p.press(p.need("=All hosts"))
    p.see("Search hosts")
    p.rest(0.2)
    p.key("cmd+,")
    p.see("=General", 4)
    p.gone("Search hosts", 3)
    p.key("esc")
    p.rest(0.4)
    p.type("!")
    p.until(lambda f: p.box.value.endswith("!"), "the box with the keys after both", 3)


@check("9-5", s=90, own=True, web=True)
def subscription_menu_by_keys(p):
    "A subscription's menu by the keys alone: Enter on its button opens it, Down lights its rows, Escape gives the button the keys back, and what's picked is done"
    p.mine()
    p.key("cmd+,")
    p.need("General", 5)
    to(p, "Subscriptions")
    p.key("enter")
    to(p, "Change this account: CLI default")
    p.shot("keyed-dots.png")
    p.key("enter")
    p.see("=Disable", 3)
    p.key("esc")
    p.gone("=Disable", 3)
    p.until(lambda f: "Change this account: CLI default" in held(f), "the button with the keys", 3)
    p.key("enter")
    p.see("=Disable", 3)
    p.key("home")
    p.key("down")
    p.settle(0.2, 2)
    p.shot("keyed-dots-menu.png")
    p.key("enter")
    p.gone("=Disable", 3)
    p.rest(0.5)
    p.press(p.see("Change this account: CLI default"))
    p.see("=Disable", 3)
    p.until(lambda f: any(t.icon for t in f.texts if abs(t.rect.cy - f.find("Auto Disable on Exhaustion").rect.cy) < 6), "the second one done", 5)


@check("9-6", s=120, own=True, web=True)
def branches_beside_by_keys(p):
    "The Git page's list of branches by the keys: Down and Page Down move the light, typing lights the first that has it, Enter shows it alone and shuts the list, with Cmd it's shown beside and the list stays"
    from checks.git import git
    at = git(p)
    head, rest = Rect(at.x, at.y, at.w, 60), Rect(at.x, at.y + 60, at.w, at.h)
    p.press(p.until(lambda f: f.find("slow-clock", kind="text", inside=head), "the picker", 4).rect)
    p.until(lambda f: f.find("wall-colour", kind="text", inside=rest), "the list", 4)
    p.rest(0.8)
    p.key("down")
    p.key("pagedown")
    p.key("up")
    p.settle(0.2, 2)
    p.shot("keyed-branches.png")
    was = p.now.words(head)
    p.type("quiet")
    p.key("cmd+enter")
    p.rest(0.6)
    expect(p.now.field and p.now.field.value == "quiet", "the list shut with Cmd held")
    p.key("esc")
    p.until(lambda f: f.words(head) != was and "+" in f.words(head), f"another beside those shown, not {was}", 5)
    p.press(p.until(lambda f: min((t for t in f.lines if t.text.startswith("main") and at.holds(t.rect.x, t.rect.cy)), key=lambda t: t.rect.y, default=None), "the picker again", 4).rect)
    p.rest(0.4)
    p.type("wall")
    p.key("enter")
    p.until(lambda f: f.find("wall-colour", kind="text", inside=head) and not f.find("quieter-tick", kind="text", inside=rest), "that one alone", 5)


@check("9-7", s=90, own=True)
def terminal_under_settings(p):
    "Tab completes in a terminal, Ctrl+A goes to the line's start and Ctrl+N and Shift+Tab are its program's; Settings opened over it has them, and shut gives them back"
    p.mine()
    open_it(p)
    p.type("mkdir -p zebra-notes; echo zeb")
    p.key("ctrl+a")
    p.type("true; ")
    p.key("enter")
    p.until(lambda f: any(r.endswith("$ true; mkdir -p zebra-notes; echo zeb") for r in rows(f)), "Ctrl+A at the line's start", 4)
    prompt(p)
    p.type("echo zeb")
    p.key("tab")
    p.until(lambda f: any("echo zebra-notes/" in r for r in rows(f)), "the name completed", 4)
    p.key("ctrl+n")
    p.key("shift+tab")
    p.type("still")
    p.until(lambda f: any("still" in r for r in rows(f)), "the keys still the terminal's", 4)
    p.key("cmd+,")
    p.see("=General", 4)
    p.type("zzz")
    p.key("tab")
    p.key("esc")
    p.gone("=General", 3)
    p.rest(0.3)
    p.type("more")
    p.until(lambda f: any("stillmore" in r for r in rows(f)), "the keys back, and nothing of what was typed at Settings", 4)


def has(where, text, what, s=4):
    end = time.time() + s
    while where().value != text and time.time() < end: time.sleep(0.05)
    expect(where().value == text, f"{what}: it has {where().value!r}, not {text!r}")


def comes_back(p, where, opens, there, shuts=("esc",)):
    """`opens` something over the field that has the keys, types there, and shuts it: what's typed next is the field's."""
    was = where().value
    opens()
    p.see(there, 5)
    p.rest(0.3)
    p.type("zq")
    p.key("tab")
    p.type("zq")
    p.rest(0.2)
    for k in shuts: p.key(k); p.rest(0.4)
    p.gone(there, 3)
    p.type("x")
    has(where, was + "x", f"the field with the keys after {there}")


@check("9-8", s=120, own=True, web=True)
def typed_under_nothing(p):
    "What's typed with Settings, Changelog, Mesh, a menu or Feedback open stays there; as it shuts, what's typed is the box's again with nothing pressed"
    p.mine()
    p.press(p.box)
    p.type("Water")
    box = lambda: p.box
    has(box, "Water", "the box")
    comes_back(p, box, lambda: p.key("cmd+,"), "=General")
    for name in ("Changelog", "Mesh"):
        comes_back(p, box, lambda: (p.press("open-menu"), p.press("=" + name)), {"Changelog": "Changelog", "Mesh": "Mesh"}[name])
    was = p.box.value
    p.press("open-menu")
    p.see("=Terminal")
    p.key("esc")
    p.gone("=Terminal", 3)
    p.type("m")
    has(box, was + "m", "the box after the menu")
    p.press("open-menu")
    p.see("=Terminal")
    p.key("cmd+,")
    p.see("=General", 4)
    p.gone("=Terminal", 3)
    p.key("esc")
    p.gone("=General", 3)
    p.rest(0.3)
    was = p.box.value
    p.key("cmd+.")
    p.see("Attach open chat transcripts", 20)
    p.type("a note")
    p.until(lambda f: f.field and f.field.value == "a note", "the note with the caret", 3)
    p.key("esc")
    p.gone("Attach open chat transcripts", 4)
    p.rest(0.4)
    p.type("y")
    has(box, was + "y", "the box after Feedback")


@check("9-8", record=books, s=120)
def record_by_keys(p):
    "In Record a note has the keys back after Settings, its menu and Feedback, each shut by Escape alone, with nothing typed there written in the note"
    from checks.record import on_disk, page
    p.show("Lamp room", 10)
    p.press("Lamp room")
    p.key("cmd+down")
    p.type("ends")
    p.rest(1.2)
    def note(): return page(p, "Home")
    until_disk(p, lambda: "ends" in note(), "it written")
    for opens, there in ((lambda: p.key("cmd+,"), "=General"), (lambda: p.key("cmd+."), "click to mark regions"), (lambda: p.press("open-menu"), "=Settings")):
        opens()
        p.see(there, 20)
        p.rest(0.3)
        if there != "=Settings": p.type("zq")
        p.key("esc")
        p.gone(there, 4)
        p.rest(0.4)
        p.type("k")
    until_disk(p, lambda: "endskkk" in note(), f"what's typed after each in the note: {note()[-60:]!r}")
    expect("zq" not in note(), "what was typed over it is in the note")
    p.press("open-menu")
    p.see("=Settings")
    p.key("cmd+,")
    p.see("=General", 5)
