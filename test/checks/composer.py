"""The message box: lists, chips, files, undo, what's open closed first, the same words in two windows. The sending itself is in sending.py."""
import hashlib
import json
import os
import pathlib
import re
import struct
import time
import zlib

from checks import *
from checks.sending import queued_over

TMP = pathlib.Path(__file__).resolve().parents[2] / ".tmp/files"


def picture(name, w=320, h=200, ink=(30, 120, 200)):
    """A PNG to attach."""
    TMP.mkdir(parents=True, exist_ok=True)
    row = b"\0" + bytes(ink) * w
    part = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    at = TMP / name
    at.write_bytes(b"\x89PNG\r\n\x1a\n" + part(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + part(b"IDAT", zlib.compress(row * h)) + part(b"IEND", b""))
    return at


def noise(at, w=900, h=620):
    """A PNG nothing packs small: some 1.7 MB."""
    part = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    at.write_bytes(b"\x89PNG\r\n\x1a\n" + part(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + part(b"IDAT", zlib.compress(b"".join(b"\0" + os.urandom(w * 3) for _ in range(h)), 1)) + part(b"IEND", b""))
    return at


def reads(p, words, s=2):
    try:
        p.until(lambda f: p.box.value == words, repr(words), s)
    except Wrong:
        raise Wrong(f"the box has {p.box.value!r}, not {words!r}")


@check("4-25", "6-20", "2-2", web=True)
def lists_go_on(p):
    "Enter on a list's item starts the next, Tab indents it, Shift+Tab takes it back, Enter on an empty one ends the list"
    p.mine()
    p.press(p.box)
    p.type("- one")
    p.key("enter")
    p.type("two")
    reads(p, "• one\n• two")
    p.key("tab")
    p.until(lambda f: p.box.value.split("\n")[1].startswith("  "), "the second indented", 2)
    p.key("shift+tab")
    reads(p, "• one\n• two")
    p.key("enter")
    p.key("enter")
    p.type("after")
    p.until(lambda f: p.box.value.endswith("\nafter") and p.box.value.count("• ") == 2, "the list ended", 2)
    p.key("cmd+a")
    p.type("1. first")
    p.key("enter")
    p.type("second")
    reads(p, "1. first\n2. second")


@check("4-24", "6-21", web=True)
def paste_undone(p):
    "A paste of several lines is one step: one undo takes it back, redo puts it back"
    p.mine()
    p.press(p.box)
    p.type("one")
    p.key("enter")
    p.type("two")
    p.key("cmd+a")
    p.key("cmd+x")
    reads(p, "")
    p.type("start ")
    p.key("cmd+v")
    reads(p, "start one\ntwo")
    p.key("cmd+z")
    reads(p, "start ")
    p.key("cmd+shift+z")
    reads(p, "start one\ntwo")


@check("1-56", "1-57", "1-58", "6-24", "6-25", "6-27", web=True)
def names_picked(p):
    "@ lists chats and files at the sign, narrows as it's typed, and the arrows and Enter put a name in the text"
    p.mine()
    p.press(p.box)
    p.type("look at @lamp.p")                 # (a chat may be called Lamp something)
    # (the chat may have cards that name the file too: the list's row is called just that)
    p.need("=lamp.py", 6, kind="control")
    p.until(lambda f: p.any("found", kind="text"), "how many there are")
    p.key("down")
    p.key("up")
    p.key("enter")
    reads(p, "look at @lamp.py ")
    p.type("then /comp")
    p.need("/compact", kind="control")
    p.key("tab")
    reads(p, "look at @lamp.py then /compact ")
    p.type("@lamp")
    p.need(" found")
    p.rest(0.3)
    p.press(p.need("=lamp.py", kind="control", last=True))
    reads(p, "look at @lamp.py then /compact @lamp.py ")
    p.type("on")
    reads(p, "look at @lamp.py then /compact @lamp.py on")


@check("P841-1", web=True)
def picked_in_the_bar(p):
    "The chat picked in the @ list, or in \u2318K's, is lit in the left bar while it's picked, and not once the list is gone"
    a = p.mine()
    p.mine()
    def ground(title):
        r = p.row(title)
        return p.now.fill(r.rect.x + 4, r.rect.cy)
    p.row(a)
    p.press(p.box)      # (the list's scrolled with the pointer over it: a row under it is lit for that)
    p.rest(0.3)
    plain = ground(a)
    p.type(f"see @{a}")
    p.until(lambda f: ground(a) != plain, "the picked chat lit in the bar", 6)
    p.key("esc")
    p.until(lambda f: ground(a) == plain, "it as it was once the list's gone", 4)
    p.key("cmd+k")
    p.type(a)
    p.until(lambda f: ground(a) != plain, "the chat picked in \u2318K lit in the bar", 6)
    p.key("esc")
    p.until(lambda f: ground(a) == plain, "it as it was once \u2318K is gone", 4)


@check("6-24", "4-26", web=True)
def restored_opens_nothing(p):
    "Words put back in the box, or pasted, never open a list"
    a = p.mine()
    p.press(p.box)
    listed = lambda f: [l for l in f.lines if re.fullmatch(r"\d+ found", l.text.strip())]     # (a card in the chat may name the same file)
    p.type("see @la")
    p.until(listed, "the list", 5)
    p.key("esc")
    p.key("cmd+a")
    p.key("cmd+c")
    p.key("right")
    b = p.mine()
    p.go_to(a)
    p.rest(0.3)
    expect(p.box.value == "see @la", p.box.value)
    expect(not listed(p.now), "going back to it opened the list")
    p.key("cmd+a")
    p.key("cmd+v")
    p.rest(0.3)
    expect(not listed(p.now), "a paste opened the list")


@check("6-30", "6-28", "D-6", web=True)
def escape_in_turn(p):
    "Escape closes the list that's open; only the next one stops the turn"
    p.mine()
    p.say("WORK 25")
    p.until(p.is_working, "working", 6)
    p.press(p.box)
    p.type("@la")
    p.need(" found")
    p.key("esc")
    p.until(lambda f: not f.find(" found"), "the list gone", 1)
    p.rest(0.6)
    p.key("cmd+a")
    p.key("backspace")
    p.until(p.is_working, "still working", 1)
    p.key("esc")
    p.done(5)


@check("6-22", "2-3", "6-23", "D-23")
def files_attached(p):
    "Pictures and files dropped show as chips, are taken off, and go with the message"
    p.mine()
    one, two = picture("harbour.png"), picture("lamp.png", 200, 300, (200, 80, 40))
    note = TMP / "notes on the lamp.pdf"
    note.write_bytes(b"%PDF-1.4\n%made up\n")
    p.press(p.box)
    p.verb(f"dropfiles Message <- {one} | {two} | {note}")
    p.need("Remove harbour.png", 4)
    p.need("Remove lamp.png")
    p.shot("composer-chips.png")
    p.press(p.need("Remove notes on the lamp.pdf"))
    p.until(lambda f: not f.find("notes on the lamp"), "it gone", 2)
    p.press(p.need("=lamp.png"))
    p.rest(0.6)
    p.shot("composer-large.png")
    p.key("esc")
    p.rest(0.6)
    words = p.fresh("two pictures")
    p.type(words)
    reads(p, words)                             # (the large picture gone, the box has the keys again)
    p.key("cmd+enter")
    p.until(lambda f: not f.find("Remove lamp.png"), "the chips gone", 1)
    p.until(lambda f: p.host_has(words) == 1, "the host to have it", 8)
    sent = next(r for r in p.rig.said(p.key_of_chat, "workshop") if words in str(r.get("message", "")) and r["type"] == "user")
    expect(sum(x.get("type") == "image" for x in sent["message"]["content"]) == 2, "its pictures aren't with it")
    p.shot("composer-sent.png")


def rough(name, w=2400, h=1500):
    """A PNG as heavy as a screenshot of a drawn scene: some of it can't be made smaller."""
    import random
    TMP.mkdir(parents=True, exist_ok=True)
    r = random.Random(name)
    low = bytes(b & 31 for b in range(256))
    rows = b"".join(b"\0" + r.randbytes(w * 3).translate(low) for _ in range(h)) if hasattr(r, "randbytes") else b"".join(b"\0" + r.getrandbits(w * 24).to_bytes(w * 3, "big").translate(low) for _ in range(h))
    part = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    at = TMP / name
    at.write_bytes(b"\x89PNG\r\n\x1a\n" + part(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + part(b"IDAT", zlib.compress(rows, 1)) + part(b"IEND", b""))
    return at


@check("2-20", s=120)
def large_pictures_queue(p):
    "Five heavy screenshots sent to a chat at work wait in its queue and go with their message after the turn"
    p.mine()
    all_ = [rough(f"scene-{n}.png") for n in range(5)]
    p.say("WORK 14")
    p.until(p.is_working, "working", 6)
    p.press(p.box)
    p.verb("dropfiles Message <- " + " | ".join(map(str, all_)))
    p.need("Remove scene-4.png", 30)
    words = p.fresh("five scenes")
    p.type(words)
    p.key("cmd+enter")
    p.until(lambda f: not f.find("Remove scene-0.png"), "the chips gone", 5)
    p.rest(2)
    expect(not p.now.find("Remove scene-0.png") and not p.now.find("invalid data type"), "it came back to the box")
    p.until(lambda f: p.host_has(words) == 1, "the host to have it once the turn's over", 40)
    sent = next(r for r in p.rig.said(p.key_of_chat) if words in json.dumps(r.get("message", "")) and r["type"] == "user")
    expect(sum(x.get("type") == "image" for x in sent["message"]["content"]) == 5, "its pictures aren't with it")


@check("10-27", web=True)
def long_paste(p):
    "A long paste is offered as a file over the box: named, edited, and what the agent's given; a short one isn't"
    if not os.environ.get("BAUDE_DAEMON"):
        raise NotBuilt("a host that takes files (BAUDE_DAEMON)")
    a = p.mine()
    own = p.key_of_chat
    long = "\n".join(f"{n} the lamp was lit at {n} past" for n in range(300))
    def paste(text):
        p.clips(text=text)
        p.rest(0.3)
        p.key("cmd+v")
    p.press(p.box)
    paste("a short one")
    p.rest(0.5)
    expect(not p.now.find("Attach as File"), "a short paste is offered as a file")
    p.key("cmd+a")
    p.key("backspace")
    p.type("why does ")
    paste(long)
    p.need("Attach as File", 4)
    p.shot("composer-paste-offer.png")
    expect("299 the lamp" in p.box.value, "the paste isn't in the box as ever")
    p.press(p.need("Keep it in the message"))
    p.until(lambda f: not f.find("Attach as File"), "the offer gone", 2)
    p.key("cmd+z")
    reads(p, "why does ")
    paste(long)
    p.press(p.need("Attach as File", 4))
    reads(p, "why does [pasted-text.txt]")
    p.type(" stop?")
    p.press(p.need("Rename or edit pasted-text.txt", 2))
    p.need("Attached Text", 2)
    p.rest(0.5)
    p.shot("composer-paste-open.png")
    p.key("cmd+a")
    p.type("lamp log")
    p.key("tab")
    p.type("edited: ")
    p.shot("composer-paste-edited.png")
    p.press(p.need("=Save"))
    p.need("Rename or edit lamp-log.txt", 2)
    reads(p, "why does [lamp-log.txt] stop?")
    p.mine()
    expect(not p.now.find("Rename or edit lamp-log.txt"), "it's in the other chat's box")
    p.go_to(a)
    p.press(p.box)
    p.shot("composer-paste-chip.png")
    p.key("cmd+enter")
    p.until(lambda f: any("why does [lamp-log.txt] stop?" in json.dumps(r.get("message", "")) for r in p.rig.said(own)), "the host to have it", 10)
    sent = next(r for r in p.rig.said(own) if "why does [lamp-log.txt]" in json.dumps(r.get("message", "")) and r["type"] == "user")
    said = json.dumps(sent["message"], ensure_ascii=False)
    path = said.split("Attached file: [")[1].split("](<")[1].split(">)")[0]
    expect("copied from" not in said, said[-300:])
    expect(path.endswith("/lamp-log.txt"), path)
    expect(pathlib.Path(path).read_text() == "edited: " + long, "the file isn't what was edited")


@check("6-9", "2-5", "D-13")
def files_kept(p):
    "What's attached is kept with the chat's draft, over switching"
    a = p.mine()
    p.press(p.box)
    p.type("with a picture")
    p.verb(f"dropfiles Message <- {picture('kept.png')}")
    p.need("Remove kept.png", 4)
    p.mine()
    expect(not p.now.find("Remove kept.png"), "it's in the other chat's box")
    p.go_to(a)
    p.need("Remove kept.png", 2)
    expect(p.box.value == "with a picture", p.box.value)


@check("6-5", "6-3", web=True)
def held_to_send_now(p):
    "Cmd+Enter held while the chat works sends it into the turn; tapped, it's queued"
    p.mine()
    p.say("WORK 25")
    p.until(p.is_working, "working", 6)
    words = p.fresh("right now")
    p.press(p.box)
    p.type(words)
    with p.held("cmd"):
        p.keep_down("enter", 1.3)
    p.until(lambda f: p.box.value == "", "the box empty", 2)
    given = lambda: [r for r in p.rig.said(p.key_of_chat, "workshop") if r.get("type") == "attachment" and words in str(r["attachment"].get("prompt"))]
    p.until(lambda f: given(), "it in the turn that's going on", 6)
    expect(p.is_working(), "the turn was stopped for it")


@check("2-5", "3-23", "4-26")
def two_windows(p):
    "Two windows on one chat have the same words, whichever they were typed in"
    a = p.mine()
    p.press(p.box)
    p.type("from the first")
    p.verb("opened 1")
    p.rest(1)
    expect(len(p.windows) > 1, "no second window")
    p.window(1)
    p.go_to(a)
    p.until(lambda f: p.box.value == "from the first", "its words in the second", 3)
    p.press(p.box)
    p.type(", and the second")
    p.window(0)
    p.until(lambda f: p.box.value == "from the first, and the second", "the second's words in the first", 3)


@check("2-5", "3-23", ways=(DARK,))
def goes_on_in_the_other(p):
    "What's begun in one window is gone on with in the other: the caret there is after it, not before"
    a = p.mine()
    p.press(p.box)
    p.verb("opened 1")
    p.rest(1)
    expect(len(p.windows) > 1, "no second window")
    p.window(1)
    p.go_to(a)
    p.press(p.box)
    p.type("begun here")
    p.window(0)
    p.until(lambda f: p.box.value == "begun here", "its words in the first", 3)
    p.type(", ended there")
    p.until(lambda f: "ended there" in p.box.value, "what's typed", 3)
    reads(p, "begun here, ended there")
    p.window(1)
    p.type(", and here")
    p.window(0)
    p.until(lambda f: "and here" in p.box.value, "what's typed", 3)
    reads(p, "begun here, ended there, and here")


@check("2-5", "3-23", "6-9", web="only", own=True, s=90)
def two_tabs(p):
    "Two tabs on one chat have the same words in its box, whichever they were typed in"
    a = p.mine()
    other = type(p)(p.rig, size=(1100, 760), name=p.name + "-two")
    try:
        other.go_to(a)
        p.press(p.box)
        p.type("from the first")
        other.until(lambda f: other.box.value == "from the first", "its words in the second", 5)
        other.press(other.box)
        other.key("cmd+right")
        other.type(", and the second")
        p.until(lambda f: p.box.value == "from the first, and the second", "the second's words in the first", 5)
    finally:
        other.quit()


@check("6-29", "6-30", web=True)
def permission_stopped(p):
    "Escape while a permission's asked refuses it and ends the turn, and it isn't said as the person's words"
    p.mine()
    p.say("ASK")
    p.need("=Allow", 6)
    p.press(p.box)
    p.key("esc")
    p.until(lambda f: not f.find("=Allow"), "the ask gone", 4)
    p.done(5)


@check("6-36", "D-44")
def new_session_keeps(p):
    "What's written and attached for a new session stays as its host is changed"
    p.press(p.any("=New session", "New session"))
    p.rest(0.4)
    p.type("for the attic")
    p.verb(f"dropfiles Message <- {picture('attic.png')}")
    p.need("Remove attic.png", 4)
    p.press(p.need("=local", inside=Rect(0, 0, p.side.right, 200)))
    p.press(p.need("Attic", last=True))
    p.rest(0.5)
    expect(p.box.value == "for the attic", p.box.value)
    p.need("Remove attic.png")
    p.shot("composer-new.png")
    p.until(lambda f: any("Attic" in l.text for l in f.lines if l.rect.y > p.box.rect.bottom), "its host under the box")
    p.key("cmd+enter")
    p.until(lambda f: p.box.value == "" and p.bubble("for the attic", f), "it said, the box empty", 2)
    h = p.rig.host("attic")
    try:
        p.until(lambda f: any(p.host_has("for the attic", host="attic", chat=c) == 1 for c in h.chats()), "it with the host it was changed to", 12)
    finally:
        h.close()


@check("4-19", "6-19", "2-4", "4-23", "5-40", ways=BOTH, web=True)
def styled_as_typed(p):
    "Markdown is styled as it's typed (its picture: .tmp/shots/styled_as_typed-*-look.png)"
    p.mine()
    p.press(p.box)
    p.type("# The lamp\n**Bold** and *slanted*, `code`, ~~gone~~ and @lamp.py https://example.com\n")
    p.type("- one\ntwo\n\n> said once\n\n```\nlet x = 1\n```\n")
    p.rest(0.3)
    p.shot(f"foot_fits-look.png")
    expect("**" in p.box.value or "Bold" in p.box.value, p.box.value)


@check("1-60", "6-14", "7-18", web=True)
def tallest(p):
    "Past its tallest the box scrolls, the caret always in sight, and no further than its last line"
    p.mine()
    p.press(p.box)
    for n in range(30):
        p.type(f"line {n}")
        if n < 29:
            p.key("shift+enter")
    p.until(lambda f: any(t.text.strip() == "line 29" for t in f.texts), "the last line typed", 8)
    p.settle(0.2, 4)
    box = p.box
    expect(200 <= box.rect.h <= 240, f"it's {box.rect.h} high")
    expect(p.now.find("line 29", kind="text", inside=box.rect), "its last line isn't in sight")
    p.scroll(box, 4000)
    p.rest(0.4)
    last = p.now.find("line 29", kind="text", inside=box.rect)
    expect(last and last.rect.bottom > box.rect.bottom - 60, "it scrolls past its last line")
    p.key("cmd+up")
    p.rest(0.2)
    expect(p.now.find("line 0", kind="text", inside=box.rect), "the caret went out of sight")


@check("6-31", "5-10", web=True)
def read_only(p):
    "A read-only session has no box, and has it back, with its words, when it's not any more"
    p.mine()
    p.press(p.box)
    p.type("kept meanwhile")
    p.rest(0.3)
    for there in (False, True):
        p.press(p.any("=Menu", "open-menu"))
        p.press(p.need("Read-only session"))
        p.until(lambda f: bool([c for c in f.controls if c.role == "field" and c.name == "Message"]) == there, "the box there" if there else "no box", 3)
    expect(p.box.value == "kept meanwhile", p.box.value)


@check("6-35", web=True)
def folder_said(p):
    "/cd moves the chat, and the foot says where it is"
    p.mine()
    p.press(p.box)
    home = p.rig.root / "home/projects/clock"
    p.type(f"/cd {home}")
    p.key("cmd+enter")
    p.until(lambda f: f.find("~/projects/clock", kind="control", last=True), "the new folder at the foot", 6)
    expect(p.box.value == "", p.box.value)


@check("B-24", ways=(DARK,))
def signs_out(p):
    "/logout signs this computer's Claude out, and says so; in a chat of another host it says to do it there"
    log = p.rig.root / "fake-claude.log"
    outs = lambda: log.read_text().count("SIGNED OUT") if log.exists() else 0
    p.mine()
    before = outs()
    def logout():
        p.press(p.box)
        p.type("/logout")
        p.key("cmd+enter")
    logout()
    p.show("Signed out of Claude", 8)
    expect(outs() == before + 1, f"Claude was asked {outs() - before} times")
    expect(p.box.value == "", p.box.value)
    p.press(p.any("=New session", "New session"))
    p.rest(0.4)
    p.press(p.need("=local", 4, inside=Rect(0, 0, p.side.right, 200)))
    p.press(p.need("Attic", last=True))
    p.until(lambda f: any("Attic" in l.text for l in f.lines if l.rect.y > p.box.rect.bottom), "its host under the box", 3)
    logout()
    p.show("signs out there: run claude auth logout on it", 4)
    p.rest(0.5)
    expect(outs() == before + 1, "this computer's was signed out for another's chat")


@check("P286-1", ways=(DARK,), web=True)
def window_known(p):
    "A new session's meter says what its model holds, once a chat on that model has said it"
    p.go_to("Repaint the hands")
    foot = lambda f: [l.text for l in f.lines if l.rect.y > p.box.rect.bottom and l.rect.x > p.box.rect.x]
    p.until(lambda f: any("/ 200k" in t for t in foot(f)), "the chat's own count under its box", 8)
    p.press("New session", inside=p.side)
    p.until(lambda f: any(t.strip() == "— / 200k" for t in foot(f)), "the model's window in a new session", 6)


def foot_wrong(f):
    """What of the line under the box, or of the box's buttons, is past the pane's edge or over another part."""
    boxes = [c for c in f.controls if c.role == "field" and c.name == "Message" and c.seen.w > 1]
    out = []
    for b in boxes:
        left, right = b.rect.x - 14, b.rect.right + 1.5
        row = sorted({(t.rect, t.seen, t.text) for t in f.texts if t.text.strip() and b.rect.bottom <= t.rect.cy <= b.rect.bottom + 40 and left <= t.rect.x < right + 9}, key=lambda t: t[0].x)
        if not any("/" in t and ("k" in t or "—" in t) and r.w > 20 for r, _, t in row):
            out.append("no meter")
        # (the meter clips its count, in the frames of a slide when the pane is narrower than that)
        out += [f"{t!r} ends {r.right - right:.0f} pt past the edge" for r, s, t in row if (s if "/" in t else r).right > right + 0.5]
        out += [f"{t!r} is over {u!r}" for (r, _, t), (q, _, u) in zip(row, row[1:]) if t != u and r.right > q.x + 1]
        out += [f"{c.name!r} ends past the edge" for c in f.controls if c.role == "button" and b.rect.y <= c.rect.cy <= b.rect.bottom + 40 and left <= c.rect.x < right and c.rect.right > right + 0.5]
    return out


@check("6-34", "D-27", web=True, s=100)
def foot_fits(p):
    "The line under the box stays in the pane: at any width, and in every frame of a side bar's slide"
    p.mine()
    p.say("BACKGROUND 60")
    p.until(lambda f: f.has("background process"), "what runs behind, under the box", 6)
    seen = 0

    def fine(when, fs):
        for f in fs:
            wrong = foot_wrong(f)
            expect(not wrong, f"{when}, frame {f.n}, {f.size}: {'; '.join(wrong[:4])}")

    for w in (1500, 1200, 980, 860, 780, 720, 640, 420):
        p.resize(w, 760)
        p.rest(0.1)
        fine(f"{w} wide", [p.now])
        if w < 700:
            continue
        p.shot(f"foot_fits-{w}.png") if w == 860 else None
        for way in ("opened", "shut"):
            t = p.watch()
            p.key("ctrl+opt+b")
            p.rest(0.45)
            t.stop()
            seen += len(t.frames)
            fine(f"{w} wide, the side panel being {way}", t.frames)
            # (it goes with the pane, frame by frame, and doesn't wait for the slide's end)
            wide = [(f.n, b.rect, m) for f in t.frames for b in f.controls if b.role == "field" and b.name == "Message" for m in [max((x.rect.right for x in f.texts if re.search(r"/ [\d.]+[kM]", x.text) and b.rect.bottom <= x.rect.cy <= b.rect.bottom + 40), default=0)]]
            expect(len({round(b.w) for _, b, _ in wide}) > 2, f"{w} wide, {way}: the box went from one width to the other in {len({round(b.w) for _, b, _ in wide})} steps of {len(t.frames)} frames")
            off = sorted({round(b.right - m) for _, b, m in wide if m})
            expect(not off or off[-1] - off[0] <= 2, f"{w} wide, {way}: the meter's end is {off} pt from the box's")
            if way == "opened" and w in (1200, 780):
                p.shot(f"foot_fits-{w}-side.png")
    expect(seen > 40, f"only {seen} frames of its slides came")


@check("2-6", "2-7", "6-7", s=60, web=True)
def queue_stays(p):
    "What's queued stays with its chat while another's open and over a restart, and goes when its turn's stopped"
    a = p.mine()
    key = p.key_of_chat
    p.say("SLOW 260")
    p.until(p.is_working, "working")
    one, two = p.fresh("first waiting"), p.fresh("next waiting")
    for t in (one, two):
        p.say(t)
        p.until(lambda f: p.bubble(t, f), t)
    p.mine()
    expect(not p.bubble(one), "it's queued in the other chat too")
    p.go(a)                                     # (go_to waits for it to be still)
    p.until(lambda f: p.bubble(one, f) and p.bubble(two, f), "both still queued")
    p.rest(1)
    p.again()
    p.go(a)
    p.until(lambda f: p.bubble(one, f) and p.bubble(two, f), "both queued after a restart", 6)
    expect(sum(one in l.text for l in p.read()) == 1, "it's there twice after a restart")
    p.press(p.box)
    p.key("esc")
    p.until(lambda f: p.host_has(one, chat=key) and p.host_has(two, chat=key), "both with the agent once it's stopped", 12)
    p.done()
    expect(p.host_has(one, chat=key) == 1 and p.host_has(two, chat=key) == 1, "said more than once")
    w = p.watch()
    p.rest(1)
    w.stop().never_twice(one, inside=p.pane)


@check("6-13", "5-45", "D-12", s=60)
def keys_back(p):
    "Whatever's opened over the chat gives the box its keys back as it closes"
    p.mine()
    p.on_model("Opus 5.6")
    p.press(p.box)
    said = "keys"
    p.type(said)
    p.verb(f"dropfiles Message <- {picture('keys.png')}")
    p.need("Remove keys.png", 4)
    away = lambda: p.key("esc")

    def after(what, open, close=away):
        nonlocal said
        open()
        p.rest(0.35)
        close()
        p.rest(0.35)
        said += "x"
        p.type("x")
        try:
            reads(p, said)
        except Wrong as x:
            raise Wrong(f"after {what}: {x}")

    after("a picture", lambda: p.press(p.need("=keys.png")))
    after("the palette", lambda: p.key("cmd+k"))
    after("the models", lambda: p.press(p.any("=Opus 5.6", "Opus 5.6", "Opus…", inside=Rect(p.edge, 0, 2000, 44))))
    after("the effort", lambda: p.press(p.any("=High effort", "=Medium effort", inside=Rect(p.edge, 0, 2000, 44))))
    after("the mode", lambda: p.press(p.need("=Manual", inside=Rect(p.edge, 0, 2000, 44))))
    after("the chat's menu", lambda: p.press(p.any("open-menu", "Menu", inside=Rect(p.edge, 0, 2000, 44))))
    after("the find bar", lambda: p.key("cmd+f"))


@check("6-15", "6-16", "6-18", "5-41", web=True)
def empty_box(p):
    "An empty box is a line high, its text and buttons on one middle, the text 10 pt in; typing doesn't move it"
    p.mine()
    p.press(p.box)
    p.rest(0.7)
    b = p.box
    at = p.until(lambda f: f.carets, "a caret", 2)[0][0]
    expect(abs(at.x - b.rect.x - 10) <= 1.6, f"the text starts {at.x - b.rect.x:.1f} pt in")
    expect(abs(at.cy - b.rect.cy) <= 1, f"the caret's {at.cy - b.rect.cy:+.1f} pt off the box's middle")
    send = p.any("Start voice", "=Send", inside=Rect(b.rect.x, b.rect.y - 4, b.rect.w + 20, b.rect.h + 8))
    expect(abs(send.rect.cy - b.rect.cy) <= 1, f"Send is {send.rect.cy - b.rect.cy:+.1f} pt off the box's middle")
    p.type("a line")
    expect(abs(p.box.rect.h - b.rect.h) < 0.1 and abs(p.box.rect.y - b.rect.y) < 0.1, "it moved as it was typed in")
    # (its buttons keep clear of the last line alone)
    p.key("cmd+a")
    p.type("word " * 60)
    p.rest(0.2)
    lines = [l for l in p.now.lines if l.rect.meets(p.box.rect) and "word" in l.text]
    expect(len(lines) >= 2, "it doesn't wrap")
    expect(max(l.rect.right for l in lines[:-1]) > send.rect.x, "its first lines stop short of the buttons")


@check("1-51", "6-38", "7-11", "6-37", "D-44", web=True)
def new_mode(p):
    "A new session has its model's own mode: Auto on Claude's, Manual on Codex's"
    head = Rect(p.edge, 0, 2000, 44)
    p.press(p.any("=New session", "New session"))
    p.rest(0.6)
    p.any("=Auto", inside=head)
    p.press(p.any("Opus", "Sonnet", "Haiku", "Fable", inside=head))
    p.rest(0.4)
    p.type("codex")
    p.rest(0.3)
    p.shot("composer-models.png")
    p.key("enter")
    p.until(lambda f: f.find("Codex", inside=head), "a Codex model in the header", 3)
    p.any("=Manual", inside=head)
    p.type("straight on")
    reads(p, "straight on")


@check("6-39", "6-37", "6-4", web=True)
def changed_mid_turn(p):
    "Effort, mode and model changed while it works lose nothing of the turn"
    p.mine()
    p.on_model("Opus 5.6")
    head = Rect(p.edge, 0, 2000, 44)
    p.say("SLOW 120")
    p.until(p.is_working, "working")
    for now, then in ((("=High effort", "=Medium effort"), "Low effort"), (("=Manual",), "Accept edits")):
        p.press(p.any(*now, inside=head))
        p.press(p.need(then))
        p.until(lambda f: f.find("=" + then, inside=head) or f.find("=" + now[0][1:], inside=head) is None and f.find(then[:4], inside=head), then + " in the header", 6)
        expect(p.is_working(), "the turn ended")
    p.done(25)
    words = p.fresh("and on")
    p.say(words)
    p.until(lambda f: p.host_has(words) == 1, "the next one with its host", 8)


@check("7-3", "6-32", own=True, ways=(DARK,), s=90)
def asleep(p):
    "A message to a chat whose subscription is off is queued whole, picture too, and goes when it's on again"
    p.mine()
    h = p.rig.host("workshop")
    h.ask("accounts", what="disable", id="", provider="claude", on=True)
    try:
        p.rest(1)
        words = p.fresh("when it's back")
        p.press(p.box)
        p.type(words)
        p.verb(f"dropfiles Message <- {picture('asleep.png')}")
        p.need("Remove asleep.png", 4)
        w = p.watch()
        p.key("cmd+enter")
        p.until(lambda f: p.bubble(words, f), "it queued")
        queued_over(p, words, ("Delete this queued message",))
        p.rest(1.5)
        w.stop().always(words, after=words)
        p.shot("composer-asleep.png")
        expect(p.host_has(words) == 0, "the agent has it already")
        expect(p.box.value == "", p.box.value)
    finally:
        h.ask("accounts", what="disable", id="", provider="claude", on=False)
        h.close()
    p.until(lambda f: p.host_has(words) == 1, "it with the agent once it's on again", 15)
    sent = next(r for r in p.rig.said(p.key_of_chat, "workshop") if words in str(r.get("message", "")) and r["type"] == "user")
    expect(any(x.get("type") == "image" for x in sent["message"]["content"]), "its picture isn't with it")


@check("2-39", "2-41", "2-43", "2-40", web=True)
def foot_says(p):
    "The line under the box: the count in its meter, short, with no word beside it, and not the model's name"
    p.mine()
    p.say(p.fresh("count me"))
    p.done()
    p.rest(0.5)
    low = [tidy(l.text) for l in p.now.lines if l.rect.y > p.box.rect.bottom and l.rect.x > p.edge]
    expect(any(re.search(r"[\d.]+[kM]? / [\d.]+[kM]", t) for t in low), f"no count in {low}")
    expect(not any(re.search(r"context|%|Opus|\d{5,}", t, re.I) for t in low), f"it says {low}")


@check("6-13", ways=(DARK,), web=True)
def tips_said(p):
    "Each button about the box says what it does under a resting hand"
    p.mine()
    p.press(p.box)
    p.type("something to send")
    for name, says in (("Attach", "or paste"), ("=Send", "New line")):
        p.hover(p.any(name))
        p.show(says, 3)


@check("D-13", "4-26", web=True)
def caret_kept(p):
    "The caret is where it was left when a chat's opened again"
    a = p.mine()
    p.press(p.box)
    p.type("the green lamp")
    p.key("left", 4)
    p.mine()
    p.go_to(a)
    p.type("old ")
    reads(p, "the green old lamp")


@check("6-9", "3-23", "4-26", "D-13", web=True)
def another_heads(p):
    "What's typed on another device is in the box at once, the caret going with the text; what's typed here isn't replaced; what was sent never comes back"
    p.mine()
    chat = p.key_of_chat
    chat = p.rig.ids.get(chat, chat)
    h = p.rig.host("workshop")
    # (each send starts the draft's next epoch, and in a long run the chat may have been written in)
    epoch = 0
    try:
        try:
            h.ask("draft_save", session=chat, text="from the phone", epoch=epoch, head="phone")
        except RuntimeError as e:
            epoch = int(re.search(r"'epoch': (\d+)", str(e))[1])
            h.ask("draft_save", session=chat, text="from the phone", epoch=epoch, head="phone")
        reads(p, "from the phone", 4)
        p.press(p.box)
        p.key("cmd+right")
        p.type(" and the desk")
        reads(p, "from the phone and the desk")
        p.rest(1)
        h.ask("draft_save", session=chat, text="And from the phone and the desk", epoch=epoch, head="phone")
        reads(p, "And from the phone and the desk", 4)
        p.type("!")
        reads(p, "And from the phone and the desk!")
        p.key("cmd+enter")
        p.until(lambda f: p.box.value == "", "the box empty", 2)
        p.until(lambda f: p.host_has("And from the phone and the desk!") == 1, "it with its host", 10)
        try:                                    # (a save of before the send, late)
            h.ask("draft_save", session=chat, text="And from the phone and the desk", epoch=epoch, head="phone")
        except RuntimeError:
            pass
        p.rest(1)
        expect(p.box.value == "", f"what was sent is back in the box: {p.box.value!r}")
    finally:
        h.close()


@check("6-35", "D-44", "1-39", ways=(DARK,), s=60)
def new_in_folder(p):
    "A new session starts in the folder picked under its box, and its foot says so"
    at = pathlib.Path(p.rig.env("workshop")["HOME"]) / "projects/kites"
    at.mkdir(parents=True, exist_ok=True)
    p.more["BAUDE_PICK"] = str(at)
    p.again()
    p.press(p.any("=New session", "New session"))
    p.rest(0.4)
    p.type("wind and string")
    p.press(p.need("Folder"))
    p.until(lambda f: any("kites" in l.text for l in f.lines if l.rect.y > p.box.rect.bottom), "the folder under the box", 4)
    reads(p, "wind and string")
    words = p.fresh("which way is the wind")
    p.key("cmd+a")
    p.type(words)
    p.key("cmd+enter")
    p.until(lambda f: p.bubble(words, f), words)
    p.done()
    h = p.rig.host("workshop")
    try:
        p.until(lambda f: any(c.get("cwd", "").endswith("/kites") for c in h.chats().values()), "a chat in that folder", 8)
        there = [c for c in h.chats().values() if c.get("cwd", "").endswith("/kites")]
        expect(len(there) == 1, f"{len(there)} chats are in that folder")
        p.until(lambda f: p.host_has(words, chat=there[0]["id"]) == 1, "the message in it", 10)
    finally:
        h.close()


@check("10-90", s=150)
def any_number_of_pictures(p):
    "Sixty pictures go with one message, none left out: what doesn't fit in it goes as files its agent's told of, each whole"
    if not os.environ.get("BAUDE_DAEMON"):
        raise NotBuilt("a host that takes files (BAUDE_DAEMON)")
    p.mine()
    own = p.key_of_chat
    many = [rough(f"heavy-{n}.png", 1500, 1000) for n in range(18)] + [picture(f"many-{n}.png", 40 + n, 40) for n in range(42)]
    p.press(p.box)
    words = p.fresh("all sixty")
    p.type(words)
    p.verb("dropfiles Message <- " + " | ".join(map(str, many)))
    p.need("Remove heavy-17.png", 60)
    p.rest(3)
    expect(p.box.rect.bottom < p.now.size[1] and p.box.value == words, "the pictures pushed the box out of sight")
    p.shot("composer-sixty.png")
    p.key("cmd+enter")
    p.until(lambda f: not f.find("Remove heavy-0.png"), "the chips gone", 5)
    has = lambda: [r for r in p.rig.said(own) if words in json.dumps(r.get("message", "")) and r["type"] == "user"]
    p.until(lambda f: has(), "the host to have it", 60)
    p.rest(1)
    said = has()[0]["message"]["content"]
    shown = sum(x.get("type") == "image" for x in said)
    told = [t.split(">)")[0] for t in "".join(x.get("text", "") for x in said).split("](<")[1:]]
    files = [t for t in told if "/image-" in t]
    expect(shown >= 10 and files and shown + len(files) == 60, f"{shown} pictures and {len(files)} files of 60")
    for t in files:
        n = int(t.split("/image-")[1].split("-")[0])
        expect(pathlib.Path(t).read_bytes() == many[n - 1].read_bytes(), f"{t} isn't picture {n}")
    p.shot("composer-sixty-sent.png")


@check("8-6", own=True, ways=(DARK, LIGHT), s=90)
def named_past_what_fits(p):
    "Pictures a message can't hold go as files, and its words still draw each of them where they name it"
    if not os.environ.get("BAUDE_DAEMON"):
        raise NotBuilt("a host that takes files (BAUDE_DAEMON)")
    p.mine()
    own = p.key_of_chat
    many = [rough(f"heavy-{n}.png", 1500, 1000) for n in range(14)]
    p.press(p.box)
    p.verb("dropfiles Message <- " + " | ".join(map(str, many)))
    p.need("Remove heavy-13.png", 60)
    words = p.fresh("named")
    p.type(words + " " + " ".join(f"one [Image {n}]" for n in range(1, 15)))
    p.key("cmd+enter")
    has = lambda: [r for r in p.rig.said(own) if words in json.dumps(r.get("message", "")) and r["type"] == "user"]
    p.until(lambda f: has(), "the host to have it", 60)
    drawn = lambda f: [x for x in f.raw["pic"] if x[0] > p.box.rect.x and x[2] < 20 and x[3] < 20 and x[1] < p.box.rect.y]
    try:
        p.until(lambda f: len(drawn(f)) == 14, "every picture drawn where it's named", 12)
    finally:
        p.shot("composer-named-past.png")


def any_files():
    """A film, and a list in a file of a name with spaces: neither is a kind the model is shown."""
    film, note = picture("walk.png").with_name("walk.mp4"), TMP / "notes, to read.md"
    film.write_bytes(os.urandom(3_000_000))
    note.write_text("# Lamps\n\n- one\n")
    return film, note


@check("8-6", "6-22", own=True, ways=(DARK, LIGHT), s=90)
def file_here(p):
    "A file of any kind dropped in a chat on this computer is a chip, not its path in the box; it goes with the message, a copy its agent's told of"
    if not os.environ.get("BAUDE_DAEMON"):
        raise NotBuilt("a host that takes files (BAUDE_DAEMON)")
    film, note = any_files()
    p.mine()
    words = p.fresh("both of these")
    p.press(p.box)
    p.type(words)
    p.verb(f"dropfiles Message <- {film} | {note}")
    p.until(lambda f: f.find(f"Remove {film.name}") or str(film) in (p.box.value or ""), "it, one way or the other", 8)
    reads(p, words)
    p.see(f"Remove {film.name}")
    p.see(f"Remove {note.name}")
    p.shot(f"file-here-{p.name}.png")
    p.key("cmd+enter")
    p.until(lambda f: all(f.find(n, kind="text", inside=p.pane) for n in (film.name, note.name)), "its message, showing them", 20)
    expect(not p.now.has("Attached file:", p.pane), "what its agent's told is read in the message")
    p.until(lambda f: p.host_has(words) == 1, "its host to have it", 10)
    said = next(json.dumps(r["message"], ensure_ascii=False) for r in p.rig.said(p.key_of_chat) if words in str(r.get("message", "")) and r["type"] == "user")
    expect(f"copied from `{film}`" in said and said.count("Attached file:") == 2, f"what its agent's told: {said}")
    for one in (film, note):
        there = [f for f in p.rig.root.rglob(f"{one.stem[:4]}*{one.suffix}") if "attachments" in str(f) or "-files" in str(f)]
        expect(len(there) == 1 and there[0].read_bytes() == one.read_bytes(), f"{one.name} isn't there whole and once: {there}")
    p.shot(f"file-here-sent-{p.name}.png")


@check("6-22", own=True, ways=(DARK,), s=120)
def file_to_far(p):
    "A file of any kind goes to a chat on another host with its message, though the link's lost midway: how far it's got is said, it's there whole, and its agent's told where"
    if not os.environ.get("BAUDE_DAEMON"):
        raise NotBuilt("a host that takes files (BAUDE_DAEMON)")
    film = p.rig.root / "apps" / p.name / "lanterns.bin"
    film.write_bytes(os.urandom(3_000_000))
    p.go_to("Sweep the attic stairs")
    p.settle(0.3, 4)
    words = p.fresh("what is in this")
    p.press(p.box)
    p.type(words)
    p.verb(f"dropfiles Message <- {film}")
    p.need("Remove lanterns.bin", 6)
    reads(p, words)
    p.rig.link("far", "slow")
    p.key("cmd+enter")
    said = lambda f: next((l.text for l in f.lines if "Sending lanterns.bin" in l.text), None)
    p.until(said, "how far it's got", 8)
    p.until(lambda f: said(f) and "Sending lanterns.bin: 0 " not in said(f), "it get further", 20)
    p.shot(f"file-to-far-{p.name}.png")
    p.rig.link("far", "cut")
    p.rest(1.5)
    p.rig.link("far", "ok")
    p.until(lambda f: any(l.text.strip() == "lanterns.bin" and l.rect.meets(p.pane) for l in f.lines), "its message, showing it", 40)
    p.until(lambda f: not said(f), "nothing more said of it going", 5)
    p.done(20)
    there = [f for f in p.rig.root.rglob("lanterns*.bin") if "attachments" in str(f) or "-files" in str(f)]
    expect(len(there) == 1 and there[0].read_bytes() == film.read_bytes(), f"it isn't there whole and once: {there}")
    p.shot(f"file-to-far-there-{p.name}.png")


def huge(at, n=150):
    """A film nobody can play, of `n` MB, no two of them alike."""
    one = os.urandom(1 << 20)
    with open(at, "wb") as f:
        for k in range(n):
            f.write(k.to_bytes(4, "big") + one[4:])
    return at


def far_files(p, stem):
    """Where the hosts have what was sent of that name."""
    return [f for f in p.rig.root.rglob(f"{stem}*") if ("attachments" in str(f) or "-files" in str(f)) and f.is_file()]


def same(a, b):
    def sum_of(at):
        h = hashlib.sha256()
        with open(at, "rb") as f:
            while part := f.read(1 << 20):
                h.update(part)
        return h.digest()
    return sum_of(a) == sum_of(b)


@check("6-22", "8-6", "10-8", own=True, ways=(DARK,), s=240)
def huge_to_far(p):
    "A film of 150 MB goes to a chat on another host over a slow link: how far it's got is said, Cancel brings it and its words back, and sent again it goes on after its host was gone, whole"
    if not os.environ.get("BAUDE_DAEMON"):
        raise NotBuilt("a host that takes files (BAUDE_DAEMON)")
    film = huge(p.rig.root / "apps" / p.name / "ballroom.mkv")
    p.go_to("Sweep the attic stairs")
    p.settle(0.3, 4)
    words = p.fresh("cut the start off")
    p.press(p.box)
    p.type(words)
    p.verb(f"dropfiles Message <- {film}")
    p.need("Remove ballroom.mkv", 6)
    p.rig.link("far", "slow", "12000000")
    p.key("cmd+enter")
    far = lambda f: next((float(m[1]) for l in f.lines if (m := re.search(r"Sending ballroom.mkv: ([0-9.]+) MB of 157", l.text))), None)
    p.until(lambda f: (far(f) or 0) > 8, "how far it's got", 30)
    p.shot(f"huge-to-far-{p.name}.png")
    p.press("=Cancel", inside=p.pane)
    p.need("Remove ballroom.mkv", 4)
    reads(p, words)
    expect(far(p.now) is None, "it's still said to be going")
    p.key("cmd+enter")
    p.until(lambda f: (far(f) or 0) > 30, "it going again", 40)
    p.rig.link("far", "cut")
    p.rest(4)
    p.rig.link("far", "slow", "40000000")
    p.until(lambda f: any(l.text.strip().startswith("ballroom") and l.rect.meets(p.pane) for l in f.lines), "its message, showing it", 90)
    p.done(20)
    there = far_files(p, "ballroom")
    expect(len(there) == 1 and same(there[0], film), f"it isn't there whole and once: {there}")


@check("5-1", "6-22", "D-1")
def picture_stays(p):
    "A picture sent with words, or alone, stands where it will stay from the first frame, over the words"
    p.mine()
    words = p.fresh("look at this")
    p.press(p.box)
    p.type(words)
    p.verb(f"dropfiles Message <- {picture('stays.png')}")
    p.need("Remove stays.png", 4)
    w = p.watch()
    p.key("cmd+enter")
    p.until(lambda f: p.bubble(words, f), words)
    p.shot("composer-picture-going.png")
    p.until(lambda f: p.host_has(words) == 1, "it with its host", 10)
    p.done()
    p.rest(0.5)
    p.shot("composer-picture-said.png")
    sent = lambda f: f.find(words, kind="text", inside=p.pane)
    w.stop().always(words, after=sent, inside=p.pane).one_way(words, after=sent, kind="text", inside=p.pane)
    p.say("SLOW 200")
    p.until(p.is_working, "working")
    words = p.fresh("and this")
    p.press(p.box)
    p.type(words)
    p.verb(f"dropfiles Message <- {picture('queued.png')}")
    p.need("Remove queued.png", 4)
    p.key("cmd+enter")
    p.until(lambda f: p.bubble(words, f), words)
    p.rest(0.5)
    p.shot("composer-picture-queued.png")


@check("1-54", "6-33", web=True)
def exhausted(p):
    "Context Exhausted is said in plain grey over the box and nothing goes, till the model takes more"
    p.mine()
    p.on_model("Opus 5.6")
    p.say("FILL 210")
    said = p.see("Context Exhausted", 10)
    r, g, b = (int(said.words[0].ink[i:i + 2], 16) for i in (0, 2, 4)) if said.words else (0, 0, 0)
    expect(max(r, g, b) - min(r, g, b) < 24, f"it's not grey: {said.words[0].ink if said.words else ''}")
    expect(said.rect.bottom <= p.box.rect.y + 1, "it isn't over the box")
    words = p.fresh("does this go")
    p.press(p.box)
    p.type(words)
    p.key("cmd+enter")
    p.rest(1)
    expect(p.box.value == words, f"the box has {p.box.value!r}")
    expect(p.host_has(words) == 0, "it went")
    p.on_model("Sonnet 5.5")
    p.gone("Context Exhausted", 6)
    p.press(p.box)
    p.key("cmd+enter")
    p.until(lambda f: p.host_has(words) == 1, "it with its host once the model takes it", 10)


@check("1-59", "1-60", own=True, ways=(DARK,), web=True)
def at_on_a_slow_host(p):
    "@ on a slow host lists what's known at once, and the rest as it comes, each row where it was"
    p.mine()
    p.rig.link("near", "slow")
    p.press(p.box)
    w = p.watch()
    p.type("@")
    p.until(lambda f: f.find("found", kind="text"), "the list, before its host has answered", 0.6)
    p.type("lamp")
    p.need("=lamp.py", 8, kind="control")
    p.key("enter")
    reads(p, "@lamp.py ")
    w.stop().never_blank(inside=p.pane)


@check("2-44", "6-40", web=True)
def models_listed(p):
    "Each model's in the list once, by its readable name, and the bolt for fast mode is there only for one that has it"
    p.mine()
    head = Rect(p.edge, 0, 2000, 44)
    p.on_model("Opus 5.6")
    head = Rect(0, 0, 2000, 44)                 # (a narrow window's header starts over the list)
    p.until(lambda f: f.find("fast", inside=head) or f.find("Fast", inside=head), "the bolt for a model with it", 6)
    p.press(p.any("Opus 5.6", "Opus…", inside=head))
    row = p.need("Haiku 4.5", inside=Rect(0, 48, 2000, 2000))
    p.rest(0.3)
    lines = [l for l in p.now.lines if l.rect.y > 48]
    column = next(l.rect.x for l in lines if l.text.strip() == "Haiku 4.5")
    for n in ("Opus 5.6", "Sonnet 5.5", "Haiku 4.5"):
        there = [l for l in lines if l.text.strip() == n and abs(l.rect.x - column) < 2]
        expect(len(there) == 1, f"{n} is in the list {len(there)} times")
    expect(not any("claude-" in l.text and abs(l.rect.x - column) < 60 for l in lines), "a model goes by its id")
    p.press(row)
    p.until(lambda f: f.find("Haiku", inside=head), "Haiku in the header", 6)
    p.rest(0.5)
    expect(not p.now.find("fast", inside=head) and not p.now.find("Fast", inside=head), "a bolt for a model without it")


@check("6-34", "6-17", "6-15", s=60, web=True)
def larger(p):
    "However far the chat is zoomed the empty box's hint, its caret and its button share a middle, and a long line under it fits"
    long = pathlib.Path(p.rig.env("workshop")["HOME"]) / "projects/the-keeper-of-the-harbour-lights-and-everything-that-comes-with-them"
    long.mkdir(parents=True, exist_ok=True)
    p.mine()
    p.press(p.box)
    p.type(f"/cd {long}")
    p.key("cmd+enter")
    p.until(lambda f: any("the-keeper" in l.text for l in f.lines if l.rect.y > p.box.rect.bottom), "the long folder under the box", 6)
    p.say("AGENTS 5 40")
    p.until(lambda f: f.has("subagent"), "what runs behind, under the box", 8)
    try:
        for k in ("cmd+-", "cmd+0", "cmd+=", "cmd+=", "cmd+="):
            p.key(k)
            p.rest(0.4)
            p.press(p.box)
            p.rest(0.1)
            b = p.box
            at = p.until(lambda f: f.carets, "a caret", 2)[0][0]
            hint = next((l for l in p.now.lines if l.seen.w > 1 and b.rect.x <= l.rect.x < b.rect.x + 30 and b.rect.y <= l.rect.cy <= b.rect.bottom), None)
            expect(abs(at.cy - b.rect.cy) <= 1, f"{k}: the caret's {at.cy - b.rect.cy:+.1f} pt off the box's middle")
            plus = next(c for c in p.now.controls if c.role == "button" and c.rect.x > b.rect.right - 120 and b.rect.y <= c.rect.cy <= b.rect.bottom)
            expect(abs(plus.rect.cy - at.cy) <= 1, f"{k}: the + is {plus.rect.cy - at.cy:+.1f} pt off the line's middle")
            expect(not hint or abs(hint.rect.cy - at.cy) <= 1.5, f"{k}: the hint is {hint.rect.cy - at.cy if hint else 0:+.1f} pt off the caret")
            for w in (1200, 800, 640):
                p.resize(w, 760)
                p.rest(0.15)
                wrong = foot_wrong(p.now)
                expect(not wrong, f"{k}, {w} wide: {'; '.join(wrong[:4])}")
                if w == 800:
                    p.shot(f"foot-large{k[4:]}.png")
            p.resize(1100, 760)
    finally:
        p.key("cmd+0")


@check("6-21", "6-22", "2-3", web=True)
def pasted(p):
    "A copied picture pasted is a chip and goes with the message; a page's words come with their marks; words alone as they are"
    p.mine()
    def clip(**what):
        p.clips(**what)
        p.rest(0.3)
        p.press(p.box)
        p.key("cmd+v")
    clip(text="Lamp oil, by hand", html="<p><b>Lamp</b> oil, <i>by hand</i></p><ul><li>one tin</li><li>two wicks</li></ul>")
    p.until(lambda f: "two wicks" in p.box.value, "the page's words", 4)
    v = p.box.value
    expect("**Lamp** oil" in v and "one tin\n" in v and "• two wicks" in v, f"its marks aren't there: {v!r}")
    p.key("cmd+z")
    reads(p, "")
    clip(text="**as it is**  here")
    reads(p, "**as it is**  here")
    p.key("cmd+a")
    p.key("backspace")
    clip(png=str(picture("copied.png", 300, 180, (160, 90, 30))))
    p.need("Remove ", 5)
    words = p.fresh("what's in it")
    p.type(words)
    p.key("cmd+enter")
    p.until(lambda f: p.host_has(words) == 1, "it with its host", 10)
    sent = next(r for r in p.rig.said(p.key_of_chat, "workshop") if words in str(r.get("message", "")) and r["type"] == "user")
    expect(any(x.get("type") == "image" for x in sent["message"]["content"]), "the picture isn't with it")


@check("5-6", "6-23", "D-3", ways=(DARK,), own=True, s=60)
def refused_back(p):
    "Refused, a message is back in its box whole: its words before those typed since, its picture on it, and why, once"
    p.mine()
    words = p.fresh("open the shed")
    p.press(p.box)
    p.type(words)
    p.verb(f"dropfiles Message <- {picture('shed.png')}")
    p.need("Remove shed.png", 4)
    p.rig.link("near", "refuse", words)
    p.key("cmd+enter")
    p.until(lambda f: p.box.value == "" and not f.find("Remove shed.png"), "the box empty, its picture not to be taken off", 1.5)
    p.type("two more")
    p.until(lambda f: p.box.value.startswith(words), "it back in the box", 8)
    expect(p.box.value == f"{words}\n\ntwo more", f"the box has {p.box.value!r}")
    p.need("Remove shed.png", 2)
    p.show("the shed is locked")
    expect(p.now.all.count("the shed is locked") == 1, "why is said more than once")
    expect(not p.bubble(words), "it's in the chat too")
    p.shot("composer-refused.png")
    p.key("cmd+enter")
    p.until(lambda f: p.host_has("two more") == 1, "it with its host, sent again", 10)
    sent = next(r for r in p.rig.said(p.key_of_chat, "workshop") if words in str(r.get("message", "")) and r["type"] == "user")
    expect(any(x.get("type") == "image" for x in sent["message"]["content"]), "the picture isn't with it")


@check("3-54", "5-18", "1-39", "6-299", ways=BOTH, s=60)
def folder_elsewhere(p):
    "Another host's folder is typed or picked from what's there, by a file chooser's keys, and a new session starts in it"
    home = pathlib.Path(p.rig.env("attic")["HOME"])
    for d in ("sails/jib", "sails/spinnaker", "sails/storm", ".hidden-sails"):
        (home / d).mkdir(parents=True, exist_ok=True)
    p.press(p.any("=New session", "New session"))
    p.rest(0.4)
    p.press(p.need("=local", inside=Rect(0, 0, p.side.right, 200)))
    p.press(p.need("Attic", last=True))
    p.rest(0.5)
    p.type("trim them")
    p.press(p.need("Folder"))
    p.show("Open a folder on Attic", 3)
    path = lambda f=None: next((c.value for c in (f or p.now).controls if c.role == "field" and c.name != "Message" and c.value.startswith(("/", "~"))), None)
    def at(ending, what):
        try:
            p.until(lambda f: (path(f) or "").endswith(ending), what, 4)
        except Wrong:
            raise Wrong(f"{what}: the path is {path()!r}, not …{ending}")
    p.key("cmd+shift+h")
    p.need("=sails", 4)
    expect(not p.now.find("=.hidden-sails"), "a hidden folder is there")
    p.key("cmd+shift+.")
    p.need("=.hidden-sails", 4)
    p.key("cmd+shift+.")
    p.until(lambda f: not f.find("=.hidden-sails"), "the hidden one gone", 4)
    p.type("sai")
    p.until(lambda f: f.find("=sails") and not f.find("=.."), "only what it begins", 4)
    p.key("tab")
    at("/sails/", "Tab on the one there is")
    p.need("=spinnaker", 4)
    p.shot("composer-folder.png")
    p.key("down")
    p.key("enter")
    at("/sails/jib/", "Down and Enter")
    p.rest(0.5)
    p.key("cmd+up")
    at("/sails/", "Cmd+Up")
    p.need("=spinnaker", 4)
    p.type("s")
    p.until(lambda f: not f.find("=jib"), "those that begin with s", 4)
    p.press(p.need("=storm"))
    at("/sails/storm/", "a press on one")
    p.key("esc")
    p.until(lambda f: not f.has("Open a folder on Attic"), "it closed", 2)
    p.type("!")
    reads(p, "trim them!")
    p.press(p.need("Folder"))
    p.show("Open a folder on Attic", 3)
    p.key("cmd+a")
    p.type("~/sails/jib")
    p.key("enter")
    p.until(lambda f: any("sails/jib" in l.text for l in f.lines if l.rect.y > p.box.rect.bottom), "the folder under the box", 4)
    p.key("cmd+enter")
    h = p.rig.host("attic")
    try:
        p.until(lambda f: any(c.get("cwd", "").endswith("/sails/jib") for c in h.chats().values()), "a chat there, in that folder", 12)
    finally:
        h.close()


@check("6-26", web=True)
def lists_compact(p):
    "The / and @ lists are compact: rows of 23 to 26 points, close under each other, in plain weight"
    p.mine()
    p.press(p.box)
    for sign in "/@":
        p.type(sign)
        rows = p.until(lambda f: (lambda r: r if len(r) > 2 else None)([c for c in f.controls if c.role in ("option", "menuitem", "listitem", "button") and c.rect.bottom <= p.box.rect.y + 2 and c.rect.y > 60 and c.rect.x > p.edge and c.rect.w > 150 and c.rect.h < 60]), f"the list after {sign}", 6)
        p.rest(0.4)
        p.shot(f"compact-{'slash' if sign == '/' else 'at'}-{p.name}.png")
        ys = sorted({round(c.rect.y, 1) for c in rows})
        steps = [b - a for a, b in zip(ys, ys[1:])]
        expect(steps and all(22.5 <= s <= 26 for s in steps if s < 40), f"after {sign} its rows are {steps} apart")
        p.key("esc")
        p.key("backspace")
        p.rest(0.2)


@check("P265-1", "6-13", web=True)
def box_menu(p):
    "A right press in the message box has Cut, Copy, Paste and Select All, each does it, and the box has the keys after"
    p.mine()
    p.press(p.box)
    words = p.fresh("carry the lamp")
    p.type(words)
    edge = lambda: (p.box.rect.right - 140, p.box.rect.cy)
    def picks(name):
        p.right(edge())
        p.press(p.need("=" + name, 3))
        p.gone("=Select All", 2)
    p.right(edge())
    p.need("=Paste", 3)
    p.shot(f"box-menu-{p.name}.png")
    p.key("esc")
    p.gone("=Select All", 2)
    picks("Select All")
    p.right((p.box.rect.x + 40, p.box.rect.cy))     # (on what's selected: it stays so)
    p.press(p.need("=Cut", 3))
    reads(p, "")
    picks("Paste")
    reads(p, words)
    p.type("!")
    reads(p, words + "!")


@check("P441-1", web=True)
def archived_kept(p):
    "An archived chat has no message box, and Read-only in the menu is ticked and can't be taken off; back from the archive it can"
    title = p.mine()
    p.rig.host().ask("archive", session=p.rig.ids[p.key_of_chat])
    p.until(lambda f: not any(c.role == "field" and c.name == "Message" for c in f.controls), "the box gone", 5)
    row = lambda f: next((l for l in f.lines if l.text.strip().startswith("Read-only")), None)
    p.press(p.any("=Menu", "open-menu"))
    r = p.until(row, "Read-only in the menu", 3)
    p.shot(f"archived-menu-{p.name}.png")
    dim = {w.ink for w in r.words}
    p.press((r.rect.cx, r.rect.cy))
    p.rest(0.4)
    p.key("esc")
    p.rest(0.3)
    p.rig.host().ask("unarchive", session=p.rig.ids[p.key_of_chat])
    p.until(lambda f: any(c.role == "field" and c.name == "Message" for c in f.controls), "the box back", 5)
    p.press(p.any("=Menu", "open-menu"))
    r = p.until(row, "Read-only in the menu", 3)
    expect({w.ink for w in r.words} != dim, "Read-only looks the same as while it was archived")
    p.key("esc")


@check("P412-1", s=60, settings={"text_scale": 2.0, "icon_scale": 1.0})
def largest_text(p):
    "At the largest text and the smallest icons the box's buttons are on the middle of its one line, and of the last of several"
    p.mine()
    p.press(p.box)
    line = p.until(lambda f: f.carets, "a caret", 2)[0][0]
    expect(line.h > 28, f"its line is only {line.h:.0f} tall: the text isn't large")
    def level(what):
        p.rest(0.4)
        b, at = p.box.rect, p.now.carets[0][0]
        for c in [c for c in p.now.controls if c.role == "button" and c.rect.x > b.right - 140 and b.y <= c.rect.cy <= b.bottom]:
            expect(abs(c.rect.cy - at.cy) <= 1, f"{what}: {c.name or 'a button'} is {c.rect.cy - at.cy:+.1f} pt off the line's middle")
    level("empty")
    p.type("one")
    level("one line")
    for _ in range(2):
        p.key("enter")
        p.type("and on")
    level("three lines")
    p.shot(f"largest-text-{p.name}.png")


@check("5-5", own=True, ways=(DARK,), s=110)
def host_removed(p):
    "A host removed: what was kept to send to it is dropped, and neither tried nor kept over two starts"
    p.go_to("Sweep the attic stairs")
    p.settle(0.3, 4)
    p.rig.link("far", "cut")
    p.rest(1)
    words = p.fresh("sweep them twice")
    p.say(words)
    p.until(lambda f: p.bubble(words, f), "it kept in sight", 5)
    own = p.rig.root / "apps" / p.name / "app"
    has = lambda: [f.name for f in own.rglob("*") if f.is_file() and words in f.read_text(errors="replace")]
    p.until(lambda f: has(), "it kept on this computer", 6)
    p.key("cmd+k"); p.see("out of", 6)
    p.type("Mesh"); p.settle(0.2, 4)
    p.key("enter")
    row = p.see("=Attic", 8, kind="text", last=True).rect
    p.press(p.until(lambda f: max((t for t in f.texts if t.icon and abs(t.rect.cy - row.cy) < 14 and t.rect.x > row.x), key=lambda t: t.rect.x, default=None), "its Remove", 4))
    p.see("Remove Attic?", 4)
    p.shot(f"host-removed-{p.name}.png")
    p.press(p.see("=Remove", role="button", last=True))
    p.gone("Remove Attic?", 4)
    p.key("esc")
    p.until(lambda f: not f.find("Sweep the attic stairs", inside=p.side), "its chats gone", 5)
    for _ in range(2):
        p.rest(1)
        p.again()
        p.see("=New session", 15)
        expect(not has(), f"it's still kept, in {has()}")
        expect(not p.now.find("Sweep the attic stairs", inside=p.side), "its chats are back")
    p.rig.link("far", "ok")
    p.rest(5)
    expect(not any(words in json.dumps(r) for r in p.rig.said("attic/stairs" if "attic/stairs" in p.rig.ids else next(k for k in p.rig.ids if k.startswith("attic/") and k != "attic/willow"), "attic")), "it was sent all the same")


def on_model_of(p, key, model):
    """A chat put on that model on its host's disk, as a host that had it once would: its title."""
    kept = p.rig.ids[key]
    title = p.rig.host("workshop").chats()[kept]["title"]
    p.rig.stop("workshop")
    at = next(p.rig.root.rglob(f"server/sessions/{kept}.json"))
    at.write_text(json.dumps({**json.loads(at.read_text()), "model": model}))
    p.rig.start("workshop"); p.rig.save(); p.rig.ready(("workshop",))
    return title


def offers(p, model):
    """An Ollama of Workshop's own, made up, that has that model, from the host's next start on; the server, to be shut down."""
    import http.server, threading

    class Ollama(http.server.BaseHTTPRequestHandler):
        def answer(self):
            self.rfile.read(int(self.headers.get("Content-Length") or 0))
            said = {"/api/version": {"version": "0.9.0"}, "/api/tags": {"models": [{"name": model, "model": model, "digest": "d" * 64, "size": 1000}]}, "/api/ps": {"models": []},
                    "/api/show": {"capabilities": ["completion", "tools"], "model_info": {"general.architecture": "lantern", "lantern.context_length": 200_000}}}.get(self.path)
            body = json.dumps(said or {}).encode()
            self.send_response(200 if said else 404)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)
        do_GET = do_POST = answer

        def log_message(self, *_): pass

    web = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Ollama)
    threading.Thread(target=web.serve_forever, daemon=True).start()
    p.rig.stop("workshop")
    at = pathlib.Path(p.rig.env("workshop")["XDG_CONFIG_HOME"]) / "baude/settings.json"
    at.parent.mkdir(parents=True, exist_ok=True)
    kept = json.loads(at.read_text()) if at.exists() else {}
    at.write_text(json.dumps({**kept, "ollama_url": f"http://127.0.0.1:{web.server_address[1]}"}))
    p.rig.start("workshop"); p.rig.save(); p.rig.ready(("workshop",))
    return web


@check("1-61", "2-42", own=True, ways=(DARK,), s=170)
def model_gone(p):
    "A chat whose model no host has says it's unavailable, sends nothing and keeps what's typed, till it's there again; run on the person's own machine it reads '$0.00 (local)', a paid one what it cost"
    p.mine()
    p.say("Wind the clock")
    p.done()
    foot = lambda f: Rect(p.edge, f.size[1] - 40, 2000, 40)
    p.until(lambda f: re.search(r"\$0\.0[0-9]*[1-9]", f.words(foot(f))), "what a paid model cost", 6)
    expect(not p.now.has("(local)"), "a paid model reads as local")
    title = on_model_of(p, "clock", "ollama/lantern-7b")
    p.see("=New session", 15)
    p.go_to(title)
    p.see("This model is unavailable", 10)
    p.until(lambda f: "$0.00 (local)" in f.words(foot(f)), "its cost, a local model's", 5)
    words = p.fresh("wind it again")
    p.press(p.box)
    p.type(words)
    p.key("cmd+enter")
    p.rest(1)
    p.shot(f"model-gone-{p.name}.png")
    expect(p.box.value == words, f"the box has {p.box.value!r}")
    expect(p.host_has(words) == 0 and not p.bubble(words), "it was sent")
    web = offers(p, "lantern-7b")
    try:
        # (not while the host's away or hasn't asked its Ollama yet: gone for four seconds on end)
        since = [None]
        def away(f):
            since[0] = None if f.find("This model is unavailable") else since[0] or time.time()
            return since[0] and time.time() - since[0] > 4
        p.until(away, "the model there again", 60)
        expect(p.box.value == words, "what was typed is gone")
        p.press(p.box)
        p.key("cmd+enter")
        p.until(lambda f: p.box.value == "", "it sent", 5)
    finally:
        web.shutdown()


@check("6-35", ways=(DARK, LIGHT))
def draft_folder_hover(p):
    "The folder at the foot of the chat lights up under a hand"
    p.go_to("Fix the slow clock")
    p.move((p.edge + 180, 90))
    p.rest(0.3)
    path = "~/projects/clock"

    def strength():
        # The text run keeps its base colour when hover changes the drawn ink.
        line = p.see(path, kind="text", last=True)
        r = next(w.rect for w in line.words if "clock" in w.text)
        pixel = p.pixels()
        levels = [sum(pixel(x, y)) / 3 for x in range(int(r.x), int(r.right)) for y in range(int(r.y), int(r.bottom))]
        return 255 - min(levels) if p.light else max(levels)

    before = strength()
    p.shot(f"folder-idle-{p.name}.png")
    p.hover(p.see(path, kind="control", last=True))
    p.cursor("hand")
    p.rest(0.4)
    p.shot(f"folder-hot-{p.name}.png")
    expect(strength() > before + 15, "the folder's words stayed dim")


@check("4-26", "6-9", own=True, ways=(DARK,), s=100)
def slow_draft_restart(p):
    "Editing a list on a slow host, leaving and restarting while disconnected keeps every line once"
    far = "Sweep the attic stairs"
    p.go_to(far)
    p.rig.link("far", "slow")
    try:
        p.press(p.box)
        lines = "\n".join(f"lamp {i}" for i in range(6))
        p.type(lines)
        reads(p, lines)
        p.rest(1)
        p.rig.link("far", "cut")
        p.key("cmd+right")
        p.type(" and wick")
        lines += " and wick"
        reads(p, lines)
        p.go_to("Fix the slow clock")
        expect(not p.box.value, "the other chat has a draft")
        p.again()
    finally:
        p.rig.link("far", "ok")
    p.go_to(far)
    reads(p, lines, 12)
    p.rest(2)
    reads(p, lines)


@check("6-24", "6-25", web=True)
def names_after_spaces(p):
    "A nonbreaking space or an ideographic space also starts a word"
    p.mine()
    p.press(p.box)
    p.type("see\u00a0@lamp.p")
    p.see("=lamp.py", 6, kind="control")
    p.key("tab")
    reads(p, "see\u00a0@lamp.py ")
    p.type("then\u3000/comp")
    p.see("/compact", kind="control")
    p.key("tab")
    reads(p, "see\u00a0@lamp.py then\u3000/compact ")


@check("6-22", ways=(DARK, LIGHT))
def chip_tips(p):
    "A shortened attachment name shows in full on hover and its cross says Remove"
    p.mine()
    TMP.mkdir(parents=True, exist_ok=True)
    note = TMP / "blueprints for the workshop lamp.pdf"
    note.write_bytes(b"%PDF-1.4\n%made up\n")
    p.press(p.box)
    p.verb(f"dropfiles Message <- {note}")
    cross = p.see("Remove " + note.name, 5)
    p.hover(cross)
    p.see("=Remove", 4, kind="text")
    p.hover((cross.rect.x - 25, cross.rect.cy))
    p.show(note.name, 4)


@check("6-25", "6-27", web=True)
def chat_and_bot_names(p):
    "Pick a Bot and a chat with spaces, then send both names intact"
    p.mine()
    p.press(p.box)
    tag = p.fresh("ask")
    p.type(tag + " @junip")
    p.see("=Juniper", 6, kind="control", inside=p.pane)
    p.shot(f"bot-list-{p.name}.png")
    p.key("tab")
    reads(p, tag + " @Juniper ")
    p.type("about @repaint the hands")
    p.see("=Repaint the hands", 6, kind="control", inside=p.pane)
    p.key("tab")
    message = tag + " @Juniper about @{Repaint the hands}"
    reads(p, message + " ")
    p.key("cmd+enter")
    p.until(lambda f: p.host_has(message) == 1, "both names in the same message", 12)


@check("6-22", "2-3", web=True, s=90)
def pasted_original(p):
    "A 4000 by 3000 clipboard picture reaches the scripted agent both inline and at a readable path"
    import base64, hashlib, os, re
    if not os.getenv("BAUDE_DAEMON"):
        raise NotBuilt("needs the Blood host")
    p.mine()
    photo = picture("original.png", 4000, 3000)
    p.press(p.box)
    if hasattr(p, "js"):
        data = base64.b64encode(photo.read_bytes()).decode()
        p.js("""(() => {const t = new DataTransfer()
            t.items.add(new File([Uint8Array.from(atob('%s'), c => c.charCodeAt(0))], 'original.png', {type:'image/png'}))
            document.activeElement.dispatchEvent(new ClipboardEvent('paste',{clipboardData:t,bubbles:true,cancelable:true}))})()""" % data)
    else:
        p.verb("call Clip " + json.dumps(dict(png=str(photo))))
        p.rest(0.3)
        p.key("cmd+v")
    p.need("Remove ", 8)
    words = p.fresh("inspect the lamp")
    p.type(words)
    p.key("cmd+enter")
    p.until(lambda f: p.host_has(words) == 1, "the agent's input", 20)
    blocks = next(r["message"]["content"] for r in p.rig.said(p.key_of_chat) if r["type"] == "user" and words in str(r["message"]))
    old = os.getenv("BAUDE_OLD_TEST", "")
    if old:
        line = next(line for line in (p.rig.root / "fake-claude.log").read_text().splitlines() if words in line)
        (TMP / f"{old}-stdin.json").write_text(line)
        for block in json.loads(line)["message"]["content"]:
            if block["type"] == "image":
                expect(set(block) == {"type", "source"}, "unknown image fields")
        if old == "rust":
            expect("Attached file:" not in line, "promised a missing file")
            return
        paths = re.findall(r"Attached file: .*?\(<([^>]+)>\)", str(blocks))
    else:
        paths = re.findall(r"<path>([^<]+)</path>", str(blocks))
    expect(len(paths) == 1 and sum(b["type"] == "image" for b in blocks) == 1, str(blocks)[-220:])
    got = pathlib.Path(paths[0])
    expect(p.rig.root.resolve() in got.resolve().parents and got.read_bytes() == photo.read_bytes(), "changed original")
    print("original", hashlib.sha256(got.read_bytes()).hexdigest())
    if old:
        return
    p.rest(1)
    expect("baude-original" not in p.now.all and str(got) not in p.now.all, "path in chat")
    p.shot("original-" + ("web" if hasattr(p,"js") else "mac") + ".png")
    from urllib.parse import unquote, urlparse
    on = (p.pane.right - 85, p.bubble(words).rect.y - 60)
    if hasattr(p, "js"):
        p.js("""(() => {
            window.saved = ''
            const click = HTMLAnchorElement.prototype.click
            HTMLAnchorElement.prototype.click = function() {
                if (!this.download) return click.call(this)
                HTMLAnchorElement.prototype.click = click
                const reader = new FileReader()
                reader.onload = () => window.saved = reader.result.split(',')[1]
                fetch(this.href).then(r => r.blob()).then(b => reader.readAsDataURL(b))
            }
        })()""")
    else:
        p.right(on)
        p.press(p.need("Open with default app"))
        p.until(lambda f: p.opened(), "opening the original from the menu", 8)
    p.press(on)
    p.see("Close (Esc)", 6)
    if hasattr(p, "js"):
        p.press("=Save")
        for _ in range(50):
            saved = p.js("window.saved")
            if saved:
                break
            p.rest(.1)
        expect(saved == data, "saved a preview")
    else:
        p.press("=Open")
        p.until(lambda f: len(p.opened()) >= 2, "opening the original from the viewer", 8)
        for url in p.opened()[-2:]:
            expect(pathlib.Path(unquote(urlparse(url).path)).read_bytes() == photo.read_bytes(), "opened a preview")



@check("6-22", "1-40", ways=(DARK,), s=110)
def original_roundtrip(p):
    "The agent's photo note stays out of the queue, editing, copy, reopened chat and global search"
    from checks.palette import searching
    title = p.mine()
    words = p.fresh("phototest")
    p.say("WORK 35")
    p.until(p.is_working, "working", 6)
    p.press(p.box)
    p.type(words)
    p.verb(f"dropfiles Message <- {picture('harbour.png')}")
    p.need("Remove harbour.png", 6)
    p.key("cmd+enter")
    def check_screen(name):
        p.rest(.5)
        p.shot(f"original-{name}.png")
        expect(not any(s in p.now.all for s in ("baude-original", "/attachments/", "original file of the picture")), name)
    p.until(lambda f:p.bubble(words, f), "queued", 10)
    q, buttons = queued_over(p, words, ("Edit:",))
    check_screen("queued")
    p.press(buttons[0])
    p.until(lambda f:p.box.value == words, "edited", 6)
    check_screen("edited")
    p.key("cmd+enter")
    p.until(lambda f:p.bubble(words, f), "queued again", 8)
    p.press(p.box)
    p.key("esc")
    p.until(lambda f:p.host_has(words) == 1, "delivered", 42)
    p.done()
    check_screen("sent")
    p.go_to("Repaint the hands")
    p.go_to(title)
    p.until(lambda f:p.bubble(words, f), "reopened", 8)
    check_screen("reopened")
    b = p.bubble(words)
    p.drag((b.rect.x + 1, b.rect.cy), (b.rect.right - 1, b.rect.cy))
    p.key("cmd+c")
    copied = p.copied()
    expect(words in copied and "baude-original" not in copied and "/attachments/" not in copied, copied)
    p.key("esc")
    searching(p, words)
    check_screen("search")


@check("6-25", ways=(DARK, LIGHT))
def names_below(p):
    "Near the top of a short window the list stays below its line as it narrows"
    p.mine()
    p.resize(1100, 360)
    p.press(p.box)
    p.key("shift+enter", 10)
    p.key("cmd+up")
    p.type("ask @")
    p.see(" found", 6, kind="text")
    for more, query in (("jun", "@jun"), ("iper", "@juniper")):
        p.type(more)
        p.until(lambda f: query in p.box.value, "the query")
        p.settle(0.25, 4)
        row = p.see("=Juniper", 6, kind="control", inside=p.box.rect)
        p.shot(f"short-{more}-{p.name}.png")
        expect(row.rect.y >= p.box.rect.y + 24, f"list at {row.rect.y}, box at {p.box.rect.y}")


@check("6-21", web=True)
def pasted_in_a_quote(p):
    "Pasted after a quote's >, every line is in the quote; one undo takes it back"
    p.mine()
    p.clips(text="Rendered by hand.\n\n1. Stillwell\n  - Harp, Piano\n2. Quiet Quay")
    p.rest(0.3)
    p.press(p.box)
    p.type(">")
    p.key("cmd+v")
    reads(p, ">Rendered by hand.\n> \n> 1. Stillwell\n>   - Harp, Piano\n> 2. Quiet Quay")
    p.settle(0.3, 3)
    p.shot("pasted-in-a-quote.png")
    p.key("cmd+z")
    reads(p, ">")


@check("6-21", "6-44", web=True)
def links_carried(p):
    "A reply's words copied and pasted in the box keep their links; so do those of a page that keeps its own line breaks. Other programs get the words"
    p.mine()
    said = "See [the harbour rota](https://example.com/rota) and [the tide table](https://example.com/tides_(north)) first."
    p.press(p.box)
    p.type(f"SAY {said}")
    p.key("cmd+enter")
    p.done(20)
    p.settle(0.3, 4)
    line = next(l for l in reversed(p.read(inside=p.pane)) if "See the harbour rota" in l.text)
    word = next(w for w in line.words if "See" in w.text)
    end = next(w for w in line.words if "first" in w.text)
    p.drag((word.rect.x + 0.5, word.rect.cy), (end.rect.right + 3, end.rect.cy))
    p.key("cmd+c")
    p.rest(0.4)
    expect("".join(p.copied().split()).startswith("Seetheharbourrotaandthetidetable"), f"the words alone: {p.copied()!r}")
    p.shot("links-picked.png")
    p.press(p.box)
    p.key("cmd+v")
    p.settle(0.3, 3)
    p.shot("links-pasted.png")
    reads(p, said)
    p.key("cmd+a"); p.key("backspace")
    p.clips(text="the page first\nthen this", html='<div style="white-space: pre-wrap;"><a href="https://example.com/a">the page</a> first\nthen this</div>')
    p.rest(0.3)
    p.key("cmd+v")
    reads(p, "[the page](https://example.com/a) first\nthen this")


@check("6-22", own=True, s=60)
def files_refused(p):
    "A host too old to take files: one dropped is refused at once by its name, and the words stay"
    if os.environ.get("BAUDE_DAEMON"):
        raise NotBuilt("a host too old to take files (no BAUDE_DAEMON)")
    p.mine()
    film, _ = any_files()
    p.press(p.box)
    words = p.fresh("look at this")
    p.type(words)
    p.rest(1)
    p.verb(f"dropfiles Message <- {film}")
    p.until(lambda f: "has to be updated before it can take files" in f.all or "walk.mp4 " in p.box.value, "it refused, or named by its path", 10)
    p.shot("composer-refused.png")
    expect(words in p.box.value and not p.now.find("Remove walk.mp4"), "the words went, or the file was put on the box")
