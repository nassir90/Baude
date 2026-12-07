#!/usr/bin/env python3
"""List the parity ledger's live rows that no merged Rust PR has ticked yet.

A Rust PR ticks rows with a line in its body:  Parity: P124-1, P131-2, B-7
The list may go on over the next lines, or be written as bullets; the "Parity:" key is matched in any case, at the
start of a line or of a bullet. Rows in area "process" are never counted. See README.md beside this file.

--web is the Web column: Baude for the Web's state, ticked with "Web:" lines the same way, over the rows a browser
head must have (WEB_AREAS: not the daemon's, the phone's own, the build's or the process's).
"""
import argparse
import json
import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
LEDGER = os.path.join(HERE, "ledger.jsonl")
REPO = "nassir90/Baude"
AREAS = ("daemon", "desktop", "Record", "Emission", "Multiplex", "phone-only", "theme", "build", "process")
WEB_AREAS = ("desktop", "Record", "Emission", "Multiplex", "theme")
BULLET = r"^\s*(?:[-*+]\s+)?"
KEYS = {"parity": re.compile(BULLET + r"parity:\s*(.*)$", re.I), "web": re.compile(BULLET + r"web:\s*(.*)$", re.I)}
ROW_ID = re.compile(r"\b(?:P\d+-\d+|B-\d+)\b")
ONLY_IDS = re.compile(BULLET + r"(?:(?:P\d+-\d+|B-\d+)[\s,;]*)+$")


def load_ledger(path):
    with open(path, encoding="utf-8") as f:
        return [json.loads(line) for line in f if line.strip()]


def merged_bodies(repo, prs_json):
    if prs_json:
        with open(prs_json, encoding="utf-8") as f:
            prs = json.load(f)
    else:
        out = subprocess.run(
            ["gh", "pr", "list", "--repo", repo, "--state", "merged", "--limit", "5000",
             "--json", "number,body"],
            check=True, capture_output=True, text=True).stdout
        prs = json.loads(out)
    return {p["number"]: p.get("body") or "" for p in prs}


def ticks(bodies, column="parity"):
    """Row id -> the merged PRs whose Parity lines (or Web lines, for the Web column) name it."""
    key = KEYS[column]
    found = {}
    for number, body in bodies.items():
        lines = body.splitlines()
        i = 0
        while i < len(lines):
            m = key.match(lines[i])
            i += 1
            if not m:
                continue
            said = ROW_ID.findall(m.group(1))
            while i < len(lines) and ONLY_IDS.match(lines[i]):  # (the list wrapped, or as bullets)
                said += ROW_ID.findall(lines[i])
                i += 1
            for rid in said:
                found.setdefault(rid, set()).add(number)
    return found


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--ledger", default=LEDGER)
    ap.add_argument("--repo", default=REPO)
    ap.add_argument("--prs-json", help="merged PRs as gh's JSON (number, body) instead of asking GitHub")
    ap.add_argument("--area", action="append", help="only these areas (repeatable)")
    ap.add_argument("--json", action="store_true", help="print the open rows as JSON lines")
    ap.add_argument("--summary", action="store_true", help="only the counts per area")
    ap.add_argument("--web", action="store_true", help="the Web column: Baude for the Web's rows and its Web: ticks")
    args = ap.parse_args()

    rows = load_ledger(args.ledger)
    by_id = {r["id"]: r for r in rows}
    known = set(AREAS) | {r["area"] for r in rows}
    for a in args.area or ():
        if a not in known:
            ap.error(f"unknown area {a!r}: one of {', '.join(sorted(known))}")
    bodies = merged_bodies(args.repo, args.prs_json)
    if not any(b.strip() for b in bodies.values()):
        print(f"warning: read no PR bodies ({len(bodies)} merged PRs): nothing can count as ticked", file=sys.stderr)
    ticked = ticks(bodies, "web" if args.web else "parity")

    for rid in sorted(ticked):
        if rid not in by_id:
            print(f"warning: {rid} (ticked by {sorted(ticked[rid])}) isn't in the ledger", file=sys.stderr)
        elif by_id[rid]["overridden_by"] is not None:
            print(f"warning: {rid} (ticked by {sorted(ticked[rid])}) was overridden by "
                  f"#{by_id[rid]['overridden_by']}", file=sys.stderr)

    counted = [r for r in rows if r["overridden_by"] is None and r["area"] != "process"
               and (not args.web or r["area"] in WEB_AREAS)
               and (not args.area or r["area"] in args.area)]
    open_rows = [r for r in counted if r["id"] not in ticked]

    areas = sorted({r["area"] for r in counted})
    if args.summary or not args.json:
        for a in areas:
            total = sum(r["area"] == a for r in counted)
            left = sum(r["area"] == a for r in open_rows)
            print(f"{a:12} {total - left:4} of {total:4} ticked", file=sys.stderr if not args.summary else sys.stdout)
        done = len(counted) - len(open_rows)
        print(f"{'all':12} {done:4} of {len(counted):4} ticked",
              file=sys.stderr if not args.summary else sys.stdout)
        if args.summary:
            return 0 if not open_rows else 1
    for r in open_rows:
        if args.json:
            print(json.dumps(r, ensure_ascii=False))
        else:
            ui = f"  [{r['schema_ui']}]" if r["schema_ui"] else ""
            pr = f"#{r['pr']}" if r["pr"] else "baseline"
            print(f"{r['id']:9} {r['area']:11} {pr:9} {r['feature']}{ui}")
    return 0 if not open_rows else 1


if __name__ == "__main__":
    sys.exit(main())
