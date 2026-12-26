"""This machine's Baude host moved from the Rust one to ours, on the same chats, and back.

    sh move_host.sh --dry-run            looks and says; changes nothing
    sh move_host.sh go --now             moves now: turns that run are stopped
    sh move_host.sh go --wait 30         lets them end first, 30 minutes at most (then changes nothing)
    sh move_host.sh back                 the Rust host again, with all that was done meanwhile
    sh move_host.sh say                  what the last move said, and how it ended
      --tell TEXT                        go, back: each chat whose turn was cut is sent this once all's there (neither host takes a cut turn up by itself)
      --program FILE                     our baude-daemon (else the one beside this file, or out/baude-daemon)

go: a copy of the host's folder and settings is made while it's stopped, ours is installed and started with the arguments and
environment the old one had, and asked for all it keeps. Is anything missing, it goes back by itself. It runs on its own, for the
chat it's started from may be one of that host's: its words are in ~/.local/state/baude-move/log, its end is their last line.
"""
import ctypes, fcntl, json, os, pathlib, platform, re, shutil, signal, socket, subprocess, sys, time, uuid

HERE = pathlib.Path(__file__).resolve().parent
HOME = pathlib.Path(os.environ["HOME"])
MAC = platform.system() == "Darwin"


def xdg(name, other):
    return pathlib.Path(os.environ.get(name) or HOME / other)


DATA, CONFIG = xdg("XDG_DATA_HOME", ".local/share") / "baude", xdg("XDG_CONFIG_HOME", ".config") / "baude"
LAUNCHER = pathlib.Path(os.environ.get("BAUDE_BINS") or HOME / ".local/bin") / "baude-headless"
OURS, KEPT = DATA / "daemon/blood/baude-daemon", DATA / "daemon/blood/baude-headless.replaced"
NOTES = xdg("XDG_STATE_HOME", ".local/state") / "baude-move"
OUR_MARK, HOLD_MARK = b"#!/bin/sh\n# baude-daemon: this machine's host process, the Blood daemon.", b"#!/bin/sh\n# baude-move"
# What the host's folder has that's no part of its chats, and can be got again.
NOT_COPIED = ("apps", "daemon")


class Wrong(Exception):
    pass


def say(text):
    print(time.strftime("%H:%M:%S ") + text, flush=True)


def whole(path, data, mode=0o644):
    path.parent.mkdir(parents=True, exist_ok=True)
    new = path.with_name(f".{path.name}.{os.getpid()}")
    with open(new, "wb") as f:
        f.write(data)
        f.flush()
        os.fsync(f.fileno())
    new.chmod(mode)
    new.rename(path)


def note(**more):
    """What's been done, for `back` and for one started after this was killed."""
    p = NOTES / "move.json"
    got = json.loads(p.read_text()) if p.exists() else {}
    got.update(more)
    whole(p, json.dumps(got, indent=1).encode(), 0o600)
    if os.environ.get("BAUDE_MOVE_DIES") == more.get("step", ""):  # (a test's: killed right there)
        os.kill(os.getpid(), signal.SIGKILL)
    return got


def left_over():
    """One that was killed before ours was in place: the old command put back, and its host started."""
    p = NOTES / "move.json"
    if not (p.exists() and LAUNCHER.exists() and LAUNCHER.read_bytes().startswith(HOLD_MARK)):
        return
    n = json.loads(p.read_text())
    say(f"a move was cut short here ({n['step']}): the old host's command is put back" + (f"; its copy, which may not be whole, is {n['backup']}" if os.path.exists(n["backup"]) else ""))
    whole(LAUNCHER, n["launcher"].encode(), 0o755)
    if pid_of(n["sock"]) is None:
        started(n["args"], n["env"], pathlib.Path(n["sock"]), DATA / "server/host.log")


# ---- the host that runs

class Line:
    """A connection to the host, asked one thing at a time."""

    def __init__(self, at, s=20):
        self.s = socket.socket(socket.AF_UNIX)
        self.s.settimeout(s)
        self.s.connect(str(at))
        self.f, self.n = self.s.makefile("rb"), 0

    def ask(self, op, **more):
        self.n += 1
        self.s.sendall(json.dumps({"op": op, "req": self.n, **more}).encode() + b"\n")
        while line := self.f.readline():
            got = json.loads(line)
            if got.get("req") == self.n:
                return got
        raise Wrong(f"the host hung up at {op}")

    def end(self):
        self.f.close()
        self.s.close()


def where():
    """The host's socket, as the installed command says it."""
    p = subprocess.run([str(LAUNCHER), "socket"], capture_output=True, text=True, timeout=20)
    if p.returncode or not p.stdout.startswith("/"):
        raise Wrong(f"{LAUNCHER} socket: {(p.stderr or p.stdout).strip()}")
    return pathlib.Path(p.stdout.strip())


def pid_of(sock=None):
    """The host's process, by the lock in its folder; None for nobody. (Never tried by taking the lock: a host that starts just then would find it taken.)"""
    for lock in (DATA / "server").glob("host-*.lock"):
        t = lock.read_text().strip()
        if not t.isdigit() or int(t) == os.getpid():
            continue
        try:
            os.kill(int(t), 0)
            args = begun_with(int(t))[0]
        except (OSError, Wrong):
            continue
        if len(args) and os.path.basename(args[0]) == "baude-daemon" and (len(args) == 1 or args[1] == "serve" or args[1].startswith("-")):
            return int(t)
    return None


def begun_with(pid):
    """A process's program, arguments and environment."""
    if not MAC:
        parts = lambda n: [x.decode(errors="surrogateescape") for x in pathlib.Path(f"/proc/{pid}/{n}").read_bytes().split(b"\0")[:-1]]
        args, env = parts("cmdline"), parts("environ")
    else:
        libc, size = ctypes.CDLL(None), ctypes.c_size_t(1 << 20)
        buf, mib = ctypes.create_string_buffer(1 << 20), (ctypes.c_int * 3)(1, 49, pid)  # (CTL_KERN, KERN_PROCARGS2)
        if libc.sysctl(mib, 3, buf, ctypes.byref(size), None, ctypes.c_size_t(0)):
            raise Wrong(f"can't read how process {pid} was started")
        n, rest = int.from_bytes(buf.raw[:4], sys.byteorder), buf.raw[4:size.value]
        rest = rest[rest.index(b"\0"):].lstrip(b"\0")
        parts = [x.decode(errors="surrogateescape") for x in rest.split(b"\0")]
        args, env = parts[:n], []
        for x in parts[n:]:
            if "=" not in x:
                break
            env.append(x)
    return args, dict(x.split("=", 1) for x in env if "=" in x)


def kept(sock):
    """All that has to be there again, asked of the host that runs."""
    c = Line(sock, 60)
    try:
        hello = c.ask("hello", client="baude-move", version=1)
        me = hello.get("server") or {}
        if not me.get("id"):
            raise Wrong(f"no host's hello: {json.dumps(hello)[:200]}")
        chats = c.ask("subscribe", archived=True).get("sessions") or []
        out = {"id": me["id"], "version": me.get("version"), "chats": {}, "tasks": {}, "accounts": {}, "running": []}
        for x in chats:
            out["chats"][x["id"]] = {"title": x.get("title"), "bot": (x.get("bot") or {}).get("name"), "archived": bool(x.get("archived"))}
            if x.get("state") in ("working", "waiting"):
                out["running"].append(x["id"])
            if x.get("bot"):
                out["tasks"][x["id"]] = sorted(t["id"] for t in c.ask("tasks", session=x["id"]).get("tasks") or [])
        got = c.ask("accounts", what="list")
        out["accounts"] = {a["id"]: [a.get("name"), a.get("provider")] for a in got.get("accounts") or []}
        out["default"] = {k: v for k, v in got.items() if "default" in k}
        out["asks"] = sorted(a["id"] for a in c.ask("inbox").get("asks") or [])
        return out
    finally:
        c.end()


def key():
    p = DATA / "server/mesh-key"
    return p.read_bytes().hex() if p.exists() else ""


def missing(was, now):
    """What the first had and the second hasn't, in words."""
    bad = []
    if was["id"] != now["id"]:
        bad.append(f"it's another host: {now['id']}, not {was['id']}")
    for what in ("chats", "tasks", "accounts"):
        gone = [k for k in was[what] if k not in now[what]]
        if gone:
            bad.append(f"{len(gone)} of {len(was[what])} {what} aren't there: {', '.join(gone[:3])}")
        apart = [k for k in was[what] if k in now[what] and was[what][k] != now[what][k]]
        if what == "chats":
            # (a name can change by itself meanwhile, and the Rust host lists an old one after any start of its own till the chat is opened)
            names = [k for k in apart if was[what][k]["bot"] == now[what][k]["bot"] and was[what][k]["archived"] == now[what][k]["archived"]]
            if len(names) <= 3 + len(was[what]) // 10:
                apart = [k for k in apart if k not in names]
        if what == "tasks":
            apart = [k for k in apart if set(was[what][k]) - set(now[what][k])]
        if apart:
            k = apart[0]
            bad.append(f"{len(apart)} {what} differ: {k}: {json.dumps(was[what][k])[:150]}, now {json.dumps(now[what][k])[:150]}")
    if was["default"] != now["default"]:
        bad.append(f"the default subscription was {was['default']}, now {now['default']}")
    if gone := set(was["asks"]) - set(now["asks"]):
        bad.append(f"{len(gone)} of the Inbox's {len(was['asks'])} aren't there")
    return bad


def lasting(was):
    """Without the chats that were the host's only as long as it ran (a draft, a throwaway, one of Claude Code's own that's only listed): known once it's stopped, by the files."""
    there = {p.stem for p in (DATA / "server/sessions").glob("*.json")}
    out = [i for i in was["chats"] if i not in there]
    if out:
        say(f"{len(out)} of {len(was['chats'])} chats have no file of the host's (drafts, or Claude Code's own), and aren't compared")
    if len(out) == len(was["chats"]) and out:
        raise Wrong(f"none of its chats has a file in {DATA / 'server/sessions'}")
    for what in ("chats", "tasks"):
        was[what] = {k: v for k, v in was[what].items() if k in there}
    return was


# ---- the steps

def stopped(sock, ours):
    """The host quit, and gone."""
    pid = pid_of(sock)
    if pid is None:
        return
    try:
        c = Line(sock, 10)
        c.ask("quit")
        c.end()
    except (OSError, Wrong, ValueError):
        pass
    for wait, s in ((60, signal.SIGTERM), (15, signal.SIGKILL), (10, None)):
        end = time.time() + wait
        while time.time() < end:
            if pid_of(sock) != pid:
                return
            time.sleep(0.1)
        if s and pid_of(sock) == pid:
            say(f"it hasn't ended in {wait} s: {s.name} to {pid}")
            os.kill(pid, s)
    raise Wrong(f"the host (process {pid}) doesn't end")


def held(program):
    """The command that starts a host, while there's to be none: a link that comes back would start one between two steps.
    Does this end before it's done, the command starts the old host again."""
    return HOLD_MARK + f"""
if kill -0 {os.getpid()} 2>/dev/null; then echo "baude-headless: this machine's host is being moved: try again in a minute" >&2; exit 75; fi
exec {quoted(program)} "$@"
""".encode()


def quoted(s):
    return "'" + str(s).replace("'", "'\\''") + "'"


def started(args, env, sock, log):
    """The installed command, started as the apps start it: on its own, its words on the host's log."""
    with open(log, "ab") as f:
        p = subprocess.Popen([str(LAUNCHER), "serve", *args], env=env, cwd=env.get("HOME", "/"), stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=f, start_new_session=True)
    end = time.time() + 60
    while time.time() < end:
        try:
            Line(sock, 5).end()
            return
        except OSError:
            pass
        if p.poll() is not None and pid_of(sock) is None:
            raise Wrong(f"it ended at once ({p.returncode}): {pathlib.Path(log).read_text(errors='replace')[-600:].strip()}")
        time.sleep(0.1)
    raise Wrong("it doesn't answer after 60 s")


def sound(was, sock, s=90):
    """Asked till all that was there is (a host reads its folder as it starts): what's still missing after s seconds."""
    end = time.time() + s
    while True:
        try:
            bad = missing(was, kept(sock))
        except (OSError, Wrong, ValueError, KeyError) as e:
            bad = [f"{type(e).__name__}: {e}"]
        if was["key"] != key():
            return ["the machine's mesh key isn't the same"]
        if not bad or time.time() > end:
            return bad
        time.sleep(2)


def size(root, but=()):
    total = 0
    for d, ds, fs in os.walk(root):
        if pathlib.Path(d) == root:
            ds[:] = [x for x in ds if x not in but]
        for f in fs:
            try:
                total += os.lstat(os.path.join(d, f)).st_size
            except OSError:
                pass
    return total


def gb(n):
    return f"{n / 1e9:.1f} GB" if n > 1e8 else f"{n / 1e6:.1f} MB"


def copy(src, to, but=()):
    """A folder copied; where the disk can, as a clone, which takes no room and seconds."""
    to.mkdir(parents=True, mode=0o700)
    names = [str(src / n) for n in sorted(os.listdir(src)) if n not in but]
    if not names:
        return
    # (sockets can't be copied, and none is anything to keep: said by cp, and looked at below)
    said = ""
    for i in range(0, len(names), 200):
        some = names[i:i + 200]
        p = subprocess.run(["/bin/cp", "-Rpc", *some, str(to)] if MAC else ["cp", "-a", "--reflink=auto", *some, str(to)], capture_output=True, text=True)
        if p.returncode:
            said += p.stderr
    left = []
    for d, ds, fs in os.walk(src):
        if pathlib.Path(d) == src:
            ds[:] = [x for x in ds if x not in but]
        at = to / os.path.relpath(d, src)
        left += [os.path.join(d, f) for f in fs if not os.path.lexists(at / f) and pathlib.Path(d, f).is_file()]
    if left:
        raise Wrong(f"{len(left)} files weren't copied, {left[0]}: {said[-300:]}")


def program(given):
    for p in [given] if given else [HERE / "baude-daemon", HERE.parent / "out/baude-daemon"]:
        if p and pathlib.Path(p).is_file():
            return pathlib.Path(p).resolve()
    raise Wrong(f"no baude-daemon of ours: --program FILE ({given or HERE / 'baude-daemon'} isn't there)")


def look(given):
    """What's here, and whether it can be moved: [facts], [what's in the way]."""
    if not LAUNCHER.exists():
        raise Wrong(f"no host is installed here: no {LAUNCHER}")
    head = LAUNCHER.read_bytes()
    f, no = {"ours": head.startswith(OUR_MARK)}, []
    f["sock"] = where()
    f["pid"] = pid_of(f["sock"])
    f["new"] = program(given)
    p = subprocess.run([str(f["new"]), "--version"], capture_output=True, text=True)
    if p.returncode or "blood" not in p.stdout:
        no.append(f"{f['new']} doesn't run here as our host: {(p.stderr or p.stdout).strip()[-200:]}")
    f["new_version"] = p.stdout.strip()
    if not (f["new"].parent / "themes").is_dir() and not (DATA / "themes/.bundled").is_dir():
        say("(no themes beside the new program nor kept by the old one: Claude, IceWM and XP won't be in Settings)")
    if f["ours"]:
        no.append("ours is installed here already")
    if not (DATA / "server").is_dir():
        no.append(f"no {DATA / 'server'}: the host keeps its chats somewhere else")
    f["size"] = size(DATA, NOT_COPIED) + size(CONFIG)
    f["free"] = shutil.disk_usage(DATA if DATA.exists() else HOME).free
    if f["free"] < f["size"] + 2e9:
        no.append(f"{gb(f['free'])} free, and a copy may take {gb(f['size'])}")
    if f["pid"]:
        f["args"], f["env"] = begun_with(f["pid"])
        f["was"] = kept(f["sock"])
    return f, no


def tell(f):
    say(f"this machine: {platform.node()}, {platform.system()} {platform.machine()}")
    say(f"the command: {LAUNCHER} ({'ours' if f['ours'] else 'the Rust host'}); socket {f['sock']}")
    say(f"new: {f['new']}: {f['new_version']}")
    say(f"to copy: {gb(f['size'])} ({DATA} without {' and '.join(NOT_COPIED)}, {CONFIG}); free {gb(f['free'])}")
    if not f["pid"]:
        say("no host is running")
        return
    w = f["was"]
    say(f"running: process {f['pid']}, version {w['version']}, id {w['id']}: {len(w['chats'])} chats, {len(w['tasks'])} Bots, "
        f"{sum(map(len, w['tasks'].values()))} tasks, {len(w['accounts'])} subscriptions, {len(w['asks'])} in the Inbox")
    say(f"at work now: {len(w['running'])}" + "".join(f"\n           {w['chats'][i]['bot'] or w['chats'][i]['title']}" for i in w["running"][:40]))


def old_program():
    """The program the Rust launcher starts."""
    m = re.search(rb"^exe='?(.*?)'?$", LAUNCHER.read_bytes(), re.M)
    if not m or not os.access(m[1].decode(), os.X_OK):
        raise Wrong(f"{LAUNCHER} doesn't say which program it starts")
    return m[1].decode()


def go(given, now, wait, text):
    left_over()
    f, no = look(given)
    tell(f)
    if no:
        raise Wrong("not moved: " + "; ".join(no))
    if not f["pid"]:
        raise Wrong("not moved: no host runs, so there's nothing to compare ours with. Start it (open Baude), then again")
    end = time.time() + wait * 60
    while f["was"]["running"] and not now:
        if time.time() > end:
            raise Wrong(f"not moved: {len(f['was']['running'])} chats are still at work (--now stops them, --wait MINUTES waits longer)")
        time.sleep(5)
        f["was"] = kept(f["sock"])
    sock, was, old, launcher = f["sock"], f["was"] | {"key": key()}, old_program(), LAUNCHER.read_bytes()
    args = [a for a in f["args"][1:] if a != "serve"]
    backup = DATA.with_name(f"baude-before-move-{time.strftime('%Y%m%d-%H%M%S')}")
    note(step="stopping", backup=str(backup), was=was, args=args, env=f["env"], sock=str(sock), launcher=launcher.decode(), old=old)
    t = time.time()
    try:
        whole(LAUNCHER, held(old), 0o755)
        say("stopping it")
        stopped(sock, False)
        note(was=lasting(was), step="copying")
        say(f"stopped; copying to {backup}")
        copy(DATA, backup / "data", NOT_COPIED)
        if CONFIG.is_dir():
            copy(CONFIG, backup / "config")
        whole(backup / "baude-headless", launcher, 0o755)
        note(step="installing")
        p = subprocess.run([str(f["new"]), "install", "--force"], capture_output=True, text=True, timeout=120)
        if p.returncode:
            raise Wrong(f"install: {(p.stderr or p.stdout).strip()}")
        # (what `uninstall` puts back is the old command itself, not the one that held its place)
        whole(KEPT, launcher, 0o755)
        note(step="starting")
        say("installed; starting ours")
        started(args, f["env"], sock, DATA / "server/host.log")
        say(f"it answers, {time.time() - t:.0f} s after the old one was stopped; asking it for everything")
        bad = sound(was, sock)
        if bad:
            raise Wrong("; ".join(bad))
        if os.path.realpath(begun_with(pid_of(sock))[0][0]) != os.path.realpath(OURS):
            raise Wrong("the host that answers isn't ours")
    except BaseException as e:
        say(f"IT WENT WRONG: {type(e).__name__}: {e}")
        say("going back to the Rust host")
        back(True, text)
        raise Wrong("not moved: the Rust host is back, and all is there")
    note(step="moved")
    say(f"all there: the same id and mesh key, {len(was['chats'])} chats, {len(was['tasks'])} Bots, {sum(map(len, was['tasks'].values()))} tasks, {len(was['accounts'])} subscriptions, {len(was['asks'])} in the Inbox")
    say(f"the copy from before: {backup} (delete it once you're sure)")
    told(sock, was["running"], text)
    say("MOVED")


def told(sock, ids, text):
    """Those whose turn was cut: named, and sent the text if there's one."""
    if not ids:
        return
    say(f"their turns were cut, and wait: {', '.join(ids)}" if not text else f"telling the {len(ids)} whose turns were cut")
    for i in ids if text else []:
        try:
            c = Line(sock, 30)
            c.ask("attach", session=i, live=True)
            got = c.ask("input", session=i, msg={"type": "user", "uuid": str(uuid.uuid4()), "message": {"role": "user", "content": text}})
            c.end()
            if got.get("op") != "accepted":
                say(f"  {i}: {json.dumps(got)[:200]}")
        except (OSError, Wrong, ValueError) as e:
            say(f"  {i}: {e}")


def back(failed=False, text=None):
    p = NOTES / "move.json"
    if not p.exists():
        raise Wrong("nothing was moved here by this")
    n = json.loads(p.read_text())
    sock, was = pathlib.Path(n["sock"]), n["was"]
    if not failed and pid_of(sock):
        # (what's been done in ours since is what the Rust host has to have)
        was = kept(sock) | {"key": key()}
    note(step="going back")
    whole(LAUNCHER, held(n["old"]), 0o755)
    stopped(sock, True)
    was = lasting(was)
    whole(LAUNCHER, n["launcher"].encode(), 0o755)
    KEPT.unlink(missing_ok=True)
    once = LAUNCHER.with_name("baude-oneshot")
    if once.exists() and once.read_bytes().startswith(OUR_MARK):
        once.unlink()
    log = DATA / "server/host.log"
    try:
        started(n["args"], n["env"], sock, log)
        bad = sound(was, sock)
    except Wrong as e:
        bad = [str(e)]
    if bad and failed and (pathlib.Path(n["backup"]) / "baude-headless").exists():
        say(f"with the folder as it is now: {'; '.join(bad)}. Putting back the copy from before")
        stopped(sock, False)
        restore(pathlib.Path(n["backup"]))
        started(n["args"], n["env"], sock, log)
        bad = sound(was, sock)
    if bad:
        raise Wrong(f"the Rust host runs again, but: {'; '.join(bad)}. The copy from before: {n['backup']}")
    note(step="back")
    told(sock, was["running"], text)
    if not failed:
        say("all there")
        say("BACK: the Rust host runs")


def restore(backup):
    """The copy put in the place of what's there, which is kept beside it."""
    aside = DATA.with_name(backup.name + "-replaced")
    for top, to, but in (("data", DATA, NOT_COPIED), ("config", CONFIG, ())):
        if not (backup / top).is_dir():
            continue
        (aside / top).mkdir(parents=True)
        for n in os.listdir(to):
            if n not in but:
                (to / n).rename(aside / top / n)
        again = backup / f"{top}-again"
        copy(backup / top, again)
        for n in os.listdir(again):
            (again / n).rename(to / n)
        again.rmdir()
    say(f"what was there is in {aside}")


def at_it():
    with open(NOTES / "lock", "a") as f:
        try:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
            return False
        except BlockingIOError:
            return True


def alone():
    """One at a time, and on its own: not in the group, session or pipes of the chat that started it."""
    NOTES.mkdir(parents=True, exist_ok=True, mode=0o700)
    log = NOTES / "log"
    at = log.stat().st_size if log.exists() else 0
    pid = os.fork()
    if pid:
        os.waitpid(pid, 0)
        time.sleep(0.3)
        # (shown here as long as this lives; its last line is how it ended)
        with open(log) as f:
            f.seek(at)
            while True:
                line = f.readline()
                if not line:
                    # (it holds the lock as long as it lives)
                    if not at_it() and not (line := f.readline()):
                        print("it was killed before its end: the next move, or `back`, takes it from there")
                        sys.exit(1)
                    time.sleep(0.2)
                    if not line:
                        continue
                print(line, end="", flush=True)
                if line.startswith("END "):
                    sys.exit(int(line.split()[1]))
    os.setsid()
    if os.fork():
        os._exit(0)
    out = os.open(log, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o600)
    null = os.open(os.devnull, os.O_RDONLY)
    for a, b in ((null, 0), (out, 1), (out, 2)):
        os.dup2(a, b)
    signal.signal(signal.SIGHUP, signal.SIG_IGN)
    lock = open(NOTES / "lock", "w")
    try:
        fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except BlockingIOError:
        print("another move is going on\nEND 1", flush=True)
        os._exit(1)
    return lock


def main(args):
    words = [a for a in args if a in ("go", "back", "say")]
    val = lambda f: args[args.index(f) + 1] if f in args and args.index(f) + 1 < len(args) else None
    known = {"go", "back", "say", "--dry-run", "--now", "--wait", "--program", "--tell", val("--wait"), val("--program"), val("--tell")}
    if [a for a in args if a not in known] or len(words) > 1 or not (words or "--dry-run" in args):
        print(__doc__)
        return 2
    if words == ["say"]:
        print((NOTES / "log").read_text() if (NOTES / "log").exists() else "nothing was moved here by this")
        return 0
    if "--dry-run" in args:
        try:
            f, no = look(val("--program"))
            tell(f)
            say("in the way: " + "; ".join(no) if no else "it can be moved")
            return 1 if no else 0
        except (Wrong, OSError, subprocess.SubprocessError) as e:
            say(str(e))
            return 1
    lock = alone()
    code = 1
    try:
        go(val("--program"), "--now" in args, float(val("--wait") or 0), val("--tell")) if words == ["go"] else back(text=val("--tell"))
        code = 0
    except Wrong as e:
        say(str(e))
    except BaseException as e:
        say(f"{type(e).__name__}: {e}")
    finally:
        print(f"END {code}", flush=True)
        lock.close()
        os._exit(code)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
