"""Linux host archive smoke check and signed local-feed integration test.

python3 -I test/linux/host_agent.py --check out/host-blood.tar.gz
python3 -I test/linux/host_agent.py --browser out/host-blood.tar.gz
python3 -I test/linux/host_agent.py --missing out/host-blood.tar.gz
"""
import base64
import contextlib
import hashlib
import http.server
import json
import os
from pathlib import Path
import select
import signal
import socket
import subprocess
import sys
import tarfile
import tempfile
import threading
import time

TOP = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(TOP / "test"))
MISSING = "Install Chromium or Google Chrome to use Emission on Linux."
AGENT = "emission-blood-agent"


def ask(path, op):
    with socket.socket(socket.AF_UNIX) as s:
        s.settimeout(10)
        s.connect(str(path))
        s.sendall(json.dumps({"op":op}).encode()+b"\n")
        return json.loads(s.makefile("rb").readline())


def wait_for(folder, name, proc):
    end = time.monotonic() + 15
    while proc.poll() is None and time.monotonic() < end:
        for path in folder.glob(name):
            if path.is_socket():
                return path
        time.sleep(.05)
    raise RuntimeError(f"No {name} in {folder}, exit code {proc.poll()}")


def check(root, archive):
    import rig
    # Exercise exactly the stripped bytes in the tarball. No installed browser needed.
    with tarfile.open(archive, "r:gz") as t:
        for name in (AGENT, "chromium.py"):
            entry = t.getmember("host-blood/bin/" + name)
            if not entry.isfile() or not entry.size:
                raise ValueError(f"Invalid {name}")
            path = root / name
            path.write_bytes(t.extractfile(entry).read())
            path.chmod(entry.mode & 0o755)
    env = dict(HOME=str(root), PATH="/usr/bin:/bin", XDG_DATA_HOME=str(root/"data"),
               BAUDE_RUNTIME_DIR=str(root/"run"), BAUDE_QUIET="1", BAUDE_CHROMIUM="/nonexistent/chromium")
    (root/"run").mkdir()
    rig.sandbox(root)
    with subprocess.Popen(rig.boxed(root, [root/AGENT, "--agent", "--bot", "test"]), cwd=root, env=env,
                          stdin=subprocess.DEVNULL, start_new_session=True) as proc:
        try:
            path = wait_for(root/"run/emission-blood", "*.sock", proc)
            answer = ask(path, "tabs")
            if answer.get("error") != MISSING:
                raise RuntimeError(f"The packaged page driver did not respond correctly: {answer}")
            ask(path, "quit")
            if proc.wait(10):
                raise RuntimeError("The packaged agent failed to stop")
        finally:
            if proc.poll() is None:
                os.killpg(proc.pid, signal.SIGKILL)
    print("ok  packaged Linux agent and page driver answered on a private socket")


def feed(folder, archive, url):
    from signing import signed
    with tarfile.open(archive, "r:gz") as t:
        info = json.load(t.extractfile("host-blood/release.json"))
    data = archive.read_bytes()
    (folder/"host.tar.gz").write_bytes(data)
    row = dict(app="host-blood", target="x86_64-unknown-linux-gnu", versionCode=info["code"],
               versionName=info["release"], file=url+"host.tar.gz", size=len(data),
               sha256=hashlib.sha256(data).hexdigest())
    message = "\n".join(["baude app 1", *map(str, row.values()), "", "", "", ""])
    key, sig = signed(os.urandom(32), message.encode())
    row["sig"] = base64.b64encode(sig).decode()
    (folder/"apps.json").write_text(json.dumps(dict(apps=[row])))
    return base64.b64encode(key).decode()


def tool(root, env, host, channel, name, **args):
    import rig
    call = dict(jsonrpc="2.0", id=1, method="tools/call", params=dict(name=name, arguments=args))
    bot = json.dumps(dict(id="lamps", name="Lamps"))
    # Keep stdin open until the tool answers. EOF stops the MCP server.
    with subprocess.Popen(rig.boxed(root, [host, "emission-tools", "--socket", channel]),
                          cwd=env["HOME"], env=dict(env, BAUDE_BROWSER_AS=bot),
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True) as proc:
        try:
            proc.stdin.write(json.dumps(call)+"\n")
            proc.stdin.flush()
            if not select.select([proc.stdout], [], [], 50)[0]:
                raise TimeoutError(name)
            reply = json.loads(proc.stdout.readline())["result"]
        finally:
            proc.stdin.close()
            try:
                proc.wait(5)
            except subprocess.TimeoutExpired:
                proc.kill()
    return reply.get("isError", False), "\n".join(c.get("text", "") for c in reply["content"])


def installed(root, archive, missing):
    from functools import partial
    import rig
    folder = root/"feed"
    folder.mkdir()
    (folder/"lamp.html").write_text("<!doctype html><title>Harbour</title><p>Four lamps at dusk</p>")
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), partial(http.server.SimpleHTTPRequestHandler, directory=folder))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    url = f"http://127.0.0.1:{server.server_port}/"
    home = root/"home"
    home.mkdir()
    env = rig.env_of(root)
    for var in ("BAUDE_BINS", "BAUDE_EMISSION_BLOOD_AGENT_BIN", "BAUDE_EMISSION_BLOOD_BIN", "BAUDE_EMISSION_BIN"):
        del env[var]
    env.update(PATH=f"{home}/.local/bin:/usr/bin:/bin", BAUDE_QUIET="1", LANG="C.UTF-8", BAUDE_SUITE_TEST="1",
               BAUDE_SUITE_FEED=url+"apps.json", BAUDE_SUITE_KEY=feed(folder, archive, url))
    if not missing and "BAUDE_CHROMIUM" in os.environ:
        env["BAUDE_CHROMIUM"] = os.environ["BAUDE_CHROMIUM"]
    rig.sandbox(root)
    try:
        subprocess.run(rig.boxed(root, ["sh", TOP/"install.sh", "--parts", "host"]),
                       env=env, cwd=home, check=True, timeout=60)
        host = home/".local/bin/baude-headless"
        assert not list(host.parent.glob("emission*"))
        assert not list(home.glob(".local/share/applications/*Emission*"))
        log = root/"host.log"
        with log.open("wb") as stream:
            proc = subprocess.Popen(rig.boxed(root, [host,"serve","--name","Workshop"]),
                                    env=env, cwd=home, stdin=subprocess.DEVNULL,
                                    stdout=stream, stderr=stream, start_new_session=True)
        try:
            channel = wait_for(root/"run", "host.sock", proc)
            with contextlib.closing(rig.Host(channel)):
                pass
            failed, text = tool(root, env, host, channel, "navigate", url=url+"lamp.html")
            if missing:
                assert failed and text == MISSING, (failed, text)
                print("ok  missing browser through host:", text)
            else:
                assert not failed and "Harbour" in text, (failed, text)
                failed, text = tool(root, env, host, channel, "get_page_text")
                assert not failed and "Four lamps at dusk" in text, (failed, text)
                print("ok  installed host's browser tool opened and read the local page")
        except BaseException:
            print(log.read_text(errors="replace")[-1200:])
            for path in root.glob("data/baude/emission-blood/agent-*.log"):
                print(path.read_text(errors="replace")[-800:])
            raise
        finally:
            # Agents outlive the host. Stop this rig's own before removing its profile.
            for path in root.glob("run/emission-blood/*.sock"):
                with contextlib.suppress(OSError):
                    ask(path, "quit")
                    for _ in range(100):
                        if not path.exists():
                            break
                        time.sleep(.05)
            if proc.poll() is None:
                os.killpg(proc.pid, signal.SIGTERM)
                proc.wait(10)
    finally:
        server.shutdown()
        server.server_close()


if __name__ == "__main__":
    mode, path = sys.argv[1:]
    with tempfile.TemporaryDirectory(prefix="bb-agent-", dir="/tmp") as tmp:
        if mode == "--check":
            check(Path(tmp), Path(path))
        elif mode in ("--missing","--browser"):
            installed(Path(tmp), Path(path), mode == "--missing")
        else:
            raise SystemExit("Use --check, --missing or --browser")
