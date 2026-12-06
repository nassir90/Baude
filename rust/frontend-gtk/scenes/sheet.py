#!/usr/bin/env python3
"""Renders of a scene side by side, each labelled by the app that drew it (its file's -python, -gtk or -gpui), for
the PR: Python first, then the Rust apps.

    sheet.py OUT.png TITLE SHOT.png...
"""
import os
import sys

from PIL import Image, ImageDraw

LABELS = {"python": "Python (before)", "gtk": "Rust gtk-rs (after)", "gpui": "Rust GPUI (after)"}
out, title, paths = sys.argv[1], sys.argv[2], sys.argv[3:]
shots = [Image.open(p).convert("RGB") for p in paths]
head, gap = 28, 16
sheet = Image.new("RGB", (sum(s.width for s in shots) + gap * (len(shots) - 1), head + max(s.height for s in shots)),
                  "#808080")
draw = ImageDraw.Draw(sheet)
x = 0
for path, shot in zip(paths, shots):
    app = os.path.splitext(path)[0].rsplit("-", 1)[-1]
    draw.text((x + 8, 8), f"{LABELS.get(app, app)} · {title}", fill="white")
    sheet.paste(shot, (x, head))
    x += shot.width + gap
sheet.save(out)
