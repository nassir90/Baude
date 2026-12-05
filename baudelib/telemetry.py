"""telemetry — a host's: what the apps on its machine saw done in chats (the telemetry op's events, each kept as it's
told, at its own time), samples of its machine every SAMPLE_S (load, memory, swap, memory pressure, and the CPU and memory of
its own process and of each app's on it: Baude's, Record's, Emission's, Multiplex's), and line profiles (lineprofile:
its own, and those its apps send), what its own process and Baude's and Record's hold (memsnap's snapshots, with
its processes' samples; memory traced too while trace_memory's switched on), and the errors of every process on its machine (errorbook's: its own, and those its
apps tell it), each row with the commit and wire version of the code that made it, while it's on; all read back over a stretch by telemetry_read, from any member of the
mesh, and switched by telemetry_set (Settings → Telemetry, any head). Line profiling is switched on and off there too;
what each process profiles is picked from what its counts show took the user's time (baudelib.aim, again every
aim.ROTATE_S) unless telemetry_set names others for it (python3 -m
baudelib.telemetry profile, from any member of the mesh). Kept in the host's state folder only,
telemetry/<events|metrics|profiles|counters|links|memory>/YYYY-MM-DD.jsonl (the day of each line's time, this machine's),
telemetry/errors.json (each error once, by its process and fingerprint), and
telemetry/state.json (on, line profiling on, and what's named in place of a process's defaults). Nothing here sends it
anywhere else.

Chat sizes aren't kept: chat_size works one out from a chat's transcript as it is when it's asked. gather() pulls every
host's into one, by their times. No GTK, no dependency but line_profiler's (lineprofile's, optional)."""
import ctypes
import ctypes.util
import datetime
import json
import os
import re
import shutil
import subprocess
import sys
import threading
import time

from baudelib import aim, atomicfile, counters, deps, errorbook, funccount, lineprofile, memsnap, uiindex, wire

SAMPLE_S = 5  # (how often the machine is sampled while it's on, someone at it)
DISK_GAP_S = 3 * 60  # (disks' rates only from a sample this recent: one older's from before sampling stopped)
MACHINE_S = 60  # (how often the machine alone is, while telemetry's off and Sample the Machine's on: #473)
PROCS_S = 30  # (how often its processes are, with it)
AWAY_SAMPLE_S, AWAY_PROCS_S = 30, 120  # (the same with nobody at the machine)
AWAY_IDLE_S = 300  # (no input for this long: nobody's at it)
MINUTE_AFTER_DAYS, HOUR_AFTER_DAYS = 1, 7  # (samples older than this rolled up to a row a minute, then a row an hour;
# counts, already a row a minute, to a row an hour)
PROFILE_S = 30  # (how often what's profiled is saved)
MEMORY_SPANS = (600, 3600)  # (memory snapshots rolled up after MINUTE_AFTER_DAYS to a row each 10 minutes, after
# HOUR_AFTER_DAYS to a row an hour: they're bigger than samples)
KEEP_DAYS = {"events": 400, "metrics": 90, "profiles": 30, "errors": 90, "counters": 90, "links": 90,
             "memory": 90}  # (events back a year: the tokens' grid;
# an error since it last happened)
ERRORS_FLUSH_S = 1  # (errors written this long after one comes, those meanwhile with it)
ERRORS_KEPT = 1000  # (errors kept: the latest by when they last happened)
LIMIT = 5000  # (telemetry_read's most of each, the latest kept)
EVENTS_MAX = 1000  # (one telling's)
APPS = tuple(wire.DEFS["Telemetry"]["properties"]["app"]["enum"])
PROCS = tuple(wire.DEFS["TelemetryProc"]["properties"]["app"]["enum"])
KINDS = tuple(wire.DEFS["TelemetryEvent"]["properties"]["kind"]["enum"])
PROFILED = tuple(wire.DEFS["TelemetryProfiling"]["properties"]["app"]["enum"])
WHAT = tuple(wire.DEFS["TelemetryRead"]["properties"]["what"]["items"]["enum"])
TEXT_MAX = 200
_EVENT_TEXT = ("host", "session", "turn", "model", "effort")
_EVENT_NUM = ("seconds",)
TOKENS = ("tokens_input", "tokens_cache_write", "tokens_cache_read", "tokens_out")  # (a turn's, each kind apart)
_EVENT_INT = (*TOKENS, "tokens_in")
_KINDS = {"tokens_input": "input", "tokens_cache_write": "cache_write", "tokens_cache_read": "cache_read",
          "tokens_out": "output", "tokens_in": "input_with_cache"}  # (an event's tokens: usage's names for them)
ERROR_APPS = tuple(wire.DEFS["TelemetryError"]["properties"]["app"]["enum"])
_ERROR_TEXT = ("file", "function", "commit", "first_commit", "screen", "part", "wire_op")
_ERROR_LATEST = ("message", "file", "line", "function", "stack", "commit", "wire", "screen", "part", "wire_op", "code",
                 "crumbs", "trace")  # (an error's, as it was the last time)
CRUMB_ACTIONS = tuple(wire.DEFS["TelemetryCrumb"]["properties"]["action"]["enum"])
CRUMBS_MAX = 8
COUNT_KINDS = counters.KINDS
LINK_APPS = tuple(wire.DEFS["TelemetryLink"]["properties"]["app"]["enum"])
LINK_KINDS = tuple(wire.DEFS["TelemetryLink"]["properties"]["kind"]["enum"])
LINK_PLACES = ("direct", "lan", "relay", "mesh")
LINK_REASONS = ("let_go", "silent", "eof", "server_closed", "socket", "timeout", "refused", "dns", "auth", "key", "no_route",
                "hello_refused")  # (TelemetryLink's reason, as its description lists them)
LINK_CAUSES = ("network_lost", "network_changed", "frozen", "idle", "background", "screen_off")
_LINK_TEXT = ("host", "name", "error", "said", "network", "network_before", "trace")
_LINK_SECONDS = ("up_seconds", "down_seconds", "frozen_seconds")
COUNTS_MAX = 2000  # (one row's)


def folder(state_dir):
    return os.path.join(state_dir, "telemetry")


def _num(v):
    return isinstance(v, (int, float)) and not isinstance(v, bool)


def version(commit, wire_version):
    """A row's version fields: the commit (its first 12 characters) and wire version of the code that made it."""
    return {"commit": commit[:12] if isinstance(commit, str) and commit else None,
            "wire": wire_version if isinstance(wire_version, int) and not isinstance(wire_version, bool) else None}


def tokens_of(msg):
    """A turn's result's tokens, each kind apart (TOKENS): input not read from a cache, written to it, read from it,
    and output. Claude Code's model_usage_since_last_result where it has it (every call since its previous result,
    subagents' and compaction's too, each call on one result only), else its usage (the turn's main loop's calls);
    the agents Baude runs in its place (Codex, pi, Apple, the phone's) say a turn's in usage's shape."""
    by_model = msg.get("model_usage_since_last_result")
    if isinstance(by_model, dict):
        parts = [m for m in by_model.values() if isinstance(m, dict)]
        keys = ("inputTokens", "cacheCreationInputTokens", "cacheReadInputTokens", "outputTokens")
    else:
        parts = [msg["usage"]] if isinstance(msg.get("usage"), dict) else []
        keys = ("input_tokens", "cache_creation_input_tokens", "cache_read_input_tokens", "output_tokens")
    out = {}
    for name, key in zip(TOKENS, keys):
        out[name] = sum(max(0, int(p[key])) for p in parts if _num(p.get(key)))
    return out


def event_of(e, app, ver=None):
    """A told event as it's kept (what isn't as the wire has it left out), or None."""
    if not isinstance(e, dict) or e.get("kind") not in KINDS or not _num(e.get("at")):
        return None
    out = {"at": round(float(e["at"]), 3), "app": app, "kind": e["kind"], **(ver or {})}
    for k in _EVENT_TEXT:
        if isinstance(e.get(k), str) and e[k]:
            out[k] = e[k][:TEXT_MAX]
    if "host" not in out or "session" not in out:
        return None
    for k in _EVENT_NUM:
        if _num(e.get(k)) and e[k] >= 0:
            out[k] = round(float(e[k]), 3)
    for k in _EVENT_INT:
        if isinstance(e.get(k), int) and not isinstance(e[k], bool) and e[k] >= 0:
            out[k] = e[k]
    return out


def link_of(x, app, ver=None):
    """A told link row (a drop, a failed try, a comeback, or what the device did) as it's kept, or None."""
    if not isinstance(x, dict) or x.get("kind") not in LINK_KINDS or not _num(x.get("at")):
        return None
    out = {"at": round(float(x["at"]), 3), "app": app if app in LINK_APPS else "phone", "kind": x["kind"], **(ver or {})}
    for k in _LINK_TEXT:
        if (v := _text(x.get(k))) is not None:
            out[k] = v
    for k, known in (("place", LINK_PLACES), ("reason", LINK_REASONS), ("cause", LINK_CAUSES)):
        if x.get(k) in known:
            out[k] = x[k]
    for k in _LINK_SECONDS:
        if _num(x.get(k)) and x[k] >= 0:
            out[k] = round(float(x[k]), 3)
    if isinstance(x.get("attempts"), int) and not isinstance(x["attempts"], bool) and x["attempts"] >= 0:
        out["attempts"] = x["attempts"]
    for k in ("screen", "front", "idle"):
        if isinstance(x.get(k), bool):
            out[k] = x[k]
    return out


def profile_of(p, app, ver=None):
    """A told profile as it's kept, or None."""
    if not isinstance(p, dict) or not _num(p.get("at")) or not _num(p.get("from")) or not isinstance(p.get("lines"), list):
        return None
    lines = [{"file": str(x["file"])[:TEXT_MAX], "line": x["line"], "function": str(x["function"])[:TEXT_MAX],
              "code": x["code"][:TEXT_MAX] if isinstance(x.get("code"), str) else None, "hits": x["hits"],
              "seconds": float(x["seconds"])}
             for x in p["lines"][:lineprofile.LINES_MAX] if isinstance(x, dict) and isinstance(x.get("file"), str)
             and isinstance(x.get("line"), int) and isinstance(x.get("function"), str)
             and isinstance(x.get("hits"), int) and _num(x.get("seconds"))]
    picked = [aim.pick_of(x) for x in (p.get("picked") or [])[:aim.CANDIDATES]]
    picked = [x for x in picked if x is not None]
    return {"at": float(p["at"]), "from": float(p["from"]), "app": app, "lines": lines, "picked": picked,
            **(ver or {})} if lines else None


def _text(v, n=TEXT_MAX):
    return v[:n] if isinstance(v, str) and v else None


def counters_of(row, app, ver=None):
    """A told row of counts as it's kept, or None. A part named by its screen and a copy key ("Entity.kind|copy:key",
    the phone's: it has no schema/ui of its own) named as its part, where the entity has one with that key."""
    if not isinstance(row, dict) or not _num(row.get("at")) or not _num(row.get("from")) or \
            not isinstance(row.get("counts"), list):
        return None
    counts = []
    for c in row["counts"][:COUNTS_MAX]:
        if not isinstance(c, dict) or c.get("kind") not in COUNT_KINDS or not isinstance(c.get("name"), str) or \
                not c["name"] or not isinstance(c.get("count"), int) or c["count"] < 0 or not _num(c.get("seconds")):
            continue
        name = c["name"][:counters.NAME_MAX]
        if c["kind"] in ("part", "menu") and "|copy:" in name:
            entity, _, key = name.partition("|copy:")
            part = uiindex.part_by_copy(entity, key)
            name = f"{entity}/{part}" if part else f"{entity}/({key})"
        counts.append({"kind": c["kind"], "name": name, "count": c["count"], "seconds": round(float(c["seconds"]), 6),
                       "max": round(float(c["max"]), 6) if _num(c.get("max")) else None, **own_of(c),
                       **failures_of(c)})
    if not counts:
        return None
    return {"at": round(float(row["at"]), 3), "from": round(float(row["from"]), 3), "app": app, "counts": counts,
            **(ver or {})}


def failures_of(c):
    """A told program count's failures, as kept ({failures}), or nothing."""
    got = c.get("failures") if c.get("kind") == "subprocess" and isinstance(c.get("failures"), dict) else {}
    got = {k: n for k, n in got.items() if k in counters.FAILURES and isinstance(n, int) and not isinstance(n, bool)
           and n > 0}
    return {"failures": got} if got else {}


def own_of(c):
    """A told function count's own time and what it ran within, as kept ({own, within}), or nothing."""
    if c.get("kind") != "function" or not _num(c.get("own")):
        return {}
    within = [{"kind": w["kind"], "name": str(w["name"])[:counters.NAME_MAX], "seconds": round(float(w["seconds"]), 6)}
              for w in (c.get("within") if isinstance(c.get("within"), list) else [])[:funccount.WITHIN_MAX]
              if isinstance(w, dict) and w.get("kind") in ("part", "menu", "op") and isinstance(w.get("name"), str)
              and _num(w.get("seconds"))]
    return {"own": round(max(float(c["own"]), 0.0), 6), "within": within}


def counted(rows, legacy=()):
    """Rows of counts added up (TelemetryCount each, with its process): by process, kind and name, the most times
    first. legacy: what Baude kept before counts (screen time per place, menu uses), added in as screens and menu
    items named by their copy keys."""
    out, own, failed = {}, {}, {}
    for r in rows:
        for c in r.get("counts") or []:
            key = (r.get("app"), c["kind"], c["name"])
            got = out.setdefault(key, [0, 0.0, 0.0])
            got[0] += c["count"]
            got[1] += c["seconds"]
            got[2] = max(got[2], c.get("max") or 0)
            for how, n in (c.get("failures") or {}).items():
                mine = failed.setdefault(key, {})
                mine[how] = mine.get(how, 0) + n
            if "own" in c:
                mine = own.setdefault(key, [0.0, {}])
                mine[0] += c["own"]
                for w in c.get("within") or []:
                    mine[1][(w["kind"], w["name"])] = mine[1].get((w["kind"], w["name"]), 0.0) + w["seconds"]
    for app, kind, name, count, seconds in legacy:
        got = out.setdefault((app, kind, name), [0, 0.0, 0.0])
        got[0] += count
        got[1] += seconds
    return [{"app": a, "kind": k, "name": n, "count": c, "seconds": round(s, 6), "max": round(m, 6) if m else None,
             **counters.own_of(own.get((a, k, n))), **({"failures": failed[a, k, n]} if (a, k, n) in failed else {})}
            for (a, k, n), (c, s, m) in sorted(out.items(), key=lambda kv: (kv[0][1] == "function", -kv[1][0], -kv[1][1], kv[0][2]))]


def crumb_of(c):
    if not isinstance(c, dict) or not _num(c.get("at")) or c.get("action") not in CRUMB_ACTIONS:
        return None
    return {"at": round(float(c["at"]), 3), "action": c["action"],
            **{k: _text(c.get(k)) for k in ("screen", "part", "widget")}}


SENDERS_KEPT = 5  # (an error's distinct senders kept: the latest)


def from_of(f):
    """A told trace's from as it's kept (TraceFrom's fields)."""
    f = f if isinstance(f, dict) else {}
    pid = f.get("pid") if isinstance(f.get("pid"), int) and not isinstance(f.get("pid"), bool) else None
    return {"app": _text(f.get("app")) or "?", "host": _text(f.get("host")), "pid": pid,
            "commit": _text(f.get("commit"), 12)}


def trace_of(t):
    """A told trace as it's kept (Trace's, its ids W3C's), or None."""
    if not wire.is_trace(t):
        return None
    return {"id": t["id"], "span": t["span"], "parent": t["parent"] if wire.is_trace_id(t.get("parent"), True) else None,
            "from": from_of(t.get("from"))}


def _sender_key(s):
    return (s.get("app"), s.get("host"), s.get("commit"))


def senders_of(rows):
    """Told senders as they're kept (TelemetrySender's), the latest SENDERS_KEPT distinct ones, the latest first."""
    told = [{**from_of(s), "trace": s["trace"] if wire.is_trace_id(s.get("trace")) else None,
             "count": s["count"], "last": round(float(s["last"]), 3)}
            for s in (rows if isinstance(rows, list) else ())[:50] if isinstance(s, dict) and
            isinstance(s.get("count"), int) and not isinstance(s["count"], bool) and s["count"] > 0 and _num(s.get("last"))]
    return merge_senders([], told)


def merge_senders(old, new):
    """Two lists of senders as one: each sender's counts added, its latest pid and trace, the latest SENDERS_KEPT."""
    out = {}
    for s in [*reversed(new), *old]:  # (the newest first, as they tie)
        got = out.get(_sender_key(s))
        if got is None:
            out[_sender_key(s)] = dict(s)
            continue
        if s["last"] > got["last"]:
            got.update(pid=s["pid"], trace=s["trace"], last=s["last"])
        got["count"] += s["count"]
    return sorted(out.values(), key=lambda s: -s["last"])[:SENDERS_KEPT]


def error_of(e, app, ver=None):
    """A told error as it's kept (what isn't as the wire has it left out), or None. ver: its telling's version,
    for one that doesn't say its own."""
    if not isinstance(e, dict) or e.get("kind") not in errorbook.KINDS or not all(
            isinstance(e.get(k), str) and e[k] for k in ("fingerprint", "type")) or not _num(e.get("first")) \
            or not _num(e.get("last")) or not isinstance(e.get("count"), int) or e["count"] < 1:
        return None
    app = e["app"] if e.get("app") in ERROR_APPS and app == "host" else app
    out = {"app": app, "kind": e["kind"], "fingerprint": e["fingerprint"][:TEXT_MAX], "type": e["type"][:TEXT_MAX],
           "message": _text(e.get("message"), errorbook.TEXT_MAX) or "", "count": e["count"],
           "first": round(float(e["first"]), 3), "last": round(float(e["last"]), 3),
           **{k: _text(e.get(k)) for k in _ERROR_TEXT},
           "line": e["line"] if isinstance(e.get("line"), int) and not isinstance(e["line"], bool) else None,
           "wire": e["wire"] if isinstance(e.get("wire"), int) and not isinstance(e["wire"], bool) else None,
           "code": e["code"] if isinstance(e.get("code"), (str, int)) and not isinstance(e["code"], bool) else None,
           "stack": [x[:TEXT_MAX] for x in e.get("stack") or [] if isinstance(x, str)][-errorbook.STACK_MAX:],
           "crumbs": [c for c in (crumb_of(x) for x in (e.get("crumbs") or [])[-CRUMBS_MAX:]) if c],
           "trace": trace_of(e.get("trace")), "senders": senders_of(e.get("senders"))}
    if not out["senders"] and app == "host" and isinstance(e.get("trace"), dict) and "from" in e["trace"]:  # (a
        # host's: who sent what it answered, by its trace, or its connection's hello for one with none)
        out["senders"] = [{**from_of(e["trace"]["from"]), "trace": (out["trace"] or {}).get("id"),
                           "count": out["count"], "last": out["last"]}]
    if ver and out["commit"] is None and out["wire"] is None:
        out.update(ver)
    out["first_commit"] = out["first_commit"] or out["commit"]
    return out


# ---- the machine, sampled
_CLK = os.sysconf("SC_CLK_TCK") if hasattr(os, "sysconf") and sys.platform != "darwin" else 100
_PAGE = os.sysconf("SC_PAGE_SIZE") if hasattr(os, "sysconf") else 4096


class _TaskInfo(ctypes.Structure):
    """macOS's struct proc_taskinfo (sys/proc_info.h), as proc_pidinfo's PROC_PIDTASKINFO fills it."""
    _fields_ = [(n, ctypes.c_uint64) for n in ("virtual_size", "resident_size", "total_user", "total_system",
                                               "threads_user", "threads_system")] + \
        [(n, ctypes.c_int32) for n in ("policy", "faults", "pageins", "cow_faults", "messages_sent",
                                       "messages_received", "syscalls_mach", "syscalls_unix", "csw", "threadnum",
                                       "numrunning", "priority")]


class _Timebase(ctypes.Structure):
    _fields_ = [("numer", ctypes.c_uint32), ("denom", ctypes.c_uint32)]


def _mac_args(pid):
    """A macOS process's command line (sysctl's KERN_PROCARGS2: argc, the executable's path, then argv), or None."""
    libc = _mac()[0]
    mib, size = (ctypes.c_int * 3)(1, 49, pid), ctypes.c_size_t(0)  # (CTL_KERN, KERN_PROCARGS2)
    if libc.sysctl(mib, 3, None, ctypes.byref(size), None, ctypes.c_size_t(0)) != 0 or not size.value:
        return None
    buf = ctypes.create_string_buffer(size.value)
    if libc.sysctl(mib, 3, buf, ctypes.byref(size), None, ctypes.c_size_t(0)) != 0:
        return None
    raw = buf.raw[:size.value]
    argc = int.from_bytes(raw[:4], sys.byteorder)
    _path, _, rest = raw[4:].partition(b"\0")
    return b" ".join(rest.lstrip(b"\0").split(b"\0")[:argc]).decode("utf-8", "replace")


def commands(pids):
    """{pid: its command line} of those still running (no program started: macOS's sysctl, Linux's /proc)."""
    out = {}
    for pid in pids:
        try:
            if sys.platform == "darwin":
                if (text := _mac_args(pid)) is not None:
                    out[pid] = text
                continue
            with open(f"/proc/{pid}/cmdline", "rb") as f:
                out[pid] = f.read().replace(b"\0", b" ").decode("utf-8", "replace")
        except (OSError, AttributeError, TypeError, ValueError, ctypes.ArgumentError):
            continue
    return out


def proc_stats(pids):
    """{pid: (CPU seconds so far, resident bytes)} of those still running (no program started: macOS's libproc,
    proc_pidinfo, Linux's /proc)."""
    out = {}
    if not pids:
        return out
    if sys.platform == "darwin":
        try:
            libc = _mac()[0]
            if not _TIMEBASE:
                tb = _Timebase()
                libc.mach_timebase_info(ctypes.byref(tb))
                _TIMEBASE.append(tb.numer / tb.denom / 1e9)  # (proc_taskinfo's times are mach ticks)
            info = _TaskInfo()
            for pid in pids:
                if libc.proc_pidinfo(pid, 4, ctypes.c_uint64(0), ctypes.byref(info), ctypes.sizeof(info)) == \
                        ctypes.sizeof(info):  # (PROC_PIDTASKINFO)
                    out[pid] = ((info.total_user + info.total_system) * _TIMEBASE[0], info.resident_size)
        except (OSError, AttributeError, TypeError, ValueError, ctypes.ArgumentError):
            pass
        return out
    for pid in pids:
        try:
            with open(f"/proc/{pid}/stat") as f:
                stat = f.read().rsplit(")", 1)[1].split()
            with open(f"/proc/{pid}/statm") as f:
                rss = int(f.read().split()[1]) * _PAGE
            out[pid] = ((int(stat[11]) + int(stat[12])) / _CLK, rss)
        except (OSError, IndexError, ValueError):
            continue
    return out


_TIMEBASE = []


def footprint(pid):
    """A process's memory, in bytes, or None: macOS's physical footprint (proc_pid_rusage's: what Activity Monitor
    says, the GPU's buffers in it, as a model's weights and cache are on Apple silicon), elsewhere its resident memory."""
    if sys.platform != "darwin":
        return (proc_stats([pid]).get(pid) or (None, None))[1]
    try:
        buf = ctypes.create_string_buffer(512)  # (struct rusage_info_v2 and more)
        if _mac()[0].proc_pid_rusage(pid, 2, buf) != 0:  # (RUSAGE_INFO_V2)
            return None
        return int.from_bytes(buf.raw[72:80], sys.byteorder) or None  # (ri_phys_footprint: after a 16-byte uuid and
        # seven counts)
    except (OSError, AttributeError, TypeError, ValueError, ctypes.ArgumentError):
        return None


_PRESSURES = {1: "normal", 2: "warning", 4: "critical"}  # (macOS's kern.memorystatus_vm_pressure_level, dispatch's)


class _VMStats(ctypes.Structure):
    """The head of macOS's struct vm_statistics64 (mach/vm_statistics.h), as host_statistics64 fills it."""
    _fields_ = [(n, ctypes.c_uint32) for n in ("free", "active", "inactive", "wire")] + \
        [(n, ctypes.c_uint64) for n in ("zero_fill", "reactivations", "pageins", "pageouts", "faults", "cow_faults",
                                        "lookups", "hits", "purges")] + \
        [(n, ctypes.c_uint32) for n in ("purgeable", "speculative")] + \
        [(n, ctypes.c_uint64) for n in ("decompressions", "compressions", "swapins", "swapouts")] + \
        [(n, ctypes.c_uint32) for n in ("compressor", "throttled", "external", "internal")] + \
        [("uncompressed_in_compressor", ctypes.c_uint64)]


class _SwapUsage(ctypes.Structure):
    """macOS's struct xsw_usage (sys/sysctl.h), vm.swapusage's."""
    _fields_ = [("total", ctypes.c_uint64), ("avail", ctypes.c_uint64), ("used", ctypes.c_uint64),
                ("pagesize", ctypes.c_uint32), ("encrypted", ctypes.c_int32)]


_MAC = []  # (libSystem and this host's port, found once)


def _mac():
    if not _MAC:
        libc = ctypes.CDLL(ctypes.util.find_library("c"), use_errno=True)
        libc.mach_host_self.restype = ctypes.c_uint32
        _MAC.append((libc, libc.mach_host_self()))
    return _MAC[0]


def _sysctl(name, value):
    """value filled from macOS's sysctl name; False if it can't be read."""
    libc = _mac()[0]
    size = ctypes.c_size_t(ctypes.sizeof(value))
    return libc.sysctlbyname(name.encode(), ctypes.byref(value), ctypes.byref(size), None, ctypes.c_size_t(0)) == 0


def _mac_memory():
    total, page, level = ctypes.c_uint64(), ctypes.c_uint64(), ctypes.c_uint32()
    if not _sysctl("hw.memsize", total) or not _sysctl("hw.pagesize", page):
        return {}
    out = {"memory_total": total.value}
    libc, host = _mac()
    vm = _VMStats()
    count = ctypes.c_uint32(ctypes.sizeof(vm) // 4)
    if libc.host_statistics64(host, 4, ctypes.byref(vm), ctypes.byref(count)) == 0:  # (HOST_VM_INFO64)
        # Activity Monitor's Memory Used: app memory (anonymous, less purgeable), wired and compressed
        used = (max(0, vm.internal - vm.purgeable) + vm.wire + vm.compressor) * page.value
        out.update(memory_used=used)
    swap = _SwapUsage()
    if _sysctl("vm.swapusage", swap):
        out.update(swap_total=swap.total, swap_used=swap.used)
    if _sysctl("kern.memorystatus_vm_pressure_level", level):
        out["memory_pressure"] = _PRESSURES.get(level.value)
    return out


def _linux_memory():
    out = {}
    try:
        with open("/proc/meminfo") as f:
            info = {k: int(v.split()[0]) * 1024 for k, v in (line.split(":", 1) for line in f if ":" in line)}
        out.update(memory_total=info["MemTotal"],
                   memory_used=info["MemTotal"] - info["MemAvailable"])
        if "SwapTotal" in info:
            out.update(swap_total=info["SwapTotal"], swap_used=info["SwapTotal"] - info.get("SwapFree", 0))
    except (OSError, KeyError, ValueError):
        pass
    try:  # (PSI: missing before 4.20, off with psi=0 or without CONFIG_PSI)
        with open("/proc/pressure/memory") as f:
            some = dict(kv.split("=") for kv in f.readline().split()[1:])
        out["memory_stall"] = float(some["avg10"])
    except (OSError, KeyError, ValueError):
        pass
    return out


def memory():
    """This machine's memory, swap and memory pressure, as a TelemetrySample's fields (each None if it can't be
    told): bytes in use, swap in use of its total, macOS's
    pressure level and Linux's share of the last 10 seconds some task stalled waiting on memory (PSI's some avg10)."""
    out = dict.fromkeys(("memory_total", "memory_used", "swap_total", "swap_used",
                         "memory_pressure", "memory_stall"))
    try:
        out.update(_mac_memory() if sys.platform == "darwin" else _linux_memory())
    except (OSError, AttributeError, TypeError, ValueError, ctypes.ArgumentError):
        pass
    return out


def _disk_bytes():
    """(bytes read, bytes written) by this machine's disks since it started, or None if that can't be told: Linux's
    /proc/diskstats over its whole disks (/sys/block's, loop and RAM ones left out), macOS's IOKit block drivers'."""
    try:
        if sys.platform == "darwin":
            text = subprocess.run(["ioreg", "-r", "-c", "IOBlockStorageDriver", "-k", "Statistics", "-d", "1"],
                                  capture_output=True, text=True, timeout=5).stdout
            read = sum(int(n) for n in re.findall(r'"Bytes \(Read\)"=(\d+)', text))
            wrote = sum(int(n) for n in re.findall(r'"Bytes \(Write\)"=(\d+)', text))
            return (read, wrote) if text else None
        def layered(d):  # (over other disks: LVM's, RAID's, LUKS's; what's read through it is read from them too)
            try:
                return bool(os.listdir(os.path.join("/sys/block", d, "slaves")))
            except OSError:
                return False
        disks = {d for d in os.listdir("/sys/block")
                 if not d.startswith(("loop", "ram", "zram", "dm-", "md", "nbd", "sr")) and not layered(d)}
        read = wrote = 0
        with open("/proc/diskstats") as f:
            for line in f:
                parts = line.split()
                if len(parts) > 9 and parts[2] in disks:
                    read += int(parts[5]) * 512
                    wrote += int(parts[9]) * 512
        return read, wrote
    except (OSError, ValueError, subprocess.SubprocessError):
        return None


def battery():
    """This machine's battery, as a TelemetrySample's fields: its charge (percent) and whether it's charging; both
    None for a machine without one (or where it can't be told)."""
    out = {"battery": None, "battery_charging": None}
    try:
        if sys.platform == "darwin":
            text = subprocess.run(["pmset", "-g", "batt"], capture_output=True, text=True, timeout=5).stdout
            if m := re.search(r"(\d+)%;\s*([\w ]+?);", text):
                out.update(battery=int(m.group(1)), battery_charging=m.group(2).strip() in ("charging", "charged",
                                                                                           "finishing charge"))
            return out
        for name in sorted(os.listdir("/sys/class/power_supply")):
            base = os.path.join("/sys/class/power_supply", name)
            try:
                with open(os.path.join(base, "type")) as f:
                    if f.read().strip() != "Battery":
                        continue
                with open(os.path.join(base, "capacity")) as f:
                    out["battery"] = int(f.read().strip())
                with open(os.path.join(base, "status")) as f:
                    out["battery_charging"] = f.read().strip() in ("Charging", "Full")
                break
            except (OSError, ValueError):
                continue
    except (OSError, subprocess.SubprocessError):
        pass
    return out


def disk_space():
    """The disk the home folder's on: its size and what's used of it (bytes), as a TelemetrySample's fields."""
    try:
        u = shutil.disk_usage(os.path.expanduser("~"))
        return {"disk_total": u.total, "disk_used": u.used}
    except OSError:
        return {"disk_total": None, "disk_used": None}


class Telemetry:
    """A host's telemetry (its server's: server.telemetry). changed() is told when its state changes (Info's
    telemetry, which its machine's apps follow); found() is {pid: app} of the processes on its machine that tell it
    nothing but are sampled too (Emission's, Multiplex's), asked each sample; chats() is its sessions running now,
    [{session, title, model, tokens, pid}], for the local models loaded (local_models)."""

    def __init__(self, state_dir, host_id, changed=lambda: None, log=lambda _line: None, found=dict, commit=None,
                 chats=list):
        self.dir, self.host_id, self.changed, self.log, self.found = folder(state_dir), host_id, changed, log, found
        self.chats = chats
        self.ver = version(commit, wire.VERSION)  # (on each row the host makes itself)
        self.lock, self.wake = threading.Lock(), threading.Event()
        self.pids = {os.getpid(): "host"}  # (the processes sampled: the host's, and each app's that's told it)
        self.fronts = {}  # (an app's process: the chat in front in it, (host, session), as its last chat_front said)
        self.cpu = {}  # (pid: (when, CPU seconds), the sample before's)
        self.errors = {}  # (an app's profiling error, as it last said)
        self.pruned = None  # (the day files were last pruned)
        self.profiler = lineprofile.Profiler("host")
        self.has_lp = deps.present("line_profiler")  # (looked for again as it's switched or read)
        kept = atomicfile.read_json(os.path.join(self.dir, "state.json"), {})
        self.on = kept.get("on") is not False  # (on unless switched off)
        self.profiling = kept.get("line_profiling") is True  # (off unless switched on: it slows what it times)
        self.tracing = kept.get("trace_memory") is True  # (memory traced: off unless switched on, as profiling)
        self.machine = kept.get("machine", self.on) is not False  # (the machine alone sampled, telemetry off: as
        # telemetry was, for a host from before it was a switch of its own)
        self.disk_was = None  # (the disks' bytes read and written as last sampled, and when: their rates' from)
        self.memory = memsnap.Snapper("host")  # (the host process's own snapshots, with its processes)
        named = kept.get("named") if isinstance(kept.get("named"), dict) else {}
        self.named = {a: [f for f in named[a] if isinstance(f, str)] for a in PROFILED
                      if isinstance(named.get(a), list)}  # (what's named in place of a process's defaults)
        self.thread = None
        self.picked, self.profiled_picks = {}, []  # (what each process's counts picked: aim's; the host's own now)
        self.told_at = time.monotonic()  # (an app here last told something: away's, where input can't be read)
        self.errors_lock, self.errs, self.errors_due = threading.Lock(), None, None  # (errors.json's, as read;
        # its write waited for)
        self.counters = counters.Counters()  # (its wire ops'; this process's own, COUNTERS, too where it has the book)
        self.book = errorbook.BOOK.claim("host", self._book_woke)  # (this process's own errors: the host's, unless
        # an app in it took them first)

    def start(self):
        """Sampling (and the host's own profiling) started, if it's on."""
        if (got := _disk_bytes()) is not None:  # (its disks as it starts: the first sample's rates from there)
            self.disk_was = (time.time(), *got)
        errorbook.install()
        self._profile_host()
        self._run()

    def functions(self, app):
        """What app's process profiles while line profiling's on: what telemetry_set named for it, else what its
        counts picked (aim's), else the developers' pick."""
        if app in self.named:
            return list(self.named[app])
        return [p["function"] for p in self.picked.get(app) or []] or aim.defaults(app)

    def aim(self, now=None):
        """What each process profiles picked again from the last day's counts (while line profiling's on), each with
        that day (from, to): its apps told (Info's telemetry) if it's changed."""
        now = time.time() if now is None else now
        rows = counted(self.rows("counters", now - aim.SINCE_S, now, 0))
        window = {"from": round(now - aim.SINCE_S, 3), "to": round(now, 3)}  # (the counts each was picked from)
        picked = {a: [{**p, **window} for p in aim.picks(a, rows, now)] for a in PROFILED}
        if picked != self.picked:
            self.picked = picked
            self._profile_host()
            self.changed()

    def _profile_host(self):
        """The host's own profiler following the state: its functions while telemetry and line profiling are on (and
        the functions counted, to aim it, in the same time)."""
        picked = self.profiled_picks
        self.profiled_picks = [] if "host" in self.named else list(self.picked.get("host") or [])
        funccount.switch(self.on and self.profiling)
        memsnap.trace(self.on and self.tracing)
        if (last := self.profiler.set(self.functions("host") if self.on and self.profiling else [])) is not None:
            self._write("profiles", [{**last, "picked": picked}])

    def _run(self):
        """Sampling started again as the state has it: every SAMPLE_S, its processes too, while it's on; the machine
        alone every MACHINE_S while only Sample the Machine is; none else (a thread of its own, its own wake)."""
        with self.lock:
            self.wake.set()  # (the one before stopped: its interval's another)
            self.wake = threading.Event()
            if self.on or self.machine:
                self.thread = threading.Thread(target=self._sampling, args=(self.wake, self.on), daemon=True,
                                               name="telemetry")
                self.thread.start()

    def stop(self):
        self.wake.set()
        if (last := self.profiler.set([])) is not None:
            self._write("profiles", [last])
        self._flush_errors()
        self.flush_counts()

    def flush_counts(self):
        """What the host process counted since it last kept it, kept as a row (its ops'; and the process's own
        callbacks and programs, where it's the host's)."""
        rows = [r for r in (self.counters.take(), counters.COUNTERS.take() if self.book else None) if r]
        if not rows or not self.on:
            return
        row = rows[0] if len(rows) == 1 else {"at": max(r["at"] for r in rows), "from": min(r["from"] for r in rows),
                                              "counts": [c for r in rows for c in r["counts"]]}
        self._write("counters", [{**row, "app": "host"}])

    # ---- its state
    def state(self):
        """As the wire's TelemetryState has it."""
        profiling = [{"app": a, "functions": self.functions(a), "default": a not in self.named,
                      "picked": [] if a in self.named else list(self.picked.get(a) or []),
                      "error": self.profiler.error if a == "host" else self.errors.get(a)} for a in PROFILED]
        return {"on": self.on, "line_profiler": self.has_lp, "line_profiling": self.profiling, "profiling": profiling,
                "trace_memory": self.tracing, "machine": self.machine}

    def set(self, msg):
        """telemetry_set's: on or off, line profiling on or off, and what a process profiles (named, or its
        defaults again); kept, and the state returned."""
        self.has_lp = deps.present("line_profiler")
        sampling = (self.on, self.machine)
        if isinstance(msg.get("on"), bool) and msg["on"] != self.on:
            self.on = msg["on"]
            if not self.on:
                self.cpu.clear()
                with self.lock:
                    self.fronts.clear()
        if isinstance(msg.get("machine"), bool):
            self.machine = msg["machine"]
        if (self.on, self.machine) != sampling:
            self._run()
        if isinstance(msg.get("line_profiling"), bool):
            self.profiling = msg["line_profiling"]
            if self.profiling:
                self.aim()
        if isinstance(msg.get("trace_memory"), bool):
            self.tracing = msg["trace_memory"]
        app = msg.get("app")
        if app in PROFILED and msg.get("default") is True:
            self.named.pop(app, None)
            self.errors.pop(app, None)
        elif app in PROFILED and isinstance(msg.get("functions"), list):
            self.named[app] = list(dict.fromkeys(f.strip() for f in msg["functions"]
                                                 if isinstance(f, str) and f.strip()))
            self.errors.pop(app, None)
        self._profile_host()
        os.makedirs(self.dir, mode=0o700, exist_ok=True)
        atomicfile.write_json(os.path.join(self.dir, "state.json"), {
            "on": self.on, "line_profiling": self.profiling, "named": self.named, "trace_memory": self.tracing,
            "machine": self.machine})
        self.changed()
        return self.state()

    # ---- what's told
    def keep(self, msg):
        """An app's telling: its events and its profile kept (while it's on), its process sampled from now."""
        app = msg.get("app")
        if app not in APPS:
            return
        self.told_at = time.monotonic()
        if isinstance(msg.get("pid"), int) and msg["pid"] > 0 and self.on:
            with self.lock:
                new = msg["pid"] not in self.pids
                self.pids[msg["pid"]] = app
            if new and (st := proc_stats([msg["pid"]]).get(msg["pid"])):
                self.cpu.setdefault(msg["pid"], (time.time(), st[0]))  # (its CPU share counted from here)
        if app in PROFILED:
            error = msg.get("profile_error") if isinstance(msg.get("profile_error"), str) else None
            if error != self.errors.get(app):
                self.errors[app] = error
                self.changed()
        if not self.on:
            return
        ver = version(msg.get("commit"), msg.get("wire"))
        if msg.get("errors"):
            self.keep_errors(msg["errors"], app, ver)
        if app not in PROFILED and app not in ("phone",):  # (Emission's: its errors only)
            return
        links = [r for r in (link_of(x, app, ver) for x in (msg.get("links") or [])[:EVENTS_MAX]) if r]
        if links:
            self._write("links", links)
        events = [e for e in (event_of(x, app, ver) for x in (msg.get("events") or [])[:EVENTS_MAX]) if e]
        if events:
            self._write("events", events)
            if isinstance(msg.get("pid"), int) and self._front(msg["pid"], events):
                self.changed()
        if (c := counters_of(msg.get("counters"), app, ver)) is not None:
            self._write("counters", [c])
        if app in PROFILED and (p := profile_of(msg.get("profile"), app, ver)) is not None:
            self._write("profiles", [p])
        if app in PROFILED and (m := memsnap.memory_of(msg.get("memory"), app, ver)) is not None:
            self._write("memory", [m])

    def turn(self, session_id, msg, model, effort, began):
        """A turn of a session of this host's ended (its result, msg): kept as the host's own turn_ended, with its
        model, effort and tokens, whichever app (or none) sent it. What tokens are added up from (usage)."""
        if not self.on:
            return
        now = time.time()
        took = now - began if isinstance(began, (int, float)) and began else (
            msg["duration_ms"] / 1000 if _num(msg.get("duration_ms")) else None)
        e = event_of({"at": now, "kind": "turn_ended", "host": self.host_id, "session": session_id,
                      "seconds": took, "turn": msg.get("uuid"), "model": model_of(msg, model), "effort": effort,
                      **tokens_of(msg)}, "host", self.ver)
        if e is not None:
            self._write("events", [e])

    def _front(self, pid, events):
        """An app's chat in front followed through its events: whether what's in front here changed."""
        with self.lock:
            before = self.fronts.get(pid)
            for e in events:
                if e["kind"] == "chat_front":
                    self.fronts[pid] = (e["host"], e["session"])
                elif e["kind"] == "chat_left" and self.fronts.get(pid) == (e["host"], e["session"]):
                    self.fronts.pop(pid)
            return self.fronts.get(pid) != before

    def front(self):
        """The chats in front on this machine now (Info's front, a TelemetryFront each): what no head notifies of."""
        with self.lock:
            return [{"host": h, "session": s} for h, s in sorted(set(self.fronts.values()))]

    # ---- errors
    def note(self, err):
        """An error of the host's own (errorbook.of_note's or of_exception's), kept as one happening now."""
        if self.on:
            now = time.time()
            self.keep_errors([{**err, "count": 1, "first": now, "last": now}], "host", self.ver)

    def _book_woke(self):
        """This process's errorbook has one: taken soon, with those meanwhile."""
        self._errors_soon()

    def keep_errors(self, errors, app, ver):
        """Errors told (an app's, or the host's own): each added to what's kept of it, by its process and
        fingerprint; written soon."""
        rows = [r for r in (error_of(e, app, ver) for e in errors[:errorbook.PENDING_MAX]) if r]
        if not rows:
            return
        with self.errors_lock:
            errs = self._errors()
            for r in rows:
                key = f"{r['app']}:{r['fingerprint']}"
                got = errs.get(key)
                if got is None:
                    errs[key] = r
                    continue
                if r["last"] >= got["last"]:
                    got.update({k: r[k] for k in _ERROR_LATEST})
                if r["senders"]:
                    got["senders"] = merge_senders(got.get("senders") or [], r["senders"])
                got.update(count=got["count"] + r["count"], first=min(got["first"], r["first"]),
                           last=max(got["last"], r["last"]))
            self._cap_errors()
        self._errors_soon()

    def _cap_errors(self):
        """(errors_lock held) Only the latest ERRORS_KEPT by when they last happened kept."""
        if len(self.errs) > ERRORS_KEPT:
            keep = sorted(self.errs.items(), key=lambda kv: -kv[1]["last"])[:ERRORS_KEPT]
            self.errs = dict(keep)

    def _errors(self):
        """(errors_lock held) What's kept, read the first time."""
        if self.errs is None:
            kept = atomicfile.read_json(os.path.join(self.dir, "errors.json"))
            kept = kept.get("errors") if isinstance(kept, dict) else None
            self.errs = {f"{e['app']}:{e['fingerprint']}": e for e in kept or []
                         if isinstance(e, dict) and isinstance(e.get("fingerprint"), str) and e.get("app")}
        return self.errs

    def _errors_soon(self):
        with self.errors_lock:
            if self.errors_due is None:
                self.errors_due = threading.Timer(ERRORS_FLUSH_S, self._flush_errors)
                self.errors_due.daemon = True
                self.errors_due.start()

    def _flush_errors(self):
        """This process's errors taken (the host's), and what's kept written, those not seen in KEEP_DAYS gone."""
        if self.book and (own := errorbook.BOOK.take()) and self.on:
            self.keep_errors(own, "host", self.ver)
        with self.errors_lock:
            if self.errors_due is not None:
                self.errors_due.cancel()
            self.errors_due = None
            if self.errs is None:
                return
            old = time.time() - KEEP_DAYS["errors"] * 86400
            self.errs = {k: e for k, e in self.errs.items() if e["last"] >= old}
            self._cap_errors()
            try:
                os.makedirs(self.dir, mode=0o700, exist_ok=True)
                atomicfile.write_json(os.path.join(self.dir, "errors.json"), {"errors": list(self.errs.values())},
                                      separators=(",", ":"))
            except OSError as e:
                self.log(f"telemetry: errors not written: {e}")

    def error_rows(self, start, end, limit=LIMIT):
        """The errors that happened from start to end, the last to happen first, the latest limit of them."""
        with self.errors_lock:
            rows = [dict(e) for e in self._errors().values() if e["last"] >= start and e["first"] <= end]
        rows.sort(key=lambda e: -e["last"])
        return rows[:limit] if limit else rows

    def _write(self, kind, rows):
        for r in rows:
            if "wire" not in r:  # (the host's own: its code's)
                r.update(self.ver)
        by_day = {}
        for r in rows:
            by_day.setdefault(datetime.date.fromtimestamp(r["at"]), []).append(r)
        where = os.path.join(self.dir, kind)
        os.makedirs(where, mode=0o700, exist_ok=True)
        with self.lock:
            for day, these in by_day.items():
                with open(os.path.join(where, f"{day.isoformat()}.jsonl"), "a", encoding="utf-8") as f:
                    f.write("".join(json.dumps(r, separators=(",", ":")) + "\n" for r in these))
            today = datetime.date.today()
            if self.pruned != today:
                self.pruned = today
                self._prune(today)

    def _prune(self, today):
        """(lock held) Day files older than they're kept, gone; old samples and counts rolled up."""
        for kind in ("metrics", "counters", "memory"):
            try:
                names = sorted(os.listdir(os.path.join(self.dir, kind)))
            except OSError:
                continue
            for name in names:
                try:
                    age = (today - datetime.date.fromisoformat(name.removesuffix(".jsonl"))).days
                except ValueError:
                    continue
                span = 3600 if age > HOUR_AFTER_DAYS else 60 if age > MINUTE_AFTER_DAYS and kind == "metrics" else 0
                if kind == "memory":
                    span = MEMORY_SPANS[1] if age > HOUR_AFTER_DAYS else MEMORY_SPANS[0] if age > MINUTE_AFTER_DAYS else 0
                if span:
                    try:
                        roll_file(os.path.join(self.dir, kind, name), kind, span)
                    except (OSError, ValueError) as e:
                        self.log(f"telemetry: {name} not rolled up: {e}")
        for kind, days in KEEP_DAYS.items():
            try:
                names = os.listdir(os.path.join(self.dir, kind))
            except OSError:
                continue
            for name in names:
                try:
                    day = datetime.date.fromisoformat(name.removesuffix(".jsonl"))
                except ValueError:
                    continue
                if (today - day).days > days:
                    try:
                        os.unlink(os.path.join(self.dir, kind, name))
                    except OSError:
                        pass

    # ---- sampling
    def sample(self, now=None, procs=True):
        """One sample of the machine and (procs) its processes (a TelemetrySample)."""
        if not procs:
            now = time.time() if now is None else now
            try:
                load = [round(x, 2) for x in os.getloadavg()]
            except OSError:
                load = None
            return {"at": round(now, 3), "load": load, **memory(), **self.disks(now), **battery()}
        try:
            found = {pid: app for pid, app in self.found().items() if app in PROCS}
        except Exception as e:  # noqa: BLE001 (what couldn't be found: sampled without it)
            self.log(f"telemetry: {type(e).__name__}: {e}")
            found = {}
        cmds = commands(sorted(found))
        found = {pid: app for pid, app in found.items() if app in cmds.get(pid, "").lower()}  # (a pid a
        # process left, taken by another: not sampled as it)
        now = time.time() if now is None else now
        with self.lock:
            pids = {**found, **self.pids}
        stats = proc_stats(sorted(pids))
        procs = []
        for pid, app in pids.items():
            if pid not in stats:
                if app != "host":
                    with self.lock:
                        self.pids.pop(pid, None)
                        gone = self.fronts.pop(pid, None)  # (an app gone without saying: its chat no longer in front)
                    self.cpu.pop(pid, None)
                    if gone is not None:
                        self.changed()
                continue
            cpu_s, rss = stats[pid]
            before = self.cpu.get(pid)
            self.cpu[pid] = (now, cpu_s)
            cpu = round(max(0.0, cpu_s - before[1]) / (now - before[0]) * 100, 1) \
                if before and now > before[0] else None
            procs.append({"app": app, "pid": pid, "cpu": cpu, "rss": rss})
        try:
            load = [round(x, 2) for x in os.getloadavg()]
        except OSError:
            load = None
        return {"at": round(now, 3), "load": load, **memory(), **self.disks(now), **battery(), "procs": procs}

    def disks(self, now):
        """The home folder's disk's size and use, and its disks' bytes read and written a second since the sample
        before (None the first time), as a TelemetrySample's fields (#549)."""
        out = {**disk_space(), "disk_read": None, "disk_write": None}
        got = _disk_bytes()
        if got is not None:
            was, self.disk_was = self.disk_was, (now, *got)
            if was is not None and 0 < now - was[0] <= DISK_GAP_S:  # (a gap longer: sampling was off, no rate)
                out["disk_read"] = max(0, round((got[0] - was[1]) / (now - was[0])))
                out["disk_write"] = max(0, round((got[1] - was[2]) / (now - was[0])))
        return out

    def away(self):
        """Nobody's at this machine: no input for AWAY_IDLE_S (macOS's), or (where that can't be told) no app here
        has told anything for as long and no chat's in front."""
        if sys.platform == "darwin":
            try:
                if not _IDLE:
                    cg = ctypes.cdll.LoadLibrary("/System/Library/Frameworks/CoreGraphics.framework/CoreGraphics")
                    cg.CGEventSourceSecondsSinceLastEventType.restype = ctypes.c_double
                    cg.CGEventSourceSecondsSinceLastEventType.argtypes = [ctypes.c_int32, ctypes.c_uint32]
                    _IDLE.append(cg.CGEventSourceSecondsSinceLastEventType)
                return _IDLE[0](0, 0xFFFFFFFF) > AWAY_IDLE_S  # (the session's, any input)
            except (OSError, AttributeError):
                pass
        with self.lock:
            return not self.fronts and time.monotonic() - self.told_at > AWAY_IDLE_S

    def _sampling(self, wake, on):
        if not on:  # (the machine alone: at once, then each MACHINE_S, till it's switched)
            while not wake.is_set():
                try:
                    self._write("metrics", [self.sample(procs=False)])
                except Exception as e:  # noqa: BLE001 (a sample gone wrong: said, and the next one taken)
                    self.log(f"telemetry: {type(e).__name__}: {e}")
                wake.wait(MACHINE_S)
            return
        profiled = counted_at = time.monotonic()
        procs_at = 0.0
        aimed = int(time.time() // aim.ROTATE_S)
        with self.lock:  # (each process's CPU so far: its first sample's share is from here)
            pids = dict(self.pids)
        now = time.time()
        for pid, (cpu_s, _rss) in proc_stats(sorted(pids)).items():
            self.cpu.setdefault(pid, (now, cpu_s))
        while not wake.wait(AWAY_SAMPLE_S if (away := self.away()) else SAMPLE_S):
            try:
                if time.monotonic() - counted_at >= counters.FLUSH_S:
                    counted_at = time.monotonic()
                    self.flush_counts()
                if self.profiling and int(time.time() // aim.ROTATE_S) != aimed:
                    aimed = int(time.time() // aim.ROTATE_S)
                    self.aim()
                with_procs = time.monotonic() - procs_at >= (AWAY_PROCS_S if away else PROCS_S)
                if with_procs:
                    procs_at = time.monotonic()
                self._write("metrics", [self.sample(procs=with_procs)])
                if with_procs:
                    self._write("memory", [self.memory.take()])
                if time.monotonic() - profiled >= PROFILE_S:
                    profiled = time.monotonic()
                    if (p := self.profiler.snapshot()) is not None:
                        self._write("profiles", [{**p, "picked": list(self.profiled_picks)}])
            except Exception as e:  # noqa: BLE001 (a sample gone wrong: said, and the next one taken)
                self.log(f"telemetry: {type(e).__name__}: {e}")

    # ---- read back
    def rows(self, kind, start, end, limit=LIMIT):
        """kind's rows from start to end (seconds since the epoch), the earliest first, the latest limit of them."""
        out = []
        day, last = datetime.date.fromtimestamp(max(0, start)), datetime.date.fromtimestamp(end)
        if (last - day).days > KEEP_DAYS[kind]:
            day = last - datetime.timedelta(days=KEEP_DAYS[kind])
        while day <= last:
            try:
                path = os.path.join(self.dir, kind, f"{day.isoformat()}.jsonl")
                if kind in ("metrics", "memory"):  # (written in time order: only its end since start read, as the page's tick is)
                    lines = tail_since(path, start)
                else:
                    with open(path, encoding="utf-8") as f:
                        lines = f.readlines()
            except OSError:
                lines = []
            for line in lines:
                try:
                    r = json.loads(line)
                except ValueError:
                    continue  # (a line cut short as the machine went down)
                if isinstance(r, dict) and _num(r.get("at")) and start <= r["at"] <= end:
                    out.append(r)
            day += datetime.timedelta(days=1)
        out.sort(key=lambda r: r["at"])
        return out[-limit:] if limit else out

    def read(self, msg, host_id):
        """telemetry_read's answer (but op and req)."""
        start = float(msg["from"]) if _num(msg.get("from")) else time.time() - 86400
        end = float(msg["to"]) if _num(msg.get("to")) else time.time()
        limit = max(1, min(int(msg["limit"]), 100_000)) if isinstance(msg.get("limit"), int) else LIMIT
        what = [w for w in msg.get("what") or [] if w in WHAT]
        self.has_lp = deps.present("line_profiler")
        out, cut = {"host": host_id, "state": self.state()}, []
        for kind in ("events", "links", "metrics", "profiles", "counters", "memory"):
            if kind in what:
                rows = self.rows(kind, start, end, 0)
                if len(rows) > limit:  # (the latest kept, and said: never cut short silently)
                    cut.append(kind)
                out[kind] = rows[-limit:]
        if "usage" in what:
            out["usage"] = usage(self.rows("events", start, end, 0))
        if "errors" in what:
            out["errors"] = self.error_rows(start, end, 0)
            if len(out["errors"]) > limit:
                cut.append("errors")
                out["errors"] = out["errors"][:limit]
        if "local_models" in what:  # (now, as it's asked: never kept)
            from baudelib import localmodels
            out["local_models"] = localmodels.loaded(self.chats())
        if "counted" in what:
            out["counted"] = counted(self.rows("counters", start, end, 0), self.legacy(start, end))
            if len(out["counted"]) > limit:
                cut.append("counted")
                out["counted"] = out["counted"][:limit]
        if cut:
            out["truncated"] = cut
        return out

    def legacy(self, start, end):
        """What Baude kept before counts, in telemetry/YYYY-MM-DD.jsonl (a line a telling: {at, app, seconds: {place:
        s}, uses: {name: n}}): (app, kind, name, count, seconds) each, from start to end."""
        out = []
        try:
            names = [n for n in os.listdir(self.dir) if n.endswith(".jsonl")]
        except OSError:
            return out
        for n in names:
            try:
                with open(os.path.join(self.dir, n), encoding="utf-8") as f:
                    lines = f.readlines()
            except OSError:
                continue
            for line in lines:
                try:
                    d = json.loads(line)
                except ValueError:
                    continue
                if not isinstance(d, dict) or not _num(d.get("at")) or not start <= d["at"] <= end or \
                        d.get("app") not in APPS:
                    continue
                out += [(d["app"], "screen", str(p)[:counters.NAME_MAX], 0, float(v))
                        for p, v in (d.get("seconds") or {}).items() if _num(v)]
                out += [(d["app"], "menu", str(u)[:counters.NAME_MAX], v, 0.0)
                        for u, v in (d.get("uses") or {}).items() if isinstance(v, int)]
        return out


_IDLE = []
_LEVEL = {"normal": 0, "warning": 1, "critical": 2}


def _mean(xs):
    xs = [x for x in xs if _num(x)]
    return sum(xs) / len(xs) if xs else None


def roll_samples(rows, span):
    """Samples rolled up, a row each span seconds (and each version of the code in it): the machine's numbers their
    mean, its pressure the worst, each process's CPU and memory their mean; span on each."""
    groups = {}
    for r in rows:
        groups.setdefault((int(r["at"] // span), r.get("commit"), r.get("wire")), []).append(r)
    out = []
    for (bucket, commit, wire_v), these in sorted(groups.items(), key=lambda kv: kv[0][0]):
        loads = [r["load"] for r in these if isinstance(r.get("load"), list) and len(r["load"]) == 3]
        row = {"at": bucket * span, "span": span, "commit": commit, "wire": wire_v,
               "load": [round(sum(x) / len(loads), 2) for x in zip(*loads)] if loads else None}
        for k in ("memory_total", "memory_used", "swap_total", "swap_used"):
            m = _mean(r.get(k) for r in these)
            row[k] = int(m) if m is not None else None
        stall = _mean(r.get("memory_stall") for r in these)
        row["memory_stall"] = round(stall, 2) if stall is not None else None
        levels = [r["memory_pressure"] for r in these if r.get("memory_pressure") in _LEVEL]
        row["memory_pressure"] = max(levels, key=_LEVEL.get) if levels else None
        procs = {}
        for r in these:
            for p in r.get("procs") or []:
                procs.setdefault((p.get("app"), p.get("pid")), []).append(p)
        if procs:
            row["procs"] = [{"app": a, "pid": pid,
                             "cpu": round(c, 1) if (c := _mean(p.get("cpu") for p in ps)) is not None else None,
                             "rss": int(m) if (m := _mean(p.get("rss") for p in ps)) is not None else None}
                            for (a, pid), ps in procs.items()]
        out.append(row)
    return out


def roll_counts(rows, span):
    """Rows of counts rolled up, a row each span seconds a process (and each version of its code): each thing's
    count and time added up (a function's own time and what it ran within, a program's failures, too), the longest kept; span on each."""
    groups = {}
    for r in rows:
        groups.setdefault((int(r["at"] // span), r.get("app"), r.get("commit"), r.get("wire")), []).append(r)
    out = []
    for (bucket, app, commit, wire_v), these in sorted(groups.items(), key=lambda kv: kv[0][0]):
        summed = counted([{**r, "app": app} for r in these])
        out.append({"at": max(r["at"] for r in these), "from": min(r["from"] for r in these), "span": span,
                    "app": app, "commit": commit, "wire": wire_v,
                    "counts": [{k: c[k] for k in ("kind", "name", "count", "seconds", "max", "failures", "own", "within")
                                if k in c}
                               for c in summed]})
    return out


def roll_file(path, kind, span):
    """A day file of samples or counts rolled up to a row each span seconds, unless it is already."""
    with open(path, encoding="utf-8") as f:
        rows = []
        for line in f:
            try:
                r = json.loads(line)
            except ValueError:
                continue
            if isinstance(r, dict) and _num(r.get("at")):
                rows.append(r)
    if not rows or all((r.get("span") or 0) >= span for r in rows):
        return
    rolled = {"metrics": roll_samples, "memory": memsnap.roll}.get(kind, roll_counts)(rows, span)
    atomicfile.write(path, "".join(json.dumps(r, separators=(",", ":")) + "\n" for r in rolled))


def tail_since(path, start, block=1 << 16):
    """A file of rows in time order, its lines from the first at start or later (and a few before), read from its
    end back only as far as that."""
    with open(path, "rb") as f:
        end = f.seek(0, os.SEEK_END)
        at, buf = end, b""
        while at > 0:
            at, block = max(0, end - block), block * 2
            f.seek(at)
            buf = f.read(end - at)
            parts = buf.split(b"\n", 2)
            first = parts[1] if at and len(parts) > 1 else parts[0]  # (a whole line: the block's first may be cut)
            try:
                if json.loads(first).get("at", start) < start:
                    break
            except (ValueError, AttributeError):
                continue
    lines = buf.decode("utf-8", "replace").splitlines(keepends=True)
    return lines[1:] if at else lines


ALIASES = ("opus", "sonnet", "haiku", "fable")  # (claude's own: models.ALIASES)


def family_of(model):
    """The family a model name is of (opus, from opus, opus[1m] or claude-opus-5-5[1m]), or None."""
    if isinstance(model, str):
        parts = re.sub(r"\[[^\]]*\]", "", model).split("-")
        for a in ALIASES:
            if a in parts:
                return a
    return None


def model_of(msg, model):
    """The model a turn ran on, as one name for it: the model id its result says ran it (Claude Code's
    model_usage_since_last_result or modelUsage: claude-opus-5-5, never the alias opus it was started with), else
    model as the session has it. A turn is the session's model's: the id of its family that wrote most (a subagent's
    on another model doesn't rename it), the biggest of all only where none is of its family."""
    for key in ("model_usage_since_last_result", "modelUsage"):
        by = msg.get(key)
        if isinstance(by, dict) and by:
            used = [(k, v) for k, v in by.items() if isinstance(k, str) and k]
            out = lambda kv: (kv[1].get("outputTokens") or 0) if isinstance(kv[1], dict) else 0
            same = [kv for kv in used if family_of(kv[0]) and family_of(kv[0]) == family_of(model)]
            if used:
                return max(same or used, key=out)[0]
    return model


def canonical_models(events):
    """A function (model, at) -> the one name for it: an alias (opus, opus[1m]) kept before turns said the id they
    ran on is the first id of its family the same events have from then on (what the alias meant then), else itself."""
    ids = {}
    for e in sorted(events, key=lambda e: e.get("at") or 0):
        m = e.get("model")
        if isinstance(m, str) and m.startswith("claude-") and (f := family_of(m)):
            ids.setdefault(f, []).append((e.get("at") or 0, m))

    def name(model, at):
        if not isinstance(model, str) or model.startswith("claude-") or (f := family_of(model)) is None:
            return model
        later = [m for t, m in ids.get(f, ()) if t >= (at or 0)]
        long = [m for m in later if "[1m]" in m]
        return (long if "[1m]" in model and long else later or [model])[0]
    return name


def usage(events):
    """The hosts' own turn_ended events added up (TelemetryUsage): tokens by day, by model, by model and effort, each
    turn once (by its host, session and result's id), each kind of token apart (input, cache writes, cache reads,
    output; an event kept before they were told apart, its tokens_in as input_with_cache), tokens all of them. An
    app's turn_ended is the same turn seen there: not counted again."""
    seen, days, models, combos = set(), {}, {}, {}
    names = canonical_models(events)

    def add(table, k, e):
        t = table.setdefault(k, {"turns": 0, "tokens": 0, **{v: 0 for v in _KINDS.values()}})
        t["turns"] += 1
        for field, name in _KINDS.items():
            n = e.get(field)
            if isinstance(n, int) and not isinstance(n, bool) and n > 0:
                t[name] += n
                t["tokens"] += n
    for e in events:
        if e.get("kind") != "turn_ended" or e.get("app") != "host":
            continue
        key = (e.get("host"), e.get("session"), e.get("turn") or round(e["at"]))
        if key in seen:
            continue
        seen.add(key)
        add(days, datetime.date.fromtimestamp(e["at"]).isoformat(), e)
        if e.get("model"):
            model = names(e["model"], e["at"])  # (one name a model: an alias kept before, as its id)
            add(models, (model, None), e)
            add(combos, (model, e.get("effort")), e)

    def ranked(table):
        return [{"model": m, "effort": eff, **t}
                for (m, eff), t in sorted(table.items(), key=lambda kv: (-kv[1]["turns"], -kv[1]["tokens"], str(kv[0])))]
    return {"days": [{"day": d, **t} for d, t in sorted(days.items())], "models": ranked(models),
            "combos": ranked(combos)}


def chat_size(path):
    """A chat's size, from its transcript as it is now (chat_size's): {bytes, messages, images}. A message is a
    prompt sent or a reply (an assistant message once, however many lines it's written in), a tool's result not
    counted; images are every image in it, those in tools' results too."""
    size, messages, images, replies = 0, 0, 0, set()
    if not path or not os.path.exists(path):
        return {"bytes": 0, "messages": 0, "images": 0}
    size = os.path.getsize(path)

    def count_images(content):
        n = 0
        for b in content if isinstance(content, list) else []:
            if isinstance(b, dict):
                n += b.get("type") == "image"
                n += count_images(b.get("content"))
        return n
    with open(path, encoding="utf-8", errors="replace") as f:
        for line in f:
            try:
                d = json.loads(line)
            except ValueError:
                continue
            if not isinstance(d, dict) or d.get("type") not in ("user", "assistant") or d.get("isMeta"):
                continue
            m = d.get("message") if isinstance(d.get("message"), dict) else {}
            content = m.get("content")
            images += count_images(content)
            if d["type"] == "assistant":
                mid = m.get("id") or d.get("uuid")
                if mid not in replies:
                    replies.add(mid)
                    messages += 1
            elif isinstance(content, str) or any(isinstance(b, dict) and b.get("type") in ("text", "image")
                                                 for b in content or []):
                messages += 1
    return {"bytes": size, "messages": messages, "images": images}


def ask_every(ask, timeout=20, host=None):
    """ask sent to every host in the mesh (this machine's host's members, and it; host: that one's id only), all at
    once: {id: its answer, or {"error"}}, what hasn't answered within timeout (all told) an error."""
    deadline = time.monotonic() + timeout
    ch, info = wire.reach({"via": "local"}, timeout=timeout)
    ch.close()
    wheres = [({"via": "local"}, info.get("id"))] + [
        ({"via": "mesh", "host": m["id"]}, m["id"]) for m in (info.get("mesh") or {}).get("members") or []
        if isinstance(m, dict) and wire.is_id(m.get("id")) and m["id"] != info.get("id")]
    if host is not None:
        wheres = [w for w in wheres if w[1] == host] or [({"via": "mesh", "host": host}, host)]
    replies, ask = {}, {**ask, "req": 1}
    lock, done = threading.Lock(), [False]

    def one(where, hid):
        try:
            c, _ = wire.reach(where, timeout=max(1, deadline - time.monotonic()))
            try:
                c.sock.settimeout(max(1, deadline - time.monotonic()))
                c.send(ask)
                got = next((m for m in c if m.get("req") == 1), {"error": "no answer"})
            finally:
                c.close()
        except (OSError, ValueError) as e:
            got = {"error": str(e)}
        with lock:
            if not done[0]:  # (an answer after ask_every's returned: dropped)
                replies[hid] = got
    threads = [threading.Thread(target=one, args=w, daemon=True) for w in wheres]
    for t in threads:
        t.start()
    for t in threads:
        t.join(max(0, deadline - time.monotonic()))
    with lock:
        done[0] = True
        return {hid: replies.get(hid) or {"error": "no answer"} for _, hid in wheres}


def gather(start, end=None, what=("events", "metrics", "profiles", "usage", "errors"), timeout=20):
    """Every host's telemetry in the mesh (ask_every's), pulled by telemetry_read from here and put together:
    {"hosts": {id: reply or {"error"}}, "events": [...], "metrics": [...], "profiles": [...], "usage": ...,
    "errors": [...], "links": [...]}, each row with its host's id, the earliest first (errors the latest first); usage added up over
    every host's events, each turn once."""
    hosts = ask_every({"op": "telemetry_read", "from": start, "to": end, "what": [w for w in what if w != "usage"]
                       + (["events"] if "usage" in what and "events" not in what else [])}, timeout)
    out = {"hosts": hosts}
    for kind in ("events", "metrics", "profiles"):
        out[kind] = sorted(({**r, "from_host": hid} for hid, rep in hosts.items() for r in rep.get(kind) or []),
                           key=lambda r: r["at"])
    if "errors" in what:
        out["errors"] = sorted(({**r, "from_host": hid} for hid, rep in hosts.items() for r in rep.get("errors") or []),
                               key=lambda r: -r["last"])
    if "links" in what:
        out["links"] = sorted(({**r, "from_host": hid} for hid, rep in hosts.items() for r in rep.get("links") or []),
                              key=lambda r: r["at"])
    if "memory" in what:
        out["memory"] = sorted(({**r, "from_host": hid} for hid, rep in hosts.items() for r in rep.get("memory") or []),
                               key=lambda r: r["at"])
    if "counters" in what:
        out["counters"] = sorted(({**r, "from_host": hid} for hid, rep in hosts.items()
                                  for r in rep.get("counters") or []), key=lambda r: r["at"])
    if "counted" in what:
        out["counted"] = sorted(({**r, "from_host": hid} for hid, rep in hosts.items()
                                 for r in rep.get("counted") or []), key=lambda r: (r["kind"] == "function", -r["count"], -r["seconds"]))
    if "usage" in what:
        out["usage"] = usage(out["events"])
    if "events" not in what:
        del out["events"]
    return out


def main(argv):
    """python3 -m baudelib.telemetry [hours]: every host's last hours, as JSON. python3 -m baudelib.telemetry errors
    [hours]: every host's errors in its last hours (default a week), the latest first. python3 -m baudelib.telemetry
    counted [hours]: every host's counts added up over its last hours (default a day), the most times first. python3 -m
    baudelib.telemetry links [hours]: every host's apps' links' drops, failed tries and comebacks, and what their devices
    did, over its last hours (default 3 days), the earliest first. python3 -m baudelib.telemetry profile
    [--host ID] [--on | --off] [APP [NAME ...] | APP --default]: line profiling switched, or what APP's process
    profiles named (NAME: a function or module's dotted name; none: nothing) or its defaults again, on every host in
    the mesh (or ID's only); each host's telemetry state after it, as JSON."""
    import argparse
    if argv[:1] == ["counted"]:
        hours = float(argv[1]) if len(argv) > 1 else 24
        return json.dump(gather(time.time() - hours * 3600, what=("counted",))["counted"], sys.stdout, indent=1)
    if argv[:1] == ["links"]:
        hours = float(argv[1]) if len(argv) > 1 else 72
        return json.dump(gather(time.time() - hours * 3600, what=("links",))["links"], sys.stdout, indent=1)
    if argv[:1] == ["errors"]:
        hours = float(argv[1]) if len(argv) > 1 else 24 * 7
        return json.dump(gather(time.time() - hours * 3600, what=("errors",))["errors"], sys.stdout, indent=1)
    if argv[:1] != ["profile"]:
        hours = float(argv[0]) if argv else 1
        return json.dump(gather(time.time() - hours * 3600), sys.stdout, indent=1)
    p = argparse.ArgumentParser(prog="python3 -m baudelib.telemetry profile")
    p.add_argument("--host")
    p.add_argument("--on", dest="line_profiling", action="store_const", const=True)
    p.add_argument("--off", dest="line_profiling", action="store_const", const=False)
    p.add_argument("--default", action="store_true")
    p.add_argument("app", nargs="?", choices=PROFILED)
    p.add_argument("names", nargs="*")
    a = p.parse_args(argv[1:])
    if a.default and (a.app is None or a.names):
        p.error("--default takes an app and no names")
    ask = {"op": "telemetry_set", "line_profiling": a.line_profiling, "app": a.app,
           **({"default": True} if a.default else {"functions": a.names} if a.app else {})}
    answers = ask_every(ask, host=a.host)
    json.dump({hid: r.get("state") or {"error": r.get("error") or r.get("said") or "no answer"}
               for hid, r in answers.items()}, sys.stdout, indent=1)


if __name__ == "__main__":
    main(sys.argv[1:])
