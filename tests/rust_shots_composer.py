"""The composer's scenes (BaudeInternal#597's box, lists, queue, pickers): what's done to a window, the Python app's
and the Rust frontends', once it's settled, before it's drawn. As rust_shots_chrome's: the Rust frontends do it from
BAUDE_SCENE (frontend-gtk/src/composer/scene.rs, frontend-gpui's shell/composer.rs composer_scene); python_scene is
the Python app's side. The text and files are the same for all three (TYPED, QUEUED, FILES below, which the Rust
scenes say again).

    name: the chat to open ("chat"; "busy": a fresh copy of it left asking, one for each app; None for a new one)
"""
import os

SCENES = {
    "typed": "chat",      # markdown typed in the box: a heading, bold, italic, code, a list, a quote, a code block
    "slash": "chat",      # "/" typed: the / list
    "mention": "chat",    # "@" typed: the @ list (the folder's files)
    "attached": "chat",   # a picture and a file attached: the strip over the text
    "queued": "busy",     # a message queued under the conversation (a chat whose turn is running: each app's own)
    "model": "chat",      # the model palette open
    "effort": "chat",     # the Effort menu open
    "mode": "chat",       # the Mode menu open
}

TYPED = ("# Plan\n**Bold** and *italic* with `code`\n- first\n- second\n> a quote\n```\nfn main() {}\n```\n"
         "last line")
QUEUED = "Then run the tests and tell me what failed."
# (made in the harness's project folder: files())
FILES = ("notes.txt", "shot.png")


def files(proj):
    """The files the attached scene attaches, in the project folder."""
    from PIL import Image
    os.makedirs(proj, exist_ok=True)
    with open(os.path.join(proj, FILES[0]), "w") as f:
        f.write("Some notes.\n")
    img = Image.new("RGB", (160, 120), (70, 130, 180))
    for x in range(40, 120):
        for y in range(30, 90):
            img.putpixel((x, y), (240, 200, 80))
    img.save(os.path.join(proj, FILES[1]))


def _popup(dropdown):
    """A DropDown's list shown (its popover)."""
    from gi.repository import Gtk
    from widgets import walk
    pop = next((w for w in walk(dropdown) if isinstance(w, Gtk.Popover)), None)
    if pop is not None:
        pop.popup()


def python_scene(win, name, proj):
    """Put a Python window in the scene's state."""
    buf = win.input.get_buffer()
    win.input.grab_focus()
    if name == "typed":
        buf.set_text(TYPED)
        buf.place_cursor(buf.get_end_iter())
    elif name in ("slash", "mention"):
        buf.set_text("")
        buf.insert_at_cursor("/" if name == "slash" else "@")
    elif name == "attached":
        import chatinput
        for f in FILES:
            win.add_attachment(chatinput.Attachment.from_path(os.path.join(proj, f)))
    elif name == "queued":
        buf.set_text(QUEUED)
        win.queue_message()
    elif name == "model":
        win.model_dd.popup()
    elif name == "effort":
        _popup(win.effort_dd)
    elif name == "mode":
        _popup(win.mode_dd)
