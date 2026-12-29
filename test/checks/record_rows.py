"""What each row of the ledger says of Record that record.py's checks don't show: its menus, its questions, its Settings, a page's title."""
import json, re, time
from checks import *
from checks.record import HOME, ask_meta, books, down_to, main_menu, on_disk, page, read_a_chat, reading, side_box, text, until_disk, used_now, word

LEFT = Rect(0, 60, 240, 700)


def front(p):
    """The row of tabs."""
    return Rect(p.edge, 40, p.now.size[0] - p.edge, 36)


def listed(p, at):
    """What a right press there offers, from the top down."""
    before = {(l.text, round(l.rect.y)) for l in p.now.lines}
    new = lambda f: [l for l in f.lines if (l.text, round(l.rect.y)) not in before]
    p.right(at)
    p.until(lambda f: any(l.text in ("New Page…", "Rename") for l in new(f)), "its menu")
    p.settle(0.3, 4)
    x = next(l.rect.x for l in new(p.now) if l.text in ("New Page…", "Rename"))
    return [tidy(l.text) for l in sorted(new(p.now), key=lambda l: l.rect.y) if abs(l.rect.x - x) < 2]


@check("B-46", "B-47", "B-86", "B-87", "B-93", "B-94", record=books, s=90)
def menus_of_the_left(p):
    "A right press on a page offers New Page…, Rename and Delete, on Home a new one alone, on a notebook Rename and Delete; each asks by its name, a page is renamed in its title, and the last notebook deleted there's none"
    row = lambda n: p.see("=" + n, kind="text", inside=LEFT)
    p.show("Lamp room")
    got = listed(p, row("Home"))
    expect(got == ["New Page…"], f"on Home: {got}")
    p.key("esc")
    p.gone("New Page…")
    got = listed(p, row("Work"))
    expect(got == ["New Page…", "Rename", "Delete"], f"on a page: {got}")
    p.press("=New Page…")
    p.show("Under Work")
    p.type("Tides")
    p.key("enter")
    until_disk(p, lambda: page(p, "Work:Tides") is not None, "the page made under Work")
    p.see("Tides", inside=front(p))
    listed(p, row("Boats"))
    p.press("=Rename")
    p.until(lambda f: f.field and f.field.value == "Boats" and f.field.rect.h < 60, "its title with the keys")
    p.type("Ships")                          # (all of it was picked: what's typed takes its place)
    p.key("enter")
    until_disk(p, lambda: page(p, "Ships") == "Two of them." and page(p, "Boats") is None, "its new name")
    listed(p, row("Doors"))
    p.press("=Delete")
    p.show("Delete Doors?")
    expect(not p.now.has("go with it"), "a page's question says more than its name")
    p.press("=Delete", role="button")
    until_disk(p, lambda: page(p, "Work:Plans:Doors") is None, "the page deleted")
    got = listed(p, row("Lighthouse"))
    expect(got == ["Rename", "Delete"], f"on a notebook: {got}")
    n = len(on_disk(p)["records"][0]["pages"])
    p.press("=Delete")
    p.show("Delete Lighthouse?")
    p.show(f"Its notes ({n} pages) go with it.")
    p.press("=Delete", role="button")
    p.show("Beans.", 6)                      # (the first there is opens)
    listed(p, row("Garden"))
    p.press("=Delete")
    p.show("Its notes (1 page) go with it.")
    p.press("=Delete", role="button")
    p.see("Make a Notebook", 6)
    until_disk(p, lambda: on_disk(p)["records"] == [], "none left")


@check("B-85", record=books)
def book_left_blank(p):
    "A new notebook is there before it's named; Cancel leaves it blank under the name it was given, and left so it's gone"
    p.show("Lamp room")
    p.key("ctrl+n")
    p.show("New Notebook")
    p.press("=Cancel")
    p.lack("New Notebook")
    p.see("Untitled", kind="text", inside=LEFT)
    p.press(p.see("=Garden", inside=LEFT))
    p.show("Beans.")
    p.gone("Untitled", 4, inside=LEFT)
    until_disk(p, lambda: sorted(r["name"] for r in on_disk(p)["records"]) == ["Garden", "Lighthouse"], "the two there were")


@check("P93-1", "P94-1", "P247-1", record=books)
def title_and_text(p):
    "Up from a page's first line goes to its title, at the letter straight above, not with Shift nor while a list of names is open; the list and the tab say what's typed there at once, and Escape has the name back"
    p.press(p.see("=Boats", inside=LEFT))
    p.show("Two of them.")
    p.press(text(p))
    p.key("cmd+up")
    on_page = lambda f: f.field and f.field.rect.h > 200
    p.key("shift+up")
    p.settle(0.2, 3)
    expect(on_page(p.now), "Shift and Up left the text")
    p.key("cmd+right")
    p.type(" @")
    p.settle(0.4, 4)
    p.key("up")
    p.settle(0.2, 3)
    expect(on_page(p.now), "Up in the list of names left the text")
    p.key("esc")
    p.key("backspace")
    p.key("backspace")
    until_disk(p, lambda: page(p, "Boats") == "Two of them.", "the page as it was")
    p.key("cmd+up")
    for _ in range(5): p.key("right")
    p.settle(0.2, 3)
    line = p.now.find("Two of them.", kind="text").rect
    x = line.x + line.w * 5 / len("Two of them.")          # (about where the caret is)
    name = p.see("=Boats", kind="text", inside=Rect(p.edge, 78, 700, 60)).rect
    p.key("up")
    p.until(lambda f: f.field and f.field.rect.h < 60, "the title with the keys")
    p.type("x")
    now = p.until(lambda f: re.fullmatch("B?o?a?t?s?xB?o?a?t?s?", f.field.value or "") and f.field.value, "a letter typed in the title")
    at, want = now.index("x"), (x - name.x) / (name.w / 5)
    expect(0 < at < 5 and abs(at - want) < 1.1, f"it went in after {at} letters; straight above is {want:.1f}")
    p.see("=" + now, inside=LEFT)
    p.see("=" + now, inside=front(p))
    p.key("esc")
    p.see("=Boats", inside=LEFT)
    p.see("=Boats", inside=front(p))
    p.see("=Boats", kind="text", inside=Rect(p.edge, 78, 700, 60))
    p.rest(0.6)
    expect(page(p, "Boats") == "Two of them." and page(p, now) is None, "the page was renamed")


@check("P431-1", record=books, s=90)
def title_marked(p):
    "A page's title has the ground its row has for what Meta did to it, green for one added, and none on a page that's as it was; one Meta deleted opens from its row with the title red and struck and no letter out of the red"
    ask_meta(p, 'Tidy\nAPP add_page {"page": "Log", "text": "Day one."}\nAPP delete_page {"page": "Boats"}')
    p.see("Added Log", 20)
    def grounds(name, says):
        p.press(p.see("=" + name, kind="text", inside=LEFT))
        p.show(says, 6)
        p.move((p.now.size[0] / 2, p.now.size[1] - 60))
        p.settle(0.4, 5)
        row = p.see("=" + name, kind="text", inside=LEFT).rect
        t = p.see("=" + name, kind="text", inside=Rect(p.edge, 78, 700, 60)).rect
        get = p.pixels()
        of = lambda c: "green" if c[1] > c[0] + 8 and c[1] > c[2] + 4 else "red" if c[0] > c[1] + 12 and c[0] > c[2] + 8 else "none"
        return of(get(row.right + 6, row.cy)), of(get(t.right + 30, t.cy)), of(get(t.x + 20, p.see(says, kind="text", inside=Rect(p.edge, 90, 700, 400)).rect.bottom + 120))
    got = grounds("Log", "Day one.")
    expect(got == ("green", "green", "none"), f"one added: its row, its title and the page under it are {got}")
    got = grounds("Boats", "Two of them.")
    expect(got[:2] == ("red", "red"), f"one deleted: its row and its title are {got[:2]}")
    got = grounds("Home", "Lamp room")
    expect(got[:2] == ("none", "none"), f"one that's as it was: {got[:2]}")


@check("P827-2", "P791-2", "B-70", record=books, s=60)
def menu_views(p):
    "☰'s view section has Maximise, which puts both columns away and back, and Wrap long lines, ticked as it is and kept; Ongoing Feedback is a tab, the one that's there when it's asked for again"
    p.show("Lamp room")
    main_menu(p, "=Maximise")
    p.gone("=Notebooks", 4)
    p.until(lambda f: not any(c.role == "field" and c.rect.x > f.size[0] - 330 and c.rect.y > f.size[1] - 200 and c.rect.w < 330 for c in f.controls), "the right column away")
    main_menu(p, "=Maximise")
    p.see("=Notebooks", 4)
    side_box(p)
    kept = lambda: json.loads((p.rig.root / "apps" / p.name / "app/settings.json").read_text()).get("code_wrap")
    main_menu(p, "Wrap long lines")
    until_disk(p, lambda: kept() is False, "wrapping switched off from its desktop default")
    main_menu(p, "Wrap long lines")
    until_disk(p, lambda: kept() is True, "wrapping switched back on")
    main_menu(p, "Ongoing Feedback")
    p.see("Nothing ongoing", 6)
    tabs = lambda: sum(c.role == "tab" or "Feedback" in tidy(c.name or "") for c in p.now.controls if front(p).holds(c.rect.cx, c.rect.cy) and "Feedback" in f"{c.name} {c.value}")
    p.settle(0.3, 4)
    n = tabs()
    p.press("=Home", inside=front(p))
    p.show("Lamp room")
    main_menu(p, "Ongoing Feedback")
    p.see("Nothing ongoing", 6)
    p.settle(0.3, 4)
    expect(tabs() == n, f"{tabs()} tabs of Feedback, {n} before")


@check("P506-2", "B-67", "B-53", "P479-2", "P416-2", "P504-2", record=books, own=True, ways=(DARK,), s=150)
def views_over_the_notes(p):
    "☰'s Kubernetes, Docker, Databases, Terminal and Browser are each two: the name opens it over the whole window on this computer's host, the caret has the hosts; Escape has the notes back. Browser is this computer's own"
    names = ("Kubernetes", "Docker", "Databases", "Terminal", "Browser")
    p.show("Lamp room")
    main_menu(p, "Mesh")                     # (till the other host's there each has one alone, its caret dimmed)
    p.see("Attic", 15)
    p.key("esc")
    p.gone("Attic")
    p.press(p.any("=Main menu", "open-menu"))
    p.see("Open a Chat…", 4)
    p.settle(0.3, 4)
    rows = {n: p.see("=" + n, kind="text").rect for n in names}
    expect([*rows] == sorted(rows, key=lambda n: rows[n].y), f"they're at {rows}")
    p.press(max((t for t in p.now.texts if t.icon and abs(t.rect.cy - rows["Docker"].cy) < 6), key=lambda t: t.rect.x))      # (its caret)
    p.see("Search hosts", 3)
    p.settle(0.3, 4)
    for n in ("local", "Attic"): expect(any(n in l.text for l in p.now.lines), f"{n} isn't among the hosts")
    p.key("esc")
    p.key("esc")
    p.gone("Open a Chat…")
    home = p.see("=Home", inside=LEFT).rect
    its = p.now.under(home.cx, home.cy).id
    reach = lambda f: (c := f.under(home.cx, home.cy)) and c.id == its
    for name, says in (("Docker", "Compose Projects"), ("Kubernetes", "Workloads"), ("Databases", "Schema|tables|connection"), ("Terminal", "Move to Its Own Window")):
        was = p.now.all
        main_menu(p, "=" + name)
        p.until(lambda f: re.search(says, f.all) and not (re.search(says, was)), f"{name}", 25)
        p.settle(0.5, 8)
        p.shot(f"record-over-{name.lower()}.png")
        expect(not reach(p.now), f"{name} isn't over the whole window: Home can be pressed")
        for _ in range(4):
            if reach(p.now): break
            p.key("esc")
            p.rest(0.6)
        if not reach(p.now): p.press(p.any("Close (Esc)", "=Close", "window-close"))
        p.until(reach, f"the notes again after {name}", 4)
        p.settle(0.3, 5)
    wire = p.rig.root / "apps" / p.name / "wire"
    main_menu(p, "=Browser")
    until_disk(p, lambda: "! emission" in wire.read_text(errors="replace"), "Emission asked for")


@check("P158-2", "P228-2", "P284-2", "P452-2", record=books, s=120)
def meta_settings_in_record(p):
    "Record's Settings has what Meta thinks with on one line, as over a chat: its model, picked from a list that's searched, and its effort with that model's levels, greyed for one that has none. Notifications are on till turned off; Telemetry is a page of it"
    at = p.rig.root / "apps" / p.name / "app/settings.json"
    kept = lambda k: json.loads(at.read_text()).get(k) if at.exists() else None
    p.key("cmd+,")
    p.press(p.see("=General", 5))
    p.settle(0.3, 5)
    line = lambda f: sorted(meta_line(f), key=lambda c: c.rect.x)
    p.press(p.until(lambda f: line(f) and line(f)[0], "Meta's model", 4))
    p.see("Search models", 4)
    p.type("Opus 5.6")
    p.settle(0.3, 4)
    p.press(max((l for l in p.now.lines if l.text.startswith("Opus 5.6")), key=lambda l: l.rect.y))
    until_disk(p, lambda: "opus" in (kept("meta_model") or ""), "the model")
    p.settle(0.3, 4)
    expect(abs(line(p.now)[0].rect.cy - line(p.now)[-1].rect.cy) < 4, "its model and effort aren't on one line")
    p.press(line(p.now)[-1])
    p.settle(0.3, 4)
    p.shot(f"record-meta-effort-{getattr(p, 'tag', 'app')}.png")
    for n in ("Low", "Medium", "High", "Max"): p.see(f"={n} effort", 2, kind="text")
    p.press(p.see("=High effort", kind="text"))
    until_disk(p, lambda: kept("meta_effort") == "high", "the effort")
    p.settle(0.3, 4)
    expect(not p.now.find("Run commands"), "commands are still a setting")
    p.shot(f"record-meta-settings-{getattr(p, 'tag', 'app')}.png")
    r = p.see("=Meta", kind="text", last=True).rect
    down_to(p, "Notifications", Rect(r.x, r.y, 40, 20))
    expect(kept("notify") is not False, "they're off before anybody turned them off")
    n = p.see("=Notifications", 4, kind="text").rect
    p.press(max((c for c in p.now.controls if abs(c.rect.cy - n.cy) < 20 and c.rect.x > n.right and c.rect.w > 20), key=lambda c: c.rect.x))
    until_disk(p, lambda: kept("notify") is False, "no notifications")
    p.press("=Telemetry")
    p.see("Collect Telemetry", 8)
    p.key("esc")
    p.gone("=Telemetry")
    from checks.settings import another_writes
    another_writes(p, {"meta_model": "ollama/none-such"})
    p.key("cmd+,")
    p.press(p.see("=General", 5))
    p.settle(0.4, 5)
    p.press(line(p.now)[-1])
    p.rest(0.5)
    expect(not p.now.find("=High effort", kind="text"), "a model without levels has some to pick")


def meta_line(f):
    """The buttons of Meta's line in Settings, as `f` has them."""
    under = f.find("Full-width text", kind="text") or f.find("Code Font", kind="text") or f.find("Notifications", kind="text")
    m = [t.rect for t in f.texts if t.text == "Meta" and under and abs(t.rect.x - under.rect.x) < 24]
    m = m[0] if m else None
    return [c for c in f.controls if m and c.role == "button" and 20 < c.rect.cy - m.cy < 75 and c.rect.x > m.x - 12 and c.rect.w < 400]


@check("P393-2", record=books, own=True, ways=(DARK,), s=110)
def restart_from_record(p):
    "☰'s last is Restart Daemon: with a chat at work it says that it waits, Details what for, and once that's done the host starts again"
    import uuid
    used_now(p)
    h = p.rig.host()
    chat = p.rig.ids[p.key_of_chat]
    h.ask("input", session=chat, msg={"type": "user", "uuid": str(uuid.uuid4()), "message": {"role": "user", "content": "STEPS 1 30"}})
    status = lambda: h.ask("restart_status")
    p.until(lambda f: status()["blockers"], "its command at work", 8)
    p.press(p.any("=Main menu", "open-menu"))
    p.see("Open a Chat…", 4)
    p.scroll((p.now.find("Open a Chat…").rect.cx, 300), 3000)
    p.settle(0.3, 4)
    menu = p.now.find("=Restart Daemon", kind="text").rect
    under = [l.text for l in p.now.lines if l.rect.y > menu.bottom and abs(l.rect.x - menu.x) < 4]
    expect(not under and p.now.find("Restart Record").rect.y < menu.y, f"under it: {under}")
    p.press("=Restart Daemon")
    p.until(lambda f: f.find("Force Restart") and f.find("=Restart"), "its question", 5)
    p.press(p.need("=Restart", kind="control"))
    p.until(lambda f: any(l.text.startswith("Restarting the daemon once") for l in f.lines), "that it waits", 3)
    p.settle(0.4, 4)
    p.press(p.need("Details"))
    p.until(lambda f: f.find("Force Restart") and f.find("=Restart"), "what it waits for", 4)
    p.shot("record-restart-waits.png")
    p.key("esc")
    p.until(lambda f: f.find("Daemon restarted"), "that it has restarted", 45)


@check("B-103", record=books, s=90)
def toasts_in_record(p):
    "What Record says at the window's foot is there 4 s; a name nobody has says it wasn't found and where, a chat that isn't here says so"
    def lasts(words, does):
        does()
        at = p.show(words, 4) or time.time()
        first = time.time()
        r = next(l.rect for l in p.now.lines if words.split()[0] in l.text and l.rect.y > p.now.size[1] / 2)
        p.until(lambda f: not f.has(words), f"{words!r} gone", 9)
        return time.time() - first, r
    p.press(p.see("=Boats", inside=LEFT))
    p.show("Two of them.")
    s, r = lasts("Link copied", lambda: p.key("cmd+shift+l"))
    expect(3.2 < s < 5.2, f"it was there {s:.1f} s")
    expect(r.y > p.now.size[1] - 140, f"it's at {r}")
    p.press(text(p))
    p.key("cmd+a")
    p.type("Ask @Nobody-there about it\n\n[a chat](baude-chat:00000000-0000-4000-8000-000000000000)\n\nand a line more")
    p.key("esc")
    until_disk(p, lambda: page(p, "Boats").endswith("line more"), "what's typed")
    p.settle(0.3, 4)
    p.press(word(p, "Nobody"))
    p.show("@Nobody-there: not found in", 4)
    p.press(word(p, "a chat"))
    p.show("isn't on this computer", 4)


@check("B-82", record=books)
def export_that_fails(p):
    "An export that can't be written says why, and leaves nothing half there"
    out = p.notes.parent / f"{p.name}-shut"
    out.mkdir(exist_ok=True)
    p.quit()
    p.more["BAUDE_SAVE"] = str(out)
    p.start()
    p.show("Lamp room", 10)
    out.chmod(0o500)
    try:
        main_menu(p, "Export Notebook…")
        p.show("Export Lighthouse")
        p.press("=Export…")
        p.show("Couldn't export: ", 6)
        expect(list(out.iterdir()) == [], f"left there: {list(out.iterdir())}")
    finally:
        out.chmod(0o700)


@check("B-89", "B-98", record=books, s=90)
def chat_renamed_in_record(p):
    "Open a Chat finds by a chat's folder as by its title; one renamed there has that name in its transcript, as Claude Code's own rename writes it, in the list and on its tab after a restart"
    title = used_now(p)
    chat, h = p.rig.ids[p.key_of_chat], p.rig.host()
    folder = h.chats()[chat]["cwd"].rstrip("/").split("/")[-1]
    main_menu(p, "Open a Chat…")
    p.until(lambda f: f.has("Search chats") and f.has("~/projects/"), "the chats", 8)
    p.type(f"projects/{folder}")
    p.settle(0.4, 5)
    under = p.now.find("Open a chat", kind="text").rect.y + 60
    where = [l.text for l in p.now.lines if "~/projects/" in l.text and l.rect.y > under]
    expect(where and all(f"projects/{folder}" in w for w in where), f"found by the folder {folder}: {where}")
    p.key("cmd+a")
    p.type("no such chat at all")
    p.until(lambda f: not any("~/projects/" in l.text and l.rect.y > under for l in f.lines), "none")
    p.key("esc")
    read_a_chat(p, title)
    p.settle(0.3, 5)
    p.right(p.see(title[:6], kind="text", inside=front(p)))
    p.press("=Rename")
    p.show("Rename chat")
    p.key("cmd+a")
    p.type("Clock mended")
    p.key("enter")
    path = h.chats()[chat].get("transcript") or next(iter(p.rig.root.rglob(f"{chat}.jsonl")))
    named = lambda: [json.loads(l).get("customTitle") for l in open(path) if '"custom-title"' in l]
    until_disk(p, lambda: named()[-1] == "Clock mended", "its name in its transcript")
    p.see("Clock", 6, inside=front(p))
    until_disk(p, lambda: "Clock mended" in json.dumps(on_disk(p)), "the open chat's name")
    p.again()
    p.see("Clock", 10, inside=front(p))
    main_menu(p, "Open a Chat…")
    p.type("Clock mended")
    p.until(lambda f: any(l.text == "Clock mended" and l.rect.y > under for l in f.lines), "it in the list by its new name", 8)


@check("P138-1", "P156-1", "P139-1", record=books, s=120)
def edits_answered(p):
    "Meta lists the changes that wait and takes one back; the others are taken and refused by their own tick and cross, and the app goes on"
    one = lambda old, new: "APP propose_edit " + json.dumps({"page": "Home", "old_text": old, "new_text": new})
    ask_meta(p, "Tidy\n" + "\n".join([one("once a minute", "twice a minute"), one("not steel", "never steel"), one("on Mondays", "on Fridays")]))
    p.see("3 edits pending", 20)
    waits = lambda: on_disk(p).get("waiting_edits", [])
    until_disk(p, lambda: len(waits()) == 3, "the three of them")
    gone = next(e["id"] for e in waits() if "Fridays" in e["new"])
    ask_meta(p, "What waits?\nAPP list_edits {}\nAPP withdraw_edit " + json.dumps({"id": gone}))
    p.see("2 edits pending", 20)
    until_disk(p, lambda: [e["id"] for e in waits()].count(gone) == 0, "it's withdrawn")
    from checks.record import ticks
    p.settle(0.4, 5)
    shown = ticks(p)
    expect(len(shown) == 4, f"on the page: {shown}")
    p.press(next(t[0] for t in shown if "Accept" in t[1]))
    p.see("1 edit pending", 5)
    p.settle(0.4, 5)
    p.press(next(t[0] for t in ticks(p) if "Reject" in t[1]))
    p.gone("1 edit pending", 5)
    until_disk(p, lambda: "twice a minute" in page(p, "Home") and "not steel" in page(p, "Home") and "Mondays" in page(p, "Home") and not waits(), "one taken, one refused, one withdrawn")
    p.press(p.see("=Garden", inside=LEFT))
    p.show("Beans.", 5)


@check("P146-3", "P179-1", record=books, s=90)
def meta_first_and_told(p):
    "Meta is the first of the right column's pages; its talk stays as another notebook's opened, and it's told which is open"
    side = p.now.size[0] - 330
    row = lambda: [n for n in sorted((c for c in p.now.controls if c.rect.x > side and c.rect.y < 90 and tidy(c.name or c.value or "") in ("Meta", "Files", "Git")), key=lambda c: c.rect.x)]
    p.until(lambda f: len(row()) >= 3, "the right column's pages")
    expect([tidy(c.name or c.value) for c in row()][:3] == ["Meta", "Files", "Git"], f"they're {[c.name for c in row()]}")
    ask_meta(p, "Which is open")
    p.see("The short answer is", 20)
    p.press(p.see("=Garden", inside=LEFT))
    p.show("Beans.", 5)
    p.see("Which is open", kind="text")
    ask_meta(p, "And now")
    said = lambda: "\n".join(f.read_text(errors="replace") for f in (p.rig.root / "apps" / p.name).rglob("wire"))
    p.until(lambda f: re.search(r"And now", said()), "it's sent", 10)
    sent = [l for l in said().splitlines() if "And now" in l or "Which is open" in l]
    expect(any("Lighthouse" in l for l in sent) and any("Garden" in l and "And now" in l for l in sent), f"it was told {[l[:600] for l in sent]}")


def marked_up():
    d = books()
    d["records"][0]["pages"]["Home"] = "Before\n\n> a lamp that is turned by hand\n\n| Part | Kept |\n|---|--:|\n| Lens | here |\n| Wick | in the drawer |\n\nlast line\n"
    return d


@check("P821-1", "P829-1", record=marked_up, s=90)
def quote_and_table(p):
    "A quote in the notes and in Meta's answer is beside one bar of the same colour, its sign unseen; a table in the notes is drawn as one: no pipes, its columns lined up, a line between its rows"
    p.show("a lamp that is turned by hand")
    ask_meta(p, "SAY > a lamp that is turned by hand")
    p.rest(1)
    edge = side_box(p).rect.x - 20
    there = p.see("a lamp that is", 20, kind="text", inside=Rect(edge, 140, 400, 700))
    p.press(word(p, "Before"))
    p.settle(0.5, 6)
    p.shot(f"record-quote-{getattr(p, 'tag', 'app')}.png")
    mine = p.see("a lamp that is", kind="text", inside=Rect(p.edge, 90, edge - p.edge, 700))
    expect(not any(l.text.lstrip().startswith(">") for l in p.now.lines), "its sign is shown")
    get = p.pixels()
    def bar(r):
        """How far left of the words the bar is, and its colour."""
        ground = get(r.x - 4, r.cy)
        far = lambda d: sum(abs(a - b) for a, b in zip(get(r.x - d / 2, r.cy), ground))
        d = max(range(8, 32), key=far)
        expect(far(d) > 20, f"no bar beside {r}")
        return d / 2, get(r.x - d / 2, r.cy)
    (a, one), (b, two) = bar(mine.rect), bar(there.rect)
    expect(sum(abs(m - n) for m, n in zip(one, two)) < 40, f"the bars are {one} and {two}, {a} and {b} from the words")
    cells = {n: p.see("=" + n, kind="text", inside=Rect(p.edge, 90, edge - p.edge, 700)).rect for n in ("Part", "Kept", "Lens", "here", "Wick", "in the drawer")}
    expect(not any("|" in l.text for l in p.now.lines if p.edge < l.rect.x < edge), "its pipes are shown")
    expect(abs(cells["Part"].x - cells["Lens"].x) < 1 and abs(cells["Lens"].x - cells["Wick"].x) < 1, f"its first column is at {cells}")
    expect(abs(cells["Kept"].right - cells["here"].right) < 1.5 and abs(cells["here"].right - cells["in the drawer"].right) < 1.5, f"its second, set right, is at {cells}")
    between = (cells["Lens"].bottom + cells["Wick"].y) / 2
    ground = get(cells["Lens"].right + 6, cells["Lens"].cy)
    expect(any(sum(abs(m - n) for m, n in zip(get(cells["Lens"].x + 4, between + e / 2), ground)) > 12 for e in range(-12, 13)), "no line between its rows")
