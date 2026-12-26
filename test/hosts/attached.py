"""Files of any size sent for a chat's agent. (The Rust host beside ours is of before: only ours is asked.)"""
import base64, hashlib, json, os, stat

from hosts.chats import NOT_YET, _say, _turn

FILE = "aaaaaaaa-0000-4000-8000-000000000001"


def _is(t, what, got, **wanted):
    wrong = {k: got.get(k) for k, v in wanted.items() if got.get(k) != v}
    if wrong:
        t.bad.append(f"{what}: {wrong}, not {({k: wanted[k] for k in wrong})}")


def sent(t):
    "a file sent in pieces, many at once: whole at the end, its agent's to read unasked, and gone with its chat"
    ours, side, s = t.conns[1], t.sides[1], t.id("scratch")
    if ours.ask({"op": "hello"})["server"].get("takes_files") is not True:
        t.bad.append("hello doesn't say it takes files")
    data = os.urandom(3_000_000)
    piece = lambda at, n=262_144, **more: {"op": "attach_file", "session": s, "id": FILE, "name": "../a room.bin", "size": len(data), "offset": at, "data": base64.b64encode(data[at:at + n]).decode(), **more}
    _is(t, "asked how much is there", ours.ask({"op": "attach_file", "session": s, "id": FILE, "name": "../a room.bin", "size": len(data)}), op="file_attached", have=0, path=None)
    _is(t, "one from too far on", ours.ask(piece(500)), have=0)
    at = list(range(0, len(data), 262_144))
    for n in at[:-1]:
        ours.send(piece(n))
    done = ours.ask(piece(at[-1], sha256=hashlib.sha256(data).hexdigest()))
    path = side.data / "attachments" / s / "a_room.bin"
    _is(t, "the last piece", done, op="file_attached", have=len(data), path=str(path))
    if path.read_bytes() != data or stat.S_IMODE(path.stat().st_mode) != 0o600:
        t.bad.append("what's on the disk isn't what was sent, or others may read it")
    _is(t, "said again", ours.ask(piece(at[-1], sha256=hashlib.sha256(data).hexdigest())), have=len(data), path=str(path))
    _is(t, "no such chat", ours.ask({**piece(0), "session": "99999999-2222-4333-8444-555555555555"}), op="error")
    _is(t, "an id that isn't one", ours.ask({**piece(0), "id": "../x"}), op="error")
    _is(t, "not base64", ours.ask({**piece(0), "id": FILE[:-1] + "2", "data": "!"}), op="error")
    ours.ask({"op": "delete", "session": s})
    if path.exists():
        t.bad.append("a deleted chat's files are still there")
