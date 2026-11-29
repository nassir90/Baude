"""baudetheme — make a theme package (.baudetheme) from a folder: python3 tools/baudetheme.py FOLDER OUT.baudetheme.

The folder has manifest.json (its name, version, credits; scene.entry, the page the phone runs behind its views;
skin, how its cards and bottom bar are drawn), and any of tokens.json and theme.css (a theme's, as
baudelib/themes.py reads them), skin/, fonts/ and scene/. Its colours are worked out here (colours.json: each colour
of tokens.json that isn't Baude's own, light and dark), for a phone that installs it from a file with no host. Put it
on a host with python3 -m baudelib.themes install OUT.baudetheme; the phone fetches it from there (Settings → Theme)."""
import json
import os
import sys
import zipfile

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from baudelib import themes  # noqa: E402


def pack(folder, out):
    with open(os.path.join(folder, "manifest.json"), encoding="utf-8") as fh:
        manifest = json.load(fh)
    themes.check_name(manifest.get("name"))
    doc = None
    if os.path.isfile(os.path.join(folder, "tokens.json")):
        with open(os.path.join(folder, "tokens.json"), encoding="utf-8") as fh:
            doc = json.load(fh)
    colours = themes.colours(doc)
    with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
        for root, _dirs, files in os.walk(folder):
            for f in sorted(files):
                path = os.path.join(root, f)
                rel = os.path.relpath(path, folder).replace(os.sep, "/")
                if rel != "colours.json" and not f.startswith("."):
                    z.write(path, rel)
        z.writestr("colours.json", json.dumps(colours, indent=2))
    return manifest["name"]


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit(__doc__.split("\n\n")[0])
    print(f"Packed {pack(sys.argv[1], sys.argv[2])} into {sys.argv[2]}.")
