#!/usr/bin/env python3
"""Theme sheets: the important scenes (SHEET) under every theme installed, a contact sheet per item.

Run through tests/screenshots.sh (headless, inside Xvfb):

    tests/screenshots.sh --themes                  # every item -> theme-sheet/
    tests/screenshots.sh --themes -k kubernetes    # only the items whose name has this in it
    tests/screenshots.sh --themes --parts desktop  # the desktop apps' shots only (phone, sheets: the others)
    tests/screenshots.sh --themes --package FILE   # another .baudetheme installed too

The themes: Default, then every theme installed on this machine's host, each light and dark. A run's host is a
throwaway one (tests/test_baude.py's), whose themes are tests/scenes_themes.py's three, the sample package (Lanterns)
and each --package. Baude's scenes are tests/screenshots.py's (tests/scenes_*.py), drawn in this process; Record's are
drawn in one of its own (tests/test_record.py's throwaway env, with the same themes); the phone's are the screenshot
rig's (android's Screens.kt, a test each), run with -PsheetTheme for each theme, where an Android SDK is set up.

Writes, under --out (theme-sheet/): <n>-<item>.png, each item's scenes a line each and the themes side by side, every
shot labelled "<scene> · <theme>"; the shots themselves in shots/; and index.html, showing them. The shots of the run
before are kept in previous/: an item with a shot whose pixels differ from its last one beyond THRESHOLD gets a red
frame and is listed first in index.html."""
import argparse
import html
import json
import os
import shutil
import subprocess
import sys
import time

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)

# The important scenes: (item, its scenes). A scene is one of tests/scenes_*.py's by name, record-<shot> (RECORD's),
# or phone:<Screens.kt's test>:<the shot it saves>.
SHEET = [
    ("A finished turn", ["02-turn-complete"]),
    ("A permission card", ["10-permission-bash"]),
    ("The sidebar", ["55v2-network-sub-bot"]),
    ("The Inbox", ["inbox-list", "inbox-chat-ask"]),
    ("Running", ["inbox-running"]),
    ("Side panel", ["72-panel-processes", "55v3-network-bot-memory", "57f-task-variables-list"]),
    ("Meta", ["66-meta-main-area"]),
    ("Settings", ["39r-settings-general", "39s-settings-theme", "39g-telemetry"]),
    ("Kubernetes", ["38e-kubernetes", "38e-kubernetes-logs"]),
    ("Databases", ["38c-schema-diagram"]),
    ("Docker", ["38f-docker"]),
    ("Terminal", ["38f-terminal"]),
    ("The picture viewer", ["26-image-viewer"]),
    ("Record", ["record-notebook", "record-bots"]),
    ("Phone", ["phone:home:01-home", "phone:chat:10-chat", "phone:inboxList:inbox-2-list",
               "phone:inboxAsk:inbox-3-ask"]),
]
SCHEMES = ("light", "dark")
THRESHOLD = 0.005  # (a shot changed: more than this share of its pixels off by more than SHADE in a channel;
# under it: a tooltip, a temp folder's name, a line a shell echoed early)
SHADE = 24
THUMB_W = 320
ANDROID = os.path.join(ROOT, "android")
PHONE = (411, 891)  # (the rig's screen, in dp: LightScreens' and DarkScreens')
MAC_JAVA = os.path.expanduser("~/Library/Java/JavaVirtualMachines/temurin-17.jdk/Contents/Home")


def label(scene):
    """What a scene's called on a sheet."""
    return "phone " + scene.split(":")[2] if scene.startswith("phone:") else scene


def shot_name(scene, theme, scheme):
    return f"{label(scene).replace(' ', '-')}@{theme}-{scheme}.png"


def columns(themes):
    """Each theme (Default first), light and dark: (theme, scheme)."""
    return [(t, s) for t in themes for s in SCHEMES]


def keep_previous(out, name):
    """A shot about to be drawn: the one there moved to previous/ (what this run's is compared with)."""
    cur = os.path.join(out, "shots", name)
    if os.path.exists(cur):
        os.replace(cur, os.path.join(out, "previous", name))


def changed(out, name):
    """Whether a shot differs from the run before's beyond THRESHOLD (None: there's none to compare, one or the other)."""
    from PIL import Image, ImageChops
    cur, old = (os.path.join(out, d, name) for d in ("shots", "previous"))
    if not (os.path.exists(cur) and os.path.exists(old)):
        return None
    a, b = Image.open(cur).convert("RGB"), Image.open(old).convert("RGB")
    if a.size != b.size:
        return True
    off = ImageChops.difference(a, b).convert("L").point(lambda v: 255 if v > SHADE else 0).histogram()[255]
    return off > THRESHOLD * a.width * a.height


# ------------------------------------------------------------------------------------------------ Baude's scenes --

def same_names():
    """The run's chat ids, temp folders and machine name the same each run (before tests/test_baude.py makes its own):
    a theme's skin picks a chat's card by its id, the folder's name is in the sidebar and the status bar, and the
    machine's in the terminal's bar (a fixture name, whichever machine draws it)."""
    import random
    import socket
    import tempfile
    import uuid
    socket.gethostname = lambda: "workstation"
    ids = random.Random(422)
    uuid.uuid4 = lambda: uuid.UUID(int=ids.getrandbits(128), version=4)
    names = tempfile._get_candidate_names()
    names._rng, names._rng_pid = random.Random(422), os.getpid()


def still():
    """No animations and no blinking cursor (a theme's scene a still frame): each run's shots the same."""
    from gi.repository import Gtk
    Gtk.Settings.get_default().set_property("gtk-enable-animations", False)
    Gtk.Settings.get_default().set_property("gtk-cursor-blink", False)


def baude_pass(out, items, themes_wanted):
    """Baude's scenes of items under every theme, in this process: the themes it ran under."""
    import screenshots as S
    import scenes_themes
    import themelook
    from baudelib import themes
    from scenelib import SCENES
    from test_baude import Adw

    app = S.T.App()
    still()
    scenes_themes.save_themes()
    themes.install_package(scenes_themes.LANTERNS)
    for path in themes_wanted:
        themes.install_package(path)
    names = ["Default"] + themes.names()
    by_name = {sc[0]: sc for sc in SCENES}
    schemes = {"light": Adw.ColorScheme.FORCE_LIGHT, "dark": Adw.ColorScheme.FORCE_DARK}
    failed = []
    for _item, scenes in items:
        for scene in scenes:
            if scene not in by_name:
                continue
            _name, _d, size, build = by_name[scene]
            for theme, scheme in columns(names):
                name = shot_name(scene, theme, scheme)
                keep_previous(out, name)
                why = S.shoot(app, build, size, os.path.join(out, "shots", name), schemes[scheme],
                              before=lambda t=theme: themelook.pick(None if t == "Default" else t))
                print(f"{'ok  ' if why is None else 'FAIL'}  {scene} · {theme} {scheme}" + (f": {why}" if why else ""))
                if why:
                    failed.append(f"{scene} · {theme} {scheme}")
    themelook.pick(None)
    return names, failed, themes.folder()


# ----------------------------------------------------------------------------------------------- Record's scenes --

def record_pass(out, items, names, themes_from):
    """Record's scenes of items, in a process of its own (its throwaway env isn't Baude's), the same themes copied
    into its data."""
    wanted = [s for _i, scenes in items for s in scenes if s.startswith("record-")]
    if not wanted:
        return []
    for scene in wanted:
        for theme, scheme in columns(names):
            keep_previous(out, shot_name(scene, theme, scheme))
    r = subprocess.run([sys.executable, os.path.abspath(__file__), "--record-pass", "--out", out, "--themes-from",
                        themes_from, "--names", ",".join(names), "--scenes", ",".join(wanted)])
    return [] if r.returncode == 0 else ["Record"]


def record_scenes(out, names, themes_from, wanted):
    """(--record-pass) RECORD's scenes drawn in Record under each theme, light and dark."""
    sys.path.insert(0, HERE)
    import test_record as R
    from baudelib import themes
    shutil.copytree(themes_from, themes.folder(), dirs_exist_ok=True)
    import themelook
    import recordstore
    from gi.repository import Adw
    app = R.App()
    still()
    R.SHOTS = os.path.join(out, "shots")
    win = app.win
    style = Adw.StyleManager.get_default()
    failed = 0
    for theme, scheme in columns(names):
        style.set_color_scheme(Adw.ColorScheme.FORCE_LIGHT if scheme == "light" else Adw.ColorScheme.FORCE_DARK)
        themelook.pick(None if theme == "Default" else theme)
        R.pump(0.5)
        for scene in wanted:
            try:
                RECORD[scene](R, win, recordstore)
                R.shot(win, shot_name(scene, theme, scheme)[:-4])
                print(f"ok    {scene} · {theme} {scheme}")
            except Exception as e:  # noqa: BLE001 (the others go on)
                failed += 1
                print(f"FAIL  {scene} · {theme} {scheme}: {e!r}")
    themelook.pick(None)
    app.app.quit()
    shutil.rmtree(R.TMP, ignore_errors=True)
    return 1 if failed else 0


def record_notebook(R, win, recordstore):
    """A notebook's page: Systems for me, its chat beside it (no Bots: record_bots' taken away)."""
    win.store.remote.pop(recordstore.BOTS_HERE, None)
    win.store.remote_base.pop(recordstore.BOTS_HERE, None)
    win.books_changed()
    R.select(win, "a")
    win.show_books_tab("notebooks")
    R.pump(0.5)


def record_bots(R, win, recordstore):
    """The left bar's Bots: two Bots' docs on this machine, Scout's open."""
    win.store.take(recordstore.BOTS_HERE, "local's Bots", [
        {"id": "bot:5c007000-0000-0000-0000-000000000000", "name": "Scout (Bot)",
         "pages": {"Home": "# Scout\n\nKeeps an eye on the nightly builds.\n\n- Flaky: the upload test\n"}},
        {"id": "bot:7e110000-0000-0000-0000-000000000000", "name": "Teller (Bot)", "pages": {"Home": "# Teller"}}])
    win.books_changed()
    R.pump(0.1)
    win.show_books_tab("bots")
    win.select_row(win.list_rows(win.bot_list)[0])
    R.pump(0.5)


RECORD = {"record-notebook": record_notebook, "record-bots": record_bots}


# ------------------------------------------------------------------------------------------------ phone's scenes --

def phone_pass(out, items, names):
    """The phone's scenes of items, the screenshot rig run once per theme (-PsheetTheme); skipped (said) where there's
    no Android SDK."""
    from PIL import Image
    wanted = [s for _i, scenes in items for s in scenes if s.startswith("phone:")]
    if not wanted:
        return []
    if not (os.environ.get("ANDROID_HOME") or os.path.exists(os.path.join(ANDROID, "local.properties"))):
        print("phone: no Android SDK (ANDROID_HOME or android/local.properties): its shots left as they were")
        return []
    env = dict(os.environ)
    if not env.get("JAVA_HOME") and os.path.isdir(MAC_JAVA):
        env["JAVA_HOME"] = MAC_JAVA
    tests = [arg for s in wanted for arg in ("--tests", f"*Screens.{s.split(':')[1]}")]
    failed = []
    for theme in names:
        drawn = os.path.join(ANDROID, "app", "build", "theme-sheet", theme)
        shutil.rmtree(drawn, ignore_errors=True)
        r = subprocess.run(["./gradlew", "--offline", "-q", "testDebugUnitTest", f"-PsheetTheme={theme}", *tests],
                           cwd=ANDROID, env=env)
        for scene in wanted:
            for scheme in SCHEMES:
                name = shot_name(scene, theme, scheme)
                keep_previous(out, name)
                src = os.path.join(drawn, scheme, scene.split(":")[2] + ".png")
                if os.path.exists(src):  # (a screen drawn taller than the phone's, as the Inbox's: its first screenful)
                    im = Image.open(src)
                    im.crop((0, 0, im.width, min(im.height, round(im.width * PHONE[1] / PHONE[0])))).save(
                        os.path.join(out, "shots", name))
                else:
                    failed.append(f"{label(scene)} · {theme} {scheme}")
        print(f"{'ok  ' if r.returncode == 0 else 'FAIL'}  phone · {theme}")
    return failed


# ---------------------------------------------------------------------------------------------- sheets and index --

def sheets(out, items, names):
    """Each item's contact sheet (screenshots.py's), framed red if a shot of it changed: [(item, file, changed)]."""
    from screenshots import contact_sheet
    made = []
    for item, scenes in items:
        n = [i for i, _s in SHEET].index(item) + 1  # (its place in SHEET, whichever items are drawn)
        cells, diffs = [], []
        for scene in scenes:
            for theme, scheme in columns(names):
                name = shot_name(scene, theme, scheme)
                path = os.path.join(out, "shots", name)
                cells.append((f"{label(scene)} · {theme} {scheme}", path if os.path.exists(path) else None))
                if changed(out, name):
                    diffs.append(f"{label(scene)} · {theme} {scheme}")
        if not any(p for _l, p in cells):
            continue
        file = f"{n:02d}-{item.lower().replace(' ', '-')}.png"
        contact_sheet(cells, os.path.join(out, file), per_row=len(columns(names)), thumb_w=THUMB_W,
                      frame="#e01b24" if diffs else None)
        made.append((item, file, diffs))
    return made


def write_index(out, made, names, failed):
    from screenshots import INDEX_HEAD
    moved = [(item, file, diffs) for item, file, diffs in made if diffs]
    said = "".join(f'<li><a href="#{html.escape(f)}">{html.escape(i)}</a>: {html.escape(", ".join(d))}</li>'
                   for i, f, d in moved)
    head = (f'<header><h1>Theme sheets</h1><span class="meta">{len(made)} items · {len(names)} themes, light and dark '
            f'· generated {time.strftime("%Y-%m-%d %H:%M")} by tests/screenshots.sh --themes</span></header>')
    top = (f'<section class="wide"><h2>Changed since the last run</h2><ul>{said}</ul></section>' if moved else
           '<section class="wide"><h2>Nothing changed since the last run</h2></section>')
    if failed:
        top += ('<section class="wide"><h2>Not drawn</h2><ul>' +
                "".join(f"<li>{html.escape(f)}</li>" for f in failed) + "</ul></section>")
    cards = "".join(
        f'<section class="wide" id="{html.escape(f)}"><h2>{html.escape(i)}</h2>'
        f'<a href="{html.escape(f)}"><img src="{html.escape(f)}" alt="{html.escape(i)}"'
        f'{" class=changed" if d else ""} loading="lazy"></a></section>'
        for i, f, d in sorted(made, key=lambda m: not m[2]))
    style = "<style>.wide { grid-column: 1 / -1; } img.changed { border: 4px solid #e01b24; }</style>"
    with open(os.path.join(out, "index.html"), "w") as f:
        f.write(INDEX_HEAD + style + head + "\n<main>\n" + top + cards + "\n</main>\n")


PARTS = ("desktop", "phone", "sheets")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("-k", default="", help="only the items whose name has this in it")
    ap.add_argument("--out", default=os.path.join(ROOT, "theme-sheet"))
    ap.add_argument("--package", action="append", default=[], help="a .baudetheme installed too (again for more)")
    ap.add_argument("--parts", default=",".join(PARTS),
                    help="what's done, of desktop (Baude's and Record's shots), phone (the phone's) and sheets; the "
                         "themes are the last desktop part's (another machine's, its --out copied here)")
    ap.add_argument("--record-pass", action="store_true", help=argparse.SUPPRESS)
    ap.add_argument("--themes-from", help=argparse.SUPPRESS)
    ap.add_argument("--names", help=argparse.SUPPRESS)
    ap.add_argument("--scenes", help=argparse.SUPPRESS)
    args = ap.parse_args()
    out = os.path.abspath(args.out)
    if args.record_pass:
        return record_scenes(out, args.names.split(","), args.themes_from, args.scenes.split(","))
    parts = args.parts.split(",")
    if not set(parts) <= set(PARTS):
        ap.error(f"--parts: of {', '.join(PARTS)}")
    for d in ("shots", "previous"):
        os.makedirs(os.path.join(out, d), exist_ok=True)
    items = [(i, s) for i, s in SHEET if args.k.lower() in i.lower()]
    sys.path.insert(0, HERE)
    if "desktop" in parts:
        same_names()
    state_file = os.path.join(out, "state.json")  # (the themes, and what each part couldn't draw)
    state = json.load(open(state_file)) if os.path.exists(state_file) else {"names": ["Default"], "failed": {}}
    if "desktop" in parts:
        names, failed, folder = baude_pass(out, items, [os.path.abspath(p) for p in args.package])
        state.update(names=names)
        state["failed"]["desktop"] = failed + record_pass(out, items, names, folder)
    if "phone" in parts:
        state["failed"]["phone"] = phone_pass(out, items, state["names"])
    with open(state_file, "w") as f:
        json.dump(state, f)
    names, failed = state["names"], [f for p in PARTS if p in state["failed"] for f in state["failed"][p]]
    if "sheets" in parts:
        made = sheets(out, items, names)
        write_index(out, made, names, failed)
        print(f"\n{len(made)} sheets, {len(names)} themes × {len(SCHEMES)}, {len(failed)} not drawn -> {out}/index.html")
        for item, _f, diffs in made:
            if diffs:
                print(f"changed: {item}: {', '.join(diffs)}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
