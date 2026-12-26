#!/usr/bin/env python3
"""What the app does for each thing a person does, by count, with what someone who uses it all day has (rig.py's `crowd`: 1,500 chats, a transcript
of 50 MB, one of 5,000 messages, 60 asks, three answers coming at once).

    python3 -I test/weigh.py                 all of it
    python3 -I test/weigh.py typing idle     only those: start idle typing scroll switch streaming palette inbox growth

Counted by the processor itself (instructions it carried out for the app) and by the app (frames, parts made anew, bytes for the graphics card), so a
busy Mac, or one that's saving power, changes little: over a limit it fails on any. The app says nothing of its frames meanwhile, which costs more
than drawing them.
"""
import ctypes, os, pathlib, sys, time
HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import rig as rigs
import checks, day
from checks import *

ROWS = []
_libc = ctypes.CDLL(None)


def used(pid):
    """What a program has cost so far: millions of instructions, and MB of memory now."""
    b = (ctypes.c_uint64 * 64)()
    if _libc.proc_pid_rusage(pid, 4, ctypes.byref(b)):
        raise Wrong(f"nothing known of {pid}")
    # (rusage_info_v4 of sys/resource.h: 16 bytes of name, then its numbers from 0: ri_instructions is 29, ri_phys_footprint 7)
    return b[2 + 29] / 1e6, b[2 + 7] / 1048576


def app(rig, name, **more):
    p = checks.hand(checks.Desktop)(rig, name=f"weigh-{name}", **more)
    p.patience = 20
    p.see("Juniper", 30)
    p.settle(0.4, 12)
    return p


def cost(p, do, times=1, after=0.4):
    """What `do` costs, for each of so many times: millions of instructions and frames, without the app saying what it draws."""
    n, (a, _) = p.drawn_so_far(mute=600), used(p.p.pid)
    do()
    p.rest(after)
    m, (b, _) = p.drawn_so_far(), used(p.p.pid)
    p.verb("mute 0")
    return (b - a) / times, (m - n) / times


def least(p, do, times=1, after=0.4, rounds=3):
    """The least of three rounds of it: what else goes on (a chat's news, a list come late) only ever adds."""
    return min(cost(p, do, times, after) for _ in range(rounds))


def say(what, value, limit, unit="M", frames=None):
    ok = value <= limit
    ROWS.append((what.strip(), ok, f"{value:.2f} {unit}, at most {limit:g}"))
    print(f"{'  ' if ok else 'X '}{what:64} {value:9.2f} {unit:3} (at most {limit:g})" + ("" if frames is None else f"  {frames:6.1f} frames"), flush=True)


def start(rig):
    """From nothing to the list and the last chat drawn, all its news taken in."""
    p = app(rig, "start")
    p.go_to("Nothing said yet")
    p.rest(1)
    p.quit()
    p.start()
    p.see("Juniper", 30)
    p.settle(0.5, 12)
    n, mb = used(p.p.pid)
    say("the start, 1,500 chats listed", n, 1600)
    say("   memory then", mb, 240, "MB")
    p.kill()


def idle(rig):
    p = app(rig, "idle")
    p.go_to("Nothing said yet")
    p.move((p.edge + 300, 20))
    p.rest(2)
    n, f = least(p, lambda: p.rest(2.5), 2.5, 0)
    say("a second of nothing done, three chats at work in the list", n, 34, frames=f)
    p.kill()


def typing(rig):
    p = app(rig, "typing")
    for chat, limit in (("Nothing said yet", 29), ("Five thousand messages", 30), ("Fifty megabytes of it", 30)):
        p.go_to(chat)
        p.settle(0.4, 12)
        p.press(p.box)
        p.settle(0.3, 8)
        n, f = least(p, lambda: [p.type(c, 0.06) for c in "the quick "], 10)
        say(f"a key typed: {chat}", n, limit, frames=f)
        p.key("cmd+a")
        p.key("backspace")
        p.rest(0.3)
    p.kill()


def scroll(rig):
    p = app(rig, "scroll")
    for chat in ("Five thousand messages", "Fifty megabytes of it"):
        p.go_to(chat)
        p.settle(0.4, 12)
        n, f = least(p, lambda: [(p.scroll(p.pane, -60), p.rest(0.05)) for _ in range(10)], 10)
        say(f"a notch of the wheel: {chat}", n, 76, frames=f)
    n, f = least(p, lambda: [(p.scroll(p.side, 60), p.rest(0.05)) for _ in range(10)], 10)
    say("a notch of the wheel: the list of chats", n, 36, frames=f)
    p.kill()


def switch(rig):
    """Between the two heaviest, both read before."""
    p = app(rig, "switch")
    two = ("Fifty megabytes of it", "Five thousand messages")
    for t in two:
        p.go_to(t)
        p.settle(0.4, 12)
    def there(t):
        seen = p.row(t).seen
        return seen.cx, seen.cy
    at = [there(t) for t in two]
    n, f = least(p, lambda: [(p.press(x), p.rest(0.3)) for x in at], 2)
    say("another chat picked, both of them heavy", n, 210, frames=f)
    p.kill()


def palette(rig):
    p = app(rig, "palette")
    p.go_to("Nothing said yet")
    p.rest(0.5)
    n, f = least(p, lambda: [(p.key("cmd+k"), p.rest(0.3), p.key("esc"), p.rest(0.2)) for _ in range(2)], 2)
    say("⌘K opened and shut", n, 270, frames=f)
    p.key("cmd+k")
    p.rest(0.5)
    n, f = cost(p, lambda: [p.type(c, 0.1) for c in "lamp shop"], 9)
    say("a letter typed in it", n, 50, frames=f)
    p.kill()


def streaming(rig):
    """Three answers at once, one of them in sight."""
    p = app(rig, "streaming")
    for t in ("Repaint the hands", "Count the shelves", "Hi"):
        p.go_to(t)
        p.press(p.box)
        p.type("FAST 30000")
        p.key("cmd+enter")
        p.rest(0.3)
    p.rest(1)
    n, f = least(p, lambda: p.rest(1.5), 1.5, 0)
    say("a second of three answers coming", n, 260, frames=f)
    p.press(p.box)
    n, f = cost(p, lambda: [p.type(c, 0.06) for c in "said meanwhile"], 14, 0)
    say("   a key typed meanwhile, all told", n, 40, frames=f)
    p.key("cmd+a")
    p.key("backspace")
    for t in ("Repaint the hands", "Count the shelves", "Hi"):
        p.go_to(t)
        p.press(p.box)
        p.key("esc")
        p.rest(0.3)
        expect(not p.is_working(p.now), f"{t} goes on")
    p.kill()


def inbox(rig):
    p = app(rig, "inbox")
    p.press("Inbox")
    p.settle(0.4, 12)
    n, f = least(p, lambda: [(p.scroll((p.edge + 150, 400), 50), p.rest(0.05)) for _ in range(10)], 10)
    say("a notch of the wheel in the Inbox, 60 asks", n, 27, frames=f)
    p.kill()


def growth(rig):
    """An hour's use, fast: what a round of the same keeps after the first."""
    p = app(rig, "growth")
    at = []
    for _ in range(4):
        for t in ("Fifty megabytes of it", "Five thousand messages", "Three hundred pictures", "Ten thousand turns"):
            p.go(t)
            p.rest(0.2)
            p.scroll(p.pane, -4000)
            p.rest(0.1)
        for k in ("cmd+k", "cmd+,"):
            p.key(k)
            p.rest(0.1)
            p.key("esc")
        p.go("Nothing said yet")
        p.rest(0.5)
        at.append(used(p.p.pid)[1])
    say("memory after a round of the heaviest chats", at[0], 330, "MB")
    say("   grown by three more rounds", at[-1] - at[0], 40, "MB")
    p.kill()


ALL = {"start": start, "idle": idle, "typing": typing, "scroll": scroll, "switch": switch, "palette": palette, "inbox": inbox, "growth": growth, "streaming": streaming}


def main(argv):
    names = argv or list(ALL)
    rigs.tidy()
    rigs.turn("weigh.py " + " ".join(argv))
    # (WEIGH_RIG: one that's up already, to count again and again while something's mended)
    kept = os.environ.get("WEIGH_RIG", "")
    r = rigs.Rig(kept or f"weigh{os.getpid()}")
    if not kept:
        r.up(server=False, crowd=True, owner=os.getpid())
    try:
        for name in names:
            try:
                ALL[name](r)
            except (Wrong, checks.NotBuilt) as e:
                ROWS.append((name, False, str(e)[:200]))
                print(f"X {name}: {str(e)[:300]}", flush=True)
    finally:
        if not kept:
            r.down()
    day.record([{"check": "weigh: " + what, "ids": [], "way": "app", "result": "passed" if ok else "failed", "why": why} for what, ok, why in ROWS])
    over = [x for x in ROWS if not x[1]]
    print(f"\n{len(ROWS) - len(over)} within their limits, {len(over)} over")
    return 1 if over else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
