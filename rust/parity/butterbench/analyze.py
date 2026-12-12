#!/usr/bin/env python3
"""Scroll smoothness, measured: a probe's CSV (a frontend's scrollprobe scene) read, graphed, and judged.

The probe scrolls a chat at a steady speed, one step per frame (the ideal wheel), and writes each frame:
  F,t_ms,dt_ms,input_px,value,upper,page,start/total   (input: the scroll asked for so far, up negative)
  R,t_ms,key,y,height                                   (each row in sight: its widget, the same till redrawn; its top)
Content should move exactly as the input does: scrolled up by d, every row in sight moves down by d. Each frame's
error is how far the rows moved from that (their median), so a row jumping (older rows put in above without the view
held, a row's height guessed then measured) shows as a spike, and a stall as a long frame.

  analyze.py probe.csv [-o out.png] [--json]     prints a summary, writes the graph, exits 1 if it fails.

Pass: no frame's rows off by more than 2 px (beyond the top, where the scroll can't go on), p95 frame under 20 ms,
no frame over 50 ms. Any head (GTK, GPUI, web) writes the same CSV and is judged by the same lines.
"""
import argparse
import json
import statistics
import sys

ERR_PX, P95_MS, WORST_MS = 2.0, 20.0, 50.0


def read(path):
    frames, rows = [], {}
    for line in open(path):
        if line.startswith(("#", "kind")) or not line.strip():
            continue
        p = line.rstrip("\n").split(",")
        if p[0] == "F":
            start, total = (int(x) for x in p[7].split("/"))
            frames.append(dict(t=float(p[1]), dt=float(p[2]), input=float(p[3]), value=float(p[4]), upper=float(p[5]),
                               page=float(p[6]), start=start, total=total,
                               layout=float(p[8]) if len(p) > 9 and p[8] else None,
                               paint=float(p[9]) if len(p) > 9 and p[9] else None))
        elif p[0] == "R":
            rows.setdefault(float(p[1]), {})[int(p[2])] = float(p[3])
    for f in frames:
        f["rows"] = rows.get(f["t"], {})
    return frames


def judge(frames):
    out = []  # per frame: t, dt, asked, moved, err, top, loaded
    ideal = actual = 0.0
    for a, b in zip(frames, frames[1:]):
        asked = -(b["input"] - a["input"])  # (how far rows should move down)
        common = set(a["rows"]) & set(b["rows"])
        # (rows in sight in both, none the same: every row drawn again, so whether it jumped can't be seen)
        blind = bool(a["rows"]) and bool(b["rows"]) and not common
        moved = statistics.median(b["rows"][k] - a["rows"][k] for k in common) if common else None
        top = b["value"] <= 0.5 and asked > 0  # (at the top: it can't go on, rows rightly stop)
        # (at the end, going down: it can't go on either, and a live chat's end follows what's added)
        end = asked < 0 and any(f["value"] >= f["upper"] - f["page"] - 1 for f in (a, b))
        err = None if moved is None else moved - asked
        ideal += asked
        actual += moved if moved is not None else asked
        loaded = (b["start"], b["total"]) != (a["start"], a["total"])
        # (the phases written with b are the frame b's interval measures)
        out.append(dict(layout=b.get("layout"), paint=b.get("paint"), t=b["t"], dt=b["dt"], asked=asked, moved=moved, err=err, top=top, end=end, blind=blind, loaded=loaded, ideal=ideal,
                        actual=actual, start=b["start"], total=b["total"]))
    return out


def summary(per):
    dts = sorted(p["dt"] for p in per if p["dt"] > 0)
    errs = [abs(p["err"]) for p in per if p["err"] is not None and not p["top"] and not p["end"]]
    tops = sum(1 for p in per if p["top"])
    q = lambda xs, k: xs[min(len(xs) - 1, int(k * len(xs)))] if xs else 0.0
    s = dict(frames=len(per), fps=round(1000 * len(per) / max(1.0, per[-1]["t"] - per[0]["t"]), 1) if per else 0,
             dt_p50=round(q(dts, .5), 1), dt_p95=round(q(dts, .95), 1), dt_max=round(dts[-1] if dts else 0, 1),
             over_25ms=sum(1 for d in dts if d > 25), over_50ms=sum(1 for d in dts if d > 50),
             err_max_px=round(max(errs, default=0), 1), err_frames_over_2px=sum(1 for e in errs if e > ERR_PX),
             jump_total_px=round(sum(e for e in errs if e > ERR_PX), 1), frames_stuck_at_top=tops,
             loads=sum(1 for p in per if p["loaded"]), blind_frames=sum(1 for p in per if p["blind"]),
             # (the long frames' time, where it went: ticks and layout, paint and render, the rest)
             long_layout_ms=round(sum(p["layout"] or 0 for p in per if p["dt"] > 25), 1),
             long_paint_ms=round(sum(p["paint"] or 0 for p in per if p["dt"] > 25), 1),
             long_other_ms=round(sum(p["dt"] - (p["layout"] or 0) - (p["paint"] or 0) for p in per if p["dt"] > 25), 1),
             blocks_first=per[0]["total"] if per else 0, blocks_last=per[-1]["total"] if per else 0)
    # (a run that never got going (a covered window gets no frames), and frames where no row could be followed, fail)
    s["pass"] = (len(per) >= 30 and s["err_frames_over_2px"] == 0 and s["dt_p95"] <= P95_MS and s["over_50ms"] == 0
                 and tops == 0 and s["blind_frames"] == 0)
    return s


def plot(per, s, path, title):
    import matplotlib
    matplotlib.use("Agg")
    import matplotlib.pyplot as plt
    ink, muted, grid = "#0b0b0b", "#52514e", "#e4e3df"
    blue, orange, red = "#2a78d6", "#eb6834", "#d03b3b"
    t = [p["t"] / 1000 for p in per]
    fig, ax = plt.subplots(3, 1, figsize=(11, 8.5), sharex=True, gridspec_kw=dict(height_ratios=[3, 2, 2]))
    fig.patch.set_facecolor("#fcfcfb")
    for a in ax:
        a.set_facecolor("#fcfcfb")
        a.grid(True, color=grid, linewidth=0.8)
        for side in ("top", "right"):
            a.spines[side].set_visible(False)
        for side in ("left", "bottom"):
            a.spines[side].set_color(muted)
        a.tick_params(colors=muted, labelsize=9)
        for p in per:
            if p["loaded"]:
                a.axvline(p["t"] / 1000, color=orange, linewidth=1, alpha=0.5)
    ax[0].plot(t, [p["ideal"] for p in per], color=muted, linewidth=2, linestyle=(0, (4, 3)), label="Input (ideal)")
    ax[0].plot(t, [p["actual"] for p in per], color=blue, linewidth=2, label="Content on screen")
    ax[0].set_ylabel("Content moved (px)", color=ink)
    ax[0].legend(frameon=False, fontsize=9, loc="upper left")
    ax[0].set_title(title, loc="left", color=ink, fontsize=12)
    ev = [(p["t"] / 1000, p["err"]) for p in per if p["err"] is not None and not p["end"]]
    ax[1].vlines([x for x, _ in ev], 0, [e for _, e in ev], color=[red if abs(e) > ERR_PX else blue for _, e in ev],
                 linewidth=2)
    tops = [p["t"] / 1000 for p in per if p["top"]]
    if tops:
        ax[1].scatter(tops, [0] * len(tops), s=10, color=orange, label="Stuck at top (nothing older drawn yet)", zorder=3)
        ax[1].legend(frameon=False, fontsize=9, loc="lower left")
    ax[1].axhline(ERR_PX, color=muted, linewidth=1, linestyle=":")
    ax[1].axhline(-ERR_PX, color=muted, linewidth=1, linestyle=":")
    ax[1].set_ylabel("Rows off by (px / frame)", color=ink)
    # (each frame split: its layout, its paint, the rest)
    lay = [p["layout"] or 0 for p in per]
    pnt = [p["paint"] or 0 for p in per]
    ax[2].vlines(t, 0, [p["dt"] for p in per], color=[red if p["dt"] > 25 else blue for p in per], linewidth=2,
                 label="Rest (work between frames, waiting)")
    if any(lay) or any(pnt):
        ax[2].vlines(t, 0, [l + q for l, q in zip(lay, pnt)], color="#6250d6", linewidth=2, label="Paint")
        ax[2].vlines(t, 0, lay, color="#1baf7a", linewidth=2, label="Layout")
        ax[2].legend(frameon=False, fontsize=9, loc="upper left")
    ax[2].axhline(16.7, color=muted, linewidth=1, linestyle=":")
    ax[2].set_ylabel("Frame time (ms)", color=ink)
    ax[2].set_xlabel("Seconds (orange lines: more of the chat drawn or read)", color=ink)
    verdict = "PASS" if s["pass"] else "FAIL"
    fig.text(0.99, 0.005, f"{verdict} · p95 frame {s['dt_p95']} ms · worst {s['dt_max']} ms · {s['err_frames_over_2px']} "
             f"jumping frames, {s['jump_total_px']} px · {s['frames_stuck_at_top']} frames stuck at top · blocks "
             f"{s['blocks_first']}→{s['blocks_last']}", ha="right", va="bottom", color=muted, fontsize=9)
    fig.tight_layout(rect=(0, 0.02, 1, 1))
    fig.savefig(path, dpi=110)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("csv")
    ap.add_argument("-o", "--out")
    ap.add_argument("--title", default="Scroll smoothness")
    ap.add_argument("--json", action="store_true")
    a = ap.parse_args()
    per = judge(read(a.csv))
    s = summary(per)
    if not per:
        print(json.dumps(s) if a.json else "no frames: the probe never ran (its window covered, or the chat never drawn)")
        sys.exit(1)
    if a.out:
        plot(per, s, a.out, a.title)
    print(json.dumps(s) if a.json else "\n".join(f"{k}: {v}" for k, v in s.items()))
    sys.exit(0 if s["pass"] else 1)


if __name__ == "__main__":
    main()
