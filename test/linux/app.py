#!/usr/bin/env python3
"""The Linux app as it's packed, started for real: put among the applications and taken out again, and where no window can be, that's said and it ends.

    python3 -I test/linux/app.py out/baude-blood [--renderer]          (on Linux; needs dbus-daemon and Xvfb. --renderer: it was built with one)

A home, a session bus and a screen of its own: nothing's shown to anybody, and nothing of the person's is read."""
import json, os, pathlib, shutil, subprocess, sys, tarfile, tempfile
TOP = pathlib.Path(__file__).resolve().parents[2]
APPS = ["baude", "record", "multiplex"]
done = 0
def ok(what, yes, seen=""):
    global done
    if not yes: raise AssertionError(f"{what}: {str(seen)[:700]}")
    done += 1
    print("ok ", what, flush=True)

def main():
    program, renderer = pathlib.Path(sys.argv[1]).resolve(), "--renderer" in sys.argv
    tmp = pathlib.Path(tempfile.mkdtemp(prefix="bb-app-"))
    started = []
    try:
        subprocess.run(["sh", TOP / "desktop/linux/bundle.sh", program], check=True, stdout=subprocess.DEVNULL, env={**os.environ, "BAUDE_COMMIT": "abc", "BAUDE_MADE": "5", "BAUDE_COUNT": "9"})
        with tarfile.open(TOP / "out/baude-blood-linux-x86_64.tar.gz") as t: t.extractall(tmp, filter="data")
        root = tmp / "baude-blood-linux-x86_64"
        for d in ["home", "run", "tmp"]: (tmp / d).mkdir()
        (tmp / "bus.conf").write_text(f'''<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:path={tmp}/bus</listen><auth>EXTERNAL</auth>
<policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>''')
        started.append(subprocess.Popen(["dbus-daemon", f"--config-file={tmp}/bus.conf", "--nofork", "--print-address=1"], stdout=subprocess.PIPE, text=True))
        bus = started[-1].stdout.readline().strip()
        r, w = os.pipe()
        started.append(subprocess.Popen(["Xvfb", "-displayfd", str(w), "-screen", "0", "1280x800x24", "-nolisten", "tcp"], pass_fds=[w], stderr=subprocess.DEVNULL))
        os.close(w)
        screen = os.fdopen(r).readline().strip()
        env = {"HOME": str(tmp / "home"), "PATH": "/usr/bin:/bin", "TMPDIR": str(tmp / "tmp"), "LC_ALL": "C.UTF-8", "XDG_RUNTIME_DIR": str(tmp / "run"), "BAUDE_RUNTIME_DIR": str(tmp / "run"), "BAUDE_BLOOD_HOME": str(tmp / "app"),
               "BAUDE_LAUNCHERS": str(tmp / "share"), "BAUDE_BINS": str(tmp / "bins"), "DBUS_SESSION_BUS_ADDRESS": bus, "DBUS_SYSTEM_BUS_ADDRESS": f"unix:path={tmp}/none", "GIO_USE_VFS": "local", "DISPLAY": f":{screen}"}
        def run(app, *args): return subprocess.run([root / f"bin/{app}-blood", *args], env=env, capture_output=True, text=True, timeout=15)
        x = run("baude", "--install")
        assert not (root / "bin/emission-blood").exists()
        entries = [tmp / f"share/applications/{a}-blood.desktop" for a in APPS]
        ok("--install puts all three among the applications", x.returncode == 0 and all(e.exists() for e in entries), x)
        ok("each with a logo and a command", all((tmp / f"share/icons/hicolor/scalable/apps/{a}-blood.svg").exists() and os.access(tmp / f"bins/{a}-blood", os.X_OK) for a in APPS))
        if shutil.which("desktop-file-validate"):
            v = subprocess.run(["desktop-file-validate", *entries], capture_output=True, text=True)
            ok("the desktop's own checker takes the entries", v.returncode == 0, v.stdout)
        x = run("baude", "--install", "--uninstall")
        ok("both at once is refused", x.returncode == 1, x)
        x = run("baude", "--uninstall")
        ok("--uninstall takes them out", x.returncode == 0 and not any(e.exists() for e in entries), x)
        ok("it came with what it needs to say of itself", json.loads((root / "release.json").read_text())["commit"] == "abc")
        if not renderer:
            for a in APPS:
                x = run(a)
                ok(f"{a}: with nothing to draw with it says so once, and ends", x.returncode == 2 and x.stderr.count("wgpu-native") <= 2 and "wgpu-native" in x.stderr, x)
        print(f"{done} ok")
    finally:
        for p in started: p.terminate(); p.wait()
        shutil.rmtree(tmp)
        shutil.rmtree(TOP / "out/linux", ignore_errors=True)

if __name__ == "__main__": main()
