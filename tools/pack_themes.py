"""The themes that come with the host (Claude, IceWM, XP) put beside its program, where `install` and `move_host.sh` look for them.

    python3 -I tools/pack_themes.py THEMES TO      THEMES: Baude's own `themes` folder (claude, icewm, xp); TO: the folder that has baude-daemon

Each is a zip named by what's in it, as the Rust host keeps them in its .bundled.
"""
import hashlib, io, json, pathlib, sys, zipfile

NAMES = ("Claude", "IceWM", "XP")


def packed(root):
    out = io.BytesIO()
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        for p in sorted(p for p in root.rglob("*") if p.is_file()):
            at = p.relative_to(root)
            if not any(x.startswith(".") for x in at.parts):
                z.writestr(zipfile.ZipInfo(str(at), (1980, 1, 1, 0, 0, 0)), p.read_bytes(), zipfile.ZIP_DEFLATED)
    return out.getvalue()


def main(source, to):
    to = pathlib.Path(to) / "themes"
    to.mkdir(parents=True, exist_ok=True)
    for name in NAMES:
        root = pathlib.Path(source) / name.lower()
        if json.loads((root / "manifest.json").read_text())["name"] != name:
            raise SystemExit(f"{root} isn't {name}")
        data = packed(root)
        file = to / f"{name}-{hashlib.sha256(data).hexdigest()}.baudetheme"
        file.write_bytes(data)
        print(f"{file.name}: {len(data)} bytes")
        others = [p.name for p in to.glob(f"{name}-*.baudetheme") if p != file]
        if others:
            print(f"  another of it is there too, take it away: {', '.join(others)}")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit(__doc__)
    main(*sys.argv[1:])
