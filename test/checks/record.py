"""Record: notebooks, their pages, and what's written on them, in the Record app."""
import contextlib, json, os, pathlib, re, sys, time, uuid
from checks import *

HOME = """# Lamp room
The lamp turns once a minute. See [[Work:Plans]] and [[Not yet]].

- brass, not steel
- *cleaned* on Mondays

| Part | Kept |
|---|---|
| Lens | [[Boats]] |
"""


def books():
    return {"records": [
        {"id": "aaaaaaaaaaaa", "name": "Lighthouse", "page": "Home", "open": ["Home", "Boats"], "created": 1.0, "messages": [], "folders": [], "of_a_later_one": 7,
         "pages": {"Home": HOME, "Work": "All work, see [[Work:Plans]].\n", "Work:Plans": "Paint the door.\n", "Work:Plans:Doors": "Green.", "Boats": "Two of them.", "Not yet": ""}},
        {"id": "bbbbbbbbbbbb", "name": "Garden", "pages": {"Home": "Beans."}, "messages": []}],
        "open": "aaaaaaaaaaaa", "notes": "markdown", "full_width": False, "meta": {"messages": []}, "of_a_later_one": {"kept": True}}


def on_disk(p):
    return json.loads((p.notes / "records.json").read_text())


def page(p, name, book=0):
    return on_disk(p)["records"][book]["pages"].get(name)


def until_disk(p, ready, what, s=6):
    end = time.time() + s * rigs.longer()
    while time.time() < end:
        try:
            if ready():
                return
        except (OSError, ValueError, LookupError, AttributeError):
            pass
        time.sleep(0.03)
    raise Wrong(f"not on the disk after {s} s: {what}")


def text(p):
    """The page's text, where it's written in."""
    return p.until(lambda f: max((c for c in f.controls if c.role == "field"), key=lambda c: c.rect.h, default=None), "the page")


def word(p, w):
    """Where a word on the page is, in its line."""
    l = p.until(lambda f: next((l for l in f.lines if w in l.text and l.rect.x > 210 and l.rect.y > 110 and l.rect.x < 760), None), w)
    each = l.rect.w / len(l.text)
    return Rect(l.rect.x + l.text.index(w) * each, l.rect.y, len(w) * each, l.rect.h)


def title(p):
    return p.until(lambda f: next((c for c in f.controls if c.role == "field" and 20 < c.rect.h < 60 and c.rect.y < 140), None), "the page's title")


@check("4-110", "7-63", "5-79", "7-66", "6-237", "D-42", record=books)
def notebooks(p):
    "Record opens on the notebook, page and tabs it had: the pages a tree at the left, the notebooks under them"
    for name in ("Home", "Boats", "Work", "Plans", "Doors", "Lighthouse", "Garden"):
        p.see(name)
    p.show("Lamp room")
    p.lack("# Lamp room", s=1, inside=Rect(200, 80, 900, 200))
    rows = [p.see(f"={n}").rect for n in ("Work", "Plans", "Doors")]
    expect(rows[0].y < rows[1].y < rows[2].y and rows[1].y - rows[0].y == rows[2].y - rows[1].y, f"the rows aren't one height: {rows}")
    p.press("=Garden")
    p.show("Beans.")
    p.press("=Lighthouse")
    p.show("Lamp room")
    p.show("Boats", inside=Rect(200, 40, 900, 40))
    until_disk(p, lambda: on_disk(p)["open"] == "aaaaaaaaaaaa" and on_disk(p)["records"][0]["open"] == ["Home", "Boats"], "the notebook open and its tabs")
    d = on_disk(p)
    expect(d["of_a_later_one"] == {"kept": True} and d["records"][0]["of_a_later_one"] == 7, "what another version of Record keeps in the file was lost")


@check("6-240", record=books, s=60)
def notes_safe(p):
    "What's written on a page is on the disk a moment later, whatever ends the app, and is there again as it's started"
    p.press("=Boats")
    p.press(text(p))
    p.key("cmd+down")
    p.type(" And a third")
    until_disk(p, lambda: page(p, "Boats") == "Two of them. And a third", "what was typed")
    p.type(", red")
    p.quit()
    expect(page(p, "Boats") == "Two of them. And a third, red", f"what was typed as it quit was lost: {page(p, 'Boats')!r}")
    p.start()
    p.show("And a third, red", 10)
    p.press(text(p))
    p.key("cmd+down")
    p.type(". One more word after another, and killed")
    time.sleep(1.2)
    p.kill()
    expect("and killed" in page(p, "Boats"), f"what was typed a second before it was killed was lost: {page(p, 'Boats')!r}")
    (p.notes / "records.json").chmod(0o600)
    p.start()
    p.show("and killed", 10)
    shown = (p.notes / "pages/Lighthouse/Boats.md")
    expect(shown.read_text() == page(p, "Boats") and not os.access(shown, os.W_OK), "the page isn't kept as a file to read beside")
    expect(list((p.notes / "backups").iterdir()), "no copy of the notebooks was kept")


@check("2-86", "1-1", "7-64", record=books)
def titles(p):
    "A page's title typed over changes its name in the list letter by letter, and every link to it"
    p.press("=Plans")
    p.show("Paint the door.")
    p.press(text(p))
    p.key("cmd+up")
    p.key("up")
    p.key("cmd+a")
    p.type("Sch")
    p.see("=Sch")
    p.type("emes")
    p.see("=Schemes")
    p.key("enter")
    until_disk(p, lambda: "[[Work:Schemes]]" in page(p, "Home") and page(p, "Work") == "All work, see [[Work:Schemes]].\n" and page(p, "Work:Schemes:Doors") == "Green." and page(p, "Work:Plans") is None, "the name everywhere")
    p.press("=Home")
    p.show("Work:Schemes")


@check("6-238", "5-79", record=books)
def new_pages(p):
    "A new page is made and written on; a page deleted goes"
    p.press("New page")
    p.show("New page")
    p.type("Ropes")
    p.key("enter")
    p.see("=Ropes")
    p.type("Forty yards")
    until_disk(p, lambda: page(p, "Ropes") == "Forty yards", "the new page")
    p.right("=Ropes")
    p.press("Delete")
    p.show("Delete Ropes?")
    p.press("=Delete")
    until_disk(p, lambda: page(p, "Ropes") is None, "the page deleted")
    p.right("=Work")
    p.press("=New Page…")
    p.see("=New page", 3, kind="text")
    p.type("Tides")
    p.key("enter")
    until_disk(p, lambda: page(p, "Work:Tides") is not None, "the page made under Work")


@check("7-67", "4-109", "6-236", "D-42", record=books)
def books_and_tabs(p):
    "A notebook is made, named and deleted; the drawer folds and gives its room back; a tab closes with its key"
    p.key("ctrl+n")
    p.show("New Notebook")
    p.key("cmd+a")
    p.type("Harbour")
    p.key("enter")
    p.see("=Harbour")
    until_disk(p, lambda: on_disk(p)["records"][-1]["name"] == "Harbour" or on_disk(p)["records"][0]["name"] == "Harbour", "the notebook")
    p.right("=Harbour")
    p.press("Delete")
    p.show("Delete Harbour?")
    p.press("=Delete")
    until_disk(p, lambda: len(on_disk(p)["records"]) == 2, "the notebook deleted")
    p.press("=Lighthouse")
    p.show("Lamp room")
    p.press("=Boats")
    p.show("Two of them.")
    bar = Rect(p.edge, 40, p.now.size[0] - p.edge, 36)
    p.press("=Home", inside=bar)
    p.show("Lamp room")
    p.press("=Boats", inside=bar)
    p.show("Two of them.")
    p.key("cmd+w")
    until_disk(p, lambda: on_disk(p)["records"][0]["open"] == ["Home"], "the tab closed")
    at = p.see("=Notebooks").rect.y
    p.press("Collapse")
    p.until(lambda f: f.find("=Notebooks") and f.find("=Notebooks").rect.y > at + 40, "the drawer folded")
    p.press("Expand")
    p.until(lambda f: f.find("=Notebooks") and abs(f.find("=Notebooks").rect.y - at) < 1, "the drawer open again")


def long_page():
    d = books()
    d["records"][0]["pages"]["Boats"] = "\n\n".join(f"Mooring {n}, checked by the *night* watch" for n in range(1, 81))
    return d


@check("4-110", "7-63", record=long_page)
def find_on_a_page(p):
    "⌘F finds on a page as it reads, in its title too: how many, Enter and ⇧Enter go through them and round, a table opens for one in it"
    def finds(words, count, seen):
        p.key("cmd+a")
        p.type(words)
        p.see(count, 3)
        p.see(seen, 2, kind="text", inside=Rect(p.edge, 120, 2000, 2000))
    p.show("Lamp room")
    p.key("cmd+f")
    p.see("Find", role="field")
    finds("lamp", "1 of 2", "Lamp room")
    finds("cleaned on Mon", "1 of 1", "Mondays")            # (past signs that aren't shown)
    p.lack("| Lens", 1)
    finds("boats", "1 of 1", "| Lens")
    finds("nowhere", "No matches", "Lamp room")
    p.key("esc")
    p.lack("No matches")
    p.lack("| Lens", 1)
    p.press("=Boats")
    p.show("Mooring 1,")
    p.key("cmd+f")
    finds("mooring 60", "1 of 1", "Mooring 60,")
    p.key("cmd+a")
    p.type("night watch")
    p.settle(0.3, 4)
    # (the first that's in sight)
    n = p.until(lambda f: next((int(m[1]) for l in f.lines if (m := re.search(r"(\d+) of 80$", l.text))), None), "how many there are")
    p.see(f"Mooring {n},", kind="text")
    expect(30 < n <= 60, f"it went to {n}, far from what was in sight")
    p.key("enter")
    p.see(f"{n + 1} of 80")
    p.key("shift+enter")
    p.key("shift+enter")
    p.see(f"{n - 1} of 80")
    finds("mooring 80", "1 of 1", "Mooring 80,")
    finds("boats", "1 of 1", "Mooring 1,")                   # (its title)
    p.key("esc")
    p.type("Look: ")
    until_disk(p, lambda: "Look: " in page(p, "Boats"), "what's typed on the page once it's away")


@check("D-40", record=books)
def code_block_typed(p):
    "A code block typed with its last line is one block: what's typed after it is no code, and no empty block comes after that"
    p.press("=Boats")
    p.press("Two of them.", kind="text")
    p.key("cmd+down")
    p.type("\n\n```py\nlit = 1\n```\nDone")
    until_disk(p, lambda: page(p, "Boats").endswith("Done"), "what was typed, last on the page")
    expect(page(p, "Boats") == "Two of them.\n\n```py\nlit = 1\n```\nDone", repr(page(p, "Boats")))


def many_tabs():
    d = books()
    names = [f"Berth {i:02}" for i in range(12)]
    d["records"][0]["pages"].update({n: f"{n} is swept" for n in names})
    d["records"][0]["open"] = names
    return d


@check("D-40", record=many_tabs)
def tab_in_sight_at_once(p):
    "More tabs than there's room for, opened again: the one in front stands whole in the row from the first picture that has the row, and nothing slides"
    p.press("=Berth 03", inside=Rect(0, 40, p.edge, p.now.size[1])) if p.now.find("=Berth 03", inside=Rect(0, 40, p.edge, p.now.size[1])) else p.press("=Berth 03")
    p.show("Berth 03 is swept")
    p.rest(1.5)
    p.quit()
    p.start()
    p.show("Berth 03 is swept", 15)
    p.rest(1.5)
    row = Rect(p.edge, 40, 4000, 44)
    seen = [(f.n, {l.text: round(l.rect.x) for l in f.lines if l.text.startswith("Berth") and l.rect.y < 84 and l.rect.x > p.edge}) for f in p.frames]
    seen = [x for x in seen if x[1]]
    expect(len(seen) >= 2, f"the row was seen in {len(seen)} pictures")
    expect(all(x[1] == seen[-1][1] for x in seen), f"it slid: {[x for x in seen if x[1] != seen[-1][1]][:3]}, then {seen[-1]}")
    p.see("=Berth 03", inside=row)


@check("4-110", record=long_page)
def find_leaves_its_match(p):
    "Esc in Find on a page leaves the one it was at picked and in sight: what's typed goes there, not where the caret was before"
    p.press("=Boats")
    p.press("Mooring 1,", kind="text")
    p.key("cmd+f")
    p.see("Find", role="field")
    p.type("mooring 60")
    p.see("1 of 1", 3)
    p.see("Mooring 60,", 3, kind="text")
    p.key("esc")
    p.lack("1 of 1")
    p.type("Berth sixty")
    until_disk(p, lambda: "Berth sixty," in page(p, "Boats"), "what's typed in the match's place")
    expect("Mooring 60," not in page(p, "Boats") and "Mooring 1," in page(p, "Boats"), "it was typed somewhere else")
    p.see("Berth sixty,", kind="text")


@check("7-68", "D-42", ways=(DARK,), record=books)
def record_looks(p):
    "Record follows the system's light and dark while it's open"
    def turns(dark):
        p.verb('shell looks {"dark":%s,"still":false}' % ("true" if dark else "false"))
        p.rest(0.5)
        ground = p.pixels()(p.now.size[0] - 60, p.now.size[1] / 2)
        expect((sum(ground) < 200) == dark, f"the page is {ground} as the system went {'dark' if dark else 'light'}")
    p.more["BAUDE_LOOK"] = ""                       # (the system's, not one picked for it)
    p.again()
    p.show("Lamp room", 10)
    for dark in (False, True, False):
        turns(dark)


@check("4-111", ways=(DARK,))
def open_in_record(p):
    "Open in Record asks for the chat in front, and starts nothing of the person's"
    p.go_to("Fix the slow clock")
    p.press(p.any("=Menu", "open-menu"))
    p.press(p.need("Open in Record"))
    wire = p.rig.root / "apps" / p.name / "wire"
    p.until(lambda f: '! record {"chat":' in wire.read_text(errors="replace"), "Record asked to show it", 3)


def ask_for(p, what):
    """A second Record started, as Baude's Open in Record does: it hands over what's asked and ends."""
    env = {**p.rig.env(), "BAUDE_BLOOD_HOME": str(p.notes.parent / "second"), "BAUDE_APP": "record", "RECORD_BLOOD_DATA": str(p.notes), "BAUDE_LOOK": "dark", "BAUDE_RECORD_ASK": json.dumps(what)}
    second = subprocess.Popen(rigs.boxed(p.rig.root, [p.app, "--headless-render", p.notes.parent / "second.png", "--frames", "100000"]), env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        expect(second.wait(10) == 0, f"the second ended with {second.returncode}")
    except subprocess.TimeoutExpired:
        raise Wrong("the second Record went on running")
    finally:
        if second.poll() is None:
            second.kill()
            second.wait()


@check("4-111", "6-240", ways=(DARK,), record=books)
def one_record(p):
    "A second start hands over to the Record that runs and ends; notebooks that can't be read are put aside, never written over"
    ask_for(p, {"notebook": "Garden"})
    p.show("Beans.", 3)
    p.quit()
    (p.notes / "records.json").write_text('{"records": [{"id": "aaaaaaaaaaaa", "name": "Light')
    p.start()
    p.see("New Notebook", 10)
    aside = list(p.notes.glob("records.unreadable-*.json"))
    expect(aside and "Light" in aside[0].read_text(), "what couldn't be read isn't kept")


def traces(folder):
    """Everything about a folder that a program could change in it: names, bytes, dates, modes."""
    out = {}
    for at in sorted([folder, *folder.rglob("*")]):
        # (looked at before it's read, as reading it here changes when it was last read)
        st = at.lstat()
        out[str(at)] = [st.st_ino, st.st_mode, st.st_size, st.st_nlink, st.st_mtime_ns, st.st_ctime_ns, st.st_birthtime, st.st_flags]
        if at.is_file():
            out[str(at)] += [st.st_atime_ns, at.read_bytes()]
            os.utime(at, ns=(st.st_atime_ns, st.st_mtime_ns))
            out[str(at)][5] = at.lstat().st_ctime_ns
    return out


def differ(a, b):
    return [k for k in sorted(a.keys() | b.keys()) if a.get(k, [0] * 6)[:5] + a.get(k, [0] * 6)[6:] != b.get(k, [0] * 6)[:5] + b.get(k, [0] * 6)[6:]]


@check("1-5", "6-240", ways=(DARK,), record=books, s=90)
def theirs_untouched(p):
    "The other Record's notebooks are copied once and never written, whatever's done here and however it ends; both can be open"
    import socket
    p.quit()
    theirs = p.notes.parent / f"{p.name}-theirs"
    (theirs / "backups").mkdir(parents=True)
    (theirs / "pages/Lighthouse").mkdir(parents=True)
    (theirs / "records.json").write_text(json.dumps(books()))
    (theirs / "backups/records-20200101-000000.json").write_text("{}")
    (theirs / "pages/Lighthouse/Home.md").write_text(HOME)
    (theirs / "pages/Lighthouse/Home.md").chmod(0o444)
    long_ago = 1_500_000_000
    for at in [*theirs.rglob("*"), theirs]:
        os.utime(at, (long_ago + 5, long_ago))
    # The other Record, open: it says so if it's spoken to.
    called, here = [], os.getcwd()
    other = socket.socket(socket.AF_UNIX)
    os.chdir(theirs)                                # (the path from here is short enough for a socket's)
    other.bind("record.sock")
    os.chdir(here)
    other.listen(4)
    other.setblocking(False)
    for at in (theirs,):
        os.utime(at, (long_ago + 5, long_ago))
    before = traces(theirs)

    def still(after):
        changed = differ(before, traces(theirs))
        expect(not changed, f"after {after}, changed in the other Record's folder: {changed}")
        try:
            other.accept()
            called.append(after)
        except BlockingIOError:
            pass
        expect(not called, f"it spoke to the other Record: {called}")

    own = p.notes.parent / f"{p.name}-own"
    p.more["RECORD_DATA"], p.more["RECORD_BLOOD_DATA"] = str(theirs), str(own)
    p.notes = own
    p.start()
    p.show("A copy of your Record notes", 10)
    p.show("Lamp room")
    expect(json.loads((own / "records.json").read_text())["records"][0]["pages"]["Home"] == HOME, "it isn't a copy of theirs")
    still("it was copied")
    p.press("=Boats")
    p.press(text(p))
    p.key("cmd+down")
    p.type(" And one of ours")
    until_disk(p, lambda: page(p, "Boats") == "Two of them. And one of ours", "what was typed")
    still("typing")
    p.press(title(p))
    p.key("cmd+a")
    p.type("Ships")
    p.key("enter")
    until_disk(p, lambda: page(p, "Ships"), "the page's new name")
    p.right("=Work")
    p.press("Delete")
    p.show("Delete Work?")
    p.press("=Delete")
    until_disk(p, lambda: page(p, "Work") is None, "a page deleted")
    p.right("=Garden")
    p.press("Delete")
    p.show("Delete Garden?")
    p.press("=Delete")
    until_disk(p, lambda: len(on_disk(p)["records"]) == 1, "a notebook deleted")
    still("renaming and deleting")
    p.type("x" * 40)
    p.kill()
    still("a crash as it was typed in")
    p.start()
    p.show("A copy of your Record notes", 10)
    p.see("=Ships")
    p.lack("Garden", 1)
    p.quit()
    still("quitting")
    (own / "records.json").write_text("{ cut sho")
    p.start()
    p.see("Make a Notebook", 10)
    p.key("ctrl+n")
    p.see("=Create")
    p.key("enter")
    until_disk(p, lambda: len(on_disk(p)["records"]) == 1, "a new notebook where the copy couldn't be read")
    p.quit()
    still("a copy that couldn't be read")
    # Theirs that can't be read, as when the Mac hasn't allowed it: nothing's begun in its place.
    p.more["RECORD_BLOOD_DATA"] = str(own) + "-2"
    (theirs / "records.json").chmod(0)
    try:
        p.start()
        p.show("can't be read", 10)
        p.key("ctrl+n")
        p.rest(0.6)
        expect(not (own.parent / (own.name + "-2") / "records.json").exists(), "it began with nothing where theirs couldn't be read")
        p.quit()
    finally:
        (theirs / "records.json").chmod(0o644)
    # Its own folder said to be theirs, by name or by a link.
    link = own.parent / (own.name + "-link")
    link.symlink_to(theirs)
    before = traces(theirs)
    for at in (theirs, link, theirs / "ours"):
        p.more["RECORD_BLOOD_DATA"] = str(at)
        p.start()
        p.show("can't be opened", 10)
        p.key("ctrl+n")
        p.rest(0.6)
        p.kill()
        still(f"being told to write in {at.name}")
    other.close()


def reading(f):
    """What's drawn right of the left column, under the tabs."""
    return " ".join(l.text for l in f.lines if l.rect.x > 200 and l.rect.y > 80)


def used_now(p, words="How is the lamp"):
    "A chat no other check uses that's just had a turn: it's among the 80 last used that Open a Chat lists, however long the rig's been up"
    title = p.spare()
    h = p.rig.host()
    chat = p.rig.ids[p.key_of_chat]
    where = "workshop" if chat in h.chats() else "attic"
    expect(where == "workshop", "a spare chat of another host's")
    before = h.chats()[chat].get("size") or 0
    h.ask("input", session=chat, msg={"type": "user", "uuid": str(uuid.uuid4()), "message": {"role": "user", "content": words}})
    p.until(lambda f: (lambda c: c["state"] == "idle" and (c.get("size") or 0) > before)(h.chats()[chat]), "its turn's end", 15)
    return title


@check("6-235", "7-68", record=books, s=60)
def chats_in_tabs(p):
    "Open a Chat… finds a chat, Enter reads it in a tab: what was said and no tool call; it's there again after a restart, whichever notebook's open"
    title = used_now(p)                      # (only the 80 last used are listed, and a rig that's been up a while has more)
    short = title[:6]                        # (as much of it as the narrow row has room for)
    p.press(p.any("=Main menu", "open-menu"))
    p.press("Open a Chat…")
    p.until(lambda f: f.has("Search chats") and f.has("~/projects/"), "the chats", 8)
    p.type(title)
    p.until(lambda f: any(l.text == title and l.rect.y > f.find("Open a chat", kind="text").rect.y + 60 for l in f.lines) and not f.has("Juniper"), "only the one looked for")
    p.key("enter")
    p.lack("Search chats")
    p.until(lambda f: len(reading(f)) > 200, "what was said in it", 8)
    p.settle(0.3, 5)
    expect("tool call" not in reading(p.now), f"a tool call is drawn: {reading(p.now)[:300]}")
    expect(not [c for c in p.now.controls if c.role == "field" and c.rect.y > 80 and c.name != "Ask Meta" and c.rect.x < p.now.size[0] - 330], "there's a box to write to it in")
    until_disk(p, lambda: [c["title"] for c in on_disk(p)["chats"]] == [title] and on_disk(p)["reading"]["title"] == title, "the chat open and the one read last")
    main_menu(p, "Copy Transcript for an Issue")
    p.see("Transcript copied", 5)
    head = p.copied()
    expect(re.search(r"^App: +Record$", head, re.M) and re.search(rf"^Chat: +{re.escape(title)}$", head, re.M) and re.search(r"^## User · ", head, re.M), f"the transcript: {head[:500]}")
    expect(on_disk(p)["records"][0]["open"] == ["Home", "Boats"], "the notebook's own tabs changed")
    p.press("=Garden")
    p.show("Beans.")
    p.see(short, kind="text", inside=Rect(200, 40, 900, 40))
    p.quit()
    p.start()
    p.show("Beans.", 10)
    p.settle(0.3, 4)                        # (the tabs take their widths)
    p.press(p.see(short, 10, kind="text", inside=Rect(200, 40, 900, 40)))
    p.until(lambda f: len(reading(f)) > 200, "what was said in it, after a restart", 8)
    p.key("cmd+w")
    until_disk(p, lambda: on_disk(p)["chats"] == [], "its tab closed")


def main_menu(p, item):
    p.press(p.any("=Main menu", "open-menu"))
    box = p.see("Open a Chat…", 4).rect
    for _ in range(6):                       # (in a small window it's longer than there's room for)
        if (c := p.now.find(item)) and c.rect.bottom < p.now.size[1] - 12: break
        p.scroll((box.cx, box.cy + 100), 200)
        p.rest(0.3)
    p.settle(0.4, 4)                         # (what's used comes in above its last rows, and moves them)
    p.press(item)


@check("D-42", "6-235", record=books, s=60)
def links_and_names(p):
    "A tab's Copy Link gives the file its page or chat is in, ⇧⌘L that of the one shown; a chat is renamed from its tab, a notebook with F2"
    bar = lambda: Rect(p.edge, 40, p.now.size[0] - p.edge, 36)
    title = used_now(p)
    p.show("Lamp room")
    p.right(p.see("=Boats", inside=bar()))
    p.see("=Copy Link")
    p.press("=Rename")                      # (a page's isn't renamed there: nothing opens)
    p.lack("Rename chat", 0.5)
    p.key("esc")
    p.right(p.see("=Boats", inside=bar()))
    p.press("=Copy Link")
    p.show("Link copied")
    p.until(lambda f: p.copied().endswith("/pages/Lighthouse/Boats.md"), "the page's file on the clipboard")
    expect(open(p.copied()).read() == "Two of them.", "no such page is there")
    p.key("cmd+shift+l")
    p.until(lambda f: p.copied().endswith("/pages/Lighthouse/Home.md"), "the file of the page shown")
    p.key("f2")
    p.show("Rename")
    p.key("cmd+a")
    p.type("Keepers")
    p.key("enter")
    until_disk(p, lambda: on_disk(p)["records"][0]["name"] == "Keepers", "the notebook's name")
    main_menu(p, "Open a Chat…")
    p.type(title)
    p.until(lambda f: any(l.text == title and l.rect.y > f.find("Open a chat", kind="text").rect.y + 60 for l in f.lines) and not f.has("Juniper"), "the chat")
    p.key("enter")
    p.lack("Search chats")
    p.see(title[:6], inside=bar())
    p.settle(0.3, 4)                        # (the other tabs make room for it)
    p.right(p.see(title[:6], kind="text", inside=bar()))      # (the row of tabs has its words too)
    p.press("=Rename")
    p.show("Rename chat")
    p.key("cmd+a")
    p.type("Clock mended")
    p.key("enter")
    p.see("=Clock mended" if p.now.size[0] > 900 else "Clock", 6, inside=bar())


@check("D-42", record=books)
def exported(p):
    "☰ → Export puts the open notebook, or all of them, in a zip of Markdown"
    import zipfile
    out = p.notes.parent / f"{p.name}-out"
    out.mkdir(exist_ok=True)
    p.quit()
    p.more["BAUDE_SAVE"] = str(out)
    p.start()
    p.show("Lamp room", 10)
    main_menu(p, "Export Notebook…")
    p.show("Export Lighthouse")
    p.press("=Export…")
    p.show("Exported to")
    z = zipfile.ZipFile(out / "Lighthouse.zip")
    expect(z.testzip() is None and "notes/Lighthouse/Work/Plans.md" in z.namelist() and "notes/Lighthouse/Not yet.md" not in z.namelist(), f"in it: {z.namelist()}")
    expect(z.read("notes/Lighthouse/Home.md").decode() == HOME, "a page isn't as it's written")
    main_menu(p, "Export All Notebooks…")
    p.show("Export Notebooks")
    p.key("enter")
    p.until(lambda f: (out / "Notebooks.zip").exists(), "all of them")
    p.rest(0.3)
    expect("notes/Garden/Home.md" in zipfile.ZipFile(out / "Notebooks.zip").namelist(), "a notebook is missing")


@check("D-42", own=True, record=books, s=120)
def names_from_chats(p):
    "The folder of the chat read has names on a page: @ lists its files, # its issues and pull requests. A name in the chat says what it is under the pointer, and To notes begins a line about it; an export takes the chat and the glossary along"
    import subprocess, zipfile
    from checks import signal as signals
    signals.glossary(p.rig)
    p.rig.filing()
    (p.rig.root / "gh.lists").write_text(json.dumps({"issue": [], "pr": [], "all": [
        {"number": 7, "title": "Crash on start", "state": "open", "updated_at": "2026-01-03T00:00:00Z"},
        {"number": 12, "title": "Fix the crash", "state": "closed", "pull_request": {"merged_at": "2026-01-01T00:00:00Z"}, "updated_at": "2026-01-02T00:00:00Z"}]}))
    at, env = p.rig.root / "home/projects/garden", {"PATH": "/usr/bin:/bin", "HOME": str(p.rig.root / "home")}
    subprocess.run(["git", "init", "-q", str(at)], check=True, env=env)
    subprocess.run(["git", "-C", str(at), "remote", "add", "origin", "https://github.com/acme/notes.git"], env=env, capture_output=True)
    h = p.rig.host()
    chat, was = next((i, c) for i, c in h.chats().items() if c.get("title") == signals.CHAT)
    h.ask("input", session=chat, msg={"type": "user", "uuid": str(uuid.uuid4()), "message": {"role": "user", "content": "SAY Ask at the `harbour` first."}})
    p.until(lambda f: (lambda c: c["state"] == "idle" and (c.get("size") or 0) > (was.get("size") or 0))(h.chats()[chat]), "its turn's end", 15)
    p.rest(2 * rigs.longer())
    main_menu(p, "Open a Chat…")
    p.type(signals.CHAT)
    p.until(lambda f: any(l.text == signals.CHAT and l.rect.y > f.find("Open a chat", kind="text").rect.y + 60 for l in f.lines), "the chat", 10)
    p.key("enter")
    p.until(lambda f: len(reading(f)) > 200, "what was said in it", 10)
    p.settle(0.4, 5)
    side = side_box(p).rect.x - 14
    there = Rect(200, 90, side - 200, p.now.size[1] - 90)
    spot = p.until(lambda f: next(((w.rect.cx, w.rect.cy) for l in reversed(f.lines) for w in l.words if "harbour" in w.text and there.holds(w.rect.cx, w.rect.cy)), None), "a name in the chat", 10)
    p.rest(1.5)                                  # (its host's asked for the names as it's opened)
    p.move((spot[0], spot[1] + 60))
    p.move(spot)
    p.see("=To notes", 5)
    p.shot(f"record-chat-card-{getattr(p, 'tag', 'app')}.png")
    p.press("=To notes")
    until_disk(p, lambda: page(p, "Home").endswith("\n- @harbour: "), "a line about it")
    p.settle(0.3, 5)
    p.type("where boats go, see #")
    p.see("#12", 12)
    p.see("Crash on start")
    p.type("start")
    p.gone("#12")
    p.shot(f"record-issues-{getattr(p, 'tag', 'app')}.png")
    p.key("down")
    p.key("enter")
    until_disk(p, lambda: page(p, "Home").endswith("\n- @harbour: where boats go, see #7 "), "the issue put in")
    p.type(f"@{{{signals.CHAT}")
    p.see("1 found", 6)
    p.key("down")
    p.key("enter")
    until_disk(p, lambda: page(p, "Home").endswith(f"see #7 @{{{signals.CHAT}}}"), "the chat's name")
    p.key("cmd+a")
    p.key("right")
    p.key("enter")
    p.type("@quay")
    p.key("esc")
    out = p.notes.parent / f"{p.name}-chats"
    out.mkdir(exist_ok=True)
    p.rest(0.5)
    p.quit()
    p.more["BAUDE_SAVE"] = str(out)
    p.start()
    p.show("Lamp room", 10)
    p.rest(1)
    main_menu(p, "Export Notebook…")
    p.show("Export Lighthouse")
    p.press("Include glossary and chats")
    p.shot(f"record-export-{getattr(p, 'tag', 'app')}.png")
    p.press("=Export…")
    p.show("Exported to", 15)
    z = zipfile.ZipFile(out / "Lighthouse.zip")
    chat = next((n for n in z.namelist() if n.startswith(f"chats/Lighthouse/{signals.CHAT} (")), "")
    expect(chat and "glossary/Lighthouse.md" in z.namelist(), f"in it: {z.namelist()}")
    said, known = z.read(chat).decode(), z.read("glossary/Lighthouse.md").decode()
    expect(said.startswith(f"# {signals.CHAT}\n") and "**You:**" in said and "**Claude:**" in said, f"the chat: {said[:200]}")
    expect("- harbour: " in known and "perhaps" not in known, f"the glossary: {known[:300]}")


@check("D-42", record=books)
def passages_kept(p):
    "A passage picked in a chat read is kept on the notebook's Bookmarks page with ⌘D, its chat a press away, or copied as a link with ⇧⌘C"
    title = used_now(p)
    p.press(p.any("=Main menu", "open-menu"))
    p.press("Open a Chat…")
    p.until(lambda f: f.has("Search chats") and f.has("~/projects/"), "the chats", 8)
    p.type(title)
    p.until(lambda f: any(l.text == title and l.rect.y > f.find("Open a chat", kind="text").rect.y + 60 for l in f.lines) and not f.has("Juniper"), "only the one looked for")
    p.key("enter")
    p.until(lambda f: len(reading(f)) > 200, "what was said in it", 8)
    p.settle(0.3, 5)
    p.key("cmd+d")
    p.show("Select a passage to bookmark first")
    line = max((l for l in p.now.lines if 210 < l.rect.x < 700 and 120 < l.rect.y < p.now.size[1] - 120), key=lambda l: len(l.text))
    p.thrice(line)
    p.key("cmd+d")
    p.show("Bookmarked on Lighthouse's Bookmarks page")
    until_disk(p, lambda: page(p, "Bookmarks").startswith("# Bookmarks\n\n## ") and "\n> " in page(p, "Bookmarks") and f"*From [{title}](chat:" in page(p, "Bookmarks"), "the bookmark")
    p.key("cmd+shift+c")
    p.show("Citation link copied")
    expect("](baude-chat:" in p.copied(), f"copied: {p.copied()[:200]}")
    p.key("cmd+f")
    p.type("clock")
    p.until(lambda f: any(re.search(r"\d+ of \d+", l.text) for l in f.lines), "how many times it says that")
    p.key("esc")
    p.press("=Bookmarks", inside=Rect(0, 60, 240, 500))
    p.show(f"From {title}")
    p.settle(0.2, 3)
    p.shot(f"record-bookmarks-{getattr(p, 'tag', 'app')}.png")
    p.press(f"From {title}")
    p.until(lambda f: len(reading(f)) > 200, "the chat it's from", 8)


@check("D-42", record=books)
def settings_in_record(p):
    "Settings has Record's own rows: its text's width, its version, Check Spelling, the backup's, and the exports with their sizes; each is kept. A newer build says so once"
    p.quit()
    stamp = p.notes / "stamp"
    stamp.write_text("0123456789abcdef 1795270980\n12\n")
    p.more["BAUDE_BUILD_STAMP"] = str(stamp)
    p.start()
    p.show("Lamp room", 10)
    until_disk(p, lambda: on_disk(p).get("build", "").startswith("0123456"), "the build that ran")
    p.quit()
    (p.notes / "stamp").write_text("fedcba9fff 1795270981\n15\n")
    p.start()
    p.show("Record updated: 3 new commits", 10)
    p.key("cmd+,")
    p.see("=General", 5)
    p.press("=General")
    was = on_disk(p).get("full_width")
    p.press("Full-width text")
    until_disk(p, lambda: on_disk(p).get("full_width") != was, "its width")
    at = p.see("Full-width text").rect
    down_to(p, "Check Spelling", at)
    p.press("Check Spelling")
    until_disk(p, lambda: on_disk(p).get("spell_check") is False, "no spelling")
    p.settle(0.2, 3)
    p.shot(f"record-settings-{getattr(p, 'tag', 'app')}.png")
    down_to(p, "Not a git checkout following a branch: nothing to update from", at)
    down_to(p, "Version fedcba9", at)
    down_to(p, "21 November 2026, ", at)
    down_to(p, "Include glossary and chats in backup", at)
    p.press("Include glossary and chats in backup")
    until_disk(p, lambda: on_disk(p).get("backup_all") is True, "what the backup has")
    down_to(p, "Export All Notebooks…", at)
    p.show("Export Notebook…")
    p.show("Export All Notebooks…")
    down_to(p, "Ongoing Feedback", at)
    size = r"(\d+ bytes|\d+(\.\d)? KB)"
    p.until(lambda f: sum(bool(re.fullmatch(f"{size}, or {size} with glossary and chats", l.text)) for l in f.lines) == 2, "how big each would be")
    p.shot(f"record-settings-end-{getattr(p, 'tag', 'app')}.png")
    p.press("=Ongoing Feedback")
    p.gone("=General")
    p.see("Nothing ongoing", 5)


@check("P460-3", record=books, own=True, s=120)
def access_in_record(p):
    "Settings' Access in Record gives somebody a level on a host, and Dependencies says what its programs are"
    from operators import Together
    size = tuple(p.now.size)
    p.kill()
    t = Together(p.rig).__enter__()
    a = t.app("Ada")
    p.which = a["host"]
    p.more.update(a["env"])
    p.start(size)
    p.show("Lamp room", 15)
    p.key("cmd+,")
    p.press(p.see("=Access", 5, role="button"))
    p.show("Ada (you)", 10)
    p.press(p.see("Their level on Workshop: Baude Read", 5))
    p.press(p.until(lambda f: (a := f.find("=No Access", kind="text", last=True)) and next((l for l in f.lines if l.text == "Baude Write" and abs(l.rect.x - a.rect.x) < 2 and l.rect.y > a.rect.y), None), "Baude Write in the list", 3))
    p.show("Sam could:", 5)
    p.settle(0.2, 3)
    p.shot(f"record-access-{'light' if p.light else 'dark'}.png")
    p.press("=Apply")
    p.lack("Sam could:", 5)
    p.see("Their level on Workshop: Baude Write", 5)
    p.press(p.see("=Dependencies", 5, role="button"))
    p.show("Providers", 10)
    p.show("Claude Code", 5)
    p.settle(0.2, 3)
    p.shot(f"record-dependencies-{'light' if p.light else 'dark'}.png")
    p.key("esc")
    p.gone("=Providers")
    p.kill()
    t.__exit__()


def down_to(p, name, at):
    """Settings rolled down till a row's seen."""
    for _ in range(12):
        try: return p.show(name, 0.5)
        except Wrong: p.scroll((at.x + 40, 400), 200)


def side_box(p):
    """Meta's box, in the right column."""
    return p.until(lambda f: max((c for c in f.controls if c.role == "field" and c.rect.x > 440 and c.rect.y > 300), key=lambda c: c.rect.y, default=None), "Meta's box")


def ask_meta(p, words):
    p.press(side_box(p))
    for i, line in enumerate(words.split("\n")):             # (shift: a list would go on by itself)
        if i: p.key("shift+enter")
        p.type(line)
    p.key("cmd+enter")


@check("6-241", "6-242", record=books, s=90)
def meta_in_record(p):
    "Meta beside the notes knows the notebook that's open, and changes its pages at once: the turn's changes marked in the list, kept or undone as one"
    ask_meta(p, 'Tidy up\nAPP add_page {"page": "Log", "text": "Day one."}\nAPP move_pages {"pages": ["Boats"], "under": "Work"}\nAPP delete_page {"page": "Doors"}')
    p.see("Added Log · Moved", 20)                  # (as much of it as there is room for)
    p.lack("<notebook")
    until_disk(p, lambda: on_disk(p)["records"][0]["open"] == ["Home", "Work:Boats"], "the tab of the page that moved")
    until_disk(p, lambda: page(p, "Log") == "Day one." and page(p, "Work:Boats") == "Two of them." and page(p, "Work:Plans:Doors") is None, "what it did")
    expect("[[Work:Boats]]" in page(p, "Home"), "the link to a page it moved")
    p.show("Boats", inside=Rect(200, 40, 500, 40))
    p.shot(f"record-meta-changes-{getattr(p, 'tag', 'app')}.png")
    # (what it took away is there to read, as it was, till then)
    p.press("=Doors", inside=Rect(0, 60, 240, 500))
    p.show("Green.")
    p.see("Doors (deleted)" if p.now.size[0] > 900 else "Doors (")
    p.shot(f"record-meta-gone-{getattr(p, 'tag', 'app')}.png")
    p.press("=Undo", role="button")
    p.see("Undone.")
    p.lack("Doors (", inside=Rect(200, 40, p.now.size[0] - 200, 40))
    until_disk(p, lambda: page(p, "Log") is None and page(p, "Boats") == "Two of them." and page(p, "Work:Plans:Doors") == "Green." and page(p, "Home") == HOME, "all of it back")


@check("1-10", "1-11", record=lambda: {"records": [], "notes": "markdown", "meta": {"messages": []}}, s=120)
def meta_from_nothing(p):
    "With no notebook at all Meta makes one with pages in it, and moves them to another as one change; it's one conversation whichever is open"
    p.see("Make a Notebook", 10)
    ask_meta(p, 'Make one\nAPP add_notebook {"name": "Samples"}\nAPP add_page {"notebook": "Samples", "page": "First", "text": "One."}\nAPP add_page {"notebook": "Samples", "page": "Second", "text": "Two."}')
    until_disk(p, lambda: [r["name"] for r in on_disk(p)["records"]] == ["Samples"] and page(p, "First") == "One." and page(p, "Second") == "Two.", "a notebook with two pages", 25)
    p.see("=Samples", inside=Rect(0, 60, 240, p.now.size[1]))
    ask_meta(p, 'And move them\nAPP add_notebook {"name": "Store"}\nAPP move_pages {"pages": ["First", "Second"], "from_notebook": "Samples", "to_notebook": "Store"}')
    named = lambda: {r["name"]: r["pages"] for r in on_disk(p)["records"]}
    until_disk(p, lambda: named().get("Store", {}).get("First") == "One." and "First" not in named()["Samples"] and "Second" not in named()["Samples"], "the pages in the other", 25)
    p.shot(f"record-from-nothing-{getattr(p, 'tag', 'app')}.png")
    p.press("=Store", inside=Rect(0, 60, 240, p.now.size[1]))
    p.see("And move them", kind="text")      # (its end is what's in sight: the first message is further up)
    p.scroll((p.now.size[0] - 100, 300), -5000)
    p.see("Make one", kind="text")
    p.press("=Undo", role="button")
    until_disk(p, lambda: "Store" not in named() and named()["Samples"].get("First") == "One." and named()["Samples"].get("Second") == "Two.", "both pages back")


@check("6-241", record=books, s=90)
def meta_proposes(p):
    "A change Meta proposes waits on its page, red and green, with a tick and a cross; Tab in it takes it, Escape leaves it, and nothing's written till then"
    ask_meta(p, 'Fix it\nAPP propose_edit {"page": "Home", "old_text": "once a minute", "new_text": "twice a minute"}\nAPP propose_edit {"page": "Boats", "old_text": "Two", "new_text": "Three"}')
    p.see("2 edits pending", 20)
    p.see("twice a minute", kind="text")
    expect(page(p, "Home") == HOME, "the page was written in before the change was accepted")
    p.shot(f"record-proposed-{getattr(p, 'tag', 'app')}.png")
    p.press("=Next edit", role="button")
    p.until(lambda f: f.field and f.field.rect.h > 200, "the page with the keys")
    p.key("tab")
    until_disk(p, lambda: "twice a minute" in page(p, "Home"), "the change it accepted")
    p.see("1 edit pending")
    p.key("cmd+z")
    until_disk(p, lambda: page(p, "Home") == HOME, "the change taken back with ⌘Z")
    p.press("=Next edit", role="button")
    p.show("Three")
    p.key("esc")
    p.gone("1 edit pending")
    expect(page(p, "Boats") == "Two of them.", "a change that was rejected was written")


@check(record=books)
def proposed_in_place(p):
    "A phrase changed is struck where it is, with what replaces it green after it in the line and the tick and cross there; the rest of the line and the lines under it are as they were"
    ask_meta(p, 'Fix it\nAPP propose_edit {"page": "Home", "old_text": "once a minute", "new_text": "twice a minute"}\nAPP propose_edit {"page": "Home", "old_text": "not steel", "new_text": "never steel"}')
    p.see("2 edits pending", 20)
    paper = Rect(200, 60, side_box(p).rect.x - 210, 600)
    ticks = [c for c in p.now.controls if any("Accept (Tab)" in tidy(x or "") for x in (c.name, c.value)) and paper.holds(c.rect.cx, c.rect.cy)]
    # (in a narrow page a line's folded, and the tick's where what replaces it ends)
    ends = lambda w: max((l.rect for l in p.now.lines if w in l.text and paper.holds(l.rect.cx, l.rect.cy)), key=lambda r: r.y)
    line, item = (word(p, "lamp turns"), word(p, "brass")) if p.now.size[0] > 900 else (ends("minute"), ends("steel"))
    expect(len(ticks) == 2, f"{len(ticks)} ticks")
    ticks.sort(key=lambda x: x.rect.y)
    expect(abs(ticks[0].rect.y + ticks[0].rect.h / 2 - line.y - line.h / 2) < 3, f"the tick at {ticks[0].rect} isn't on the phrase's line {line}")
    expect(abs(ticks[1].rect.y + ticks[1].rect.h / 2 - item.y - item.h / 2) < 3, f"the tick at {ticks[1].rect} isn't on the item's line {item}")
    p.shot(f"record-phrase-{getattr(p, 'tag', 'app')}.png")
    p.press(ticks[1])
    until_disk(p, lambda: "- brass, never steel" in page(p, "Home"), "the item's change")
    expect("once a minute" in page(p, "Home"), "the other was taken too")
    p.press("=Reject (Esc)", inside=paper)
    p.gone("edit pending")
    expect("once a minute" in page(p, "Home"), "a change that was rejected was written")


@check(record=books, s=90)
def edits_keep_their_page(p):
    "A page renamed keeps the changes that wait on it; one that's deleted rejects them, and Meta's cards say so"
    ask_meta(p, 'Fix them\nAPP propose_edit {"page": "Boats", "old_text": "Two", "new_text": "Three"}\nAPP propose_edit {"page": "Work:Plans:Doors", "old_text": "Green", "new_text": "Blue"}')
    p.see("2 edits pending", 20)
    p.press("=Boats", inside=Rect(0, 60, 240, 400))
    p.show("Three")
    p.key("cmd+up")
    p.key("up")
    p.key("cmd+a")
    p.type("Ships")
    p.key("enter")
    until_disk(p, lambda: page(p, "Ships") == "Two of them." and page(p, "Boats") is None, "the page's new name")
    p.see("2 edits pending")
    p.press("=Doors", inside=Rect(0, 60, 240, 500))
    p.right(p.see("=Doors", kind="text", inside=Rect(0, 60, 240, 500)))
    p.press("Delete")
    p.settle(0.3, 4)
    p.press("=Delete", role="button")
    until_disk(p, lambda: page(p, "Work:Plans:Doors") is None, "the page deleted")
    p.see("1 edit pending")
    p.shot(f"record-edits-moved-{getattr(p, 'tag', 'app')}.png")
    p.press("=Next edit", role="button")
    p.until(lambda f: f.field and f.field.rect.h > 200, "the page with the keys")
    p.key("tab")
    until_disk(p, lambda: page(p, "Ships") == "Three of them.", "the change, on the page by its new name")


@check("6-241", record=books, s=90)
def forms_in_record(p):
    "Meta brings up a form for a page or a notebook, filled with what it knows; it can't be added while its name's missing or taken, and only the person submits it"
    ask_meta(p, 'Help me make a page\nAPP open_form {"form": "new_page", "values": {"under": "Work", "text": "Oil it."}}')
    fields = lambda f: [c for c in f.controls if c.role == "field" and c.rect.x > side_box(p).rect.x - 40 and c.rect.y < side_box(p).rect.y - 20]
    p.until(lambda f: len(fields(f)) == 2, "the form's two boxes", 20)
    p.settle(0.3, 5)
    p.shot(f"record-form-{getattr(p, 'tag', 'app')}.png")
    was = on_disk(p)["records"]
    p.press(min(fields(p.now), key=lambda c: c.rect.y))
    p.type("Plans")
    p.see("There's a page Work:Plans already")
    p.key("enter")
    p.rest(0.4)
    expect(on_disk(p)["records"] == was, "a page was made with a name that's taken")
    p.type(" for spring")
    p.lack("There's a page")
    p.key("enter")
    until_disk(p, lambda: page(p, "Work:Plans for spring") == "Oil it.", "the page it makes")
    p.see("Plans for spring", inside=Rect(200, 40, p.now.size[0] - 200, 40))
    p.see("Done: Made")                          # (its call's card, as much of it as there is room for)
    ask_meta(p, 'And a notebook\nAPP open_form {"form": "new_notebook", "values": {"name": "Tides"}}')
    p.until(lambda f: len(fields(f)) == 1, "the form's box", 20)
    p.settle(0.3, 5)
    p.press("=Create", role="button")
    until_disk(p, lambda: on_disk(p)["records"][0]["name"] == "Tides", "the notebook it makes")
    p.see("=Tides", inside=Rect(0, 60, 240, p.now.size[1]))


MANY = """## Oil and wicks
The keeper trims **every wick** at dusk, and once more before the watch is changed.

| Part | Kept |
|---|---|
| Lens | dusted weekly |

- brass, not steel
"""


def many_kinds():
    b = books()
    b["records"][0]["pages"]["Home"] = MANY
    return b


def ticks(p):
    """The ticks and crosses on the page, each with what it says, from the top down."""
    side = p.now.size[0] - 330
    return sorted(((c.rect, tidy(c.name or c.value or "")) for c in p.now.controls if 200 < c.rect.x < side and re.search(r"Accept|Reject", f"{c.name} {c.value}")), key=lambda x: (x[0].y, x[0].x))


@check("2-84", "7-69", "1-7", record=many_kinds, s=120)
def edits_everywhere(p):
    "Changes proposed to a heading, a bold word, a table's cell and an item each have their tick and cross there, still after the page has a new name and words are typed over them; accepted and rejected, no colour's left"
    one = lambda old, new: "APP propose_edit " + json.dumps({"page": "Home" if p.now.size[0] else "", "old_text": old, "new_text": new})
    ask_meta(p, "Tidy it\n" + "\n".join([one("Oil and wicks", "Oil, wicks and lamps"), one("**every wick**", "**each wick**"), one("dusted weekly", "dusted daily"), one("not steel", "never steel")]))
    p.see("4 edits pending", 25)
    p.until(lambda f: len([t for t in ticks(p) if "Accept" in t[1]]) == 4, "four ticks", 6)
    p.settle(0.3, 5)
    p.shot(f"record-edits-everywhere-{getattr(p, 'tag', 'app')}.png")
    crosses = [t for t in ticks(p) if "Reject" in t[1]]
    expect(len(crosses) == 4, f"{len(crosses)} crosses")
    for a, b in zip(ticks(p)[::2], ticks(p)[1::2]):
        expect(abs(a[0].y - b[0].y) < 1 and abs(a[0].h - b[0].h) < 1 and abs(b[0].x - a[0].x - a[0].w) < 2, f"a tick and its cross aren't side by side: {a} {b}")
    # what's typed above them moves none of them off its passage
    p.press(word(p, "keeper"))
    p.key("cmd+left")
    p.type("At noon too. ")
    until_disk(p, lambda: "At noon too. The keeper" in page(p, "Home"), "what's typed")
    expect(len([t for t in ticks(p) if "Accept" in t[1]]) == 4, "a tick went as words were typed")
    # (each one that's decided takes its place in the page away from the rest)
    def pick(says, n):
        p.settle(0.3, 5)
        at = [t for t in ticks(p) if says in t[1]][n][0]
        p.press(next(c for c in p.now.controls if c.rect == at))
    accept = lambda n: pick("Accept", n)
    accept(3)
    until_disk(p, lambda: "- brass, never steel" in page(p, "Home"), "the item's")
    p.see("3 edits pending")
    accept(2)
    until_disk(p, lambda: "| Lens | dusted daily |" in page(p, "Home"), "the cell's")
    p.see("2 edits pending")
    pick("Reject", 1)
    p.see("1 edit pending")
    accept(0)
    until_disk(p, lambda: page(p, "Home").startswith("## Oil, wicks and lamps\nAt noon too. The keeper trims **every wick** at dusk"), "the heading's, and the bold word as it was")
    p.gone("edit pending")
    p.lack("each wick", inside=Rect(200, 60, side_box(p).rect.x - 210, 600))
    expect(not ticks(p), "a tick's left")
    p.shot(f"record-edits-decided-{getattr(p, 'tag', 'app')}.png")


@check("1-4", "1-8", record=books, s=90)
def answers_tall(p):
    "A change's tick and cross are square, together, and exactly as tall as its green words, at two sizes of text; in the conversation it's a card of its page's name with the old words and the new, a tick and a cross"
    ask_meta(p, 'Fix it\nAPP propose_edit {"page": "Home", "old_text": "once a minute", "new_text": "twice a minute"}')
    p.see("1 edit pending", 20)
    green = lambda c: c[1] > c[0] + 6 and c[1] > c[2] + 3
    for size in ("as it was", "larger"):
        if size == "larger":
            p.press(word(p, "brass"))
            for _ in range(3): p.key("cmd+=")
        p.settle(0.4, 5)
        a, b = [t[0] for t in ticks(p)]
        get = p.pixels()
        expect(a.y == b.y and a.h == b.h and abs(a.w - a.h) < 1 and abs(b.w - b.h) < 1 and abs(b.x - a.right) < 1, f"{size}: a tick {a} and a cross {b}")
        # (the green's own column just before the tick, where no letter is)
        x = next((a.x - d / 2 for d in range(2, 30) if all(green(get(a.x - d / 2, a.cy + e)) for e in (-6, -3, 0, 3, 6))), None)
        expect(x is not None, f"{size}: no green before the tick {a}")
        top, end = a.cy, a.cy
        while green(get(x, top - 0.5)): top -= 0.5
        while green(get(x, end + 0.5)): end += 0.5
        expect(abs(top - a.y) <= 0.5 and abs(end + 0.5 - a.bottom) <= 0.5, f"{size}: the green is {top}–{end + 0.5}, the tick {a.y}–{a.bottom}")
        for r in (a, b):
            expect(all(max(abs(m - n) for m, n in zip(get(cx, cy), get(r.x + 2, r.cy))) < 12 for cx in (r.x + 0.75, r.right - 0.75) for cy in (r.y + 0.75, r.bottom - 0.75)), f"{size}: its corners are round: {r}")
    p.key("cmd+0")
    side = Rect(side_box(p).rect.x - 20, 60, 400, p.now.size[1])
    p.see("Propose edit", inside=side)
    marks = [c for c in p.now.controls if side.holds(c.rect.cx, c.rect.cy) and re.search(r"Accept|Reject", f"{c.name} {c.value}")]
    name = p.see("=Home", kind="text", inside=side).rect
    expect(len(marks) == 2 and all(abs(m.rect.cy - name.cy) < 3 for m in marks), f"the card's marks {marks}, its page's name {name}")
    expect(not p.now.has("=Input", side), "it's shown as a call")
    p.see("twice a minute", kind="text", inside=side)


@check(record=books)
def asked_in_record(p):
    "Enter in Delete's question deletes nothing; the notebook's name says how it's renamed; Restart and a note of feedback say the app is Record, and which notebook"
    p.right(p.see("=Garden", kind="text"))
    p.press("Delete")
    p.see("Delete Garden?")
    p.settle(0.3, 5)
    p.key("enter")
    p.gone("Delete Garden?")
    p.settle(0.4, 4)
    expect(len(on_disk(p)["records"]) == 2 and p.now.has("Garden"), "Enter deleted the notebook")
    p.move(p.see("=Garden", kind="text", inside=Rect(250, 0, 600, 50)))
    p.show("Rename: right-click the notebook in the sidebar, or F2")
    p.key("cmd+.")
    p.see("click to mark regions", 8)
    p.type("The lamp is dim")
    p.press("=Save", role="button")
    sent = lambda: "".join(f.read_text(errors="replace") for f in (p.rig.root / "apps" / p.name).rglob("wire"))
    until_disk(p, lambda: "app: Record in Blood" in sent() and "notebook: Garden" in sent() and "session: Home" not in sent(), "the note, as it's sent", 10)


@check(record=books, ways=(DARK,))
def suite_dialogs(p):
    "Mesh and Changelog in Record's menu open their dialogs, Escape closes them"
    main_menu(p, "Mesh")
    p.see("Daemon", 8)
    p.see("Attic")
    p.key("esc")
    p.gone("Attic")
    main_menu(p, "Changelog")
    p.see("=Changelog", 8)
    p.key("esc")
    p.gone("=Changelog")


@check("1-2", record=books)
def links_accent(p):
    "A page's link has the accent's colour, another as soon as that's picked; one to an empty page stays grey"
    ink = lambda w: max((p_ for r in [word(p, w)] for get in [p.pixels()] for i in range(int(r.w * 2)) for j in range(int(r.h * 2)) for p_ in [get(r.x + i / 2, r.y + j / 2)]), key=lambda c: max(c) - min(c))
    p.settle(0.3, 5)
    blue, grey = ink("Plans"), ink("Not yet")
    expect(max(blue) - min(blue) > 60 and blue[2] == max(blue), f"a link isn't the accent's: {blue}")
    expect(max(grey) - min(grey) < 30, f"a link to an empty page isn't grey: {grey}")
    p.key("cmd+,")
    p.press("=General")
    p.press("Accent Colour: System")
    p.press("=Orange")
    p.see("Accent Colour: Orange", 3)
    p.key("esc")
    p.gone("=General")
    p.settle(0.4, 5)
    now = ink("Plans")
    expect(now[0] == max(now) and now[0] - now[2] > 60, f"the link isn't orange: {now}")
    expect(max(ink("Not yet")) - min(ink("Not yet")) < 30, "the empty page's link took it too")


@check("1-3", "1-6", record=books, s=120)
def edits_revised(p):
    "A change that waits is there again after a restart; Meta changes its words without a second one over them, writing goes on elsewhere, and withdrawn it's gone; accepted, one Undo takes it back"
    ask_meta(p, 'Fix it\nAPP propose_edit {"page": "Home", "old_text": "once a minute", "new_text": "twice a minute"}')
    p.see("1 edit pending", 20)
    p.again()
    p.see("1 edit pending", 10)
    p.see("twice a minute", kind="text")
    expect(page(p, "Home") == HOME, "the page was written in")
    ask_meta(p, 'Make it thrice\nAPP propose_edit {"page": "Home", "old_text": "twice a minute", "new_text": "thrice a minute"}')
    p.see("thrice", 20, kind="text", inside=Rect(200, 60, side_box(p).rect.x - 210, 600))
    p.see("1 edit pending")
    p.press(word(p, "brass"))
    p.key("cmd+right")
    p.type("!")
    until_disk(p, lambda: "not steel!" in page(p, "Home"), "what's typed while it waits")
    p.see("1 edit pending")
    p.press("=Next edit", role="button")
    p.until(lambda f: f.field and f.field.rect.h > 200, "the page with the keys")
    p.key("tab")
    until_disk(p, lambda: "thrice a minute" in page(p, "Home"), "the change")
    p.key("cmd+z")
    until_disk(p, lambda: "once a minute" in page(p, "Home"), "it taken back")


@check("2-87", "2-88", record=books, s=90)
def marked_by_meta(p):
    "A page Meta deleted is still there to open, all of it red and struck, till that's kept or undone; undone, it's as it was"
    ask_meta(p, 'Tidy\nAPP delete_page {"page": "Boats"}\nAPP add_page {"page": "Log", "text": "Day one."}')
    p.see("Deleted", 20)
    until_disk(p, lambda: page(p, "Log") == "Day one.", "the page added")
    p.press("=Boats", inside=Rect(0, 60, 240, 500))
    p.show("Two of them.", 6)
    p.settle(0.3, 5)
    p.shot(f"record-deleted-{getattr(p, 'tag', 'app')}.png")
    p.press("=Log", inside=Rect(0, 60, 240, 500))
    p.show("Day one.", 6)
    p.shot(f"record-added-{getattr(p, 'tag', 'app')}.png")
    p.press("=Undo", role="button")
    p.see("Undone.")
    until_disk(p, lambda: page(p, "Boats") == "Two of them." and page(p, "Log") is None, "both as they were")


@check("5-80", record=books)
def drawer_folds(p):
    "Notebooks and Bots are two tabs of one drawer: its head doesn't move between them, folded it stays so over a restart, and a tab pressed unfolds it"
    head = lambda: p.need("=Notebooks", kind="text", inside=Rect(0, 60, 240, p.now.size[1])).rect
    p.see("=Garden")
    was = head()
    p.press("=Bots", inside=Rect(0, 60, 240, p.now.size[1]))
    p.gone("=Garden")
    p.settle(0.2, 4)
    expect(abs(head().y - was.y) < 0.6 and abs(head().x - was.x) < 0.6, f"the head moved from {was} to {head()}")
    p.press("=Notebooks", kind="text", inside=Rect(0, 60, 240, p.now.size[1]))
    p.see("=Garden")
    p.press((was.x - 14, was.cy))
    p.gone("=Garden")
    until_disk(p, lambda: True, "")
    p.again()
    p.see("=Notebooks", 10)
    p.lack("=Garden")
    p.press("=Notebooks", kind="text", inside=Rect(0, 60, 240, p.now.size[1]))
    p.see("=Garden")


@check(record=books, ways=(DARK,))
def page_zoomed(p):
    "⌘+ makes a page's text larger, a press still lands where it's meant, and ⌘0 puts it back"
    before = p.need("cleaned on Mondays", kind="text").rect
    p.key("cmd+="); p.key("cmd+="); p.key("cmd+=")
    p.until(lambda f: (l := f.find("cleaned on Mondays", kind="text")) and l.rect.h > before.h * 1.15, "larger text")
    p.press("Mondays", kind="text")
    p.key("cmd+right")
    p.type(" now")
    until_disk(p, lambda: "*cleaned* on Mondays now" in page(p, "Home"), "what was typed, where it was pressed")
    p.key("cmd+0")
    p.until(lambda f: (l := f.find("Mondays now", kind="text")) and abs(l.rect.h - before.h) < 1, "the size it was")


@check(record=books)
def bots_notebook_asked(p):
    "Baude's Open in Record of a Bot's memory opens that Bot's notebook here, with the Bots listed beside it"
    ask_for(p, {"notebook": f"bot:{p.rig.ids['juniper']}", "host": "here"})
    p.see("=Juniper", 8, inside=Rect(200, 30, p.now.size[0], 50))


@check("6-13", record=books)
def names_of_notes(p):
    "⌘K finds a page of any notebook, and a notebook, and opens it where it is"
    p.show("Lamp room")
    p.key("cmd+k")
    p.see("out of", 6)
    p.type("garden/home")
    p.see("=Garden/Home")
    p.key("enter")
    p.gone("out of")
    p.show("Beans.", 8)
    p.key("cmd+k")
    p.see("out of", 6)
    p.type("lighthouse")
    p.see("6 pages")
    p.shot(f"record-names-{getattr(p, 'tag', 'app')}.png")
    p.press("=Lighthouse", inside=Rect(20, 40, p.now.size[0] - 40, 500))
    p.show("Lamp room", 8)


@check("7-65", "6-236", record=books)
def bots_beside(p):
    "The Bots are the drawer's other list, each with its picture under the one that started it, and one pressed opens its memory; the drawer's head stays where it is"
    head = p.see("=Notebooks").rect
    p.press("=Bots", inside=Rect(0, 300, 260, 600))
    p.see("=Juniper", inside=Rect(0, head.y, 260, 400))
    p.gone("=Garden", inside=Rect(0, head.y, 260, 400))
    expect(p.see("=Notebooks").rect == head, "the drawer's head moved")
    p.shot(f"record-bots-{getattr(p, 'tag', 'app')}.png")
    p.press("=Juniper", inside=Rect(0, head.y, 260, 400))
    p.see("=Juniper", 8, inside=Rect(200, 30, p.now.size[0], 50))
    p.press("=Notebooks")
    p.see("=Garden")


@check("2-85", record=books)
def plus_and_at(p):
    "+ on a page lists its own pages first, then the notebook's, and puts a link in; +Name with a space makes one; @ lists everything that has a name, and one pressed opens it"
    p.press("=Work", inside=Rect(0, 60, 240, 400))
    p.see("All work, see", 6)
    p.key("cmd+down")
    p.type("+")
    p.see("4 pages")
    p.shot(f"record-plus-{getattr(p, 'tag', 'app')}.png")
    p.type("boa")
    p.see("1 page")
    p.key("tab")
    until_disk(p, lambda: page(p, "Work").endswith("[[Boats]]"), "the link")
    p.type(" +Tides and @garden/ho")
    row = p.see("=Garden/Home")
    sign = p.until(lambda f: min((l for l in f.texts if l.text.startswith("@garden")), key=lambda l: l.rect.y, default=None), "what's typed, as a name", 3)
    row = p.see("=Garden/Home")
    paper = text(p).rect
    expect(abs(row.rect.x - sign.rect.x) < 30 or sign.rect.x > row.rect.x and paper.right - row.rect.right < 40, f"the list, {row.rect}, isn't at what's typed, {sign.rect}, nor back from the page's end, {paper}")
    until_disk(p, lambda: "[[Boats]] [[+Tides]] and" in page(p, "Work"), "the link to a new page")
    p.key("enter")
    until_disk(p, lambda: page(p, "Work").endswith("and @Garden/Home"), "the name")
    p.type(" so\n+\n1 +2 is")
    until_disk(p, lambda: page(p, "Work").endswith(" so\n+\n1 +2 is"), "a plain +, and a sum")
    p.press(word(p, "Garden/Home"))
    p.show("Beans.", 6)


@check("1-12", "5-77", own=True, record=books, s=90)
def anothers_notebooks(p):
    "Another machine's notebooks, picked beside the left bar's button, are read and written: what's typed is in its file at once and none of it among one's own; a line changed there meanwhile comes in under the caret, which stays, as does what can be undone. The host's menu puts it out of use and back"
    at = p.rig.root / ("attic/home/Library/Application Support/Record" if sys.platform == "darwin" else "attic/data/record")
    at.mkdir(parents=True, exist_ok=True)
    theirs = {"records": [{"id": "cccccccccccc", "name": "Loft", "pages": {"Home": "# Up here\n\nSee [[Trunks]].\n", "Trunks": "Three of them.\n\nBrass.\n\nLast."}, "messages": []}], "open": "cccccccccccc"}
    (at / "records.json").write_text(json.dumps(theirs))
    there = lambda: json.loads((at / "records.json").read_text())["records"]
    trunks = lambda: next(r for r in there() if r["id"] == "cccccccccccc")["pages"].get("Trunks")
    was = on_disk(p)
    p.rig.link("far", "slow")
    p.press("=local")
    p.press("=Attic")
    p.see("=Loft", 10)
    p.show("Up here", 8)
    p.gone("=Lighthouse")
    p.press("=Trunks", inside=Rect(0, 40, 240, 400))
    p.show("Three of them.")
    p.press("Three of them.")
    p.key("cmd+right")
    p.type(" Four")
    until_disk(p, lambda: trunks() == "Three of them. Four\n\nBrass.\n\nLast.", "what's typed, on the other machine")
    p.rig.link("far", "ok")
    p.rest(1)
    now = json.loads((at / "records.json").read_text())
    next(r for r in now["records"] if r["id"] == "cccccccccccc")["pages"]["Trunks"] = "Three of them. Four\n\nBrass and tin.\n\nLast."
    (at / "records.json").write_text(json.dumps(now))
    p.see("Brass and tin.", 26, kind="text")
    p.type("teen")
    until_disk(p, lambda: trunks() == "Three of them. Fourteen\n\nBrass and tin.\n\nLast.", "both changes")
    p.key("cmd+z")
    p.key("cmd+z")
    until_disk(p, lambda: trunks() in ("Three of them.\n\nBrass and tin.\n\nLast.", "Three of them. \n\nBrass and tin.\n\nLast."), "what was typed before their change, undone")
    p.shot(f"record-attic-{getattr(p, 'tag', 'app')}.png")
    p.key("cmd+n")
    p.see("=Create", 4)
    p.type("Rafters")
    p.key("enter")
    until_disk(p, lambda: any(r["name"] == "Rafters" for r in there()), "a notebook made there")
    expect([r["name"] for r in on_disk(p)["records"]] == [r["name"] for r in was["records"]], "ours aren't what they were")
    until_disk(p, lambda: "unsent" not in on_disk(p), "nothing of it kept here")
    p.press("=Attic", inside=Rect(0, 0, 400, 40), button=1)
    p.press("=Deactivate")
    p.show("Attic is deactivated", 5)
    p.rest(6)                      # (the toast that says so too is gone: what's left is the note over the list)
    note = p.see("Attic is deactivated", 3, inside=Rect(0, 40, 240, 120), kind="text").rect
    expect(note.y < p.see("=Pages", kind="text").rect.y, "the note isn't over the list")
    p.shot(f"record-attic-off-{getattr(p, 'tag', 'app')}.png")
    p.press("=Attic", inside=Rect(0, 0, 400, 40), button=1)
    p.press("=Activate")
    p.see("=Loft", 25)
    p.press("=Attic", inside=Rect(0, 0, 400, 40))
    p.press("=local")
    p.show("Lamp room", 8)
    p.see("=Boats")


@check("5-77", ways=(DARK,), own=True, record=books, s=60)
def overlapping_edits(p):
    "The same words changed in two places at once: neither is written over, it's said, and the other's is on the page under yours to accept or reject; the page is sent once that's done"
    docs = shared_there(p)
    docs.mkdir(parents=True, exist_ok=True)
    (docs / "Tides.md").write_text("High at 10:00\n")
    p.press("=local")
    p.press("=Attic")
    p.press(p.see("=Shared", 10))
    p.press("=Tides", inside=Rect(0, 40, 240, 400))
    p.press(p.see("High at 10:00", kind="text"))
    p.key("cmd+right")
    p.type("!")
    until_disk(p, lambda: (docs / "Tides.md").read_text() == "High at 10:00!\n", "the first letter, in place")
    p.key("backspace")
    until_disk(p, lambda: (docs / "Tides.md").read_text() == "High at 10:00\n", "and gone")
    (docs / "Tides.md").write_text("High at 10:30\n")
    p.key("cmd+right")
    p.type(" sharp")
    p.show("Someone else changed Tides. The edits overlap.", 8)
    p.see("High at 10:30", 4, kind="text")
    p.see("High at 10:00 sharp", kind="text")
    p.shot("record-overlap.png")
    expect((docs / "Tides.md").read_text() == "High at 10:30\n", "theirs was written over")
    until_disk(p, lambda: "unsent" in on_disk(p), "what isn't there, kept here")
    p.press(p.need("Reject Attic's edit (Esc)"))
    until_disk(p, lambda: (docs / "Tides.md").read_text() == "High at 10:00 sharp\n", "ours, once theirs was rejected")
    until_disk(p, lambda: "unsent" not in on_disk(p), "nothing waits")
    p.gone("High at 10:30", kind="text")
    # Once more, and theirs is taken.
    (docs / "Tides.md").write_text("High at 11:15\n")
    p.key("cmd+right")
    p.type(" or so")
    p.see("High at 11:15", 12, kind="text")
    p.see("High at 10:00 sharp or so", kind="text")
    p.press(p.need("Accept Attic's edit (Tab)"))
    until_disk(p, lambda: (docs / "Tides.md").read_text() == "High at 11:15\n" and "unsent" not in on_disk(p), "theirs, accepted")
    p.gone("High at 10:00 sharp or so", kind="text")


@check("5-77", ways=(DARK,), own=True, record=books, s=60)
def overlap_given_up(p):
    "A page with an overlap still to be decided is in ☰ for review, and only then may what was typed be let go"
    docs = shared_there(p)
    docs.mkdir(parents=True, exist_ok=True)
    (docs / "Tides.md").write_text("High at 10:00\n")
    p.press("=local")
    p.press("=Attic")
    p.press(p.see("=Shared", 10))
    p.press("=Tides", inside=Rect(0, 40, 240, 400))
    p.press(p.see("High at 10:00", kind="text"))
    (docs / "Tides.md").write_text("High at 10:30\n")
    p.key("cmd+right")
    p.type(" sharp")
    p.show("Someone else changed Tides. The edits overlap.", 8)
    until_disk(p, lambda: "unsent" in on_disk(p), "what isn't there, kept here")
    main_menu(p, "Review · Shared / Tides")
    main_menu(p, "Discard · Shared / Tides…")
    p.show("Delete unsent text on Tides?")
    p.shot("record-discard.png")
    p.press("=Discard draft")
    p.see("High at 10:30", 8, kind="text")
    p.gone("High at 10:00 sharp", kind="text")
    until_disk(p, lambda: "unsent" not in on_disk(p), "nothing waits")


def shared_there(p):
    """The stand-in Attic's Shared docs."""
    return p.rig.root / "attic/data/baude/server/shared/docs"


@check("D-42", record=books)
def headings_move(p):
    "Alt and the arrows on a heading move it past its sibling with all under it, or a level up or down, and ⌘Z takes it back"
    p.press("=Boats", inside=Rect(0, 60, 240, 400))
    p.show("Two of them.", 6)
    p.key("cmd+a")
    p.type("# One\nin one\n# Two\nin two")
    until_disk(p, lambda: page(p, "Boats") == "# One\nin one\n# Two\nin two", "what's typed")
    p.key("up")
    p.key("opt+up")
    until_disk(p, lambda: page(p, "Boats") == "# Two\nin two\n# One\nin one", "the heading past the other")
    p.key("opt+right")
    until_disk(p, lambda: page(p, "Boats") == "## Two\nin two\n# One\nin one", "a level down")
    p.key("cmd+z", 2)
    until_disk(p, lambda: page(p, "Boats") == "# One\nin one\n# Two\nin two", "both taken back")


def long_named():
    d = books()
    d["records"][0]["pages"]["Alpha, then what the keeper of the lower light wrote of the storm, the boats and all who came ashore that Omega"] = "Wind."
    return d


@check("D-40", record=long_named)
def title_from_its_start(p):
    "A title longer than the page is wide is read from its start: as it's opened, and after it was typed in and left"
    says = lambda f: next((l for l in f.lines if l.text.startswith("Alpha") and l.rect.h > 20 and 80 < l.rect.y < 160), None)
    starts = lambda f: (l := says(f)) and p.edge < l.rect.x < p.edge + 120
    p.press(p.until(lambda f: next((l for l in f.lines if l.text.startswith("Alpha") and l.rect.x < 240), None), "the page in the list"))
    p.show("Wind.")
    p.until(starts, "the title from its start")
    p.press(text(p)); p.key("cmd+up"); p.key("up"); p.key("cmd+right")
    p.type("s")
    p.until(lambda f: (l := says(f)) and l.text.rstrip().endswith("Omegas") and l.rect.x < p.edge - 100, "its end, where it's typed")
    p.key("enter")
    p.until(starts, "the title from its start again")
    until_disk(p, lambda: any(n.endswith("Omegas") for n in on_disk(p)["records"][0]["pages"]), "its new name")


def long_table():
    d = books()
    d["records"][0]["pages"]["Boats"] = "Before\n\n| Berth | Boat |\n|---|---|\n" + "\n".join(f"| berth {n} | boat {n} |" for n in range(40)) + "\n\nAfter\n"
    return d


@check(record=long_table)
def table_scrolled_past(p):
    "A table longer than the page, scrolled: its rows go up with the page's words, and at the page's end its last row stands over what comes after it"
    p.press("=Boats", inside=Rect(0, 40, 240, 400))
    first = p.see("=berth 9", kind="text").rect
    p.scroll((p.edge + 150, 300), 160)
    p.settle(0.3, 4)
    p.until(lambda f: (r := f.find("=berth 9", kind="text")) and abs(first.y - 160 - r.rect.y) < 3, "the row gone up with the page", 4)
    p.scroll((p.edge + 150, 300), 4000)
    after = p.see("=After", 4, kind="text").rect
    rows = p.until(lambda f: [r for n in (37, 38, 39) if (r := f.find(f"=berth {n}", kind="text"))][2:] and [f.find(f"=berth {n}", kind="text").rect for n in (37, 38, 39)], "its last rows", 4)
    each = rows[1].y - rows[0].y
    expect(rows[2].y - rows[1].y == each and 0 < after.y - rows[2].y < each * 3, f"the last row's at {rows[2]}, and what's after it at {after}")


@check(record=lambda: tabbed())
def tabs_in_a_note(p):
    "Words with a tab between them, as they come from a spreadsheet, are all there to read, those after it at the next place"
    p.press("=Boats", inside=Rect(0, 40, 240, 400))
    p.show("Otter")
    line = p.see("Otter", kind="text", inside=Rect(p.edge, 90, 400, 200)).rect
    p.settle(0.3, 4)
    # (what's drawn: the words of a line that's cut are all still said to be there)
    get = p.pixels()
    inked = [x for x in range(50, 74) if any(min(get(line.x + x, y)) > 140 if not p.light else max(get(line.x + x, y)) < 120 for y in range(int(line.y), int(line.bottom)))]
    expect(len(inked) > 8, f"nothing is drawn where the second word is: {inked}")


def tabbed():
    d = books()
    d["records"][0]["pages"]["Boats"] = "Name\tWind\nOtter\twest\n"
    return d


@check(record=books)
def back_in_its_notebook(p):
    "Back, after another notebook was opened, passes over the pages of the one before: none is shown or listed among the open one's. A page named anew is gone back to by its new name"
    p.show("Lamp room")
    p.press("=Boats", inside=Rect(0, 40, 240, 400))
    p.show("Two of them.")
    p.press("=Garden")
    p.show("Beans.")
    p.key("cmd+[", times=3)
    p.rest(0.6)
    p.show("Beans.")
    p.lack("Two of them.", s=0.5)
    p.lack("=Boats", s=0.5, inside=Rect(0, 40, 240, 400))
    until_disk(p, lambda: list(on_disk(p)["records"][1]["pages"]) == ["Home"], "Garden's own pages and no other")
    p.press("=Lighthouse")
    p.press("=Boats", inside=Rect(0, 40, 240, 400))
    p.show("Two of them.")
    p.press(text(p)); p.key("cmd+up"); p.key("up"); p.key("cmd+a"); p.type("Skiffs"); p.key("enter")
    p.see("=Skiffs", inside=Rect(0, 40, 240, 400))
    p.press("=Home", inside=Rect(0, 40, 240, 400))
    p.show("Lamp room")
    p.key("cmd+[")
    p.show("Two of them.")
    p.lack("=Boats", s=0.5, inside=Rect(0, 40, 240, 400))


@check(own=True, record=books, s=90)
def both_sides_at_once(p):
    "Lines changed on another machine above and below the one that's written in, all come at once: the caret stays by its words, and what was typed is still undone"
    at = p.rig.root / ("attic/home/Library/Application Support/Record" if sys.platform == "darwin" else "attic/data/record")
    at.mkdir(parents=True, exist_ok=True)
    put = lambda words: (at / "records.json").write_text(json.dumps({"records": [{"id": "cccccccccccc", "name": "Loft", "pages": {"Home": words}, "messages": []}], "open": "cccccccccccc"}))
    there = lambda: json.loads((at / "records.json").read_text())["records"][0]["pages"]["Home"]
    put("Top.\n\nMiddle.\n\nLast.")
    p.press("=local")
    p.press("=Attic")
    p.show("Middle.", 15)
    p.press(p.see("Middle.", kind="text"))
    p.key("cmd+right")
    p.type(" Four")
    until_disk(p, lambda: there() == "Top.\n\nMiddle. Four\n\nLast.", "what's typed, on the other machine")
    p.rest(1)
    put("Top of it all.\n\nMiddle. Four\n\nLast of them all.")
    p.see("Last of them all.", 26, kind="text")
    p.see("Top of it all.", 2, kind="text")
    p.type("teen")
    until_disk(p, lambda: there() == "Top of it all.\n\nMiddle. Fourteen\n\nLast of them all.", "typed on by its word")
    p.key("cmd+z")
    p.key("cmd+z")
    until_disk(p, lambda: re.fullmatch(r"Top of it all\.\n\nMiddle\. ?\n\nLast of them all\.", there()), "what was typed, undone, and theirs left")


@check(record=books)
def page_by_its_name(p):
    "⌘K with a page's first letters has that page over every chat that has those letters somewhere, and Enter opens it"
    p.show("Lamp room")
    p.key("cmd+k")
    p.until(lambda f: re.search(r"out of \d\d", f.all), "the chats, listed too", 10)
    p.type("boa")
    p.until(lambda f: re.search(r"\b\d+ out of", f.all), "how many fit")
    p.settle(0.3, 5)
    box = p.now.field
    rows = sorted((l for l in p.now.lines if box.rect.x < l.rect.x < box.rect.right and l.rect.y > box.rect.bottom), key=lambda l: l.rect.y)
    expect(len(rows) > 3 and rows[0].text.startswith("Boats"), f"first is {rows[0].text!r} of {len(rows)}")
    p.key("enter")
    p.show("Two of them.", 5)


@check(record=lambda: many_words())
def quote_said_whole(p):
    "All of a long page selected: that only its beginning goes is said over as many lines as Meta's box has room for, none of it past the edge"
    p.show("Mooring 1,")
    p.press(p.see("Mooring 1,", kind="text"))
    p.key("cmd+a")
    p.until(lambda f: f.has("Only the first 6,000"), "that it's cut", 6)
    p.settle(0.3, 5)
    room = side_box(p).rect
    said = [w for w in p.now.texts if w.rect.x >= room.x - 40 and re.search(r"first 6,000|characters|be sent", w.text)]
    expect(said and p.now.has("selected characters will be sent."), "it isn't said whole")
    edge = room.right
    expect(all(w.rect.right <= edge for w in said), f"past the box at {edge}: {[(w.text, str(w.rect)) for w in said]}")
    expect(said[-1].rect.bottom <= room.y + 2, "it's over what's typed")


def many_words():
    d = long_page()
    d["records"][0]["pages"]["Home"] = "\n\n".join(f"Mooring {n}, checked by the *night* watch, and again by the one after it in the rain" for n in range(1, 121))
    return d


@check("6-242", "1-9", record=books, s=90)
def passage_to_meta(p):
    "What's selected on a page is quoted in Meta's box over the words, which grows up to hold it, goes with what's asked, exact, and × lets go of it"
    p.press("=Boats", inside=Rect(0, 60, 240, 400))
    p.show("Two of them.", 6)
    p.key("cmd+a")
    p.see("Boats · Two of them.")
    p.shot(f"record-quote-{getattr(p, 'tag', 'app')}.png")
    quote, box, drop = p.see("Boats · Two of them.", kind="text").rect, side_box(p).rect, p.need("=Drop the passage", role="button").rect
    expect(quote.bottom <= box.y + 8 and box.y - quote.bottom < 24 and drop.right <= box.right + 1 and drop.x > quote.right, f"the passage {quote}, its × {drop} and the box {box}")
    get = p.pixels()
    inside, words, page_ = get(box.right - 60, quote.cy), get(box.right - 60, box.cy), get(box.right - 60, quote.y - 40)
    expect(inside == words and inside != page_, f"the passage isn't in the box: {inside}, the box {words}, round it {page_}")
    p.press("=Drop the passage", role="button")
    p.gone("Boats · Two of them.")
    p.until(lambda f: f.field and f.field.rect.y > 300 and f.field.rect.x > 440, "the keys in the box")
    p.press("Two of them.")
    p.key("cmd+a")
    p.see("Boats · Two of them.")
    p.press(side_box(p))
    p.type("Is that enough?")
    p.key("cmd+enter")
    p.see("Is that enough?", 20)
    p.see("Boats · Two of them.")
    p.settle(0.3, 5)
    p.shot(f"record-quote-sent-{getattr(p, 'tag', 'app')}.png")
    p.lack("<selection")
    until_disk(p, lambda: any('<selection page=\\"Boats\\">\\nTwo of them.\\n</selection>' in f.read_text(errors="replace") for f in (p.rig.root / "claude/projects").rglob("*.jsonl")), "the passage, as Meta has it", 20)


def long_page():
    d = books()
    d["records"][0]["pages"]["Boats"] = "\n\n".join(f"Boat {n} is in its berth." for n in range(80))
    return d


@check(ways=(DARK,), own=True, record=long_page, s=90)
def back_as_it_was(p):
    "Record started again has its page as far down as it was, the caret where it stood, and Meta's box with its words and the passage quoted"
    p.press("=Boats", inside=Rect(0, 60, 240, 400))
    p.show("Boat 3 is in its berth.", 6)
    p.scroll((p.edge + 150, 300), 900)
    p.settle(0.3, 4)
    line = next(l for l in p.now.lines if l.text.startswith("Boat ") and l.rect.x > p.edge and 250 < l.rect.y < 420)
    p.press((line.rect.x + 10, line.rect.cy))
    p.key("cmd+shift+right")
    p.see("Boats · ", 6)
    p.press(side_box(p))
    p.type("Is that enough?")
    p.rest(1.5)
    said, was = line.text, p.now.find(line.text, kind="text", inside=Rect(p.edge, 0, 600, 760)).rect.y
    p.quit()
    p.start()
    p.show("Is that enough?", 10)
    p.see("Boats · ", 4)
    at = p.see(said, 4, kind="text", inside=Rect(p.edge, 0, 600, 760)).rect.y
    expect(abs(at - was) < 3, f"the page stands elsewhere: {said!r} at {at}, not {was}")
    p.shot("record-back.png")


@check("P259-1", "P321-1", "P467-2", record=books, own=True, s=120)
def metas_talk_beside(p):
    "Meta beside the notes: its answer is notified by its name while the person's elsewhere; ⌘F there counts what's been said and Escape gives its box the keys; what was said is taken back into the box; a compaction is one line"
    from checks.palette import find, count
    wire = p.rig.root / "apps" / p.name / "wire"
    told = lambda: re.findall(r"! notify (.*)", wire.read_text(errors="replace"))
    words = p.fresh("where is the oil")
    ask_meta(p, words)
    p.see(words, 10)
    p.verb('call looked {"on":false}')
    p.until(lambda f: "The short answer is" in f.all, "its answer", 20)
    p.until(lambda f: told(), "a notification of its end", 12)
    expect(told()[-1].startswith("Meta | "), f"it says {told()[-1]!r}")
    p.verb('call looked {"on":true}')
    p.press(side_box(p))
    find(p, "short answer")
    p.settle(0.4, 6)
    expect(count(p)[1] >= 1, "nothing's found")
    p.shot("record-meta-find.png")
    p.key("esc")
    p.type("and on")
    p.until(lambda f: f.field and "and on" in f.field.value and f.field.rect.x > 440, "the keys back in Meta's box", 4)
    p.key("cmd+a"); p.key("backspace")
    said = p.need(words, kind="text", inside=Rect(440, 60, 2000, 2000)).rect
    p.hover(said)
    p.press(p.any("Revert", inside=Rect(440, said.y - 40, 2000, said.h + 80)))
    p.until(lambda f: f.field and f.field.value == words, "its words in the box", 5)
    p.key("esc")
    p.until(lambda f: f.field and f.field.value == "", "all as it was", 5)
    ask_meta(p, "COMPACT")
    p.see("Conversation compacted", 25)
    p.until(lambda f: "Compacting the conversation" not in f.all, "no compacting left", 6)
    p.shot("record-meta-compacted.png")


@check(record=books)
def names_under_the_line(p):
    "@ typed on a page's first line has its list beside what's typed, not over it"
    p.press("=Boats", inside=Rect(0, 60, 240, 400))
    line = p.see("Two of them.", 6, kind="text").rect
    p.press(line)
    p.key("cmd+right")
    p.type(" @garden/ho")
    row = p.see("=Garden/Home", 5).rect
    now = p.see("Two of them. @garden/ho", 4, kind="text").rect
    expect(row.y >= now.bottom - 2 or row.bottom <= now.y + 2, f"its row, {row}, is over the line, {now}")
    p.shot("record-names-first-line.png")


@check("B-51", record=books, s=90)
def unexplained_nouns(p):
    "What a reply takes as known and nothing explains is red in it, not what the person said; written about on a page of the notebook, it isn't"
    title = used_now(p)
    p.press(p.any("=Main menu", "open-menu"))
    p.press("Open a Chat…")
    p.until(lambda f: f.has("Search chats") and f.has("~/projects/"), "the chats", 8)
    p.type(title)
    p.until(lambda f: any(l.text == title and l.rect.y > f.find("Open a chat", kind="text").rect.y + 60 for l in f.lines) and not f.has("Juniper"), "only the one looked for")
    p.key("enter")
    p.until(lambda f: "The short answer is" in reading(f), "the reply", 8)
    def reds(words):
        """How many letters' points are red in the first line that has these."""
        r, get = p.see(words, kind="text").rect, p.pixels()
        at = [get(r.x + x / 2, r.y + y) for x in range(int(r.w * 2)) for y in range(int(r.h))]
        return sum(c[0] > c[1] + 60 and c[0] > c[2] + 60 for c in at)
    p.settle(0.2, 3)
    p.until(lambda f: reds("The short answer") > 30, "what's not explained, red", 8)
    expect(reds("How is the lamp") == 0, "the person's own words are red")
    p.shot(f"record-nouns-{getattr(p, 'tag', 'app')}.png")
    p.press("=Boats", inside=Rect(0, 60, 240, 400))
    p.show("Two of them.", 6)
    p.key("cmd+down")
    p.type(" An answer, a time and a clock.")
    until_disk(p, lambda: "a clock" in page(p, "Boats"), "what explains them")
    p.press(p.see(title[:6], 10, kind="text", inside=Rect(200, 40, 900, 40)))
    p.until(lambda f: "The short answer is" in reading(f), "the reply again", 8)
    p.until(lambda f: reds("The short answer") == 0, "nothing red now", 8)


@check(record=books, s=90)
def passages_to_meta(p):
    "Passages picked in a chat with ⌘ held are quoted together, each with its number and all of them shaded; a press on one lets go of it, × of all"
    title = used_now(p)
    p.press(p.any("=Main menu", "open-menu"))
    p.press("Open a Chat…")
    p.until(lambda f: f.has("Search chats") and f.has("~/projects/"), "the chats", 8)
    p.type(title)
    p.until(lambda f: any(l.text == title and l.rect.y > f.find("Open a chat", kind="text").rect.y + 60 for l in f.lines) and not f.has("Juniper"), "only the one looked for")
    p.key("enter")
    p.until(lambda f: len(reading(f)) > 200, "what was said in it", 8)
    p.settle(0.4, 5)
    side = side_box(p).rect.x - 14
    lines = [l for l in p.now.lines if 210 < l.rect.x < side - 60 and 120 < l.rect.y < p.now.size[1] - 120 and len(l.text) > 9]
    expect(len(lines) >= 2, f"too little to pick: {[l.text for l in lines]}")
    a, b = lines[0], lines[-1]
    pick = lambda l: p.drag((l.rect.x + 1, l.rect.cy), (l.rect.right - 1, l.rect.cy))
    first = lambda l: l.text.split()[0]
    pick(a)
    p.see("=Drop the passage", 5, role="button")
    box = Rect(side, 300, 400, 500)
    p.lack("[1]", inside=box)
    p.settle(0.3, 5)
    with p.held("cmd"):
        pick(b)
    p.see("[1]", 5, inside=box)
    p.see("[2]", inside=box)
    p.settle(0.3, 5)
    p.shot(f"record-passages-{getattr(p, 'tag', 'app')}.png")
    get = p.pixels()
    # (each beside what it's on: one may be in a bubble)
    shaded = lambda l: get(l.rect.x + 0.5, l.rect.y + 2) != get(l.rect.x - 3, l.rect.y + 2)
    expect(shaded(a) and shaded(b), "one of them isn't shaded")
    with p.held("cmd"):
        p.press((a.rect.cx, a.rect.cy))
    p.gone("[1]", inside=box)
    p.see(first(b), inside=box)
    with p.held("cmd"):
        pick(a)
    p.see("[2]", 5, inside=box)
    p.press(side_box(p))
    p.type("Which holds?")
    p.key("cmd+enter")
    p.gone("=Drop the passage", 20)
    has = lambda: any("[passages, numbered as the user sees them]\\n[1] " in f.read_text(errors="replace") for f in (p.rig.root / "claude/projects").rglob("*.jsonl"))
    until_disk(p, has, "the passages, as Meta has them", 20)


@check("2-82", "4-109", record=books, s=120)
def page_menu(p):
    "A right press on a page picks the word under it: Copy, Cut, Paste and Select All, and what a misspelt word could be, marked from the moment the page opens"
    p.press("=Boats", inside=Rect(0, 60, 240, 400))
    p.show("Two of them.", 6)
    p.right(word(p, "Two"))
    p.press("Copy")
    p.until(lambda f: p.copied() == "Two", "the word on the clipboard")
    p.right(word(p, "them"))
    p.press("Cut")
    until_disk(p, lambda: page(p, "Boats") == "Two of .", "the word cut")
    p.right(word(p, "Two"))
    p.press("Paste")
    until_disk(p, lambda: page(p, "Boats") == "them of .", "the other in its place")
    p.right(word(p, "of"))
    p.press("Select All")
    p.type("The wrod is rihgt here")
    until_disk(p, lambda: page(p, "Boats") == "The wrod is rihgt here", "what's typed")
    p.again()
    p.show("The wrod is", 10)
    time.sleep(2)
    p.right(word(p, "wrod"))
    p.see("Ignore", 6)
    p.shot(f"record-spelling-{getattr(p, 'tag', 'app')}.png")
    p.press("=word")
    until_disk(p, lambda: page(p, "Boats") == "The word is rihgt here", "the word put right")
    p.right(word(p, "rihgt"))
    p.press("Ignore")
    p.right(word(p, "rihgt"))
    p.see("Select All")
    p.lack("Learn Spelling")
    p.key("esc")


@check("1-13", record=books, s=45)
def page_island(p):
    "The tabs and the page under them share one inset frame: the same edges left and right, the frame's corners round, the window's own ground around it"
    p.press("=Boats", inside=Rect(0, 60, 240, 400))
    p.show("Two of them.", 6)
    p.settle(0.3, 3)
    get, top = p.pixels(), p.see("Two of them.", kind="text").rect
    ground = get(204, 60)
    differs = lambda x, y: sum(abs(m - n) for m, n in zip(get(x, y), ground)) > 12
    paper = get(top.right + 20, top.cy)
    left = next(x / 2 for x in range(int(top.x * 2), 0, -1) if differs(x / 2, 300) and get(x / 2 - 2, 300) == ground)
    side = side_box(p).rect.x
    right = next(x / 2 for x in range(int(side * 2), 0, -1) if get(x / 2, 300) == paper)
    head = next(y / 2 for y in range(int(top.y * 2), 0, -1) if get(left + 30, y / 2) not in (paper, get(left + 30, top.y - 1)) and get(left + 30, y / 2 - 2) == ground)
    tabs = [c.rect for c in p.now.controls if left - 2 <= c.rect.x < right and 40 < c.rect.y < head and c.rect.w > 60 and c.rect.h < 40]
    expect(tabs, f"no tabs over the page at {head}: {[(c.name, c.role, c.rect) for c in p.now.controls if c.rect.y < head]}")
    expect(min(r.x for r in tabs) >= left - 1.5 and abs(max(r.right for r in tabs) - right) <= 2, f"tabs {tabs} over a page from {left} to {right}")
    expect(0 <= head - max(r.bottom for r in tabs) <= 8, f"the page begins {head - max(r.bottom for r in tabs)} under its tabs")
    expect(get(left + 0.5, head + 0.5) != get(left + 0.5, head + 12), "the frame's corner is square")


@check("D-42", record=books, s=90)
def panels_follow(p):
    "Files and Git beside the notes are the read chat's folder's, and follow another chat read"
    title = used_now(p)
    main_menu(p, "Open a Chat…")
    p.until(lambda f: f.has("Search chats") and f.has("~/projects/"), "the chats", 8)
    p.type(title)
    p.until(lambda f: any(l.text == title and l.rect.y > f.find("Open a chat", kind="text").rect.y + 60 for l in f.lines) and not f.has("Juniper"), "only the one looked for")
    p.key("enter")
    p.until(lambda f: len(reading(f)) > 200, "what was said in it", 8)
    side = side_box(p).rect.x - 14
    p.press("=Files")
    cwd = p.rig.host().chats()[p.rig.ids[p.key_of_chat]]["cwd"]
    names = sorted(x.name for x in pathlib.Path(cwd).iterdir() if not x.name.startswith("."))
    p.until(lambda f: any(l.text in names and l.rect.x > side for l in f.lines), f"one of {names[:6]}", 8)
    p.shot(f"record-files-{getattr(p, 'tag', 'app')}.png")
    p.press("=Git")
    p.rest(1.5)
    p.shot(f"record-git-{getattr(p, 'tag', 'app')}.png")


def read_a_chat(p, title):
    """Open a Chat…, its title typed, Enter: it's read in a tab."""
    main_menu(p, "Open a Chat…")
    p.until(lambda f: f.has("Search chats") and f.has("~/projects/"), "the chats", 8)
    p.type(title)
    p.until(lambda f: any(l.text == title and l.rect.y > f.find("Open a chat", kind="text").rect.y + 60 for l in f.lines), "the one looked for")
    p.key("enter")
    p.until(lambda f: len(reading(f)) > 200, "what was said in it", 8)


def look_up(p, words, row):
    """⌘K, words typed, and the row that says just that picked."""
    p.key("cmd+k")
    box = p.until(lambda f: (c := f.field) and c.name == "Search" and c, "⌘K's box with the keys", 4).rect
    p.type(words)
    there = Rect(box.x - 40, box.y + box.h, box.w + 80, 440)
    found = lambda: p.until(lambda f: min((l for l in f.lines if (l.text + " ").startswith(row + " ") and there.holds(l.rect.cx, l.rect.cy)), key=lambda l: l.rect.y, default=None), f"{row!r} among what's found", 15)
    # (the highest: the page behind may say it too)
    found()
    p.settle(0.4, 5)       # (the list's still narrowing as the last letters land: its rows move up)
    p.press(found())
    p.until(lambda f: not ((c := f.field) and c.name == "Search"), "⌘K gone", 4)


@check("P220-2", record=books, own=True, s=120)
def names_open(p):
    "What ⌘K finds opens where it is: a file on a tab of its code, its path that tab's link, a branch on Git, a chat to be read, a notebook. A passage that isn't in its chat any more says so"
    from checks import signal as signals
    signals.repository(p.rig)
    title = signals.CLOCK
    h = p.rig.host()
    session, was = next((i, c) for i, c in h.chats().items() if c.get("title") == title)
    h.ask("input", session=session, msg={"type": "user", "uuid": str(uuid.uuid4()), "message": {"role": "user", "content": "SAY Look at `clock/wind.py`, and `quieter-tick` at last."}})
    p.until(lambda f: (lambda c: c["state"] == "idle" and (c.get("size") or 0) > (was.get("size") or 0))(h.chats()[session]), "its turn's end", 15)
    read_a_chat(p, title)
    p.settle(0.3, 5)
    side = side_box(p).rect.x - 14
    tabs = Rect(200, 40, side - 200, 42)
    p.press(signals.name(p, "wind.py"))
    p.see("=wind.py", 12, inside=tabs)
    p.key("cmd+w")
    p.gone("=wind.py", inside=tabs)
    look_up(p, "face.py", "face.py")
    try: p.see("=face.py", 12, inside=tabs)
    except Wrong: p.shot("zz.png"); raise
    p.show("NUMBER_3 = 3", 8)
    p.shot(f"record-file-{getattr(p, 'tag', 'app')}.png")
    p.key("cmd+shift+l")
    p.show("Link copied")
    p.until(lambda f: p.copied().endswith("/clock/face.py"), "the file's path on the clipboard")
    p.key("cmd+f")
    p.type("NUMBER")
    p.until(lambda f: any(re.search(r"\d+ of \d+", l.text) for l in f.lines), "how many times the file says that")
    p.key("esc")
    p.key("cmd+w")
    p.gone("=face.py", inside=tabs)
    look_up(p, "quieter-tick", "quieter-tick")
    try: p.until(lambda f: any(l.text.startswith("quieter-tick") and l.rect.x > side for l in f.lines), "that branch in Git", 12)
    except Wrong: p.shot("zz.png"); raise
    p.shot(f"record-branch-{getattr(p, 'tag', 'app')}.png")
    look_up(p, "Garden page", "Garden")
    p.show("Beans.", 5)
    p.press(text(p))
    p.key("cmd+down")
    p.type(f"\n[a passage](baude-chat:{session}#:~:text=nobody%20ever%20said%20this)\n")
    p.rest(0.5)
    p.press(p.see("a passage", 5, kind="text"))
    p.show("That passage isn't in the chat any more", 12)


@check("P659-1", record=books, s=90)
def started_on(p):
    "Record started with --notebook opens that notebook, with --host another machine's; Baude's Open in Record, too, when none runs yet"
    at = p.rig.root / ("attic/home/Library/Application Support/Record" if sys.platform == "darwin" else "attic/data/record")
    at.mkdir(parents=True, exist_ok=True)
    (at / "records.json").write_text(json.dumps({"records": [{"id": "cccccccccccc", "name": "Loft", "pages": {"Home": "Up here"}, "messages": []}, {"id": "dddddddddddd", "name": "Cellar", "pages": {"Home": "Down there"}, "messages": []}], "open": "cccccccccccc"}))
    was = list(p.args)
    p.quit()
    p.args = [*was, "--notebook", "Garden"]
    p.start()
    p.show("Beans.", 10)
    p.quit()
    p.args = [*was, "--host", "attic", "--notebook", "Cellar"]
    p.start()
    p.show("Down there", 20)
    p.quit()
    p.args = was
    p.more["BAUDE_RECORD_ASK"] = json.dumps({"notebook": "Lighthouse"})
    p.start()
    p.show("Lamp room", 10)


@check("P460-3", "P443-2", "P423-2", record=books, s=90)
def settings_pages(p):
    "Settings' pages beside General are Baude's, in Record too: Subscriptions, Dependencies and Access say what's on this computer; Global Scale sizes the notes"
    line = lambda f: next((l.rect for l in f.lines if "Lamp room" in l.text and l.rect.x > 200), None)
    was = p.until(line, "the notes' first line").h
    p.key("cmd+,")
    p.see("=General", 5)
    wide = {}
    for name, says in (("Subscriptions", "CLI default"), ("Dependencies", "git"), ("Access", "Older code")):
        p.press("=" + name)
        p.until(lambda f: any(re.search(says, l.text) and l.rect.y > 110 for l in f.lines), f"{name}'s page", 15)
        p.settle(0.4, 5)
        p.shot(f"record-settings-{name.lower()}-{getattr(p, 'tag', 'app')}.png")
    p.press("=General")
    at = p.see("Full-width text", 5).rect
    down_to(p, "Global Scale", at)
    row = p.see("Global Scale", kind="text").rect
    more = max((c for c in p.now.controls if abs(c.rect.cy - row.cy) < 16 and c.rect.x > row.x + 100), key=lambda c: c.rect.x)
    for _ in range(3):
        p.press(more)
        p.rest(0.3)
    p.key("esc")
    p.gone("=General")
    p.until(lambda f: (r := line(f)) and r.h > was * 1.15, f"the notes larger than {was}", 6)


@check("B-69", record=books, own=True, s=180)
def record_feedback(p):
    "Feedback from Record says so: the notebook, the chat read, its folder, the program and its code, and with transcripts what the chat says"
    from checks import feedback as notes
    p.rig.filing()
    p.rest(3 * rigs.longer())
    ask_meta(p, 'Chartreuse marker\nAPP add_page {"page":"Log","text":"Boats."}')
    p.see("Added Log", 20)
    title = used_now(p, "Amber marker")
    read_a_chat(p, title)
    p.key("cmd+.")
    p.see("Feedback", kind="text")
    p.see("Mark regions on this capture", 20)
    p.type("No transcript")
    p.key("cmd+enter")
    p.until(lambda f: len(p.rig.filed()) == 1, "the note without transcripts", 30)
    first = p.rig.filed()[0]["body"]
    expect("Amber marker" not in first and "Chartreuse marker" not in first, "words sent without asking for transcripts")
    p.key("cmd+.")
    p.see("Mark regions on this capture", 20)
    p.type("The lamp is dim")
    p.press("Attach open chat transcripts")
    p.key("cmd+enter")
    notes.went(p)
    p.until(lambda f: len(p.rig.filed()) == 2, "the note with both transcripts", 30)
    body = p.rig.filed()[1]["body"]
    for want in ("app: Record", "notebook: Lighthouse", f"({title})", "program: /", "Transcript of", "Amber marker", "Chartreuse marker"):
        expect(want in body, f"no {want!r} in {body[:900]!r}")


@check("2-83", record=books, s=60)
def page_shade(p):
    "Picked text is shaded over its words and a small nub after them, not out to the margin nor above a heading; lines with and without tall letters alike"
    p.press("=Boats", inside=Rect(0, 60, 240, 400))
    p.show("Two of them.", 6)
    p.key("cmd+a")
    p.type("above\n# Gladly here\nxo xo xo\n\ngl gl gl\nlast one")
    until_disk(p, lambda: page(p, "Boats").endswith("last one"), "what's typed")
    at = lambda t: p.see(t, 5, kind="text").rect
    rows = {t: at(t) for t in ("Gladly here", "xo xo xo", "gl gl gl", "last one")}
    p.rest(0.6)
    bare = p.pixels()
    a, b = rows["Gladly here"], rows["last one"]
    p.drag((a.x + 1, a.cy), (b.x + 1, b.cy))
    p.settle(0.4, 4)
    p.shot(f"record-shade-{getattr(p, 'tag', 'app')}.png")
    get = p.pixels()
    lit = lambda x, y: sum(abs(m - n) for m, n in zip(get(x, y), bare(x, y))) > 24
    def tall(r, dx):
        """How high it's shaded there, without a gap, about the line's middle."""
        up = down = 0
        while lit(r.right + dx, r.cy - up): up += 0.5
        while up and lit(r.right + dx, r.cy + down): down += 0.5
        return up + down
    x, g, h = rows["xo xo xo"], rows["gl gl gl"], rows["Gladly here"]
    high = [tall(r, 1) for r in (x, g)]
    expect(high[0] > 12 and abs(high[0] - high[1]) <= 0.5, f"shaded {high[0]} and {high[1]} high after the words")
    expect(tall(h, 1) > high[0], f"a heading's shade is {tall(h, 1)} high, a line's {high[0]}")
    for t in ("Gladly here", "xo xo xo", "gl gl gl"): expect(tall(rows[t], 14) == 0, f"shaded far out from {t!r}")
    # (the blank line between has a nub at its start and no more)
    mid = (x.bottom + g.y) / 2
    expect(lit(x.x + 1.5, mid) and not lit(x.x + 14, mid), "the blank line isn't a nub")
    expect(not any(lit(h.cx, h.y - d) for d in range(8, 16)), "shaded above the heading")


@check("6-239", record=books, s=90)
def slips_marked(p):
    "A misspelt word and a doubled one are underlined in a page's words and not in its code; a right press has the fix, and one undo takes it back"
    p.press("=Boats", inside=Rect(0, 60, 240, 400))
    p.show("Two of them.", 6)
    p.key("cmd+a")
    p.type("We went over the the brigde today.\n\n```\nbrigde")
    until_disk(p, lambda: page(p, "Boats").endswith("brigde\n```"), "what's typed")
    p.again()
    p.show("We went over", 10)
    def marks(r, blue=False):
        """Points under a line as red, or as blue, as a slip's mark is."""
        get = p.pixels()
        all = [get(r.x + x, r.y + y / 2) for x in range(int(r.w)) for y in range(int(r.h * 1.2), int(r.h * 2) + 8)]
        return sum(c[2] > c[0] + 90 if blue else c[0] > c[2] + 90 for c in all)
    lines = lambda: [l.rect for l in p.now.lines if "brigde" in l.text]
    p.until(lambda f: len(lines()) == 2 and marks(lines()[0]) > 6, "the misspelt word underlined", 12)
    p.shot(f"record-slips-{getattr(p, 'tag', 'app')}.png")
    expect(marks(lines()[0], True) > 6, "the doubled word isn't underlined")
    expect(marks(lines()[1]) + marks(lines()[1], True) == 0, "underlined in code")
    p.right(word(p, "brigde"))
    p.press("=bridge")
    until_disk(p, lambda: "the bridge today" in page(p, "Boats"), "the word put right")
    p.key("cmd+z")
    until_disk(p, lambda: "the brigde today" in page(p, "Boats"), "taken back by one undo")


@check("6-235", record=books, s=60)
def name_card(p):
    "An @name on a page the pointer rests on says what it is in a card, gone soon after the pointer has left"
    p.press("=Boats", inside=Rect(0, 60, 240, 400))
    p.show("Two of them.", 6)
    p.key("cmd+a")
    p.type("Ask @Garden about it\nand a line more")
    p.key("esc")
    until_disk(p, lambda: page(p, "Boats").startswith("Ask @Garden"), "what's typed")
    p.move(word(p, "Garden"))
    p.see("=Notebook", 4)
    p.shot(f"record-card-{getattr(p, 'tag', 'app')}.png")
    p.move(title(p).rect)
    p.gone("=Notebook", 4)


@check("P127-1", "P467-2", "B-99", record=books, s=90)
def chat_read_goes_on(p):
    "A chat read in Record: a command left in the background that ends is one quiet line, its call unseen; its turn ending while the person's elsewhere is notified by its name, and pressed it's in front; one with no title isn't listed"
    title = used_now(p, "BACKGROUND 3")
    chat, h = p.rig.ids[p.key_of_chat], p.rig.host()
    read_a_chat(p, title)
    line = p.see("Background command", 15, kind="text")
    expect("task-notification" not in reading(p.now) and "tool call" not in reading(p.now), f"it's drawn raw: {reading(p.now)[:300]}")
    said = next(l.text for l in p.now.lines if abs(l.rect.cy - line.rect.cy) < 4 and "Background command" in l.text)
    expect(" — " in said, f"its line says {said!r}")
    p.shot(f"record-background-{getattr(p, 'tag', 'app')}.png")
    wire = p.rig.root / "apps" / p.name / "wire"
    told = lambda: re.findall(r"! notify (.*)", wire.read_text(errors="replace"))
    p.rest(1)
    n = len(told())
    p.verb('call looked {"on":false}')
    h.ask("input", session=chat, msg={"type": "user", "uuid": str(uuid.uuid4()), "message": {"role": "user", "content": "SLOW 30"}})
    p.until(lambda f: len(told()) > n, "a notification of its end", 20)
    expect(told()[-1].startswith(title + " | "), f"it says {told()[-1]!r}")
    p.verb('call looked {"on":true}')
    p.press("=Garden")
    p.show("Beans.")
    p.verb("call opened " + json.dumps({"host": "here", "id": chat}))
    p.until(lambda f: len(reading(f)) > 200 and "Beans." not in reading(f), "the chat it's about in front", 6)
    main_menu(p, "Open a Chat…")
    p.until(lambda f: f.has("Search chats") and f.has("~/projects/"), "the chats", 8)
    expect(not p.now.has("New session"), "one with no title is listed")
    p.key("esc")


@check("B-49", "B-99", record=books, own=True, s=170)
def terminal_chat_read(p):
    "A chat had with Claude Code in a terminal is in Open a Chat too, by its title, and is read in a tab"
    env = p.rig.env("workshop")
    home = pathlib.Path(env["HOME"])
    folder = pathlib.Path(env["CLAUDE_CONFIG_DIR"]) / "projects" / re.sub(r"[^A-Za-z0-9]", "-", os.path.realpath(home))
    folder.mkdir(parents=True, exist_ok=True)
    asked, id = p.fresh("asked at the terminal"), "66666666-2222-4333-8444-000000000001"
    at = "%Y-%m-%dT%H:%M:%S.000Z"
    lines = [{"type": "user", "uuid": id[:-1] + "8", "message": {"role": "user", "content": asked}, "timestamp": time.strftime(at, time.gmtime()), "cwd": str(home), "entrypoint": "cli", "sessionId": id},
             {"type": "assistant", "uuid": id[:-1] + "9", "message": {"id": "msg_1", "role": "assistant", "content": [{"type": "text", "text": "The harbour lamp is lit at dusk. " * 10}]}, "timestamp": time.strftime(at, time.gmtime()), "cwd": str(home), "entrypoint": "cli", "sessionId": id}]
    (folder / f"{id}.jsonl").write_text("".join(json.dumps(l) + "\n" for l in lines))
    host = p.rig.host("workshop")
    p.until(lambda f: id in host.chats(), "it known to its host", 90)
    p.rest(1)
    main_menu(p, "Open a Chat…")
    p.until(lambda f: f.has("Search chats") and f.has(asked), "it among the chats", 8)
    p.type(asked)
    p.rest(0.5)
    p.key("enter")
    p.until(lambda f: "The harbour lamp is lit" in reading(f), "what was said in it", 8)


@check("P501-2", record=books, own=True, s=90)
def record_usage(p):
    "☰ names the subscription a new chat takes, the one picked last, with its limits; pressed, Subscriptions opens"
    chat = used_now(p) and p.rig.ids[p.key_of_chat]
    with contextlib.closing(p.rig.host()) as h:
        harbour = next(a["id"] for a in h.ask("accounts", what="list")["accounts"] if a["name"] == "Harbour")
        h.ask("accounts", what="use", id=harbour, session=chat)
        got = h.ask("accounts", what="list")["defaults"]
        expect(got.get("claude") == harbour, f"picked last: {got}")
    p.again()
    p.see("=Garden", 15)
    p.press(p.any("=Main menu", "open-menu"))
    row = p.see("Harbour", 8, kind="text")
    p.shot(f"record-usage-{getattr(p, 'tag', 'app')}.png")
    p.press(row)
    p.see("Add Subscription", 6)


@check("P211-1", own=True, record=books, s=120)
def meta_on_anothers(p):
    "Meta reads and writes another machine's notebooks as it does one's own: a page it edits is in that machine's file, a change it proposes waits on the page, and accepted it's there too"
    at = p.rig.root / ("attic/home/Library/Application Support/Record" if sys.platform == "darwin" else "attic/data/record")
    at.mkdir(parents=True, exist_ok=True)
    (at / "records.json").write_text(json.dumps({"records": [{"id": "cccccccccccc", "name": "Loft", "pages": {"Home": "Up here.", "Trunks": "Three of them."}, "messages": []}], "open": "cccccccccccc"}))
    pages = lambda: json.loads((at / "records.json").read_text())["records"][0]["pages"]
    p.press("=local")
    p.press("=Attic")
    p.see("=Loft", 10)
    p.show("Up here", 8)
    ask_meta(p, 'Add to it\nAPP add_page {"page": "Beams", "text": "Oak."}')
    until_disk(p, lambda: pages().get("Beams") == "Oak.", "the page it added, on the other machine", 25)
    ask_meta(p, 'Count again\nAPP propose_edit {"page": "Home", "old_text": "Up here.", "new_text": "Up here, dry."}')
    p.see("1 edit pending", 20)
    expect(pages()["Home"] == "Up here.", "it's written before it's accepted")
    p.shot(f"record-meta-attic-{getattr(p, 'tag', 'app')}.png")
    p.press("=Next edit", role="button")
    p.until(lambda f: f.field and f.field.rect.h > 200, "the page with the keys")
    p.key("tab")
    until_disk(p, lambda: pages()["Home"] == "Up here, dry.", "the change, on the other machine")
    expect([r["name"] for r in on_disk(p)["records"]] == ["Lighthouse", "Garden"] and page(p, "Beams") is None, "it's among one's own")


@check("P242-2", "P145-1", ways=(DARK,), own=True, record=books, s=150)
def pictures_and_tags_read(p):
    "In a chat read in Record a picture opens large with the file's own swapped in, and a pull request is its logo and number"
    from heavy import png
    p.rig.filing()
    page = "https://github.com/acme/notes/pull/"
    (p.rig.root / "gh.lists").write_text(json.dumps({"issue": [], "pr": [{"number": 31, "title": "The clock", "url": page + "31", "state": "OPEN", "isDraft": False, "reviewDecision": "", "headRefName": "fix/31", "isCrossRepository": False}]}))
    title = used_now(p, "How is the tower")
    chat, h = p.rig.ids[p.key_of_chat], p.rig.host()
    folder = pathlib.Path(h.chats()[chat]["cwd"])
    expect(str(folder.resolve()).startswith(str(p.rig.root.resolve())), f"its folder isn't the rig's: {folder}")
    (folder / "docs").mkdir(exist_ok=True)
    (folder / "docs/tower.png").write_bytes(png(1600, 1050, (52, 101, 164), (26, 50, 90)))
    h.ask("input", session=chat, msg={"type": "user", "uuid": str(uuid.uuid4()), "message": {"role": "user", "content": "SAY The tower: ![tower](docs/tower.png)"}})
    read_a_chat(p, title)
    side = side_box(p).rect.x - 14
    room = Rect(200, 60, side - 200, 2000)
    pics = lambda f: [Rect(*x[:4]) for x in f.raw["pic"] if room.holds(x[0] + x[2] / 2, x[1] + x[3] / 2) and x[3] > 60]
    at = p.until(pics, "the picture in the chat", 12)[-1]
    p.settle(0.4, 5)
    p.press((at.cx, at.cy))
    p.see("Close (Esc)", 4)
    p.show("1600×1050", 8)
    p.shot("record-picture.png")
    p.key("esc")
    p.gone("Close (Esc)")
    h.ask("input", session=chat, msg={"type": "user", "uuid": str(uuid.uuid4()), "message": {"role": "user", "content": f"SAY Look at {page}31 now."}})
    p.until(lambda f: any(t.text == "31" and room.holds(t.rect.cx, t.rect.cy) for t in f.texts), "its tag", 20)
    p.rest(0.5)
    p.shot("record-pull-tag.png")
    expect("#31" not in reading(p.now) and "/pull/31" not in "".join(l.text for l in p.now.lines[-6:]), f"it's said as {reading(p.now)[-200:]!r}")


@check("P140-1", ways=(DARK,), own=True, record=books, s=120)
def git_of_the_checkout(p):
    "Git beside a chat read shows the branch its folder is on, not those the chat touched"
    from checks import signal as signals
    signals.repository(p.rig)
    h = p.rig.host()
    session = next(i for i, c in h.chats().items() if c.get("title") == signals.CLOCK)
    folder = h.chats()[session]["cwd"]
    on = subprocess.run(["git", "-C", folder, "branch", "--show-current"], capture_output=True, text=True, env={"PATH": "/usr/bin:/bin", "HOME": str(p.rig.root / "home")}).stdout.strip()
    expect(on, "the folder is on no branch")
    was = h.chats()[session].get("size") or 0
    h.ask("input", session=session, msg={"type": "user", "uuid": str(uuid.uuid4()), "message": {"role": "user", "content": "SAY I left `quieter-tick` for later."}})
    p.until(lambda f: (lambda c: c["state"] == "idle" and (c.get("size") or 0) > was)(h.chats()[session]), "its turn's end", 15)
    read_a_chat(p, signals.CLOCK)
    side = side_box(p).rect.x - 14
    p.press("=Git")
    p.until(lambda f: any(l.text.startswith(on) and l.rect.x > side for l in f.lines), f"{on}, the one it's on", 12)
    p.rest(1)
    p.shot("record-git-checkout.png")


def named_table():
    notes = books()
    notes["records"][0]["pages"]["Home"] = "At the pier\n\n| Place | Crop |\n| --- | --- |\n| @Garden | Beans |\n\nAfterwards."
    return notes


@check("6-235", record=named_table)
def table_name_card(p):
    "A name in a drawn table has its card too, gone on moving to the next cell"
    p.see("Afterwards.")
    p.move(word(p, "Garden"))
    p.see("=Notebook", 4)
    p.shot(f"table-card-{int(p.light)}.png")
    p.move(word(p, "Beans"))
    p.gone("=Notebook", 4)


@check("P135-2", record=books, s=90)
def record_font_restart(p):
    "Code Font names the next start of Record, cancels on reselecting the running font, and is in use after relaunch"
    def general():
        p.show("Lamp room", 10)
        p.key("cmd+,")
        p.press("=General")
        down_to(p, "Code Font", p.see("Full-width text").rect)
    def pick(old, new):
        p.press("Code Font: " + old)
        p.press("=" + new)
        p.gone("Code Font: " + old)
    general()
    note = "Fira Code from Record's next start"
    pick("JetBrains Mono", "Fira Code")
    p.see(note)
    p.shot(f"record-font-{p.name}.png")
    p.see("=Restart")
    pick("Fira Code", "JetBrains Mono")
    p.gone(note)
    p.gone("=Restart")
    pick("JetBrains Mono", "Fira Code")
    p.see(note)
    p.shot(f"record-font-{p.name}.png")
    p.rest(1)
    p.quit()
    p.start()
    general()
    p.see("Code Font: Fira Code")
    p.gone(note)
    p.gone("=Restart")


@check("B-80", record=books, own=True, s=90, ways=(DARK,))
def record_auto_restart(p):
    "Record with no update source cannot switch on auto restart. A packaged release shows its source, starts off and remembers the switch"
    import mac
    if sys.platform != "darwin":
        raise NotBuilt("a Mac bundle")
    def general():
        p.show("Lamp room", 10)
        p.key("cmd+,")
        p.press("=General")
        down_to(p, "Auto restart on update", p.see("Full-width text").rect)
        return p.see("=Auto restart on update", kind="control")
    own = p.rig.root / "apps" / p.name
    settings = own / "app/settings.json"
    kept = lambda: json.loads(settings.read_text()) if settings.exists() else {}
    first = general()
    p.press(first)
    p.rest(0.6)
    expect(not kept().get("auto_update"), "auto restart enabled without a source")
    p.quit()
    app = mac.bundle(own / "place", "20260101.0900", "a" * 40, "test", "1.0", program=p.app)
    settings.write_text(json.dumps({**kept(), "update_feed": {"url":"http://127.0.0.1:9/apps.json", "key":"test"}}))
    p.app = app / "Contents/MacOS/Made Up"
    p.start()
    switch = general()
    p.see("From 127.0.0.1:9")
    p.shot("record-source.png")
    expect(not kept().get("auto_update"), "on by default")
    p.press(switch)
    p.until(lambda f: kept().get("auto_update"), "auto restart kept")
    p.press(switch)
    p.until(lambda f: not kept().get("auto_update"), "auto restart off")
