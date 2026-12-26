"""The side panel's Git page, on a made-up history (test/git_repo.py)."""
import json
import os
import subprocess
import time
import git_repo
from checks import *
from checks.settings import apart
from checks.files import still
from checks.work import panel


def git(p):
    git_repo.make(p.rig.root)
    p.go_to("Fix the slow clock")
    at = panel(p, "Git")
    p.until(lambda f: f.find("The wheels, each in", kind="text", inside=at), "its commits", 10)
    return at


def tap(p, at, words, s=5):
    p.press(p.until(lambda f: f.find(words, kind="text", inside=at), words, s).rect)


@check("5-67", "6-208", "6-210", ways=(DARK, LIGHT), own=True, s=70, web=True)
def a_commit_read(p):
    "A commit says what it changed under a log that stays put; a file of it shows only its own diff, and back is its files"
    at = git(p)
    row = lambda f: f.find("Tick number 33", kind="text", inside=at).rect.y
    was = row(p.now)
    tap(p, at, "The wheels, each in")
    p.until(lambda f: f.find("20 files", kind="text", inside=at) and f.find("=hands.py", kind="text", inside=at), "its files", 6)
    expect(abs(row(p.now) - was) < 1, "the log moved")
    expect("name.strip()" not in p.now.words(at), "a diff shows before a file's pressed")
    tap(p, at, "=hands.py")
    p.until(lambda f: "name.strip().title()" in f.words(at) and "wheel_00" not in f.words(at), "that file's diff alone", 5)
    p.press("Back to the commit")
    p.until(lambda f: f.find("=hands.py", kind="text", inside=at) and "name.strip()" not in f.words(at), "its files again", 4)


@check("1-87", "1-88", "1-89", "6-215", ways=BOTH, own=True, s=70, web=True)
def branches_picked(p):
    "The branches this chat touched are first and shown; typing finds one, and picking it shows it alone"
    at = git(p)
    head = Rect(at.x, at.y, at.w, 60)
    p.press(p.until(lambda f: f.find("slow-clock", kind="text", inside=head), "the picker", 4).rect)
    p.until(lambda f: f.find("wall-colour", kind="text", inside=at), "the list", 4)
    y = lambda name: p.now.find(name, kind="text", inside=Rect(at.x, at.y + 60, at.w, at.h)).rect.y
    expect(y("=main") < y("slow-clock") < y("wall-colour"), "the chat's own aren't first")
    p.type("wall")
    p.until(lambda f: f.find("wall-colour", kind="text", inside=at) and not f.find("quieter-tick", kind="text", inside=at), "only what was typed", 3)
    p.settle(0.25, 3)  # The filtered row has moved up to the top of the menu.
    tap(p, at, "wall-colour")
    p.gone("Search branches", kind="text", inside=at)
    p.until(lambda f: f.find("wall-colour", kind="text", inside=head) and not f.find("Not pushed yet", kind="text", inside=at), "that branch alone", 6)
    p.press(p.see("wall-colour", kind="text", inside=head).rect)
    menu = Rect(at.x, head.bottom, at.w, at.bottom - head.bottom)
    def branch(name, where):
        return p.until(lambda f: next((t.rect for t in f.texts if t.text.startswith(name) and t.rect.meets(where)), None), name, 6)
    p.press(branch("slow-clock", menu), mods="shift")
    branch("+1", head)
    p.see("slow-clock", 6, kind="text", inside=head)
    p.shot(f"git-branches-{'light' if p.light else 'dark'}.png")
    p.settle(0.25, 3)
    p.press(branch("slow-clock", menu), mods="cmd")
    p.until(lambda f: f.find("wall-colour", kind="text", inside=head) and not f.find("+1", kind="text", inside=head), "only the first branch again", 6)
    p.key("esc")


@check("1-90", ways=(DARK,), own=True, s=70, web=True)
def each_chat_its_own(p):
    "Another chat's Git page shows nothing of this one's, and coming back finds the commit still open"
    at = git(p)
    tap(p, at, "The wheels, each in")
    p.until(lambda f: f.find("20 files", kind="text", inside=at), "its files", 6)
    p.go_to("Two messages waiting")
    expect(not p.now.find("20 files", kind="text", inside=at) and not p.now.find("The wheels, each in", kind="text", inside=at), "the first chat's commit shows in the second")
    p.go_to("Fix the slow clock")
    p.until(lambda f: f.find("20 files", kind="text", inside=at), "the commit as it was left", 6)


PULLS = range(12, 31)


def names_pulls(p):
    """The Git page of a chat that names 19 pull requests; where the page is."""
    git_repo.make(p.rig.root)
    p.rig.pulls()
    p.go_to("Fix the slow clock")
    at = panel(p, "Git")
    p.until(lambda f: f.find("=30", kind="text", inside=at) and f.find("Said on main since", kind="text", inside=at), "its pull requests", 15)
    p.see("=Auto-fix", 15, kind="text", inside=at)      # (its line comes once the branch's own is found, and moves what's under it)
    p.settle(0.4, 4)
    return at


def over_log(p, at, f=None):
    """The lines of the pull requests over the log."""
    f = f or p.now
    foot = f.find("Said on main since", kind="text", inside=at).rect.y - 30
    head = at.y + 64                    # (under Auto-fix's line, which a tip may lie over)
    return [l for l in f.lines if l.rect.x >= at.x and l.rect.y > head and l.rect.bottom < foot + 8]


@check("5-66", "1-93", "1-94", "2-60", "6-209", "6-214", ways=BOTH, own=True, s=100, web=True)
def pulls_whole(p):
    "Every pull request the chat names is over the log with its number and whole title, all of them reached by scrolling, its state's colour readable; one opens to its description"
    at = names_pulls(p)
    tag = f"{'light' if p.light else 'dark'}-{p.now.size[0]:.0f}"
    p.shot(f"git-pulls-{tag}.png")
    rows = over_log(p, at)
    first = next(l for l in rows if l.text.strip().startswith("14")).words[0].rect
    title = next(l for l in rows if "Fix the slow clock" in l.text)
    middle = next(w for w in title.words if w.text.strip().startswith("Fix")).rect.cy
    expect(abs(first.cy - middle) <= 1, f"the number's middle is at {first.cy}, its title's first line's at {middle}")
    # (its tags in the chat's words too)
    near = {}
    for l in p.read():
        for w in l.words:
            if re.fullmatch(r"(1[2-9]|2\d|30),?", w.text.strip()) and (under := p.now.fill(w.rect.cx, w.rect.cy)): near[w.text.strip()] = round(apart(w.ink, under[:6]), 1)
    expect(len(near) == len(PULLS), f"tags in the chat: {near}")
    where, seen, words, best = (at.x + at.w / 2, first.cy + 20), set(), "", {}
    for _ in range(40):
        for l in over_log(p, at):
            words += " " + l.text
            for w in l.words:
                if w.text.strip().isdigit() and w.rect.x < at.x + 60:
                    seen.add(int(w.text))
                    under = p.now.fill(w.rect.cx, w.rect.cy)
                    if under: best[int(w.text)] = max(best.get(int(w.text), 0), round(apart(w.ink, under[:6]), 1))      # (a tip may lie over it once)
        if set(PULLS) <= seen: break
        p.scroll(where, 50)
        p.rest(0.3)
    expect(set(PULLS) <= seen, f"never in sight: {sorted(set(PULLS) - seen)}")
    expect("Every hand of the" in words and "colour and speed" in tidy(words), "the long title is cut")
    expect(not re.search(r"\d+ more", words), "some are behind a line that says how many more")
    dull = {k: v for k, v in [*best.items(), *((f"chat's {k}", v) for k, v in near.items())] if v < 4.5}
    expect(not dull, f"numbers too near their ground: {dull}")
    left = [(l.text, round(l.rect.y)) for l in over_log(p, at) if l.text.strip()[:2].isdigit()]
    asked = lambda: len((p.rig.root / "gh.log").read_text().splitlines())
    n = asked()
    p.press("Fetch, and read the history again")
    p.until(lambda f: asked() > n, "GitHub asked again", 10)
    p.rest(1)
    now = [(l.text, round(l.rect.y)) for l in over_log(p, at) if l.text.strip()[:2].isdigit()]
    expect(now == left, f"read again, the list went from {left[:3]} to {now[:3]}")
    p.scroll(where, -5000)
    p.settle(0.3, 3)
    r = p.until(lambda f: next((l for l in over_log(p, at, f) if l.text.strip().startswith("14")), None), "the first again", 4).rect
    p.press((r.x + 12, r.cy))
    p.until(lambda f: f.find("The hands went round once", kind="text", inside=at), "what it says", 8)
    f = p.settle(0.3, 3) or p.now
    said = p.now.words(at)
    p.shot(f"git-pull-read-{tag}.png")
    low = p.see("The hands went round once", kind="text", inside=at).rect
    for _ in range(4):                  # (the rest of it's further down in a low window)
        p.scroll((low.cx, low.cy), 80)
        p.rest(0.3)
        said += " " + p.now.words(at)
    # (whoever made it is a picture, with no name by it: 5-70)
    for w in ("Open", "slow-clock into main", "Why", "the hour hand moves too", "Degrees", "seconds * 0.1"):
        expect(w in said, f"{w} isn't in it: {said[-700:]}")
    expect("##" not in said and "**" not in said, "its text isn't formatted")


@check("P257-1", ways=(DARK,), own=True)
def faces_of_authors(p):
    "Who made a commit has their picture from GitHub where that's known, else their initials"
    from heavy import png
    (p.rig.root / "web").mkdir(exist_ok=True)
    (p.rig.root / "web/7").write_bytes(png(40, 40, (200, 60, 60), (240, 120, 60)))
    at = git(p)
    small = lambda f: [Rect(*x[:4]) for x in f.raw["pic"] if at.holds(x[0] + x[2] / 2, x[1] + x[3] / 2) and 12 < x[2] < 30]
    p.until(small, "a picture beside a commit", 8)
    p.settle(0.4, 4)
    p.shot("git-faces.png")
    expect(p.now.find("=WH", kind="text", inside=at), "one with no picture hasn't their initials")
    expect(not p.now.find("=RV", kind="text", inside=at), "one with a picture has their initials")


@check("5-68", "6-212", ways=(DARK,), own=True, s=100, web=True)
def pulls_divided(p):
    "The line between the pull requests and the commits is dragged either way, can be had back once the commits have all the room, and is where it was left when the page is opened again"
    at = names_pulls(p)
    foot = lambda f=None: (f or p.now).find("Said on main since", kind="text", inside=at).rect.y
    was = still(p, foot)
    grip = lambda: (at.x + at.w / 2, foot() - 29)
    p.drag(grip(), by=(0, -60))
    p.settle(0.3, 3)
    less = foot()
    expect(abs(was - less - 60) < 8, f"dragged up by 60 it went from {was} to {less}")
    p.drag(grip(), by=(0, -900))
    p.settle(0.3, 3)
    expect(not over_log(p, at), "the commits haven't all the room")
    p.drag(grip(), by=(0, 90))          # (it can still be taken hold of)
    p.settle(0.3, 3)
    now = foot()
    expect(over_log(p, at), "the pull requests aren't back")
    p.go_to("Two messages waiting")
    p.go_to("Fix the slow clock")
    p.until(lambda f: f.find("Said on main since", kind="text", inside=at), "the page again", 8)
    p.see("=Auto-fix", 15, kind="text", inside=at)
    p.settle(0.4, 3)
    expect(abs(foot() - now) < 2, f"it was left at {now} and is at {foot()}")


@check("1-91", ways=(DARK,), own=True, s=100, web=True)
def fetched_anew(p):
    "The page read anew fetches first: a commit pushed from elsewhere comes in; with the remote gone it says it couldn't fetch, and the history stays"
    at = git(p)
    again = lambda: p.press("Fetch, and read the history again")
    far = p.rig.root / "home/far/github.com/acme/clock.git"
    env = {"PATH": "/usr/bin:/bin", "HOME": str(p.rig.root / "home"), "GIT_CONFIG_NOSYSTEM": "1", **{f"GIT_{w}_{k}": v for w in ("AUTHOR", "COMMITTER") for k, v in (("NAME", "Wren Hollis"), ("EMAIL", "wren@example.org"))}}
    run = lambda *a: subprocess.run(["git", "-C", str(far), *a], env=env, check=True, capture_output=True, text=True).stdout.strip()
    run("update-ref", "refs/heads/slow-clock", run("commit-tree", "slow-clock^{tree}", "-p", "slow-clock", "-m", "Pushed from the attic"))
    again()
    p.until(lambda f: f.find("Pushed from the attic", kind="text", inside=at), "what was pushed from elsewhere", 12)
    far.rename(far.with_name("gone.git"))
    again()
    p.see("Couldn't fetch", 12)
    p.shot("git-fetch-failed.png")
    p.see("Pushed from the attic", kind="text", inside=at)


def pull(n, title, state="OPEN", head="", draft=False, said=""):
    """A pull request as gh tells it."""
    return {"number": n, "title": title, "url": f"https://github.com/acme/notes/pull/{n}", "state": state, "isDraft": draft, "reviewDecision": "", "headRefName": head or f"fix/{n}", "isCrossRepository": False,
            "body": said, "author": {"login": "wren"}, "baseRefName": "main", "createdAt": "2026-06-01T09:00:00Z", "commits": [],
            "headRepositoryOwner": {"login": "acme"}, "mergeable": "MERGEABLE", "headRefOid": "0" * 40, "statusCheckRollup": [], "comments": [], "reviews": []}


def with_pulls(p, pulls):
    """That made-up history, its remote one on GitHub that answers no fetch, and a gh that knows these."""
    git_repo.make(p.rig.root)
    at = p.rig.root / "home/projects/clock"
    subprocess.run(["git", "-C", str(at), "remote", "set-url", "origin", "https://github.com/acme/notes.git"], check=True, env={"PATH": "/usr/bin:/bin", "HOME": str(p.rig.root / "home")})
    p.rig.filing()
    (p.rig.root / "gh.lists").write_text(json.dumps({"issue": [], "pr": pulls, "user": {"login": "ada"}}))
    p.rest(2 * rigs.longer())                   # (`filing` starts the host again)
    p.go_to("Fix the slow clock")


def tag_of(f, n, at):
    """Every place a pull request's number stands alone there, as in its tag."""
    return [t for t in f.texts if t.text == str(n) and t.rect.meets(at)]


@check("6-208", ways=BOTH, own=True, s=90)
def pulls_listed(p):
    "A branch's pull request is a tag at its tip and in the list beside the log, merged ones purple; the list scrolls and stays where it was over a refresh; a fetch that's refused is said"
    many = [pull(n, f"The clock, part {n}", ("OPEN", "MERGED", "CLOSED")[n % 3]) for n in range(61, 76)]
    with_pulls(p, [pull(40, "Fix the slow clock", head="slow-clock", said="Six degrees a minute."), pull(41, "Green walls", "MERGED", head="wall-colour"), *many])
    p.say("SAY See " + ", ".join(x["url"] for x in many))
    p.until(lambda f: tag_of(f, 61, p.pane), "them named in a reply", 12)
    p.done()
    at = panel(p, "Git")
    p.until(lambda f: f.find("Not pushed yet", kind="text", inside=at), "its commits", 10)
    p.until(lambda f: tag_of(f, 40, at), "the branch's own pull request", 12)
    named = lambda f: [l for l in f.lines if l.text.startswith("The clock, part") and l.seen.meets(at)]
    rows = p.until(named, "the ones it speaks of", 8)
    p.shot(f"git-pulls-{p.name}.png")
    tip = p.now.find("Not pushed yet", kind="text", inside=at).rect
    expect(any(0 < tip.y - t.rect.y < 40 for t in tag_of(p.now, 40, at)), "no tag at the branch's tip")
    first = lambda f: [(l.text, round(l.rect.y)) for l in named(f)]
    n = next(l for l in rows if int(l.text.split()[3]) % 3 == 1).text.split()[3]
    ink = tag_of(p.now, n, at)[0].ink
    r, g, b = (int(ink[i:i + 2], 16) for i in (0, 2, 4))
    expect(b > r > g, f"a merged one is {ink}, not purple")
    tag, title = tag_of(p.now, n, at)[0].rect, next(l for l in named(p.now) if l.text.split()[3] == n).rect
    expect(abs(tag.cy - title.cy) < 2, f"its tag is at {tag.cy:.1f}, its name at {title.cy:.1f}")
    was = first(p.now)
    p.scroll((rows[-1].rect.cx, rows[-1].rect.cy), 90)
    p.until(lambda f: first(f) != was, "the list scrolled", 3)
    p.settle(0.3, 4)
    was = first(p.now)
    p.press(p.until(lambda f: f.find("Fetch", role="button", inside=at), "the refresh", 3))
    p.see("Couldn't fetch", 15)
    p.settle(0.5, 6)
    expect(first(p.now) == was, f"the list moved over a refresh: {was} is {first(p.now)}")
    # The same number can be repeated on a row clipped by the dock divider.
    tip = p.see("Not pushed yet", kind="text", inside=at).rect
    p.press(next(t.rect for t in tag_of(p.now, 40, at) if 0 < tip.y - t.rect.y < 40))
    p.until(lambda f: "Six degrees a minute." in f.words(at), "what it says", 6)


@check("6-208", "2-63", ways=(DARK,), own=True, s=90, web=True)
def autofix_kept(p):
    "Auto-fix stands on the page of a branch with an open pull request; turned on, the chat's host keeps it, and turned off it's off"
    with_pulls(p, [pull(40, "Fix the slow clock", head="slow-clock")])
    at = panel(p, "Git")
    switch = p.until(lambda f: f.find("Follow this pull request", role="button", inside=at), "Auto-fix", 15)
    kept = lambda: next(c for c in p.rig.host().chats().values() if c["title"] == "Fix the slow clock").get("autofix")
    expect(not kept(), "it was on")
    p.press(switch)
    p.until(lambda f: kept(), "it on at the host", 6)
    p.go_to("Two messages waiting")
    p.go_to("Fix the slow clock")
    p.press(p.until(lambda f: f.find("Follow this pull request", role="button", inside=at), "Auto-fix again", 8))
    p.until(lambda f: not kept(), "it off at the host", 6)
    # (turned on by its agent's tool, or another app: the same switch)
    p.rig.host().ask("autofix", session=p.rig.ids["clock"], on=True)
    p.until(lambda f: kept(), "it on again at the host", 6)
    p.rest(0.5)
    p.press(p.until(lambda f: f.find("Follow this pull request", role="button", inside=at), "Auto-fix still there", 4))
    p.until(lambda f: not kept(), "it off again: the switch had moved", 6)


def committed(p, *args, **more):
    """git in the made-up repository's folder, as Rowan."""
    env = {"PATH": os.environ["PATH"], "HOME": str(p.rig.root) + "/home", "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1",
           **{f"GIT_{who}_{what}": said for who in ("AUTHOR", "COMMITTER") for what, said in (("NAME", "Rowan Vale"), ("EMAIL", "rowan@example.org"))}}
    return subprocess.run(["git", *args], cwd=str(p.rig.root) + "/home/projects/clock", env=env, check=True, capture_output=True, text=True, **more).stdout


@check("1-86", "1-92", ways=BOTH, own=True, s=80, web=True)
def long_names(p):
    "A branch of ninety letters is cut in the picker and a title of a hundred and twenty takes two lines, the second under the first; neither makes the panel wider"
    git_repo.make(p.rig.root)
    branch, title = "pendulum/" + "a-longer-swing-" * 6, "Hang the pendulum on a longer rod " + "so that it swings once a second and no faster " * 2 + "than it should"
    committed(p, "checkout", "-q", "-b", branch.strip("-"))
    committed(p, "commit", "-q", "--allow-empty", "-m", title)
    p.go_to("Fix the slow clock")
    at = panel(p, "Files")
    p.settle(0.4, 4)
    was = p.edge
    p.press("=Git")
    p.until(lambda f: f.find("Hang the pendulum", kind="text", inside=at), "its commits", 10)
    p.settle(0.4, 4)
    p.shot(f"git-long-{'light' if p.light else 'dark'}.png")
    expect(abs(p.edge - was) < 1, f"the panel's edge went from {was:.0f} to {p.edge:.0f}")
    name = p.now.find("pend", kind="text", inside=Rect(at.x, at.y, at.w, 60))
    expect(name and "…" in name.text, f"the picker says {name and name.text!r}")
    first = p.now.find("Hang the pendulum", kind="text", inside=at)
    under = [l for l in p.now.lines if l.rect.x >= at.x and first.rect.y + 8 < l.rect.y < first.rect.y + 60]
    second = next((l for l in under if l.text.split()[0] in title.split()), None)
    expect(second, f"no second line: {[l.text for l in under]}")
    expect(abs(second.words[0].rect.x - first.rect.x) < 1.5, f"the second line starts at {second.words[0].rect.x:.0f}, the first at {first.rect.x:.0f}")
    past = [l.text for l in p.now.lines if l.rect.x >= at.x and l.rect.right > p.now.size[0] + 1]
    expect(not past, f"past the edge: {past}")


@check("6-211", ways=(DARK,), own=True, s=110, web=True)
def many_commits(p):
    "A thousand commits flung through and a diff of five thousand lines: what's read moves as one thing; a commit that comes meanwhile moves none of it"
    git_repo.make(p.rig.root)
    stream = []
    tip = committed(p, "rev-parse", "HEAD").strip()
    for n in range(1000):
        said = f"Wind it up for day {n}"
        stream.append(f"commit refs/heads/slow-clock\ncommitter Rowan Vale <rowan@example.org> {int(time.time()) - 60000 + n} +0000\ndata {len(said)}\n{said}\n" + (f"from {tip}\n" if n == 0 else ""))
    body = "".join(f"tooth = {n}\n" for n in range(5000))
    stream.append(f"commit refs/heads/slow-clock\ncommitter Rowan Vale <rowan@example.org> {int(time.time()) - 50000} +0000\ndata 15\nCut every tooth\nM 644 inline teeth.py\ndata {len(body)}\n{body}\n")
    committed(p, "fast-import", "--quiet", "--force", input="".join(stream))
    committed(p, "reset", "-q", "--hard")
    p.go_to("Fix the slow clock")
    at = panel(p, "Git")
    p.until(lambda f: f.find("Wind it up for day 99", kind="text", inside=at), "its commits", 15)
    p.settle(0.5, 6)

    def flung(where, dy):
        with p.watch() as w:
            p.fling((where.cx, where.cy), dy)
            p.settle(0.3, 25)
        w.stop().smooth(where).never_blank(inside=where)
        return sorted(w.cost())
    # (over the log, not the card under it)
    top = p.now.find("Wind it up for day 99", kind="text", inside=at).rect.y
    log = Rect(at.x, top, at.w, at.cy - 40 - top)
    costs = flung(log, 6000)
    p.until(lambda f: not f.find("Wind it up for day 99", kind="text", inside=at) and f.find("Wind it up for day", kind="text", inside=at), "older ones", 5)
    there = lambda f: {l.text: round(l.rect.y) for l in f.lines if l.text.startswith("Wind it up") and l.rect.meets(log)}

    def still():
        """Where its rows are once the fling is over, however slowly the page takes it: the same for a second."""
        at_, since = there(p.now), time.time()
        while time.time() - since < 1:
            p.rest(0.1)
            if there(p.now) != at_: at_, since = there(p.now), time.time()
        return at_
    was = still()
    committed(p, "commit", "-q", "--allow-empty", "-m", "One more while you read")
    p.rest(4)
    now = there(p.now)
    expect(was and now == was, f"what was read moved: {list(was.items())[:3]}, then {list(now.items())[:3]}")
    # (asked for by hand too)
    p.press(p.until(lambda f: f.find("Fetch", role="button", inside=Rect(at.x, at.y - 60, at.w, 140)), "the refresh", 3))
    p.rest(3)
    now = there(p.now)
    expect(now == was, f"what was read moved as it was fetched: {list(was.items())[:3]}, then {list(now.items())[:3]}")
    p.fling((log.cx, log.cy), -9000)
    p.until(lambda f: f.find("Cut every tooth", kind="text", inside=log), "the newest", 15)
    still()
    tap(p, log, "Cut every tooth", 15)
    tap(p, at, "teeth.py", 8)
    p.until(lambda f: "tooth = 3" in f.words(at), "its diff", 10)
    p.settle(0.4, 5)
    text = p.now.find("tooth = 3", kind="text", inside=at)
    costs += flung(Rect(at.x, text.rect.y, at.w, at.bottom - text.rect.y), 6000)
    worst = sorted(costs)[-3]
    quick(worst < 50, f"a frame took {worst:.0f} ms")


@check("5-71", ways=(DARK,), own=True, s=70, web=True)
def branches_as_other_lists(p):
    "The list of branches looks as the one of models does: the same size of text and height of row, no icon on each row, the picked one apart from the rule over it"
    at = git(p)
    p.press(p.until(lambda f: f.find("slow-clock", kind="text", inside=Rect(at.x, at.y, at.w, 60)), "the picker", 4).rect)
    p.until(lambda f: f.find("wall-colour", kind="text", inside=at), "the branches", 4)
    p.settle(0.3, 4)
    p.shot("branches-list.png")
    r = p.now.find("wall-colour", kind="text", inside=Rect(at.x, at.y + 60, at.w, at.h))
    def apart(one, two, here): return abs(p.now.find(one, kind="text", inside=here).rect.cy - p.now.find(two, kind="text", inside=here).rect.cy)
    mine = apart("wall-colour", "quieter-tick", Rect(at.x, at.y + 60, at.w, at.h))
    size = next(t for t in p.now.texts if "wall-colour" in t.text and t.rect.y > at.y + 60).size
    icons = [t.icon for t in p.now.texts if t.icon and abs(t.rect.cy - r.rect.cy) < 12 and r.rect.x - 40 < t.rect.x < r.rect.right + 40]
    expect(not icons, f"a branch's row has {icons}")
    p.key("esc")
    p.rest(0.4)
    p.press(p.any("Opus 5.6", "Opus…", inside=Rect(p.edge, 0, 2000, 48)))
    p.until(lambda f: f.find("Haiku", kind="text"), "the models", 5)
    p.settle(0.3, 4)
    p.shot("models-list.png")
    r = p.now.find("Haiku", kind="text")
    near = Rect(r.rect.x - 4, r.rect.y - 90, 60, 180)
    other = min(abs(l.rect.cy - r.rect.cy) for l in p.now.lines if near.holds(l.rect.x, l.rect.cy) and abs(l.rect.x - r.rect.x) < 2 and abs(l.rect.cy - r.rect.cy) > 8)
    theirs = next(t for t in p.now.texts if "Haiku" in t.text).size
    expect(abs(size - theirs) < 0.3, f"a branch is written {size}, a model {theirs}")
    expect(abs(mine - other) < 3, f"a branch's row is {mine:.0f} high, a model's {other:.0f}")


@check("5-69", "5-70", ways=BOTH, own=True, s=70, web=True)
def authors_behind(p):
    "Who made a commit with its author is pictured half behind them, in the log and opened, with no name beside them nor the trailer in its message; nothing says whose share of it is whose"
    at = git(p)
    def discs(f, y):
        """The initials on that line, from the left."""
        return sorted((t.rect for t in f.texts if re.fullmatch(r"[A-Z]{2}", t.text) and t.rect.x > at.x and abs(t.rect.cy - y) < 8), key=lambda r: r.x)
    line = lambda words: p.need(words, kind="text", inside=at).rect.cy
    one, several = discs(p.now, line("Not pushed yet")), discs(p.now, line("Fix the slow clock: a"))
    expect(len(one) == 1, f"a commit of one has {len(one)} pictures")
    expect(len(several) >= 2, f"one of several has {len(several)}")
    step = several[1].cx - several[0].cx
    expect(4 < step < 15, f"the second is {step:.0f} from the first, not half behind it")
    expect("%" not in p.now.words(at), "there's a share on the page")
    tap(p, at, "Fix the slow clock: a")
    p.until(lambda f: re.search(r"\d+ files?\b", f.words(at)), "the commit", 6)
    p.settle(0.3, 5)
    p.shot(f"git-authors-{'light' if p.light else 'dark'}.png")
    said = p.now.words(at)
    expect(not re.search(r"Co-authored-by|Rowan|Wren|Ash Tamsin|%", said, re.I), f"it names them: {said[-500:]}")
    foot = [t.rect for t in p.now.texts if re.fullmatch(r"[A-Z]{2}", t.text) and t.rect.x > at.x and t.rect.y > at.y + at.h * 0.5]
    expect(any(4 < abs(a.cx - b.cx) < 15 and abs(a.cy - b.cy) < 3 for a in foot for b in foot), f"opened it has {len(foot)} apart")


@check("5-67", ways=(DARK,), own=True, s=90, web=True)
def shows_the_command(p):
    "A commit this chat made says so, and pressing that brings the command that made it into sight"
    git_repo.make(p.rig.root)
    p.go_to("Fix the slow clock")
    p.press(p.box)
    p.type("SHELL git -c user.name=Wren -c user.email=wren@example.com commit --allow-empty -m 'The bell rings'")
    p.key("cmd+enter")
    p.until(lambda f: f.has("The bell rings (exit 0)", p.pane), "its commit made", 15)
    p.done(20)
    p.press(p.box)
    p.type("SHELL printf 'knot %d of the rope\\n\\n' $(seq 0 59)")
    p.key("cmd+enter")
    p.done(20)
    p.until(lambda f: f.has("knot 59", p.pane) and not f.has("The bell rings (exit 0)", p.pane), "the chat's end, its commit out of sight", 6)
    at = panel(p, "Git")
    tap(p, at, "The bell rings", 10)
    tap(p, at, "Made by this chat", 6)
    p.until(lambda f: f.has("The bell rings (exit 0)", p.pane), "the call that made it", 5)
    p.settle(0.4, 4)
    p.shot("git-made-by-chat.png")
