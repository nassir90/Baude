#!/usr/bin/env python3
"""Two renders of a scene side by side, each labelled (Python, then Rust): what the PR shows.

    pair.py PYTHON.png RUST.png OUT.png TITLE
"""
import sys

from PIL import Image, ImageDraw

python, rust, out, title = sys.argv[1:5]
shots = [Image.open(p).convert("RGB") for p in (python, rust)]
head, gap = 28, 16
width = sum(s.width for s in shots) + gap
sheet = Image.new("RGB", (width, head + max(s.height for s in shots)), "#808080")
draw = ImageDraw.Draw(sheet)
x = 0
for label, shot in zip(("Python (before)", "Rust gtk-rs (after)"), shots):
    draw.text((x + 8, 8), f"{label} · {title}", fill="white")
    sheet.paste(shot, (x, head))
    x += shot.width + gap
sheet.save(out)
