"""Writes rust/daemon-core/tools/*.json: each of Baude's chat tool servers' tools/list (chat, mesh, emission, multiplex), as
the Python servers list them, which the Rust servers list as they are.

    python3 rust/daemon-core/tools/generate.py           # written
    python3 rust/daemon-core/tools/generate.py --check   # exit 1 if one isn't as it would be written now
"""
import json
import os
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))))
sys.path.insert(0, ROOT)

from baudelib import chattools, emissiontools, meshtools, multiplextools, toolnames  # noqa: E402


def lists():
    """{server: its tools/list's tools}, as each Python server says them."""
    out = {chattools.NAME: meshtools.listed(chattools.SCHEMAS, chattools.NAME),
           meshtools.NAME: meshtools.listed(meshtools.SCHEMAS, meshtools.NAME)}
    for mod, titled in ((emissiontools, True), (multiplextools, False)):
        out[mod.NAME] = [{"name": n, **({"title": t} if titled and (t := toolnames.TITLES[mod.NAME].get(n)) else {}),
                          "description": d,
                          "inputSchema": {"type": "object", "properties": props, **({"required": req} if req else {})}}
                         for n, (d, props, req) in mod.SCHEMAS.items()]
    return out


def main():
    stale = []
    for name, tools in lists().items():
        path = os.path.join(os.path.dirname(os.path.abspath(__file__)), f"{name}.json")
        want = json.dumps(tools, indent=1, ensure_ascii=False) + "\n"
        try:
            with open(path, encoding="utf-8") as f:
                have = f.read()
        except OSError:
            have = None
        if have != want:
            if "--check" in sys.argv:
                stale.append(os.path.relpath(path, ROOT))
            else:
                with open(path, "w", encoding="utf-8") as f:
                    f.write(want)
    if stale:
        print(f"not as rust/daemon-core/tools/generate.py writes them: {', '.join(stale)}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
