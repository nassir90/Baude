#!/usr/bin/env python3
"""Two renders of a scene side by side, each labelled (Python, then Rust): what the PR shows.

    pair.py PYTHON.png RUST.png OUT.png TITLE [GPUI.png]
"""
import sys

from PIL import Image, ImageDraw

python, rust, out, title = sys.argv[1:5]
paths = [python, rust] + sys.argv[5:6]
labels = ["Python (before)", "Rust gtk-rs (after)", "Rust GPUI (after)"][:len(paths)]
shots = [Image.open(p).convert("RGB") for p in paths]
head, gap = 28, 16
width = sum(s.width for s in shots) + gap
sheet = Image.new("RGB", (width, head + max(s.height for s in shots)), "#808080")
draw = ImageDraw.Draw(sheet)
x = 0
for label, shot in zip(labels, shots):
    draw.text((x + 8, 8), f"{label} · {title}", fill="white")
    sheet.paste(shot, (x, head))
    x += shot.width + gap
sheet.save(out)
