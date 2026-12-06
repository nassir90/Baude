#!/usr/bin/env python3
"""Theme sheets: the important scenes (SHEET) under every theme installed, a contact sheet per item.

Run through tests/screenshots.sh (headless, inside Xvfb):

    tests/screenshots.sh --themes                  # every item -> theme-sheet/
    tests/screenshots.sh --themes -k kubernetes    # only the items whose name has this in it
    tests/screenshots.sh --themes --parts desktop  # the desktop apps' shots only (phone, sheets: the others)
    tests/screenshots.sh --themes --package FILE   # another .baudetheme installed too
    tests/screenshots.sh --themes --only Claude    # Default and these themes only (a comma between more)

The themes: Default, then every theme installed on this machine's host, each light and dark. A run's host is a
throwaway one (tests/test_baude.py's), whose themes are tests/scenes_themes.py's three, the sample package (Lanterns)
and each --package. Baude's scenes are tests/screenshots.py's (tests/scenes_*.py), drawn in this process; Record's,
Multiplex's and Emission's each in one of its own (Record's in tests/test_record.py's throwaway env, the others' in
throwaway()'s, with the same themes); the phone's are the screenshot rig's (android's Screens.kt, a test each), run with
-PsheetTheme for each theme, where an Android SDK is set up.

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

# The important scenes: (item, its scenes). A scene is one of tests/scenes_*.py's by name, record-<shot>,
# multiplex-<shot> or emission-<shot> (APP_SCENES'), or phone:<Screens.kt's test>:<the shot it saves>.
SHEET = [
    ("An empty chat", ["01-empty"]),
    ("A finished turn", ["02-turn-complete"]),
    ("Working", ["03-working"]),
    ("Code", ["30-markdown-gallery"]),
    ("The composer", ["40-composer-markdown"]),
    ("A menu", ["53b-sidebar-menu"]),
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
    ("Record", ["record-notebook", "record-bots", "record-files", "record-git"]),
    ("Multiplex", ["38f-terminal-window", "multiplex-window"]),
    ("Emission", ["72f-panel-browser-tabs", "emission-window"]),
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
    seeded = tempfile.mkdtemp

    def mkdtemp(suffix=None, prefix=None, dir=None):
        """The seeded name, else (another run's folder left there under it: TMP_MAX tries only) a random one."""
        try:
            return seeded(suffix, prefix, dir)
        except FileExistsError:
            kept, names._rng = names._rng, random.Random()
            try:
                return seeded(suffix, prefix, dir)
            finally:
                names._rng = kept
    tempfile.mkdtemp = mkdtemp


def still():
    """No animations and no blinking cursor (a theme's scene a still frame): each run's shots the same."""
    from gi.repository import Gtk
    Gtk.Settings.get_default().set_property("gtk-enable-animations", False)
    Gtk.Settings.get_default().set_property("gtk-cursor-blink", False)


def baude_pass(out, items, themes_wanted, only=()):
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
    names = ["Default"] + [n for n in themes.names() if not only or n in only]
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


# ------------------------------------------------------------------ Record's, Multiplex's and Emission's scenes --

APPS = ("record", "multiplex", "emission")  # (an app of its own: its scenes <app>-<shot>, drawn in a process of its
# own)


def app_of(scene):
    return scene.split("-")[0] if scene.split("-")[0] in APPS else None


def apps_pass(out, items, names, themes_from):
    """Record's, Multiplex's and Emission's scenes of items, each app in a process of its own (its throwaway env isn't
    Baude's), the same themes copied into its data: the apps that couldn't draw one."""
    failed = []
    for app in APPS:
        wanted = [s for _i, scenes in items for s in scenes if app_of(s) == app]
        if not wanted:
            continue
        for scene in wanted:
            for theme, scheme in columns(names):
                keep_previous(out, shot_name(scene, theme, scheme))
        r = subprocess.run([sys.executable, os.path.abspath(__file__), "--app-pass", app, "--out", out,
                            "--themes-from", themes_from, "--names", ",".join(names), "--scenes", ",".join(wanted)])
        if r.returncode != 0:
            failed.append(app.capitalize())
    return failed


def pump(seconds=0.05):
    from gi.repository import GLib
    end = time.monotonic() + seconds
    ctx = GLib.MainContext.default()
    while time.monotonic() < end:
        ctx.iteration(False)
        time.sleep(0.002)


def wait_for(cond, what, timeout=15):
    end = time.monotonic() + timeout
    while not cond():
        if time.monotonic() > end:
            raise AssertionError(f"timed out waiting for {what}")
        pump(0.05)


def save_shot(widget, path):
    """widget as it's drawn now (by its window's renderer: a theme's scene too, under GL), to path."""
    from gi.repository import Gtk
    for _ in range(5):  # (nothing drawn yet, mid-layout: again a moment on)
        pump(0.3)
        snap = Gtk.Snapshot()
        Gtk.WidgetPaintable.new(widget).snapshot(snap, widget.get_width(), widget.get_height())
        if (node := snap.to_node()) is not None:
            widget.get_native().get_renderer().render_texture(node, None).save_to_png(path)
            return
    raise RuntimeError("nothing drawn")


def throwaway():
    """Multiplex's and Emission's env: settings, data, sockets and the shell's HOME in a folder of the run's own
    (test_record's is Record's, under /tmp: Emission's address shows a page's path), a fixture prompt and machine name:
    nothing of this machine's touched, no one's names in a shot."""
    import socket
    import tempfile
    socket.gethostname = lambda: "workstation"
    tmp = os.path.realpath(tempfile.mkdtemp(prefix="theme-sheet-app-", dir="/tmp"))
    home = os.path.join(tmp, "shop")
    os.makedirs(home)
    for name in ("cart.py", "pay.py", "README.md", "tests"):
        open(os.path.join(home, name), "a").close()
    os.environ.update({"XDG_CONFIG_HOME": os.path.join(tmp, "config"), "XDG_DATA_HOME": os.path.join(tmp, "data"),
                       "XDG_CACHE_HOME": os.path.join(tmp, "cache"), "XDG_STATE_HOME": os.path.join(tmp, "state"),
                       "BAUDE_RUNTIME_DIR": tempfile.mkdtemp(prefix="bd-", dir="/tmp"), "BAUDE_SSH": "false",
                       "BAUDE_MENU_BAR": "0", "BAUDE_UPDATE": "0", "BAUDE_GH": "",
                       "BAUDE_BINS": os.path.join(tmp, "bin"), "BAUDE_LAUNCHERS": os.path.join(tmp, "Applications"),
                       "HOME": home, "SHELL": "/bin/sh", "ENV": "", "PS1": "demo@box ~/shop $ "})
    return tmp


def app_scenes(app, out, names, themes_from, wanted):
    """(--app-pass) app's scenes (APP_SCENES') drawn in it under each theme, light and dark."""
    sys.path.insert(0, ROOT)
    if app == "record":
        import test_record as R
        made = R.App()
        win, quit_, tmp = made.win, made.app.quit, R.TMP
    else:
        tmp = throwaway()
        win, quit_ = (multiplex_window if app == "multiplex" else emission_window)(tmp)
    from baudelib import themes
    shutil.copytree(themes_from, themes.folder(), dirs_exist_ok=True)
    import themelook
    from gi.repository import Adw
    still()
    style = Adw.StyleManager.get_default()
    failed = 0
    for theme, scheme in columns(names):
        style.set_color_scheme(Adw.ColorScheme.FORCE_LIGHT if scheme == "light" else Adw.ColorScheme.FORCE_DARK)
        themelook.pick(None if theme == "Default" else theme)
        pump(0.5)
        if getattr(win, "scene_backdrop", None) is not None:
            pump(2)  # (its scene's first frames, its models loaded)
        for scene in wanted:
            try:
                save_shot(APP_SCENES[scene](win) or win, os.path.join(out, "shots", shot_name(scene, theme, scheme)))
                print(f"ok    {scene} · {theme} {scheme}")
            except Exception as e:  # noqa: BLE001 (the others go on)
                failed += 1
                print(f"FAIL  {scene} · {theme} {scheme}: {e!r}")
    themelook.pick(None)
    quit_()
    shutil.rmtree(tmp, ignore_errors=True)
    return 1 if failed else 0


def record_notebook(win):
    """A notebook's page: Systems for me, its chat beside it (no Bots: record_bots' taken away), Meta in the right
    bar."""
    import recordstore
    import test_record as R
    win.store.remote.pop(recordstore.BOTS_HERE, None)
    win.store.remote_base.pop(recordstore.BOTS_HERE, None)
    win.books_changed()
    R.select(win, "a")
    win.show_books_tab("notebooks")
    win.right_stack.set_visible_child_name("meta")
    pump(0.5)


def record_bots(win):
    """The left bar's Bots: two Bots' docs on this machine, Scout's open."""
    import recordstore
    win.store.take(recordstore.BOTS_HERE, "local's Bots", [
        {"id": "bot:5c007000-0000-0000-0000-000000000000", "name": "Scout (Bot)",
         "pages": {"Home": "# Scout\n\nKeeps an eye on the nightly builds.\n\n- Flaky: the upload test\n"}},
        {"id": "bot:7e110000-0000-0000-0000-000000000000", "name": "Teller (Bot)", "pages": {"Home": "# Teller"}}])
    win.books_changed()
    pump(0.1)
    win.show_books_tab("bots")
    win.select_row(win.list_rows(win.bot_list)[0])
    pump(0.5)


def record_right(page):
    """A notebook's page, the right bar on page (files, git)."""
    def shoot(win):
        record_notebook(win)
        win.right_stack.set_visible_child_name(page)
        pump(1)
    return shoot


def multiplex_window(tmp):
    """Multiplex's window (its own App's): a tab with a shell at the fixture prompt that's listed its folder, another
    beside it: (the window, quit)."""
    import multiplex
    app = multiplex.App(None, os.environ["HOME"], None, empty=True)
    app.register(None)
    term = app.opener(["/bin/sh"], os.environ["HOME"], "shop", True)
    app.opener(["/bin/sh"], os.environ["HOME"], "tests", False)
    win = app.window
    win.pane.tabs.set_selected_page(win.pane.tabs.get_nth_page(0))
    win.set_default_size(900, 580)
    wait_for(lambda: term.spawned and term.screen()["screen"].strip(), "the shell")
    term.type("clear; ls\n")
    pump(1)
    return win, app.quit


PAGE = """<!doctype html><meta charset=utf-8><title>Release notes</title>
<body style="font-family: sans-serif; margin: 40px; max-width: 640px">
<h1>Release notes</h1><p>Cart totals are worked out on the server now, and the pay step retries twice before it gives
up.</p><h2>Fixed</h2><ul><li>The upload test no longer flakes on slow disks.</li><li>Ship labels print in A6.</li>
</ul><p><a href="#more">Read the full list</a></p></body>"""


def emission_window(tmp):
    """Emission's window on a profile made for the sheet: two tabs, a fixture page in front: (the window, quit)."""
    import emission
    import emissionwindow
    page, other = os.path.join(tmp, "notes.html"), os.path.join(tmp, "labels.html")
    with open(page, "w") as f:
        f.write(PAGE)
    with open(other, "w") as f:
        f.write("<!doctype html><meta charset=utf-8><title>Ship labels</title><h1>Ship labels</h1>")
    app = emission.App(None, "Sheet")
    app.register(None)
    win = emissionwindow.Window(app, "file://" + other, "Sheet")
    win.open("file://" + page)
    win.set_default_size(1100, 720)
    win.present()
    wait_for(lambda: all(not t.last.get("loading", True) for t in win.tabs.values()), "the pages", 30)
    pump(1)
    return win, app.quit


APP_SCENES = {"record-notebook": record_notebook, "record-bots": record_bots, "record-files": record_right("files"),
              "record-git": record_right("git"), "multiplex-window": lambda win: None,
              "emission-window": lambda win: None}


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
    ap.add_argument("--only", default="", help="Default and only these themes (names, a comma between)")
    ap.add_argument("--parts", default=",".join(PARTS),
                    help="what's done, of desktop (Baude's and Record's shots), phone (the phone's) and sheets; the "
                         "themes are the last desktop part's (another machine's, its --out copied here)")
    ap.add_argument("--app-pass", choices=APPS, help=argparse.SUPPRESS)
    ap.add_argument("--themes-from", help=argparse.SUPPRESS)
    ap.add_argument("--names", help=argparse.SUPPRESS)
    ap.add_argument("--scenes", help=argparse.SUPPRESS)
    args = ap.parse_args()
    out = os.path.abspath(args.out)
    if args.app_pass:
        return app_scenes(args.app_pass, out, args.names.split(","), args.themes_from, args.scenes.split(","))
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
        names, failed, folder = baude_pass(out, items, [os.path.abspath(p) for p in args.package],
                                           [n for n in args.only.split(",") if n])
        state.update(names=names)
        state["failed"]["desktop"] = failed + apps_pass(out, items, names, folder)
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
