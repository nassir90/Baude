#!/usr/bin/env python3
"""Replays cases/ against a daemon and reports where it answers otherwise than the Python daemon did.

    rust/contract/run.py --daemon "<command>"     (default: the Python daemon, baude_headless.py serve)

Each case starts the daemon in a fresh sandbox (sandbox.py: temp HOME and XDG folders, a short runtime folder, fakes
for claude and the rest), sends each step's request and compares the answers carrying its req, normalised as
cases.py says, with the recorded ones; an event every recording saw that this run didn't is a difference too. The
command gets --state, --socket, --name and --group, after {serve} if it has that word, else at its end. At the end:
the cases and steps that differ, and the requests covered against inventory.json."""
import argparse
import json
import os
import shlex
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
import cases  # noqa: E402
import driver  # noqa: E402
import sandbox  # noqa: E402


def replay(case, command, keep=False):
    """[(step index, what differs)] for case run against command."""
    d = driver.Driver(command, label="p")
    problems = []
    try:
        d.setup(case["setup"])
        for i, step in enumerate(case["steps"]):
            wait = step["wait"]
            if step["send"].get("op") == "_bind_file":
                try:
                    d.bind_file(step["send"]["path"], step["daemon"], step["conn"])
                except (OSError, ValueError) as e:
                    problems.append((i, "_bind_file", [("", "the file", str(e))]))
                    break
                continue
            if step["send"].get("op") == "_stop_daemon":
                d.stop_daemon(step["daemon"])
                continue
            try:
                got, events = d.step(step["send"], daemon=step["daemon"], conn=step["conn"],
                                     answers=wait["answers"], until=wait.get("until"), quiet=0.3, normalised=True,
                                     timeout=wait.get("timeout", driver.TIMEOUT))
            except (OSError, RuntimeError) as e:
                problems.append((i, step["send"].get("op"), [("", "a connection", f"{type(e).__name__}: {e}")]))
                break
            want = step["answers"]
            have = d.steps[-1]["answers"]
            diffs = []
            if step.get("answers_vary"):
                have = have[:len(want)]
            if len(have) != len(want):
                diffs.append(("answers", [a.get("op") for a in want], [a.get("op") for a in have]))
            for a, (w, h) in enumerate(zip(want, have)):
                diffs.extend((f"answers[{a}]{p}", x, y) for p, x, y in cases.diff(w, h))
            seen = set(d.steps[-1]["events"])
            for missing in sorted(set(step["events"]) - seen):
                diffs.append(("events", missing, "(not sent)"))
            if diffs:
                problems.append((i, step["send"].get("op"), diffs))
    finally:
        d.close(keep)
    return problems


SCHEMA_REFUSALS = ("unsupported_operation", "invalid_data_type")


def coverage(selected):
    inv = cases.load(os.path.join(HERE, "inventory.json"))
    requests = {r["op"] for r in inv["requests"]}
    sent, ok = set(), set()
    for case in selected:
        for step in case["steps"]:
            op = step["send"].get("op")
            if op in requests:
                sent.add(op)
                if not any(a.get("code") in SCHEMA_REFUSALS for a in step["answers"]):
                    ok.add(op)
    return requests, sent, ok


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--daemon", help="the daemon's command (a shell-quoted string)")
    ap.add_argument("--only", help="cases by name, with commas")
    ap.add_argument("--keep", action="store_true", help="leave each case's sandbox")
    ap.add_argument("--json", help="write the report here as JSON too")
    args = ap.parse_args()
    command = shlex.split(args.daemon) if args.daemon else sandbox.PYTHON_DAEMON
    paths = sorted(os.path.join(HERE, "cases", f) for f in os.listdir(os.path.join(HERE, "cases"))
                   if f.endswith(".json") and not f.startswith("_"))
    selected = [cases.load(p) for p in paths]
    if args.only:
        selected = [c for c in selected if c["name"] in args.only.split(",")]
    report, failed = [], 0
    for case in selected:
        problems = replay(case, command, args.keep)
        steps = len(case["steps"])
        print(f"{'ok  ' if not problems else 'DIFF'} {case['name']}: {steps} steps"
              + (f", {len(problems)} differ" if problems else ""), flush=True)
        for i, op, diffs in problems:
            for path, want, got in diffs[:8]:
                print(f"       step {i} ({op}) {path}: want {json.dumps(want)[:160]}, got {json.dumps(got)[:160]}")
            if len(diffs) > 8:
                print(f"       step {i} ({op}): {len(diffs) - 8} more")
        failed += bool(problems)
        report.append({"case": case["name"], "steps": steps,
                       "problems": [{"step": i, "op": op, "diffs": diffs} for i, op, diffs in problems]})
    requests, sent, ok = coverage(selected)
    print(f"\n{len(selected) - failed}/{len(selected)} cases the same; requests sent {len(sent)}/{len(requests)} "
          f"of the inventory, {len(ok)} of them past the schema's checks")
    if missing := sorted(requests - sent):
        print("never sent: " + ", ".join(missing))
    if args.json:
        with open(args.json, "w") as f:
            json.dump({"cases": report, "requests": len(requests), "sent": sorted(sent), "taken": sorted(ok)}, f,
                      indent=1)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
