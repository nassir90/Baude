#!/usr/bin/env python3
"""tools/move_host.py on made-up homes: the Rust host installed as its installer does it, moved to ours, back, and cut short at every step.

    python3 -I test/move.py [part ...] [--small]       BAUDE_DAEMON and BAUDE_RUST name the programs, as in host.py
"""
import contextlib, json, os, pathlib, shutil, subprocess, sys, time, uuid

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import host, rig

MOVE = rig.TOP / "tools/move_host.sh"


class Home:
    """A made-up home where the Rust host was installed and runs."""

    def __init__(self, template, info):
        self.side = s = host.Side.__new__(host.Side)
        s.name, s.ids, s.p, s.exe = "Rust", {}, None, host.RUST
        s.root = self.root = rig.TMP / ("bb-" + os.urandom(4).hex())
        subprocess.run(["/bin/cp", *(["-Rpc"] if rig.MAC else ["-a", "--reflink=auto"]), str(template), str(s.root)], check=True)
        rig.moved(s.root, info, 9)
        s.env, s.data = rig.env_of(s.root), s.root / "data/baude/server"
        self.env, self.ids = s.env, info["ids"]
        self.sock, self.command = s.root / "run/host.sock", s.root / "bin/baude-headless"
        self.run([host.RUST, "install", "--follow", "site", "--force"])
        self.start()

    def run(self, args, code=0, s=300, **env):
        p = subprocess.run(rig.boxed(self.root, args), env=self.env | env, cwd=self.env["HOME"], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=s)
        if code is not None and p.returncode != code:
            raise AssertionError(f"{args[-3:]}: ended with {p.returncode}: {p.stdout[-1500:]}")
        return p.stdout

    def start(self, *args):
        """As an app starts it."""
        with open(self.root / "host.log", "a") as log:
            subprocess.Popen(rig.boxed(self.root, args or [self.command, "serve", "--name", "Workshop"]), env=self.env | {"MARK": "as it was started"}, cwd=self.env["HOME"], stdin=subprocess.DEVNULL, stdout=log, stderr=log, start_new_session=True)
        rig.wait(lambda: self.conn(True), "the host", 60)

    def conn(self, quiet=False):
        try:
            return rig.Host(self.sock)
        except OSError:
            if not quiet:
                raise

    def move(self, *args, code=0, **env):
        return self.run(["/bin/sh", MOVE, *args, *(["--program", host.OURS] if args[0] != "back" else [])], code, **env)

    def pid(self):
        return int(next((self.root / "data/baude/server").glob("host-*.lock")).read_text())

    def what(self):
        """Whose program serves, as it says itself."""
        command = subprocess.run(["/bin/ps", "-p", str(self.pid()), "-o", "command="], capture_output=True, text=True).stdout
        return "ours" if "/daemon/blood/" in command else "Rust" if "/daemon/baude-daemon" in command else f"? {command}"

    def end(self):
        with contextlib.suppress(Exception):
            self.run([self.command, "quit"], None, 30)
        rig.end(rig.marked(f"BAUDE_RIG={self.root}"))
        if not os.environ.get("KEEP"):
            shutil.rmtree(self.root, ignore_errors=True)


def listed(h):
    c = h.conn()
    try:
        got = {x["id"]: (x.get("title"), (x.get("bot") or {}).get("name")) for x in c.ask("subscribe", archived=True)["sessions"]}
        return got
    finally:
        c.close()


def there_and_back(h):
    "looked at (nothing changes), moved, all there and used, and back with what was done meanwhile"
    bad = []
    said = h.move("--dry-run")
    if "it can be moved" not in said or h.what() != "Rust":
        bad.append(f"looked: {said}")
    before = listed(h)
    said = h.move("go", "--now")
    print("\n".join("       " + x for x in said.splitlines()[-9:]))
    if h.what() != "ours" or "MOVED" not in said:
        bad.append(f"moved: {h.what()}: {said[-400:]}")
    if listed(h) != before:
        bad.append("its list isn't the same")
    c = h.conn()
    c.ask("rename", session=h.ids["moss"], title="Named in ours")
    c.close()
    time.sleep(1)
    h.move("go", "--now", code=1)
    said = h.move("back")
    if h.what() != "Rust" or "BACK" not in said:
        bad.append(f"back: {h.what()}: {said[-400:]}")
    # (it reads a chat's name as it's opened, after its own restarts too)
    c = h.conn()
    c.ask("attach", session=h.ids["moss"])
    time.sleep(3)
    c.close()
    if listed(h)[h.ids["moss"]][0] != "Named in ours":
        bad.append("what was done in ours isn't in the Rust host")
    if b"the Rust daemon" not in h.command.read_bytes():
        bad.append("the command isn't the Rust host's own")
    h.move("go", "--now")
    if h.what() != "ours":
        bad.append("not moved the second time")
    return bad


def at_work(h):
    "with a turn that runs: refused, waited for, or stopped at a word and taken up again"
    bad = []
    s = h.ids["clock"]
    c = h.conn()
    c.ask("attach", session=s, live=True)
    c.ask("input", session=s, msg={"type": "user", "uuid": "5eed0000-0000-4000-8000-000000000001", "message": {"role": "user", "content": "SLOW 240 the lamp"}})
    time.sleep(2)
    said = h.move("go", code=1)
    if "still at work" not in said or h.what() != "Rust":
        bad.append(f"not refused: {said[-300:]}")
    began = time.time()
    said = h.move("go", "--now", "--tell", "FAST 3 carry on")
    print(f"       moved over a turn in {time.time() - began:.0f} s")
    if h.what() != "ours":
        bad.append(said[-300:])
    c = h.conn()
    c.ask("attach", session=s, live=True)
    end = time.time() + 60
    while time.time() < end and c.chats()[s]["state"] in ("working", "waiting"):
        time.sleep(1)
    time.sleep(2)
    lines = [json.loads(x) for p in h.root.rglob(f"{s}.jsonl") if "projects" in p.parts for x in p.read_text().splitlines()]
    at = [i for i, x in enumerate(lines) if x.get("type") == "user" and "SLOW 240 the lamp" in json.dumps(x)]
    after = [x for x in lines[at[-1]:] if x.get("type") == "assistant"] if at else []
    print(f"       the message is there {len(at)} times, {len(after)} answers after it")
    if not any("FAST 3 carry on" in json.dumps(x) for x in lines):
        bad.append("what it was to be told isn't in the transcript")
    if len(at) != 1:
        bad.append(f"the message is {len(at)} times in the transcript")
    return bad


def from_a_chat(h):
    "begun by a chat of the very host that's stopped, which was started with no arguments; there and back; a draft is no loss"
    bad = []
    h.run([h.command, "quit"])
    rig.wait(lambda: not h.conn(True), "the host's end", 20)
    # (the Rust one serves with no word)
    h.start(h.root / "data/baude/daemon/baude-daemon")
    before = listed(h)
    s = h.ids["clock"]
    for n, (words, end, want) in enumerate(((f"go --now --program '{host.OURS}'", "MOVED", "ours"), ("back", "BACK", "Rust")), 1):
        c = h.conn()
        c.ask("start", cwd=str(h.root / "home"), draft=True)
        c.ask("attach", session=s, live=True)
        c.ask("input", session=s, msg={"type": "user", "uuid": f"5eed0000-0000-4000-8000-00000000000{n}", "message": {"role": "user", "content": f"SHELL sh '{MOVE}' {words}"}})
        log, until = h.root / "state/baude-move/log", time.time() + 100
        while time.time() < until and not (log.exists() and log.read_text().count("\nEND ") == n):
            time.sleep(0.3)
        said = log.read_text() if log.exists() else "it never began"
        print("       " + "\n       ".join(x for x in said.splitlines() if "aren't compared" in x or end in x or "cut" in x))
        if end not in said.splitlines()[-2:][0] or h.what() != want:
            bad.append(f"{words[:4]}: {h.what()}: {said[-700:]}")
            break
        if gone := set(before) - set(listed(h)):
            bad.append(f"{want}: {len(gone)} chats aren't there")
    return bad


def themes(h):
    "the themes beside the new program come along: listed and read from ours as the Rust host has them, on a machine that had none"
    import base64, hashlib, io, zipfile
    source = os.environ.get("BAUDE_THEMES")
    if not source:
        return ["BAUDE_THEMES names Baude's own `themes` folder"]

    def packages():
        c = h.conn()
        c.f.close()
        c.f = c.s.makefile("rb", 1 << 22)
        out = {}
        for t in c.ask("themes")["themes"]:
            if t.get("package"):
                data = b""
                while True:
                    got = base64.b64decode(c.ask("theme_file", name=t["name"], offset=len(data), length=1 << 20).get("data") or "")
                    data += got
                    if not got:
                        break
                z = zipfile.ZipFile(io.BytesIO(data))
                out[t["name"]] = {n: hashlib.sha256(z.read(n)).hexdigest() for n in z.namelist() if not n.endswith("/")}
        c.close()
        return out
    rust = packages()
    with_ = h.root / "with"
    with_.mkdir()
    subprocess.run([sys.executable, "-I", rig.TOP / "tools/pack_themes.py", source, with_], check=True, stdout=subprocess.DEVNULL)
    h.run([h.command, "quit"])
    rig.wait(lambda: not h.conn(True), "the host's end", 20)
    shutil.rmtree(h.root / "data/baude/themes/.bundled")
    h.start()
    shutil.copy2(host.OURS, with_ / "baude-daemon")
    said = h.run(["/bin/sh", MOVE, "go", "--now", "--program", with_ / "baude-daemon"])
    shutil.rmtree(h.root / "data/baude/themes/.bundled", ignore_errors=True)
    ours = packages()
    # (and put into one that runs without them, as those moved before were: no restart)
    kept = h.root / "data/baude/daemon/blood/themes"
    kept.rename(h.root / "aside")
    without, was = packages(), h.pid()
    shutil.copytree(h.root / "aside", kept)
    if set(without) & {"Claude", "IceWM", "XP"} or packages() != ours or h.pid() != was:
        return [f"put in later: {list(without)} before, {list(packages())} after"]
    print(f"       the Rust host's: {({k: len(v) for k, v in rust.items()})}, ours: {({k: len(v) for k, v in ours.items()})} files")
    return [] if h.what() == "ours" and {"Claude", "IceWM", "XP"} <= set(ours) and ours == rust else [f"not the same: {[k for k in {*rust, *ours} if rust.get(k) != ours.get(k)]}: {said[-200:]}"]


def restarted(h):
    "the machine restarted (everything gone at once, the socket's folder emptied): a link's `connect` starts ours, with all of it"
    h.move("go", "--now")
    before, args = listed(h), subprocess.run(["/bin/ps", "-p", str(h.pid()), "-o", "command="], capture_output=True, text=True).stdout.strip()
    old = h.pid()
    os.kill(old, 9)
    rig.wait(lambda: not h.conn(True) and not rig.born(old), "the old one's end", 20)
    shutil.rmtree(h.root / "run")
    (h.root / "run").mkdir(mode=0o700)
    # (what the mesh and the apps run on a machine, by ssh)
    p = subprocess.Popen(rig.boxed(h.root, [h.command, "connect"]), env=h.env, cwd=h.env["HOME"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    p.stdin.write(b'{"op":"hello","client":"test","version":1,"req":1}\n')
    p.stdin.flush()
    began, said = time.time(), json.loads(p.stdout.readline() or b"{}")
    print(f"       before: {args}\n       {said.get('op')} in {time.time() - began:.1f} s, now {h.what()}: {subprocess.run(['/bin/ps', '-p', str(h.pid()), '-o', 'command='], capture_output=True, text=True).stdout.strip()}")
    p.stdin.close()
    p.wait(20)
    time.sleep(1)
    # (the link's gone, and the host stays)
    return [] if said.get("op") == "hello" and h.pid() != old and h.what() == "ours" and listed(h) == before else [f"{said.get('op')}, {h.what()}"]


def big(h):
    "1,500 chats with 1.5 GB of transcripts, 2.5 GB and 60,000 small files in the host's folder: how long there's no host"
    h.run([h.command, "quit"])
    rig.wait(lambda: not h.conn(True), "the host's end", 20)
    data, i = h.root / "data/baude", h.ids["clock"]
    one = json.loads((data / f"server/sessions/{i}.json").read_text())
    said = next(p for p in h.root.rglob(f"{i}.jsonl") if "projects" in p.parts)
    text = said.read_text()
    while len(text) < 1_100_000:
        text += said.read_text()
    for n in range(1500 - len(list((data / "server/sessions").glob("*.json")))):
        new = str(uuid.uuid5(uuid.NAMESPACE_URL, f"big {n}"))
        (data / f"server/sessions/{new}.json").write_text(json.dumps(one | {k: v.replace(i, new) for k, v in one.items() if isinstance(v, str)} | {"title": f"Chat {n}"}))
        (said.parent / f"{new}.jsonl").write_text(text.replace(i, new))
    lump = os.urandom(1 << 20)
    (data / "emission/lumps").mkdir(parents=True)
    for n in range(50):
        with open(data / f"emission/lumps/{n}", "wb") as f:
            for _ in range(50):
                f.write(lump)
    for n in range(60_000):
        at = data / f"emission/small/{n // 500}"
        if n % 500 == 0:
            at.mkdir(parents=True)
        (at / str(n)).write_bytes(lump[:900])
    h.start()
    began = time.time()
    said = h.move("go", "--now")
    print("       " + "\n       ".join(said.splitlines()[-9:]) + f"\n       {time.time() - began:.0f} s in all")
    began = time.time()
    back = h.move("back")
    print(f"       back in {time.time() - began:.0f} s")
    return [] if "MOVED" in said and "BACK" in back and len(listed(h)) >= 1500 else [said[-500:] + back[-500:]]


def fails(h):
    "a program that isn't sound: back by itself, nothing lost"
    bad = []
    before = listed(h)
    fake = h.root / "bad/baude-daemon"
    fake.parent.mkdir()
    # (it installs as ours does, and what it installs ends as it's started)
    fake.write_text(f"""#!/bin/sh
case "$1" in --version) echo blood;; install) '{host.OURS}' install --force; printf '#!/bin/sh\\n[ "$1" = serve ] && {{ echo broken >&2; exit 3; }}\\nexec '{host.OURS}' "$@"\\n' > "$XDG_DATA_HOME/baude/daemon/blood/baude-daemon";; *) exit 3;; esac
""")
    fake.chmod(0o755)
    said = h.run(["/bin/sh", MOVE, "go", "--now", "--program", fake], 1)
    print("       " + said.splitlines()[-2])
    if h.what() != "Rust" or listed(h) != before or "the Rust host is back" not in said:
        bad.append(f"{h.what()}: {said[-600:]}")
    return bad


def cut_short(h):
    "killed at every step: its command still starts a host with everything, and the next move goes through"
    bad = []
    before = listed(h)
    for step in ("stopping", "copying", "installing", "starting", "going back"):
        _cut(h, step)
        if not h.conn(True):
            h.start()
        what = h.what()
        if listed(h) != before:
            bad.append(f"killed at {step}: {what}'s list isn't the same")
        said = h.move("back") if step == "going back" else ""
        if h.what() == "ours":
            h.move("back")
        said += h.move("go", "--now")
        print(f"       killed at {step}: {what} started; then moved: {h.what()}")
        if h.what() != "ours":
            bad.append(f"after {step}: {said[-300:]}")
        if step != "starting":
            h.move("back")
    return bad


def _cut(h, step):
    """The move begun and killed there (what shows its words waits for an end that never comes: ended too)."""
    args = ["back"] if step == "going back" else ["go", "--now", "--program", host.OURS]
    p = subprocess.Popen(rig.boxed(h.root, ["/bin/sh", MOVE, *args]), env=h.env | {"BAUDE_MOVE_DIES": step}, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    said = p.communicate(timeout=120)[0]
    if "it was killed" not in said:
        raise AssertionError(f"{step}: not cut short: {said[-300:]}")


def main(args):
    template = rig.template("--small" in args)
    info = json.loads((template / "template.json").read_text())
    parts = [there_and_back, at_work, from_a_chat, restarted, themes, big, fails, cut_short]
    names = [a for a in args if not a.startswith("--")]
    failed = 0
    for part in [p for p in parts if not names or p.__name__ in names]:
        h, began = None, time.time()
        try:
            h = Home(template, info)
            bad = part(h)
        except Exception as e:
            bad = [__import__("traceback").format_exc() if os.environ.get("TRACE") else f"{type(e).__name__}: {e}"]
        finally:
            if h:
                h.end()
        failed += bool(bad)
        print(f"{'FAIL' if bad else 'ok  '} {part.__name__}: {part.__doc__}  ({time.time() - began:.0f} s)", flush=True)
        for b in bad:
            print("     " + b)
    return bool(failed)


if __name__ == "__main__":
    rig.sweep()
    rig.alone()
    sys.exit(main(sys.argv[1:]))
