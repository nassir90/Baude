#!/usr/bin/env python3
"""The desktop's scenes shot with the Python host process (tests/screenshots.py --out A) and the Rust one
(tests/rust_daemon_scenes.py --out B), compared: each scene's two images, the share of pixels that differ, and for each
that differs a side-by-side image (Python's left, Rust's right, what differs outlined in red) in OUT.

    python3 tests/rust_daemon_compare.py A B --out OUT [--at 0.001]

Prints one line a scene, the ones that differ first, and the scenes that failed in either run (their logs: A.log,
B.log, as tests/screenshots.py prints them)."""
import argparse
import os
import sys

from PIL import Image, ImageChops, ImageDraw


def differ(a, b):
    """(share of pixels that differ, their bounding box) of two images (sizes that differ: the whole of the larger)."""
    a, b = Image.open(a).convert("RGB"), Image.open(b).convert("RGB")
    if a.size != b.size:
        return 1.0, (0, 0, max(a.width, b.width), max(a.height, b.height)), a, b
    d = ImageChops.difference(a, b).convert("L").point(lambda v: 255 if v > 24 else 0)
    box = d.getbbox()
    if box is None:
        return 0.0, None, a, b
    return sum(1 for v in d.getdata() if v) / (a.width * a.height), box, a, b


def pair(a, b, box, path):
    w, h = a.width + b.width + 12, max(a.height, b.height)
    out = Image.new("RGB", (w, h), "white")
    out.paste(a, (0, 0))
    out.paste(b, (a.width + 12, 0))
    draw = ImageDraw.Draw(out)
    for x0 in (0, a.width + 12):
        draw.rectangle((x0 + box[0], box[1], x0 + box[2], box[3]), outline="red", width=3)
    out.save(path)


def failures(log):
    try:
        with open(log) as f:
            return {line.split()[1] for line in f if line.startswith("FAIL")}
    except OSError:
        return set()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("python")
    ap.add_argument("rust")
    ap.add_argument("--out", required=True)
    ap.add_argument("--at", type=float, default=0.001, help="the share of pixels that must differ (default 0.1%%)")
    args = ap.parse_args()
    os.makedirs(args.out, exist_ok=True)
    names = sorted(n for n in os.listdir(args.python) if n.endswith(".png") and not n.startswith("matrix"))
    same, diff, missing = [], [], []
    for n in names:
        b = os.path.join(args.rust, n)
        if not os.path.exists(b):
            missing.append(n)
            continue
        share, box, ia, ib = differ(os.path.join(args.python, n), b)
        if share >= args.at:
            diff.append((n, share))
            pair(ia, ib, box, os.path.join(args.out, n))
        else:
            same.append(n)
    for n, share in sorted(diff, key=lambda d: -d[1]):
        print(f"DIFF {share:7.2%}  {n}")
    for n in missing:
        print(f"MISSING in the Rust run  {n}")
    for which, log in (("Python", args.python + ".log"), ("Rust", args.rust + ".log")):
        for n in sorted(failures(log)):
            print(f"FAILED in the {which} run  {n}")
    print(f"\n{len(same)} the same, {len(diff)} differ, {len(missing)} missing, of {len(names)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
