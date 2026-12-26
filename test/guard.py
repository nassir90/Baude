"""What a rig's programs may not touch of the person's: tried on stand-ins, never on the real ones. python3 -I test/guard.py"""
import pathlib, shutil, socket, subprocess, sys, tempfile
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import rig


def main():
    root = pathlib.Path(tempfile.mkdtemp(prefix="bg-", dir="/private/tmp"))
    shared = pathlib.Path(f"/private/tmp/{root.name}-sockets")
    try:
        home, went = root / "person", root / "went"
        shared.mkdir()
        rig.sandbox(root, home, shared.name)
        script = f"#!/bin/sh\necho x >> {went}\n"
        kept = [home / p / "emission" for p in (".local/bin", "Applications/Emission.app/Contents/MacOS", ".local/share/baude/apps/gpui/1")]
        for p in [*kept, root / "bin/emission"]:
            p.parent.mkdir(parents=True)
            p.write_text(script)
            p.chmod(0o755)
        run = lambda *a: subprocess.run(rig.boxed(root, a), capture_output=True, text=True, timeout=20)
        bad = []
        for p in kept:
            run(p)
            # (nor by a shell or a link of the rig's own)
            run("/bin/sh", "-c", f"exec '{p}'")
            if went.exists():
                bad.append(f"started {p}")
                went.unlink()
        run(root / "bin/emission")
        if not went.exists():
            bad.append("the rig's own Emission can't be started")
        # (no arguments: if it did run it would only say how it's used)
        if "not permitted" not in run("/bin/sh", "-c", "/usr/bin/open").stderr:
            bad.append("open can be run")
        for where, open_to in ((shared, False), (root / "run", True)):
            where.mkdir(exist_ok=True)
            with socket.socket(socket.AF_UNIX) as s:
                s.bind(str(where / "a.sock"))
                s.listen()
                got = run("/usr/bin/nc", "-U", "-z", where / "a.sock").returncode == 0 or run("/bin/sh", "-c", f"ls {where}").returncode == 0
            if got != open_to:
                bad.append(f"{where} {'is reached' if got else 'is not reached'}")
        # (a path refused last once refused this too, and no host reached its own server)
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            s.listen()
            for rules in ("only-here.sb", "dial.sb") if rig.MAC else ():
                if subprocess.run(rig.boxed(root, ["/usr/bin/nc", "-z", "127.0.0.1", s.getsockname()[1]], rules), capture_output=True, timeout=20).returncode:
                    bad.append(f"this machine's own address is refused by {rules}")
        env = rig.env_of(root)
        bad += [f"{k} leaves the rig: {env[k]}" for k in ("BAUDE_EMISSION_BIN", "BAUDE_EMISSION_BLOOD_AGENT_BIN", "BAUDE_EMISSION_BLOOD_BIN", "BAUDE_APPS_DIR", "BAUDE_BINS", "BAUDE_RUNTIME_DIR", "XDG_DATA_HOME", "HOME") if not env[k].startswith(str(root))]
        print("\n".join(bad) or "ok: the person's programs and Emission's sockets are out of reach")
        return bool(bad)
    finally:
        shutil.rmtree(root, ignore_errors=True)
        shutil.rmtree(shared, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
