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


def replay(case, command, keep=False, checkout=None, beta=None):
    """[(step index, op, [(path, want, got)])] for case run against command (beta: the daemon beta's, if it's
    another). Step None: the case's files."""
    d = driver.Driver(command, label="p", checkout=checkout, commands={"beta": beta} if beta else None)
    problems, unmatched = [], []  # (unmatched: per step, its events missing and extra)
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
            if step["send"].get("op") == "_fixture":
                d.fixture(step["send"]["name"], step["daemon"])
                continue
            if step["send"].get("op") == "_stop_daemon":
                d.stop_daemon(step["daemon"])
                continue
            try:
                d.step(step["send"], daemon=step["daemon"], conn=step["conn"], answers=wait["answers"],
                       until=wait.get("until"), quiet=wait.get("quiet", 0.6), normalised=True,
                       timeout=wait.get("timeout", driver.TIMEOUT), want=step["answers"])
            except (OSError, RuntimeError) as e:
                problems.append((i, step["send"].get("op"), [("", "a connection", f"{type(e).__name__}: {e}")]))
                break
            want, have = step["answers"], d.steps[-1]["answers"]
            most = step.get("answers_most", len(want))
            diffs = []
            if not len(want) <= len(have) <= most:
                diffs.append(("answers", [a.get("op") for a in want], [a.get("op") for a in have]))
            for a, (w, h) in enumerate(zip(want, have)):
                diffs.extend((f"answers[{a}]{p}", x, y) for p, x, y in cases.diff(w, h))
            missing, extra = cases.match_events(step["events"], d.steps[-1]["events"])
            unmatched.append((i, step["send"].get("op"), missing, extra, step["events"]))
            if diffs:
                problems.append((i, step["send"].get("op"), diffs))
        else:
            problems.extend(_events(unmatched))
            if "files" in case:
                if diffs := cases.match_files(case["files"], d.files()):
                    problems.append((None, "files", diffs))
            late = sorted(cases.canon({"req": m.get("req"), "op": m.get("op")}) for m in d.late)
            if sorted(set(late)) != case.get("late", []):
                problems.append((None, "late answers", [("", case.get("late", []), sorted(set(late)))]))
    finally:
        d.close(keep)
    return sorted(problems, key=lambda p: (p[0] is None, p[0] or 0))


def _events(unmatched):
    """The events that differ, once one that came a step early or late (the same event, missing from one step and
    extra in the next or the one before) is taken as matched."""
    pool = {}  # (every listing the case recorded, by kind: a coalesced one's shape is checked against them all)
    for _i, _o, _m, _x, w in unmatched:
        for sig in cases.COALESCED:
            pool.setdefault(sig, []).extend(w.get(sig, {}).get("bodies", []))
    for _i, _o, _m, extra, _w in unmatched:
        for e in list(extra):
            sig = cases.signature(e)
            if sig in cases.COALESCED and any(cases.fits_shape(b, e) for b in pool.get(sig, [])):
                extra.remove(e)
    for k, (i, op, missing, extra, _want) in enumerate(unmatched):
        for near in (k - 1, k + 1):
            if not 0 <= near < len(unmatched):
                continue
            other_missing, other_want = unmatched[near][2], unmatched[near][4]
            for e in list(extra):
                sig = cases.signature(e)
                if sig in cases.COALESCED and any(cases.fits_shape(b, e) for b in
                                                  other_want.get(sig, {}).get("bodies", [])):
                    extra.remove(e)
                    continue
                hit = next((m for m in other_missing if m[0] == cases.signature(e) and not cases.diff(m[1], e)), None)
                if hit is not None:
                    other_missing.remove(hit)
                    extra.remove(e)
    out = []
    for i, op, missing, extra, _want in unmatched:
        diffs = []
        for e in list(extra):  # (one sent otherwise than recorded: where it differs from the nearest)
            near = [m for m in missing if m[0] == cases.signature(e)]
            if near:
                best = min(near, key=lambda m: len(cases.diff(m[1], e)))
                missing.remove(best)
                extra.remove(e)
                diffs += [(f"event {best[0]}{p}", w, g) for p, w, g in cases.diff(best[1], e)]
        diffs += [(f"event {sig}", body, "(not sent)") for sig, body in missing]
        for e in extra:
            sig = cases.signature(e)
            bodies = [b for _i, _o, _m, _x, w in unmatched for b in w.get(sig, {}).get("bodies", [])]
            if sig in cases.COALESCED and bodies:
                where = min((cases.shape_diff(b, e) or "" for b in bodies), key=len)
                diffs.append((f"event {sig} (shaped otherwise at {where})", "(not recorded)", e))
            else:
                diffs.append((f"event {sig}", "(not recorded)", e))
        if diffs:
            out.append((i, op, diffs))
    return out


SCHEMA_REFUSALS = ("unsupported_operation", "invalid_data_type")


def coverage(selected):
    """The inventory's requests; those sent; those answered other than by the schema's refusal; those answered
    without any error (a real success)."""
    inv = cases.load(os.path.join(HERE, "inventory.json"))
    requests = {r["op"] for r in inv["requests"]}
    sent, past, ok = set(), set(), set()
    for case in selected:
        for step in case["steps"]:
            op = step["send"].get("op")
            if op in requests:
                sent.add(op)
                if not any(a.get("code") in SCHEMA_REFUSALS for a in step["answers"]):
                    past.add(op)
                if not any(a.get("op") == "error" or a.get("error") for a in step["answers"]):
                    ok.add(op)
    return requests, sent, past, ok


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    ap.add_argument("--daemon", help="the daemon's command (a shell-quoted string)")
    ap.add_argument("--beta-daemon", help="the second daemon's command, in cases with two (a mesh of mixed daemons: "
                                          "--daemon RUST --beta-daemon PYTHON, and the other way round); "
                                          "'python' for the Python daemon")
    ap.add_argument("--only", help="cases by name, with commas")
    ap.add_argument("--keep", action="store_true", help="leave each case's sandbox")
    ap.add_argument("--json", help="write the report here as JSON too")
    ap.add_argument("--checkout", help="the daemon's checkout, if it isn't this one (said as $CHECKOUT)")
    args = ap.parse_args()
    command = shlex.split(args.daemon) if args.daemon else sandbox.PYTHON_DAEMON
    beta = None if not args.beta_daemon else sandbox.PYTHON_DAEMON if args.beta_daemon == "python" else \
        shlex.split(args.beta_daemon)
    paths = sorted(os.path.join(HERE, "cases", f) for f in os.listdir(os.path.join(HERE, "cases"))
                   if f.endswith(".json") and not f.startswith("_"))
    selected = [cases.load(p) for p in paths]
    if args.only:
        selected = [c for c in selected if c["name"] in args.only.split(",")]
    report, failed = [], 0
    for case in selected:
        problems = replay(case, command, args.keep, args.checkout, beta)
        steps = len(case["steps"])
        print(f"{'ok  ' if not problems else 'DIFF'} {case['name']}: {steps} steps"
              + (f", {len(problems)} differ" if problems else ""), flush=True)
        for i, op, diffs in problems:
            where = f"step {i}" if i is not None else "end"
            for path, want, got in diffs[:8]:
                print(f"       {where} ({op}) {path}: want {json.dumps(want)[:160]}, got {json.dumps(got)[:160]}")
            if len(diffs) > 8:
                print(f"       {where} ({op}): {len(diffs) - 8} more")
        failed += bool(problems)
        report.append({"case": case["name"], "steps": steps,
                       "problems": [{"step": i, "op": op, "diffs": diffs} for i, op, diffs in problems]})
    requests, sent, past, ok = coverage(selected)
    print(f"\n{len(selected) - failed}/{len(selected)} cases the same; requests sent {len(sent)}/{len(requests)} "
          f"of the inventory, {len(past)} of them past the schema's checks, {len(ok)} answered with no error")
    if refused_only := sorted(sent - past):
        print("only refused by the schema: " + ", ".join(refused_only))
    if missing := sorted(requests - sent):
        print("never sent: " + ", ".join(missing))
    if args.json:
        with open(args.json, "w") as f:
            json.dump({"cases": report, "requests": len(requests), "sent": sorted(sent), "past_schema": sorted(past),
                       "succeeded": sorted(ok)}, f,
                      indent=1)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
