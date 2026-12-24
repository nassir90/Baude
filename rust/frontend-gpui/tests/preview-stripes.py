#!/usr/bin/env python3
"""Write crop fixtures into a new directory for two --scene md: snapshots.

With an isolated profile, run the snapshot binary for each name with
--cwd DIR --scene "md:[NAME](DIR/NAME.png)" --scene wait:4000
--snapshot "PREFIX-NAME.png" --size 1100x720. DIR must be absolute.
Then run from rust/ with PREVIEW_SHOTS=PREFIX
cargo test -p frontend-gpui --lib --features runtime-shaders
striped_previews_crop_from_both_ends -- --ignored --nocapture
"""
import pathlib
import struct
import sys
import zlib

root = pathlib.Path(sys.argv[1]).absolute()
root.mkdir()


def chunk(kind, data):
    return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))


def stripe(width, height, vertical):
    red, cyan = bytes((228, 58, 47)), bytes((24, 193, 210))

    def row(y):
        if vertical:
            end = red * (width * 35 // 100)
            return b"\0" + end + cyan * (width * 30 // 100) + end
        return b"\0" + (cyan if height * 35 <= y * 100 < height * 65 else red) * width

    pixels = b"".join(row(y) for y in range(height))
    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header)
            + chunk(b"IDAT", zlib.compress(pixels, 1)) + chunk(b"IEND", b""))


(root / "portrait.png").write_bytes(stripe(320, 800, False))
(root / "banner.png").write_bytes(stripe(1200, 240, True))
