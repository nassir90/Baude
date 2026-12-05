"""inboxview — Baude's Inbox (schema/ui/Inbox.page.json, InboxAsk.page.json): the row over Search sessions
(InboxRow), the Inbox in a tab of the main area (InboxPage: every host's asks of a person, each a card cut a few lines
down, then the chats waiting on a permission and those at a turn), and an ask in a tab of its own (AskPage). An ask
(AskView) is drawn as a message is: who it's from and ⋯ (History), its Markdown with its pictures (AskMarkdown), its
form as setting rows, the task's buttons wrapping as whole buttons (Adw.WrapBox; its picture buttons large, a few to a
row: PictureGrid, AskView.picture_button) and Route to…, a model's answer to confirm, and, opened, a box that writes to the asking task's Bot. What's shown is what each host says
(baudelib.client.Remote.inbox, as inbox_changed tells it); what's done is asked of the ask's host (baudelib/inbox.py).
"""
import base64
import collections
import hashlib
import os
import re
import time
import uuid
import weakref

import gi

gi.require_version("Gtk", "4.0")
gi.require_version("Adw", "1")
gi.require_version("GdkPixbuf", "2.0")
from gi.repository import Adw, Gdk, GdkPixbuf, Gio, GLib, Gtk, Pango  # noqa: E402

import composerview  # noqa: E402
import imageviews  # noqa: E402
import markdownview  # noqa: E402
import pickers  # noqa: E402
import videos  # noqa: E402
from baudelib import providers as providerslib  # noqa: E402
from baudelib import tokens, toolnames, wire, wording  # noqa: E402
from baudelib.client import chat_name, unseen as turn_unseen  # noqa: E402
from sessionlist import bot_picture, date_group, network, remote_info  # noqa: E402
import widgets  # noqa: E402
from boxdraft import BoxDraft  # noqa: E402  (its box's draft, as its host keeps it)
from widgets import Spinner, clock_when, discard, ensure_icons, load_settings, save_settings, toast, walk  # noqa: E402

HEAD_INSET = 18  # (px a heading's in from the cards' edge: where their text, and Pending's rows', start)
CUT = 160  # (px of an ask's body shown in the Inbox's list before Show more)
FADE = 48  # (px the cut fades over)
PICTURE_BUTTON = 240  # (a picture button, at least, wide: as many to a row as fit, PICTURE_ROW at most)
PICTURE_ROW = 3
PEEK_S, PEEK_W, PEEK_H, PEEK_COLS = 3, 96, 60, 28  # (Running's pictures, #492: fetched again this often; its
# browser's page this wide and its terminal this high, that many characters wide)
PICTURE_TALL = 1.25  # (a picture button's picture, at most, this many times as tall as it's wide)
PREVIEW_TALL = 88  # (a cut ask's pictures, a taste of them in a row by its Show more: this tall)
PREVIEWS, PREVIEWS_PORTRAIT = 3, 4  # (that many of them at most: four where they're all portrait)
PREVIEW_SHAPES = (0.6, 1.6)  # (a preview as wide as its picture's shape has it, cropped to these widths to height)
COLOURS = ("blue", "teal", "green", "yellow", "orange", "red", "pink", "purple", "slate")
_IMAGE = re.compile(r"^\s*!\[([^\]]*)\]\(([^)\s]+)\)\s*$")
_ANY_IMAGE = re.compile(r"!\[([^\]]*)\]\(([^)\s]+)\)")
_PICTURES = {}  # ((host key, ask id, version, name): its bytes, as fetched) — the last PICTURES_KEPT
_FETCHING = {}  # (the same key: what waits on it)
PICTURES_KEPT = 64
STILL_EDGE = 1100  # (a still's longest side, in logical pixels, as it's decoded: none's drawn larger in an ask; the
# large view decodes its own, whole)
_STILLS = collections.OrderedDict()  # ((its bytes' digest, its decoded edge in pixels): Gdk.Texture) — every picture
# that shows the same still shares one, the least lately used let go of past STILLS_BYTES
STILLS_BYTES = 192 * 2**20


def css():
    """The ask's buttons in the accent palette's colours (schema/tokens accent.*), its pictures' corners, its cut's
    fade into the card: once per display."""
    display = Gdk.Display.get_default()
    if display is None or getattr(display, "_inbox_css", False):
        return
    display._inbox_css = True
    rules = [f"button.ask-{c} {{ background-color: {tokens.color_hex('accent.' + c)}; color: "
             f"{'rgba(0, 0, 0, 0.8)' if c == 'yellow' else 'white'}; }}\n"
             f"button.ask-{c}:hover {{ background-image: image(alpha(currentColor, 0.1)); }}\n"
             f"button.ask-{c}:active {{ background-image: image(alpha(black, 0.12)); }}" for c in COLOURS]
    rules.append(f"""
.ask-card {{ padding: 14px 16px 16px 16px; }}
.ask-in-chat > .ask-card {{ background: none; box-shadow: none; border: 1px solid @baude_rule;
    border-radius: {tokens.px("radius.card")}px; }}  /* (in its chat: drawn as a tool call is, the inside's colour in it
    and the rule's border, as Meta's settings are Settings' turned inside out) */
.ask-picture {{ border-radius: 12px; }}
.ask-picture-frame {{ border-radius: 12px; border: 1px solid alpha(currentColor, 0.12); }}
.ask-preview {{ border-radius: 10px; border: 1px solid alpha(currentColor, 0.12); }}
.ask-number {{ min-width: 20px; min-height: 20px; padding: 0; border-radius: 99px; font-size: 0.85em;
    font-weight: bold; background-color: alpha(black, 0.6); color: white; }}
.ask-preview-more {{ background-color: alpha(black, 0.5); color: white; font-weight: bold; font-size: 1.2em; }}
.ask-picture-frame picture:hover {{ filter: brightness(0.94); }}
.picture-view {{ margin: 8px; padding: 6px; border-radius: 99px; background-color: alpha(black, 0.55); color: white; }}
button.picture-press {{ padding: 8px 12px; font-weight: bold; }}
.ask-gone {{ opacity: 0.55; }}
.ask-proposal {{ padding: 8px 12px; border-radius: 10px; background-color: alpha(@accent_bg_color, 0.1); }}
.ask-thread-item {{ padding: 10px 0 4px 0; border-top: 1px solid alpha(currentColor, 0.12); }}  /* (a version:
   plain, a rule over it, not a pill) */
splitbutton.ask-dismiss > separator {{ opacity: 0; min-width: 0; }}
.ask-comment {{ padding: 10px 14px; border-radius: 14px; background-color: alpha(@accent_bg_color, 0.14); }}
button.ask-suggested {{ outline: 2px solid alpha(@accent_color, 0.8); outline-offset: 1px; }}
.bot-rail-item {{ padding: 4px; border-radius: 14px; }}
.bot-rail-item:hover {{ background-color: alpha(currentColor, 0.07); }}
.bot-rail-item.picked {{ background-color: alpha(@accent_bg_color, 0.22); }}
.bot-rail-count {{ min-width: 18px; min-height: 18px; padding: 0 3px; border-radius: 99px; font-size: 0.75em;
    font-weight: bold; background-color: @accent_bg_color; color: @accent_fg_color;
    box-shadow: 0 0 0 2px @view_bg_color; }}
.bot-group-count {{ margin-left: 4px; }}
""")
    p = Gtk.CssProvider()
    p.load_from_string("\n".join(rules))
    Gtk.StyleContext.add_provider_for_display(display, p, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION + 2)


def latest(ask):
    return ask["versions"][-1]


def ask_tab_title(ask):
    """An opened ask's tab's title: its subject (title_of its latest version), else who asked."""
    return title_of(latest(ask)) or asker(ask) or wording.say("inbox.title")


def title_of(version):
    """An ask's title: its own, else its body's first line that says something (baudelib.inbox.title_of)."""
    from baudelib.inbox import title_of as titled
    return titled(version)


ALERTS_SAID = set()  # (the usage alerts a toast's said, this run: each said once)


def usage_alerts():
    """Every reached host's usage alerts (baudelib.usagealerts: its subscriptions at 95% of a whole window, not
    dismissed), with their host: [(remote, alert)]."""
    return [(r, a) for r in network().remotes() if getattr(r, "state", None) == "alive"
            for a in (getattr(r, "info", None) or {}).get("usage_alerts") or []]


def usage_alert_line(alert, chats=True):
    """An alert in words: Work is at 96% of its weekly limit · resets Fri 06:00 · 2 chats on it."""
    import subscriptionparts
    words = [wording.say("usage_alerts.five_hour" if alert.get("window") == "five_hour" else "usage_alerts.seven_day",
                         name=alert.get("name") or "", percent=alert.get("percent"))]
    if (resets := alert.get("resets")) is not None:
        when = GLib.DateTime.new_from_unix_local(int(resets))
        today = when.format("%Y-%m-%d") == GLib.DateTime.new_now_local().format("%Y-%m-%d")
        clock = "%H:%M" if subscriptionparts.clock_24h() else "%-I:%M %p"
        words.append(wording.say("usage_alerts.resets", time=when.format(clock if today else "%a " + clock)))
    if chats:
        words.append(wording.say("usage_alerts.chats", n=alert.get("chats") or 0))
    return " · ".join(words)


def asked_here(s):
    """A chat waiting only on its model's questions, which its host has as an ask of the Inbox (BaudeInternal#477):
    listed as that ask, not again under Pending."""
    asks = s.get("asks") or []
    return bool(asks) and all(a.get("tool") == "AskUserQuestion" for a in asks) and any(
        a.get("question") and a.get("session") == s["id"] and a.get("server") is s.get("server") and
        a.get("status") == "waiting" for a in network().asks())


def waiting_count():
    """How many asks and chats wait on you across the mesh."""
    from baudelib.inbox import needs_you
    return sum(needs_you(a) for a in network().asks()) + sum(
        bool(s.get("state") == "waiting" or s.get("asks") or s.get("cut")) for s in network().sessions()
        if not s.get("archived") and not s.get("draft") and not asked_here(s))


def comment_item(comment, spacing):
    """One of an ask's thread's messages: the person's words as a bubble, as they're drawn in a chat; the asking chat's
    reply (by: reply_ask, BaudeInternal#478) as a normal thread's message, its name over its text, plain."""
    if not comment.get("by"):
        return markdownview.message_bubble(comment.get("text") or "", "ask-comment", spacing=spacing)
    box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=spacing, halign=Gtk.Align.FILL,
                  css_classes=["ask-reply"])
    box.append(Gtk.Label(label=comment["by"], xalign=0, css_classes=["heading"]))
    box.append(markdownview.MarkdownView(comment.get("text") or ""))
    return box


def find_ask(key, aid):
    """The ask aid of the host key, as it says now (with its host: server), or None."""
    r = next((r for r in network().remotes() if r.key == key), None)
    ask = r.inbox.get(aid) if r is not None else None
    return {**ask, "server": r} if ask is not None else None


def bot_info(ask):
    """The asking Bot as its host lists it (remote_info's), or None."""
    r = ask["server"]
    listed = r.sessions.get(ask["session"])
    return remote_info({**listed, "server": r}) if listed else None


def asker(ask):
    """Who an ask's from, as its from line and tab name it: a task's, its task's name; a chat's own, the chat's (its
    Bot's name, or its title as its host lists it now, else as it was when it asked)."""
    if ask.get("run"):
        return ask.get("task_name") or ""
    listed = ask["server"].sessions.get(ask["session"]) if ask.get("server") is not None else None
    return (chat_name(listed) if listed else None) or ask.get("chat") or ask.get("bot") or ""


def from_line(ask):
    """An ask's from line: "from Task “<task>” on <host>", or a chat's own "from <chat> on <host>"."""
    if ask.get("run"):
        return wording.say("inbox.from_task", task=ask.get("task_name") or "", host=ask["server"].label)
    return wording.say("inbox.from_chat", chat=asker(ask), host=ask["server"].label)


def previewed(v):
    """A version's pictures, as a cut ask previews them: (name, alt, meta) of each in its body, then of its picture
    buttons', in the order they come, each once."""
    listed = {p["name"]: p for p in v.get("pictures") or []}
    out, seen = [], set()
    for alt, name in [(m.group(1), m.group(2)) for m in _ANY_IMAGE.finditer(v.get("body") or "")] + \
            [(b["label"], b["picture"]) for b in v.get("buttons") or [] if b.get("picture")]:
        if name in listed and name not in seen:
            seen.add(name)
            out.append((name, alt or name, listed[name]))
    return out


def numbered(v):
    """{picture: its number} for a version's picture buttons, 1, 2, 3 as they come: what ties a preview to its plain
    button while the ask's cut."""
    return {b["picture"]: i for i, b in enumerate((b for b in v.get("buttons") or [] if b.get("picture")), 1)}


def number_badge(n):
    return Gtk.Label(label=str(n), css_classes=["ask-number"], valign=Gtk.Align.CENTER, halign=Gtk.Align.START,
                     width_chars=1, xalign=0.5)  # (a circle: as wide as it's tall)


def without_pictures(text, listed):
    """An ask's Markdown with its pictures taken out (a table's cell of one left empty)."""
    return _ANY_IMAGE.sub(lambda m: "" if m.group(2) in listed else m.group(0), text)


DRAFTS = {}  # ((host key, ask id): what's written in its box and not sent, kept as its tab's closed, or its chat's
# archived: shown, not sendable, once it's stopped, BaudeInternal#406; its host keeps it too, for every head, as a
# chat's draft: AskPage's BoxDraft)
BOXES = {}  # ((host key, ask id): its box's last BoxDraft state (hd), as its tab was closed: dirty, what its host hadn't
# taken yet, saved to it as it's opened again; else its host's draft goes in)


def writes_to(ask):
    """Does an ask's box write to whoever asked: its task's Bot always, a chat while it's there (not stopped)?"""
    return bool(ask.get("run")) or ask.get("status") != "stopped"


def avatar(info, name, size=20):
    a = Adw.Avatar(size=size, text=name or "Bot", show_initials=True, valign=Gtk.Align.CENTER)
    if info is not None:
        bot_picture(info, lambda tex: tex is not None and a.set_custom_image(tex))
    return imageviews.shaded_picture(a)


def picture(ask, n, name, then):
    """then(bytes or None) with one of an ask's pictures (its version n), fetched from its host once."""
    r = ask["server"]
    key = (r.key, ask["id"], n, name)
    if key in _PICTURES:
        return then(_PICTURES[key])
    if key in _FETCHING:
        return _FETCHING[key].append(then)
    _FETCHING[key] = [then]

    def got(reply):
        data = None
        if reply.get("op") == "inbox_picture_data":
            try:
                data = base64.b64decode(reply.get("data") or "")
            except ValueError:
                data = None
        if data is not None:
            _PICTURES[key] = data
            while len(_PICTURES) > PICTURES_KEPT:
                _PICTURES.pop(next(iter(_PICTURES)))
        for fn in _FETCHING.pop(key, []):
            fn(data)
    r.request({"op": "inbox_picture", "ask": ask["id"], "version": n, "name": name}, got)


TALLEST, TALLEST_LEAST = 0.55, 280  # (a picture between paragraphs: its window's height this much at most)


class WidePicture(Gtk.Picture):
    """A picture between paragraphs: as wide as the text, its height as its shape has it (known before it's here,
    from the size its host lists), rounded; click to see it large."""

    def __init__(self, width, height, alt):
        super().__init__(can_shrink=True, content_fit=Gtk.ContentFit.FILL, hexpand=True, alternative_text=alt,
                         overflow=Gtk.Overflow.HIDDEN, halign=Gtk.Align.START)
        self.add_css_class("ask-picture")
        self.shape = (width or 4, height or 3)

    def tallest(self):
        """The most it's drawn tall: TALLEST of its window's height, TALLEST_LEAST px at least (a phone's screenshot
        isn't drawn the screen's height for being as wide as the text)."""
        root = self.get_root()
        h = root.get_height() if root is not None and root.get_height() > 0 else 800
        return max(TALLEST_LEAST, round(h * TALLEST))

    def do_get_request_mode(self):
        return Gtk.SizeRequestMode.HEIGHT_FOR_WIDTH

    def do_measure(self, orientation, for_size):
        w, h = self.shape
        if orientation == Gtk.Orientation.HORIZONTAL:  # (as wide as the text, or, a tall one, as wide as its shape
            return 0, max(1, round(self.tallest() * w / h)), -1, -1  # is at its tallest)
        n = min(round((for_size if for_size > 0 else w) * h / w), self.tallest())
        return n, n, -1, -1


class SizedPicture(Gtk.Picture):
    """A picture drawn at a size of its own (a table cell's, a picture button's), whatever the size of its bytes."""

    def __init__(self, width, height, alt):
        super().__init__(can_shrink=True, content_fit=Gtk.ContentFit.CONTAIN, alternative_text=alt,
                         overflow=Gtk.Overflow.HIDDEN, halign=Gtk.Align.CENTER, valign=Gtk.Align.START)
        self.add_css_class("ask-picture")
        self.size = (width, height)

    def do_measure(self, orientation, for_size):
        n = self.size[0 if orientation == Gtk.Orientation.HORIZONTAL else 1]
        return n, n, -1, -1


class PicturePart(WidePicture):
    """A picture button's picture: as wide as its button, its height as its shape has it (PICTURE_TALL times its width
    at most, shown whole in that); click to see it large."""

    def __init__(self, width, height, alt):
        super().__init__(width, height, alt)
        self.set_content_fit(Gtk.ContentFit.CONTAIN)

    def do_measure(self, orientation, for_size):
        w, h = self.shape
        if orientation == Gtk.Orientation.HORIZONTAL:
            return 0, w, -1, -1
        n = round((for_size if for_size > 0 else w) * min(h / w, PICTURE_TALL))
        return n, n, -1, -1


class PictureGrid(Gtk.Widget):
    """An ask's picture buttons, as many to a row as fit at least `least` wide each (`most` at most), each as wide as
    the row shares out, a row as tall as its tallest: a picture button wraps as a whole."""

    def __init__(self, least, most, gap):
        super().__init__(hexpand=True)
        self.least, self.most, self.gap, self.kids = least, most, gap, []

    def append(self, child):
        child.set_parent(self)
        self.kids.append(child)

    def do_dispose(self):
        for k in self.kids:
            k.unparent()
        self.kids = []

    def do_get_request_mode(self):
        return Gtk.SizeRequestMode.HEIGHT_FOR_WIDTH

    def cells(self, width):
        """(columns, each one's width) at this width."""
        n = max(1, min(self.most, (width + self.gap) // (self.least + self.gap)))
        return n, max(1, (width - self.gap * (n - 1)) // n)

    def rows(self, width):
        n, w = self.cells(width)
        out = []
        for i in range(0, len(self.kids), n):
            row = self.kids[i:i + n]
            out.append((row, max(k.measure(Gtk.Orientation.VERTICAL, w)[1] for k in row)))
        return n, w, out

    def do_measure(self, orientation, for_size):
        if orientation == Gtk.Orientation.HORIZONTAL:
            least = max([k.measure(orientation, -1)[0] for k in self.kids] or [0])
            return least, self.least * self.most + self.gap * (self.most - 1), -1, -1
        _n, _w, rows = self.rows(for_size if for_size > 0 else self.least * self.most)
        h = sum(r[1] for r in rows) + self.gap * max(0, len(rows) - 1)
        return h, h, -1, -1

    def do_size_allocate(self, width, height, baseline):
        _n, w, rows = self.rows(width)
        y = 0
        for row, h in rows:
            for c, k in enumerate(row):
                box = Gdk.Rectangle()
                box.x, box.y, box.width, box.height = c * (w + self.gap), y, w, h
                k.size_allocate(box, -1)
            y += h + self.gap


def sized(meta, edge, alt):
    """A SizedPicture for one of an ask's pictures (meta: as its host lists it), its longest side edge at most."""
    w, h = meta.get("width") or edge, meta.get("height") or edge
    scale = min(1.0, edge / max(w, h))
    return SizedPicture(round(w * scale), round(h * scale), alt)


def media(meta, picture_widget, name=None):
    """An ask's picture or silent, looping video in the space its picture would take (a video whose host didn't say its
    size: 16:9 till its bytes do, videos.show); name, the picture's in its ask, the large view stepping through each
    once (Lightbox.open)."""
    picture_widget.media_key = name
    if meta.get("mime") == "video/mp4" and not (meta.get("width") and meta.get("height")) and \
            hasattr(picture_widget, "shape"):
        picture_widget.shape = (16, 9)
    return picture_widget


def show_media(widget, data, meta, alt):
    """Play an MP4 without sound, advance a GIF's frames, or show a still picture."""
    if meta.get("mime") == "video/mp4":
        videos.show(widget, data, alt)
        return
    if meta.get("mime") == "image/gif":
        loader = GdkPixbuf.PixbufLoader.new_with_type("gif")
        loader.write(data)
        loader.close()
        animation = loader.get_animation()
        frames = animation.get_iter(None)
        widget.set_paintable(Gdk.Texture.new_for_pixbuf(frames.get_pixbuf()))
        if not animation.is_static_image():
            target = weakref.ref(widget)

            def advance():
                pic = target()
                if pic is None:
                    return False
                frames.advance(None)
                pic.set_paintable(Gdk.Texture.new_for_pixbuf(frames.get_pixbuf()))
                GLib.timeout_add(max(20, frames.get_delay_time()), advance)
                return False
            GLib.timeout_add(max(20, frames.get_delay_time()), advance)
        return
    widget.set_paintable(still_texture(data, widgets.screen_scale(widget if widget.get_realized() else None)))
    imageviews.make_image_interactive(widget, data, name=alt)


def still_texture(data, scale):
    """A still picture's texture, its longest side STILL_EDGE logical pixels at most at this scale, decoded once for
    all that show it (_STILLS): each card, preview, picture button and chat that showed an ask's picture decoded it
    whole again, and a tall phone screenshot whole is 44 MB, so a window held hundreds of MB of the same pictures."""
    edge = round(STILL_EDGE * scale)
    key = (hashlib.blake2b(data, digest_size=16).digest(), edge)
    tex = _STILLS.get(key)
    if tex is not None:
        _STILLS.move_to_end(key)
        return tex
    dims = widgets.image_dims(data)
    tex = Gdk.Texture.new_from_bytes(GLib.Bytes.new(data)) if dims and max(dims) <= edge else \
        widgets.scaled_texture(data, STILL_EDGE, scale)
    _STILLS[key] = tex
    held = sum(t.get_width() * t.get_height() * 4 for t in _STILLS.values())
    while held > STILLS_BYTES and len(_STILLS) > 1:
        _k, gone = _STILLS.popitem(last=False)
        held -= gone.get_width() * gone.get_height() * 4
    return tex


class AskMarkdown(markdownview.MarkdownView):
    """An ask's body: Markdown as a message's, a picture on a line of its own as wide as the text, one alone in a
    table's cell shown there, never a file path; each fetched from the ask's host by its name."""

    def __init__(self, ask, n):
        self.ask, self.n = ask, n
        self.listed = {p["name"]: p for p in ask["versions"][n - 1]["pictures"]}
        super().__init__(ask["versions"][n - 1]["body"])

    def _load(self, name, alt, show):
        if name not in self.listed:
            return
        def got(data):
            if data is None:
                return
            try:
                show(data)
            except GLib.Error:
                pass
        picture(self.ask, self.n, name, got)

    def render_image(self, alt, src):
        meta = self.listed.get(src)
        if meta is None:
            return markdownview.sel_label(GLib.markup_escape_text(alt or ""))
        pic = media(meta, WidePicture(meta.get("width"), meta.get("height"), alt or src), src)

        def show(data):
            show_media(pic, data, meta, alt or src)
        self._load(src, alt, show)
        return pic

    def render(self, b):
        if b[0] != "table":
            return super().render(b)
        rows = b[1]
        scroll = markdownview.markdown_table(rows)
        grid = scroll.grid
        for r, cells in enumerate(rows):
            for c, cell in enumerate(cells):
                m = _IMAGE.match(cell)
                if not m or m.group(2) not in self.listed:
                    continue
                meta = self.listed[m.group(2)]
                holder = Gtk.Box(css_classes=["md-cell"], valign=Gtk.Align.FILL)
                pic = media(meta, sized(meta, 210, m.group(1)), m.group(2))
                pic.set_halign(Gtk.Align.START)
                holder.append(pic)

                def show(data, pic=pic, alt=m.group(1), meta=meta):
                    show_media(pic, data, meta, alt)
                self._load(m.group(2), m.group(1), show)
                old = grid.get_child_at(c, r)
                if old is not None:
                    grid.remove(old)
                grid.attach(holder, c, r, 1, 1)
        return scroll


class Cut(Gtk.Widget):
    """Its child shown down to height at most (open: all of it); cut: told as it changes (on_cut(bool)). text_end(width):
    how far down its text goes, where only text is worth cutting for: all of it shown when that's in height."""

    def __init__(self, child, height, on_cut, text_end=None):
        super().__init__(overflow=Gtk.Overflow.HIDDEN, hexpand=True)
        self.child, self.height, self.open, self.cut, self.on_cut = child, height, False, None, on_cut
        self.text_end = text_end
        child.set_parent(self)

    def do_dispose(self):
        if self.child is not None:
            self.child.unparent()
            self.child = None

    def do_get_request_mode(self):
        return Gtk.SizeRequestMode.HEIGHT_FOR_WIDTH

    def do_measure(self, orientation, for_size):
        mn, nat, _b1, _b2 = self.child.measure(orientation, for_size)
        if orientation == Gtk.Orientation.VERTICAL and not self.open and self.hides_text(for_size):
            return min(mn, self.height), min(nat, self.height), -1, -1
        return mn, nat, -1, -1

    def do_size_allocate(self, width, height, baseline):
        nat = self.child.measure(Gtk.Orientation.VERTICAL, width)[1]
        self.child.allocate(width, max(height, nat), -1, None)
        cut = nat > self.height + 1 and self.hides_text(width)
        if cut != self.cut:
            self.cut = cut
            GLib.idle_add(lambda: (self.on_cut(cut), False)[1])

    def do_snapshot(self, snapshot):
        """Cut: its child faded out over its last FADE px (a mask of the child itself, so it fades into whatever's
        under it, never a band of the card's colour over it: BaudeInternal#357)."""
        w, h = self.get_width(), self.get_height()
        if not self.cut or self.open or h <= FADE:
            self.snapshot_child(self.child, snapshot)
            return
        from gi.repository import Graphene, Gsk
        snapshot.push_mask(Gsk.MaskMode.ALPHA)
        top, bottom = Gdk.RGBA(), Gdk.RGBA()
        top.parse("black")
        bottom.parse("rgba(0,0,0,0)")
        snapshot.append_color(top, Graphene.Rect().init(0, 0, w, h - FADE))
        start, end = Graphene.Point(), Graphene.Point()
        start.x, start.y, end.x, end.y = 0, h - FADE, 0, h
        stops = []
        for offset, color in ((0.0, top), (1.0, bottom)):
            stop = Gsk.ColorStop()
            stop.offset, stop.color = offset, color
            stops.append(stop)
        snapshot.append_linear_gradient(Graphene.Rect().init(0, h - FADE, w, FADE), start, end, stops)
        snapshot.pop()
        self.snapshot_child(self.child, snapshot)
        snapshot.pop()

    def set_open(self, on):
        self.open = on
        self.queue_resize()

    def hides_text(self, width):
        return self.text_end is None or self.text_end(width) > self.height + 1


class Previews(Gtk.Widget):
    """A cut ask's pictures, a taste: PREVIEWS of them at most (PREVIEWS_PORTRAIT if those are all portrait), each
    PREVIEW_TALL tall and as wide as its shape (cropped to PREVIEW_SHAPES), "+n" on the last where there are more;
    a picture button's, its number (numbers) in its corner, as its plain button has it; then its Show more (if any), at
    the row's end. Narrower than all that: the pictures narrowed alike, cropped."""

    GAP = 8

    def __init__(self, ask, n, pictures, show=None, numbers=None):
        super().__init__(hexpand=True)
        portrait = len(pictures) >= PREVIEWS_PORTRAIT and all(
            (m.get("height") or 0) > (m.get("width") or 0) for _n, _a, m in pictures[:PREVIEWS_PORTRAIT])
        shown = pictures[:PREVIEWS_PORTRAIT if portrait else PREVIEWS]
        self.kids, self.widths = [], []
        least, most = PREVIEW_SHAPES
        for i, (name, alt, meta) in enumerate(shown):
            w, h = meta.get("width") or 4, meta.get("height") or 3
            width = round(PREVIEW_TALL * min(most, max(least, w / h)))
            pic = media(meta, Gtk.Picture(can_shrink=True, content_fit=Gtk.ContentFit.COVER, alternative_text=alt), name)
            frame = Gtk.Overlay(child=pic, overflow=Gtk.Overflow.HIDDEN, css_classes=["ask-preview"])
            if name in (numbers or {}):
                badge = number_badge(numbers[name])
                badge.set_halign(Gtk.Align.START)
                badge.set_valign(Gtk.Align.START)
                badge.set_margin_start(5)
                badge.set_margin_top(5)
                badge.set_can_target(False)
                frame.add_overlay(badge)
            if i == len(shown) - 1 and len(pictures) > len(shown):
                frame.add_overlay(Gtk.Label(label=wording.say("git.added", n=len(pictures) - len(shown)),
                                            css_classes=["ask-preview-more"], can_target=False))

            def got(data, pic=pic, meta=meta, alt=alt):
                if data is None:
                    return
                try:
                    show_media(pic, data, meta, alt)
                except GLib.Error:
                    pass
            picture(ask, n, name, got)
            self.add(frame, width)
        show = show or Gtk.Box()  # (none: the pictures alone, "+n" saying there's more)
        show.set_valign(Gtk.Align.CENTER)
        self.add(show, None)

    def add(self, child, width):
        child.set_parent(self)
        self.kids.append(child)
        self.widths.append(width)

    def do_dispose(self):
        for k in self.kids:
            k.unparent()
        self.kids = []

    def do_measure(self, orientation, for_size):
        show = self.kids[-1].measure(orientation, -1)
        if orientation == Gtk.Orientation.VERTICAL:
            return max(PREVIEW_TALL, show[0]), max(PREVIEW_TALL, show[1]), -1, -1
        pics = sum(self.widths[:-1]) + self.GAP * (len(self.kids) - 1)
        return show[0] + self.GAP * (len(self.kids) - 1), show[1] + pics, -1, -1

    def do_size_allocate(self, width, height, baseline):
        show = self.kids[-1].measure(Gtk.Orientation.HORIZONTAL, -1)[1]
        room = width - show - self.GAP * (len(self.kids) - 1)
        wanted = sum(self.widths[:-1]) or 1
        scale = min(1.0, max(0, room) / wanted)
        x = 0
        for k, w in zip(self.kids, self.widths):
            box = Gdk.Rectangle()
            if w is None:
                tall = k.measure(Gtk.Orientation.VERTICAL, show)[1]
                box.x, box.y, box.width, box.height = x, (height - tall) // 2, show, tall
            else:
                box.x, box.y, box.width, box.height = x, 0, max(1, int(w * scale)), PREVIEW_TALL
            k.size_allocate(box, -1)
            x += box.width + self.GAP


def forward_popover(ask, request, done=None):
    """Forward…'s popover (BaudeInternal#436): every Bot in the mesh (its picture, its name, its host after it,
    narrowed as it's searched, as the Inbox's filters are, not under headings), a message to go with it, Forward. A Bot
    on the ask's host is sent it by that host; one on another, by this head: its host told the ask's sent to it (what
    to tell it, its answer), then that Bot's chat sent it (input). request(msg, then): the ask's host's."""
    import uuid
    from sessionlist import remote_name
    pop = pickers.Palette(wording.say("inbox.search_bots"), lambda row: row.words, lambda _row: forward(),
                          max_content_height=320)
    box, lst = pop.box, pop.list
    box.set_size_request(320, -1)
    bots = sorted((s for s in network().sessions() if s.get("bot") and not s.get("archived")),
                  key=lambda s: (chat_name(s) or "").lower())
    for s in bots:
        r, name = s["server"], chat_name(s) or wording.say("sidebar.bot")
        row = Gtk.ListBoxRow()
        line = Gtk.Box(spacing=8, margin_top=4, margin_bottom=4, margin_start=4, margin_end=8)
        line.append(avatar(remote_info(s), name, size=24))
        line.append(Gtk.Label(label=name, xalign=0, hexpand=True))
        line.append(Gtk.Label(label=remote_name(r), css_classes=["dim-label", "caption"]))
        row.set_child(line)
        row.s, row.words = s, f"{name} {remote_name(r)}".lower()
        lst.append(row)
    note = Gtk.Entry(placeholder_text=wording.say("inbox.forward_note_hint"))
    box.append(note)
    go = Gtk.Button(label=wording.say("browser.forward"), css_classes=["suggested-action"], sensitive=False,
                    halign=Gtk.Align.END)
    lst.connect("row-selected", lambda _l, row: go.set_sensitive(row is not None))
    box.append(go)

    def forward(*_):
        row = lst.get_selected_row()
        if row is None:
            return
        s, here, win = row.s, ask["server"], pop.get_root()  # (its window: said there, after it's gone)
        msg = {"op": "inbox_route", "ask": ask["id"], "bot": s["id"], **({"note": t} if (t := note.get_text().strip()) else {})}
        if s["server"] is not here:  # (another host's Bot: delivered there by this head)
            msg |= {"bot_host": (s["server"].info or {}).get("id") or s["server"].key, "bot_name": chat_name(s) or ""}

        def sent(reply):
            if reply.get("deliver"):  # (told there: refused or gone, said, to forward it again)
                name, where = chat_name(s) or wording.say("sidebar.bot"), remote_name(s["server"])
                s["server"].request({"op": "input", "session": s["id"], "msg": {
                    "type": "user", "uuid": str(uuid.uuid4()),
                    "message": {"role": "user", "content": reply["deliver"]}}},
                    lambda r: r.get("op") == "error" and win is not None and toast(win, wording.say(
                        "inbox.forward_failed", bot=name, host=where, why=r.get("error") or "")))
            if done is not None:
                done(reply)
        pop.popdown()
        request(msg, sent)
    go.connect("clicked", forward)
    return pop


class AskView(Gtk.Box):
    """One ask: from line and ⋯, its body (cut: in the Inbox's list, a few lines down with Show more), its form, a
    model's answer, its buttons and Route to…. update(ask) shows it as its host says it now, what's typed in its form
    kept."""

    def __init__(self, win, ask, cut=False):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=12)
        css()
        self.win, self.ask, self.cutting = win, ask, cut
        self.opened = False  # (cut, Show more pressed: all of it shown)
        self.shown_n = len(ask["versions"])  # (the version shown: History picks another)
        self.fields, self.drawn = {}, None
        self.no_sender = False  # (shown in the chat that asked: who it's from not said, #397)
        top = self.top = Gtk.Box(spacing=8)
        self.face = Gtk.Box()
        top.append(self.face)
        self.from_line = Gtk.Label(xalign=0, hexpand=True, valign=Gtk.Align.CENTER, ellipsize=Pango.EllipsizeMode.END)
        self.from_line.add_css_class("sender-from")
        self.from_line.connect("activate-link", lambda *_: self.open_asker() or True)  # (#365)
        top.append(self.from_line)
        self.state = Gtk.Label(valign=Gtk.Align.CENTER, css_classes=["dim-label", "caption"], visible=False)
        top.append(self.state)
        self.more = Gtk.MenuButton(icon_name="view-more-symbolic", css_classes=["flat"], valign=Gtk.Align.CENTER,
                                   tooltip_text=wording.say("inbox.more"))
        top.append(self.more)
        self.append(top)
        self.body_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6)
        self.append(self.body_box)
        self.comments_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8)
        self.append(self.comments_box)
        self.form_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        self.append(self.form_box)
        self.proposal = Gtk.Box(spacing=10, visible=False, css_classes=["ask-proposal"])
        self.append(self.proposal)
        self.pictures_row = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, visible=False)
        self.append(self.pictures_row)
        self.buttons_row = Gtk.Box(spacing=12)
        self.append(self.buttons_row)
        self.image_group = True  # (the large view steps through this ask's pictures: Lightbox.open)
        actions = Gio.SimpleActionGroup()
        pick = Gio.SimpleAction.new_stateful("version", GLib.VariantType.new("s"), GLib.Variant.new_string(""))
        pick.connect("change-state", lambda a, v: self.show_version(int(v.get_string())))
        actions.add_action(pick)
        remove = Gio.SimpleAction.new("remove", None)
        remove.connect("activate", lambda *_: self.request({"op": "inbox_remove", "ask": self.ask["id"]}))
        actions.add_action(remove)
        self.insert_action_group("ask", actions)
        self.actions = actions
        self.version_action = pick
        self.draw()

    # ---- drawn
    def gone(self):
        return self.ask.get("status") == "stopped"

    def live(self):
        """Can it be answered here now: waiting, its latest version shown, its host there."""
        return self.ask.get("status") == "waiting" and self.shown_n == len(self.ask["versions"]) and \
            self.ask["server"].state == "alive"

    def draw(self):
        ask = self.ask
        info = bot_info(ask)
        key = (len(ask["versions"]), self.shown_n, ask.get("status"))
        child = self.face.get_first_child()
        alive = ask["server"].state == "alive"
        if child is not None and alive and getattr(self, "face_alive", True) is False:  # (its host back: its picture
            self.face.remove(child)  # asked for again, one asked for while it was gone never having come: #376)
            child = None
        if child is None and (ask.get("run") or ask.get("bot")):  # (a Bot's picture; a chat that isn't one, none)
            self.face.append(avatar(info, ask.get("bot")))
        self.face_alive = alive
        self.face.set_visible(self.face.get_first_child() is not None and not self.no_sender)
        self.from_line.set_visible(not self.no_sender)
        self.from_line.set_markup(f'<a href="asker">{GLib.markup_escape_text(from_line(ask))}</a>'
                                  if ask.get("session") else GLib.markup_escape_text(from_line(ask)))
        state = wording.say("inbox.not_answered" if ask.get("run") else "inbox.chat_stopped") if self.gone() else \
            wording.say("inbox.sent_to", bot=ask["sent_to_name"]) if ask.get("sent_to_name") else ""
        self.state.set_label(state)
        self.state.set_visible(bool(state))
        self.menu()
        if self.no_sender:  # (in its chat: ⋮'s on its own page, opened by its title)
            self.more.set_visible(False)
        self.top.set_visible(not self.no_sender or self.state.get_visible())
        if key != self.drawn:
            kept = self.values()
            self.drawn = key
            self.draw_body()
            self.draw_form(kept)
            self.draw_buttons()
        self.draw_proposal()
        self.draw_comments()
        for w in (self.form_box, self.buttons_row, self.route, getattr(self, "dismiss_btn", self.route),
                  *self.button_widgets, *self.twins.values()):  # (its pictures still open)
            w.set_sensitive(self.live())

    def _pending_row(self, ask, cid):
        row = Gtk.Box(spacing=8)
        row.append(Gtk.Label(label=wording.say("inbox.comment_pending"), css_classes=["dim-label", "caption"]))
        send = Gtk.Button(label=wording.say("inbox.send_comment_now"), css_classes=["flat"],
                          sensitive=ask["server"].state == "alive")

        def clicked(btn):
            btn.set_sensitive(False)
            self.request({"op": "inbox_send_now", "ask": ask["id"], "comment": cid},
                         on_error=lambda: btn.set_sensitive(ask["server"].state == "alive"))

        send.connect("clicked", clicked)
        row.append(send)
        return row

    def draw_comments(self):
        """The person's words beneath the ask, with an action while its model has yet to take them."""
        box = self.comments_box
        while (child := box.get_first_child()) is not None:
            box.remove(child)
        since = self.ask["versions"][-1].get("at") or 0  # (what you wrote to this version: the rest's in its thread)
        for comment in [c for c in self.ask.get("comments") or [] if (c.get("at") or 0) >= since]:
            bubble = comment_item(comment, spacing=4)
            if comment.get("pending") and not comment.get("by"):
                bubble.append(self._pending_row(self.ask, comment["id"]))
            box.append(bubble)

    def menu(self):
        menu, hist = Gio.Menu(), Gio.Menu()
        for n in range(len(self.ask["versions"]), 0, -1):
            v = self.ask["versions"][n - 1]
            item = Gio.MenuItem.new(wording.say("inbox.version_at", n=str(n), when=clock_when(v["at"])), None)
            item.set_action_and_target_value("ask.version", GLib.Variant.new_string(str(n)))
            hist.append_item(item)
        if not getattr(self, "threaded", False):  # (an ask's own tab: its versions a thread above or below it)
            menu.append_section(wording.say("inbox.history"), hist)
        if self.gone():
            menu.append(wording.say("common.remove"), "ask.remove")
        self.version_action.set_state(GLib.Variant.new_string(str(self.shown_n)))
        self.more.set_menu_model(menu)
        self.more.set_visible(menu.get_n_items() > 0)  # (nothing in it: not there)

    def draw_body(self):
        while (c := self.body_box.get_first_child()) is not None:
            self.body_box.remove(c)
            discard(c)
        v = self.ask["versions"][self.shown_n - 1]
        from baudelib.inbox import under_title
        text = under_title(v) if self.cutting else v["body"]  # (a card's: its title not said twice)
        if self.gone() and text == v["body"]:  # (its first heading, struck through)
            text = re.sub(r"^(#{1,6})\s+(.+)$", lambda m: f"{m.group(1)} ~~{m.group(2).strip()}~~", text, count=1,
                          flags=re.M)
        self.previews = previewed(v) if self.cutting else []
        tasting = bool(self.previews) and not self.opened  # (cut, with pictures: its text, then a taste of them)
        if tasting:
            text = without_pictures(text, {p["name"] for p in v["pictures"]})
        md = AskMarkdown({**self.ask, "versions": [*self.ask["versions"][:self.shown_n - 1], {**v, "body": text}]},
                         self.shown_n)
        md.add_css_class("zoomable")
        if self.gone():
            md.add_css_class("ask-gone")
        self.md = md
        if not self.cutting:
            self.body_box.append(md)
            return
        show = Gtk.Button(label=wording.say("git.show_more"), css_classes=["flat"], halign=Gtk.Align.START,
                          visible=False)

        def cut_changed(cut):
            show.set_visible(cut or clip.open or bool(self.previews))
            clip.queue_draw()  # (its fade: Cut's own, as it's cut or not)
        clip = Cut(md, CUT, cut_changed)
        clip.set_open(self.opened)
        if self.previews:  # (Show more, or less: the whole ask, its pictures where they are, or the taste again)
            show.set_visible(True)
            show.set_label(wording.say("inbox.show_less" if self.opened else "git.show_more"))
            show.connect("clicked", lambda *_: self.set_opened(not self.opened))
            self.body_box.append(clip)
            self.body_box.append(Previews(self.ask, self.shown_n, self.previews, show, numbered(v)) if tasting else show)
            return

        def toggle(*_):
            clip.set_open(not clip.open)
            show.set_label(wording.say("inbox.show_less" if clip.open else "git.show_more"))
        show.connect("clicked", toggle)
        self.body_box.append(clip)
        self.body_box.append(show)

    def tasting(self):
        """Cut, with pictures, Show more not pressed: its pictures a row of previews, its picture buttons plain."""
        return bool(getattr(self, "previews", None)) and not self.opened

    def set_opened(self, on):
        self.opened = on
        self.draw_body()
        self.show_pictures()

    def show_pictures(self):
        """Its picture buttons as they are (tasting: their pictures out, each a plain button with the rest)."""
        tasting = self.tasting()
        self.pictures_row.set_visible(self.pictures_row.get_first_child() is not None and not tasting)
        for b in self.twins.values():
            b.set_visible(tasting)

    def draw_form(self, kept):
        while (c := self.form_box.get_first_child()) is not None:
            self.form_box.remove(c)
            discard(c)
        form = self.ask["versions"][self.shown_n - 1]["form"]
        self.fields = {f["name"]: widgets.field_row(f, wide_text=True) for f in form}
        if not form:
            self.form_box.set_visible(False)
            return
        group = Adw.PreferencesGroup()
        for name, (row, _read, write, _valid, _entry) in self.fields.items():
            group.add(row)
            if name in kept:
                write(kept[name])
        self.form_box.append(group)
        self.form_box.set_visible(True)

    def draw_buttons(self):
        for row in (self.pictures_row, self.buttons_row):
            while (c := row.get_first_child()) is not None:
                row.remove(c)
                discard(c)
        v = self.ask["versions"][self.shown_n - 1]
        grid = PictureGrid(PICTURE_BUTTON, PICTURE_ROW, 12)
        wrap = Adw.WrapBox(child_spacing=8, line_spacing=8, hexpand=True)
        self.button_widgets = [None] * len(v["buttons"])
        self.twins = {}  # (a picture button's plain twin, shown in its place while the ask's tasting: i: button)
        for i, b in enumerate(v["buttons"]):
            made = []
            if b.get("picture"):
                unit, btn = self.picture_button(b, self.shown_n)
                grid.append(unit)
                made.append(btn)
                if self.cutting:
                    inside = Gtk.Box(spacing=8)
                    inside.append(number_badge(numbered(v)[b["picture"]]))
                    inside.append(Gtk.Label(label=b["label"]))
                    twin = self.twins[i] = Gtk.Button(child=inside, valign=Gtk.Align.START, visible=False)
                    wrap.append(twin)
                    made.append(twin)
            else:
                btn = Gtk.Button(label=b["label"], valign=Gtk.Align.START)
                wrap.append(btn)
                made.append(btn)
            style = b.get("style") or "secondary"
            for w in made:
                if style == "primary":
                    w.add_css_class("suggested-action")
                elif style in COLOURS:
                    w.add_css_class(f"ask-{style}")
                w.connect("clicked", lambda _b, i=i: self.press(i))
            self.button_widgets[i] = btn
        if grid.kids:
            self.pictures_row.append(grid)
        self.show_pictures()
        self.buttons_row.append(wrap)
        route = Gtk.MenuButton(label=wording.say("inbox.forward_menu"), css_classes=["flat"], valign=Gtk.Align.START,
                               tooltip_text=wording.say("inbox.forward_tip"), always_show_arrow=True)
        route.set_create_popup_func(lambda m: m.set_popover(forward_popover(self.ask, self.request)))
        self.route = route  # (Forward…, in place of Route to…: #436)
        def dismissed(quiet):
            self.request({"op": "inbox_dismiss", "ask": self.ask["id"], **({"quiet": True} if quiet else {})},
                         lambda r: r.get("op") != "error" and self.concluded is not None and self.concluded())
        quietly = Gio.Menu()
        quietly.append(wording.say("inbox.dismiss_quietly"), "ask.dismiss-quietly")
        dismiss = Adw.SplitButton(label=wording.say("code_apart.dismiss"), menu_model=quietly, css_classes=["flat", "ask-dismiss"],
                                  valign=Gtk.Align.START, tooltip_text=wording.say("inbox.dismiss_tip"))
        dismiss.connect("clicked", lambda *_: dismissed(False))
        hush = Gio.SimpleAction.new("dismiss-quietly", None)  # (its asker never told: #dismiss-quietly)
        hush.connect("activate", lambda *_: dismissed(True))
        self.actions.add_action(hush)
        self.dismiss_btn = dismiss  # (unanswered, out of the top: its asker told it may raise it again)
        self.buttons_row.append(dismiss)
        self.buttons_row.append(route)

    def picture_button(self, b, n):
        """A picture button: its picture, which a click opens large, over a button with its label, which presses it.
        (the whole, and that button)"""
        meta = next((p for p in self.ask["versions"][n - 1]["pictures"] if p["name"] == b["picture"]), {})
        pic = media(meta, PicturePart(meta.get("width") or 4, meta.get("height") or 3, b["label"]), b["picture"])
        frame = Gtk.Overlay(child=pic, overflow=Gtk.Overflow.HIDDEN, css_classes=["ask-picture-frame"])

        def got(data):
            if data is None:
                return
            try:
                show_media(pic, data, meta, b["label"])
            except GLib.Error:
                return
        picture(self.ask, n, b["picture"], got)
        label = Gtk.Label(label=b["label"], wrap=True, justify=Gtk.Justification.CENTER,
                          wrap_mode=Pango.WrapMode.WORD_CHAR)
        btn = Gtk.Button(child=label, css_classes=["picture-press"])
        unit = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=6, valign=Gtk.Align.START)
        unit.append(frame)
        unit.append(btn)
        return unit, btn

    def draw_proposal(self):
        box = self.proposal
        while (c := box.get_first_child()) is not None:
            box.remove(c)
        for b in (*getattr(self, "button_widgets", ()), *getattr(self, "twins", {}).values()):
            b.remove_css_class("ask-suggested")
        p = self.ask.get("proposal")
        if not p or not self.live():
            box.set_visible(False)
            return
        box.set_visible(True)
        name = p.get("name") or p.get("model") or ""
        if p["status"] == "answering":
            box.append(Spinner(width_request=16, height_request=16, valign=Gtk.Align.CENTER))
            box.append(Gtk.Label(label=wording.say("inbox.model_answering", model=name), xalign=0, hexpand=True))
            return
        text = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2, hexpand=True)
        if p["status"] == "failed":
            text.append(Gtk.Label(label=wording.say("inbox.model_failed", model=name, why=p.get("text") or ""),
                                  xalign=0, wrap=True))
        else:
            labels = [b["label"] for b in latest(self.ask)["buttons"]]
            button = labels[p["button"]] if isinstance(p.get("button"), int) and p["button"] < len(labels) else ""
            head = Gtk.Label(label=wording.say("inbox.model_would_press", model=name, button=button), xalign=0,
                             wrap=True, css_classes=["heading"])
            text.append(head)
            if p.get("text"):
                text.append(Gtk.Label(label=p["text"], xalign=0, wrap=True))
            if isinstance(p.get("button"), int) and p["button"] < len(self.button_widgets):
                self.button_widgets[p["button"]].add_css_class("ask-suggested")
                if p["button"] in self.twins:
                    self.twins[p["button"]].add_css_class("ask-suggested")
            key = (p.get("model"), p.get("button"), repr(p.get("values")))
            if getattr(self, "filled_from", None) != key:  # (filled once: what's typed after it, kept)
                self.filled_from = key
                self.fill(p.get("values") or {})
        box.append(text)
        dismiss = Gtk.Button(label=wording.say("code_apart.dismiss"), css_classes=["flat"], valign=Gtk.Align.START)
        dismiss.connect("clicked", lambda *_: self.request({"op": "inbox_route", "ask": self.ask["id"]}))
        box.append(dismiss)

    def show_version(self, n):
        if 1 <= n <= len(self.ask["versions"]) and n != self.shown_n:
            self.shown_n = n
            self.draw()

    def update(self, ask):
        """The ask as its host says it now: a new version shown (if the latest was), its state, a model's answer."""
        was = len(self.ask["versions"])
        self.ask = ask
        if self.shown_n == was:
            self.shown_n = len(ask["versions"])
        self.draw()

    # ---- the form
    def values(self):
        return {name: f[1]() for name, f in self.fields.items()}

    def fill(self, values):
        """values written into the form (a model's answer, Meta's fill_ask): what didn't fit, {name: why}."""
        wrong = {}
        form = {f["name"]: f for f in self.ask["versions"][self.shown_n - 1]["form"]}
        for name, value in (values or {}).items():
            if name not in self.fields:
                wrong[name] = "not one of the form's fields"
                continue
            f = form[name]
            if f["type"] == "choice" and value not in (f.get("choices") or ()):
                wrong[name] = "one of " + ", ".join(f.get("choices") or ())
                continue
            self.fields[name][2](value)
        return wrong

    # ---- done
    def request(self, msg, done=None, on_error=None):
        r = self.ask["server"]

        def got(reply):
            if reply.get("op") == "error":
                toast(self, reply.get("error") or "")
                if on_error is not None:
                    on_error()
            elif done is not None:
                done(reply)
        r.request(msg, got)

    def open_asker(self):
        """Its From line clicked: the chat that asked (a task's: its Bot's) opened, as the sidebar opens it."""
        r, sid = self.ask["server"], self.ask.get("session")
        listed = r.sessions.get(sid) if sid else None
        if listed is None:
            return
        self.win.show_chat()
        if sid != self.win.session_id:
            self.win.open_remote_soon(remote_info({**listed, "server": r}))

    concluded = None  # (what's done once a button's press is taken: an ask's tab closed, AskPage)

    def press(self, i):
        if not self.live():
            return
        self.request({"op": "inbox_press", "ask": self.ask["id"], "button": i, "values": self.values(),
                      "version": self.ask["versions"][self.shown_n - 1].get("n")},
                     lambda _reply: self.concluded is not None and self.concluded())


class AskCard(Gtk.Box):
    """An ask in the Inbox's list: its title, when and the waiting dot (a stopped one: struck through, and Not
    answered — the task stopped), then the ask itself, cut a few lines down."""

    def __init__(self, win, ask, opened, reply=None):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=10, css_classes=["card", "ask-card"])
        from sessionsidebar import StatusDot
        self.win, self.ask = win, ask
        head = Gtk.Box(spacing=8)
        self.title_label = pickers.FadeLabel(xalign=0, css_classes=["heading"], hexpand=True)
        self.title_label.set_cursor_from_name("pointer")
        click = Gtk.GestureClick()
        click.connect("released", lambda *_: opened(self.ask))
        self.title_label.add_controller(click)
        self.title = self.title_label
        head.append(self.title_label)
        self.at = Gtk.Label(css_classes=["dim-label", "caption"], valign=Gtk.Align.CENTER)
        head.append(self.at)
        self.dot = StatusDot("waiting")
        head.append(self.dot)
        if reply is not None:  # (in its chat: answered in words from the chat's own box, BaudeInternal#499)
            go = Gtk.Button(css_classes=["flat", "ask-reply"], valign=Gtk.Align.CENTER,
                            tooltip_text=wording.say("inbox.reply_tip"))
            inner = Gtk.Box(spacing=5)
            inner.append(Gtk.Image.new_from_icon_name("mail-reply-sender-symbolic"))
            inner.append(Gtk.Label(label=wording.say("inbox.reply")))
            go.set_child(inner)
            go.connect("clicked", lambda *_: reply(self.ask))
            head.append(go)
        self.append(head)
        self.view = AskView(win, ask, cut=True)
        self.append(self.view)
        self.summary = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, visible=False, margin_top=4)  # (answered: what was said,
        self.append(self.summary)                                                   # not the ask: done_summary)
        touch = Gtk.GestureClick(propagation_phase=Gtk.PropagationPhase.CAPTURE)
        touch.connect("pressed", lambda *_: setattr(win, "inbox_selected", (self.ask["server"].key, self.ask["id"])))
        self.add_controller(touch)
        self.update(ask)

    query = ""  # (the Inbox's search: shaded in the title, #471)

    def draw_title(self, query=None):
        """Its title (a stopped one's struck through), what the Inbox's searched for shaded in it as the sidebar's
        search shades it (BaudeInternal#471)."""
        import chatfind
        if query is not None:
            self.query = query
        ask = self.ask
        title = title_of(latest(ask)) or asker(ask)
        if ask.get("status") == "stopped":
            self.title_label.set_markup(f"<s>{GLib.markup_escape_text(title)}</s>")
        else:
            self.title_label.set_attributes(None)
            self.title_label.set_label(title)
        self.title.set_tooltip_text(title)
        chatfind.shade_found(self.title_label, self.query)

    def update(self, ask):
        self.ask = ask
        gone = ask.get("status") == "stopped"
        self.draw_title()
        self.at.set_label(clock_when(ask["at"]))
        self.at.set_visible(not gone)
        done = ask.get("status") in ("answered", "withdrawn")
        if done:
            self.done_summary(ask)
        self.summary.set_visible(done)
        self.view.set_visible(not done)
        self.dot.set_visible(False)  # (in the Inbox, every ask's there for you: no dot saying so, #379)
        (self.add_css_class if gone else self.remove_css_class)("ask-gone-card")
        self.title_label.set_opacity(0.55 if gone else 1.0)
        self.view.update(ask)


    def done_summary(self, ask):
        """An answered ask's last word, not the ask: what was said (written, or the button pressed) as a bubble, Queued
        with Send now while its asker's yet to take it; else Dismissed (without telling), or Withdrawn; a taste of its
        pictures over it ("+n" for the rest: no Show more, its title opens it)."""
        box = self.summary
        box.set_spacing(10)
        while (child := box.get_first_child()) is not None:
            box.remove(child)
        shown = previewed(latest(ask))
        if shown:
            box.append(Previews(ask, len(ask["versions"]), shown, numbers=numbered(latest(ask))))
        self.said(ask)

    def said(self, ask):
        box = self.summary
        a = ask.get("answer") or {}
        queued = next((c for c in reversed(ask.get("comments") or []) if c.get("pending")), None)
        said = (queued or {}).get("text") or a.get("text") or (a.get("label") if (a.get("button") or 0) >= 0 else None)
        if ask.get("status") == "withdrawn" or not said:
            box.append(Gtk.Label(xalign=0, wrap=True, css_classes=["dim-label"], label=wording.say(
                "inbox.withdrawn" if ask.get("status") == "withdrawn" else
                "inbox.dismissed_quietly" if a.get("quiet") else "inbox.dismissed")))
            return
        bubble = markdownview.message_bubble(said, "ask-comment", spacing=4)
        if queued is not None:
            bubble.append(self.view._pending_row(ask, queued["id"]))
        box.append(bubble)


GALLERY_TILE, GALLERY_ROW, GALLERY_GAP = 240, 4, 14  # (a gallery's picture at least this wide, this many to a row
# at most, this far apart)


def gallery_pictures(ask):
    """Every picture of an ask's latest version, (name, alt, meta): the ones its body and picture buttons show, in
    their order, then the rest it lists."""
    v = latest(ask)
    out = previewed(v)
    seen = {name for name, _alt, _meta in out}
    for p in v.get("pictures") or []:
        if p.get("name") and p["name"] not in seen:
            seen.add(p["name"])
            out.append((p["name"], p["name"], p))
    return out


class GalleryTile(Gtk.Box):
    """One of an ask's pictures in the Inbox's gallery: cropped to a fixed shape, its ask's title under it (bold, one
    line), then who asked and when, dim. The picture opens large; the words open the ask."""

    def __init__(self, ask, name, alt, meta, opened, query):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        pic = WidePicture(16, 10, alt)
        pic.set_content_fit(Gtk.ContentFit.COVER)
        pic.set_halign(Gtk.Align.FILL)
        pic.remove_css_class("ask-picture")
        media(meta, pic, (ask["server"].key, ask["id"], name))  # (one ask's picture.png isn't another's, Lightbox.open)
        frame = Gtk.Overlay(child=pic, overflow=Gtk.Overflow.HIDDEN, css_classes=["ask-preview"], margin_bottom=4)
        self.append(frame)
        n = len(ask["versions"])

        def got(data):
            if data is None or self.gone:
                return
            try:
                show_media(pic, data, meta, alt)
            except GLib.Error:
                pass
            pic.shape = (16, 10)  # (a video's own size taken back: every tile the same shape)
            pic.queue_resize()
        self.gone = False  # (drawn again since: its picture not shown, Gallery.fill)
        picture(ask, n, name, got)
        words = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2)
        title = Gtk.Label(label=title_of(latest(ask)) or asker(ask), xalign=0, ellipsize=Pango.EllipsizeMode.END,
                          css_classes=["heading"])
        title.set_tooltip_text(title.get_label())
        import chatfind
        chatfind.shade_found(title, query)
        words.append(title)
        words.append(Gtk.Label(label=f"{asker(ask)} · {clock_when(ask['at'])}", xalign=0, ellipsize=Pango.EllipsizeMode.END,
                               css_classes=["dim-label", "caption"]))
        click = Gtk.GestureClick()
        click.connect("released", lambda *_: opened(ask))
        words.add_controller(click)
        words.set_cursor_from_name("pointer")
        self.append(words)


class Gallery(Gtk.Box):
    """The Inbox's Pictures (BaudeInternal#491): every picture in the asks shown (the search and filters apply), newest
    first, under a heading for each day as the sidebar's (Today, Yesterday, Oct 20, Older), as many to a row as fit."""

    def __init__(self, opened):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=10, visible=False)
        self.image_group = True  # (the large view steps through the gallery's pictures, not the chat's: Lightbox.open)
        self.opened, self.drawn = opened, None
        self.empty = Gtk.Label(label=wording.say("inbox.no_pictures"), css_classes=["dim-label"], vexpand=True,
                               valign=Gtk.Align.CENTER, margin_top=80)

    def fill(self, asks, query):
        """Drawn again only as what it shows changes (its pictures are fetched once and kept: _PICTURES)."""
        now = time.time()
        shown = [(a, name, alt, meta) for a in asks for name, alt, meta in gallery_pictures(a)]
        key = (query, tuple((a["server"].key, a["id"], len(a["versions"]), name, title_of(latest(a)), asker(a),
                             date_group(a["at"], now)) for a, name, _alt, _meta in shown))
        if key == self.drawn:
            return
        self.drawn = key
        for tile in walk(self):
            if isinstance(tile, GalleryTile):
                tile.gone = True
        while (child := self.get_first_child()) is not None:
            self.remove(child)
        if not shown:
            self.empty.set_label(wording.say("inbox.no_pictures") if not query else wording.say("find.no_matches"))
            self.append(self.empty)
            return
        grid, day = None, None
        for a, name, alt, meta in shown:
            k, label = date_group(a["at"], now)
            if k != day:
                day = k
                self.append(Gtk.Label(label=label, xalign=0, css_classes=["heading"],
                                      margin_top=0 if grid is None else 14))
                grid = PictureGrid(GALLERY_TILE, GALLERY_ROW, GALLERY_GAP)
                self.append(grid)
            grid.append(GalleryTile(a, name, alt, meta, self.opened, query))


class InboxPage(Gtk.ScrolledWindow):
    """The Inbox, in a tab of the main area: every host's asks, newest first (AskCard), then Pending requests (chats
    waiting on a permission) and Running (chats at a turn), as the sidebar draws their rows. refresh() as the network
    changes: cards kept (what's typed in them too), added and dropped."""

    def __init__(self, win):
        super().__init__(vexpand=True, hexpand=True, hscrollbar_policy=Gtk.PolicyType.NEVER)
        self.add_css_class("inbox-page")  # (the Inbox itself, for a theme's CSS)
        css()
        self.win, self.cards = win, {}
        self.col = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=14, margin_top=18, margin_bottom=18,
                           margin_start=28, margin_end=28)
        # (at its top left: words to find, which Bots', which hosts': its asks, Pending and Running alike, the words
        # shaded where they're found, as the sidebar's search shades them, BaudeInternal#471)
        bar = Gtk.Box(spacing=6)
        self.search = Gtk.SearchEntry(placeholder_text=wording.say("inbox.search"), width_chars=26)
        self.search.connect("search-changed", lambda *_: self.refilter())
        bar.append(self.search)
        same = Gtk.SizeGroup(mode=Gtk.SizeGroupMode.VERTICAL)  # (the filters as tall as the search box)
        same.add_widget(self.search)
        self.variant = variant()  # (BAUDE_INBOX_BOTS: a mock of BaudeInternal#569's, or "" as it is)
        self.bot_heads = {}
        for f in (self.bots_filter(), self.running_hosts()) if self.variant in ("", "a") else (self.running_hosts(),):
            same.add_widget(f)
            bar.append(f)
        bar.append(Gtk.Box(hexpand=True))
        # (at its top right, Asks · Pictures: its asks, or every picture in them by day, BaudeInternal#491)
        self.pictures_on = load_settings().get("inbox_view") == "pictures"
        views = Gtk.Box(css_classes=["linked"], valign=Gtk.Align.CENTER)
        self.view_asks = Gtk.ToggleButton(label=wording.say("inbox.view_asks"), active=not self.pictures_on)
        self.view_pictures = Gtk.ToggleButton(label=wording.say("inbox.view_pictures"), active=self.pictures_on,
                                              group=self.view_asks)
        for b in (self.view_asks, self.view_pictures):
            same.add_widget(b)
            views.append(b)
        self.view_pictures.connect("toggled", lambda b: self.show_pictures(b.get_active()))
        bar.append(views)
        self.col.append(bar)
        self.gallery = Gallery(self.open_ask)
        self.col.append(self.gallery)
        self.asks_view = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=14)  # (all that's below: Asks')
        self.col.append(self.asks_view)
        self.asks_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=14)  # (what waits on you: no heading)
        self.asks_view.append(self.asks_box)
        self.pending_label = Gtk.Box(css_classes=["session-sidebar"], visible=False)  # (Queued: headed as the rest)
        self.pending_label.append(Gtk.Label(label=wording.say("inbox.comment_pending"), xalign=0,
                                            css_classes=["sidebar-folder"], margin_start=HEAD_INSET))
        self.asks_view.append(self.pending_label)
        self.pending_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=14)  # (answered, not yet taken)
        self.asks_view.append(self.pending_box)
        self.dismissed_open = bool(load_settings().get("inbox_dismissed_open"))  # (folded till opened, and kept)
        self.dismissed_label = markdownview.group_header(wording.say("inbox.dismissed"), not self.dismissed_open,
                                                         self.toggle_dismissed)
        self.dismissed_label.set_margin_start(HEAD_INSET)
        self.dismissed_label.set_visible(False)
        self.dismissed_label.add_css_class("session-sidebar")  # (the sidebar's header look: its small faint name)
        self.asks_view.append(self.dismissed_label)
        self.dismissed_box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10,  # (answered lately: there to
                                     css_classes=["session-sidebar"], visible=False)    # read again, a day's heading
        self.asks_view.append(self.dismissed_box)                                             # over each day's)
        self.day_heads = {}  # (a day's key, sessionlist.date_group's: its heading)
        self.others = pickers.TreeList(selection_mode=Gtk.SelectionMode.NONE, css_classes=["navigation-sidebar"])
        self.others.connect("row-activated", lambda _l, row: getattr(row, "info", None) and
                            self.open_chat(row.info, tasks=getattr(row, "tasks", False)))
        others = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, css_classes=["session-sidebar"])
        others.append(self.others)
        self.asks_view.append(others)
        self.empty = Gtk.Label(label=wording.say("inbox.nothing"), css_classes=["dim-label"], vexpand=True,
                               valign=Gtk.Align.CENTER, margin_top=80)
        self.asks_view.append(self.empty)
        # (a selection across its cards' lines and paragraphs, as the chat's: chatfind.ChatSelection, its shading in an
        # overlay over the list, BaudeInternal#496)
        shaded = Gtk.Overlay(child=clamped(self.col), hexpand=True)
        if self.variant == "c":  # (C: a rail of the Bots with something here at the Inbox's left, as Discord's servers)
            self.rail = BotRail(self.refilter)
            row = Gtk.Box()
            row.append(self.rail)
            row.append(Gtk.Separator(orientation=Gtk.Orientation.VERTICAL))
            row.append(shaded)
            self.set_child(row)
        else:
            self.set_child(shaded)
        import chatfind
        self.text_selection = chatfind.ChatSelection(self.col, self, shaded)
        self.others_key = None
        self.refresh()

    def show_pictures(self, on):
        """Asks or Pictures (BaudeInternal#491), kept for next time."""
        if on == self.pictures_on:
            return
        self.pictures_on = on
        save_settings(inbox_view="pictures" if on else "asks")
        self.refresh()

    def open_ask(self, ask):
        self.win.open_ask(ask["server"].key, ask["id"])

    def doing_row(self, s, info):
        """What a working chat in Running is doing, under its row (BaudeInternal#492): its turn's latest tool calls in
        plain words, the newest last and the older dimmed, a line each; at their right, small, what its tools look at
        (peek: its browser's page, its terminal's last lines), fetched again every PEEK_S while it's shown. Opening it
        opens the chat; its browser's picture, the chat with its Browser page."""
        row = Gtk.ListBoxRow(activatable=True)
        outer = Gtk.Box(spacing=8, margin_start=10 + pickers.TreeList.INDENT, margin_end=10, margin_bottom=4)
        lines = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=2, hexpand=True, valign=Gtk.Align.START,
                        css_classes=["running-doing"])
        doing = s.get("doing") or []
        for i, d in enumerate(doing):
            line = Gtk.Label(label=d.get("text") or "", xalign=0, ellipsize=Pango.EllipsizeMode.END,
                             css_classes=["caption"] + (["dim-label"] if i < len(doing) - 1 else []))
            line.set_tooltip_text(d.get("text") or "")
            lines.append(line)
        outer.append(lines)
        pics = Gtk.Box(spacing=6, valign=Gtk.Align.START)
        outer.append(pics)
        row.set_child(outer)
        row.info = info
        remote = s.get("server")
        if s.get("peeks") and remote is not None and wire.takes(getattr(remote, "info", None), "peek"):
            row.peek = (remote, s["id"], pics, info)
            self.peek(row)
            if getattr(self, "peeking", None) is None:
                self.peeking = GLib.timeout_add_seconds(PEEK_S, self.peek_all)
        return row

    def peek_all(self):
        """Every Running row with pictures fetched again, while the Inbox is shown (BaudeInternal#492)."""
        rows = [r for r in self.others if getattr(r, "peek", None) is not None]
        if not rows:
            self.peeking = None
            return False
        if self.get_mapped():
            for r in rows:
                self.peek(r)
        return True

    def peek(self, row):
        remote, sid, pics, info = row.peek
        remote.request({"op": "peek", "session": sid}, lambda r: self.peeked(pics, info, r))

    def peeked(self, pics, info, reply):
        """peek's answer drawn at a Running row's right, small: its browser's page, its terminal's last lines; each
        made once and changed in place as the next answer comes (never blank between)."""
        if reply.get("op") != "peek" or pics.get_root() is None:
            return
        from imageviews import FixedPicture
        from widgets import fit_size, scaled_texture, screen_scale
        b, term = reply.get("browser") or {}, reply.get("terminal")
        try:
            data = base64.b64decode(b["jpeg"]) if b.get("jpeg") else None
            tex = scaled_texture(data, PEEK_W, screen_scale(pics)) if data else None
        except (ValueError, GLib.Error):
            tex = None
        pic, label = getattr(pics, "page_pic", None), getattr(pics, "term_label", None)
        if tex is not None and pic is None:
            pic = pics.page_pic = FixedPicture(size=fit_size(tex.get_width(), tex.get_height(), PEEK_W),
                                               load=lambda _scale: pics.page_tex)
            pic.add_css_class("running-peek")
            pic.set_tooltip_text(wording.say("inbox.peek_browser"))
            click = Gtk.GestureClick()
            click.connect("released", lambda *_: self.open_chat(info, page="browser"))
            pic.add_controller(click)
            pics.prepend(pic)
        if pic is not None:
            pics.page_tex = tex
            Gtk.Picture.set_paintable(pic, tex)
            pic.set_visible(tex is not None)
        if term and label is None:
            label = pics.term_label = Gtk.Label(xalign=0, yalign=0, ellipsize=Pango.EllipsizeMode.END,
                                                max_width_chars=PEEK_COLS,
                                                css_classes=["monospace", "running-peek", "running-peek-terminal"])
            label.set_size_request(-1, PEEK_H)
            pics.append(label)
        if label is not None:
            label.set_label("\n".join((term or [])[-3:]))
            label.set_visible(bool(term))

    def open_chat(self, info, tasks=False, page=None):
        """A chat opened from the Inbox; page: a page of its side panel beside it (a task's run: its Bot's Tasks; a
        Running picture of its browser: Browser)."""
        self.win.show_chat()
        if tasks or page:
            self.win.show_panel(True, "tasks" if tasks else page)
        if info["id"] == self.win.session_id:
            return
        self.win.open_remote_soon(info)

    def refresh(self):
        asks = sorted(network().asks(), key=lambda a: -a["at"])
        keep = {(a["server"].key, a["id"]) for a in asks}
        for key in [k for k in self.cards if k not in keep]:
            card = self.cards.pop(key)
            card.get_parent().remove(card)
            discard(card)
        prev = {self.pending_box: None, self.asks_box: None}
        gone = []  # (the Dismissed ones: placed under their days, below)
        for a in asks:
            key = (a["server"].key, a["id"])
            group = self.asks_box if a.get("status") in ("waiting", "stopped") else self.pending_box \
                if any(c.get("pending") for c in a.get("comments") or []) else self.dismissed_box
            card = self.cards.get(key)
            if card is None:
                card = self.cards[key] = AskCard(self.win, a, self.open_ask)
                if group is not self.dismissed_box:
                    group.insert_child_after(card, prev[group])
            else:
                if card.ask != a or getattr(card.view, "face_alive", None) != (a["server"].state == "alive"):
                    card.update(a)  # (its host gone or back: drawn again too, #376)
                if group is self.dismissed_box:
                    pass
                elif card.get_parent() is not group:
                    if card.get_parent() is not None:
                        card.get_parent().remove(card)
                    group.insert_child_after(card, prev[group])
                elif card.get_prev_sibling() is not prev[group]:
                    group.reorder_child_after(card, prev[group])
            if group is self.dismissed_box:
                gone.append(card)
            else:
                prev[group] = card
        q = self.search.get_text().strip()
        for card in self.cards.values():  # (the filters: hidden, not made again, a card keeps what's open in it;
            a = card.ask                   # the words searched for shaded in its title, #471)
            who = (bot_of(a)[0] if self.variant else asker(a)) if a.get("bot") or a.get("run") else None
            card.set_visible(self.wanted("local" if getattr(a["server"], "mine", False) else a["server"].key,
                                         who, title_of(latest(a)),
                                         latest(a).get("body"), asker(a)))
            if card.query != q:
                card.draw_title(q)

        if self.variant == "b":
            self.group_asks()
        if self.variant == "c":
            self.rail.fill()
        self.pending_label.set_visible(any(c.get_parent() is self.pending_box and c.get_visible()
                                           for c in self.cards.values()))
        self.fill_dismissed(gone)
        self.fill_others()
        shown = any(c.get_visible() for c in self.cards.values()) or self.others.get_first_child() is not None
        self.empty.set_label(wording.say("inbox.nothing") if not asks or not self.search.get_text().strip() and
                             self.bots_picked() == "all" and self.running_hosts().picked() == "all"
                             else wording.say("find.no_matches"))  # (all of it filtered away: said, #471)
        self.empty.set_visible(not shown)
        self.asks_view.set_visible(not self.pictures_on)
        self.gallery.set_visible(self.pictures_on)
        if self.pictures_on:
            self.gallery.fill([a for a in asks if self.cards[(a["server"].key, a["id"])].get_visible()], q)

    def toggle_dismissed(self):
        self.dismissed_open = not self.dismissed_open
        save_settings(inbox_dismissed_open=self.dismissed_open)
        self.dismissed_label.set_collapsed(not self.dismissed_open)
        self.dismissed_box.set_visible(self.dismissed_open)

    def fill_dismissed(self, gone):
        """The Dismissed cards (newest first) under a heading for each day they came, as the sidebar's days are
        (Today, Yesterday, Oct 20, Older): the section folded till it's opened."""
        now, want, seen = time.time(), [], set()
        for card in gone:
            key, label = date_group(card.ask["at"], now)
            if key not in seen:
                seen.add(key)
                if key not in self.day_heads:
                    self.day_heads[key] = Gtk.Label(label=label, xalign=0, css_classes=["sidebar-folder"],
                                                    margin_start=HEAD_INSET)
                self.day_heads[key].set_label(label)
                want.append(self.day_heads[key])
            want.append(card)
        for key in [k for k in self.day_heads if k not in seen]:
            head = self.day_heads.pop(key)
            if head.get_parent() is not None:
                head.get_parent().remove(head)
        prev = None
        for w in want:
            if w.get_parent() is not self.dismissed_box:
                if w.get_parent() is not None:
                    w.get_parent().remove(w)
                self.dismissed_box.insert_child_after(w, prev)
            elif w.get_prev_sibling() is not prev:
                self.dismissed_box.reorder_child_after(w, prev)
            prev = w
        self.dismissed_label.set_visible(bool(gone))
        self.dismissed_box.set_visible(bool(gone) and self.dismissed_open)

    def group_asks(self):
        """B (BaudeInternal#569): the asks under a heading for each Bot (its picture, name, how many), the one asking
        latest first, each folded as the sidebar's groups are (kept as inbox_folded_bots)."""
        folded = set(load_settings().get("inbox_folded_bots") or ())
        groups, c = {}, self.asks_box.get_first_child()
        while c is not None:
            if isinstance(c, AskCard):
                a = c.ask
                groups.setdefault(bot_of(a)[0] if a.get("bot") or a.get("run") else asker(a), []).append(c)
            c = c.get_next_sibling()
        want = []
        for name, cards in groups.items():
            shown = [c for c in cards if c.get_visible()]
            head = self.bot_heads.get(name)
            if head is None:
                head = self.bot_heads[name] = markdownview.group_header(name, name in folded,
                                                                        lambda n=name: self.fold_bot(n))
                label = head.get_first_child()
                head.count = Gtk.Label(css_classes=["sidebar-folder", "bot-group-count", "numeric"])
                head.insert_child_after(head.count, label)
                head.prepend(avatar(bot_of(cards[0].ask)[1], name, size=20))
                head.set_spacing(6)
                head.add_css_class("session-sidebar")
                head.set_margin_start(HEAD_INSET - 4)
            head.count.set_label(str(len(shown)))
            head.set_collapsed(name in folded)
            head.set_visible(bool(shown))
            for c in shown if name in folded else ():
                c.set_visible(False)
            want += [head, *cards]
        for name in [n for n in self.bot_heads if n not in groups]:
            head = self.bot_heads.pop(name)
            if head.get_parent() is not None:
                head.get_parent().remove(head)
        prev = None
        for w in want:
            if w.get_parent() is not self.asks_box:
                self.asks_box.insert_child_after(w, prev)
            elif w.get_prev_sibling() is not prev:
                self.asks_box.reorder_child_after(w, prev)
            prev = w

    def fold_bot(self, name):
        folded = set(load_settings().get("inbox_folded_bots") or ())
        save_settings(inbox_folded_bots=sorted(folded ^ {name}))
        GLib.idle_add(lambda: (self.refresh(), False)[1])

    def bots_picked(self):
        """The Bots picked, by whichever control the Inbox has for them ("all": every one)."""
        if self.variant == "b":
            return "all"
        if self.variant == "c":
            return self.rail.picked()
        return self.bots_filter().picked()

    def bots_filter(self):
        """Which Bots' asks and chats are shown (hostfilter's menu, its things the Bots asking or listed)."""
        if getattr(self, "bots", None) is None and variant() == "a":  # (A: those with something here, and how many)
            import hostfilter
            self.bots = hostfilter.HostsFilter(self.win, "inbox_bots_by_bot", self.refilter, every=True,
                                               items=all_bots,
                                               counts=lambda _w: {n: e[1] for n, e in bot_items().items()},
                                               words={"tip": wording.say("inbox.bots_tip"),
                                                      "all": wording.say("inbox.all_bots"),
                                                      "none": wording.say("inbox.no_bots"),
                                                      "search": wording.say("inbox.search_bots")},
                                               faces=bot_face, quiet=True)
        if getattr(self, "bots", None) is None:
            import hostfilter
            self.bots = hostfilter.HostsFilter(self.win, "inbox_bots", self.refilter, every=True, items=inbox_bots,
                                               words={"tip": wording.say("inbox.bots_tip"),
                                                      "all": wording.say("inbox.all_bots"),
                                                      "none": wording.say("inbox.no_bots"),
                                                      "search": wording.say("inbox.search_bots")},
                                               faces=bot_face, adds=True, quiet=True)  # (as the model picker: #565)
        return self.bots

    def wanted(self, host, bot, *texts):
        """Whether something's shown under the filters: its host's key, its Bot's name (None: not a Bot's), and its
        words, any of which may have the words searched for."""
        hosts, bots = self.running_hosts().picked(), self.bots_picked()
        q = self.search.get_text().strip().lower() if getattr(self, "search", None) is not None else ""
        return (hosts == "all" or host in hosts) and (bots == "all" or bot in bots) and \
            (not q or any(q in (t or "").lower() for t in texts))

    def running_hosts(self):
        """Running's host filter (hostfilter's, kept as inbox_running_hosts): made once, as Running's first drawn."""
        if getattr(self, "hosts_filter", None) is None:  # (the whole Inbox's now, at its top: #471)
            import hostfilter
            self.hosts_filter = hostfilter.HostsFilter(self.win, "inbox_running_hosts", self.refilter, every=True,
                                                       adds=True, quiet=True)  # (a click adds a host, as the Bots': #565)
        return self.hosts_filter

    def refilter(self):
        self.others_key = None
        self.refresh()

    def fill_others(self):
        listed = [s for s in network().sessions() if not s.get("archived") and not s.get("draft")]
        # (and each chat whose last turn's end nobody's seen yet: its blue dot at the right, gone as it's opened and
        # read, BaudeInternal#442: what its notification's about is here too)
        pending = [s for s in listed if s.get("state") == "waiting" or s.get("asks") or s.get("cut") or
                   turn_unseen(s) and s.get("state") != "working" and
                   getattr(s.get("server"), "state", None) == "alive"]  # (a gone host's: not known to be unread now)
        shown = lambda s: self.wanted(host_key_of(s), chat_name(s) if s.get("bot") else None, chat_name(s))  # noqa: E731
        at_work = [s for s in listed if (s.get("state") == "working" or s.get("task_runs")) and s not in pending]
        pending = [s for s in pending if shown(s) and not asked_here(s)]  # (the Inbox's filters: #471)
        running = [s for s in at_work if shown(s)]  # (filtered to none: its heading stays)
        def up(s):  # (its host there now or not: rows drawn while it was gone drawn again as it's back, #376)
            return getattr(s.get("server") or s.get("remote"), "state", None)
        key = tuple((s["id"], s.get("state"), s.get("cut"), up(s), turn_unseen(s),
                     tuple((a.get("request_id"), a.get("tool"), str(a.get("input"))) for a in s.get("asks") or []))
                    for s in pending) + \
            ("|", bool(at_work)) + tuple((s["id"], up(s), s.get("state"), s.get("model"), str(s.get("task_runs")),
                                          str(s.get("doing")))
                                         for s in running) + ("|", self.search.get_text().strip())
        alerts = usage_alerts()
        key += ("|",) + tuple((r.key, a.get("key"), a.get("window"), a.get("percent"), a.get("resets"), a.get("chats"))
                              for r, a in alerts)
        for r, a in alerts:  # (a new one said once in a toast too, BaudeInternal#543)
            said = (r.key, a.get("key"), a.get("window"), a.get("resets"))
            if said not in ALERTS_SAID:
                ALERTS_SAID.add(said)
                toast(self, usage_alert_line(a, chats=False))
        if key == self.others_key:
            return
        self.others_key = key
        while (row := self.others.get_first_child()) is not None:
            self.others.remove(row)
            discard(row)
        sidebar = getattr(self.win, "sidebar", None)
        folded = set(load_settings().get("inbox_folded") or ())  # (Pending, Running: folded as the person left them)
        if alerts and sidebar is not None:  # (Warnings: its subscriptions near a limit, each dismissed for everyone)
            box = markdownview.group_header(wording.say("usage_alerts.warnings"), "warnings" in folded,
                                            lambda: self.fold("warnings"))
            box.set_margin_top(tokens.px("rows.header-top"))
            box.set_margin_start(tokens.px("rows.header-start"))
            self.others.append(Gtk.ListBoxRow(child=box, activatable=False, selectable=False))
            for r, a in alerts if "warnings" not in folded else ():
                self.others.append(self.alert_row(r, a))
        for name, heading, group in (("pending", wording.say("inbox.pending_requests"), pending),
                                     ("running", wording.say("signal.running"), running)):
            if not group or sidebar is None:  # (none shown: no heading; the filters are at the Inbox's top, #471)
                continue
            box = markdownview.group_header(heading, name in folded, lambda name=name: self.fold(name))
            box.set_margin_top(tokens.px("rows.header-top"))
            box.set_margin_start(tokens.px("rows.header-start"))
            self.others.append(Gtk.ListBoxRow(child=box, activatable=False, selectable=False))
            if name in folded:  # (BaudeInternal#410)
                continue
            placed = {}
            for s, depth, last in nested(group):  # (each under the chat that started it, its tree's line to it: #361)
                info = remote_info(s)
                row = sidebar.session_row(info, depth, last)
                row.tree_parent = placed.get(s.get("spawned_by")) if depth else None
                placed[s["id"]] = row
                if group is pending and s.get("asks"):
                    first = s["asks"][0]
                    title = toolnames.permission_title(first.get("tool") or "", first.get("input")) or wording.say("asks.a_tool")
                    tag = Gtk.Label(label=wording.say("asks.allow_tool", tool=title), valign=Gtk.Align.CENTER,
                                    ellipsize=Pango.EllipsizeMode.END, max_width_chars=30)
                    tag.add_css_class("row-tag")
                    before_dot(row, tag)
                    if first.get("tool") != "AskUserQuestion" and (remote := s.get("server")) is not None and remote.state == "alive":
                        for allow, label in ((True, wording.say("common.allow")), (False, wording.say("common.deny"))):
                            button = Gtk.Button(label=label, valign=Gtk.Align.CENTER, css_classes=["flat"])
                            button.connect("clicked", lambda _b, a=allow, session=s, request=first, host=remote:
                                           self.answer_permission(host, session, request, a))
                            row.get_child().append(button)
                    row.dot.set_state("waiting")
                elif group is pending:
                    if s.get("cut"):
                        tag = Gtk.Label(label=wording.say("cut_short.line"), valign=Gtk.Align.CENTER,
                                        ellipsize=Pango.EllipsizeMode.END, max_width_chars=30)
                        tag.add_css_class("row-tag")
                        before_dot(row, tag)
                        if (remote := s.get("server")) is not None and remote.state == "alive":  # (Continue, as Allow is)
                            go = Gtk.Button(label=wording.say("common.continue"), valign=Gtk.Align.CENTER,
                                            css_classes=["flat"])
                            go.connect("clicked", lambda _b, session=s, host=remote: self.continue_cut(host, session))
                            row.get_child().append(go)
                    row.dot.set_state("waiting" if s.get("cut") or s.get("state") == "waiting" or s.get("asks")
                                      else "done")
                else:
                    row.dot.set_state("working" if s.get("state") == "working" else "inactive")
                    model, host = running_said(s)  # (what runs it, where: #519; the model by its icon, #557)
                    if model:
                        before_dot(row, model_tag(s.get("model") or "", model))
                    if host:
                        tag = Gtk.Label(label=host, valign=Gtk.Align.CENTER, ellipsize=Pango.EllipsizeMode.END,
                                        max_width_chars=20)
                        tag.add_css_class("row-tag")
                        before_dot(row, tag)
                row.info = info
                if q := self.search.get_text().strip():  # (the words searched for shaded, as in the sidebar)
                    import chatfind
                    if (title := next((w for w in walk(row) if isinstance(w, pickers.FadeLabel)), None)) is not None:
                        chatfind.shade_found(title, q)
                self.others.append(row)
                if group is running and s.get("state") == "working" and (s.get("doing") or s.get("peeks")):
                    self.others.append(self.doing_row(s, info))  # (what it's doing, and looks at: #492)
                for run in s.get("task_runs") or [] if group is running else []:  # (its tasks' runs under it: #530)
                    self.others.append(task_run_row(run, row, info))

    def alert_row(self, remote, alert):
        """A usage alert: its sign, its words (whose, how far, when it resets, how many chats are on it), Dismiss."""
        box = Gtk.Box(spacing=8, margin_start=tokens.px("rows.header-start"), margin_end=6, margin_top=2, margin_bottom=2)
        box.append(Gtk.Image.new_from_icon_name("dialog-warning-symbolic"))
        line = Gtk.Label(label=usage_alert_line(alert), xalign=0, hexpand=True, ellipsize=Pango.EllipsizeMode.END)
        line.set_tooltip_text(line.get_label())
        box.append(line)
        go = Gtk.Button(label=wording.say("code_apart.dismiss"), valign=Gtk.Align.CENTER, css_classes=["flat"],
                        tooltip_text=wording.say("usage_alerts.dismiss_tip"))
        go.connect("clicked", lambda _b: remote.request({"op": "usage_alert_dismiss", "key": alert.get("key"),
                                                         "window": alert.get("window"), "resets": alert.get("resets")}))
        box.append(go)
        row = Gtk.ListBoxRow(child=box, activatable=False, selectable=False)
        row.add_css_class("usage-alert")
        return row

    def fold(self, name):
        """Warnings', Pending's or Running's arrow: that section folded, or opened, and kept so."""
        folded = set(load_settings().get("inbox_folded") or ())
        folded ^= {name}
        save_settings(inbox_folded=sorted(folded))
        self.others_key = None
        GLib.idle_add(lambda: (self.fill_others(), False)[1])  # (not from inside its own header's click)

    def continue_cut(self, remote, session):
        """Continue a chat a restart cut short, as its own Continue does (cut_short.message sent it)."""
        from toolcards import CUT_CONTINUE
        remote.request({"op": "input", "session": session["id"], "msg": {
            "type": "user", "uuid": str(uuid.uuid4()), "message": {"role": "user", "content": CUT_CONTINUE}}},
            lambda reply: toast(self, reply.get("error") or "") if reply.get("op") == "error" else None)

    def answer_permission(self, remote, session, request, allow):
        """Answer a listed permission on its host, then let its next listing remove the row's controls."""
        rid = request.get("request_id")
        if not rid or rid not in {a.get("request_id") for a in (remote.sessions.get(session["id"]) or {}).get("asks") or []}:
            return
        response = {"behavior": "allow"} if allow else \
            {"behavior": "deny", "message": "The user denied this tool use."}
        remote.request({"op": "input", "session": session["id"], "msg": {"type": "control_response",
                       "response": {"subtype": "success", "request_id": rid, "response": response}}},
                       lambda reply: toast(self, wording.say("inbox.not_waiting")) if reply.get("op") == "error" else None)


def inbox_bots(_win=None):
    """The Bots the Inbox can show the asks and chats of, [(name, None, name)]: those asking, and those listed."""
    names = {asker(a) for a in network().asks() if a.get("bot") or a.get("run")}
    names |= {chat_name(s) for s in network().sessions() if s.get("bot") and not s.get("archived")}
    return [(n, None, n) for n in sorted(n for n in names if n)]


def variant():
    """BAUDE_INBOX_BOTS: a, b or c, BaudeInternal#569's mocks of the Inbox's Bots (A: the Bots button lists only those
    with something here, with how many; B: no Bots button, the asks grouped by Bot; C: a rail of the Bots at the left);
    "" (unset): as it is."""
    v = os.environ.get("BAUDE_INBOX_BOTS", "").strip().lower()
    return v if v in ("a", "b", "c") else ""


def bot_of(ask):
    """The Bot an ask's from, (its name, its listing's remote_info or None): a task's, its Bot's, not its task's."""
    r = ask.get("server")
    listed = r.sessions.get(ask["session"]) if r is not None else None
    if listed and listed.get("bot"):
        return chat_name(listed), remote_info({**listed, "server": r})
    return ask.get("bot") or asker(ask), None


def bot_items():
    """{a Bot's name: [its remote_info or None, how many of its things are in the Inbox now, when it last asked]}: its
    asks waiting or Queued, its chat Pending or Running."""
    out = {}

    def add(name, info, at):
        e = out.setdefault(name, [None, 0, 0])
        e[0], e[1], e[2] = e[0] or info, e[1] + 1, max(e[2], at or 0)
    for a in network().asks():
        if (a.get("bot") or a.get("run")) and (a.get("status") in ("waiting", "stopped") or
                                               any(c.get("pending") for c in a.get("comments") or [])):
            add(*bot_of(a), a.get("at"))
    for s in network().sessions():
        if s.get("bot") and not s.get("archived") and not s.get("draft") and not asked_here(s) and (
                s.get("state") in ("waiting", "working") or s.get("asks") or s.get("cut") or s.get("task_runs")):
            add(chat_name(s), remote_info(s), 0)
    return out


def all_bots(_win=None):
    """Every Bot, [(name, None, name)]: those listed, and those asking (A's search finds any of them)."""
    names = set(bot_items()) | {chat_name(s) for s in network().sessions() if s.get("bot") and not s.get("archived")}
    return [(n, None, n) for n in sorted(n for n in names if n)]


class BotRail(Gtk.Box):
    """C (BaudeInternal#569): the Bots with something in the Inbox, a column of their pictures at its left, each with
    how many at its corner, the most first, as Discord's servers are: a click shows only that Bot's (again: all of
    them), Shift or Ctrl (Cmd) and a click adds it or takes it out; kept as inbox_rail_bots."""

    def __init__(self, changed):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, spacing=8, margin_top=18, margin_start=8,
                         margin_end=8, valign=Gtk.Align.START)
        self.changed, self.made = changed, None

    def picked(self):
        got = load_settings().get("inbox_rail_bots")
        return got if isinstance(got, list) and got else "all"

    def fill(self):
        items = sorted(bot_items().items(), key=lambda kv: (-kv[1][1], kv[0]))
        picked = self.picked()
        key = ([(n, e[1]) for n, e in items], picked)
        if key == self.made:
            return
        self.made = key
        while (c := self.get_first_child()) is not None:
            self.remove(c)
        for name, (info, n, _at) in items:
            pic = avatar(info, name, size=36)
            pic.set_margin_end(8)
            pic.set_margin_bottom(8)
            face = Gtk.Overlay(child=pic)
            count = Gtk.Label(label=str(n), halign=Gtk.Align.END, valign=Gtk.Align.END, xalign=0.5,
                              css_classes=["bot-rail-count", "numeric"], can_target=False)
            face.add_overlay(count)
            item = Gtk.Box(css_classes=["bot-rail-item"] + (["picked"] if picked != "all" and name in picked else []),
                           tooltip_text=name, halign=Gtk.Align.CENTER)
            item.append(face)
            click = Gtk.GestureClick(button=Gdk.BUTTON_PRIMARY)
            click.connect("released", lambda g, *_a, name=name: self.clicked(g, name))
            item.add_controller(click)
            self.append(item)

    def clicked(self, gesture, name):
        import hostfilter
        picked = self.picked()
        if gesture.get_current_event_state() & hostfilter.HostsFilter.MULTI:
            keys = sorted((set() if picked == "all" else set(picked)) ^ {name})
        else:
            keys = [] if picked == [name] else [name]
        save_settings(inbox_rail_bots=keys)
        self.made = None
        self.changed()


def bot_face(_key, _where, name):
    """A Bot's picture at its left in the Inbox's Bots filter (its initials till it comes)."""
    s = next((s for s in network().sessions() if s.get("bot") and not s.get("archived") and chat_name(s) == name), None)
    return avatar(remote_info(s) if s is not None else None, name, size=18)


def host_key_of(s):
    """The key a listed chat's host goes by in a hosts filter (hostfilter's): local for this machine's."""
    r = s.get("server") or s.get("remote")
    return "local" if r is None or getattr(r, "mine", False) else r.key


def running_said(s):
    """What a running chat runs on, as Running's rows say it: (its model's name, its host's)."""
    from sessionlist import THIS_MACHINE, remote_name
    r = s.get("server") or s.get("remote")
    model = providerslib.model_name(s.get("model") or "", ((r.info or {}).get("models") if r is not None else None) or ())
    return model, THIS_MACHINE if r is None or r.mine else remote_name(r)


def model_tag(value, name):
    """A model as a row says what runs it: its family's icon, then its name, quiet, not in a pill (BaudeInternal#557)."""
    box = Gtk.Box(spacing=4, valign=Gtk.Align.CENTER, css_classes=["row-model"])
    if (icon := pickers.model_icon(value, name)) is not None:
        box.append(Gtk.Image.new_from_icon_name(icon))
    box.append(Gtk.Label(label=name, ellipsize=Pango.EllipsizeMode.END, max_width_chars=22,
                         css_classes=["dim-label", "caption"]))
    return box


def task_run_row(run, under, info):
    """A Bot's task's run in Running, under the Bot's row: Task “name”, its dot (waiting while it asks), its tree's line
    to the Bot; opening it opens the Bot's Tasks page."""
    row = Gtk.ListBoxRow(activatable=True)
    box = Gtk.Box(spacing=8, margin_start=10 + pickers.TreeList.INDENT, margin_end=10, margin_top=4, margin_bottom=4)
    title = Gtk.Label(label=wording.say("inbox_reply.task", task=run.get("name") or ""), xalign=0, hexpand=True,
                      ellipsize=Pango.EllipsizeMode.END)
    box.append(title)
    from sessionsidebar import StatusDot
    dot = StatusDot("waiting" if run.get("asking") else "working")
    box.append(dot)
    row.set_child(box)
    row.tree_parent, row.tree_anchor, row.info, row.tasks = under, title, info, True
    return row


def before_dot(row, w):
    """w put in a listed chat's row just before its dot (after its name), as the phone's has its tag."""
    dot = getattr(row, "dot", None)
    box = row.get_child()
    if dot is not None and dot.get_parent() is box:
        box.insert_child_after(w, dot.get_prev_sibling())
    else:
        box.append(w)


def clamped(child):
    """child in a column as wide as the chat's (gap.chat-max), or the whole pane with ☰ → Full-width text on
    (BaudeInternal#409)."""
    clamp = Adw.Clamp(child=child, css_classes=["inbox-clamp"])
    full_width(bool(load_settings().get("full_width")), (clamp,))
    return clamp


def full_width(on, clamps=None):
    """The Inbox's pages across the whole pane, or the chat's column (windowview.apply_full_width's): every open
    window's, if none are given."""
    if clamps is None:
        clamps, todo = [], list(Gtk.Window.list_toplevels())
        while todo:
            w = todo.pop()
            if isinstance(w, Adw.Clamp) and w.has_css_class("inbox-clamp"):
                clamps.append(w)
            child = w.get_first_child()
            while child is not None:
                todo.append(child)
                child = child.get_next_sibling()
    for clamp in clamps:
        clamp.set_maximum_size(100_000 if on else tokens.px("gap.chat-max"))
        clamp.set_tightening_threshold(100_000 if on else tokens.px("gap.chat-tighten"))


def nested(chats):
    """[(chat, depth, is_last_sibling)]: each chat under the one that started it (spawned_by) when that one's listed
    too, as the sidebar's forks are under theirs; the rest at the top, in the order given."""
    ids = {c["id"] for c in chats}
    kids = {}
    for c in chats:
        kids.setdefault(c.get("spawned_by") if c.get("spawned_by") in ids else None, []).append(c)
    out = []

    def walk(parent, depth):
        under = kids.get(parent, [])
        for i, c in enumerate(under):
            out.append((c, depth, i == len(under) - 1))
            walk(c["id"], depth + 1)
    walk(None, 0)
    return out


class AskPage(Gtk.Box):
    """An ask in a tab of its own: AskView at the full width there is, and at the foot a box that writes to the asking
    task's Bot. Answered elsewhere (or by a Bot), it says the ask isn't waiting any more, its buttons off."""

    def __init__(self, win, ask):
        super().__init__(orientation=Gtk.Orientation.VERTICAL)
        css()
        self.win, self.key, self.aid = win, ask["server"].key, ask["id"]
        self.view = AskView(win, ask)
        self.view.threaded = True
        self.view.menu()
        self.view.concluded = self.conclude  # (answered with a button: its tab closed, BaudeInternal#363)
        self.view.set_margin_top(18)
        self.view.set_margin_start(28)
        self.view.set_margin_end(28)
        self.view.set_margin_bottom(18)  # (its form and buttons under its body, as it scrolls: only the box you
        # write in stays at the foot)
        col = Gtk.Box(orientation=Gtk.Orientation.VERTICAL)
        self.banner = Adw.Banner(title=wording.say("inbox.gone"), revealed=False)
        col.append(self.banner)
        col.append(self.view)
        self.history = Gtk.Expander(label=wording.say("inbox.thread_history"), margin_start=28, margin_end=28,
                                    margin_bottom=18, css_classes=["ask-history"])  # (at its foot, folded: its earlier
        self.thread = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=10, margin_top=10)  # versions and what
        self.history.set_child(self.thread)                                                    # you wrote between)
        col.append(self.history)
        self.draw_thread(ask)
        self.scroll = Gtk.ScrolledWindow(child=clamped(col), vexpand=True, hscrollbar_policy=Gtk.PolicyType.NEVER)
        self.append(self.scroll)
        bot = asker(ask) if not ask.get("run") else ask.get("bot") or "Bot"  # (the asking chat, or task's Bot)
        attach = Gtk.Button(icon_name="list-add-symbolic", tooltip_text=wording.say("attachments.attach_tip"),
                            css_classes=["flat"])  # (images and PDFs with what's written, as a chat's box: #546)
        self.writing = composerview.Composer(buttons=[attach], send_tip=wording.say("inbox.send_to", bot=bot))
        from chatinput import AttachTray
        self.tray = AttachTray(self.writing.input, note=lambda t: toast(self, t), only=("image", "pdf"))
        attach.connect("clicked", lambda *_: self.tray.pick(self.get_root()))
        self.writing.input.connect("paste-clipboard", lambda v: self.tray.paste() and v.stop_emission_by_name(
            "paste-clipboard"))
        self.writing.set_margin_start(20)
        self.writing.set_margin_end(20)
        self.writing.set_margin_bottom(10)
        self.writing.send.connect("clicked", lambda *_: self.send())
        keys = Gtk.EventControllerKey()
        keys.connect("key-pressed", self._key)
        self.writing.input.add_controller(keys)
        self.tray.strip.set_margin_start(20)
        self.append(self.tray.strip)
        self.append(self.writing)
        buf = self.writing.input.get_buffer()
        self.putting, self.enter_id = False, None
        self.box_draft = BoxDraft("ask", lambda: self.aid, self.draft_host, self.writing.text,
                                  lambda: widgets.typed_text(self.writing.input),
                                  lambda: widgets.caret_of(self.writing.input), self.put_box)
        kept, was = DRAFTS.get((self.key, self.aid), ""), BOXES.get((self.key, self.aid)) or {}
        buf.set_text(kept)
        buf.connect("changed", lambda b: self.typed())
        self.writing.input.connect("unmap", lambda *_: self.box_draft.flush())  # (its tab left or closed: saved now)
        self.hosted = self.draft_host() is not None
        self.box_draft.open(self.host_draft(), dirty=bool(kept.strip()) and was.get("dirty", True),
                            epoch=was.get("typed_in") or 0, base=was.get("base") or "")
        BOXES[(self.key, self.aid)] = self.box_draft.hd  # (as its saves leave it, after its tab's gone too)
        self.show_box(ask)

    def draft_host(self):
        """Its host, while it's there and keeps its box's draft (as a chat's: its listing has the ask's), or None. Its
        saves' answers kept as what it has (the other windows on the same connection told so: they aren't sent
        draft_changed)."""
        r = self.view.ask.get("server")
        if r is None or r.state != "alive" or self.aid not in r.ask_drafts:
            return None

        class Host:
            @staticmethod
            def request(msg, done):
                def got(reply):
                    if reply.get("op") == "draft_saved" and reply.get("ask") == self.aid and self.aid in r.ask_drafts:
                        r.ask_drafts[self.aid] = reply.get("draft")
                        r.network.changed()
                    done(reply)
                r.request(msg, got)
        return Host

    def host_draft(self):
        r = self.view.ask.get("server")
        return r.ask_drafts.get(self.aid) if r is not None else None

    def put_box(self, text, caret=None):
        """Its host's text in the box (another head's), not counted as typed here."""
        self.putting = True
        try:
            self.writing.input.get_buffer().set_text(text)
            widgets.put_caret(self.writing.input, caret)
        finally:
            self.putting = False
        self.keep_draft()

    def typed(self):
        self.keep_draft()
        if not self.putting:
            self.box_draft.typed(self.enter_id)

    def keep_draft(self):
        text = self.writing.text()
        if text.strip():
            DRAFTS[(self.key, self.aid)] = text
        else:
            DRAFTS.pop((self.key, self.aid), None)

    def show_box(self, ask):
        """Its box, while it writes to whoever asked (writes_to); stopped, only with what's written in it, not sent."""
        live = writes_to(ask)
        self.writing.set_visible(live or bool(self.writing.text().strip()))
        self.writing.gate("stopped", not live)

    def conclude(self):
        """Answered with one of its buttons: its tab closed, the Inbox's list shown."""
        tabs = getattr(self.win, "inbox_tabs", None)
        if tabs is not None and tabs.get(("ask", self.key, self.aid)) is not None:
            tabs.close(("ask", self.key, self.aid))

    def _key(self, _c, keyval, _code, state):
        buf = self.writing.input.get_buffer()
        if composerview.leave_wrapped(buf, keyval, state):
            return True
        if composerview.tab_key(self.writing.markdown, keyval, state):
            return True
        if keyval in (Gdk.KEY_Up, Gdk.KEY_Down) and state & Gdk.ModifierType.ALT_MASK and \
                not state & (Gdk.ModifierType.CONTROL_MASK | Gdk.ModifierType.META_MASK | Gdk.ModifierType.SHIFT_MASK):
            return self.writing.markdown.move_item(-1 if keyval == Gdk.KEY_Up else 1)
        if not state & (Gdk.ModifierType.CONTROL_MASK | Gdk.ModifierType.META_MASK) and \
                composerview.wrap_selection(buf, chr(Gdk.keyval_to_unicode(keyval) or 0)):
            return True
        if keyval in (Gdk.KEY_Return, Gdk.KEY_KP_Enter):
            if not composerview.sends(state):
                return composerview.newline_key(self.writing.markdown, state)
            self.send()
            return True
        return False

    def send(self):
        text = self.writing.text().strip()
        atts = [b for a in self.tray.items if (b := a.block()) is not None]
        if not text and not atts or self.writing.gates:
            return
        buf = self.writing.input.get_buffer()

        own = True  # (the words answer it, its tab closed as a button's)

        def done(reply):
            self.enter_id = str(uuid.uuid4())  # (emptied by a send: its host's draft emptied for it, BoxDraft)
            try:
                buf.set_text("")
            finally:
                self.enter_id = None
            if reply.get("op") != "error":
                self.tray.set_items([])
            if own and reply.get("op") != "error":
                self.conclude()
        self.view.request({"op": "inbox_say", "ask": self.aid, "text": text,
                           **({"attachments": atts} if atts else {})}, done)

    def draw_thread(self, ask):
        """Its thread, oldest first, under Changes | Whole (for every version at once): each earlier version, what it
        changed from the one before as Record draws a change (botmemory.review), or the whole of it, and what you
        wrote back between them, as bubbles; Show Thread History, folded, at its foot (none with no earlier version or
        reply)."""
        while (child := self.thread.get_first_child()) is not None:
            self.thread.remove(child)
            discard(child)
        versions = ask["versions"]
        items = [(v["at"], "version", n) for n, v in enumerate(versions[:-1], 1)] + \
            [(c.get("at") or 0, "comment", c) for c in ask.get("comments") or []]
        mode = getattr(self, "thread_mode", "changes")
        if len(versions) > 2:  # (more than one earlier version: Changes or Whole for all of them)
            toggles = Gtk.Box(css_classes=["linked"], halign=Gtk.Align.START)
            changes = Gtk.ToggleButton(label=wording.say("meta.tool_changes"), active=mode == "changes")
            whole = Gtk.ToggleButton(label=wording.say("inbox.whole"), group=changes, active=mode == "whole")
            for b_, m in ((changes, "changes"), (whole, "whole")):
                b_.connect("toggled", lambda b_, m=m: b_.get_active() and self.set_thread_mode(m, ask))
            toggles.append(changes)
            toggles.append(whole)
            self.thread.append(toggles)
        for _at, kind, it in sorted(items, key=lambda x: x[0]):
            if kind == "comment":
                bubble = comment_item(it, spacing=2)
                bubble.append(Gtk.Label(label=clock_when(it.get("at") or 0), xalign=0 if it.get("by") else 1,
                                        css_classes=["dim-label", "caption"]))
                self.thread.append(bubble)
            else:
                self.thread.append(self.version_item(ask, it, mode))
        self.history.set_visible(len(versions) > 1 or bool(ask.get("comments")))

    def set_thread_mode(self, mode, ask):
        if getattr(self, "thread_mode", "changes") != mode:
            self.thread_mode = mode
            self.draw_thread(find_ask(self.key, self.aid) or ask)

    def version_item(self, ask, n, mode):
        """An earlier version in its thread: Version n · when, then what it changed from the one before (the first:
        all of it), or all of it."""
        import botmemory
        v = ask["versions"][n - 1]
        box = Gtk.Box(orientation=Gtk.Orientation.VERTICAL, spacing=8, css_classes=["ask-thread-item"])
        head = Gtk.Box(spacing=8)
        head.append(Gtk.Label(label=wording.say("inbox.version_n", n=str(n)), css_classes=["heading"]))
        head.append(Gtk.Label(label=clock_when(v["at"]), css_classes=["dim-label", "caption"], hexpand=True, xalign=0))
        box.append(head)
        if mode == "changes" and n > 1:
            box.append(botmemory.review(self.win, ask["versions"][n - 2]["body"], v["body"]))
        else:
            box.append(AskMarkdown(ask, n))
        return box

    def refresh(self):
        ask = find_ask(self.key, self.aid)
        if ask is None:  # (answered, here or elsewhere, or withdrawn: not waiting any more)
            self.banner.set_revealed(True)
            self.view.ask = {**self.view.ask, "status": "answered"}
            self.view.draw()
            return
        self.banner.set_revealed(False)
        self.show_box(ask)
        hosted = self.draft_host() is not None
        if hosted and not self.hosted:  # (its host back: what's typed meanwhile saved to it, or what it's had since)
            self.box_draft.reattached(self.host_draft())
        elif hosted:
            self.box_draft.came(self.host_draft())  # (another head's write; one seen already, dropped)
        self.hosted = hosted
        if ask != self.view.ask:
            self.view.update(ask)
            self.draw_thread(ask)


class InboxRow(Gtk.Button):
    """The Inbox row, over Search sessions: as New session and Open folder are drawn, with how many asks wait and the
    yellow dot a chat waiting for you has (neither, with none)."""

    def __init__(self, open_inbox):
        from sessionsidebar import StatusDot
        ensure_icons()
        super().__init__(tooltip_text=wording.say("inbox.tip"), margin_top=2)
        self.add_css_class("flat")
        self.add_css_class("sidebar-action")
        box = Gtk.Box(spacing=10)
        box.append(Gtk.Image.new_from_icon_name("mail-unread-symbolic"))
        box.append(Gtk.Label(label=wording.say("inbox.title"), xalign=0, hexpand=True))
        self.count = Gtk.Label(valign=Gtk.Align.CENTER, css_classes=["dim-label"], visible=False)
        box.append(self.count)
        self.dot = StatusDot("inactive")
        self.dot.set_margin_end(4)
        box.append(self.dot)
        self.set_child(box)
        self.connect("clicked", lambda *_: open_inbox())
        self.refresh()

    def refresh(self):
        n = waiting_count()
        self.count.set_label(str(n))
        self.count.set_visible(n > 0)
        self.dot.set_state("waiting" if n else "inactive")


def ask_text(ask, view=None):
    """What Meta's told of an ask (read_ask): its title, task, body, buttons by index, and its form's fields with
    their values now (view: the one shown, if it's drawn)."""
    v = latest(ask)
    values = view.values() if view is not None else {}
    lines = [f"Ask {ask['id']} on {ask['server'].label}: {title_of(v)}",
             (f"From Task “{ask.get('task_name')}” (task {ask.get('task')}, run {ask.get('run')}), Bot "
              f"{ask.get('bot') or ''} (chat {ask.get('session')})" if ask.get("run") else
              f"From the chat “{asker(ask)}” itself, no task (chat {ask.get('session')})") +
             f"; status {ask.get('status')}; version "
             f"{len(ask['versions'])} of {len(ask['versions'])}", "", "<body>", v["body"].strip(), "</body>", "",
             "Buttons (by index): " + "; ".join(f"{i}: {b['label']}" for i, b in enumerate(v["buttons"]))]
    if v["form"]:
        lines.append("Form fields (name, type, value now):")
        for f in v["form"]:
            kind = f["type"] + (" of " + ", ".join(f.get("choices") or ()) if f["type"] == "choice" else "")
            lines.append(f"- {f['name']} ({f.get('label') or f['name']}; {kind}): {values.get(f['name'], '')!r}")
    if ask.get("proposal"):
        p = ask["proposal"]
        lines.append(f"A model's answer waiting to be confirmed: {p.get('name')} {p.get('status')} "
                     f"button {p.get('button')} values {p.get('values')}")
    return "\n".join(lines)


def run_log(ask, limit=60):
    """The asking run's record and the end of its log, as its host gives them (off the main loop); none for a chat's
    own ask."""
    if not ask.get("run"):
        return "(no run: the chat itself asks this)"
    got = ask["server"].call({"op": "task_run", "session": ask["session"], "run": ask["run"]}, timeout=15)
    if got.get("op") == "error":
        return f"(its run's log couldn't be read: {got.get('error')})"
    run = got.get("run") or {}
    lines = [f"Run {run.get('id')}: {run.get('status')}, started {time.strftime('%H:%M', time.localtime(run.get('started') or 0))}"]
    lines += [f"{x.get('kind')}: {x.get('text')}" for x in (got.get("log") or [])[-limit:]]
    return "\n".join(lines)


class ReplyBar(Gtk.Box):
    """Over a chat's box while what's written there answers one of its asks (AskCard's Reply, BaudeInternal#499): the
    reply sign and the ask's subject, quiet, as Discord's and Slack's say what's replied to; × and what's sent goes to
    the chat again."""

    def __init__(self):
        super().__init__(spacing=6, visible=False, css_classes=["reply-bar"])
        self.ask = None
        self.append(Gtk.Image.new_from_icon_name("mail-reply-sender-symbolic"))
        self.subject = Gtk.Label(xalign=0, hexpand=True, ellipsize=Pango.EllipsizeMode.END,
                                 css_classes=["caption", "reply-subject"])
        self.append(self.subject)
        off = Gtk.Button(icon_name="window-close-symbolic", css_classes=["flat", "circular", "reply-off"],
                         valign=Gtk.Align.CENTER, tooltip_text=wording.say("inbox.reply_off"))
        off.connect("clicked", lambda *_: self.clear())
        self.append(off)

    def set_ask(self, ask):
        self.ask = ask
        self.subject.set_label(ask_tab_title(ask))  # (its subject, as its tab says it)
        self.set_visible(True)

    def clear(self):
        self.ask = None
        self.set_visible(False)


class AskInChat(Gtk.Box):
    """An ask a chat's agent made (its ask_user or revise_ask call), shown in the chat as the Inbox shows it (AskCard:
    its title, its body cut, its form and buttons, live), under the call's card; once it's answered, or gone from the
    Inbox, Answered in its place. Followed while it's in the window (the network's changes)."""

    def __init__(self, aid, shown=None, question=None):
        super().__init__(orientation=Gtk.Orientation.VERTICAL, css_classes=["ask-in-chat"])
        # (question: (host, chat, request id) of its model's AskUserQuestion call, whose ask its host made: #477)
        self.question = question
        self.aid, self.card, self.seen, self.shown = aid, None, False, shown  # (shown(on): its card in the call's
        # place, or not: the call's own then, as it's out of the Inbox, answered)
        self.done = Gtk.Label(xalign=0, css_classes=["dim-label"], visible=False,
                              label=wording.say("inbox.answered_in_chat"))
        self.append(self.done)
        self.connect("map", lambda *_: (network().listen(self.changed), self.changed()))
        self.connect("unmap", lambda *_: self.changed in network().listeners and network().listeners.remove(self.changed))

    def find(self):
        """The ask, while it waits on the person (answered, or Dismissed: the call's own card, Answered)."""
        if self.question is not None:
            r, sid, rid = self.question
            return next((a for a in network().asks() if a.get("question") == rid and a.get("session") == sid and
                         a.get("server") is r and a.get("status") == "waiting"), None)
        return next((a for a in network().asks() if a.get("id") == self.aid and a.get("status") in
                     ("waiting", "stopped")), None)

    @staticmethod
    def cut_card(card):
        """The whole ask cut CUT px down, its pictures, form and buttons too (in the Inbox only its body is: a chat
        keeps its own text in view), Show more under it, as the Inbox's list has it; not cut where all it'd hide is its
        form and buttons (BaudeInternal#396; its pictures are worth it). Who it's from not said: it's in the chat that asked (#397)."""
        view = card.view
        view.no_sender = True
        view.draw()
        card.remove(view)
        show = Gtk.Button(label=wording.say("git.show_more"), css_classes=["flat"], halign=Gtk.Align.START,
                          visible=False)

        def cut_changed(cut):
            show.set_visible(cut or clip.open)
            clip.queue_draw()
        def text_end(width):
            if view.previews:  # (its pictures: its own Show more, from a taste of them to the whole of it)
                return 0
            end = 0
            for w in (view.top, view.body_box, view.comments_box, view.pictures_row):  # (its pictures too: what it's about)
                if w.get_visible():
                    end += w.measure(Gtk.Orientation.VERTICAL, width)[1] + (view.get_spacing() if end else 0)
            return end
        clip = card.clip = Cut(view, CUT, cut_changed, text_end)

        def toggle(*_):
            clip.set_open(not clip.open)
            show.set_label(wording.say("inbox.show_less" if clip.open else "git.show_more"))
        show.connect("clicked", toggle)
        card.append(clip)
        card.append(show)

    def changed(self):
        win = self.get_root()
        if win is None or not hasattr(win, "open_ask"):
            return
        ask = self.find()
        if ask is not None:
            self.seen = True
            if self.card is None:
                self.card = AskCard(win, ask, lambda a: win.open_ask(a["server"].key, a["id"]),
                                    reply=getattr(win, "reply_to_ask", None))
                if self.question is not None:  # (its model's questions: whole, their form and buttons in sight)
                    self.card.view.no_sender = True
                    self.card.view.draw()
                else:
                    self.cut_card(self.card)
                self.prepend(self.card)
            elif self.card.ask != ask:
                self.card.update(ask)
        elif self.card is not None:  # (answered: out of the Inbox)
            gone_id = self.aid if self.question is None else (self.card.ask or {}).get("id")
            self.remove(self.card)
            self.card = None
            if (bar := getattr(win, "reply_bar", None)) is not None and (bar.ask or {}).get("id") == gone_id:
                bar.clear()  # (answered elsewhere while it was being replied to)
        self.done.set_visible(ask is None and self.seen)
        if self.shown is not None:
            self.shown(self.card is not None)
