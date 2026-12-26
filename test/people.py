"""The people of a rig with several on it: made up, as are their pictures, which are drawn here. Ada is you; Workshop is hers, Attic is Sam's."""
import base64, hashlib, math, struct, zlib


def portrait(size, ground, shirt, hair, skin, long):
    """A head and shoulders in flat colours."""
    def at(x, y):
        in_ = lambda cx, cy, rx, ry: ((x - cx) / rx) ** 2 + ((y - cy) / ry) ** 2 <= 1
        if in_(0.5, 0.45, 0.17, 0.21) and not (y < 0.33 + 0.10 * math.sin(6 * x)):
            return skin
        if in_(0.5, 0.40, 0.23, 0.25) and y < 0.52 or long and in_(0.5, 0.55, 0.25, 0.27) and y < 0.76:
            return skin if 0.44 < x < 0.56 and 0.6 < y else hair
        if 0.44 < x < 0.56 and 0.6 < y < 0.75:
            return skin
        return shirt if in_(0.5, 1.02, 0.40, 0.32) else ground
    n, rows = 3, []
    for j in range(size):
        row = bytearray(b"\0")
        for i in range(size):
            c = [at((i + (a + 0.5) / n) / size, (j + (b + 0.5) / n) / size) for a in range(n) for b in range(n)]
            row += bytes(round(sum(v[k] for v in c) / len(c)) for k in range(3))
        rows.append(bytes(row))
    part = lambda kind, data: struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    return b"\x89PNG\r\n\x1a\n" + part(b"IHDR", struct.pack(">IIBBBBB", size, size, 8, 2, 0, 0, 0)) + part(b"IDAT", zlib.compress(b"".join(rows), 9)) + part(b"IEND", b"")


def made(name, color, machine, *looks):
    key = hashlib.sha256(f"{name} of the rig".encode()).digest()
    b = bytearray(hashlib.sha256(key).digest()[:16])
    b[6], b[8] = b[6] & 15 | 0x80, b[8] & 0x3F | 0x80
    h, png = b.hex(), portrait(128, *looks)
    return {"id": f"{h[:8]}-{h[8:12]}-{h[12:16]}-{h[16:20]}-{h[20:]}", "name": name, "color": color, "key": base64.b64encode(key).decode(), "machines": [machine],
            "picture": hashlib.sha256(png).hexdigest(), "bytes": base64.b64encode(png).decode()}


ADA = made("Ada", "#2F7F79", "workshop", (142, 196, 190), (38, 92, 90), (62, 42, 34), (236, 196, 168), True)
SAM = made("Sam", "#C4572E", "attic", (238, 178, 136), (120, 56, 36), (34, 28, 28), (150, 104, 76), False)
MINA = made("Mina", "#7B55C7", "minas-laptop", (196, 180, 236), (84, 60, 140), (28, 24, 40), (214, 168, 136), True)
PEOPLE = [ADA, SAM, MINA]


def by_name(who):
    return next(p for p in PEOPLE if p["name"] == who)


def head(who, owner):
    """What a host puts over a message of an operator who isn't the chat's: what its agent's told of it."""
    return f'<baude-sender name="{who["name"]}" operator="{who["id"]}" kind="operator">This is from {who["name"]}, not from {owner["name"]}, whose chat it is.</baude-sender>\n\n'
