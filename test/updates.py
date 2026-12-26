#!/usr/bin/env python3
"""Our host putting a newer version of itself in place, from a feed made up on 127.0.0.1, in a rig's own folder: python3 -I test/updates.py

The "newer" ones are this same program under another number. Refused: one signed by another, one changed on its way, one that doesn't start.
Taken: the right one, once nothing runs. Put back: one that was started and didn't stay up.

And one run from a checkout, a made-up one: brought to its upstream's newest and started, but not over changes or commits of its own, nor onto one that won't build."""
import base64, contextlib, hashlib, http.server, io, json, os, pathlib, shutil, signal, subprocess, sys, tarfile, tempfile, threading, time
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import host, rig
from signing import signed

SEED, OTHER = b"made up for tests, never a key..", b"somebody else's, made up too...."
TARGET = f"{'aarch64' if os.uname().machine in ('arm64', 'aarch64') else 'x86_64'}-{'apple-darwin' if rig.MAC else 'unknown-linux-musl'}"
served, asked, out = {}, [], []


class Feed(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        asked.append(self.path)
        body = served.get(self.path)
        self.send_response(200 if body is not None else 404)
        self.send_header("Content-Length", str(len(body or b"")))
        self.end_headers()
        self.wfile.write(body or b"")

    def log_message(self, *_): pass


def package(code, name, program, by=SEED, sent=lambda b: b, theme="new"):
    raw = io.BytesIO()
    with tarfile.open(fileobj=raw, mode="w:gz", compresslevel=1) as t:
        for at, body, mode in ((f"baude-daemon-{name}/baude-daemon", program, 0o755), (f"baude-daemon-{name}/themes/made/said.txt", theme.encode(), 0o644)):
            i = tarfile.TarInfo(at)
            i.size, i.mode = len(body), mode
            t.addfile(i, io.BytesIO(body))
    raw = raw.getvalue()
    p = {"target": TARGET, "versionCode": code, "versionName": name, "file": f"{name}.tar.gz", "size": len(raw), "sha256": hashlib.sha256(raw).hexdigest()}
    p["sig"] = base64.b64encode(signed(by, "\n".join(["baude daemon 1", TARGET, *(str(p[k]) for k in ("versionCode", "versionName", "file", "size", "sha256"))]).encode())[1]).decode()
    served.clear()
    asked.clear()
    served["/feed.json"], served[f"/{name}.tar.gz"] = json.dumps({"daemons": [p]}).encode(), sent(raw)


def checkout(check):
    """A host run from a made-up checkout, whose build is this same program copied."""
    made = rig.template(True)
    info = json.loads((made / "template.json").read_text())
    at = pathlib.Path(tempfile.mkdtemp(prefix="bb-up-", dir="/tmp"))
    env = {"PATH": "/usr/bin:/bin", "HOME": str(at), "GIT_CONFIG_NOSYSTEM": "1", **{f"GIT_{a}_{b}": v for a in ("AUTHOR", "COMMITTER") for b, v in (("NAME", "Ada"), ("EMAIL", "ada@example.com"))}}
    git = lambda where, *a: subprocess.run(["git", "-C", where, *a], check=True, env=env, capture_output=True, text=True).stdout.strip()
    def commit(name):
        (at / "work" / name).write_text(name)
        git(at / "work", "add", "-A")
        git(at / "work", "commit", "-qm", name)
        git(at / "work", "push", "-q", "origin", "main")
        return git(at / "work", "rev-parse", "HEAD")
    git(at, "init", "-q", "--bare", "-b", "main", "origin.git")
    git(at, "clone", "-q", "origin.git", "work")
    git(at / "work", "checkout", "-qB", "main")
    first = commit("one")
    git(at, "clone", "-q", "origin.git", "code")
    exe = at / "baude-daemon"
    shutil.copy(host.OURS, exe)
    side = host.Side("ours", exe, made, info, BAUDE_CHECKOUT=str(at / "code"), GIT_ALLOW_PROTOCOL="file", BAUDE_BUILD=f"[ ! -f bad ] && mkdir -p .tmp && cp {host.OURS} .tmp/baude-daemon.update && echo x >> {at}/builds")
    hello = lambda: side.first.ask({"op": "hello", "client": "baude", "here": True})["server"]
    ask = lambda: side.first.ask({"op": "update"})
    builds = lambda: len((at / "builds").read_text().split()) if (at / "builds").exists() else 0
    try:
        was, got = hello(), ask()
        check("from a checkout: nothing newer", was["commit"] == first and got["op"] == "error" and "newest code already" in got["error"] and builds() == 0, (was["commit"], got))
        second = commit("two")
        (at / "code/one").write_text("changed by hand")
        got = ask()
        check("changes of its own: left alone", got["op"] == "error" and "changes of its own" in got["error"] and git(at / "code", "rev-parse", "HEAD") == first, got)
        git(at / "code", "checkout", "-q", "one")
        got = ask()
        check("behind: built, and started again", got["op"] == "updating" and got["to"] == second and builds() == 1, got)
        def anew():
            with contextlib.suppress(OSError, KeyError):
                side.first = host.Conn(side)
                return hello()["commit"] == second
        rig.wait(anew, "it starting again", 20)
        now = hello()
        check("the same process, on the new commit, the program before kept", now["commit"] == second and now["pid"] == was["pid"] and (at / "baude-daemon.previous").exists() and not (at / "code/.tmp/baude-daemon.update").exists(), now["commit"])
        commit("bad")
        got, again = ask(), ask()
        check("one that won't build isn't started", all(x["op"] == "error" and "doesn't start" in x["error"] for x in (got, again)) and hello()["commit"] == second, (got, again))
        git(at / "code", "reset", "-q", "--hard", second)
        git(at / "code", "commit", "-q", "--allow-empty", "-m", "its own")
        got = ask()
        check("commits of its own: not merged", git(at / "code", "log", "-1", "--format=%s") == "its own", got)
    finally:
        log = side.end()
        shutil.rmtree(side.root, ignore_errors=True)
        shutil.rmtree(at, ignore_errors=True)
    return log


def main():
    web = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Feed)
    threading.Thread(target=web.serve_forever, daemon=True).start()
    made = rig.template(True)
    info = json.loads((made / "template.json").read_text())
    program = pathlib.Path(host.OURS).read_bytes()
    good = True

    def check(what, ok, more=""):
        nonlocal good
        good = good and bool(ok)
        print(("ok     " if ok else "FAILED ") + what + ("" if ok else f"\n{more}"[-2500:]), flush=True)

    class Installed(host.Side):
        """One whose program is where `install` puts it."""
        def start(self):
            self.dir = self.root / "data/baude/daemon/blood"
            if not self.dir.exists():
                (self.dir / "themes/made").mkdir(parents=True)
                (self.dir / "themes/made/said.txt").write_text("old")
                shutil.copy(self.exe, self.dir / "baude-daemon")
                self.keep({"exe": str(self.dir / "baude-daemon"), "version_code": 10, "version_name": "ten", "mine": "stays"})
            self.exe = self.dir / "baude-daemon"
            super().start()

        def keep(self, v): (self.dir / "install.json").write_text(json.dumps(v))
        def kept(self): return json.loads((self.dir / "install.json").read_text())
        def theme(self): return (self.dir / "themes/made/said.txt").read_text()
        def back(self):
            """The host started again by itself is the same process: on its socket once more."""
            rig.wait(lambda: not self.first.told(0.2) and self.first.ask({"op": "hello"})["op"] == "(closed)", "it going", 20)
            self.first = host.Conn(self)

    log = checkout(check)
    if not good:
        print(log[-3000:])
    side = Installed("ours", host.OURS, made, info, BAUDE_DAEMON_CONFIRM_S="3")
    hello = lambda: side.first.ask({"op": "hello", "client": "baude", "here": True})["server"]
    ask = lambda: side.first.ask({"op": "update"})
    try:
        package(11, "eleven", program)
        got = ask()
        check("no feed set: nothing's asked for", got["op"] == "error" and "nothing to update from" in got["error"] and not asked, (got, asked))
        side.keep({**side.kept(), "feed": {"url": f"http://127.0.0.1:{web.server_address[1]}/feed.json", "key": base64.b64encode(signed(SEED, b"")[0]).decode()}})
        same = lambda: side.kept()["version_code"] == 10 and side.theme() == "old" and (side.dir / "baude-daemon").read_bytes() == program and not list(side.dir.glob("new-*"))
        package(11, "eleven", program, by=OTHER)
        got = ask()
        check("signed by another: refused before it's fetched", got["op"] == "error" and "another key" in got["error"] and asked == ["/feed.json"] and same(), (got, asked))
        package(12, "twelve", program, sent=lambda b: b[:-9] + b"madeup...")
        got = ask()
        check("changed on its way: refused", got["op"] == "error" and "didn't download whole" in got["error"] and same(), (got, asked, side.kept()))
        package(13, "thirteen", b"#!/bin/sh\n[ \"$1\" = --version ] && exit 0\nexit 3\n")
        got = ask()
        check("doesn't start: refused", got["op"] == "error" and "doesn't start" in got["error"] and same(), (got, side.kept()))

        side.first.ask({"op": "subscribe"})
        began = side.first.ask({"op": "input", "session": info["ids"]["plain-0"], "msg": {"type": "user", "message": {"role": "user", "content": "STEPS 2 9"}}})
        time.sleep(1)
        package(14, "fourteen", program)
        pid = side.p.pid
        got = ask()
        check("the right one: in place, and waits for what runs", got["op"] == "updating" and got["to"] == "fourteen" and got["restart"]["blockers"] and side.kept()["pending"] == {"version_code": 14, "started": False}, (began, got, side.kept()))
        check("the apps here are told", any(m.get("op") == "apps_update" and m["to"] == "fourteen" for m in side.first.told(0.5)), "")
        rig.wait(lambda: side.kept()["pending"] and side.kept()["pending"]["started"], "the new one starting", 40)
        side.first = host.Conn(side)
        check("it starts by itself, the same process, its themes with it, the old ones kept", hello()["pid"] == pid and side.theme() == "new" and (side.dir / "themes.previous/made/said.txt").read_text() == "old" and (side.dir / "baude-daemon.previous").exists(), side.kept())
        rig.wait(lambda: not side.kept()["pending"], "it being kept", 20)
        kept = side.kept()
        check("kept once it has stayed up; what else was in install.json stays", kept["version_code"] == 14 and kept["previous"] == {"version_code": 10, "version_name": "ten"} and kept["mine"] == "stays", kept)
        got = ask()
        check("nothing newer", got["op"] == "error" and "newest code already" in got["error"], got)

        package(15, "fifteen", program + b"\0" if rig.MAC is False else program, theme="newer")
        got = ask()
        rig.wait(lambda: side.kept()["pending"] and side.kept()["pending"]["started"], "the next one starting", 40)
        with contextlib.suppress(OSError):
            os.killpg(side.p.pid, signal.SIGKILL)
        side.p.wait()
        host.Side.start(side)
        rig.wait(lambda: side.kept().get("rolled_back") == 15, "it being put back", 20)
        side.first = host.Conn(side)
        kept = side.kept()
        check("one that didn't stay up is put back, its themes too", kept["version_code"] == 14 and not kept["pending"] and side.theme() == "new" and hello()["pid"] == side.p.pid, kept)
        got = ask()
        check("and never taken again", got["op"] == "error" and "doesn't start" in got["error"] and side.kept()["version_code"] == 14, (got, side.kept()))
    finally:
        log = side.end()
        web.shutdown()
        shutil.rmtree(side.root, ignore_errors=True)
        if not good:
            print(log[-3000:])
    return not good


if __name__ == "__main__":
    rig.alone()
    sys.exit(main())
