"""A picture's kind and size from its first bytes, without decoding it (PNG, JPEG, GIF, WebP, and an MP4's video): the
one reading of image headers every app's code asks (the Inbox's pictures, avatars, image viewers, the host's checks).
Standard library only, no GTK."""
import struct

_KINDS = (  # (a picture's kind, by how its bytes begin)
    (b"\x89PNG\r\n\x1a\n", "image/png"), (b"\xff\xd8\xff", "image/jpeg"), (b"GIF87a", "image/gif"),
    (b"GIF89a", "image/gif"))
EXTENSIONS = {"image/png": ".png", "image/jpeg": ".jpg", "image/gif": ".gif", "image/webp": ".webp",
              "video/mp4": ".mp4"}


def mime_of(data):
    """What data is, by its first bytes (image/png, image/jpeg, image/gif, image/webp, video/mp4), or None."""
    for head, mime in _KINDS:
        if data.startswith(head):
            return mime
    if data[:4] == b"RIFF" and data[8:12] == b"WEBP":
        return "image/webp"
    if len(data) >= 12 and data[4:8] == b"ftyp":
        return "video/mp4"
    return None


def size_of(data, mime=None):
    """(width, height) a picture's header says (mime: what it is, found from its bytes if not given), or None."""
    mime = mime or mime_of(data)
    try:
        if mime == "image/png" and data[12:16] == b"IHDR":
            return struct.unpack(">II", data[16:24])
        if mime == "image/gif":
            return struct.unpack("<HH", data[6:10])
        if mime == "image/jpeg":
            i = 2
            while i + 9 < len(data):
                if data[i] != 0xFF:
                    i += 1
                    continue
                marker = data[i + 1]
                if marker == 0xFF:  # (a fill byte before a marker)
                    i += 1
                    continue
                if 0xC0 <= marker <= 0xCF and marker not in (0xC4, 0xC8, 0xCC):  # (a frame's start says its size)
                    h, w = struct.unpack(">HH", data[i + 5:i + 9])
                    return w, h
                i += 2 + struct.unpack(">H", data[i + 2:i + 4])[0]
        if mime == "image/webp":
            if data[12:16] == b"VP8X":
                return (int.from_bytes(data[24:27], "little") + 1, int.from_bytes(data[27:30], "little") + 1)
            if data[12:16] == b"VP8 ":
                w, h = struct.unpack("<HH", data[26:30])
                return w & 0x3FFF, h & 0x3FFF
            if data[12:16] == b"VP8L":
                b = int.from_bytes(data[21:25], "little")
                return (b & 0x3FFF) + 1, ((b >> 14) & 0x3FFF) + 1
        if mime == "video/mp4":
            return mp4_size(data)
    except (struct.error, IndexError):
        pass
    return None


def _boxes(data, start, end):
    """An MP4's boxes from start to end: (type, where its insides start, where it ends)."""
    i = start
    while i + 8 <= end:
        size, kind = struct.unpack(">I4s", data[i:i + 8])
        head = 8
        if size == 1:
            size, head = struct.unpack(">Q", data[i + 8:i + 16])[0], 16
        elif size == 0:
            size = end - i
        if size < head:
            return
        yield kind, i + head, min(i + size, end)
        i += size


def mp4_size(data):
    """(width, height) an MP4's video is shown at (its first track with a size: tkhd's, turned a quarter as its matrix
    has it, as a phone's portrait clip is), or None."""
    for kind, at, end in _boxes(data, 0, len(data)):
        if kind != b"moov":
            continue
        for trak, t_at, t_end in _boxes(data, at, end):
            if trak != b"trak":
                continue
            for box, b_at, _b_end in _boxes(data, t_at, t_end):
                if box != b"tkhd":
                    continue
                m = b_at + (52 if data[b_at] == 1 else 40)  # (its matrix, past version 1's 64-bit times or 0's)
                a, b = struct.unpack(">ii", data[m:m + 8])
                w, h = (v >> 16 for v in struct.unpack(">II", data[m + 36:m + 44]))
                if w and h:
                    return (h, w) if a == 0 and b != 0 else (w, h)
    return None
