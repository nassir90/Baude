#!/usr/bin/env python3
"""Baude's app logos (the SVGs its --install wrote) as Windows .ico files, and apps.json: what to make shortcuts for.
Usage: mkico.py OUTDIR"""
import configparser
import glob
import json
import os
import shlex
import struct
import sys

import gi
gi.require_version("GdkPixbuf", "2.0")
from gi.repository import GdkPixbuf

APPS = ("baude", "record", "emission", "multiplex")
share = os.path.join(os.environ.get("XDG_DATA_HOME") or os.path.expanduser("~/.local/share"))
out = sys.argv[1]
os.makedirs(out, exist_ok=True)


def ico(svg, dest):
    """A one-image icon: the logo at 256 px, as the PNG an .ico may hold."""
    pixbuf = GdkPixbuf.Pixbuf.new_from_file_at_size(svg, 256, 256)
    ok, png = pixbuf.save_to_bufferv("png", [], [])
    if not ok:
        raise OSError(f"couldn't render {svg}")
    with open(dest, "wb") as f:
        f.write(struct.pack("<HHH", 0, 1, 1))
        f.write(struct.pack("<BBBBHHII", 0, 0, 0, 0, 1, 32, len(png), 22))  # (0 x 0: 256 x 256)
        f.write(png)


apps = []
for path in sorted(glob.glob(os.path.join(share, "applications", "*.desktop"))):
    entry = configparser.ConfigParser(interpolation=None, strict=False)
    entry.optionxform = str
    try:
        entry.read(path)
        d = entry["Desktop Entry"]
        command = os.path.basename(shlex.split(d.get("Exec", ""))[0])
    except (configparser.Error, KeyError, IndexError, ValueError):
        continue
    if command not in APPS:
        continue
    icon = d.get("Icon", "")
    svg = icon if os.path.isabs(icon) else os.path.join(share, "icons", "hicolor", "scalable", "apps", icon + ".svg")
    name = None
    if os.path.exists(svg):
        name = command + ".ico"
        ico(svg, os.path.join(out, name))
    apps.append({"command": command, "name": d.get("Name", command.title()), "comment": d.get("Comment", ""),
                 "icon": name})

apps.sort(key=lambda a: APPS.index(a["command"]))
with open(os.path.join(out, "apps.json"), "w") as f:
    json.dump(apps, f, indent=1)
print(f"{len(apps)} apps: " + ", ".join(a["command"] for a in apps))
