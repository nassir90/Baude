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
    from baudelib import wording
    win = themed_turn(app, "Sepia")
    dialog = win.open_settings()
    row = next(r for r in T.find(dialog, T.Adw.ComboRow) if r.get_title() == wording.say("shared_settings.theme"))
    T.wait_for(lambda: row.get_model().get_n_items() == 1 + len(THEMES), "the host's themes", 20)
    assert themelook.shown_name() == "Sepia"
    row.activate()
    T.pump(0.5)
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


# (BaudeInternal#447: the Inbox's asks under a theme package's skin, beside the sidebar's chats on their cards; the
# packages aren't kept here: $BAUDE_SCENE_PACKAGES names a folder of <name>.baudetheme, a scene skipped without it.
# BAUDE_CARD_VARIETY=hash-ask / hash-bot: each ask on a card of the theme's set picked by its id / its Bot's)
def package_inbox(app, name):
    import themelook
    from baudelib import themes
    import scenes_inbox
    where = os.environ.get("BAUDE_SCENE_PACKAGES")
    path = os.path.join(where or "", f"{name}.baudetheme")
    assert where and os.path.exists(path), f"no {path}: set BAUDE_SCENE_PACKAGES"
    themelook.pick(themes.install_package(path))
    win = scenes_inbox.base(app)
    win.connect("unrealize", lambda *_: themelook.pick(None))
    win.open_inbox()
    T.pump(2.0)
    return win


@scene("39r-theme-package-inbox-christmas", "The Inbox's asks under Christmas's skin, the sidebar's chats on its cards",
       size=(1210 + SIDEBAR, int(os.environ.get("BAUDE_SCENE_TALL", 1000))))
def _(app):
    return package_inbox(app, "Christmas")


@scene("39s-theme-package-inbox-aero", "The Inbox's asks under Aero's skin (liquid glass), the sidebar's chats on its "
                                       "cards", size=(1210 + SIDEBAR, int(os.environ.get("BAUDE_SCENE_TALL", 1000))))
def _(app):
    return package_inbox(app, "Aero")
