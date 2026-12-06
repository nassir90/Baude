"""The chat chrome's scenes (BaudeInternal#597's banners, bars, menus, dialogs, tiles): what's done to a window, the
Python app's and the Rust frontends', once it's settled, before it's drawn. Both apps are put in the same state, then
the whole screen is grabbed (a menu or a popover is a surface of its own, not in the window's own snapshot).

The Rust frontends do it themselves from BAUDE_SCENE (frontend-gtk/src/chat_chrome.rs scene, frontend-gpui's
shell/chat_chrome.rs scene) and write BAUDE_READY_FILE once it's drawn; the Python app's side is python_scene below.

    name: (the chat to open: "chat", "long" or None for a new one, extra args)
"""
import os

# (the chat opened: the harness's chat with a turn ("chat"), its long one ("long"), None: a new chat; or a session id
# that isn't there ("missing": the banner says so))
SCENES = {
    "find": "long",     # the find bar open, "the" looked for: every match shaded, the count
    "menu": "chat",     # a sidebar row's right-click menu
    "rename": "chat",   # Rename session
    "trash": "chat",    # Move to Trash?
    "groups": "chat",   # the Groups filter: groups, Group by, New Group…
    "zoom": "long",     # Ctrl+ twice: the chat's zoom and its toast
    "tiles": "chat",    # a second chat's pane beside the chat (Meta's set_layout)
    "missing": "missing",  # a chat its host doesn't have: the banner
}
QUERY = "the"
MISSING = "00000000-0000-4000-8000-00000000dead"


def first_chat_row(win):
    """The first chat's row in the sidebar (not a Bot's, not a heading)."""
    row = win.sidebar.list.get_first_child()
    while row is not None:
        info = getattr(row, "info", None)
        if info and not info.get("bot") and not getattr(row, "depth", 0):
            return row
        row = row.get_next_sibling()
    return None


def python_scene(win, name):
    """Put a Python window in the scene's state."""
    if name == "find":
        win.chat_find.open()
        win.chat_find.entry.set_text(QUERY)
    elif name in ("menu", "rename", "trash"):
        row = first_chat_row(win)
        if row is None:
            return
        if name == "menu":
            win.sidebar.show_menu(row, 60, row.get_height() / 2)
        elif name == "rename":
            win.sidebar.ask_rename(row.info)
        else:
            win.sidebar.ask_trash(row.info)
    elif name == "groups":
        win.sidebar.groups_menu.popup()
    elif name == "zoom":
        win.set_zoom(1.2)
        win.show_zoom_toast()
    elif name == "tiles":
        win.tiles.set_layout({"row": [win.tiles.layout(), {"kind": "chat"}]})


def rust_env(name):
    """What a Rust frontend's started with for the scene."""
    return dict(os.environ, BAUDE_SCENE=name)


def grab_shoot(S, app, build, size, path, scheme):
    """screenshots.shoot, the screen grabbed in place of the window's own snapshot (a menu's or a popover's surface is
    its own)."""
    from PIL import ImageGrab
    from gi.repository import Adw, Gtk
    import baude
    import test_baude as T
    Adw.StyleManager.get_default().set_color_scheme(scheme)
    S.reset_state()
    app.next_size = size
    try:
        build(app)
        ImageGrab.grab(xdisplay=os.environ["DISPLAY"]).crop((0, 0, *size)).save(path)
        return None
    except Exception as e:  # noqa: BLE001 (the caller goes on to the next)
        return repr(e)
    finally:
        for w in Gtk.Window.list_toplevels():
            if isinstance(w, baude.BaudeWindow):
                T.close(w)
        S.reset_state()
