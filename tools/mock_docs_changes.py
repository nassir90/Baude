"""Mockups of ways a Bot's docs changes could be seen without approving them (four directions), on the real Memory
page (botmemory.BotMemory) with its changes as tracked changes, Accept and Reject off. Run from the repo: OUT=dir."""
import os
import sys

WT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
OUT = os.environ.get("OUT", "/tmp/mock-docs")
os.makedirs(OUT, exist_ok=True)
sys.path.insert(0, WT + "/tests")
sys.path.insert(0, WT)
os.chdir(WT)
import test_baude as T  # noqa: E402
import botmemory  # noqa: E402
import pickers  # noqa: E402
from gi.repository import Gtk  # noqa: E402

SEEN = ("# Owner\n\nSolo dev, wants action. Keep updates short.\n\n## Standing rules\n\n"
        "- Deploy from main only.\n- Never ask for a go-ahead.\n- Renders: desktop and phone.\n\n"
        "## In progress\n\n- Telemetry follow-up.\n- Phone fast reconnect.\n")
TEXT = ("# Owner\n\nSolo dev, wants action. Keep updates short, one line each.\n\n## Standing rules\n\n"
        "- Deploy from main only.\n- Never ask for a go-ahead.\n- Renders: desktop and phone.\n"
        "- UI asks come with rendered mockups.\n\n"
        "## In progress\n\n- Phone fast reconnect.\n- Docs changes without approving.\n")
DOCS = {"memory.md": TEXT, "Guides.md": "# Guides", "Guides/Style.md": "# Style\n\nPlain words.",
        "Deploys.md": "# Deploys", "People.md": "# People"}


CLEAN = False  # (the page as it reads, its changes kept: B's)


class Host:
    state = "alive"
    key = "mock"

    def request(self, msg, done):
        if msg["op"] == "memory":
            done({"op": "memory", "session": msg["session"], "text": TEXT, "seen": TEXT if CLEAN else SEEN, "mtime": 1,
                  "path": "/b/docs/memory.md"})
        elif msg.get("action") == "list":
            done({"op": "bot_docs", "session": msg["session"], "entries":
                  [{"path": "Guides", "directory": True}] + [{"path": p, "directory": False} for p in DOCS]})
        else:
            done({"op": "bot_docs", "session": msg["session"], "path": msg["path"], "text": DOCS.get(msg["path"], "")})


def btn(text=None, icon=None, tip=None, suggested=False):
    b = Gtk.Button(label=text, valign=Gtk.Align.CENTER) if text else Gtk.Button(icon_name=icon, valign=Gtk.Align.CENTER)
    b.add_css_class("flat" if not suggested else "suggested-action")
    if tip:
        b.set_tooltip_text(tip)
    return b


def small(text, dim=False, bold=False):
    lb = Gtk.Label(label=text, xalign=0, css_classes=["caption"] + (["dim-label"] if dim else []) +
                   (["heading"] if bold else []))
    return lb


app = T.App()
app.next_size = (1280, 760)


def page_in_window():
    win = app.window()
    page = win.panel.memory
    win.panel.memory_page.set_visible(True)
    win.show_panel(True, "memory")
    T.pump(0.4)
    win.panel.stack.set_visible_child(page)
    if hasattr(win.split, "set_position"):
        win.split.set_position(app.next_size[0] - 700)
    page.show({"id": "11111111-1111-4111-8111-111111111111", "remote": Host(), "bot": True})
    T.pump(0.5)
    return win, page


def review_only(page, on=True):
    ed = page.editor
    ed.review_only = on
    for e in ed.proposals:
        if e.get("controls") is not None:
            e["controls"].set_visible(not on)


def before_editor(page, w):
    page.main.insert_child_after(w, page.offline)


def png(win, name):
    win.panel.memory_page.set_visible(True)
    ed = win.panel.memory.editor
    ed.buf.place_cursor(ed.buf.get_end_iter())  # (no line's markup shown off the caret's: none on its last, empty)
    T.pump(0.6)
    snap = Gtk.Snapshot()
    Gtk.WidgetPaintable(widget=win).snapshot(snap, win.get_width(), win.get_height())
    win.get_native().get_renderer().render_texture(snap.to_node(), None).save_to_png(f"{OUT}/{name}.png")
    print("saved", name)


# A: kept as the Bot writes them; Meta's changes bar over the page: how many since you last looked, ‹ › through them,
# Undo the one shown, Seen to clear the marks
win, page = page_in_window()
review_only(page)
bar = Gtk.Box(spacing=2, margin_start=12, margin_end=12, margin_top=6, margin_bottom=2, css_classes=["changes-bar"])
lb = small("3 changes since you last looked · 1 of 3")
lb.set_hexpand(True)
lb.set_valign(Gtk.Align.CENTER)
bar.append(lb)
for w in (btn(icon="go-up-symbolic", tip="Previous change"), btn(icon="go-down-symbolic", tip="Next change"),
          btn("Undo"), btn("Seen")):
    bar.append(w)
before_editor(page, bar)
png(win, "a-changes-bar")
T.close(win)

# A2 (the owner's take on A): the bar at the bottom, floating over the page as the daemon restart's toast does, its
# buttons in the accent: Accept + Next and Reject + Next the one shown, Accept All and Reject All every one
TOAST_CSS = Gtk.CssProvider()
TOAST_CSS.load_from_string(
    ".docs-toast { background: rgba(0,0,6,0.80); color: white; border-radius: 12px; padding: 6px 8px 8px 14px;"
    " box-shadow: 0 2px 8px 2px rgba(0,0,6,0.25); }"
    ".docs-toast button.docs-act { min-height: 26px; padding: 0 10px; background: @accent_bg_color;"
    " color: @accent_fg_color; border-radius: 6px; font-weight: bold; }")
Gtk.StyleContext.add_provider_for_display(__import__("gi.repository.Gdk", fromlist=["Gdk"]).Display.get_default(),
                                          TOAST_CSS, 800)


def changes_toast(page):
    ed = page.editor
    page.main.remove(ed)
    over = Gtk.Overlay(child=ed, vexpand=True)
    page.main.append(over)
    toast = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6, css_classes=["docs-toast"],
                    halign=Gtk.Align.CENTER, valign=Gtk.Align.END, margin_bottom=14, margin_start=12, margin_end=12)
    top = Gtk.Box(spacing=2)
    lb = Gtk.Label(label="3 changes since you last looked · 1 of 3", xalign=0, hexpand=True)
    top.append(lb)
    for icon, tip in (("go-up-symbolic", "Previous change"), ("go-down-symbolic", "Next change")):
        top.append(btn(icon=icon, tip=tip))
    toast.append(top)
    grid = Gtk.Grid(column_spacing=6, row_spacing=6, column_homogeneous=True)
    for i, text in enumerate(("Accept + Next", "Accept All", "Reject + Next", "Reject All")):
        b = Gtk.Button(label=text, css_classes=["docs-act"])
        grid.attach(b, i % 2, i // 2, 1, 1)
    toast.append(grid)
    over.add_overlay(toast)


win, page = page_in_window()
review_only(page)
changes_toast(page)
png(win, "a2-changes-toast")
T.close(win)

# A3 (the owner's second take): the bar flush along the page's bottom, grey as the can't-connect line is; Accept and
# Reject in the accent, the change shown and on to the next; held, a fill slides over the button, and once it's
# across, every change is accepted (or rejected)
DOCK_CSS = Gtk.CssProvider()
DOCK_CSS.load_from_string(
    ".docs-dock { background: alpha(currentColor, 0.14); padding: 4px 8px 4px 14px; }"
    ".docs-dock button.docs-act { min-height: 26px; padding: 0 14px; background: @accent_bg_color;"
    " color: @accent_fg_color; border-radius: 6px; font-weight: bold; }"
    ".docs-dock button.docs-act.holding { background-image: linear-gradient(to right, alpha(white, 0.32) 62%,"
    " transparent 62%); }")
Gtk.StyleContext.add_provider_for_display(__import__("gi.repository.Gdk", fromlist=["Gdk"]).Display.get_default(),
                                          DOCK_CSS, 800)


def bot_chat(win):
    """The Bot's chat beside its docs: its name, a turn of it."""
    win.title_label.set_label("Helper")
    try:
        win.user_bubble("From now on, UI asks come with rendered mockups.", [])
        win.h_assistant({"type": "assistant", "message": {"role": "assistant", "content": [
            {"type": "text", "text": "Got it. I've put that in my standing rules (memory.md), and tidied two lines "
                                     "under In progress."}]}})
    except Exception as e:  # (the chat's turn is decoration: the page is what's shown)
        print("chat:", e)


def changes_dock(page, holding=False):
    dock = Gtk.Box(spacing=6, css_classes=["docs-dock"])
    lb = Gtk.Label(label="Accept all 3 changes…" if holding else "3 changes since you last looked · 1 of 3",
                   xalign=0, hexpand=True, css_classes=["caption"])
    dock.append(lb)
    if not holding:
        for icon, tip in (("go-up-symbolic", "Previous change"), ("go-down-symbolic", "Next change")):
            dock.append(btn(icon=icon, tip=tip))
    for text in ("Accept", "Reject"):
        b = Gtk.Button(label=text, css_classes=["docs-act"], valign=Gtk.Align.CENTER,
                       tooltip_text=f"{text} this change and go to the next; hold: {text.lower()} them all")
        if holding and text == "Accept":
            b.add_css_class("holding")
        dock.append(b)
    page.main.append(dock)


def mark_tree(page):
    """The docs list beside the page, as Record's Pages marks what Meta changed (metalook.mark_row): each page the
    Bot's changed since you decided, its name highlighted, edited purple, added green."""
    import metalook
    page.tree_btn.set_active(True)
    marked = {"memory": "edited", "Guides:Style": "edited", "Deploys": "added"}
    for i in range(50):
        r = page.tree.get_row_at_index(i)
        if r is None:
            break
        if how := marked.get(r.page):
            metalook.paint_label(r.tree_anchor, how)


for holding, tree in ((False, False), (True, False), (False, True)):
    win, page = page_in_window()
    bot_chat(win)
    review_only(page)
    changes_dock(page, holding)
    if tree:
        mark_tree(page)
    png(win, "a3-dock-tree" if tree else "a3-dock-holding" if holding else "a3-dock")
    T.close(win)

CLEAN = True
# B: a per-Bot setting on the bar: its changes kept as it writes them, or waiting for you (as today)
win, page = page_in_window()
review_only(page)
row = Gtk.Box(spacing=8, margin_start=12, margin_end=12, margin_top=6, margin_bottom=6)
row.append(Gtk.Label(label="Its changes to its docs", xalign=0, hexpand=True, css_classes=["heading"]))
seg = Gtk.Box(css_classes=["linked"])
keep = Gtk.ToggleButton(label="Keep them", active=True)
ask = Gtk.ToggleButton(label="Wait for me", group=keep)
seg.append(keep)
seg.append(ask)
row.append(seg)
before_editor(page, row)
note = small("Kept as it wrote them · changed 2 min ago · Undo", dim=True)
note.set_margin_start(14)
page.main.insert_child_after(note, row)
png(win, "b-trust-setting")
T.close(win)
CLEAN = False

# C: a feed of changes in the column beside the page, the newest first, nothing to accept: one picked is shown on
# the page, Undo in its row
win, page = page_in_window()
review_only(page)
page.tree_btn.set_active(True)
while (r := page.tree.get_row_at_index(0)) is not None:
    page.tree.remove(r)
feed = [("Today", None, None), ("memory", "14:02", "Added: UI asks come with mockups"),
        ("memory", "14:02", "Keep updates short, one line each"), ("memory", "14:01", "Took out: Telemetry follow-up"),
        ("Guides › Style", "11:40", "Added: Plain words."), ("Yesterday", None, None),
        ("Deploys", "18:15", "New page"), ("memory", "09:30", "Added: Phone fast reconnect")]
for i, (what, when, said) in enumerate(feed):
    if when is None:
        head = small(what, dim=True, bold=True)
        head.set_margin_start(12)
        head.set_margin_top(8 if i else 2)
        row = Gtk.ListBoxRow(child=head, selectable=False, activatable=False)
        page.tree.append(row)
        continue
    col = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, hexpand=True)
    top = Gtk.Box(spacing=6)
    top.append(pickers.FadeLabel(label=what, xalign=0, hexpand=True, css_classes=["caption-heading"]))
    top.append(small(when, dim=True))
    col.append(top)
    col.append(pickers.FadeLabel(label=said, xalign=0, css_classes=["caption", "dim-label"]))
    line = pickers.row_line(0)
    line.append(col)
    row = Gtk.ListBoxRow(child=line)
    page.tree.append(row)
    if i == 1:
        page.tree.select_row(row)
page.tree_scroll.set_size_request(250, -1)
und = Gtk.Box(spacing=4, margin_start=12, margin_end=12, margin_top=4)
und.append(small("Added 14:02 · shown on the page", dim=True))
und.get_first_child().set_hexpand(True)
und.append(btn("Undo this change"))
before_editor(page, und)
png(win, "c-changes-feed")
T.close(win)

# D: marks, as Meta marks the chats it changed in the left bar: each changed page's row green with how many, its
# changes tinted on it till you've had it open; nothing to press
win, page = page_in_window()
review_only(page)
page.tree_btn.set_active(True)
marked = {"memory": 3, "Guides:Style": 1, "Deploys": 1}
for i in range(50):
    r = page.tree.get_row_at_index(i)
    if r is None:
        break
    n = marked.get(r.page)
    if n:
        box = r.get_child()
        r.tree_anchor.add_css_class("heading")
        dot = Gtk.Label(label=str(n), css_classes=["caption", "success"], valign=Gtk.Align.CENTER)
        box.append(dot)
png(win, "d-marks")
T.close(win)
os._exit(0)
