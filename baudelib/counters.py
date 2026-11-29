"""counters — how many times each thing in a process was used or run, and how long it took (the wire's TelemetryCount):
a button, row or menu item (by its schema/ui entity and part: uitrack's), a screen (opened, and its time in front),
a wire op (a host's), a main-loop callback (by its function's name), a function of Baude's own code (funccount's, by
module:function), a program started (subprocess: from its start till it was waited for, and how it ended). A count is a
number added to in memory, nothing more; take() gives what's counted since it was last taken as one row (the wire's
TelemetryCounters) and starts again, about once a minute (FLUSH_S), for the machine's host to keep. No GTK."""
import dis
import functools
import inspect
import os
import subprocess
import sys
import threading
import time

from baudelib import funccount, wire

FLUSH_S = 60  # (a row a minute, a process)
NAME_MAX = 200
KINDS = tuple(wire.DEFS["TelemetryCount"]["properties"]["kind"]["enum"])
FAILURES = tuple(wire.DEFS["TelemetryCount"]["properties"]["failures"]["properties"])  # (how a program failed)


class Counters:
    def __init__(self):
        self.lock, self.counts, self.since = threading.Lock(), {}, time.time()
        self.own = {}  # (a function's: [its own seconds, {(kind, name): its own seconds within that click or op}])

    def add(self, kind, name, seconds=None, count=1, longest=None, failed=None, failures=None):
        """kind's name used (count times), seconds its time (the longest kept too, or longest, where seconds is
        many runs' added up); a program's: failed, how it failed (one of FAILURES; failures: {how: times})."""
        key = (kind, name[:NAME_MAX])
        with self.lock:
            c = self.counts.get(key)
            if c is None:
                c = self.counts[key] = [0, 0.0, 0.0, {}]
            c[0] += count
            if seconds:
                c[1] += seconds
                c[2] = max(c[2], seconds if longest is None else longest)
            for how, n in ((failures or {}) | ({failed: 1} if failed else {})).items():
                c[3][how] = c[3].get(how, 0) + n

    def add_own(self, name, own, within=()):
        """A function's own time (funccount's), and how much of it ran within each click and op ((kind, name,
        seconds))."""
        key = ("function", name[:NAME_MAX])
        with self.lock:
            got = self.own.get(key)
            if got is None:
                got = self.own[key] = [0.0, {}]
            got[0] += own
            for kind, of, seconds in within:
                got[1][(kind, of)] = got[1].get((kind, of), 0.0) + seconds

    def take(self, now=None):
        """What's counted since the last take, as a row ({at, from, counts}), or None if nothing was."""
        now = time.time() if now is None else now
        for name, n, took, longest, own, within in funccount.drain():
            self.add("function", name, took, n, longest)
            self.add_own(name, own, within)
        with self.lock:
            counts, own, since, self.counts, self.own, self.since = self.counts, self.own, self.since, {}, {}, now
        if not counts:
            return None
        return {"at": round(now, 3), "from": round(since, 3), "counts": [
            {"kind": k, "name": n, "count": c, "seconds": round(s, 6), "max": round(m, 6), **own_of(own.get((k, n))),
             **({"failures": dict(f)} if f else {})}
            for (k, n), (c, s, m, f) in sorted(counts.items(), key=lambda kv: (kv[0][0] == "function", -kv[1][0]))]}

    def give_back(self, row):
        """A row taken but not kept (the host wasn't there): counted again, with what's counted since."""
        with self.lock:
            self.since = min(self.since, row["from"])
            for x in row["counts"]:
                c = self.counts.setdefault((x["kind"], x["name"]), [0, 0.0, 0.0, {}])
                c[0] += x["count"]
                c[1] += x["seconds"]
                c[2] = max(c[2], x.get("max") or 0.0)
                for how, n in (x.get("failures") or {}).items():
                    c[3][how] = c[3].get(how, 0) + n
        for x in row["counts"]:
            if "own" in x:
                self.add_own(x["name"], x["own"], [(w["kind"], w["name"], w["seconds"]) for w in x.get("within") or []])


def own_of(got):
    """A function's own time as a count has it ({own, within}), from add_own's; nothing for another kind."""
    if got is None:
        return {}
    within = sorted(got[1].items(), key=lambda kv: -kv[1])[:funccount.WITHIN_MAX]
    return {"own": round(got[0], 6), "within": [{"kind": k, "name": n, "seconds": round(s, 6)}
                                                 for (k, n), s in within if s > 0]}


COUNTERS = Counters()  # (this process's: its UI, its callbacks, the programs it starts)
MAIN = {"running": None, "last": None, "loop": None}  # (the main loop's: the callback running now, the last that ran
# (timed's, by callable_name), and the code of the frame it runs in: what a log's warning is put down to)


def timed(fn):
    """fn, its runs counted and timed as a main-loop callback's (callable_name's), named in MAIN as it runs."""
    name = callable_name(fn)

    def run(*args):
        if MAIN["loop"] is None:
            MAIN["loop"] = sys._getframe(1).f_code  # (called from the main loop: the frame it was run in, below C)
        was, MAIN["running"] = MAIN["running"], name
        began = time.perf_counter()
        try:
            return fn(*args)
        finally:
            MAIN["running"], MAIN["last"] = was, name
            COUNTERS.add("callback", name, time.perf_counter() - began)
    return run


def callable_name(fn):
    """A function's name as a count has it: module.Class.method (a lambda's, with its line), of what fn stands for
    (resolved's: what a wrapper such as sessionlist.on_main's lambda runs, not the wrapper)."""
    fn = resolved(fn)
    if getattr(fn, "__code__", None) is None and getattr(getattr(fn, "__func__", None), "__code__", None) is None:
        if (owner := getattr(fn, "__self__", None)) is not None and not isinstance(owner, type(sys)) and \
                getattr(fn, "__name__", None):  # (a bound method of GTK's or C's: its object's class and its name)
            return f"{type(owner).__module__}.{type(owner).__qualname__}.{fn.__name__}"
        if not hasattr(fn, "__qualname__") and callable(fn):  # (an object called: its class's __call__)
            return f"{type(fn).__module__}.{type(fn).__qualname__}.__call__"
    fn = getattr(fn, "__func__", fn)
    mod = getattr(fn, "__module__", None) or "?"
    name = getattr(fn, "__qualname__", None) or type(fn).__qualname__
    code = getattr(fn, "__code__", None)
    if "<lambda>" in name and code is not None:
        name = f"{name}:{code.co_firstlineno}"
    return f"{mod}.{name}"


_SKIPPED = frozenset(("RESUME", "COPY_FREE_VARS", "MAKE_CELL", "NOP", "CACHE", "PUSH_NULL", "EXTENDED_ARG"))
_callees = {}  # (a lambda's code: the names it calls first, as _callee has them)


def _callee(code):
    """The names a lambda's code starts with, as it calls them: ("done",) of done(m), ("self", "on_msg") of
    self.on_msg(m); () where it starts with none."""
    got = _callees.get(code)
    if got is None:
        path = []
        for ins in dis.get_instructions(code):
            if ins.opname in _SKIPPED:
                continue
            if not path and ins.opname.startswith(("LOAD_FAST", "LOAD_DEREF", "LOAD_GLOBAL", "LOAD_NAME")):
                path.append(ins.argval[0] if isinstance(ins.argval, tuple) else ins.argval)
                if isinstance(ins.argval, tuple):  # (two loaded at once: the second an argument)
                    break
            elif path and ins.opname in ("LOAD_ATTR", "LOAD_METHOD"):
                path.append(ins.argval)
            else:
                break
        got = _callees[code] = tuple(path)
    return got


def _called(fn, code):
    """The Python function (or bound method, or partial) a lambda calls, by its first names (a default's, a
    closure's or a global's, and their attributes; never a property's), or None."""
    path = _callee(code)
    if not path:
        return None
    head, attrs = path[0], path[1:]
    args = code.co_varnames[:code.co_argcount + code.co_kwonlyargcount]
    env = dict(zip(code.co_varnames[:code.co_argcount][code.co_argcount - len(fn.__defaults__ or ()):],
                   fn.__defaults__ or ()))
    env.update(fn.__kwdefaults__ or {})
    for name, cell in zip(code.co_freevars, fn.__closure__ or ()):
        try:
            env[name] = cell.cell_contents
        except ValueError:  # (not yet set)
            pass
    if head in env:
        got = env[head]
    elif head not in args and head in fn.__globals__:
        got = fn.__globals__[head]
    else:
        return None
    for attr in attrs:
        if isinstance(inspect.getattr_static(got, attr, None), property):
            return None
        got = getattr(got, attr)
    if isinstance(got, functools.partial) or getattr(getattr(got, "__func__", got), "__code__", None) is not None:
        return got
    if callable(got) and not isinstance(got, type):  # (GTK's or C's own: on_main(widget.queue_draw), named by it)
        return got
    return None


def resolved(fn):
    """What fn stands for, as a count names it: a partial's function, a wrapper's (__wrapped__), and what a lambda
    calls where that's a Python function (on_main's lambda: fn() and False, a dispatched lambda m=msg: done(m)),
    again for what that is; fn where it's none of those."""
    for _ in range(8):
        try:
            if isinstance(fn, functools.partial):
                fn = fn.func
                continue
            inner = getattr(fn, "__wrapped__", None)
            if inner is not None and callable(inner):
                fn = inner
                continue
            code = getattr(fn, "__code__", None)
            inner = _called(fn, code) if code is not None and code.co_name == "<lambda>" else None
        except Exception:  # noqa: BLE001 (named as it is)
            return fn
        if inner is None:
            return fn
        fn = inner
    return fn


_PATCHED = []
GIT_COMMANDS = frozenset("add branch cat-file check-ignore checkout config diff fetch for-each-ref init log ls-files "
                         "merge-base push remote rev-list rev-parse show show-ref status worktree".split())


def program_of(args, shell=False):
    """A program's name from Popen's args, with the subcommand for known Git operations."""
    single = isinstance(args, (str, bytes, os.PathLike))
    first = args if single else args[0]
    first = os.fsdecode(first)
    if shell and isinstance(args, str):
        first = first.split()[0] if first.split() else first
    name = os.path.basename(first)
    if name == "git" and not (single or shell):
        options = iter(args[1:])
        for arg in options:
            arg = os.fsdecode(arg)
            if arg in ("-C", "-c", "--git-dir", "--work-tree"):
                next(options, None)
            elif arg.startswith(("--git-dir=", "--work-tree=")) or arg == "--no-pager":
                continue
            else:
                if arg in GIT_COMMANDS:
                    return f"git {arg}"
                break
    return name


def ended(returncode, timed_out=False):
    """How a program ended, as a count has it: None (0), else one of FAILURES (killed after a wait for it ran
    out: timeout)."""
    if returncode == 0:
        return None
    if returncode < 0:
        return "timeout" if timed_out else "signal"
    return "nonzero"


def count_programs():
    """Every program this process starts (subprocess.Popen) counted, by its name, as it starts; its time from then
    till it was waited for, and how it ended (FAILURES), as it's waited for; once a process."""
    if _PATCHED:
        return
    _PATCHED.append(True)
    P = subprocess.Popen
    before_init, before_wait, before_comm = P.__init__, P.wait, P.communicate
    before_exit = getattr(P, "_handle_exitstatus", None)  # (POSIX's: where its returncode is set, once)

    def init(self, args, *a, **kw):
        name = None
        try:
            name = program_of(args, kw.get("shell"))
            COUNTERS.add("subprocess", name)
        except Exception:  # noqa: BLE001 (started all the same)
            pass
        began, self._counted = time.perf_counter(), None  # (one that fails to start is reaped within: not an exit)
        try:
            before_init(self, args, *a, **kw)
        except BaseException:
            if name is not None:
                COUNTERS.add("subprocess", name, count=0, failed="unstarted")
            raise
        self._counted = (name, began, [False])  # (its name, its start, whether a wait for it timed out)

    def timed(before):
        def run(self, *a, **kw):
            try:
                return before(self, *a, **kw)
            except subprocess.TimeoutExpired:
                if (c := getattr(self, "_counted", None)) is not None:
                    c[2][0] = True
                raise
        return run

    def handle_exit(self, *a, **kw):
        out = before_exit(self, *a, **kw)
        c, self._counted = getattr(self, "_counted", None), None
        if c is not None and c[0] is not None and self.returncode is not None:
            took = time.perf_counter() - c[1]
            COUNTERS.add("subprocess", c[0], took, count=0, failed=ended(self.returncode, c[2][0]))
        return out
    P.__init__, P.wait, P.communicate = init, timed(before_wait), timed(before_comm)
    if before_exit is not None:
        P._handle_exitstatus = handle_exit
