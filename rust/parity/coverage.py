#!/usr/bin/env python3
"""List the parity ledger's live rows that no merged Rust PR has ticked yet.

A Rust PR ticks rows with a line in its body:  Parity: P124-1, P131-2, B-7
Rows in area "process" are never counted. See README.md beside this file.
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
PARITY = re.compile(r"^\s*Parity:\s*(.+)$", re.I | re.M)
ROW_ID = re.compile(r"\b(?:P\d+-\d+|B-\d+)\b")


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


def ticks(bodies):
    """Row id -> the merged PRs whose Parity lines name it."""
    found = {}
    for number, body in bodies.items():
        for line in PARITY.findall(body):
            for rid in ROW_ID.findall(line):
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
    args = ap.parse_args()

    rows = load_ledger(args.ledger)
    by_id = {r["id"]: r for r in rows}
    ticked = ticks(merged_bodies(args.repo, args.prs_json))

    for rid in sorted(ticked):
        if rid not in by_id:
            print(f"warning: {rid} (ticked by {sorted(ticked[rid])}) isn't in the ledger", file=sys.stderr)
        elif by_id[rid]["overridden_by"] is not None:
            print(f"warning: {rid} (ticked by {sorted(ticked[rid])}) was overridden by "
                  f"#{by_id[rid]['overridden_by']}", file=sys.stderr)

    counted = [r for r in rows if r["overridden_by"] is None and r["area"] != "process"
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
