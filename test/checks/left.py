"""The left bar, as a person uses it all day: rows, menus, search, filters, groups, picking, dragging, hosts."""
import base64, json, os, pathlib, re, time
from checks import *

HERE = pathlib.Path(__file__).resolve().parent
PLAIN = ("Why does the lamp go out", "Rewrite the timetable", "Tide tables for March", "The gate squeaks", "Move the post earlier", "Read the old log", "What the keeper said", "Spare wicks", "Paint", "A map of the wall", "Rota", "Glass for the south lamp")


def head(p):
    """Over the list."""
    return Rect(0, 40, p.side.w, p.side.y - 40)


def goes_by(p, name, frames):
    """From the first frame the header has a new chat's name in, as much of it as there's room for, it never goes back to New session."""
    def top(f): return [tidy(l.text) for l in f.lines if l.rect.bottom <= 48 and l.rect.x > 60]
    named = lambda f: any(len(x) > 3 and (x == name or x.endswith("…") and name.startswith(x[:-1].rstrip())) for x in top(f))
    first = next((i for i, f in enumerate(frames) if named(f)), None)
    if first is None: return
    lost = [f for f in frames[first:] if any(x == "New session" or x.startswith("New ses") for x in top(f))]
    expect(not lost, f"the header went back to New session in {len(lost)} of {len(frames) - first} frames after it had the chat's name")


def pressed_on(p, x, y, at, names):
    """What lay at a point in each frame round a press made `at` (seconds): when the frame was handed over, against the press, and the row."""
    out = []
    for f in list(p.frames):
        row = next((tidy(t.text) for t in sorted(f.lines, key=lambda t: abs(t.rect.cy - y)) if p.side.holds(t.seen.x + 1, t.seen.cy) and abs(t.rect.cy - y) < 24 and tidy(t.text) in names), "nothing")
        if f.ms > at * 1000 - 3000 and (not out or out[-1][1] != row):
            out.append((round(f.ms - at * 1000), row))
    return "; ".join(f"{ms:+d} ms {row!r}" for ms, row in out[-6:])


def in_list(p, name, f=None):
    return (f or p.now).find("=" + name, kind="text", inside=p.side)


def in_menu(p, name):
    """A group in the open list of groups, turned to: a low window shows two or three at a time."""
    box = p.see("Search groups", 1.5)
    for _ in range(12):
        end = p.see("=Group by", 1.5, kind="text").rect.y
        at = p.now.find("=" + name, kind="text", inside=Rect(box.rect.x - 40, box.rect.bottom, 300, end - box.rect.bottom), last=True)
        if at and at.seen.h >= at.rect.h - 1:
            return at
        p.scroll((box.rect.x + 40, (box.rect.bottom + end) / 2), 30)
        p.rest(0.1)
    raise Wrong(f"no {name!r} among the groups")


def scan(p, name, kind="text", s=6):
    """A thing in the list, scrolled to from the top."""
    end = time.time() + s * rigs.longer()
    while time.time() < end:
        while p._turned(p.side, -20000):
            pass
        for _ in range(40):
            c = p.now.find(name, kind=kind, inside=p.side)
            if c and c.seen.h >= c.rect.h - 1:
                return c
            if not p._turned(p.side, p.side.h * 0.6):
                break
    raise Wrong(f"no {name!r} in the list")


def menu(p, title):
    p.right(p.row(title))
    return p.see("Archive", 1.5, kind="text")


def named(c):
    return tidy(c.name or c.value)


def item(p, name, **how):
    p.press(p.see("=" + name, 2, kind="text", **how))


def listed(p, h="workshop"):
    return p.rig.host(h).chats()


@check("1-23", "D-16", "6-146", web=True)
def pressed_opens(p):
    "A chat pressed in the list is in front in the next frames, and the list stays as it is"
    for a, b in (("Willow", "Sorrel"), ("Sorrel", "Willow")):
        p.go(a)
        p.settle(0.2)
        r = p.row(b)
        w = p.watch()
        p.press(r)
        p.until(lambda f: f.find(b, kind="text", inside=Rect(p.side.w, 0, 800, 48)), f"{b} at the top of the page", 1)
        p.rest(0.2)
        w.stop().still(b, kind="text", inside=p.side)
    p.press(p.see("=Inbox", inside=head(p)))
    p.rest(0.2)
    p.press(p.row("Sorrel"))
    p.until(lambda f: f.find("Sorrel", kind="text", inside=Rect(p.side.w, 0, 800, 48)), "Sorrel over the Inbox", 1)


@check("3-1", "3-2", "6-150", "4-35", "4-38", "D-26", "D-53", web=True, s=100)
def row_menu(p):
    "A row's menu opens as the button goes down, stays, and closes by Escape, a press elsewhere and a pick"
    title = p.spare()
    r = p.row(title)
    for i in range(8):
        p.grab(p.row(title)) if i == 9 else p.right(p.row(title))
        p.see("=Archive", 1, kind="text")
        p.rest(0.12)
        expect(p.now.find("=Archive", kind="text"), "it closed by itself")
        if i % 2:
            p.key("esc")
        else:
            p.press((p.edge + 420, 300))
        p.gone("=Archive", 1, kind="text")
    for words in ("New session", "Rename", "Move to Group", "Promote", "Move to Trash"):
        p.right(p.row(title))
        p.see(words, 1, kind="text")
        p.key("esc")
        p.gone("=Archive", 1, kind="text")
    # the list changing under it
    p.go("Repaint the hands")
    p.press(p.box)
    p.type("WORK 3")
    p.key("cmd+enter")
    p.right(p.row(title))
    p.see("=Archive", 1, kind="text")
    w = p.watch()
    p.rest(1.5)
    expect(all(any(t.text == "Archive" for t in f.texts) for f in w.stop().frames), "the menu went as the list changed")
    p.key("esc")


@check("4-39", "6-147", "D-47", web=True)
def searched(p):
    "The search takes every letter, narrows as it's typed, shades the match, and is gone through by keys"
    # (what's in sight of the list: in a low window the first Bot's own chats are nearly all of it)
    names = lambda f: {tidy(t.text) for t in f.texts if p.side.holds(t.rect.cx, t.rect.cy) and len(tidy(t.text)) > 3}
    before = names(p.now)
    p.press(p.see("Search sessions", inside=head(p)))
    for c in "bulb":
        p.type(c)
        p.rest(0.08)
    p.until(lambda f: f.field and f.field.value == "bulb", "bulb in the box", 1)
    p.until(lambda f: in_list(p, "Order bulbs for spring", f) and not in_list(p, "Willow", f), "only what has it", 1)
    p.key("enter")
    p.chat_shown("Order bulbs for spring", 1.5, "the first match")
    p.press(p.see("Clear", kind="control", inside=head(p)))
    p.until(lambda f: before <= names(f), "all of them back", 1)
    p.type("lamp oil")
    p.until(lambda f: not in_list(p, "Water the seedlings", f), "only what has it", 1)
    p.key("down")
    p.key("down")
    p.key("esc")
    p.until(lambda f: before <= names(f), "all of them back", 1)


@check("5-20", "2-15", "3-6", "6-149", "4-28", "6-159", "6-157", web=True)
def list_filters(p):
    "All hosts and All groups list what's picked alone, with ⌘ beside others, and are as they were after a restart"
    a, b = p.see("=All hosts", inside=head(p)), p.see("=All groups", inside=head(p))
    middle = (a.rect.x + b.rect.right) / 2
    expect(abs(middle - p.side.w / 2) < 20, f"they're {middle - p.side.w / 2:+.0f} pt off the middle")
    p.press(a)
    p.see("Attic", 1, kind="text")
    p.type("att")
    p.rest(0.1)
    p.key("enter")
    p.until(lambda f: not in_list(p, "Juniper", f), "Workshop's Bots gone", 1.5)
    p.see("All hosts (1)", inside=head(p))
    p.again()
    p.see("All hosts (1)", 8, inside=head(p))
    p.press("All hosts (1)", inside=head(p))
    p.press("=Attic", kind="text", last=True)
    # (just started again, the other host may still be on its way)
    p.until(lambda f: in_list(p, "Juniper", f), "all of them back", 8)
    p.press("All groups", inside=head(p))
    # (the groups themselves, not the folders the list is grouped by)
    p.press(in_menu(p, "Night shift"))
    p.see("Groups (1)", 1, inside=head(p))
    p.until(lambda f: not in_list(p, "Willow", f), "only that group's", 1.5)
    p.press("Groups (1)", inside=head(p))
    p.press(in_menu(p, "Release 2.4"), mods="cmd")
    p.see("Groups (2)", 1, inside=head(p))
    p.press(in_menu(p, "Release 2.4"), mods="cmd")
    p.press(in_menu(p, "Night shift"))
    p.see("All groups", 1, inside=head(p))


@check("2-14", "6-148", "1-22", web=True)
def grouped(p):
    "Group by is at the end of the groups' list: Folder, Created, Updated, and it's kept"
    p.press("All groups", inside=head(p))
    for x in ("Group by", "Folder", "Created", "Updated"):
        p.see("=" + x, 1, kind="text")
    p.press("=Updated", kind="text")
    p.until(lambda f: any(f.find(d, kind="text", inside=p.side) for d in ("=Today", "=Yesterday", "=This week", "=Older")), "days for headings", 1.5)
    p.again()
    p.until(lambda f: any(f.find(d, kind="text", inside=p.side) for d in ("=Today", "=Yesterday", "=This week", "=Older")), "days for headings after a restart", 8)
    p.press("All groups", inside=head(p))
    p.press("=Folder", kind="text")


@check("6-151", "6-160", web=True)
def renamed(p):
    "Rename opens with the name selected, and Enter renames"
    title = p.spare()
    menu(p, title)
    p.press("Rename", kind="text")
    p.until(lambda f: f.field and f.field.value == title, "its name in a box with the keys", 1.5)
    new = p.fresh("Named by hand")
    p.type(new)
    p.key("enter")
    p.until(lambda f: in_list(p, new, f), "its new name", 2)
    expect(not in_list(p, title), "the old name's still there")


@check("6-154", web=True)
def trashed(p):
    "Move to Trash asks first, Enter is Cancel, and then the row goes and the list doesn't"
    title = p.spare()
    menu(p, title)
    item(p, "Move to Trash")
    p.see("=Cancel", 1.5)
    p.key("enter")
    p.gone("=Cancel", 1.5)
    expect(in_list(p, title), "Enter threw it away")
    menu(p, title)
    item(p, "Move to Trash")
    p.see("=Cancel", 1.5)
    w = p.watch()
    p.press("=Move to Trash", role="button")
    p.until(lambda f: not in_list(p, title, f), "its row gone", 3)
    p.rest(0.3)
    w.stop().never_blank(inside=p.side, least=5)


@check("B-116", web=True)
def trashed_words(p):
    "Moved to the trash while it's open, a chat leaves a new session on its host in its folder, with the words from its box"
    foot = lambda: p.now.words(Rect(p.edge, p.now.size[1] - 36, 400, 30))
    title = p.spare()
    p.go_to(title)
    p.rest(0.5)
    where = foot()
    words = p.fresh("carry these on")
    p.press(p.box)
    p.type(words)
    p.rest(0.6)
    menu(p, title)
    item(p, "Move to Trash")
    p.see("=Cancel", 1.5)
    p.press("=Move to Trash", role="button")
    p.until(lambda f: not in_list(p, title, f), "its row gone", 3)
    p.until(lambda f: p.box.value.strip() == words, "its words in the new session's box", 2)
    p.rest(0.5)
    expect(foot().split()[:2] == where.split()[:2], f"the chat was in {where!r}, the new session is in {foot()!r}")
    p.press(p.box)
    p.key("cmd+a")
    p.key("backspace")


@check("B-116", own=True, s=170)
def trashed_copies(p):
    "A conversation Claude's own app copied as it went on goes to the trash with its earlier copies: none of them is left to be listed as a chat"
    env = p.rig.env("workshop")
    home = pathlib.Path(env["HOME"])
    folder = pathlib.Path(env["CLAUDE_CONFIG_DIR"]) / "projects" / re.sub(r"[^A-Za-z0-9]", "-", os.path.realpath(home))
    folder.mkdir(parents=True, exist_ok=True)
    old, now = "33333333-2222-4333-8444-000000000001", "33333333-2222-4333-8444-000000000002"
    asked = p.fresh("asked in the app")
    for id in (old, now):
        lines = [{"type": "user", "uuid": id[:-1] + "8", "message": {"role": "user", "content": asked}, "timestamp": "2026-12-01T10:00:00.000Z", "cwd": str(home), "entrypoint": "claude-desktop", "sessionId": id},
                 {"type": "assistant", "uuid": id[:-1] + "9", "message": {"id": "msg_" + id[-1], "role": "assistant", "content": [{"type": "text", "text": "It is."}]}, "timestamp": "2026-12-01T10:00:02.000Z", "cwd": str(home), "sessionId": id}]
        (folder / f"{id}.jsonl").write_text("".join(json.dumps(l) + "\n" for l in lines))
        os.utime(folder / f"{id}.jsonl", (time.time() - 3600,) * 2)     # (one written to this minute is still the app's own)
    base = pathlib.Path(env["XDG_CONFIG_HOME"]) / "Claude" if env.get("XDG_CONFIG_HOME") else home / "Library/Application Support/Claude"
    own = base / "claude-code-sessions/a/b"
    own.mkdir(parents=True)
    (own / "local_1.json").write_text(json.dumps({"sessionId": "local_1", "cliSessionId": now, "priorCliSessionIds": [old], "cwd": str(home), "title": asked}))
    host = p.rig.host("workshop")
    here = lambda: [c for c in host.chats().values() if c["id"].startswith("33333333-")]
    p.until(lambda f: [(c["id"], c.get("copies")) for c in here()] == [(now, 1)], "the one conversation, with one earlier copy", 90)
    top = head(p)
    p.press("All groups", inside=top)
    first = p.see("Search groups", 1.5).rect
    p.press(p.see("=Desktop", 2, kind="text", inside=Rect(first.x - 40, first.bottom, 300, 60), last=True))
    p.key("esc")
    p.press(p.until(lambda f: in_list(p, asked, f), "it under Desktop", 6))
    p.show("It is.", 6)
    p.type("hi")
    p.key("cmd+enter")
    p.show("The short answer is", 12)
    p.done()
    title = next(c["title"] for c in here())
    p.press(p.any("Groups (1)", "Desktop", inside=top))
    p.press(p.see("=Desktop", 2, kind="text", inside=Rect(first.x - 40, first.bottom, 300, 60), last=True))
    p.key("esc")
    menu(p, title)
    item(p, "Move to Trash")
    p.see("=Cancel", 1.5)
    p.press("=Move to Trash", role="button")
    p.until(lambda f: not list(folder.glob("33333333-*")), "both transcripts gone from Claude's folder", 6)
    p.rest(3)
    expect(not here(), f"still listed: {[c['id'] for c in here()]}")


@check("6-153", web=True)
def own_groups(p):
    "A group's made with a chat in it, renamed, deleted and brought back"
    title, a, b = p.spare(), p.fresh("shelf"), p.fresh("rack")
    menu(p, title)
    p.move(p.see("Move to Group", kind="text"))
    p.press(p.see("New Group", 2, kind="text"))
    p.until(lambda f: f.field and f.field.role == "field", "a box for its name", 1.5)
    # Create with nothing typed does nothing, and the box still has the keys; pressed right after the last letter, it's heard.
    create = p.see("Create", kind="control")
    expect(create.off, "Create doesn't say it's off with no name")
    p.press(create)
    p.rest(0.3)
    p.until(lambda f: f.field and f.field.role == "field" and f.find("Create", kind="control"), "the box with the keys still", 1.5)
    p.move(create)
    p.type(a, 0)
    p._button(True, 0, 1)
    p._button(False, 0, 1)
    p.gone("=Create", 2)
    p.rest(0.2)
    p.press("All groups", inside=head(p))
    p.type(a)
    p.until(lambda f: sum(l.text.strip() == a for l in f.lines) == 2, "the list with only it", 2)
    p.right(p.see("=" + a, kind="text", last=True))
    p.press(p.see("Rename", 1.5, kind="text"))
    p.until(lambda f: f.field and f.field.value == a, "its name in a box", 1.5)
    p.need("=Rename group", 1)
    p.type(b)
    p.key("enter")
    p.rest(0.2)
    p.press("All groups", inside=head(p))
    p.type(b)
    p.until(lambda f: sum(l.text.strip() == b for l in f.lines) == 2, "the list with only it", 2)
    p.right(p.see("=" + b, kind="text", last=True))
    p.press(p.see("Delete", 1.5, kind="text"))
    p.press(p.see("=Undo", 2))
    p.rest(0.2)
    p.press("All groups", inside=head(p))
    p.type(b)
    p.until(lambda f: sum(l.text.strip() == b for l in f.lines) == 2, "the list with only it", 2)
    p.press(p.see("=" + b, 2, kind="text", last=True))
    p.until(lambda f: in_list(p, title, f), "its chat, back in it", 2)


@check("5-19", "6-152", web=True, own=True)
def several(p):
    "Several are picked with ⌘, and archived together"
    # (three in sight: looked for one by one down the whole list, they took longer than all the rest)
    p.go_to("Repaint the hands")
    a, b, c = "Tide tables for March", "Spare wicks, part 2", "Spare wicks, part 3"
    p.press(p.row(a), mods="cmd")
    p.press(p.row(b), mods="cmd")
    p.press(p.row(c), mods="cmd")
    p.press(p.row(c), mods="cmd")
    p.right(p.row(b))
    p.press(p.see("Archive 2 Chats", 1.5, kind="text"))
    p.until(lambda f: not in_list(p, a, f) and not in_list(p, b, f), "both gone", 3)
    p.row(c)


@check("4-29", "6-142", "4-30", "7-53", "D-32", "2-9", web=True)
def under_another(p):
    "New session under a chat is there at once, grey under it, and nothing else moves till it's sent"
    title = p.spare()
    p.right(p.row(title))
    p.press(p.see("New session", 1.5, kind="text", last=True))
    p.until(lambda f: (lambda a, b: a and b and 0 < b.rect.y - a.rect.y < 45 and b.rect.x > a.rect.x + 6)(in_list(p, title, f), in_list(p, "New session", f)), "it under its parent", 1.5)
    a = in_list(p, title).rect
    w = p.watch()
    words = p.fresh("under it")
    p.type(words)
    p.until(lambda f: in_list(p, words, f), "its first line for its name", 2)
    p.rest(0.4)
    w.stop().still(title, kind="text", inside=p.side)
    w = p.watch()
    p.key("cmd+enter")
    p.show("The short answer is", 12)
    p.rest(1.5)
    w.stop()
    lost = [f for f in w.frames if not in_list(p, words, f)]
    expect(not lost, f"{len(lost)} of {len(w.frames)} frames after it was sent don't have its name in the list")
    for said in (words, "The short answer is"):
        twice = [f for f in w.frames if sum(said in l.text and l.seen.meets(p.pane) and l.rect.y > 60 and l.rect.y < p.box.rect.y for l in f.lines) > 1]
        expect(not twice, f"{said!r} is there twice in {len(twice)} of {len(w.frames)} frames")
    goes_by(p, words, w.frames)
    x, y = in_list(p, title), in_list(p, words)
    expect(x and y and 0 < y.rect.y - x.rect.y < 45, "it left its place as it was sent")


@check("P578-1", own=True, s=60, web=True)
def bots_other_host(p):
    "A new session begun under a Bot goes to another host as that's picked beside New session, with what was written in it, and is the Bot's there"
    bot = next(c for c in p.rig.host("workshop").chats().values() if (c.get("bot") or {}).get("name") == "Juniper")
    p.right(p.row("Juniper"))
    p.press(p.see("New session", 1.5, kind="text", last=True))
    p.until(lambda f: in_list(p, "New session", f), "it under the Bot", 3)
    words = p.fresh("over there")
    p.type(words)
    p.rest(0.5)
    p.press(next(c for c in p.now.controls if c.rect.x > 120 and 48 < c.rect.y < 90 and c.rect.right < p.edge))
    p.press(p.see("=Attic", 3, kind="text", last=True))
    p.until(lambda f: p.now.find("=Attic", kind="text", inside=Rect(p.edge, f.size[1] - 40, 400, 40)), "the chat's host, at its foot", 5)
    expect(words in p.box.value, f"its box has {p.box.value!r}")
    p.press(p.box)
    p.key("cmd+enter")
    there = lambda: [c for c in p.rig.host("attic").chats().values() if words in (c.get("title") or "") and not c.get("draft")]
    c = p.until(lambda f: there(), "it there", 12)[0]
    expect((c.get("bot_of") or {}).get("id") == bot["id"], f"it's of {c.get('bot_of')}")
    p.show("The short answer is", 12)
    row, j, w = p.until(lambda f: in_list(p, c["title"], f), "it in the list", 8).rect, in_list(p, "Juniper").rect, in_list(p, "Willow")
    expect(c.get("spawned_by") == bot["id"] and row.y > j.y and (not w or row.y < w.rect.y), f"it isn't under its Bot: at {row}, Juniper at {j}, Willow at {w and w.rect}")


@check("2-8", "7-56", "D-44", web=True)
def new_blank(p):
    "New session opens a blank chat at once, however often it's pressed, and what's written is listed when it's sent"
    for i in range(6):
        p.press(p.see("=New session", inside=head(p)))
        p.until(lambda f: f.field and f.field.rect.x > p.side.w, "the box has the keys", 1)
    words = p.fresh("a new one")
    p.type(words)
    w = p.watch()
    p.key("cmd+enter")
    p.show("The short answer is", 12)
    p.row(words)
    p.rest(1.5)
    w.stop()
    goes_by(p, words, w.frames)


@check("4-30", ways=(DARK,))
def first_letter(p):
    "A new session's folder leads the list from when it's opened: its first letter puts its row there and moves nothing else"
    p.go("Oil and it turns log")                # (in a folder that isn't the last used)
    p.resize(1100, 2000)
    p.press(p.see("=New session", inside=head(p)))
    p.until(lambda f: f.field and f.field.rect.x > p.side.w, "the box has the keys", 2)
    p.settle(0.4, 5)
    p.scroll((p.side.w / 2, 900), -20000)       # (what was in sight stayed there as the folder went first)
    p.settle(0.4, 5)
    p.move(p.box)
    p.settle(0.8, 6)
    lead = lambda f: [t.text for t in sorted(f.texts, key=lambda t: t.rect.y) if 10 < t.rect.x < 25 and t.rect.y > 250][:20]
    was = lead(p.now)
    p.type("c")
    p.until(lambda f: "New session" in lead(f), "its row", 4)
    p.settle(0.4, 5)
    now = [t for t in lead(p.now) if t != "New session"]
    n = min(len(was), len(now))
    expect(n > 8 and was[:n] == now[:n], f"the list began {was[:9]}, and with a letter written {now[:9]}")
    p.key("backspace")


@check("B-136", "P320-1", web=True)
def new_listed(p):
    "A new chat is in its folder as New session once it's typed in or a file is put in it, and out of the list again when it's empty or another's open"
    p.press(p.see("=New session", inside=head(p)))
    p.until(lambda f: f.field and f.field.rect.x > p.side.w, "the box has the keys", 2)
    p.press("Search sessions", role="field")
    p.type("new session")
    p.rest(0.6)
    p.lack("=New session", 1, inside=p.side)
    p.press(p.box)
    p.type("half a thought")
    p.see("=New session", 3, inside=p.side)
    p.key("cmd+a")
    p.key("backspace")
    p.until(lambda f: not f.find("=New session", inside=p.side), "it's gone from the list", 3)
    if not isinstance(p, Web):           # (a page can't be given a file by its path)
        note = p.rig.root / "a file alone.pdf"
        note.write_bytes(b"%PDF-1.4\n%made up\n")
        p.verb(f"dropfiles Message <- {note}")
        p.see("=New session", 4, inside=p.side)
        p.press(p.need("Remove a file alone.pdf"))
        p.until(lambda f: not f.find("=New session", inside=p.side), "it's gone again", 3)


@check("6-143", "6-144", "D-5", web=True)
def dots(p):
    "Working is grey, waiting amber, an end not seen blue; looked at, it's gone"
    title = p.spare()
    p.go_to(title)
    p.say("WORK 3")
    p.row(title)
    p.until(lambda f: at_dot(p, title, f), "a dot at work", 3)
    p.key("cmd+n")
    p.row(title)                               # (its row may have gone out of sight as the list moved)
    p.until(lambda f: (at_dot(p, title, f) or "").startswith("3584e4"), "a blue dot at its end", 8)
    p.press(p.row(title))
    p.until(lambda f: not at_dot(p, title, f), "no dot once it's seen", 2)
    p.row("May I list the files?")
    p.until(lambda f: (at_dot(p, "May I list the files?", f) or "").startswith("e5a50a"), "an amber dot by the one that asks", 2)


def at_dot(p, title, f=None):
    """The colour of what's at the end of its row, or None."""
    f = f or p.now
    t = in_list(p, title, f)
    if not t:
        return None
    end = [x for x in f.texts if x.icon and abs(x.rect.cy - t.rect.cy) < 4 and x.rect.x > p.side.w - 40]
    return end[-1].ink if end else None


@check("6-162", "D-34", web=True)
def still_while_working(p):
    "While others work the list neither jumps nor blinks"
    p.mine()
    p.say("WORK 7")
    p.move((p.edge + 200, 300))
    p.rest(2.5)                                # (its own chat goes first in its group as it's sent to: a real change of the order)
    side = p.side
    h = p.rig.host("workshop")
    busy = {tidy(c["title"]) for c in h.chats().values() if c.get("state") == "working"}      # (those go past each other as each says something)
    h.close()
    names = [l.text for l in p.now.lines if side.holds(l.seen.cx, l.seen.cy) and len(l.text) > 3 and not any(t.startswith(tidy(l.text)[:12]) for t in busy)][:12]
    w = p.watch()
    p.rest(2.5)
    w.stop().never_blank(inside=side, least=6)
    for n in names[:8]:
        w.still(n, kind="text", inside=side)


@check("6-155", "1-25", "D-34", own=True, ways=(DARK,))
def host_gone(p):
    "The chats of a host that's gone stay listed with a crossed-out cloud, and are back by themselves"
    p.see("Juniper", 8)
    p.settle(0.3, 5)
    w = p.watch()
    p.rig.link("near", "cut")
    p.until(lambda f: any(x.icon == "network-offline" or "offline" in (x.icon or "") or "no-connection" in (x.icon or "") for x in f.texts), "a cloud", 20)
    p.shot("away.png")
    p.rig.link("near", "ok")
    p.until(lambda f: not any("offline" in (x.icon or "") or "no-connection" in (x.icon or "") for x in f.texts), "no cloud", 25)
    w.stop().never_blank(inside=p.side, least=6).still("Juniper", kind="text", inside=p.side)


@check("1-26", "6-158", "3-52", web=True)
def host_button(p):
    "A press on New session's host lists them; held, or by the right button, its menu"
    b = p.until(lambda f: next((c for c in f.controls if head(p).holds(c.rect.cx, c.rect.cy) and c.rect.x > 120 and c.rect.y < 90), None), "the host's button")
    p.press(b)
    p.see("=Attic", 1.5, kind="text")
    p.key("esc")
    p.gone("=Attic", 1, kind="text")
    p.right(b)
    p.see("Add Host", 1.5, kind="text")
    p.key("esc")
    p.gone("Add Host", 1, kind="text")
    p.hold(b, 0.8)
    p.see("Add Host", 1.5, kind="text")
    p.key("esc")


@check("D-34", web=True)
def folded(p):
    "A group folds and unfolds by its heading, and is still folded after a restart"
    p.move(scan(p, "=clock on Workshop" if isinstance(p, Web) else "=clock"))     # (a page has two hosts, neither its own)
    p.settle(0.3, 4)                           # (others' work moves the list)
    h = p.until(lambda f: next((c for c in f.controls if named(c).startswith("Collapse ") and p.side.meets(c.seen) and c.seen.h > 10), None), "a heading's arrow")
    name = named(h)[len("Collapse "):]
    p.press(h)
    p.rest(0.4)
    scan(p, "Expand " + name, "control")       # (news that waited while the pointer was there comes in with it: other groups may go first now)
    p.again()
    p.see("Juniper", 8)
    p.press(scan(p, "Expand " + name, "control"))
    p.see("Collapse " + name, 1, kind="control")


@check("6-145", web=True)
def faded(p):
    "A name too long for its row fades out and has no …"
    r = p.row("A child with a title that goes on far past the end of any left bar there is")
    expect(not any("…" in t.text for t in p.now.texts if abs(t.rect.cy - r.rect.cy) < 4 and t.rect.x < p.side.w), "there's a …")


@check("6-152", "D-34", web=True)
def dragged(p):
    "A row held and let go on another chat is under it; on a group at the foot, in that group"
    a, b = p.spare(), "Willow"
    r = p.row(a)
    p.grab(r)
    x, y = p.mouse
    p.move((x + 10, y + 12), 4)
    p.until(lambda f: f.find("Night shift", kind="text", inside=Rect(0, p.side.bottom - 2, p.side.w, 600)), "the groups at the foot", 1.5)
    p.shot("held.png")
    g = p.now.find("Night shift", kind="text", inside=Rect(0, p.side.bottom - 2, p.side.w, 600))
    p.move((g.rect.cx, g.rect.cy), 6)
    p.rest(0.1)
    p.drop()
    p.rest(0.4)
    p.press("All groups", inside=head(p))
    p.press(in_menu(p, "Night shift"))
    p.until(lambda f: in_list(p, a, f), "it's in Night shift", 1.5)
    p.press("Groups (1)", inside=head(p))
    p.press(in_menu(p, "Night shift"))


def initials(p, name, f=None):
    """The letters drawn in a Bot's round picture in the list: None where it has its own picture."""
    f = f or p.now
    row = in_list(p, name, f)
    return row and next((t for t in f.texts if len(tidy(t.text)) in (1, 2) and t.rect.right < row.rect.x and abs(t.rect.cy - row.rect.cy) < 14 and p.side.holds(t.rect.cx, t.rect.cy) and t.text.strip().isalpha()), None)


@check("D-33", "7-97", own=True, ways=(DARK,), s=90)
def photos(p):
    "Bots' own pictures are drawn: forty of them, of every kind, on this host and one behind it, changed, and after the way was cut"
    kinds = sorted((HERE.parent / "photos").iterdir())
    names = {}
    for host in ("workshop", "attic"):
        h = p.rig.host(host)
        plain = [c for c in h.chats().values() if not c.get("bot") and not c.get("bot_of") and not c.get("archived") and not c.get("group") and str(c.get("title", "")).split(",")[0] in PLAIN][:26 if host == "workshop" else 14]
        h.close()
        for i, c in enumerate(plain):
            k = kinds[(len(names)) % len(kinds)]
            name = f"Bot {len(names):02d} {k.name}"
            # (a connection each: a host lets go of one that reads its news too slowly, as this does on a busy machine)
            with contextlib.closing(p.rig.host(host)) as one:
                one.ask("bot", session=c["id"], bot={"name": name, "picture": base64.b64encode(k.read_bytes()).decode()})
            names[name] = (host, c["id"])
    expect(len(names) >= 36, f"only {len(names)} Bots")

    def all_there(s=12):
        """Gone through from the top, each screenful given time for its pictures; again while some aren't listed yet."""
        left, end = set(names), time.time() + 20 * rigs.longer()
        while left and time.time() < end:
            while p._turned(p.side, -20000):
                pass
            p.until(lambda f: any(in_list(p, n, f) for n in names), "the Bots", 10)
            while left:
                here = [n for n in left if in_list(p, n)]
                try:
                    p.until(lambda f: not any(initials(p, n, f) for n in here), "their pictures", s)
                except Wrong:
                    raise Wrong(f"no picture for {sorted(n for n in here if initials(p, n))}")
                left -= set(here)
                if not p._turned(p.side, p.side.h * 0.7):
                    break
        expect(not left, f"not in the list: {sorted(left)}")

    all_there()
    # Changed while it's in sight: the new one, with no letters in between.
    name = next(n for n in names if names[n][0] == "workshop")
    scan(p, name)
    w = p.watch()
    h = p.rig.host("workshop")
    h.ask("bot", session=names[name][1], bot={"name": name, "picture": base64.b64encode(next(k for k in kinds if k.name == "gray.png").read_bytes()).decode()})
    h.close()
    p.rest(2)
    expect(not any(initials(p, name, f) for f in w.stop().frames), "letters showed as its picture changed")
    p.again()
    p.see("Juniper", 8)
    all_there()
    p.rig.link("near", "cut")
    p.rest(1)
    p.again()
    p.rest(1)
    p.rig.link("near", "ok")
    p.see("Juniper", 25)
    all_there(20)


@check("6-162", "D-34", own=True, ways=BOTH, s=80)
def right_chat(p):
    "The chat pressed is the one that opens, whatever the news does to the list meanwhile: by a press, two, the right button, and in a search"
    if p.now.size[1] < 640:                     # (Willow's row whole under Juniper's eight)
        p.resize(p.now.size[0], 640)
    h, up = p.rig.host("workshop"), p.rig.host("attic")
    listed = {(c.get("bot") or {}).get("name") or c.get("title"): c["id"] for x in (up, h) for c in x.chats().values() if c.get("title")}
    hers = {"Juniper", "Fern", "Moss", "Order bulbs for spring", "Compare the two catalogues", "Water the seedlings", "Ask about the frost", "A child with a title that goes on far past the end of any left bar there is"}
    is_bot = [True]

    def news():
        """Juniper, first in the list, is a Bot no more, or one again: eight rows go or come over all the others."""
        is_bot[0] = not is_bot[0]
        h.ask("bot", session=listed["Juniper"], bot={"name": "Juniper"} if is_bot[0] else None)

    def rows(f=None):
        out = {}
        for t in (f or p.now).lines:            # (a row's tip says its title again, after it)
            if p.side.holds(t.seen.x + 1, t.seen.cy) and t.seen.h >= t.rect.h - 1 and tidy(t.text) in listed and tidy(t.text) not in hers:
                out.setdefault(tidy(t.text), t)
        return sorted(out.values(), key=lambda t: t.rect.y)

    def opened(title, what):
        top = Rect(170, 0, p.now.size[0] - 170, 44)
        try:
            p.until(lambda f: f.page == listed[title], title, 2)
        except Wrong:
            raise Wrong(f"{what}: pressed {title!r}, open is {[t.text for t in p.now.lines if top.holds(t.seen.cx, t.seen.cy)]}")

    def click(down=True, up=True):
        if down:
            p._button(True, 0, 1)
        if up:
            time.sleep(0.03)
            p._button(False, 0, 1)

    p.see("Juniper", 10)
    p.see("Willow", 10)
    while p._turned(p.side, -20000):
        pass

    def settled():
        """The pointer away, so the list is as the hosts have it; its rows that aren't Juniper's."""
        while p._turned(p.side, -20000):
            pass
        p.move((p.edge + 200, 300))
        p.until(lambda f: bool(next((t for t in f.lines if p.side.holds(t.seen.cx, t.seen.cy)), None)) and (tidy(next(t for t in f.lines if p.side.holds(t.seen.cx, t.seen.cy)).text) == "Juniper") == is_bot[0], "the list as it is now", 3)
        p.settle(0.3, 4)
        return rows()

    for turn in range(4):
        t = settled()[-1]
        title, at = tidy(t.text), (t.rect.x + 20, t.rect.cy)
        p.move(at)
        p.rest(0.1)
        w = p.watch()
        news()
        p.rest(0.5)
        w.stop().still(title, by=1, kind="text", inside=p.side)
        click()
        opened(title, "news before the press")
        t = settled()[0]
        title, at = tidy(t.text), (t.rect.x + 20, t.rect.cy)
        p.move(at)
        p.rest(0.1)
        click(up=False)
        news()
        p.rest(0.5)
        click(down=False)
        opened(title, "news while it was down")
        # Opened, its folder goes first: not while the hand's there.
        t = settled()[-1]
        title, at = tidy(t.text), (t.rect.x + 20, t.rect.cy)
        p.move(at)
        p.rest(0.1)
        click()
        time.sleep(0.12)
        click()
        opened(title, "the second of two presses")
    # Searching: what's found has another before it.
    p.press("Search sessions", inside=head(p))
    p.type("spare")
    p.until(lambda f: f.field and f.field.value == "spare", "spare in the search box", 1.5)
    p.until(lambda f: len(rows(f)) > 4, "what's found", 2)
    p.settle(0.3, 4)
    t = rows()[3]
    title, at = tidy(t.text), (t.rect.x + 20, t.rect.cy)
    p.move(at)
    p.rest(0.1)
    new = p.fresh("Spare")
    h.ask("bot", session=listed["Rota"], bot={"name": new})
    p.rest(0.5)
    click()
    opened(title, "found, and news")
    # Left there, it's brought up to date after a while.
    p.move((at[0] + 2, at[1]))
    p.see(new, 8, kind="text", inside=p.side)
    p.press(p.see("Clear", kind="control", inside=head(p)))
    # The right button: the menu is that chat's, and stays so.
    t = settled()[-1]
    title, at = tidy(t.text), (t.rect.x + 20, t.rect.cy)
    p.move(at)
    p.rest(0.1)
    news()
    p.rest(0.4)
    p._button(True, 1, 1)
    time.sleep(0.03)
    p._button(False, 1, 1)
    p.see("Bot Settings", 1.5, kind="text")
    news()
    p.rest(0.4)
    p.press("Bot Settings", kind="text")
    p.until(lambda f: f.field and f.field.value == title, f"{title!r} in the box", 1.5)
    on = lambda f: next((c.name for c in f.controls if c.id == f.focus), "")
    # (the keys come with a frame after the key's own: waited for, not looked at once)
    for n, to in enumerate(("Cancel", "Save")):
        p.key("tab")
        p.until(lambda f: on(f) == to, f"Tab on {to}", 2)
        p.settle(0.2, 2)
        p.shot(f"bot-settings-tab-{n}-{'light' if p.light else 'dark'}.png")
    p.key("esc")
    p.gone("=Cancel", 1.5)
    h.close()
    up.close()


@check("6-147", own=True, ways=BOTH, s=80)
def right_found(p):
    "In the search ↑ and ↓ light a row and Enter opens that one, and with none lit the first, whatever comes in meanwhile"
    h = p.rig.host("workshop")
    titles = {(c.get("bot") or {}).get("name") or c.get("title"): c["id"] for c in h.chats().values() if c.get("title")}
    spares = [t for t in titles if "part" in t][:12]
    expect(len(spares) > 6, "no chats to find")
    top = Rect(170, 0, p.now.size[0] - 170, 44)
    at = lambda title: p.now.find("=" + title, kind="text", inside=p.side)

    # (the list has the newest first: the later one's made of a newer chat than the one before)
    used = {i: c.get("said") or c.get("updated") or c.get("created") or 0 for i, c in h.chats().items()}
    by_age = lambda rows: sorted((r for r in rows if not r.startswith("A part")), key=lambda r: used[titles[r]])

    def found():
        p.press(p.any("Search sessions", inside=head(p)))
        p.key("cmd+a")
        p.type("part")
        p.until(lambda f: len(listed()) > 4 and not in_list(p, "Willow", f), "what's found", 2)
        p.settle(0.3, 4)
        return listed()

    def listed():
        out = []
        for t in sorted((t for t in p.now.lines if p.side.holds(t.seen.x + 1, t.seen.cy) and t.seen.h >= t.rect.h - 1), key=lambda t: t.rect.y):
            if tidy(t.text) in titles and tidy(t.text) not in out:
                out.append(tidy(t.text))
        return out

    def lit(title):
        r, get = at(title), p.pixels()
        return get(p.side.right - 14, r.rect.cy) != get(p.side.x + 2, r.rect.cy)

    def opened(title, what):
        p.until(lambda f: f.page == titles[title], f"{what}: {title!r} open", 2)
        p.rest(0.2)
        expect(at(title) and [t for t in listed() if at(t) and lit(t)] == [title], f"{what}: {title!r} isn't the row marked as open")

    n = 0

    def news(first):
        """A chat found before all the others, or that one gone from there."""
        nonlocal n
        n += 1
        h.ask("bot", session=titles[first], bot={"name": f"A part {n}"})
        titles[f"A part {n}"] = titles[first]

    p.move((p.edge + 200, 300))
    rows = found()
    p.key("down")
    p.key("down")
    p.rest(0.2)
    expect(lit(rows[1]) and not lit(rows[2]), f"{rows[1]!r} isn't the one lit")
    p.key("up")
    p.rest(0.2)
    expect(lit(rows[0]) and not lit(rows[1]), f"after ↑ {rows[0]!r} isn't the one lit")
    p.key("down", 2)
    news(by_age(rows[4:])[0])
    p.rest(0.5)
    p.key("enter")
    opened(rows[2], "news after ↓")
    rows = found()
    news(by_age(rows[4:])[-1])
    p.rest(0.6)
    p.see(f"A part {n}", 1, kind="text", inside=p.side)
    p.rest(0.4)         # (sooner than a person reads it, Enter is for the one that was first before)
    p.key("enter")
    opened(f"A part {n}", "the first there is")


@check("6-162", "D-34", "5-20", own=True, ways=BOTH, s=80)
def busy_press(p):
    "On a machine that's far too busy, where a press, news and a host's answers all come at once, the chat that was pressed opens and stays"
    h = p.rig.host("workshop")
    listed = {(c.get("bot") or {}).get("name") or c.get("title"): c["id"] for c in h.chats().values() if c.get("title")}
    hers = {"Juniper", "Fern", "Moss", "Order bulbs for spring", "Compare the two catalogues", "Water the seedlings", "Ask about the frost"}
    top = Rect(170, 0, p.now.size[0] - 170, 44)
    at_top = lambda f: " ".join(tidy(t.text) for t in f.lines if top.holds(t.seen.cx, t.seen.cy))
    is_bot = [True]

    def news():
        """Juniper, first in the list, is a Bot no more, or one again: eight rows go or come over all the others."""
        is_bot[0] = not is_bot[0]
        h.ask("bot", session=listed["Juniper"], bot={"name": "Juniper"} if is_bot[0] else None)
        time.sleep(0.3)

    def rows():
        out = {}
        for t in p.now.lines:
            if p.side.holds(t.seen.x + 1, t.seen.cy) and t.seen.h >= t.rect.h - 1 and tidy(t.text) in listed and tidy(t.text) not in hers:
                out.setdefault(tidy(t.text), t)
        return sorted(out.values(), key=lambda t: t.rect.y)

    def click(t, lower=0):
        """Moved there, pressed and let go, all before the app looks up."""
        p.mouse = (t.rect.x + 20, t.rect.cy + lower)
        p._move(*p.mouse)
        at[0] = p.made or time.time()
        p._button(True, 0, 1)
        p._button(False, 0, 1)

    at = [0.0]

    def opened(title, what):
        try:
            p.until(lambda f: f.page == listed[title], title, 2.5)
            p.rest(0.4)
            p.chat_shown(title, 0.5)
        except Wrong:
            pass
        expect(p.now.page == listed[title], f"{what}: pressed {title!r}, open is {next((t for t, c in listed.items() if c == p.now.page), p.now.page)!r}; at that point, by the press's own time: {pressed_on(p, *p.mouse, at[0], listed)}")

    def fresh_list():
        p.move((p.edge + 200, 300))
        while p._turned(p.side, -20000):
            pass
        p.move((p.edge + 200, 300))
        p.settle(0.3, 4)
        return rows()

    p.see("Juniper", 10)
    p.see("Willow", 10)
    for turn in range(2):
        # The hand comes from elsewhere and presses while the news waits with it.
        t = fresh_list()[-1]
        with p.stalled():
            click(t)
            news()
        opened(tidy(t.text), "a press, then news")
        t = fresh_list()[-1]
        with p.stalled():
            news()
            click(t)
        opened(tidy(t.text), "news, then a press")
        # Made just before the rows moved on the screen, handed over only long after.
        t, n = fresh_list()[-1], p.now.n
        news()
        p.until(lambda f: f.n > n and ("Juniper" in f.words(p.side)) == is_bot[0], "the list as it is now", 3)
        first = next((f for f in p.frames if f.n > n and ("Juniper" in f.words(p.side)) == is_bot[0]), p.now)
        p.rest(0.4)
        p.made = first.ms / 1000 - 0.1
        click(t)
        p.made = None
        opened(tidy(t.text), "a press that came late")
        # At rest over the list so long that it's brought up to date under the hand, which goes to another at once.
        t = fresh_list()[:2][-1]
        p.move((t.rect.x + 20, t.rect.cy))
        p.rest(5.4)
        n = p.now.n
        news()
        p.until(lambda f: f.n > n and ("Juniper" in f.words(p.side)) == is_bot[0], "the list as it is now", 3)
        # Another place of the row that came under the hand, then another row: both are pressed as they're drawn.
        t = min(rows(), key=lambda x: abs(x.rect.cy - p.mouse[1])) if turn == 0 else rows()[-1]
        p.rest(0.1)
        click(t, 9 if abs(t.rect.cy - p.mouse[1]) < 6 else 0)
        opened(tidy(t.text), "another row just after rows moved")
    # A new session sent, its host's answer still on its way: another chat pressed meanwhile stays.
    for turn in range(2):
        t = fresh_list()[-1]
        p.press("=New session", inside=head(p))
        p.rest(0.4)
        words = p.fresh("off you go")
        p.type(words)
        p.rest(0.2)
        here = rows()[-1]
        with p.stalled():
            p.key("cmd+enter")
        time.sleep(0.004 * turn)
        with p.stalled():
            click(here)
            time.sleep(0.6)
        opened(tidy(here.text), "a chat pressed as a new one starts")
        p.rest(1)
        opened(tidy(here.text), "a while after")
    h.close()


@check("6-151", ways=(DARK,))
def keys_after_dialog(p):
    "A dialog shut with Escape or Cancel gives the keys back: the search and the message box take them again"
    for how in ("esc", "Cancel"):
        title = p.spare()
        p.go(title)
        p.right(p.row(title))
        p.press(p.need("Rename"))
        p.until(lambda f: f.field, "the name's box", 2)
        p.key("esc") if how == "esc" else p.press("=Cancel")
        p.gone("=Cancel", 1.5)
        p.rest(0.3)
        p.press("Search sessions", inside=head(p))
        p.type("spare")
        p.until(lambda f: f.field and f.field.value == "spare", f"the search box to have the keys after {how}", 1.5)
        p.key("esc")
        p.press(p.box)
        p.key("cmd+a")                             # (in a long run the chat may be one another check wrote in)
        p.key("backspace")
        p.type("here")
        p.until(lambda f: p.box.value == "here", f"the message box to have the keys after {how}", 1.5)
        p.key("cmd+a")
        p.key("backspace")




def line_of(p, words, s=1.5):
    """A line of the open menu."""
    return p.see("=" + words, s, kind="text", last=True)


@check("3-4", "3-5", "6-149", own=True, ways=BOTH, s=80, web=True)
def rotated(p):
    "Rotate empties a Bot's chat and leaves its row where it was; the old conversation is found by its name"
    p.go("Bracken")
    p.until(lambda f: len(f.words(p.pane)) > 60, "its conversation", 5)
    # (rotated while the Rust host still reads its transcript for the first time, it's given the old one back)
    h, me, end = p.rig.host("workshop"), p.now.page, time.time() + 20
    while not h.chats()[me].get("size"):
        expect(time.time() < end, "its host never read its transcript")
        p.rest(0.3)

    def above():
        """The Bot right above it in the list."""
        y = p.row("Bracken").rect.y
        return max((c.rect.y, n) for n in ("Juniper", "Willow", "Sorrel") for c in [in_list(p, n)] if c and c.rect.y < y)[1]

    p.see("Willow", 10, inside=p.side)          # (the other host's have come)
    was = above()
    for _ in range(3):
        p.right(p.row("Bracken"))
        try:
            item = line_of(p, "Rotate")
            p.rest(0.3)
            if p.now.find("=Rotate", kind="text"):      # (the test's hand may press twice, which shuts the menu again)
                break
        except Wrong:
            pass
    p.press(item)
    p.until(lambda f: len(f.words(p.pane)) < 60, "its chat empty", 6)
    p.move((p.edge + 200, 300))
    p.settle(0.3, 4)
    expect(above() == was, f"it was under {was}, it's under {above()}")
    p.press("Search sessions", inside=head(p))
    p.type("Bracken /")
    old = p.until(lambda f: next((l for l in f.lines if p.side.holds(l.seen.x + 1, l.seen.cy) and tidy(l.text).startswith("Bracken /")), None), "the old conversation found", 5)
    p.press((old.rect.x + 20, old.rect.cy))
    # (one that's over has no message box)
    p.until(lambda f: f.page not in ("", me) and len(f.words(Rect(p.edge, 60, f.size[0] - p.edge, f.size[1] - 160))) > 60, "it open again", 5)


@check("3-126", own=True, ways=BOTH, s=80, web=True)
def bot_handed_over(p):
    "Hand Over, H in a Bot's menu, rotates it and has its new conversation read the old one's transcript"
    p.spare()
    me = p.rig.ids[p.key_of_chat]
    name = f"Heron {me[:6]}"
    p.rig.host().ask("bot", session=me, bot={"name": name})
    p.go_to(name)
    words = p.fresh("mend the tower clock")
    p.say(words)
    p.see("The short answer is", 10, inside=p.pane)
    p.done()
    p.rest(1)
    p.right(p.row(name))
    p.see("=Hand Over", 2, kind="text")
    p.shot(f"hand-over-menu-{p.name}.png")
    p.key("h")
    p.see("Carries on from", 10, inside=p.pane)
    p.see("What its agent was told", 5, inside=p.pane)
    p.need("=Open It")
    p.done(25)
    p.rest(0.5)
    p.shot(f"hand-over-bot-{p.name}.png")
    now = p.rig.host().chats()
    old = [c for c in now.values() if c.get("archived") and str(c.get("title")).startswith(name + " /")]
    expect(len(old) == 1 and (now[me].get("bot") or {}).get("name") == name, f"{len(old)} past conversations, and the Bot is {now[me].get('bot')}")
    expect(old[0]["transcript"] in pathlib.Path(now[me]["transcript"]).read_text(), "it isn't told where the old conversation is")
    expect(words in pathlib.Path(old[0]["transcript"]).read_text(), "what it's told of isn't the old conversation")


@check("4-36", "4-37", "3-3", own=True, ways=BOTH, s=80, web=True)
def promoted_and_back(p):
    "A chat under a Bot becomes a sub-Bot with a picture, its menu then has Rotate and Demote; demoted, its conversation is a chat under it"
    title = "Water the seedlings"
    p.right(p.row(title))
    p.rest(0.3)
    expect(not any(p.now.find("=" + n, kind="text") for n in ("Rotate", "Demote")), "a plain chat's menu has Rotate or Demote")
    p.press(p.need("Promote"))
    p.until(lambda f: f.field, "the name's box", 2)
    name = p.fresh("Heather")
    p.key("cmd+a")
    p.type(name)
    p.key("enter")
    p.until(lambda f: in_list(p, name, f), "it in the list by its name", 6)
    p.move((p.edge + 200, 300))
    p.settle(0.3, 4)
    a, b = in_list(p, "Juniper").rect, in_list(p, name).rect
    expect(b.x > a.x and p.now.find("H", kind="text", inside=Rect(p.side.x, b.y - 4, b.x - p.side.x, b.h + 8)), f"it has no picture, or isn't under its Bot ({a}, {b})")
    p.right(p.row(name))
    line_of(p, "Rotate")
    p.press(line_of(p, "Demote"))
    p.until(lambda f: not in_list(p, name, f) or in_list(p, title, f), "the conversation as a chat of its own", 8)


@check("3-3", ways=(DARK,), s=60, web=True)
def busy_items(p):
    "While its agent works Archive is there, dim, and does nothing"
    title = "Working away"
    p.right(p.row(title))
    item = line_of(p, "Archive")
    p.press((item.rect.cx, item.rect.cy))
    p.rest(0.8)
    p.key("esc")
    p.rest(0.4)
    expect(in_list(p, title), "a working chat was archived")


@check("4-34", "6-161", "2-12", own=True, ways=BOTH, s=60, web=True)
def archived_open(p):
    "The open chat archived stays where it was, greyed and once only; another opened, it's gone from there"
    title = p.spare()
    p.go(title)
    p.rest(0.5)
    p.move((p.edge + 200, 300))
    p.settle(0.3, 4)
    before = in_list(p, title)
    ink = max(before.words[0].ink[:6][i:i + 2] for i in (0, 2, 4)) if before.words else ""
    p.right(p.row(title))
    p.press(line_of(p, "Archive"))
    p.rest(1.5)
    p.move((p.edge + 200, 300))
    p.settle(0.3, 4)
    there = [l for l in p.now.lines if p.side.holds(l.seen.x + 1, l.seen.cy) and tidy(l.text) == title]
    expect(len(there) == 1, f"it's listed {len(there)} times")
    expect(there[0].words[0].ink != before.words[0].ink, f"it isn't greyed ({ink})")
    p.go("Fix the slow clock")
    p.move((p.edge + 200, 300))
    p.until(lambda f: not in_list(p, title, f), "it out of the way", 6)


@check("P734-1", ways=(DARK,), s=120)
def demoted_anyway(p):
    "A Demote refused as something runs in the background is asked again with Rotate Anyway, and is a Demote still: the conversation is a chat under the Bot"
    p.spare()
    me = p.rig.ids[p.key_of_chat]
    name = f"Reeler {me[:6]}"
    h = p.rig.host()
    h.ask("bot", session=me, bot={"name": name})
    p.go_to(name)
    p.press(p.box)
    p.say("SHELLS")
    p.show("All five are running", 25)
    p.done()
    p.rest(4)
    p.right(p.row(name))
    p.press(p.see("=Demote", 2, kind="text"))
    p.see("Still Running in the Background", 5)
    p.press("Rotate Anyway")
    p.until(lambda f: not f.find("Still Running in the Background"), "it shut", 3)
    # (in a rig that others use too: only what came of this Bot)
    mine = lambda: [c for c in h.chats().values() if me in (c.get("spawned_by"), c.get("spawnedBy")) and not c.get("archived")]
    until = time.time() + 8
    while time.time() < until and not mine():
        p.rest(0.3)
    expect(len(mine()) == 1, f"{len(mine())} conversations of its own under the Bot")


@check(own=True, ways=(DARK,), s=60)
def folder_gone(p):
    "The + on a folder's heading isn't there once the folder is gone from this computer, and is while it's there"
    adds = lambda f: any(named(c) == "New session in clock" for c in f.controls)
    heading = lambda f: f.find("=clock", kind="text", inside=p.side)
    p.go_to("Fix the slow clock")
    p.until(lambda f: heading(f) and adds(f), "the heading with its +", 4)
    p.quit()
    at = p.rig.root / "home/projects/clock"
    at.rename(at.with_name("clock-moved"))
    p.start()
    p.go_to("Fix the slow clock")
    p.until(lambda f: heading(f) and not adds(f), "the heading without a +", 8)
    p.rest(1)
    expect(heading(p.now) and not adds(p.now), "its + came back")
    p.shot("folder-gone.png")


@check(ways=(DARK, LIGHT))
def heading_tip(p):
    "The group arrow tells which way it will fold"
    p.move(scan(p, "=clock"))
    p.settle(0.3, 4)
    h = p.until(lambda f: next((c for c in f.controls if named(c).startswith("Collapse ") and p.side.meets(c.seen) and c.seen.h > 10), None), "a heading's arrow")
    name = named(h)[len("Collapse "):]
    p.hover(h)
    p.cursor("hand")
    p.see("=Collapse", 3, kind="text")
    p.shot(f"collapse-{p.name}.png")
    p.press(h)
    p.hover(scan(p, "Expand " + name, "control"))
    p.see("=Expand", 3, kind="text")
    p.shot(f"expand-{p.name}.png")
