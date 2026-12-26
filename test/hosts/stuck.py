"""A disk that's stuck: the host still answers (ours alone; what it writes goes by a thread of its own)."""
import os, time

import host
from hosts.codex import _begun, _ends
from hosts.feedback import _with_gh


def _took(c, **m):
    began = time.time()
    got = c.ask(m)
    return (time.time() - began) * 1000, got


def written(t):
    "a file that takes no writing holds up what's promised of it, and nothing else"
    ids = _begun(t, prompt="Hello there")
    _ends(t, "its first turn")
    x, c, s = t.sides[1], t.conns[1], ids[1]
    # (a pipe nobody reads: to open it for writing waits)
    kept = x.data / f"transcripts/{s}.jsonl"
    kept.rename(kept.with_suffix(".before"))
    os.mkfifo(kept)
    fd = None
    try:
        n = c.send({"op": "input", "session": s, "msg": {"type": "user", "message": {"role": "user", "content": "Buy milk"}}})
        time.sleep(0.3)
        other = host.Conn(x)
        slow = max(_took(other, op="hello")[0] for _ in range(40) if not time.sleep(0.03))
        if slow >= 50:
            t.bad.append(f"hello took {slow:.0f} ms while a file was stuck")
        # (what's promised to be kept isn't said to be, and what's behind it on its own connection passes it)
        ms, got = _took(c, op="hello")
        if got.get("op") != "hello" or ms > 1000:
            t.bad.append(f"hello behind it: {got.get('op')} after {ms:.0f} ms")
        if any(m.get("req") == n for m in c.told(0.2)):
            t.bad.append("said to be taken before it was kept")
        named = other.send({"op": "rename", "session": t.id("clock"), "title": "New"})
        if any(m.get("req") == named for m in other.told(0.6)):
            t.bad.append("said to be renamed before it was kept")
    finally:
        fd = os.open(kept, os.O_RDWR | os.O_NONBLOCK)
    try:
        end, read, answered = time.time() + 15, b"", False
        while time.time() < end and not (answered and b"Buy milk" in read):
            answered = any(m.get("req") == n and m.get("op") == "accepted" for m in c.told(0.2)) or answered
            try:
                read += os.read(fd, 1 << 16)
            except BlockingIOError:
                pass
        if not answered or b"Buy milk" not in read:
            t.bad.append(f"once it could be written: answered {answered}, kept {read[:300]!r}")
    finally:
        # (a whole file again, or its host couldn't leave)
        kept.with_suffix(".before").rename(kept)
        os.close(fd)


def read(t):
    "a file that gives nothing holds up who asked for it, and nobody else"
    x = t.sides[1]
    s, bot = t.id("clock"), t.id("fern")
    got = t.conns[1].ask({"op": "bot", "session": bot, "bot": {"name": "Ada"}})
    if got.get("op") != "bot_set":
        raise ValueError(f"no Bot made: {got}")
    folder = next((x.data / "bots").glob("Ada*"))
    waited, stuck = 0, []
    for path, m in ((next(x.root.rglob(f"{s}.jsonl")), {"op": "attach", "session": s}), (folder / "docs/Home.md", {"op": "bot_docs", "session": bot, "action": "read", "path": "Home.md"}),
                    (folder / "memory.seen.md", {"op": "memory", "session": bot})):
        before = path.with_name(path.name + ".before")
        path.rename(before)
        os.mkfifo(path)
        try:
            asks, other = host.Conn(x), host.Conn(x)
            n = asks.send(m)
            time.sleep(0.3)
            slow = max(_took(other, op="hello")[0] for _ in range(30) if not time.sleep(0.03))
            if slow >= 50:
                t.bad.append(f"hello took {slow:.0f} ms while {path.name} was stuck")
            held = not any(m.get("req") == n for m in asks.told(0.2))
            waited += held
            stuck.append((m["op"], held))
        finally:
            # (whoever reads it gets nothing, and it's a whole file again)
            os.close(os.open(path, os.O_RDWR | os.O_NONBLOCK))
            path.unlink()
            before.rename(path)
    if not waited:
        t.bad.append(f"nothing waited for its file, so nothing's shown: {stuck}")


def begun(t):
    "a program that can't begin for a file that hangs holds up nobody, nor another's start; one stopped meanwhile never runs on"
    _with_gh(t)
    x, c = t.sides[1], t.conns[1]
    item = next(i for i in c.ask({"op": "fixes", "what": "list"})["items"] if i["number"] == 11)
    log = x.root / "data/baude/fixes/11/log"
    log.parent.mkdir(parents=True, exist_ok=True)
    # (a round's own lines go to its log, opened as it's started: a pipe nobody reads holds that)
    os.mkfifo(log)
    try:
        asks, other = host.Conn(x), host.Conn(x)
        got = asks.ask({"op": "fixes", "what": "reply", "item": item, "text": "And the lamp"})
        time.sleep(0.5)
        slow = max(_took(other, op="hello")[0] for _ in range(40) if not time.sleep(0.03))
        if slow >= 50:
            t.bad.append(f"hello took {slow:.0f} ms while a start was stuck")
        went = other.ask({"op": "start", "cwd": x.env["HOME"], "attach": True, "prompt": "Hello there"})
        s = (went.get("session") or {}).get("id")
        end, said = time.time() + 15, []
        while time.time() < end and not any(m.get("msg", {}).get("type") == "result" for m in said):
            said += other.told(0.2)
        if not any(m.get("msg", {}).get("type") == "result" for m in said):
            t.bad.append(f"another chat couldn't begin meanwhile: {went}")
    finally:
        fd = os.open(log, os.O_RDWR | os.O_NONBLOCK)
    time.sleep(1)
    try:
        wrote = os.read(fd, 1 << 16)
    except BlockingIOError:
        wrote = b""
    os.close(fd)
    began = (log.parent / "fix.json").exists()
    if not wrote and not began:
        t.bad.append(f"it never began, so nothing's shown: {got}")
