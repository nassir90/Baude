"""What a chat's turn looks at, small: a frame of its browser's page and its terminal's last lines."""
import base64, hashlib, json, socket, threading, uuid

from hosts.chats import NOT_YET, _say

SPACE = uuid.UUID("6b1f0d3e-3c4e-4f51-9b0e-7a1e5e6d2c11")
SCREEN = "$ make clocks\n\nwinding   \n" + "tick " * 20 + "\n\nfour\nfive\nsix\n   \n"


class _Program:
    """A stand-in for Emission's or Multiplex's process: at its socket, what it's asked and the lines it says."""

    def __init__(self, path, *says):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.parent.chmod(0o700)
        self.asked, self.says, self.s = [], says, socket.socket(socket.AF_UNIX)
        self.s.bind(str(path))
        self.s.listen()
        threading.Thread(target=self.serve, daemon=True).start()

    def serve(self):
        while True:
            try:
                c, _ = self.s.accept()
            except OSError:
                return
            with c:
                self.asked.append(json.loads(c.makefile().readline()))
                for line in self.says:
                    c.sendall(json.dumps(line).encode() + b"\n")


def _emission(side, chat, folder):
    """Where the Emission of a chat's own browser is."""
    data, pid = side.root / "data/baude" / folder, uuid.uuid5(SPACE, "bot:" + chat)
    return side.root / "run" / folder / (hashlib.sha1(f"{data}\0{pid}".encode()).hexdigest()[:20] + ".sock")


def looked(t):
    "a working chat's page and terminal, small: none till it looks at them, fetched once for all who ask, none if they've gone"
    s = t.id("clock")
    t.ask("peek", session=s)
    frame = {"jpeg": base64.b64encode(b"a page").decode(), "w": 240, "h": 150, "tab": "t1"}
    pages = [_Program(_emission(side, "chats", name), {"tabs": []}, frame) for side, name in zip(t.sides, ("emission", "emission-blood"))]
    screens = [_Program(side.root / f"run/{name}/4321.sock", {"screen": SCREEN}) for side, name in zip(t.sides, ("multiplex", "multiplex-blood"))]
    t.ask("attach", session=s, live=True, but=NOT_YET)
    _say(t, s, "LOOKS 30")
    for c in t.conns:
        c.told(2)
    got = t.ask("peek", session=s)
    if not (got.get("browser") and got.get("terminal")):
        t.bad.append(f"the Rust host has nothing to show: {got}")
    t.ask("peek", session=s)
    t.eq("what the browser was asked", *(p.asked for p in pages))
    t.eq("what the terminal was asked", *(p.asked for p in screens))
    for p in [*pages, *screens]:
        p.s.close()
    # (another program's gone meanwhile: there's nothing, and no error)
    for c in t.conns:
        c.told(3)
    t.ask("peek", session=s)
