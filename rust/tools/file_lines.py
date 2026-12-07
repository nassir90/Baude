#!/usr/bin/env python3
"""Fail if any source file in the given crates (default: the web client's crates) is longer than 2000 lines."""
import os
import sys

LIMIT = 2000
HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
CRATES = ("baude-server", "client-core", "web")
KINDS = (".rs", ".css", ".js", ".html", ".toml", ".py")


def main(crates):
    long = []
    for crate in crates:
        for folder, dirs, files in os.walk(os.path.join(HERE, crate)):
            dirs[:] = [d for d in dirs if d not in ("target", "dist", "vendor")]
            for name in files:
                if name.endswith(KINDS):
                    path = os.path.join(folder, name)
                    with open(path, encoding="utf-8", errors="replace") as f:
                        count = sum(1 for _ in f)
                    if count > LIMIT:
                        long.append((count, os.path.relpath(path, HERE)))
    for count, path in sorted(long, reverse=True):
        print(f"{path}: {count} lines (at most {LIMIT})")
    return 1 if long else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:] or CRATES))
