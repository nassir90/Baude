#!/usr/bin/env python3
"""Today's host stopped and ours started on the same folder, and back: nothing lost, nothing either can't read.

    python3 -I test/switch.py              # every part
    python3 -I test/switch.py back killed  # some

One made-up folder, first the Rust host's (rig.py's template, which that host made: hundreds of chats, asks, tasks, docs, accounts),
filled up with what `fill` does by its wire. What a host says of it is asked for op by op (`said`); every file is read too.
Each part says what it looks for. BAUDE_DAEMON and BAUDE_RUST name the programs, as in host.py.
"""
import contextlib, json, os, pathlib, re, shutil, signal, subprocess, sys, time

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import host, rig
from hosts.chats import _ended

MESSAGE = "5eed0000-0000-4000-8000-00000000000%d"
SAM = "44444444-4444-4444-8444-444444444444"
# What's of the moment a host was asked, not of what's kept.
MOMENT = {"req", "state", "disk", "pid", "uptime", "cpu", "rss", "memory", "free", "took", "elapsed", "heads", "load", "server_time", "now", "battery", "idle"}
# Said by one of the two alone, or told by looking at the machine: test/hosts/ has each, and why.
APART = {"hello": {"server." + f for f in ("version", "models", "checkout", "behind", "health", "tool_names", "update", "commit", "made", "init", "providers", "telemetry", "front", "usage_alerts", "mesh", "edits", "version", "operator", "can", "agent_pages")},
         # (each host's own way of saying who may what: operators' and the one from before)
         "access": {""}}
# In answers of ours alone, since operators (docs/operators-design.md).
OURS_ALONE = {"for_operator", "operators", "operator", "rate", "shares", "can", "profile", "policy", "sandbox", "only", "takes_files", "asks_of"}
PIXEL = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="


def plain(v):
    """An answer without what's of the moment."""
    if isinstance(v, dict):
        return {k: plain(x) for k, x in v.items() if k not in MOMENT}
    return [plain(x) for x in v] if isinstance(v, list) else v


def settled(c):
    """Waits till the host has read its chats' transcripts: twice the same."""
    was, end = None, time.time() + 90
    while time.time() < end:
        now = [(x["id"], x.get("transcript"), x.get("size"), x.get("prompts"), x.get("title")) for x in c.ask({"op": "subscribe", "archived": True}).get("sessions", [])]
        if now == was and any(x[1] for x in now):
            return
        was = now
        c.told(1)
    raise AssertionError("its chats weren't read in 90 s")


def wave(c, asks):
    """Many asked at once, forty on their way at most: their answers, in order."""
    out = {}
    for i in range(0, len(asks), 40):
        those = {c.send(a): a for a in asks[i:i + 40]}
        end = time.time() + 60
        while those:
            line = c.f.readline() if time.time() < end else b""
            if not line:
                raise AssertionError(f"no answer to {list(those.values())[:2]}")
            got = json.loads(line)
            if (a := those.pop(got.get("req"), None)) is not None:
                out[" ".join(str(v) for v in a.values())] = plain(got)
    return out


def said(c):
    """All a host says of what it keeps: {what was asked: its answer}."""
    began = time.time()
    settled(c)
    print(f"  read in {time.time() - began:.0f} s", file=sys.stderr)
    now = lambda op, **more: {"op": op, **more}
    out = wave(c, [now("hello", client="test", version=1), now("subscribe", archived=True), now("inbox"),
                   *(now(op) for op in ("notes", "edits", "themes", "mcp_servers", "access")),
                   *(now(op, what="list") for op in ("accounts", "deciders", "fixes")), now("telemetry_read", **{"from": 0, "what": ["usage"]})])
    chats = out["subscribe True"]["sessions"]
    out["subscribe True"]["sessions"] = {x["id"]: x for x in chats}
    bots = [x["id"] for x in chats if x.get("bot")]
    out |= wave(c, [now(op, session=x["id"]) for x in chats for op in ("attach", "bookmarks", "senders", "chat_size", "subagents")])
    for x in chats:
        c.send(now("detach", session=x["id"]))  # (never answered)
    out |= wave(c, [now("transcript", session=x["id"], offset=0, limit=3000) for x in chats])
    out |= wave(c, [now(op, session=b) for b in bots for op in ("bot_picture", "tasks", "memory")] + [now("bot_docs", session=b, action="list") for b in [*bots, "shared"]])
    more = []
    for b in [*bots, "shared"]:
        for d in out[f"bot_docs {b} list"].get("entries") or []:
            if not d["directory"]:
                more.append(now("bot_docs", session=b, action="read", path=d["path"]))
        for t in (out.get(f"tasks {b}") or {}).get("tasks") or []:
            more.append(now("task", session=b, id=t["id"], script=True))
            more += [now("task_run", session=b, run=r["id"]) for r in t.get("runs") or []]
    for a in out["inbox"].get("asks") or []:
        more += [now("inbox_picture", ask=a["id"], version=v["n"], name=p["name"]) for v in a.get("versions") or [] for p in v.get("pictures") or []]
    return out | wave(c, more)


def files(root):
    """Every file either host keeps, by its path: JSON read."""
    out = {}
    for top in ("data/baude", "config", "state", "claude"):
        for p in sorted((root / top).rglob("*")):
            at = str(p.relative_to(root))
            if not p.is_file() or p.is_symlink() or p.suffix in (".log", ".lock", ".tmp", ".sock") or "/.git/" in at or p.name.endswith(("-wal", "-shm")):
                continue
            b = p.read_bytes()
            try:
                out[at] = json.loads(b)
            except ValueError:
                out[at] = b.decode(errors="replace")
    return out


def near(x, y):
    """The same moment, as two programs read a file's or write a fraction."""
    return isinstance(x, float) and isinstance(y, (int, float)) and abs(x - y) < 1e-5


def lines(what, a, b, one, two, but=()):
    """Where they part, in words, one for each place."""
    seen = {}
    for k in [*a, *(k for k in b if k not in a)]:
        op = k.split(" ")[0]
        for at, x, y in host.differs(a.get(k, host.NONE), b.get(k, host.NONE)):
            if near(x, y) or at.rpartition(".")[2] in OURS_ALONE and host.NONE in (x, y):
                continue
            where = re.sub(r"\[\d+\]", "[]", host.UUID.sub("ID", f"{op}: {at}" if at else op))
            if any(where.startswith(n) for n in (*but, *(f"{op}: {n}" for n in APART.get(op, ())))):
                continue
            seen.setdefault(where, []).append((k, x, y))
    return [f"{what}: {w}: {one} {host.shorts(x, y)[0]}, {two} {host.shorts(x, y)[1]} ({k[:70]}{f', and {len(those) - 1} more' if len(those) > 1 else ''})"
            for w, those in seen.items() for k, x, y in those[:1]]


def fill(c, root, ids):
    """What the template hasn't, done by today's host."""
    bad = []

    def do(op, **more):
        return globals()["do"](bad, c, op, **more)
    s, b = ids["clock"], ids["juniper"]
    do("rename", session=ids["moss"], title="Moss, named by hand")
    do("archive", session=ids["bulbs"])
    do("nest", session=ids["moss"], under=s)
    do("draft_save", session=ids["fern"], text="Half a thought, kept", epoch=0)
    do("queue", session=ids["fern"], paused=True, add=[{"id": MESSAGE % 1, "text": "Waiting its turn", "content": "Waiting its turn"}])
    do("bookmark_add", session=b, quote="Two barrels by the wall", note="Order more", title="Oil", source_label="Clock", source_link=f"chat:{s}")
    do("access_set", capability="shell", rule={"who": "nobody"})
    do("access_set", groups={"mine": [SAM]})
    do("access_set", capability="manage_write", rule={"who": "chosen", "members": ["group:mine"]})
    do("access_set", session=s, capability="manage_read", rule={"who": "chosen", "members": [SAM]})
    do("deciders", what="add", name="Spam / Not spam?", url="http://127.0.0.1:9/v1/systemone")
    do("endpoint_add", id="two", url="http://127.0.0.1:9/v1", name="Two", key="made-up-key", window=64000)
    do("theme_save", name="Harbour", css=":root { --blue: #123456 }", tokens={"color": {}})
    do("bot_docs", session="shared", action="write", path="Tides.md", text="High at six.\n")
    return bad


def begin(template, info):
    """The Rust host on a folder of its own, filled."""
    side = host.Side("Rust", host.RUST, template, info)
    settled(side.first)
    bad = fill(side.first, side.root, host.IDS)
    side.first.told(2)
    return side, bad


# Told by neither after a start till it's looked (usage alerts, the edits' stamp), or held by neither once an agent's gone
# (what its chat always allows); a build with no themes beside it lists none of the three that come with a host.
LATER = ("subscribe: server.", "subscribe: sessions.ID.always_allow", "attach: session.always_allow", "themes: themes", "data/baude/themes/.bundled/")
# What a host writes of its own run, each time it runs.
# (sdk-HASH: what ours gives its tasks' scripts, a folder by its content; the Rust host has it in its program's own)
RUNS = (*LATER, "data/baude/server/sdk-", "data/baude/server/telemetry/", "data/baude/server/usage_seen.json", "data/baude/server/access-before-operators.json", "data/baude/server/access.json: grants")


def at(side, exe):
    """That program on the folder now (nobody is), and what it has to say of it."""
    side.end()
    side.exe, side.name = exe, "Rust" if exe == host.RUST else "ours"
    side.start()
    return side.first


def do(bad, c, op, **more):
    got = c.ask({"op": op, **more})
    if op == "bookmark_add" and c.side.name == "Rust" and got.get("error") is not None:
        # (0.1.247 keeps a Bot's docs by two gits at once now and then, and one finds the other's lock)
        time.sleep(1)
        got = c.ask({"op": op, **more})
    if got.get("op") in ("error", "failed", "(no answer)", "(closed)") or got.get("error"):
        bad.append(f"{c.side.name}: {op} {json.dumps(more)[:80]}: {json.dumps(got)[:300]}")
    return got


def turn(c, s, words, n):
    """Said to a chat, and its turn waited for."""
    c.ask({"op": "attach", "session": s, "live": True})
    c.ask({"op": "input", "session": s, "msg": {"type": "user", "uuid": MESSAGE % n, "message": {"role": "user", "content": words}}})
    _ended(c, 1)


def copied(root, to):
    subprocess.run(["/bin/cp", *(["-Rpc"] if rig.MAC else ["-a", "--reflink=auto"]), str(root), str(to)], check=True)


def same(side, ids):
    "ours says of the folder what the Rust host said, changes nothing it can't read, and the Rust host says the same after"
    rust = said(side.first)
    side.end()
    before = files(side.root)
    ours = said(at(side, host.OURS))
    side.end()
    after = files(side.root)
    again = said(at(side, host.RUST))
    del APART["access"]
    try:
        return [*lines("ours on its folder", rust, ours, "Rust", "ours", but=[*LATER, "access"]), *lines("files", before, after, "before", "after ours", but=RUNS), *lines("back", rust, again, "Rust", "Rust after ours", but=LATER)]
    finally:
        APART["access"] = {""}


def used(c, ids, n):
    """A day's work done in a host: what went wrong."""
    bad = []
    s, b = ids["clock"], ids["juniper"]
    turn(c, s, f"What time is it, {n}?", n)
    new = do(bad, c, "start", cwd=str(c.side.root / "home"), prompt=f"A new chat, {n}", title=f"Begun by {c.side.name} {n}")
    _ended(c, 1) if new.get("live") else c.told(3)
    do(bad, c, "rename", session=ids["moss"], title=f"Moss, by {c.side.name}")
    do(bad, c, "archive", session=ids[f"rest-{n + 10}"])
    do(bad, c, "unarchive", session=ids["bulbs"])
    do(bad, c, "nest", session=ids["moss"], under="")
    do(bad, c, "draft_save", session=ids["fern"], text=f"Another thought, {n}", epoch=0)
    do(bad, c, "queue", session=ids["fern"], add=[{"id": MESSAGE % (n + 3), "text": f"Then this, {n}", "content": f"Then this, {n}"}])
    do(bad, c, "bookmark_add", session=b, quote=f"A lamp, {n}", note="Keep", title="Lamps")
    do(bad, c, "bot_docs", session=b, action="write", path=f"New {n}.md", text=f"# New\n\nBy {c.side.name}.\n")
    do(bad, c, "tasks", session=b, set={"id": f"made-{n}", "name": f"Made {n}", "runtime": "shell", "script": "echo done", "triggers": [{"id": "t1", "kind": "schedule", "at": "04:00"}], "paused": True, "notify_failure": True})
    do(bad, c, "run_task", session=b, id=f"made-{n}")
    asks = [a for a in c.ask({"op": "inbox"})["asks"] if a.get("session") in (ids[f"rest-{n}"], ids[f"rest-{n + 4}"])]
    if len(asks) != 2:
        bad.append(f"{c.side.name}: {len(asks)} of the 2 asks to answer are there")
    for a, op, more in zip(asks, ("inbox_press", "inbox_dismiss"), ({"button": 0}, {"quiet": True})):
        do(bad, c, op, ask=a["id"], **more)
    do(bad, c, "accounts", what="add", provider="claude", name=f"Quay {n}", token="sk-ant-oat01-made-up-too-%d" % n)
    first = next((a for a in c.ask({"op": "accounts", "what": "list"})["accounts"] if a["name"] == "Harbour"), None)
    if first:
        do(bad, c, "accounts", what="disable", id=first["id"], on=n % 2 == 1)
    do(bad, c, "endpoint_add", id=f"more-{n}", url="http://127.0.0.1:9/v1", name=f"More {n}", key="made-up-key")
    do(bad, c, "deciders", what="add", name=f"Decider {n}", url="http://127.0.0.1:9/v1/systemone")
    do(bad, c, "theme_save", name=f"Quay {n}", css=":root { --blue: #654321 }", tokens={"color": {}})
    do(bad, c, "always_allow", session=s, add=["Edit"])
    do(bad, c, "delete", session=ids[f"rest-{n + 40}"])
    do(bad, c, "bot", session=ids[f"rest-{n + 30}"], bot={"name": f"Keeper {n}", "picture": PIXEL})
    do(bad, c, "seen", session=s, upto=10 ** 9)
    do(bad, c, "set_cwd", session=ids[f"rest-{n + 12}"], cwd="~")
    do(bad, c, "memory", session=ids["moss"], text=f"Likes shade, {n}.\n")
    do(bad, c, "rotate", session=ids[f"bot-{n}"])
    do(bad, c, "usage_alert_dismiss", key=first["id"] if first else "claude:host", window="five_hour", resets=4070908800)
    c.told(4)
    return bad


def back(side, ids):
    "a day's work in ours is there in the Rust host, a day's in that is there in ours again, and no file's field is lost"
    bad = []
    for n, (exe, other) in enumerate(((host.OURS, host.RUST), (host.RUST, host.OURS)), 1):
        c = at(side, exe)
        one = side.name
        settled(c)
        bad += used(c, ids, n)
        mine = said(c)
        side.end()
        before = files(side.root)
        theirs = said(at(side, other))
        bad += lines(f"after a day in {one}", mine, theirs, one, side.name, but=LATER)
        side.end()
        bad += lines(f"files after a day in {one}", before, files(side.root), one, side.name, but=RUNS)
    return bad


def _killed(side):
    """The host killed as it is, with all it runs."""
    os.killpg(side.p.pid, 9)
    side.p.wait(10)
    pid = pathlib.Path(side.root / "run/host.sock.lock")
    if pid.exists() and (n := pid.read_text().strip()).isdigit():
        with contextlib.suppress(OSError):
            os.kill(int(n), 9)
    time.sleep(1)


def killed(side, ids):
    "one killed in the middle of a turn, with changes just made: the other has it all, and the message once"
    bad = []
    for n, (exe, other) in enumerate(((host.OURS, host.RUST), (host.RUST, host.OURS)), 1):
        c = at(side, exe)
        one = side.name
        settled(c)
        s = ids["clock"]
        c.ask({"op": "attach", "session": s, "live": True})
        c.ask({"op": "input", "session": s, "msg": {"type": "user", "uuid": MESSAGE % n, "message": {"role": "user", "content": f"SLOW 40 and killed {n}"}}})
        c.told(3)
        do(bad, c, "rename", session=ids["moss"], title=f"Named as {one} died")
        do(bad, c, "queue", session=s, add=[{"id": MESSAGE % (n + 3), "text": f"Queued as {one} died", "content": f"Queued as {one} died"}])
        _killed(side)
        before = files(side.root)
        c = at(side, other)
        settled(c)
        got = {x["id"]: x for x in c.ask({"op": "subscribe", "archived": True})["sessions"]}
        if (t := (got.get(ids["moss"]) or {}).get("title")) != f"Named as {one} died":
            bad.append(f"killed {one}: {side.name} calls it {t}")
        missing = [p for p in before if "/sessions/" in p and p.startswith("data/") and p.endswith(".json") and pathlib.Path(p).stem not in got and not before[p].get("listed_only")]
        if missing:
            bad.append(f"killed {one}: {side.name} has not {len(missing)} chats: {missing[:3]}")
        # (taken up again by itself, what waited goes too)
        c.ask({"op": "attach", "session": s, "live": True})
        c.told(12)
        side.end()
        there = "".join(p.read_text() for p in side.root.rglob(f"{s}.jsonl") if "projects" in p.parts)
        kept = json.dumps(files(side.root).get(f"data/baude/server/sessions/{s}.json")) + (json.dumps(files(side.root).get(f"data/baude/server/given/{s}.json")))
        for words in (f"SLOW 40 and killed {n}", f"Queued as {one} died"):
            rows = [r for r in there.splitlines() if words in r and json.loads(r).get("type") == "user"]
            if len(rows) != 1 and words not in kept:
                bad.append(f"killed {one}: in {side.name}, {words!r} is {len(rows)} times in the transcript and not waiting")
    return bad


def _older(root, ids):
    """The folder as older Baudes left theirs: each form the Rust code still takes up."""
    data = root / "data/baude/server"

    def change(p, f):
        d = json.loads(p.read_text())
        f(d)
        p.write_text(json.dumps(d))
    chat = lambda key: data / f"sessions/{ids[key]}.json"
    change(chat("clock"), lambda d: d.update(access={"who": "chosen", "members": [SAM]}, tags=["lamps"], model=None, effort=None))
    change(chat("fern"), lambda d: (d.pop("queue_writers", None), d.update(waits_on=[{"key": "k", "session": ids["moss"], "host": None, "kind": "chat", "text": "Done", "offset": 1, "until": time.time() + 9e5}])))
    change(chat("juniper"), lambda d: d.update(routines=[{"id": "morning", "name": "Morning round", "at": "07:30", "days": [0, 2], "next": 1.0, "prompt": "Look at the lamps", "paused": True}, {"id": "oil", "every": 60, "next": 2.0, "prompt": "Count the oil", "paused": True}]))
    bot = data / "bots/Juniper"
    (bot / "docs/Home.md").unlink()
    (bot / "memory.md").write_text("Likes shade. From an older Baude.\n")
    (data / "access.json").write_text(json.dumps({"rules": {"shell": {"who": "nobody"}, "browser": {"who": "chosen", "members": ["group:mine"]}, "kube": {"who": "nobody"}, "access": {"who": "everybody"}}, "groups": {"mine": [SAM]}}))
    (data / "telemetry").mkdir(exist_ok=True)
    (data / f"telemetry/{time.strftime('%Y-%m-%d')}.jsonl").write_text(json.dumps({"at": time.time() - 60, "app": "baude", "seconds": {"chat": 12.5}, "uses": {"menu.quit": 2}}) + "\n")


def older(side, ids):
    "a folder as older Baudes left it: ours makes of it what the Rust host makes of it"
    side.end()
    _older(side.root, ids)
    kept = side.root.with_name(side.root.name + "-kept")
    copied(side.root, kept)
    got = []
    try:
        for exe in (host.RUST, host.OURS):
            c = at(side, exe)
            answers = said(c)
            side.end()
            got.append((answers, files(side.root)))
            if exe == host.RUST:
                shutil.rmtree(side.root)
                copied(kept, side.root)
        rust_after = said(at(side, host.RUST))
    finally:
        shutil.rmtree(kept, ignore_errors=True)
    # (when each took it up; and what's of no use any more, left till the chat's next written)
    when = [*LATER, "hello: server.notes", "edits: stamp", "memory: mtime", "access"]
    left = [f"data/baude/server/sessions/ID.json: {f}" for f in ("model", "effort", "tags")]
    return [*lines("older", got[0][0], got[1][0], "Rust", "ours", but=when), *lines("older files", got[0][1], got[1][1], "Rust", "ours", but=[*RUNS, *left]), *lines("older, back", got[0][0], rust_after, "Rust", "Rust after ours", but=when)]


def both(side, ids):
    "started while the other runs on the folder, each says so, ends, and leaves the other and every file alone"
    bad = []
    for first, second in ((host.RUST, host.OURS), (host.OURS, host.RUST), (host.OURS, host.OURS)):
        c = at(side, first)
        settled(c)
        c.told(3)
        before = {k: v for k, v in files(side.root).items() if "/telemetry/" not in k}
        inode = (side.root / "run/host.sock").stat().st_ino
        for where, env in (("its socket", {}), ("another socket", {"BAUDE_RUNTIME_DIR": str(side.root / "run2")})):
            (side.root / "run2").mkdir(mode=0o700, exist_ok=True)
            p = subprocess.Popen(list(map(str, rig.boxed(side.root, [second, "serve", "--name", "Second"]))), env=side.env | env, cwd=side.env["HOME"], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, start_new_session=True)
            name = f"{'ours' if second == host.OURS else 'Rust'} on {side.name}'s folder, {where}"
            try:
                words, code = p.communicate(timeout=15)[0], p.returncode
                if not code or "already" not in words:
                    bad.append(f"{name}: ended with {code}, saying {words[-300:]!r}")
            except subprocess.TimeoutExpired:
                os.killpg(p.pid, 9)
                bad.append(f"{name}: still running after 15 s: {p.communicate()[0][-300:]!r}")
        if (side.root / "run/host.sock").stat().st_ino != inode or c.ask({"op": "hello", "client": "test", "version": 1}).get("op") != "hello":
            bad.append(f"{side.name} isn't there as it was")
        bad += lines(f"a second beside {side.name}", before, {k: v for k, v in files(side.root).items() if "/telemetry/" not in k}, "before", "after")
    return bad


def main(args):
    template = rig.template("--small" in args)
    info = json.loads((template / "template.json").read_text())
    host.IDS, host.KNOWN = info["ids"], set()
    parts = [same, back, killed, older, both]
    names = [a for a in args if not a.startswith("--")]
    failed = 0
    for part in [p for p in parts if not names or p.__name__ in names]:
        side, began = None, time.time()
        try:
            side, bad = begin(template, info)
            bad += part(side, info["ids"])
        except Exception as e:
            bad = [f"{type(e).__name__}: {e}"] if not os.environ.get("TRACE") else [__import__("traceback").format_exc()]
        finally:
            if side:
                side.end()
                if not os.environ.get("KEEP"):
                    shutil.rmtree(side.root, ignore_errors=True)
        failed += bool(bad)
        print(f"{'FAIL' if bad else 'ok  '} {part.__name__}: {part.__doc__}  ({time.time() - began:.0f} s)", flush=True)
        for b in bad[:120]:
            print("     " + b)
    return bool(failed)


if __name__ == "__main__":
    rig.sweep()
    rig.alone()
    for n in (signal.SIGTERM, signal.SIGHUP):
        signal.signal(n, lambda n, _: sys.exit(128 + n))
    sys.exit(main(sys.argv[1:]))
