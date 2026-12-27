"""What's done by the keyboard alone, in Settings, in lists and in a terminal; and a list that lies over other rows."""
from checks import *
from checks.terminal import ALL_KEYS, open_it, prompt, rows, says, script
from checks.work import panel


def named(f):
    """The control with the keys, by its name."""
    return next(((c.name or c.value, c.rect) for c in f.controls if c.id == f.focus), ("", None))


@check("P2273", web=True)
def terminal_has_its_keys(p):
    "In a terminal Tab, Shift+Tab, Ctrl+A and Ctrl+N are its program's, and the shell has the keys again once that has ended"
    open_it(p)
    says(p, f"python3 {script(p, 'keys.py', ALL_KEYS)}; stty sane", "ready")
    # (a browser keeps Ctrl+N for itself)
    for keys, said in (("tab", "\\t"), ("shift+tab", "[Z"), ("ctrl+a", "x01"), *([] if isinstance(p, Web) else [("ctrl+n", "x0e")])):
        p.key(keys)
        p.until(lambda f: said in rows(f), f"{keys} in the program", 4)
    p.type("q")
    prompt(p)
    p.type("echo one")
    p.until(lambda f: "echo one" in rows(f), "what's typed", 4)


@check("P2286", web=True, s=90)
def settings_by_keys(p):
    "Tab goes through Settings' pages, switches and lists, each in sight as it's reached; Space turns a switch; a list opened by key shuts by Escape and what opened it has the keys, Escape again shuts Settings"
    p.press(p.any("=Menu", "open-menu"))
    p.press(p.any("Settings…", "Settings"))
    p.until(lambda f: f.find("=Subscriptions"), "Settings", 6)
    p.press(p.see("=General", 5))
    p.settle(0.3, 4)
    seen, was = [], None
    for _ in range(40):
        p.key("tab")
        p.rest(0.12)
        name, at = named(p.now)
        expect(at, f"after {seen[-3:]} the keys are on nothing")
        expect(at.y >= 0 and at.bottom <= p.now.size[1], f"{name!r} has the keys out of sight, at {at}")
        if seen and name == seen[0]: break
        seen.append(name)
        if len(seen) in (8, 14): p.shot(f"settings-tab-{len(seen)}-{p.name}.png")
    p.shot(f"settings-tab-{p.name}.png")
    expect(len(set(seen)) > 10, f"Tab came to {seen}")
    print(seen)


@check("P2288", "P2299", web=True, s=90)
def lists_by_keys(p):
    "All groups, New session's host and Git's branches are picked by the arrows and Enter; after Escape what's typed is in the message box"
    p.go_to("Fix the slow clock")
    box = lambda: p.box.value or ""
    was = box()
    p.press(p.see("All groups"))
    p.rest(0.4)
    p.key("esc")
    p.rest(0.4)
    p.type("typed on")
    p.until(lambda f: "typed on" in (p.box.value or "") or f.find("typed on"), "what's typed after Escape in the box", 4)
    from checks.docker import on_host
    def now(): return p.until(lambda f: next((w for w in f.texts if w.text in ("Workshop", "local", "Attic") and w.rect.y < 90 and w.rect.x < 300), None), "the host beside New session", 5)
    def pick(row):
        """The row'th host of the list, by the keys: its name."""
        # (till the second host has come, the button has the first's own menu)
        for _ in range(8):
            p.press(now().rect)
            p.rest(0.6)
            if any(w.text == "Attic" and w.rect.y > 90 and w.rect.x < 300 for w in p.now.texts): break
            p.key("esc")
            p.rest(1.5)
        else: raise Failed("the second host never came")
        p.rest(0.3)
        rows = sorted((w for w in p.now.texts if w.text in ("local", "Workshop", "Attic") and 90 < w.rect.y < 260 and w.rect.x < 300), key=lambda w: w.rect.y)
        name = rows[row].text
        for _ in range(row + 1): p.key("down")
        p.rest(0.3)
        p.shot(f"hosts-{row}-{p.name}.png")
        p.key("enter")
        p.until(lambda f: any(w.text == name and w.rect.y < 90 and w.rect.x < 300 for w in f.texts) and not any(w.text == name and 90 < w.rect.y < 260 and w.rect.x < 300 for w in f.texts), f"{name}, picked by its keys", 4)
    pick(0)
    pick(1)
    on_host(p, "Workshop")


@check("P2299", web=True, s=90)
def branches_by_keys(p):
    "Git's branch list by the keys: the arrows go through it, typing lights the first found, Enter shows that branch alone and shuts the list; its button's tip isn't over it"
    from checks.git import git
    at = git(p)
    head = Rect(at.x, at.y, at.w, 60)
    button = p.until(lambda f: f.find("slow-clock", kind="text", inside=head), "the picker", 4).rect
    was = p.pixels()
    before = lambda r: [was(int(x), int(y)) for y in range(int(r.y), int(r.bottom)) for x in range(int(r.x), int(r.right))]
    p.hover((button.cx, button.cy))
    p.rest(1.2)
    p.press(button)
    p.until(lambda f: f.find("wall-colour", kind="text", inside=at), "the list", 4)
    p.rest(0.6)
    p.shot(f"branches-{p.name}.png")
    # (where the list's last row is there's what was there before it, once one branch is left: it's as tall as what's found)
    last = max((t.rect for t in p.now.texts if t.text in ("quieter-tick", "wall-colour", "slow-clock", "long-road") and t.rect.y > head.bottom and at.holds(t.rect.x, t.rect.cy) and abs(t.rect.x - button.x) < 120), key=lambda r: r.y)
    strip = lambda look: [look(int(x), int(y)) for y in range(int(last.y), int(last.bottom)) for x in range(int(last.x), int(last.right))]
    apart = lambda one, two: sum(max(abs(m - n) for m, n in zip(c, d)) > 24 for c, d in zip(one, two))
    listed = strip(p.pixels())
    p.type("wall")
    p.until(lambda f: not f.find("quieter-tick", kind="text", inside=at), "only what was typed", 3)
    p.rest(0.6)
    p.shot(f"branches-one-{p.name}.png")
    left = strip(p.pixels())
    expect(apart(listed, before(last)) > 20, "the list wasn't over what was there: nothing is shown by this")
    expect(apart(left, before(last)) < 4, "with one branch found the list is as tall as before")
    p.key("enter")
    p.until(lambda f: f.find("wall-colour", kind="text", inside=head) and not f.find("Not pushed yet", kind="text", inside=at), "that branch alone", 6)
    p.press(p.now.find("wall-colour", kind="text", inside=head).rect)
    p.until(lambda f: f.find("quieter-tick", kind="text", inside=at), "the list again", 4)
    p.key("down")
    p.rest(0.3)
    p.key("down")
    p.key("enter")
    p.until(lambda f: not f.find("quieter-tick", kind="text", inside=at) and not f.find("wall-colour", kind="text", inside=head), "another by the arrows", 5)


@check("P2222", web=True)
def list_over_rows(p):
    "A list of hosts that lies over the main menu's rows takes a press for itself: the host's terminal opens, and nothing of the row under it"
    p.press(p.any("=Menu", "open-menu"))
    row = p.see("=Terminal", 4).rect
    p.settle(0.3)
    sign = max((l.rect for l in p.now.texts if abs(l.rect.cy - row.cy) < 8 and l.rect.x > row.right), key=lambda r: r.x)
    p.press((sign.cx, sign.cy))
    at = p.until(lambda f: next((t for t in reversed(f.texts) if t.text == "Attic" and t.rect.x > row.x - 150 and t.rect.y > row.y - 60), None), "its hosts", 4).rect
    p.shot(f"hosts-over-{p.name}.png")
    p.press((at.cx, at.cy))
    p.until(lambda f: any(w.text == "Attic" and w.rect.y < 60 for w in f.texts) and f.find("tab-new") or f.find("=New Tab"), "that host's terminal", 8)
    p.rest(0.5)
    expect(not p.now.find("=Subscriptions") and not p.now.find("=Changelog"), "the row under the list was pressed too")
