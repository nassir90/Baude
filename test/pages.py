"""Many scenes of ours beside Baude's own, one picture a scene and what's out of place in each. The rig up first (test/rig.py up).

  python3 -I test/pages.py [NAME …] [--light] [--text 1.3] [--size 1100x760] [--list]     names as in SCENES below; none: all
  … --theirs-again      their pictures drawn afresh (else kept while the rig is up)

Makes .tmp/pages/NAME-dark.png (ours, a red line, theirs) and NAME-dark.txt.
"""
import argparse, concurrent.futures, json, subprocess, sys, pathlib, time
HERE = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import reference, side
from person import *

OUT = HERE.parent / ".tmp/pages"
CHATS = "clock working asking question streaming agents-live background juniper tall tables code pictures tools voices scripts helpers agents compacted failed limited cut resuming draft queued held resumes named published made linked together empty scratch".split()
PAGES = "processes agents git files browser btw artifacts refs".split()


def menu(*items):
    def go(p):
        p.press("open-menu")
        p.settle(0.3, 4)
        for i in items:
            p.press(i)
            p.settle(0.4, 5)
    return go


def pressed(*what):
    def go(p):
        for w in what:
            p.press(w)
            p.settle(0.4, 5)
    return go


def settings(page):
    def go(p):
        p.key("cmd+,")
        p.see("=General", 6)
        if page:
            p.press(page)
        p.settle(0.5, 6)
    return go


def kube(p):
    menu("Kubernetes")(p)
    p.gone("Connecting to harbour…", 25)
    p.settle(0.5, 6)
    p.until(lambda f: any(t.text == "CPU" for t in f.texts), "the cluster's totals", 30)
    p.settle(0.4, 5)


def acted(act):
    """The same steps in both: `X:Y` moves there, `left@X:Y` and `right@X:Y` press."""
    def go(p):
        for step in act.split():
            how, _, at = step.rpartition("@")
            spot = tuple(int(x) for x in at.split(":"))
            {"": p.move, "left": p.press, "right": p.right}[how](spot)
            p.rest(0.9)
    go.stays = True
    return go


ACTS = {"over-row": ("clock", "100:596"), "over-bubble": ("held", "700:193"), "over-reply": ("held", "300:148"), "over-tool": ("tools", "700:583"), "over-group": ("tools", "340:664"), "over-head": ("clock", "830:23"),
    "over-mic": ("clock", "1062:705"), "over-meter": ("clock", "1030:737"), "over-code": ("clock", "700:300"), "over-table": ("tables", "600:300"), "over-ask": ("clock", "530:606"), "over-nav": ("clock", "60:203"),
    "menu-row": ("clock", "right@100:596"), "menu-effort": ("clock", "left@835:23"), "menu-mode": ("clock", "left@934:23"), "menu-dismiss": ("clock", "left@528:606"), "menu-forward": ("clock", "left@604:606"),
    "menu-ask": ("inbox", "left@1035:260"), "menu-words": ("held", "right@400:148")}


# NAME: (what theirs opens, how ours gets there, [more for theirs])
SCENES = {
    **{c: ("", None, {"chat": c}) for c in CHATS},
    **{f"side-{g}": ("", None, {"chat": "tools", "page": g}) for g in PAGES},
    "side-git-clock": ("", None, {"chat": "clock", "page": "git"}), "side-memory-juniper": ("", None, {"chat": "juniper", "page": "memory"}), "side-tasks-juniper": ("", None, {"chat": "juniper", "page": "tasks"}),
    "side-agents-live": ("", None, {"chat": "agents-live", "page": "agents"}), "side-processes-live": ("", None, {"chat": "background", "page": "processes"}),
    **{n: ("inbox" if c == "inbox" else "", (lambda a: acted("left@60:136 " + a) if n == "menu-ask" else acted(a))(a), {"chat": "clock" if c == "inbox" else c, "act": a}) for n, (c, a) in ACTS.items()},
    "inbox": ("inbox", pressed("Inbox"), {}), "meta": ("meta", pressed("Meta"), {}), "shared": ("shared", pressed("Shared"), {}),
    "menu": ("menu", menu(), {"chat": "clock"}), "health": ("health", pressed("dialog-warning"), {"chat": "clock"}),
    "changelog": ("changelog", menu("Changelog"), {"chat": "clock"}), "mesh": ("mesh", menu("Mesh"), {"chat": "clock"}),
    "feedback": ("feedback", lambda p: p.key("cmd+."), {"chat": "clock"}), "fixes": ("fixes", menu("Ongoing Feedback"), {"chat": "clock"}),
    "find": ("find", lambda p: p.key("cmd+f"), {"chat": "clock"}), "groups-menu": ("groups-menu", pressed("All groups"), {"chat": "clock"}),
    "model-menu": ("model-menu", pressed("=Opus 5.6"), {"chat": "clock"}), "account-menu": ("account-menu", pressed("CLI default"), {"chat": "clock"}),
    "hosts-menu": ("menu-hosts", pressed("All hosts"), {"chat": "clock"}), "new-host-menu": ("menu-new-host", pressed("=local"), {"chat": "clock"}),
    "docker": ("docker", menu("Docker"), {}), "kube": ("kube", kube, {}),
    **{f"settings-{n}": (f"settings:{k}", settings(f"={t}"), {}) for n, k, t in (("general", "general", "General"), ("operator", "access", "Operator"), ("access", "access", "Access"), ("usage", "subscriptions", "Usage"), ("subscriptions", "subscriptions", "Subscriptions"),
       ("dependencies", "dependencies", "Dependencies"), ("telemetry", "telemetry", "Telemetry"))},
}


def there(p, scene, chat, page):
    """Back to the plain window at that chat, then the page beside it."""
    p.go(reference.titles(p.rig)[chat or "clock"])
    p.scroll(p.side, -20000)
    beside = [t for t in p.now.texts if t.text == "Signal" and 50 < t.rect.y < 100]
    if bool(beside) != bool(page):
        p.press("sidebar-show-right")
        p.settle(0.4, 4)
    if page:
        name = {"memory": "Memory", "tasks": "Tasks", "processes": "Processes", "agents": "Subagents", "git": "Git", "files": "Files", "browser": "Browser", "btw": "Side questions", "artifacts": "Artifacts", "refs": "Signal"}[page]
        p.press(name)
    p.settle(0.4, 6)


def main():
    a = argparse.ArgumentParser(usage=__doc__)
    a.add_argument("names", nargs="*")
    a.add_argument("--light", action="store_true")
    a.add_argument("--list", action="store_true")
    a.add_argument("--theirs-again", action="store_true")
    a.add_argument("--text", type=float, default=1.0)
    a.add_argument("--size", default="1100x760")
    o = a.parse_args()
    if o.list:
        return print(" ".join(SCENES))
    names, size = o.names or list(SCENES), tuple(int(x) for x in o.size.split("x"))
    way = f"{'light' if o.light else 'dark'}{'' if o.text == 1 else o.text}{'' if o.size == '1100x760' else '-' + o.size}"
    rig = reference.rigs.Rig()
    kept = OUT / f"theirs-{pathlib.Path(rig.root).name}"
    for d in (OUT, kept):
        d.mkdir(parents=True, exist_ok=True)

    def theirs(n):
        opens, _, more = SCENES[n]
        out = kept / f"{n}-{way}.png"
        if o.theirs_again or not out.exists():
            reference.picture(opens or more["chat"], o.light, size, more.get("page"), more.get("act"), more.get("scenes", ()), more.get("chat") if opens else None, out, reference.rigs.Rig(), text=o.text)
        return out

    tag = f"pages-{way}-{time.time_ns() % 1000000}"              # (what an earlier run left open would move everything)
    own = rig.root / "apps" / tag / "app"
    own.mkdir(parents=True, exist_ok=True)
    (own / "settings.json").unlink(missing_ok=True)              # (a new person's: what's on from the first is on)
    if o.text != 1:
        (own / "settings.json").write_text(json.dumps({"text_scale": o.text, "full_width": True}))
    with concurrent.futures.ThreadPoolExecutor(2) as pool:
        drawn = {n: pool.submit(theirs, n) for n in names}
        p = Desktop(name=tag, light=o.light, size=size)
        try:
            p.see("Juniper", 20)
            opened = False
            for n in names:
                opens, go, more = SCENES[n]
                began = time.time()
                try:
                    if opened:                      # (never with nothing open: Escape stops what a chat's at)
                        p.key("esc"), p.rest(0.2), p.key("esc"), p.settle(0.3, 4)
                    opened = False
                    there(p, opens, more.get("chat"), more.get("page"))
                    if go:
                        go(p)
                        opened = True
                    if not getattr(go, "stays", False):
                        p.move((size[0] - 1, size[1] - 1))
                    p.rest(0.4)
                    try:
                        p.settle(0.2, 4)
                    except Wrong:
                        pass                        # (something on it moves by itself)
                    took = time.time() - began
                    mine, frame = pathlib.Path(p.shot(str(OUT / f"{n}-{way}-ours.png"))), p.now
                except Exception as e:
                    print(f"{n}: ours: {type(e).__name__} {str(e)[:200]}", flush=True)
                    if p.over():
                        p = Desktop(name=tag, light=o.light, size=size)
                        p.see("Juniper", 20)
                    continue
                try:
                    their = drawn[n].result()
                    if not their.exists():
                        raise FileNotFoundError("no picture of it")
                except Exception as e:
                    print(f"{n}: theirs: {str(e)[:200]}", flush=True)
                    continue
                places = [(l.text.strip()[:40], l.seen) for l in frame.lines] + [(f"icon {t.icon}", t.seen) for t in frame.texts if t.icon]
                rows = side.measure(mine, their, [(k, r) for k, r in places if r.w > 2 and r.h > 4], 2)
                same = sum(1 for r in rows if r[4] >= 0.72 and not r[2] and not r[3])
                (OUT / f"{n}-{way}.txt").write_text("\n".join([f"{same} of {len(rows)}", *side.told(rows)]) + "\n")
                both = OUT / f"{n}-{way}.png"
                subprocess.run([side.FFMPEG, "-v", "error", "-y", "-i", str(mine), "-i", str(their), "-filter_complex", f"[0]format=gbrp,pad=iw+8:ih:0:0:red[a];[1]scale={size[0] * 2}:{size[1] * 2},format=gbrp[b];[a][b]hstack=2", "-frames:v", "1", "-update", "1", str(both)], check=True)
                print(f"{n}: {same} of {len(rows)}  ({took:.0f} s, {time.time() - began:.0f} with theirs)", flush=True)
        finally:
            p.kill()


if __name__ == "__main__":
    main()
