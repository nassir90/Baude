#!/usr/bin/env python3
"""Our host never takes another's place: a build that isn't installed keeps off this user's own host's, and no build takes a
socket somebody answers on.

    python3 -I test/places.py        (.tmp/baude-daemon, or BAUDE_DAEMON's)

In a made-up home, in a box where the person's own Baude isn't there at all (rig.boxed). A stand-in listens where a host
would by itself, and counts who comes.
"""
import contextlib, json, os, pathlib, socket, subprocess, sys, tempfile, threading, time

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import rig

OURS = rig.DAEMON if os.environ.get("BAUDE_DAEMON") else rig.TOP / ".tmp/baude-daemon"


class Stand:
    """Somebody listening on a path."""
    def __init__(self, path):
        self.path, self.came, self.s = path, 0, socket.socket(socket.AF_UNIX)
        path.parent.mkdir(parents=True, exist_ok=True, mode=0o700)
        self.s.bind(str(path)); self.s.listen(8)
        self.inode = path.stat().st_ino
        threading.Thread(target=self.count, daemon=True).start()

    def count(self):
        while True:
            try: c = self.s.accept()[0]
            except OSError: return
            self.came += 1; c.close()

    def well(self):
        return self.path.exists() and self.path.stat().st_ino == self.inode

    def end(self):
        # (its file stays, as a killed host's does; a Mac refuses to shut down one that only listens)
        with contextlib.suppress(OSError): self.s.shutdown(socket.SHUT_RDWR)
        self.s.close()


def main():
    failed = []
    def ok(what, is_so, more=""):
        print(f"{'ok    ' if is_so else 'FAILED'} {what}{'' if is_so else ': ' + str(more)[-400:]}")
        if not is_so: failed.append(what)

    with tempfile.TemporaryDirectory(prefix="bp", dir=rig.TMP) as d:
        root = pathlib.Path(d)
        home, run = root / "home", root / "xdg"
        home.mkdir(); run.mkdir(mode=0o700)
        rig.sandbox(root)
        plain = {"HOME": str(home), "XDG_RUNTIME_DIR": str(run), "PATH": "/usr/bin:/bin", "BAUDE_UPDATE": "0", "BAUDE_MESH_ADDRESS": "off", "BAUDE_MENU_BAR": "0"}
        apart = {**plain, "XDG_DATA_HOME": str(root / "data"), "BAUDE_RUNTIME_DIR": str(root / "run")}
        theirs = Stand(run / "baude/host.sock")

        def start(args, env):
            # (its XDG_RUNTIME_DIR is taken from it by the box, and given back)
            return subprocess.Popen(list(map(str, rig.boxed(root, ["/usr/bin/env", f"XDG_RUNTIME_DIR={run}", OURS, *args]))), env=env, cwd=home, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, start_new_session=True)

        def ends(args, env):
            p = start(args, env)
            try: return p.communicate(timeout=8)[0], p.returncode
            except subprocess.TimeoutExpired:
                os.killpg(p.pid, 9)
                return "still running: " + p.communicate()[0], 0

        def refused(what, args, env, words):
            came = theirs.came
            said, code = ends(args, env)
            ok(what, code != 0 and words in said and theirs.well() and theirs.came == came, f"{code} {said} (its socket {'is' if theirs.well() else 'ISN’T'} as it was, {theirs.came - came} came)")

        for args in ([], ["--name", "X"], ["sevre"], ["--auto-update"]):
            refused(f"{' '.join(args) or 'no word'}: the usage, and it ends", args, plain, "Usage: baude-daemon serve|")
            refused(f"{' '.join(args) or 'no word'}: the same with places of its own", args, apart, "Usage: baude-daemon serve|")
        refused("serve with only a home", ["serve"], plain, "isn't installed")
        refused("connect with only a home", ["connect"], plain, "isn't installed")
        refused("serve with a data folder and no socket", ["serve", "--state", root / "data/x"], plain, "No socket was given")
        refused("serve with a socket and no data folder", ["serve", "--socket", root / "run/s"], plain, "No data folder was given")
        refused("serve on the default socket, said", ["serve", "--state", root / "data/x", "--socket", theirs.path], plain, "where the installed one is")
        refused("connect to the default socket, said", ["connect"], {**apart, "BAUDE_RUNTIME_DIR": str(theirs.path.parent)}, "where the installed one is")
        refused("serve in the default data folder, said", ["serve", "--state", home / ".local/share/baude/server", "--socket", root / "run/s"], plain, "where the installed one is")
        ok("nothing was made in the home", not any(home.iterdir()), list(home.iterdir()))

        # Any build, on a socket that isn't a default one.
        other = Stand(root / "run/host.sock")
        said, code = ends(["serve"], apart)
        ok("a socket somebody answers on is left as it is", code != 0 and "already" in said and other.well(), f"{code} {said}")
        other.end()
        p = start(["serve"], apart)
        said = p.stdout.readline()
        ok("one nobody answers on is taken", said.startswith('{"socket":'), said)
        inode = other.path.stat().st_ino
        said, code = ends(["serve", "--state", root / "data2", "--socket", other.path], apart)
        ok("a second host's kept off it by the lock", code != 0 and "another host has" in said and other.path.stat().st_ino == inode, f"{code} {said}")
        # Its place taken by one with no such manners: it isn't fought over, and is had again once that one's gone.
        other.path.unlink()
        rude = Stand(other.path)
        time.sleep(7)
        ok("one that took its place is left there", rude.well(), "it was replaced")
        rude.end()
        until = time.time() + 12
        while time.time() < until and other.path.stat().st_ino == rude.inode: time.sleep(0.1)
        with socket.socket(socket.AF_UNIX) as s:
            s.settimeout(5)
            try:
                s.connect(str(other.path)); s.sendall(b'{"op":"hello","req":1,"client":"test","version":1}\n')
                back = json.loads(s.makefile().readline())["op"] == "hello"
                s.sendall(b'{"op":"quit"}\n')
            except (OSError, ValueError) as e: back = e
        ok("and listened on again when that one's gone", back is True, back)
        try: p.wait(10)
        except subprocess.TimeoutExpired: pass
        ok("told to quit, it ends", p.poll() == 0, p.poll())
        if p.poll() is None: os.killpg(p.pid, 9); p.wait()
        ok("the stand-in at the default place was never touched", theirs.well() and theirs.came == 0, theirs.came)
    print("all passed" if not failed else f"{len(failed)} FAILED")
    return bool(failed)


if __name__ == "__main__":
    sys.exit(main())
