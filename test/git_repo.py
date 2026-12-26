"""A made-up history in one of the rig's folders, for the Git page: branches, merges, a tag, a remote that's ahead, a renamed and a
binary file, a commit made with others.

  python3 -I test/git_repo.py [clock]     in the running rig's home/projects/clock; what was there stays, .git is made anew
"""
import json, os, pathlib, shutil, subprocess, sys, time

HERE = pathlib.Path(__file__).resolve().parent
PEOPLE = {"rowan": ("Rowan Vale", "7+rowan@users.noreply.github.com"), "wren": ("Wren Hollis", "wren@example.org"), "ash": ("Ash Tamsin", "ash@example.org")}


def make(root, folder="clock"):
    at = pathlib.Path(root) / "home/projects" / folder
    # (a folder: its name is what makes the host take it for a repository of GitHub's, whose pull requests `Rig.pulls` makes up)
    far = pathlib.Path(root) / "home/far/github.com/acme" / f"{folder}.git"
    at.mkdir(parents=True, exist_ok=True)
    for d in (at / ".git", far):
        shutil.rmtree(d, ignore_errors=True)
    far.parent.mkdir(parents=True, exist_ok=True)
    env = {"PATH": os.environ["PATH"], "HOME": str(pathlib.Path(root) / "home"), "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1"}
    clock = [int(time.time()) - 40 * 86400]

    def git(*a, who="rowan", **more):
        name, email = PEOPLE[who]
        e = {**env, "GIT_AUTHOR_NAME": name, "GIT_AUTHOR_EMAIL": email, "GIT_COMMITTER_NAME": name, "GIT_COMMITTER_EMAIL": email,
             "GIT_AUTHOR_DATE": f"{clock[0]} +0000", "GIT_COMMITTER_DATE": f"{clock[0]} +0000", **more}
        return subprocess.run(["git", *a], cwd=at, env=e, check=True, capture_output=True, text=True).stdout.strip()

    def put(path, text):
        f = at / path
        f.parent.mkdir(parents=True, exist_ok=True)
        f.write_bytes(text if isinstance(text, bytes) else text.encode())

    def commit(message, who="rowan", hours=9):
        clock[0] += hours * 3600
        git("add", "-A")
        git("commit", "-q", "--allow-empty", "-m", message, who=who)

    def merge(branch, message, who="rowan"):
        clock[0] += 3600
        git("merge", "-q", "--no-ff", "-m", message, branch, who=who)

    hands = lambda speed, extra="": "\n".join(["import math", "", "", "class Hand:", '    """One hand of the clock."""', "", "    def __init__(self, length, colour):", "        self.length = length",
             "        self.colour = colour", "", "    def angle(self, seconds):", f"        return seconds * {speed} % 360", "", "", "def draw(hand, seconds):", "    a = math.radians(hand.angle(seconds))",
             "    return math.sin(a) * hand.length, math.cos(a) * hand.length", *([extra] if extra else []), ""])
    git("init", "-q", "-b", "main")
    put("README.md", "# Clock\n\nA clock on the wall.\n")
    commit("A clock on the wall")
    put("clock/hands.py", hands(5))
    commit("Hands that turn")
    put("clock/face.py", "\n".join(f"NUMBER_{n} = {n}" for n in range(1, 13)) + "\n")
    put("docs/face.md", "The face has twelve numbers.\n")
    commit("Twelve numbers on the face", "wren")
    git("tag", "v1.0")
    for n in range(1, 34):
        put("clock/ticks.txt", "tick\n" * n)
        commit(f"Tick number {n}", ["rowan", "wren", "ash"][n % 3], 5)
    git("checkout", "-q", "-b", "quieter-tick")
    put("clock/sound.py", "VOLUME = 3\n")
    commit("A quieter tick", "ash", 3)
    put("clock/sound.py", "VOLUME = 2\nSOFT = True\n")
    commit("Quieter still: the tick is felt more than it's heard, even in an empty room at night with the window shut and the kettle off", "ash", 3)
    git("checkout", "-q", "main")
    put("clock/face.py", "\n".join(f"NUMBER_{n} = {n}" for n in range(1, 13)) + "\nROMAN = False\n")
    commit("Roman numbers, off till they're drawn", "wren", 2)
    merge("quieter-tick", "Merge pull request #12 from vale/quieter-tick\n\nA quieter tick")
    git("clone", "-q", "--bare", str(at), str(far))
    git("remote", "add", "origin", str(far))
    git("checkout", "-q", "-b", "slow-clock")
    put("clock/hands.py", hands("0.1", "\n\ndef tidy(name):\n    return name.strip().lower()"))
    put("clock/face.png", bytes(range(256)) * 8)
    commit("Fix the slow clock: a second is six degrees a minute, not five a second\n\nThe hands went round once every 72 seconds. `Hand.angle` now takes the hand's own **speed**.\n\n- the minute hand moves\n"
           "- the hour hand moves too, slowly\n\n```python\nangle = seconds * 0.1 % 360\n```\n\nCo-authored-by: Wren Hollis <wren@example.org>\nCo-authored-by: Ash Tamsin <ash@example.org>", hours=4)
    (at / "docs/face.md").rename(at / "docs/the-face.md")
    commit("Name the page after what it's about", "wren", 2)
    put("clock/long.py", "\n".join(f"def step_{n}(x):\n    return x + {n}  # {'a long line that goes on past the edge of the panel ' * (3 if n % 9 == 0 else 1)}\n" for n in range(400)))
    put("clock/hands.py", hands("0.1", "\n\ndef tidy(name):\n    return name.strip().title()"))
    for n in range(18):
        put(f"clock/parts/wheel_{n:02}.py", f"TEETH = {n * 4 + 12}\n")
    commit("The wheels, each in a file of its own", "rowan", 3)
    git("push", "-q", "-u", "origin", "slow-clock")
    commit("Not pushed yet", "rowan", 1)
    # The remote's gone on without us.
    git("checkout", "-q", "main")
    git("branch", "-q", "-u", "origin/main") if git("branch", "-r").count("origin/main") else git("push", "-q", "-u", "origin", "main")
    git("checkout", "-q", "-b", "wall-colour")
    put("docs/wall.md", "Green, then.\n")
    commit("The wall is green", "ash", 1)
    git("checkout", "-q", "main")
    commit("Said on main since", "wren", 1)
    git("push", "-q", "origin", "main")
    git("checkout", "-q", "slow-clock")
    return at


if __name__ == "__main__":
    rig = json.loads((HERE.parent / ".tmp/rig.json").read_text())
    print(make(rig["root"], *(sys.argv[1:2] or ["clock"])))
