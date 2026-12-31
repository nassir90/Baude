#!/usr/bin/env python3
"""How fast the app is, on the heavy host; over a limit it fails.

    python3 -I test/speed.py                 all of it, about a minute
    python3 -I test/speed.py start typing    only those: start switch far typing scroll page streaming growing idle memory

What a frame costs is the app's own processor time, so a busy machine changes it little; times on the clock are taken several times and the best kept.
"""
import concurrent.futures as futures, json, os, pathlib, re, subprocess, sys, time
HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import rig as rigs
import checks, day
from checks import *
from checks.reading import last_line, top

ROWS, NOW = [], []
FRAME = 4.0                                     # ms: ARCHITECTURE.md, "a frame may take 4 ms"


def say(what, value, limit, unit="ms", ids=()):
    # (memory, and how many times as much of something, and what's drawn are the same however slow the processor is)
    ok = None if rigs.low_power() and unit not in ("MB", "x") and "drawn" not in what else value <= limit
    ROWS.append((what, value, limit, unit, ok, ids))
    print(f"{'? ' if ok is None else '  ' if ok else 'X '}{what:58} {value:8.1f} {unit:3} (at most {limit:g}){' not measured, low power' if ok is None else ''}", flush=True)


def part(costs, share):
    costs = sorted(costs)
    return costs[min(len(costs) - 1, int(len(costs) * share))] if costs else 0.0


def costs(w):
    return [f.us / 1000 for f in w.stop().frames[1:] if not f.same]


def app(rig, name, **more):
    p = checks.hand(checks.Desktop)(rig, name=f"speed-{name}", **more)
    p.patience = 10
    NOW[:] = [p]
    p.see("Juniper", 15)
    p.settle(0.3, 8)
    return p


def start(rig):
    p = app(rig, "start")
    p.go_to("Fix the slow clock")
    p.rest(1)
    drawn, listed = [], []
    for _ in range(4):
        p.quit()
        p.start()
        f = p.until(lambda f: f.lines and f, "words", 15)
        drawn.append(f.ms - p.born * 1000)
        f = p.until(lambda f: f.find("Juniper") and f, "the list", 15)
        listed.append(f.ms - p.born * 1000)
    p.kill()
    say("cold start to words", min(drawn), 500)
    say("cold start to the list of chats", min(listed), 700, ids=("D-29",))


def opened(p, title, words=None):
    """ms and frames from the press on a chat's row to its text."""
    row = p.row(title)
    p.rest(0.15)
    old = p.now.words(p.pane)
    w = p.watch()
    p.press(row)
    there = (lambda f: f.has(words, p.pane)) if words else (lambda f: len(f.words(p.pane)) > 20 and f.words(p.pane) != old)
    p.until(there, title, 15)
    up = p.last("up")
    f = next(f for f in w.stop().frames if f.n > up["n"] and there(f))
    p.settle(0.2, 8)
    return f.ms - up["ms"], f.n - up["n"]


def switch(rig, near=False):
    where = "a slow host" if near else "this machine"
    p = app(rig, "far" if near else "switch", near=near)
    if near:
        rig.link("near", "slow")
    fresh = [opened(p, p.spare())[0] for _ in range(3)]
    say(f"a chat never opened, on {where}", min(fresh), 1000 if near else 300, ids=("D-16", "6-41", "5-11") if near else ("D-16", "6-41"))
    titles, words = ("Fix the slow clock", "Repaint the hands"), {}
    for t in titles:
        p.go_to(t)
        words[t] = last_line(p)
    took = [opened(p, t, words[t]) for t in titles * 3]
    say(f"a chat seen before, on {where}", part([t[0] for t in took], 0.5), 100, ids=("D-16", "3-43", "6-90", "7-30"))
    say("   in frames", part([t[1] for t in took], 0.5), 3, "fr", ids=("D-16",))
    p.kill()


def far(rig):
    own = rigs.Rig(f"slow{os.getpid()}")
    own.up(owner=os.getpid())
    try:
        switch(own, near=True)
    finally:
        own.down()


def typing(rig):
    p = app(rig, "typing")
    for title in ("Nothing said yet", "Ten thousand turns", "Forty columns, three hundred rows"):
        p.go_to(title)
        p.press(p.box)
        p.settle(0.3, 8)
        lag, cost = [], []
        for _ in range(3):
            w = p.watch()
            n = len(p.did)
            for c in "the quick brown fox jumps over it":
                p.type(c, 0.045)
            p.rest(0.15)
            fs = w.stop().frames
            for d in p.did[n:]:
                if d["did"] == "post 8":
                    f = next((f for f in fs if f.n > d["n"]), None)
                    if f:
                        lag.append(f.ms - d["ms"])
            cost += [f.us / 1000 for f in fs[1:] if not f.same]
            p.key("cmd+a")
            p.key("backspace")
        say(f"a key to its frame, {title!r}", part(lag, 0.5), 16, ids=("D-15", "6-11"))
        say("   what such a frame costs", part(cost, 0.5), FRAME, ids=("D-15",))
    p.kill()


def scroll(rig):
    p = app(rig, "scroll")
    for title in ("Fix the slow clock", "Ten thousand turns", "Messages taller than the window", "Forty columns, three hundred rows", "The lamp in every language", "Three hundred pictures", "One of every tool"):
        p.go_to(title)
        w = p.watch()
        for dy in (-2500, -2500, 2000):
            p.fling(p.pane, dy)
            p.rest(0.2)
        c = costs(w)
        say(f"scrolling {title!r}, half its frames", part(c, 0.5), FRAME, ids=("D-17",))
        say("   95 of 100", part(c, 0.95), 16, ids=("6-42",))
        say("   the slowest", max(c, default=0), 50, ids=("6-42",))
    w = p.watch()
    for dy in (900, -900, 900, -900):
        p.scroll(p.side, dy)
        p.rest(0.1)
    say("scrolling the list of chats, half its frames", part(costs(w), 0.5), FRAME)
    p.kill()


def page(rig):
    """A Bot's memory as long as one gets: scrolled as it is, all of it new, and with a change in every line."""
    from checks.memory import memory as opened_memory
    from heavy import prose
    import random
    r = random.Random(5)
    line = lambda: " ".join(prose(r, r.randrange(4, 26)) + r.choice(["", " `tools/lamp.py --all`", " **By dusk.**", " [People](People.md)", " Recieved by Tuvalkeeper at the harbur."]) for _ in range(r.randrange(1, 6)))
    lines = ["# Juniper", "", "I look after the lamps.", ""] + [x for i in range(100) for x in ([f"## Part {i // 18 + 1}", ""] if i % 18 == 0 else []) + ["- " + line()]]
    text = "\n".join(lines) + "\n"
    if os.environ.get("SPEED_PAGE"):         # (a page of one's own, only on this machine)
        text = "# Juniper\n\nI look after the lamps.\n\n" + pathlib.Path(os.environ["SPEED_PAGE"]).read_text()
    docs = rig.root / "data/baude/server/bots/Juniper/docs"
    home, marks = docs / "Home.md", docs.parent / "docs.seen.json"
    was = {f: f.read_text() for f in (home, docs.parent / "memory.seen.md", marks)}
    top = "# Juniper\n\nI look after the lamps.\n\n"
    links = "- [Fresh](Fresh.md)\n- [Mended](Mended.md)\n\n"
    try:
        for f in (home, docs.parent / "memory.seen.md"):
            f.write_text(text.replace(top, top + links))
        for name in ("Fresh", "Mended"):
            (docs / f"{name}.md").write_text(text.replace("Juniper", name))
        marks.write_text(json.dumps({**json.loads(was[marks]), "Fresh.md": "# Fresh\n", "Mended.md": re.sub(r" the ", " a ", text.replace("Juniper", "Mended"))}))
        p = app(rig, "page")
        panel = opened_memory(p)
        for what, link in (("as it is", ""), ("all of it new", "Fresh"), ("a change in every line", "Mended")):
            if link:
                p.scroll(panel, -100000)
                p.rest(0.3)
                if link == "Mended":
                    p.key("cmd+[")
                p.press(p.need(link, kind="text", inside=panel))
                p.until(lambda f: f.has("Fresh" if link == "Fresh" else "Mended", panel) and f.has("Accept"), link, 5)
                p.settle(0.3, 4)
            w = p.watch()
            for dy in (2500, 2500, -2000):
                p.fling(panel, dy)
                p.rest(0.2)
            c = costs(w)
            expect(len(c) > 150, f"three flings on the page {what} drew {len(c)} frames: it stuck")
            say(f"scrolling a memory of {len(text) // 1000} KB, {what}: half its frames", part(c, 0.5), FRAME, ids=("D-40",))
            say("   95 of 100", part(c, 0.95), 16, ids=("D-40",))
            say("   the slowest", max(c, default=0), 50, ids=("D-40",))
        p.kill()
    finally:
        for f, x in was.items():
            f.write_text(x)
        for name in ("Fresh", "Mended"):
            (docs / f"{name}.md").unlink(missing_ok=True)


def streaming(rig):
    p = app(rig, "streaming")
    p.mine()
    p.say("FAST 1500")
    p.until(p.is_working, "working")
    p.rest(1)
    w = p.watch()
    p.rest(3)
    c = costs(w)
    say("a frame while an answer streams, half of them", part(c, 0.5), FRAME)
    say("   the slowest", max(c, default=0), 33)
    p.press(p.box)
    w = p.watch()
    p.type("written meanwhile", 0.03)
    p.rest(0.2)
    say("   typing meanwhile, 95 of 100", part(costs(w), 0.95), 16, ids=("6-11",))
    p.key("esc")
    p.kill()


def growing(rig):
    """What a piece of news costs on the end of a long answer: the same as on a short one's, by count, so a slow Mac changes nothing."""
    p = app(rig, "growing")
    there = lambda f, k: [x for x in f.raw[k] if x[0] > p.edge + 14]          # (not the list, with a chat more at work each time, nor the dots under the box)
    def below(f, k):          # (what's above the question is another in each chat)
        top = max((x[1] for x in there(f, "text") if x[-1].startswith("GROW") and x[1] > 60), default=0)
        return [x for x in there(f, k) if x[1] >= top]
    for kind in ("text", "list", "code", "table"):
        got = []
        for n in (1000, 5000, 20000):
            p.mine()
            p.say(f"GROW{kind.upper()} {n}")
            p.until(p.is_working, "working")
            w = p.watch()
            while kind == "code" and p.is_working():          # (a block of code is 400 tall at most and scrolls in itself: its end has to be gone to)
                p.scroll((p.edge + 300, 450), 100000)
                p.rest(0.2)
            p.until(lambda f: not p.is_working(f), "done", 60)
            fs = w.stop().frames
            news = [b for a, b in zip(fs, fs[1:]) if below(a, "text") != below(b, "text") and not b.find("5-hour limit")][:-3][-60:]          # (all of the length at first, and the last say it's done; a notice lies over it)
            expect(len(news) > 30, f"{kind}, {n} words: {len(news)} frames as it grew")
            got.append([part([x(f) for f in news], 0.5) for x in (lambda f: f.drew[0], lambda f: len(below(f, "fill")), lambda f: len(below(f, "text")), lambda f: f.drew[4] / 1024)])
            print("    {}, {} words: {} frames with more of it; in the middle one {:g} parts made anew, {:g} boxes, {:g} texts under the question, {:.1f} KB for the graphics card".format(kind, n, len(news), *got[-1]), flush=True)
        for k, what in enumerate(("parts made anew", "boxes", "texts", "bytes for the card")):
            say(f"{kind}, {what} for a piece, the longer by 1,000 words", max(got[1][k], got[2][k]) / max(got[0][k], 1), 1.2, "x")          # (code past 100,000 bytes isn't coloured, so 20,000 words of it are fewer texts)
    p.kill()


def busy(p, s):
    """Its processor time over so many seconds, in percent, and the frames it drew."""
    def spent():
        m, _, sec = subprocess.run(["/bin/ps", "-o", "cputime=", "-p", str(p.p.pid)], capture_output=True, text=True).stdout.strip().rpartition(":")
        return int(m.split(":")[-1] or 0) * 60 + float(sec)
    n = p.drawn_so_far(mute=s + 1)
    a, t = spent(), time.time()
    time.sleep(s)
    b, t = spent(), time.time() - t
    return (b - a) / t * 100, (p.drawn_so_far() - n) / t * s


def idle(rig):
    p = app(rig, "idle")
    p.go_to("Fix the slow clock")
    p.move((p.edge + 300, 20))
    p.rest(3)
    least = min((busy(p, 3) for _ in range(3)), key=lambda x: x[0])
    say("idle, a finished chat open: processor", least[0], 1, "%", ids=("6-137",))
    say("   frames drawn in 3 s (its list has chats at work)", least[1], 50, "fr", ids=("6-137",))
    p.go_to("Working away")
    say("a chat at work open: processor", min(busy(p, 3)[0] for _ in range(2)), 3.5, "%", ids=("6-137",))
    p.kill()


def footprint(p):
    """MB, as Activity Monitor counts it."""
    out = subprocess.run(["/usr/bin/footprint", "-p", str(p.p.pid)], capture_output=True, text=True).stdout if rigs.MAC else ""
    m = re.search(r"Footprint: ([\d.]+) (KB|MB|GB)", out)
    if m:
        return float(m[1]) * {"KB": 1 / 1024, "MB": 1, "GB": 1024}[m[2]]
    return int(subprocess.run(["/bin/ps", "-o", "rss=", "-p", str(p.p.pid)], capture_output=True, text=True).stdout) / 1024


def memory(rig):
    """An hour's use, fast: the same round over and over; it settles after the first."""
    p = app(rig, "memory")
    say("memory, just started", footprint(p), 215, "MB")
    chats = ["Fix the slow clock", "Three hundred pictures", "Ten thousand turns", "Messages taller than the window", "The lamp in every language", "One of every tool", "Forty columns, three hundred rows", "Who said what"]
    at = []
    for _ in range(4):
        for t in chats:
            p.go(t)
            p.rest(0.15)
            p.scroll((p.edge + 200, 300), -4000)
            p.rest(0.1)
            p.type("half a thought")
            p.key("cmd+a")
            p.key("backspace")
        for k in ("cmd+k", "cmd+,", "cmd+.", "f9", "f9"):
            p.key(k)
            p.rest(0.05)
            p.key("esc")
        p.go("Nothing said yet")
        p.rest(0.5)
        at.append(footprint(p))
    say("memory after a round of the heaviest chats", at[0], 280, "MB", ids=("D-52",))
    say("   grown by three more rounds", at[-1] - at[0], 50, "MB", ids=("D-52", "2-57", "6-91"))
    p.kill()


ALL = {"start": start, "switch": switch, "far": far, "typing": typing, "scroll": scroll, "page": page, "streaming": streaming, "growing": growing, "idle": idle, "memory": memory}


def main(argv):
    if "--one" in argv:
        name = argv[1]
        try:
            ALL[name](rigs.Rig(argv[2]))
        except (checks.Wrong, checks.NotBuilt) as e:
            ROWS.append((name, 0, 0, "", False, ()))
            print(f"X {name}: {str(e)[:300]}")
            if NOW and NOW[0].p and not NOW[0].over():
                print(f"  {NOW[0].shot(f'speed-{name}.png')}")
        finally:
            if NOW and NOW[0].p:
                NOW[0].kill()
        print("\n" + json.dumps(ROWS))
        return 0
    rigs.tidy()
    rigs.turn("speed.py " + " ".join(argv))
    r = rigs.Rig(f"speed{os.getpid()}")
    r.up(owner=os.getpid())
    rows = []
    try:
        with futures.ThreadPoolExecutor(3) as pool:
            for out in pool.map(lambda name: subprocess.run([sys.executable, "-I", __file__, "--one", name, r.name], capture_output=True, text=True), argv or ALL):
                *said, last = out.stdout.strip("\n").split("\n") if out.stdout.strip() else [""]
                print("\n".join(l for l in said if l), flush=True)
                try:
                    rows += json.loads(last)
                except ValueError:
                    rows.append((argv, 0, 0, "", False, ()))
                    print("X " + (last + out.stderr)[-500:])
    finally:
        r.down()
    day.record([{"check": "speed: " + str(what).strip(), "ids": list(ids), "way": "app", "result": "not measured" if ok is None else "passed" if ok else "failed", "why": f"{value:.1f} {unit}, at most {limit:g}"} for what, value, limit, unit, ok, ids in rows])
    over, unmeasured = [r for r in rows if r[4] is False], [r for r in rows if r[4] is None]
    print(f"\n{len(rows) - len(over) - len(unmeasured)} within their limits, {len(over)} over" + (f", {len(unmeasured)} not measured: the Mac is saving power" if unmeasured else ""))
    return 1 if over else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
