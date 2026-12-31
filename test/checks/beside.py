"""What was out of place beside the Rust app, measured: grounds, sizes and rows (test/pages.py takes the pairs of pictures)."""
import pathlib
from checks import *
from checks.dialogs import pick
from checks.settings import general
from checks.composer import picture


def near(a, b, by=2):
    return all(abs(x - y) <= by for x, y in zip(a, b))


def text(p, name, s=8):
    p.until(lambda f: any(t.text.strip() == name for t in f.texts), name, s)
    return next(t for t in p.now.texts if t.text.strip() == name)


@check("3-17", ways=(DARK, LIGHT), s=60)
def dialogs_ground(p):
    "A dialog's ground is the window's grey, not a card's white; Mesh's rows are 29 points and a half apart at least"
    pick(p, "Mesh")
    text(p, "Daemon")
    p.rest(0.6)                                 # (it fades in)
    p.settle(0.3, 5)
    a = text(p, "Daemon")
    title = text(p, "Mesh")
    grounds = p.pixels()
    beside = grounds(title.rect.x - 40, title.rect.y + title.rect.h / 2)
    b = next((t for t in p.now.texts if t.text == "Baude" and t.rect.y > a.rect.y), None)
    expect(b, "this app under its machine")
    expect(b.rect.y - a.rect.y >= 29, f"its rows are {b.rect.y - a.rect.y:.1f} points apart")
    # (a machine is called in its question what it's called over its rows)
    p.press(next(t for t in p.now.texts if t.text == "Restart…").rect)
    p.until(lambda f: any(t.text == "Restart Workshop" for t in f.texts), "the machine by its own name in its restart's question", 5)
    p.key("esc")
    p.rest(0.4)
    p.key("esc")
    p.until(lambda f: not any(t.text == "Daemon" for t in f.texts), "Mesh closed", 5)
    p.key("cmd+,")
    p.see("=General", 6)
    p.rest(0.6)
    p.settle(0.3, 5)
    tab = p.any("=General")
    frame = p.pixels()(tab.rect.x - 30, tab.rect.y + tab.rect.h / 2)
    expect(near(beside, frame), f"Mesh's ground is {beside}, Settings' {frame}")


@check("3-93", ways=(DARK, LIGHT), s=90)
def kube_ground(p):
    "Kubernetes' Home stands on the window's grey as its list of kinds does, its tables' headings in full ink"
    p.press("open-menu")
    p.press(p.any("=Kubernetes"))
    p.until(lambda f: any(t.text == "Namespace" for t in f.texts), "Home's tables", 30)
    p.settle(0.4, 6)
    head = next(t for t in p.now.texts if t.text == "Namespace")
    title = next(t for t in p.now.texts if t.text == "Kubernetes" and t.rect.y < 50)
    # (its list of kinds: a group's name is dim, the kinds under it 31 points apart and more)
    pods, next_ = text(p, "Pods"), text(p, "Deployments")
    group = text(p, "Workloads")
    expect(group.ink != pods.ink, f"a group's name is as strong as a kind's: {group.ink}")
    expect(next_.rect.y - pods.rect.y >= 31, f"kinds are {next_.rect.y - pods.rect.y:.1f} points apart")
    at = p.pixels()
    bar, page = at(p.now.size[0] / 2 + 100, 6), at(p.now.size[0] / 2 + 100, p.now.size[1] - 40)
    expect(near(bar, page), f"the page is {page}, the bar over it {bar}")
    expect(head.ink == title.ink, f"a heading is {head.ink}, the title {title.ink}")
    p.key("esc")


@check("2-55", ways=(DARK,), s=60)
def meta_sizes(p):
    "Meta's box and foot are in the sizes a chat's are, and its model goes by its whole name"
    p.press("=Meta")
    p.until(lambda f: any("Ask Meta" in t.text for t in f.texts), "Meta's box", 8)
    p.settle(0.3, 5)
    box = next(t for t in p.now.texts if "Ask Meta" in t.text)
    foot = next(t for t in p.now.texts if t.text == "Rotate" and t.rect.y > p.now.size[1] - 60)
    model = [t.text for t in p.now.texts if "Haiku" in t.text and t.rect.y > p.now.size[1] - 60]
    expect(box.size <= 12.1, f"its box's words are {box.size}")
    expect(foot.size < 11, f"its foot's words are {foot.size}")
    expect(any("." in m for m in model), f"its model is {model}")


@check("6-244", ways=(DARK,), s=60)
def meta_foot_still(p):
    "Meta's model stays where it is in its foot as Meta starts on an answer: the working dots have their room, there or not"
    from checks.meta import ask, open_meta
    open_meta(p)
    p.settle(0.3, 5)
    low = lambda f: f.size[1] - 60
    model = lambda f: next(t.rect.x for t in f.texts if "Haiku" in t.text and t.rect.y > low(f))
    was = model(p.now)
    ask(p, "SLOW 40")
    p.until(lambda f: any(t.text in ("•", "••", "•••") and t.rect.y > low(f) for t in f.texts), "the working dots", 8)
    now = model(p.now)
    expect(abs(now - was) < 0.6, f"its model went from {was:.1f} to {now:.1f} as it began")
    p.until(lambda f: not p.is_working(f), "the turn's end", 30)


@check("2-55", ways=(DARK,), s=60)
def meta_names_files(p):
    "+ in Meta's box puts the files picked in it where the caret is, by their paths, and what's written stays"
    file = pathlib.Path(p.rig.env("workshop")["HOME"]) / "projects/lamps.txt"
    file.write_text("lit")
    p.more["BAUDE_PICK"] = str(file)
    p.again()
    p.press("=Meta")
    p.until(lambda f: any("Ask Meta" in t.text for t in f.texts), "Meta's box", 8)
    p.settle(0.3, 5)
    p.type("what is in")
    p.see("what is in", 5)
    foot = p.now.size[1] - 80
    plus = [t for t in p.now.texts if t.icon == "list-add" and t.rect.y > foot]
    expect(plus, "no + in Meta's box")
    p.press(plus[0].rect)
    p.until(lambda f: any('lamps.txt"' in t.text for t in f.lines), "the file's path in the box", 6)
    expect(any("what is in" in t.text for t in p.now.lines), "what was written is gone")


@check("6-59", ways=(DARK,), s=60)
def lines_apart(p):
    "What a card says stands on lines as far apart as an answer's: a question's choices, and a subscription's limits"
    p.go("Where should they go?")
    one, two = text(p, "Client only").rect.y, text(p, "Inferred at install").rect.y
    expect(two - one >= 50, f"two choices are {two - one:.1f} points apart")
    from checks.accounts import subscriptions
    subscriptions(p)
    text(p, "Week")
    p.settle(0.4, 5)
    weeks = sorted(t.rect.y for t in p.now.texts if t.text == "Week")
    expect(len(weeks) >= 2, "two subscriptions with a week's limit")
    expect(weeks[1] - weeks[0] >= 60, f"two subscriptions are {weeks[1] - weeks[0]:.1f} points apart")


@check("6-14", ways=(DARK,), s=60)
def over_the_corner(p):
    "From two lines up every line of the box but its last has the whole width: the box is taller by what that takes over its buttons, and by a line for each after"
    p.mine()
    p.press(p.box)
    tall = []
    for n in range(3):
        if n: p.key("shift+enter")
        p.type("abc"[n] * 3)
        p.settle(0.3, 4)
        tall.append(p.box.rect.h)
    line = tall[2] - tall[1]
    expect(12 <= line <= 22, f"a third line makes it {line:.1f} taller")
    expect(tall[1] - tall[0] >= line + 4, f"a second line makes it {tall[1] - tall[0]:.1f} taller, a third {line:.1f}")
    first, plus = text(p, "aaa"), max((t for t in p.now.texts if t.icon == "list-add"), key=lambda t: t.rect.y)
    expect(first.rect.y < plus.rect.y - 8, "its first line isn't over its buttons")


@check("6-356", ways=(DARK, LIGHT), s=60)
def under_the_buttons(p):
    "A draft that scrolls has the whole box: its words, and the pictures among them, go on down to its foot and fade out behind its buttons; at its end the last line is beside them"
    p.mine()
    p.press(p.box)
    p.type(" ".join(f"word{n}" + (f" [Image {n // 60}]" if n % 60 == 0 and n else "") for n in range(400)) + " ending")
    for n in range(6):
        p.verb(f"dropfiles Message <- {picture(f'under{n}.png')}")
        p.need(f"Remove under{n}.png", 4)
    p.settle(0.5, 6)
    box = p.box.rect
    plus = max((t for t in p.now.texts if t.icon == "list-add" and t.rect.meets(box)), key=lambda t: t.rect.x).rect
    words = lambda: [t for t in p.now.texts if t.rect.meets(box) and "word" in t.text or t.text.endswith("ending")]
    last = max(words(), key=lambda t: t.rect.y)
    p.shot("under-buttons-end.png")
    expect(last.rect.right <= plus.x and abs(last.rect.cy - plus.cy) < 8, f"its last line is at {last.rect}, the buttons at {plus}")
    p.scroll(box, -60)
    p.settle(0.4, 5)
    p.shot("under-buttons-between.png")
    low = max(words(), key=lambda t: t.rect.y)
    expect(low.rect.bottom > plus.y + 4 and low.rect.y < box.bottom, f"its words end at {low.rect.bottom}, over the buttons at {plus.y}")
    look = p.pixels()
    paper = look(box.right - 4, plus.cy)[:3]
    expect(near(look(plus.x - 3, plus.cy)[:3], paper, 14), "words show through beside the +")


@check("3-17", ways=(DARK, LIGHT), s=60)
def half_shown(p):
    "What can't be pressed yet is half its colour and half its ground's, as a browser mixes them: Answer, till a choice is picked"
    p.go("Where should they go?")
    text(p, "Answer")
    p.settle(0.3, 5)                    # (it comes in as it's opened)
    def fill():
        a = text(p, "Answer")
        look = p.pixels()
        return look(a.rect.x - 5, a.rect.cy)[:3], look(a.rect.x - 5, a.rect.y - 14)[:3]
    off, ground = fill()
    for name in ("Client only", "Docked"):
        p.press(text(p, name).rect)
        p.rest(0.4)
    p.settle(0.3, 5)
    lit, _ = fill()
    expect(lit != off, "it's as it was with both answered")
    half = [(a + b) / 2 for a, b in zip(ground, lit)]
    expect(near(off, half, 16), f"it's {off} for {[round(h) for h in half]}")


@check("3-17", ways=(DARK,), s=60)
def picked_by_its_mark(p):
    "Settings names Meta's model with its maker's mark before it, and the accent's dot is as near its name"
    general(p)
    p.settle(0.4, 5)
    row = text(p, "Model").rect
    marks = [t for t in p.now.texts if t.icon and "baude-model" in t.icon and abs(t.rect.cy - row.cy) < 8 and t.rect.x > row.x + 100]
    expect(marks, "no mark before Meta's model")
