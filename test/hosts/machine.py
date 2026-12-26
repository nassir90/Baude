"""What a host reads of its machine: folders, files, git, terminals, databases, the glossary's names."""
import base64, json, os, pathlib, re, sqlite3, subprocess, sys, time

LANTERN, ORCHARD, ATLAS, CLOCK = "projects/lantern", "projects/orchard", "projects/atlas", "projects/clock"


def _home(side):
    return pathlib.Path(side.env["HOME"])


def _at(side, v):
    """`v` with ~~ for that host's own home."""
    if isinstance(v, dict):
        return {k: _at(side, x) for k, x in v.items()}
    if isinstance(v, list):
        return [_at(side, x) for x in v]
    return v.replace("~~", str(_home(side))) if isinstance(v, str) else v


def _ask(t, op, but=(), alike=lambda m: m, **more):
    got = [c.ask({"op": op, **_at(c.side, more)}) for c in t.conns]
    said = ", ".join(f"{k}={v}" for k, v in more.items())
    t.eq(f"{op} {said}"[:120], *map(alike, got), but=but)
    return got


def _tell(t, op, **more):
    """What's said with no answer of its own."""
    for c in t.conns:
        c.send({"op": op, **more})


def _shas(t):
    """Lantern's commits, the newest first (the two hosts' folders are copies of one)."""
    return subprocess.run(["git", "-C", str(_home(t.sides[0]) / LANTERN), "log", "--all", "--format=%H"], capture_output=True, text=True, check=True).stdout.split()


def _change(t, f):
    for s in t.sides:
        f(_home(s))


def folders(t):
    "a folder's entries, and what isn't one"
    def odd(home):
        d = home / "projects/odd"
        (d / "empty").mkdir(parents=True)
        (d / ".hidden").mkdir()
        (d / ".dot").write_text("x")
        for n in ("b.txt", "A.txt", "Étude", "10", "9", "a b", "new\nline"):
            (d / n).write_text(n)
        (d / "to-folder").symlink_to("empty")
        (d / "to-nothing").symlink_to("nowhere")
        os.mkfifo(d / "pipe")
        (d / "shut").mkdir(mode=0)
        for n in d.iterdir():
            if not n.is_symlink():
                os.utime(n, (1.7e9, 1.7e9))
    _change(t, odd)
    for p in ("~~", "~~/projects", "~~/" + ATLAS, "~~/projects/odd", "~~/projects/odd/", "~~/projects/odd/empty", "~~/projects/odd/../clock", "~~/projects/odd/shut", "~~/projects/odd/to-folder",
              "~~/projects/odd/b.txt", "~~/none", "~", "~/projects", "projects", "", "/proc/self/nothing"):
        _ask(t, "list_dir", path=p)
    _ask(t, "list_dir")
    _change(t, lambda h: (h / "projects/odd/shut").chmod(0o700))


def files(t):
    "a file, a piece of one, and what isn't one"
    def odd(home):
        d = home / "projects/odd"
        d.mkdir(parents=True)
        (d / "empty").write_text("")
        (d / "bytes").write_bytes(bytes(range(256)) * 40)
        (d / "latin").write_bytes("caf\xe9 \r\n".encode("latin-1") * 9)
        (d / "cut").write_text("é" * 5000)
        (d / "link").symlink_to("cut")
        (d / "shut").write_text("x")
        (d / "shut").chmod(0)
    _change(t, odd)
    for p in (CLOCK + "/README.md", CLOCK + "/docs/tower.png", ATLAS + "/big.log", LANTERN + "/picture.png", "projects/odd/empty", "projects/odd/bytes", "projects/odd/latin", "projects/odd/cut", "projects/odd/link",
              "projects/odd/shut", "projects/odd", "projects/odd/none", ".gitconfig"):
        _ask(t, "read_file", path="~~/" + p)
        _ask(t, "read_file", path="~~/" + p, limit=1001)
        _ask(t, "read_file", path="~~/" + p, limit=101, offset=333)
        _ask(t, "read_file", path="~~/" + p, limit=101, offset=10 ** 9)
    for more in ({"limit": 0}, {"limit": -5}, {"offset": -5}, {"limit": 10 ** 12}, {"session": t.id("clock")}, {"session": "none"}):
        _ask(t, "read_file", path="~~/" + CLOCK + "/README.md", **more)
    for p in ("README.md", "", "~/projects/clock/README.md", "/etc/hostname"):
        _ask(t, "read_file", path=p)
    _ask(t, "read_file", path="README.md", session=t.id("clock"))
    _ask(t, "read_file")


def git_log(t):
    "a repository's commits"
    for more in ({}, {"limit": 3}, {"limit": 5, "skip": 40}, {"rev": "robin/try", "limit": 4}, {"rev": "none"}, {"rev": "--all"}, {"every": True}, {"first_parent": True, "limit": 9}, {"revs": ["fix/oil", "^main"]}, {"revs": ["main", "robin/try"], "limit": 60}, {"limit": 0}, {"limit": -1}):
        _ask(t, "git", cwd="~~/" + LANTERN, what="log", **more)
    for cwd in ("~~/" + LANTERN + "/src", "~~/" + ORCHARD, "~~/projects/lantern-remote.git", "~~/" + CLOCK, "~~/none", "~~", "projects", ""):
        _ask(t, "git", cwd=cwd, what="log", limit=3)
    _ask(t, "git", what="log")
    _ask(t, "git", cwd="~~/" + LANTERN)


def git_commit(t):
    "a commit's card and its changes"
    shas = _shas(t)
    for sha in (*shas[:4], shas[20], shas[-1], shas[3][:9], "HEAD", "main", "none", "", "--help"):
        _ask(t, "git", cwd="~~/" + LANTERN, what="card", sha=sha)
        _ask(t, "git", cwd="~~/" + LANTERN, what="diff", sha=sha)
    _ask(t, "git", cwd="~~/" + LANTERN, what="diff", sha=shas[4], path="src/readings.py")
    _ask(t, "git", cwd="~~/" + LANTERN, what="diff", sha=shas[4], path="none")
    _ask(t, "git", cwd="~~/" + LANTERN, what="card", sha=shas[4], github=True)


def git_diffs(t):
    "what a folder's changed since its last commit"
    for cwd in (LANTERN, ORCHARD, CLOCK, LANTERN + "/src", "none"):
        _ask(t, "git", cwd="~~/" + cwd, what="diff")
    for p in ("src/readings.py", "src/part1.py", "src/part2_moved.py", "src/new file with spaces.py", "src/part3.py", "picture.png", "README.md", "none"):
        _ask(t, "git", cwd="~~/" + LANTERN, what="diff", path=p)
    _ask(t, "git", cwd="~~/" + ORCHARD, what="diff", path="trees.txt")


def git_page(t):
    "the Git page: branches, checkouts, what a chat touched"
    for more in ({}, {"limit": 5}, {"every": True}, {"revs": ["fix/oil"]}, {"revs": ["none"]}, {"follow": True, "session": t.id("tools")}, {"session": t.id("tools")}, {"follow": True, "session": "none"}, {"then": _shas(t)[30]}, {"then": "none"}, {"fetch": True}):
        _ask(t, "git", cwd="~~/" + LANTERN, what="page", **more)
    for cwd in (ORCHARD, CLOCK, "none", LANTERN + "/src"):
        _ask(t, "git", cwd="~~/" + cwd, what="page")

    def trees(home):
        def git(*a):
            subprocess.run(["git", "-C", str(home / LANTERN), *a], env={**os.environ, "HOME": str(home)}, check=True, capture_output=True)
        git("worktree", "add", "-q", str(home / "projects/lantern-oil"), "fix/oil")
        git("worktree", "add", "-q", "--detach", str(home / "projects/lantern-old"), "main~5")
        (home / "projects/lantern-oil/src/oil.py").write_text("changed\n")
    _change(t, trees)
    for cwd in (LANTERN, "projects/lantern-oil", "projects/lantern-old"):
        _ask(t, "git", cwd="~~/" + cwd, what="page")
        _ask(t, "git", cwd="~~/" + cwd, what="diff")


def git_pulls(t):
    "pull requests, with no GitHub to read"
    for more in ({}, {"head": "fix/oil"}, {"people": True}, {"repo": "acme/lantern"}, {"repo": "not a repo"}, {"fresh": True}):
        _ask(t, "git", cwd="~~/" + LANTERN, what="pulls", **more)
    _ask(t, "git", cwd="~~/" + LANTERN, what="pull", number=3)
    _ask(t, "git", cwd="~~/" + LANTERN, what="pull", number=3, repo="acme/lantern")
    _ask(t, "git", cwd="~~/" + LANTERN, what="pull")
    _ask(t, "git", cwd="~~/" + LANTERN, what="nothing")


GH = r"""#!{python} -I
# Stands in for gh: writes down what it's asked, says what GitHub would, and never goes to the network.
import json, pathlib, sys
a, root = sys.argv[1:], pathlib.Path("{root}")
with open(root / "gh.asked", "a") as f: f.write(json.dumps(a) + "\n")
mode, said = (root / "gh.mode").read_text(), json.loads((root / "gh.says").read_text())
def fail(why, code=1): print(why, file=sys.stderr); sys.exit(code)
if mode == "out": fail("To get started with GitHub CLI, please run:  gh auth login", 4)
if mode == "down": fail("error connecting to api.github.com")
if mode == "gone": fail("GraphQL: Could not resolve to a Repository with the name 'acme/lantern'. (repository)")
if mode == "odd": print("<html>"); sys.exit(0)
if a[:2] == ["auth", "status"]: sys.exit(0)
if a[:2] == ["pr", "list"]:
    prs = said["prs"]
    if "--head" in a: prs = [p for p in said["late"] if p["headRefName"] == a[a.index("--head") + 1]]
    print(json.dumps(prs))
elif a[:2] == ["pr", "view"]:
    if a[2] not in said["pages"]: fail("GraphQL: Could not resolve to a PullRequest with the number of " + a[2] + ". (repository.pullRequest)")
    print(json.dumps(said["pages"][a[2]]))
elif a[0] == "api" and "-i" in a:
    print("HTTP/2.0 200 OK\r\nEtag: W/a\r\nX-Ratelimit-Remaining: 4999\r\n\r\n" + json.dumps(said["issues"]))
elif a[0] == "api":
    if a[1] not in said["api"]: fail("gh: Not Found (HTTP 404)")
    print(json.dumps(said["api"][a[1]]))
else: fail("unknown command")
"""


def _github(shas, emails):
    """What the stand-in says of acme/lantern, with things in it that aren't as GitHub's are."""
    def pr(n, title, state="OPEN", head="", **more):
        return {"number": n, "title": title, "state": state, "isDraft": False, "reviewDecision": "", "headRefName": head, "isCrossRepository": False, "url": f"https://github.com/acme/lantern/pull/{n}", **more}
    page = {"body": "What it does\r\n\r\n- oil", "author": {"login": "ada"}, "baseRefName": "main", "createdAt": "2026-12-01T10:00:00Z"}
    who = [{"login": "ada", "name": "Ada", "email": "ada@example.com"}, {"login": "lamp[bot]", "name": "", "email": "x@example.com"}, {"login": "", "name": "Robin", "email": "robin@example.com"}, {"login": "", "name": "Nobody", "email": ""}]
    faces = ["https://avatars.githubusercontent.com/u/1?v=4", "https://github.com/two.png", "https://example.com/three.png"]
    base = "repos/acme/lantern/commits"
    return {
        "prs": [pr(9, "Fix  the\n oil", head="fix/oil"), pr(8, "Older", "CLOSED", "fix/oil"), pr(7, "A draft", head="robin/try", isDraft=True), pr(6, "Sent back", head="main", reviewDecision="CHANGES_REQUESTED"), pr(5, "A fork's", head="fix/oil", isCrossRepository=True), pr(4, "In", "MERGED", "gone"), pr("3", "x" * 400), pr(9, "Again", head="fix/oil")],
        "late": [pr(2, "Older  than those read", "MERGED", "old/one")],
        "pages": {"9": {**pr(9, "Fix the oil", head="fix/oil"), **page, "commits": [{"authors": who}, {"authors": who[1:]}, {}]}, "4": {**pr(4, "In", "MERGED"), "author": {"login": "app/lamp"}, "commits": [{"authors": who}]}, "7": {**pr(7, "Bare")}, "1": {"title": "no number"}},
        "issues": [{"number": 12, "title": "It smokes", "state": "open", "updated_at": "2026-12-03T10:00:00Z"}, {"number": 9, "title": "Fix the oil", "state": "open", "draft": True, "pull_request": {"merged_at": None}, "updated_at": "2026-12-02T10:00:00Z"}, {"number": 4, "title": "In", "state": "closed", "pull_request": {"merged_at": "2026-12-01T10:00:00Z"}, "updated_at": "2026-12-01T10:00:00Z"}, {"number": 3, "title": "Done", "state": "closed", "updated_at": "2026-11-01T10:00:00Z"}],
        "api": {
            "user": {"login": "ada"},
            f"{base}?per_page=100": [{"commit": {"author": {"email": e.upper()}}, "author": {"avatar_url": u}} for e, u in zip(emails, faces)] + [5, {"commit": None}, {"commit": {"author": {"email": "z@example.com"}}, "author": None}],
            f"{base}/{shas[0]}": {"author": {"login": "ada"}},
            f"{base}/{shas[0]}/pulls": [{"number": 9, "title": "Fix the oil", "state": "open", "merged_at": None, "html_url": "u9"}, {"number": 4, "title": None, "state": "closed", "merged_at": "2026-12-01T10:00:00Z"}, 5] + [{"number": n, "state": "closed"} for n in range(20, 40)],
            f"{base}/{shas[1]}": {"author": None},
            f"{base}/{shas[1]}/pulls": [],
        },
    }


def _cached(side):
    return sorted((pathlib.Path(side.env["XDG_CACHE_HOME"]) / "baude/github").glob("*"))


def _signed_in(t, mode="", kept=True):
    """Both hosts again with the stand-in for gh; without what was read before unless it's `kept`."""
    for s in t.sides:
        s.end()
        gh = s.root / "gh-of-its-own"
        gh.write_text(GH.format(python=sys.executable, root=s.root))
        gh.chmod(0o755)
        (s.root / "gh.mode").write_text(mode)
        (s.root / "gh.asked").write_text("")
        s.env = {**s.env, "BAUDE_GH": str(gh), "GIT_ALLOW_PROTOCOL": "file"}
        if not kept:
            for f in _cached(s):
                f.unlink()
        s.start()
    t.conns = [s.first for s in t.sides]


def _asked_of_gh(t, what):
    t.eq(f"what gh was asked, {what}", *(sorted(set((s.root / "gh.asked").read_text().split("\n"))) for s in t.sides))


def git_github(t):
    "GitHub read by a stand-in for gh: pull requests, faces, a commit's card, issues"
    shas, lantern = _shas(t), "~~/" + LANTERN
    emails = sorted(set(subprocess.run(["git", "-C", str(_home(t.sides[0]) / LANTERN), "log", "--all", "--format=%ae"], capture_output=True, text=True, check=True).stdout.split()))
    for s in t.sides:
        (s.root / "gh.says").write_text(json.dumps(_github(shas, emails)))
        subprocess.run(["git", "-C", str(_home(s) / LANTERN), "remote", "add", "github", "https://github.com/acme/lantern.git"], check=True, capture_output=True)
        subprocess.run(["git", "-C", str(_home(s) / LANTERN), "remote", "set-url", "origin", "git@github.com:acme/lantern.git"], check=True, capture_output=True)
    _signed_in(t, kept=False)
    for more in ({"head": "old/one"}, {}, {"head": "fix/oil"}, {"head": "robin/try"}, {"head": "gone"}, {"head": "old/one"}, {"head": "none"}, {"people": True}, {"fresh": True}, {"head": "old/one", "fresh": True}, {"repo": "acme/lantern"}):
        _ask(t, "git", cwd=lantern, what="pulls", **more)
    for more in ({}, {"limit": 5}, {"people": True}):
        _ask(t, "git", cwd=lantern, what="page", **more)
    for n in (9, 4, 7, 1, 99, 0, "9"):
        _ask(t, "git", cwd=lantern, what="pull", number=n)
    for sha in (*shas[:3], shas[0][:9]):
        _ask(t, "git", cwd=lantern, what="card", sha=sha, github=True)
        _ask(t, "git", cwd=lantern, what="card", sha=sha)
    _asked_of_gh(t, "signed in")
    t.eq("the lists kept", *({f.name: {k: v for k, v in json.loads(f.read_text()).items() if k != "at"} for f in _cached(s) if f.name.endswith(".pulls.json")} for s in t.sides))
    for mode in ("down", "gone", "odd", "out"):
        for kept in (True, False):
            _signed_in(t, mode, kept)
            for more in ({"what": "pulls"}, {"what": "pulls", "fresh": True}, {"what": "pulls", "head": "fix/oil"}, {"what": "page", "limit": 3}, {"what": "pull", "number": 9}, {"what": "card", "sha": shas[0], "github": True}):
                # (what isn't JSON is said in each one's reader's own words)
                _ask(t, "git", cwd=lantern, but=("error",) if mode == "odd" and more["what"] == "pull" else (), **more)
            _asked_of_gh(t, f"{mode}{', with what was kept' if kept else ''}")


def catalogue_github(t):
    "what @ offers of a repository's issues and pull requests"
    shas = _shas(t)
    for s in t.sides:
        (s.root / "gh.says").write_text(json.dumps(_github(shas, [])))
        subprocess.run(["git", "-C", str(_home(s) / LANTERN), "remote", "set-url", "origin", "git@github.com:acme/lantern.git"], check=True, capture_output=True)
    _signed_in(t, kept=False)
    for _ in range(40):
        got = [c.ask({"op": "catalogue", "cwd": str(_home(c.side) / LANTERN), "wait": True}) for c in t.conns]
        if all("It smokes" in json.dumps(g) for g in got):
            break
        time.sleep(0.5)
    t.eq("the repository's issues and pull requests", *got)
    _asked_of_gh(t, "for @")


def _named(m):
    """A terminal's id is its host's own: 12 hexadecimal digits."""
    def named(v):
        if isinstance(v, dict):
            return {k: ("an id" if k == "id" and isinstance(x, str) and re.fullmatch("[0-9a-f]{12}", x) else named(x)) for k, x in v.items()}
        return [named(x) for x in v] if isinstance(v, list) else v
    return named(m)


def _screen(heard):
    """What a terminal's said, all of it together: it comes in as many pieces as it likes."""
    text = b"".join(base64.b64decode(m["data"]) for m in heard if m.get("op") == "terminal_out")
    rest = [m for m in heard if m.get("op") != "terminal_out"]
    return {"text": text.decode(errors="replace"), "rest": rest}


def _heard(t, what, s=1.0, but=()):
    t.eq(what, *[_screen(c.told(s)) for c in t.conns], but=but)


def terminals(t):
    "a terminal: opened, typed in, resized, seen again by another, ended"
    sh = ["/bin/sh", "-c", "printf 'hello\\r\\n'; stty size; read a; echo \"got $a\"; stty size; pwd; exit 3"]
    got = _ask(t, "terminal", alike=_named, argv=sh, cwd="~~/" + CLOCK, title="A shell", columns=90, rows=20)
    _heard(t, "what it writes")
    _ask(t, "terminals", alike=_named)
    other = t.new()
    for c, g in zip(other.conns, got):
        c.first = c.ask({"op": "terminal", "attach": g.get("id")})
    t.eq("seen again", *[_named(c.first) for c in other.conns])
    _heard(other, "what one that comes back sees")
    _tell(t, "terminal_resize", columns=100, rows=30)
    _tell(t, "terminal_in", data=base64.b64encode(b"words\n").decode())
    _heard(t, "its answer and its end", 1.5)
    _ask(other, "terminals", alike=_named)
    for more in ({"argv": ["/none/such"]}, {"argv": ["no-such-program"]}, {"argv": ["/bin/echo", "x"], "cwd": "~~/none"}, {"attach": "none"}, {"argv": []}):
        n = t.new()
        _ask(n, "terminal", alike=_named, **more)
        _heard(n, f"what {more} says")
    n = t.new()
    _ask(n, "terminal", alike=_named, argv=["/bin/sh", "-c", "trap '' HUP; echo set; sleep 5"])
    _heard(n, "one that won't be hung up on")
    _tell(n, "terminal_close")
    _heard(n, "one that's closed")
    _ask(n, "terminals", alike=_named)
    m = t.new()
    _tell(m, "terminal_in", data="eA==")
    _tell(m, "terminal_resize", columns=1, rows=1)
    _tell(m, "terminal_close")
    t.eq("what one with no terminal is told", *[c.told(1) for c in m.conns])


def replay_asks_nothing(t):
    "one that comes back to a terminal sees what was drawn, without what programs had asked of it: no answers to those are typed for it"
    asked = r"\033[c\033[>c\033[>0q\033[6n\033]11;?\007\033]10;?\033\\"
    got = _ask(t, "terminal", alike=_named, argv=["/bin/sh", "-c", f"printf 'red \\033[31mlamp{asked}\\033[0m lit'; sleep 20"], cwd="~~/" + CLOCK, columns=90, rows=20)
    first = [_screen(c.told(1.0))["text"] for c in t.conns]
    t.eq("what it writes", *first)
    t.eq("whoever's there is asked", True, all(x in first[1] for x in ("\x1b[c", "\x1b[>0q", "\x1b]11;?")))
    back = t.new()
    for c, g in zip(back.conns, got):
        c.ask({"op": "terminal", "attach": g.get("id")})
    again = [_screen(c.told(1.0))["text"] for c in back.conns]
    t.eq("what one that comes back sees", "red \x1b[31mlamp\x1b[0m lit", again[1])
    t.eq("as the Rust host's", *again)
    _tell(back, "terminal_close")


def hung_up_twice(t):
    "a closed terminal's program that lost the first word of it is told again, and ends (ours alone: this Rust host is from before that)"
    c = t.new().conns[1]
    c.ask({"op": "terminal", "argv": ["/bin/sh", "-c", "trap 'trap - HUP' HUP; echo set; while :; do sleep 0.2; done"], "cwd": "~~/" + CLOCK, "columns": 90, "rows": 20})
    c.told(1.0)
    here = lambda: len(t.conns[1].ask({"op": "terminals"}).get("terminals", []))
    t.eq("it's here", 1, here())
    c.send({"op": "terminal_close"})
    time.sleep(3)
    t.eq("it's gone", 0, here())


def database_servers(t):
    "the servers in containers and clusters, and one that can't be asked"
    _ask(t, "databases", what="servers")
    for more in ({"what": "schema"}, {"what": "schema", "container": "none"}, {"what": "schema", "container": "harbour-db"}, {"what": "schema", "container": "harbour-db", "database": "postgres"},
                 {"what": "rows", "container": "harbour-db", "database": "postgres", "schema": "public", "table": "tides"}, {"what": "query", "container": "harbour-db", "database": "postgres", "sql": "select 1"},
                 {"what": "query", "container": "harbour-db", "database": "postgres", "sql": "delete from tides"}, {"what": "nothing"}, {}):
        _ask(t, "databases", but=["took"], **more)


def names(t):
    "the glossary's names for a folder"
    ask = lambda web=(LANTERN + "/web",): ([_ask(t, "signal_names", cwd="~~/" + cwd) for cwd in (LANTERN, *web, CLOCK, "none")], _ask(t, "signal_names", cwd="~~/" + LANTERN, session="chat-1"), _ask(t, "signal_names", cwd="~~/" + LANTERN, session="none", cli_id="chat-1"), _ask(t, "signal_names"))
    # (the Rust host keeps where a folder's names are, so a folder asked of before it's there never has any)
    ask(())

    def kept(home):
        (home / LANTERN / "web").mkdir()
        (home / LANTERN / "web/package.json").write_text("{}")
        (home / LANTERN / ".baude").mkdir(exist_ok=True)
        db = sqlite3.connect(home / LANTERN / ".baude/signal.db")
        db.executescript("""
            CREATE TABLE entity (id INTEGER PRIMARY KEY, kind TEXT, canonical TEXT, status TEXT, reason TEXT, data TEXT);
            CREATE TABLE alias (surface TEXT, checkout TEXT, scope TEXT, entity_id INTEGER);
            CREATE TABLE location (id INTEGER PRIMARY KEY, entity_id INTEGER, role TEXT, path TEXT, line INTEGER, snippet TEXT, snippet_start INTEGER, blob TEXT, state TEXT, commit_sha TEXT, branch TEXT, resolver TEXT, confidence REAL, rev TEXT, note TEXT);
            CREATE TABLE mention (entity_id INTEGER, session TEXT);""")
        for i, (kind, canonical, status, reason, data) in enumerate((("symbol", "readings.start", "resolved", None, '{"kind": "function", "signature": "start(a, b)", "doc": "Starts it.", "plain": false}'), ("file", "", None, "", None), ("commit", "abc1234", "resolved", "", '{"subject": "Night 3", "author": "Robin"}'),
                                                                     ("pr", "#12", "resolved", "", '{"title": "Oil", "state": "open", "number": 12}'), ("env", "LAMP", "unresolved", "nobody sets it", "{}"), ("constant", "OIL", "resolved", "", '{"value": 3}'), ("branch", "fix/oil", "resolved", "", '{"ahead": 1}'), ("concept", "the lamp", "resolved", "", '{"definition": "It burns."}'), ("symbol", "web.start", "resolved", "", "[]")), 1):
            db.execute("INSERT INTO entity VALUES (?, ?, ?, ?, ?, ?)", (i, kind, canonical, status, reason, data))
        for a in (("start", "", "web", 9), ("start", "", "", 1), ("readings.py", "", "", 2), ("abc1234", "", "", 3), ("#12", "", "", 4), ("LAMP", "", "", 5), ("OIL", "", "", 6), ("fix/oil", "", "", 7), ("the lamp", "", "", 8), ("elsewhere", "/other", "", 1)):
            db.execute("INSERT INTO alias VALUES (?, ?, ?, ?)", a)
        for i in range(12):
            db.execute("INSERT INTO location (entity_id, role, path, line, snippet, snippet_start, blob, state, confidence) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)", (1 + i % 2, ("defined", "used")[i % 3 == 0], f"src/part{i}.py", i or None, f"part = {i}\n", i, "0" * 40, "clean", i / 3))
        db.executemany("INSERT INTO mention VALUES (?, ?)", ((1, "chat-1"), (4, "chat-1"), (5, "chat-2")))
        db.commit()
        db.close()
    _change(t, kept)
    ask()
    _ask(t, "catalogue", cwd="~~/" + LANTERN, wait=True)
    for s in t.sides:
        db = sqlite3.connect(_home(s) / LANTERN / ".baude/signal.db")
        db.execute("UPDATE entity SET data = 'not json' WHERE id = 3")
        db.commit()
        db.close()
    # (what's wrong with it is said in serde's words by the Rust host, in ours by whose data it is)
    _ask(t, "signal_names", but=["error"], cwd="~~/" + LANTERN)
    _change(t, lambda home: (home / LANTERN / ".baude/signal.db").write_text("no database"))
    ask()


def _made_docker(home, script):
    """Another `docker` for a host: the made-up one, but for what this answers."""
    at = home.parent / "bin/docker"
    at.rename(at.with_name("docker-made-up"))
    at.write_text(script.replace("@REST@", str(at.with_name("docker-made-up"))))
    at.chmod(0o755)


STAND_IN = r"""#!/usr/bin/env python3
import json, os, sys
a, at = sys.argv[1:], os.path.dirname(sys.argv[0]) + "/.."
sql = a[a.index("-c", a.index("-c") + 1) + 1] if "psql" in a else ""
if a[:2] == ["inspect", "--format"]:
    print('"/harbour-db" "postgres:16" ["PG_MAJOR=16","POSTGRES_USER=keeper"]')
    print('"/graph-store" "registry.example/arangodb:3.11" ["ARANGO_ROOT_PASSWORD=x"]')
    print('"/chatter" "tidewater/chatter:latest" ["TZ=Europe/Dublin"]')
    sys.exit()
if "psql" not in a and "arangosh" not in " ".join(a):
    os.execv("@REST@", ["@REST@", *a])
with open(at + "/asked.txt", "a") as f:
    f.write(json.dumps(a) + "\n")
if not sql:
    js = a[-1]
    print("a line before it")
    if "_databases" in js:
        print('["_system","reefs"]')
    elif "LIMIT 50 RETURN" in js:
        print(json.dumps([{"_key": "1", "token": "t", "deep": {"b": 1, "a": [1.0, 2.50]}, "z": True}]))
    elif "DATABASE" in js or "_collections" in js:
        attrs = lambda *n: [{"name": x, "type": t, "k": k} for x, t, k in n]
        print(json.dumps({"tables": [{"name": "Customer", "edge": False, "count": 3, "sampled": 3, "attrs": attrs(("_key", "string", 3), ("id", "string", 3), ("name", "string", 2), ("name", "null", 1), ("Age", "number", 3), ("age", "string", 1))},
                                     {"name": "CalendarEvent", "edge": False, "count": 0, "sampled": 0, "attrs": []},
                                     {"name": "r_CALENDAR_EVENT_FOR_CUSTOMER", "edge": False, "count": 0, "sampled": 0, "attrs": []},
                                     {"name": "knows", "edge": True, "count": 9, "sampled": 9, "attrs": attrs(("_from", "string", 9), ("_to", "string", 9), ("since", "number", 9))}],
                          "links": [{"rel": "r_CALENDAR_EVENT_FOR_CUSTOMER", "from_attr": "from_id", "to_attr": "to_id", "from": None, "to": None}, {"rel": "knows", "from_attr": "_from", "to_attr": "_to", "from": "Customer", "to": "Customer"}],
                          "graphs": [{"name": "people", "edges": [{"collection": "knows", "from": ["Customer"], "to": ["Customer"]}]}]}))
    else:
        print("2026-12-25T00:00:00Z [1] ERROR [abcde] {general} it broke", file=sys.stderr); sys.exit(3)
elif "pg_database" in sql:
    print("tides\npostgres")
elif "json_build_object" in sql:
    c = lambda s, t, n, k="text", null=True: {"s": s, "t": t, "c": n, "type": k, "null": null, "def": None}
    print(json.dumps({"columns": [c("public", "lamps", "id", "integer", False), c("public", "lamps", "name"), c("public", "lamps", "keeper_id", "integer"), c("staff", "keepers", "id", "integer", False), c("public", "gone", "x")],
                      "pks": [{"s": "public", "t": "lamps", "c": "id"}, {"s": "staff", "t": "keepers", "c": "id"}, {"s": "public", "t": "lamps", "c": "none"}],
                      "fks": [{"s": "public", "t": "lamps", "c": "keeper_id", "rs": "staff", "rt": "keepers", "rc": "id"}, {"s": "public", "t": "lamps", "c": "name", "rs": "no", "rt": "no", "rc": "id"}],
                      "tables": [{"s": "public", "t": "lamps", "rows": 12, "kind": "r"}, {"s": "staff", "t": "keepers", "rows": 0, "kind": "r"}, {"s": "public", "t": "lit", "rows": 0, "kind": "v"}, {"s": "public", "t": "all_lit", "rows": 1000000, "kind": "m"}]}))
elif "broken" in sql:
    print("ERROR:  relation \"broken\" does not exist\nLINE 1: select * from broken", file=sys.stderr); sys.exit(1)
elif "none" not in sql:
    print(json.dumps([{"id": 1, "name": "North", "password": "hunter2", "api_key": None, "at": "2026-12-01T00:00:00", "deep": {"a": [1, 2.5, None, True], "b": "x  y"}, "n": 1.50, "é": "ü"}, {"id": 2, "name": None, "password": None, "api_key": "k", "at": "", "deep": [], "n": -3}], ensure_ascii=False, indent=1))
"""


def database_rows(t):
    "what psql says, as a table's columns and rows; what psql is given"
    _change(t, lambda home: _made_docker(home, STAND_IN))
    at = {"container": "harbour-db", "database": "tides"}
    _ask(t, "databases", what="servers")
    _ask(t, "databases", what="schema", but=["took"], **at)
    _ask(t, "databases", what="rows", schema="public", table="lamps", **at)
    _ask(t, "databases", what="rows", schema="public", table="none", **at)
    for sql in ("select * from lamps", "  WITH x as (select 1) select * from x;", "select * from broken", "select 1; drop table x", "insert into x values (1)", "table lamps", "values (1)", "", "select none", "-- a note\nselect 1", "select 'a;b'", "explain select 1"):
        _ask(t, "databases", what="query", sql=sql, **at)
    at = {"container": "graph-store", "database": "reefs"}
    _ask(t, "databases", what="schema", but=["took"], **at)
    _ask(t, "databases", what="rows", schema="collections", table="Customer", **at)
    _ask(t, "databases", what="query", sql="select 1", **at)
    _ask(t, "databases", what="schema", container="harbour-db", database="none", but=["took"])
    _ask(t, "databases", what="schema", container="chatter", database="tides")
    # (some are asked at once: which comes first is chance)
    t.eq("what psql was given", *[sorted([re.sub(r"\n\s*\n", "\n", a) for a in json.loads(x)] for x in (_home(s).parent / "asked.txt").read_text().splitlines()) for s in t.sides])


def catalogue(t):
    "what @ offers for a folder"
    def alike(m):
        # (a folder that's no checkout is offered in the order the disk has it by the Rust host, by name by ours)
        return {**m, "items": sorted(m.get("items", []), key=lambda i: (i["kind"], i["surface"], str(i.get("path"))))}
    _ask(t, "catalogue", cwd="~~/" + LANTERN, wait=True)
    for cwd in ("~~/" + CLOCK, "~~/" + ATLAS, "~~/none", "~~", ""):
        _ask(t, "catalogue", cwd=cwd, wait=True, alike=alike)
    _ask(t, "catalogue", wait=True)


def _docker_ages(m):
    """Docker's rows but for how old things are: the made-up ones are as old as when it's asked, to the second."""
    old = lambda r: {**r, "cells": ["an age" if tip else x for x, tip in zip(r["cells"], r["tips"])], "keys": ["an age" if tip else x for x, tip in zip(r["keys"], r["tips"])], "tips": []}
    return {**m, "rows": [old(r) for r in m["rows"]]} if m.get("rows") else m


def docker_found(t):
    "docker nowhere on PATH, as for a host the Finder started, but where an installer put it: its page lists, and Dependencies has it installed"
    from hosts.chats import _again
    def moved(side):
        home = pathlib.Path(side.env["HOME"])
        for at in (".docker/bin", ".orbstack/bin", ".rd/bin"): (home / at).mkdir(parents=True, exist_ok=True)
        (side.root / "bin/docker").rename(home / ".docker/bin/docker")
        return {"BAUDE_DOCKER": "", "PATH": "/usr/bin:/bin:/usr/sbin:/sbin"}
    t.conns = [_again(side, env=moved(side)) for side in t.sides]
    look = lambda: [[{k: d.get(k) for k in ("dep", "state", "installed", "path")} for d in c.ask({"op": "deps", "only": ["docker"]}).get("deps") or []] for c in t.conns]
    t.eq("Dependencies", *look())
    for page in ("running", "images"): _ask(t, "docker", what="list", context="harbour", page=page, alike=_docker_ages)
    ours = t.conns[1].ask({"op": "docker", "what": "list", "context": "harbour", "page": "running"})
    t.eq("ours lists them", True, len(ours.get("rows") or ours.get("items") or []) > 0 or sorted(ours))
    for a, b in ((".docker", ".orbstack"), (".orbstack", ".rd")):
        for side in t.sides: (pathlib.Path(side.env["HOME"]) / a / "bin/docker").rename(pathlib.Path(side.env["HOME"]) / b / "bin/docker")
        t.conns = [_again(side) for side in t.sides]
        _ask(t, "docker", what="list", context="harbour", page="running", alike=_docker_ages)


def docker(t):
    "Docker's page: contexts, each table, an object, a log, a command, and one acted on"
    _ask(t, "docker", what="contexts")
    for context in ("harbour", "quiet", "away", "none", "", "--host"):
        for page in ("running", "containers", "images", "volumes", "networks", "compose"):
            _ask(t, "docker", what="list", context=context, page=page, alike=_docker_ages)
    _ask(t, "docker", what="list", context="harbour", page="none")
    _ask(t, "docker", what="list", context="harbour")
    _ask(t, "docker")
    h = {"context": "harbour"}
    for page, i in (("running", "harbour-web"), ("containers", "old-lighthouse"), ("images", "tidewater/web:2.4.1"), ("volumes", "lamp_oil"), ("networks", "bridge"), ("compose", "harbour"), ("running", "none"), ("running", "-x"), ("running", "")):
        hide = lambda m: {**m, "text": re.sub(r"\d{4}-\d\d-\d\d \d\d:\d\d:\d\d", "WHEN", m["text"])} if m.get("text") else m
        for form in ({}, {"format": "yaml"}, {"format": "json"}):
            _ask(t, "docker", what="inspect", page=page, id=i, alike=hide, **form, **h)
        _ask(t, "docker", what="logs", page=page, id=i, **h)
        _ask(t, "docker", what="logs", page=page, id=i, tail=3, **h)
        _ask(t, "docker", what="exec", page=page, id=i, command=["psql", "-c", "x"], **h)
    _ask(t, "docker", what="exec", page="running", id="harbour-web", **h)
    _ask(t, "docker", what="nothing", page="running", id="harbour-web", **h)
    for what, page, i in (("stop", "running", "harbour-web"), ("start", "containers", "harbour-web"), ("restart", "running", "chatter"), ("remove", "containers", "dry-dock"), ("remove", "containers", "dry-dock"), ("remove", "images", "redis:7-alpine"), ("remove", "images", "nginx:1.25"),
                          ("remove", "images", "arangodb:3.11"), ("remove", "volumes", "lamp_oil"), ("remove", "networks", "night-jobs_default"), ("start", "images", "alpine:3.20"), ("stop", "compose", "harbour"), ("remove", "compose", "night-jobs")):
        _ask(t, "docker", what=what, page=page, id=i, **h)
    _ask(t, "docker", what="list", page="containers", alike=_docker_ages, **h)
    _ask(t, "docker", what="list", page="compose", **h)

    def slow(home):
        _made_docker(home, """#!/bin/sh
case "$*" in *exec*slow*) echo begun; echo wrong >&2; exec sleep 30 ;; *exec*odd*) printf 'caf\\351 \\303'; exit 7 ;; *exec*many*) yes 'a line of it' | head -c 9000000; echo end ;; *exec*killed*) kill -9 $$ ;; *) exec @REST@ "$@" ;; esac
""")
    _change(t, slow)
    for c, more in (("slow", {"timeout": 1}), ("slow", {"timeout": 0.4}), ("odd", {}), ("many", {}), ("killed", {})):
        _ask(t, "docker", what="exec", page="running", id="harbour-web", command=[c], **more, **h)


def docker_elsewhere(t):
    "docker where its installer put it, outside PATH, and not where it's said to be: found, and it does all it does (must 3-92)"
    def moved(home):
        at = home / ".docker/bin/docker"
        at.parent.mkdir(parents=True, exist_ok=True)
        (home.parent / "bin/docker").rename(at)
    _change(t, moved)
    for more in ({"what": "contexts"}, {"what": "list", "context": "harbour", "page": "running"}, {"what": "exec", "context": "harbour", "page": "running", "id": "harbour-web", "command": ["ls"]}):
        got = _ask(t, "docker", alike=_docker_ages, **more)
        if any("isn't installed" in json.dumps(g) or g.get("fault") for g in got): t.bad.append(f"not found: {json.dumps(got)[:300]}")
    _ask(t, "databases", what="servers")


def docker_logs(t):
    "a log followed till it's left"
    def told(t, s, what):
        got = [c.told(s) for c in t.conns]
        text = ["".join(m.get("text", "") for m in g if m["op"] == "docker_text") for g in got]
        t.eq(what, *[{"lines": min(len(x.splitlines()), 60), "first": x.splitlines()[:3], "rest": [m for m in g if m["op"] != "docker_text"]} for x, g in zip(text, got)])
    for page, i in (("running", "harbour-web"), ("compose", "harbour"), ("running", "none"), ("images", "x"), ("running", "-f"), ("running", "")):
        n = t.new()
        _tell(n, "docker_follow", what="logs", context="harbour", page=page, id=i)
        told(n, 1.5, f"{page} {i} followed")
    n = t.new()
    _tell(n, "docker_follow", what="logs", context="none", page="running", id="harbour-web")
    _tell(n, "docker_follow", context="harbour", page="running", id="harbour-web")
    t.eq("one that can't be", *[sorted(c.told(1), key=lambda m: m.get("op")) for c in n.conns])


MADE_KUBE = r"""#!/bin/sh
echo "$*" >> "$(dirname "$0")/../kube-asked.txt"
case "$*" in
*"--raw"*nodes*) echo '{"items": [{"metadata": {"name": "pier-1"}, "usage": {"cpu": "1500m", "memory": "3000Mi"}}, {"metadata": {"name": "pier-2"}, "usage": {"cpu": "250000000n", "memory": "1Gi"}}]}' ;;
*"--raw"*) case "$*" in *harbour*) echo '{"items": [{"metadata": {"name": "postgres-0", "namespace": "harbour"}, "containers": [{"name": "a", "usage": {"cpu": "120m", "memory": "200Mi"}}, {"name": "b", "usage": {"cpu": "3m", "memory": "1Mi"}}]}]}' ;; *) echo 'Error from server (NotFound): no metrics' >&2; exit 1 ;; esac ;;
*"config view"*slice-2*) echo '{"users": [{"name": "x", "user": {"exec": {"command": "/opt/bin/aws", "args": ["eks", "get-token", "--profile", "tides"]}}}]}' ;;
*"config view"*slice-10*) echo '{"users": [{"name": "x", "user": {"exec": {"command": "gke-gcloud-auth-plugin"}}}]}' ;;
*"--context slice-2 "*) echo 'E1209 10:00:00.000000 1 memcache.go:265] "Unhandled Error"' >&2; echo 'Error loading SSO Token: Token for tides does not exist' >&2; echo 'Unable to connect to the server: getting credentials: exec: executable aws failed with exit code 255' >&2; exit 1 ;;
*"--context slice-10 "*) echo 'Unable to connect to the server: getting credentials: exec: executable gke-gcloud-auth-plugin not found' >&2; exit 1 ;;
*"--context Prod "*get*) echo 'Error from server (Forbidden): pods is forbidden: User "ann" cannot list resource "pods" in API group "" at the cluster scope' >&2; exit 1 ;;
*exec*slow*) echo begun; exec sleep 30 ;;
*exec*odd*) echo out; echo err >&2; exit 7 ;;
*"apply"*) sed 's/^/given: /'; echo "with $*" ;;
*) exec @REST@ "$@" ;;
esac
"""


def _made_kube(t):
    """The made-up kubectl on both hosts with one clock, the same use each time, and clusters that can't be read."""
    began = int(time.time())
    def made(home):
        (home.parent / "kube.json").write_text(json.dumps({"gone": [], "began": began}))
        at = home.parent / "bin/kubectl"
        at.rename(at.with_name("kubectl-made-up"))
        at.write_text(MADE_KUBE.replace("@REST@", str(at.with_name("kubectl-made-up"))))
        at.chmod(0o755)
    _change(t, made)


def _ages(m):
    """Rows but for how old things are to the second: the two hosts are asked one after the other."""
    def row(r):
        old = [i for i, x in enumerate(r.get("tips") or []) if x]
        return {**r, "cells": ["an age" if i in old else c for i, c in enumerate(r["cells"])], "keys": ["an age" if i in old else k for i, k in enumerate(r["keys"])], "containers": re.sub(r"\d+[smhd]\w* ago", "AGO", json.dumps(r.get("containers")))}
    return {**m, "rows": [row(r) for r in m["rows"]]} if m.get("rows") else m


def kube(t):
    "a cluster's kinds, an object, its owner, its pods' logs and commands"
    _made_kube(t)
    _ask(t, "kube", what="contexts")
    for context in ("harbour", "cliff", "fogbound", "slice-2", "slice-10", "Prod", "none", "", "-x"):
        for what in ("check", "connect"):
            _ask(t, "kube", what=what, context=context)
        _ask(t, "kube", what="list", context=context, page="pods", alike=_ages)
    _ask(t, "kube", what="check", context="harbour", server="https://127.0.0.1:1")
    _ask(t, "kube", what="check", context="harbour", server="https://elsewhere.invalid")
    h = {"context": "harbour"}
    kinds = [p["resource"] for s in _ask(t, "kube", what="connect", **h)[0]["sections"] for p in s["pages"] if not p.get("crd")]
    for page in kinds:
        _ask(t, "kube", what="list", page=page, alike=_ages, **h)
    _ask(t, "kube", what="list", page="buoys", crd="buoys.tidewater.example", alike=_ages, **h)
    _ask(t, "kube", what="list", page="x", crd="none.example", **h)
    _ask(t, "kube", what="list", page="none", **h)
    _ask(t, "kube", what="list", page="pods", selector="app=web", alike=_ages, **h)
    _ask(t, "kube", what="list", **h)
    for page, ns, name in (("pods", "harbour", "postgres-0"), ("deployments", "harbour", "web"), ("ingresses", "harbour", "web"), ("persistentvolumeclaims", "harbour", "data-postgres-0"), ("secrets", "harbour", "harbour-keys"), ("releases", "harbour", "harbour"), ("nodes", "", "pier-1"), ("pods", "harbour", "none"), ("pods", "", ""), ("pods", "harbour", "--all")):
        _ask(t, "kube", what="yaml", page=page, namespace=ns, name=name, **h)
    _ask(t, "kube", what="yaml", page="buoys", crd="buoys.tidewater.example", namespace="harbour", name="shoal", **h)
    pods = _ask(t, "kube", what="list", page="pods", alike=_ages, **h)[0]["rows"]
    web = next(r for r in pods if r["owner_name"].startswith("web-"))
    night = next(r for r in pods if r["owner_kind"] == "Job" and r["namespace"] == "night-jobs")
    for kind, ns, name in ((web["owner_kind"], "harbour", web["owner_name"]), ("Job", "night-jobs", night["owner_name"]), ("StatefulSet", "harbour", "postgres"), ("ReplicaSet", "harbour", "none"), ("Node", "", "pier-1"), ("Lighthouse", "harbour", "x"), ("", "", "")):
        _ask(t, "kube", what="owner", kind=kind, namespace=ns, name=name, **h)
    _ask(t, "kube", what="owner", kind="Pod", **h)
    _ask(t, "kube", what="owner", **h)
    for more in ({"name": web["name"], "container": "web"}, {"name": web["name"], "container": "web", "tail": 3}, {"name": web["name"], "previous": True, "container": "web"}, {"name": "none"}, {}):
        _ask(t, "kube", what="logs", namespace="harbour", **more, **h)
    for more in ({"command": ["odd"]}, {"command": ["slow"], "timeout": 1}, {"command": ["nothing"], "container": "web"}, {}, {"command": []}):
        _ask(t, "kube", what="exec", namespace="harbour", name=web["name"], **more, **h)
    _ask(t, "kube", what="exec", command=["x"], **h)
    for more in ({"manifest": "kind: Pod\n"}, {"manifest": "kind: Pod\n", "namespace": "harbour"}, {"manifest": "  "}, {}):
        _ask(t, "kube", what="apply", **more, **h)
    for more in ({"name": web["name"]}, {"name": web["name"]}, {"name": "tide-pool", "force": True}, {"name": "-f"}):
        _ask(t, "kube", what="delete", namespace="harbour", **more, **h)
    _ask(t, "kube", what="nothing", **h)
    _ask(t, "kube", **h)
    t.eq("what kubectl was given", *[sorted(set((_home(s).parent / "kube-asked.txt").read_text().splitlines())) for s in t.sides])


def kube_home(t):
    "Home: a cluster's totals, and how they've been"
    _made_kube(t)
    def steady(m):
        s = m.get("summary")
        return {**m, "summary": {**s, "began": 0, "history": [{**x, "at": 0} for x in s["history"]]}} if s else m
    for context in ("harbour", "cliff", "fogbound", "slice-2", "none"):
        _ask(t, "kube", what="summary", context=context, alike=steady)
    _ask(t, "kube", what="summary", context="harbour", namespaces=["harbour"], alike=steady)
    _ask(t, "kube", what="summary", context="harbour", namespaces=[], alike=steady)
    _ask(t, "kube", what="summary", context="fogbound", alike=steady)
    _ask(t, "kube", what="summary", context="harbour", since=time.time() + 60, alike=steady)
    _ask(t, "kube", what="summary", context="harbour", fresh=True, alike=steady)
    time.sleep(12)
    _ask(t, "kube", what="summary", context="harbour", alike=steady)


def kube_gone(t):
    "with no kubectl, and with no kubeconfig"
    _change(t, lambda home: (home.parent / "kubeconfig").unlink())
    _ask(t, "kube", what="contexts")
    _ask(t, "kube", what="list", context="harbour", page="pods")
    _change(t, lambda home: (home.parent / "bin/kubectl").unlink())
    for what in ("contexts", "connect", "summary", "list"):
        _ask(t, "kube", what=what, context="harbour", page="pods")


def _watched(t, s, what, alike=_ages):
    t.eq(what, *[[alike(m) for m in c.told(s)] for c in t.conns])


def kube_watched(t):
    "a kind watched, the contexts, and what can't be"
    _made_kube(t)
    for more in ({"context": "harbour", "page": "deployments"}, {"context": "harbour", "page": "nodes"}, {"context": "harbour", "page": "secrets"}, {"context": "harbour", "page": "none"}, {"context": "none", "page": "pods"},
                 {"context": "harbour", "page": "buoys", "crd": "buoys.tidewater.example"}, {"context": "-x", "page": "pods"}, {"context": "harbour", "page": "pods", "server": "https://elsewhere.invalid"}):
        n = t.new()
        _tell(n, "kube_follow", what="watch", **more)
        _watched(n, 3, f"watch {more}")
    n = t.new()
    _tell(n, "kube_follow", context="harbour")
    _watched(n, 1, "nothing followed")
    pods, names = t.new(), t.new()
    _tell(pods, "kube_follow", what="watch", context="cliff", page="pods")
    _tell(names, "kube_follow", what="contexts")
    _watched(pods, 3, "cliff's pods")
    _watched(names, 1, "the contexts")
    def gone(home):
        at = home.parent / "kube.json"
        d = json.loads(at.read_text())
        pod = subprocess.run([home.parent / "bin/kubectl-made-up", "--context", "cliff", "get", "pods", "-o", "name"], capture_output=True, text=True, check=True).stdout.split()[0].split("/")[1]
        at.write_text(json.dumps({**d, "gone": [[f"default/{pod}", d["began"]]]}))
    _change(t, gone)
    _watched(pods, 4, "one deleted")
    def renamed(home):
        at = home.parent / "kubeconfig"
        at.write_text(at.read_text().replace('"cliff"', '"cliffs"'))
    _change(t, renamed)
    _watched(names, 4, "a context renamed")
    _watched(pods, 1, "its pods, with it gone")


def kube_unwatched(t):
    "a kind that can't be watched is read instead"
    _made_kube(t)
    n = t.new()
    _tell(n, "kube_follow", what="watch", context="Prod", page="pods")
    t.eq("Prod's pods", *[c.told(45) for c in n.conns])


def kube_logs(t):
    "a pod's log followed"
    _made_kube(t)
    pods = _ask(t, "kube", what="list", page="pods", context="harbour", alike=_ages)[0]["rows"]
    web, ferry = [next(r for r in pods if r["owner_name"].startswith(n + "-")) for n in ("web", "ferry")]
    def told(n, s, what):
        got = [c.told(s) for c in n.conns]
        text = ["".join(m.get("text", "") for m in g if m["op"] == "kube_text") for g in got]
        t.eq(what, *[{"lines": min(len(x.splitlines()), 60), "first": x.splitlines()[:3], "rest": [m for m in g if m["op"] != "kube_text"]} for x, g in zip(text, got)])
    for more in ({"pod": web["name"], "container": "web"}, {"pod": web["name"], "container": "proxy"}, {"pod": ferry["name"], "container": "ferry"}, {"pod": ferry["name"], "container": "ferry", "previous": True}, {"pod": web["name"], "container": "web", "previous": True}, {"pod": "none", "container": "x"}, {"pod": "-x", "container": "x"}):
        n = t.new()
        _tell(n, "kube_follow", what="logs", context="harbour", namespace="harbour", **more)
        told(n, 2.5, f"logs {more}")
    for more in ({"context": "none"}, {"context": "fogbound"}):
        n = t.new()
        _tell(n, "kube_follow", what="logs", namespace="harbour", pod="x", container="y", **more)
        told(n, 2.5, f"logs of {more}")


def follows_left(t):
    "what a follow ran is ended when its connection goes"
    _made_kube(t)
    def running(side):
        root, out = str(_home(side).parent), []
        for p in pathlib.Path("/proc").iterdir():
            if p.name.isdigit():
                try:
                    said = (p / "cmdline").read_bytes().decode(errors="replace").split("\0")
                except OSError:
                    continue
                if root in " ".join(said) and any(w in said for w in ("--watch", "-f", "--follow")):
                    out.append(next(w for w in ("--watch", "-f", "--follow") if w in said))
        return sorted(set(out))
    pod = _ask(t, "kube", what="list", page="pods", context="harbour", alike=_ages)[0]["rows"][0]["name"]
    a, b, d = t.new(), t.new(), t.new()
    _tell(a, "kube_follow", what="watch", context="harbour", page="pods")
    _tell(b, "kube_follow", what="logs", context="harbour", namespace="harbour", pod=pod, container="proxy")
    _tell(d, "docker_follow", what="logs", context="harbour", page="running", id="harbour-web")
    time.sleep(3)
    t.eq("while they're followed", *map(running, t.sides))
    assert len(running(t.sides[1])) >= 2, "nothing followed is seen to run"
    for n in (a, b, d):
        for c in n.conns:
            c.s.close()
            c.f.close()
    time.sleep(6)
    t.eq("once they're not", *[[], running(t.sides[1])])
