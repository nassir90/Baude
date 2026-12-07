#!/usr/bin/env python3
"""Writes the notes of a rust-next pre-release: the PRs merged since the previous one, what built, and the parity
coverage (rust/parity/coverage.py). Prints the notes; writes the release title to --title-file.

The final parity version is the first one whose coverage has every live row ticked: its title says so.
"""
import argparse
import glob
import json
import os
import re
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
COVERAGE = os.path.join(HERE, "..", "parity", "coverage.py")
PARITY_TITLE = "parity"
APPS = {"daemon": "Daemon", "gtk": "Baude (gtk-rs)", "gpui": "Baude (GPUI)",
        "record": "Record", "emission": "Emission", "multiplex": "Multiplex"}
TARGETS = {"aarch64-apple-darwin": "macOS arm64", "x86_64-apple-darwin": "macOS x86_64",
           "x86_64-unknown-linux-gnu": "Linux x86_64", "aarch64-unknown-linux-gnu": "Linux arm64",
           "x86_64-pc-windows-msvc": "Windows x86_64"}
PR = re.compile(r"Merge pull request #(\d+)|\(#(\d+)\)\s*$", re.M)
BRANCH = re.compile(r"^Merge (?:remote-tracking )?(?:branch )?'?(?:origin/)?([\w./-]+)")


def run(*cmd, check=True):
    return subprocess.run(cmd, check=check, capture_output=True, text=True)


def pr_of_branch(branch, repo):
    out = run("gh", "pr", "list", "--repo", repo, "--head", branch, "--state", "all",
              "--json", "number", "--limit", "1", check=False).stdout
    return [p["number"] for p in json.loads(out or "[]")]


def merged_prs(previous, repo):
    """(number, title) of the PRs merged into this branch since the previous release, oldest first. The first
    release has those whose branches it wholly holds (rust-next began as branches merged by hand)."""
    numbers = []
    if previous:
        log = run("git", "log", "--merges", "--first-parent", "--reverse", "--format=%s", f"{previous}..HEAD").stdout
        for line in log.splitlines():
            found = PR.search(line)
            if found:
                numbers.append(int(found.group(1) or found.group(2)))
            elif BRANCH.match(line):
                numbers += pr_of_branch(BRANCH.match(line).group(1), repo)
    else:
        refs = run("git", "for-each-ref", "--sort=committerdate", "--format=%(refname:lstrip=3)",
                   "refs/remotes/origin/").stdout.split()
        main = run("git", "rev-parse", "origin/main").stdout.strip()
        for branch in refs:
            ref = f"origin/{branch}"
            if (branch not in ("HEAD", "main") and run("git", "rev-parse", ref).stdout.strip() != main
                    and run("git", "merge-base", "--is-ancestor", ref, "HEAD", check=False).returncode == 0
                    and run("git", "merge-base", "--is-ancestor", ref, "origin/main", check=False).returncode != 0):
                numbers += pr_of_branch(branch, repo)
    prs = []
    for number in dict.fromkeys(numbers):
        out = run("gh", "pr", "view", str(number), "--repo", repo, "--json", "title", check=False).stdout
        prs.append((number, json.loads(out)["title"] if out else ""))
    return prs


def coverage(repo):
    """(summary text, every live row ticked)."""
    done = run(sys.executable, COVERAGE, "--summary", "--repo", repo, check=False)
    if done.returncode not in (0, 1) or not done.stdout.strip():
        return f"coverage.py failed: {done.stderr.strip()}", False
    return done.stdout.rstrip(), done.returncode == 0


def parity_reached_before(repo):
    out = run("gh", "release", "list", "--repo", repo, "--limit", "1000", "--json", "name", check=False).stdout
    return any(r["name"].endswith(PARITY_TITLE) for r in json.loads(out or "[]"))


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--version", required=True)
    ap.add_argument("--previous", default="", help="the previous release's tag, empty for the first")
    ap.add_argument("--status", required=True, help="folder of the build jobs' app<TAB>target<TAB>result lines")
    ap.add_argument("--repo", required=True)
    ap.add_argument("--title-file", required=True)
    args = ap.parse_args()

    out = []
    prs = merged_prs(args.previous, args.repo)
    out.append(f"## Merged since {args.previous}" if args.previous else "## In this first release")
    out += [f"- #{n} {title}" for n, title in prs] or ["- No PRs merged"]

    rows = []
    for path in sorted(glob.glob(os.path.join(args.status, "*.tsv"))):
        with open(path, encoding="utf-8") as f:
            rows += [line.rstrip("\n").split("\t", 2) for line in f if line.strip()]
    apps, targets = list(APPS), list(TARGETS)
    rows.sort(key=lambda r: (apps.index(r[0]) if r[0] in apps else len(apps),
                             targets.index(r[1]) if r[1] in targets else len(targets)))
    out += ["", "## Builds", "", "| App | Target | |", "|---|---|---|"]
    out += [f"| {APPS.get(app, app)} | {TARGETS.get(target, target)} | {result} |" for app, target, result in rows]
    out += ["", "Windows has no native daemon: the Windows apps use the Linux daemon (the Linux x86_64 build) in "
                "WSL. No package is signed or notarised: on macOS, right-click → Open the first time."]

    text, complete = coverage(args.repo)
    out += ["", "## Parity coverage", "", "Rows of the parity ledger ticked by merged PRs "
            "(`rust/parity/coverage.py --summary`):", "", "```", text, "```"]
    title = f"Baude Rust {args.version}"
    if complete and not parity_reached_before(args.repo):
        title += f" — {PARITY_TITLE}"
        out += ["", "Every live row is ticked: this is the final parity version."]
    with open(args.title_file, "w", encoding="utf-8") as f:
        f.write(title)
    print("\n".join(out))


if __name__ == "__main__":
    main()
