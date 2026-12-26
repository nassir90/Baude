"""The terminal (☰ → Terminal): a shell on the host, as the machine's own terminal has it."""
from checks import *

FACES = range(26, 31)                   # look.TERM and the others a terminal's written in
WHERE = ("Workshop", "Attic")
OWN = "cmd+" if rigs.MAC else "ctrl+shift+"
ALL_KEYS = """import os, sys, termios, tty
tty.setraw(0)
os.write(1, b"\\x1b[?1049h\\x1b[?1000h\\x1b[?1002h\\x1b[?1006h\\x1b[?1004h\\x1b[2J\\x1b[Hready\\r\\n")
while True:
    b = os.read(0, 200)
    if b == b"q": break
    os.write(1, repr(b).encode() + b"\\r\\n")
os.write(1, b"\\x1b[?1004l\\x1b[?1002l\\x1b[?1000l\\x1b[?1049l")
"""


def new_tab(p):
    "By its keys, or its button in a browser, which keeps those keys for itself"
    if isinstance(p, Web):
        p.press(p.any("=New Tab", "=New tab", "tab-new"))
    else:
        p.key(OWN + "t")


class Rows(list):
    def __contains__(self, words): return any(words in t for t in self)


def rows(f):
    """What a terminal shows, line by line, top first."""
    out = {}
    for w in f.texts:
        if w.face in FACES:
            out.setdefault(round(w.rect.y + w.rect.h / 2) // 4, []).append((w.rect.x, w.text))
    lines, last = [], None
    for y, parts in sorted(out.items()):
        if last is not None and y - last <= 2:
            lines[-1] += parts
        else:
            lines.append(parts)
        last = y
    return Rows("".join(t for _, t in sorted(x)).rstrip() for x in lines)


def at_words(f, words):
    """Where words of the terminal's are."""
    return next((w for w in reversed(f.texts) if w.face in FACES and words in w.text), None)


def prompt(p, s=12):
    p.until(lambda f: rows(f) and rows(f)[-1].endswith("$"), "a prompt", s)


def open_it(p):
    """☰ → Terminal, with a shell of known habits."""
    p.press(p.any(*("=Menu", "open-menu")))
    p.rest(0.3)
    p.press(p.any("=Terminal"))
    prompt(p)
    run(p, "export LC_ALL=C.UTF-8 PS1='$ '; clear")
    p.until(lambda f: rows(f) == ["$"], "a clear screen")


def run(p, line):
    p.type(line)
    p.key("enter")


def says(p, line, words, s=6):
    run(p, line)
    p.until(lambda f: words in rows(f), f"{words!r} after {line!r}", s)


def script(p, name, text):
    """A program of ours the rig's shell can run."""
    (p.rig.root / name).write_text(text)
    return p.rig.root / name


@check("6-268", "2-74", web=True)
def terminal_tabs(p):
    "☰ → Terminal is a shell that's typed in at once; tabs are opened, changed and closed by keys and presses, and still there when it's opened again"
    open_it(p)
    says(p, "echo one$((1+1))", "one2")
    new_tab(p)
    p.until(lambda f: "one2" not in rows(f) and rows(f) and rows(f)[-1].endswith("$"), "a second tab's prompt", 10)
    says(p, "echo two$((1+1))", "two2")
    p.key("ctrl+pageup")
    p.until(lambda f: "one2" in rows(f) and "two2" not in rows(f), "the first tab again")
    p.press(p.any("Hide", "=Close", "window-close", inside=Rect(p.now.size[0] - 60, 0, 60, 50)))
    p.until(lambda f: not rows(f), "the terminal put away")
    p.rest(0.4)
    p.press(p.any("=Menu", "open-menu"))
    p.rest(0.3)
    p.press(p.any("=Terminal"))
    p.until(lambda f: "one2" in rows(f), "the same shells")
    says(p, "echo again$((2+2))", "again4")
    run(p, "exit")
    p.until(lambda f: "two2" in rows(f), "the tab left once its shell's gone")
    if isinstance(p, Web): run(p, "exit")       # (a browser keeps ⌘W too)
    else: p.key(OWN + "w")
    p.until(lambda f: not rows(f), "nothing left of it")


@check("6-269", "2-74", web=True)
def terminal_copy(p):
    "Text is picked by dragging, a word by two presses, a line by three; it's copied and pasted; Ctrl+C stops the program"
    open_it(p)
    says(p, "echo alpha beta-gamma delta", "alpha beta-gamma delta")
    w = p.until(lambda f: next((w for w in f.texts if w.face in FACES and w.text.startswith("alpha")), None), "what it said")
    one = w.rect.w / len(w.text.rstrip())
    p.drag((w.rect.x + 1, w.rect.cy), (w.rect.x + one * 5 - 1, w.rect.cy))
    p.key(OWN + "c")
    p.until(lambda f: p.copied() == "alpha", "the word that was dragged over, copied", 2)
    p.twice((w.rect.x + one * 8, w.rect.cy))
    p.key(OWN + "c")
    p.until(lambda f: p.copied() in ("beta-gamma", "beta"), "a word", 2)
    p.rest(0.7)                     # (else they're counted on from the two)
    p.thrice((w.rect.x + one * 8, w.rect.cy))
    p.key(OWN + "c")
    p.until(lambda f: p.copied().rstrip("\n") == "alpha beta-gamma delta", "a line", 2)
    p.type("echo x")
    p.key(OWN + "v")
    p.until(lambda f: "$ echo xalpha beta-gamma delta" in rows(f), "it pasted at the prompt")
    p.key("ctrl+c")
    p.rest(0.2)
    run(p, "sleep 60")
    p.rest(0.4)
    p.key("ctrl+c")
    says(p, "echo free$((1+1))", "free2", 3)


@check("2-75", "6-271", web=True)
def terminal_scrollback(p):
    "Fifty lines, cleared, are right above the prompt when scrolled to; a key brings the prompt back"
    open_it(p)
    says(p, "seq -f line%g 50", "line50")
    prompt(p)
    p.key("ctrl+l")
    p.until(lambda f: rows(f) == ["$"], "a clear screen")
    middle = (p.now.size[0] / 2, p.now.size[1] / 2)
    p.scroll(middle, 0 - 120)
    p.rest(0.5)
    r = p.until(lambda f: "line50" in rows(f) and rows(f), "what went by")
    i = next(i for i, t in enumerate(r) if t == "line50")
    ys = [w.rect.y for w in p.now.texts if w.face in FACES and (w.text.startswith("line50") or w.text.startswith("$"))]
    expect(r[i - 1] == "line49" and r[i + 1].startswith("$") and max(ys) - min(ys) < 60, f"empty lines were kept: {r[-6:]}")
    for _ in range(6):
        p.scroll(middle, -300)
    p.until(lambda f: "line1" in rows(f) and "$ seq" in rows(f), "the first of it")
    # (a key while the wheel still turns is scrolled away from)
    p.rest(0.5)
    p.type("e")
    p.until(lambda f: rows(f) == ["$ e"], "the prompt again")
    p.key("ctrl+l", 5)
    p.scroll(middle, -360)
    r = p.until(lambda f: "line50" in rows(f) and rows(f), "it's still a few lines up after five more")
    expect(p.now.size[1] / 18 > 20 and len(r) < 30, f"screens of blanks: {r[-9:]}")


@check("P2215", web=True)
def terminal_smooth(p):
    "A terminal's text follows the fingers to the point, can rest between two lines, and a click of a mouse's wheel takes it there over several frames; what the program writes meanwhile leaves it where it is"
    open_it(p)
    says(p, "seq -f line%g 200; (sleep 4; echo late) &", "line200")
    middle = (p.now.size[0] / 2, p.now.size[1] / 2)
    at = lambda f, words: next((w.rect.y for w in f.texts if w.face in FACES and w.text.rstrip() == words), None)
    p.rest(0.3)
    was = at(p.now, "line190")
    p.fling(middle, -50)
    p.rest(0.5)
    went = at(p.now, "line190") - was
    # (each of a throw's hundred steps is posted in whole sixteenths of a point, the rest cut off)
    expect(-3.5 <= went - 50 <= 1.5, f"50 points of the fingers moved it {went}")
    p.rest(4)
    here = at(p.now, "line190")
    expect(here is not None and abs(here - was - went) < 0.6, f"it moved as the program wrote: {here} from {was + went}")
    w = p.watch()
    p.scroll(middle, -100)
    p.rest(0.5)
    ys = [y for y in (at(f, "line190") for f in w.stop().frames) if y is not None]
    expect(ys[-1] - ys[0] > 60, f"a click took it {ys[-1] - ys[0]}")
    expect(all(b >= a - 0.6 for a, b in zip(ys, ys[1:])), f"a click went to and fro: {ys}")
    # (a browser doesn't say whose the wheel is)
    isinstance(p, Web) or quick(len(set(ys)) >= 4, f"a click was a jump: {sorted(set(ys))}")
    p.type("e")
    p.until(lambda f: at(f, "$ late") is not None and at(f, "line200") is not None, "the end again")


@check("6-270", web=True)
def terminal_programs(p):
    "A full-screen program gets keys with Ctrl, presses, the wheel and the loss of the keys; Shift picks text all the same; its screen goes with it"
    open_it(p)
    run(p, "echo before")
    says(p, f"python3 {script(p, 'keys.py', ALL_KEYS)}", "ready")
    expect("before" not in rows(p.now), "the screen before is under the program's")
    p.key("ctrl+left")
    p.until(lambda f: "[1;5D" in rows(f), "Ctrl+←")
    w = at_words(p.now, "ready")
    p.press((w.rect.x + 1, w.rect.cy))
    p.until(lambda f: "[<0;1;1M" in rows(f) and "[<0;1;1m" in rows(f), "a press at the first cell")
    p.scroll((w.rect.x + 1, w.rect.cy), 60)
    p.until(lambda f: "[<65;1;1M" in rows(f), "the wheel")
    with p.held("shift"):
        p.drag((w.rect.x + 1, w.rect.cy), (w.rect.x + w.rect.w - 1, w.rect.cy))
    p.key(OWN + "c")
    p.until(lambda f: p.copied() == "ready", "text picked with Shift", 2)
    new_tab(p)
    p.until(lambda f: "ready" not in rows(f), "another tab", 10)
    prompt(p)
    p.key("ctrl+pageup")
    p.until(lambda f: "[O" in rows(f) and "[I" in rows(f), "that it lost the keys, and has them again")
    p.type("q")
    p.until(lambda f: "before" in rows(f) and "ready" not in rows(f), "the screen as it was")


@check("3-97", "6-272", web=True)
def terminal_signs(p):
    "Colours, weights, wide characters, boxes and icon signs, each in its cells"
    open_it(p)
    says(p, r"printf '\e[31mred\e[0m \e[1mbold\e[0m \e[3mitalic\e[0m \e[7minverse\e[0m \e[4munder\e[0m\n漢字|\nab  |\n\356\202\240 \357\201\273|\nabc|\n┌┐\n└┘\n' ; echo end$((1+1))", "end2")
    p.rest(0.4)
    ends = [w.rect.right for w in p.now.texts if w.face in FACES and w.text.endswith("|") and len(w.text) < 6]
    f = p.now
    faces = {w.text.strip(): w.face for w in f.texts if w.face in FACES}
    expect(faces.get("bold") == 27 and faces.get("italic") == 28, f"no weights: {faces}")
    expect(any(w.face == 30 and "\uf07b" in w.text for w in f.texts), "no folder in the signs' own face")
    p.shot(p.rig.root / "signs.png")


@check("6-273", "3-98", s=60, web=True)
def terminal_many(p):
    "Six opened at once each have a clean prompt, and what's typed reaches them"
    open_it(p)
    for i in range(5):
        new_tab(p)
        p.type(f"echo n{i}$((1+1))\n")
        p.until(lambda f: f"n{i}2" in rows(f), f"tab {i}'s answer", 12)
        r = rows(p.now)
        expect(not any("VTE" in t or "\x1b" in t or "[?" in t or ";c" in t for t in r), f"its answers are typed in: {r}")


@check("5-92", web=True)
def terminal_hosts(p):
    "From the caret at the end of ☰ → Terminal it's any host's"
    for name in WHERE:
        p.press(p.any("=Menu", "open-menu"))
        p.rest(0.3)
        row = p.any("=Terminal")
        p.press((p.now.size[0] - 27, row.seen.cy))
        p.rest(0.3)
        p.press(p.any("=" + name, *(["=local"] if name == "Workshop" else []), inside=Rect(row.rect.x - 180, row.seen.cy, p.now.size[0], 160)))
        prompt(p)
        says(p, "pwd; echo ok$((1+1))", "ok2")
        expect(("/attic/home" in rows(p.now)) == (name == "Attic"), f"it's not on {name}: {rows(p.now)[-4:]}")
        p.press(p.any("Hide", "=Close", "window-close", inside=Rect(p.now.size[0] - 60, 0, 60, 50)))
        p.until(lambda f: not rows(f), "the terminal put away")
        p.rest(0.3)


@check("6-269", s=60, web=True)
def terminal_endless(p):
    "A flood of lines is drawn as it goes, read to its end, and leaves a prompt that's typed in"
    open_it(p)
    # (as much as is read here in some seconds: the host queues it all however slowly it's read, so what's longer has Ctrl+C wait)
    run(p, "yes 'all work and no play' | head -100000; echo done$((1+1))")
    p.until(lambda f: rows(f).count("all work and no play") > 10, "its lines", 4)
    p.until(lambda f: "done2" in rows(f), "its end", 30)
    says(p, "echo still$((1+1))", "still2")


@check("6-268", ways=(DARK, LIGHT_NARROW), web=True)
def terminal_size(p):
    "The program is told how large it is, at once and as the window changes"
    open_it(p)
    def size():
        size.n += 1
        run(p, f"clear; echo size{size.n} $(stty size)")
        return p.until(lambda f: next((tuple(map(int, t.split()[1:])) for t in rows(f) if re.fullmatch(rf"size{size.n} \d+ \d+", t)), None), "its size")
    size.n = 0
    a = size()
    w, h = p.now.size
    p.resize(w - 180, h - 120)
    p.rest(0.5)
    b = size()
    expect(abs(a[0] - b[0] - 120 / 18.5) < 1.6 and abs(a[1] - b[1] - 180 / 9) < 3, f"{a} became {b}")
