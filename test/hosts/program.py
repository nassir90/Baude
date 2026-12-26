"""The program itself, from a terminal: a host's chats, what's wrong with a command, and its install in a made-up home."""
import os, subprocess

import host, rig


def _run(side, *args, exe=None):
    r = subprocess.run(list(map(str, rig.boxed(side.root, [exe or side.exe, *args]))), env=side.env, cwd=side.env["HOME"], stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=30)
    return {"code": r.returncode, "out": r.stdout.splitlines(), "err": r.stderr.strip()}


def oneshot(t):
    "a chat started from a terminal, what its Claude said, and carried on with another message"
    import json

    def lines(side, *args):
        r = _run(side, "oneshot", *args)
        out = [json.loads(x) for x in r["out"]]
        return {**r, "out": out}
    got = [lines(s, "--cwd", s.root / "home", "--title", "From a terminal", "Say hello") for s in t.sides]
    t.eq("oneshot", *got, but=["out[].session"])
    ids = [next(x["session"]["id"] for x in g["out"] if x.get("event") == "started") for g in got]
    t.eq("--resume", *(lines(s, "--resume", i, "And again") for s, i in zip(t.sides, ids)), but=["out[].session"])
    for args in ([], ["--mode", "nope", "hi"], ["--resume", ids[0][:8] + "-0000-4000-8000-000000000000", "hi"]):
        t.eq(f"oneshot {args[:1]}", *(_run(s, "oneshot", *args)["code"] for s in t.sides))


def _both(t, *args, words=True):
    got = [_run(s, *args) for s in t.sides]
    t.eq(" ".join(args), *([g if words else g["code"] for g in got]))
    return got[1]


def commands(t):
    "a host's chats listed, stopped and filed away from a terminal"
    clock = t.id("clock")
    # (each writes where a chat's transcript is into its file as it reads them, once it's up)
    t.settled()
    for args in (["list"], ["list", "--archived"], ["stop", clock], ["archive", clock], ["list"], ["unarchive", clock], ["list"], ["mesh"], ["unlink", "nobody@nowhere.test"]):
        _both(t, *args)
    t.files("sessions")


def wrong(t):
    "a command that can't be done says so and fails"
    for args in (["nonsense"], ["stop"], ["stop", "a", "b"], ["list", "--host"], ["mesh", "--host", "somewhere"], ["link"]):
        _both(t, *args, words=False)
    _both(t, "archive", "00000000-0000-4000-8000-000000000000", words=False)


def quit_from_a_terminal(t):
    "`quit` ends the host, and with none there says so"
    _both(t, "quit")
    for s in t.sides:
        s.p.wait(15)
    _both(t, "quit")


def apart(t):
    "a host on a state folder of its own is on a socket there and in no mesh; one in a folder that's everybody's is refused"
    import json, subprocess, types
    shared = [_run(s, "serve", "--state", s.root / "apart", "--socket", "/tmp/baude-test.sock") for s in t.sides]
    t.eq("a socket in /tmp", *({"code": r["code"], "says": "isn't a folder of this user's own" in r["err"]} for r in shared))
    got = []
    for s in t.sides:
        state = s.root / "apart"
        p = subprocess.Popen(list(map(str, rig.boxed(s.root, [s.exe, "serve", "--name", "Apart", "--state", state]))), env=s.env, cwd=s.env["HOME"], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True, start_new_session=True)
        try:
            banner = json.loads(p.stdout.readline())
            c = host.Conn(types.SimpleNamespace(name=s.name, root=s.root, p=p, log=s.log, path=state / "host.sock"))
            got.append({"on its own": banner["socket"] == str(state / "host.sock"), "link": c.ask({"op": "link", "where": {"via": "ssh", "dest": "me@far.test"}})})
            c.ask({"op": "quit"})
            p.wait(15)
        finally:
            if p.poll() is None:
                os.killpg(p.pid, 9)
                p.wait()
    t.eq("one apart", *got)
    if "--mesh" not in json.dumps(got[1]["link"]) or not got[1]["on its own"]:
        t.bad.append(f"ours: {got[1]}")


def installed(t):
    "ours alone: copied into its data folder with a launcher, and baude-oneshot; another's launcher is left, or kept and put back"
    side = t.sides[1]
    once = side.root / "bin/baude-oneshot"
    was_once = once.read_bytes() if once.exists() else None
    once.unlink(missing_ok=True)
    launcher, mine = side.root / "bin/baude-headless", side.root / "data/baude/daemon/blood"
    before = launcher.read_bytes() if launcher.exists() else None
    if before is not None:
        launcher.unlink()

    def holds(what, ok, got):
        if not ok:
            t.bad.append(f"{what}: {got}")

    beside = side.exe.parent / "themes"
    had = beside.is_dir()
    r = _run(side, "install")
    holds("its themes are there, or it says there are none", (mine / "themes").is_dir() and sorted(p.name for p in (mine / "themes").iterdir()) == sorted(p.name for p in beside.iterdir()) if had
          else any("NO THEMES" in x for x in r["out"]), r)
    holds("install", r["code"] == 0 and launcher.exists() and (mine / "baude-daemon").exists(), r)
    holds("the copy is this program", (mine / "baude-daemon").read_bytes() == side.exe.read_bytes(), "it differs")
    holds("modes", all(p.stat().st_mode & 0o777 == 0o755 for p in (launcher, mine / "baude-daemon")), "not 755")
    listed, straight = _run(side, "list", exe=launcher), _run(side, "list")
    holds("the launcher runs it", listed == straight and listed["code"] == 0 and listed["out"], listed)
    typed, straight = _run(side, "--nothing", exe=once), _run(side, "oneshot", "--nothing")
    holds("baude-oneshot is the program's oneshot", typed == straight and "baude-oneshot" in " ".join([*typed["out"], typed["err"]]), typed)
    r = _run(side, "install", exe=launcher)
    holds("install from the installed one", r["code"] == 0 and (mine / "baude-daemon").exists(), r)
    r = _run(side, "uninstall")
    holds("uninstall", r["code"] == 0 and not launcher.exists() and not once.exists(), r)
    holds("uninstall again", (r := _run(side, "uninstall"))["code"] == 0 and "isn't installed" in " ".join(r["out"]), r)
    theirs = b"#!/bin/sh\n# baude-daemon: another build's\nexit 3\n"
    launcher.write_bytes(theirs)
    launcher.chmod(0o755)
    once.write_bytes(theirs)
    r = _run(side, "install")
    holds("another's is left", r["code"] != 0 and launcher.read_bytes() == theirs, r)
    r = _run(side, "uninstall")
    holds("another's isn't uninstalled", r["code"] != 0 and launcher.read_bytes() == theirs, r)
    r = _run(side, "install", "--force")
    holds("--force writes over it", r["code"] == 0 and launcher.read_bytes() != theirs, r)
    r = _run(side, "install", "--force")
    r = _run(side, "uninstall")
    holds("and uninstall puts it back", r["code"] == 0 and launcher.read_bytes() == theirs and launcher.stat().st_mode & 0o777 == 0o755, r)
    holds("another's baude-oneshot is left", once.read_bytes() == theirs, "written over")
    once.unlink()
    if was_once is not None:
        once.write_bytes(was_once)
        once.chmod(0o755)
    launcher.unlink()
    if before is not None:
        launcher.write_bytes(before)
        launcher.chmod(0o755)
