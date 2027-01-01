"""What was wrong in the first builds, and what today's Baude does otherwise since #2117: chats, messages, films, Meta's box."""
import base64, contextlib, os, re, shutil, signal, subprocess, sys, time
from . import *
from .accounts import with_folder
from .files import tap
from .inbox import inbox
from .work import panel
from .meta import open_meta
from .reading import word_at
from .terminal import prompt
from .transcript import wrote, said


def paste(p, text):
    """Pasted into the box in hand, from a clipboard of the test's own."""
    if hasattr(p, "verb"):
        p.verb("call Clip " + json.dumps({"text": text}))
        p.rest(0.3)
        return p.key("cmd+v")
    p.js("""(() => { const t = new DataTransfer(); t.setData('text/plain', %s);
      document.activeElement.dispatchEvent(new ClipboardEvent('paste', { clipboardData: t, bubbles: true, cancelable: true })) })()""" % json.dumps(text))


@check("10-1", web=True, s=60)
def card_goes_with_its_account(p):
    "A chat whose sign-in ran out is moved to a subscription that's signed in: its card goes at once with nothing sent, and is back as the chat is"
    quarry = with_folder(p, "Quarry", {"five_hour": (21, 3), "seven_day": (43, 60)})
    p.mine()
    chat = p.rig.ids[p.key_of_chat]
    p.type("SIGNEDOUT please")
    p.key("cmd+enter")
    card = lambda f: f.find("=Sign in", inside=p.pane)     # (whatever its heading: it says the chat's new subscription in it)
    p.until(card, "the card", 12)
    p.done()
    with contextlib.closing(p.rig.host()) as h:
        h.ask("accounts", what="use", provider="claude", id=quarry, session=chat)
        p.until(lambda f: not card(f), "the card gone", 4)
        p.shot(f"card-gone-{p.name}.png")
        h.ask("accounts", what="use", provider="claude", id="", session=chat)
        p.until(card, "the card back with its own subscription", 4)


@check("10-2", web=True, s=90)
def each_message_once(p):
    "Five messages are sent and answered, the chat goes on till they're far up, and it's left and opened again twice: none of them is drawn again at its end"
    title = p.mine()
    sid = p.rig.ids[p.key_of_chat]
    words = [p.fresh(f"question {n}") for n in range(5)]
    for w in words:
        p.say(w)
        p.done(20)
    at = next((p.rig.root / "claude/projects").glob(f"*/{sid}.jsonl"))
    last = [json.loads(x) for x in at.read_text().splitlines() if x][-1]
    with open(at, "a") as out:
        for n in range(1500):
            row = {**last, "type": "assistant", "uuid": f"aaaa{n:04d}-0000-4000-8000-000000000000", "message": {"role": "assistant", "id": f"msg_far{n}", "model": "claude-haiku-4-5",
                   "content": [{"type": "text", "text": f"Line {n} of the long answer. " + "The lamp is lit and the stairs are swept. " * 12}], "stop_reason": "end_turn"}}
            out.write(json.dumps(row) + "\n")
    for turn in range(2):
        p.go_to("Water the seedlings")
        p.rest(1)
        p.go_to(title)
        p.until(lambda f: f.has("Line 1499", p.pane), "its end", 15)
        p.settle(0.4, 5)      # (a page draws its caret going on and off, every half second)
        again = [w for w in words if p.now.has(w, p.pane)]
        expect(not again, f"drawn again under its last answer, opened for the {turn + 1}. time: {again}")
        p.shot(f"each-message-once-{turn}-{p.name}.png")


@check("10-3", "4-12", web=True)
def wraps_unless_off(p):
    "Nobody has touched Wrap long lines: a long line of code in a chat stands on more than one line"
    long = "run_the_whole_thing --with " + " ".join(f"part{n:02d}" for n in range(60)) + " --end"
    wrote(p, lambda c: (c.user("Show me the command"), c.says("Here:\n\n```sh\n" + long + "\n```\n\nThat's it.")))
    p.show("That's it.", 8)
    p.settle(0.4, 4)
    rows = {round(l.rect.y) for l in p.now.lines if p.pane.holds(l.rect.x + 1, l.rect.cy) and re.search(r"part\d\d", l.text)}
    expect(len(rows) > 1, f"it's on {len(rows)} line")
    p.show("--end", 1)


@check("10-4", "2-1", web=True)
def meta_breaks_on_enter(p):
    "In Meta's box Enter is a new line and sends nothing; ⌘↩ sends both lines, and the box says so"
    open_meta(p)
    p.until(lambda f: any("Enter)" in l.text for l in f.lines), "which key sends", 4)
    hint = next(l.text for l in p.now.lines if "Enter)" in l.text)
    expect("⌘Enter" in hint or "Ctrl+Enter" in hint, f"it says {hint!r}")
    p.type("which chats")
    p.key("enter")
    p.type("are waiting")
    p.settle(0.4, 3)
    expect(p.now.field and p.now.field.value.split("\n") == ["which chats", "are waiting"], f"the box has {p.now.field and p.now.field.value!r}")
    p.key("cmd+enter")
    p.until(lambda f: f.field and not f.field.value, "it's sent", 5)
    p.see("The short answer is", 15)


@check("10-5", web=True)
def link_menu_order(p):
    "The right button on a web address: Open in Your Browser, Open in Internal Browser, then Copy Link"
    wrote(p, lambda c: (c.user("Where is it"), c.says("It's at [the harbour notes](https://harbour.example/notes) now.")))
    p.show("the harbour notes", 8)
    p.settle(0.4, 4)
    p.right(word_at(p, "harbour"))
    p.see("Copy Link", 3)
    names = ["Open in Your Browser", "Open in Internal Browser", "Copy Link"]
    at = [(p.now.find("=" + n) or p.now.find(n)) for n in names]
    expect(all(at), f"not there: {[n for n, a in zip(names, at) if not a]}")
    ys = [a.rect.y for a in at]
    p.shot(f"link-menu-{p.name}.png")
    p.key("esc")
    expect(ys == sorted(ys), f"they stand at {dict(zip(names, ys))}")


def two_films(p):
    """Two films of 30 MB in a folder on Attic, a green and a red one: where, and how large each is."""
    import side as sides
    at = p.rig.root / "attic/home/projects/clock/far"
    at.mkdir(parents=True, exist_ok=True)
    sizes = {}
    # (the second has its index at its end, as a phone's or an editor's has)
    for name, ink, more in (("harbour", "0x10c030", ["-movflags", "+faststart"]), ("stairs", "0xd02010", [])):
        subprocess.run([sides.FFMPEG, "-v", "error", "-y", "-f", "lavfi", "-i", f"color=c={ink}:s=640x360:d=62:r=15", "-vf", "noise=alls=30:allf=t", "-c:v", "libx264", "-preset", "ultrafast", "-b:v", "4M",
                        "-minrate", "4M", "-maxrate", "4M", "-bufsize", "4M", "-g", "15", "-pix_fmt", "yuv420p", *more, str(at / f"{name}.mp4")], check=True)
        sizes[name] = (at / f"{name}.mp4").stat().st_size
        expect(sizes[name] > 12_000_000, f"{name} is only {sizes[name]} bytes")
    return at, sizes


@check("10-6", s=120)
def far_films_have_pictures(p):
    "Films on another host, larger than what's fetched unasked, show their first picture and their length on their cards before they're played, with little of them read; started again the app has them with none read"
    if sys.platform != "darwin":
        return
    at, sizes = two_films(p)
    wire = p.rig.root / "apps" / p.name / "wire"
    def read():
        with open(wire, "rb") as f:
            return sum(len(l) * 3 // 4 for l in f if b'"op":"file"' in l[:4000] and b'"data"' in l and b"/far/" in l[:4000])
    def pictures():
        """Each card's middle colour, by its film."""
        out = {}
        get = p.pixels()
        for l in p.now.lines:
            for name in sizes:
                if l.text.startswith(name + ".") and "/" not in l.text:
                    out[name] = get(l.rect.x + 30, l.rect.y - 60)
        return out
    right = lambda c: len(c) == 2 and c["harbour"][1] > c["harbour"][0] + 40 and c["stairs"][0] > c["stairs"][1] + 40
    p.go_to("Four hundred turns upstairs")
    p.say(f"SAY See {at}/harbour.mp4 and {at}/stairs.mp4 there.")
    p.show("there.", 15)
    p.done()
    p.until(lambda f: right(pictures()), "both pictures", 20)
    p.until(lambda f: sum(tidy(l.text).count("1:02") for l in f.lines) == 2, "both lengths", 15)        # (a notice over them goes by itself)
    p.shot("far-films-faces.png")
    expect(read() < sum(sizes.values()) / 2, f"{read()} of {sum(sizes.values())} bytes were read for two pictures")
    p.again()
    before = read()
    p.go_to("Four hundred turns upstairs")
    p.until(lambda f: right(pictures()), "both pictures again", 15)
    expect(read() - before < 10_000, f"{read() - before} bytes of them were read again")


@check("10-6", own=True, ways=(DARK,), s=60)
def far_films_in_files(p):
    "Files shows the first picture of films on another host, in a gallery"
    if sys.platform != "darwin":
        return
    two_films(p)
    p.go_to("Mend the attic window")
    at = panel(p, "Files")
    p.press("Show as a gallery")
    p.need("Show as a tree", 4)
    p.settle(0.4, 5)
    tap(p, at, "far", 8)
    def colours(f):
        """How much of the page is each film's colour."""
        get = p.pixels()
        spots = [get(x, y) for x in range(int(at.x) + 6, int(at.right) - 6, 12) for y in range(int(at.y) + 60, int(at.bottom) - 6, 12)]
        return sum(c[1] > 120 > c[0] + 40 for c in spots), sum(c[0] > 120 > c[1] + 40 for c in spots)
    p.until(lambda f: min(colours(f)) > 3, "both first pictures", 20)
    p.shot("far-films-files.png")


def put_away(p):
    "The notice of a file that's come stays; its cross is right of its last button."
    at = p.now.find("Show", kind="text").rect
    p.press(Rect(at.right + 22, at.y, 24, at.h))
    p.until(lambda f: not f.has("to Downloads"), "the notice put away", 3)


@check("10-6", own=True, s=120)
def far_files_downloaded(p):
    "Pressing a link to another host's 3MF or STEP file saves all of it to Downloads, a large one too, with no page of it; one of no known kind says so on its page, and Download there saves the file itself"
    if sys.platform != "darwin":
        return
    out = p.rig.root / f"{p.name}-out"
    out.mkdir(exist_ok=True)
    p.quit()
    p.more["BAUDE_SAVE"] = str(out)
    p.start()
    at = p.rig.root / "attic/home/projects/clock/parts"
    at.mkdir(parents=True, exist_ok=True)
    made = {"bracket.3mf": b"PK\x03\x04\x14\0\0\0" + os.urandom(181_000), "gate.step": b"ISO-10303-21;\nHEADER;\n" + b"#1=CARTESIAN_POINT('',(0.,1.,2.));\n" * 860_000, "latch.qqz": b"\0\1" + os.urandom(90_000)}
    for name, data in made.items():
        (at / name).write_bytes(data)
    p.go_to("Four hundred turns upstairs")
    p.say("SAY See " + " and ".join(f"[{n}]({at}/{n})" for n in made) + " there.")
    p.show("there.", 15)
    p.done()
    def press(n):                               # (once no notice lies over it)
        p.until(lambda f: not f.has("to Downloads") and any(n in w.text for l in p.read() for w in l.words), n, 12)
        p.settle(0.4, 5)                        # (the turn's end moves what's over it)
        p.press(word_at(p, n))
    whole = lambda n: (out / n).is_file() and (out / n).read_bytes() == made[n]
    for n in ("bracket.3mf", "gate.step"):
        press(n)
        p.until(lambda f: whole(n), f"{n} saved whole", 30)
        p.need(f"Saved {n} to Downloads", 5)
        p.rest(9)                               # (it was gone by then once, and what had come of it was anybody's guess)
        p.see("Open", 1, kind="text")
        p.shot(f"far-{n}-{'light' if p.light else 'dark'}.png")
        put_away(p)
    expect(sorted(x.name for x in out.iterdir()) == ["bracket.3mf", "gate.step"], f"there: {[x.name for x in out.iterdir()]}")
    press("bracket.3mf")
    p.until(lambda f: (out / "bracket (2).3mf").is_file(), "a second beside the first", 10)
    p.need("Saved bracket (2).3mf to Downloads", 5)
    p.press(p.see("Open", 2, kind="text"))
    p.until(lambda f: not f.has("to Downloads") and "bracket%20(2).3mf" in (p.rig.root / "apps" / p.name / "wire").read_text(errors="replace").replace("%28", "(").replace("%29", ")"), "it opened in its own app", 4)
    press("latch.qqz")
    p.until(lambda f: f.has("Can't be shown here"), "its page saying so", 8)
    p.settle(0.3, 3)
    p.shot("far-unshown.png")
    p.press("=Download")
    p.until(lambda f: whole("latch.qqz"), "latch.qqz saved whole", 10)


@check("10-7", own=True, s=120)
def downloads_listed(p):
    "☰ → Downloads: a file on its way from another host with how far it is, stopped there or shown once it's here; and each of our own programs while it's updated"
    if sys.platform != "darwin":
        return
    out = p.rig.root / f"{p.name}-out"
    out.mkdir(exist_ok=True)
    p.quit()
    p.more["BAUDE_SAVE"] = str(out)
    p.start()
    at = p.rig.root / "attic/home/projects/clock/parts"
    at.mkdir(parents=True, exist_ok=True)
    line = b"#1=CARTESIAN_POINT('',(0.,1.,2.));\n"
    made = {"gate.step": line * 2_000_000, "hinge.step": line * 2_000_001}
    for name, data in made.items():
        (at / name).write_bytes(data)
    def listed():
        p.press(p.any("open-menu", "=Menu", "Main menu"))
        p.press(p.see("Downloads", 3, kind="text"))
        p.until(lambda f: f.find("Close") and not f.find("Changelog"), "the dialog", 4)
    listed()
    p.see("No downloads", 3)
    p.settle(0.3, 3)
    p.shot(f"downloads-none-{'light' if p.light else 'dark'}.png")
    p.key("esc")
    p.go_to("Four hundred turns upstairs")
    p.say("SAY See " + " and ".join(f"[{n}]({at}/{n})" for n in made) + " there.")
    p.show("there.", 15)
    p.done()
    p.settle(0.4, 5)
    # (its host is held still and let go a little at a time: here it'd all be over in a second)
    pid = p.rig.d["pids"]["attic"][0]
    os.kill(pid, signal.SIGSTOP)
    p.press(word_at(p, "gate.step"))
    p.see("Downloading gate.step", 3)
    for _ in range(60):
        os.kill(pid, signal.SIGCONT)
        time.sleep(0.03)
        os.kill(pid, signal.SIGSTOP)
        p.rest(0.1)
        if p.now.has(" MB / "):
            break
    p.settle(0.3, 3)
    p.shot(f"downloads-notice-{'light' if p.light else 'dark'}.png")
    base = p.rig.root / "apps" / p.name / ".local/share/baude-blood"
    log = base / ".changing-engine"
    try:
        listed()
        p.see("gate.step", 3)
        p.see("Cancel", 3)
        (log / "record-blood").mkdir(parents=True)
        (base / "record-blood/.suite.a").mkdir(parents=True)
        (base / "record-blood/.suite.a/package").write_bytes(b"x" * 3_000_000)
        (log / "record-blood/tmp").write_text(str(base / "record-blood/.suite.a") + "\n")
        (log / "owner").write_text(f"{p.p.pid} 1 a\n")
        (log / "wants").write_text("baude-blood 9.9.9 20000000\nrecord-blood 9.9.9 12000000\nhost-blood 9.9.9 8000000\n")
        (log / "want").write_text("40000000\n")
        p.see("Record Blood 9.9.9", 5)
        p.until(lambda f: f.has("3.0 MB of 12.0 MB"), "how much of Record is here", 3)
        p.settle(0.3, 3)
        p.shot(f"downloads-{'light' if p.light else 'dark'}.png")
        shutil.rmtree(log)
        p.gone("Record Blood 9.9.9", 5)
    finally:
        shutil.rmtree(log, ignore_errors=True)
        os.kill(pid, signal.SIGCONT)
    p.until(lambda f: f.find("Show") and (out / "gate.step").is_file(), "all of it", 40)
    expect((out / "gate.step").read_bytes() == made["gate.step"], "what's said to be here isn't whole")
    p.settle(0.3, 3)
    p.shot(f"downloads-over-{'light' if p.light else 'dark'}.png")
    p.key("esc")
    p.settle(0.4, 5)
    os.kill(pid, signal.SIGSTOP)
    try:
        p.press(word_at(p, "hinge.step"))
        p.see("Downloading hinge.step", 3)
        listed()
        p.press(p.see("Cancel", 3))
        p.gone("Cancel", 5)
    finally:
        os.kill(pid, signal.SIGCONT)
    p.rest(2)
    expect([x.name for x in out.iterdir()] == ["gate.step"], f"there: {[x.name for x in out.iterdir()]}")


@check("10-6", own=True, ways=(DARK,), s=60)
def ask_film_plays_as_it_comes(p):
    "A film of 30 MB in an ask of another host's moves in its card with little of it read; opened large it plays, how long it is said, and what's come of it in grey; Save saves all of it"
    if sys.platform != "darwin":
        return
    out = p.rig.root / f"{p.name}-out"
    out.mkdir(exist_ok=True)
    p.quit()
    p.more["BAUDE_SAVE"] = str(out)
    p.start()
    at, sizes = two_films(p)
    h = p.rig.host("attic")
    with contextlib.closing(h):
        with h.as_(p.rig.ids["attic/willow"]) as own:
            own.ask("inbox_raise", session=p.rig.ids["attic/willow"], title="Is this the harbour?", body="As it was today.\n\n![Harbour](harbour.mp4)", buttons=[{"label": "Yes"}],
                    pictures=[{"name": "harbour.mp4", "data": base64.b64encode((at / "harbour.mp4").read_bytes()[:200_000]).decode()}])
    p.rig.link("far", "parts", str(at / "harbour.mp4"))
    before = p.rig.went("far")[1]
    inbox(p, "Is this the harbour")
    def green(f):
        """The middle of the green there is, and a few points of it."""
        get = p.pixels()
        there = [(x, y) for x in range(int(p.edge) + 10, int(f.size[0]) - 10, 10) for y in range(100, int(f.size[1]) - 10, 10) if (c := get(x, y))[1] > 120 > c[0] + 40]
        return there[len(there) // 2] if len(there) > 40 else None
    there = p.until(green, "its first picture", 15)
    looks = lambda: [p.pixels()(there[0] + n, there[1]) for n in range(8)]
    one = looks()
    p.until(lambda f: looks() != one, "it moving", 5)
    p.rest(3)
    p.shot("ask-film-card.png")
    read = p.rig.went("far")[1] - before
    expect(read < sizes["harbour"] * 0.7, f"{read} of {sizes['harbour']} bytes were read for its card")
    p.press(there)
    p.until(lambda f: "1:02" in f.words(), "how long it is", 10)
    p.until(lambda f: re.search(r"0:0[2-9]", f.words()), "it playing", 10)
    p.shot("ask-film-large.png")
    p.press("=Save")
    p.show("Downloading harbour.mp4", 3)
    saved = out / "harbour.mp4"
    p.until(lambda f: saved.exists() and saved.stat().st_size >= sizes["harbour"], "it saved", 20)
    expect(saved.read_bytes() == (at / "harbour.mp4").read_bytes(), "what's saved isn't the film")
    p.key("esc")
    p.until(lambda f: "1:02" not in f.words(), "it shut", 4)


@check("10-7", web=True, s=90)
def unfinished_over_a_restart(p):
    "Words typed in Meta's box and a question half answered are there again once the app's opened again, its options too, and it's answered as it stands"
    p.mine()
    p.say("QUESTION")
    p.press(p.see("Client only", 8, inside=p.pane))
    p.press([l for l in p.now.lines if l.text.strip() == "Other" and l.rect.meets(p.pane)][-1])
    p.until(lambda f: f.field and not f.field.value and f.field.rect.bottom < p.box.rect.y, "Other's box with the keys", 4)
    p.type("by the harbour steps")
    p.key("ctrl+m")
    p.need("=Rotate")
    p.until(lambda f: f.field, "Meta's box has the keys", 3)
    p.type("fold the garden away")
    p.until(lambda f: f.field and "garden away" in f.field.value, "it's typed in Meta's box", 3)
    p.rest(2)
    p.again()
    p.rest(1.5)
    if not p.now.find("=Rotate"):
        p.key("ctrl+m")
    p.until(lambda f: any("fold the garden away" in c.value for c in f.controls if c.role == "field"), "Meta's words back in its box", 8)
    p.shot(f"unfinished-meta-{p.name}.png")
    p.key("ctrl+m")
    p.until(lambda f: any("by the harbour steps" in c.value for c in f.controls if c.role == "field"), "Other's words back", 8)
    p.shot(f"unfinished-question-{p.name}.png")
    p.need("Client only", 4)
    p.press(p.need("=Answer"))
    p.gone("=Answer", 3)
    p.done(20)
    expect(p.now.has("by the harbour steps", p.pane), "what was answered isn't said")


HUNDRED = """(() => { const parts = [%s]; for (let n = 0; n < 100; n++) parts.push(new Uint8Array(1 << 20).fill(n + 1))
const t = new DataTransfer(); t.items.add(new File(parts, %r, { type: %r }))
for (const k of ['dragover', 'drop']) document.elementFromPoint(%d, %d).dispatchEvent(new DragEvent(k, { dataTransfer: t, clientX: %d, clientY: %d, bubbles: true, cancelable: true })) })()"""


@check("10-8", web="only", own=True, s=240)
def hundred_megabytes(p):
    "A film and a paper of 100 MB each, dropped on the page, go with a message to a chat on another host: nothing's refused, how far each has got is said, and each is there whole"
    if not os.environ.get("BAUDE_DAEMON"):
        raise NotBuilt("a host that takes files (BAUDE_DAEMON)")
    whole = b"".join(bytes([n + 1]) * (1 << 20) for n in range(100))
    for name, kind, head in (("bathroom.mp4", "video/mp4", ""), ("deeds.pdf", "application/pdf", "'%PDF-1.7\\n'")):
        p.go_to("Sweep the attic stairs")
        p.settle(0.3, 4)
        words = p.fresh(f"which taps are in {name[:-4]}")
        p.press(p.box)
        c = p.box.rect
        at = (int(c.cx), int(c.y - 80))
        p.js(HUNDRED % (head, name, kind, *at, *at))
        p.need(f"Remove {name}", 12)
        p.type(words)
        p.key("cmd+enter")
        p.until(lambda f: any(f"Sending {name}" in l.text for l in f.lines), "how far it's got", 12)
        p.shot(f"hundred-{name[:-4]}-{p.name}.png")
        p.until(lambda f: any(l.text.strip() == name and l.rect.y > p.pane.y for l in f.lines) and not any("Sending " in l.text for l in f.lines), "its message, naming it", 90)
        p.done(20)
        stem, dot = name.rsplit(".", 1)
        there = [f for f in p.rig.root.rglob(f"{stem}*.{dot}") if "attachments" in str(f) or "-files" in str(f)]
        got = there[0].read_bytes() if len(there) == 1 else b""
        expect(got.endswith(whole) and len(got) - len(whole) < 20, f"it isn't there whole and once: {there}, {len(got)} bytes")
        there[0].unlink()


@check("10-9", web=True, s=90)
def gone_back_to_is_whole(p):
    "A chat whose agent read a dozen files of a megabyte and more, then answered: gone back to, what came before its last answer is there, up to the messages before the reads"
    title = p.mine()
    sid = p.rig.ids[p.key_of_chat]
    words = [p.fresh(f"question {n}") for n in range(3)]
    at = next((p.rig.root / "claude/projects").glob(f"*/{sid}.jsonl"))
    for n, w in enumerate(words):
        p.say(w)
        # (one sent before the last is answered goes with it, and is rightly over its answer)
        p.until(lambda f: at.read_text().count("The short answer is") == n + 1, "its answer with its host", 20)
        p.done(20)
    last = [json.loads(x) for x in at.read_text().splitlines() if x][-1]
    def row(n, kind, content, **more):
        said = {"role": kind, "content": content}
        if kind == "assistant":
            said |= {"id": f"msg_read{n}", "model": "claude-haiku-4-5", "stop_reason": "end_turn"}
        return json.dumps({**last, "type": kind, "uuid": f"bbbb{n:04d}-0000-4000-8000-000000000000", "message": said, **more}) + "\n"
    with open(at, "a") as out:
        for n in range(12):
            out.write(row(2 * n, "assistant", [{"type": "tool_use", "id": f"toolu_big{n}", "name": "Read", "input": {"file_path": f"/srv/ledger-{n}.txt"}}]))
            out.write(row(2 * n + 1, "user", [{"type": "tool_result", "tool_use_id": f"toolu_big{n}", "content": f"{n} " + "the lamp is lit " * 100_000}]))
        out.write(row(99, "assistant", [{"type": "text", "text": "All twelve ledgers are read."}]))
    for turn in range(2):
        p.go_to("Water the seedlings")
        p.rest(1)
        p.go_to(title)
        p.until(lambda f: f.has("All twelve ledgers are read.", p.pane), "its last answer", 15)
        p.until(lambda f: any(f.has(w, p.pane) for w in words), "a message from before the reads", 12)
        p.shot(f"gone-back-{turn}-{p.name}.png")
        twice = sum("All twelve ledgers are read." in l.text for l in p.now.lines if l.rect.meets(p.pane))
        expect(twice == 1, f"its last answer is there {twice} times")
        # (each above its own answer, never together above the first)
        seen = sorted((l.rect.y, l.rect.bottom) for w in words for l in p.now.lines if w in l.text and l.rect.meets(p.pane))
        for (_, end), (start, _) in zip(seen, seen[1:]):
            expect(any(end < l.rect.cy < start and l.text.strip() for l in p.now.lines if l.rect.meets(p.pane)), "two messages stand together, their answers under them")


@check("10-10", own=True, web=True, s=90)
def list_takes_its_click(p):
    "A list opened from a menu's caret lies over that menu: a host picked in it opens there and nothing under it is pressed"
    p.press(p.any("=Menu", "open-menu"))
    p.rest(0.3)
    row = p.any("=Terminal")
    menu = {tidy(l.text): l.rect for l in p.now.lines if l.rect.x >= row.rect.x - 4 and l.rect.y > row.rect.bottom}
    p.press((p.now.size[0] - 27, row.seen.cy))
    p.rest(0.4)
    host = p.any("=Attic", inside=Rect(row.rect.x - 180, row.seen.cy, p.now.size[0], 160))
    under = [w for w, r in menu.items() if r.y - 8 < host.rect.cy < r.bottom + 8]
    p.shot(f"list-over-menu-{p.name}.png")
    expect(under, f"nothing of the menu is under it: {menu}")
    before = p.now.all
    p.press(host)
    prompt(p)
    p.rest(1)
    p.shot(f"list-picked-{p.name}.png")
    shown = [w for w in ("Subscriptions", "Restart daemon?", "Appearance", "Telemetry", "Resources") if p.now.has(w) and w not in before]
    expect(not shown, f"{under} was pressed as well: {shown}")


@check("10-11", s=150)
def film_waits_out_a_cut(p):
    "The connection goes as another host's film is sent further on: the film waits, and goes on from there by itself once the host is back, never said to be unplayable"
    if sys.platform != "darwin":
        return
    import side as sides
    at = p.rig.root / "attic/home/projects/clock/far"
    at.mkdir(parents=True, exist_ok=True)
    subprocess.run([sides.FFMPEG, "-v", "error", "-y", "-f", "lavfi", "-i", "color=c=0x10c030:s=640x360:d=180:r=15", "-vf", "noise=alls=30:allf=t", "-c:v", "libx264", "-preset", "ultrafast", "-b:v", "4M",
                    "-minrate", "4M", "-maxrate", "4M", "-bufsize", "4M", "-g", "15", "-pix_fmt", "yuv420p", "-movflags", "+faststart", str(at / "crossing.mp4")], check=True)
    p.go_to("Four hundred turns upstairs")
    p.say(f"SAY See {at}/crossing.mp4 there.")
    p.show("there.", 15)
    p.done()
    p.settle(0.6, 4)
    tile = p.until(lambda f: next((l.rect for l in reversed(f.lines) if l.text.startswith("crossing.") and "/" not in l.text), None), "its tile", 6)
    p.rest(1)
    p.press((tile.cx, tile.y - 40))
    clock = lambda f: next(((l, int(m[1]) * 60 + int(m[2])) for l in f.lines if (m := re.fullmatch(r"(\d):(\d\d) / 3:00", tidy(l.text)))), None)
    p.until(lambda f: (c := clock(f)) and c[1] >= 1, "it playing", 8)
    line = clock(p.now)[0].rect
    button = next(c.rect for c in p.now.controls if tidy(str(c.value)) == "Pause")
    p.rig.link("far", "cut")
    p.press((button.right + 6 + (line.x - button.right - 12) * 0.8, button.cy))
    p.rest(8)
    expect(not p.now.has("can't be played") and clock(p.now), "it's given up on")
    p.shot("film-cut.png")
    p.rig.link("far", "ok")
    p.until(lambda f: (c := clock(f)) and 146 <= c[1], "it going on once the host's back", 30)
    p.shot("film-cut-on.png")
    p.key("esc")


MARKED = """# The tower plan
Some **bold**, *italic*, ***both at once***, `code`, ~~struck~~ and **bold with `code` and a [link](https://harbour.example/a) in it**.
> A quote with **bold** and `code`
> on two lines

- one item
  - an item in it with *italic*
- an item with code in it:

  ```sh
  make lamps --all
  ```

- an item with a table:

  | Lamp | Oil |
  |---|---|
  | north | 1 |

- an item with a quote:

  > trim the wick
1. first
2. second"""


WRITTEN = """# Tower

## Steps

Some **heavy** and *slanted* and ***doubled*** and `coded` words, **strong with `inner` code**.

> quoted

- first
  - deeper

3. third

```
plate = 1
```

last line"""
LOOKED = ("Tower", "Steps", "Some", "heavy", "slanted", "doubled", "coded", "inner", "quoted", "first", "deeper", "third", "plate", "last")


@check("10-12", web=True, s=180)
def marked_alike(p):
    "The same Markdown in the chat's box, Meta's, an ask's reply, a side question's and the message once sent: each word the same face, a heading as much larger, and no mark showing but on the line that's written on"
    from .inbox import raise_, inbox, box_of
    from .work import panel
    def looked(what, where, marks=True):
        """Each word in sight: its size against plain words', and its face."""
        p.rest(0.6)
        p.shot(f"marked-{what}-{p.name}.png")
        out = {}
        for w in LOOKED:
            x = next((x for l in p.now.lines if l.rect.meets(where) for x in l.words if x.text.strip(" .,•").startswith(w)), None)
            if x:
                out[w] = x
        plain = next((out[w].size for w in ("Some", "last", "first", "quoted") if w in out), 0)
        expect(plain, f"nothing of it in {what}")
        said = p.now.words(where)
        for mark in ("**", "# ", "`", "> ", "- ") if marks else ():
            # (a hidden one is there still, too small to be seen)
            seen = [x for l in p.now.lines if l.rect.meets(where) for x in l.words if mark.strip() in x.text and x.rect.w > 1]
            expect(not seen, f"{what} shows its {mark!r}: {said[-160:]!r}")
        return {w: (round(x.size / plain, 2), x.face) for w, x in out.items()}
    def put(what):
        paste(p, WRITTEN)
        p.until(lambda f: f.field and f.field.value.endswith("last line"), f"it's in the box of {what}", 4)
        got = looked(what, p.now.field.rect)
        p.key("cmd+up")
        p.key("down")
        return {**looked(what + "-top", p.now.field.rect), **got}
    p.mine()
    p.press(p.box)
    boxes = {"box": put("box")}
    p.key("cmd+enter")
    p.done(20)
    p.settle(0.5, 5)
    where = Rect(p.pane.x, p.pane.y, p.pane.w, p.box.rect.y - p.pane.y)
    # (from its first line, or as far up as it's in sight: what the chat had before has marks of its own)
    top = next((l.rect.y for l in p.now.lines if l.rect.meets(where) and l.text.strip() == "Tower"), p.pane.y)
    sent = looked("sent", Rect(where.x, top, where.w, p.box.rect.y - top))
    p.scroll(p.pane, -3000)
    sent = {**looked("sent-top", where, marks=False), **sent}
    expect(set(LOOKED) <= set(sent), f"not all of it was seen: {set(LOOKED) - set(sent)}")
    open_meta(p)
    boxes["meta"] = put("meta")
    p.key("cmd+a"); p.key("backspace"); p.key("ctrl+m")
    title, _, _ = raise_(p)
    inbox(p, title)
    p.press(box_of(p))
    boxes["reply"] = put("reply")
    p.key("cmd+a"); p.key("backspace")
    p.mine()
    at = panel(p, "Side questions")
    p.press(min((c for c in p.now.controls if c.role == "field" and c.rect.x >= at.x), key=lambda c: c.rect.y).rect)
    boxes["aside"] = put("aside")
    p.key("cmd+a"); p.key("backspace")
    for b, got in boxes.items():
        expect("Tower" in got and "Steps" in got, f"no heading in {b}: {got}")
    wrong = [f"{w} in {b}: {got[w]}, sent {sent[w]}" for b, got in boxes.items() for w in LOOKED if w in got and got[w] != sent[w]]
    expect(not wrong, "; ".join(wrong))


@check("10-13", "1-58", web=True, s=150)
def names_in_every_box(p):
    "@ in Meta's box, in an ask's reply and in a side question's box lists chats and Bots as the chat's box does: narrowed as it's typed, an arrow and Enter put one in, a press too, Escape puts only the list away, and nothing's sent"
    from .inbox import raise_, inbox, box_of
    from .work import panel
    def tried(what):
        p.type("ask @Willo")
        row = p.need("=Willow", 6, kind="control", last=True)
        p.need("found", 3)
        p.shot(f"names-{what}-{p.name}.png")
        p.key("esc")
        p.until(lambda f: not f.has(" found") and f.field and f.field.value.endswith("@Willo"), f"only the list put away in {what}", 3)
        p.type("w")
        p.rest(0.3)
        p.key("cmd+a"); p.key("backspace")
        p.type("ask @Willow")
        p.need("=Willow", 6, kind="control", last=True)
        p.key("down"); p.key("up"); p.key("enter")
        p.until(lambda f: f.field and f.field.value == "ask @Willow ", f"the name in the text of {what}", 3)
        p.type("and @Bracke")
        p.rest(0.3)
        p.press(p.need("=Bracken", 6, kind="control", last=True))
        p.until(lambda f: f.field and f.field.value == "ask @Willow and @Bracken ", f"the pressed one in the text of {what}", 3)
        p.type("too")
        p.until(lambda f: f.field and f.field.value.endswith("@Bracken too"), f"{what} still has the keys", 3)
        p.key("cmd+a"); p.key("backspace")
    p.mine()
    open_meta(p)
    tried("meta")
    p.key("ctrl+m")
    title, ask, _ = raise_(p)
    inbox(p, title)
    p.press(box_of(p))
    tried("reply")
    p.mine()
    at = panel(p, "Side questions")
    p.press(min((c for c in p.now.controls if c.role == "field" and c.rect.x >= at.x), key=lambda c: c.rect.y).rect)
    tried("aside")


REPLY = """Plain start with ***fierce*** words, **a [ladder](https://example.com/ladder) and `spanner` in bold**.

<b><i>velvet</i></b> and <code>copper</code> and <s>wooden</s> and <a href="https://example.com/anchor">anchorage</a> here

- <b>pewter</b> in a list
- [x] ticked thing

> quoted *slanting* words
>
> ```
> fenced = 1
> ```
>
> | tin | zinc |
> |---|---|
> | one | two |

Last words"""


@check("10-14", web=True)
def looks_within_looks(p):
    "In a reply bold italic is both, a link and code in bold are links and code, HTML's own tags look as they should in a line and a list, and a quote holds its code and table: no mark of any shows"
    p.mine()
    p.press(p.box)
    p.type("SHELL printf '%b' '" + REPLY.replace("\n", "\\n") + "\\n\\n'")
    p.key("cmd+enter")
    p.done(12)
    p.show("(exit 0)", 6, inside=p.pane)
    p.rest(0.6)
    card = p.now.find("=Command", kind="control", inside=p.pane, last=True)
    where = Rect(p.edge, card.rect.bottom + 8, 2000, p.pane.bottom - card.rect.bottom - 8)
    p.shot(f"looks-{p.name}.png")
    face = {}
    for l in p.now.lines:
        if l.rect.meets(where):
            for w in l.words:
                for one in w.text.split(): face.setdefault(one.strip(" .,"), (w.face, round(w.size, 1)))
    said = p.now.words(where)
    for mark in ("**", "<b>", "<i>", "<s>", "<code>", "<a ", "</", "[x]", "```", "|", "> "):
        expect(mark not in said, f"{mark!r} shows: {said!r}")
    expect(face["fierce"] == face["velvet"] and face["fierce"][0] not in (face["Plain"][0], face["pewter"][0], face["slanting"][0]), "bold italic isn't both")
    expect(face["pewter"][0] == face["ladder"][0] != face["Plain"][0], "bold isn't bold")
    expect(face["copper"][0] == face["fenced"][0], "code isn't code")
    for name in ("ladder", "anchorage"):
        p.right(word_at(p, name))
        p.see("Copy Link", 3)
        p.key("esc")
        p.gone("Copy Link", 3)


@check("10-15", own=True, s=90)
def deleted_while_away(p):
    "A chat deleted while its host is away goes from the left bar at once, and isn't there when the app's opened again with the host still away"
    gone = lambda f: not f.find("=Sweep the attic stairs", kind="text", inside=p.side)
    p.row("Sweep the attic stairs")
    p.rig.link("far", "cut")
    try:
        p.until(lambda f: any(t.icon == "no-connection" for t in f.texts), "its host away", 20)
        p.right(p.row("Sweep the attic stairs"))
        p.shot(f"away-menu-{p.name}.png")
        p.press(p.see("=Delete", 1.5, kind="text"))
        p.rest(0.6)
        p.shot(f"away-asked-{p.name}.png")
        if p.now.find("=Delete", kind="control"):
            p.press(p.now.find("=Delete", kind="control", last=True))
        p.until(gone, "its row gone", 4)
        p.rest(1.5)
        p.again()
        p.rest(3)
        expect(gone(p.now), "it's listed again")
    finally:
        p.rig.link("far", "ok")


@check("10-7", web=True, s=90)
def asides_over_a_restart(p):
    "Side questions are there after the app's opened again: what was asked, what was answered and the words typed in both boxes; a follow-up then is answered in the same thread"
    p.mine()
    asked = p.fresh("which way is north")
    p.press(p.box)
    p.type("/btw " + asked)
    p.key("cmd+enter")
    side = lambda f: Rect(p.box.rect.right + 14, 60, 2000, 2000)
    boxes = lambda f: sorted((c for c in f.controls if c.role == "field" and side(f).meets(c.rect)), key=lambda c: c.rect.y)
    p.until(lambda f: "Side answer" in f.words(side(f)) and len(boxes(f)) == 2, "its answer there, and its box", 15)
    p.rest(0.5)
    for n, words in enumerate(("over the list", "and by night")):
        p.press(boxes(p.now)[n])
        p.type(words)
    p.shot(f"asides-before-{p.name}.png")
    p.rest(2)
    p.again()
    p.until(lambda f: asked in f.words(side(f)) and "Side answer" in f.words(side(f)), "the question and its answer back", 10)
    p.shot(f"asides-after-{p.name}.png")
    expect([c.value.strip() for c in boxes(p.now)] == ["over the list", "and by night"], f"the boxes have {[c.value for c in boxes(p.now)]}")
    p.press(boxes(p.now)[1])
    p.key("cmd+enter")
    p.until(lambda f: "Now: and by night" in tidy(f.words(side(f))), "the follow-up answered, by one that was told what was said before", 15)
    expect(p.host_has("What was said on the side so far") == 0, "the conversation has it")


@check("10-16", own=True, ways=(DARK,), s=100)
def paused_in_the_light(p):
    "See Thread in what a restart waits for keeps it held and says so in the health light alone, with Details, never in a toast"
    h = p.rig.host("workshop")
    ask = lambda: h.ask("restart_status")
    title = p.mine()
    p.say("STEPS 1 30")
    p.until(lambda f: any(b.get("name") == title for b in ask()["blockers"]), "its command at work", 8)
    p.key("cmd+k"); p.see("out of", 6)
    p.type("Restart Daemon"); p.settle(0.2, 4)
    p.key("enter")
    p.until(lambda f: f.find("Force Restart") and f.find("=Restart"), "its question", 5)
    p.press(p.need("=Restart", kind="control"))
    p.press(p.see("Details", 5))
    p.press(p.see("See Thread", 5))
    p.gone("Force Restart", 3)
    p.rest(1.5)
    expect(ask()["paused"], "the restart isn't held")
    expect(not p.now.has("restart paused"), "it's said over the chat")
    p.shot(f"paused-{p.name}.png")
    light = next(c for c in p.now.controls if c.role == "button" and c.rect.y < 40 and 120 < c.rect.x < 200)
    p.press(light)
    p.see("Daemon restart paused", 3)
    p.shot(f"paused-light-{p.name}.png")
    p.press(p.need("Details"))
    p.see("Force Restart", 4)


@check("10-12", web=True, s=60)
def grows_as_drawn(p):
    "The message box grows with what's typed till ten rows of it are in sight, as tall as they're drawn: with large headings it's taller than with plain lines, and then it scrolls"
    p.mine()
    p.press(p.box)
    def tall(line):
        p.key("cmd+a")
        paste(p, "\n".join([line] * 20))
        p.until(lambda f: p.box.value.count(line) > 9, "all of it in the box", 4)
        p.settle(0.4, 4)
        return p.box.rect.h
    plain = tall("a plain line")
    heads = tall("# A heading")
    p.shot(f"grows-as-drawn-{p.name}.png")
    expect(heads > plain * 1.15, f"{plain:.0f} with plain lines, {heads:.0f} with headings")
    expect(heads < plain * 2.05, f"it's {heads:.0f} tall")
    p.key("cmd+a")
    p.key("backspace")
