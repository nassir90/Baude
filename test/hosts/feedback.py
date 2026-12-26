"""Feedback: a note filed as an issue, once; its fixes listed, looked at, merged, discarded, answered, and a round of one. gh, claude and GitHub's copy of the code are stand-ins in the check's own folder."""
import json, os, re, subprocess, threading, time

import rig

PIXEL = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg=="
NOTE = "0b1c2d3e-0000-4000-8000-00000000a001"
# Changes a file, says what it did, and writes down what it was told and could do.
CLAUDE = """#!{python} -I
import json, pathlib, sys
said = sys.stdin.read()
with open("{log}", "a") as f:
    f.write(json.dumps({{"args": [a for a in sys.argv[1:] if len(a) < 200], "new": "--resume" not in sys.argv, "said": said if "--resume" in sys.argv else ""}}) + "\\n")
p = pathlib.Path("hands.txt"); p.write_text(p.read_text() + "longer\\n")
print(json.dumps({{"type": "system", "session_id": "0b1c2d3e-0000-4000-8000-00000000c001"}}))
print(json.dumps({{"type": "result", "result": "The minute hand is longer, in `hands.txt`.", "session_id": "0b1c2d3e-0000-4000-8000-00000000c001"}}))
"""


class _Gh(rig.Rig):
    """A host's folder given the rig's stand-in gh and a repository to file in."""

    def __init__(self, side):
        self.d = {"root": str(side.root)}

    def used(self):
        pass

    def bounce(self, *_):
        pass

    def calls(self):
        return [json.loads(x) for x in (self.root / "gh.log").read_text().splitlines()]


def _with_gh(t, up=True):
    """Both hosts again, each with a gh of its own."""
    out = []
    for s in t.sides:
        s.end()
        g = _Gh(s)
        g.filing(up)
        g.ongoing()
        s.env = rig.env_of(s.root)
        s.start()
        out.append(g)
    t.conns = [s.first for s in t.sides]
    return out


def _calls(t, ghs, was=0):
    """What each asked of gh since, in no order: hosts ask at once what can be asked at once."""
    def of(g):
        said = [json.dumps([c["args"], c["said"]]) for c in g.calls()[was:]]
        # (whether it may write there is asked again by each of Rust's rounds, which don't use it)
        return {s: 1 if "viewerPermission" in s else said.count(s) for s in said}
    t.eq("asked of gh", *map(of, ghs))


def filed(t):
    "a note is filed once, with its context, its captures kept, and said where"
    ghs = _with_gh(t)
    t.ask("feedback", check=True)
    more = {"note": NOTE, "text": "# The hands are slow\nEvery hour.", "context": ["Clock 1.2", "x" * 400], "captures": [{"png": PIXEL, "width": 40, "height": 30, "regions": [[1, 2, 10, 10]]}]}
    t.ask("feedback", **more)
    t.ask("feedback", **more)
    for g in ghs:
        assert len(g.filed()) == 1, g.filed()
    t.ask("feedback", text="no note's id")
    t.ask("feedback", note=NOTE[:-1] + "2", text=" ")
    t.ask("feedback", note=NOTE[:-1] + "2", text="x", captures=[{"png": "AAAA", "width": 1, "height": 1}])
    t.ask("feedback", note=NOTE[:-1] + "2", text="x", captures=[{"png": PIXEL, "width": 4, "height": 4, "regions": [[3, 3, 4, 4]]}])
    _calls(t, ghs)
    t.files("feedback-filed.json")
    t.eq("kept", *({str(p.relative_to(s.root)): re.sub(r"\d{4}-\d\d-\d\d \d\d:\d\d", "then", p.read_bytes().decode(errors="replace")) if p.suffix != ".json" else json.loads(p.read_text()) for p in sorted((s.root / "data/baude/feedback").rglob("*")) if p.is_file()} for s in t.sides))


def unreachable(t):
    "with a gh that can't get through, each says why"
    _with_gh(t, up=False)
    t.ask("feedback", note=NOTE, text="Slow")
    t.ask("fixes", what="list")
    t.ask("fixes", what="merge", item={"number": 12})


def acted(t):
    "the list, a picture, and what's done about one"
    ghs = _with_gh(t)
    got = t.ask("fixes", what="list")
    items = {i["number"]: i for i in got["items"]}
    t.ask("fixes", what="shot", path="12/1/1-before.png")
    t.ask("fixes", what="shot", path="12/1/../../../../x.png")
    t.ask("fixes", what="shot", path="12/9/1-before.png")
    t.ask("fixes", what="merge", item=items[12])
    t.ask("fixes", what="discard", item=items[12])
    t.ask("fixes", what="reopen", item=items[15])
    t.ask("fixes", what="stop", item=items[11])
    t.ask("fixes", what="reply", item=items[11], text="  ")
    t.ask("fixes", what="merge")
    t.ask("fixes", what="merge", item={"number": 3, "key": "../3"})
    _calls(t, ghs)


def rounds(t):
    "a round: the code changed by a claude that can run nothing, committed, pushed, its pull request made and said; then a reply to it"
    ghs = _with_gh(t)
    for s in t.sides:
        env = {**s.env, "GIT_AUTHOR_NAME": "Ada", "GIT_AUTHOR_EMAIL": "ada@example.com", "GIT_COMMITTER_NAME": "Ada", "GIT_COMMITTER_EMAIL": "ada@example.com"}

        def git(*a, at=s.root / "notes"):
            return subprocess.run(["git", "-C", str(at), *a], check=True, env=env, capture_output=True, text=True).stdout
        subprocess.run(["git", "init", "-q", "--bare", "-b", "main", str(s.root / "github.git")], check=True, env=env)
        home = s.root / "home/.gitconfig"
        home.write_text((home.read_text() if home.exists() else "") + f'\n[user]\n\tname = Ada\n\temail = ada@example.com\n[url "file://{s.root}/github.git"]\n\tinsteadOf = https://github.com/acme/notes.git\n')
        git("checkout", "-q", "-B", "main")
        (s.root / "notes/hands.txt").write_text("hands\n")
        git("add", "hands.txt")
        git("commit", "-qm", "The hands")
        git("push", "-q", "origin", "main")
        claude = s.root / "bin/claude"
        claude.unlink(missing_ok=True)
        claude.write_text(CLAUDE.format(python=rig.sys.executable, log=s.root / "told.log"))
        claude.chmod(0o755)
        s.git = git
    item = next(i for i in t.ask("fixes", what="list")["items"] if i["number"] == 11)

    def over(s, n):
        def there():
            state = json.loads((s.root / "data/baude/fixes/11/fix.json").read_text())
            log = s.root / "told.log"
            return "pid" not in state and log.exists() and len(log.read_text().splitlines()) == n
        rig.wait(there, f"{s.name}'s round", 60)
    t.ask("fixes", what="fix", item=item)
    for s in t.sides:
        over(s, 1)
    t.ask("fixes", what="reply", item=item, text="Longer still")
    for s in t.sides:
        over(s, 2)
    _calls(t, ghs)
    t.eq("claude was told", *([json.loads(x) for x in (s.root / "told.log").read_text().splitlines()] for s in t.sides), but=["[].args"])
    t.eq("pushed", *(s.git("log", "--format=%B", "--stat", "fix/11", at=s.root / "github.git") for s in t.sides))
    t.eq("kept", *(json.loads((s.root / "data/baude/fixes/11/fix.json").read_text()) for s in t.sides))
    for s in t.sides:
        args = json.loads((s.root / "told.log").read_text().splitlines()[0])["args"]
        assert args[args.index("--tools") + 1] == "Read,Edit,Write,Glob,Grep" and "--strict-mcp-config" in args, args
