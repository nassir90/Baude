"""Settings' Subscriptions: what's used, the filter, adding, turning off, removing. Pictures of each step go to .tmp/shots."""
import contextlib, re

from checks import *


def subscriptions(p):
    p.press(p.any("open-menu", "=Menu"))
    p.press(p.any("Settings…", "Settings"))
    p.press(p.see("=Subscriptions", 5, role="button"))
    p.need("Add Subscription", 5)
    p.settle(0.3, 5)


def picture(p, step):
    p.settle(0.25, 4)
    p.shot(f"accounts-{step}-{'light' if p.light else 'dark'}-{p.now.size[0]:.0f}.png")


def form(p, provider="Claude"):
    subscriptions(p)
    p.press("Add Subscription")
    p.see("Add a Subscription", 3)
    p.press(p.see(provider, role="button", last=True))
    p.see(f"Add {provider} account", 3)
    p.settle(0.2, 3)


@check("4-82", "2-79", "3-116", web=True, s=90)
def usage_bars(p):
    "Each subscription has its limits with a percentage and a reset, and grouping and sorting keep them"
    subscriptions(p)
    p.show("64%", 12)
    p.show("38%", 3)
    p.show("resets in", 3)
    picture(p, "bars")
    for how in ("Provider", "Host", "Time to Reset", "Usage"):
        p.press(p.see(f"={how}", role="button", last=True))   # (the left bar has a Host of its own)
        p.rest(0.3)
        expect(p.now.has("64%") and p.now.has("38%"), f"{how} dropped the usage already read")
        picture(p, how.split()[0].lower())


@check("4-84", ways=(LIGHT, DARK_NARROW), web=True, s=90)
def host_filter(p):
    "The hosts filter finds a host as it's typed and shows only it; with Shift a second one joins, the list left open"
    subscriptions(p)
    p.show("64%", 12)
    p.press(p.any("Hosts: local", "Hosts: Workshop"))          # (it starts on the one picked beside New session)
    here = "Workshop" if isinstance(p, Web) else "local"    # (an app's own host goes by "local")
    p.see("=" + here, 3)
    picture(p, "hosts")
    if isinstance(p, Web):                      # (the page has only the hosts paired with its server)
        p.type("nowhere")
        p.show("No hosts", 3)
        p.key("cmd+a")
        p.type("work")
        p.key("enter")
        p.see("Hosts: Workshop", 3)
        return
    p.type("att")
    p.until(lambda f: f.find("Attic") and not f.find("=" + here, role="menuitem"), "only Attic listed", 3)
    p.key("enter")
    p.see("Hosts: Attic", 3)
    picture(p, "attic")
    p.press("Hosts: Attic")
    box = p.see("Search hosts", 2).rect
    p.press(p.see("=" + here, 3, kind="text", inside=Rect(box.x - 40, box.bottom, 320, 240)), mods="shift")
    p.rest(0.4)
    expect(p.now.find("Search hosts") or p.now.field, "the list closed at a press with Shift")
    picture(p, "both")


@check("3-47", "6-171", own=True, web=True, s=120)
def turned_off(p):
    "A subscription's ⋮ turns it off, says so, and turns it on again"
    subscriptions(p)
    p.show("64%", 12)
    more = "Change this account: CLI default"
    p.press(more)
    p.see("Auto Resume on Reset", 3)
    picture(p, "more")
    p.press("=Disable")
    p.show("Disabled", 5)
    picture(p, "disabled")
    p.press(more)
    p.press("=Enable")
    p.lack("Disabled", 5)


@check("2-78", "3-109", "4-85", ways=(LIGHT_NARROW, DARK), own=True, web=True, s=120)
def sign_in(p):
    "Adding by signing in: a page to open, a code refused and typed again, and the subscription is there"
    form(p)
    p.type("Lamplighters")
    picture(p, "form")
    p.press("Sign in")
    code = p.need("If the page shows a code, paste it here", 10)
    picture(p, "sign-in")
    on, off = p.see("Continue", role="button").rect, p.see("=Cancel", role="button", last=True).rect
    expect(not any("a code,…" in w.text for w in p.now.texts), "what the code's box asks for is cut")
    expect(abs(on.y - off.y) < 1 and 0 < off.x - on.right < 10, "Cancel isn't beside Continue")
    p.press(code)
    p.type("wrong")
    p.key("enter")
    p.show("Invalid code", 8)
    picture(p, "refused")
    p.key("cmd+a")
    p.type("right")
    p.key("enter")
    p.gone("Add Claude account", 10)
    p.show("Lamplighters", 5)
    picture(p, "added")


@check("P540-1", own=True, web=True, s=120)
def off_in_its_chat(p):
    "A chat of a subscription that's turned off says so above its box, and the button there opens Subscriptions with what's on it"
    p.press("New session")
    p.press(p.box)
    p.type("Is anyone there?")
    p.key("cmd+enter")
    subscriptions(p)
    p.show("64%", 12)
    p.press("Change this account: CLI default")
    p.press("=Disable")
    p.show("Disabled", 5)
    p.key("esc")
    p.see("Subscription CLI default is disabled", 8)
    p.press(p.see("=Subscriptions", 3, role="button"))
    p.show("64%", 5)
    p.see("Disabled", 3)
    picture(p, "from-the-chat")


@check("3-114", ways=(LIGHT, DARK_NARROW), web=True, s=90)
def by_tab(p):
    "In Add Claude account Tab goes from the name to the box picked, the button, then Login, Token and Folder, Close, and round; Shift+Tab back"
    form(p)
    p.press("=Token")
    p.press("Account name")
    p.type("Quarry")
    p.key("tab")
    p.type("sk-ant-oat01-pretend")
    def holds(name, keys="tab"):
        p.key(keys)
        p.until(lambda f: name in next((c.name or c.value for c in f.controls if c.id == f.focus), ""), f"the keys on {name}", 3)
    for name in ("Add account", "Login", "Token", "Folder", "Close"): holds(name)
    picture(p, "tab")
    for name in ("Folder", "Token", "Login", "Add account"): holds(name, "shift+tab")
    for name in ("Login", "Token", "Folder", "Close"): holds(name)
    p.key("tab")
    p.type(" Two")
    p.show("Quarry Two", 3)


@check("6-170", own=True, web=True, s=120)
def token(p):
    "Adding by token by the keys alone, the token masked; then renamed and removed"
    form(p)
    p.press("=Token")
    p.press("Account name")
    p.type("Quarry")
    p.key("tab")
    p.type("sk-ant-oat01-pretend")
    picture(p, "token")
    expect("sk-ant" not in p.now.words(), "the token can be read")
    p.key("enter")
    p.gone("Add Claude account", 10)
    p.see("Change this account: Quarry", 5)
    p.press("Change this account: Quarry")
    p.press("Rename…")
    p.see("Rename Quarry", 3)
    picture(p, "rename")
    p.type("Quay")
    p.key("enter")
    p.see("Change this account: Quay", 5)
    p.lack("Quarry", 3)
    p.press("Change this account: Quay")
    p.press("Remove…")
    p.see("Remove Quay?", 3)
    picture(p, "remove")
    p.press(p.see("=Remove", role="button", last=True))
    p.gone("Change this account: Quay", 5)


@check("3-109", ways=(DARK, LIGHT), web=True, s=90)
def ways_in(p):
    "Settings opens from its key, from ☰ and from ☰'s usage, and closes with Escape and with its ×"
    p.until(lambda f: f.has("New session"), "the app", 10)
    def there(how):
        p.see("Add Subscription", 6)
        p.show("CLI default", 8)
        picture(p, "in-" + how)
    p.key("cmd+,")
    p.see("=General", 6, role="button")
    p.press(p.see("=Subscriptions", 3, role="button"))
    there("key")
    p.key("esc")
    p.gone("Add Subscription", 3)
    p.press(p.any("open-menu", "=Menu"))
    p.press(p.any("Settings…", "Settings"))
    there("menu")
    p.press(p.see("Close", role="button", last=True))
    p.gone("Add Subscription", 3)
    p.press(p.any("open-menu", "=Menu"))
    p.press(p.see("resets in", 8, kind="text"))
    there("usage")


@check("3-46", "3-45", ways=(LIGHT, DARK), own=True, web=True, s=60)
def used_up_dimmed(p):
    "In the header's list a subscription that's off or used up is dimmed, and can still be picked"
    with contextlib.closing(p.rig.host()) as h:     # (a token's limits can't be asked for, so it's turned off)
        harbour = next(a["id"] for a in h.ask("accounts", what="list")["accounts"] if a["name"] == "Harbour")
        h.ask("accounts", what="disable", id=harbour, on=True)
    p.go_to("Stopped by a limit")
    p.press(p.see("Subscription this chat runs on", 10))
    p.see("=CLI default", 3)
    p.rest(1)           # (the list's read anew as it opens)
    level = lambda name: sum(int(p.see(name, 3, kind="text", last=True).words[0].ink[i:i + 2], 16) for i in (0, 2, 4))
    on, off = level("=CLI default"), level("=Harbour")
    p.shot(f"accounts-dimmed-{'light' if p.light else 'dark'}.png")
    expect(off > on + 60 if p.light else off < on - 60, f"Harbour, turned off, is drawn as CLI default is: {off}, {on}")
    p.press(p.see("=CLI default", 3, last=True))
    p.show("Subscription → CLI default", 8)
    p.rest(1)           # (the Rust host drops one picked while the last is still being taken up)
    p.press(p.see("Subscription this chat runs on", 5))
    p.press(p.see("=Harbour", 3, last=True))
    p.show("Subscription → Harbour", 8)


# ---- made-up subscriptions with limits of their own

def with_folder(p, name, limits, host="workshop"):
    """One more Claude subscription, by a folder: its Claude (the fake one) says these limits. {key: (percent, hours till its reset)}; its id."""
    at = p.rig.root / f"{name.lower()}-claude"
    at.mkdir(exist_ok=True)
    says(at, limits)
    with contextlib.closing(p.rig.host(host)) as h:
        h.ask("accounts", what="add", provider="claude", name=name, folder=str(at))
        return next(a["id"] for a in h.ask("accounts", what="list")["accounts"] if a["name"] == name)


def says(at, limits):
    (at / "more_limits.json").write_text(json.dumps({k: {"utilization": n, "resetsAt": time.time() + hours * 3600} for k, (n, hours) in limits.items()}))


def card(p, name, f=None):
    """A subscription's row: the height of its name to the next one's, right of the settings' own list."""
    f = f or p.now
    more = sorted((c.rect for c in f.controls if tidy(c.name).startswith("Change this account: ")), key=lambda r: r.y)
    mine = f.find(f"=Change this account: {name}", role="button")
    if not mine:
        return None
    below = next((r.y for r in more if r.y > mine.rect.y + 2), mine.rect.y + 90)
    return Rect(mine.rect.right - 720, mine.rect.y - 4, 720, below - mine.rect.y - 4)


@check("6-166", "6-167", own=True, web=True, s=120)
def by_the_week(p):
    "Sorted by Usage it's the week that counts, by Time to Reset the next reset; each has Week before 5h, and its bars are the accent however full, with the share and the time in words"
    with_folder(p, "Quarry", {"five_hour": (97, 1), "seven_day": (10, 60)})
    with_folder(p, "Quay", {"five_hour": (20, 4), "seven_day": (80, 100)})
    subscriptions(p)
    for n in ("97%", "10%", "20%", "80%"): p.show(n, 12)
    y = lambda name: p.see(f"=Change this account: {name}", 3).rect.y
    p.press(p.see("=Usage", role="button", last=True))
    p.settle(0.3, 4)
    expect(y("Quarry") < y("CLI default") < y("Quay"), f"by Usage: Quarry (10% of the week) at {y('Quarry')}, CLI default (64%) {y('CLI default')}, Quay (80%) {y('Quay')}")
    picture(p, "by-week")
    get = p.pixels()
    found = {}
    for name, week, hours in (("Quarry", "10%", "97%"), ("Quay", "80%", "20%")):
        inside = card(p, name)
        w, h = word(p, week, inside).rect, word(p, hours, inside).rect
        a, b = word(p, "Week", inside).rect, word(p, "5h", inside).rect
        expect(abs(a.y - b.y) < 1 and a.x < b.x, f"{name}'s Week is at {a}, its 5h at {b}")
        expect(w.x < h.x and len([l for l in p.now.lines if inside.meets(l.seen) and "resets in" in l.text]) >= 1, f"{name}: no time in words")
        for percent, r in ((week, w), (hours, h)):
            # (the bar's own left end, before its words)
            found[percent] = get(r.x - 2.5, r.cy)
    expect(max(max(abs(x - y) for x, y in zip(a, b)) for a in found.values() for b in found.values()) < 6, f"the bars aren't one colour: {found}")
    on = get(*(lambda r: (r.x + 5, r.cy))(p.see("Add Subscription", role="button").rect))
    expect(max(abs(x - y) for x, y in zip(on, found["97%"])) < 12, f"the bars are {found['97%']}, the accent {on}")
    p.press(p.see("=Time to Reset", role="button", last=True))
    p.settle(0.3, 4)
    expect(y("Quarry") < y("CLI default") < y("Quay"), f"by Time to Reset: Quarry (1 h) at {y('Quarry')}, CLI default (2.4 h) {y('CLI default')}, Quay (4 h) {y('Quay')}")


@check("3-115", own=True, s=150)
def last_reading(p):
    "Opened after a restart, every subscription has its last reading at once, greyed, then the fresh one, no row moving for it; one that can't be read keeps its last"
    at = p.rig.root / "quarry-claude"
    with_folder(p, "Quarry", {"five_hour": (21, 3), "seven_day": (43, 60)})
    # (one by a token, whose usage can't be asked: its host doesn't list what its turns last said of it)
    with contextlib.closing(p.rig.host()) as h:
        for a in h.ask("accounts", what="list")["accounts"]:
            if a["name"] == "Harbour": h.ask("accounts", what="remove", id=a["id"])
    subscriptions(p)
    p.show("43%", 12)
    p.show("64%", 12)
    says(at, {"five_hour": (22, 3), "seven_day": (47, 60)})
    p.rest(26)                          # (its host keeps a reading for 25 s)
    p.again()
    p.until(lambda f: f.has("New session"), "the app", 15)
    p.press(p.any("open-menu", "=Menu"))
    p.press(p.any("Settings…", "Settings"))
    w = p.watch()
    p.press(p.see("=Subscriptions", 5, role="button"))
    p.show("47%", 15)
    p.rest(0.5)
    w.stop()
    seen = [f for f in w.frames if f.find("=Change this account: Quarry") and f.has("Week", inside=card(p, "Quarry", f))]
    expect(seen, "the rows never came with a reading")
    listed = next(f for f in w.frames if f.find("=Change this account: Quarry"))
    in_row = lambda f, words: f.has(words, inside=card(p, "Quarry", f))
    expect(in_row(seen[0], "43%") and in_row(listed, "43%") and not in_row(listed, "Checking"), f"the first look at Quarry's row says {listed.words(card(p, 'Quarry', listed))!r}")
    rows = {round(c.rect.y) for f in w.frames for c in [f.find("=Change this account: Quarry")] if c}
    at_first = [(tidy(l.text), round(l.rect.y)) for l in listed.lines if l.rect.x > 160 and 100 < l.rect.y < 400]
    expect(len(rows) == 1, f"Quarry's row was at {sorted(rows)}; at first there was {at_first}")
    # (greyed: half as strong as the same words when they're fresh)
    grey = next(f for f in w.frames if f.has("43%", inside=card(p, "Quarry", f)))
    fresh = [f for f in w.frames if f.has("47%", inside=card(p, "Quarry", f))][-1]
    was, now = word(p, "Week", card(p, "Quarry", grey), grey).ink, word(p, "Week", card(p, "Quarry", fresh), fresh).ink
    expect(was != now, f"the last reading is drawn as the fresh one: {was}, {now}")
    # Its Claude can't be asked any more: the last figures stay.
    (at / "no_usage").write_text("true")
    p.key("esc")
    p.rest(0.5)
    subscriptions(p)
    p.rest(4)
    expect(p.now.has("47%", inside=card(p, "Quarry")), f"unread, Quarry's row says {p.now.words(card(p, 'Quarry'))!r}")
    picture(p, "read-again")


def word(p, text, inside, f=None):
    """Those words by themselves, as they're drawn: a limit's name and its time stand on one line."""
    at = lambda f: next((t for t in f.texts if t.text == text and t.seen.meets(inside)), None)
    return at(f) if f else p.until(at, text, 3)


@check("3-110", "6-173", "3-112", ways=(LIGHT, DARK, Way(False, (420, 780))), web=True, own=True, s=120)
def one_step(p):
    "Signing in is one step at a time with one accent button: Sign in, then the page's link and a code's box with Continue, off till something's typed; Cancel is as high as it, on its line or, on a phone, under it"
    if p.now.size[0] < 500:
        p.press(p.any("open-menu", "=Menu", "Main menu", s=5))
        p.settle(0.3, 3)
        p.scroll(Rect(100, 60, 300, 380), 2000)
        p.press(p.any("Settings…", "Settings"))
        p.settle(0.4, 4)
        if not p.now.find("Add Subscription"): p.press(p.see("=Subscriptions", 5, last=True))
        p.need("Add Subscription", 5)
        p.press("Add Subscription")
        p.press(p.see("Claude", 3, role="button", last=True))
        p.see("Add Claude account", 3)
    else:
        form(p)
    p.type("Lamplighters")
    p.press("Sign in")
    p.need("If the page shows a code", 10)
    p.show("Signing in to Claude", 3)
    p.settle(0.3, 4)
    picture(p, "one-step")
    expect(not p.now.find("=Sign in", role="button") and not p.now.find("=Send", role="button", inside=Rect(0, 60, p.now.size[0], 500)), "Sign in is still there beside Continue")
    on, off = p.see("Continue", role="button").rect, p.see("=Cancel", role="button", last=True).rect
    expect(abs(on.h - off.h) < 0.6, f"Continue is {on.h} high, Cancel {off.h}")
    if p.now.size[0] > 520: expect(abs(on.y - off.y) < 0.6, f"Continue's at {on.y}, Cancel at {off.y}")
    else: expect(off.y >= on.bottom - 1, f"on a phone Cancel isn't under Continue: {off}, {on}")
    face = lambda: p.pixels()(on.x + 4, on.cy)
    pale = face()
    p.press("Continue")
    p.rest(0.5)
    expect(not p.now.has("Checking"), "Continue went off with nothing typed")
    p.press(p.see("If the page shows a code", kind="text"))
    p.type("x")
    try: p.until(lambda f: max(abs(a - b) for a, b in zip(face(), pale)) > 20, "Continue lit", 4)
    except Wrong: raise Wrong(f"Continue looks the same with nothing typed: {pale}") from None


@check("3-112", "3-113", own=True, web=True, s=120)
def each_kind(p):
    "The dialog has Login, Token and Folder with Login picked and no path in sight; Folder's box shows as it's picked, with the keys; a sign-in names its own service and no other"
    names = {"Claude", "Codex", "Antigravity"}
    form(p)
    expect([n for n in ("Login", "Token", "Folder") if p.now.find("=" + n, role="button")] == ["Login", "Token", "Folder"], "its three tabs aren't there")
    boxes = lambda f: [c for c in f.controls if c.role == "field" and c.rect.w > 200 and c.rect.x > 150]
    top = len(boxes(p.now))
    expect(not p.now.has("~/.claude") and not p.now.has("CLAUDE_CONFIG_DIR"), "a folder's path is asked for with Login picked")
    p.press("=Folder")
    p.settle(0.2, 3)
    expect(len(boxes(p.now)) == top + 1, f"Folder picked, there are {len(boxes(p.now))} boxes, {top} before")
    folder = max(boxes(p.now), key=lambda c: c.rect.y)
    expect(p.now.focus == folder.id, "the folder's box hasn't the keys")
    p.key("esc")
    p.gone("Add Claude account", 3)
    p.settle(0.2, 3)
    for kind in ("Claude", "Codex"):
        if not p.now.find("Add a Subscription"): p.press("Add Subscription")
        p.see("Add a Subscription", 3)
        p.press(p.see(kind, role="button", last=True))
        p.see(f"Add {kind} account", 3)
        p.type("Lamplighters")
        p.press("Sign in")
        line = p.until(lambda f: next((l for l in f.lines if l.text.startswith("Signing in to")), None), "what's signed in to", 8)
        expect(tidy(line.text).rstrip("….") == f"Signing in to {kind}", f"{kind}'s says {line.text!r}")
        head = p.see(f"Add {kind} account").rect
        inside = Rect(line.rect.x - 10, head.y, 420, 340)     # (the dialog's own, not the page behind)
        others = [l.text for l in p.now.lines if inside.meets(l.seen) and l.rect.y >= head.y and any(n in l.text for n in names - {kind}) and l.rect.x >= line.rect.x - 10 and l.rect.y > line.rect.y]
        expect(not others, f"{kind}'s sign-in says {others}")
        p.key("esc")
        p.gone(f"Add {kind} account", 3)
        p.settle(0.2, 3)


@check("4-87", own=True, web=True, ways=(LIGHT, DARK, Way(True, (420, 780))), s=120)
def again_named(p):
    "Sign In Again… names the subscription and its service, with one step; Escape leaves everything as it was"
    with_folder(p, "Quarry", {"five_hour": (21, 3), "seven_day": (43, 60)})
    with contextlib.closing(p.rig.host()) as h:
        was = h.ask("accounts", what="list")["accounts"]
        if p.now.size[0] < 500:
            p.press(p.any("open-menu", "=Menu", "Main menu", s=5))
            p.settle(0.3, 3)
            p.scroll(Rect(100, 60, 300, 380), 2000)
            p.press(p.any("Settings…", "Settings"))
            p.settle(0.4, 4)
            if not p.now.find("Add Subscription"): p.press(p.see("=Subscriptions", 5, last=True))
            p.need("Add Subscription", 5)
        else:
            subscriptions(p)
        p.press(p.see("Change this account: Quarry", 8))
        p.press(p.see("Sign In Again…", 3))
        p.see("Sign in to Quarry", 3)
        p.show("Signing in to Claude", 8)
        p.need("If the page shows a code", 8)
        p.settle(0.3, 3)
        picture(p, "again")
        on, off = p.see("Continue", role="button").rect, p.see("=Cancel", role="button", last=True).rect
        expect(abs(on.y - off.y) < 0.6 or p.now.size[0] < 500 and off.y >= on.bottom - 1, f"Continue is at {on}, Cancel at {off}")
        p.key("esc")
        p.gone("Sign in to Quarry", 3)
        p.see("Change this account: Quarry", 3)
        expect(h.ask("accounts", what="list")["accounts"] == was, "Escape changed the subscriptions")


@check("6-172", own=True, web=True, s=120)
def off_is_grey(p):
    "A disabled subscription's line in the header's list is grey, its chats' rows are grey with zzz, and the chat says it in one line by its box, not in a box over the chat"
    title = p.mine()
    say = p.fresh("a word first")
    p.say(say)
    p.done()
    was = [l.text for l in p.read()]
    row = lambda: next(l for l in p.now.lines if p.side.meets(l.seen) and tidy(l.text) == title)
    awake = row().words[0].ink
    with contextlib.closing(p.rig.host()) as h:
        h.ask("accounts", what="disable", provider="claude", id="", on=True)
    p.until(lambda f: f.has("Subscription CLI default is disabled"), "that it's disabled", 8)
    p.settle(0.3, 3)
    expect(row().words[0].ink != awake, f"its row is as it was: {awake}")
    beside = row().rect
    expect(any(t.icon and abs(t.rect.cy - beside.cy) < 8 and t.rect.x > beside.right for t in p.now.texts), "no zzz in its row")
    said = [l for l in p.now.lines if "is disabled" in l.text]
    expect(len(said) == 1 and 0 < p.box.rect.y - said[0].rect.y < 60, f"it's said {[(l.text, l.rect) for l in said]}")
    expect([t for t in was if t not in [l.text for l in p.read()]] == [], "the chat's own words moved out of sight for it")
    p.press(p.see("Subscription this chat runs on", 10))
    p.see("=Harbour", 3)
    p.rest(1)
    under = [t for t in p.now.texts if t.rect.y > 46 and t.text in ("CLI default", "Harbour")]
    picture(p, "grey")
    ink = {t.text: t.ink for t in under}
    # (Harbour's used up, so it's as grey; what's lit is the header's own word for a model)
    lit = next(t for t in p.now.texts if t.rect.y < 46 and t.text.startswith("Opus")).ink
    expect(ink["CLI default"] != lit, f"its line in the list is drawn as anything else: {ink}")


@check("4-83", "5-15", own=True, ways=(LIGHT, DARK, Way(True, (700, 700))), s=120)
def grouped_by(p):
    "By Provider the headings are the providers and each host is named beside its subscriptions; by Host they're the hosts, this one local and never Here; a press on a host in the filter picks it alone and shuts the list"
    with_folder(p, "Quarry", {"five_hour": (21, 3), "seven_day": (43, 60)}, "attic")
    subscriptions(p)
    p.press("Hosts: local")                 # (the page starts on this one alone)
    box = p.see("Search hosts", 3).rect
    p.press(p.see("=Attic", 15, kind="text", inside=Rect(box.x - 40, box.bottom, 320, 240)), mods="shift")
    p.rest(0.3)
    p.key("esc")
    p.gone("Search hosts", 3)
    p.show("43%", 12)
    p.press(p.see("=Provider", role="button", last=True))
    p.settle(0.3, 4)
    right = lambda f: [l for l in f.lines if l.rect.x > (150 if f.size[0] > 1000 else 20)]
    named = lambda f: [tidy(l.text) for l in right(f)]
    p.until(lambda f: "Claude" in named(f) and any(n == "Attic" or n.startswith("At") and n.endswith("…") for n in named(f)), "the providers as headings", 4)
    picture(p, "by-provider")
    side = card(p, "Quarry")
    expect(p.now.find("Attic", inside=side) or p.now.size[0] < 800 and p.now.find("At…", inside=side), "Quarry's host isn't beside it")
    p.press(p.see("=Host", role="button", last=True))
    p.settle(0.3, 4)
    p.until(lambda f: {"local", "Attic"} <= set(named(f)), "the hosts as headings", 4)
    heads = named(p.now)
    expect(not any(re.search(r"\bHere\b", h) for h in heads), f"something says Here: {heads}")
    picture(p, "by-host")
    p.press("Hosts: ")
    box = p.see("Search hosts", 3).rect
    p.press(p.see("=local", 3, kind="text", inside=Rect(box.x - 40, box.bottom, 320, 240)))
    p.see("Hosts: local", 3)
    p.gone("Search hosts", 2)
    p.until(lambda f: not f.find("Change this account: Quarry"), "only this machine's", 3)


@check("3-117", "4-86", own=True, web=True, s=90)
def not_signed_in(p):
    "Antigravity, not there or not signed in, has no row and no heading in Subscriptions, nor a line in ☰; Add Subscription has it greyed with why"
    subscriptions(p)
    p.show("64%", 12)
    for how in ("Provider", "Host"):
        p.press(p.see("=" + how, role="button", last=True))
        p.settle(0.3, 4)
        rows = [l.text for l in p.now.lines if l.rect.x > 150 and tidy(l.text) == "Antigravity"]
        cards = [c.name for c in p.now.controls if tidy(c.name).startswith("Change this account: ")]
        expect(all("ntigravity" not in c for c in cards), f"it has a subscription: {cards}")
        tops = [l for l in p.now.lines if tidy(l.text) == "Antigravity" and l.rect.x > 150]
        below = [c for t in tops for c in p.now.controls if tidy(c.name).startswith("Change this account") and 0 < c.rect.y - t.rect.y < 50]
        expect(len(rows) <= 1 and not below, f"a heading for it with nothing under it: {rows}")
    p.press("Add Subscription")
    p.see("Add a Subscription", 3)
    p.settle(0.3, 3)
    picture(p, "kinds")
    p.show("Not installed", 3)
    p.press(p.see("Antigravity", last=True, kind="text"))
    p.rest(0.5)
    expect(not p.now.find("Add Antigravity account"), "it opened for a program that isn't there")


@check("6-164", "6-165", own=True, s=150)
def header_picker(p):
    "With two Claude subscriptions the header names the one the chat runs on; another picked is said and the next turn runs on it; a new session under a chat on it shows it, and starts on what's shown; with one there's no picker"
    quarry = with_folder(p, "Quarry", {"five_hour": (21, 3), "seven_day": (43, 60)})
    title = p.mine()
    chat = p.rig.ids[p.key_of_chat]
    head = Rect(p.edge, 0, 2000, 48)
    on = lambda c: ((c or {}).get("account") or {}).get("id") or ((c or {}).get("account") or {}).get("name")
    def runs(id):
        with contextlib.closing(p.rig.host()) as h:
            return on(h.chats().get(id))
    def pick(name):
        p.press(p.see("Subscription this chat runs on", 5, inside=head))
        p.settle(0.3, 3)
        p.press(p.see("=" + name, 3, kind="text", inside=Rect(p.edge - 80, 48, 2000, 500)))
    shown = lambda f, name: f.find("=" + name, kind="text", inside=head) or f.find(name, kind="text", inside=head)
    p.until(lambda f: shown(f, "CLI default"), "the one it runs on", 6)
    w = p.watch()
    pick("Quarry")
    p.until(lambda f: shown(f, "Quarry"), "the other in the header", 5)
    p.rest(1)
    p.show("Subscription → Quarry", 5)
    w.stop()
    p.say(p.fresh("on the other"))
    p.show("The short answer is", 20)
    p.done()
    expect(runs(chat) in (quarry, "Quarry"), f"its turn ran on {runs(chat)!r}")
    picture(p, "header")
    for name, want in ((None, "Quarry"), ("CLI default", "CLI default")):
        if name: p.go_to(title)
        p.press(p.any("=New session", "New session"))
        p.settle(0.4, 4)
        if name: pick(name)
        p.until(lambda f: shown(f, want), f"{want} in a new session's header", 5)
        p.settle(0.5, 4)
        words = p.fresh("a new one")
        p.press(p.box)
        p.type(words)
        p.key("cmd+enter")
        p.show("The short answer is", 25)
        p.done()
        def begun(_):
            """The new chat, as the host lists it: seconds late from a busy one."""
            with contextlib.closing(p.rig.host()) as h: return [c for c in h.chats().values() if words in json.dumps(c, ensure_ascii=False)]
        got = on(p.until(begun, "the new chat in the host's list", 10)[0])
        expect((got or "CLI default") in (want, quarry if want == "Quarry" else ""), f"it was started on {got!r}, the header said {want}")


@check("3-48", "4-88", own=True, ways=(DARK,), s=300)
def off_by_itself(p):
    "Auto Disable on Exhaustion turns a subscription off as its limit's reached and on again as it resets, with no press; what was written meanwhile goes then; one turned off by hand stays off"
    at = p.rig.root / "quarry-claude"
    quarry = with_folder(p, "Quarry", {"five_hour": (91, 3), "seven_day": (43, 60)})
    title = p.mine()
    chat = p.rig.ids[p.key_of_chat]
    with contextlib.closing(p.rig.host()) as h:
        h.ask("accounts", what="use", provider="claude", session=chat, id=quarry)
        h.ask("accounts", what="disable", provider="claude", id="", on=True)
    subscriptions(p)
    p.show("91%", 15)
    p.press("Change this account: Quarry")
    p.press(p.see("Auto Disable on Exhaustion", 3))
    def listed(what):
        with contextlib.closing(p.rig.host()) as h: return h.ask("accounts", what="list")[what]
    p.until(lambda f: any(quarry in x for x in listed("auto_disable")), "it switched on at the host", 5)
    till = time.time() + 90
    says(at, {"five_hour": (100, 90 / 3600), "seven_day": (43, 60)})
    p.key("esc"); p.rest(0.4)
    subscriptions(p)
    p.until(lambda f: f.has("Disabled", inside=card(p, "Quarry", f)), "it turned off by itself", 80)
    picture(p, "off-by-itself")
    for _ in range(2): p.key("esc"); p.rest(0.3)
    p.go_to(title)
    words = p.fresh("when it's back")
    p.press(p.box)
    p.type(words)
    p.key("cmd+enter")
    p.rest(2)
    expect(not p.now.has("The short answer is"), "it was answered on a subscription that's off")
    says(at, {"five_hour": (3, 5), "seven_day": (43, 60)})
    p.show("The short answer is", max(1, till + 90 - time.time()))
    expect(p.host_has(words) == 1, f"the host has it {p.host_has(words)} times")
    off = listed("disabled")
    expect(not any(quarry in x for x in off), f"it's still off: {off}")
    expect(off, "the one turned off by hand was turned on as well")


@check("6-168", own=True, ways=(DARK,), s=90)
def usage_of_this_chat(p):
    "Between two chats on different subscriptions, however quickly, ☰ ends on the open chat's, and what was read before is there as it opens"
    with_folder(p, "Quarry", {"five_hour": (21, 3), "seven_day": (43, 60)})
    two = p.mine()
    one = p.mine()
    head = Rect(p.edge, 0, 2000, 48)
    p.press(p.see("Subscription this chat runs on", 5, inside=head))
    p.settle(0.3, 3)
    p.press(p.see("=Quarry", 3, kind="text", inside=Rect(p.edge, 48, 2000, 500)))
    p.see("Quarry", 5, inside=head, kind="text")
    def menu(share, name):
        p.press("Main menu", kind="control")
        p.until(lambda f: f.has(share) and f.find("=" + name, kind="text", last=True), f"{name}'s {share}", 8)
        p.rest(1.2)
        has = {s for s in ("43%", "64%") if p.now.has(s)}
        expect(has == {share}, f"{name}'s row says {has}")
        p.key("esc")
        p.settle(0.3, 3)
    p.go_to(one); menu("43%", "Quarry")
    p.go_to(two); menu("64%", "CLI default")
    for title, share, name in ((one, "43%", "Quarry"), (two, "64%", "CLI default")):
        other = two if title == one else one
        for t in (other, title, other, title): p.press(p.row(t))
        menu(share, name)
    # (opened again, the last figures are there from its first frame, not a wait)
    w = p.watch()
    p.press("Main menu", kind="control")
    p.show("64%", 4)
    w.stop()
    waits = [f for f in w.frames if f.has("Checking")]
    expect(not waits, "☰ opened again says Checking though it was read a moment ago")
    p.key("esc")


def under_limits(f):
    """The gap between the last limit's bar in ☰ (its percentage stands in it) and the first row under it; its percentages."""
    below = f.find("=Settings", kind="text") or f.find("=Settings…", kind="text")
    if not below:
        return None, []
    bars = [t for t in f.texts if re.fullmatch(r"[\d.]+%", tidy(t.text)) and t.rect.y < below.rect.y and abs(t.rect.x - below.rect.x) < 320]
    return (below.rect.y - max(t.rect.bottom for t in bars) if bars else None), [tidy(t.text) for t in bars]


@check("P501-2", own=True, ways=(DARK,), s=120)
def usage_fits(p):
    "☰'s subscription takes the room of its limits, one, two or three, never more; opened again, and after a restart, it's as tall from its first frame, and no row under it moves"
    import os, signal
    week, hours, opus = ("seven_day", (43, 60)), ("five_hour", (21, 3)), ("seven_day_opus", (12, 60))
    for n, x in (("Single", [week]), ("Double", [week, hours]), ("Triple", [week, hours, opus])):
        with_folder(p, n, dict(x))
    for n in ("Single", "Double", "Triple"):       # (the made-up Claude says a week and five hours of its own: only what's given here)
        (p.rig.root / f"{n.lower()}-claude" / "only_limits").write_text("true")
    chat = p.mine()
    head = Rect(p.edge, 0, 2000, 48)
    gaps, rows = {}, lambda f: [round(f.find(n, kind="text").rect.y) for n in ("Send Feedback", "Mesh") if f.find(n, kind="text")]
    def opened():
        w = p.watch()
        p.press(p.any("open-menu", "=Menu", "Main menu"))
        p.see("Send Feedback", 4)
        return w
    def shut():
        p.key("esc"); p.gone("Send Feedback", 3)
    for name, n in (("Double", 2), ("Single", 1), ("Triple", 3)):
        p.press(p.see("Subscription this chat runs on", 5, inside=head))
        p.settle(0.3, 3)
        p.press(p.see("=" + name, 3, kind="text", inside=Rect(p.edge, 48, 2000, 500)))
        p.see(name, 8, inside=head, kind="text")
        opened()
        p.until(lambda f: len(under_limits(f)[1]) == n and f.find("=" + name, kind="text", last=True), f"{name}'s {n} limits", 10)
        p.settle(0.4, 4)
        p.shot(f"usage-fits-{n}.png")
        gaps[n] = round(under_limits(p.now)[0])
        shut()
    expect(max(gaps.values()) - min(gaps.values()) <= 1, f"the room under the last bar, by how many there are: {gaps}")
    # (its host says nothing for a while: as it was, from the first frame, and it stays there)
    for n in (3, None):
        if n is None:
            p.rest(1); p.again(); p.go_to(chat)
            p.see("Triple", 10, inside=head, kind="text")
        pid = p.rig.d["pids"]["workshop"][0]
        os.kill(pid, signal.SIGSTOP)
        try:
            w = opened()
            p.rest(0.6)
        finally:
            os.kill(pid, signal.SIGCONT)
        p.rest(1.5)
        frames = [f for f in w.stop().frames if len(rows(f)) == 2]
        expect(frames and len(under_limits(frames[0])[1]) == 3, f"its first frame has {under_limits(frames[0])[1] if frames else None}")
        places = {tuple(rows(f)) for f in frames[len(frames) // 4:]}
        expect(len(places) == 1, f"rows moved{' after a restart' if n is None else ''}: {places}")
        shut()


@check("3-111", own=True, ways=(DARK, LIGHT_NARROW), s=120)
def codex_either_way(p):
    "Codex signs in through a page the browser opens, with nothing to paste; or by a device code, large, with Copy, and a link that can be pressed"
    import sys, urllib.request
    from hosts.accounts import CODEX
    at = p.rig.root / "bin/codex"
    was = at.read_text()
    real = p.rig.root / "bin/codex-chats"
    real.write_text(was); real.chmod(0o755)
    (p.rig.root / "how").write_text("ok")
    at.write_text(CODEX.replace("FAKE", str(real))); at.chmod(0o755)
    urls = lambda: re.findall(r"! url (\S+)", (p.rig.root / "apps" / p.name / "wire").read_text(errors="replace"))
    form(p, "Codex")
    p.type("Slate")
    p.press("Sign in")
    page = p.see("open the sign-in page", 15, kind="text")
    p.settle(0.3, 4)
    picture(p, "codex-page")
    back = re.search(r"localhost%3A(\d+)", next(iter(urls()), "")) or None
    if not back:
        p.press(page)
        p.until(lambda f: urls(), "the page opened", 5)
        back = re.search(r"localhost%3A(\d+)", urls()[0])
    expect(back, f"no page of Codex's was opened: {urls()}")
    urllib.request.urlopen(f"http://127.0.0.1:{back[1]}/auth/callback?code=good&state=x", timeout=10).read()
    p.show("Signed in to Codex", 15)
    p.press("Close")
    p.gone("Add Codex account", 5)
    p.show("Slate", 8)
    # by a code, typed anywhere
    p.press("Add Subscription")
    p.press(p.see("Codex", 3, role="button", last=True))
    p.see("Add Codex account", 3)
    p.type("Chalk")
    p.press("Sign in")
    (p.rig.root / "how").write_text("wait")
    p.press(p.see("Use a device code instead", 15))
    code = p.see("AB12-CD34E", 15, kind="text")
    p.settle(0.2, 2)
    picture(p, "codex-code")
    usual = p.see("Chalk", kind="text").rect.h
    expect(code.rect.h > usual * 1.2, f"the code is {code.rect.h} high, other words {usual}")
    n = len(urls())
    p.press(p.see("Copy", role="button", last=True))
    expect(p.copied() == "AB12-CD34E", f"copied {p.copied()!r}")
    p.press(p.any("Open the sign-in page", "open the sign-in page", "sign-in.example/codex/device", kind="text"))
    p.until(lambda f: any("codex/device" in u for u in urls()[n:]), "the link's page opened", 4)


@check("P496-1", "P517-1", own=True, web=True, s=120)
def codex_sign_in(p):
    "Codex is signed in to in a card as Claude's: its page to open, or by a device code, large and copied by a press; let in, the subscription's there"
    # (what a press opens is written down: no real page is asked for)
    if isinstance(p, Web): p.js("(window.pressed = [], window.open = (to) => { window.pressed.push(String(to)); return null }, 1)")
    def opens(what, address):
        wire = p.rig.root / "apps" / p.name / "wire"
        said = lambda: p.js("window.pressed.join(' ')") if isinstance(p, Web) else " ".join(re.findall(r"! url (\S+)", wire.read_text(errors="replace")))
        n = len(said())
        p.press(p.any("open the sign-in page", "Open the sign-in page", kind="text"))
        p.until(lambda f: address in said()[n:], f"{what} opened", 4)
    form(p, "Codex")
    p.type("Lanterns")
    p.press("Sign in")
    p.show("Signing in to Codex", 10)
    p.until(lambda f: f.has("open the sign-in page") or f.has("Open the sign-in page"), "the link to its page", 10)
    opens("its page", "auth.openai.com/oauth/authorize")
    picture(p, "codex-page")
    p.press(p.see("Use a device code instead", 4))
    code = p.until(lambda f: next((l for l in f.lines if tidy(l.text) == "LAMP-0127"), None), "its code", 10)
    p.settle(0.3, 4)
    code = next(l for l in p.now.lines if tidy(l.text) == "LAMP-0127")
    plain = p.see("Lanterns", kind="text").rect.h if p.now.find("Lanterns", kind="text") else 20
    expect(code.rect.h > plain * 1.2, f"the code is {code.rect.h} high, other words {plain}")
    opens("the code's page", "auth.openai.com/codex/device")
    copy = min((c for c in p.now.controls if "Copy" in (c.name or "") or "edit-copy" in str(c.value) + c.name), key=lambda c: abs(c.rect.cy - code.rect.cy))
    p.press(copy)
    p.until(lambda f: p.copied().strip() == "LAMP-0127", "the code copied", 4)
    picture(p, "codex-code")
    (p.rig.root / "bin/let-in").touch()
    p.gone("Signing in to Codex", 12)
    p.show("Lanterns", 6)


@check("10-24", own=True, s=120)
def reset_calendar(p):
    "Subscriptions' Reset Calendar tab has a mark in the block each limit resets in, +n where a block has more than fit, now marked; a pointer on a block lists whose and when, and over a time left it's said in full"
    for n in range(10): with_folder(p, f"Buoy {n}", {"five_hour": (20, 200), "seven_day": (30, 26)})
    subscriptions(p)
    p.show("30%", 20)
    left = p.see("resets in", 5, kind="text")
    p.move((left.rect.right - 20, left.rect.cy))     # (its name and its time are one line to a check)
    p.until(lambda f: re.search(r"day \d+ \w+ 20\d\d, \d", " ".join(l.text for l in f.lines)), "the time in full over the time left", 5)
    picture(p, "reset-hover")
    p.press(p.see("=Reset Calendar", 5, role="button"))
    p.until(lambda f: any(l.text.startswith("Today") for l in f.lines), "today", 5)
    more = p.until(lambda f: next((t for t in f.texts if re.fullmatch(r"\+\d+", t.text) and t.rect.y > 200), None), "+n where ten reset", 20)
    p.settle(0.3, 5)
    picture(p, "calendar")
    p.move(more.rect)
    p.until(lambda f: sum(bool(re.search(r"\d:\d\d.*Buoy \d · ", l.text)) for l in f.lines) >= 10, "all ten, with when", 5)
    picture(p, "calendar-hover")
    p.press(p.need("=Subscriptions", role="button", last=True))
    p.show("Add Subscription", 4)
