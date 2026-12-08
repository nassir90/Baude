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
    """One run of a scenario: (its steps, what was on disk at its end, answers that came after their step)."""
    d = driver.Driver(sandbox.PYTHON_DAEMON, label="r")
    try:
        d.setup(spec["setup"])
        spec["fn"](d)
        snap = d.files()
        if files is not None:
            files_seen.merge(files, snap, name)
        late = sorted(cases.canon({"req": m.get("req"), "op": m.get("op")}) for m in d.late)
        return d.steps, snap, late
    finally:
        if keep:
            print(f"  kept {d.sb.root}", file=sys.stderr)
        d.close(keep)


def merge_runs(name, spec, runs):
    """Two runs of a scenario as its case: their answers merged (cases.merge), their events (cases.merge_events),
    their files (cases.merge_files)."""
    (first, files_a, late_a), (second, files_b, late_b) = runs
    if len(first) != len(second):
        raise RuntimeError(f"{name}: the runs took {len(first)} and {len(second)} steps")
    steps = []
    for i, (step, o) in enumerate(zip(first, second)):
        if o["send"] != step["send"]:
            raise RuntimeError(f"{name}: step {i}'s request differs between runs: {step['send']} / {o['send']}")
        n = min(len(step["answers"]), len(o["answers"]))
        answers = [cases.merge(a, b) for a, b in zip(step["answers"][:n], o["answers"][:n])]
        most = max(len(step["answers"]), len(o["answers"]))
        wait = dict(step["wait"], answers=n)
        steps.append({"daemon": step["daemon"], "conn": step["conn"], "send": step["send"], "answers": answers,
                      **({"answers_most": most} if most != n else {}),
                      "events": cases.merge_events(step["events"], o["events"]), "wait": wait})
    return {"name": name, "setup": spec["setup"], "daemons": spec["daemons"], "steps": steps,
            "files": cases.merge_files(files_a, files_b),
            "late": sorted(set(late_a) | set(late_b))}


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--only")
    ap.add_argument("--keep", action="store_true")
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
            runs = [record_once(name, spec, args.keep, observed if i == 0 else None) for i in range(RUNS)]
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
