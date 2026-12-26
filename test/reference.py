"""Baude's own picture of a scene, drawn by the Rust app itself without a window, against this copy's rig (up first).

  python3 -I test/reference.py clock                          a chat, by its key (test/rig.py chats) or its title
  python3 -I test/reference.py clock --page memory            with the side panel at memory, tasks, processes, agents, git, files, browser, btw, artifacts, refs
  python3 -I test/reference.py inbox                          or anything --open takes: meta, shared, settings, settings:access, menu, feedback, changelog, mesh, health,
                                                              model-menu, groups-menu, find, transcript-search:WORDS, inbox-ask:ID, docker, kube, databases:sample, fixes …
  … [--light] [--size 1100x760] [--act "left@200:300"] [--scene meta-tool:…] [--chat KEY] [--theme XP] [--out FILE] [--text 1.3: Settings' Text Scale]

--act works it first: `X:Y` moves there, `left@X:Y`, `right@X:Y`, `up`, `key=r`, with spaces between. ~4 s each. From Python: reference.picture("clock", light=True).
"""
import argparse, json, os, pathlib, re, shutil, signal, subprocess, sys, tempfile, threading
HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import rig as rigs

SHOTS = HERE.parent / ".tmp/shots"


def titles(rig):
    """Every chat's title or Bot's name, by its key."""
    names = {c["id"]: (c.get("bot") or {}).get("name") or c.get("title") for h in ("workshop", "attic") for c in rig.host(h).chats().values()}
    return {k: names.get(i) for k, i in rig.ids.items()}


def chat_of(rig, name):
    """A chat's key from its key or title; None for what isn't one."""
    if name in rig.ids:
        return name
    return next((k for k, t in titles(rig).items() if t == name), None)


def picture(scene, light=False, size=(1100, 760), page=None, act=None, scenes=(), chat=None, out=None, rig=None, s=60, theme=None, text=1.0):
    rig = rig or rigs.Rig()
    if not rig.d:
        raise SystemExit("no rig up here: python3 -I test/rig.py up")
    name = "-".join(re.sub(r"[^\w.]+", "-", str(x)) for x in ("ref", scene, page or "", theme or "", f"text{text}" if text != 1.0 else "", "light" if light else "dark", "%dx%d" % tuple(size)) if x)
    out = pathlib.Path(out).resolve() if out else SHOTS / f"{name}.png"
    out.parent.mkdir(parents=True, exist_ok=True)
    out.unlink(missing_ok=True)
    args = ["--snapshot", str(out), "--size", "%dx%d" % tuple(size), "--light" if light else "--dark"]
    key = chat_of(rig, chat or scene)
    if key:
        args += ["--session", rig.ids[key]]
    if not key or chat:
        args += ["--open", scene]
    if page:
        args += ["--page", page]
    for x in scenes:
        args += ["--scene", x]
    own = pathlib.Path(tempfile.mkdtemp(prefix="ref-", dir=rig.root))      # (settings of its own, as a new person's)
    if theme or text != 1.0:
        for k in ("state", "config"):
            (own / k / "baude").mkdir(parents=True)
            (own / k / "baude/settings.json").write_text(json.dumps(({"theme": theme} if theme else {}) | ({"text_scale": text} if text != 1.0 else {})))
    env = {**rig.env(), **{f"XDG_{k}_HOME": str(own / k.lower()) for k in ("STATE", "CONFIG", "DATA", "CACHE")}, "BAUDE_SNAPSHOT_RENDER": "1", **({"BAUDE_POINTER": act} if act else {})}
    p = subprocess.Popen(["/usr/bin/sandbox-exec", "-f", str(rig.root / "only-here.sb"), str(rigs.BINS / "frontend-gpui"), *args], env=env, cwd=env["HOME"], stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                         stderr=subprocess.STDOUT, text=True, start_new_session=True)
    try:
        said = p.communicate(timeout=s)[0]
    except subprocess.TimeoutExpired:
        os.killpg(p.pid, signal.SIGKILL)
        said = p.communicate()[0]
    shutil.rmtree(own, ignore_errors=True)
    if not out.exists():
        raise RuntimeError(f"no picture of {scene}: {said[-800:]}")
    return out


def main():
    a = argparse.ArgumentParser(usage=__doc__)
    a.add_argument("scene")
    a.add_argument("--light", action="store_true")
    a.add_argument("--dark", action="store_true")
    a.add_argument("--size", default="1100x760")
    a.add_argument("--page")
    a.add_argument("--text", type=float, default=1.0)
    a.add_argument("--act")
    a.add_argument("--chat")
    a.add_argument("--scene", action="append", default=[], dest="scenes")
    a.add_argument("--out")
    a.add_argument("--theme", help="Claude, IceWM or XP")
    o = a.parse_args()
    print(picture(o.scene, o.light, tuple(int(x) for x in o.size.split("x")), o.page, o.act, o.scenes, o.chat, o.out, theme=o.theme, text=o.text))


if __name__ == "__main__":
    main()
