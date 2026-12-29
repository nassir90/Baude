"""Signal: the header's switches, and the names a host's glossary has for the chat. The glossary is made up here, in the test host's own folder."""
import json, re, sqlite3, subprocess
from checks import *

CHAT = "Water the seedlings"
TABLES = """CREATE TABLE entity (id INTEGER PRIMARY KEY, checkout TEXT NOT NULL DEFAULT '', scope TEXT NOT NULL DEFAULT '', kind TEXT, canonical TEXT, status TEXT, reason TEXT, attempts INTEGER DEFAULT 0, gave_up_at REAL, fingerprint TEXT, data TEXT, updated_at REAL);
CREATE TABLE alias (checkout TEXT NOT NULL DEFAULT '', scope TEXT NOT NULL DEFAULT '', surface TEXT, entity_id INTEGER);
CREATE TABLE location (id INTEGER PRIMARY KEY, entity_id INTEGER, role TEXT, path TEXT, line INTEGER, snippet TEXT, snippet_start INTEGER, blob TEXT, state TEXT, commit_sha TEXT, branch TEXT, resolver TEXT, note TEXT, resolved_at REAL, rev TEXT);
CREATE TABLE mention (entity_id INTEGER, session TEXT, message TEXT, surface TEXT, head TEXT, dirty INTEGER, written_at REAL, seen_at REAL);"""


def glossary(rig):
    ids = {p.stem for p in (rig.root / "data/baude").rglob("*.json") if CHAT in p.read_text(errors="ignore")}
    at = rig.root / "home/projects/garden/.baude/signal.db"
    at.parent.mkdir(exist_ok=True)
    at.unlink(missing_ok=True)
    c = sqlite3.connect(at)
    c.executescript(TABLES)

    def add(kind, name, status, reason="", places=()):
        n = c.execute("INSERT INTO entity(kind, canonical, status, reason, data) VALUES(?,?,?,?,?)", (kind, name, status, reason, json.dumps({}))).lastrowid
        c.execute("INSERT INTO alias(surface, entity_id) VALUES(?,?)", (name, n))
        for i in ids: c.execute("INSERT INTO mention(entity_id, session, surface) VALUES(?,?,?)", (n, i, name))
        for p in places: c.execute("INSERT INTO location(entity_id, role, path, line, note, state, commit_sha, branch) VALUES(?,?,?,?,?,'committed','0123456789ab','main')", (n, *p))
    add("file", "garden/upload.py", "resolved", places=[("file", "garden/upload.py", None, None)])
    add("env", "RETRY_SECONDS", "resolved", places=[("set", "compose.yml", 4, None), ("read", "garden/upload.py", 12, "twice")])
    add("symbol", "retry", "ambiguous", "two functions have it", [("function", "garden/upload.py", 57, None), ("function", "garden/pump.py", 9, None)])
    add("symbol", "harbour", "resolved", places=[("function", "garden/quay.py", 3, None)])
    add("symbol", "perhaps", "not_found", "nothing has it")
    c.commit()
    c.close()


@check("signal", "P252-1", own=True, s=120, web=True)
def signal_names(p):
    "The header's two switches turn and stay; the page lists the chat's names by kind, filters them, and shows where one is"
    glossary(p.rig)
    p.go_to(CHAT)
    p.press("Signal shows its links")
    p.see("=Show links")
    p.press("Activate Signal")
    p.rest(0.4)
    p.key("esc")
    p.gone("=Show links")
    p.key("ctrl+opt+b")
    p.settle(0.3, 5)
    p.press("=Signal")
    p.see("3 linked · 1 with several matches", 15)
    p.see("Env vars")
    p.lack("perhaps")
    p.press("RETRY_SECONDS")
    p.see("read · garden/upload.py:12  (twice)")
    p.press("All names")
    p.press("Filter names")
    p.type("retry")
    p.gone("garden/upload.py")
    p.see("1 linked · 1 with several matches")


CLOCK = "Repaint the hands"
FERRY = "kind: Deployment\nmetadata:\n  name: ferry\n  namespace: harbour\nspec:\n  replicas: 1\n"


def repository(rig, slow=False):
    """The chat's folder is a repository, with a manifest and a table's; `slow`: git takes its time while there's a file `slow`. The hash of a commit of it."""
    import git_repo
    at = git_repo.make(rig.root, "clock")
    env = {"PATH": "/usr/bin:/bin", "HOME": str(rig.root / "home"), "GIT_CONFIG_NOSYSTEM": "1"}
    git = lambda *a: subprocess.run(["git", "-c", "user.name=Rowan Vale", "-c", "user.email=rowan@example.org", *a], cwd=at, env=env, check=True, capture_output=True, text=True).stdout.strip()
    (at / "deploy").mkdir(exist_ok=True)
    (at / "deploy/ferry.yaml").write_text(FERRY)
    (at / "deploy/far-ferry.yaml").write_text(FERRY.replace("harbour", "far"))
    (at / "clock/wind.py").write_text("MAX_TURNS = 24\n")
    (at / "clock/spring.py").write_text("MAX_TURNS = 8\nSPRING_STEEL = True\n")
    git("add", "-A")
    git("commit", "-q", "-m", "The ferry's manifests")
    if slow:
        w = rig.root / "bin/git"
        w.write_text(f'#!/bin/sh\nn=0; while [ -e {rig.root}/slow ] && [ $n -lt 60 ]; do sleep 0.25; n=$((n+1)); done\nexec /usr/bin/git "$@"\n')
        w.chmod(0o755)
        (rig.root / "slow").write_text("")
    return git("rev-parse", "--short", "HEAD~1")


def told(p, words, last):
    """A chat of the clock's is open, and has been answered with these words."""
    p.go_to(CLOCK)
    p.say("SAY " + words)
    word(p, last, 20)
    p.settle(0.5, 6)


def switch(p, *names):
    """The header's popover opened, these pressed in it, and closed."""
    p.press(p.any("Signal shows its links", "Signal is"))
    p.see("=Show links")
    for n in names:
        p.press("=" + n)
        p.rest(0.3)
    p.key("esc")
    p.gone("=Show links")


def name(p, said, s=15):
    """A name in the chat, once it's a link: where it is."""
    def linked(f):
        at = word(p, said)
        p.move(at)
        try:
            p.cursor("hand", 0.8)
        except Wrong:
            return None
        return at
    return p.until(linked, f"{said!r} a link", s)


def pressed(p, said):
    """A name pressed. (Where it's still being looked up that says so first, and opens it from there: on a busy machine that takes a while.)"""
    p.press(name(p, said))
    p.rest(0.5)
    if p.now.find("Looking it up") or p.now.find("Found."):
        p.show("Found.", 20)
        p.press("=Open")


def plain(p, said):
    """A word of the chat that's no link. (A notice may lie over it for a while.)"""
    def text(f):
        p.move(word(p, said))
        try:
            p.cursor("text", 0.5)
            return True
        except Wrong:
            return None
    p.until(text, f"{said!r} plain words", 12)


def word(p, said, s=8):
    """Where a word of the chat is, once it's there."""
    def at(f):
        pane = p.pane if f.size[0] >= 700 else Rect(0, 56, f.size[0], f.size[1] - 120)
        return next(((w.rect.cx, w.rect.cy) for l in reversed(p.read(f, pane)) for w in l.words if said in w.text and pane.holds(w.rect.cx, w.rect.cy)), None)
    return p.until(at, f"{said!r} in the chat", s)


@check("signal", "B-11", "B-124", "P272-1", own=True, s=150)
def signal_links(p):
    "Names in a reply that the folder has are links without Signal on, a cloud provider's and what isn't there aren't, and Show links takes them away"
    repository(p.rig)
    told(p, "The numbers are in `clock/face.py`, `clock/gone.py` never was, and all of it runs on AWS today.", "today")
    name(p, "clock/face.py")
    for w in ("gone.py", "AWS"):
        plain(p, w)
    switch(p, "Show links")
    p.rest(0.5)
    plain(p, "clock/face.py")


@check("signal", "AM", own=True, s=100)
def signal_flats(p):
    "Names with letters of several bytes are looked up, with Signal off and on, and a chat of them opens again after a restart"
    repository(p.rig)
    told(p, "The chords `B♭+`, `D+/B♭`, `E♭.♯`, `É.py`, `🎵/♭.mp3` and D+/B♭ go with `clock/face.py` today.", "today")
    name(p, "clock/face.py")
    switch(p, "Activate Signal")
    p.rest(4)
    p.again()
    name(p, "clock/face.py", 20)
    p.rest(3)
    name(p, "clock/face.py")


@check("signal", "B-12", "B-125", "P252-1", own=True, s=180)
def signal_on(p):
    "Activate Signal looks up a reply's names, says so with a Show that opens the page: how many were found, each by its kind, what's missing; and off it says what it stopped"
    repository(p.rig)
    told(p, "See `clock/face.py`, `SPRING_STEEL`, `MAX_TURNS`, `clock/gone.py` and the branch `quieter-tick` before `Hand` turns.", "turns")
    p.press("Signal shows its links")
    p.see("=Show links")
    p.press("Activate Signal")
    p.show("Signal is on for this chat", 4)
    p.press("=Show")
    p.key("esc")
    p.show("1 not found", 20)
    for w in ("Files", "Constants", "Branches", "replies read"):
        p.show(w, 5)
    p.press("name clock/gone.py") if p.now.find("name clock/gone.py") else p.press(p.now.find("=clock/gone.py", last=True))
    p.show("Not found", 4)
    p.press("All names")
    p.press("Filter names")
    p.type("steel")
    p.show("1 linked", 4)
    p.press("Signal, for this chat")
    p.show("Signal stopped looking things up", 4)


@check("P763-1", own=True, s=90)
def names_copied(p):
    "A right press on a name copies it whole: a branch by its name, a file by its path and line, one of a chat on another machine by its path there"
    repository(p.rig)
    told(p, "Look at `clock/face.py:3` and `quieter-tick` first.", "first")
    for said, what, whole in (("quieter-tick", "=Copy Name", "quieter-tick"), ("face.py:3", "=Copy Path", "/home/projects/clock/clock/face.py:3")):
        p.right(name(p, said))
        p.press(p.need(what))
        p.rest(0.3)
        expect(p.copied() == whole or whole[0] == "/" and p.copied().startswith(str(p.rig.root)) and p.copied().endswith(whole), f"{said}: it copied {p.copied()!r}")
        p.gone(what)
    far = p.rig.host("attic")
    c = next(c for c in far.chats().values() if c.get("title") and c["state"] in ("idle", "stopped") and not c.get("bot") and not c.get("archived") and c.get("cwd"))
    (pathlib.Path(c["cwd"]) / "rota.txt").write_text("Wren\n")
    p.go_to(tidy(c["title"]))
    p.say("SAY The turns are in [the rota](rota.txt:1) there.")
    p.right(name(p, "rota"))
    p.press(p.need("=Copy Path"))
    p.rest(0.3)
    expect(p.copied() == f"{c['cwd']}/rota.txt:1", f"it copied {p.copied()!r}")


@check("signal", "B-120", own=True, s=200)
def signal_opens(p):
    "A press on a name goes where it is: a file at its line, a branch and a commit in Git, a table in its database's diagram; one with several places asks which"
    sha = repository(p.rig)
    told(p, f"Look at `clock/face.py:3`, `quieter-tick`, `{sha}`, `MAX_TURNS` and the table `captains` first.", "first")
    switch(p, "Activate Signal")
    pressed(p, "face.py:3")
    p.show("NUMBER_3 = 3", 8)
    p.go_to(CLOCK)
    pressed(p, "MAX_TURNS")
    p.show("wind.py:1", 5)
    p.press("wind.py", kind="text")
    p.show("MAX_TURNS = 24", 8)
    p.go_to(CLOCK)
    pressed(p, "quieter-tick")
    p.show("Quieter still", 12)
    pressed(p, sha)
    p.until(lambda f: sum(l.text.startswith("Not pushed yet") for l in f.lines) > 1, "the commit's row and its card", 8)
    pressed(p, "captains")
    p.until(lambda f: f.has("password_hash"), "the table in its diagram", 20)


@check("signal", "B-122", "P936-1", own=True, s=160)
def signal_places(p):
    "A workload's popover has its manifests and where it runs; a press there shows it in Kubernetes, and its open button its card"
    repository(p.rig)
    told(p, "Restart `deployment/ferry` once more tonight.", "tonight")
    switch(p, "Activate Signal")
    p.press(name(p, "deployment/ferry"))
    if not p.until(lambda f: f.has("ferry.yaml") or f.has("2 matches"), "what's known of it", 12) or not p.now.has("ferry.yaml"):
        p.press("=Open")                    # (pressed while it was still looked up)
    p.show("ferry.yaml", 5)
    p.show("far-ferry.yaml", 3)
    expect(not any(l.text.lower().startswith(("file ·", "folder ·")) for l in p.now.lines), "a place says what its logo does")
    # (its rows are the @ list's: 24 points each, the name and the dim words after it of one size)
    a, b = (next(t for t in p.now.texts if re.fullmatch(w + r"\.yaml(:\d+)?", t.text.strip())) for w in ("ferry", "far-ferry"))
    expect(abs(abs(a.rect.cy - b.rect.cy) - 24) < 3, f"its rows are {abs(a.rect.cy - b.rect.cy):.0f} apart")
    sizes = {round(t.size, 1) for t in p.now.texts if not t.icon and abs(t.rect.cy - b.rect.cy) < 6 and t.rect.x >= b.rect.x}
    expect(len(sizes) == 1, f"a row's words are of sizes {sizes}")
    p.show("Running", 15)
    p.press("=Open")
    p.show("Locations", 5)
    p.show("deploy/ferry.yaml", 3)
    p.press("Deployment ferry ·", kind="text")
    p.until(lambda f: f.has("Deployments") and f.has("ferry"), "Kubernetes at it", 20)


@check("signal", "B-122", own=True, s=120)
def signal_as_it_was(p):
    "A place whose line is gone from its file says so when it's opened; from then on its popover and its card have it as it was too"
    repository(p.rig)
    told(p, "It stops at `MAX_TURNS` there.", "there")
    switch(p, "Activate Signal")
    pressed(p, "MAX_TURNS")
    p.show("wind.py:1", 8)
    p.lack("As it was")
    for f in (p.rig.root / "home/projects/clock/clock" / n for n in ("wind.py", "spring.py")):
        f.write_text(f.read_text().replace("MAX_TURNS", "MOST_TURNS"))
    p.press("wind.py", kind="text")
    p.show("The code there changed and this couldn't be found again", 8)
    pressed(p, "MAX_TURNS")
    p.show("As it was", 5)
    p.press("As it was", kind="text")
    p.show("That version of the file wasn't kept", 4)
    pressed(p, "MAX_TURNS")
    p.press("=Open")
    p.show("Locations", 5)
    p.show("As it was", 3)


@check("signal", own=True, s=120)
def signal_kept(p):
    "What Signal finds is kept in the repository's glossary, once its reply is looked up: its host has it for another device, and git doesn't see it"
    repository(p.rig)
    told(p, "The numbers are in `clock/face.py`, and it stops at `MAX_TURNS`.", "stops")
    at = p.rig.root / "home/projects/clock"
    p.rest(1)
    expect(not (at / ".baude").exists(), "a glossary was made with Signal off")
    switch(p, "Activate Signal")

    def names():
        try:
            with sqlite3.connect(f"file:{at}/.baude/signal.db?mode=ro", uri=True) as db:
                return dict(db.execute("SELECT m.surface, e.status FROM mention m JOIN entity e ON e.id = m.entity_id"))
        except sqlite3.Error:
            return {}
    p.until(lambda f: {"clock/face.py", "MAX_TURNS"} <= names().keys(), "both names in it", 15)
    expect(names()["clock/face.py"] == "resolved" and names()["MAX_TURNS"] != "not_found", f"it has {names()}")
    h = p.rig.host()
    chat = next(i for i, c in h.chats().items() if c.get("title") == CLOCK)
    had = h.ask("signal_names", cwd=str(at), session=chat)
    expect({r["surface"] for r in had["refs"]} >= {"clock/face.py", "MAX_TURNS"}, f"its host tells of {had}")
    seen = subprocess.run(["git", "status", "--short"], cwd=at, capture_output=True, text=True).stdout
    expect(".baude" not in seen, f"git sees it: {seen}")


@check("signal", "B-123", own=True, s=160)
def signal_looking(p):
    "A name pressed while it's looked up says so, then what was found, with Open; one that's nowhere offers Try Again"
    repository(p.rig, slow=True)
    (p.rig.root / "slow").unlink()
    told(p, "Good evening to you.", "you")
    switch(p, "Activate Signal")
    p.settle(0.8, 8)
    (p.rig.root / "slow").write_text("")
    p.say("SAY It's in `clock/face.py` or `clock/gone.py` by now.")
    word(p, "now", 20)
    p.press(name(p, "clock/face.py"))
    p.show("Looking it up", 4)
    (p.rig.root / "slow").unlink()
    p.show("Found.", 12)
    p.press("=Open")
    p.show("NUMBER_3 = 3", 8)
    p.go_to(CLOCK)
    p.press(name(p, "gone.py"))
    p.show("Not found", 4)
    p.see("Try Again", 3)


@check("signal", "B-121", own=True, s=150)
def signal_points(p):
    "Pointing at a commit or a branch in a reply lights its row in Git, and says what it is"
    sha = repository(p.rig)
    told(p, f"That came with `{sha}` I think.", "think")
    switch(p, "Activate Signal")
    p.key("ctrl+opt+b")
    p.settle(0.3, 5)
    p.press("=Git")
    p.show("The ferry's manifests", 15)
    p.settle(0.6, 6)
    row = next(l.rect for l in p.now.lines if l.text.startswith("Not pushed yet"))
    p.move((row.cx, 20))
    marks = lambda f: [x[8] for x in f.raw["fill"] if Rect(*x[4:8]).holds(row.x - 3, row.cy)]    # (the light is seen through: not a `fill`)
    was = marks(p.now)
    p.move(name(p, sha))
    p.until(lambda f: marks(f) != was, "the commit's row lit", 4)
    p.show("Not pushed yet", 4)


@check("signal", "P279-1", "2-50", own=True, s=200)
def signal_reader(p):
    "Its reader, a model session, reads the chat a part at a time: a row on the page, its own page with what it linked, and the names it found in plain words are links"
    repository(p.rig)
    told(p, "I moved the numbers into the face module, and Hand is as it was; gears comes later.", "later")
    switch(p, "Activate Signal")
    p.key("ctrl+opt+b")
    p.settle(0.3, 5)
    p.press("=Signal")
    p.show("Reading replies", 15)
    p.show("Part 1 read in", 25)
    p.show("the face module", 5)
    p.settle(0.5, 6)
    p.press("Part 1 read in", kind="text")
    p.show("Linked the face module (file), Hand (symbol)", 5)
    p.show("Not in the code: gears", 3)
    log = "\n".join(f.read_text(errors="replace") for f in p.rig.root.rglob("fake-claude.log"))
    expect("--tools" in log and '"Read,Grep,Glob"' in log and "--no-session-persistence" in log, "the reader ran with more than reading")
    p.press("All names")
    pressed(p, "module")
    p.show("NUMBER_1 = 1", 8)


@check("signal", "P359-1", own=True, s=150)
def signal_narrow(p):
    "On a phone's width the chat's header has Signal's button with its switches, and the names in its replies are links"
    repository(p.rig)
    told(p, "The numbers are in `clock/face.py` as ever.", "ever")
    p.resize(420, 800)
    p.settle(0.4, 5)
    switch(p, "Activate Signal")
    pressed(p, "clock/face.py")
    p.show("NUMBER_3 = 3", 8)


@check("signal", "2-49", own=True, s=120)
def two_switches(p):
    "The header's Signal has two switches, Show links and Activate Signal, for this chat alone; a new chat starts with it off"
    repository(p.rig)
    told(p, "It's all in `clock/face.py` and `clock/wind.py` again.", "again")
    p.press(p.any("Signal shows its links", "Signal is"))
    top = p.see("=Show links").rect
    p.rest(0.4)
    f = p.now
    two = {tidy(x.name or x.value): x.on for x in f.controls if x.seen.x > top.x - 20 and 44 < x.rect.cy < 140}
    expect(two == {"Show links": True, "Activate Signal": False}, f"they begin {two}")
    p.shot("signal-switches.png")
    p.press("=Activate Signal")
    p.rest(0.5)
    on = lambda f: next((c for c in f.controls if tidy(c.name or c.value) == "Activate Signal"), None)
    p.until(lambda f: on(f) and on(f).on, "it on", 3)
    p.key("esc")
    p.gone("=Show links")
    p.press(p.see("New session"))
    p.until(lambda f: p.box, "its box")
    p.rest(0.5)
    p.press(p.any("Signal shows its links", "Signal is"))
    p.see("=Show links")
    expect(not p.until(on, "its switch", 4).on, "a new chat has it on")


@check("signal", "2-51", own=True, s=120)
def companies_are_words(p):
    "With Signal on Cloudflare, Vercel, Supabase, Shopify and AWS are plain words, in the reply and on Signal's page; the file beside them is a link"
    repository(p.rig)
    told(p, "We host `clock/face.py` on Cloudflare, Vercel, Supabase, Shopify and AWS by turns.", "turns")
    switch(p, "Activate Signal")
    name(p, "clock/face.py")
    for w in ("Cloudflare", "Vercel", "Supabase", "Shopify", "AWS"):
        plain(p, w)
    p.key("ctrl+opt+b")
    p.settle(0.3, 5)
    p.settle(0.4, 4)
    p.press(p.need("Signal", inside=Rect(p.box.rect.right + 14, 0, 2000, 130)))
    p.show("replies read", 20)
    page = Rect(p.box.rect.right + 14, 130, 2000, 2000)
    p.until(lambda f: f.has("face.py", page), "the file on Signal's page", 8)
    for w in ("Cloudflare", "Vercel", "Supabase", "Shopify"):
        expect(not p.now.has(w, page), f"{w} is on Signal's page")


@check("signal", "6-276", own=True, s=120)
def card_by_the_same_press(p):
    "A press on a linked name opens its card, a press on the same name shuts it, and it stays shut"
    sha = repository(p.rig)
    told(p, f"That came with `{sha}`, and `MAX_TURNS` with it.", "it")
    switch(p, "Activate Signal")
    at = name(p, "MAX_TURNS")
    # (it's in two files: the card has the one that's found first, or both)
    card = lambda f: re.search(r"(wind|spring)\.py:1", f.all)
    for _ in range(2):
        p.press(at)
        p.until(card, "its card", 5)
        w = p.watch()
        p.press(at)
        p.rest(0.8)
        shut = [bool(card(f)) for f in w.stop().frames]
        expect(not any(a < b for a, b in zip(shut, shut[1:])), "it came back")
        expect(not card(p.now), "it's open still")


@check("signal", "6-275", ways=(DARK, LIGHT), own=True, s=150)
def links_change_nothing(p):
    "As its names become links no line of a reply moves, its list keeps its gaps, its table and its code are there once, and a selection goes over the links whole"
    repository(p.rig, slow=True)
    (p.rig.root / "slow").unlink()
    told(p, "Good evening to you.", "you")
    switch(p, "Activate Signal")
    p.settle(0.8, 8)
    (p.rig.root / "slow").write_text("")
    # (pasted: typed, the box carries a list on and closes the code by itself)
    p.verb("call Clip " + json.dumps({"text": "SAY The numbers:\n\n- one in `clock/face.py` now\n- two in `clock/wind.py` now\n- three nowhere\n\n| part | where |\n|---|---|\n| hands | `clock/face.py` |\n\n```\nturn --all\n```\n\nAnd that was all of them."}))
    p.rest(0.3)
    p.press(p.box)
    p.key("cmd+v")
    p.until(lambda f: "all of them" in p.box.value, "it pasted", 4)
    p.key("cmd+enter")
    word(p, "them", 20)
    p.settle(0.6, 6)
    look = lambda f: [(tidy(l.text), round(l.rect.y, 1)) for l in p.read(f) if l.rect.y > first]
    first = p.now.find("The numbers:", kind="text", inside=p.pane, last=True).rect.y - 1
    was = look(p.now)
    (p.rig.root / "slow").unlink()
    name(p, "clock/wind.py")
    p.move((p.pane.right - 30, p.pane.y + 20))
    p.settle(0.6, 6)
    p.shot("signal-links.png")
    now = look(p.now)
    expect(sorted({y for _, y in now}) == sorted({y for _, y in was}), f"lines moved: {was} -> {now}")
    # (under the message, which has them too)
    all = [w for w, _ in now]
    expect(sum("turn --all" in w for w in all) == sum("turn --all" in w for w, _ in was) and sum("hands" in w for w in all) == sum("hands" in w for w, _ in was), f"the code or the table is drawn twice: {all}")
    # (the reply's, which come after the message's own)
    a, b = (p.now.find(w, kind="text", inside=p.pane, last=True).rect for w in ("one in", "three nowhere"))
    p.drag((a.x + 1, a.cy), (b.right + 4, b.cy))
    p.key("cmd+c")
    got = p.copied()
    expect("one in" in got and "clock/face.py" in got and "clock/wind.py" in got and "three nowhere" in got, f"over the links it copied {got!r}")


@check("6-277", ways=(DARK,), own=True, s=90)
def names_never_in_the_way(p):
    "While two hundred names of files are looked up, what's typed is drawn at once and scrolling keeps up"
    p.mine()
    cwd = pathlib.Path(p.rig.host().chats()[p.rig.ids.get(p.key_of_chat, p.key_of_chat)]["cwd"])
    folder = cwd / "many"
    folder.mkdir(exist_ok=True)
    for i in range(200):
        (folder / f"lamp{i}.py").write_text(f"N = {i}\n")
    for i in range(4000):
        (folder / f"other{i}.txt").write_text("")
    p.press(p.box)
    p.write(p.box, "SAY " + " ".join(f"`many/lamp{i}.py`" for i in range(200)))
    w = p.watch()
    p.key("cmd+enter")
    p.show("lamp199.py", 10)
    p.type("the oil is in and the wicks are cut")
    for _ in range(6):
        p.scroll(p.pane, 300)
        p.rest(0.05)
    for _ in range(6):
        p.scroll(p.pane, -300)
        p.rest(0.05)
    p.until(lambda f: p.box.value == "the oil is in and the wicks are cut", "what was typed", 2)
    ms = sorted(w.cost())
    quick(ms[int(len(ms) * 0.98)] < 50, f"a frame took {ms[-1]:.0f} ms, one in fifty {ms[int(len(ms) * 0.98)]:.0f}")


@check("signal", own=True, s=120)
def signal_tools(p):
    "A tool's card has what it takes and gives from the kept types, how often it was called here with the last inputs, and Tools stays as it's switched"
    # (nothing's fetched: what's kept is there already)
    (p.rig.root / "bin/curl").write_text("#!/bin/sh\nexit 22\n")
    (p.rig.root / "bin/curl").chmod(0o755)
    at = next((p.rig.root / "apps").glob("signal_tools*")) / "data/baude/tool-schemas/2.1.77"
    at.mkdir(parents=True)
    (at / "sdk-version").write_text("0.3.77")
    (at / "sdk-tools.d.ts").write_text("export interface BashInput {\n  /** The command to run */\n  command: string;\n  timeout?: number;\n}\nexport interface BashOutput {\n  stdout: string;\n}\n")
    (at / "tools-reference.md").write_text("| `Bash` | Runs a line of [shell](#bash-tool) | Yes |\n")
    repository(p.rig)
    p.go_to(CLOCK)
    p.say("SHELL echo tick")
    p.see("(exit 0)", 20)
    told(p, "The Bash tool did it all.", "all")
    switch(p, "Activate Signal")
    p.key("ctrl+opt+b")
    p.settle(0.3, 5)
    p.press("=Signal")
    on = lambda f: any(c.selected and "Tool schemas" in str(c.value) for c in f.controls)
    expect(not on(p.now), "Tools is on by itself")
    p.press("=Tools")
    p.until(on, "Tools, on", 4)
    p.press("Bash tool", kind="text")
    p.show("Runs a line of shell", 8)
    p.show("Asks your permission: yes", 3)
    p.show("The command to run", 3)
    p.show("Output", 3)
    p.show("Called 1 time in this chat", 3)
    p.show('"command": "echo tick"', 3)
