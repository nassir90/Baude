"""The side panel's Files, what opens from it and from a chat's links: code, Markdown, pictures; and what a published page is called."""
import json, struct, subprocess, uuid, zlib
from checks import *
from checks.reading import to_top, word_at
from checks.work import panel

CHAT = "Files by their names"      # (in the rig's folder clock, with links to its files)


def png(w, h, c):
    rows = b"".join(b"\0" + bytes(v for x in range(w) for v in ((c[0] + x * 60 // w) % 256, (c[1] + y * 60 // h) % 256, c[2])) for y in range(h))
    part = lambda t, b: struct.pack(">I", len(b)) + t + b + struct.pack(">I", zlib.crc32(t + b))
    return b"\x89PNG\r\n\x1a\n" + part(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + part(b"IDAT", zlib.compress(rows)) + part(b"IEND", b"")


def folder(p, name, pictures=0):
    """A folder of this check's own in the clock's: a sub-folder, a script, a Markdown file, pictures of three shapes."""
    at = p.rig.root / "home/projects/clock" / name
    (at / "inner").mkdir(parents=True, exist_ok=True)
    (at / "inner/deep.txt").write_text("deep\n")
    (at / "wheels.py").write_text('import os\n\nclass Wheel(object):\n    def turn(self):\n        return "' + "round and " * 30 + '"\n\n' + "".join(f"def spoke_{n}():\n    return {n}\n\n" for n in range(400)))
    (at / "plan.md").write_text("# The plan\n\n| part | oil |\n|---|---|\n| wheel | yes |\n\nSome **bold** words.\n")
    faces = [png(w, h, c) for w, h, c in ((90, 60, (20, 90, 40)), (40, 60, (120, 60, 90)), (120, 60, (60, 90, 160)))]
    for n in range(pictures):
        (at / f"p-{n:03}.png").write_bytes(faces[n % 3])
    return at


def files(p, name, pictures=0):
    """The Files page with that folder in it; where the page is."""
    folder(p, name, pictures)
    p.go_to(CHAT)
    at = panel(p, "Files")
    p.until(lambda f: f.find("=" + name, kind="text", inside=at), "the folder's row", 6)
    return at


def still(p, where, tries=60):
    """Where it is once it hasn't moved for most of a second; other things on screen may go on turning."""
    now, same = where(), 0
    for _ in range(tries):
        p.rest(0.15)
        was, now = now, where()
        same = same + 1 if now == was else 0
        if same == 5:
            return now
    raise Wrong(f"it goes on moving: {was}, {now}")


def tap(p, at, words, s=5):
    p.press(p.until(lambda f: f.find("=" + words, kind="text", inside=at), words, s).rect)


def main(p, at):
    """The page beside the panel."""
    x = p.edge
    return Rect(x, 48, at.x - x, p.now.size[1] - 48)


@check("2-64", ways=BOTH, web=True)
def folders_in_the_tree(p):
    "A press on a folder's row shows what's in it, another folds it away"
    at = files(p, "tree-shelf")
    for _ in range(2):
        tap(p, at, "tree-shelf")
        p.until(lambda f: f.find("=wheels.py", kind="text", inside=at) and f.find("=inner", kind="text", inside=at), "what's in it", 4)
        tap(p, at, "tree-shelf")
        p.until(lambda f: not f.find("=wheels.py", kind="text", inside=at), "it folded away", 3)


@check("6-216", "6-217", "1-95", "1-96", "2-69", ways=(DARK, LIGHT), s=70, web=True)
def code_in_a_tab(p):
    "A script opens as a page: found in, wrapped and sized by itself, without its name or size buttons on its bar"
    at = files(p, "code-shelf")
    tap(p, at, "code-shelf")
    tap(p, at, "wheels.py")
    here = main(p, at)
    first = p.until(lambda f: f.find("import os", kind="text", inside=here), "its code", 6).rect
    bar = Rect(here.x, first.y - 40, here.w, 34)
    expect(not p.now.find("wheels.py", kind="text", inside=bar), "its name is on its bar")
    p.key("cmd+f")
    p.rest(0.4)
    p.type("spoke_39")
    p.until(lambda f: re.search(r"\b1 of 11\b", f.words(here)), "the first of 11 matches", 5)
    p.clips(text="spoke_3")
    p.key("cmd+a")
    p.key("cmd+v")
    p.until(lambda f: f.field and f.field.value == "spoke_3", "what was pasted, as it was copied", 3)
    p.clips(text="spoke_39")
    p.key("cmd+a")
    p.key("cmd+v")
    p.until(lambda f: re.search(r"\b1 of 11\b", f.words(here)), "the first match of what was pasted", 5)
    p.key("cmd+g")
    p.until(lambda f: re.search(r"\b2 of 11\b", f.words(here)), "next match by key", 4)
    p.key("cmd+shift+g")
    p.until(lambda f: re.search(r"\b1 of 11\b", f.words(here)), "previous match by key", 4)
    p.key("esc")
    p.scroll((here.cx, here.cy), -90000)
    line = lambda f: f.find("import os", kind="text", inside=here)
    tall = p.until(line, "its first line", 4).rect.h
    p.key("cmd+=", 2)
    p.until(lambda f: line(f) and line(f).rect.h > tall * 1.1, "larger code", 4)
    p.key("cmd+0")
    p.until(lambda f: line(f) and abs(line(f).rect.h - tall) < 1, "the code's own size again", 4)
    after = lambda f: f.find("def spoke_0", kind="text", inside=here).rect.y
    was = after(p.now)
    p.press("Wrap long lines")
    # Wrap is remembered. The first press may unwrap the line.
    p.until(lambda f: abs(after(f) - was) > tall * 2, "the long line changed by several rows", 4)
    p.press("Wrap long lines")
    p.until(lambda f: abs(after(f) - was) < 1, "the original wrapping restored", 4)


@check("B-13", ways=(DARK,), web="only")
def copied_from_code(p):
    "What's marked in a file's code is copied with no text box pressed"
    at = files(p, "copy-shelf")
    tap(p, at, "copy-shelf")
    tap(p, at, "wheels.py")
    here = main(p, at)
    r = p.until(lambda f: f.find("import os", kind="text", inside=here), "its code", 6).rect
    p.drag((r.x + 1, r.cy), by=(200, 0))
    p.rest(0.3)
    p.key("cmd+c")
    p.until(lambda f: "import os" in p.copied(), "the line on the clipboard", 4)


@check("7-42", ways=BOTH, web=True)
def markdown_as_text(p):
    "A Markdown file opens as formatted text, its table too, and Esc shuts it"
    at = files(p, "paper-shelf")
    tap(p, at, "paper-shelf")
    tap(p, at, "plan.md")
    p.until(lambda f: f.has("The plan") and f.has("wheel") and "**" not in f.words() and "|---" not in f.words(), "its text, formatted", 6)
    p.key("esc")
    p.until(lambda f: not f.has("The plan"), "it shut", 3)


@check("2-66", "6-218", "5-45", ways=(DARK, LIGHT), s=70, web=True)
def a_gallery(p):
    "300 pictures: rows that stay where they are as their pictures come; one opened large, the next, and back where it was, the message box with the keys"
    at = files(p, "gallery-shelf", 300)
    p.press("Show as a gallery")
    p.until(lambda f: not f.find("=clock.py", kind="text", inside=at) or f.find("Up a folder", inside=at), "the gallery", 4)
    tap(p, at, "gallery-shelf")
    tiles = lambda f: [c.rect for c in f.controls if c.rect.w > 20 and c.rect.h > 40 and c.rect.y > at.y + 60 and c.rect.x >= at.x and c.rect.bottom < f.size[1]]
    p.until(lambda f: len(tiles(f)) > 5, "its tiles", 6)
    rows = lambda: sorted({round(r.y) for r in tiles(p.now)})
    top = rows()
    p.scroll((at.cx, at.cy), 3000)
    p.until(lambda f: rows() and rows() != top, "it scrolled", 6)
    before = still(p, rows)                 # (it glides to where it was sent)
    p.rest(2.5)
    now = rows()
    expect(now == before, f"its rows moved as the pictures came: {before}, then {now}")
    p.press(tiles(p.now)[4])
    n = int(p.until(lambda f: re.search(r"(\d+) / 300", f.words()), "it large, and which of 300", 5)[1])
    p.key("right")
    p.until(lambda f: f"{n + 1} / 300" in f.words(), "the next", 3)
    p.key("esc")
    p.until(lambda f: "/ 300" not in f.words() and len(tiles(f)) > 5, "the gallery again", 4)
    try: p.until(lambda f: rows() == before, "the gallery where it was left", 4)     # (the picture goes back into its tile)
    except Wrong: raise Wrong(f"it isn't where it was left: {before}, now {rows()}")
    p.type("xyz")
    p.until(lambda f: "xyz" in (p.box.value or "") or f.find("xyz", kind="text"), "what's typed in the message box", 3)

@check("2-67", ways=(DARK,), s=60, web=True)
def gallery_of_this_folder(p):
    "The gallery button shows the folder that's on screen as a gallery, not the sub-folder a row of it is lit for, and again it's the tree as it was"
    at = files(p, "gallery-shelf", 6)
    names = lambda: sorted(l.text for l in p.now.lines if l.rect.meets(Rect(at.x, at.y + 90, at.w, at.h)) and "." in l.text)
    p.until(lambda f: f.find("=clock.py", kind="text", inside=at), "the folder", 5)
    p.settle(0.3, 4)
    was = names()
    p.move(p.now.find("gallery-shelf", kind="text", inside=at).rect)
    p.rest(0.3)
    p.press("Show as a gallery")
    p.until(lambda f: not f.find("Show as a gallery"), "the gallery", 4)
    p.settle(0.5, 5)
    p.shot("gallery-of-this-folder.png")
    expect(p.now.find("clock.py", kind="text", inside=at), f"it isn't this folder's: {names()}")
    p.press(p.any("Show as a list", "Show as a tree"))
    p.until(lambda f: names() == was, "the tree as it was", 5)



@check("6-69", ways=BOTH, web=True)
def links_to_files(p):
    "A chat's link to a file opens it at its line, and one to a folder shows it in Files"
    p.go_to(CHAT)
    p.settle(0.4, 4)
    to_top(p)
    p.until(lambda f: f.find("clock.py:3", kind="text"), "the link", 5)
    p.press(word_at(p, "clock.py"))
    p.until(lambda f: f.has("def now") and f.has("import time"), "the file's code", 6)
    p.press("=Chat")
    p.rest(0.4)
    p.settle(0.5, 4)
    p.until(lambda f: f.find("clock.py:3", kind="text"), "the chat where it was read to", 4)
    link = next((w for l in p.read() for w in l.words if w.text.strip() == "docs/"), None)
    expect(link, "no link to the folder in sight")
    p.press((link.rect.x + 5, link.rect.cy))
    p.until(lambda f: f.find("=docs", kind="text") and f.find("=tower.png", kind="text"), "the folder open in Files", 6)


@check("B-130", "B-25", "B-129", own=True, ways=(DARK, LIGHT), web=True)
def pages_by_their_titles(p):
    "A page published with no name goes by its own title, in the chat, under Artifacts and as a link in a reply"
    at = p.rig.root / "home/projects/clock"
    (at / "ops-dashboard.html").write_text("<html><head><title>\n Tides &amp; lamps\n</title></head></html>")
    (at / "plan-b.md").write_text("intro\n\n# The keeper's plan\n")
    log = next(f for f in p.rig.root.glob("claude/projects/*/*.jsonl") if "but not missing.rs" in f.read_text())
    last = json.loads(log.read_text().strip().split("\n")[-1])
    with open(log, "a") as out:
        for n, name in enumerate(("ops-dashboard.html", "plan-b.md")):
            said = {"type": "tool_result", "tool_use_id": f"toolu_page{n}", "is_error": False, "content": f"Published {at / name} at https://claude.ai/code/artifact/Page_{n}"}
            for role, part in (("assistant", {"type": "tool_use", "id": f"toolu_page{n}", "name": "Artifact", "input": {"file_path": str(at / name)}}), ("user", said)):
                message = {**last["message"], "id": f"msg_page{n}", "role": role, "content": [part]} if role == "assistant" else {"role": role, "content": [part]}
                last = {**last, "type": role, "parentUuid": last["uuid"], "uuid": str(uuid.uuid4()), "message": message}
                out.write(json.dumps(last) + "\n")
        page = "https://claude.ai/code/artifact/Page_"
        words = f"The dashboard is at {page}0 now.\n\nThe plan is [here]({page}1).\n\nIn code it stays: `{page}0`"
        last = {**last, "type": "assistant", "parentUuid": last["uuid"], "uuid": str(uuid.uuid4()),
                "message": {**{k: v for k, v in message.items() if k != "content"}, "id": "msg_page9", "role": "assistant", "content": [{"type": "text", "text": words}]}}
        out.write(json.dumps(last) + "\n")
    p.go_to(CHAT)
    p.until(lambda f: f.has("Published Tides & lamps") and f.has("Published The keeper's plan"), "their titles in the chat", 8)
    p.until(lambda f: f.has("The dashboard is at Tides & lamps ↗ now."), "its title in the reply", 5)
    p.shot(f"files-artifact-links-{'light' if p.light else 'dark'}.png")
    side = panel(p, "Artifacts")
    p.until(lambda f: f.find("Tides & lamps", kind="text", inside=side) and f.find("The keeper's plan", kind="text", inside=side), "their titles under Artifacts", 5)


@check("2-67", ways=(DARK,), web=True)
def gallery_of_what_is_shown(p):
    "The gallery button shows the folder that's on screen, also with the pointer come from a sub-folder's row; again, and the tree is as it was"
    at = files(p, "shelf-of-its-own", 3)
    tap(p, at, "shelf-of-its-own")
    p.until(lambda f: f.find("=wheels.py", kind="text", inside=at), "it open in the tree", 5)
    p.settle(0.3, 3)
    names = lambda f: [t.text for t in sorted((t for t in f.texts if t.seen.meets(at) and t.rect.y > at.y + 40), key=lambda t: t.rect.y)]
    was = names(p.now)
    p.hover(p.now.find("=inner", kind="text", inside=at).rect)
    p.rest(0.3)
    p.press("Show as a gallery")
    p.until(lambda f: f.find("=shelf-of-its-own", kind="text", inside=at) and not f.find("=wheels.py", kind="text", inside=at), "the gallery of the folder that was there", 5)
    expect(not p.now.find("=deep.txt", kind="text", inside=at), "it opened the sub-folder")
    p.press(p.until(lambda f: f.find("Show as a tree", inside=at), "the button again", 3))
    p.until(lambda f: names(f) == was, f"the tree as it was: {was}", 5)


def printed(at):
    """Two that can be read, a red page and a green film, and a PDF that can't."""
    import side as sides
    page = b"0.9 0.1 0.1 rg 0 0 200 300 re f"
    parts = [b"<</Type/Catalog/Pages 2 0 R>>", b"<</Type/Pages/Kids[3 0 R]/Count 1>>", b"<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 300]/Contents 4 0 R>>", b"<</Length %d>>stream\n%s\nendstream" % (len(page), page)]
    (at / "poster.pdf").write_bytes(b"%PDF-1.4\n" + b"".join(b"%d 0 obj%s endobj\n" % (n + 1, x) for n, x in enumerate(parts)) + b"trailer<</Root 1 0 R/Size 5>>\n%%EOF\n")
    (at / "torn.pdf").write_bytes(b"%PDF-1.4\nnothing more")
    subprocess.run([sides.FFMPEG, "-v", "error", "-y", "-f", "lavfi", "-i", "color=c=0x10c030:s=320x180:d=1", "-pix_fmt", "yuv420p", str(at / "field.mp4")], check=True)


@check("B-9", ways=(DARK,), settings={"code_viewer": False}, s=45)
def editor_instead(p):
    "With code_viewer off in settings.json a file named with a line opens in the person's editor, and no page of code is shown"
    p.go_to(CHAT)
    to_top(p)
    p.press(word_at(p, "clock.py"))
    p.until(lambda f: any("clock.py" in u for u in p.opened()), "its editor asked for", 12)
    p.rest(0.5)
    expect(not any("def now" in tidy(l.text) for l in p.now.lines), "its code is shown here too")


@check("2-68", "P255-1", ways=(DARK,), s=60)
def system_thumbs(p):
    "On this Mac a PDF and a film have the system's own small picture in Files"
    at = p.rig.root / "home/projects/clock/papers"
    at.mkdir(parents=True, exist_ok=True)
    page = b"0.9 0.2 0.1 rg 0 0 200 260 re f"
    parts = [b"<</Type/Catalog/Pages 2 0 R>>", b"<</Type/Pages/Kids[3 0 R]/Count 1>>", b"<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 260]/Contents 4 0 R>>", b"<</Length %d>>stream\n%s\nendstream" % (len(page), page)]
    out, spots = b"%PDF-1.4\n", []
    for n, x in enumerate(parts, 1):
        spots.append(len(out))
        out += b"%d 0 obj%s\nendobj\n" % (n, x)
    end = len(out)
    out += b"xref\n0 5\n0000000000 65535 f \n" + b"".join(b"%010d 00000 n \n" % s for s in spots) + b"trailer<</Size 5/Root 1 0 R>>\nstartxref\n%d\n%%%%EOF\n" % end
    (at / "red.pdf").write_bytes(out)
    import side as sides
    subprocess.run([sides.FFMPEG, "-v", "error", "-y", "-f", "lavfi", "-i", "color=c=red:s=320x240:d=2:r=10", "-pix_fmt", "yuv420p", str(at / "red.mp4")], check=True)
    p.go_to(CHAT)
    side = panel(p, "Files")
    tap(p, side, "papers")
    p.until(lambda f: f.find("=red.pdf", kind="text", inside=side), "the PDF's row", 6)
    def red(name):
        r, get = p.now.find("=" + name, kind="text", inside=side).rect, p.pixels()
        return any((c := get(x, r.cy))[0] > 180 and c[1] < 110 for x in range(int(r.x) - 26, int(r.x) - 4))
    for name in ("red.pdf", "red.mp4"): p.until(lambda f: red(name), f"{name}'s red in its row", 15)
    p.shot("system-thumbs.png")


@check("2-65", ways=(DARK, LIGHT), s=60, web=True)
def lines_of_the_tree(p):
    "A line runs from under each open folder to its last item, unbroken between rows, a corner to each, one point wide and as dark as the left bar's to a chat's children"
    at = files(p, "lines-shelf")
    tap(p, at, "lines-shelf")
    tap(p, at, "inner")
    p.until(lambda f: f.find("=deep.txt", kind="text", inside=at), "what's in it", 4)
    p.settle(0.3, 4)
    p.shot(f"files-lines-{'light' if p.light else 'dark'}.png")
    get, row = p.pixels(), lambda name: p.need("=" + name, kind="text", inside=at).rect
    ground = get(at.right - 6, row("deep.txt").cy)
    differs = lambda x, y: sum(abs(a - b) for a, b in zip(get(x, y), ground)) > 24
    def down(name, first, last):
        """Where the line under that folder is: every half point from its first item's middle to its last's has it."""
        to = row(name)
        xs = [to.x - 24 + n * 0.5 for n in range(44)]
        ys = [row(first).cy - 8 + n * 0.5 for n in range(int((row(last).cy - row(first).cy + 6) * 2))]
        hit = [x for x in xs if all(differs(x, y) for y in ys)]
        expect(hit, f"no unbroken line under {name}")
        expect(hit[-1] - hit[0] <= 1, f"it's {hit[-1] - hit[0] + 0.5} wide")
        return hit[0]
    outer, inner = down("lines-shelf", "inner", "wheels.py"), down("inner", "deep.txt", "deep.txt")
    expect(inner > outer + 8, f"the lines are at {outer} and {inner}")
    for name, x in (("deep.txt", inner), ("plan.md", outer), ("wheels.py", outer)):
        expect(any(all(differs(x + 1 + n, row(name).cy + d * 0.5) for n in range(5)) for d in range(-4, 5)), f"no corner to {name}")
    expect(not differs(outer, row("wheels.py").cy + 8), "the line goes on under the last")
    p.scroll((120, 500), -9000)
    p.settle(0.3, 4)
    get = p.pixels()
    child = p.until(lambda f: next((l for l in f.lines if l.text in ("Sweep the attic stairs", "Water the seedlings") and l.seen.h >= l.rect.h - 1), None), "a chat's child in the list", 4).rect
    dark = lambda xs, y: max(sum(abs(a - b) for a, b in zip(get(x, y), get(xs[0], y))) for x in xs)
    theirs, ours = (dark([x0 + n * 0.5 for n in range(20)], y) for x0, y in ((child.x - 20, child.cy - 10), (outer - 5, row("plan.md").cy - 8)))
    expect(abs(theirs - ours) < 40, f"the left bar's line stands out by {theirs}, the tree's by {ours}")


@check("P2183", ways=(DARK,), s=60)
def follows_the_disk(p):
    "Files shows what changes in a folder of this computer by itself: a file added, removed, renamed; a picture written over keeps its old small one till the new one's made; so in the tree and in a gallery"
    at = files(p, "tide", 2)
    on = p.rig.root / "home/projects/clock/tide"
    tap(p, at, "tide")
    row = lambda f, name: f.find("=" + name, kind="text", inside=at)
    p.until(lambda f: row(f, "p-000.png") and row(f, "plan.md"), "what's in it", 6)
    p.rest(1)                                   # (nothing's pressed from here on)
    (on / "new.txt").write_text("new\n")
    p.until(lambda f: row(f, "new.txt"), "the file added", 5)
    (on / "plan.md").rename(on / "scheme.md")
    p.until(lambda f: row(f, "scheme.md") and not row(f, "plan.md"), "the file renamed", 5)
    (on / "wheels.py").unlink()
    p.until(lambda f: not row(f, "wheels.py"), "the file gone", 5)
    def face():
        r = row(p.now, "p-000.png").rect
        return p.pixels()(int(r.x) - 16, r.cy)
    was = face()
    w = p.watch()
    (on / "p-000.png").write_bytes(png(60, 60, (170, 20, 20)))
    p.until(lambda f: face()[0] > 150 and face()[1] < 110, f"the new picture where {was} was", 8)
    pics = [sum(1 for c in f.raw["pic"] if c[0] >= at.x) for f in w.stop().frames]
    expect(min(pics) == max(pics), f"it was without its picture meanwhile: {pics}")
    p.press("Show as a gallery")
    p.until(lambda f: f.find("Up a folder", inside=at), "the gallery", 4)
    p.press("Show as a tree")
    p.until(lambda f: row(f, "scheme.md"), "the tree again", 4)
    (on / "last.txt").write_text("last\n")
    p.until(lambda f: row(f, "last.txt"), "one added after that", 5)


@check(ways=(DARK, LIGHT))
def tree_picture_tip(p):
    "Resting on a picture in the tree shows a preview above its path"
    at = files(p, "preview-shelf", 1)
    tap(p, at, "preview-shelf")
    r = p.see("=p-000.png", kind="text", inside=at).rect
    p.hover(r)
    path = p.see("preview-shelf/p-000.png", kind="text", s=6).rect
    tag = "light" if p.light else "dark"
    p.shot(f"tree-preview-{tag}.png")

    def green(f):
        sample = p.pixels()
        return sum(1 for x in range(int(path.x), int(path.right), 4)
                   if (c := sample(x, path.y - 30))[2] < 60 and c[1] > c[0] + 30) >= 12
    p.until(green, "a green preview wider than the tree icon above the path", 5)
    p.hover((at.x - 20, at.cy))
    p.gone("preview-shelf/p-000.png", kind="text")


@check(ways=(DARK, LIGHT))
def tree_hover(p):
    "All tree rows have the same shade under the pointer, even the open file"
    at = files(p, "hover-shelf")
    tap(p, at, "hover-shelf")
    tap(p, at, "wheels.py")
    p.see("import os", kind="text", inside=main(p, at))
    def shade(name):
        r = p.see("=" + name, kind="text", inside=at).rect
        p.hover(r)
        p.rest(0.25)
        return p.pixels()(at.right - 45, r.cy)
    other = shade("plan.md")
    picked = shade("wheels.py")
    expect(other == picked, f"hover over another file {other}, selected {picked}")


@check(ways=(DARK, LIGHT), own=True, s=90)
def far_tree(p):
    "Opening a file over a slow link keeps the folder open and shows the other host's text"
    folder = p.rig.root / "attic/home/projects/garden/seedlings"
    folder.mkdir(parents=True, exist_ok=True)
    (folder / "pots.py").write_text("sprouts = 17\n")
    p.go_to("Sweep the attic stairs")
    p.rig.link("far", "slow")
    try:
        at = panel(p, "Files")
        tap(p, at, "seedlings", 15)
        tap(p, at, "pots.py", 15)
        p.see("sprouts = 17", 15, kind="text", inside=main(p, at))
        p.see("=pots.py", kind="text", inside=at)
        p.shot(f"far-tree-{'light' if p.light else 'dark'}.png")
    finally:
        p.rig.link("far", "ok")


@check(ways=(DARK, LIGHT))
def code_wheel(p):
    "Ctrl-wheel over code sizes the text by a step per notch in either direction"
    at = files(p, "wheel-shelf")
    tap(p, at, "wheel-shelf")
    tap(p, at, "wheels.py")
    here = main(p, at)
    first = p.see("import os", kind="text", inside=here).rect.h
    def height(f):
        row = f.find("import os", kind="text", inside=here)
        return row.rect.h if row else 0
    with p.held("ctrl"):
        p.scroll((here.cx, here.cy), -110)
    p.until(lambda f: height(f) > first + 0.5, "larger code by wheel", 4)
    with p.held("ctrl"):
        p.scroll((here.cx, here.cy), 100)
    p.until(lambda f: abs(height(f) - first) < 1, "the first size again", 4)


@check(ways=(DARK, LIGHT))
def code_crumb(p):
    "The definition above a linked line is underlined only while pointed at"
    p.go_to(CHAT)
    p.settle(0.4, 4)
    to_top(p)
    p.see("clock.py:3", kind="text")
    p.press(word_at(p, "clock.py"))
    r = p.until(lambda f: next((t.rect for t in f.texts if t.text == "def now"), None), "the definition link", 6)
    def under(f):
        return any(abs(x - r.x) <= 2 and abs(w - r.w) <= 3 and h == 1 and abs(y - r.bottom) <= 5
                   for x, y, w, h, *rest in f.raw["fill"] if rest[4][-2:] != "00")
    p.hover(r)
    p.until(under, "an underline beneath the definition", 3)
    p.shot(f"code-crumb-{'light' if p.light else 'dark'}.png")
    p.hover((r.cx, r.bottom + 50))
    p.until(lambda f: not under(f), "the underline gone", 3)
