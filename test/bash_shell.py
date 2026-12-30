"""BAUDE_DAEMON=.tmp/baude-daemon python3 -I test/bash_shell.py — a host whose person uses zsh gives its agents bash."""
import contextlib, os, pathlib, sys
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
os.environ["SHELL"] = "/bin/zsh"
import rig
from harness_test import send, until

if __name__ == "__main__":
    assert os.getenv("BAUDE_DAEMON")
    rig.turn("bash_shell")
    r = rig.Rig(f"bash{os.getpid()}")
    try:
        r.up(owner=os.getpid())
        with contextlib.closing(r.host()) as h:
            send(h, r.ids["scratch"], [dict(type="text", text='SHELL echo "its shells: $SHELL $CLAUDE_CODE_SHELL"')])
            said = until(lambda: next((str(row) for row in r.said("scratch") if "its shells: /" in str(row)), None), "its shells")
            at = said.split("its shells: ")[1].split("(")[0].split("\\n")[0].split()[:2]
            assert len(at) == 2 and all(x.endswith("/bash") and os.access(x, os.X_OK) for x in at), at
            print("ok", *at)
    finally:
        r.down()
