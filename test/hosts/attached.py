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
    _is(t, "read for its chat", ours.ask({"op": "read_file", "session": s, "path": str(path), "limit": 9}), data=base64.b64encode(data[:9]).decode())
    for what, more in (("another chat", {"session": t.id("clock")}), ("no chat", {})):
        if "error" not in ours.ask({"op": "read_file", "path": str(path), "limit": 9, **more}):
            t.bad.append(f"read for {what}")
    if "error" not in ours.ask({"op": "read_file", "session": s, "path": f"{path.parent}/../../sessions/{s}.json", "limit": 9}):
        t.bad.append("the host's own files are read by way of a chat's")
    _is(t, "no such chat", ours.ask({**piece(0), "session": "99999999-2222-4333-8444-555555555555"}), op="error")
    _is(t, "an id that isn't one", ours.ask({**piece(0), "id": "../x"}), op="error")
    _is(t, "not base64", ours.ask({**piece(0), "id": FILE[:-1] + "2", "data": "!"}), op="error")
    ours.ask({"op": "delete", "session": s})
    if path.exists():
        t.bad.append("a deleted chat's files are still there")


def queued_film(t):
    "a video named in a message put in a busy chat's queue: its agent is given frames of it, with their times, when the queue goes"
    import side, subprocess, time
    from hosts.chats import _ended
    ours, s = t.conns[1], t.id("clock")
    clip = t.sides[1].root / "clip-made.mp4"
    subprocess.run([side.FFMPEG, "-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=s=320x240:d=3:r=10", "-pix_fmt", "yuv420p", str(clip)], check=True)
    data = clip.read_bytes()
    done = ours.ask({"op": "attach_file", "session": s, "id": FILE, "name": "clip.mp4", "size": len(data), "offset": 0, "data": base64.b64encode(data).decode(), "sha256": hashlib.sha256(data).hexdigest()})
    if not done.get("path"):
        t.bad.append(f"the video wasn't kept: {done}")
        return
    ours.ask({"op": "attach", "session": s, "live": True})
    ours.ask({"op": "input", "session": s, "msg": {"type": "user", "message": {"role": "user", "content": "STEPS 6 0.4"}}})
    words = f"look at the clip\n\nAttached file: [clip.mp4](<{done['path']}>) (40 KB)"
    ours.ask({"op": "queue", "session": s, "add": [{"id": "00000009-2222-4333-8444-555555555555", "text": words, "content": words}]})
    _ended(ours, 2)
    rows = []
    for _ in range(40):
        rows = [x for f in t.sides[1].root.rglob(f"{s}.jsonl") for x in f.read_text().splitlines() if "look at the clip" in x and '"user"' in x]
        if rows:
            break
        time.sleep(0.5)
    row = json.loads(rows[-1]) if rows else {}
    blocks = row.get("message", {}).get("content", [])
    blocks = blocks if isinstance(blocks, list) else []
    film = next((b["text"] for b in blocks if b.get("type") == "text" and b["text"].startswith("<baude-film")), "")
    frames = sum(b.get("type") == "image" for b in blocks)
    if not film or frames < 2 or done["path"] not in film or not any(b.get("type") == "text" and b["text"].startswith("<baude-frame>0:0") for b in blocks):
        t.bad.append(f"its agent wasn't given frames of the queued video: {film[:300]!r}, {frames} frames, of {json.dumps(row)[:400]}")
