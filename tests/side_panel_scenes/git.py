"""Git: the open chat's branches' history, the branch list, the chat's pull requests, a commit's card and its diff
(schema/ui/Git.panel.json). Each scene's repository is test_baude's for the Git page (_git_view_repo: main with a
merged side branch, feature in a worktree), and its chat a host's in the worktree whose command made feature's last
commit (the fake claude's GIT SAID: its transcript says so, as a real commit's output does).

The pull requests come from a stand-in gh (tests/fake_gh.py, scenes_chat.git_gh): the host's is set here as the
runner starts it, only when the run's -k picks these scenes alone (-k git...), so no other page's scenes see a gh."""
import json
import os
import shutil
import sys

import test_baude as T
from side_panel_shots import Scene
import scenes_chat as SC


def _picked():
    """The runner's -k, if it picks the Git scenes alone."""
    args = sys.argv
    k = args[args.index("-k") + 1] if "-k" in args and args.index("-k") + 1 < len(args) else ""
    return k.startswith("git")


if _picked():  # (the host started after this: its gh the stand-in, its chats' transcripts kept as claude keeps them)
    os.environ.update(BAUDE_GH=SC.git_gh(), FAKE_GH_STATE=SC.GIT_GH, FAKE_GH_SIGNED_IN="1",
                      FAKE_CLAUDE_TRANSCRIPTS="1")


def repo(name, github=False):
    """The Git page's repository, made again; github: origin says acme/widgets (its pull requests the stand-in's)."""
    shutil.rmtree(os.path.join(T.TMP, name), ignore_errors=True)
    r = T._git_view_repo(name)
    if github:
        r["git"]("remote", "set-url", "origin", "https://github.com/acme/widgets.git")
    return r


def chat(host, r):
    """A chat in the worktree whose command made feature's last commit."""
    said = {"command": "git commit -am 'Feature: second'", "description": "Commit the second part",
            "output": f"[feature {r['f2'][:7]}] Feature: second\n 1 file changed",
            "reply": "Committed it: `feature.py` now sets `g` too."}
    return host.start("GIT SAID " + json.dumps(said), cwd=r["wt"])


def setup(name, asks=(), github=False):
    def run(host):
        r = repo(f"rs-{name}", github)
        sid = chat(host, r)
        return {"session": sid, "scene": [a.format(**r) for a in asks]}
    return run


def not_repo(host):
    folder = os.path.join(T.TMP, "rs-git-not-repo")
    os.makedirs(folder, exist_ok=True)
    return {"session": host.start("hello", cwd=folder, wait=False), "scene": []}


SCENES = [
    Scene("git-log", "git", setup("git-log"), python="38f-git", settle=2.5),
    Scene("git-commit", "git", setup("git-commit", ["git-open:{f2}"]), python="38g-git-commit", settle=2.5),
    Scene("git-merge", "git", setup("git-merge", ["git-merge:{merge}"]), python="38k-git-merge", settle=2.5),
    Scene("git-branches", "git", setup("git-branches", ["git-branches"]), python="38l-git-branches", settle=2.5),
    Scene("git-every", "git", setup("git-every", ["git-every"]), python="38m-git-every", settle=2.5),
    Scene("git-pulls", "git", setup("git-pulls", ["git-pick:feature"], github=True), python="38n-git-pulls",
          settle=3.5, notes=["needs -k git: the host's gh is the stand-in only then"]),
    Scene("git-diff", "git", setup("git-diff", ["git-open:{f2}", "git-diff:{f2}:feature.py"]),
          python="38g-git-commit", settle=2.5,
          notes=["the Python app opens a file's diff on the Code page; the Rust page shows it in the panel"]),
    Scene("git-not-repo", "git", not_repo, python="38o-git-not-repo", settle=2.5),
]
