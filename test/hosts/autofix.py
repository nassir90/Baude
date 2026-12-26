"""Auto-fix: a chat's pull request found, read and followed, by a stand-in gh in the check's own folder."""
import json, os, pathlib, subprocess, sys, time

import rig

GH = """#!{python} -I
import json, pathlib, sys
a, root = sys.argv[1:], pathlib.Path("{root}")
if a[:2] == ["pr", "list"]: print(json.dumps([{{"number": 4, "title": "A fork's", "url": "u", "headRepositoryOwner": {{"login": "eve"}}}}, {{"number": 5, "title": "The lamp", "url": "https://github.com/acme/notes/pull/5", "headRepositoryOwner": {{"login": "Acme"}}}}]) if a[a.index("--head") + 1] == "lamp" else "[]")
elif a[:2] == ["api", "user"]: print('{{"login": "ada"}}')
elif a[:2] == ["pr", "view"]:
    view = (root / "gh.view").read_text()
    if view == "out": print("To get started with GitHub CLI, please run:  gh auth login", file=sys.stderr); sys.exit(4)
    print(view)
elif a[:2] == ["run", "view"]: print("test\\tRun tests\\t2026-12-16T10:00:00.0000000Z ##[error]lamp.txt: it's dry\\ntest\\tDone\\t2026-12-16T10:00:01.0000000Z tidying")
elif a[0] == "api": print("[]")
else: sys.exit(1)
"""
VIEW = {"number": 5, "title": "The lamp", "url": "https://github.com/acme/notes/pull/5", "state": "OPEN", "mergeable": "MERGEABLE", "baseRefName": "main", "headRefOid": "a" * 40, "statusCheckRollup": [], "comments": [], "reviews": []}


def _view(t, **more):
    for s in t.sides:
        (s.root / "gh.view").write_text("out" if more.get("out") else json.dumps({**VIEW, **more}))


def _again(t):
    """Both hosts again, with the stand-in and a branch of GitHub's checked out in Clock's folder."""
    sid = t.id("clock")
    _view(t)
    for s in t.sides:
        s.end()
        gh = s.root / "gh-of-its-own"
        gh.write_text(GH.format(python=sys.executable, root=s.root))
        gh.chmod(0o755)
        s.env = {**s.env, "BAUDE_GH": str(gh), "BAUDE_AUTOFIX_EVERY": "1"}
        cwd = json.loads((s.data / f"sessions/{sid}.json").read_text())["cwd"]
        pathlib.Path(cwd).mkdir(parents=True, exist_ok=True)

        def git(*a, ok=True):
            subprocess.run(["git", "-C", cwd, *a], check=ok, env=s.env, capture_output=True)
        git("init", "-q")
        git("remote", "remove", "origin", ok=False)
        git("remote", "add", "origin", "git@github.com:acme/notes.git")
        git("symbolic-ref", "HEAD", "refs/heads/lamp")
        s.start()
    t.conns = [s.first for s in t.sides]
    return sid


def _kept(t, what, ready):
    """What each keeps of the chat's Auto-fix once it's `ready`; when it was is each one's own."""
    got = []
    for s in t.sides:
        def there():
            kept = json.loads((s.data / f"sessions/{t.id('clock')}.json").read_text()).get("autofix")
            return ready(kept) and {"kept": {k: v for k, v in (kept or {}).items() if k not in ("since", "next", "retry", "turns")}}
        got.append(rig.wait(there, f"{s.name}'s Auto-fix, {what}", 30))
    t.eq(what, *got)


def followed(t):
    "turned on, its pull request found; a failed check told the chat with how its log ends; off once it's merged"
    sid = _again(t)
    t.ask("autofix", session=sid)
    t.ask("autofix", session=sid, on=True)
    t.ask("autofix", session=sid)
    t.ask("autofix", session="99999999-2222-4333-8444-555555555555", on=True)
    t.ask("autofix", session=t.id("scratch"), on=True)
    _view(t, statusCheckRollup=[{"name": "tests", "conclusion": "FAILURE", "detailsUrl": "https://github.com/acme/notes/actions/runs/7/job/8"}], mergeable="CONFLICTING")
    _kept(t, "a check failed and it conflicts", lambda k: k and k["failing"] and k["conflict"] and not k["waiting"])
    # (told the chat as a message, which its agent has)
    def told(s):
        def there():
            at = [json.loads(x) for p in (s.root / "claude/projects").glob(f"*/{sid}.jsonl") for x in p.read_text().splitlines() if x]
            said = [r["message"]["content"] for r in at if r.get("type") == "user" and "acme/notes" in json.dumps(r["message"])]
            return said
        return rig.wait(there, f"{s.name}'s message from Auto-fix", 30)
    t.eq("told the chat", *map(told, t.sides))
    _view(t, state="MERGED")
    _kept(t, "merged", lambda k: not k)
    t.ask("autofix", session=sid)


def signed_out(t):
    "a gh that's signed out is asked again later, and says so meanwhile"
    sid = _again(t)
    t.ask("autofix", session=sid, on=True)
    _view(t, out=True)
    _kept(t, "signed out", lambda k: k and k["error"])
    t.ask("autofix", session=sid)
    t.ask("autofix", session=sid, on=False)
    _kept(t, "off", lambda k: not k)
