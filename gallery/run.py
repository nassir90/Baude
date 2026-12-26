#!/usr/bin/env python3
"""Presses through the gallery as a person does: every script of gallery/scripts on its page, four at once.

    ./sandboxed-blood build gallery -o out/gallery
    python3 -I gallery/run.py                 all, dark and light
    python3 -I gallery/run.py menus tips      those, and what failed is said line by line

A script's first line names its page. Scripts press at names and places at text size 1. The last frame is in .tmp/gallery.
"""
import concurrent.futures as futures, os, pathlib, subprocess, sys

TOP = pathlib.Path(__file__).resolve().parent.parent
FONTS = TOP / "desktop/fonts/JetBrainsMono"
OUT = TOP / ".tmp/gallery"


def one(script, look):
    first, _, lines = script.read_text().partition("\n")
    env = {**os.environ, "GALLERY_PAGE": first.split()[-1], "GALLERY_LOOK": look, "GALLERY_TEXT": "1", "GALLERY_DRIVE": lines, "GALLERY_FONTS": str(FONTS)}
    try:
        r = subprocess.run([TOP / "out/gallery", "--headless-render", OUT / f"{script.stem}-{look}.png", "--frames", "3000"], cwd=TOP, env=env, capture_output=True, text=True, timeout=60)
    except subprocess.TimeoutExpired:
        return ["didn't end in a minute"]
    bad = [l for l in (r.stdout + r.stderr).splitlines() if "FAILED" in l]
    return bad or ([] if r.returncode == 0 else [f"ended with {r.returncode}: {r.stderr[-300:]}"])


OUT.mkdir(parents=True, exist_ok=True)
todo = [(s, look) for s in sorted((TOP / "gallery/scripts").glob("*.txt")) if len(sys.argv) < 2 or s.stem in sys.argv[1:] for look in ("dark", "light")]
failed = 0
with futures.ThreadPoolExecutor(4) as pool:
    for (s, look), bad in zip(todo, pool.map(lambda t: one(*t), todo)):
        print("FAILED" if bad else "passed", s.stem, look, *bad, sep="  ")
        failed += bool(bad)
sys.exit(failed > 0)
