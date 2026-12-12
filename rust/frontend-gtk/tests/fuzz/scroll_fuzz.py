#!/usr/bin/env python3
"""The deterministic scroll fuzzer's driver (macOS): frontend-gtk run with --fuzz SEED:STEPS, its window shot as the
compositor holds it (screencapture -l) after each step ("a": drawn bit by bit) and after the whole window's drawn
again ("b"). Where a and b differ, something was left on screen that shouldn't be: those steps' shots and their
difference are kept in OUT, with report.json.

    scroll_fuzz.py BINARY OUT [--seed N] [--steps N] [--size WxH] [--session ID] [--theme PATH]

Needs Screen Recording for the terminal it runs in. Same seed, same steps (the app's own), so a fault found can be
run again."""
import argparse, json, os, subprocess, sys, time
from pathlib import Path
from PIL import Image, ImageChops

HERE = Path(__file__).resolve().parent


def winid_tool():
    tool = Path(os.environ.get("TMPDIR", "/tmp")) / "baude-winid"
    if not tool.exists() or tool.stat().st_mtime < (HERE / "winid.swift").stat().st_mtime:
        subprocess.run(["swiftc", "-O", str(HERE / "winid.swift"), "-o", str(tool)], check=True)
    return tool


def window_of(pid, tool, tries=100):
    for _ in range(tries):
        out = subprocess.run([str(tool), str(pid)], capture_output=True, text=True).stdout.split("\n")
        wins = [l.split() for l in out if l.strip()]
        # (the main window: the biggest; not a popover, the menu bar's strips, or GTK's hidden 500x500 one)
        wins = [w for w in wins if float(w[1]) > 600 and float(w[2]) > 400]
        if wins:
            return max(wins, key=lambda w: float(w[1]) * float(w[2]))[0]
        time.sleep(0.2)
    raise SystemExit("no window found for the app")


def shot(pid, tool, path):
    """The app's main window as the compositor holds it, looked up again each time (GTK may put a new native window
    in place of the first)."""
    for _ in range(5):
        wid = window_of(pid, tool, tries=10)
        if subprocess.run(["screencapture", "-x", "-o", "-l", wid, str(path)], capture_output=True).returncode == 0 \
                and path.exists():
            return
        time.sleep(0.2)
    raise SystemExit(f"couldn't capture the window for {path.name}")


def compare(a, b, threshold=48):
    """(pixels that differ by more than threshold in any channel, their bounding box)."""
    ia, ib = Image.open(a).convert("RGB"), Image.open(b).convert("RGB")
    if ia.size != ib.size:
        return ia.size[0] * ia.size[1], (0, 0) + ia.size
    diff = ImageChops.difference(ia, ib).convert("L").point(lambda v: 255 if v > threshold else 0)
    return diff.histogram()[255], diff.getbbox()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("binary"); ap.add_argument("out")
    ap.add_argument("--seed", type=int, default=1); ap.add_argument("--steps", type=int, default=40)
    ap.add_argument("--size", default="1200x850"); ap.add_argument("--session"); ap.add_argument("--theme")
    ap.add_argument("--min-pixels", type=int, default=300)
    args = ap.parse_args()
    out = Path(args.out); out.mkdir(parents=True, exist_ok=True)
    tool = winid_tool()
    cmd = [args.binary, "--fuzz", f"{args.seed}:{args.steps}", "--size", args.size]
    if args.session: cmd += ["--session", args.session]
    if args.theme: cmd += ["--theme", args.theme]
    proc = subprocess.Popen(cmd, stderr=subprocess.PIPE, text=True, bufsize=1)
    wid, faults, step = None, [], None
    for line in proc.stderr:
        if not line.startswith("baude-fuzz"):
            continue
        parts = line.split(maxsplit=3)
        if parts[1] == "start":
            wid = window_of(proc.pid, tool)
            print(line.strip(), "window", wid, flush=True)
            continue
        if parts[1] == "done":
            break
        n, kind = int(parts[1]), parts[2]
        if kind == "a":
            step = parts[3].strip() if len(parts) > 3 else ""
            shot(proc.pid, tool, out / f"{n:03}-a.png")
        elif kind == "b":
            a, b = out / f"{n:03}-a.png", out / f"{n:03}-b.png"
            shot(proc.pid, tool, b)
            count, box = compare(a, b)
            if count >= args.min_pixels:
                ImageChops.difference(Image.open(a).convert("RGB"), Image.open(b).convert("RGB")).save(out / f"{n:03}-diff.png")
                faults.append({"step": n, "action": step, "pixels": count, "box": box})
                print(f"FAULT step {n} {step}: {count} px in {box}", flush=True)
            else:
                a.unlink(); b.unlink(missing_ok=True)
    proc.wait(timeout=30)
    (out / "report.json").write_text(json.dumps({"seed": args.seed, "steps": args.steps, "faults": faults}, indent=2))
    print(f"{len(faults)} faults of {args.steps} steps; report in {out / 'report.json'}")


if __name__ == "__main__":
    main()
