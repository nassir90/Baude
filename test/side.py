"""Ours and Baude's own picture of one scene, side by side, with what differs measured. The rig has to be up and desktop/baude built.

  python3 -I test/side.py clock [--page git] [--light] [--size 1100x760]      scenes as test/reference.py has them
  python3 -I test/side.py clock --at 0,150,250,300 [--zoom 3]                 only there, larger: x,y,w,h in points
  python3 -I test/side.py clock --press "Fast"  --act "left@533:23"           something done first, in ours and in theirs
  python3 -I test/side.py --ours MINE.png --theirs THEIRS.png                 two pictures there are already

Makes .tmp/shots/side-….png (ours, theirs, the difference) and says where each thing ours shows is in theirs: `row 1.5 lower`, its colour, or that it isn't there.
"""
import shutil, argparse, collections, concurrent.futures, json, pathlib, re, struct, subprocess, sys, zlib
HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import reference
from person import *

FFMPEG = (shutil.which("ffmpeg") or "/opt/homebrew/bin/ffmpeg")


def reach(p, scene, page=None, chat=None):
    """The scene in our app, got to as a person does. Wrong when there's no such thing yet."""
    key = reference.chat_of(p.rig, chat or scene)
    if key:
        p.go(reference.titles(p.rig)[key])
        p.scroll(p.side, -20000)
    what, _, arg = scene.partition(":")
    if not key or chat:
        WAYS = {"inbox": lambda: p.press("Inbox"), "meta": lambda: p.press("Meta"), "shared": lambda: p.press("Shared"), "settings": lambda: p.key("cmd+,"), "feedback": lambda: p.key("cmd+."), "find": lambda: p.key("cmd+f"),
                "menu": lambda: p.press("open-menu"), "palette": lambda: p.key("cmd+k")}
        if what in WAYS:
            WAYS[what]()
            if arg:
                p.press(arg.capitalize())
        else:
            p.press("open-menu")
            p.press(what.capitalize())
    if page:
        p.press("sidebar-show-right")
        p.press({"memory": "Memory", "tasks": "Tasks", "processes": "Processes", "agents": "Subagents", "git": "Git", "files": "Files", "browser": "Browser", "btw": "Side questions", "artifacts": "Artifacts", "refs": "Signal"}[page])
    p.settle(0.4, 8)


def ours(scene, light, size, page, chat, press=(), out=None):
    """Our picture, and its last frame."""
    p = Desktop(name=f"side-{'light' if light else 'dark'}", light=light, size=size)
    try:
        p.see("Juniper", 15)
        p.settle(0.2, 8)
        reach(p, scene, page, chat)
        for x in press:
            p.press(x)
            p.settle(0.3)
        p.move((size[0] - 1, size[1] - 1))
        p.settle(0.2, 8)
        return p.shot(out or f"ours-{re.sub(r'[^a-z0-9]+', '-', scene.lower())}.png"), p.now
    finally:
        p.kill()


def raw(png, size, to):
    subprocess.run([FFMPEG, "-v", "error", "-y", "-i", str(png), "-vf", f"scale={size[0]}:{size[1]}:flags=neighbor", "-f", "rawvideo", "-pix_fmt", "rgba", str(to)], check=True)


def png_size(p):
    return struct.unpack(">II", pathlib.Path(p).read_bytes()[16:24])


def rgb(p):
    """A picture of ours as bytes, three a pixel. (Read here where there's no ffmpeg: ten times slower.)"""
    if shutil.which(FFMPEG):
        return subprocess.run([FFMPEG, "-v", "error", "-i", str(p), "-f", "rawvideo", "-pix_fmt", "rgb24", "-"], capture_output=True, check=True).stdout
    b, at, packed = pathlib.Path(p).read_bytes(), 8, b""
    w, h, deep, kind, _, _, laced = struct.unpack(">IIBBBBB", b[16:29])
    n = {2: 3, 6: 4}.get(kind)
    if deep != 8 or not n or laced:
        raise ValueError(f"{p}: a PNG of another kind than a page's or the app's")
    while at < len(b):
        size, what = struct.unpack(">I4s", b[at:at + 8])
        packed += b[at + 8:at + 8 + size] if what == b"IDAT" else b""
        at += size + 12
    raw_, wide, was, out = zlib.decompress(packed), w * n, bytearray(w * n), bytearray()
    for y in range(h):
        how, line = raw_[y * (wide + 1)], bytearray(raw_[y * (wide + 1) + 1:(y + 1) * (wide + 1)])
        if how == 1:
            for i in range(n, wide): line[i] = (line[i] + line[i - n]) & 255
        elif how == 2:
            line = bytearray((a + c) & 255 for a, c in zip(line, was))
        elif how == 3:
            for i in range(wide): line[i] = (line[i] + ((line[i - n] if i >= n else 0) + was[i] >> 1)) & 255
        elif how == 4:
            for i in range(wide):
                a, up, c = (line[i - n], was[i], was[i - n]) if i >= n else (0, was[i], 0)
                pa, pb, pc = abs(up - c), abs(a - c), abs(a + up - 2 * c)
                line[i] = (line[i] + (a if pa <= pb and pa <= pc else up if pb <= pc else c)) & 255
        if n == 4:
            thin = bytearray(w * 3)
            for k in range(3): thin[k::3] = line[k::4]
            out += thin
        else:
            out += line
        was = line
    return bytes(out)


def measure(mine, theirs, places, scale):
    """[(name, rect)] -> [(name, rect, right, down, like, ink, theirs)] in points; None for what can't be told."""
    size = png_size(mine)
    a, b = (reference.SHOTS / f"{pathlib.Path(x).stem}.{n}.rgba" for n, x in (("a", mine), ("b", theirs)))
    raw(mine, size, a), raw(theirs, size, b)
    try:
        got = subprocess.run([(shutil.which("node") or "/opt/homebrew/bin/node"), str(HERE / "match.mjs"), str(a), str(b), str(size[0]), str(size[1])], input=json.dumps([[v * scale for v in r] for _, r in places]), capture_output=True, text=True, check=True)
    finally:
        a.unlink(), b.unlink()
    return [(n, r, g["dx"] / scale, g["dy"] / scale, g["like"], g["ink"], g["theirs"]) for (n, r), g in zip(places, json.loads(got.stdout)) if g]


def told(rows):
    """What's out of place, said in words; the same offset said once."""
    far = lambda a, b: max(abs(int(a[i:i + 2], 16) - int(b[i:i + 2], 16)) for i in (1, 3, 5))
    moved, out = collections.defaultdict(list), []
    for n, r, dx, dy, like, ink, theirs in rows:
        if like < 0.72:
            out.append(f"  not in theirs near there, or drawn otherwise ({like:.2f}): {n!r} at {r}")
            continue
        if dx or dy:
            moved[(dx, dy)].append(n)
        if far(ink, theirs) > 24:
            out.append(f"  colour {ink}, theirs {theirs}: {n!r}")
    for (dx, dy), names in sorted(moved.items(), key=lambda m: -len(m[1])):
        # (dx, dy: from ours to theirs)
        side = f"{abs(dx):g} pt too far {'right' if dx < 0 else 'left'}" if dx else ""
        height = f"{abs(dy):g} pt too {'low' if dy < 0 else 'high'}" if dy else ""
        out.insert(0, f"  {' and '.join(x for x in (side, height) if x)}: " + ", ".join(repr(n) for n in names[:8]) + (f" and {len(names) - 8} more" if len(names) > 8 else ""))
    return out


def beside(mine, theirs, out, at=None, zoom=1, scale=2):
    size = png_size(mine)
    crop = f"crop={at[2] * scale:.0f}:{at[3] * scale:.0f}:{at[0] * scale:.0f}:{at[1] * scale:.0f}," if at else ""
    one = f"scale={size[0]}:{size[1]},format=gbrp,{crop}scale=iw*{zoom}:-1:flags=neighbor"
    subprocess.run([FFMPEG, "-v", "error", "-y", "-i", str(mine), "-i", str(theirs), "-filter_complex",
                    f"[0]{one},split[a][a2];[1]{one},split[b][b2];[a2][b2]blend=all_mode=difference,lutrgb=r=val*3:g=val*3:b=val*3[d];[a]pad=iw+8:ih:0:0:red[a3];[b]pad=iw+8:ih:0:0:red[b3];[a3][b3][d]hstack=3",
                    "-frames:v", "1", "-update", "1", str(out)], check=True)
    return out


def main():
    a = argparse.ArgumentParser(usage=__doc__)
    a.add_argument("scene", nargs="?")
    a.add_argument("--light", action="store_true")
    a.add_argument("--dark", action="store_true")
    a.add_argument("--size", default="1100x760")
    a.add_argument("--page")
    a.add_argument("--chat")
    a.add_argument("--press", action="append", default=[])
    a.add_argument("--act")
    a.add_argument("--at")
    a.add_argument("--zoom", type=int, default=0)
    a.add_argument("--ours")
    a.add_argument("--theirs")
    o = a.parse_args()
    size = tuple(int(x) for x in o.size.split("x"))
    at = Rect(*(float(x) for x in o.at.split(","))) if o.at else None
    frame = None
    if o.ours:
        mine, theirs = pathlib.Path(o.ours), pathlib.Path(o.theirs)
    else:
        with concurrent.futures.ThreadPoolExecutor() as both:
            r = both.submit(reference.picture, o.scene, o.light, size, o.page, o.act, (), o.chat)
            try:
                mine, frame = ours(o.scene, o.light, size, o.page, o.chat, o.press)
            except Wrong as e:
                print(f"ours has no {o.scene}{' ' + o.page if o.page else ''} to show: {str(e)[:300]}\ntheirs: {r.result()}")
                return 1
            theirs = r.result()
    name = "side-" + re.sub(r"[^A-Za-z0-9]+", "-", f"{o.scene or mine.stem} {o.page or ''} {'light' if o.light else 'dark'}").strip("-")
    print(beside(mine, theirs, reference.SHOTS / f"{name}.png", at, o.zoom or (3 if at else 1)))
    if frame:
        places = [(l.text.strip()[:40], l.seen) for l in frame.lines] + [(f"icon {t.icon}", t.seen) for t in frame.texts if t.icon]
        rows = measure(mine, theirs, [(n, r) for n, r in places if r.w > 2 and r.h > 4 and (not at or r.meets(at))], 2)
        same = [r for r in rows if r[4] >= 0.72 and not r[2] and not r[3]]
        print(f"{len(same)} of {len(rows)} things are exactly where theirs are")
        print("\n".join(told(rows)))
    return 0


if __name__ == "__main__":
    sys.exit(main())
