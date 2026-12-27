"""Desktop callback routing with no host or account. Run after building desktop/baude."""
import http.client, pathlib, socket, subprocess, sys, tempfile, time
HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import rig


def check(root):
    for d in ("home", "run", "own", "data"):
        (root / d).mkdir()
    rig.sandbox(root)
    with socket.socket() as available:
        available.bind(("127.0.0.1", 0))
        port = available.getsockname()[1]
    drive = [f'call Relay {{"port":"{port}"}}', 'answered "taken":false', 'rest 5000', 'call Relay {"port":"0"}', 'rest 200']
    env = rig.env_of(root) | {"BAUDE_QUIET": "1", "BAUDE_BLOOD_HOME": str(root / "own"), "BAUDE_DRIVE": "\n".join(drive)}
    exe = HERE.parent / "desktop/baude"
    p = subprocess.Popen(rig.boxed(root, [exe]), cwd=root, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    try:
        until = time.monotonic() + 15
        while True:
            c = http.client.HTTPConnection("127.0.0.1", port, timeout=3)
            try:
                c.connect()
                break
            except ConnectionRefusedError:
                assert p.poll() is None and time.monotonic() < until
                time.sleep(.1)
        for host, url, expected in [("example.invalid", "/auth/callback?state=test", 400),
                                    (f"localhost:{port}", "/other", 404),
                                    (f"localhost:{port}", "/auth/callback?state=test", 502)]:
            c.request("GET", url, headers={"Host": host})
            reply = c.getresponse()
            assert reply.status == expected, reply.status
            assert reply.getheader("Cache-Control") == "no-store"
            reply.read()
            c.close()
        out = p.communicate(timeout=12)[0]
        assert p.returncode == 0, [x[:100] for x in out.splitlines() if b"FAILED" in x or b"taken" in x]
    finally:
        if p.poll() is None:
            p.kill()
            p.wait()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory(dir="/tmp") as tmp:
        check(pathlib.Path(tmp))
