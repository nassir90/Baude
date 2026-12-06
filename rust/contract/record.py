#!/usr/bin/env python3
"""Records cases/ from the Python daemon: each scenario (scenarios.py) run twice, each time in a fresh sandbox, and
the two runs merged (cases.merge: what they disagree on matches anything). --only NAME,... records those only.
--keep leaves the sandboxes, for a look."""
import argparse
import os
import sys
import traceback

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
sys.path.insert(0, os.path.dirname(os.path.dirname(HERE)))
import cases  # noqa: E402
import driver  # noqa: E402
import sandbox  # noqa: E402
import files_seen  # noqa: E402
import scenarios  # noqa: E402

RUNS = 2


def record_once(name, spec, keep=False, files=None):
    d = driver.Driver(sandbox.PYTHON_DAEMON, label="r")
    try:
        d.setup(spec["setup"])
        spec["fn"](d)
        if files is not None:
            states = {n: os.path.join(d.sb.xdg["data"], "baude", n) for n in ("alpha", "beta")}
            files_seen.merge(files, files_seen.snapshot(d.sb, states), name)
        return d.steps
    finally:
        if keep:
            print(f"  kept {d.sb.root}", file=sys.stderr)
        d.close(keep)


def merge_runs(name, spec, runs):
    first, steps = runs[0], []
    if any(len(r) != len(first) for r in runs):
        raise RuntimeError(f"{name}: the runs took {[len(r) for r in runs]} steps")
    for i, step in enumerate(first):
        others = [r[i] for r in runs[1:]]
        send = step["send"]
        for o in others:
            if o["send"] != send:
                raise RuntimeError(f"{name}: step {i}'s request differs between runs: {send} / {o['send']}")
        answers, varies = step["answers"], False
        for o in others:
            n = min(len(answers), len(o["answers"]))
            varies |= len(answers) != len(o["answers"])
            answers = [cases.merge(a, b) for a, b in zip(answers[:n], o["answers"][:n])]
        required = set(step["events"]).intersection(*(o["events"] for o in others))
        seen = set(step["events"]).union(*(o["events"] for o in others))
        wait = dict(step["wait"], answers=len(answers))
        steps.append({"daemon": step["daemon"], "conn": step["conn"], "send": send, "answers": answers,
                      **({"answers_vary": True} if varies else {}), "events": sorted(required),
                      "events_seen": sorted(seen), "wait": wait})
    return {"name": name, "setup": spec["setup"], "daemons": spec["daemons"], "steps": steps}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--only")
    ap.add_argument("--keep", action="store_true")
    ap.add_argument("--runs", type=int, default=RUNS)
    args = ap.parse_args()
    names = args.only.split(",") if args.only else list(scenarios.SCENARIOS)
    failed = 0
    observed_path = os.path.join(HERE, "cases", "_files.json")
    observed = cases.load(observed_path) if os.path.exists(observed_path) else {}
    for e in observed.values():  # (what these cases saw is seen again)
        e["by"] = [c for c in e["by"] if c not in names]
    observed = {k: v for k, v in observed.items() if v["by"]}
    for name in names:
        spec = scenarios.SCENARIOS[name]
        try:
            runs = [record_once(name, spec, args.keep, observed if i == 0 else None) for i in range(args.runs)]
            case = merge_runs(name, spec, runs)
            cases.save(os.path.join(HERE, "cases", f"{name}.json"), case)
            print(f"{name}: {len(case['steps'])} steps", flush=True)
        except Exception:
            failed += 1
            print(f"{name}: FAILED", flush=True)
            traceback.print_exc()
    cases.save(observed_path, dict(sorted(observed.items())))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
