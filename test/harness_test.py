#!/usr/bin/env python3
"""The tests' own test: the hosts, their links and the fake Claude do what the README says. python3 -I test/harness_test.py [PART]…"""
import concurrent.futures as futures, contextlib, json, os, pathlib, re, signal, subprocess, sys, tempfile, time, uuid
HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import rig as rigs


def send(h, chat, text):
    h.ask("input", session=chat, msg={"type": "user", "uuid": str(uuid.uuid4()), "message": {"role": "user", "content": text}})


def kept(rig, key):
    return json.dumps(rig.said(key), ensure_ascii=False)


def until(ready, what, s=15):
    end = time.time() + s
    while True:
        got = ready()
        if got:
            return got
        assert time.time() < end, f"never came: {what}"
        time.sleep(0.05)


# What's sent, what the chat's transcript or its state then has.
CUES = {"hello": "short answer is", "SLOW 6": "clock keeps", "FAST 300": "evening train", "LONG 2": "##", "THINK 0.3": '"thinking"', "TABLE 5 4": "|---", "GROWTABLE 50": "|---", "CODE rust": "```rust", "PICTURE": '"image"', "TOOLS 12": '"tool_use"',
        "STEPS 4 0.05": "Build part 4", "WORK 1": "Make part 1", "WEB": "WebSearch", "AGENTS 2": '"Task"', "BACKGROUND 1": "run_in_background", "SHELLS": "run_in_background", "RETRY": "Through now", "FAIL": "API Error", "LIMIT": "limit",
        "COMPACT": "compact", "WRONG": "```", "ASK": "waiting", "ASKEDIT": "waiting", "ASKMCP": "waiting", "QUESTION": "waiting", "PLAN": "waiting", "SILENT 2": "working"}


def cues(rig):
    """Every cue of the fake Claude"""
    free = [k for k in rig.ids if k.startswith("rest-")]

    def one(cue, key):
        h = rig.host()
        chat, before = rig.ids[key], len(kept(rig, key))
        send(h, chat, cue)
        want = CUES[cue]
        try:
            if want in ("waiting", "working"):
                until(lambda: h.chats()[chat]["state"] == want, f"{cue}: {want}")
            else:
                until(lambda: want in kept(rig, key)[before:], f"{cue}: {want}", 25)
        except AssertionError as e:
            return f"{e}; it has {kept(rig, key)[before:][-300:]}, {h.chats()[chat]['state']}"
        finally:
            h.close()
    with futures.ThreadPoolExecutor(8) as pool:
        wrong = [w for w in pool.map(one, CUES, free) if w]
    assert not wrong, "\n".join(wrong)


def crash(rig):
    """CRASH ends the program, and the chat goes on with the next message"""
    h = rig.host()
    chat = rig.ids["rest-60"]
    send(h, chat, "CRASH")
    until(lambda: h.chats()[chat]["state"] not in ("working", "waiting"), "the end")
    time.sleep(0.5)
    n = len(kept(rig, "rest-60"))
    send(h, chat, "hello")
    until(lambda: "short answer is" in kept(rig, "rest-60")[n:], "an answer after it")


def rough(rig):
    """The chats there should be, each state among them, and the files"""
    h = rig.host()
    at = h.chats()
    states = {c["state"] for c in at.values()}
    assert len(at) >= 150 and {"working", "waiting"} <= states, f"{len(at)} chats, {states}"
    assert sum(1 for c in at.values() if c.get("archived")) >= 3, "none archived"
    pics = {p.name: p.stat().st_size for p in (rig.root / "home/projects/harbour/pictures").iterdir()}
    for name in ("still.jpg", "moving.gif", "plain.webp", "film.mp4", "huge.png", "broken.png"):
        assert pics.get(name), f"no {name}: {pics}"
    assert len(rig.said("long")) >= 20000, len(rig.said("long"))


def links(rig):
    """A link can be slow, cut and back, and lose a message or its answer"""
    chat, key = rig.ids["rest-61"], "rest-61"
    rig.link("near", "slow")
    t = time.time()
    h = rig.host("near")
    h.chats()
    slow = time.time() - t
    h.close()
    rig.link("near", "cut")
    try:
        h = rig.host("near")
        h.chats()
        raise SystemExit("a cut link answered")
    except OSError:
        pass
    rig.link("near", "ok")
    t = time.time()
    h = rig.host("near")
    h.chats()
    assert time.time() - t < slow, f"as slow as slow: {time.time() - t:.2f} and {slow:.2f} s"
    for how, there in (("lose", False), ("taken", True)):
        words = f"{how} me {uuid.uuid4().hex[:6]}"
        rig.link("near", how, words)
        h = rig.host("near")
        try:
            send(h, chat, words)
            raise SystemExit(f"{how}: it was answered")
        except OSError:
            pass
        time.sleep(1)
        assert (words in kept(rig, key)) == there, f"{how}: {'not ' if there else ''}there"
        rig.link("near", "ok")


def bounced(rig):
    """A host that goes comes back with its chats"""
    rig.bounce("workshop", 0.5)
    until(lambda: len(rig.host().chats()) >= 150, "its chats")


def small(rig):
    """--small is up in no time, with chats"""
    r = rigs.Rig(f"small{os.getpid()}")
    try:
        r.up(small=True)
        assert 0 < len(r.host().chats()) < 60
    finally:
        r.down()


# What a run leaves behind: nothing. These start day.py themselves, so no turn may be held here.
RUNS = []
WHERE = "--app" if rigs.MAC else "--web"        # (the Mac's app isn't built elsewhere)


def day(*args, **env):
    RUNS.append(subprocess.Popen([sys.executable, "-I", str(HERE / "day.py"), *args], env={**os.environ, "BAUDE_HARNESS_TEST": "1", **env}, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, start_new_session=True))
    return RUNS[-1]


def folder(p, s=60):
    """The folder of the rig a run has brought up, once an app of it is on."""
    f = rigs.state_file(f"day{p.pid}")
    until(lambda: f.exists() and list(pathlib.Path(json.loads(f.read_text())["root"]).glob("apps/*")), "the run's apps", s)
    return pathlib.Path(json.loads(f.read_text())["root"])


def gone(root, s):
    """Nothing runs from there, and it isn't there."""
    on = lambda: [what for _, what in rigs.listing(True) if f"{root}/" in what or f"BAUDE_RIG={root} " in what + " "]      # (not a `du /tmp/*` of anybody's)
    try:
        until(lambda: not root.exists() and not on(), f"the end of all in {root}", s)
    except AssertionError as e:
        raise AssertionError(f"{e}: {'its folder is there, ' if root.exists() else ''}{[w[:160] for w in on()]}")


def left(_):
    """A program that a check leaves running is ended, and the check fails by name"""
    p = day("starts_a_program", WHERE, BAUDE_RECORD_STAYS="1")
    root = folder(p, 300)
    out = p.communicate(timeout=90)[0]
    assert re.search(r"failed +starts_a_program .*it left running: /bin/sleep 600", out), out
    gone(root, 3)


def languages(_):
    """A session of another language says the same of when a process began: it doesn't take the hosts of one that runs for left behind"""
    ask = [sys.executable, "-I", "-c", f"import sys; sys.path.insert(0, {str(HERE)!r}); import rig; print(rig.born({os.getpid()}))"]
    said = {of: subprocess.run(ask, env={**os.environ, "LC_ALL": of}, capture_output=True, text=True).stdout.strip() for of in ("C", "en_GB.UTF-8", "de_DE.UTF-8")}
    assert len(set(said.values())) == 1 and said["C"], f"{said}"


def not_ours(_):
    """What a check's program woke that has nothing of the rig's in its environment, its arguments or its parents isn't ended, nor is Google's updater"""
    r = rigs.Rig(f"notours{os.getpid()}")
    r.up(small=True, owner=os.getpid())
    wake = lambda env, *argv: subprocess.Popen(argv, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, start_new_session=True)
    py = [os.path.realpath(sys.executable), "-I", "-c", "import time; time.sleep(60)"]
    ps = {"theirs": wake({}, *py), "ours": wake({**os.environ, "BAUDE_RIG": str(r.root), "BAUDE_RIG_APP": f"{r.root}/apps/x"}, *py), "updater": wake({"BAUDE_RIG": str(r.root)}, "/bin/sh", "-c", "exec -a /x/GoogleUpdater /bin/sleep 60")}
    try:
        time.sleep(0.5)
        got = r.end_of("x", {p.pid: rigs.born(p.pid) for p in ps.values()})
        time.sleep(0.3)
        on = {n for n, p in ps.items() if p.poll() is None}
        assert on == {"theirs", "updater"} and [g[0] for g in got] == [ps["ours"].pid], f"still on: {on}; said to be ended: {got}"
        r.down()
        assert all(ps[n].poll() is None for n in on), "coming down ended them"
    finally:
        r.down()
        for p in ps.values():
            p.kill()


def as_ever(_):
    """The same check with a Record that ends passes"""
    out = day("starts_a_program", WHERE).communicate(timeout=120)[0]
    assert re.search(r"passed +starts_a_program", out), out


def cut_short(_):
    """A run told to end, and one ended with no word, both take everything with them"""
    for how, within in ((signal.SIGTERM, 20), (signal.SIGKILL, 20)):
        p = day("sent_stays", "switch_seen", "tall", "starts_a_program", WHERE, BAUDE_RECORD_STAYS="1")
        root = folder(p, 300)
        time.sleep(4)
        t = time.time()
        os.kill(p.pid, how)
        with contextlib.suppress(subprocess.TimeoutExpired):
            p.wait(within)
        gone(root, within)
        print(f"        {how.name}: all gone after {time.time() - t:.1f} s")


def places(_):
    """Of those that wait a short run goes before a long one, two in a row at most, and never before one whose length isn't known."""
    run = lambda name, checks, begun=None, **more: (name, name, {"checks": checks, "est": None, "begun": begun, "done": 0, **more})
    order = lambda live, row=0: " ".join(e[0] for e in rigs.Turns.order(live, row))
    assert order([run("on", 10, 1), run("b", 40), run("c", 50), run("s1", 1), run("s2", 3), run("s3", 2), run("s4", 1)]) == "s1 s2 b s3 s4 c"
    assert order([run("b", 40), run("s1", 1)], 2) == "b s1"
    assert order([run("b", None, old=True), run("s1", 1)]) == "b s1"
    assert order([run("s1", 3), run("s2", 1), run("b", 40)]) == "s1 s2 b"


def turns(_):
    """Where two runs go at a time, a third waits for one of them, and says so"""
    import day as days
    if days.capped():
        return print("        (not on this machine: its runs share three slots)")
    # (a queue of their own: the machine's may be half an hour long)
    with tempfile.TemporaryDirectory(prefix="bb-turns-") as q:
        runs = [day("starts_a_program", "enter_breaks", WHERE, BAUDE_QUEUE=q, BAUDE_RUNS="2") for _ in range(3)]
        outs = [p.communicate(timeout=600)[0] for p in runs]
    assert any(re.search(r"waiting for \d on and \d+ before this one, .*\n  on now: ", o) for o in outs), outs
    assert all(re.search(r"passed +starts_a_program", o) for o in outs), outs


def unused(_):
    """A rig nobody uses comes down by itself, and not while it's used; the next use brings it up"""
    name = f"idle{os.getpid()}"
    subprocess.run([sys.executable, "-I", str(HERE / "rig.py"), "up", "--name", name], env={**os.environ, "BAUDE_RIG_UNUSED": "6"}, check=True, capture_output=True)
    r = rigs.Rig(name)
    root = r.root
    for _ in range(5):
        time.sleep(2)
        r.host().close()
    assert root.exists(), "it came down while it was used"
    gone(root, 20)
    assert not r.file.exists()
    r = rigs.running(name)
    try:
        assert len(r.host().chats()) > 100
    finally:
        left = r.down()
    assert not left, f"something was left: {left}"


def swept(_):
    """The next run ends the hosts of one that's gone and left no keeper either"""
    code = f"import sys; sys.path.insert(0, {str(HERE)!r}); import os, rig; rig.Rig(f'day{{os.getpid()}}').up(small=True)"
    p = subprocess.Popen([sys.executable, "-I", "-c", code], stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    said = p.communicate(timeout=200)[1]
    f = rigs.state_file(f"day{p.pid}")
    assert f.exists(), said
    d = json.loads(f.read_text())
    os.kill(d["pids"]["keep"][0], signal.SIGKILL)
    time.sleep(0.5)
    rigs.sweep()
    assert not f.exists(), "it's still said to be up"
    gone(pathlib.Path(d["root"]), 3)


def made(_):
    """Hosts being prepared end with a script that's cut short, and two copies prepare theirs at once"""
    code = f"import sys; sys.path.insert(0, {str(HERE)!r}); import rig, shutil; r = rig.make(True); shutil.rmtree(r); print('made')"
    start = lambda: subprocess.Popen([sys.executable, "-I", "-c", code], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    mine = lambda p: next((d for d in rigs.TMP.glob("bb-*/rig.json") if (json.loads(d.read_text()).get("owner") or [0])[0] == p.pid and "server" in d.read_text()), None)
    a, b, c = start(), start(), start()
    root = until(lambda: mine(c), "its hosts", 60).parent
    c.kill()
    t = time.time()
    gone(root, 60)
    print(f"        all gone after {time.time() - t:.1f} s")
    assert [p.communicate(timeout=120)[0].strip() for p in (a, b)] == ["made", "made"]


ENDS = [places, swept, made, left, as_ever, languages, not_ours, cut_short, turns, unused]


def main(argv):
    rigs.tidy()
    parts, bad = [rough, cues, crash, links, bounced, small, *ENDS], 0
    r = rigs.Rig(f"self{os.getpid()}")
    if not argv or set(argv) - {p.__name__ for p in ENDS}:
        r.up(owner=os.getpid())
    try:
        for part in parts:
            if argv and part.__name__ not in argv:
                continue
            t = time.time()
            try:
                part(r)
                print(f"passed  {part.__name__} ({time.time() - t:.1f} s): {part.__doc__}", flush=True)
            except (AssertionError, SystemExit, OSError, RuntimeError) as e:
                if isinstance(e, SystemExit) and isinstance(e.code, int):
                    raise                       # (told to stop)
                bad += 1
                print(f"failed  {part.__name__}: {e!r}"[:3000], flush=True)
            finally:
                for p in RUNS:
                    if p.poll() is None:
                        p.terminate()
                        p.communicate(timeout=60)
    finally:
        r.down()
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
