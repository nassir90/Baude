"""The page on a phone: fingers, one page at a time, and the phone's own Back."""
from checks import *

NAMES = "Search sessions"


@check("D-31", "2-93", web="only", s=100)
def phone(p):
    "On a phone's width the list opens a chat, a finger scrolls it and it glides on, and Back goes to the list where it was"
    p.call("fingers")
    p.resize(390, 844)
    tap = lambda r: (p.call("finger", type="touchStart", x=r.cx, y=r.cy), p.call("finger", type="touchEnd"))
    p.until(lambda f: f.find(NAMES) or f.find("Back"), "the narrow page", 8)
    title = "Fix the slow clock"      # (one long enough to scroll)
    p.row(title)
    p.settle(0.5, 6)
    at = lambda f: next((l.rect.y for l in f.lines if l.text == title and l.rect.y > 300), None)
    row = p.row(title).rect
    where = at(p.now)                            # (its group goes first as it's opened: the row keeps its place, the list's own way down doesn't)
    tap(row)
    p.until(lambda f: p.js("document.title").endswith(title), "the chat", 10)
    p.until(lambda f: f.words(Rect(0, 60, 390, 600)), "its messages", 10)
    expect(p.js("document.activeElement.inputMode") != "", "the phone's keyboard comes up as a chat opens")
    p.settle(0.4, 6)
    was = p.now.scrolled(Rect(100, 300, 10, 10))
    p.call("swipe", x=200, y=250, dx=0, dy=300, ms=130)
    p.until(lambda f: f.scrolled(Rect(100, 300, 10, 10)) != was, "a finger to scroll it", 5)
    p.settle(0.4, 8)
    p.js("history.back()")
    p.until(lambda f: f.find(title) and f.find("New session"), "the list again", 8)
    p.settle(0.3, 4)
    expect(where and abs((at(p.now) or 0) - where) < 2, f"the list isn't where it was: its row's at {at(p.now)}, it was at {where}")
    p.js("history.forward()")
    p.until(lambda f: not f.find("New session"), "the chat, by Forward", 8)


def on_phone(p):
    """The page at a phone's width, and a finger's tap."""
    p.call("fingers")
    p.resize(390, 844)
    p.until(lambda f: f.find(NAMES) or f.find("Back"), "the narrow page", 8)
    p.settle(0.4, 6)
    return lambda r: (p.call("finger", type="touchStart", x=r.cx, y=r.cy), p.call("finger", type="touchEnd"), p.settle(0.3, 6))


@check(web="only", s=100)
def phone_meta(p):
    "On a phone Meta is a page of its own: a form it brings up is over its box, whole and within the width, and is submitted by a tap"
    tap = on_phone(p)
    tap(p.see("=Meta").rect)
    p.need("=Rotate")
    tap(next(c for c in p.now.controls if c.role == "field").rect)
    p.until(lambda f: f.field, "the box with the keys", 5)
    p.type('APP open_form {"form": "new_group"}')
    p.until(lambda f: f.field and "new_group" in f.field.value, "it's typed in the box", 5)
    p.shot("phone-meta-typed.png")
    p.key("enter")
    p.see("=Create", 20, kind="control")
    p.until(lambda f: not p.is_working(f), "the turn's end", 20)
    p.settle(0.4, 6)
    p.shot("phone-meta-form.png")
    f = p.now
    wide = [c.rect for c in f.controls if c.name in ("Cancel", "Create", "Its name")]
    expect(wide and all(r.x >= 0 and r.right <= 390 for r in wide), f"the form's parts go past the edge: {wide}")


@check(web="only", s=100)
def phone_settings(p):
    "On a phone Settings' Dependencies is a page within the width, each program with what installs it"
    tap = on_phone(p)
    p.shot("phone-home.png")
    under = {l.text for l in p.now.lines}      # (the list, still told of under it)
    tap(p.see("Main menu").rect)
    for _ in range(4):
        if p.now.find("=Settings"): break
        p.call("swipe", x=220, y=420, dx=0, dy=-300, ms=250)
        p.settle(0.5, 6)
    p.shot("phone-menu.png")
    tap(p.see("=Settings").rect)
    p.rest(1)
    p.shot("phone-settings.png")
    from checks.phone import pages_bar
    p.until(lambda f: len(pages_bar(f)) > 4, "the bar at its foot", 5)
    tap(max(pages_bar(p.now), key=lambda c: c.rect.x).seen)      # (the last of it, cut by the edge)
    p.see("Claude Code", 10)
    p.settle(0.3, 5)
    p.shot("phone-deps.png")
    over = [l.text for l in p.now.lines if l.rect.right > 391 and l.text not in under]
    expect(not over, f"past the edge: {over[:5]}")


@check("1-66", web="only", s=60)
def phone_models(p):
    "On a phone the models are a list over the chat, clear of the message box: its search and its rows are one height, two words narrow it, and a press picks"
    p.mine()
    p.call("fingers")
    p.resize(390, 844)
    tap = lambda r: (p.call("finger", type="touchStart", x=r.cx, y=r.cy), p.call("finger", type="touchEnd"))
    p.rest(0.8)
    if p.now.find("New session"):
        tap(p.any("Tidy the pantry").rect)
        p.rest(0.8)
    tap(next(l for l in p.now.lines if l.text.startswith(("Opus", "Sonnet", "Haiku")) and l.rect.y < 110).rect)
    p.until(lambda f: f.find("Sonnet 5.5") and f.find("Haiku 4.5"), "the models", 4)
    p.rest(0.8)
    p.shot("phone-models.png")
    find = p.now.find("Search models")
    rows = sorted(l.rect.cy for l in p.now.lines if l.text in ("Opus 5.6", "Sonnet 5.5", "Haiku 4.5") and l.rect.y > find.rect.y)
    expect(len(rows) >= 2, f"the models under the search: {rows}")
    expect(max(rows) < 844 - 60, f"the list reaches the message box: {rows}")
    tap(find.rect)
    p.type("son 5")
    p.until(lambda f: f.find("Sonnet 5.5") and not f.find("Haiku 4.5"), "only what has both words", 3)
    tap(p.now.find("Sonnet 5.5").rect)
    p.until(lambda f: not f.find("Search models"), "it closes", 3)
    p.rest(0.8)
    tap(p.any("=Menu", "open-menu").rect)
    p.until(lambda f: f.find("Model") and f.find("Sonnet 5.5"), "the menu says what was picked", 4)


@check("P368-1", "P414-1", "P415-1", web="only", own=True, s=100)
def phone_git(p):
    "On a phone the Git page has the pull requests with their pills in the title's line and every commit whole within the width, at the usual size of text and at twice it; a pull request opens to what it says"
    import git_repo
    from checks.memory import foot
    from checks.settings import another_writes
    git_repo.make(p.rig.root)
    p.rig.pulls()
    p.call("fingers")
    p.resize(390, 844)

    def tap(r):
        r = p.see(r, 8).rect if isinstance(r, str) else r
        p.call("finger", type="touchStart", x=r.cx, y=r.cy)
        p.call("finger", type="touchEnd")
        p.rest(0.3)
        p.settle(0.3, 5)
    p.until(lambda f: f.find("Search sessions") or f.find("Back"), "the narrow page", 8)
    p.call("finger", type="touchStart", x=200, y=27)      # (its rows are taller once it's a finger's)
    p.call("finger", type="touchEnd")
    p.settle(0.4, 5)
    if not p.now.find("Back"): tap(p.row("Fix the slow clock").rect)
    foot(p, tap, "Git")
    p.until(lambda f: f.find("Oil wheel number 29", kind="text") and f.find("Not pushed yet", kind="text"), "the pull requests and the commits", 15)

    def in_line(size):
        p.settle(0.5, 8)
        p.shot(f"phone-git-{size}.png")
        tags = [l for l in p.now.lines if re.fullmatch(r"(1[2-9]|2\d|30)\b.*", l.text.strip()) and l.rect.y > 90]
        expect(len(tags) >= 3, f"{size}: the pull requests in sight are {[t.text for t in tags]}")
        for l in tags:
            number, *title = l.words
            if title: expect(abs(number.rect.cy - title[0].rect.cy) < 4, f"{size}: {l.text}: the pill is at {number.rect.cy:.0f}, its title at {title[0].rect.cy:.0f}")
        past = [l.text for l in p.now.lines if l.rect.right > 391]
        expect(not past, f"{size}: past the edge: {past[:5]}")
    in_line("usual")
    another_writes(p, {"text_scale": 2.0})
    p.until(lambda f: f.find("Not pushed yet", kind="text") is None or f.find("Not pushed yet", kind="text").rect.h > 20, "the larger text", 8)
    in_line("twice")
    another_writes(p, {"text_scale": 1.0})
    p.until(lambda f: f.find("Not pushed yet", kind="text") and f.find("Not pushed yet", kind="text").rect.h <= 20, "the usual text", 8)
    p.settle(0.5, 8)
    r = next(l for l in p.now.lines if l.text.strip().startswith("14")).words[0].rect
    tap(r)
    p.see("The hands went round once", 8, kind="text")
    p.settle(0.3, 5)
    p.shot("phone-git-read.png")


@check("P350-1", web="only", s=60)
def phone_dark(p):
    "On a phone Settings says whether it's light or dark, or as the phone is: picked it's so at once"
    p.call("fingers")
    p.resize(390, 844)
    tap = lambda r: (p.call("finger", type="touchStart", x=r.cx, y=r.cy), p.call("finger", type="touchEnd"), p.settle(0.3, 6))
    p.until(lambda f: f.find("Main menu"), "the narrow page", 8)
    def settings():
        from checks.phone import pages_bar, said
        tap(p.see("Main menu").rect)
        for _ in range(4):
            if p.now.find("=Settings"): break
            p.call("swipe", x=220, y=420, dx=0, dy=-300, ms=250)
            p.settle(0.5, 6)
        tap(p.see("=Settings").rect)
        p.until(lambda f: len(pages_bar(f)) > 4, "the bar at its foot", 5)
        tap(next(c for c in pages_bar(p.now) if said(c) == "General").rect)
        return p.see("Appearance", 6, kind="text")
    ink = lambda f=None: int(next(w for l in (f or p.now).lines for w in l.words if w.text.strip() == "Appearance").ink.lstrip("#")[:2], 16) > 128
    settings()
    was = ink()
    tap(p.see("Follow System").rect)
    p.shot("phone-appearance.png")
    tap(p.see("=Light" if was else "=Dark").rect)
    p.until(lambda f: f.find("Appearance", kind="text") and ink(f) != was, "the other look", 4)
    p.shot("phone-dark.png")
