"""scenes_themes — tests/screenshots.py's scenes of themes (baudelib.themes, themelook): three themes saved on this
machine's host as Meta's create_theme saves them (theme_save), each drawn over a finished turn, and Settings → Theme
listing them."""
import os

import test_baude as T  # noqa: E402  (sets up the throwaway env: fake claude, temp config dirs)

from scenelib import H, SIDEBAR, opts, scene


def colours(**contexts):
    """A theme's tokens.json: each context's libadwaita colours, by name, as hex."""
    return {"version": "2025.10", "modifiers": {"theme": {"contexts": {
        context: [{"libadwaita": {name: {"$value": {"hex": hex_}} for name, hex_ in named.items()}}]
        for context, named in contexts.items()}}}}


def look(sidebar, view, window, fg, accent, dialog):
    return {"sidebar_bg_color": sidebar, "view_bg_color": view, "window_bg_color": window, "window_fg_color": fg,
            "view_fg_color": fg, "accent_bg_color": accent, "dialog_bg_color": dialog}


THEMES = {
    "Sepia": (colours(light=look("#ede3cf", "#fbf6ea", "#f3ead7", "#3b2f22", "#b5651d", "#fbf6ea"),
                      dark=look("#2b241c", "#1f1a14", "#261f18", "#efe3cc", "#c07a30", "#2b241c")), None),
    "Midnight": (colours(light=look("#dfe6f3", "#f5f8fd", "#e8eef8", "#1b2540", "#2f6fdb", "#f5f8fd"),
                         dark=look("#141b2d", "#0d1220", "#111827", "#dbe4f5", "#2a8fa6", "#141b2d")),
                 ".user-bubble { border-radius: 4px; }\n"),
    "Forest": (colours(light=look("#dde8d9", "#f6faf3", "#e7efe3", "#1f3320", "#3a8a4a", "#f6faf3"),
                       dark=look("#1a2419", "#121a12", "#162015", "#dbe9d6", "#3f8f4f", "#1a2419")), None),
}


def save_themes():
    """The three themes, saved on this machine's host (its theme_save op)."""
    import themelook
    for name, (tokens, css) in THEMES.items():
        r = themelook.ask_host({"op": "theme_save", "name": name, "css": css, "tokens": tokens})
        assert "error" not in r, r


def themed_turn(app, name):
    import themelook
    save_themes()
    themelook.pick(name)
    win = app.window(opts())
    T.type_and_send(win, "list the files")
    T.wait_for(lambda: T.button(win, "Allow"), "permission")
    T.button(win, "Allow").emit("clicked")
    T.wait_for(lambda: not win.busy, "turn end")
    return win


@scene("39i-theme-midnight", "A finished turn under the Midnight theme: its colours (the frame, the inside, the text, "
                             "the accent) and its CSS's square bubble")
def _(app):
    return themed_turn(app, "Midnight")


@scene("39j-theme-forest", "A finished turn under the Forest theme")
def _(app):
    return themed_turn(app, "Forest")


@scene("39k-theme-settings", "Settings → Theme under Sepia, its list open: Default, then the host's themes",
       size=(1000 + SIDEBAR, H + 100))
def _(app):
    import themelook
    win = themed_turn(app, "Sepia")
    theme_list(win)
    assert themelook.shown_name() == "Sepia"
    return win


def theme_list(win):
    """Settings → Theme's list opened: Default, then the host's themes (THEMES' at least)."""
    from baudelib import wording
    dialog = win.open_settings()
    row = next(r for r in T.find(dialog, T.Adw.ComboRow) if r.get_title() == wording.say("shared_settings.theme"))
    T.wait_for(lambda: row.get_model().get_n_items() >= 1 + len(THEMES), "the host's themes", 20)
    row.activate()
    T.pump(0.5)


@scene("39r-settings-general", "Settings at General: Meta's settings, the look (Accent Colour, Theme), sizes",
       size=(1000 + SIDEBAR, H + 100))
def _(app):
    win = app.window(opts())
    win.open_settings()
    T.pump(0.5)
    return win


@scene("39s-settings-theme", "Settings → Theme's list open over the look drawn: Default, then the host's themes",
       size=(1000 + SIDEBAR, H + 100))
def _(app):
    save_themes()
    win = app.window(opts())
    theme_list(win)
    return win


@scene("39l-theme-unreadable", "A theme whose text can't be seen (its labels transparent), picked: Default drawn "
                               "instead, and the toast saying why")
def _(app):
    import themelook
    r = themelook.ask_host({"op": "theme_save", "name": "Unreadable",
                            "css": "label, text { color: transparent; }\n", "tokens": None})
    assert "error" not in r, r
    themelook.pick("Unreadable")
    assert themelook.drawn() is None
    win = app.window(opts())
    T.type_and_send(win, "list the files")
    T.wait_for(lambda: T.button(win, "Allow"), "permission")
    T.button(win, "Allow").emit("clicked")
    T.wait_for(lambda: not win.busy, "turn end")
    T.pump(0.5)
    return win


def accent_settings(app, accent):
    """Settings under Sepia (whose accent is its own, a brown), with Accent Colour's list open: accent picked (None:
    System)."""
    import widgets
    from baudelib import wording
    widgets.save_settings(accent=accent)
    win = themed_turn(app, "Sepia")
    dialog = win.open_settings()
    row = next(r for r in T.find(dialog, T.Adw.ComboRow)
               if r.get_title() == wording.say("shared_settings.accent_colour"))
    T.pump(0.3)
    row.activate()
    T.pump(0.5)
    return win


@scene("39m-theme-accent-system", "Accent Colour at System under Sepia: the theme's accent drawn, and System's "
                                  "dot in it", size=(1000 + SIDEBAR, H + 100))
def _(app):
    return accent_settings(app, None)


@scene("39n-theme-accent-picked", "Accent Colour at Red under Sepia: Red drawn over the theme's accent",
       size=(1000 + SIDEBAR, H + 100))
def _(app):
    return accent_settings(app, "red")


LANTERNS = os.path.join(os.path.dirname(T.HERE), "android", "app", "src", "test", "resources", "themes",
                        "Lanterns.baudetheme")


def packaged(app):
    """The sample package (Lanterns: a pond, a lantern's light, cubes for the chats) kept on this machine's host
    and picked, a window open on chats listed: its scene behind the window, its chats under the lantern."""
    import themelook
    from baudelib import themes
    from scenelib import sidebar_sessions
    themelook.pick(themes.install_package(LANTERNS))
    proj = os.path.join(T.TMP, "baude-app")
    os.makedirs(proj, exist_ok=True)
    sidebar_sessions(proj)
    win = app.window(opts(proj))
    T.wait_for(lambda: getattr(win, "scene_backdrop", None) is not None, "the scene")
    win.connect("unrealize", lambda *_: themelook.pick(None))  # (the scenes after it: Baude's own look)
    T.pump(1.5)
    return win


@scene("39o-theme-package-stage", "A theme package with a scene: drawn behind the window, the new chat its stage, the "
                                  "sidebar's chats on cards over it")
def _(app):
    return packaged(app)


@scene("39p-theme-package-chat", "A theme package with a scene: a finished turn on the inside's glass over it")
def _(app):
    win = packaged(app)
    T.type_and_send(win, "list the files")
    T.wait_for(lambda: T.button(win, "Allow"), "permission")
    T.button(win, "Allow").emit("clicked")
    T.wait_for(lambda: not win.busy, "turn end")
    T.pump(1.0)
    return win


@scene("39q-theme-menus", "A theme's menus: the / list over its box under Midnight, in the theme's own colours, not "
                          "libadwaita's grey. With the main menu, the model and mode drop-downs and the @ list, the "
                          "views every theme is checked in (a theme that names no popover colours gets its dialog's)",
       size=(1000 + SIDEBAR, H))
def _(app):
    import themelook
    save_themes()
    themelook.pick("Midnight")
    win = app.window(opts())
    win.connect("unrealize", lambda *_: themelook.pick(None))
    win.input.get_buffer().set_text("/")
    win.input.grab_focus()
    T.wait_for(lambda: len(win.completer.commands) > 3, "commands")
    win.completer.refresh()
    T.pump(0.8)
    return win


# ---- the large Bot cards under the Christmas package (BaudeInternal#455): each Bot's paper, trim and ornament picked
# by its id. The package is the site's (BAUDE_CHRISTMAS_THEME: its .baudetheme), kept off the repo; a night-blue
# ground stands in for its scene

XMAS_BOTS = [  # (Bots and chats as the other scenes have them: 61b-sub-bot, 57*, the phone's)
    ("Juniper", "logo-a", ["Summarise yesterday's logs", "Tidy the changelog"]),
    ("Release QA", "logo-b", ["Check 2.5's install on the Pi", "Re-run the smoke tests"]),
    ("Fern", "app-2", ["Fix the flaky upload"]),
    ("Helper", "logo-c", ["Look into the flaky test", "Write the changelog"]),
    ("Moss", "app-3", []),
]


@scene("39r-xmas-bots", "The large Bot cards under Christmas: each Bot on its own paper, trim and ornament, picked by "
       "its id", size=(340, 536))
def _(app):
    import types
    import uuid
    from gi.repository import Gdk, Gtk
    import inbox_fixture
    import sessionlist
    import themelook
    import themeskin
    from baudelib import themes
    from sessionlist import local_host
    themelook.pick(themes.install_package(os.environ["BAUDE_CHRISTMAS_THEME"]))
    win = app.window(opts())
    T.wait_for(lambda: local_host() is not None, "this machine's host")
    r = local_host()
    r.request = lambda msg, done=None: None  # (not sent to the scene's real host)
    pics = os.path.join(T.TMP, "xmas-pictures")
    os.makedirs(pics, exist_ok=True)
    draw = {"logo-a": inbox_fixture.logo_a, "logo-b": inbox_fixture.logo_b, "logo-c": inbox_fixture.logo_c,
            "app-2": lambda p: inbox_fixture.app_screen(p, "Your cup", "#d9472b", 3),
            "app-3": lambda p: inbox_fixture.app_screen(p, "Rewards", "#1f9d63", 4)}
    rows = Gtk.ListBox(css_classes=["navigation-sidebar"], selection_mode=Gtk.SelectionMode.NONE, width_request=320,
                       valign=Gtk.Align.START)
    for name, pic, kids in XMAS_BOTS:
        bid = str(uuid.uuid5(uuid.NAMESPACE_URL, "baude-bot/" + name))
        path = os.path.join(pics, pic + ".png")
        if not os.path.exists(path):
            draw[pic](path)
        sessionlist.BOT_PICTURES[(bid, pic)] = Gdk.Texture.new_from_filename(path)
        info = {"id": bid, "title": name, "bot": {"name": name, "picture": pic}, "cwd": win.cwd, "remote": r}
        rows.append(win.sidebar.session_row(info, depth=0, last=not kids))
        for i, title in enumerate(kids):
            rows.append(win.sidebar.session_row({"id": f"{bid}-{i}", "title": title, "cwd": win.cwd, "remote": r},
                                                depth=1, last=i == len(kids) - 1))
    box = Gtk.Box(css_classes=["session-sidebar", "baude-sidebar"], margin_top=4, margin_bottom=0)
    box.append(rows)
    ground = Gtk.Box(css_classes=["xmas-ground"])
    ground.append(box)
    css = Gtk.CssProvider()
    css.load_from_string(".xmas-ground { background-image: linear-gradient(#0b1530, #13234f 60%, #1d2f5e); }")
    Gtk.StyleContext.add_provider_for_display(Gdk.Display.get_default(), css, 900)
    themeskin.dress_sidebar(types.SimpleNamespace(list=rows))
    shown = Gtk.Window(child=ground, application=win.get_application(), default_width=340, default_height=536)
    win.close()
    shown.present()
    T.pump(0.8)
    shown.connect("unrealize", lambda *_: themelook.pick(None))
    return shown


def options_package():
    """A package with one option (Sidebar: Blue or Sand, each its own sidebar's colour), made here and kept on this
    machine's host: its name."""
    import json
    import zipfile
    from baudelib import themes
    path = os.path.join(T.TMP, "Panes.baudetheme")
    css = {"blue": ".baude-sidebar { background-color: #6f8fdc; }", "sand": ".baude-sidebar { background-color: #e7dcc0; }"}
    with zipfile.ZipFile(path, "w") as z:
        z.writestr("manifest.json", json.dumps({
            "format": 3, "name": "Panes", "title": "Panes", "version": "1", "tokens": "tokens.json",
            "options": [{"id": "sidebar", "title": "Sidebar", "default": "blue", "choices": [
                {"id": "blue", "title": "Blue", "css": "options/blue.css"},
                {"id": "sand", "title": "Sand", "css": "options/sand.css"}]}]}))
        z.writestr("tokens.json", json.dumps(THEMES["Midnight"][0]))
        for k, v in css.items():
            z.writestr(f"options/{k}.css", v)
    return themes.install_package(path)


@scene("39t-theme-options", "Settings → Theme with a package that has options: its Sidebar row right under Theme, its "
                            "list open, Sand picked and drawn", size=(1000 + SIDEBAR, H + 100))
def _(app):
    import themelook
    from baudelib import wording
    name = options_package()
    themelook.pick(name)
    themelook.pick_option(name, "sidebar", "sand")
    win = app.window(opts())
    win.connect("unrealize", lambda *_: themelook.pick(None))
    dialog = win.open_settings()
    theme = next(r for r in T.find(dialog, T.Adw.ComboRow) if r.get_title() == wording.say("shared_settings.theme"))
    T.wait_for(lambda: getattr(theme, "option_rows", None), "the theme's options")
    row = theme.option_rows[0]
    assert row.get_title() == "Sidebar" and row.get_selected() == 1
    row.activate()
    T.pump(0.5)
    return win
