"""memsnap — what a Python process holds, sampled for telemetry (telemetry/memory/, a TelemetryMemory row each) every
telemetry.PROCS_S while it's on (telemetry.AWAY_PROCS_S with nobody at the machine): its memory as the OS counts it
(memreport's), its Python objects by type, the top TOP by count or approximate size and the GROWERS that changed most
since the snapshot before, each with its change; and, while memory tracing's on (telemetry_set's trace_memory, off
unless switched on: it slows everything), the SITES lines that hold most and their change. The host's process, Baude's
and Record's each take their own. No GTK.

The desktop counts and releases its object references a few thousand at a time on the GUI thread, since releasing
GTK resources from a worker is unsafe. Only the totals, formatting and optional allocation statistics run on a
worker. The host has no GTK objects and can take its full snapshot off its service threads.
"""
import gc
import os
import sys
import threading
import time
import tracemalloc
from collections import Counter

import memreport

TOP = 25  # (types kept: the most numerous, and the largest)
GROWERS = 10  # (and those that changed most since the snapshot before)
SITES = 25  # (allocation sites kept, while tracing)
CHUNK = 20_000  # (host objects counted with the GIL held at once)
UI_CHUNK = 4_096  # (objects counted and released in one GUI idle callback)
SIZE_EVERY = 64  # (one object in this many measured for its type's size)
PAUSE_S = 0.001  # (the GIL let go this long between chunks: a main loop waiting for it takes it)
NAME_MAX = 120
TOTALS = ("rss", "footprint", "uss", "malloc", "purgeable", "traced")  # (a row's totals, in bytes; a phone's its own)
_STARTED = []  # (tracemalloc started here, so it's stopped here)


def trace(on):
    """Memory tracing switched (tracemalloc, a frame a site): started if it's not running, stopped only if it was
    started here (PYTHONTRACEMALLOC's left alone)."""
    if on and not tracemalloc.is_tracing():
        tracemalloc.start(1)
        _STARTED.append(True)
    elif not on and _STARTED and tracemalloc.is_tracing():
        tracemalloc.stop()
        _STARTED.clear()


def type_name(t):
    m = getattr(t, "__module__", None)
    name = getattr(t, "__qualname__", None) or getattr(t, "__name__", "?")
    return (name if m in (None, "builtins") else f"{m}.{name}")[:NAME_MAX]


def _uss():
    """Linux: the process's private memory (smaps_rollup's), in bytes; None elsewhere."""
    try:
        with open("/proc/self/smaps_rollup") as f:
            return sum(int(line.split()[1]) * 1024 for line in f if line.startswith(("Private_Clean:", "Private_Dirty:")))
    except (OSError, ValueError, IndexError):
        return None


def totals():
    """The process's memory, as [{name, bytes}] (TOTALS'), what can be read of it."""
    m = memreport.memory()
    got = {"rss": int(m.get("rss") or 0) or None, "footprint": int(m["footprint"] * 2**20) or None,
           "uss": _uss(), "malloc": int(m["malloc"] * 2**20) or None, "purgeable": int(m["purgeable"] * 2**20) or None,
           "traced": tracemalloc.get_traced_memory()[0] if tracemalloc.is_tracing() else None}
    return [{"name": k, "bytes": got[k]} for k in TOTALS if got[k] is not None]


def count_types(objs, pause=lambda: None):
    """objs by type: (counts, approximate bytes), CHUNK at a time (pause() between: the GIL let go), each type's size
    from every SIZE_EVERY-th object, scaled up."""
    counts, sizes = Counter(), Counter()
    for i in range(0, len(objs), CHUNK):
        count_chunk(objs[i:i + CHUNK], counts, sizes)
        pause()
    return counts, sizes


def count_chunk(objects, counts, sizes):
    counts.update(map(type, objects))
    for obj in objects[::SIZE_EVERY]:
        try:
            sizes[type(obj)] += sys.getsizeof(obj) * SIZE_EVERY
        except Exception:  # noqa: BLE001 (a __sizeof__ that fails: not measured)
            pass


def held(counts, sizes, before):
    """The kept types (TelemetryHeld each): the TOP most numerous and the TOP largest, then the GROWERS that changed
    most since before ({type: (count, bytes)}, None: the first snapshot), the most numerous first."""
    keep = {t for t, _ in counts.most_common(TOP)} | {t for t, _ in sizes.most_common(TOP)}
    if before is not None:
        change = {t: counts.get(t, 0) - before.get(t, (0, 0))[0] for t in set(counts) | set(before)}
        keep |= {t for t, d in sorted(change.items(), key=lambda kv: -abs(kv[1]))[:GROWERS] if d}
    out = []
    for t in sorted(keep, key=lambda t: (-counts.get(t, 0), type_name(t))):
        n, b = counts.get(t, 0), sizes.get(t, 0)
        was = before.get(t, (0, 0)) if before is not None else None
        out.append({"name": type_name(t), "count": n, "bytes": b,
                    "count_change": n - was[0] if was else None, "bytes_change": b - was[1] if was else None})
    return out


def sites(stats, before):
    """The SITES allocation sites that hold most (TelemetrySite each), each with its change since before (stats: a
    tracemalloc snapshot's statistics by line, the most first; before, the last snapshot's, {frame: stat}, kept so it's
    not worked out again: None, the first)."""
    was = before or {}
    out = []
    for s in stats[:SITES]:
        f = s.traceback[0]
        b = was.get(f)
        out.append({"where": f"{f.filename}:{f.lineno}"[-NAME_MAX:], "bytes": s.size, "count": s.count,
                    "bytes_change": s.size - (b.size if b else 0) if before is not None else None,
                    "count_change": s.count - (b.count if b else 0) if before is not None else None})
    return out


class Snapper:
    """A process's snapshots, each against its last."""

    def __init__(self, app):
        self.app, self.lock = app, threading.Lock()
        self.before, self.traced = None, None  # ({type: (count, bytes)} of the last; its sites by line, {frame: stat})
        self.busy = False

    def take(self, now=None):
        """A snapshot now (a TelemetryMemory row, without its version), in any thread."""
        with self.lock:
            began = time.perf_counter()
            objs = gc.get_objects()
            try:
                counts, sizes = count_types(objs, lambda: time.sleep(PAUSE_S))
            finally:
                del objs
            return self._row(counts, sizes, began, now)

    def _row(self, counts, sizes, began, now=None):
        row = {"at": round(time.time() if now is None else now, 3), "app": self.app, "pid": os.getpid(),
               "objects": sum(counts.values()), "totals": totals(), "held": held(counts, sizes, self.before)}
        self.before = {t: (n, sizes.get(t, 0)) for t, n in counts.items()}
        if tracemalloc.is_tracing():
            snap = tracemalloc.take_snapshot().filter_traces(
                [tracemalloc.Filter(False, tracemalloc.__file__), tracemalloc.Filter(False, __file__)])
            stats = snap.statistics("lineno")
            row["sites"] = sites(stats, self.traced)
            self.traced = {st.traceback[0]: st for st in stats}
        else:
            self.traced = None
        row["took"] = round(time.perf_counter() - began, 4)
        return row

    def soon(self, done, idle=None):
        """Take a snapshot and call done(row) on a worker. On the desktop, idle(fn) schedules a repeating GUI callback
        so the only references that leave the GUI thread are counts and types. Skip if a snapshot is underway."""
        if self.busy:
            return
        self.busy = True
        if idle is None:
            self._finish(self.take, done)
            return

        def start():
            began = time.perf_counter()
            objects = gc.get_objects()
            counts, sizes = Counter(), Counter()

            def step():
                part = objects[-UI_CHUNK:]
                del objects[-UI_CHUNK:]
                count_chunk(part, counts, sizes)
                if objects:
                    return True
                self._finish(lambda: self._locked_row(counts, sizes, began), done)
                return False

            idle(step)
            return False
        idle(start)

    def _locked_row(self, counts, sizes, began):
        with self.lock:
            return self._row(counts, sizes, began)

    def _finish(self, take, done):
        def run():
            try:
                done(take())
            finally:
                self.busy = False
        threading.Thread(target=run, daemon=True, name="memsnap").start()


# ---- kept, and rolled up (the host's)
def _num(v):
    return isinstance(v, (int, float)) and not isinstance(v, bool)


def _int(v):
    return int(v) if _num(v) else None


def memory_of(r, app, ver=None):
    """A told snapshot as it's kept (TelemetryMemory), or None."""
    if not isinstance(r, dict) or not _num(r.get("at")):
        return None
    out = {"at": round(float(r["at"]), 3), "app": app, **({"pid": r["pid"]} if isinstance(r.get("pid"), int) else {}),
           **(ver or {})}
    for k in ("objects", "trim"):
        if _num(r.get(k)):
            out[k] = int(r[k])
    if _num(r.get("took")) and r["took"] >= 0:
        out["took"] = round(float(r["took"]), 4)
    out["totals"] = [{"name": str(t["name"])[:NAME_MAX], "bytes": int(t["bytes"])}
                     for t in (r.get("totals") or [])[:40] if isinstance(t, dict) and isinstance(t.get("name"), str)
                     and _num(t.get("bytes"))]
    out["held"] = [{"name": h["name"][:NAME_MAX], "count": int(h["count"]), "bytes": _int(h.get("bytes")),
                    "count_change": _int(h.get("count_change")), "bytes_change": _int(h.get("bytes_change"))}
                   for h in (r.get("held") or [])[:TOP * 2 + GROWERS] if isinstance(h, dict)
                   and isinstance(h.get("name"), str) and _num(h.get("count"))]
    if isinstance(r.get("sites"), list):
        out["sites"] = [{"where": s["where"][-NAME_MAX:], "bytes": int(s["bytes"]), "count": int(s["count"]),
                         "bytes_change": _int(s.get("bytes_change")), "count_change": _int(s.get("count_change"))}
                        for s in r["sites"][:SITES] if isinstance(s, dict) and isinstance(s.get("where"), str)
                        and _num(s.get("bytes")) and _num(s.get("count"))]
    return out


def _summed(lists, key):
    """Kept items over rows in time order: each as the last row it's in had it, its changes added up over them."""
    out = {}
    for items in lists:
        for x in items:
            got = out.get(x[key])
            x = dict(x)
            for k in ("count_change", "bytes_change"):
                if got is not None and got.get(k) is not None:
                    x[k] = got[k] + (x.get(k) or 0)
            out[x[key]] = x
    return list(out.values())


def _mean(xs):
    xs = [x for x in xs if _num(x)]
    return sum(xs) / len(xs) if xs else None


def roll(rows, span):
    """Snapshots rolled up, a row each span seconds a process (and each version of its code): totals, objects and
    what they took their mean, the trim level the worst, the types and sites as the last had them with their changes
    added up (and a type that changed and left them, kept); span on each."""
    groups = {}
    for r in rows:
        groups.setdefault((int(r["at"] // span), r.get("app"), r.get("pid"), r.get("commit"), r.get("wire")),
                          []).append(r)
    out = []
    for (bucket, app, pid, commit, wire_v), these in sorted(groups.items(), key=lambda kv: (kv[0][0], str(kv[0][1:]))):
        these.sort(key=lambda r: r["at"])
        row = {"at": bucket * span, "span": span, "app": app, "commit": commit, "wire": wire_v,
               **({"pid": pid} if pid is not None else {})}
        if (m := _mean(r.get("objects") for r in these)) is not None:
            row["objects"] = int(m)
        if (m := _mean(r.get("took") for r in these)) is not None:
            row["took"] = round(m, 4)
        if trims := [r["trim"] for r in these if _num(r.get("trim"))]:
            row["trim"] = max(trims)
        by = {}
        for r in these:
            for t in r.get("totals") or []:
                by.setdefault(t["name"], []).append(t["bytes"])
        row["totals"] = [{"name": n, "bytes": int(sum(bs) / len(bs))} for n, bs in by.items()]
        last = {h["name"] for h in these[-1].get("held") or []}
        row["held"] = [h for h in _summed([r.get("held") or [] for r in these], "name")
                       if h["name"] in last or h.get("count_change")]
        if any("sites" in r for r in these):
            last = {x["where"] for x in these[-1].get("sites") or []}
            row["sites"] = [x for x in _summed([r.get("sites") or [] for r in these], "where") if x["where"] in last]
        out.append(row)
    return out


def growing(rows, n=8):
    """What grew most over rows (one process's, in time order): [(name, count change, bytes change)], the most
    count first, each one's changes after the first row added up (the first's is from before them)."""
    got = {}
    for r in rows[1:]:
        for h in r.get("held") or []:
            g = got.setdefault(h["name"], [0, 0])
            g[0] += h.get("count_change") or 0
            g[1] += h.get("bytes_change") or 0
    ranked = sorted(((k, c, b) for k, (c, b) in got.items() if c > 0 or b > 0), key=lambda x: (-x[1], -x[2], x[0]))
    return ranked[:n]


def by_process(rows, n=8):
    """rows (any processes', in time order) as the Telemetry page shows them: a process each, as its latest snapshot
    has it, with what grew most over them all (growing's): [{app, pid, totals, objects, trim, sites, grew}], the host's
    first, then Baude's, Record's and the phone's, each by pid."""
    procs = {}
    for r in rows:
        procs.setdefault((r.get("app"), r.get("pid")), []).append(r)
    order = ("host", "baude", "record", "phone")
    out = []
    for (app, pid), these in sorted(procs.items(), key=lambda kv: (order.index(kv[0][0]) if kv[0][0] in order else 9,
                                                                  kv[0][1] or 0)):
        last = these[-1]
        out.append({"app": app, "pid": pid, "totals": {t["name"]: t["bytes"] for t in last.get("totals") or []},
                    "objects": last.get("objects"), "trim": last.get("trim"), "grew": growing(these, n),
                    "sites": sorted((s for s in last.get("sites") or [] if (s.get("bytes_change") or 0) > 0),
                                    key=lambda s: -s["bytes_change"])[:n]})
    return out


def said_count(n):
    """A count as the page says it: 950, 12.3k, 1.2M."""
    return f"{n / 1e6:.1f}M" if abs(n) >= 1e6 else f"{n / 1e3:.1f}k" if abs(n) >= 1e4 else f"{n:,}"
