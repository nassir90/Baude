"""BAUDE_DAEMON=.tmp/baude-daemon python3 -I test/originals.py — the scripted agent's copy of each photo."""
import base64, contextlib, hashlib, os, pathlib, re, sys, uuid
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import rig
from harness_test import send, until

def exercise(r, h):
    photo = rig.png(4000, 3000, (90, 140, 200))
    preview = rig.png(1568, 1176, (90, 140, 200))
    encode = lambda b: base64.b64encode(b).decode()
    def upload(data):
        result = h.ask('attach_file', session=r.ids['scratch'], id=str(uuid.uuid4()), name='../lamp.png',
                       size=len(data), data=encode(data), sha256=hashlib.sha256(data).hexdigest())
        return result['path']
    original = upload(photo)
    assert upload(photo) == original
    for label, supplied, expected in [('new', original, photo), ('legacy', '', preview), ('outside', '/elsewhere/lamp.png', preview)]:
        image = dict(type='image', source=dict(type='base64', media_type='image/png', data=encode(preview)))
        if supplied:
            image['original'] = supplied
        prompt = 'inspect lamp ' + label
        send(h, r.ids['scratch'], [image, dict(type='text', text=prompt)])
        blocks = until(lambda: next((row['message']['content'] for row in r.said('scratch')
                                    if row.get('type') == 'user' and prompt in str(row)), None), prompt)
        assert [b['source'] for b in blocks if b['type'] == 'image'] == [image['source']]
        paths = re.findall(r'<path>([^<]+)</path>', str(blocks))
        assert len(paths) == 1, str(blocks)[-300:]
        file = pathlib.Path(paths[0])
        assert r.root.resolve() in file.resolve().parents and file.parent.name == r.ids['scratch']
        assert file.stat().st_mode & 0o777 == 0o600 and file.parent.stat().st_mode & 0o777 == 0o700
        assert file.read_bytes() == expected
        assert ("original file" if label == "new" else "copy of the inline picture") in str(blocks)
        print(label, file.name, hashlib.sha256(expected).hexdigest())
        until(lambda: h.chats()[r.ids["scratch"]]["state"] not in ("working", "waiting"), "turn end")

    second = upload(b"second")
    prompt = "compare both"
    content = [dict(image, original=path) for path in (original, second)]
    send(h, r.ids["scratch"], content + [dict(type="text", text=prompt)])
    blocks = until(lambda: next((row["message"]["content"] for row in r.said("scratch")
                                if row.get("type") == "user" and prompt in str(row)), None), prompt)
    for i, path in enumerate([original, second]):
        assert set(blocks[i * 2]) == {"type", "source"}
        assert blocks[i * 2 + 1]["text"] == f"<baude-original>The original file of the picture above is at <path>{path}</path>.</baude-original>"

if __name__ == '__main__':
    assert os.getenv('BAUDE_DAEMON')
    rig.turn('originals')
    r = rig.Rig(f'originals{os.getpid()}')
    try:
        r.up(owner=os.getpid())
        with contextlib.closing(r.host()) as h:
            exercise(r, h)
    finally:
        r.down()
